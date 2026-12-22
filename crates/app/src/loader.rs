//! Laden einer Map im Hintergrund-Thread: i3d + shapes, Geometrie-Batch, Instanz-Extraktion, Terrain.
//! Die GPU-Uploads macht danach der UI-Thread (schnell, da alles vorbereitet ist).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use render::glam::Mat4;
use render::{GeometryBatch, TerrainData};
use scene::{MapDocument, NodeKind, OpenOptions};

use crate::render_sync::{build_geometry, MeshTable, RenderSync};

/// Fortschritt für die Statusleiste.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub stage: String,
    /// 0..1
    pub fraction: f32,
}

/// Pro Quelldatei genau ein Eintrag im lokalen Benutzer-Cache.
fn cache_path(path: &Path, suffix: &str) -> Option<PathBuf> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if cfg!(test) { return None; }
    let dir = dirs::cache_dir()?.join("betterGE").join("startup-v1");
    std::fs::create_dir_all(&dir).ok()?;
    let mut hash = DefaultHasher::new();
    path.canonicalize().ok()?.hash(&mut hash);
    Some(dir.join(format!("{:016x}.{suffix}", hash.finish())))
}

/// Nur Kapazitäten merken. Geometrie und Indizes kommen immer aus der aktuellen Datei.
pub struct ArenaHint {
    path: PathBuf,
    stamp: u128,
    pub sizes: [u64; 2],
}

impl ArenaHint {
    fn read(source: &Path) -> Option<Self> {
        let stamp = source.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
        let path = cache_path(source, "arena")?;
        let mut sizes = [0; 2];
        use std::io::Read;
        let mut bytes = [0; 32];
        if let Ok(mut file) = std::fs::File::open(&path) {
            if file.read_exact(&mut bytes).is_ok() && bytes[..16] == stamp.to_le_bytes() {
                sizes = [u64::from_le_bytes(bytes[16..24].try_into().unwrap()), u64::from_le_bytes(bytes[24..32].try_into().unwrap())];
                if sizes.iter().any(|&v| v > 1 << 30 || v % 4 != 0) { sizes = [0; 2]; }
            }
        }
        Some(Self { path, stamp, sizes })
    }

    pub fn remember(self, sizes: [u64; 2]) {
        if sizes == self.sizes { return; }
        crate::workers().spawn(move || {
            let mut bytes = self.stamp.to_le_bytes().to_vec();
            for size in sizes { bytes.extend_from_slice(&size.to_le_bytes()); }
            let _ = std::fs::write(self.path, bytes);
        });
    }
}

/// Ergebnis eines Ladevorgangs.
pub struct LoadedMap {
    pub map: MapDocument,
    pub geometry: GeometryBatch,
    pub table: MeshTable,
    pub sync: RenderSync,
    pub terrain: Option<TerrainData>,
    pub timings: LoadReport,
    pub arena: Option<ArenaHint>,
    pub initial_decals: Vec<render::TerrainDecal>,
}

#[derive(Clone, Debug, Default)]
pub struct LoadReport {
    pub open_ms: f64,
    pub geometry_ms: f64,
    pub extract_ms: f64,
    pub terrain_ms: f64,
    pub total_ms: f64,
    pub terrain_note: Option<String>,
}

pub struct LoadJob {
    pub path: PathBuf,
    pub progress: Arc<Mutex<Progress>>,
    rx: Receiver<Result<Box<LoadedMap>, String>>,
}

impl LoadJob {
    /// Startet den Ladevorgang; `notify` wird nach Fortschrittsänderungen/Ende aufgerufen (Repaint).
    pub fn spawn(path: PathBuf, paths: scene::PathConfig, notify: impl Fn() + Send + 'static) -> LoadJob {
        let progress = Arc::new(Mutex::new(Progress { stage: "Lese i3d und shapes…".into(), fraction: 0.05 }));
        let (tx, rx) = mpsc::channel();
        let p = progress.clone();
        let path2 = path.clone();
        std::thread::Builder::new()
            .name("map-loader".into())
            .spawn(move || {
                let set = |stage: &str, f: f32| {
                    if let Ok(mut g) = p.lock() {
                        *g = Progress { stage: stage.into(), fraction: f };
                    }
                    notify();
                };
                let r = load(&path2, paths, &set).map(Box::new);
                let _ = tx.send(r);
                notify();
            })
            .expect("Lade-Thread");
        LoadJob { path, progress, rx }
    }

    /// `Some`, sobald fertig.
    pub fn poll(&self) -> Option<Result<Box<LoadedMap>, String>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Lade-Thread abgebrochen".into())),
        }
    }

    pub fn progress(&self) -> Progress {
        self.progress.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

/// Lädt synchron (auch für Tests/Benchmarks).
pub fn load(path: &Path, paths: scene::PathConfig, progress: &dyn Fn(&str, f32)) -> Result<LoadedMap, String> {
    let t0 = Instant::now();
    let mut rep = LoadReport::default();
    let map = MapDocument::open_with(path, OpenOptions { paths, ..OpenOptions::default() }).map_err(|e| e.to_string())?;
    rep.open_ms = t0.elapsed().as_secs_f64() * 1e3;
    let source = terrain_source(&map);
    let (geometry, table, mut sync, terrain) = std::thread::scope(|scope| {
        let job = scope.spawn(move || {
            let t = Instant::now();
            let result = source.and_then(|source| source.map(read_terrain).transpose());
            (result, t.elapsed().as_secs_f64() * 1e3)
        });
        progress("Bereite Meshes vor…", 0.45);
        let t = Instant::now();
        let (geometry, table) = build_geometry(&map);
        rep.geometry_ms = t.elapsed().as_secs_f64() * 1e3;
        progress("Extrahiere Instanzen…", 0.65);
        let t = Instant::now();
        let sync = RenderSync::extract(&map, &table);
        rep.extract_ms = t.elapsed().as_secs_f64() * 1e3;
        let (result, ms) = job.join().expect("Terrain-Loader");
        rep.terrain_ms = ms;
        let terrain = result.unwrap_or_else(|e| { rep.terrain_note = Some(e); None });
        (geometry, table, sync, terrain)
    });
    progress("Projiziere Terrain-Decals…", 0.85);
    let initial_decals = crate::terrain_decals::build(&map, &mut sync, None, terrain.as_ref());
    rep.total_ms = t0.elapsed().as_secs_f64() * 1e3;
    progress("Lade auf die GPU…", 0.95);
    Ok(LoadedMap { map, geometry, table, sync, terrain, initial_decals, arena: ArenaHint::read(path), timings: rep })
}

/// Gerüst einer leeren Map im GE-Format (Dateikopf und Abschnittsfolge wie GE 10).
const EMPTY_I3D: &str = "<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>\n\n\
<i3D name=\"untitled\" version=\"1.6\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:noNamespaceSchemaLocation=\"http://i3d.giants.ch/schema/i3d-1.6.xsd\">\n\
  <Asset>\n    <Export program=\"GIANTS Editor 64bit\" version=\"10.0.14\"/>\n  </Asset>\n\n\
  <Files>\n  </Files>\n\n\n\
  <Materials>\n  </Materials>\n\n\n\
  <Shapes>\n  </Shapes>\n\n\n\
  <Scene>\n  </Scene>\n\n\
</i3D>\n";

/// Neue, leere und noch ungespeicherte Map („Datei → Neu“). Der Pfad wird beim ersten Speichern erfragt.
pub fn new_map(paths: scene::PathConfig) -> LoadedMap {
    let doc = i3dxml::Document::parse(EMPTY_I3D).expect("eingebautes i3d-Gerüst ist gültig");
    let map = MapDocument::from_document(doc, None, paths);
    let (geometry, table) = build_geometry(&map);
    let sync = RenderSync::extract(&map, &table);
    LoadedMap { map, geometry, table, sync, terrain: None, arena: None, initial_decals: Vec::new(), timings: LoadReport::default() }
}

/// Heightmap des ersten TerrainTransformGroup (heightMapId → File → 16-bit-PNG). Basegame wird nur gelesen.
pub fn load_terrain(map: &MapDocument) -> Result<Option<TerrainData>, String> {
    let Some(source) = terrain_source(map)? else { return Ok(None) };
    // Undo kann eine noch ungespeicherte Höhenkarte wiederherstellen.
    if let Some(heights) = map.shared_heightmap() {
        let grid = heights.read().unwrap();
        let mut data = TerrainData::new(grid.width as u32, grid.height as u32, grid.data.clone(), source.scale, source.units, source.model);
        drop(grid);
        data.heights = heights;
        return Ok(Some(data));
    }
    read_terrain(source).map(Some)
}

struct TerrainSource {
    path: PathBuf,
    scale: f32,
    units: f32,
    model: Mat4,
}

fn terrain_source(map: &MapDocument) -> Result<Option<TerrainSource>, String> {
    let Some(node) = map.nodes().iter().copied().find(|&n| map.kind(n) == NodeKind::TerrainTransformGroup) else {
        return Ok(None);
    };
    let file_id: u32 = map
        .attr(node, "heightMapId")
        .and_then(|v| v.trim().parse().ok())
        .ok_or_else(|| "Terrain ohne heightMapId".to_string())?;
    let file = map.file(file_id).ok_or_else(|| format!("heightMapId {file_id}: kein <File>"))?;
    let f = |k: &str, d: f32| map.attr(node, k).and_then(|v| v.trim().parse().ok()).unwrap_or(d);
    let model = map.world_matrix(node).unwrap_or(Mat4::IDENTITY);
    Ok(Some(TerrainSource { path: file.path.clone(), scale: f("heightScale", 255.0), units: f("unitsPerPixel", 1.0), model }))
}

fn read_terrain(source: TerrainSource) -> Result<TerrainData, String> {
    let grid = terrain::png_io::load_heightmap(&source.path).map_err(|e| format!("{}: {e}", source.path.display()))?;
    let cache = cache_path(&source.path, "lod");
    Ok(TerrainData::with_lod_cache(grid.width as u32, grid.height as u32, grid.data, source.scale, source.units, source.model, cache.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use render::glam::Vec3;

    #[test]
    fn new_map_is_empty_unsaved_and_saves_to_a_reloadable_i3d() {
        let mut l = new_map(scene::PathConfig::default());
        assert!(l.map.path().is_none(), "neue Map hat noch keinen Pfad");
        assert!(!l.map.is_modified());
        assert_eq!(l.map.node_count(), 0);
        assert!(l.map.scene_element().is_some(), "Scene-Element vorhanden");
        assert!(l.terrain.is_none() && l.sync.instances.is_empty());

        let dir = std::env::temp_dir().join(format!("be-newmap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("neu.i3d");
        crate::app::save_map(&mut l.map, &target, (Vec3::new(1.0, 2.0, 3.0), Vec3::ZERO)).expect("speichern");
        let back = load(&target, scene::PathConfig::default(), &|_, _| {}).expect("gespeicherte neue Map lädt");
        assert!(back.map.persp_camera().is_some(), "Editor-Kamera wird wie bei GE mitgespeichert");
        let text = std::fs::read_to_string(&target).unwrap();
        assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>"));
        std::fs::remove_dir_all(&dir).ok();
    }

    fn map_us() -> Option<PathBuf> {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        p.exists().then_some(p)
    }

    /// Lädt mapUS komplett (wie die App) und prüft die Terrain-Lage gegen Objekte der Map:
    /// Für ReferenceNodes (Bäume/Placeables) und Shapes direkt unter Gruppen wird die Abweichung
    /// Objekt-y − Terrainhöhe(x, z) unter mehreren Lage-Hypothesen gemessen.
    #[test]
    fn map_us_full_load_and_terrain_alignment() {
        let Some(path) = map_us() else { return };
        let l = load(&path, scene::PathConfig::default(), &|_, _| {}).expect("mapUS lädt");
        let r = &l.timings;
        eprintln!(
            "mapUS: {:.0} ms gesamt (open {:.0}, meshes {:.0}, extract {:.0}, terrain {:.0}); {} meshes, {:.2} Mio. Dreiecke, {} Instanzen; subsets abs {} rel {}",
            r.total_ms, r.open_ms, r.geometry_ms, r.extract_ms, r.terrain_ms,
            l.geometry.meshes.len(), l.geometry.triangle_count() as f64 / 1e6, l.sync.instances.len(),
            l.table.subsets_absolute, l.table.subsets_relative
        );
        assert!(l.sync.instances.len() > 50_000);
        let Some(t) = &l.terrain else {
            eprintln!("Terrain nicht geladen: {:?}", r.terrain_note);
            return;
        };
        assert_eq!((t.width, t.height), (2049, 2049));
        let map = &l.map;
        let pts: Vec<Vec3> = map
            .nodes()
            .iter()
            .filter(|&&n| map.kind(n) == scene::NodeKind::ReferenceNode)
            .filter_map(|&n| map.world_matrix(n))
            .map(|m| m.w_axis.truncate())
            .collect();
        assert!(pts.len() > 1000);
        type Variant = (&'static str, fn(Vec3) -> (f32, f32));
        let variants: [Variant; 5] = [
            ("zentriert", |p| (p.x, p.z)),
            ("z gespiegelt", |p| (p.x, -p.z)),
            ("x gespiegelt", |p| (-p.x, p.z)),
            ("x/z vertauscht", |p| (p.z, p.x)),
            ("Ecke im Ursprung", |p| (p.x - 1024.0, p.z - 1024.0)),
        ];
        let mut best = (f32::MAX, "");
        for (name, f) in variants {
            let mut d: Vec<f32> = pts
                .iter()
                .filter_map(|&p| {
                    let (x, z) = f(p);
                    t.height_at_local(x, z).map(|h| (p.y - h).abs())
                })
                .collect();
            d.sort_by(|a, b| a.total_cmp(b));
            let med = d[d.len() / 2];
            let within = d.iter().filter(|&&v| v < 0.5).count() as f32 / d.len() as f32;
            eprintln!("{name:18}: Median |y - h| = {med:7.3} m, < 0.5 m: {:5.1} % (n = {})", within * 100.0, d.len());
            if med < best.0 {
                best = (med, name);
            }
        }
        assert_eq!(best.1, "zentriert", "Hypothese: zentriert, x → Spalte, z → Zeile");
        assert!(best.0 < 0.5);
    }
}

