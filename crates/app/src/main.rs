//! Better GE – Editor für GIANTS-I3Ds (FS25): Maps, Fahrzeuge, Gebäude und mehr.
//!
//! Aufruf: `betterGE [--backend dx12|vulkan|auto] [--no-vsync] [--camera x,y,z,yaw,pitch] [--bench s] [map.i3d]`
//! (`--camera`: Startkamera nach dem Laden statt `persp`, Winkel in Grad – für Benchmarks/Screenshots;
//! `--bench s`: nach dem Laden (inkl. Texturen) `s` Sekunden kontinuierlich rendern, FPS loggen, beenden;
//! `--screenshot datei.png`: mit `--bench`, Bild des Fensters am Ende speichern;
//! `--reloads n`: davor die Map n-mal neu laden und den Speicherverbrauch melden;
//! `--select name`: Node nach dem Laden auswählen;
//! `--ui-script datei`: Eingaben abspielen und Bilder speichern, siehe `ui_script`;
//! `--headless`: CLI oder eigenständiger MCP-Server, GPU nur für Bildausgabe, siehe docs/headless.md;
//! `--mcp`: MCP über stdin/stdout für KI-Programme, reicht Aufrufe an den laufenden Editor weiter, siehe `mcp`;
//! `--mcp-dir ordner`: anderer Ordner für die Zugangsdaten (Tests); der Editor startet den Server dann unabhängig von den
//! Einstellungen;
//! `--background`: nur mit `--ui-script` oder `--bench`. Prüfläufe, ohne dem Nutzer Fokus, Bildschirm, Taskleiste,
//! Zwischenablage oder Einstellungen anzurühren, siehe `background`. Aus der Shell direkt starten, nicht über
//! `Start-Process`: das öffnet für den Debug-Build ein Konsolenfenster)
//!
//! Repaint-Strategie: **reaktiv** (egui zeichnet nur bei Eingaben/Ereignissen). Während einer
//! Kamerabewegung (Taste gehalten, Maus gezogen, Mausrad) fordert der Viewport pro Frame einen
//! Repaint an → flüssige Bildrate genau dann, wenn sich etwas bewegt; im Leerlauf ~0 % GPU.
//! Für Benchmarks gibt es "Ansicht → Kontinuierlich rendern".

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
extern crate i18n;

/// Gemeinsam begrenzte CPU-Arbeit. Wartende Empfänger und blockierende
/// Ergebnis-Channels bleiben außerhalb des Pools.
fn workers() -> &'static rayon::ThreadPool {
    static POOL: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let n = std::thread::available_parallelism().map_or(4, |n| n.get());
        rayon::ThreadPoolBuilder::new().num_threads(n.saturating_sub(2).clamp(1, 16))
            .thread_name(|i| format!("asset-{i}")).build().expect("Asset-Worker")
    })
}

mod actions;
mod asset_preview;
mod background;
mod headless;
mod app;
mod app_icon;
mod bench;
mod blender_link;
mod camera;
mod active_camera;
mod config;
mod crash;
mod file_log;
mod field_overlay;
mod road_models;
mod road_overlay;
mod height_preview;
mod icons;
mod vehicle;
mod placeable_overlay;
mod marker_icons;
mod spline_overlay;
mod environment;
mod file_dialog;
mod foliage;
mod foliage_icons;
mod gizmo;
mod gpu_guard;
mod keybinds;
mod loader;
mod logging;
mod material_preview;
mod mcp;
mod new_mod;
mod memstat;
mod mask_dialog;
mod model_dialog;
mod mesh_data;
mod panels;
mod physics_view;
mod heap_preview;
mod height_manipulator;
mod navmesh_view;
mod surface_overlay;
mod picking;
mod placement;
mod plane_overlay;
mod presets;
mod references;
mod render_sync;
mod vertex_check;
mod scene_model;
mod script_windows;
mod scripts;
mod skinning;
mod settings;
mod procedural;
mod terrain_brush;
mod terrain_decals;
mod terrain_tex;
mod texture_stream;
mod textures;
mod test_runner;
mod theme;
mod toolbar;
mod toolbar_icons;
mod viewport_render;
mod view_options;
mod ui_script;
mod view_overlay;
mod stats_overlay;
mod window_drag;
mod dialog;
mod dock_sizes;
mod workspace;

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui_wgpu::{self, wgpu};

const APP_NAME: &str = "Better GE";

use scene::version;

/// Kommandozeile.
#[derive(Debug, Default, PartialEq)]
pub struct CliArgs {
    pub map: Option<PathBuf>,
    pub backend: Option<config::GpuBackend>,
    pub no_vsync: bool,
    /// x, y, z, yaw°, pitch°
    pub camera: Option<[f32; 5]>,
    /// Benchmark-Dauer in Sekunden.
    pub bench: Option<f32>,
    /// Mit `--bench`: so viele Objekte auswählen und in jedem Frame verschieben.
    pub bench_move: usize,
    /// Mit `--bench`: so viele Objekte reihum duplizieren, löschen, ausblenden und umhängen.
    pub bench_edit: usize,
    /// Mit `--bench`: Map nach dem Laden so oft neu laden und jeweils den Speicherverbrauch melden.
    pub reloads: u32,
    /// Mit `--bench`: Bild des Fensters am Ende als PNG speichern.
    pub screenshot: Option<PathBuf>,
    /// Node (Name) nach dem Laden auswählen (Screenshots/Tests).
    pub select: Option<String>,
    /// Eingaben nach dem Laden abspielen (Prüfung der Oberfläche).
    pub ui_script: Option<PathBuf>,
    /// Ohne Fokus und Fenster auf dem Bildschirm laufen (siehe [`background`]).
    pub background: bool,
    /// Als MCP-Server für ein KI-Programm laufen, ohne Fenster.
    pub mcp: bool,
    pub mcp_dir: Option<PathBuf>,
}

pub fn parse_args(args: impl IntoIterator<Item = String>) -> CliArgs {
    let mut out = CliArgs::default();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--backend" => out.backend = it.next().and_then(|b| config::GpuBackend::parse(&b)),
            "--background" => out.background = true,
            "--mcp" => out.mcp = true,
            "--mcp-dir" => out.mcp_dir = it.next().map(PathBuf::from),
            "--no-vsync" => out.no_vsync = true,
            "--camera" => {
                let v: Vec<f32> = it.next().unwrap_or_default().split(',').filter_map(|p| p.trim().parse().ok()).collect();
                out.camera = (v.len() == 5).then(|| [v[0], v[1], v[2], v[3], v[4]]);
            }
            "--select" => out.select = it.next(),
            "--ui-script" => out.ui_script = it.next().map(PathBuf::from),
            "--bench" => out.bench = it.next().and_then(|s| s.trim().parse().ok()).filter(|&s: &f32| s > 0.0),
            "--bench-move" => out.bench_move = it.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0),
            "--bench-edit" => out.bench_edit = it.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0),
            "--screenshot" => out.screenshot = it.next().map(PathBuf::from),
            "--reloads" => out.reloads = it.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0),
            _ if a.starts_with("--") => tracing::warn!("{}", t!("Unknown option {a}")),
            _ => out.map = Some(PathBuf::from(a)),
        }
    }
    out
}

// Exit only after eframe has shut down and the temporary background profile is gone.
static BENCH_LOAD_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn main() -> eframe::Result {
    let started = std::time::Instant::now();
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--headless") {
        if let Err(e) = headless::run(args) {
            eprintln!("{}", serde_json::json!({"error":e.to_string()}));
            std::process::exit(2);
        }
        return Ok(());
    }
    let cli = parse_args(std::env::args().skip(1));
    if cli.mcp {
        mcp::stdio::run(cli.mcp_dir.unwrap_or_else(mcp::default_dir));
        return Ok(());
    }
    if cli.background {
        if let Err(e) = background_start() {
            eprintln!("--background: {e}");
            std::process::exit(2);
        }
    }
    let result = run(started);
    background::cleanup();
    if BENCH_LOAD_FAILED.load(std::sync::atomic::Ordering::Relaxed) {
        std::process::exit(3);
    }
    result
}

/// Der Lauf muss sich selbst beenden, sonst bliebe ein unsichtbarer Prozess zurück.
fn background_start() -> Result<(), String> {
    let cli = parse_args(std::env::args().skip(1));
    if let Some(p) = &cli.ui_script {
        ui_script::UiScript::load(p)?;
    } else if cli.bench.is_none() {
        return Err(t!("only together with --ui-script or --bench").into());
    }
    background::init()
}

fn run(started: std::time::Instant) -> eframe::Result {
    // vor der ersten Meldung; die gespeicherte Sprache folgt mit den Einstellungen
    i18n::set_language(i18n::Language::system());
    let logs = logging::LogBuffer::default();
    logging::init(logs.clone());
    crash::install(logs.clone());
    if let Some(p) = file_log::current() {
        tracing::info!("{}", t!("Log file: {}", p.display()));
    }
    if let Some(last) = crash::take_last(&crash::dir()) {
        tracing::warn!("{}", t!("Better GE crashed last time – report: {}", last.display()));
    }
    if let Some(dir) = dirs::cache_dir() {
        render::shader_disk::enable(dir.join("bettereditor/shader_cache"), env!("SHADER_CACHE_ID"));
    }
    let cli = parse_args(std::env::args().skip(1));
    config::prepare_user_dir();
    let cfg = config::AppConfig::load();
    i18n::set_language(cfg.language);
    // Während eframe den Adapter sucht, kann der Loader schon parsen.
    let wake = Arc::new(std::sync::OnceLock::<egui::Context>::new());
    let load_job = cli.map.clone().map(|path| {
        let signal = wake.clone();
        loader::LoadJob::spawn(path, cfg.paths(), move || {
            if let Some(ctx) = signal.get() { ctx.request_repaint(); }
        })
    });
    let backend = cli.backend.unwrap_or(cfg.gpu_backend);
    let vsync = cfg.vsync && !cli.no_vsync;

    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = backend.backends();
    let base_desc = setup.device_descriptor.clone();
    setup.device_descriptor = Arc::new(move |adapter: &wgpu::Adapter| {
        let mut d = base_desc(adapter);
        // optional: Drahtgitter-Darstellung
        d.required_features |= adapter.features() & wgpu::Features::POLYGON_MODE_LINE;
        // optional: BC-Texturen und Textur-Binding-Arrays für Materialien
        render::request_texture_features(adapter.features(), &adapter.limits(), &mut d);
        d
    });
    let wgpu_options = egui_wgpu::WgpuConfiguration {
        wgpu_setup: egui_wgpu::WgpuSetup::CreateNew(setup),
        surface: egui_wgpu::SurfaceConfig {
            present_mode: if vsync { wgpu::PresentMode::AutoVsync } else { wgpu::PresentMode::AutoNoVsync },
            ..egui_wgpu::SurfaceConfig::HIGH_THROUGHPUT
        },
        ..Default::default()
    };

    let options = eframe::NativeOptions {
        viewport: background::window(
            eframe::egui::ViewportBuilder::default()
                .with_title(APP_NAME)
                .with_app_id("bettereditor")
                .with_icon(app_icon::viewport_icon())
                .with_inner_size([1600.0, 950.0])
                .with_min_inner_size([800.0, 500.0]),
        ),
        renderer: eframe::Renderer::Wgpu,
        // Kein MSAA/Tiefenpuffer für egui – der Viewport rendert offscreen mit eigenem MSAA + Reverse-Z.
        multisampling: 0,
        depth_buffer: 0,
        wgpu_options,
        ..Default::default()
    };

    eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |cc| {
            let _ = wake.set(cc.egui_ctx.clone());
            background::guard(&cc.egui_ctx);
            app_icon::set_class_icon(cc);
            Ok(Box::new(app::BetterGeApp::new(cc, logs, cfg, cli, load_job, started)))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parsing() {
        let a = parse_args(["--backend".into(), "vulkan".into(), "D:/m/map.i3d".into(), "--no-vsync".into()]);
        assert_eq!(a.backend, Some(config::GpuBackend::Vulkan));
        assert_eq!(a.map, Some(PathBuf::from("D:/m/map.i3d")));
        assert!(a.no_vsync);
        let c = parse_args(["--camera".into(), "1,2,3,90,-45".into()]);
        assert_eq!(c.camera, Some([1.0, 2.0, 3.0, 90.0, -45.0]));
        assert_eq!(parse_args(["--bench".into(), "5".into()]).bench, Some(5.0));
        assert_eq!(parse_args(["--reloads".into(), "3".into()]).reloads, 3);
        assert!(parse_args(["--background".into(), "--bench".into(), "1".into()]).background);
        assert!(parse_args(["--mcp".into()]).mcp);
        assert_eq!(parse_args(Vec::<String>::new()), CliArgs::default());
    }
}
