//! Die App-Shell: Menüleiste, Dock-Bereich, OS-Fenster, Statusleiste, Persistenz.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use egui_dock::DockArea;
use egui_phosphor::regular as icons;
use scene::{MapDocument, SaveOptions, SceneError};

use crate::actions;
use crate::camera::{step_speed, EditorCamera, NavScheme, NavSettings};
use crate::config::{config_path, AppConfig, TEXTURE_SIZES};
use crate::keybinds::{Command, Gesture, Keybinds};
use crate::loader::{LoadJob, LoadedMap};
use crate::logging::LogBuffer;
use crate::panels::{console::ConsoleState, viewport::ViewportState, EditorTabViewer, ObjectEdit, OpenMap, PanelRequest, PanelState};
use crate::references::RefLibrary;
use crate::render_sync::RenderSync;
use crate::settings::{self, Settings, SettingsWindow};
use crate::textures::TextureManager;
use crate::viewport_render::{self, ViewportResources};
use crate::workspace::{Preset, Tab, WorkspaceLayout};
use crate::APP_NAME;

/// Aktion, die nach der Rückfrage "Ungespeicherte Änderungen" ausgeführt wird.
#[derive(Clone, Debug, PartialEq)]
pub enum PendingAction {
    /// Neue, leere Map.
    New,
    /// Datei öffnen (`None` = Dateidialog).
    Open(Option<PathBuf>),
    /// Programm beenden.
    Close,
}

/// Titelleiste: `Better GE – datei.i3d*`.
pub fn window_title(path: Option<&Path>, modified: bool) -> String {
    match path {
        Some(p) => format!(
            "{APP_NAME} – {}{}",
            p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
            if modified { "*" } else { "" }
        ),
        None => APP_NAME.to_string(),
    }
}

/// Bildrate über ein gleitendes 1-s-Fenster.
#[derive(Default)]
pub struct FpsCounter {
    times: VecDeque<f64>,
}

impl FpsCounter {
    pub fn tick(&mut self, now: f64) {
        self.times.push_back(now);
        while self.times.front().is_some_and(|&t| now - t > 1.0) {
            self.times.pop_front();
        }
    }

    /// `None`, wenn zu wenige Frames (reaktiver Leerlauf).
    pub fn fps(&self, now: f64) -> Option<f32> {
        let recent = self.times.iter().filter(|&&t| now - t <= 1.0).count();
        if recent < 3 {
            return None;
        }
        let span = now - *self.times.iter().find(|&&t| now - t <= 1.0)?;
        (span > 0.0).then(|| ((recent - 1) as f64 / span) as f32)
    }
}

/// Benchmark (`--bench`): misst Frame-Zeiten über eine feste Dauer und beendet danach das Programm.
pub struct Bench {
    pub duration: f64,
    start: Option<f64>,
    frames: Vec<f64>,
}

impl Bench {
    pub fn new(duration: f32) -> Self {
        Self { duration: duration as f64, start: None, frames: Vec::new() }
    }

    /// Frame-Zeitpunkt eintragen; `Some(Bericht)`, wenn die Dauer erreicht ist.
    pub fn tick(&mut self, now: f64) -> Option<String> {
        let start = *self.start.get_or_insert(now);
        self.frames.push(now);
        if now - start < self.duration || self.frames.len() < 3 {
            return None;
        }
        let mut dt: Vec<f64> = self.frames.windows(2).map(|w| (w[1] - w[0]) * 1e3).collect();
        dt.sort_by(|a, b| a.total_cmp(b));
        let n = dt.len();
        let avg = (now - start) / n as f64;
        Some(format!(
            "Benchmark: {:.1} FPS (Ø {:.2} ms, Median {:.2} ms, 95 % {:.2} ms) über {n} Frames",
            1e3 / (avg * 1e3),
            avg * 1e3,
            dt[n / 2],
            dt[(n * 95 / 100).min(n - 1)]
        ))
    }
}

pub struct BetterGeApp {
    config: AppConfig,
    layout: WorkspaceLayout,
    panels: PanelState,
    requests: Vec<PanelRequest>,
    fps: FpsCounter,
    multi_viewport: bool,
    /// Startgeometrie der OS-Fenster (Builder bleibt stabil, damit egui nicht gegen den Nutzer ankämpft).
    os_spawn: HashMap<u64, egui::ViewportBuilder>,
    save_dialog: Option<String>,
    settings_window: Option<SettingsWindow>,
    show_controls_help: bool,
    show_about: bool,
    scripts: crate::scripts::ScriptList,
    load_job: Option<LoadJob>,
    /// Rückfrage wegen ungespeicherter Änderungen.
    confirm: Option<PendingAction>,
    /// Schließen wurde bestätigt (kein erneutes Nachfragen).
    allow_close: bool,
    error_dialog: Option<String>,
    title: String,
    wgpu_ok: bool,
    vertex_check: crate::vertex_check::Validation,
    /// Instanzen beim nächsten Sync komplett hochladen (nach Neu-Extraktion außerhalb von sync_render).
    force_instance_upload: bool,
    /// terrainDecal-Projektionen neu aufbauen (Darstellungsoption geändert).
    decals_dirty: bool,
    /// Kamera aus der Kommandozeile (wird nach dem ersten Laden statt `persp` gesetzt).
    start_camera: Option<[f32; 5]>,
    active_camera: crate::active_camera::ActiveCamera,
    /// `--bench`: läuft, sobald die Map (inkl. Texturen) geladen ist.
    bench: Option<Bench>,
    /// Materialtabelle beim nächsten Sync neu an den Renderer geben.
    materials_dirty: bool,
    render_state: Option<eframe::egui_wgpu::RenderState>,
    /// `--select`: nach dem ersten Laden auswählen.
    start_select: Option<String>,
    /// Ladebeginn der Map (für die Gesamtzeit inkl. Referenzen).
    load_started: Option<std::time::Instant>,
    /// egui-Kontext zum Aufwecken aus Lade-Threads.
    render_ctx: Option<egui::Context>,
    refs_reported: bool,
    /// „Neu“ bestätigt: leere Map im nächsten Frame einsetzen (braucht den wgpu-Zustand des Frames).
    new_map_pending: bool,
}

impl BetterGeApp {
    pub fn new(cc: &eframe::CreationContext<'_>, logs: LogBuffer, config: AppConfig, cli: crate::CliArgs) -> Self {
        let crate::CliArgs { map: open, camera: start_camera, bench, select, .. } = cli;
        let ctx = &cc.egui_ctx;
        logs.set_repaint_context(ctx.clone());

        let mut fonts = egui::FontDefinitions::default();
        egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
        ctx.set_fonts(fonts);
        config.theme().apply(ctx);

        let mut supports_wireframe = false;
        let mut textures = None;
        let has_wgpu = match cc.wgpu_render_state.as_ref() {
            Some(rs) => {
                let res = ViewportResources::new(rs);
                supports_wireframe = res.scene.supports_wireframe();
                let c = ctx.clone();
                textures = Some(TextureManager::new(res.scene.texture_caps(), config.texture_max_size, std::sync::Arc::new(move || c.request_repaint())));
                rs.renderer.write().callback_resources.insert(res);
                let info = rs.adapter.get_info();
                tracing::info!("GPU: {} ({:?}), Ausgabeformat {:?}", info.name, info.backend, rs.target_format);
                true
            }
            None => {
                tracing::error!("Kein wgpu-Renderer verfügbar – Viewport deaktiviert");
                false
            }
        };

        let multi_viewport = !ctx.embed_viewports();
        let layout = config
            .current_layout
            .clone()
            .unwrap_or_else(|| Self::layout_by_name(&config, &config.active_workspace).unwrap_or_else(|| Preset::Map.layout()));

        let panels = PanelState {
            theme: config.theme(),
            open: None,
            scenegraph: Default::default(),
            object_clipboard: None,
            attributes: Default::default(),
            material: Default::default(),
            textures,
            console: ConsoleState::new(logs),
            viewport: ViewportState {
                camera: EditorCamera::default(),
                nav: NavSettings { scheme: config.nav_scheme, speed: config.nav_speed, ..Default::default() },
                render_settings: render::RenderSettings {
                    show_grid: config.show_grid,
                    show_axes: config.show_axes,
                    wireframe: config.wireframe && supports_wireframe,
                    selection_style: config.selection_display.style(),
                    selection_color: crate::config::selection_color_vec(config.selection_color),
                    use_view_distance: config.use_view_distance,
                    textures: config.textures,
                    normal_maps: config.normal_maps,
                    normal_map_directx: config.normal_map_directx,
                    terrain_textures: config.terrain_textures,
                    show_foliage: config.show_foliage,
                    foliage_distance: config.foliage_distance.clamp(0.1, 4.0),
                    ground_detail: config.ground_detail,
                    ground_parallax: config.ground_parallax.clamp(0.0, 3.0),
                    plow_share: config.plow_share,
                    shadows: render::ShadowSettings {
                        enabled: config.shadows,
                        resolution: config.shadow_resolution.clamp(512, 8192),
                        distance: config.shadow_distance.clamp(50.0, 2000.0),
                        foliage: config.shadow_foliage,
                    },
                    ..Default::default()
                },
                has_wgpu,
                stats: Default::default(),
                last_outcome: Default::default(),
                navigating: false,
                show_polycount: config.show_polycount,
                supports_wireframe,
                loading: None,
                last_pick_ms: None,
                gizmo: config.gizmo,
                gizmo_drag: None,
                splines: Default::default(),
                placing: false,
                blender_transforms: config.blender_transforms,
                blender_z_up_keys: config.blender_z_up_keys,
                transform_guides: config.transform_guides,
                modal_transform: None,
                modal_click: None,
                modal_seen: false,
                gizmo_hover: None,
                settings_changed: false,
                fields: crate::field_overlay::FieldViewState::new(),
            },
            field_toolkit: Default::default(),
        };
        tracing::info!("{APP_NAME} gestartet – Workspace \"{}\"", config.active_workspace);

        let mut app = Self {
            config,
            layout,
            panels,
            requests: Vec::new(),
            fps: FpsCounter::default(),
            multi_viewport,
            os_spawn: HashMap::new(),
            save_dialog: None,
            settings_window: None,
            show_controls_help: false,
            show_about: false,
            scripts: crate::scripts::ScriptList::default(),
            load_job: None,
            confirm: None,
            allow_close: false,
            error_dialog: None,
            title: String::new(),
            wgpu_ok: has_wgpu,
            vertex_check: Default::default(),
            force_instance_upload: false,
            decals_dirty: false,
            start_camera,
            active_camera: Default::default(),
            bench: bench.map(Bench::new),
            materials_dirty: false,
            render_state: cc.wgpu_render_state.clone(),
            start_select: select,
            load_started: None,
            refs_reported: false,
            render_ctx: Some(ctx.clone()),
            new_map_pending: false,
        };
        if let Some(p) = open {
            app.start_load(ctx, p);
        }
        app
    }

    fn layout_by_name(config: &AppConfig, name: &str) -> Option<WorkspaceLayout> {
        Preset::ALL
            .iter()
            .find(|p| p.name() == name)
            .map(|p| p.layout())
            .or_else(|| config.saved_workspaces.get(name).cloned())
    }

    fn switch_workspace(&mut self, name: &str) {
        if let Some(l) = Self::layout_by_name(&self.config, name) {
            self.layout = l;
            self.os_spawn.clear();
            self.config.active_workspace = name.to_string();
            tracing::info!(success = true, "Workspace \"{name}\" geladen");
            self.persist();
        }
    }

    /// Überträgt den Laufzeitzustand in die Konfiguration.
    fn sync_config(&mut self) {
        let v = &self.panels.viewport;
        self.config.nav_scheme = v.nav.scheme;
        self.config.nav_speed = v.nav.speed;
        self.config.blender_transforms = v.blender_transforms;
        self.config.blender_z_up_keys = v.blender_z_up_keys;
        self.config.transform_guides = v.transform_guides;
        self.config.camera = v.camera;
        self.config.show_grid = v.render_settings.show_grid;
        self.config.show_axes = v.render_settings.show_axes;
        self.config.show_polycount = v.show_polycount;
        self.config.wireframe = v.render_settings.wireframe;
        self.config.use_view_distance = v.render_settings.use_view_distance;
        self.config.textures = v.render_settings.textures;
        self.config.normal_maps = v.render_settings.normal_maps;
        self.config.normal_map_directx = v.render_settings.normal_map_directx;
        self.config.terrain_textures = v.render_settings.terrain_textures;
        self.config.show_foliage = v.render_settings.show_foliage;
        self.config.foliage_distance = v.render_settings.foliage_distance;
        self.config.ground_detail = v.render_settings.ground_detail;
        self.config.ground_parallax = v.render_settings.ground_parallax;
        self.config.plow_share = v.render_settings.plow_share;
        self.config.shadows = v.render_settings.shadows.enabled;
        self.config.shadow_resolution = v.render_settings.shadows.resolution;
        self.config.shadow_distance = v.render_settings.shadows.distance;
        self.config.shadow_foliage = v.render_settings.shadows.foliage;
        self.config.gizmo = v.gizmo;
        self.config.current_layout = Some(self.layout.clone());
    }

    fn persist(&mut self) -> bool {
        self.sync_config();
        match self.config.save() {
            Ok(()) => true,
            Err(error) => {
                tracing::error!("Einstellungen konnten nicht gespeichert werden: {error}");
                false
            }
        }
    }

    // ------------------------------------------------------------------ Menü

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("Datei", |ui| self.file_menu(ui));
            ui.menu_button("Bearbeiten", |ui| self.edit_menu(ui));
            ui.menu_button("Einfügen", |ui| self.insert_menu(ui));
            ui.menu_button("Ansicht", |ui| self.view_menu(ui));
            ui.menu_button("Skripte", |ui| self.scripts_menu(ui));
            ui.menu_button("Fenster", |ui| self.window_menu(ui));
            ui.menu_button("Hilfe", |ui| {
                if ui.button(format!("{} Steuerung", icons::MOUSE)).clicked() {
                    self.show_controls_help = true;
                    ui.close();
                }
                if ui.button(format!("{} Konfigurationsdatei anzeigen", icons::FILE)).clicked() {
                    match config_path() {
                        Some(p) => tracing::info!("Konfiguration: {}", p.display()),
                        None => tracing::warn!("Kein Konfigurationsverzeichnis"),
                    }
                    ui.close();
                }
                ui.separator();
                if ui.button(format!("{} Über {APP_NAME}", icons::INFO)).clicked() {
                    self.show_about = true;
                    ui.close();
                }
            });
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let open = self.panels.open.as_ref();
        let tctx = crate::toolbar::ToolbarContext {
            loading: self.load_job.is_some(),
            has_map: open.is_some(),
            undo: open.and_then(|o| o.map.undo_label()).map(str::to_string),
            redo: open.and_then(|o| o.map.redo_label()).map(str::to_string),
            gizmo: self.panels.viewport.gizmo,
        };
        let Some(item) = crate::toolbar::show(ui, &self.config.toolbar.items, &tctx, &self.config.keybinds) else { return };
        use crate::toolbar::ToolbarItem as T;
        match item {
            T::New => self.request(ui.ctx(), PendingAction::New),
            T::Open => self.request(ui.ctx(), PendingAction::Open(None)),
            T::Save => {
                self.save(false);
            }
            T::SaveAs => {
                self.save(true);
            }
            T::Undo => self.undo_redo(true),
            T::Redo => self.undo_redo(false),
            item => {
                if crate::toolbar::apply_gizmo(item, &mut self.panels.viewport.gizmo) {
                    self.persist();
                }
            }
        }
    }

    fn file_menu(&mut self, ui: &mut egui::Ui) {
        let loading = self.load_job.is_some();
        let has_map = self.panels.open.is_some();
        if ui.add_enabled(!loading, egui::Button::new(format!("{} Neu", icons::FILE_PLUS)).shortcut_text(self.config.keybinds.text(Command::New))).clicked() {
            ui.close();
            self.request(ui.ctx(), PendingAction::New);
        }
        if ui.add_enabled(!loading, egui::Button::new(format!("{} Öffnen…", icons::FOLDER_OPEN)).shortcut_text(self.config.keybinds.text(Command::Open))).clicked() {
            ui.close();
            self.request(ui.ctx(), PendingAction::Open(None));
        }
        ui.add_enabled_ui(!loading && !self.config.recent_files.is_empty(), |ui| {
            ui.menu_button(format!("{} Zuletzt geöffnet", icons::CLOCK_COUNTER_CLOCKWISE), |ui| {
                for p in self.config.recent_files.clone() {
                    let exists = p.exists();
                    let r = ui.add_enabled(exists, egui::Button::new(p.display().to_string()));
                    if r.clicked() {
                        ui.close();
                        self.request(ui.ctx(), PendingAction::Open(Some(p.clone())));
                    }
                }
                ui.separator();
                if ui.button("Liste leeren").clicked() {
                    self.config.recent_files.clear();
                    self.persist();
                    ui.close();
                }
            });
        });
        ui.separator();
        if ui.add_enabled(has_map && !loading, egui::Button::new(format!("{} Speichern", icons::FLOPPY_DISK)).shortcut_text(self.config.keybinds.text(Command::Save))).clicked() {
            ui.close();
            self.save(false);
        }
        if ui
            .add_enabled(has_map && !loading, egui::Button::new(format!("{} Speichern unter…", icons::FLOPPY_DISK_BACK)).shortcut_text(self.config.keybinds.text(Command::SaveAs)))
            .clicked()
        {
            ui.close();
            self.save(true);
        }
        ui.separator();
        if ui.button(format!("{} Beenden", icons::SIGN_OUT)).clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Menü „Einfügen“ (wie GE „Create“): alles am Ursprung, oberste Szenenebene, ein Undo-Schritt.
    fn insert_menu(&mut self, ui: &mut egui::Ui) {
        use scene::{InsertKind, Primitive};
        let has_map = self.panels.open.is_some();
        let mut pick = None;
        let unsupported = |ui: &mut egui::Ui, label: &str| {
            ui.add_enabled(false, egui::Button::new(label)).on_disabled_hover_text("Noch nicht unterstützt");
        };
        for kind in [InsertKind::TransformGroup, InsertKind::Light, InsertKind::Camera, InsertKind::AudioSource, InsertKind::Spline] {
            if ui.add_enabled(has_map, egui::Button::new(kind.label())).clicked() {
                pick = Some(kind);
            }
        }
        unsupported(ui, "Spline Oberfläche");
        unsupported(ui, "Navigations Mesh…");
        if ui.add_enabled(has_map, egui::Button::new(InsertKind::Note.label())).clicked() {
            pick = Some(InsertKind::Note);
        }
        unsupported(ui, "PP Höhenmanipulator");
        ui.add_enabled_ui(has_map, |ui| {
            ui.menu_button("Geometrische Körper", |ui| {
                for p in Primitive::ALL {
                    if ui.button(p.label()).clicked() {
                        pick = Some(InsertKind::Primitive(p));
                    }
                }
            });
        });
        if let Some(kind) = pick {
            ui.close();
            self.insert_object(kind);
        }
    }

    fn insert_object(&mut self, kind: scene::InsertKind) {
        let Some(o) = self.panels.open.as_mut() else { return };
        match o.map.insert_object(kind) {
            Ok(_) => tracing::info!(success = true, "{} am Ursprung eingefügt", kind.label()),
            Err(e) => tracing::error!("{} einfügen: {e}", kind.label()),
        }
    }

    fn edit_menu(&mut self, ui: &mut egui::Ui) {
        let open = self.panels.open.as_mut();
        let (undo, redo, has_sel) = match &open {
            Some(o) => (o.map.undo_label().map(str::to_string), o.map.redo_label().map(str::to_string), !o.map.selection.is_empty()),
            None => (None, None, false),
        };
        let undo_text = match &undo {
            Some(l) => format!("{} Rückgängig: {l}", icons::ARROW_U_UP_LEFT),
            None => format!("{} Rückgängig", icons::ARROW_U_UP_LEFT),
        };
        if ui.add_enabled(undo.is_some(), egui::Button::new(undo_text).shortcut_text(self.config.keybinds.text(Command::Undo))).clicked() {
            self.undo_redo(true);
            ui.close();
        }
        let redo_text = match &redo {
            Some(l) => format!("{} Wiederholen: {l}", icons::ARROW_U_UP_RIGHT),
            None => format!("{} Wiederholen", icons::ARROW_U_UP_RIGHT),
        };
        let redo_keys = format!("{} / {}", self.config.keybinds.text(Command::Redo), self.config.keybinds.text(Command::RedoAlternate));
        if ui.add_enabled(redo.is_some(), egui::Button::new(redo_text).shortcut_text(redo_keys)).clicked() {
            self.undo_redo(false);
            ui.close();
        }
        ui.separator();
        let has_nodes = self.panels.open.as_ref().is_some_and(|o| o.map.selection.nodes().iter().any(|&n| o.map.is_node(n)));
        for (enabled, edit, caption) in [
            (has_nodes, ObjectEdit::Duplicate, "Duplizieren"),
            (has_nodes, ObjectEdit::Copy, "Kopieren"),
            (self.panels.object_clipboard.is_some(), ObjectEdit::Paste, "Einfügen"),
        ] {
            if ui.add_enabled(enabled, egui::Button::new(caption).shortcut_text(self.config.keybinds.text(edit.into()))).clicked() {
                self.panels.edit_objects(ui.ctx(), edit);
                ui.close();
            }
        }
        ui.separator();
        if let Some(open) = &mut self.panels.open {
            if ui.button(format!("{} Kamera aus aktueller Ansicht erstellen", icons::VIDEO_CAMERA)).clicked() {
                if let Err(e) = create_camera(&mut open.map, self.panels.viewport.camera) {
                    tracing::error!("Kamera erstellen: {e}");
                }
                ui.close();
            }
        }
        if ui.add_enabled(has_sel, egui::Button::new(format!("{} Löschen", icons::TRASH)).shortcut_text(self.config.keybinds.text(Command::Delete))).clicked() {
            self.delete_selection();
            ui.close();
        }
        if ui.add_enabled(has_sel, egui::Button::new(format!("{} Umbenennen", icons::PENCIL_SIMPLE)).shortcut_text(self.config.keybinds.text(Command::Rename))).clicked() {
            self.panels.scenegraph.request_rename = true;
            ui.close();
        }
        if ui.add_enabled(has_sel, egui::Button::new(format!("{} Auswahl fokussieren", icons::CROSSHAIR)).shortcut_text(self.config.keybinds.text(Command::Focus))).clicked() {
            self.focus_selection();
            ui.close();
        }
        if ui.add_enabled(has_sel, egui::Button::new(format!("{} An Klickposition setzen", icons::MAP_PIN)).shortcut_text(self.config.keybinds.text(Command::PlaceAtClick))).clicked() {
            self.panels.viewport.placing = true;
            ui.close();
        }
        ui.separator();
        if ui.button(format!("{} Einstellungen…", icons::GEAR)).clicked() {
            self.sync_config();
            self.settings_window = Some(SettingsWindow::new(&self.config));
            ui.close();
        }
    }

    fn view_menu(&mut self, ui: &mut egui::Ui) {
        let v = &mut self.panels.viewport;
        let keys = &self.config.keybinds;
        ui.label(RichText::new("Kamerasteuerung").weak());
        let mut changed = false;
        changed |= ui
            .radio_value(&mut v.nav.scheme, NavScheme::Giants, format!("GIANTS (RMB + {}, Rad = vor/zurück)", keys.flight_keys()))
            .changed();
        changed |= ui
            .radio_value(&mut v.nav.scheme, NavScheme::Blender, format!("Blender (MMB Orbit, {}+MMB Pan, Rad = Zoom)", keys.modifier(Gesture::Pan).label()))
            .changed();
        ui.separator();
        changed |= ui.checkbox(&mut v.render_settings.show_grid, "Bodengitter").changed();
        changed |= ui.checkbox(&mut v.render_settings.show_axes, "Achsen").changed();
        changed |= ui.checkbox(&mut v.render_settings.show_terrain, "Terrain").changed();
        changed |= ui.add_enabled(v.supports_wireframe, egui::Checkbox::new(&mut v.render_settings.wireframe, "Wireframe")).changed();
        changed |= ui.checkbox(&mut v.show_polycount, "Polyanzahl").changed();
        changed |= ui.checkbox(&mut v.render_settings.use_view_distance, "Sichtweite beachten (clipDistance)").changed();
        if ui
            .checkbox(&mut self.config.hide_decal_meshes, "terrainDecal: nur Projektion bei renderedInViewports=false")
            .on_hover_text(
                "terrainDecal-Shapes werden aufs Terrain projiziert. Mit renderedInViewports=\"false\" wird das Mesh selbst \
                 nicht gezeichnet [H]; aus = Mesh zusätzlich zeichnen. nonRenderable-Decals zeigen immer nur die Projektion.",
            )
            .changed()
        {
            self.decals_dirty = true;
            changed = true;
        }
        if ui.checkbox(&mut self.config.continuous_repaint, "Kontinuierlich rendern (Benchmark)").changed() {
            changed = true;
        }
        ui.separator();
        changed |= gizmo_menu(ui, &mut self.panels.viewport.gizmo, keys);
        let v = &mut self.panels.viewport;
        ui.separator();
        ui.label(RichText::new("Materialien").weak());
        changed |= ui.checkbox(&mut v.render_settings.textures, "Texturen").changed();
        changed |= ui.checkbox(&mut v.render_settings.normal_maps, "Normal Maps").changed();
        changed |= ui
            .checkbox(&mut v.render_settings.normal_map_directx, "Normal Maps als DirectX (Y−) lesen")
            .on_hover_text("Standard: OpenGL-Konvention (Y+), an den mapUS-Normal-Maps plausibilisiert [H].")
            .changed();
        ui.separator();
        ui.label(RichText::new("Terrain").weak());
        changed |= ui
            .checkbox(&mut v.render_settings.terrain_textures, "Terrain-Texturen")
            .on_hover_text("Textur-Layer (Weight-Maps) mit Höhen-Blending; aus = einfarbiges Terrain.")
            .changed();
        changed |= ui
            .checkbox(&mut v.render_settings.ground_detail, "Feldboden")
            .on_hover_text("Feldzustände aus der Ground-Density-Map (terrainDetail: gegrubbert, gepflügt, gesät, Dünger …) mit den OverlayLayer-Texturen.")
            .changed();
        changed |= ui
            .add(egui::Slider::new(&mut v.render_settings.ground_parallax, 0.0..=3.0).text("Bodenrelief").step_by(0.05))
            .on_hover_text(format!(
                "Höhe von Dämmen, Furchen, Schollen, Felsen und Wurzeln; 0 = flach, 1 = wie definiert (displacementMaxHeight). Bis zur Sichtweite des DisplacementLayer (mapUS 25 m) echte Geometrie aus den Displacement Maps (Grund-Layer und Feldboden, wirft Schatten), beim Feldboden danach Parallax aus den Height Maps bis {:.0} m.",
                render::GROUND_PARALLAX_DISTANCE
            ))
            .changed();
        changed |= ui
            .add_enabled(v.render_settings.ground_detail, egui::Checkbox::new(&mut v.render_settings.plow_share, "Pflugschar auf gepflügten Feldern"))
            .on_hover_text("customLayer von „plowed“ (plowShare) einblenden. Im Spiel erscheint er nur dort, wo der Pflug gerade gefahren ist (Laufzeit-Flag); der GIANTS Editor hat diese Daten nicht.")
            .changed();
        let names: Vec<String> =
            self.panels.open.as_ref().and_then(|o| o.terrain_tex.layers.as_ref()).map(|l| l.layers.iter().map(|x| x.name.clone()).collect()).unwrap_or_default();
        let auto = self.panels.open.as_ref().map(|o| o.terrain_tex.fallback_index("")).and_then(|i| names.get(i).cloned());
        let current = if self.config.terrain_fallback_layer.is_empty() {
            format!("automatisch ({})", auto.as_deref().unwrap_or("–"))
        } else {
            self.config.terrain_fallback_layer.clone()
        };
        ui.menu_button(format!("Standard-Layer ohne Gewicht: {current}"), |ui| {
            ui.label(RichText::new("Für Terrain-Texel, an denen alle Weight-Maps 0 sind.").weak());
            if ui.radio(self.config.terrain_fallback_layer.is_empty(), format!("automatisch ({})", auto.as_deref().unwrap_or("–"))).clicked() {
                self.config.terrain_fallback_layer.clear();
                changed = true;
                ui.close();
            }
            egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                for n in &names {
                    if ui.radio(&self.config.terrain_fallback_layer == n, n).clicked() {
                        self.config.terrain_fallback_layer = n.clone();
                        changed = true;
                        ui.close();
                    }
                }
            });
        });
        ui.separator();
        ui.label(RichText::new("Schatten").weak());
        let v = &mut self.panels.viewport;
        let sh = &mut v.render_settings.shadows;
        changed |= ui
            .checkbox(&mut sh.enabled, "Sonnenschatten")
            .on_hover_text("Cascaded Shadow Maps (4 Kaskaden) der Sonne der Szene (<Light type=\"directional\">).")
            .changed();
        ui.add_enabled_ui(sh.enabled, |ui| {
            ui.menu_button(format!("Qualität: {} px, {:.0} m", sh.resolution, sh.distance), |ui| {
                for (label, res, dist) in [("Niedrig", 1024u32, 250.0f32), ("Mittel", 2048, 400.0), ("Hoch", 4096, 600.0), ("Sehr hoch", 4096, 1000.0)] {
                    if ui.radio(sh.resolution == res && sh.distance == dist, format!("{label} ({res} px, {dist:.0} m)")).clicked() {
                        sh.resolution = res;
                        sh.distance = dist;
                        changed = true;
                        ui.close();
                    }
                }
            });
            changed |= ui
                .add(egui::Slider::new(&mut sh.distance, 100.0..=1500.0).text("Schattendistanz (m)").step_by(10.0))
                .changed();
            changed |= ui
                .checkbox(&mut sh.foliage, "Foliage wirft Schatten")
                .on_hover_text("Gras/Feldfrüchte in den beiden nahen Kaskaden (kostet Leistung).")
                .changed();
        });
        ui.separator();
        ui.label(RichText::new("Foliage").weak());
        changed |= ui
            .checkbox(&mut v.render_settings.show_foliage, "Foliage")
            .on_hover_text("Gras, Feldfrüchte, Bodenbewuchs und Steine aus den Density Maps (FoliageSystem) im Kamera-Umkreis.")
            .changed();
        changed |= ui
            .add(egui::Slider::new(&mut v.render_settings.foliage_distance, 0.25..=3.0).text("Sichtweiten-Faktor").step_by(0.05))
            .on_hover_text("Multipliziert die viewDistance der Foliage-XMLs (1 = wie im Spiel).")
            .changed();
        ui.menu_button("Placeable-Vorschau", |ui| {
            let weather = &mut v.render_settings.weather;
            for (i, label) in ["Wind", "Schnee", "Nässe"].iter().enumerate() {
                changed |= ui.add(egui::Slider::new(&mut weather[i], 0.0..=1.0).text(*label)).changed();
            }
            ui.label("Diagnose");
            for (i, label) in ["Aus", "Moosmaske", "Terrainmaske", "Vorheriges Bild der Animationstextur"].iter().enumerate() {
                changed |= ui.radio_value(&mut weather[3], i as f32, *label).changed();
            }
        });
        let max_size = self.config.texture_max_size;
        ui.menu_button(format!("Max. Texturgröße: {max_size} px"), |ui| {
            for s in TEXTURE_SIZES {
                if ui.radio(max_size == s, format!("{s} px")).clicked() {
                    self.config.texture_max_size = s;
                    self.reload_textures(Some(s));
                    changed = true;
                    ui.close();
                }
            }
        });
        if ui.button(format!("{} Texturen und Shader neu laden", icons::ARROW_CLOCKWISE)).clicked() {
            self.reload_textures(None);
            changed = true;
            ui.close();
        }
        ui.separator();
        let v = &mut self.panels.viewport;
        if ui.button(format!("{} Kamera zurücksetzen", icons::CROSSHAIR)).clicked() {
            v.camera = EditorCamera::default();
            ui.close();
        }
        let persp = self.panels.open.as_ref().and_then(|o| o.map.persp_camera());
        if ui.add_enabled(persp.is_some(), egui::Button::new(format!("{} Kamera auf persp setzen", icons::VIDEO_CAMERA))).clicked() {
            if let (Some(n), Some(open)) = (persp, &mut self.panels.open) {
                open.map.selection.set([n]);
            }
            ui.close();
        }
        if changed {
            self.persist();
        }
    }

    /// Menü „Skripte“: eingebaute Skripte + Skriptordner; ein Lauf = ein Undo-Schritt.
    fn scripts_menu(&mut self, ui: &mut egui::Ui) {
        let has_map = self.panels.open.is_some();
        let scripts = self.scripts.get().to_vec();
        if scripts.is_empty() {
            ui.label(RichText::new("Keine Skripte gefunden").weak());
        }
        for script in scripts {
            let mut b = egui::Button::new(&script.name);
            if !script.is_builtin() {
                b = b.right_text(RichText::new(icons::FILE).weak());
            }
            let mut r = ui.add_enabled(has_map, b);
            if !script.description.is_empty() {
                r = r.on_hover_text(&script.description);
            }
            if r.clicked() {
                ui.close();
                self.run_script(&script);
            }
        }
        ui.separator();
        if ui.button(format!("{} Skriptordner öffnen", icons::FOLDER_OPEN)).clicked() {
            match crate::scripts::open_user_dir() {
                Ok(dir) => tracing::info!("Skriptordner: {}", dir.display()),
                Err(e) => tracing::error!("Skriptordner: {e}"),
            }
            ui.close();
        }
    }

    fn run_script(&mut self, script: &scripting::Script) {
        let Some(o) = self.panels.open.as_mut() else { return };
        let terrain = o.terrain.clone();
        let height = move |x: f32, z: f32| terrain.as_deref().and_then(|t| t.height_at_world(x, z));
        let has_terrain = o.terrain.is_some();
        let ctx = scripting::Context { map: &mut o.map, terrain_height: has_terrain.then_some(&height as &dyn Fn(f32, f32) -> Option<f32>) };
        match scripting::run(script, ctx) {
            Ok(out) => {
                for l in &out.lines {
                    tracing::info!("[{}] {l}", script.name);
                }
                tracing::info!(success = true, "Skript „{}“ ausgeführt", script.name);
            }
            Err(e) => {
                for l in &e.lines {
                    tracing::info!("[{}] {l}", script.name);
                }
                tracing::error!("Skript „{}“ fehlgeschlagen (rückgängig gemacht): {}", script.name, e.message);
            }
        }
    }

    fn window_menu(&mut self, ui: &mut egui::Ui) {
        for tab in Tab::MENU {
            let mut open = self.layout.is_open(tab);
            if ui.checkbox(&mut open, tab.label()).changed() {
                self.layout.toggle(tab);
            }
        }
        ui.separator();
        ui.label(RichText::new("Workspace").weak());
        let active = self.config.active_workspace.clone();
        for p in Preset::ALL {
            if ui.selectable_label(active == p.name(), format!("{} {}", icons::LAYOUT, p.name())).clicked() {
                self.switch_workspace(p.name());
                ui.close();
            }
        }
        let names: Vec<String> = self.config.saved_workspaces.keys().cloned().collect();
        if !names.is_empty() {
            ui.separator();
            for name in names {
                let r = ui.selectable_label(active == name, format!("{} {name}", icons::SQUARES_FOUR));
                if r.clicked() {
                    self.switch_workspace(&name);
                    ui.close();
                }
                r.context_menu(|ui| {
                    if ui.button(format!("{} Löschen", icons::TRASH)).clicked() {
                        self.config.saved_workspaces.remove(&name);
                        if self.persist() {
                            tracing::info!(success = true, "Workspace \"{name}\" gelöscht");
                        }
                        ui.close();
                    }
                });
            }
        }
        ui.separator();
        if ui.button(format!("{} Aktuelles Layout speichern unter…", icons::FLOPPY_DISK)).clicked() {
            let suggestion = if Preset::ALL.iter().any(|p| p.name() == active) { String::new() } else { active.clone() };
            self.save_dialog = Some(suggestion);
            ui.close();
        }
        if ui.button(format!("{} Layout zurücksetzen", icons::ARROW_COUNTER_CLOCKWISE)).clicked() {
            self.switch_workspace(&active);
            ui.close();
        }
        if ui.add_enabled(!self.layout.os_windows.is_empty(), egui::Button::new(format!("{} Alle OS-Fenster andocken", icons::ARROW_SQUARE_IN))).clicked() {
            let ids: Vec<u64> = self.layout.os_windows.iter().map(|w| w.id).collect();
            for id in ids {
                self.layout.redock(id);
            }
            ui.close();
        }
    }

    // ------------------------------------------------------------------ Statusleiste

    fn status_bar(&mut self, ui: &mut egui::Ui, now: f64) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let fps = match self.fps.fps(now) {
                Some(f) => format!("{f:.0} FPS"),
                None => "– FPS (reaktiv)".to_string(),
            };
            ui.label(RichText::new(fps).monospace())
                .on_hover_text("Es wird nur bei Eingaben/Kamerabewegung neu gezeichnet (Ansicht → Kontinuierlich rendern).");
            ui.separator();
            let fol = self.panels.viewport.stats.foliage;
            if self.panels.viewport.render_settings.show_foliage && fol.generated > 0 {
                ui.label(RichText::new(format!("Foliage {:.0}k", fol.visible as f64 / 1e3)).monospace())
                    .on_hover_text(format!("{} gezeichnete / {} erzeugte Foliage-Instanzen in {} Zellen", fol.visible, fol.generated, fol.cells));
                ui.separator();
            }
            let nav = &mut self.panels.viewport.nav;
            let mut changed = false;
            if ui.button(icons::PLUS).on_hover_text("Schneller").clicked() {
                nav.speed = step_speed(nav.speed, true);
                changed = true;
            }
            if ui.button(icons::MINUS).on_hover_text("Langsamer").clicked() {
                nav.speed = step_speed(nav.speed, false);
                changed = true;
            }
            ui.label(format!("Nav. Geschwindigkeit {}", fmt_speed(nav.speed)));
            ui.separator();
            ui.label(RichText::new(format!("{} {}", icons::MOUSE, nav.scheme.label())).weak());
            if let (Some(open), Some(node)) = (&mut self.panels.open, self.active_camera.node()) {
                if open.map.is_node(node) {
                    ui.separator();
                    if ui.button(format!("{} {}", icons::VIDEO_CAMERA, open.map.name(node)))
                        .on_hover_text("Aktive Kamera im Szenengrafen auswählen").clicked()
                    {
                        open.map.selection.set([node]);
                    }
                }
            }
            if changed {
                self.persist();
            }
            ui.separator();
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let progress_width = (ui.available_width() * 0.35).clamp(44.0, 144.0);
                let message = if let Some(job) = &self.load_job {
                    let p = job.progress();
                    ui.spinner();
                    ui.add(egui::ProgressBar::new(p.fraction).desired_width(progress_width).show_percentage());
                    let file = job.path.file_name().map(|f| f.to_string_lossy()).unwrap_or_default();
                    format!("{file} – {}", p.stage)
                } else if let Some(st) = self.panels.open.as_ref().map(|o| o.refs.stats()).filter(|s| s.pending > 0) {
                    ui.spinner();
                    let done = st.files - st.pending;
                    let fraction = done as f32 / st.files.max(1) as f32;
                    ui.add(egui::ProgressBar::new(fraction).desired_width(progress_width).show_percentage());
                    format!("Referenzen {done}/{}", st.files)
                } else {
                    self.panels.console.logs.with_entries(|e| e.back().map(|e| e.message.clone())).unwrap_or_else(|| "Fertig".into())
                };
                ui.add(egui::Label::new(RichText::new(&message).weak()).truncate());
            });
        });
    }

    // ------------------------------------------------------------------ Dock & OS-Fenster

    fn dock_area_style(&self, ctx: &egui::Context) -> egui_dock::Style {
        self.panels.theme.dock_style(&ctx.global_style())
    }

    fn show_os_windows(&mut self, ctx: &egui::Context) {
        let style = self.dock_area_style(ctx);
        let mut closed = Vec::new();
        for win in &mut self.layout.os_windows {
            let builder = self
                .os_spawn
                .entry(win.id)
                .or_insert_with(|| {
                    let mut b = egui::ViewportBuilder::default().with_inner_size(win.size).with_min_inner_size([240.0, 160.0]);
                    if let Some(p) = win.pos {
                        b = b.with_position(p);
                    }
                    b
                })
                .clone()
                .with_title(win.title());
            let panels = &mut self.panels;
            let requests = &mut self.requests;
            let keys = &self.config.keybinds;
            let multi_viewport = self.multi_viewport;
            let allow_edits = self.confirm.is_none() && self.error_dialog.is_none() && self.settings_window.is_none() && !self.vertex_check.pending();
            ctx.show_viewport_immediate(win.viewport_id(), builder, |ui, _class| {
                egui::CentralPanel::no_frame().show(ui, |ui| {
                    let mut viewer = EditorTabViewer { state: panels, keys, shortcuts_enabled: allow_edits, requests, os_window: Some(win.id), multi_viewport };
                    DockArea::new(&mut win.dock)
                        .id(egui::Id::new(("os-dock", win.id)))
                        .style(style.clone())
                        .show_leaf_collapse_buttons(false)
                        .show_inside(ui, &mut viewer);
                });
                if allow_edits && panels.viewport.modal_transform.is_none() && ui.ctx().viewport_id() != egui::ViewportId::ROOT {
                    panels.object_shortcuts(ui.ctx(), keys);
                }
                let (close, inner, outer) =
                    ui.input(|i| (i.viewport().close_requested(), i.viewport().inner_rect, i.viewport().outer_rect));
                if let Some(r) = inner {
                    win.size = [r.width(), r.height()];
                }
                if let Some(r) = outer {
                    win.pos = Some([r.min.x, r.min.y]);
                }
                if close || win.dock.iter_all_tabs().next().is_none() {
                    closed.push(win.id);
                }
            });
        }
        if !closed.is_empty() {
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        for id in closed {
            // Schließen eines OS-Fensters dockt seine Tabs wieder an (nichts geht verloren).
            self.layout.redock(id);
            self.os_spawn.remove(&id);
        }
    }

    fn process_requests(&mut self, ctx: &egui::Context) {
        let toolkit_open = self.layout.is_open(Tab::FieldToolkit);
        let fields = &mut self.panels.viewport.fields;
        if fields.toolkit_open != toolkit_open {
            fields.toolkit_open = toolkit_open;
            if !toolkit_open {
                fields.draw = None;
            }
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        if std::mem::take(&mut self.panels.viewport.settings_changed) {
            self.persist();
        }
        if !self.requests.is_empty() {
            // Layout hat sich geändert → Hauptfenster sofort neu zeichnen (sonst bleibt das alte Bild stehen).
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        for req in std::mem::take(&mut self.requests) {
            match req {
                PanelRequest::OpenMap => self.request(ctx, PendingAction::Open(None)),
                PanelRequest::FocusSelection => self.focus_selection(),
                PanelRequest::PopOut(tab) => {
                    let size = if tab == Tab::Viewport { [960.0, 640.0] } else { [480.0, 520.0] };
                    // Startposition in der Nähe des Mauszeigers (in Bildschirmkoordinaten).
                    let win_origin = ctx.input(|i| i.viewport().outer_rect.map(|r| r.min));
                    let pointer = ctx.input(|i| i.pointer.latest_pos());
                    if let Some(id) = self.layout.pop_out(tab, size) {
                        if let (Some(o), Some(p), Some(w)) = (win_origin, pointer, self.layout.os_windows.last_mut()) {
                            w.pos = Some([o.x + p.x - 40.0, o.y + p.y - 20.0]);
                        }
                        tracing::info!("\"{}\" in OS-Fenster {id} gelöst", tab.title());
                    }
                }
                PanelRequest::Redock(id) => {
                    self.layout.redock(id);
                    self.os_spawn.remove(&id);
                }
            }
        }
    }

    // ------------------------------------------------------------------ Datei

    fn is_modified(&self) -> bool {
        self.panels.open.as_ref().is_some_and(|o| o.map.is_modified() || o.fields_config.is_dirty())
    }

    /// Führt eine Aktion aus – bei ungespeicherten Änderungen erst nach Rückfrage.
    fn request(&mut self, ctx: &egui::Context, action: PendingAction) {
        if self.is_modified() {
            self.confirm = Some(action);
        } else {
            self.perform(ctx, action);
        }
    }

    fn perform(&mut self, ctx: &egui::Context, action: PendingAction) {
        match action {
            PendingAction::New => self.new_map_pending = true,
            PendingAction::Open(Some(p)) => self.start_load(ctx, p),
            PendingAction::Open(None) => {
                let mut d = rfd::FileDialog::new().add_filter("i3d-Map", &["i3d"]).set_title("Map öffnen");
                if let Some(dir) = self.last_dir() {
                    d = crate::file_dialog::with_dir(d, &dir);
                }
                if let Some(p) = d.pick_file() {
                    self.start_load(ctx, p);
                }
            }
            PendingAction::Close => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn last_dir(&self) -> Option<PathBuf> {
        self.panels
            .open
            .as_ref()
            .and_then(|o| o.map.path().and_then(Path::parent).map(Path::to_path_buf))
            .or_else(|| self.config.recent_files.first().and_then(|p| p.parent()).map(Path::to_path_buf))
    }

    fn start_load(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.load_job.is_some() {
            tracing::warn!("Es wird bereits eine Map geladen");
            return;
        }
        tracing::info!("Lade {}", path.display());
        self.load_started = Some(std::time::Instant::now());
        let c = ctx.clone();
        self.load_job = Some(LoadJob::spawn(path, self.config.paths(), move || c.request_repaint()));
    }

    fn poll_load(&mut self, frame: &eframe::Frame) {
        let Some(job) = &self.load_job else {
            self.panels.viewport.loading = None;
            return;
        };
        let Some(result) = job.poll() else {
            let p = job.progress();
            self.panels.viewport.loading = Some(format!("{} {}", icons::HOURGLASS, p.stage));
            return;
        };
        let path = job.path.clone();
        self.load_job = None;
        self.panels.viewport.loading = None;
        match result {
            Ok(loaded) => self.install(frame, *loaded, Some(&path)),
            Err(e) => {
                tracing::error!("Laden fehlgeschlagen: {e}");
                self.error_dialog = Some(format!("{}\n\n{e}", path.display()));
            }
        }
    }

    /// Setzt eine geladene (oder neue, `path = None`) Map ein.
    fn install(&mut self, frame: &eframe::Frame, loaded: LoadedMap, path: Option<&Path>) {
        let LoadedMap { map, geometry, table, mut sync, terrain, timings } = loaded;
        let terrain_cpu = terrain.clone().map(std::sync::Arc::new);
        let t = std::time::Instant::now();
        let terrain_state = sync.terrain.and_then(|n| Some((map.world_matrix(n)?, map.is_visible(n))));
        apply_sun(&mut self.panels.viewport.render_settings, &map);
        if let Some(rs) = frame.wgpu_render_state() {
            let mut r = rs.renderer.write();
            if let Some(res) = r.callback_resources.get_mut::<ViewportResources>() {
                res.scene.set_geometry(&rs.device, &rs.queue, &geometry);
                sync.apply_decal_visibility(terrain.is_some(), self.config.hide_decal_meshes);
                res.scene.set_scene_instances(&sync.instances);
                res.scene.set_terrain(&rs.device, &rs.queue, terrain);
                if let Some((m, vis)) = terrain_state {
                    res.scene.set_terrain_transform(&rs.queue, m, vis);
                }
                let t = std::time::Instant::now();
                let decals = crate::terrain_decals::build(&map, &sync, None, res.scene.terrain());
                res.scene.set_terrain_decals(&rs.device, &decals);
                tracing::info!(
                    "terrainDecal-Projektion: {} Decals, {} Dreiecke ({:.0} ms)",
                    decals.len(),
                    decals.iter().map(|d| d.vertices.len() / 3).sum::<usize>(),
                    t.elapsed().as_secs_f64() * 1e3
                );
            }
        }
        let upload_ms = t.elapsed().as_secs_f64() * 1e3;
        let lt = map.load_timings();
        tracing::info!(
            success = true,
            "Map geladen: {} – {} Nodes, {} Meshes ({:.2} Mio. Dreiecke), {} Instanzen",
            path.map_or_else(|| "Neue Map".into(), |p| p.display().to_string()),
            map.node_count(),
            geometry.meshes.len(),
            geometry.triangle_count() as f64 / 1e6,
            sync.instances.len()
        );
        tracing::info!(
            "Ladezeit {:.0} ms (i3d+shapes {:.0} ms [Parse {:.0}, Shapes {:.0}], Meshes {:.0} ms, Instanzen {:.0} ms, Terrain {:.0} ms) + GPU-Upload {:.0} ms",
            timings.total_ms,
            timings.open_ms,
            lt.read_parse_i3d_ms,
            lt.shapes_ms,
            timings.geometry_ms,
            timings.extract_ms,
            timings.terrain_ms,
            upload_ms
        );
        if table.subsets_relative > 0 {
            tracing::warn!("{} Subsets mit relativen Indizes (firstVertex-basiert)", table.subsets_relative);
        }
        if let Some(n) = &timings.terrain_note {
            tracing::warn!("Terrain: {n}");
        }
        let mut map = map;
        self.active_camera = install_camera(&mut map, &mut self.panels.viewport.camera);
        if let Some([x, y, z, yaw, pitch]) = self.start_camera.take() {
            let c = &mut self.panels.viewport.camera;
            c.position = scene::glam::Vec3::new(x, y, z);
            c.yaw = yaw.to_radians();
            c.pitch = pitch.to_radians().clamp(-1.55, 1.55);
            c.roll = 0.0;
        }
        self.panels.scenegraph.reset();
        self.panels.object_clipboard = None;
        let terrain_tex = {
            let c = self.render_ctx.clone();
            crate::terrain_tex::TerrainTexState::start(&map, move || {
                if let Some(c) = &c {
                    c.request_repaint();
                }
            })
        };
        if let Some(rs) = frame.wgpu_render_state() {
            let mut r = rs.renderer.write();
            if let Some(res) = r.callback_resources.get_mut::<ViewportResources>() {
                res.scene.clear_terrain_textures(&rs.device, &rs.queue);
            }
        }
        if let Some(name) = self.start_select.take() {
            match map.find_by_name(&name) {
                Some(n) => map.selection.set([n]),
                None => tracing::warn!("--select: Node \"{name}\" nicht gefunden"),
            }
        }
        if let Some(tm) = &mut self.panels.textures {
            if let Some(rs) = frame.wgpu_render_state() {
                let mut r = rs.renderer.write();
                tm.reset(r.callback_resources.get_mut::<ViewportResources>().map(|res| &mut res.scene), None);
            }
            tm.request_map(&map);
            if let Some(l) = &terrain_tex.layers {
                tm.request_paths(crate::terrain_tex::layer_texture_keys(l));
            }
        }
        self.materials_dirty = true;
        self.panels.material.reset();
        // Referenzdateien im Hintergrund laden (Map ist sofort ohne sie sichtbar)
        let notify = {
            let c = self.render_ctx.clone();
            std::sync::Arc::new(move || {
                if let Some(c) = &c {
                    c.request_repaint();
                }
            })
        };
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(2).clamp(1, 8);
        let mut refs = RefLibrary::new(map.path_config().clone(), workers, notify);
        refs.request_map(&map);
        tracing::info!("{} Referenzdateien angefordert", refs.files().len());
        self.refs_reported = false;
        let foliage = {
            let c = self.render_ctx.clone();
            crate::foliage::FoliageState::start(&map, move || {
                if let Some(c) = &c {
                    c.request_repaint();
                }
            })
        };
        if let Some(rs) = frame.wgpu_render_state() {
            let mut r = rs.renderer.write();
            if let Some(res) = r.callback_resources.get_mut::<ViewportResources>() {
                res.scene.set_foliage(None);
            }
        }
        self.panels.field_toolkit.reset();
        self.panels.viewport.fields.draw = None;
        self.panels.viewport.fields.invalidate();
        self.panels.viewport.modal_transform = None;
        self.panels.viewport.modal_click = None;
        self.panels.viewport.splines.reset();
        self.vertex_check = Default::default();
        self.panels.open = Some(OpenMap { map, table, sync, refs, terrain_tex, foliage, terrain: terrain_cpu, fields_config: Default::default(), last_view_ray: None });
        if let Some(path) = path {
            self.config.push_recent(path);
        }
        self.persist();
    }

    /// Speichern (bzw. "Speichern unter", wenn `ask` oder noch kein Pfad). Aktualisiert `persp` mit der
    /// Editor-Kamera wie GE. Gibt `true` bei Erfolg zurück.
    fn save(&mut self, ask: bool) -> bool {
        let Some(open) = self.panels.open.as_mut() else { return false };
        self.active_camera.sync(&mut open.map, &mut self.panels.viewport.camera);
        let persp = self.panels.viewport.camera.to_persp();
        let target = match (ask, open.map.path()) {
            (false, Some(p)) => p.to_path_buf(),
            (_, cur) => {
                let mut d = rfd::FileDialog::new().add_filter("i3d-Map", &["i3d"]).set_title("Map speichern unter");
                if let Some(c) = cur {
                    if let Some(dir) = c.parent() {
                        d = crate::file_dialog::with_dir(d, dir);
                    }
                    if let Some(f) = c.file_name() {
                        d = d.set_file_name(f.to_string_lossy());
                    }
                }
                match d.save_file() {
                    Some(p) => p,
                    None => return false,
                }
            }
        };
        let saved = save_map(&mut open.map, &target, persp).and_then(|msg| match open.fields_config.save(open.map.path_config()) {
            Ok(Some(p)) => Ok(format!("{msg} (+ {})", p.display())),
            Ok(None) => Ok(msg),
            Err(e) => Err(e),
        });
        match saved {
            Ok(msg) => {
                tracing::info!(success = true, "{msg}");
                self.config.push_recent(&target);
                self.persist();
                true
            }
            Err(e) => {
                tracing::error!("Speichern fehlgeschlagen: {e}");
                self.error_dialog = Some(match e {
                    SceneError::ProtectedPath(p) => format!(
                        "Speichern verweigert: {}\n\nDas Ziel liegt im Basegame-Verzeichnis (schreibgeschützt). Bitte „Speichern unter…“ in einen eigenen Ordner verwenden.\n\nBetrifft es eine Density Map/einen Info-Layer (.gdm/.grle) mit $data-Pfad: Datei in den Map-Ordner kopieren und den <File>-Pfad in der i3d auf die Kopie umstellen.",
                        p.display()
                    ),
                    e => e.to_string(),
                });
                false
            }
        }
    }

    // ------------------------------------------------------------------ Bearbeiten

    fn undo_redo(&mut self, undo: bool) {
        if let Some(o) = self.panels.open.as_mut() {
            let label = if undo { o.map.undo_label() } else { o.map.redo_label() }.map(str::to_string);
            let ok = if undo { o.map.undo() } else { o.map.redo() };
            if ok {
                tracing::info!(success = true, "{}: {}", if undo { "Rückgängig" } else { "Wiederholt" }, label.unwrap_or_default());
            }
        }
    }

    fn delete_selection(&mut self) {
        if let Some(o) = self.panels.open.as_mut() {
            match actions::delete_selection(&mut o.map) {
                Ok(n) if n > 0 => tracing::info!(success = true, "{n} Objekt(e) gelöscht"),
                Ok(_) => {}
                Err(e) => tracing::error!("Löschen: {e}"),
            }
        }
    }

    fn focus_selection(&mut self) {
        let Some(o) = self.panels.open.as_ref() else { return };
        if let Some(b) = o.sync.bounds_of(&o.map, o.map.selection.nodes()) {
            self.panels.viewport.camera.focus(b.truncate(), b.w);
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let focused = ctx.egui_wants_keyboard_input();
        let file = |keys: &Keybinds, command: Command| {
            (!focused || keys.key(command) == command.default_key()) && keys.take(ctx, command)
        };
        if file(&self.config.keybinds, Command::SaveAs) {
            self.save(true);
        } else if file(&self.config.keybinds, Command::Save) {
            self.save(false);
        }
        if file(&self.config.keybinds, Command::Open) && self.load_job.is_none() {
            self.request(ctx, PendingAction::Open(None));
        }
        if file(&self.config.keybinds, Command::New) && self.load_job.is_none() {
            self.request(ctx, PendingAction::New);
        }
        self.panels.object_shortcuts(ctx, &self.config.keybinds);
        if focused {
            return; // Textfeld hat den Fokus (eigenes Undo, Entf, F2 …)
        }
        let keys = &self.config.keybinds;
        let redo = keys.take(ctx, Command::RedoAlternate) | keys.take(ctx, Command::Redo);
        if redo {
            self.undo_redo(false);
        } else if keys.take(ctx, Command::Undo) {
            self.undo_redo(true);
        }
        let keys = &self.config.keybinds;
        let del = keys.take(ctx, Command::Delete);
        let rename = keys.take(ctx, Command::Rename);
        let view_shortcuts = !ctx.input(|i| i.pointer.secondary_down());
        let focus = view_shortcuts && keys.take(ctx, Command::Focus);
        let faster = keys.take(ctx, Command::Faster);
        let slower = keys.take(ctx, Command::Slower);
        let mode = view_shortcuts.then(|| {
            crate::gizmo::GizmoMode::ALL.into_iter().find(|&mode| keys.take(ctx, mode.into()))
        }).flatten();
        if del {
            self.delete_selection();
        }
        if rename {
            self.panels.scenegraph.request_rename = true;
        }
        if focus || std::mem::take(&mut self.panels.scenegraph.request_focus) {
            self.focus_selection();
        }
        if let Some(mode) = mode {
            if self.panels.viewport.gizmo.mode != mode {
                self.panels.viewport.gizmo.mode = mode;
                self.persist();
            }
        }
        if faster || slower {
            let nav = &mut self.panels.viewport.nav;
            nav.speed = step_speed(nav.speed, faster);
            tracing::info!("Nav. Geschwindigkeit {}", fmt_speed(nav.speed));
            self.persist();
        }
    }

    /// Dokumentänderungen dieses Frames an Scenegraph und Renderer weitergeben; Texturen und Referenzdateien
    /// nachladen.
    fn sync_render(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(o) = self.panels.open.as_mut() else { return };
        let viewport = &mut self.panels.viewport;
        if !std::mem::take(&mut viewport.modal_seen) && viewport.modal_transform.take().is_some() {
            o.map.cancel_transaction();
        }
        // offene Transaktion ohne gedrückte Maustaste (z. B. Panel während Drag geschlossen) abschließen
        if viewport.modal_transform.is_none() && o.map.in_transaction() && !ctx.input(|i| i.pointer.any_down()) {
            o.map.commit_transaction();
        }
        if self.active_camera.sync(&mut o.map, &mut viewport.camera) {
            ctx.request_repaint();
        }
        let changes = o.map.take_changes();
        // Menü „Einfügen“: Meshes neuer Körper an die Geometrie-Arena hängen, bevor neu extrahiert wird
        let new_meshes = crate::render_sync::missing_meshes(&o.map, &o.table, &changes.added);
        if !new_meshes.is_empty() {
            if let Some(rs) = frame.wgpu_render_state() {
                let mut r = rs.renderer.write();
                if let Some(res) = r.callback_resources.get_mut::<ViewportResources>() {
                    let (batch, table) = crate::render_sync::build_geometry_for(&o.map, &new_meshes);
                    match res.scene.append_geometry(&rs.device, &rs.queue, &batch) {
                        Ok(base) => o.table.merge_appended(table, base),
                        Err(e) => tracing::error!("Neue Meshes nicht hochgeladen: {e}"),
                    }
                }
            }
        }
        let planes_changed = changes.planes_changed.clone();
        let spline_changes = scene::ChangeSet {
            structure_changed: changes.structure_changed,
            attributes_changed: changes.attributes_changed.clone(),
            splines_changed: changes.splines_changed.clone(),
            ..Default::default()
        };
        // Avoid scanning the entire scene for the sun on every camera movement.
        if changes.structure_changed || changes.attributes_changed.iter().chain(&changes.transforms_changed)
            .any(|&n| o.map.is_node(n) && o.map.kind(n) == scene::NodeKind::Light)
        {
            apply_sun(&mut self.panels.viewport.render_settings, &o.map);
        }
        let mut rebuild = std::mem::take(&mut self.force_instance_upload);
        if changes.materials_changed || changes.files_changed {
            if let Some(tm) = &mut self.panels.textures {
                tm.request_map(&o.map);
                tm.request_refs(&o.refs, &|s| o.map.resolve_path(s));
                if let Some(l) = &o.terrain_tex.layers {
                    tm.request_paths(crate::terrain_tex::layer_texture_keys(l));
                }
            }
            self.materials_dirty = true;
        }
        // neue/geänderte ReferenceNodes → ggf. weitere Dateien laden
        if changes.files_changed {
            o.refs.request_map(&o.map);
        } else {
            o.refs.request_nodes(&o.map, changes.added.iter().chain(&changes.attributes_changed).copied());
        }
        let mut slots = Vec::new();
        let mut terrain = None;
        let mut decal_geometry_changed = false;
        if !changes.is_empty() {
            self.panels.scenegraph.on_changes(&o.map, &changes);
            let up = o.sync.apply_changes(&o.map, &changes);
            if up.rebuild {
                let t = std::time::Instant::now();
                o.sync = RenderSync::extract_with(&o.map, &o.table, Some(&o.refs));
                tracing::debug!("Render-Instanzen neu extrahiert ({:.1} ms)", t.elapsed().as_secs_f64() * 1e3);
                rebuild = true;
                terrain = o.sync.terrain.and_then(|n| Some((o.map.world_matrix(n)?, o.map.is_visible(n))));
            } else {
                slots = up.slots;
                terrain = up.terrain;
                decal_geometry_changed = up.decal_geometry_changed;
            }
        }
        let Some(rs) = frame.wgpu_render_state() else { return };
        let mut r = rs.renderer.write();
        let Some(res) = r.callback_resources.get_mut::<ViewportResources>() else { return };
        if let Some(lines) = self.panels.viewport.splines.lines_if_changed(&o.map, &spline_changes) {
            res.scene.set_lines(&rs.device, &lines);
            ctx.request_repaint();
        }
        // Referenzdateien übernehmen (Geometrie an die Arena hängen, Budget pro Frame)
        let arrived = o.refs.pump(&mut |b| res.scene.append_geometry(&rs.device, &rs.queue, b), 96 << 20);
        if arrived > 0 {
            if let Some(tm) = &mut self.panels.textures {
                tm.request_refs(&o.refs, &|s: &str| o.map.resolve_path(s));
            }
            self.materials_dirty = true;
        }
        // Field Toolkit: geänderte Density Maps an Feldboden und Foliage geben (betroffene Zellen neu erzeugen)
        if !planes_changed.is_empty() {
            let defs = o.map.plane_defs();
            let base = o.map.base_dir();
            for (file_id, rect) in &planes_changed {
                // Feldboden: geändertes Rechteck in die GPU-Ground-Map (Malen, Undo/Redo)
                if Some(*file_id) == o.terrain_tex.ground_file {
                    if let Some(img) = o.map.plane(*file_id) {
                        let v = crate::terrain_tex::plane_rect_values(img, *rect);
                        let r = rect.map(|v| v as u32);
                        res.scene.update_terrain_ground_map(&rs.queue, r, &v);
                    }
                    continue;
                }
                let (Some(def), Some(scene::PlaneImage::Gdm(g))) = (defs.iter().find(|d| d.file_id == *file_id), o.map.plane(*file_id)) else { continue };
                if def.kind != scene::PlaneKind::Foliage {
                    continue;
                }
                let path = o.map.path_config().resolve(&base, &def.disk_filename());
                res.scene.update_foliage_density(&path, *rect, &|x, y| g.get(x, y) as u16);
            }
            ctx.request_repaint();
        }
        if let (Some((m, _)), Some(t)) = (terrain, o.terrain.as_mut()) {
            if t.model != m {
                std::sync::Arc::make_mut(t).model = m;
            }
        }
        // Foliage: Beschreibung übernehmen, Shape-Varianten zuordnen, sobald ihre Dateien geladen sind
        let (desc, groups_changed) = o.foliage.pump(&mut o.refs, 1 + o.map.materials().len() as u32);
        if let Some(mut desc) = desc {
            if let Some(t) = res.scene.terrain() {
                desc.terrain_size = (t.width.max(t.height) - 1) as f32 * t.units_per_pixel;
                res.scene.set_foliage(Some(desc));
            } else {
                tracing::warn!("Foliage ohne Terrain – nicht dargestellt");
            }
        }
        if groups_changed {
            res.scene.set_foliage_groups(o.foliage.groups.clone());
            ctx.request_repaint();
        }
        if o.foliage.busy || res.scene.stats().foliage.pending > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
        if res.scene.shaders_pending() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let refs_pending = o.refs.pending();
        if refs_pending > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let first = o.sync.instances.len();
        if arrived > 0 && !o.sync.queue_references(&o.map, &o.refs) {
            o.sync = RenderSync::extract_with(&o.map, &o.table, Some(&o.refs));
            rebuild = true;
            slots.clear();
        }
        if o.sync.references_pending() {
            o.sync.append_references(&o.map, &o.refs, 16384);
            decal_geometry_changed |= o.sync.slot_decal[first..].iter().any(Option::is_some);
            ctx.request_repaint();
        }
        let appended = !rebuild && o.sync.instances.len() > first;
        if refs_pending == 0 && !self.refs_reported && !o.refs.files().is_empty() && !o.sync.references_pending() {
            self.refs_reported = true;
            let st = o.refs.stats();
            let geo = res.scene.geometry_bytes().0;
            let inst = (o.sync.instances.len() * std::mem::size_of::<render::Instance>()) as u64;
            tracing::info!(
                success = st.missing == 0 && st.failed == 0,
                "Referenzen geladen: {} Dateien in {:.2} s ({} fehlen, {} Fehler), {} Meshes, {:.2} Mio. Dreiecke, {} Referenz-Instanzen; Arena {:.0} MB, Instanzdaten {:.1} MB; Map gesamt {:.2} s",
                st.loaded,
                st.load_seconds.unwrap_or(0.0),
                st.missing,
                st.failed,
                st.meshes,
                st.triangles as f64 / 1e6,
                o.sync.reference_slots(),
                geo as f64 / (1 << 20) as f64,
                inst as f64 / (1 << 20) as f64,
                self.load_started.map_or(0.0, |t| t.elapsed().as_secs_f32())
            );
        }
        if let Some(tm) = &self.panels.textures {
            let full = rebuild || changes.materials_changed || changes.files_changed || self.vertex_check.dirty;
            if full || appended {
                self.vertex_check.refresh(&o.map, &o.refs, &mut o.sync, tm, if full { 0 } else { first }, &mut slots);
                ctx.request_repaint();
            }
        }
        // terrainDecal-Projektionen: nach Neuaufbau, Terrain-Änderung, Option oder Bewegen eines Decals
        let decals_dirty = rebuild
            || terrain.is_some()
            || std::mem::take(&mut self.decals_dirty)
            || decal_geometry_changed;
        if decals_dirty {
            let projected = res.scene.terrain().is_some();
            slots.extend(o.sync.apply_decal_visibility(projected, self.config.hide_decal_meshes));
        }
        slots.extend(o.sync.sync_selection(&o.map));
        // Texturen hochladen (Budget pro Frame), Materialtabelle aktualisieren
        if let Some(tm) = &mut self.panels.textures {
            if tm.pump(&rs.device, &rs.queue, &mut res.scene) {
                self.materials_dirty = true;
            }
            if !tm.is_idle() {
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
            }
        }
        // Terrain-Layer: Weights hochladen, Layer-Tabelle bei neuen Texturen, Farbkarte
        let fallback = o.terrain_tex.fallback_index(&self.config.terrain_fallback_layer);
        if o.terrain_tex.pump(&rs.device, &rs.queue, &mut res.scene, &o.map, self.panels.textures.as_ref(), fallback, self.materials_dirty) {
            ctx.request_repaint();
        }
        if o.terrain_tex.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
        if std::mem::take(&mut self.materials_dirty) {
            if let Some(tm) = &mut self.panels.textures {
                tm.sync_materials(&o.map, &o.refs, &mut res.scene, &rs.device, &rs.queue);
            } else {
                res.scene.set_materials(&rs.device, &rs.queue, &[]);
            }
            ctx.request_repaint();
        }
        if !rebuild && !appended && slots.is_empty() && terrain.is_none() && !decals_dirty {
            return;
        }
        if appended {
            rebuild = !res.scene.append_scene_instances(first, &o.sync.instances[first..]);
        }
        if !rebuild {
            for &s in &slots {
                if appended && s as usize >= first { continue; }
                if !res.scene.update_instance(s as usize, &o.sync.instances[s as usize]) {
                    rebuild = true;
                    break;
                }
            }
        }
        if rebuild {
            res.scene.set_scene_instances(&o.sync.instances);
        }
        if let Some((m, vis)) = terrain {
            res.scene.set_terrain_transform(&rs.queue, m, vis);
        }
        if decals_dirty {
            let decals = crate::terrain_decals::build(&o.map, &o.sync, Some(&o.refs), res.scene.terrain());
            res.scene.set_terrain_decals(&rs.device, &decals);
        }
        ctx.request_repaint();
    }

    /// Benchmark-Fortschritt (nur mit `--bench`): startet, sobald die Map vollständig geladen ist.
    fn run_bench(&mut self, ctx: &egui::Context, now: f64) {
        if self.bench.is_none() || self.panels.open.is_none() || self.load_job.is_some() || !self.bench_ready() {
            return;
        }
        ctx.request_repaint();
        if let Some(report) = self.bench.as_mut().and_then(|b| b.tick(now)) {
            let s = self.panels.viewport.stats;
            let report = format!(
                "{report}; {} Instanzen, {} sichtbar, {} Draws, {:.2} Mio. Dreiecke, Culling {:.2} ms, {} Texturen {:.0} MB; Foliage {} / {} Instanzen, {} Zellen, {:.2} ms; Schatten {} Caster, {} Draws, {:.2} Mio. Dreiecke; Wasser {} Draws",
                s.instances,
                s.visible_instances,
                s.draw_calls,
                s.triangles as f64 / 1e6,
                s.cull_ms,
                s.textures,
                s.texture_bytes as f64 / (1 << 20) as f64,
                s.foliage.visible,
                s.foliage.generated,
                s.foliage.cells,
                s.foliage.cpu_ms,
                s.shadow_instances,
                s.shadow_draws,
                s.shadow_triangles as f64 / 1e6,
                s.water_draws
            );
            tracing::info!(success = true, "{report}");
            eprintln!("{report}");
            self.bench = None;
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn bench_ready(&self) -> bool {
        self.panels.textures.as_ref().is_none_or(|t| t.is_idle())
            && self.panels.open.as_ref().is_none_or(|o| o.refs.pending() == 0 && !o.sync.references_pending() && self.refs_reported && !o.terrain_tex.busy() && !o.foliage.busy)
            && self.panels.viewport.stats.foliage.pending == 0
    }

    /// Alle Texturen verwerfen und neu laden (optional mit neuer Maximalgröße).
    fn reload_textures(&mut self, max_size: Option<u32>) {
        self.vertex_check.dirty = true;
        self.panels.material.reset();
        let Some(tm) = &mut self.panels.textures else { return };
        if let Some(rs) = &self.render_state {
            let mut r = rs.renderer.write();
            tm.reset(r.callback_resources.get_mut::<ViewportResources>().map(|res| &mut res.scene), max_size);
        }
        if let Some(o) = &self.panels.open {
            tm.request_map(&o.map);
            tm.request_refs(&o.refs, &|s| o.map.resolve_path(s));
            if let Some(l) = &o.terrain_tex.layers {
                tm.request_paths(crate::terrain_tex::layer_texture_keys(l));
            }
        }
        self.materials_dirty = true;
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let t = match &self.panels.open {
            Some(o) if o.map.path().is_none() => format!("{APP_NAME} – Unbenannt{}", if self.is_modified() { "*" } else { "" }),
            o => window_title(o.as_ref().and_then(|o| o.map.path()), self.is_modified()),
        };
        if t != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(t.clone()));
            self.title = t;
        }
    }

    // ------------------------------------------------------------------ Dialoge

    fn apply_settings(&mut self, draft: Settings) -> Result<(), String> {
        self.sync_config();
        let mut next = self.config.clone();
        draft.write_to(&mut next);
        next.save()?;

        let reload_textures = next.texture_max_size != self.config.texture_max_size;
        let game_dir_changed = next.game_dir != self.config.game_dir;
        self.config = next;
        if game_dir_changed {
            if let Some(o) = &mut self.panels.open {
                o.map.set_path_config(self.config.paths());
                tracing::info!("Basegame-Pfad geändert – `$data` zeigt jetzt auf {} (Referenzen erst nach erneutem Öffnen)", self.config.paths().data_dir.display());
            }
        }
        let v = &mut self.panels.viewport;
        v.nav.scheme = draft.nav_scheme;
        v.nav.speed = draft.nav_speed;
        v.blender_transforms = draft.blender_transforms;
        v.blender_z_up_keys = draft.blender_z_up_keys;
        v.transform_guides = draft.transform_guides;
        v.render_settings.show_grid = draft.show_grid;
        v.render_settings.show_axes = draft.show_axes;
        v.render_settings.selection_style = draft.selection_display.style();
        v.render_settings.selection_color = crate::config::selection_color_vec(draft.selection_color);
        v.show_polycount = draft.show_polycount;
        v.render_settings.use_view_distance = draft.use_view_distance;
        if reload_textures || game_dir_changed {
            self.reload_textures(Some(draft.texture_max_size));
        }
        tracing::info!(success = true, "Einstellungen gespeichert");
        Ok(())
    }

    fn show_settings(&mut self, ctx: &egui::Context) {
        let Some(mut window) = self.settings_window.take() else { return };
        match window.show(ctx) {
            Some(settings::Action::Save(draft)) => {
                if let Err(error) = self.apply_settings(draft) {
                    let msg = format!("Einstellungen konnten nicht gespeichert werden: {error}");
                    tracing::error!("{msg}");
                    window.save_error = Some(msg);
                    self.settings_window = Some(window);
                }
            }
            Some(settings::Action::Cancel) => {}
            None => self.settings_window = Some(window),
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(action) = self.confirm.clone() {
            let name = self.panels.open.as_ref().and_then(|o| o.map.path()).and_then(|p| p.file_name()).map(|f| f.to_string_lossy().into_owned());
            let mut choice = None;
            egui::Window::new(format!("{} Ungespeicherte Änderungen", icons::WARNING))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!("„{}“ wurde geändert. Änderungen speichern?", name.unwrap_or_else(|| "Map".into())));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button(format!("{} Speichern", icons::FLOPPY_DISK)).clicked() {
                            choice = Some(0);
                        }
                        if ui.button("Verwerfen").clicked() {
                            choice = Some(1);
                        }
                        if ui.button("Abbrechen").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            choice = Some(2);
                        }
                    });
                });
            match choice {
                Some(0) => {
                    self.confirm = None;
                    if self.save(false) {
                        self.perform(ctx, action);
                    }
                }
                Some(1) => {
                    self.confirm = None;
                    self.perform(ctx, action);
                }
                Some(_) => self.confirm = None,
                None => {}
            }
        }
        if let Some(msg) = self.error_dialog.clone() {
            let mut close = false;
            egui::Window::new(format!("{} Fehler", icons::X_CIRCLE))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_max_width(520.0);
                    ui.label(RichText::new(msg).color(self.panels.theme.error.c()));
                    ui.add_space(6.0);
                    close = ui.button("OK").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Escape));
                });
            if close {
                self.error_dialog = None;
            }
        }
        if let Some(mut name) = self.save_dialog.take() {
            let mut keep_open = true;
            let mut save = false;
            egui::Window::new("Workspace speichern")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Name des Workspaces:");
                    let r = ui.text_edit_singleline(&mut name);
                    r.request_focus();
                    let reserved = Preset::ALL.iter().any(|p| p.name() == name.trim());
                    if reserved {
                        ui.label(RichText::new("Name ist für ein Preset reserviert").color(self.panels.theme.warn.c()));
                    } else if self.config.saved_workspaces.contains_key(name.trim()) {
                        ui.label(RichText::new("Wird überschrieben").color(self.panels.theme.warn.c()));
                    }
                    let valid = !name.trim().is_empty() && !reserved;
                    ui.horizontal(|ui| {
                        if ui.add_enabled(valid, egui::Button::new("Speichern")).clicked()
                            || (valid && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        {
                            save = true;
                        }
                        if ui.button("Abbrechen").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            keep_open = false;
                        }
                    });
                });
            if save {
                let name = name.trim().to_string();
                self.config.saved_workspaces.insert(name.clone(), self.layout.clone());
                self.config.active_workspace = name.clone();
                if self.persist() {
                    tracing::info!(success = true, "Workspace \"{name}\" gespeichert");
                }
            } else if keep_open {
                self.save_dialog = Some(name);
            }
        }

        let keys = &self.config.keybinds;
        egui::Window::new(format!("{} Steuerung", icons::MOUSE))
            .open(&mut self.show_controls_help)
            .resizable(false)
            .show(ctx, |ui| {
                egui::Grid::new("controls").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                    ui.strong("GIANTS");
                    ui.end_row();
                    for (k, v) in [
                        ("RMB halten + Maus".into(), "Umsehen"),
                        (format!("RMB + {}", keys.flight_keys()), "Vor/Links/Zurück/Rechts/Runter/Hoch"),
                        (format!("RMB + {}", keys.modifier(Gesture::Boost).label()), "3× schneller"),
                        ("Mausrad".into(), "In Blickrichtung bewegen"),
                        (format!("{} / {}", keys.text(Command::Faster), keys.text(Command::Slower)), "Navigationsgeschwindigkeit"),
                    ] {
                        ui.label(k);
                        ui.label(v);
                        ui.end_row();
                    }
                    ui.strong("Blender");
                    ui.end_row();
                    for (k, v) in [("MMB ziehen".into(), "Orbit"), (format!("{} + MMB ziehen", keys.modifier(Gesture::Pan).label()), "Verschieben (Pan)"), ("Mausrad".into(), "Zoom")] {
                        ui.label(k);
                        ui.label(v);
                        ui.end_row();
                    }
                    ui.strong("Gizmo");
                    ui.end_row();
                    for (k, v) in [
                        (crate::gizmo::GizmoMode::ALL.map(|mode| keys.text(mode.into())).join(" / "), "Alles / Verschieben / Drehen / Skalieren"),
                        ("Pfeil, Fläche".into(), "Auf Achse bzw. in Ebene verschieben"),
                        ("Ring, weißer Ring".into(), "Um Achse bzw. Blickachse drehen"),
                        ("Würfel, Mittelpunkt".into(), "Achse bzw. gleichmäßig skalieren"),
                        (format!("{} beim Ziehen", keys.modifier(Gesture::InvertSnap).label()), "Raster umkehren"),
                        (format!("{} / RMB beim Ziehen", keys.text(Command::GizmoCancel)), "Abbrechen"),
                    ] {
                        ui.label(k);
                        ui.label(v);
                        ui.end_row();
                    }
                    if self.config.blender_transforms {
                        ui.strong("Blender-Transformationen");
                        ui.end_row();
                        let axes = if self.config.blender_z_up_keys {
                            "Weltachse (Y und Z vertauscht), erneut Objektachse, danach frei"
                        } else {
                            "Weltachse, erneut Objektachse, danach frei"
                        };
                        for (key, action) in [
                            ("G / R / S", "Verschieben / Drehen / Skalieren"),
                            ("X / Y / Z", axes),
                            ("Umschalt + X / Y / Z", "Ebene beim Verschieben oder Skalieren"),
                            ("Enter / Linksklick", "Übernehmen"),
                            ("Esc / Rechtsklick", "Abbrechen"),
                        ] {
                            ui.label(key);
                            ui.label(action);
                            ui.end_row();
                        }
                    }
                });
            });

        egui::Window::new(format!("Über {APP_NAME}")).open(&mut self.show_about).resizable(false).show(ctx, |ui| {
            ui.label(format!("{APP_NAME} {}", env!("CARGO_PKG_VERSION")));
            ui.label("Editor für GIANTS-Engine-Maps (Farming Simulator 25).");
            ui.label(RichText::new("egui 0.35 · egui_dock 0.20 · wgpu 29 · Phosphor Icons").weak());
        });
    }
}

/// Abschnitt „Gizmo“ im Ansicht-Menü. Gibt `true` bei Änderungen zurück.
fn gizmo_menu(ui: &mut egui::Ui, g: &mut crate::gizmo::GizmoSettings, keys: &Keybinds) -> bool {
    use crate::gizmo::{GizmoMode, GizmoSpace};
    let mut changed = false;
    ui.label(RichText::new("Gizmo").weak());
    for m in GizmoMode::ALL {
        changed |= ui.radio_value(&mut g.mode, m, format!("{} ({})", m.label(), keys.text(m.into()))).changed();
    }
    ui.horizontal(|ui| {
        ui.label("Achsen:");
        for s in [GizmoSpace::Local, GizmoSpace::World] {
            changed |= ui.radio_value(&mut g.space, s, s.label()).changed();
        }
    });
    changed |= ui.checkbox(&mut g.snap.enabled, format!("Raster ({} beim Ziehen kehrt um)", keys.modifier(Gesture::InvertSnap).label())).changed();
    ui.horizontal(|ui| {
        changed |= ui.add(egui::DragValue::new(&mut g.snap.translate).range(0.001..=1000.0).speed(0.05).suffix(" m")).changed();
        changed |= ui.add(egui::DragValue::new(&mut g.snap.rotate_deg).range(0.1..=180.0).speed(0.5).suffix("°")).changed();
        changed |= ui.add(egui::DragValue::new(&mut g.snap.scale).range(0.001..=10.0).speed(0.01).prefix("× ")).changed();
    });
    changed
}

pub(crate) fn install_camera(map: &mut MapDocument, camera: &mut EditorCamera) -> crate::active_camera::ActiveCamera {
    map.pin_editor_camera();
    let mut active = crate::active_camera::ActiveCamera::default();
    active.sync(map, camera);
    active
}

pub(crate) fn create_camera(map: &mut MapDocument, camera: EditorCamera) -> Result<(), SceneError> {
    let (pos, rot) = camera.to_persp();
    let out = map.execute(scene::Command::CreateNode {
        parent: None,
        index: None,
        tag: "Camera".into(),
        attrs: vec![
            ("name".into(), "Camera".into()),
            ("translation".into(), scene::math::fmt_vec3(pos)),
            ("rotation".into(), scene::math::fmt_vec3(rot)),
            ("fov".into(), "60".into()),
            ("nearClip".into(), "0.01".into()),
            ("farClip".into(), "1000".into()),
            ("orthographicHeight".into(), "1".into()),
        ],
    })?;
    if let Some(n) = out.created {
        map.selection.set([n]);
    }
    Ok(())
}

/// Speichert und liefert eine Erfolgsmeldung (für Konsole). `persp` = Editor-Kamera.
pub fn save_map(map: &mut MapDocument, target: &Path, persp: (scene::glam::Vec3, scene::glam::Vec3)) -> Result<String, SceneError> {
    // Existing cameras already carry their own pose. Only synthesize a missing camera.
    let save_view = !map.has_camera();
    let rep = map.save_with(target, &SaveOptions { persp: save_view.then_some(persp) })?;
    let mut msg = format!("Gespeichert: {}", rep.i3d.display());
    if let Some(s) = &rep.shapes {
        msg += &format!(" (+ {}{})", s.file_name().map(|f| f.to_string_lossy()).unwrap_or_default(), if rep.shapes_encoded { ", neu kodiert" } else { ", kopiert" });
    }
    if !rep.planes.is_empty() {
        msg += &format!(
            " (+ {})",
            rep.planes.iter().map(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()).collect::<Vec<_>>().join(", ")
        );
    }
    if !rep.missing_relative_files.is_empty() {
        tracing::warn!(
            "{} relative Dateien fehlen am Ziel (z. B. {})",
            rep.missing_relative_files.len(),
            rep.missing_relative_files[0]
        );
    }
    Ok(msg)
}

fn fmt_speed(s: f32) -> String {
    if s.fract() == 0.0 {
        format!("{s:.0}")
    } else {
        format!("{s}")
    }
}

impl eframe::App for BetterGeApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        self.fps.tick(now);
        if let Some(rs) = frame.wgpu_render_state() {
            self.panels.viewport.stats = viewport_render::stats(rs);
        }
        self.poll_load(frame);
        // Even without a file, expose the active camera in the scene graph and attributes.
        if self.load_job.is_none() && (std::mem::take(&mut self.new_map_pending) || self.panels.open.is_none()) {
            self.install(frame, crate::loader::new_map(self.config.paths()), None);
            tracing::info!(success = true, "Neue Map angelegt – Speicherort wird beim ersten Speichern gewählt");
        }

        // Schließen: bei ungespeicherten Änderungen nachfragen
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && self.is_modified() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.settings_window = None;
            self.confirm = Some(PendingAction::Close);
        }
        if let Some(window) = &mut self.settings_window {
            window.capture_key(&ctx);
        }
        // Darstellung: bei offenem Einstellungsdialog dessen Entwurf als Live-Vorschau, sonst die gespeicherte.
        let wanted_theme = self.settings_window.as_ref().map_or_else(|| self.config.theme(), SettingsWindow::preview_theme);
        if wanted_theme != self.panels.theme {
            wanted_theme.apply(&ctx);
            self.panels.theme = wanted_theme;
            ctx.request_repaint();
        }
        let theme = self.panels.theme.clone();
        egui::Panel::top("menubar")
            .frame(egui::Frame::new().fill(theme.bg_tabbar.c()).inner_margin(egui::Margin::symmetric(8, 4)))
            .show(ui, |ui| self.menu_bar(ui));
        if self.config.toolbar.visible && !self.config.toolbar.items.is_empty() {
            egui::Panel::top("toolbar")
                .frame(egui::Frame::new().fill(theme.bg_tabbar.c()).inner_margin(egui::Margin::symmetric(6, 3)))
                .show(ui, |ui| self.toolbar(ui));
        }
        egui::Panel::bottom("statusbar")
            .frame(egui::Frame::new().fill(theme.bg_tabbar.c()).inner_margin(egui::Margin::symmetric(10, 4)))
            .show(ui, |ui| self.status_bar(ui, now));

        let style = self.dock_area_style(&ctx);
        let dock_frame = egui::Frame::new().fill(theme.bg_app.c()).inner_margin(egui::Margin::same(4));
        egui::CentralPanel::no_frame().frame(dock_frame).show(ui, |ui| {
            let mut viewer = EditorTabViewer {
                state: &mut self.panels,
                keys: &self.config.keybinds,
                shortcuts_enabled: self.confirm.is_none() && self.error_dialog.is_none() && self.settings_window.is_none() && !self.vertex_check.pending(),
                requests: &mut self.requests,
                os_window: None,
                multi_viewport: self.multi_viewport,
            };
            DockArea::new(&mut self.layout.dock)
                .id(egui::Id::new("main-dock"))
                .style(style)
                .show_leaf_collapse_buttons(false)
                .show_inside(ui, &mut viewer);
        });

        self.show_os_windows(&ctx);
        // Der Viewport hat Vorrang für die Tastenkürzel seines Transformationsmodus.
        if self.panels.viewport.modal_transform.is_none() && self.confirm.is_none() && self.error_dialog.is_none() && self.settings_window.is_none() && !self.vertex_check.pending() {
            self.shortcuts(&ctx);
        }
        self.process_requests(&ctx);
        self.dialogs(&ctx);
        if self.confirm.is_none() && self.error_dialog.is_none() && self.settings_window.is_none() && self.save_dialog.is_none() {
            self.vertex_check.dialog(&ctx);
        }
        if self.confirm.is_none() && self.error_dialog.is_none() {
            self.show_settings(&ctx);
        }
        if std::mem::take(&mut self.panels.scenegraph.request_focus) {
            self.focus_selection();
        }
        self.sync_render(&ctx, frame);
        self.update_title(&ctx);
        if self.load_job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let _ = self.wgpu_ok;

        if self.config.continuous_repaint {
            ctx.request_repaint();
        }
        self.run_bench(&ctx, now);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.panels.theme.bg_app.c().to_normalized_gamma_f32()
    }

    fn on_exit(&mut self) {
        if self.persist() {
            tracing::info!(success = true, "Einstellungen gespeichert");
        }
    }
}

/// Richtungslicht der Szene als Beleuchtung übernehmen. Nur ein sichtbares `sun` aktiviert den Himmel.
fn apply_sun(st: &mut render::RenderSettings, map: &scene::MapDocument) {
    let d = render::RenderSettings::default();
    let sun = map.sun_light();
    st.show_sky = sun.is_some_and(|s| map.name(s.node).eq_ignore_ascii_case("sun"));
    match sun {
        Some(s) => {
            st.sun_direction = s.direction;
            st.sun_color = s.color;
        }
        None => {
            st.sun_direction = d.sun_direction;
            st.sun_color = d.sun_color;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sky_requires_a_visible_directional_sun() {
        let mut settings = render::RenderSettings::default();
        for (lights, expected) in [
            (r#"<Light name="SuN" type="directional" rotation="-30 0 0" nodeId="1"/>"#, true),
            ("", false),
            (r#"<Light name="fill" type="directional" nodeId="1"/>"#, false),
            (r#"<Light name="sun" type="point" nodeId="1"/>"#, false),
            (r#"<TransformGroup name="hidden" visibility="false" nodeId="2">
                <Light name="sun" type="directional" nodeId="1"/>
            </TransformGroup>"#, false),
        ] {
            let xml = format!(r#"<i3D name="test" version="1.6"><Scene>{lights}</Scene></i3D>"#);
            let doc = i3dxml::Document::from_bytes(xml.as_bytes()).unwrap();
            let map = scene::MapDocument::from_document(doc, None, scene::PathConfig::with_data_dir("C:/game/data"));
            apply_sun(&mut settings, &map);
            assert_eq!(settings.show_sky, expected, "{lights}");
        }
    }

    #[test]
    fn fps_counter_measures_steady_rate() {
        let mut f = FpsCounter::default();
        for i in 0..=120 {
            f.tick(i as f64 / 60.0);
        }
        let fps = f.fps(2.0).unwrap();
        assert!((fps - 60.0).abs() < 1.0, "{fps}");
    }

    #[test]
    fn fps_counter_reports_idle() {
        let mut f = FpsCounter::default();
        f.tick(0.0);
        f.tick(5.0);
        assert_eq!(f.fps(5.0), None);
    }

    #[test]
    fn title_shows_file_and_modified_flag() {
        assert_eq!(window_title(None, false), "Better GE");
        assert_eq!(window_title(Some(Path::new("C:/maps/mapUS.i3d")), false), "Better GE – mapUS.i3d");
        assert_eq!(window_title(Some(Path::new("C:/maps/mapUS.i3d")), true), "Better GE – mapUS.i3d*");
    }

    #[test]
    fn save_into_basegame_is_refused_with_protected_path() {
        let mut map = crate::render_sync::tests::doc(crate::render_sync::tests::XML);
        let target = Path::new(scene::paths::DEFAULT_GAME_DIR).join("data/maps/x/test.i3d");
        let r = save_map(&mut map, &target, (scene::glam::Vec3::ZERO, scene::glam::Vec3::ZERO));
        assert!(matches!(r, Err(SceneError::ProtectedPath(_))), "{r:?}");
        assert!(!target.exists());
    }

    #[test]
    fn bench_reports_after_duration() {
        let mut b = Bench::new(1.0);
        let mut out = None;
        for i in 0..=100 {
            out = b.tick(i as f64 * 0.01);
            if out.is_some() {
                break;
            }
        }
        let r = out.expect("Bericht nach 1 s");
        assert!(r.contains("100.0 FPS"), "{r}");
    }

    #[test]
    fn speed_formatting() {
        assert_eq!(fmt_speed(30.0), "30");
        assert_eq!(fmt_speed(0.5), "0.5");
    }
}
