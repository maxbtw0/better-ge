//! Persistente Einstellungen: `<config_dir>/Better GE/config.ron`
//! (Windows: `%APPDATA%\Better GE\config.ron`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::camera::{EditorCamera, NavScheme};
use crate::theme::{Appearance, Rgb, Theme};
use crate::workspace::{Preset, WorkspaceLayout};

/// 2: Logo-Grün statt Blau als Standardakzent.
pub const CONFIG_VERSION: u32 = 2;
/// Wählbarer Bereich des Streaming-Budgets (MiB).
pub const TEXTURE_BUDGET: std::ops::RangeInclusive<u32> = 512..=16384;
pub const TEXTURE_SIZES: [u32; 5] = [512, 1024, 2048, 4096, 8192];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Sprache der Oberfläche, beim ersten Start die von Windows.
    pub language: i18n::Language,
    pub version: u32,
    pub nav_scheme: NavScheme,
    pub nav_speed: f32,
    pub blender_transforms: bool,
    pub blender_z_up_keys: bool,
    pub transform_guides: bool,
    #[serde(skip_serializing_if = "crate::keybinds::Keybinds::is_default")]
    pub keybinds: crate::keybinds::Keybinds,
    pub undo_steps: usize,
    /// Immer neu zeichnen (Benchmark/Debug); sonst reaktiv.
    pub continuous_repaint: bool,
    pub show_grid: bool,
    pub show_axes: bool,
    /// Darstellung der Auswahl im Viewport.
    pub selection_display: SelectionDisplay,
    /// Auswahlfarbe im Viewport (sRGB).
    pub selection_color: Rgb,
    /// Theme, Akzentfarbe und Schriftgröße (frühere Felder unter `theme` werden ignoriert).
    pub appearance: Appearance,
    pub camera: EditorCamera,
    /// Name des zuletzt gewählten Workspaces (Preset oder eigener).
    pub active_workspace: String,
    /// Layout beim Beenden (wird beim Start wiederhergestellt).
    pub current_layout: Option<WorkspaceLayout>,
    /// Vom Nutzer benannte Workspaces.
    pub saved_workspaces: BTreeMap<String, WorkspaceLayout>,
    /// Zuletzt geöffnete Maps (neueste zuerst).
    pub recent_files: Vec<PathBuf>,
    /// Grafik-Backend (wirkt nach Neustart).
    pub gpu_backend: GpuBackend,
    /// VSync (wirkt nach Neustart).
    pub vsync: bool,
    /// Statistik oben links im Viewport.
    pub show_polycount: bool,
    /// Inhalt und Aussehen der Statistik.
    pub stats_overlay: crate::stats_overlay::StatsConfig,
    pub wireframe: bool,
    /// `clipDistance`/LOD wie im GE beachten.
    pub use_view_distance: bool,
    /// Materialtexturen anzeigen.
    pub textures: bool,
    /// Normal Maps anzeigen.
    pub normal_maps: bool,
    /// Normal Maps in DirectX-Konvention (Y−) lesen (Standard: OpenGL, Y+).
    pub normal_map_directx: bool,
    /// Größte geladene Texturkante in Pixeln (größere Mip-Stufen werden übersprungen; Speicherbudget).
    pub texture_max_size: u32,
    /// Terrain-Textur-Layer anzeigen (aus = einfarbiges Terrain).
    pub terrain_textures: bool,
    /// Layer für Terrain-Texel ohne Gewicht (Name; leer = automatisch: erster „grass*“-Layer).
    pub terrain_fallback_layer: String,
    /// terrainDecal-Meshes mit `renderedInViewports="false"` nur projiziert zeigen (Mesh ausblenden) [H].
    pub hide_decal_meshes: bool,
    /// Foliage (Gras, Feldfrüchte, Bodenbewuchs, Steine) anzeigen.
    pub show_foliage: bool,
    /// Faktor auf die Foliage-Sichtweiten.
    pub foliage_distance: f32,
    /// Feldboden (gegrubbert, gepflügt, …) aus der Ground-Density-Map anzeigen.
    pub ground_detail: bool,
    /// Faktor auf das Bodenrelief (Displacement + Parallax; 0 = flach).
    pub ground_parallax: f32,
    /// Pflugschar (customLayer) auf gepflügten Feldern einblenden.
    pub plow_share: bool,
    /// Sonnenschatten (Cascaded Shadow Maps).
    pub shadows: bool,
    /// Auflösung einer Schattenkaskade (px).
    pub shadow_resolution: u32,
    /// Schattendistanz (m).
    pub shadow_distance: f32,
    /// Foliage wirft Schatten (kostet).
    pub shadow_foliage: bool,
    /// Weiche Schatten (PCF); aus = harte Kanten.
    pub soft_shadows: bool,
    pub ge_lighting: bool,
    /// Terrain anzeigen.
    pub show_terrain: bool,
    /// Terrain-Detail (Chunk-Unterteilung, siehe `RenderSettings::terrain_detail`).
    pub terrain_detail: f32,
    /// Placeable-Vorschau: Wind, Schnee, Nässe, Diagnose (siehe `RenderSettings::weather`).
    pub weather: [f32; 4],
    /// Uhrzeit, Jahreszeit und Wetter des Fensters „Umgebung“. Wind, Schnee und Nässe stehen für ältere Versionen
    /// zusätzlich in `weather`; fehlt dieser Eintrag, gelten sie von dort ([`AppConfig::environment`]).
    pub environment: Option<scene::environment::Preview>,
    /// Ansicht-Menü: Anzeigen/Auswählbar, Kameramodi, Lupe.
    pub view: crate::view_options::ViewOptions,
    /// Zuletzt gewähltes Qualitätsprofil (Ansicht → Profil).
    pub quality_profile: crate::view_options::QualityProfile,
    /// Texturen nach Entfernung nachladen (aus = alle bis `texture_max_size` vollständig laden).
    pub texture_streaming: bool,
    /// Obergrenze für alle Texturen beim Streaming (MiB).
    pub texture_budget_mb: u32,
    /// Transform-Gizmo: Modus, Ausrichtung, Raster.
    pub gizmo: crate::gizmo::GizmoSettings,
    /// Werkzeugleiste unter der Menüleiste (Inhalt/Reihenfolge frei wählbar).
    pub toolbar: crate::toolbar::ToolbarConfig,
    /// Gruppen von „Attribute übertragen“.
    pub transfer: scene::attribute_transfer::Groups,
    /// Installationsordner des Basisspiels (`$data` = `<game_dir>/data`, Shader unter `data/shaders`).
    pub game_dir: PathBuf,
    pub fs22_dir: PathBuf,
    /// Fester Pfad zu `blender.exe` (`None` = neueste gefundene Installation).
    pub blender_path: Option<PathBuf>,
    /// GIANTS TestRunner (`TestRunner_public.exe`, vom Nutzer im GDN geladen).
    pub test_runner: Option<PathBuf>,
    /// `editor.exe` für den TestRunner (`None` = neuester GIANTS Editor 10.0.x).
    pub giants_editor: Option<PathBuf>,
    /// Terrain-Pinsel: Einstellungen je Reiter und Voreinstellungen.
    pub brushes: crate::terrain_brush::BrushConfig,
    /// Asset Browser: eigener Asset-Ordner, Art des Einfügens.
    pub assets: crate::panels::asset_browser::AssetSettings,
    /// Letzte Eingaben unter „Neuer Mod aus Spielinhalt“.
    pub new_mod: crate::new_mod::NewModSettings,
    /// Letzte Eingaben unter „Modell importieren“.
    pub model_import: crate::model_dialog::ImportSettings,
    /// Fenster „Icons“.
    pub icons: crate::icons::IconSettings,
    /// Skripte und Konsole einschränken (siehe `scripting::sandbox`); der MCP ist es immer.
    pub script_protection: bool,
    /// Ordner, in denen Skripte und der MCP zusätzlich lesen und schreiben dürfen.
    pub script_folders: Vec<PathBuf>,
    /// MCP-Server für KI-Programme (siehe [`crate::mcp`]).
    pub mcp: bool,
}

/// Darstellung ausgewählter Objekte im Viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectionDisplay {
    /// Ganzes Objekt einfärben.
    #[default]
    Object,
    /// Dreieckskanten des Meshes in der Auswahlfarbe (wie im GIANTS Editor).
    Wireframe,
}

impl SelectionDisplay {
    pub fn style(self) -> render::SelectionStyle {
        match self {
            SelectionDisplay::Object => render::SelectionStyle::Tint,
            SelectionDisplay::Wireframe => render::SelectionStyle::Wireframe,
        }
    }
}

/// Standard-Auswahlfarbe (= [`render::DEFAULT_SELECTION_COLOR`]).
pub const DEFAULT_SELECTION_COLOR: Rgb = Rgb(255, 179, 64);

/// Auswahlfarbe für den Renderer (sRGB 0–1).
pub fn selection_color_vec(c: Rgb) -> render::glam::Vec3 {
    render::glam::Vec3::new(c.0 as f32, c.1 as f32, c.2 as f32) / 255.0
}

/// Grafik-Backend. Standard unter Windows: DX12 (Vulkan-Overlay-Layer anderer Programme erzeugen sonst
/// Fehlermeldungen).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GpuBackend {
    #[default]
    Auto,
    Dx12,
    Vulkan,
}

impl GpuBackend {
    pub const ALL: [GpuBackend; 3] = [GpuBackend::Auto, GpuBackend::Dx12, GpuBackend::Vulkan];

    pub fn label(self) -> &'static str {
        match self {
            GpuBackend::Auto => if cfg!(windows) { t!("Automatic (DX12)") } else { t!("Automatic") },
            GpuBackend::Dx12 => "DirectX 12",
            GpuBackend::Vulkan => "Vulkan",
        }
    }

    /// Backends für die wgpu-Instanz.
    pub fn backends(self) -> render::wgpu::Backends {
        use render::wgpu::Backends;
        match self {
            GpuBackend::Dx12 => Backends::DX12,
            GpuBackend::Vulkan => Backends::VULKAN,
            GpuBackend::Auto if cfg!(windows) => Backends::DX12,
            GpuBackend::Auto => Backends::PRIMARY,
        }
    }

    pub fn parse(s: &str) -> Option<GpuBackend> {
        match s.to_ascii_lowercase().as_str() {
            "dx12" | "d3d12" => Some(GpuBackend::Dx12),
            "vulkan" | "vk" => Some(GpuBackend::Vulkan),
            "auto" => Some(GpuBackend::Auto),
            _ => None,
        }
    }
}

pub const MAX_RECENT: usize = 10;

impl AppConfig {
    /// Aus der gespeicherten Darstellung abgeleitete Palette.
    pub fn theme(&self) -> Theme {
        self.appearance.theme()
    }

    /// Programme für „Mod prüfen“.
    pub fn test_programs(&self) -> crate::test_runner::Programs {
        crate::test_runner::Programs { runner: self.test_runner.clone().unwrap_or_default(), editor: self.giants_editor.clone(), game_dir: self.game_dir.clone() }
    }

    /// `$data`-Auflösung und Schreibschutz aus dem Basegame-Pfad.
    pub fn paths(&self) -> scene::PathConfig {
        let mut paths = scene::PathConfig::with_game_dir(&self.game_dir);
        if !self.fs22_dir.as_os_str().is_empty() {
            paths.protected_dirs.push(self.fs22_dir.clone());
        }
        paths
    }

    /// Was Python-Skripte und der MCP dürfen.
    pub fn script_rules(&self) -> scripting::sandbox::Settings {
        let user = config_dir();
        scripting::sandbox::Settings {
            protect: self.script_protection,
            folders: self.script_folders.clone(),
            user_dirs: user.iter().flat_map(|d| [d.join(ASSETS), d.join("icons")]).chain([self.assets.folder.clone()]).collect(),
            scripts_dir: user.map(|d| d.join("scripts")),
            mods_dir: dirs::document_dir().map(|d| d.join("My Games").join("FarmingSimulator2025").join("mods")),
        }
    }

    /// Überträgt die gespeicherten Darstellungsoptionen in die Renderer-Einstellungen.
    pub fn apply_to_render(&self, rs: &mut render::RenderSettings, supports_wireframe: bool) {
        rs.show_grid = self.show_grid;
        rs.show_axes = self.show_axes;
        rs.show_terrain = self.show_terrain;
        rs.wireframe = self.wireframe && supports_wireframe;
        rs.selection_style = self.selection_display.style();
        rs.selection_color = selection_color_vec(self.selection_color);
        rs.use_view_distance = self.use_view_distance;
        rs.textures = self.textures;
        rs.normal_maps = self.normal_maps;
        rs.normal_map_directx = self.normal_map_directx;
        rs.terrain_textures = self.terrain_textures;
        rs.show_foliage = self.show_foliage;
        rs.foliage_distance = self.foliage_distance.clamp(0.1, 4.0);
        rs.ground_detail = self.ground_detail;
        rs.ground_parallax = self.ground_parallax.clamp(0.0, 3.0);
        rs.plow_share = self.plow_share;
        rs.terrain_detail = self.terrain_detail.clamp(0.5, 4.0);
        rs.weather = self.weather;
        rs.soft_shadows = self.soft_shadows;
        rs.ge_lighting = self.ge_lighting;
        rs.shadows = render::ShadowSettings {
            enabled: self.shadows,
            resolution: self.shadow_resolution.clamp(512, 8192),
            distance: self.shadow_distance.clamp(50.0, 2000.0),
            foliage: self.shadow_foliage,
            ..rs.shadows
        };
        rs.show_selection = self.view.show.selected;
        rs.show_decals = self.view.show.terrain_decals;
        rs.terrain_wireframe = self.view.show.terrain_wireframe && supports_wireframe;
    }

    /// Umgebung für eine neu geöffnete Map.
    pub fn environment(&self) -> scene::environment::Preview {
        self.environment.clone().unwrap_or_else(|| {
            let [wind, snow, wetness, _] = self.weather;
            scene::environment::Preview { wind, snow, wetness, ..Default::default() }
        })
    }

    /// Gegenstück zu [`AppConfig::apply_to_render`] (Laufzeitzustand → Konfiguration).
    pub fn read_from_render(&mut self, rs: &render::RenderSettings) {
        self.show_grid = rs.show_grid;
        self.show_axes = rs.show_axes;
        self.show_terrain = rs.show_terrain;
        self.wireframe = rs.wireframe;
        self.use_view_distance = rs.use_view_distance;
        self.textures = rs.textures;
        self.normal_maps = rs.normal_maps;
        self.normal_map_directx = rs.normal_map_directx;
        self.terrain_textures = rs.terrain_textures;
        self.show_foliage = rs.show_foliage;
        self.foliage_distance = rs.foliage_distance;
        self.ground_detail = rs.ground_detail;
        self.ground_parallax = rs.ground_parallax;
        self.plow_share = rs.plow_share;
        self.terrain_detail = rs.terrain_detail;
        self.weather = rs.weather;
        self.soft_shadows = rs.soft_shadows;
        self.ge_lighting = rs.ge_lighting;
        self.shadows = rs.shadows.enabled;
        self.shadow_resolution = rs.shadows.resolution;
        self.shadow_distance = rs.shadows.distance;
        self.shadow_foliage = rs.shadows.foliage;
    }

    /// Datei an den Anfang der Liste "Zuletzt geöffnet".
    pub fn push_recent(&mut self, path: &Path) {
        let p = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.recent_files.retain(|r| r != &p);
        self.recent_files.insert(0, p);
        self.recent_files.truncate(MAX_RECENT);
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            // Tests vergleichen mit den englischen Quelltexten
            language: if cfg!(test) { i18n::Language::English } else { i18n::Language::system() },
            nav_scheme: NavScheme::Giants,
            blender_transforms: true,
            blender_z_up_keys: false,
            transform_guides: true,
            nav_speed: 30.0,
            keybinds: Default::default(),
            undo_steps: 32,
            continuous_repaint: false,
            show_grid: true,
            show_axes: true,
            selection_display: SelectionDisplay::Object,
            selection_color: DEFAULT_SELECTION_COLOR,
            appearance: Appearance::default(),
            camera: EditorCamera::default(),
            active_workspace: Preset::Map.name().to_string(),
            current_layout: None,
            saved_workspaces: BTreeMap::new(),
            recent_files: Vec::new(),
            gpu_backend: GpuBackend::Auto,
            vsync: true,
            show_polycount: true,
            stats_overlay: Default::default(),
            wireframe: false,
            use_view_distance: true,
            textures: true,
            normal_maps: true,
            normal_map_directx: false,
            texture_max_size: 2048,
            terrain_textures: true,
            terrain_fallback_layer: String::new(),
            hide_decal_meshes: true,
            show_foliage: true,
            foliage_distance: 1.0,
            ground_detail: true,
            ground_parallax: 1.0,
            plow_share: false,
            shadows: true,
            shadow_resolution: 2048,
            shadow_distance: 400.0,
            shadow_foliage: false,
            soft_shadows: true,
            ge_lighting: true,
            show_terrain: true,
            terrain_detail: 2.0,
            weather: [0.3, 0.0, 0.0, 0.0],
            environment: None,
            view: Default::default(),
            quality_profile: Default::default(),
            texture_streaming: true,
            texture_budget_mb: 4096,
            gizmo: crate::gizmo::GizmoSettings::default(),
            toolbar: Default::default(),
            transfer: Default::default(),
            game_dir: PathBuf::from(scene::paths::DEFAULT_GAME_DIR),
            fs22_dir: detect_fs22(Path::new(scene::paths::DEFAULT_GAME_DIR)),
            blender_path: None,
            test_runner: None,
            giants_editor: None,
            brushes: Default::default(),
            assets: Default::default(),
            new_mod: Default::default(),
            model_import: Default::default(),
            icons: Default::default(),
            script_protection: true,
            script_folders: Vec::new(),
            mcp: false,
        }
    }
}

/// Check the FS25 library first, then the libraries registered in Steam.
pub fn detect_fs22(game: &Path) -> PathBuf {
    let folder = "Farming Simulator 22";
    let sibling = game.parent().unwrap_or(game).join(folder);
    if sibling.join("data/shaders").is_dir() {
        return sibling;
    }
    let libraries = scene::paths::steam_libraries(Some(game));
    libraries.iter().map(|l| l.join("steamapps/common").join(folder)).find(|p| p.join("data/shaders").is_dir()).unwrap_or(sibling)
}

/// Ordner des Nutzers für Einstellungen, eigene Skripte, Icons und Assets (`%APPDATA%/Better GE`).
pub fn config_dir() -> Option<PathBuf> {
    crate::background::dir("config").or_else(|| dirs::config_dir().map(|d| d.join("Better GE")))
}

/// Unterordner für eigene Dateien des Nutzers.
pub const USER_FOLDERS: [&str; 3] = ["scripts", "icons", ASSETS];
pub const ASSETS: &str = "assets";

/// Einstellungsordner vor Version 1.0 (`%APPDATA%/bettereditor`).
pub fn legacy_config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("bettereditor"))
}

/// Legt den Nutzerordner an und übernimmt beim ersten Start die Einstellungen von vor Version 1.0.
pub fn prepare_user_dir() {
    if crate::background::active() {
        return;
    }
    let (Some(new), Some(old)) = (config_dir(), legacy_config_dir()) else { return };
    match migrate(&old, &new) {
        Ok(true) => tracing::info!("{}", t!("Settings copied from {} to {}", old.display(), new.display())),
        Ok(false) => {}
        Err(e) => tracing::warn!("{}", t!("Settings not copied from {}: {e}", old.display())),
    }
    for name in USER_FOLDERS {
        if let Err(e) = std::fs::create_dir_all(new.join(name)) {
            tracing::warn!("{}", t!("Folder not created: {} ({e})", new.join(name).display()));
        }
    }
}

/// Kopiert die alten Einstellungen (sie bleiben für ältere Versionen liegen), solange `new` noch keine hat. Vorhandene
/// Dateien bleiben. `config.ron` kommt zuletzt: Bricht das Kopieren ab, holt der nächste Start es nach.
fn migrate(old: &Path, new: &Path) -> std::io::Result<bool> {
    const CONFIG: &str = "config.ron";
    if new.join(CONFIG).exists() || !old.join(CONFIG).is_file() {
        return Ok(false);
    }
    copy_missing(old, new, &|p| p != old.join(CONFIG))?;
    let part = new.join("config.ron.part");
    std::fs::copy(old.join(CONFIG), &part)?;
    std::fs::rename(part, new.join(CONFIG))?;
    Ok(true)
}

fn copy_missing(from: &Path, to: &Path, wanted: &dyn Fn(&Path) -> bool) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let (source, target) = { let e = e?; (e.path(), to.join(e.file_name())) };
        if source.is_dir() {
            copy_missing(&source, &target, wanted)?;
        } else if wanted(&source) && !target.exists() {
            std::fs::copy(source, target)?;
        }
    }
    Ok(())
}

/// Ordner für Logs, Absturzberichte usw. (`%LOCALAPPDATA%/betterGE/<name>`).
pub fn local_dir(name: &str) -> PathBuf {
    crate::background::dir("local").unwrap_or_else(|| dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("betterGE")).join(name)
}

/// Pfad der Konfigurationsdatei. `BETTEREDITOR_CONFIG` überschreibt ihn (Tests/Benchmarks, ohne die
/// Nutzerkonfiguration anzufassen).
pub fn config_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("BETTEREDITOR_CONFIG").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    config_dir().map(|d| d.join("config.ron"))
}

/// Im Installer gewählte Sprache (Datei `language` im Nutzerordner), gilt einmal.
fn take_setup_language(dir: &Path) -> Option<i18n::Language> {
    let file = dir.join("language");
    let code = std::fs::read_to_string(&file).ok()?;
    let _ = std::fs::remove_file(file);
    i18n::Language::ALL.into_iter().find(|l| l.code() == code.trim())
}

impl AppConfig {
    /// Lädt die Konfiguration samt der Sprache, die im Installer gewählt wurde.
    pub fn load() -> Self {
        let mut c = Self::load_saved();
        if let Some(l) = config_dir().and_then(|d| take_setup_language(&d)) {
            c.language = l;
            if let Err(e) = c.save() {
                tracing::warn!("{}", t!("Settings not saved: {e}"));
            }
        }
        c
    }

    /// Lädt die Konfiguration; bei Fehlern Standardwerte (mit Warnung, defekte Datei wird gesichert).
    fn load_saved() -> Self {
        let Some(path) = config_path() else {
            tracing::warn!("{}", t!("No configuration directory found – default settings"));
            return Self::default();
        };
        match Self::load_from(&path) {
            Ok(Some(mut c)) => {
                c.assets.replace_unused_legacy_folder();
                tracing::info!(success = true, "{}", t!("Settings loaded: {}", path.display()));
                c
            }
            Ok(None) => Self::default(),
            Err(e) => {
                let backup = path.with_extension("ron.broken");
                let _ = std::fs::rename(&path, &backup);
                tracing::warn!("{}", t!("Settings unreadable ({e}); backed up as {} – default values", backup.display()));
                Self::default()
            }
        }
    }

    pub fn load_from(path: &Path) -> Result<Option<Self>, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let mut c: Self = ron::from_str(&text).map_err(|e| e.to_string())?;
        if c.version < 2 && c.appearance.accent == crate::theme::OLD_DEFAULT_ACCENT {
            c.appearance.accent = crate::theme::LOGO_GREEN;
        }
        c.version = CONFIG_VERSION;
        c.toolbar.add_new_items();
        if let Some(l) = &mut c.current_layout {
            l.sanitize();
        }
        for l in c.saved_workspaces.values_mut() {
            l.sanitize();
        }
        Ok(Some(c))
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_path().ok_or_else(|| t!("No configuration directory found").to_string())?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let text = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default()).map_err(|e| e.to_string())?;
        scene::write_atomic(path, text.as_bytes()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Tab;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("bettereditor-test-{}-{name}", std::process::id())).join("config.ron")
    }

    #[test]
    fn language_from_the_installer_counts_once() {
        let dir = temp_path("language").parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("language"), "de").unwrap();
        assert_eq!(take_setup_language(&dir), Some(i18n::Language::German));
        assert_eq!(take_setup_language(&dir), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn settings_from_before_1_0_are_copied_once() {
        let base = temp_path("migrate").parent().unwrap().to_path_buf();
        let _ = std::fs::remove_dir_all(&base);
        let (old, new) = (base.join("bettereditor"), base.join("Better GE"));
        assert!(!migrate(&old, &new).unwrap(), "ohne alte Einstellungen nichts zu tun");
        std::fs::create_dir_all(old.join("converter")).unwrap();
        std::fs::write(old.join("config.ron"), "alt").unwrap();
        std::fs::write(old.join("converter/decisions.json"), "{}").unwrap();
        std::fs::write(old.join("road_surfaces.json"), "alt").unwrap();
        // vom Installer oder einem abgebrochenen Umzug schon vorhanden
        std::fs::create_dir_all(new.join("scripts")).unwrap();
        std::fs::write(new.join("road_surfaces.json"), "neu").unwrap();

        assert!(migrate(&old, &new).unwrap());
        let read = |p: &str| std::fs::read_to_string(new.join(p)).unwrap();
        assert_eq!((read("config.ron"), read("converter/decisions.json"), read("road_surfaces.json")), ("alt".into(), "{}".into(), "neu".into()));
        assert!(old.join("config.ron").is_file(), "bleibt für ältere Versionen");

        std::fs::write(new.join("config.ron"), "neu").unwrap();
        assert!(!migrate(&old, &new).unwrap());
        assert_eq!(read("config.ron"), "neu");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn save_and_load_roundtrip() {
        use crate::keybinds::{Command, Gesture, Modifier};
        use egui::{Key, KeyboardShortcut, Modifiers};
        let path = temp_path("roundtrip");
        let mut c = AppConfig {
            nav_scheme: NavScheme::Blender,
            nav_speed: 75.0,
            blender_transforms: false,
            blender_z_up_keys: true,
            transform_guides: false,
            selection_display: SelectionDisplay::Wireframe,
            selection_color: Rgb(0, 255, 0),
            ..Default::default()
        };
        c.keybinds.set_key(Command::Save, KeyboardShortcut::new(Modifiers::ALT, Key::F8)).unwrap();
        c.keybinds.set_modifier(Gesture::Pan, Modifier::Control);
        let mut l = Preset::Vehicle.layout();
        l.pop_out(Tab::Console, [300.0, 200.0]);
        c.saved_workspaces.insert("Mein Layout".into(), l);
        c.current_layout = Some(Preset::Map.layout());
        c.save_to(&path).unwrap();
        let back = AppConfig::load_from(&path).unwrap().unwrap();
        assert_eq!(back.nav_scheme, NavScheme::Blender);
        assert_eq!(back.nav_speed, 75.0);
        assert!(!back.blender_transforms);
        assert!(back.blender_z_up_keys);
        assert!(!back.transform_guides);
        assert_eq!(back.selection_display, SelectionDisplay::Wireframe);
        assert_eq!(back.selection_color, Rgb(0, 255, 0));
        assert_eq!(back.saved_workspaces["Mein Layout"].os_windows.len(), 1);
        assert_eq!(back.camera, c.camera);
        assert_eq!(back.keybinds, c.keybinds);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn recent_files_are_unique_and_bounded() {
        let mut c = AppConfig::default();
        for i in 0..15 {
            c.push_recent(Path::new(&format!("C:/maps/m{i}.i3d")));
        }
        c.push_recent(Path::new("C:/maps/m3.i3d"));
        assert_eq!(c.recent_files.len(), MAX_RECENT);
        assert!(c.recent_files[0].ends_with("m3.i3d"));
        assert_eq!(c.recent_files.iter().filter(|p| p.ends_with("m3.i3d")).count(), 1);
        assert_eq!(GpuBackend::parse("Vulkan"), Some(GpuBackend::Vulkan));
        if cfg!(windows) {
            assert_eq!(GpuBackend::Auto.backends(), render::wgpu::Backends::DX12);
        }
    }

    #[test]
    fn missing_file_is_none_and_partial_file_uses_defaults() {
        let path = temp_path("partial");
        assert!(AppConfig::load_from(&path).unwrap().is_none());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "(nav_speed: 5.0)").unwrap();
        let c = AppConfig::load_from(&path).unwrap().unwrap();
        assert_eq!(c.nav_speed, 5.0);
        assert_eq!(c.nav_scheme, NavScheme::Giants);
        assert!(c.blender_transforms);
        assert!(!c.blender_z_up_keys);
        assert!(c.transform_guides);
        assert_eq!(c.selection_display, SelectionDisplay::Object);
        assert_eq!(c.selection_color, DEFAULT_SELECTION_COLOR);
        assert!(c.keybinds.is_default());
        std::fs::write(&path, "kaputt(").unwrap();
        assert!(AppConfig::load_from(&path).is_err());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn old_default_accent_becomes_the_logo_green_once() {
        use crate::theme::{LOGO_GREEN, OLD_DEFAULT_ACCENT};
        let path = temp_path("accent");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let load = |text: &str| {
            std::fs::write(&path, text).unwrap();
            AppConfig::load_from(&path).unwrap().unwrap()
        };
        assert_eq!(load("(version: 1, appearance: (accent: (75, 141, 248)))").appearance.accent, LOGO_GREEN);
        assert_eq!(load("(version: 1, appearance: (accent: (1, 2, 3)))").appearance.accent, Rgb(1, 2, 3));
        // Danach bewusst gewähltes Blau bleibt.
        let mut c = AppConfig::default();
        c.appearance.accent = OLD_DEFAULT_ACCENT;
        c.save_to(&path).unwrap();
        assert_eq!(AppConfig::load_from(&path).unwrap().unwrap().appearance.accent, OLD_DEFAULT_ACCENT);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn appearance_is_saved_and_old_theme_entries_are_ignored() {
        use crate::theme::{Rgb, ThemeKind};
        let path = temp_path("theme");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Konfiguration aus Versionen mit vollständig gespeicherter Palette.
        std::fs::write(&path, "(nav_speed: 75.0, theme: (name: \"Graphit\", bg_app: (23, 25, 28), font_size: 13.0))").unwrap();
        let old = AppConfig::load_from(&path).unwrap().unwrap();
        assert_eq!(old.nav_speed, 75.0);
        assert_eq!(old.appearance, Appearance::default());

        let mut c = AppConfig::default();
        c.appearance = Appearance { theme: ThemeKind::Light, accent: Rgb(120, 132, 145), font_size: 15.0, viewport_background: crate::theme::ViewportBackground::Dark };
        c.save_to(&path).unwrap();
        let saved = AppConfig::load_from(&path).unwrap().unwrap();
        assert_eq!(saved.appearance, c.appearance);
        assert_eq!(saved.theme().kind, ThemeKind::Light);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
