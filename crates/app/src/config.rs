//! Persistente Einstellungen: `<config_dir>/bettereditor/config.ron`
//! (Windows: `%APPDATA%\bettereditor\config.ron`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::camera::{EditorCamera, NavScheme};
use crate::theme::{Appearance, Rgb, Theme};
use crate::workspace::{Preset, WorkspaceLayout};

pub const CONFIG_VERSION: u32 = 1;
pub const TEXTURE_SIZES: [u32; 5] = [512, 1024, 2048, 4096, 8192];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub version: u32,
    pub nav_scheme: NavScheme,
    pub nav_speed: f32,
    pub blender_transforms: bool,
    pub blender_z_up_keys: bool,
    pub transform_guides: bool,
    #[serde(skip_serializing_if = "crate::keybinds::Keybinds::is_default")]
    pub keybinds: crate::keybinds::Keybinds,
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
    /// Overlay mit Instanzen/Dreiecken im Viewport.
    pub show_polycount: bool,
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
    /// Transform-Gizmo: Modus, Ausrichtung, Raster.
    pub gizmo: crate::gizmo::GizmoSettings,
    /// Werkzeugleiste unter der Menüleiste (Inhalt/Reihenfolge frei wählbar).
    pub toolbar: crate::toolbar::ToolbarConfig,
    /// Installationsordner des Basisspiels (`$data` = `<game_dir>/data`, Shader unter `data/shaders`).
    pub game_dir: PathBuf,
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
            GpuBackend::Auto => if cfg!(windows) { "Automatisch (DX12)" } else { "Automatisch" },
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

    /// `$data`-Auflösung und Schreibschutz aus dem Basegame-Pfad.
    pub fn paths(&self) -> scene::PathConfig {
        scene::PathConfig::with_game_dir(&self.game_dir)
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
            nav_scheme: NavScheme::Giants,
            blender_transforms: true,
            blender_z_up_keys: false,
            transform_guides: true,
            nav_speed: 30.0,
            keybinds: Default::default(),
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
            gizmo: crate::gizmo::GizmoSettings::default(),
            toolbar: Default::default(),
            game_dir: PathBuf::from(scene::paths::DEFAULT_GAME_DIR),
        }
    }
}

/// Pfad der Konfigurationsdatei. `BETTEREDITOR_CONFIG` überschreibt ihn (Tests/Benchmarks, ohne die
/// Nutzerkonfiguration anzufassen).
pub fn config_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("BETTEREDITOR_CONFIG").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    dirs::config_dir().map(|d| d.join("bettereditor").join("config.ron"))
}

impl AppConfig {
    /// Lädt die Konfiguration; bei Fehlern Standardwerte (mit Warnung, defekte Datei wird gesichert).
    pub fn load() -> Self {
        let Some(path) = config_path() else {
            tracing::warn!("Kein Konfigurationsverzeichnis gefunden – Standardeinstellungen");
            return Self::default();
        };
        match Self::load_from(&path) {
            Ok(Some(c)) => {
                tracing::info!(success = true, "Einstellungen geladen: {}", path.display());
                c
            }
            Ok(None) => Self::default(),
            Err(e) => {
                let backup = path.with_extension("ron.broken");
                let _ = std::fs::rename(&path, &backup);
                tracing::warn!("Einstellungen unlesbar ({e}); gesichert als {} – Standardwerte", backup.display());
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
        if let Some(l) = &mut c.current_layout {
            l.sanitize();
        }
        for l in c.saved_workspaces.values_mut() {
            l.sanitize();
        }
        Ok(Some(c))
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_path().ok_or_else(|| "Kein Konfigurationsverzeichnis gefunden".to_string())?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default()).map_err(|e| e.to_string())?;
        // Atomar: erst temporär schreiben, dann umbenennen.
        let tmp = path.with_extension("ron.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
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
        c.appearance = Appearance { theme: ThemeKind::Light, accent: Rgb(120, 132, 145), font_size: 15.0 };
        c.save_to(&path).unwrap();
        let saved = AppConfig::load_from(&path).unwrap().unwrap();
        assert_eq!(saved.appearance, c.appearance);
        assert_eq!(saved.theme().kind, ThemeKind::Light);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
