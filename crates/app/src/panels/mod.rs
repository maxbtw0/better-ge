//! Inhalte der Dock-Tabs und der `TabViewer` für egui_dock.

pub mod attributes;
pub mod console;
pub mod material;
pub mod scenegraph;
pub mod viewport;

use eframe::egui;
use egui_dock::{NodePath, TabViewer};
use egui_phosphor::regular as icons;

use crate::render_sync::{MeshTable, RenderSync};
use crate::theme::Theme;
use crate::workspace::Tab;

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
}

/// Zustand aller Panels (UI-unabhängig von der Dock-Anordnung).
pub struct PanelState {
    pub theme: Theme,
    pub open: Option<OpenMap>,
    pub scenegraph: scenegraph::ScenegraphState,
    pub attributes: attributes::AttributesState,
    pub material: material::MaterialState,
    pub console: console::ConsoleState,
    pub viewport: viewport::ViewportState,
    /// Materialtexturen (nur mit wgpu).
    pub textures: Option<crate::textures::TextureManager>,
}

/// Aktionen aus den Panels, die nach dem Zeichnen ausgeführt werden.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PanelRequest {
    OpenMap,
    PopOut(Tab),
    Redock(u64),
}

pub struct EditorTabViewer<'a> {
    pub state: &'a mut PanelState,
    pub requests: &'a mut Vec<PanelRequest>,
    /// `Some(id)`, wenn dieser Dock-Bereich in einem eigenen OS-Fenster liegt.
    pub os_window: Option<u64>,
    /// Echte OS-Fenster möglich (Backend unterstützt Multi-Viewports).
    pub multi_viewport: bool,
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
                if viewport::ui(ui, &mut st.viewport, &st.theme, st.open.as_mut()) {
                    self.requests.push(PanelRequest::OpenMap);
                }
            }
            Tab::Scenegraph => scenegraph::ui(ui, &mut st.scenegraph, st.open.as_mut().map(|o| &mut o.map), &st.theme),
            Tab::Console => console::ui(ui, &mut st.console, &st.theme),
            Tab::Attributes => match st.open.as_mut() {
                Some(o) => attributes::ui(ui, &mut st.attributes, Some(&mut o.map), Some(&o.refs), &st.theme),
                None => attributes::ui(ui, &mut st.attributes, None, None, &st.theme),
            },
            Tab::Material => material::ui(ui, &mut st.material, st.open.as_mut().map(|o| &mut o.map), st.textures.as_ref(), &st.theme),
        }
    }

    fn context_menu(&mut self, ui: &mut egui::Ui, tab: &mut Tab, _path: NodePath) {
        match self.os_window {
            None => {
                let r = ui.add_enabled(
                    self.multi_viewport,
                    egui::Button::new(format!("{} In eigenes OS-Fenster lösen", icons::ARROW_SQUARE_OUT)),
                );
                let r = if self.multi_viewport { r } else { r.on_disabled_hover_text("Backend unterstützt keine Multi-Viewports") };
                if r.clicked() {
                    self.requests.push(PanelRequest::PopOut(*tab));
                    ui.close();
                }
            }
            Some(id) => {
                if ui.button(format!("{} Fenster wieder andocken", icons::ARROW_SQUARE_IN)).clicked() {
                    self.requests.push(PanelRequest::Redock(id));
                    ui.close();
                }
            }
        }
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
