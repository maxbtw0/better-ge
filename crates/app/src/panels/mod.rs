//! Inhalte der Dock-Tabs und der `TabViewer` für egui_dock.

pub mod animation;
pub mod asset_browser;
pub mod attributes;
pub mod console;
pub mod environment;
pub mod field_convert;
pub mod field_toolkit;
pub mod foliage_layers;
pub mod ground_textures;
pub mod icons;
pub mod map_check;
pub mod map_placeables;
pub mod material;
pub mod mod_data;
pub mod mesh_viewer;
pub mod placeable_lights;
pub mod placeable_toolkit;
pub mod procedural;
mod procedural_brush;
pub mod python;
pub mod road_toolkit;
pub mod scenegraph;
pub mod script_editor;
pub mod terrain_brush;
pub mod viewport;
pub mod widgets;

use eframe::egui;
use egui_dock::{NodePath, TabViewer};
use egui_phosphor::regular as symbols;

use crate::actions;
use crate::keybinds::{Command, Keybinds};
use crate::render_sync::{MeshTable, RenderSync};
use crate::theme::Theme;
use crate::workspace::Tab;
use crate::APP_NAME;

/// Eine geöffnete Map mit abgeleiteten Render-Daten.
pub struct OpenMap {
    pub map: scene::MapDocument,
    pub table: MeshTable,
    pub sync: RenderSync,
    /// Geladene Referenzdateien (Inhalte der ReferenceNodes, nur lesend).
    pub refs: crate::references::RefLibrary,
    /// Terrain-Textur-Layer (Weights, Layer-Tabelle, Farbkarte).
    pub terrain_tex: crate::terrain_tex::TerrainTexState,
    /// Foliage (Density Maps, Foliage-XMLs, Zuordnung der Shape-Varianten).
    pub foliage: crate::foliage::FoliageState,
    /// CPU-Kopie der Heightmap (Terrainhöhen für Werkzeuge, Raycast).
    pub terrain: Option<std::sync::Arc<render::terrain::TerrainData>>,
    /// Startzustände der Felder (`fields.xml`).
    pub fields_config: field_toolkit::FieldConfigState,
    /// Placeable-XML wurde schon gesucht (Placeable Toolkit).
    pub placeable_searched: bool,
    /// Strahl durch die Viewport-Mitte (letzter Frame) – „an der Blickposition“.
    pub last_view_ray: Option<crate::picking::Ray>,
    /// CPU-Skinning (Bind-Pose beim Öffnen, aktuelle Verformung).
    pub skin: crate::skinning::Skinning,
}

/// Zustand aller Panels (UI-unabhängig von der Dock-Anordnung).
pub struct PanelState {
    pub theme: Theme,
    pub open: Option<OpenMap>,
    pub scenegraph: scenegraph::ScenegraphState,
    pub object_clipboard: Option<scene::SceneClipboard>,
    pub attributes: attributes::AttributesState,
    pub material: material::MaterialState,
    pub python: python::State,
    pub script_editor: script_editor::ScriptEditorState,
    pub console: console::ConsoleState,
    pub viewport: viewport::ViewportState,
    pub field_toolkit: field_toolkit::FieldToolkitState,
    pub road_toolkit: road_toolkit::RoadToolkitState,
    pub placeable_toolkit: placeable_toolkit::PlaceableToolkitState,
    pub ground_textures: ground_textures::GroundTexturesState,
    pub foliage_layers: foliage_layers::FoliageLayersState,
    pub procedural: procedural::ProceduralPanel,
    pub asset_browser: asset_browser::AssetBrowserState,
    pub mod_data: mod_data::ModDataState,
    pub animation: animation::AnimationState,
    pub icons: icons::IconsState,
    pub mesh_viewer: mesh_viewer::MeshViewerState,
    pub map_check: map_check::MapCheckState,
    pub map_placeables: map_placeables::MapPlaceablesState,
    pub environment: environment::EnvironmentPanel,
    /// Materialtexturen (nur mit wgpu).
    pub textures: Option<crate::textures::TextureManager>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ObjectEdit {
    Duplicate,
    Copy,
    Paste,
}

impl From<ObjectEdit> for Command {
    fn from(edit: ObjectEdit) -> Self {
        match edit {
            ObjectEdit::Duplicate => Self::Duplicate,
            ObjectEdit::Copy => Self::Copy,
            ObjectEdit::Paste => Self::Paste,
        }
    }
}

impl PanelState {
    pub fn edit_objects(&mut self, ctx: &egui::Context, edit: ObjectEdit) {
        let Some(open) = &mut self.open else { return };
        let map = &mut open.map;
        let result = match edit {
            ObjectEdit::Duplicate => actions::duplicate_selection(map),
            ObjectEdit::Copy => actions::copy_selection(map).map(|clipboard| {
                if !clipboard.is_empty() {
                    ctx.copy_text(clipboard_label(&clipboard));
                    self.object_clipboard = Some(clipboard);
                }
            }),
            ObjectEdit::Paste => match &self.object_clipboard {
                Some(clipboard) => actions::paste_nodes(map, clipboard),
                None => Ok(()),
            },
        };
        if let Err(e) = result {
            tracing::error!("{e}");
        }
    }

    pub fn object_shortcuts(&mut self, ctx: &egui::Context, keys: &Keybinds) {
        if ctx.text_edit_focused() {
            return;
        }
        let marker = self.object_clipboard.as_ref().map(clipboard_label);
        let edits = ctx.input_mut(|input| {
            let mut edits = Vec::new();
            input.events.retain(|event| {
                let edit = match event {
                    egui::Event::Copy if keys.key(Command::Copy) == Command::Copy.default_key() => ObjectEdit::Copy,
                    egui::Event::Paste(text) if keys.key(Command::Paste) == Command::Paste.default_key()
                        && marker.as_deref() == Some(text.as_str()) => ObjectEdit::Paste,
                    egui::Event::Key { repeat: false, .. } => {
                        let Some(edit) = [ObjectEdit::Duplicate, ObjectEdit::Copy, ObjectEdit::Paste]
                            .into_iter().find(|&edit| keys.matches(event, edit.into())) else { return true };
                        edit
                    }
                    _ => return true,
                };
                edits.push(edit);
                false
            });
            edits
        });
        for edit in edits {
            self.edit_objects(ctx, edit);
        }
    }
}

fn clipboard_label(clipboard: &scene::SceneClipboard) -> String {
    format!("{APP_NAME} – {} kopierte Scenegraph-Objekt(e)", clipboard.len())
}

/// Aktionen aus den Panels, die nach dem Zeichnen ausgeführt werden.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PanelRequest {
    OpenMap,
    /// Kamera auf die Auswahl.
    FocusSelection,
    /// Kamera auf eine Stelle der Map.
    FocusPoint { at: [f32; 3], radius: f32 },
    PopOut(Tab),
    Redock(u64),
    /// Fenster öffnen bzw. nach vorne holen.
    ShowTab(Tab),
    /// Material-Fenster nach einem Klick in der Materialliste zeigen (`open`: auch, wenn es geschlossen ist).
    ShowMaterial { open: bool },
    /// Tab über sein X geschlossen: Platz fürs Wiedereinblenden merken.
    TabClosed { tab: Tab, place: crate::workspace::ClosedPlace },
}

pub struct EditorTabViewer<'a> {
    pub state: &'a mut PanelState,
    pub keys: &'a Keybinds,
    pub shortcuts_enabled: bool,
    pub requests: &'a mut Vec<PanelRequest>,
    /// `Some(id)`, wenn dieser Dock-Bereich in einem eigenen OS-Fenster liegt.
    pub os_window: Option<u64>,
    /// Echte OS-Fenster möglich (Backend unterstützt Multi-Viewports).
    pub multi_viewport: bool,
    /// Wo ein hier geschlossener Tab beim Wiedereinblenden erscheint.
    pub close_place: crate::workspace::ClosedPlace,
}

impl TabViewer for EditorTabViewer<'_> {
    type Tab = Tab;

    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        tab.label().into()
    }

    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        egui::Id::new(("tab", *tab as u8))
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
        let st = &mut *self.state;
        match tab {
            Tab::Viewport => {
                st.viewport.hide_selection = st.material.holds_transaction();
                if viewport::ui(ui, &mut st.viewport, &st.theme, st.open.as_mut(), self.keys, self.shortcuts_enabled) {
                    self.requests.push(PanelRequest::OpenMap);
                }
            }
            Tab::Scenegraph => {
                st.scenegraph.can_paste = st.object_clipboard.is_some();
                scenegraph::ui(ui, &mut st.scenegraph, st.open.as_mut().map(|o| (&mut o.map, &o.refs)), &st.theme, self.keys)
            }
            Tab::PythonConsole => python::ui(ui, &mut st.python, st.open.as_mut(), &st.theme),
            Tab::ScriptEditor => script_editor::ui(ui, &mut st.script_editor, st.open.is_some(), &st.theme, self.keys),
            Tab::Console => console::ui(ui, &mut st.console, &st.theme),
            Tab::Attributes => match st.open.as_mut() {
                Some(o) => {
                    st.attributes.surface_cv = st.viewport.surfaces.selected;
                    st.attributes.shadow_view = (st.viewport.camera.near, st.viewport.render_settings.shadows.distance);
                    attributes::ui(ui, &mut st.attributes, Some(&mut o.map), Some(&o.refs), &st.theme)
                }
                None => attributes::ui(ui, &mut st.attributes, None, None, &st.theme),
            },
            Tab::Material => material::ui(ui, &mut st.material, st.open.as_mut().map(|o| &mut o.map), st.textures.as_ref(), &st.theme, self.requests),
            Tab::MaterialList => material::list::ui(ui, &mut st.material, st.open.as_mut().map(|o| &mut o.map), st.textures.as_ref(), &st.theme, self.requests),
            Tab::MeshViewer => mesh_viewer::ui(ui, &mut st.mesh_viewer, st.open.as_ref().map(|o| &o.map), &st.theme),
            Tab::GroundTextures => ground_textures::ui(ui, &mut st.ground_textures, st.open.as_mut(), &st.theme),
            Tab::FoliageLayers => foliage_layers::ui(ui, &mut st.foliage_layers, st.open.as_mut(), &st.theme),
            Tab::AssetBrowser => asset_browser::ui(ui, &mut st.asset_browser, &mut st.viewport.asset_drop, st.open.as_mut(), &st.theme),
            Tab::ModData => mod_data::ui(ui, &mut st.mod_data, st.open.as_mut().map(|o| &mut o.map), &st.theme),
            Tab::TerrainBrushes => terrain_brush::ui(ui, &mut st.viewport.brush, &mut st.procedural, st.open.as_mut(), &st.theme, self.keys, self.requests),
            Tab::Placement => procedural::ui(ui, &mut st.procedural, &mut st.viewport.brush, st.open.as_mut(), &st.theme, self.requests),
            Tab::FieldToolkit => field_toolkit::ui(ui, &mut st.field_toolkit, &mut st.viewport.fields, st.open.as_mut(), &st.theme, self.requests, self.keys),
            Tab::RoadToolkit => road_toolkit::ui(ui, &mut st.road_toolkit, &mut st.viewport.roads, st.open.as_mut(), &st.theme, self.requests, self.keys),
            Tab::MapCheck => map_check::ui(ui, &mut st.map_check, st.open.as_mut(), &st.theme, self.requests),
            Tab::MapPlaceables => map_placeables::ui(ui, &mut st.map_placeables, st.open.as_mut(), &st.theme, self.requests),
            Tab::Environment => environment::ui(ui, &mut st.environment, st.open.as_mut(), &st.theme),
            Tab::Animation => animation::ui(ui, &mut st.animation, st.open.as_mut(), &st.theme, self.requests),
            Tab::VehicleToolkit => icons::vehicle_toolkit(ui, &mut st.icons, st.open.as_ref(), &st.theme, self.requests),
            Tab::Icons => icons::ui(ui, &mut st.icons, st.open.as_mut(), &st.theme),
            Tab::PlaceableToolkit => {
                let dragging = st.viewport.gizmo_drag.is_some() || st.viewport.modal_transform.is_some();
                placeable_toolkit::ui(ui, &mut st.placeable_toolkit, &mut st.viewport.placeables, st.open.as_mut(), &st.theme, self.requests, dragging)
            }
        }
    }

    fn context_menu(&mut self, ui: &mut egui::Ui, tab: &mut Tab, _path: NodePath) {
        match self.os_window {
            None => {
                let r = ui.add_enabled(
                    self.multi_viewport,
                    egui::Button::new(format!("{} In eigenes OS-Fenster lösen", symbols::ARROW_SQUARE_OUT)),
                );
                let r = if self.multi_viewport { r } else { r.on_disabled_hover_text("Backend unterstützt keine Multi-Viewports") };
                if r.clicked() {
                    self.requests.push(PanelRequest::PopOut(*tab));
                    ui.close();
                }
            }
            Some(id) => {
                if ui.button(format!("{} Fenster wieder andocken", symbols::ARROW_SQUARE_IN)).clicked() {
                    self.requests.push(PanelRequest::Redock(id));
                    ui.close();
                }
            }
        }
    }

    fn on_close(&mut self, tab: &mut Tab) -> egui_dock::tab_viewer::OnCloseResponse {
        self.requests.push(PanelRequest::TabClosed { tab: *tab, place: self.close_place });
        egui_dock::tab_viewer::OnCloseResponse::Close
    }

    fn tab_style_override(&self, tab: &Tab, global: &egui_dock::TabStyle) -> Option<egui_dock::TabStyle> {
        // Viewport randlos (wie im GE).
        (*tab == Tab::Viewport).then(|| {
            let mut s = global.clone();
            s.tab_body.inner_margin = egui::Margin::ZERO;
            s
        })
    }

    fn clear_background(&self, tab: &Tab) -> bool {
        // Der Viewport deckt seine Fläche vollständig selbst ab.
        *tab != Tab::Viewport
    }

    fn scroll_bars(&self, _tab: &Tab) -> [bool; 2] {
        // Panels verwalten ihre Scroll-Bereiche selbst (Viewport/Konsole brauchen feste Größe).
        [false, false]
    }
}
