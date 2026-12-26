//! Die App-Shell: Menüleiste, Dock-Bereich, OS-Fenster, Statusleiste, Persistenz.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use egui_dock::DockArea;
use egui_phosphor::regular as icons;
use scene::{MapDocument, SaveOptions, SceneError};

use crate::actions;
use crate::bench::Bench;
use crate::camera::{step_speed, EditorCamera, NavSettings};
use crate::config::{config_path, AppConfig};
use crate::keybinds::{Command, Gesture, Keybinds};
use crate::loader::{LoadJob, LoadedMap};
use crate::logging::LogBuffer;
use crate::panels::{console::ConsoleState, viewport::ViewportState, EditorTabViewer, ObjectEdit, OpenMap, PanelRequest, PanelState};
use crate::references::RefLibrary;
use crate::render_sync::RenderSync;
use crate::settings::{self, Settings, SettingsWindow};
use crate::textures::TextureManager;
use crate::viewport_render::{self, ViewportResources};
use crate::workspace::{ClosedPlace, Preset, Tab, TabLocation, WorkspaceLayout};
use crate::APP_NAME;

/// Name des eingebauten Skripts hinter „Auf Terrain setzen“.
const PLACE_ON_TERRAIN: &str = "Place Objects on Terrain";

mod view_menu;
mod replace;
pub mod transfer;
mod freeze;
mod navmesh;
mod export;
mod mod_project;
pub(crate) mod window_drag;

/// Aktion, die nach der Rückfrage "Ungespeicherte Änderungen" ausgeführt wird.
#[derive(Clone, Debug, PartialEq)]
pub enum PendingAction {
    /// Neue, leere I3D.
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

fn save_png(path: &std::path::Path, image: &egui::ColorImage) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut png = png::Encoder::new(file, image.size[0] as u32, image.size[1] as u32);
    png.set_color(png::ColorType::Rgba);
    png.write_header()?.write_image_data(image.as_raw())?;
    Ok(())
}

fn references_ready(pending: usize, integrating: bool) -> bool {
    pending == 0 && !integrating
}

pub struct BetterGeApp {
    /// Gezogene Positionen der Skriptfenster (pro Titel).
    script_window_pos: crate::script_windows::Positions,
    config: AppConfig,
    layout: WorkspaceLayout,
    panels: PanelState,
    requests: Vec<PanelRequest>,
    fps: FpsCounter,
    multi_viewport: bool,
    /// Startgeometrie der OS-Fenster (Builder bleibt stabil, damit egui nicht gegen den Nutzer ankämpft).
    os_spawn: HashMap<u64, egui::ViewportBuilder>,
    /// Innenfläche jedes Fensters in Bildschirmkoordinaten (Ziel beim Ziehen von Tabs über Fenstergrenzen).
    window_rects: HashMap<TabLocation, egui::Rect>,
    /// Neu erzeugte OS-Fenster, die ab dem Zeitpunkt nach vorne geholt werden.
    os_raise: Vec<(egui::ViewportId, f64)>,
    /// Tab, der gerade über einem anderen Fenster gezogen wird.
    cross_drag: Option<window_drag::CrossDrag>,
    save_dialog: Option<String>,
    replace: Option<replace::Dialog>,
    /// Werkzeug „Attribute übertragen“ (solange eingeschaltet).
    transfer: Option<transfer::Tool>,
    quick_copy: Option<transfer::Quick>,
    freeze: freeze::Dialog,
    navmesh: navmesh::Dialog,
    settings_window: Option<SettingsWindow>,
    show_controls_help: bool,
    show_about: bool,
    scripts: crate::scripts::ScriptList,
    toolbar_icons: crate::toolbar_icons::IconCache,
    load_job: Option<LoadJob>,
    /// Rückfrage wegen ungespeicherter Änderungen.
    confirm: Option<PendingAction>,
    /// Schließen wurde bestätigt (kein erneutes Nachfragen).
    allow_close: bool,
    error_dialog: Option<String>,
    conversion: Option<mod_project::Dialog>,
    new_mod: Option<crate::new_mod::Dialog>,
    model_import: Option<crate::model_dialog::Dialog>,
    mod_desc: Option<PathBuf>,
    ui_script: Option<crate::ui_script::UiScript>,
    title: String,
    wgpu_ok: bool,
    vertex_check: crate::vertex_check::Validation,
    /// Instanzen beim nächsten Sync komplett hochladen (nach Neu-Extraktion außerhalb von sync_render).
    force_instance_upload: bool,
    /// terrainDecal-Projektionen neu aufbauen (Darstellungsoption geändert).
    decals_dirty: bool,
    environment: crate::environment::EnvironmentPreview,
    /// Einzelne Projektionen, die nach einer Bewegung neu aufs Terrain gelegt werden.
    decal_queue: crate::terrain_decals::DecalQueue,
    /// Kamera aus der Kommandozeile (wird nach dem ersten Laden statt `persp` gesetzt).
    start_camera: Option<[f32; 5]>,
    active_camera: crate::active_camera::ActiveCamera,
    /// Abgetrennte Teile des Ansicht-Menüs.
    torn_menus: Vec<view_menu::ViewPart>,
    /// `--bench`: läuft, sobald die Map (inkl. Texturen) geladen ist.
    bench: Option<Bench>,
    /// `--screenshot`: Ziel des Bilds am Ende des Benchmarks.
    screenshot: Option<PathBuf>,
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
    arena_hint: Option<crate::loader::ArenaHint>,
    shaders_pending: bool,
    preload: Option<crate::textures::Preload>,
    /// „Neu“ bestätigt: leere Map im nächsten Frame einsetzen (braucht den wgpu-Zustand des Frames).
    new_map_pending: bool,
    /// Sitzung mit Blender (Datei → In Blender öffnen).
    blender: crate::blender_link::BlenderLink,
    /// GPU-Fehler/Geräteverlust (siehe `gpu_guard`); `gpu_lost_shown`: Hinweis schon angezeigt.
    gpu_health: Option<std::sync::Arc<crate::gpu_guard::GpuHealth>>,
    gpu_lost_shown: bool,
}

impl BetterGeApp {
    pub fn new(cc: &eframe::CreationContext<'_>, logs: LogBuffer, config: AppConfig, cli: crate::CliArgs, load_job: Option<LoadJob>, started: std::time::Instant) -> Self {
        let crate::CliArgs { camera: start_camera, bench, bench_move, bench_edit, select, reloads, screenshot, ui_script, .. } = cli;
        let ui_script = ui_script.and_then(|p| match crate::ui_script::UiScript::load(&p) {
            Ok(s) => Some(s),
            Err(e) => {
                tracing::error!("--ui-script {e}");
                None
            }
        });
        let ctx = &cc.egui_ctx;
        logs.set_repaint_context(ctx.clone());

        let mut fonts = egui::FontDefinitions::default();
        egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
        ctx.set_fonts(fonts);
        config.theme().apply(ctx);

        let mut supports_wireframe = false;
        let gpu_features = cc.wgpu_render_state.as_ref().map(|rs| rs.device.features()).unwrap_or_default();
        let mut textures = None;
        let gpu_health = cc.wgpu_render_state.as_ref().map(|rs| crate::gpu_guard::install(&rs.device));
        let has_wgpu = match cc.wgpu_render_state.as_ref() {
            Some(rs) => {
                let mut res = ViewportResources::new(rs);
                res.load_environment(rs, &config.game_dir);
                let wake = ctx.clone();
                res.scene.set_shader_notify(std::sync::Arc::new(move || wake.request_repaint()));
                supports_wireframe = res.scene.supports_wireframe();
                let c = ctx.clone();
                textures = Some(TextureManager::new(res.scene.texture_caps(), config.texture_max_size, std::sync::Arc::new(move || c.request_repaint())));
                rs.renderer.write().callback_resources.insert(res);
                let info = rs.adapter.get_info();
                tracing::info!("{}", t!("GPU: {} ({:?}), output format {:?}", info.name, info.backend, rs.target_format));
                true
            }
            None => {
                tracing::error!("{}", t!("No wgpu renderer available – viewport disabled"));
                false
            }
        };

        // Bildschirmfotos eines Skripts zeigen nur das Hauptfenster: Fenster dort andocken statt frei öffnen.
        let multi_viewport = !ctx.embed_viewports() && ui_script.is_none();
        let mut layout = config
            .current_layout
            .clone()
            .unwrap_or_else(|| Self::layout_by_name(&config, &config.active_workspace).unwrap_or_else(|| Preset::Map.layout()));
        if ui_script.is_some() && crate::background::active() {
            layout.os_windows.iter().map(|w| w.id).collect::<Vec<_>>().into_iter().for_each(|id| layout.redock(id));
        }
        layout.translate();

        let panels = PanelState {
            theme: config.theme(),
            open: None,
            scenegraph: Default::default(),
            object_clipboard: None,
            attributes: Default::default(),
            material: Default::default(),
            textures,
            console: ConsoleState::new(logs),
            python: Default::default(),
            script_editor: Default::default(),
            viewport: ViewportState {
                camera: EditorCamera::default(),
                nav: NavSettings { scheme: config.nav_scheme, speed: config.nav_speed, ..Default::default() },
                hide_selection: false,
                render_settings: {
                    let mut rs = render::RenderSettings::default();
                    config.apply_to_render(&mut rs, supports_wireframe);
                    rs
                },
                scene_lights: Default::default(),
                light_conditions: None,
                light_nodes: Default::default(),
                has_wgpu,
                stats: Default::default(),
                last_outcome: Default::default(),
                navigating: false,
                show_polycount: config.show_polycount,
                supports_wireframe,
                gpu_features,
                loading: None,
                last_pick_ms: None,
                gizmo: config.gizmo,
                gizmo_drag: None,
                splines: Default::default(),
                placing: false,
                asset_drop: Default::default(),
                view: config.view,
                icons: Default::default(),
                blender_transforms: config.blender_transforms,
                blender_z_up_keys: config.blender_z_up_keys,
                transform_guides: config.transform_guides,
                modal_transform: None,
                modal_click: None,
                modal_seen: false,
                gizmo_hover: None,
                settings_changed: false,
                fields: crate::field_overlay::FieldViewState::new(),
                plane_overlay: Default::default(),
                roads: crate::road_overlay::RoadViewState::new(),
                height_preview: Default::default(),
                physics: Default::default(),
                navmeshes: Default::default(),
                manipulators: Default::default(),
                surfaces: Default::default(),
                overlay_lines: Default::default(),
                placeables: Default::default(),
                brush: crate::terrain_brush::BrushState::with_config(config.brushes.clone()),
            },
            field_toolkit: Default::default(),
            road_toolkit: Default::default(),
            map_check: Default::default(),
            map_placeables: Default::default(),
            placeable_toolkit: Default::default(),
            mod_data: Default::default(),
            ground_textures: Default::default(),
            foliage_layers: Default::default(),
            procedural: Default::default(),
            animation: Default::default(),
            asset_browser: crate::panels::asset_browser::AssetBrowserState::with_settings(config.assets.clone()),
            icons: crate::panels::icons::IconsState::new(config.icons.clone()),
            mesh_viewer: crate::panels::mesh_viewer::MeshViewerState::new(cc.wgpu_render_state.clone()),
            environment: Default::default(),
        };
        tracing::info!("{}", t!("{APP_NAME} started – workspace \"{}\"", config.active_workspace));

        tracing::info!("{}", t!("Renderer initialized after {} ms", started.elapsed().as_millis()));
        let preload = if has_wgpu { crate::textures::Preload::start(config.paths(),ctx.clone()) } else {None};
        let mut app = Self {
            preload,
            config,
            layout,
            panels,
            requests: Vec::new(),
            fps: FpsCounter::default(),
            multi_viewport,
            os_spawn: HashMap::new(),
            window_rects: HashMap::new(),
            os_raise: Vec::new(),
            cross_drag: None,
            save_dialog: None,
            script_window_pos: Default::default(),
            replace: None,
            transfer: None,
            quick_copy: None,
            freeze: Default::default(),
            navmesh: Default::default(),
            settings_window: None,
            show_controls_help: false,
            show_about: false,
            scripts: crate::scripts::ScriptList::default(),
            toolbar_icons: Default::default(),
            load_started: Some(started),
            load_job,
            confirm: None,
            allow_close: false,
            error_dialog: None,
            conversion: None,
            new_mod: None,
            model_import: None,
            mod_desc: None,
            ui_script,
            title: String::new(),
            wgpu_ok: has_wgpu,
            vertex_check: Default::default(),
            force_instance_upload: false,
            decals_dirty: false,
            environment: Default::default(),
            decal_queue: Default::default(),
            start_camera,
            active_camera: Default::default(),
            torn_menus: Vec::new(),
            bench: bench.map(|d| Bench::new(d, reloads, bench_move, bench_edit)),
            screenshot,
            materials_dirty: false,
            render_state: cc.wgpu_render_state.clone(),
            start_select: select,
            refs_reported: false,
            arena_hint: None,
            shaders_pending: false,
            render_ctx: Some(ctx.clone()),
            new_map_pending: false,
            blender: Default::default(),
            gpu_health,
            gpu_lost_shown: false,
        };
        app.apply_streaming();
        app
    }

    fn layout_by_name(config: &AppConfig, name: &str) -> Option<WorkspaceLayout> {
        Preset::by_name(name)
            .map(|p| p.layout())
            .or_else(|| config.saved_workspaces.get(name).cloned())
    }

    fn switch_workspace(&mut self, name: &str) {
        if let Some(l) = Self::layout_by_name(&self.config, name) {
            self.layout = l;
            self.os_spawn.clear();
            self.config.active_workspace = name.to_string();
            tracing::info!(success = true, "{}", t!("Workspace \"{name}\" loaded"));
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
        self.config.read_from_render(&v.render_settings);
        if let Some(o) = &self.panels.open {
            self.config.environment = Some(o.map.environment().preview.clone());
        }
        self.config.show_polycount = v.show_polycount;
        self.config.gizmo = v.gizmo;
        self.config.view = v.view;
        self.config.brushes = v.brush.cfg.clone();
        self.config.assets = self.panels.asset_browser.settings.clone();
        self.config.icons = self.panels.icons.settings.clone();
        self.config.current_layout = Some(self.layout.clone());
    }

    fn persist(&mut self) -> bool {
        self.sync_config();
        if self.bench.is_some() {
            return true; // Benchmarks lassen Einstellungen und zuletzt geöffnete Dateien unberührt
        }
        match self.config.save() {
            Ok(()) => true,
            Err(error) => {
                tracing::error!("{}", t!("Could not save settings: {error}"));
                false
            }
        }
    }

    // ------------------------------------------------------------------ Menü

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(t!("File"), |ui| self.file_menu(ui));
            ui.menu_button(t!("Edit"), |ui| self.edit_menu(ui));
            ui.menu_button(t!("Create"), |ui| self.insert_menu(ui));
            ui.menu_button(t!("View"), |ui| self.view_menu(ui));
            ui.menu_button(t!("Scripts"), |ui| self.scripts_menu(ui));
            ui.menu_button(t!("Window"), |ui| self.window_menu(ui));
            ui.menu_button(t!("Help"), |ui| {
                if ui.button(t!("{} Controls", icons::MOUSE)).clicked() {
                    self.show_controls_help = true;
                    ui.close();
                }
                if ui.button(t!("{} Show configuration file", icons::FILE)).clicked() {
                    self.show_config_file();
                    ui.close();
                }
                if ui.button(t!("{} Show log file", icons::FOLDER_OPEN)).clicked() {
                    match crate::file_log::reveal() {
                        Ok(p) => tracing::info!("{}", t!("Log file: {}", p.display())),
                        Err(e) => tracing::error!("{}", t!("Open log folder: {e}")),
                    }
                    ui.close();
                }
                ui.separator();
                if ui.button(t!("{} About {APP_NAME}", icons::INFO)).clicked() {
                    self.show_about = true;
                    ui.close();
                }
            });
        });
    }

    /// Hilfe → „Konfigurationsdatei anzeigen“: erst speichern, damit die Datei sicher existiert.
    fn show_config_file(&mut self) {
        let Some(path) = config_path() else { return tracing::warn!("{}", t!("No configuration directory")) };
        self.persist();
        let file = path.is_file().then_some(path.as_path());
        match crate::file_log::show_in_explorer(file, path.parent().unwrap_or(&path)) {
            Ok(()) => tracing::info!("{}", t!("Configuration: {}", path.display())),
            Err(e) => tracing::error!("{}", t!("Open configuration folder: {e}")),
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        // Skripte nur einlesen, wenn welche angeheftet sind.
        let pinned = self.config.toolbar.items.iter().any(|i| matches!(i, crate::toolbar::ToolbarItem::Script(_)));
        let scripts = if pinned { self.script_entries() } else { Vec::new() };
        let open = self.panels.open.as_ref();
        let v = &self.panels.viewport;
        let tctx = crate::toolbar::ToolbarContext {
            loading: self.load_job.is_some(),
            has_map: open.is_some(),
            undo: open.and_then(|o| o.map.undo_label()).map(str::to_string),
            redo: open.and_then(|o| o.map.redo_label()).map(str::to_string),
            gizmo: v.gizmo,
            brush: v.brush.active.then_some(v.brush.cfg.tab),
            has_selection: open.is_some_and(|o| !o.map.selection.is_empty()),
            transfer: self.transfer.is_some(),
            wireframe: v.render_settings.wireframe,
            supports_wireframe: v.supports_wireframe,
            collisions: v.view.show.physics,
            lights: v.view.show.lights,
            selection_hidden: open.is_some_and(|o| !o.map.selection.is_empty() && !selection_visible(&o.map)),
        };
        let Some(item) = crate::toolbar::show(ui, &self.config.toolbar, &tctx, &self.config.keybinds, &scripts, &mut self.toolbar_icons) else { return };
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
            T::TransferAttributes => self.toggle_transfer(),
            T::Duplicate => self.panels.edit_objects(ui.ctx(), ObjectEdit::Duplicate),
            T::Group => self.group_selection(),
            T::Hide => self.toggle_selection_visibility(),
            T::Lights => {
                let show = &mut self.panels.viewport.view.show;
                show.lights = !show.lights;
                ui.ctx().request_repaint();
                self.persist();
            }
            T::PlaceOnTerrain => {
                let script = scripting::builtin_scripts().into_iter().find(|s| s.name == PLACE_ON_TERRAIN);
                self.run_script(&script.expect("eingebautes Skript"));
            }
            T::Script(key) => {
                if let Some(entry) = scripts.iter().find(|s| s.key == key) {
                    self.run_script(&entry.script);
                }
            }
            T::Blender => {
                let selection = self.panels.open.as_ref().is_some_and(|o| !o.map.selection.is_empty());
                self.open_in_blender(ui.ctx(), selection);
            }
            T::Wireframe => {
                let s = &mut self.panels.viewport.render_settings;
                s.wireframe = !s.wireframe;
                ui.ctx().request_repaint();
                self.persist();
            }
            T::Collisions => {
                let show = &mut self.panels.viewport.view.show;
                show.physics = !show.physics;
                ui.ctx().request_repaint();
                self.persist();
            }
            item if item.brush_tab().is_some() => {
                let tab = item.brush_tab().expect("geprüft");
                let was_open = self.layout.is_open(Tab::TerrainBrushes);
                let b = &mut self.panels.viewport.brush;
                b.active &= was_open;
                b.window_open = true;
                b.toggle_tab(tab);
                // Mit dem Pinsel kommen seine Einstellungen nach vorn, auch wenn der Tab hinter einem anderen liegt.
                if b.active {
                    self.show_tab(ui.ctx(), Tab::TerrainBrushes);
                }
            }
            item => {
                if crate::toolbar::apply_gizmo(&item, &mut self.panels.viewport.gizmo) {
                    self.persist();
                }
            }
        }
    }

    fn script_entries(&mut self) -> Vec<crate::toolbar_icons::ScriptEntry> {
        let (standard, user) = self.scripts.get();
        crate::toolbar_icons::script_entries(standard, user)
    }

    /// Blendet die Auswahl aus bzw. (wenn schon alles ausgeblendet ist) ein.
    fn toggle_selection_visibility(&mut self) {
        let Some(open) = &mut self.panels.open else { return };
        let map = &mut open.map;
        let result = if selection_visible(map) { crate::actions::hide_selection(map) } else { crate::actions::show_selection(map) };
        if let Err(e) = result {
            tracing::error!("{}", t!("Visibility: {e}"));
        }
    }

    /// Legt die Auswahl in eine neue Transform Group und startet das Umbenennen.
    fn group_selection(&mut self) {
        let Some(open) = &mut self.panels.open else { return };
        match open.map.group_nodes(&open.map.selection.nodes().to_vec(), "Group") {
            Ok(_) => self.panels.scenegraph.request_rename = true,
            Err(e) => tracing::error!("{}", t!("Group: {e}")),
        }
    }

    fn file_menu(&mut self, ui: &mut egui::Ui) {
        let loading = self.load_job.is_some();
        let has_map = self.panels.open.is_some();
        if ui.add_enabled(!loading, egui::Button::new(t!("{} New I3D", icons::FILE_PLUS)).shortcut_text(self.config.keybinds.text(Command::New))).clicked() {
            ui.close();
            self.request(ui.ctx(), PendingAction::New);
        }
        if ui.add_enabled(!loading, egui::Button::new(t!("{} Open…", icons::FOLDER_OPEN)).shortcut_text(self.config.keybinds.text(Command::Open))).clicked() {
            ui.close();
            self.request(ui.ctx(), PendingAction::Open(None));
        }
        let current = self.panels.open.as_ref().and_then(|o| o.map.path()).map(Path::to_owned);
        if ui.add_enabled(!loading && current.is_some(), egui::Button::new(t!("{} Reload", icons::CLOCK_COUNTER_CLOCKWISE))).clicked() {
            ui.close();
            self.request(ui.ctx(), PendingAction::Open(current));
        }
        if ui.add_enabled(has_map && !loading, egui::Button::new(t!("{} Save", icons::FLOPPY_DISK)).shortcut_text(self.config.keybinds.text(Command::Save))).clicked() {
            ui.close();
            self.save(false);
        }
        if ui
            .add_enabled(has_map && !loading, egui::Button::new(t!("{} Save as…", icons::FLOPPY_DISK_BACK)).shortcut_text(self.config.keybinds.text(Command::SaveAs)))
            .clicked()
        {
            ui.close();
            self.save(true);
        }
        ui.separator();
        let has_selection = self.panels.open.as_ref().is_some_and(|o| !o.map.selection.nodes().is_empty());
        if ui
            .add_enabled(!loading, egui::Button::new(t!("{} Open mod…", icons::FOLDER_OPEN)))
            .on_hover_text(t!("Open a modDesc.xml or extract a ZIP into a new working folder next to the archive"))
            .clicked()
        {
            ui.close();
            if let Some(p) = self.file_picker().add_filter(t!("Mod"), &["zip", "xml"]).set_title(t!("Open ZIP or modDesc.xml")).pick_file() {
                match mod_project::begin(&p, &self.config.paths(), &mut self.conversion) {
                    Ok(Some(scene)) => self.request(ui.ctx(), PendingAction::Open(Some(scene))),
                    Ok(None) => {}
                    Err(e) => self.error_dialog = Some(e.to_string()),
                }
            }
        }
        if ui
            .add_enabled(!loading, egui::Button::new(t!("{} New mod from game content…", icons::PACKAGE)))
            .on_hover_text(t!("Create your own mod from a base game vehicle or building"))
            .clicked()
        {
            ui.close();
            self.new_mod = Some(crate::new_mod::Dialog::new(self.config.new_mod.clone(), &self.config.paths()));
        }
        ui.separator();
        for (reference, label, hint) in [
            (false, t!("Import…"), t!("Import I3D, glTF/GLB, FBX or OBJ into the scene")),
            (true, t!("Import as reference…"), t!("Link to an I3D that stays a separate file")),
        ] {
            if ui.add_enabled(has_map && !loading, egui::Button::new(label)).on_hover_text(hint).clicked() {
                ui.close();
                let mut picker = self.file_picker().set_title(label);
                if !reference {
                    let all: Vec<&str> = std::iter::once("i3d").chain(model_import::EXTENSIONS.iter().copied()).collect();
                    picker = picker.add_filter(t!("All models"), &all);
                }
                picker = picker.add_filter("I3D", &["i3d"]);
                if !reference {
                    picker = picker.add_filter("glTF", &["glb", "gltf"]).add_filter("FBX", &["fbx"]).add_filter("OBJ", &["obj"]);
                }
                if let Some(p) = picker.pick_file() {
                    self.import_file(p, reference);
                }
            }
        }
        ui.add_enabled_ui(has_selection && !loading, |ui| {
            ui.menu_button(t!("Export selection"), |ui| {
                for ext in ["i3d", "obj", "fbx"] {
                    if ui.button(format!("{}…", ext.to_uppercase())).clicked() {
                        ui.close();
                        self.export_selection(ext, false);
                    }
                }
            });
            if ui.button(t!("Export selection with files…")).clicked() {
                ui.close();
                self.export_selection("i3d", true);
            }
        });
        ui.separator();
        if ui
            .add_enabled(has_map && !loading, egui::Button::new(t!("{} Open in Blender", icons::CUBE)))
            .on_hover_text(t!("Open the whole scene in the latest Blender version; changes come back via “Send to Better GE”"))
            .clicked()
        {
            ui.close();
            self.open_in_blender(ui.ctx(), false);
        }
        if ui
            .add_enabled(has_map && !loading && has_selection, egui::Button::new(t!("{} Open selection in Blender", icons::CUBE_FOCUS)))
            .on_hover_text(t!("Open the selected objects and their children in Blender"))
            .clicked()
        {
            ui.close();
            self.open_in_blender(ui.ctx(), true);
        }
        ui.separator();
        ui.add_enabled_ui(!loading && !self.config.recent_files.is_empty(), |ui| {
            ui.menu_button(t!("{} Recent files", icons::CLOCK_COUNTER_CLOCKWISE), |ui| {
                // Netzlaufwerke können langsam antworten: nicht in jedem Bild nachsehen.
                let now = ui.input(|i| i.time);
                let id = ui.id().with("recent");
                let known = ui.data(|d| d.get_temp::<(f64, Vec<bool>)>(id));
                let known = known.filter(|(at, list)| now - at < 5.0 && list.len() == self.config.recent_files.len());
                let (_, exists) = known.unwrap_or_else(|| {
                    let list = (now, self.config.recent_files.iter().map(|p| p.exists()).collect::<Vec<_>>());
                    ui.data_mut(|d| d.insert_temp(id, list.clone()));
                    list
                });
                for (p, exists) in self.config.recent_files.clone().into_iter().zip(exists) {
                    let r = ui.add_enabled(exists, egui::Button::new(p.display().to_string()));
                    if r.clicked() {
                        ui.close();
                        self.request(ui.ctx(), PendingAction::Open(Some(p.clone())));
                    }
                }
                ui.separator();
                if ui.button(t!("Clear list")).clicked() {
                    self.config.recent_files.clear();
                    self.persist();
                    ui.close();
                }
            });
        });
    }

    /// I3D direkt importieren, andere Modelle über ihren Dialog.
    fn import_file(&mut self, file: PathBuf, reference: bool) {
        let Some(open) = &mut self.panels.open else { return };
        if !reference && model_import::is_model(&file) {
            self.model_import = Some(crate::model_dialog::Dialog::new(file, &self.config.model_import));
            return;
        }
        match open.map.import_i3d(&file, reference) {
            Ok(nodes) => tracing::info!(success = true, "{}", t!("{} roots imported: {}", nodes.len(), file.display())),
            Err(e) => self.error_dialog = Some(e.to_string()),
        }
    }

    fn file_picker(&self) -> crate::file_dialog::FileDialog {
        let d = crate::file_dialog::FileDialog::new();
        if let Some(dir) = self.last_dir() {
            crate::file_dialog::with_dir(d, &dir)
        } else {
            d
        }
    }

    fn export_selection(&mut self, ext: &str, bundle: bool) {
        let picker = self.file_picker().add_filter(ext.to_uppercase(), &[ext]).set_file_name(t!("Selection.{ext}"));
        let Some(mut path) = picker.save_file() else { return };
        if path.extension().is_none() {
            path.set_extension(ext);
        }
        if !path.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
            self.error_dialog = Some(t!("Please use the extension .{ext}"));
            return;
        }
        if let Some(o) = &self.panels.open {
            if let Err(e) = export::selection(&o.map, &path, bundle) {
                self.error_dialog = Some(e.to_string());
            }
        }
    }

    /// Datei → In Blender öffnen (`selection`: nur die ausgewählten Teilbäume).
    fn open_in_blender(&mut self, ctx: &egui::Context, selection: bool) {
        let Some(o) = self.panels.open.as_ref() else { return };
        let roots = if selection { o.map.top_level(o.map.selection.nodes()) } else { Vec::new() };
        if selection && roots.is_empty() {
            return;
        }
        self.blender.open(&o.map, &roots, self.config.blender_path.clone(), self.config.game_dir.clone(), ctx);
    }

    /// Menü „Erstellen“ (wie GE „Create“): alles am Ursprung, oberste Szenenebene, ein Undo-Schritt.
    fn insert_menu(&mut self, ui: &mut egui::Ui) {
        use scene::{InsertKind, Primitive};
        let has_map = self.panels.open.is_some();
        let mut pick = None;
        for kind in [InsertKind::TransformGroup, InsertKind::Camera, InsertKind::AudioSource, InsertKind::Spline] {
            if ui.add_enabled(has_map, egui::Button::new(kind.label())).clicked() {
                pick = Some(kind);
            }
        }
        ui.add_enabled_ui(has_map, |ui| {
            ui.menu_button(t!("Light"), |ui| {
                for kind in [InsertKind::Light, InsertKind::SpotLight, InsertKind::DirectionalLight] {
                    if ui.button(kind.label()).clicked() {
                        pick = Some(kind);
                    }
                }
            });
        });
        if ui.add_enabled(has_map, egui::Button::new(InsertKind::SplineSurface.label())).clicked() {
            pick = Some(InsertKind::SplineSurface);
        }
        if ui.add_enabled(has_map, egui::Button::new(t!("Navigation mesh…"))).clicked() {
            self.navmesh.open = true;
            ui.close();
        }
        if ui.add_enabled(has_map, egui::Button::new(InsertKind::Note.label())).clicked() {
            pick = Some(InsertKind::Note);
        }
        if ui.add_enabled(has_map, egui::Button::new(t!("PP height manipulator…"))).clicked() {
            ui.close();
            self.insert_height_manipulator();
        }
        ui.add_enabled_ui(has_map, |ui| {
            ui.menu_button(t!("Primitives"), |ui| {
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

    /// Wie im GE zuerst die Höhen-Map wählen, dann den Manipulator am Ursprung anlegen.
    fn insert_height_manipulator(&mut self) {
        let Some(file) = self.file_picker().add_filter(t!("Height map (PNG, 16-bit grayscale)"), &["png"]).set_title(t!("Choose height map")).pick_file() else { return };
        let Some(o) = self.panels.open.as_mut() else { return };
        match o.map.insert_height_manipulator(&file) {
            Ok(_) => tracing::info!(success = true, "{}", t!("PP height manipulator inserted at the origin")),
            Err(e) => tracing::error!("{}", t!("Insert PP height manipulator: {e}")),
        }
    }

    fn insert_object(&mut self, kind: scene::InsertKind) {
        let Some(o) = self.panels.open.as_mut() else { return };
        match o.map.insert_object(kind) {
            Ok(_) => tracing::info!(success = true, "{}", t!("{} inserted at the origin", kind.label())),
            Err(e) => tracing::error!("{}", t!("Insert {}: {e}", kind.label())),
        }
    }

    fn edit_menu(&mut self, ui: &mut egui::Ui) {
        let open = self.panels.open.as_mut();
        let (undo, redo, has_sel) = match &open {
            Some(o) => (o.map.undo_label().map(str::to_string), o.map.redo_label().map(str::to_string), !o.map.selection.is_empty()),
            None => (None, None, false),
        };
        let undo_text = match &undo {
            Some(l) => t!("{} Undo: {l}", icons::ARROW_U_UP_LEFT),
            None => t!("{} Undo", icons::ARROW_U_UP_LEFT),
        };
        if ui.add_enabled(undo.is_some(), egui::Button::new(undo_text).shortcut_text(self.config.keybinds.text(Command::Undo))).clicked() {
            self.undo_redo(true);
            ui.close();
        }
        let redo_text = match &redo {
            Some(l) => t!("{} Redo: {l}", icons::ARROW_U_UP_RIGHT),
            None => t!("{} Redo", icons::ARROW_U_UP_RIGHT),
        };
        let redo_keys = format!("{} / {}", self.config.keybinds.text(Command::Redo), self.config.keybinds.text(Command::RedoAlternate));
        if ui.add_enabled(redo.is_some(), egui::Button::new(redo_text).shortcut_text(redo_keys)).clicked() {
            self.undo_redo(false);
            ui.close();
        }
        ui.separator();
        let has_nodes = self.panels.open.as_ref().is_some_and(|o| o.map.selection.nodes().iter().any(|&n| o.map.is_node(n)));
        for (enabled, edit, caption) in [
            (has_nodes, ObjectEdit::Duplicate, t!("Duplicate")),
            (has_nodes, ObjectEdit::Copy, t!("Copy")),
            (self.panels.object_clipboard.is_some(), ObjectEdit::Paste, t!("Insert")),
        ] {
            if ui.add_enabled(enabled, egui::Button::new(caption).shortcut_text(self.config.keybinds.text(edit.into()))).clicked() {
                self.panels.edit_objects(ui.ctx(), edit);
                ui.close();
            }
        }
        ui.separator();
        self.edit_menu_objects(ui, has_nodes);
        ui.separator();
        if let Some(open) = &mut self.panels.open {
            if ui.button(t!("{} Create camera from current view", icons::VIDEO_CAMERA)).clicked() {
                if let Err(e) = create_camera(&mut open.map, self.panels.viewport.camera) {
                    tracing::error!("{}", t!("Create camera: {e}"));
                }
                ui.close();
            }
        }
        if ui.add_enabled(has_sel, egui::Button::new(t!("{} Transfer attributes…", icons::PAINT_ROLLER))).clicked() {
            self.open_transfer(None);
            ui.close();
        }
        if ui.add_enabled(self.panels.open.is_some(), egui::Button::new(t!("Replace…"))).clicked() {
            self.open_replace();
            ui.close();
        }
        if ui.add_enabled(has_sel, egui::Button::new(t!("{} Delete", icons::TRASH)).shortcut_text(self.config.keybinds.text(Command::Delete))).clicked() {
            self.delete_selection();
            ui.close();
        }
        if ui.add_enabled(has_sel, egui::Button::new(t!("{} Rename", icons::PENCIL_SIMPLE)).shortcut_text(self.config.keybinds.text(Command::Rename))).clicked() {
            self.panels.scenegraph.request_rename = true;
            ui.close();
        }
        if ui.add_enabled(has_sel, egui::Button::new(t!("{} Focus selection", icons::CROSSHAIR)).shortcut_text(self.config.keybinds.text(Command::Focus))).clicked() {
            self.focus_selection();
            ui.close();
        }
        if ui.add_enabled(has_sel, egui::Button::new(t!("{} Place at click position", icons::MAP_PIN)).shortcut_text(self.config.keybinds.text(Command::PlaceAtClick))).clicked() {
            self.panels.viewport.placing = true;
            ui.close();
        }
        ui.separator();
        if ui.button(t!("{} Settings…", icons::GEAR)).clicked() {
            self.sync_config();
            let mut window = SettingsWindow::new(&self.config);
            window.scripts = self.script_entries();
            self.toolbar_icons = Default::default();
            if let Some(o) = &self.panels.open {
                window.terrain_layers = o.terrain_tex.layers.as_ref().map(|l| l.layers.iter().map(|x| x.name.clone()).collect()).unwrap_or_default();
                window.auto_layer = window.terrain_layers.get(o.terrain_tex.fallback_index("")).cloned();
            }
            self.settings_window = Some(window);
            ui.close();
        }
    }

    /// Gruppieren, Sichtbarkeit und Freeze: dieselben Aktionen wie im Rechtsklickmenü des Scenegraph.
    fn edit_menu_objects(&mut self, ui: &mut egui::Ui, has_nodes: bool) {
        let Some(open) = &mut self.panels.open else { return };
        let map = &mut open.map;
        let group = ui
            .add_enabled(has_nodes, egui::Button::new(t!("{} Group", icons::FOLDER_PLUS)))
            .on_hover_text(t!("Puts the selection into a new transform group"));
        let grouped = group.clicked();
        let visible = !has_nodes || selection_visible(map);
        let button = egui::Button::new(format!("{} {}", icons::EYE, if visible { t!("Hide") } else { t!("Show") }));
        let button = if visible { button.shortcut_text(self.config.keybinds.text(Command::Hide)) } else { button };
        let hide = ui.add_enabled(has_nodes, button).clicked();
        let all = ui
            .add_enabled(has_nodes, egui::Button::new(t!("{} Show with children", icons::EYE)))
            .on_hover_text(t!("Makes the selection and everything below it visible"));
        if all.clicked() {
            match crate::actions::show_with_children(map, &map.selection.nodes().to_vec()) {
                Ok(n) => tracing::info!(success = true, "{}", t!("{n} object(s) shown")),
                Err(e) => tracing::error!("{}", t!("Show: {e}")),
            }
            ui.close();
        }
        let freeze = ui
            .add_enabled(has_nodes, egui::Button::new(t!("{} Freeze transformations…", icons::ARROW_COUNTER_CLOCKWISE)))
            .on_hover_text(t!("Sets position, rotation or scale to 0 or 1; the object still looks the same"));
        if freeze.clicked() {
            self.panels.scenegraph.request = Some(crate::panels::scenegraph::Request::Freeze);
            ui.close();
        }
        if hide {
            self.toggle_selection_visibility();
            ui.close();
        }
        if grouped {
            self.group_selection();
            ui.close();
        }
    }

    /// Menü „Skripte“: Standard- und Nutzerskripte (Ordner = Untermenüs); ein Lauf = ein Undo-Schritt.
    fn scripts_menu(&mut self, ui: &mut egui::Ui) {
        let has_map = self.panels.open.is_some();
        let (standard, user) = self.scripts.get();
        let (standard, user) = (standard.clone(), user.clone());
        let mut run = None;
        if ui.button(t!("{} Open script editor", icons::CODE)).on_hover_text(t!("View, write and run scripts")).clicked() {
            self.show_tab(ui.ctx(), Tab::ScriptEditor);
            ui.close();
        }
        ui.separator();
        ui.menu_button(format!("{} {}", icons::FOLDER, standard.name), |ui| script_folder_menu(ui, &standard, has_map, &mut run));
        ui.menu_button(format!("{} {}", icons::FOLDER, user.name), |ui| {
            if user.is_empty() {
                ui.label(RichText::new(t!("No custom scripts yet")).weak());
                ui.label(RichText::new(t!("Put *.py files into the user script folder, subfolders become submenus")).weak().small());
            }
            script_folder_menu(ui, &user, has_map, &mut run);
        });
        if let Some(script) = run {
            ui.close();
            self.run_script(&script);
        }
        ui.separator();
        if ui.button(t!("Reload script environment"))
            .on_hover_text(t!("Reloads all scripts and resets the variables of the Python console."))
            .clicked()
        {
            self.scripts = Default::default();
            let count = self.scripts.len();
            self.panels.python.reset_session();
            // Ein laufendes Ziehen in einem Skriptfenster vorher abschließen (offener Undo-Schritt).
            with_script_context(self.panels.open.as_mut(), |c| scripting::ui::dispatch(scripting::ui::UiEvent::DragEnd, c));
            scripting::ui::close_all();
            tracing::info!(success = true, "{}", t!("Script environment reloaded ({count} scripts)"));
            ui.close();
        }
        if ui.button(t!("{} Open user script folder", icons::FOLDER_OPEN)).clicked() {
            match crate::scripts::open_user_dir() {
                Ok(dir) => tracing::info!("{}", t!("Script folder: {}", dir.display())),
                Err(e) => tracing::error!("{}", t!("Script folder: {e}")),
            }
            ui.close();
        }
    }

    /// `false` bei einem Fehler (steht im Log).
    fn run_script(&mut self, script: &scripting::Script) -> bool {
        if self.panels.open.is_none() {
            return false;
        }
        let result = with_script_context(self.panels.open.as_mut(), |ctx| scripting::run(script, ctx.expect("Map offen")));
        let ok = result.is_ok();
        match result {
            Ok(out) => {
                for l in &out.lines {
                    tracing::info!("[{}] {l}", script.name);
                }
                tracing::info!(success = true, "{}", t!("Script “{}” executed", script.name));
            }
            Err(e) => {
                for l in &e.lines {
                    tracing::info!("[{}] {l}", script.name);
                }
                tracing::error!("{}", t!("Script “{}” failed (undone): {}", script.name, e.message));
            }
        }
        ok
    }

    /// Fenster der Python-Skripte zeichnen und ihre Callbacks ausführen.
    fn script_windows(&mut self, ctx: &egui::Context) {
        let theme = self.panels.theme.clone();
        for event in crate::script_windows::show(ctx, &theme, &mut self.script_window_pos) {
            let Some(d) = with_script_context(self.panels.open.as_mut(), |c| scripting::ui::dispatch(event, c)) else { continue };
            match d.result {
                Ok(out) => {
                    for l in &out.lines {
                        tracing::info!("[{}] {l}", d.title);
                    }
                }
                Err(e) => {
                    for l in &e.lines {
                        tracing::info!("[{}] {l}", d.title);
                    }
                    tracing::error!("{}", t!("Script window “{}”: error (undone): {}", d.title, e.message));
                }
            }
        }
        if let Some(text) = scripting::ui::take_clipboard() {
            ctx.copy_text(text);
        }
    }

    /// Fenster ein-/ausblenden. Ein geschlossenes Fenster erscheint dort wieder, wo es zuletzt war (angedockt oder als
    /// eigenes OS-Fenster). Beim ersten Öffnen erscheinen große Werkzeugfenster (z. B. Ground Textures) als freies
    /// Fenster mittig über dem Editor, alle anderen angedockt.
    /// Öffnet ein Fenster an seinem gewohnten Platz oder holt es nach vorn, auch wenn es frei hinter dem Editor liegt.
    fn show_tab(&mut self, ctx: &egui::Context, tab: Tab) {
        if !self.layout.is_open(tab) && tab.floating_size().is_some() {
            return self.toggle_tab(ctx, tab);
        }
        self.layout.open_or_focus(tab);
        if let Some(w) = self.layout.os_windows.iter().find(|w| w.dock.find_tab(&tab).is_some()) {
            self.os_raise.push((w.viewport_id(), ctx.input(|i| i.time)));
        }
    }

    fn toggle_tab(&mut self, ctx: &egui::Context, tab: Tab) {
        if !self.multi_viewport || self.layout.is_open(tab) {
            self.layout.toggle(tab);
            return;
        }
        match self.layout.closed_place(tab) {
            Some(ClosedPlace::Floating { pos, size }) => {
                self.layout.open_floating(tab, size, pos);
            }
            Some(ClosedPlace::Docked) => self.layout.toggle(tab),
            None => match tab.floating_size() {
                Some(size) => {
                    let main = ctx.input(|i| i.viewport().outer_rect);
                    let pos = main.map(|r| [r.center().x - size[0] / 2.0, r.center().y - size[1] / 2.0]);
                    self.layout.open_floating(tab, size, pos);
                }
                None => self.layout.toggle(tab),
            },
        }
    }

    fn window_menu(&mut self, ui: &mut egui::Ui) {
        for tab in Tab::MENU.into_iter().filter(|t| t.categories().is_empty()) {
            let mut open = self.layout.is_open(tab);
            if ui.checkbox(&mut open, tab.label()).changed() {
                self.toggle_tab(ui.ctx(), tab);
            }
        }
        ui.separator();
        for cat in crate::workspace::WindowCategory::ALL {
            let tabs = cat.tabs();
            ui.add_enabled_ui(!tabs.is_empty(), |ui| {
                ui.menu_button(format!("{} {}", cat.icon(), cat.label()), |ui| {
                    for tab in tabs {
                        let mut open = self.layout.is_open(tab);
                        if ui.checkbox(&mut open, tab.label()).changed() {
                            self.toggle_tab(ui.ctx(), tab);
                        }
                    }
                })
                .response
                .on_disabled_hover_text(t!("No windows in this category yet"));
            });
        }
        ui.separator();
        ui.label(RichText::new(t!("Workspace")).weak());
        let mut active = self.config.active_workspace.clone();
        if let Some(p) = Preset::by_name(&active) {
            active = p.name().to_string();
        }
        for p in Preset::ALL {
            if ui.selectable_label(active == p.name(), format!("{} {}", icons::LAYOUT, p.label())).clicked() {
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
                    if ui.button(t!("{} Delete", icons::TRASH)).clicked() {
                        self.config.saved_workspaces.remove(&name);
                        if self.persist() {
                            tracing::info!(success = true, "{}", t!("Workspace \"{name}\" deleted"));
                        }
                        ui.close();
                    }
                });
            }
        }
        ui.separator();
        if ui.button(t!("{} Save current layout as…", icons::FLOPPY_DISK)).clicked() {
            let suggestion = if Preset::by_name(&active).is_some() { String::new() } else { active.clone() };
            self.save_dialog = Some(suggestion);
            ui.close();
        }
        if ui.button(t!("{} Reset layout", icons::ARROW_COUNTER_CLOCKWISE)).clicked() {
            self.switch_workspace(&active);
            ui.close();
        }
        if ui.add_enabled(!self.layout.os_windows.is_empty(), egui::Button::new(t!("{} Dock all OS windows", icons::ARROW_SQUARE_IN))).clicked() {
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
                None => t!("– FPS (reactive)").to_string(),
            };
            ui.label(RichText::new(fps).monospace())
                .on_hover_text(t!("Redraws only on input or camera movement (View → Render continuously)."));
            ui.separator();
            if self.blender.active() {
                ui.label(RichText::new(t!("{} Blender", icons::CUBE)))
                    .on_hover_text(t!("Blender session active: “Send to Better GE” in Blender shows the changes here for you to apply"));
                ui.separator();
            }
            let fol = self.panels.viewport.stats.foliage;
            if self.panels.viewport.render_settings.show_foliage && fol.generated > 0 {
                ui.label(RichText::new(t!("Foliage {:.0}k", fol.visible as f64 / 1e3)).monospace())
                    .on_hover_text(t!("{} drawn / {} generated foliage instances in {} cells", fol.visible, fol.generated, fol.cells));
                ui.separator();
            }
            let nav = &mut self.panels.viewport.nav;
            let mut changed = false;
            if ui.button(icons::PLUS).on_hover_text(t!("Faster")).clicked() {
                nav.speed = step_speed(nav.speed, true);
                changed = true;
            }
            if ui.button(icons::MINUS).on_hover_text(t!("Slower")).clicked() {
                nav.speed = step_speed(nav.speed, false);
                changed = true;
            }
            ui.label(t!("Nav. speed {}", fmt_speed(nav.speed)));
            ui.separator();
            ui.label(RichText::new(format!("{} {}", icons::MOUSE, nav.scheme.label())).weak());
            if let (Some(open), Some(node)) = (&mut self.panels.open, self.active_camera.node()) {
                if open.map.is_node(node) {
                    ui.separator();
                    if self.active_camera.detached() {
                        ui.label(t!("Free view · back to {}", self.config.keybinds.text(Command::ViewCamera)));
                    }
                    if ui.button(format!("{} {}", icons::VIDEO_CAMERA, open.map.name(node)))
                        .on_hover_text(t!("Select the active camera in the scenegraph")).clicked()
                    {
                        if self.active_camera.detached() {
                            self.active_camera.switch_view(&mut self.panels.viewport.camera, Command::ViewCamera);
                        }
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
                    t!("References {done}/{}", st.files)
                } else {
                    self.panels.console.logs.with_entries(|e| e.back().map(|e| e.message.clone())).unwrap_or_else(|| t!("Done").into())
                };
                ui.add(egui::Label::new(RichText::new(&message).weak()).truncate());
            });
        });
    }

    // ------------------------------------------------------------------ Dock & OS-Fenster

    fn dock_area_style(&self, ctx: &egui::Context) -> egui_dock::Style {
        self.panels.theme.dock_style(&ctx.global_style())
    }

    fn show_os_windows(&mut self, ctx: &egui::Context, drags: &mut Vec<window_drag::TabDragEvent>, floating: &mut Vec<(TabLocation, Option<egui::Pos2>)>) {
        let style = self.dock_area_style(ctx);
        let mut closed = Vec::new();
        let cross_drag = self.cross_drag;
        let window_rects = &mut self.window_rects;
        let now = ctx.input(|i| i.time);
        for win in &mut self.layout.os_windows {
            if !self.os_spawn.contains_key(&win.id) {
                // Neu erzeugte Extrafenster (auch beim Start wiederhergestellte) kurz danach nach vorne holen,
                // sonst verschwinden sie hinter dem Editor, der zuletzt sichtbar wird.
                self.os_raise.push((win.viewport_id(), now + 0.4));
            }
            let builder = self
                .os_spawn
                .entry(win.id)
                .or_insert_with(|| {
                    let mut b = egui::ViewportBuilder::default().with_inner_size(win.size).with_min_inner_size([240.0, 160.0]);
                    if let Some(p) = win.pos {
                        b = b.with_position(p);
                    }
                    crate::background::window(b)
                })
                .clone()
                .with_title(win.title());
            let panels = &mut self.panels;
            let requests = &mut self.requests;
            let keys = &self.config.keybinds;
            let multi_viewport = self.multi_viewport;
            let allow_edits = self.conversion.is_none() && self.new_mod.is_none() && self.model_import.is_none() && self.confirm.is_none() && self.error_dialog.is_none() && self.settings_window.is_none() && !self.vertex_check.pending() && !panels.material.dialog_open();
            let close_place = ClosedPlace::Floating { pos: win.pos, size: win.size };
            ctx.show_viewport_immediate(win.viewport_id(), builder, |ui, _class| {
                let here = TabLocation::OsWindow(win.id);
                let dock_id = egui::Id::new(("os-dock", win.id));
                egui::CentralPanel::no_frame().show(ui, |ui| {
                    let mut viewer = EditorTabViewer { state: panels, keys, shortcuts_enabled: allow_edits, requests, os_window: Some(win.id), multi_viewport, close_place };
                    DockArea::new(&mut win.dock)
                        .id(dock_id)
                        .style(style.clone())
                        .show_leaf_collapse_buttons(false)
                        .show_inside(ui, &mut viewer);
                });
                drags.extend(window_drag::track(ui.ctx(), dock_id, &win.dock, here));
                if win.dock.iter_surfaces().count() > 1 {
                    floating.push((here, window_drag::screen_pointer(ui.ctx())));
                }
                window_drag::paint_drop_hint(ui.ctx(), cross_drag, &win.dock, here);
                if allow_edits && panels.viewport.modal_transform.is_none() && ui.ctx().viewport_id() != egui::ViewportId::ROOT {
                    panels.object_shortcuts(ui.ctx(), keys);
                }
                let (close, inner, outer) =
                    ui.input(|i| (i.viewport().close_requested(), i.viewport().inner_rect, i.viewport().outer_rect));
                if let Some(r) = inner {
                    win.size = [r.width(), r.height()];
                    window_rects.insert(here, r);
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
            // Das X eines OS-Fensters schließt es samt Inhalt; über das Menü „Fenster“ kommt es an derselben Stelle wieder.
            self.layout.close_window(id);
            self.os_spawn.remove(&id);
            self.window_rects.remove(&TabLocation::OsWindow(id));
        }
    }

    /// Holt neu erzeugte OS-Fenster nach vorne (einmalig, kurz nach dem Erzeugen).
    fn raise_new_os_windows(&mut self, ctx: &egui::Context) {
        if self.os_raise.is_empty() {
            return;
        }
        let now = ctx.input(|i| i.time);
        self.os_raise.retain(|(vp, at)| {
            if now < *at {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(at - now));
                return true;
            }
            // winit erzwingt den Fokus sogar mit einem simulierten Alt-Tastendruck
            if !crate::background::active() {
                ctx.send_viewport_cmd_to(*vp, egui::ViewportCommand::Focus);
            }
            false
        });
    }

    fn process_requests(&mut self, ctx: &egui::Context) {
        self.panels.mod_data.test.programs = self.config.test_programs();
        let toolkit_open = self.layout.is_open(Tab::FieldToolkit);
        let fields = &mut self.panels.viewport.fields;
        if fields.toolkit_open != toolkit_open {
            fields.toolkit_open = toolkit_open;
            if !toolkit_open {
                fields.draw = None;
            }
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        let roads_open = self.layout.is_open(Tab::RoadToolkit);
        let roads = &mut self.panels.viewport.roads;
        if roads.toolkit_open != roads_open {
            roads.toolkit_open = roads_open;
            if !roads_open {
                roads.draw = None;
            }
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        let placeable_open = self.layout.is_open(Tab::PlaceableToolkit);
        let pv = &mut self.panels.viewport.placeables;
        pv.map_window_open = self.layout.is_open(Tab::MapPlaceables);
        if pv.toolkit_open != placeable_open {
            pv.toolkit_open = placeable_open;
            if !placeable_open {
                self.panels.placeable_toolkit.stop();
                if let Some(o) = self.panels.open.as_mut() {
                    o.map.drive_preview(scene::PreviewOwner::Placeable, false, &[]);
                }
            }
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        let dragging = self.panels.viewport.gizmo_drag.is_some() || self.panels.viewport.modal_transform.is_some();
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        crate::panels::animation::tick(&mut self.panels.animation, self.panels.open.as_mut(), dragging, dt, ctx);
        self.panels.environment.tick(self.panels.open.as_mut(), dt, ctx);
        if let Some(request) = scripting::take_config_preview() {
            self.panels.icons.request = Some(request);
            if self.layout.is_open(Tab::VehicleToolkit) {
                self.layout.open_or_focus(Tab::VehicleToolkit);
            } else {
                self.toggle_tab(ctx, Tab::VehicleToolkit);
            }
        }
        let window_open = self.layout.is_open(Tab::VehicleToolkit);
        self.materials_dirty |= crate::vehicle::live::tick(&mut self.panels.icons, self.panels.open.as_mut(), self.panels.textures.as_mut(), window_open, dragging, ctx);
        let brushes_open = self.layout.is_open(Tab::TerrainBrushes);
        let brush = &mut self.panels.viewport.brush;
        if brush.window_open != brushes_open {
            brush.window_open = brushes_open;
            if !brushes_open {
                brush.active = false;
            }
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        let brush_changed = std::mem::take(&mut brush.changed) && !brush.in_stroke();
        self.panels.viewport.asset_drop.end_frame();
        let assets_changed = std::mem::take(&mut self.panels.asset_browser.settings_changed);
        if std::mem::take(&mut self.panels.viewport.settings_changed) || brush_changed || assets_changed {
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
                PanelRequest::FocusPoint { at, radius } => self.panels.viewport.camera.focus(at.into(), radius),
                PanelRequest::PopOut(tab) => {
                    let size = if tab == Tab::Viewport { [960.0, 640.0] } else { [480.0, 520.0] };
                    // Startposition in der Nähe des Mauszeigers (in Bildschirmkoordinaten).
                    let win_origin = ctx.input(|i| i.viewport().outer_rect.map(|r| r.min));
                    let pointer = ctx.input(|i| i.pointer.latest_pos());
                    if let Some(id) = self.layout.pop_out(tab, size) {
                        if let (Some(o), Some(p), Some(w)) = (win_origin, pointer, self.layout.os_windows.last_mut()) {
                            w.pos = Some([o.x + p.x - 40.0, o.y + p.y - 20.0]);
                        }
                        tracing::info!("{}", t!("\"{}\" detached into OS window {id}", tab.title()));
                    }
                }
                PanelRequest::ShowTab(tab @ (Tab::MaterialList | Tab::AssetBrowser)) => self.layout.open_beside_log(tab),
                PanelRequest::ShowTab(tab) => self.show_tab(ctx, tab),
                PanelRequest::ShowMaterial { open } => self.layout.reveal_material(open),
                PanelRequest::Redock(id) => {
                    self.layout.redock(id);
                    self.os_spawn.remove(&id);
                }
                PanelRequest::TabClosed { tab, place } => self.layout.remember_closed(tab, place),
            }
        }
    }

    // ------------------------------------------------------------------ Datei

    /// Bearbeitete Voreinstellungen der environment.xml. Sie gehören nicht zur Map und kommen nur auf Verlangen in die Datei.
    fn environment_dirty(&self) -> bool {
        self.panels.open.as_ref().is_some_and(|o| o.map.environment().is_dirty() && o.map.environment().can_save())
    }

    fn save_environment(&mut self) -> bool {
        if !self.environment_dirty() {
            return true;
        }
        let Some(o) = self.panels.open.as_mut() else { return true };
        match o.map.save_environment() {
            Ok(p) => {
                tracing::info!(success = true, "{}", t!("Environment saved: {}", p.display()));
                true
            }
            Err(e) => {
                tracing::error!("{}", t!("Environment not saved: {e}"));
                self.error_dialog = Some(e.to_string());
                false
            }
        }
    }

    fn is_modified(&self) -> bool {
        self.panels.open.as_ref().is_some_and(|o| o.map.is_modified() || o.fields_config.is_dirty())
    }

    /// Führt eine Aktion aus – bei ungespeicherten Änderungen erst nach Rückfrage.
    fn request(&mut self, ctx: &egui::Context, action: PendingAction) {
        if self.is_modified() || self.environment_dirty() {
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
                let mut d = crate::file_dialog::FileDialog::new().add_filter("I3D", &["i3d"]).set_title(t!("Open I3D"));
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
            tracing::warn!("{}", t!("A map is already being loaded"));
            return;
        }
        tracing::info!("{}", t!("Loading {}", path.display()));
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
                tracing::error!("{}", t!("Loading failed: {e}"));
                self.error_dialog = Some(format!("{}\n\n{e}", path.display()));
            }
        }
    }

    /// Setzt eine geladene (oder neue, `path = None`) Map ein.
    fn install(&mut self, frame: &eframe::Frame, loaded: LoadedMap, path: Option<&Path>) {
        self.panels.icons = crate::panels::icons::IconsState::new(self.panels.icons.settings.clone());
        let LoadedMap { mut map, geometry, table, mut sync, terrain, timings, initial_decals, arena } = loaded;
        self.arena_hint = arena;
        map.environment_mut().preview = self.config.environment();
        let mut terrain_cpu = None;
        let t = std::time::Instant::now();
        let terrain_state = sync.terrain.and_then(|n| Some((map.world_matrix(n)?, map.is_visible(n))));
        apply_lights(&mut self.panels.viewport, &map);
        if let Some(rs) = frame.wgpu_render_state() {
            let mut r = rs.renderer.write();
            if let Some(res) = r.callback_resources.get_mut::<ViewportResources>() {
                let hint = self.arena_hint.as_ref().map_or([0; 2], |h| h.sizes);
                res.scene.set_geometry_sized(&rs.device, &rs.queue, &geometry, hint);
                res.first_map_frame = self.load_started;
                sync.apply_decal_visibility(terrain.is_some(), self.config.hide_decal_meshes);
                res.scene.set_scene_instances(&sync.instances);
                res.scene.set_terrain(&rs.device, &rs.queue, terrain);
                terrain_cpu = res.scene.shared_terrain();
                if let Some((m, vis)) = terrain_state {
                    res.scene.set_terrain_transform(&rs.queue, m, vis);
                }
                let t = std::time::Instant::now();
                let decals = initial_decals;
                res.scene.set_terrain_decals(&rs.device, &decals);
                tracing::info!(
                    "{}", t!("terrainDecal upload: {} decals, {} triangles ({:.0} ms)",
                    decals.len(),
                    decals.iter().map(|d| d.vertices.len() / 3).sum::<usize>(),
                    t.elapsed().as_secs_f64() * 1e3
                ));
            }
        }
        let upload_ms = t.elapsed().as_secs_f64() * 1e3;
        let lt = map.load_timings();
        tracing::info!(
            success = true,
            "{}", t!("Map loaded: {} – {} nodes, {} meshes ({:.2} M triangles), {} instances",
            path.map_or_else(|| t!("New I3D").into(), |p| p.display().to_string()),
            map.node_count(),
            geometry.meshes.len(),
            geometry.triangle_count() as f64 / 1e6,
            sync.instances.len()
        ));
        tracing::info!(
            "{}", t!("Load time {:.0} ms (i3d+shapes {:.0} ms [parse {:.0}, shapes {:.0}], meshes {:.0} ms, instances {:.0} ms, terrain {:.0} ms) + GPU upload {:.0} ms",
            timings.total_ms,
            timings.open_ms,
            lt.read_parse_i3d_ms,
            lt.shapes_ms,
            timings.geometry_ms,
            timings.extract_ms,
            timings.terrain_ms,
            upload_ms
        ));
        if table.subsets_relative > 0 {
            tracing::warn!("{}", t!("{} subsets with relative indices (firstVertex based)", table.subsets_relative));
        }
        if let Some(n) = &timings.terrain_note {
            tracing::warn!("{}", t!("Terrain: {n}"));
        }
        let mut map = map;
        map.set_undo_steps(self.config.undo_steps);
        if let Some(t) = &terrain_cpu {
            map.attach_shared_heightmap(t.heights.clone());
        }
        self.active_camera = install_camera(&mut map, &mut self.panels.viewport.camera);
        if let Some(c) = self.start_camera.take() {
            self.place_camera(c);
        }
        self.panels.scenegraph.reset();
        self.panels.object_clipboard = None;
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
        refs.request_near_camera(&map, &self.panels.viewport.camera);
        tracing::info!("{}", t!("{} reference files requested", refs.files().len()));
        self.refs_reported = false;
        let foliage = {
            let c = self.render_ctx.clone();
            crate::foliage::FoliageState::start(&map, move || {
                if let Some(c) = &c {
                    c.request_repaint();
                }
            })
        };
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
                None => tracing::warn!("{}", t!("--select: node \"{name}\" not found")),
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
        self.panels.ground_textures.reset();
        self.panels.foliage_layers.reset();
        self.panels.procedural.reset();
        if let Some(rs) = frame.wgpu_render_state() {
            let mut r = rs.renderer.write();
            if let Some(res) = r.callback_resources.get_mut::<ViewportResources>() {
                res.scene.set_foliage(None);
            }
        }
        self.panels.field_toolkit.reset();
        self.panels.map_check.reset();
        self.panels.map_placeables.reset();
        self.panels.placeable_toolkit = Default::default();
        self.panels.mod_data.reset();
        self.panels.animation = Default::default();
        self.panels.road_toolkit.reset();
        self.panels.viewport.roads.reset();
        self.panels.viewport.fields.draw = None;
        self.panels.viewport.fields.invalidate();
        self.panels.viewport.brush.reset();
        self.panels.viewport.modal_transform = None;
        self.panels.viewport.modal_click = None;
        self.panels.viewport.splines.reset();
        self.panels.viewport.physics.reset();
        self.panels.viewport.navmeshes.reset();
        self.panels.viewport.manipulators.reset();
        self.panels.viewport.surfaces = Default::default();
        self.vertex_check = Default::default();
        self.panels.mesh_viewer.reset();
        self.decal_queue.clear();
        let skin = crate::skinning::Skinning::new(&map, &table);
        self.blender.reset();
        self.replace = None;
        self.transfer = None;
        self.quick_copy = None;
        self.freeze.open = false;
        self.navmesh.close();
        self.panels.open =
            Some(OpenMap { map, table, sync, refs, terrain_tex, foliage, terrain: terrain_cpu, fields_config: Default::default(), placeable_searched: false, last_view_ray: None, skin });
        self.mod_desc = path.and_then(mod_project::descriptor);
        if let Some(path) = path {
            self.config.push_recent(path);
        }
        self.persist();
    }

    /// Speichern (bzw. "Speichern unter", wenn `ask` oder noch kein Pfad). Aktualisiert `persp` mit der
    /// Editor-Kamera wie GE. Gibt `true` bei Erfolg zurück.
    fn save(&mut self, ask: bool) -> bool {
        let Some(open) = self.panels.open.as_mut() else { return false };
        self.panels.animation.stop();
        open.map.drive_preview(scene::PreviewOwner::Animation, false, &[]);
        self.active_camera.sync(&mut open.map, &mut self.panels.viewport.camera);
        let persp = self.panels.viewport.camera.to_persp();
        let target = match (ask, open.map.path()) {
            (false, Some(p)) => p.to_path_buf(),
            (_, cur) => {
                let mut d = crate::file_dialog::FileDialog::new().add_filter("I3D", &["i3d"]).set_title(t!("Save I3D as"));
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
        let saved = save_map(&mut open.map, &target, persp)
            .and_then(|msg| save_xmls(&mut open.map, &mut open.fields_config, msg));
        match saved {
            Ok(msg) => {
                tracing::info!(success = true, "{msg}");
                let waiting = self.panels.viewport.roads.overview(&open.map).pending.len();
                if waiting > 0 {
                    tracing::warn!("{}", t!("Road Toolkit: The terrain of {waiting} road(s) has not been adjusted yet. Click “Generate all” in the Road Toolkit and save again."));
                }
                self.mod_desc = mod_project::descriptor(&target);
                self.config.push_recent(&target);
                self.persist();
                true
            }
            Err(e) => {
                tracing::error!("{}", t!("Saving failed: {e}"));
                self.error_dialog = Some(match e {
                    SceneError::ProtectedPath(p) => t!("Saving refused: {}\n\nThe target is inside the base game directory (write-protected). Please use “Save as…” to save to a folder of your own.\n\nIf it concerns a density map or info layer (.gdm/.grle) with a $data path: copy the file into the map folder and point the <File> path in the i3d to the copy.",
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
                tracing::info!(success = true, "{}: {}", if undo { t!("Undone") } else { t!("Redone") }, label.unwrap_or_default());
            }
        }
    }

    fn delete_selection(&mut self) {
        if let Some(o) = self.panels.open.as_mut() {
            match actions::delete_selection(&mut o.map) {
                Ok(n) if n > 0 => tracing::info!(success = true, "{}", t!("{n} object(s) deleted")),
                Ok(_) => {}
                Err(e) => tracing::error!("{}", t!("Delete: {e}")),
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
        if !focused && !self.panels.viewport.navigating {
            if let Some(o) = self.panels.open.as_mut() {
                self.panels.viewport.surfaces.shortcuts(ctx, &mut o.map, &self.config.keybinds);
            }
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
        if view_shortcuts && !self.panels.viewport.navigating {
            for &command in crate::keybinds::VIEWS {
                if keys.take(ctx, command) {
                    self.active_camera.switch_view(&mut self.panels.viewport.camera, command);
                    ctx.request_repaint();
                }
            }
            if keys.take(ctx, Command::Hide) {
                if let Some(o) = self.panels.open.as_mut().filter(|o| !o.map.in_transaction()) {
                    if let Err(e) = crate::actions::hide_selection(&mut o.map) {
                        tracing::error!("{}", t!("Hide: {e}"));
                    }
                }
            }
        }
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
            tracing::info!("{}", t!("Nav. speed {}", fmt_speed(nav.speed)));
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
        if viewport.modal_transform.is_none() && !self.bench.as_ref().is_some_and(Bench::moving) && o.map.in_transaction() && !self.panels.material.holds_transaction() && !ctx.input(|i| i.pointer.any_down()) {
            viewport.roads.flush(&mut o.map);
            o.map.commit_transaction();
        }
        if self.active_camera.sync(&mut o.map, &mut viewport.camera) {
            ctx.request_repaint();
        }
        let mut changes = o.map.take_changes();
        // Menü „Erstellen“ und Blender-Brücke: Meshes neuer Körper und ersetzte Meshes an die Geometrie-Arena hängen,
        // bevor neu extrahiert wird (die alte Geometrie bleibt bis zum nächsten Laden ungenutzt in der Arena)
        let mut surface_slots = Vec::new();
        if changes.meshes_changed.iter().any(|&id| o.map.is_surface_shape(id)) {
            if let Some(rs) = frame.wgpu_render_state() {
                let mut r = rs.renderer.write();
                if let Some(res) = r.callback_resources.get_mut::<ViewportResources>() {
                    changes.meshes_changed.retain(|&id| {
                        let Some(slots) = overwrite_surface(&mut res.scene, &rs.queue, o, id) else { return true };
                        surface_slots.extend(slots);
                        false
                    });
                }
            }
        }
        let replaced = crate::render_sync::replaced_meshes(&o.map, &changes.meshes_changed);
        let mut new_meshes = crate::render_sync::missing_meshes(&o.map, &o.table, &changes.added);
        new_meshes.extend(&replaced);
        new_meshes.sort_unstable();
        new_meshes.dedup();
        if !new_meshes.is_empty() {
            if let Some(rs) = frame.wgpu_render_state() {
                let mut r = rs.renderer.write();
                if let Some(res) = r.callback_resources.get_mut::<ViewportResources>() {
                    let (batch, table) = crate::render_sync::build_geometry_for(&o.map, &new_meshes);
                    match res.scene.append_geometry(&rs.device, &rs.queue, &batch) {
                        Ok(base) => o.table.merge_appended(table, base),
                        Err(e) => tracing::error!("{}", t!("New meshes not uploaded: {e}")),
                    }
                }
            }
        }
        let planes_changed = std::mem::take(&mut changes.planes_changed);
        let mut heights_changed = std::mem::take(&mut changes.heights_changed);
        let next_heights = viewport.roads.preview_heights(&o.map, ctx);
        let mut weights_changed = std::mem::take(&mut changes.weights_changed);
        // Foliage-Layer umgebaut (Typ hinzugefügt/gelöscht, Kanäle, neue Density Map): Foliage aus dem Dokument neu laden
        let foliage_reset = changes.foliage_changed;
        if foliage_reset {
            let c = ctx.clone();
            o.foliage = crate::foliage::FoliageState::start(&o.map, move || c.request_repaint());
            ctx.request_repaint();
        }
        // Bodentexturen angelegt/gelöscht/geändert: Layer-Tabelle, Texturen und alle Weights neu übernehmen
        if changes.terrain_layers_changed {
            o.terrain_tex.reload_layers(&o.map);
            if let (Some(tm), Some(l)) = (&mut self.panels.textures, &o.terrain_tex.layers) {
                tm.request_paths(crate::terrain_tex::layer_texture_keys(l));
            }
            self.materials_dirty = true;
            weights_changed.clear();
            ctx.request_repaint();
        }
        // Lichter nur neu sammeln, wenn sich ein Licht, ein Vorfahr eines Lichts oder das Terrain geändert hat.
        let light_nodes = &self.panels.viewport.light_nodes;
        if (changes.structure_changed && o.sync.terrain != o.map.terrain_node())
            || changes.added.iter().any(|&n| o.map.is_node(n) && o.map.kind(n) == scene::NodeKind::Light)
            || [&changes.removed, &changes.attributes_changed, &changes.transforms_changed].into_iter().flatten().any(|n| light_nodes.contains(n))
        {
            apply_lights(&mut self.panels.viewport, &o.map);
        }
        let mut rebuild = std::mem::take(&mut self.force_instance_upload);
        let meshes_replaced = !changes.meshes_changed.is_empty();
        if changes.materials_changed || changes.files_changed {
            if let Some(tm) = &mut self.panels.textures {
                self.vertex_check.dirty |= tm.request_map(&o.map);
                tm.request_refs(&o.refs, &|s| o.map.resolve_path(s));
                if let Some(l) = o.terrain_tex.layers.as_ref().filter(|_| changes.files_changed) {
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
        let mut extracted = Vec::new();
        let first = o.sync.instances.len();
        let mut terrain = None;
        let mut terrain_replaced = false;
        let mut changed_decals = Vec::new();
        if !changes.is_empty() {
            self.panels.scenegraph.on_changes(&o.map, &changes);
            let up = o.sync.update(&o.map, &o.table, Some(&o.refs), &changes);
            terrain_replaced = up.terrain_replaced;
            self.vertex_check.dirty |= up.recheck_vertices || (!changes.removed.is_empty() && self.vertex_check.has_issues());
            if up.rebuild {
                let t = std::time::Instant::now();
                o.sync = RenderSync::extract_with(&o.map, &o.table, Some(&o.refs));
                tracing::debug!("{}", t!("Render instances extracted again ({:.1} ms)", t.elapsed().as_secs_f64() * 1e3));
                rebuild = true;
                terrain = up.terrain.or_else(|| o.sync.terrain.and_then(|n| Some((o.map.world_matrix(n)?, o.map.is_visible(n)))));
            } else {
                slots = up.slots;
                extracted = up.extracted;
                terrain = up.terrain;
                if up.decal_geometry_changed {
                    changed_decals.extend(slots.iter().map(|&s| s as usize).chain(first..o.sync.instances.len()).filter(|&i| o.sync.slot_decal[i].is_some()));
                }
            }
        }
        slots.extend(surface_slots);
        // Config-Preview: Bauteile hängen an Nodes, deren eigener Inhalt gleich bleibt.
        if o.refs.take_attached_dirty() {
            o.sync = RenderSync::extract_with(&o.map, &o.table, Some(&o.refs));
            rebuild = true;
            slots.clear();
            extracted.clear();
            ctx.request_repaint();
        }
        // Eine neue Instanzliste allein lädt weder die Höhenkarte noch die Terrain-Layer.
        // Dateizugriffe vor dem Renderer-Lock erledigen.
        let replacement = if terrain_replaced {
            let data = crate::loader::load_terrain(&o.map).unwrap_or_else(|e| {
                tracing::error!("{}", t!("Could not load terrain: {e}"));
                self.error_dialog = Some(t!("Could not load terrain.\n{e}"));
                None
            });
            let c = ctx.clone();
            o.terrain_tex = crate::terrain_tex::TerrainTexState::start(&o.map, move || c.request_repaint());
            let c = ctx.clone();
            o.foliage = crate::foliage::FoliageState::start(&o.map, move || c.request_repaint());
            if let (Some(tm), Some(layers)) = (&mut self.panels.textures, &o.terrain_tex.layers) {
                tm.request_paths(crate::terrain_tex::layer_texture_keys(layers));
            }
            self.panels.viewport.brush.reset();
            self.panels.viewport.fields.invalidate();
            self.materials_dirty = true;
            Some(data)
        } else {
            None
        };
        let Some(rs) = frame.wgpu_render_state() else { return };
        let mut r = rs.renderer.write();
        let Some(res) = r.callback_resources.get_mut::<ViewportResources>() else { return };
        if foliage_reset {
            res.scene.set_foliage(None);
        }
        if let Some(data) = replacement {
            res.scene.set_foliage(None);
            res.scene.clear_terrain_textures(&rs.device, &rs.queue);
            res.scene.set_terrain(&rs.device, &rs.queue, data);
            o.terrain = res.scene.shared_terrain();
            if let Some(t) = o.terrain.as_ref().filter(|_| o.map.heightmap().is_none()) {
                o.map.attach_shared_heightmap(t.heights.clone());
            }
            ctx.request_repaint();
        }
        // CPU-Skinning: Skins, deren Bones sich relativ zum Shape bewegt haben, verformen und hochladen
        if !changes.is_empty() || rebuild {
            for n in o.skin.affected(&o.map, &o.table, &changes, rebuild || meshes_replaced) {
                let Some(d) = o.skin.deform(&o.map, &o.table, n) else { continue };
                upload_skin(&mut res.scene, &rs.queue, &o.table, &d);
                let deformed = o.skin.deformed_nodes().contains(&n);
                slots.extend(o.sync.set_skinned(n, deformed.then(|| d.positions.clone()), d.sphere));
            }
            if rebuild || !extracted.is_empty() {
                // neu extrahierte Instanzen kennen die (weiterhin hochgeladene) Verformung noch nicht
                for n in o.skin.deformed_nodes().into_iter().filter(|n| rebuild || extracted.contains(n)) {
                    if let Some(d) = o.skin.current(&o.map, &o.table, n) {
                        slots.extend(o.sync.set_skinned(n, Some(d.positions.clone()), d.sphere));
                    }
                }
            }
        }
        if let Some(lines) = self.panels.viewport.splines.lines_if_changed(&o.map, &changes) {
            res.scene.set_lines(&rs.device, &lines);
            ctx.request_repaint();
        }
        let show = self.panels.viewport.view.show;
        let eye = self.panels.viewport.camera.params(1.0).position;
        // Kollisionen, Navigationsmeshes und Höhenmanipulatoren teilen sich einen Linienpuffer
        let physics = self.panels.viewport.physics.lines_if_changed(&o.map, &o.refs, eye, show);
        let navmeshes = self.panels.viewport.navmeshes.lines_if_changed(&o.map, show.nav_meshes);
        let manipulators = self.panels.viewport.manipulators.lines_if_changed(&o.map);
        if physics.is_some() || navmeshes.is_some() || manipulators.is_some() {
            let lines = &mut self.panels.viewport.overlay_lines;
            lines[0] = physics.unwrap_or_else(|| std::mem::take(&mut lines[0]));
            lines[1] = navmeshes.unwrap_or_else(|| std::mem::take(&mut lines[1]));
            lines[2] = manipulators.unwrap_or_else(|| std::mem::take(&mut lines[2]));
            res.scene.set_overlay_lines(&rs.device, &lines.concat());
            ctx.request_repaint();
        }
        res.scene.overlay_lines_on_top = show.physics_parts.on_top;
        // Masken, Info-Layer und Farmlands färben das ganze Terrain ein
        let vp = &mut self.panels.viewport;
        let overlay = vp.brush.overlay(&o.map).or_else(|| vp.fields.overlay(&o.map));
        if vp.plane_overlay.sync(&mut res.scene, &rs.device, &rs.queue, &o.map, overlay, &planes_changed) {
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
        // Road Toolkit: noch nicht generiertes Gelände als Vorschau anzeigen
        if let (Some(source), Some(t)) = (o.map.shared_heightmap(), res.scene.terrain()) {
            let current = t.heights.clone();
            if let Some(grid) = self.panels.viewport.height_preview.sync(&source, &current, &next_heights, &mut heights_changed) {
                o.terrain = None;
                res.scene.set_terrain_heights(grid);
                o.terrain = res.scene.shared_terrain();
            }
        }
        // Terrain-Pinsel: geänderte Höhen und Weights hochladen
        if !heights_changed.is_empty() {
            o.terrain = None; // Renderer kann die LOD-Daten jetzt direkt ändern.
            for rect in coalesce_rects(&heights_changed) {
                res.scene.update_terrain_heights(&rs.queue, rect.map(|v| v as u32));
                if let Some(t) = res.scene.terrain() {
                    self.panels.viewport.fields.refresh_heights(t, rect);
                }
            }
            o.terrain = res.scene.shared_terrain();
            ctx.request_repaint();
        }
        if !weights_changed.is_empty() {
            if let Some(p) = o.map.terrain_weights() {
                for [x, y, w, h] in coalesce_rects(&weights_changed) {
                    let (mut idx, mut wt) = (Vec::with_capacity(w * h), Vec::with_capacity(w * h));
                    for row in y..y + h {
                        idx.extend_from_slice(&p.indices[row * p.width + x..][..w]);
                        wt.extend_from_slice(&p.weights[row * p.width + x..][..w]);
                    }
                    o.terrain_tex.weights_edited([x, y, w, h]);
                    res.scene.update_terrain_weights(&rs.queue, [x as u32, y as u32, w as u32, h as u32], &idx, &wt);
                }
            }
            ctx.request_repaint();
        }
        // Field Toolkit: geänderte Density Maps an Feldboden und Foliage geben (betroffene Zellen neu erzeugen)
        if !planes_changed.is_empty() {
            let defs = o.map.plane_defs();
            if defs.iter().any(|d| d.name == scene::fields::paint::FARMLAND_LAYER && planes_changed.iter().any(|(id, _)| *id == d.file_id)) {
                self.panels.field_toolkit.invalidate_list();
            }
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
                if def.kind != scene::PlaneKind::Foliage || foliage_reset {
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
        let (desc, groups_changed) = o.foliage.pump(&mut o.refs, crate::render_sync::reference_material_base(&o.map));
        if let Some(mut desc) = desc {
            if let Some(t) = res.scene.terrain() {
                desc.terrain_size = (t.width.max(t.height) - 1) as f32 * t.units_per_pixel;
                res.scene.set_foliage(Some(desc));
            } else {
                tracing::warn!("{}", t!("Foliage without terrain – not displayed"));
            }
        }
        if groups_changed {
            res.scene.set_foliage_groups(o.foliage.groups.clone());
            ctx.request_repaint();
        }
        if o.foliage.busy || res.scene.stats().foliage.pending > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
        let refs_pending = o.refs.pending();
        if refs_pending > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let streamed = o.sync.instances.len();
        if arrived > 0 && !o.sync.queue_references(&o.map, &o.refs) {
            o.sync = RenderSync::extract_with(&o.map, &o.table, Some(&o.refs));
            rebuild = true;
            slots.clear();
        }
        if o.sync.references_pending() {
            o.sync.append_references(&o.map, &o.refs, 16384);
            changed_decals.extend((streamed..o.sync.instances.len()).filter(|&s| o.sync.slot_decal[s].is_some()));
            ctx.request_repaint();
        }
        let appended = !rebuild && o.sync.instances.len() > first;
        if refs_pending == 0 && !o.foliage.busy && !o.sync.references_pending() {
            if let Some(hint) = self.arena_hint.take() {
                hint.remember(res.scene.geometry_lengths());
            }
        }
        if refs_pending == 0 && !self.refs_reported && !o.refs.files().is_empty() && !o.sync.references_pending() {
            self.refs_reported = true;
            let st = o.refs.stats();
            let geo = res.scene.geometry_bytes().0;
            let reserved = res.scene.geometry_capacity();
            tracing::info!("{}", t!("GPU buffers reserved: geometry {} MiB, instances {} MiB", reserved.0 >> 20, reserved.1 >> 20));
            let inst = (o.sync.instances.len() * std::mem::size_of::<render::Instance>()) as u64;
            tracing::info!(
                success = st.missing == 0 && st.failed == 0,
                "{}", t!("References loaded: {} files in {:.2} s ({} missing, {} errors), {} meshes, {:.2} M triangles, {} reference instances; arena {:.0} MB, instance data {:.1} MB; map total {:.2} s",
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
            ));
        }
        if let Some(tm) = &self.panels.textures {
            let full = rebuild || self.vertex_check.dirty;
            if full || appended {
                self.vertex_check.refresh(&o.map, &o.refs, &mut o.sync, tm, if full { 0 } else { first }, &mut slots);
                ctx.request_repaint();
            }
        }
        // terrainDecal-Projektionen: nach Neuaufbau, Terrain-Änderung, Option oder Bewegen eines Decals
        let full_projection = rebuild || terrain.is_some();
        let visibility_changed = std::mem::take(&mut self.decals_dirty);
        let decals_dirty = full_projection || visibility_changed || !changed_decals.is_empty() || !self.decal_queue.is_empty();
        if full_projection || visibility_changed || !changed_decals.is_empty() {
            let projected = res.scene.terrain().is_some();
            slots.extend(o.sync.apply_decal_visibility(projected, self.config.hide_decal_meshes));
        }
        let environment = self.environment.update(o, &mut self.panels.viewport, rs, res, self.panels.environment.playing);
        self.decals_dirty |= environment.iter().any(|&s| o.sync.slot_decal[s as usize].is_some());
        slots.extend(environment);
        let highlighted = o.sync.sync_selection(&o.map);
        // Texturen hochladen (Budget pro Frame), Materialtabelle aktualisieren
        if let Some(tm) = &mut self.panels.textures {
            let interacting = !tm.is_idle() && ctx.input(|i| {
                i.pointer.any_down() || i.pointer.delta() != egui::Vec2::ZERO || !i.keys_down.is_empty()
                    || i.smooth_scroll_delta != egui::Vec2::ZERO
            });
            if tm.pump(&rs.device, &rs.queue, &mut res.scene, interacting) {
                self.materials_dirty = true;
            }
            if !tm.is_idle() {
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
            }
            if let Some(wait) = tm.stream(ctx.input(|i| i.time), &rs.device, &rs.queue, &mut res.scene) {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait + 0.01));
            }
        }
        // Terrain-Layer: Weights hochladen, Layer-Tabelle bei neuen Texturen, Farbkarte
        let fallback = o.terrain_tex.fallback_index(&self.config.terrain_fallback_layer);
        if o.terrain_tex.pump(&rs.device, &rs.queue, &mut res.scene, &mut o.map, self.panels.textures.as_ref(), fallback, self.materials_dirty) {
            ctx.request_repaint();
        }
        if o.terrain_tex.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
        self.panels.icons.scene_changed |= self.materials_dirty || rebuild || appended || !slots.is_empty();
        if std::mem::take(&mut self.materials_dirty) {
            if let Some(tm) = &mut self.panels.textures {
                tm.sync_materials(&o.map, &o.refs, &mut res.scene, &rs.device, &rs.queue);
            } else {
                res.scene.set_materials(&rs.device, &rs.queue, &[]);
            }
            ctx.request_repaint();
        }
        // Auch bei ausgeblendetem Viewport abgeschlossene Shader übernehmen.
        res.scene.pump_mesh_shaders(&rs.device, &rs.queue);
        self.shaders_pending = res.scene.shaders_pending();
        if self.shaders_pending {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if !rebuild && !appended && slots.is_empty() && highlighted.is_empty() && terrain.is_none() && !decals_dirty {
            return;
        }
        if appended {
            rebuild = !res.scene.append_scene_instances(first, &o.sync.instances[first..]);
        }
        if !rebuild {
            if appended {
                slots.retain(|&s| (s as usize) < first);
            }
            rebuild = !(res.scene.update_instances(&slots, &o.sync.instances) && res.scene.update_selection(&highlighted, &o.sync.instances));
        }
        if rebuild {
            res.scene.set_scene_instances(&o.sync.instances);
        }
        if let Some((m, vis)) = terrain {
            res.scene.set_terrain_transform(&rs.queue, m, vis);
        }
        let mut project_all = full_projection;
        if let Some(t) = res.scene.shared_terrain().filter(|_| !project_all) {
            self.decal_queue.push(changed_decals);
            if !self.decal_queue.is_empty() {
                project_all = match self.decal_queue.build(&o.map, &mut o.sync, Some(&o.refs), &t) {
                    Some(patches) => !res.scene.patch_terrain_decals(&rs.device, &rs.queue, patches,
                        |slot| o.map.scene_position(o.sync.slot_node[slot as usize]).unwrap_or_default()),
                    None => true,
                };
            }
        }
        if project_all {
            self.decal_queue.clear();
            let decals = crate::terrain_decals::build(&o.map, &mut o.sync, Some(&o.refs), res.scene.terrain());
            res.scene.set_terrain_decals(&rs.device, &decals);
        }
        ctx.request_repaint();
    }

    fn place_camera(&mut self, [x, y, z, yaw, pitch]: [f32; 5]) {
        let c = &mut self.panels.viewport.camera;
        c.position = scene::glam::Vec3::new(x, y, z);
        c.yaw = yaw.to_radians();
        c.pitch = pitch.to_radians().clamp(-1.55, 1.55);
        c.roll = 0.0;
    }

    /// Eingabeskript (nur mit `--ui-script`): Bilder speichern, am Ende beenden.
    fn run_ui_script(&mut self, ctx: &egui::Context) {
        if self.ui_script.is_none() {
            return;
        }
        ctx.request_repaint();
        let ready = self.ui_script_ready();
        let Some(s) = &mut self.ui_script else { return };
        let image = ctx.input(|i| i.raw.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
        if let Some((image, path)) = image.and_then(|i| Some((i, s.waiting.take()?))) {
            if let Err(e) = save_png(&path, &image) {
                tracing::error!("{}: {e}", path.display());
            }
            return;
        }
        if !ready {
            return;
        }
        match s.next() {
            crate::ui_script::Request::None => {}
            crate::ui_script::Request::Screenshot => ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default())),
            crate::ui_script::Request::View(view) => self.panels.viewport.render_settings.debug_view = view,
            crate::ui_script::Request::Python(code) => { self.run_script(&scripting::Script::from_source(format!("import betterGE as ge\n{code}"), "ui-script", None)); }
            crate::ui_script::Request::Camera(c) => self.place_camera(c),
            crate::ui_script::Request::Convert(path) => match mod_project::Dialog::new(&path, &path) {
                Ok(d) => self.conversion = Some(d),
                Err(e) => tracing::error!("convert {}: {e}", path.display()),
            },
            crate::ui_script::Request::Import(path) => self.import_file(path, false),
            crate::ui_script::Request::Quit => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn ui_script_ready(&self) -> bool {
        self.panels.open.is_some() && self.load_job.is_none() && self.bench_ready()
    }

    /// Benchmark-Fortschritt (nur mit `--bench`): startet, sobald die Map vollständig geladen ist.
    fn run_bench(&mut self, ctx: &egui::Context, now: f64) {
        let image = ctx.input(|i| i.raw.events.iter().find_map(|e| match e {
            egui::Event::Screenshot { image, .. } => Some(image.clone()),
            _ => None,
        }));
        if let Some((image, path)) = image.and_then(|i| Some((i, self.screenshot.take()?))) {
            if let Err(e) = save_png(&path, &image) {
                tracing::error!("{}: {e}", path.display());
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.bench.is_none() { return; }
        ctx.request_repaint();
        if self.bench.as_ref().is_some_and(|b| b.start.is_none()) {
            let ready = self.panels.open.is_some() && self.load_job.is_none() && self.bench_ready();
            let b = self.bench.as_mut().unwrap();
            b.loading.push(now);
            // Die Renderstatistik (u.a. Foliage) stammt vom vorigen Frame.
            b.ready_frames = if ready { b.ready_frames.saturating_add(1) } else { 0 };
            if b.ready_frames < 2 {
                if let Some((_, since)) = &mut b.settle { *since = now; }
                return;
            }
            if let Some((wait, since)) = b.settle {
                if now - since < wait { return; }
                let report = t!("Memory: {}", crate::memstat::MemStats::now(self.render_state.as_ref().map(|r| &r.device)));
                tracing::info!("{report}");
                eprintln!("{report}");
                if b.reloads > 0 {
                    b.reloads -= 1;
                    b.ready_frames = 0;
                    let path = self.panels.open.as_ref().and_then(|o| o.map.path().map(Path::to_path_buf));
                    if let Some(path) = path { self.start_load(ctx, path); }
                    return;
                }
                b.settle = None;
            }
            eprintln!("Shader-Cache {}", render::shader_disk::report());
            let mut times: Vec<_> = b.loading.windows(2).map(|w| (w[1] - w[0]) * 1000.0).collect();
            times.sort_by(f64::total_cmp);
            let pct = |p| times.get(times.len() * p / 100).copied().unwrap_or(0.0);
            let ms = self.load_started.map_or(0, |t| t.elapsed().as_millis());
            if let Some(rs) = &self.render_state {
                let r = rs.renderer.read();
                if let Some(res) = r.callback_resources.get::<ViewportResources>() {
                    let (geometry, instances) = res.scene.geometry_capacity();
                    tracing::info!("{}", t!("GPU buffers after loading: geometry {} MiB, instances {} MiB", geometry >> 20, instances >> 20));
                }
            }
            let report = t!("Start until resources ready: {ms} ms, {} loading frames, P95 {:.2} ms, P99 {:.2} ms", times.len(), pct(95usize), pct(99usize));
            tracing::info!("{report}");
            eprintln!("{report}");
        }
        if let (Some(b), Some(o)) = (&mut self.bench, &mut self.panels.open) {
            b.move_objects(&mut o.map, &o.sync);
            b.edit_objects(&mut o.map, &o.sync);
        }
        if let Some(mut report) = self.bench.as_mut().and_then(|b| b.tick(now)) {
            if let (Some(b), Some(o)) = (&mut self.bench, &mut self.panels.open) {
                report += &b.finish_move(&mut o.map);
            }
            let s = self.panels.viewport.stats;
            let report = t!("{report}; {} instances, {} visible, {} draws, {:.2} M triangles, culling {:.2} ms, {} textures {:.0} MB; foliage {} / {} instances, {} cells, {:.2} ms; shadows {} casters, {} draws, {:.2} M triangles; water {} draws",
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
            ctx.send_viewport_cmd(match &self.screenshot {
                Some(_) => egui::ViewportCommand::Screenshot(Default::default()),
                None => egui::ViewportCommand::Close,
            });
        }
    }

    fn bench_ready(&self) -> bool {
        !self.shaders_pending && self.panels.textures.as_ref().is_none_or(|t| t.is_settled())
            && self.panels.open.as_ref().is_none_or(|o| references_ready(o.refs.pending(), o.sync.references_pending()) && !o.terrain_tex.busy() && !o.foliage.busy)
            && self.panels.viewport.stats.foliage.pending == 0
    }

    /// Streaming-Einstellungen an Texturverwaltung und Renderer geben. Ein-/Ausschalten braucht danach ein Neuladen.
    fn apply_streaming(&mut self) {
        let budget = self.config.streaming_budget();
        if let Some(tm) = &mut self.panels.textures {
            tm.set_streaming(budget);
        }
        if let (Some(rs), Some(ctx)) = (&self.render_state, &self.render_ctx) {
            if let Some(res) = rs.renderer.write().callback_resources.get_mut::<ViewportResources>() {
                let c = ctx.clone();
                let wake: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(move || c.request_repaint());
                res.scene.set_texture_demand((budget.is_some() && self.panels.textures.is_some()).then_some(wake));
            }
        }
    }

    /// Alle Texturen verwerfen und neu laden (optional mit neuer Maximalgröße).
    fn reload_textures(&mut self, max_size: Option<u32>) {
        self.vertex_check.dirty = true;
        self.panels.material.reset();
        self.panels.ground_textures.reset();
        self.panels.foliage_layers.reset();
        self.panels.procedural.reset();
        self.apply_streaming();
        let Some(tm) = &mut self.panels.textures else { return };
        if let Some(rs) = &self.render_state {
            let mut r = rs.renderer.write();
            if let Some(ctx) = &self.render_ctx {
                self.preload = crate::textures::Preload::start(self.config.paths(),ctx.clone());
            }
            tm.reset(r.callback_resources.get_mut::<ViewportResources>().map(|res| {
                res.scene.clear_shader_preload();
                &mut res.scene
            }), max_size);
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
            Some(o) if o.map.path().is_none() => t!("{APP_NAME} – Untitled{}", if self.is_modified() { "*" } else { "" }),
            o => window_title(o.as_ref().and_then(|o| o.map.path()), self.is_modified()),
        };
        let t = if let Some(name) = self.mod_desc.as_deref().and_then(Path::parent).and_then(Path::file_name) {
            format!("{t}  [Mod · {}]", name.to_string_lossy())
        } else {
            t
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

        let reload_textures = next.texture_max_size != self.config.texture_max_size || next.texture_streaming != self.config.texture_streaming;
        if next.hide_decal_meshes != self.config.hide_decal_meshes {
            self.decals_dirty = true;
        }
        let game_dir_changed = next.game_dir != self.config.game_dir;
        self.config = next;
        if let Some(o) = &mut self.panels.open {
            o.map.set_undo_steps(self.config.undo_steps);
        }
        if game_dir_changed {
            if let Some(rs) = &self.render_state {
                if let Some(res) = rs.renderer.write().callback_resources.get_mut::<ViewportResources>() {
                    res.load_environment(rs, &self.config.game_dir);
                }
            }
            if let Some(o) = &mut self.panels.open {
                o.map.set_path_config(self.config.paths());
                tracing::info!("{}", t!("Base game path changed – `$data` now points to {} (references only after reopening)", self.config.paths().data_dir.display()));
            }
        }
        let v = &mut self.panels.viewport;
        v.nav.scheme = draft.nav_scheme;
        v.nav.speed = draft.nav_speed;
        v.blender_transforms = draft.blender_transforms;
        v.blender_z_up_keys = draft.blender_z_up_keys;
        v.transform_guides = draft.transform_guides;
        v.show_polycount = draft.show_polycount;
        v.gizmo = draft.gizmo;
        self.config.apply_to_render(&mut v.render_settings, v.supports_wireframe);
        if reload_textures || game_dir_changed {
            self.reload_textures(Some(self.config.texture_max_size));
        } else {
            self.apply_streaming();
        }
        tracing::info!(success = true, "{}", t!("Settings saved"));
        Ok(())
    }

    fn show_settings(&mut self, ctx: &egui::Context) {
        let Some(mut window) = self.settings_window.take() else { return };
        match window.show(ctx) {
            Some(settings::Action::Save(draft)) => {
                // Der Dialog läuft nach dem Viewport: neues Bild mit den übernommenen Einstellungen
                ctx.request_repaint();
                if let Err(error) = self.apply_settings(draft) {
                    let msg = t!("Could not save settings: {error}");
                    tracing::error!("{msg}");
                    window.save_error = Some(msg);
                    self.settings_window = Some(window);
                }
            }
            Some(settings::Action::Cancel) => {}
            Some(settings::Action::ReloadTextures) => {
                self.reload_textures(None);
                self.settings_window = Some(window);
            }
            None => self.settings_window = Some(window),
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(dialog) = &mut self.conversion {
            let (close, scene) = dialog.show(ctx, &self.config.paths(), &self.config.fs22_dir, &self.panels.theme);
            if close { self.conversion = None; }
            if let Some(p) = scene { self.request(ctx, PendingAction::Open(Some(p))); }
            return;
        }
        if let Some(mut dialog) = self.new_mod.take() {
            match dialog.show(ctx, &self.config.paths(), &self.panels.theme) {
                None => self.new_mod = Some(dialog),
                Some(crate::new_mod::Action::Close) => {}
                Some(crate::new_mod::Action::Open(scene)) => {
                    self.config.new_mod = dialog.settings;
                    self.persist();
                    self.request(ctx, PendingAction::Open(Some(scene)));
                }
            }
            return;
        }
        if let (Some(mut dialog), Some(o)) = (self.model_import.take(), self.panels.open.as_mut()) {
            let center = crate::panels::asset_browser::view_center(o);
            match dialog.show(ctx, &mut o.map, || center, &self.panels.theme) {
                None => self.model_import = Some(dialog),
                Some(crate::model_dialog::Action::Close) => {}
                Some(crate::model_dialog::Action::Done) => {
                    self.config.model_import = dialog.settings();
                    self.persist();
                }
            }
            return;
        }
        self.torn_view_menus(ctx);
        if let Some(o) = self.panels.open.as_mut() {
            self.panels.material.dialogs(ctx, &mut o.map, self.panels.textures.as_ref(), &self.panels.theme);
        }
        if let Some(action) = self.confirm.clone() {
            let name = self.panels.open.as_ref().and_then(|o| o.map.path()).and_then(|p| p.file_name()).map(|f| f.to_string_lossy().into_owned());
            let mut choice = None;
            let map_dirty = self.is_modified() || self.environment_dirty();
            // Skripte bleiben beim Wechsel der Map offen, nur beim Beenden gehen sie verloren.
            let scripts = if action == PendingAction::Close { self.panels.script_editor.unsaved() } else { 0 };
            egui::Window::new(t!("{} Unsaved changes", icons::WARNING))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    if map_dirty {
                        ui.label(t!("“{}” has been changed. Save changes?", name.unwrap_or_else(|| "Map".into())));
                    }
                    if scripts > 0 {
                        ui.label(t!("{scripts} script(s) changed in the script editor. Save changes?"));
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button(t!("{} Save", icons::FLOPPY_DISK)).clicked() {
                            choice = Some(0);
                        }
                        if ui.button(t!("Discard")).clicked() {
                            choice = Some(1);
                        }
                        if ui.button(t!("Cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            choice = Some(2);
                        }
                    });
                });
            match choice {
                Some(0) => {
                    self.confirm = None;
                    let saved = if scripts > 0 { self.panels.script_editor.save_all() } else { Ok(()) };
                    if let Err(e) = saved {
                        self.error_dialog = Some(e);
                    } else if (!self.is_modified() || self.save(false)) && self.save_environment() {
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
        if !self.gpu_lost_shown {
            if let Some(reason) = self.gpu_health.as_ref().and_then(|h| h.lost()) {
                self.gpu_lost_shown = true;
                self.error_dialog = Some(t!("The graphics card was reset by the driver – the viewport can no longer draw.\nCommon cause: graphics memory is full, for example when Blender is running at the same time.\n\nSaving still works. Please save now and restart Better GE.\n\n{reason}"
                ));
            }
        }
        if let Some(msg) = self.error_dialog.clone() {
            let mut close = false;
            egui::Window::new(t!("{} errors", icons::X_CIRCLE))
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
            egui::Window::new(t!("Save workspace"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(t!("Workspace name:"));
                    let r = ui.text_edit_singleline(&mut name);
                    r.request_focus();
                    let reserved = Preset::by_name(name.trim()).is_some();
                    if reserved {
                        ui.label(RichText::new(t!("Name is reserved for a preset")).color(self.panels.theme.warn.c()));
                    } else if self.config.saved_workspaces.contains_key(name.trim()) {
                        ui.label(RichText::new(t!("Will be overwritten")).color(self.panels.theme.warn.c()));
                    }
                    let valid = !name.trim().is_empty() && !reserved;
                    ui.horizontal(|ui| {
                        if ui.add_enabled(valid, egui::Button::new(t!("Save"))).clicked()
                            || (valid && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        {
                            save = true;
                        }
                        if ui.button(t!("Cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            keep_open = false;
                        }
                    });
                });
            if save {
                let name = name.trim().to_string();
                self.config.saved_workspaces.insert(name.clone(), self.layout.clone());
                self.config.active_workspace = name.clone();
                if self.persist() {
                    tracing::info!(success = true, "{}", t!("Workspace \"{name}\" saved"));
                }
            } else if keep_open {
                self.save_dialog = Some(name);
            }
        }

        let keys = &self.config.keybinds;
        egui::Window::new(t!("{} Controls", icons::MOUSE))
            .open(&mut self.show_controls_help)
            .resizable(false)
            .show(ctx, |ui| {
                egui::Grid::new("controls").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                    ui.strong("GIANTS");
                    ui.end_row();
                    for (k, v) in [
                        (t!("Hold RMB + mouse").into(), t!("Look around")),
                        (format!("RMB + {}", keys.flight_keys()), t!("Forward/left/back/right/down/up")),
                        (format!("RMB + {}", keys.modifier(Gesture::Boost).label()), t!("3× faster")),
                        (t!("Mouse wheel").into(), t!("Move in view direction")),
                        (format!("{} / {}", keys.text(Command::Faster), keys.text(Command::Slower)), t!("Navigation speed")),
                    ] {
                        ui.label(k);
                        ui.label(v);
                        ui.end_row();
                    }
                    ui.strong(t!("Blender"));
                    ui.end_row();
                    for (k, v) in [(t!("Drag MMB").into(), t!("Orbit")), (t!("{} + drag MMB", keys.modifier(Gesture::Pan).label()), t!("Pan")), (t!("Mouse wheel").into(), t!("Zoom"))] {
                        ui.label(k);
                        ui.label(v);
                        ui.end_row();
                    }
                    ui.strong(t!("Gizmo"));
                    ui.end_row();
                    for (k, v) in [
                        (crate::gizmo::GizmoMode::ALL.map(|mode| keys.text(mode.into())).join(" / "), t!("All / move / rotate / scale")),
                        (t!("Arrow, plane").into(), t!("Move along axis or in plane")),
                        (t!("Ring, white ring").into(), t!("Rotate around axis or view axis")),
                        (t!("Cube, center").into(), t!("Scale along axis or uniformly")),
                        (t!("{} while dragging", keys.modifier(Gesture::InvertSnap).label()), t!("Invert snapping")),
                        (t!("{} / RMB while dragging", keys.text(Command::GizmoCancel)), t!("Cancel")),
                    ] {
                        ui.label(k);
                        ui.label(v);
                        ui.end_row();
                    }
                    if self.config.blender_transforms {
                        ui.strong(t!("Blender transformations"));
                        ui.end_row();
                        let axes = if self.config.blender_z_up_keys {
                            t!("World axis (Y and Z swapped), again for object axis, then free")
                        } else {
                            t!("World axis, again for object axis, then free")
                        };
                        let axis_keys = [Command::AxisX, Command::AxisY, Command::AxisZ].map(|c| keys.text(c)).join(" / ");
                        for (key, action) in [
                            ([Command::StartMove, Command::StartRotate, Command::StartScale].map(|c| keys.text(c)).join(" / "), t!("Move / rotate / scale")),
                            (t!("Number").into(), t!("Meters, degrees or factor · Backspace corrects")),
                            (axis_keys.clone(), axes),
                            (t!("Shift + {axis_keys}"), t!("Plane when moving or scaling")),
                            (t!("{} / left click", keys.text(Command::ApplyTransform)), t!("Apply")),
                            (t!("{} / right click", keys.text(Command::GizmoCancel)), t!("Cancel")),
                        ] {
                            ui.label(key);
                            ui.label(action);
                            ui.end_row();
                        }
                    }
                });
            });

        egui::Window::new(t!("About {APP_NAME}")).open(&mut self.show_about).resizable(false).show(ctx, |ui| {
            ui.label(format!("{APP_NAME} {}", env!("CARGO_PKG_VERSION")));
            ui.label(t!("Editor for GIANTS Engine maps (Farming Simulator 25)."));
            ui.label(RichText::new("egui 0.35 · egui_dock 0.20 · wgpu 29 · Phosphor Icons").weak());
        });
    }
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

/// Geänderte XMLs neben der i3d speichern und an die Erfolgsmeldung `msg` hängen. Nach einem Fehler gilt die Map weiter
/// als ungespeichert, das nächste Speichern holt den Rest nach.
fn save_xmls(map: &mut MapDocument, fields: &mut crate::panels::field_toolkit::FieldConfigState, msg: String) -> Result<String, SceneError> {
    let mut saved: Vec<PathBuf> = fields.save(map.path_config())?.into_iter().collect();
    let (path, warnings) = map.save_placeable()?;
    for w in warnings {
        tracing::warn!("{w}");
    }
    saved.extend(path);
    let xmls = map.save_xml_files();
    if xmls.is_err() {
        map.refresh_xml_files();
    }
    saved.extend(xmls?);
    Ok(saved.iter().fold(msg, |msg, p| format!("{msg} (+ {})", p.display())))
}

/// Speichert und liefert eine Erfolgsmeldung (für Konsole). `persp` = Editor-Kamera.
pub fn save_map(map: &mut MapDocument, target: &Path, persp: (scene::glam::Vec3, scene::glam::Vec3)) -> Result<String, SceneError> {
    // Existing cameras already carry their own pose. Only synthesize a missing camera.
    let save_view = !map.has_camera();
    let rep = map.save_with(target, &SaveOptions { persp: save_view.then_some(persp) })?;
    let mut msg = t!("Saved: {}", rep.i3d.display());
    if let Some(s) = &rep.shapes {
        msg += &format!(" (+ {}{})", s.file_name().map(|f| f.to_string_lossy()).unwrap_or_default(), if rep.shapes_encoded { t!(", re-encoded") } else { t!(", copied") });
    }
    if !rep.planes.is_empty() {
        msg += &format!(
            " (+ {})",
            rep.planes.iter().map(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()).collect::<Vec<_>>().join(", ")
        );
    }
    if rep.cooked.total() > 0 {
        msg += &t!(" (collisions cooked: {} triangle mesh, {} convex hull)", rep.cooked.triangle_meshes, rep.cooked.convex_hulls);
        tracing::info!("{}", t!("Collisions cooked: {} tm, {} cm", rep.cooked.triangle_meshes, rep.cooked.convex_hulls));
    }
    if !rep.missing_relative_files.is_empty() {
        tracing::warn!(
            "{}", t!("{} relative files are missing at the target (e.g. {})",
            rep.missing_relative_files.len(),
            rep.missing_relative_files[0]
        ));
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
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if self.ui_script.is_some() && self.ui_script_ready() {
            self.ui_script.iter_mut().for_each(|s| s.feed(raw));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let frame_start = std::time::Instant::now();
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
            tracing::info!(success = true, "{}", t!("New I3D created – location is chosen on first save"));
        }

        // Schließen: bei ungespeicherten Änderungen nachfragen
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && (self.is_modified() || self.environment_dirty() || self.panels.script_editor.unsaved() > 0) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.settings_window = None;
            self.confirm = Some(PendingAction::Close);
        }
        if let Some(window) = &mut self.settings_window {
            window.capture_key(&ctx);
        }
        let language = self.settings_window.as_ref().map_or(self.config.language, SettingsWindow::preview_language);
        if language != i18n::language() {
            i18n::set_language(language);
            self.layout.translate();
            self.panels.asset_browser.language_changed();
            self.panels.map_placeables.language_changed();
            ctx.request_repaint();
        }
        // Darstellung: bei offenem Einstellungsdialog dessen Entwurf als Live-Vorschau, sonst die gespeicherte.
        let appearance = self.settings_window.as_ref().map_or(&self.config.appearance, SettingsWindow::preview_appearance);
        let wanted_theme = appearance.theme();
        self.panels.viewport.render_settings.viewport_grey = appearance.viewport_grey();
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
        let material_dialog = self.panels.material.dialog_open();
        egui::CentralPanel::no_frame().frame(dock_frame).show(ui, |ui| {
            let mut viewer = EditorTabViewer {
                state: &mut self.panels,
                keys: &self.config.keybinds,
                shortcuts_enabled: self.conversion.is_none() && self.new_mod.is_none() && self.model_import.is_none() && self.confirm.is_none() && self.error_dialog.is_none() && self.settings_window.is_none() && !self.vertex_check.pending() && !material_dialog,
                requests: &mut self.requests,
                os_window: None,
                multi_viewport: self.multi_viewport,
                close_place: ClosedPlace::Docked,
            };
            DockArea::new(&mut self.layout.dock)
                .id(egui::Id::new("main-dock"))
                .style(style)
                .show_leaf_collapse_buttons(false)
                .show_inside(ui, &mut viewer);
        });
        let mut drags: Vec<window_drag::TabDragEvent> = Vec::new();
        let mut floating = Vec::new();
        if self.multi_viewport {
            if let Some(r) = ctx.input(|i| i.viewport().inner_rect) {
                self.window_rects.insert(TabLocation::Main, r);
            }
            drags.extend(window_drag::track(&ctx, egui::Id::new("main-dock"), &self.layout.dock, TabLocation::Main));
            window_drag::paint_drop_hint(&ctx, self.cross_drag, &self.layout.dock, TabLocation::Main);
            if self.layout.dock.iter_surfaces().count() > 1 {
                floating.push((TabLocation::Main, window_drag::screen_pointer(&ctx)));
            }
        }

        self.show_os_windows(&ctx, &mut drags, &mut floating);
        if self.multi_viewport {
            self.detach_floating(floating);
            self.handle_tab_drags(&ctx, drags);
            self.raise_new_os_windows(&ctx);
        }
        // Der Viewport hat Vorrang für die Tastenkürzel seines Transformationsmodus.
        if self.conversion.is_none() && self.new_mod.is_none() && self.model_import.is_none() && self.panels.viewport.modal_transform.is_none() && self.confirm.is_none() && self.error_dialog.is_none() && self.settings_window.is_none() && !self.vertex_check.pending() && !self.panels.material.dialog_open() {
            self.shortcuts(&ctx);
        }
        if let Some(file) = crate::model_dialog::dropped(&ctx) {
            let busy = self.load_job.is_some() || self.conversion.is_some() || self.new_mod.is_some() || self.model_import.is_some() || self.confirm.is_some() || self.error_dialog.is_some() || self.settings_window.is_some();
            if !busy {
                self.import_file(file, false);
            }
        }
        self.process_requests(&ctx);
        if let Some(script) = self.panels.script_editor.run.take() {
            let ok = self.run_script(&script);
            let status = &mut self.panels.script_editor.status;
            // Das Log hat die Einzelheiten schon.
            status.0 = Some(if ok { (true, t!("Executed").into()) } else { (false, t!("Failed and undone, details in the log").into()) });
        }
        self.dialogs(&ctx);
        self.script_windows(&ctx);
        if let Some(o) = self.panels.open.as_mut() {
            self.blender.poll(&o.map, now, &ctx);
            if self.confirm.is_none() && self.error_dialog.is_none() {
                self.blender.dialog(&ctx, &mut o.map);
            }
        }
        if self.confirm.is_none() && self.error_dialog.is_none() && self.settings_window.is_none() && self.save_dialog.is_none() {
            self.show_replace(&ctx);
            self.run_menu_request(&ctx);
            self.show_navmesh(&ctx);
            self.vertex_check.dialog(&ctx);
        }
        let free = self.confirm.is_none() && self.error_dialog.is_none() && self.settings_window.is_none() && self.save_dialog.is_none()
            && self.conversion.is_none() && self.new_mod.is_none() && self.model_import.is_none() && !self.panels.material.dialog_open();
        self.run_transfer(&ctx, free);
        if self.confirm.is_none() && self.error_dialog.is_none() {
            self.show_settings(&ctx);
        }
        if std::mem::take(&mut self.panels.scenegraph.request_focus) {
            self.focus_selection();
        }
        let sync_start = std::time::Instant::now();
        self.sync_render(&ctx, frame);
        let ready = self.panels.open.is_some() && self.load_job.is_none() && self.bench_ready();
        crate::icons::update(&mut self.panels.icons, self.panels.open.as_ref(), frame.wgpu_render_state(), &ctx, ready);
        let sync_time = sync_start.elapsed();
        // Auch ohne geöffnetes Dokument vorbereiten. Aktive Anforderungen wurden zuerst eingereiht.
        if let (Some(preload), Some(rs)) = (&mut self.preload, &self.render_state) {
            let mut r = rs.renderer.write();
            if let Some(res) = r.callback_resources.get_mut::<ViewportResources>() {
                if self.panels.open.is_none() {
                    res.scene.pump_mesh_shaders(&rs.device, &rs.queue);
                }
                if preload.pump(&mut res.scene, &rs.device, &rs.queue) {
                    self.preload = None;
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                }
            }
        }
        self.update_title(&ctx);
        if self.load_job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let _ = self.wgpu_ok;

        if self.config.continuous_repaint {
            ctx.request_repaint();
        }
        if let Some(b) = &mut self.bench {
            b.cpu(frame_start.elapsed(), sync_time, &self.panels.viewport.stats);
        }
        self.run_bench(&ctx, now);
        self.run_ui_script(&ctx);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.panels.theme.bg_app.c().to_normalized_gamma_f32()
    }

    fn on_exit(&mut self) {
        if self.persist() {
            tracing::info!(success = true, "{}", t!("Settings saved"));
        }
    }
}

/// Lichter der Szene in den Viewport übernehmen (siehe [`apply_lighting`]).
pub fn apply_lights(vp: &mut crate::panels::viewport::ViewportState, map: &scene::MapDocument) {
    let mut lights = map.scene_lights();
    let environment = map.environment();
    let now = environment.preview.enabled.then(|| environment.conditions());
    vp.light_conditions = now;
    if now.is_some() {
        // Straßenlaternen brennen nur nachts. Ohne Vorschau bleiben wie bisher alle Lichter an.
        lights.local.retain(|l| crate::render_sync::condition(map, l.node, now) == crate::render_sync::Condition::Met);
    }
    let mut nodes = std::collections::HashSet::new();
    for &n in &lights.nodes {
        let mut cur = Some(n);
        while let Some(c) = cur.filter(|&c| nodes.insert(c)) {
            cur = map.parent(c);
        }
    }
    vp.light_nodes = nodes;
    vp.scene_lights = std::sync::Arc::new(apply_lighting(&mut vp.render_settings, &lights));
    // Himmel nur über einer Landschaft; einzelne Modelle stehen wie im GIANTS Editor vor Grau.
    if map.terrain_node().is_none() {
        vp.render_settings.background = render::Background::Grey;
    }
}

/// Beleuchtung aus den Szenenlichtern (Roadmap „Viewport-Beleuchtung“):
/// - Richtungslicht (die Sonne ist ein gewöhnliches `directional`-Licht, bevorzugt mit Namen `sun`): Richtung, Farbe,
///   Himmel; Schatten nur mit `castShadowMap`.
/// - Nur Punkt-/Spotlichter: keine Sonne, kein Himmel – die Lichter bestimmen die direkte Beleuchtung.
/// - Gar keine sichtbaren Lichter: neutrale Standardbeleuchtung ohne Schatten (wie Blenders Solid-Ansicht).
fn apply_lighting(st: &mut render::RenderSettings, lights: &scene::SceneLights) -> Vec<render::LocalLight> {
    let d = render::RenderSettings::default();
    st.background = if lights.sun.is_some() { render::Background::Sky } else { render::Background::Grey };
    st.sun_direction = lights.sun.map_or(d.sun_direction, |s| s.direction);
    st.sun_color = lights.sun.map_or(d.sun_color, |s| s.color);
    st.sun_intensity = if lights.sun.is_none() && !lights.local.is_empty() { 0.0 } else { d.sun_intensity };
    st.sun_shadows = lights.sun.is_some_and(|s| s.cast_shadow);
    st.shadows.split_lambda = lights.sun.map_or(d.shadows.split_lambda, |s| s.split_lambda);
    st.shadows.split_count = lights.sun.map_or(d.shadows.split_count, |s| s.split_count);
    st.shadows.extrusion = lights.sun.map_or(d.shadows.extrusion, |s| s.extrusion);
    st.shadows.light_far = lights.sun.map_or(d.shadows.light_far, |s| s.shadow_far);
    let mut profiles = std::collections::HashMap::new();
    lights
        .local
        .iter()
        .map(|l| render::LocalLight {
            right: l.right,
            profile: l.profile.as_ref().and_then(|path| profiles.entry(path).or_insert_with(|| {
                let result = render::lights::read_ies(path);
                if result.is_none() {
                    tracing::warn!("{}", t!("IES profile not readable or not supported: {}", path.display()));
                }
                result
            }).clone()),
            scattering: l.scattering,
            scatter_angle: l.scatter_angle,
            cast_shadow: l.cast_shadow,
            shadow_bias: l.shadow_bias,
            shadow_far: l.shadow_far,
            position: l.position,
            direction: l.direction,
            color: l.color,
            range: l.range,
            cone_angle: l.cone_angle,
            drop_off: l.drop_off,
            diffuse: l.diffuse,
            specular: l.specular,
        })
        .collect()
}

/// Rechtecke für den GPU-Upload zusammenfassen: eine Vereinigung, solange sie klein bleibt (Pinsel, Undo eines
/// kurzen Strichs), sonst einzeln (Undo eines langen Strichs quer über die Map).
fn coalesce_rects(rects: &[[usize; 4]]) -> Vec<[usize; 4]> {
    let Some(&first) = rects.first() else { return Vec::new() };
    let u = rects.iter().fold(first, |a, &b| scene::terrain_edit::union(Some(a), b));
    let sum: usize = rects.iter().map(|r| r[2] * r[3]).sum();
    if u[2] * u[3] <= (512 * 512).max(sum * 2) {
        vec![u]
    } else {
        let mut v = rects.to_vec();
        v.sort_unstable();
        v.dedup();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_visible_directional_light_is_the_sun() {
        let mut settings = render::RenderSettings::default();
        for (lights, expected) in [
            (r#"<Light name="SuN" type="directional" rotation="-30 0 0" nodeId="1"/>"#, true),
            ("", false),
            (r#"<Light name="fill" type="directional" nodeId="1"/>"#, true),
            (r#"<Light name="sun" type="point" nodeId="1"/>"#, false),
            (r#"<TransformGroup name="hidden" visibility="false" nodeId="2">
                <Light name="sun" type="directional" nodeId="1"/>
            </TransformGroup>"#, false),
        ] {
            apply_lighting(&mut settings, &light_map(lights).scene_lights());
            assert_eq!(settings.background == render::Background::Sky, expected, "{lights}");
        }
    }

    fn light_map(lights: &str) -> scene::MapDocument {
        let xml = format!(r#"<i3D name="test" version="1.6"><Scene>{lights}</Scene></i3D>"#);
        let doc = i3dxml::Document::from_bytes(xml.as_bytes()).unwrap();
        scene::MapDocument::from_document(doc, None, scene::PathConfig::with_data_dir("C:/game/data"))
    }

    /// Roadmap „Viewport-Beleuchtung“: ohne Lichter neutral und schattenfrei, sonst bestimmen die Szenenlichter.
    #[test]
    fn scene_lights_drive_direct_lighting_and_shadows() {
        let d = render::RenderSettings::default();
        let mut st = d;
        // keine Lichter: neutrale Standardsonne, keine Schatten
        assert!(apply_lighting(&mut st, &light_map("").scene_lights()).is_empty());
        assert_eq!((st.sun_intensity, st.sun_shadows, st.background), (d.sun_intensity, false, render::Background::Grey));
        // nur ein Punktlicht: keine Sonne, das Licht wird übergeben
        let local = apply_lighting(&mut st, &light_map(r#"<Light name="l" type="point" translation="1 2 3" color="1 0.5 0" range="6" nodeId="1"/>"#).scene_lights());
        assert_eq!(st.sun_intensity, 0.0);
        assert!(!st.sun_shadows);
        assert_eq!(local.len(), 1);
        assert_eq!((local[0].position, local[0].range, local[0].cone_angle), (render::glam::Vec3::new(1.0, 2.0, 3.0), 6.0, None));
        // Sonne mit/ohne castShadowMap
        apply_lighting(&mut st, &light_map(r#"<Light name="sun" type="directional" castShadowMap="true" nodeId="1"/>"#).scene_lights());
        assert_eq!((st.sun_intensity, st.sun_shadows), (d.sun_intensity, true));
        apply_lighting(&mut st, &light_map(r#"<Light name="sun" type="directional" nodeId="1"/>"#).scene_lights());
        assert!(!st.sun_shadows);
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
    fn benchmark_without_references_can_start() {
        assert!(references_ready(0, false));
        assert!(!references_ready(1, false));
        assert!(!references_ready(0, true));
    }

    #[test]
    fn bench_reports_after_duration() {
        let mut b = Bench::new(1.0, 0, 0, 0);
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

/// Geänderte CVs einer Spline-Oberfläche ohne neue Geometrie übernehmen; gibt die betroffenen Slots zurück.
fn overwrite_surface(scene: &mut render::SceneRenderer, queue: &render::wgpu::Queue, o: &mut OpenMap, id: u32) -> Option<Vec<u32>> {
    let up = crate::render_sync::surface_update(&o.map, &o.table, id)?;
    let nodes = o.map.find_nodes(|n| o.map.shape_id(n) == Some(id));
    // Decals projizieren die Geometrie und werden immer neu aufgebaut
    if nodes.iter().any(|&n| o.map.attr(n, "terrainDecal").as_deref() == Some("true")) {
        return None;
    }
    let first = scene.mesh_base_vertex(up.part)?;
    if !scene.write_vertices(queue, first, &up.vertices, &[up.part], up.sphere) {
        return None;
    }
    o.table.shapes.get_mut(&id)?.sphere = up.sphere;
    Some(nodes.into_iter().flat_map(|n| o.sync.set_skinned(n, None, up.sphere)).collect())
}

/// Verformte Skin-Vertices in die Geometrie-Arena schreiben (alle Teile des Meshes liegen zusammenhängend).
pub(crate) fn upload_skin(scene: &mut render::SceneRenderer, queue: &render::wgpu::Queue, table: &crate::render_sync::MeshTable, d: &crate::skinning::Deformed) {
    let Some(sm) = table.shapes.get(&d.shape_id) else { return };
    let Some(src) = &sm.skin else { return };
    let ids: Vec<render::MeshId> = sm.parts.iter().flatten().copied().collect();
    let first = sm.parts.iter().zip(&src.part_bases).find_map(|(p, &base)| Some(scene.mesh_base_vertex((*p)?)? - base as i32));
    if let Some(first) = first {
        if !scene.write_vertices(queue, first, &d.vertices, &ids, d.sphere) {
            tracing::warn!("{}", t!("Skin of shape {} not uploaded", d.shape_id));
        }
    }
}

#[cfg(test)]
mod file_tests;

/// Skript-Kontext (Map + Terrainhöhe) für die Dauer von `f`; `None` ohne geöffnete Map.
/// Ob mindestens ein ausgewähltes Objekt sichtbar ist.
fn selection_visible(map: &MapDocument) -> bool {
    map.selection.nodes().iter().any(|&n| map.is_node(n) && map.own_visibility(n))
}

fn with_script_context<R>(open: Option<&mut OpenMap>, f: impl FnOnce(Option<scripting::Context<'_>>) -> R) -> R {
    let Some(o) = open else { return f(None) };
    // Skripte sehen das echte Gelände, nicht die Vorschau des Road Toolkit
    let terrain = o.terrain.clone().map(|t| match o.map.shared_heightmap() {
        Some(h) if !std::sync::Arc::ptr_eq(&h, &t.heights) => {
            let mut real = (*t).clone();
            real.heights = h;
            std::sync::Arc::new(real)
        }
        _ => t,
    });
    let height = move |x: f32, z: f32| terrain.as_deref().and_then(|t| t.height_at_world(x, z));
    let has_terrain = o.terrain.is_some();
    f(Some(scripting::Context { map: &mut o.map, terrain_height: has_terrain.then_some(&height as &dyn Fn(f32, f32) -> Option<f32>) }))
}

/// Einträge eines Skriptordners: erst Unterordner als Untermenüs, dann die Skripte.
fn script_folder_menu(ui: &mut egui::Ui, folder: &scripting::ScriptFolder, has_map: bool, run: &mut Option<scripting::Script>) {
    for sub in &folder.folders {
        ui.menu_button(format!("{} {}", icons::FOLDER, sub.name), |ui| script_folder_menu(ui, sub, has_map, run));
    }
    for script in &folder.scripts {
        let mut r = ui.add_enabled(has_map, egui::Button::new(&script.name));
        if !script.description.is_empty() {
            r = r.on_hover_text(&script.description);
        }
        if r.clicked() {
            *run = Some(script.clone());
        }
    }
}
