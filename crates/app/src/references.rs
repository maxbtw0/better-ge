//! ReferenceNodes: externe i3d-Dateien (Bäume, Placeables, Props …) laden und im Viewport darstellen.
//!
//! - **Laden** ([`RefLibrary`]): jede referenzierte Datei genau einmal (Schlüssel = normalisierter Pfad), im
//!   Hintergrund auf einem Worker-Pool, rekursiv (verschachtelte ReferenceNodes werden beim Laden entdeckt
//!   und eingereiht). Die Map ist sofort ohne Referenzen sichtbar; fertige Dateien „strömen nach“
//!   ([`RefLibrary::pump`]). Fehlende/defekte Dateien → eine Warnung pro Datei. Referenzdateien werden nie
//!   geschrieben (sie liegen nicht im Dokument).
//! - **Vorlagen** ([`RefFileData`]): pro Datei die Render-Instanzen wie bei der Hauptmap ([`RenderSync::extract`]:
//!   sichtbar, ohne nonRenderable, eigene clipDistance, LOD) relativ zur Datei-Wurzel, ihre Geometrie (ein
//!   Batch → Arena; gleiche (Datei, shapeId) teilen sich ein Mesh), Materialien und Picking-Geometrie.
//! - **Flattening** ([`RefLibrary::flat`]): Vorlagen einer Datei inkl. verschachtelter Referenzen mit globalen
//!   Mesh-/Material-Ids; Zyklen werden abgefangen (Warnung einmal pro Kante).
//! - Die Komposition mit der Weltmatrix des ReferenceNode passiert in [`RenderSync::extract_with`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use render::glam::{Mat4, Vec4};
use render::{GeometryBatch, LodRange, MeshId};
use scene::{MapDocument, Material, NodeId, NodeKind, OpenOptions, PathConfig};

use crate::presets::Finish;
use crate::render_sync::{build_geometry, RenderSync};

/// Normalisierter Schlüssel einer Datei: lexikalisch aufgelöste `.`/`..`, `/` als Trenner, unter Windows
/// klein geschrieben (Dateisystem ist case-insensitiv).
pub fn ref_key(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut prefix = String::new();
    for c in path.components() {
        match c {
            Component::Prefix(p) => prefix = p.as_os_str().to_string_lossy().replace('\\', "/"),
            Component::RootDir => prefix.push('/'),
            Component::CurDir => {}
            Component::ParentDir => {
                if parts.pop().is_none() {
                    parts.push("..".into());
                }
            }
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
        }
    }
    let s = format!("{prefix}{}", parts.join("/"));
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

/// Eine Render-Instanz einer Referenzdatei relativ zu deren Wurzel (Mesh-/Material-Ids lokal zur Datei).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Template {
    pub source: crate::vertex_check::Source,
    /// `mesh` = Index im Batch der Datei, `material` = Position in den Materialien der Datei + 1 (0 = Standard),
    /// `model` = Weltmatrix innerhalb der Datei, `lod.center` in Dateikoordinaten.
    pub inst: render::SceneInstance,
    /// Lokale Bounding-Sphere des Meshes.
    pub sphere: Vec4,
    pub shape_id: u32,
    /// terrainDecal-Eigenschaften (Projektion aufs Terrain der Map).
    pub decal: Option<crate::render_sync::DecalInfo>,
    /// Merged-Mesh-Teil: Indexbereich in [`PickMesh::indices`].
    pub tris: Option<(u32, u32)>,
}

/// Dreiecke eines Shapes für das Picking.
#[derive(Clone, Debug)]
pub struct PickMesh {
    pub positions: Vec<[f32; 3]>,
    pub indices: shapes::Indices,
}

/// Darstellungsdaten in Szenenreihenfolge, ohne editierbare Dokument-IDs.
pub struct RefTreeNode {
    pub depth: u32,
    pub kind: NodeKind,
    pub name: String,
    pub bone: bool,
    pub nested: Option<PathBuf>,
    pub visible: bool,
}

/// Kollisionsform einer Referenzdatei (Geometrie: [`LoadedRef::pick`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefCollision {
    pub node: scene::cooking::CollisionNode,
    /// Weltmatrix innerhalb der Datei.
    pub model: Mat4,
}

/// Ergebnis des Ladens einer Referenzdatei (Worker-Thread, ohne GPU).
pub struct RefFileData {
    pub tree: Vec<RefTreeNode>,
    pub geometry: GeometryBatch,
    pub templates: Vec<Template>,
    /// Verschachtelte ReferenceNodes: Matrix relativ zur Datei-Wurzel und aufgelöster Pfad (nur sichtbare).
    pub nested: Vec<(Mat4, PathBuf)>,
    /// (Slot, Material)
    pub materials: Vec<(String, Material)>,
    /// fileId → Pfad (für Texturen der Materialien).
    pub files: HashMap<u32, PathBuf>,
    pub pick: HashMap<u32, Arc<PickMesh>>,
    /// CPU-Geometrie der terrainDecal-Shapes (shapeId →).
    pub decal_meshes: HashMap<u32, Arc<crate::terrain_decals::DecalMesh>>,
    pub collisions: Vec<RefCollision>,
    pub node_count: usize,
    pub triangles: usize,
}

/// Ausschnitt einer Datei für [`RefLibrary::attach`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RefPart {
    /// Indexpfad, `None` = ganze Datei.
    pub node: Option<String>,
    /// Lage in der Datei verwerfen.
    pub origin: bool,
    /// Unterscheidet Bauteile derselben Datei mit eigenem Lack, sonst leer.
    pub look: String,
}

/// Lädt eine Referenzdatei (i3d + shapes) und bereitet sie für den Renderer vor.
pub fn load_ref_file(path: &Path, paths: &PathConfig) -> Result<RefFileData, String> {
    prepare(MapDocument::open_with(path, OpenOptions { paths: paths.clone(), load_shapes: true }).map_err(|e| e.to_string())?)
}

fn load_part(path: &Path, part: Option<&RefPart>, paths: &PathConfig) -> Result<RefFileData, String> {
    let Some(part) = part else { return load_ref_file(path, paths) };
    let mut doc = MapDocument::icon_part(path, part.node.as_deref(), paths).map_err(|e| e.to_string())?;
    if part.origin {
        for node in doc.roots() {
            doc.execute(scene::Command::SetTransform { node, transform: scene::Transform::IDENTITY }).map_err(|e| e.to_string())?;
        }
    }
    prepare(doc)
}

fn prepare(mut doc: MapDocument) -> Result<RefFileData, String> {
    let (geometry, table) = build_geometry(&doc);
    let rs = RenderSync::extract(&doc, &table);
    let templates = (0..rs.instances.len())
        .filter(|&i| rs.instances[i].visible && !rs.selection_only(i))
        .map(|i| Template { source: rs.slot_source[i], inst: rs.instances[i], sphere: rs.slot_sphere[i], shape_id: rs.slot_shape[i], decal: rs.slot_decal[i], tris: rs.slot_tris[i] })
        .collect();
    let mut decal_meshes = HashMap::new();
    crate::terrain_decals::add_decal_meshes(&doc, &mut decal_meshes, rs.slot_decal.iter().zip(&rs.slot_shape).filter(|(d, _)| d.is_some()).map(|(_, &s)| s));
    let nested = doc
        .nodes()
        .iter()
        .filter(|&&n| doc.kind(n) == NodeKind::ReferenceNode && doc.is_visible(n))
        .filter_map(|&n| Some((doc.world_matrix(n)?, doc.reference_file(n)?.path.clone())))
        .collect();
    let collisions = doc.collision_nodes().into_iter().filter_map(|node| Some(RefCollision { node, model: doc.world_matrix(node.node)? })).collect();
    // Texturen, Custom-Maps und Shader-XMLs der Materialien
    let used: HashSet<u32> = doc.materials().iter().flat_map(|m| m.textures.iter().map(|t| t.file_id).chain(m.custom_shader_file)).collect();
    let files = doc.files().iter().filter(|f| used.contains(&f.file_id)).map(|f| (f.file_id, f.path.clone())).collect();
    // Die Referenz wird nach der Extraktion verworfen. Positions- und
    // Indexpuffer übernehmen, 16-Bit-Indizes für das Picking beibehalten.
    let bones = crate::scene_model::skin_bones(&doc);
    let mut pick = HashMap::new();
    if let Some(shapes) = doc.shapes_mut() {
        for entity in std::mem::take(&mut shapes.entities) {
            let shapes::Entity::Mesh(m) = entity else { continue };
            let Some(shape) = table.shapes.get(&m.id) else { continue };
            let indices = match &shape.merged {
                Some(g) => shapes::Indices::U32(g.indices.to_vec()),
                None if m.subset_bases().iter().any(|&b| b > 0) => shapes::Indices::U32(m.absolute_indices().into_owned()),
                None => m.indices,
            };
            pick.insert(m.id, Arc::new(PickMesh { positions: m.positions, indices }));
        }
    }
    let mut tree: Vec<RefTreeNode> = Vec::with_capacity(doc.node_count());
    for &n in doc.nodes() {
        let depth = doc.parent(n).and_then(|p| doc.scene_position(p)).map_or(0, |i| tree[i].depth + 1);
        let name = doc.name(n);
        tree.push(RefTreeNode {
            depth,
            kind: doc.kind(n),
            name: if name.is_empty() { format!("<{}>", doc.tag(n)) } else { name },
            bone: bones.contains(&n),
            nested: doc.reference_file(n).map(|f| f.path.clone()),
            visible: doc.is_visible(n),
        });
    }
    Ok(RefFileData {
        tree,
        triangles: geometry.triangle_count(),
        geometry,
        templates,
        nested,
        materials: crate::presets::slots(&doc),
        files,
        pick,
        decal_meshes,
        collisions,
        node_count: doc.node_count(),
    })
}

/// Instanz einer Referenzdatei mit globalen Ids, relativ zur Wurzel der Datei (inkl. verschachtelter Dateien).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatInstance {
    pub source: crate::vertex_check::Source,
    pub overrides: render::gsl::Overrides,
    pub model: Mat4,
    pub mesh: MeshId,
    /// Index in [`RefLibrary::materials`] (`None` = Standardmaterial).
    pub material: Option<u32>,
    pub color: Vec4,
    pub clip_distance: f32,
    /// LOD-Bereich, Zentrum in Dateikoordinaten.
    pub lod: Option<LodRange>,
    pub double_sided: bool,
    /// Billboard-Näherung (siehe [`render::SceneInstance::billboard`]).
    pub billboard: bool,
    pub casts_shadows: bool,
    pub receive_shadows: bool,
    /// Schatten-Proxy (nur Shadow-Pass), siehe [`render::SceneInstance::shadow_only`].
    pub shadow_only: bool,
    pub sphere: Vec4,
    /// Datei (Index in der Bibliothek) und shapeId – fürs Picking.
    pub file: u32,
    pub shape_id: u32,
    pub decal: Option<crate::render_sync::DecalInfo>,
    /// Merged-Mesh-Teil: Indexbereich in den Pick-Indizes.
    pub tris: Option<(u32, u32)>,
}

impl FlatInstance {
    /// Mit einer Matrix (Eltern-Referenz bzw. ReferenceNode) komponieren.
    pub fn composed(&self, m: &Mat4) -> FlatInstance {
        let mut f = *self;
        f.model = *m * self.model;
        if let Some(l) = &mut f.lod {
            l.center = m.transform_point3(l.center);
        }
        f
    }
}

/// Schatten-Proxys einer Datei (z. B. Baum-`proxyMesh`/`branch`, außerhalb der LOD-Liste) werfen nur, solange
/// LOD0 aktiv ist; dahinter wirft der Impostor (`LOD1`, `castsShadows="true"`) – sonst werfen ferne Bäume doppelt
/// und die teuren alpha-getesteten Proxy-Äste füllen alle Kaskaden [H, eigene Festlegung; GIANTS-Verhalten offen].
/// Bereich = [0, Beginn der Impostor-Stufe) um dasselbe LOD-Zentrum.
pub fn limit_shadow_proxies_to_lod0(inst: &mut [FlatInstance]) {
    let Some(bb) = inst.iter().filter(|f| f.billboard).find_map(|f| f.lod) else { return };
    for f in inst.iter_mut().filter(|f| f.shadow_only && f.lod.is_none()) {
        f.lod = Some(LodRange { center: bb.center, min: 0.0, max: bb.min });
    }
}

/// Ladezustand einer Referenzdatei.
pub enum RefState {
    Pending,
    Loaded(Box<LoadedRef>),
    Missing,
    Failed(String),
}

pub struct LoadedRef {
    pub tree: Vec<RefTreeNode>,
    pub templates: Vec<Template>,
    /// (Matrix, Index der verschachtelten Datei)
    pub nested: Vec<(Mat4, usize)>,
    /// Erste globale Mesh-Id der Datei.
    pub mesh_base: u32,
    /// Erster Index der Datei in [`RefLibrary::materials`].
    pub material_base: u32,
    pub material_count: u32,
    pub pick: HashMap<u32, Arc<PickMesh>>,
    pub decal_meshes: HashMap<u32, Arc<crate::terrain_decals::DecalMesh>>,
    pub collisions: Vec<RefCollision>,
    pub node_count: usize,
    pub triangles: usize,
    pub meshes: usize,
}

pub struct RefFile {
    /// Aufgelöster Pfad.
    pub path: PathBuf,
    /// Nur dieser Ausschnitt.
    part: Option<RefPart>,
    pub state: RefState,
}

/// Material einer Referenzdatei samt Dateitabelle für die Texturauflösung.
pub struct RefMaterial {
    pub material: Material,
    pub files: Arc<HashMap<u32, PathBuf>>,
    /// Name des Material-Slots, ohne Slot des Materials.
    pub slot: String,
    /// Lack der Config-Preview, siehe [`tinted`].
    pub tint: Option<Finish>,
}

impl RefMaterial {
    fn paint(&self, paints: Option<&Paints>) -> Option<Finish> {
        let vehicle = self.material.custom_shader_file.and_then(|f| self.files.get(&f)).is_some_and(|f| crate::presets::is_vehicle_file(&f.to_string_lossy()));
        Finish::of_slot(paints?, &self.slot, vehicle)
    }

    /// Datei eines Materials aus [`tinted`].
    pub fn file(&self, id: u32, data: &dyn Fn(&str) -> PathBuf) -> Option<PathBuf> {
        self.tint.as_ref().and_then(|t| t.file(id)).map(data).or_else(|| self.files.get(&id).cloned())
    }
}

/// Material im Lack der Config-Preview statt im eigenen.
pub fn tinted<'a>(m: &'a Material, tint: Option<&Finish>) -> std::borrow::Cow<'a, Material> {
    tint.map_or(std::borrow::Cow::Borrowed(m), |f| std::borrow::Cow::Owned(f.on(m)))
}

/// Lack je Material-Slot, der spätere Eintrag gewinnt.
pub type Paints = Vec<(String, Finish)>;

/// Bauteil der Config-Preview: Datei der Bibliothek und Lage relativ zu seinem Node.
pub type Attachment = (usize, Mat4);

/// Zusammenfassung für Statusleiste/Log.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RefStats {
    pub files: usize,
    pub loaded: usize,
    pub missing: usize,
    pub failed: usize,
    pub pending: usize,
    pub meshes: usize,
    pub triangles: usize,
    /// Sekunden vom ersten Anfordern bis zur letzten Datei.
    pub load_seconds: Option<f32>,
}

struct Job {
    index: usize,
    path: PathBuf,
    part: Option<RefPart>,
}

struct Done {
    index: usize,
    result: Result<RefFileData, String>,
}

impl Done {
    fn bytes(&self) -> usize {
        self.result.as_ref().map_or(0, |d| {
            d.geometry.vertices.len() * std::mem::size_of::<render::Vertex>()
                + d.geometry.indices.len() * 4
                + d.pick.values().map(|m| m.positions.len() * 12 + match &m.indices { shapes::Indices::U16(v) => v.len() * 2, shapes::Indices::U32(v) => v.len() * 4 }).sum::<usize>()
        })
    }
}

#[derive(Default)]
struct QueueState {
    queued_bytes: usize,
    jobs: VecDeque<Job>,
    closed: bool,
}

type Shared = Arc<(Mutex<QueueState>, Condvar)>;

/// Alle Referenzdateien einer geöffneten Map (UI-Thread-Seite des Loaders).
pub struct RefLibrary {
    paths: PathConfig,
    files: Vec<RefFile>,
    index: HashMap<String, usize>,
    pub materials: Vec<RefMaterial>,
    /// Geflachte Instanzen pro Datei (nach jedem `pump` mit neuen Dateien neu berechnet).
    flat: Vec<Arc<Vec<FlatInstance>>>,
    shared: Option<Shared>,
    /// Der Mutex macht die Bibliothek nur für parallele Leser teilbar.
    rx: Option<Mutex<Receiver<Done>>>,
    tx: Option<SyncSender<Done>>,
    notify: Arc<dyn Fn() + Send + Sync>,
    workers: usize,
    warned_cycles: HashSet<(usize, usize)>,
    attached: HashMap<NodeId, Vec<Attachment>>,
    /// Farbe je Datei der Bauteile.
    tints: HashMap<usize, Paints>,
    /// Instanzen der Bauteile sind neu anzulegen.
    attached_dirty: bool,
    pub tree_revision: u64,
    started: Option<Instant>,
    load_seconds: Option<f32>,
    /// Sekunden für das Flattening (Statistik).
    pub flatten_ms: f64,
}

impl RefLibrary {
    /// Bibliothek mit `workers` Lade-Threads (0 = nur synchron über [`Self::load_blocking`], für Tests).
    pub fn new(paths: PathConfig, workers: usize, notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (tx, rx) = sync_channel(workers.max(1) * 2);
        RefLibrary {
            paths,
            files: Vec::new(),
            index: HashMap::new(),
            materials: Vec::new(),
            flat: Vec::new(),
            shared: None,
            rx: Some(Mutex::new(rx)),
            tx: Some(tx),
            notify,
            workers,
            warned_cycles: HashSet::new(),
            attached: HashMap::new(),
            tints: HashMap::new(),
            attached_dirty: false,
            tree_revision: 0,
            started: None,
            load_seconds: None,
            flatten_ms: 0.0,
        }
    }

    fn ensure_workers(&mut self) -> Option<Shared> {
        if self.workers == 0 {
            return None;
        }
        if self.shared.is_none() {
            let shared: Shared = Arc::new((Mutex::new(QueueState::default()), Condvar::new()));
            for i in 0..self.workers {
                let (sh, tx, notify, paths) = (shared.clone(), self.tx.clone()?, self.notify.clone(), self.paths.clone());
                let _ = std::thread::Builder::new().name(format!("ref-loader-{i}")).spawn(move || worker(sh, tx, notify, paths));
            }
            self.shared = Some(shared);
        }
        self.shared.clone()
    }

    pub fn files(&self) -> &[RefFile] {
        &self.files
    }

    /// Index einer (aufgelösten) Datei.
    pub fn file_index(&self, path: &Path) -> Option<usize> {
        self.index.get(&ref_key(path)).copied()
    }

    /// Datei eines ReferenceNode der Map.
    pub fn node_file(&self, map: &MapDocument, node: NodeId) -> Option<usize> {
        self.file_index(&map.reference_file(node)?.path)
    }

    /// Fordert eine Datei an (bekannte werden nicht neu geladen). Gibt ihren Index zurück.
    pub fn request(&mut self, path: &Path) -> usize {
        self.request_part(path, None)
    }

    /// Wie [`Self::request`], auf Wunsch nur ein Ausschnitt der Datei (eigener Eintrag).
    pub fn request_part(&mut self, path: &Path, part: Option<RefPart>) -> usize {
        let mut key = ref_key(path);
        if let Some(p) = &part {
            key.push_str(&format!("?{}?{}?{}", p.node.as_deref().unwrap_or("*"), p.origin, p.look));
        }
        if let Some(&i) = self.index.get(&key) {
            return i;
        }
        let i = self.files.len();
        self.files.push(RefFile { path: path.to_path_buf(), part: part.clone(), state: RefState::Pending });
        self.flat.push(Arc::new(Vec::new()));
        self.index.insert(key, i);
        if self.started.is_none() || self.load_seconds.is_some() {
            self.started = Some(Instant::now());
            self.load_seconds = None;
        }
        if let Some(sh) = self.ensure_workers() {
            let (lock, cv) = &*sh;
            lock.lock().unwrap_or_else(|e| e.into_inner()).jobs.push_back(Job { index: i, path: path.to_path_buf(), part });
            cv.notify_all();
        }
        i
    }

    /// Zeigt genau diese Bauteile an Nodes der Map (Config-Preview), die i3d bleibt unverändert. `tints`: Lack je
    /// Datei. Rückgabe: Materialien (Index in [`Self::materials`]) mit geändertem Lack.
    pub fn attach(&mut self, attached: HashMap<NodeId, Vec<Attachment>>, tints: HashMap<usize, Paints>) -> Vec<usize> {
        if self.attached != attached {
            self.attached = attached;
            self.attached_dirty = true;
        }
        self.tints = tints;
        let mut changed = Vec::new();
        for (i, f) in self.files.iter().enumerate() {
            let RefState::Loaded(l) = &f.state else { continue };
            for m in l.material_base as usize..(l.material_base + l.material_count) as usize {
                let rm = &mut self.materials[m];
                let tint = rm.paint(self.tints.get(&i));
                if rm.tint != tint {
                    rm.tint = tint;
                    changed.push(m);
                }
            }
        }
        changed
    }

    pub fn attached(&self, node: NodeId) -> Option<&[Attachment]> {
        self.attached.get(&node).map(Vec::as_slice)
    }

    /// `true`, wenn die Render-Instanzen wegen neuer, entfernter oder fertig geladener Bauteile veraltet sind.
    pub fn take_attached_dirty(&mut self) -> bool {
        std::mem::take(&mut self.attached_dirty)
    }

    /// Bauteile: (noch in Arbeit, nicht ladbar).
    pub fn attached_state(&self) -> (usize, usize) {
        let files: HashSet<usize> = self.attached.values().flatten().map(|a| a.0).collect();
        files.into_iter().fold((0, 0), |(pending, failed), i| match self.files[i].state {
            RefState::Pending => (pending + 1, failed),
            RefState::Loaded(_) => (pending, failed),
            _ => (pending, failed + 1),
        })
    }

    /// Pro Datei zählt die nächste Instanz, bei gleicher Distanz bleibt die
    /// Reihenfolge unabhängig von der HashMap stabil.
    pub fn request_near_camera(&mut self, map: &MapDocument, camera: &crate::camera::EditorCamera) {
        let mut nearest = HashMap::new();
        let forward = camera.forward();
        for node in map.nodes_of_kind(NodeKind::ReferenceNode) {
            let Some(file) = map.reference_file(node) else { continue };
            let distance = map.world_matrix(node).map_or(f32::INFINITY, |world| {
                let delta = world.w_axis.truncate() - camera.position;
                let penalty = if delta.dot(forward) < 0.0 { 4.0 } else { 1.0 };
                delta.length_squared() * penalty
            });
            let entry = nearest.entry(file.file_id).or_insert((distance, &file.path));
            entry.0 = entry.0.min(distance);
        }
        let mut paths: Vec<_> = nearest.into_values().collect();
        paths.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(b.1)));
        for (_, path) in paths { self.request(path); }
    }

    /// Alle Referenzdateien der Map anfordern.
    pub fn request_map(&mut self, map: &MapDocument) {
        self.request_nodes(map, map.nodes().iter().copied());
    }

    pub fn request_nodes(&mut self, map: &MapDocument, nodes: impl Iterator<Item = NodeId>) {
        let mut paths: Vec<_> = nodes
            .filter(|&n| map.is_node(n) && map.kind(n) == NodeKind::ReferenceNode)
            .filter_map(|n| map.reference_file(n).map(|f| f.path.as_path()))
            .collect();
        paths.sort_unstable();
        paths.dedup();
        for p in paths {
            self.request(p);
        }
    }

    /// Lädt alle ausstehenden Dateien synchron im aufrufenden Thread (Shop-Icons, Tests), inkl. verschachtelter.
    pub fn load_blocking(&mut self, upload: &mut dyn FnMut(&GeometryBatch) -> Result<u32, String>) {
        loop {
            let pending: Vec<usize> = (0..self.files.len()).filter(|&i| matches!(self.files[i].state, RefState::Pending)).collect();
            if pending.is_empty() {
                break;
            }
            for i in pending {
                let result = load_part(&self.files[i].path, self.files[i].part.as_ref(), &self.paths);
                self.integrate(Done { index: i, result }, upload);
            }
        }
        self.rebuild_flat();
    }

    /// Fertige Dateien übernehmen (Geometrie per `upload` an die Arena hängen → Basis-Mesh-Id), bis
    /// `budget` Bytes Geometrie verarbeitet sind. Rückgabe: Anzahl übernommener Dateien (> 0 → Instanzen und
    /// Materialtabelle sind neu aufzubauen).
    pub fn pump(&mut self, upload: &mut dyn FnMut(&GeometryBatch) -> Result<u32, String>, budget: usize) -> usize {
        let mut n = 0;
        let mut used = 0usize;
        let start = Instant::now();
        while used < budget && (n == 0 || start.elapsed() < std::time::Duration::from_millis(5)) {
            let Some(rx) = &mut self.rx else { break };
            let done = match rx.get_mut().unwrap().try_recv() {
                Ok(d) => d,
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            };
            let bytes = done.bytes();
            used += bytes;
            if let Some(sh) = &self.shared {
                let (lock, cv) = &**sh;
                lock.lock().unwrap_or_else(|e| e.into_inner()).queued_bytes -= bytes;
                cv.notify_all();
            }
            self.integrate(done, upload);
            n += 1;
        }
        if n > 0 {
            self.rebuild_flat();
            // Auch verschachtelte Dateien der Bauteile können gerade angekommen sein.
            self.attached_dirty |= !self.attached.is_empty();
            if self.load_seconds.is_none() && self.pending() == 0 {
                self.load_seconds = Some(self.started.map_or(0.0, |s| s.elapsed().as_secs_f32()));
            }
        }
        n
    }

    fn integrate(&mut self, done: Done, upload: &mut dyn FnMut(&GeometryBatch) -> Result<u32, String>) {
        self.tree_revision += 1;
        let i = done.index;
        let path = self.files[i].path.clone();
        self.files[i].state = match done.result {
            Err(e) => {
                if path.is_file() {
                    tracing::warn!("{}", t!("Reference {} could not be loaded: {e}", path.display()));
                    RefState::Failed(e)
                } else {
                    tracing::warn!("{}", t!("Reference missing: {}", path.display()));
                    RefState::Missing
                }
            }
            Ok(data) => match upload(&data.geometry) {
                Err(e) => {
                    tracing::warn!("{}", t!("Reference {}: {e}", path.display()));
                    RefState::Failed(e)
                }
                Ok(mesh_base) => {
                    let nested = data.nested.iter().map(|(m, p)| (*m, self.request(p))).collect();
                    let material_base = self.materials.len() as u32;
                    let files = Arc::new(data.files);
                    self.materials.extend(data.materials.into_iter().map(|(slot, material)| {
                        let mut rm = RefMaterial { material, files: files.clone(), slot, tint: None };
                        rm.tint = rm.paint(self.tints.get(&i));
                        rm
                    }));
                    RefState::Loaded(Box::new(LoadedRef {
                        tree: data.tree,
                        templates: data.templates,
                        nested,
                        mesh_base,
                        material_base,
                        material_count: self.materials.len() as u32 - material_base,
                        pick: data.pick,
                        decal_meshes: data.decal_meshes,
                        collisions: data.collisions,
                        node_count: data.node_count,
                        triangles: data.triangles,
                        meshes: data.geometry.meshes.len(),
                    }))
                }
            },
        };
    }

    /// Flattening aller geladenen Dateien (verschachtelte Referenzen, globale Ids, Zyklen abfangen).
    fn rebuild_flat(&mut self) {
        let t = Instant::now();
        let mut memo: Vec<Option<Arc<Vec<FlatInstance>>>> = vec![None; self.files.len()];
        let mut stack = Vec::new();
        self.flat = (0..self.files.len()).map(|i| self.flatten(i, &mut memo, &mut stack).0).collect();
        self.flatten_ms = t.elapsed().as_secs_f64() * 1e3;
    }

    /// Expandiert Datei `i` (Tiefensuche; eine Kante zu einer Datei auf dem aktuellen Pfad = Zyklus, wird
    /// übersprungen). Ergebnisse mit abgeschnittener Kante hängen von der Wurzel ab und werden nicht
    /// memoisiert. Rückgabe: (Instanzen, Zyklus abgeschnitten).
    fn flatten(&mut self, i: usize, memo: &mut Vec<Option<Arc<Vec<FlatInstance>>>>, stack: &mut Vec<usize>) -> (Arc<Vec<FlatInstance>>, bool) {
        if let Some(m) = &memo[i] {
            return (m.clone(), false);
        }
        let RefState::Loaded(l) = &self.files[i].state else {
            return (Arc::new(Vec::new()), false);
        };
        let mut out: Vec<FlatInstance> = l
            .templates
            .iter()
            .map(|t| FlatInstance {
                source: t.source,
                model: t.inst.model,
                mesh: MeshId(l.mesh_base + t.inst.mesh.0),
                material: (t.inst.material > 0 && t.inst.material <= l.material_count).then(|| l.material_base + t.inst.material - 1),
                overrides: t.inst.overrides,
                color: t.inst.color,
                clip_distance: t.inst.clip_distance,
                lod: t.inst.lod,
                double_sided: t.inst.double_sided,
                billboard: t.inst.billboard,
                casts_shadows: t.inst.casts_shadows,
                receive_shadows: t.inst.receive_shadows,
                shadow_only: t.inst.shadow_only,
                sphere: t.sphere,
                file: i as u32,
                shape_id: t.shape_id,
                decal: t.decal,
                tris: t.tris,
            })
            .collect();
        limit_shadow_proxies_to_lod0(&mut out);
        let nested = l.nested.clone();
        let mut cut = false;
        stack.push(i);
        for (m, j) in nested {
            if stack.contains(&j) {
                cut = true;
                if self.warned_cycles.insert((i, j)) {
                    tracing::warn!(
                        "{}", t!("Cyclic reference: {} → {} (skipped)",
                        self.files[i].path.display(),
                        self.files[j].path.display()
                    ));
                }
                continue;
            }
            let (sub, c) = self.flatten(j, memo, stack);
            cut |= c;
            out.extend(sub.iter().map(|f| f.composed(&m)));
        }
        stack.pop();
        let arc = Arc::new(out);
        if !cut {
            memo[i] = Some(arc.clone());
        }
        (arc, cut)
    }

    /// Geflachte Instanzen einer Datei (leer, solange sie nicht geladen ist).
    pub fn flat(&self, file: usize) -> Arc<Vec<FlatInstance>> {
        self.flat.get(file).cloned().unwrap_or_default()
    }

    pub fn loaded(&self, file: usize) -> Option<&LoadedRef> {
        match &self.files.get(file)?.state {
            RefState::Loaded(l) => Some(l),
            _ => None,
        }
    }

    /// CPU-Geometrie eines terrainDecal-Shapes einer Referenzdatei.
    pub fn decal_mesh(&self, file: u32, shape_id: u32) -> Option<&Arc<crate::terrain_decals::DecalMesh>> {
        self.loaded(file as usize)?.decal_meshes.get(&shape_id)
    }

    /// Picking-Geometrie eines Shapes einer Referenzdatei.
    pub fn pick_mesh(&self, file: u32, shape_id: u32) -> Option<&Arc<PickMesh>> {
        self.loaded(file as usize)?.pick.get(&shape_id)
    }

    pub fn pending(&self) -> usize {
        self.files.iter().filter(|f| matches!(f.state, RefState::Pending)).count()
    }

    pub fn stats(&self) -> RefStats {
        let mut s = RefStats { files: self.files.len(), load_seconds: self.load_seconds, ..Default::default() };
        for f in &self.files {
            match &f.state {
                RefState::Pending => s.pending += 1,
                RefState::Loaded(l) => {
                    s.loaded += 1;
                    s.meshes += l.meshes;
                    s.triangles += l.triangles;
                }
                RefState::Missing => s.missing += 1,
                RefState::Failed(_) => s.failed += 1,
            }
        }
        s
    }
}

impl Drop for RefLibrary {
    fn drop(&mut self) {
        if let Some(sh) = &self.shared {
            let (lock, cv) = &**sh;
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            q.closed = true;
            q.jobs.clear();
            cv.notify_all();
        }
    }
}

fn worker(shared: Shared, tx: SyncSender<Done>, notify: Arc<dyn Fn() + Send + Sync>, paths: PathConfig) {
    let (lock, cv) = &*shared;
    loop {
        let job = {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if g.closed {
                    return;
                }
                if let Some(j) = g.jobs.pop_front() {
                    break j;
                }
                g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
            }
        };
        let result = crate::workers().install(|| load_part(&job.path, job.part.as_ref(), &paths));
        let done = Done { index: job.index, result };
        let bytes = done.bytes();
        {
            // Permit one oversized file to make progress. Never hold the queue lock during send.
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !q.closed && q.queued_bytes != 0 && q.queued_bytes + bytes > 128 << 20 {
                q = cv.wait(q).unwrap_or_else(|e| e.into_inner());
            }
            if q.closed {
                return;
            }
            q.queued_bytes += bytes;
        }
        if tx.send(done).is_err() {
            return;
        }
        notify();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use render::glam::{Quat, Vec3};
    use shapes::{Indices, Mesh, MeshKind, MeshTrailer, ShapesFile, Subset};

    /// Einfaches Dreieck-Mesh (shapeId `id`), Spitze bei (0, 1, 0).
    pub(crate) fn tri_mesh(id: u32, name: &str) -> Mesh {
        Mesh {
            kind: MeshKind::Shape,
            name: name.into(),
            id,
            bounding_sphere: Some([0.0, 0.5, 0.0, 1.0]),
            options: shapes::entity::opt::NORMALS | shapes::entity::opt::UV1,
            vtx_compression: None,
            subsets: vec![Subset { first_vertex: 0, num_vertices: 3, first_index: 0, num_indices: 3, uv_densities: vec![1.0] }],
            material_slots: None,
            indices: Indices::U16(vec![0, 1, 2]),
            positions: vec![[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: Some(vec![[0.0, 0.0, 1.0]; 3]),
            tangents: None,
            uvs: [Some(vec![[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]]), None, None, None],
            colors: None,
            skin: None,
            generic: None,
            trailer: MeshTrailer::Attachments(Vec::new()),
            tail: Vec::new(),
        }
    }

    /// Schreibt `<name>.i3d` (+ `.i3d.shapes` mit den Meshes) nach `dir`.
    pub(crate) fn write_i3d(dir: &Path, name: &str, files: &str, materials: &str, scene: &str, meshes: Vec<Mesh>) -> PathBuf {
        let mut sf = ShapesFile::new(10, 0);
        sf.entities = meshes.into_iter().map(shapes::Entity::Mesh).collect();
        sf.save(dir.join(format!("{name}.i3d.shapes"))).unwrap();
        let xml = format!(
            r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="{name}" version="1.6">
  <Files>{files}</Files>
  <Materials>{materials}</Materials>
  <Shapes externalShapesFile="{name}.i3d.shapes"/>
  <Scene>{scene}</Scene>
</i3D>"#
        );
        let p = dir.join(format!("{name}.i3d"));
        std::fs::write(&p, xml).unwrap();
        p
    }

    pub(crate) fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("be-refs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Upload-Attrappe: zählt Meshes wie die Arena.
    pub(crate) fn fake_upload(count: &mut u32) -> impl FnMut(&GeometryBatch) -> Result<u32, String> + '_ {
        move |b: &GeometryBatch| {
            let base = *count;
            *count += b.meshes.len() as u32;
            Ok(base)
        }
    }

    pub(crate) fn lib() -> RefLibrary {
        RefLibrary::new(PathConfig::default(), 0, Arc::new(|| {}))
    }

    #[test]
    fn key_normalizes_dots_and_case() {
        let a = ref_key(Path::new("C:/Data/maps/trees/../trees/./Oak.i3d"));
        let b = ref_key(Path::new("c:\\data\\maps\\trees\\oak.i3d"));
        if cfg!(windows) {
            assert_eq!(a, b);
            assert_eq!(a, "c:/data/maps/trees/oak.i3d");
        }
        assert_eq!(ref_key(Path::new("/x/y/../z.i3d")), "/x/z.i3d");
    }

    /// Auflösung + Rekursion + Zyklus: A referenziert B (verschoben) und C; B referenziert A (Zyklus) und sich
    /// selbst; C fehlt. Jede Datei wird genau einmal geladen.
    #[test]
    fn resolution_recursion_and_cycles() {
        let dir = temp_dir("rec");
        let mat = r#"<Material name="m" materialId="1" diffuseColor="1 0 0 1"/>"#;
        write_i3d(
            &dir,
            "a",
            r#"<File fileId="1" filename="sub/../b.i3d"/><File fileId="2" filename="c_missing.i3d"/>"#,
            mat,
            r#"<Shape name="sa" shapeId="1" materialIds="1" nodeId="1"/>
               <ReferenceNode name="toB" translation="10 0 0" referenceId="1" nodeId="2"/>
               <ReferenceNode name="toC" referenceId="2" nodeId="3"/>"#,
            vec![tri_mesh(1, "sa")],
        );
        write_i3d(
            &dir,
            "b",
            r#"<File fileId="1" filename="a.i3d"/><File fileId="2" filename="B.i3d"/>"#,
            mat,
            r#"<TransformGroup name="g" translation="0 5 0" nodeId="1">
                 <Shape name="sb" shapeId="7" materialIds="1" nodeId="2"/>
                 <Shape name="col" shapeId="7" nonRenderable="true" nodeId="3"/>
                 <Shape name="hidden" shapeId="7" visibility="false" nodeId="4"/>
               </TransformGroup>
               <ReferenceNode name="backToA" referenceId="1" nodeId="5"/>
               <ReferenceNode name="self" referenceId="2" nodeId="6"/>"#,
            vec![tri_mesh(7, "sb")],
        );
        let mut l = lib();
        let a = l.request(&dir.join("a.i3d"));
        assert_eq!(l.request(&dir.join("./a.i3d")), a, "gleicher Schlüssel");
        let mut meshes = 0;
        l.load_blocking(&mut fake_upload(&mut meshes));
        let st = l.stats();
        assert_eq!((st.files, st.loaded, st.missing, st.failed, st.pending), (3, 2, 1, 0, 0), "a, b geladen, c fehlt");
        assert_eq!(meshes, 2, "jede Datei einmal hochgeladen");
        let b = l.file_index(&dir.join("b.i3d")).unwrap();
        // b: nur sb (col nonRenderable, hidden unsichtbar), Zyklen zu a und zu sich selbst übersprungen
        let fb = l.flat(b);
        assert_eq!(fb.len(), 2, "sb + (über a) sa – a → b wäre der Zyklus");
        // a: sa + sb (über b, verschoben um 10 0 0, in b um 0 5 0); b → a und b → b abgefangen
        let fa = l.flat(a);
        assert_eq!(fa.len(), 2, "{fa:?}");
        let sb = fa.iter().find(|f| f.file == b as u32).unwrap();
        assert_eq!(sb.model.w_axis.truncate(), Vec3::new(10.0, 5.0, 0.0));
        assert_eq!(sb.mesh, MeshId(1), "globale Mesh-Id (b nach a hochgeladen)");
        assert_eq!(l.materials.len(), 2, "Materialien beider Dateien angehängt");
        assert_eq!(sb.material, Some(1), "Material von b = zweites in der Bibliothek");
        assert!(l.pick_mesh(b as u32, 7).is_some());
        assert!(l.warned_cycles.contains(&(b, a)) && l.warned_cycles.contains(&(b, b)), "{:?}", l.warned_cycles);
        let before = l.warned_cycles.len();
        l.rebuild_flat();
        assert_eq!(l.warned_cycles.len(), before, "Warnung nur einmal pro Kante");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Hauptmap mit zwei ReferenceNodes auf dieselbe Datei (Instancing) im Ordner `dir`.
    fn map_with_refs(dir: &Path) -> MapDocument {
        write_i3d(
            dir,
            "prop",
            r#"<File fileId="1" filename="prop_diffuse.png"/>"#,
            r#"<Material name="propA" materialId="5" diffuseColor="0 1 0 1"/><Material name="propB" materialId="9"><Texture fileId="1"/></Material>"#,
            r#"<TransformGroup name="prop" lodDistance="0 30" translation="0 0 2" nodeId="1">
                 <Shape name="LOD0" shapeId="3" materialIds="9" clipDistance="200" nodeId="2"/>
                 <Shape name="LOD1" shapeId="3" materialIds="5" doubleSided="true" nodeId="3"/>
               </TransformGroup>"#,
            vec![tri_mesh(3, "propShape")],
        );
        let xml = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="main" version="1.6">
  <Files><File fileId="7" filename="prop.i3d"/></Files>
  <Materials><Material name="mapMat" materialId="1"/><Material name="mapMat2" materialId="2"/></Materials>
  <Scene>
    <TransformGroup name="group" translation="100 0 0" nodeId="1">
      <ReferenceNode name="r1" translation="10 0 0" referenceId="7" nodeId="2"/>
      <ReferenceNode name="r2" translation="-10 0 0" rotation="0 90 0" referenceId="7" nodeId="3"/>
    </TransformGroup>
  </Scene>
</i3D>"#;
        let d = i3dxml::Document::from_bytes(xml.as_bytes()).unwrap();
        MapDocument::from_document(d, Some(dir.join("main.i3d")), PathConfig::default())
    }

    /// Ansicht → Physik: unsichtbare Kollision einer Referenzdatei erscheint je ReferenceNode an dessen Stelle.
    #[test]
    fn collisions_of_reference_files_are_shown_at_every_node() {
        use crate::view_options::ShowFlags;
        let dir = temp_dir("ref_collisions");
        let map = map_with_refs(&dir);
        write_i3d(
            &dir,
            "prop",
            "",
            r#"<Material name="m" materialId="1"/>"#,
            r#"<Shape name="col" shapeId="3" static="true" nonRenderable="true" translation="0 0 2" materialIds="1" nodeId="1"/>
               <Shape name="visual" shapeId="3" materialIds="1" nodeId="2"/>"#,
            vec![tri_mesh(3, "propShape")],
        );
        let mut view = crate::physics_view::PhysicsView::default();
        let show = ShowFlags { physics: true, ..Default::default() };
        let eye = render::glam::Vec3::new(100.0, 0.0, 0.0);
        assert!(view.lines_if_changed(&map, &lib(), eye, show).unwrap().is_empty(), "noch nicht geladen");
        let l = loaded_lib(&map);
        let lines = view.lines_if_changed(&map, &l, eye, show).expect("geladene Dateien bauen die Linien neu");
        assert_eq!(lines.len(), 2 * 3, "ein Dreieck je ReferenceNode");
        // r1: 100 + 10, 2 m vor; r2 ist um 90° gedreht, dort zeigt lokales +Z nach +X: 100 - 10 + 2
        let tip = |p: [f32; 3]| lines.iter().any(|l| [l.0, l.1].iter().any(|q| (0..3).all(|k| (q[k] - p[k]).abs() < 1e-3)));
        assert!(tip([110.0, 1.0, 2.0]) && tip([92.0, 1.0, 0.0]), "{lines:?}");
        assert!(view.lines_if_changed(&map, &l, eye, show).is_none());
    }

    fn loaded_lib(map: &MapDocument) -> RefLibrary {
        let mut l = lib();
        l.request_map(map);
        let mut meshes = 10; // Map-Meshes davor
        l.load_blocking(&mut fake_upload(&mut meshes));
        l
    }

    /// Materialien der Referenzdatei landen hinter Standard + Map-Materialien; Mesh-Ids sind global und
    /// beide ReferenceNodes teilen sich das Mesh (Instancing); LOD/clipDistance/doubleSided aus der Datei.
    #[test]
    fn extraction_remaps_materials_and_meshes() {
        let dir = temp_dir("mat");
        let map = map_with_refs(&dir);
        let l = loaded_lib(&map);
        let rs = RenderSync::extract_with(&map, &crate::render_sync::MeshTable::default(), Some(&l));
        assert_eq!(rs.instances.len(), 4, "2 ReferenceNodes × (LOD0, LOD1)");
        assert_eq!(rs.reference_slots(), 4);
        let r1 = map.find_by_name("r1").unwrap();
        let r2 = map.find_by_name("r2").unwrap();
        assert_eq!(rs.slot_node, vec![r1, r1, r2, r2], "Slots gehören dem ReferenceNode");
        assert_eq!(rs.node_slots[&r2], (2, 2));
        // Materialreihenfolge der Datei: propA (Pos. 0), propB (Pos. 1) → ab reference_material_base
        let mats: Vec<u32> = rs.instances.iter().map(|i| i.material).collect();
        let base = crate::render_sync::reference_material_base(&map);
        assert_eq!(mats, [base + 1, base, base + 1, base], "LOD0 = propB, LOD1 = propA");
        assert!(rs.instances.iter().all(|i| i.mesh == MeshId(10)), "ein Mesh für alle Instanzen (Instancing)");
        assert_eq!(rs.instances[0].clip_distance, 200.0);
        assert!(rs.instances[1].double_sided && !rs.instances[0].double_sided);
        let lod0 = rs.instances[0].lod.unwrap();
        assert_eq!((lod0.min, lod0.max), (0.0, 30.0));
        assert!(lod0.center.abs_diff_eq(Vec3::new(110.0, 0.0, 2.0), 1e-5), "LOD-Zentrum in Welt: {}", lod0.center);
        // r2: um 90° um Y gedreht → lokales +Z (Gruppe bei z = 2) zeigt nach Welt +X
        assert!(rs.instances[2].model.w_axis.truncate().abs_diff_eq(Vec3::new(92.0, 0.0, 0.0), 1e-4), "{}", rs.instances[2].model.w_axis);
        // Materialtabelle: Standard + Map + Referenz in derselben Reihenfolge
        let names: Vec<&str> = l.materials.iter().map(|m| m.material.name.as_str()).collect();
        assert_eq!(names, ["propA", "propB"]);
        assert_eq!(l.materials[1].files.get(&1).unwrap(), &dir.join("prop_diffuse.png"), "Texturpfad relativ zur Referenzdatei");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn streamed_references_match_full_extraction_with_selection() {
        let dir = temp_dir("stream");
        let mut map = map_with_refs(&dir);
        let lib = loaded_lib(&map);
        let table = crate::render_sync::MeshTable::default();
        let mut streamed = RenderSync::extract(&map, &table);
        let mut full = RenderSync::extract_with(&map, &table, Some(&lib));
        map.selection.set([map.find_by_name("r2").unwrap()]);
        full.sync_selection(&map);
        streamed.sync_selection(&map);
        assert!(streamed.queue_references(&map, &lib));
        streamed.append_references(&map, &lib, 1);
        assert!(streamed.references_pending());
        assert_eq!(streamed.instances.len(), 2);
        streamed.sync_selection(&map);
        assert!(streamed.queue_references(&map, &lib));
        streamed.append_references(&map, &lib, 1);
        streamed.sync_selection(&map);
        assert!(!streamed.references_pending());
        assert_eq!(streamed.instances, full.instances);
        assert_eq!(streamed.spheres, full.spheres);
        assert_eq!(streamed.node_slots, full.node_slots);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Transform/Sichtbarkeit des ReferenceNode (oder eines Eltern-Nodes) wirken live auf alle Instanzen
    /// (ohne Neuaufbau); Löschen und referenceId-Änderung bauen neu auf.
    #[test]
    fn reference_node_edits_update_instances_live() {
        use scene::{Command, Transform};
        let dir = temp_dir("live");
        let mut map = map_with_refs(&dir);
        let l = loaded_lib(&map);
        let t = crate::render_sync::MeshTable::default();
        let mut rs = RenderSync::extract_with(&map, &t, Some(&l));
        map.take_changes();
        let r1 = map.find_by_name("r1").unwrap();
        map.execute(Command::SetTransform { node: r1, transform: Transform { translation: Vec3::new(0.0, 0.0, 50.0), ..Transform::IDENTITY } }).unwrap();
        let c = map.take_changes();
        let up = rs.apply_changes(&map, &c);
        assert!(!up.rebuild);
        assert_eq!(up.slots, vec![0, 1]);
        assert!(rs.instances[1].double_sided, "doubleSided der Referenzdatei bleibt");
        assert!(rs.instances[0].model.w_axis.truncate().abs_diff_eq(Vec3::new(100.0, 0.0, 52.0), 1e-5));
        assert!(rs.instances[0].lod.unwrap().center.abs_diff_eq(Vec3::new(100.0, 0.0, 52.0), 1e-5), "LOD-Zentrum folgt");
        assert!(rs.spheres[0].truncate().abs_diff_eq(Vec3::new(100.0, 0.5, 52.0), 1e-5), "Bounding-Sphere folgt");
        // Eltern-Gruppe verschieben bewegt beide Referenzen
        let g = map.find_by_name("group").unwrap();
        map.execute(Command::SetTransform { node: g, transform: Transform { translation: Vec3::new(0.0, 7.0, 0.0), ..Transform::IDENTITY } }).unwrap();
        let c = map.take_changes();
        let up = rs.apply_changes(&map, &c);
        assert_eq!(up.slots, vec![0, 1, 2, 3]);
        assert_eq!(rs.instances[2].model.w_axis.y, 7.0);
        // Die Referenz selbst ist gesperrt. Die Sichtbarkeit der übergeordneten Gruppe wirkt weiterhin.
        assert!(map.execute(Command::SetVisibility { node: r1, visible: false }).is_err());
        assert!(map.execute(Command::SetAttribute { node: r1, name: "referenceId".into(), value: Some("99".into()) }).is_err());
        map.execute(Command::SetVisibility { node: g, visible: false }).unwrap();
        let c = map.take_changes();
        let up = rs.apply_changes(&map, &c);
        assert!(!up.rebuild && rs.instances.iter().all(|i| !i.visible));
        map.undo();
        let c = map.take_changes();
        rs.apply_changes(&map, &c);
        assert!(rs.instances.iter().all(|i| i.visible));
        map.execute(Command::DeleteNode { node: r1 }).unwrap();
        let c = map.take_changes();
        assert!(!rs.update(&map, &t, Some(&l), &c).rebuild);
        let full = |map: &MapDocument| RenderSync::extract_with(map, &t, Some(&l));
        crate::render_sync::tests::assert_matches_extraction(&rs, &full(&map));
        map.undo();
        let c = map.take_changes();
        rs.update(&map, &t, Some(&l), &c);
        crate::render_sync::tests::assert_matches_extraction(&rs, &full(&map));
        assert_eq!(rs.instances.len(), 4, "freigegebene Slots werden wieder benutzt");
        map.redo();
        map.take_changes();
        rs = full(&map);
        assert_eq!(rs.instances.len(), 2);
        // Löschen → Neuaufbau, Instanzen weg
        let r2 = map.find_by_name("r2").unwrap();
        map.execute(Command::DeleteNode { node: r2 }).unwrap();
        let c = map.take_changes();
        assert!(rs.apply_changes(&map, &c).rebuild);
        rs = RenderSync::extract_with(&map, &t, Some(&l));
        assert!(rs.instances.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ein Klick auf das Mesh einer Referenz wählt den ReferenceNode.
    #[test]
    fn picking_reference_content_selects_reference_node() {
        use crate::picking::{pick, Ray};
        let dir = temp_dir("pick");
        let map = map_with_refs(&dir);
        let l = loaded_lib(&map);
        let rs = RenderSync::extract_with(&map, &crate::render_sync::MeshTable::default(), Some(&l));
        // r1: Dreieck (x −1..1, y 0..1) bei Welt (110, 0, 2); Strahl von vorn
        let ray = Ray { origin: Vec3::new(110.0, 0.3, 20.0), dir: Vec3::NEG_Z };
        let cam = ray.origin;
        let (node, t) = pick(&map, &rs, Some(&l), &ray, cam, true).expect("Treffer");
        assert_eq!(node, map.find_by_name("r1").unwrap());
        assert!((t - 18.0).abs() < 1e-3, "t = {t}");
        assert!(pick(&map, &rs, None, &ray, cam, true).is_none(), "ohne Pick-Geometrie kein Treffer");
        let miss = Ray { origin: Vec3::new(130.0, 0.3, 20.0), dir: Vec3::NEG_Z };
        assert!(pick(&map, &rs, Some(&l), &miss, cam, true).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Statusanzeige im Attribute-Panel.
    #[test]
    fn attribute_panel_reports_reference_state() {
        let dir = temp_dir("attr");
        let map = map_with_refs(&dir);
        let r1 = map.find_by_name("r1").unwrap();
        let (file, state) = crate::panels::attributes::reference_status(&map, r1, None);
        assert_eq!((file.as_str(), state.as_str()), ("prop.i3d", "not requested"));
        let l = loaded_lib(&map);
        let (_, state) = crate::panels::attributes::reference_status(&map, r1, Some(&l));
        assert!(state.starts_with("loaded – 3 nodes, 1 meshes, 2 instances"), "{state}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// mapUS: alle Referenzdateien parallel laden (wie die App, ohne GPU) – Statistik und Plausibilität.
    /// `cargo test --release -p app map_us_references -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn map_us_references_load() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let map = MapDocument::open(&p).unwrap();
        let (geo, table) = crate::render_sync::build_geometry(&map);
        let t0 = Instant::now();
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(2).clamp(1, 8);
        let mut l = RefLibrary::new(map.path_config().clone(), workers, Arc::new(|| {}));
        l.request_map(&map);
        let requested = l.files().len();
        let mut meshes = geo.meshes.len() as u32;
        let (mut vbytes, mut ibytes) = (0usize, 0usize);
        while l.pending() > 0 {
            l.pump(
                &mut |b: &GeometryBatch| {
                    vbytes += b.vertices.len() * std::mem::size_of::<render::Vertex>();
                    ibytes += b.indices.len() * 4;
                    let base = meshes;
                    meshes += b.meshes.len() as u32;
                    Ok(base)
                },
                usize::MAX,
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let load_s = t0.elapsed().as_secs_f32();
        let mut physics = crate::physics_view::PhysicsView::default();
        let show = crate::view_options::ShowFlags { physics: true, ..Default::default() };
        for (label, x) in [("erstmals", 0.0), ("Kamera 30 m weiter", 30.0)] {
            let t = Instant::now();
            let lines = physics.lines_if_changed(&map, &l, render::glam::Vec3::new(x, 110.0, 0.0), show).unwrap().len();
            eprintln!("Physik-Anzeige {label}: {lines} Linien in {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
        }
        let t = Instant::now();
        let rs = RenderSync::extract_with(&map, &table, Some(&l));
        let extract_ms = t.elapsed().as_secs_f64() * 1e3;
        let mut streamed = RenderSync::extract(&map, &table);
        let start = Instant::now();
        assert!(streamed.queue_references(&map, &l));
        let queue_ms = start.elapsed().as_secs_f64() * 1e3;
        let mut times = Vec::new();
        while streamed.references_pending() {
            let batch = Instant::now();
            streamed.append_references(&map, &l, 16384);
            times.push(batch.elapsed().as_secs_f64() * 1e3);
        }
        eprintln!("Incremental references: {:.1} ms (queue {queue_ms:.1} ms), {} batches, max {:.1} ms", start.elapsed().as_secs_f64() * 1e3,
            times.len(), times.into_iter().fold(0.0, f64::max));
        assert_eq!(streamed.instances.len(), rs.instances.len());
        for (&node, &(offset, len)) in &rs.node_slots {
            let (other, count) = streamed.node_slots[&node];
            assert_eq!(len, count);
            assert_eq!(&rs.instances[offset as usize..(offset + len) as usize],
                       &streamed.instances[other as usize..(other + count) as usize]);
        }
        let st = l.stats();
        let tris: u64 = (0..rs.instances.len()).filter(|&i| rs.slot_ref[i].is_some()).count() as u64;
        eprintln!(
            "Referenzen: {requested} angefordert, {} Dateien gesamt (verschachtelt), {} geladen, {} fehlen, {} Fehler in {load_s:.2} s ({workers} Threads); \
             {} Meshes, {:.2} Mio. Dreiecke, Geometrie {:.0} MB (Vertices {:.0} + Indizes {:.0}); Flatten {:.1} ms; \
             Extraktion {extract_ms:.0} ms: {} Slots gesamt, davon {tris} aus Referenzen; {} Materialien",
            st.files, st.loaded, st.missing, st.failed, st.meshes, st.triangles as f64 / 1e6,
            (vbytes + ibytes) as f64 / 1048576.0, vbytes as f64 / 1048576.0, ibytes as f64 / 1048576.0, l.flatten_ms,
            rs.instances.len(), l.materials.len()
        );
        for f in l.files() {
            if let RefState::Failed(e) = &f.state {
                eprintln!("  Fehler: {} – {e}", f.path.display());
            }
            if let RefState::Missing = &f.state {
                eprintln!("  fehlt: {}", f.path.display());
            }
        }
        assert_eq!(requested, 467, "mapUS referenziert 467 Dateien");
        assert!(st.loaded as f32 >= 0.95 * st.files as f32);
        assert!(rs.reference_slots() > 16_000);
    }

    #[test]
    fn shadow_proxies_get_lod0_range_of_impostor() {
        let base = FlatInstance {
            source: crate::vertex_check::Source { node: NodeId::from_index(0), attributes: Default::default() },
            model: Mat4::IDENTITY,
            mesh: MeshId(0),
            material: None,
            overrides: Default::default(),
            color: Vec4::ONE,
            clip_distance: f32::INFINITY,
            lod: None,
            double_sided: false,
            billboard: false,
            casts_shadows: true,
            receive_shadows: true,
            shadow_only: false,
            sphere: Vec4::new(0.0, 0.0, 0.0, 1.0),
            file: 0,
            shape_id: 1,
            decal: None,
            tris: None,
        };
        let c = Vec3::new(0.0, 5.0, 0.0);
        let lod0 = FlatInstance { lod: Some(LodRange { center: c, min: 0.0, max: 70.0 }), casts_shadows: false, ..base };
        let lod1 = FlatInstance { lod: Some(LodRange { center: c, min: 70.0, max: 1500.0 }), billboard: true, ..base };
        let proxy = FlatInstance { shadow_only: true, ..base };
        let mut v = vec![lod0, lod1, proxy];
        limit_shadow_proxies_to_lod0(&mut v);
        assert_eq!(v[2].lod, Some(LodRange { center: c, min: 0.0, max: 70.0 }), "Proxy nur im LOD0-Bereich");
        assert_eq!((v[0].lod, v[1].lod), (lod0.lod, lod1.lod), "übrige unverändert");
        // ohne Impostor: Proxy bleibt immer aktiv
        let mut w = vec![lod0, proxy];
        limit_shadow_proxies_to_lod0(&mut w);
        assert_eq!(w[1].lod, None);
    }

    #[test]
    fn flat_instance_composition_transforms_model_and_lod_center() {
        let f = FlatInstance {
            source: crate::vertex_check::Source { node: NodeId::from_index(0), attributes: Default::default() },
            model: Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)),
            mesh: MeshId(0),
            material: None,
            overrides: Default::default(),
            color: Vec4::ONE,
            clip_distance: 100.0,
            lod: Some(LodRange { center: Vec3::new(0.0, 0.0, 2.0), min: 0.0, max: 50.0 }),
            double_sided: false,
            billboard: false,
            casts_shadows: false,
            receive_shadows: false,
            shadow_only: false,
            sphere: Vec4::new(0.0, 0.0, 0.0, 1.0),
            file: 0,
            shape_id: 1,
            decal: None,
            tris: None,
        };
        let m = Mat4::from_scale_rotation_translation(Vec3::splat(2.0), Quat::from_rotation_y(std::f32::consts::FRAC_PI_2), Vec3::new(0.0, 3.0, 0.0));
        let c = f.composed(&m);
        assert!(c.model.w_axis.truncate().abs_diff_eq(Vec3::new(0.0, 3.0, -2.0), 1e-5), "{}", c.model.w_axis);
        assert!(c.lod.unwrap().center.abs_diff_eq(Vec3::new(4.0, 3.0, 0.0), 1e-5), "{}", c.lod.unwrap().center);
        assert_eq!((c.lod.unwrap().min, c.lod.unwrap().max, c.clip_distance), (0.0, 50.0, 100.0), "Distanzen bleiben");
    }
}
