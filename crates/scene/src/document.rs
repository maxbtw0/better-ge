//! [`MapDocument`]: an opened map (i3d + shapes), derived scenegraph, commands, undo/redo, save.

mod transfer;
mod replace;
mod preview;
pub use replace::ReplaceKeep;
pub use preview::PreviewOwner;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;
use glam::{Mat4, Vec3};
use i3dxml::{Document, NodeId};
use shapes::{Entity, ShapesFile};

use crate::command::{ChangeSet, Command, CommandOutput};
use crate::graph::{is_scene_node, read_attrs, NodeKind, SceneGraph, StructureEdit};
use crate::history::{self, Delta, History};
use crate::math::{fmt_g, fmt_vec3, parse_vec3, Transform};
use crate::paths::{same_file, PathConfig};
use crate::render::{ExtractOptions, RenderInstance};
use crate::selection::Selection;
use crate::tables::{FileEntry, InstanceParameter, Material, Tables};
use crate::{SceneClipboard, SceneError};

pub type Result<T> = std::result::Result<T, SceneError>;

/// Options for [`MapDocument::open_with`].
#[derive(Clone, Debug)]
pub struct OpenOptions {
    pub paths: PathConfig,
    /// Load the external `.i3d.shapes` (needed for rendering). Default `true`.
    pub load_shapes: bool,
}

impl Default for OpenOptions {
    fn default() -> Self {
        OpenOptions { paths: PathConfig::default(), load_shapes: true }
    }
}

/// Load timings in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LoadTimings {
    pub read_parse_i3d_ms: f64,
    /// Runs in parallel to the i3d parse.
    pub shapes_ms: f64,
    pub graph_ms: f64,
    pub tables_ms: f64,
    pub total_ms: f64,
}

/// Options for [`MapDocument::save_with`].
#[derive(Clone, Debug, Default)]
pub struct SaveOptions {
    /// Update camera `persp` (translation, rotation in degrees) before writing, like GE does.
    pub persp: Option<(Vec3, Vec3)>,
    /// Better GE als letztes Programm eintragen (`<Export>`).
    pub stamp: bool,
}

/// What [`MapDocument::save_with`] wrote.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SaveReport {
    pub i3d: PathBuf,
    /// Written (re-encoded or copied) shapes file.
    pub shapes: Option<PathBuf>,
    /// Shapes were re-encoded because they were modified (otherwise copied or untouched).
    pub shapes_encoded: bool,
    /// Geschriebene oder an den neuen Ort kopierte Animationsdatei (`.anim`).
    pub animation: Option<PathBuf>,
    /// Relative `<File>` references that do not exist relative to the new location (save-as to another
    /// directory does not copy terrain/textures).
    pub missing_relative_files: Vec<String>,
    /// Geschriebene Data Planes (GDM/GRLE).
    pub planes: Vec<PathBuf>,
    /// Geschriebene Heightmap/Weight-Maps (PNG).
    pub rasters: Vec<PathBuf>,
    /// Beim Speichern selbst gekochte Kollisionsdaten (fehlende `tm`/`cm`-Attachments).
    pub cooked: crate::cooking::CookStats,
    /// Gelöschte Weight-Maps entfernter Terrain-Layer und Density Maps entfernter Foliage-Layer.
    pub deleted_weights: Vec<PathBuf>,
}

/// Copies of `source` behind `after` or at the end of `parent`, see [`MapDocument::insert_placed`].
#[derive(Clone, Debug)]
pub struct PlacedCopies {
    pub source: NodeId,
    pub parent: Option<NodeId>,
    pub after: Option<NodeId>,
    /// World matrix of each copy.
    pub matrices: Vec<Mat4>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NewParent {
    /// `None`: `<Scene>`
    Node(Option<NodeId>),
    /// Index of an earlier entry of the same call.
    Created(usize),
}

/// A node for [`MapDocument::create_nodes`].
#[derive(Clone, Debug)]
pub struct NewNode {
    pub parent: NewParent,
    pub tag: String,
    pub attrs: Vec<(String, String)>,
}

/// An opened map. All edits go through [`Command`]s ([`execute`](Self::execute)); queries use stable
/// [`NodeId`]s (arena ids of the i3d document, valid until the node is deleted).
pub struct MapDocument {
    session: u64,
    doc: Document,
    i3d_path: Option<PathBuf>,
    paths: PathConfig,
    shapes: Option<ShapesFile>,
    shapes_source: Option<PathBuf>,
    shapes_index: HashMap<u32, usize>,
    /// Encoding is needed even after undo, e.g. to save a previous geometry revision.
    shapes_dirty: bool,
    /// Only direct edits bypass the saved history position.
    shapes_untracked: bool,
    /// A camera of the map was moved by navigation since open/save (not part of the undo history).
    camera_moved: bool,
    /// Spline-Oberflächen mit abgeleitetem Mesh, Stand `surfaces_revision` (siehe [`crate::spline_surface`]).
    pub(crate) surfaces: Vec<crate::spline_surface::Derived>,
    pub(crate) surfaces_revision: Option<u64>,
    graph: SceneGraph,
    tables: Tables,
    history: History,
    pub(crate) changes: ChangeSet,
    pub(crate) planes: crate::planes::Planes,
    /// Heightmap und Textur-Weights (Terrain-Pinsel).
    pub(crate) rasters: crate::terrain_edit::Rasters,
    // Noch nicht gespeicherte Pinseländerungen bei Löschen und Undo am Terrain-Knoten halten.
    inactive_rasters: HashMap<NodeId, crate::terrain_edit::Rasters>,
    /// Offener Pinselstrich (Kachel-Undo, siehe `terrain_edit`).
    pub(crate) stroke: Option<crate::terrain_edit::Stroke>,
    /// Zählt jede Änderung (Befehl, Undo/Redo, Plane-Edit) – für Caches in der UI.
    pub(crate) revision: u64,
    scene_revision: u64,
    /// Teil von `revision`, der nur auf Lage- und Sichtbarkeitsänderungen entfällt.
    pose_revisions: u64,
    resource_revision: u64,
    max_node_id: u32,
    pin_persp: bool,
    timings: LoadTimings,
    /// Current selection (not part of undo).
    pub selection: Selection,
    /// Zugeordnete Placeable-XML (Gebäude-XML), Änderungen im gemeinsamen Undo-Verlauf.
    pub(crate) placeable: Option<crate::placeable::PlaceableXml>,
    /// `placeables.xml` und Map-XML, ebenfalls im gemeinsamen Undo-Verlauf.
    pub(crate) map_files: crate::map_placeables::MapFiles,
    /// `modDesc.xml` und Shop-XMLs des Mods, ebenfalls im Undo-Verlauf.
    pub(crate) mod_data: Option<crate::mod_data::ModData>,
    /// Nodes mit Vorschau-Pose (nur im abgeleiteten Scenegraph, nie in der i3d).
    pub(crate) previewed: HashMap<NodeId, Transform>,
    preview_owner: Option<PreviewOwner>,
    /// Ziehen im Viewport geht von der gezeigten Vorschau-Pose aus, weil daraus ein Keyframe wird.
    pub preview_keying: bool,
    /// Geladene Animation (`.i3d.anim`), siehe [`crate::animation`].
    pub(crate) animation: crate::animation::AnimationState,
    /// Uhrzeit, Jahreszeit und Wetter der Vorschau samt environment.xml (kein Teil von Undo), siehe [`crate::environment`].
    pub(crate) environment: crate::environment::EnvironmentState,
}

impl std::fmt::Debug for MapDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MapDocument")
            .field("path", &self.i3d_path)
            .field("scene_nodes", &self.graph.order.len())
            .field("shapes_loaded", &self.shapes.is_some())
            .finish_non_exhaustive()
    }
}

fn io_err(path: &Path, e: std::io::Error) -> SceneError {
    SceneError::Io { path: path.to_path_buf(), source: e }
}

/// Fast pre-scan of the raw i3d for `externalShapesFile="..."` (lets the shapes load start in parallel).
fn scan_shapes_attr(bytes: &[u8]) -> Option<String> {
    let pat = b"externalShapesFile=\"";
    let start = bytes.windows(pat.len()).position(|w| w == pat)? + pat.len();
    let end = bytes[start..].iter().position(|&b| b == b'"')? + start;
    Some(i3dxml::unescape(&i3dxml::latin1::decode(&bytes[start..end])).into_owned())
}

impl MapDocument {
    // ------------------------------------------------------------------ open

    /// Open an i3d with default options (basegame at the default Steam path, shapes loaded).
    pub fn open(path: impl AsRef<Path>) -> Result<MapDocument> {
        Self::open_with(path, OpenOptions::default())
    }

    pub fn open_with(path: impl AsRef<Path>, opts: OpenOptions) -> Result<MapDocument> {
        let t0 = Instant::now();
        let path = std::path::absolute(path.as_ref()).unwrap_or_else(|_| path.as_ref().to_path_buf());
        let bytes = std::fs::read(&path).map_err(|e| io_err(&path, e))?;
        let base = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let shapes_path = scan_shapes_attr(&bytes).map(|f| opts.paths.resolve(&base, &f));

        let (doc, shapes_res) = std::thread::scope(|s| {
            let sh = (opts.load_shapes)
                .then(|| shapes_path.clone())
                .flatten()
                .map(|p| {
                    s.spawn(move || {
                        let t = Instant::now();
                        let r = ShapesFile::load(&p).map_err(|e| SceneError::Shapes { path: p.clone(), source: e });
                        (r, t.elapsed().as_secs_f64() * 1e3)
                    })
                });
            let t = Instant::now();
            let doc = Document::from_bytes(&bytes);
            let parse_ms = t.elapsed().as_secs_f64() * 1e3;
            (doc.map(|d| (d, parse_ms)), sh.map(|h| h.join().expect("shapes loader thread panicked")))
        });
        let (doc, parse_ms) = doc.map_err(|e| SceneError::Parse { path: path.clone(), source: e })?;
        let mut timings = LoadTimings { read_parse_i3d_ms: parse_ms, ..Default::default() };
        let shapes = match shapes_res {
            Some((r, ms)) => {
                timings.shapes_ms = ms;
                Some(r?)
            }
            None => None,
        };
        let mut md = Self::build(doc, Some(path), opts.paths, shapes, &mut timings);
        md.shapes_source = shapes_path;
        timings.total_ms = t0.elapsed().as_secs_f64() * 1e3;
        md.timings = timings;
        Ok(md)
    }

    /// Wrap an already parsed document (e.g. a new/empty map). `path` is the i3d location used to resolve
    /// relative files (may be `None` for unsaved documents).
    pub fn from_document(doc: Document, path: Option<PathBuf>, paths: PathConfig) -> MapDocument {
        Self::from_document_with_shapes(doc, path, paths, None)
    }

    /// Like [`from_document`](Self::from_document) with already loaded shapes (tests, generated maps).
    pub fn from_document_with_shapes(doc: Document, path: Option<PathBuf>, paths: PathConfig, shapes: Option<ShapesFile>) -> MapDocument {
        let mut t = LoadTimings::default();
        Self::build(doc, path, paths, shapes, &mut t)
    }

    fn build(
        doc: Document,
        path: Option<PathBuf>,
        paths: PathConfig,
        shapes: Option<ShapesFile>,
        timings: &mut LoadTimings,
    ) -> MapDocument {
        let t = Instant::now();
        let graph = SceneGraph::build(&doc);
        timings.graph_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let base = path.as_deref().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default();
        let tables = Tables::build(&doc, &base, &paths);
        timings.tables_ms = t.elapsed().as_secs_f64() * 1e3;
        let shapes_index = shapes.as_ref().map(ShapesFile::id_index).unwrap_or_default();
        let max_node_id = graph
            .scene
            .map(|s| doc.descendants(s).filter_map(|e| doc.get_raw(e, "nodeId")?.parse::<u32>().ok()).max())
            .unwrap_or_default()
            .unwrap_or(0);
        let mut map = MapDocument {
            doc,
            i3d_path: path,
            paths,
            shapes,
            shapes_source: None,
            shapes_index,
            shapes_dirty: false,
            shapes_untracked: false,
            camera_moved: false,
            surfaces: Vec::new(),
            surfaces_revision: None,
            graph,
            tables,
            history: History::default(),
            changes: ChangeSet::default(),
            planes: Default::default(),
            rasters: Default::default(),
            inactive_rasters: HashMap::new(),
            stroke: None,
            revision: 0,
            scene_revision: 0,
            pose_revisions: 0,
            resource_revision: 0,
            session: std::hash::BuildHasher::hash_one(&std::collections::hash_map::RandomState::new(), ()),
            max_node_id,
            pin_persp: false,
            timings: *timings,
            selection: Selection::new(),
            placeable: None,
            map_files: Default::default(),
            mod_data: None,
            previewed: HashMap::new(),
            preview_owner: None,
            preview_keying: false,
            animation: Default::default(),
            environment: Default::default(),
        };
        map.sync_surfaces();
        map.changes = ChangeSet::default();
        map
    }

    // ------------------------------------------------------------------ general

    /// Read-only access to the lossless document (for attribute panels etc.). Edit via commands only.
    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// Path of the i3d (after `save`: the saved path).
    pub fn path(&self) -> Option<&Path> {
        self.i3d_path.as_deref()
    }

    /// Directory relative paths are resolved against.
    pub fn base_dir(&self) -> PathBuf {
        self.i3d_path.as_deref().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default()
    }

    pub fn path_config(&self) -> &PathConfig {
        &self.paths
    }

    /// Change the `$data` resolution / protected directories (file table is re-resolved).
    pub fn set_path_config(&mut self, paths: PathConfig) {
        self.paths = paths;
        self.rebuild_tables();
    }

    /// Resolve a filename as written in the i3d.
    pub fn resolve_path(&self, filename: &str) -> PathBuf {
        self.paths.resolve(&self.base_dir(), filename)
    }

    pub fn load_timings(&self) -> LoadTimings {
        self.timings
    }

    // ------------------------------------------------------------------ files, materials, shapes

    /// `<File>` entries in document order.
    pub fn files(&self) -> &[FileEntry] {
        &self.tables.files
    }

    pub fn file(&self, file_id: u32) -> Option<&FileEntry> {
        self.tables.file_index.get(&file_id).map(|&i| &self.tables.files[i])
    }

    pub fn materials(&self) -> &[Material] {
        &self.tables.materials
    }

    pub fn material(&self, material_id: u32) -> Option<&Material> {
        self.tables.material_index.get(&material_id).map(|&i| &self.tables.materials[i])
    }

    /// Position of a material in [`Self::materials`] (stable until materials are added/removed/reordered).
    pub fn material_position(&self, material_id: u32) -> Option<usize> {
        self.tables.material_index.get(&material_id).copied()
    }

    /// The `externalShapesFile` value of `<Shapes>`.
    pub fn shapes_file_ref(&self) -> Option<String> {
        let s = self.doc.find(self.doc.root(), "Shapes")?;
        self.doc.get(s, "externalShapesFile").map(|v| v.into_owned())
    }

    /// Loaded `.i3d.shapes` (if any).
    pub fn shapes(&self) -> Option<&ShapesFile> {
        self.shapes.as_ref()
    }

    /// Mutable shapes access; marks the shapes as modified (written on save). Not undoable yet.
    pub fn shapes_mut(&mut self) -> Option<&mut ShapesFile> {
        self.shapes.as_ref()?;
        self.shapes_untracked = true;
        self.shapes_dirty = true;
        self.shapes_index.clear();
        self.shapes.as_mut()
    }

    /// Nächste freie shapeId (größte in Shapes-Datei oder Szene vergebene + 1).
    pub fn next_shape_id(&self) -> u32 {
        let used = self.scene_elements().filter_map(|e| self.doc.get_raw(e, "shapeId")?.trim().parse::<u32>().ok()).max().unwrap_or(0);
        let in_file = self.shapes.as_ref().and_then(|s| s.entities.iter().filter_map(Entity::id).max()).unwrap_or(0);
        let surfaces = self.surfaces.iter().map(|s| s.id).max().unwrap_or(0);
        in_file.max(used).max(surfaces) + 1
    }

    /// Version der Shapes-Datei (neue Maps: [`crate::insert::DEFAULT_SHAPES_VERSION`]).
    pub fn shapes_version(&self) -> u8 {
        self.shapes.as_ref().map_or(crate::insert::DEFAULT_SHAPES_VERSION, |s| s.version)
    }

    /// Hängt eine Entity mit neuer shapeId ([`Self::next_shape_id`]) an und gibt die Id zurück. Legt die Shapes
    /// bei Bedarf an (neue Map). Undo-fähig wie [`Self::set_shape_entity`].
    pub fn add_shape_entity(&mut self, make: impl FnOnce(u32) -> Entity) -> u32 {
        let id = self.next_shape_id();
        self.set_shape_entity(id, Some(make(id))).expect("neue shapeId ist frei");
        id
    }

    /// Material-Slot-Name eines Subsets (`.i3d.shapes` ab Version 9, `""` = keiner). Über ihn adressieren
    /// Fahrzeug-XMLs Materialien (`<material materialSlotName="…">` in Konfigurationen). `None`: kein Mesh,
    /// Subset fehlt oder Shapes-Version < 9.
    pub fn material_slot_name(&self, shape_id: u32, subset: usize) -> Option<&str> {
        let m = self.shape_entity(shape_id)?.as_mesh()?;
        if subset >= m.subsets.len() {
            return None;
        }
        Some(m.material_slots.as_ref()?.get(subset).map_or("", String::as_str))
    }

    /// Setzt den Material-Slot-Namen eines Subsets (ein Undo-Schritt „Slot-Name ändern“ bzw. Teil der offenen
    /// Transaktion). Fehler: kein Mesh, Subset fehlt, Shapes-Version < 9 oder Name nicht Latin-1.
    pub fn set_material_slot_name(&mut self, shape_id: u32, subset: usize, name: &str) -> Result<()> {
        let Some(mut m) = self.shape_entity(shape_id).and_then(|e| e.as_mesh()).cloned() else {
            return Err(SceneError::Invalid(t!("shapeId {shape_id} is not a mesh")));
        };
        if subset >= m.subsets.len() {
            return Err(SceneError::Invalid(t!("Mesh {} has no subset {subset}", m.name)));
        }
        if self.shapes_version() < 9 {
            return Err(SceneError::Invalid(t!("Slot names exist only from shapes version 9 on").into()));
        }
        if name.chars().any(|c| c as u32 > 0xff) || name.len() > u16::MAX as usize {
            return Err(SceneError::Invalid(t!("Slot name {name:?} cannot be stored (Latin-1, max. 65535 characters)")));
        }
        let n = m.subsets.len();
        let slots = m.material_slots.get_or_insert_with(Vec::new);
        slots.resize(n, String::new());
        if slots[subset] == name {
            return Ok(());
        }
        slots[subset] = name.to_string();
        self.with_transaction(t!("Change slot name"), |doc| doc.set_shape_entity(shape_id, Some(Entity::Mesh(m))))
    }

    /// Ersetzt (`Some`) die Entity mit `shape_id`, legt sie an (am Ende der Datei) oder entfernt sie (`None`).
    /// Undo-fähig: in einer offenen Transaktion Teil von deren Schritt, sonst ein eigener Schritt.
    /// Die Id der neuen Entity muss `shape_id` sein.
    pub fn set_shape_entity(&mut self, shape_id: u32, entity: Option<Entity>) -> Result<()> {
        if self.derived_surface(shape_id).is_some() {
            return Err(SceneError::Invalid(t!("shapeId {shape_id} is a spline surface, its mesh cannot be replaced")));
        }
        self.replace_shape_entity(shape_id, entity)
    }

    /// [`Self::set_shape_entity`] ohne Schutz der Spline-Oberflächen.
    pub(crate) fn replace_shape_entity(&mut self, shape_id: u32, entity: Option<Entity>) -> Result<()> {
        if let Some(e) = &entity {
            if e.id() != Some(shape_id) {
                return Err(SceneError::Invalid(t!("Entity ID {:?} does not match shapeId {shape_id}", e.id())));
            }
        }
        let shapes = self
            .shapes
            .get_or_insert_with(|| ShapesFile::new(crate::insert::DEFAULT_SHAPES_VERSION, crate::insert::DEFAULT_SHAPES_SEED));
        if self.shapes_index.is_empty() {
            self.shapes_index = shapes.id_index();
        }
        let pos = self.shapes_index.get(&shape_id).copied();
        let (index, before) = match pos {
            Some(i) => (i, Some(Box::new(shapes.entities[i].clone()))),
            None => (shapes.entities.len(), None),
        };
        if before.as_deref() == entity.as_ref() {
            return Ok(());
        }
        let delta = history::MeshDelta { shape_id, index, before, after: entity.map(Box::new) };
        self.apply_mesh_delta(&delta, false);
        self.record_step(t!("Change mesh"), |step| step.meshes.push(delta));
        Ok(())
    }

    fn apply_mesh_delta(&mut self, d: &history::MeshDelta, undo: bool) {
        let shapes = self
            .shapes
            .get_or_insert_with(|| ShapesFile::new(crate::insert::DEFAULT_SHAPES_VERSION, crate::insert::DEFAULT_SHAPES_SEED));
        let target = if undo { &d.before } else { &d.after };
        if self.shapes_index.is_empty() {
            self.shapes_index = shapes.id_index();
        }
        let pos = self.shapes_index.get(&d.shape_id).copied();
        if [&d.before, &d.after].into_iter().flatten().any(|e| e.as_spline().is_some()) {
            self.changes.splines_changed.push(d.shape_id);
        }
        match (pos, target) {
            (Some(i), Some(e)) => shapes.entities[i] = (**e).clone(),
            (Some(i), None) => {
                shapes.entities.remove(i);
                self.shapes_index = shapes.id_index();
            }
            (None, Some(e)) => {
                let at = d.index.min(shapes.entities.len());
                shapes.entities.insert(at, (**e).clone());
                if at + 1 == shapes.entities.len() {
                    self.shapes_index.insert(d.shape_id, at);
                } else {
                    self.shapes_index = shapes.id_index();
                }
            }
            (None, None) => {}
        }
        self.shapes_dirty = true;
        self.scene_revision += 1;
        self.revision += 1;
        self.changes.meshes_changed.push(d.shape_id);
    }

    fn apply_meshes(&mut self, deltas: &[history::MeshDelta], undo: bool) {
        if undo {
            for d in deltas.iter().rev() {
                self.apply_mesh_delta(d, true);
            }
        } else {
            for d in deltas {
                self.apply_mesh_delta(d, false);
            }
        }
    }

    /// Entity with the given shapeId; for a spline surface its derived mesh.
    pub fn shape_entity(&self, shape_id: u32) -> Option<&Entity> {
        if let Some(s) = self.derived_surface(shape_id) {
            return Some(&s.mesh);
        }
        let shapes = self.shapes.as_ref()?;
        if self.shapes_index.is_empty() && !shapes.entities.is_empty() {
            return shapes.get(shape_id); // index invalidated by shapes_mut
        }
        self.shapes_index.get(&shape_id).map(|&i| &shapes.entities[i])
    }

    // ------------------------------------------------------------------ scenegraph queries

    /// The `<Scene>` element.
    pub fn scene_element(&self) -> Option<NodeId> {
        self.graph.scene
    }

    /// Number of scene nodes.
    pub fn node_count(&self) -> usize {
        self.graph.order.len()
    }

    /// All scene nodes in pre-order (parents before children).
    pub fn nodes(&self) -> &[NodeId] {
        &self.graph.order
    }

    pub fn session_id(&self) -> u64 {
        self.session
    }

    /// Document-local arena IDs are never recycled. Scope them to this open document.
    pub fn stable_id(&self, id: NodeId) -> String {
        format!("{:016x}-{}", self.session, id.index())
    }

    pub fn resolve_id(&self, key: &str) -> Option<NodeId> {
        let (_, number) = key.split_once('-')?;
        let id = NodeId::from_index(number.parse::<u32>().ok()? as usize);
        (self.stable_id(id) == key && self.is_node(id)).then_some(id)
    }

    /// Index in `nodes()`. Stable until the next structural edit.
    pub fn scene_position(&self, id: NodeId) -> Option<usize> {
        self.graph.pos(id)
    }

    /// `true` if `id` is a live scene node.
    pub fn is_node(&self, id: NodeId) -> bool {
        self.graph.pos(id).is_some()
    }

    /// Top-level scene nodes (children of `<Scene>`).
    pub fn roots(&self) -> Vec<NodeId> {
        self.graph.children_of(None).map(|p| self.graph.order[p]).collect()
    }

    /// Scene-node children (data children like terrain `Layers` are not included).
    pub fn children(&self, id: NodeId) -> Vec<NodeId> {
        self.children_iter(id).collect()
    }

    /// [`children`](Self::children) without a list.
    pub fn children_iter(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.graph.pos(id).into_iter().flat_map(|p| self.graph.children_of(Some(p))).map(|c| self.graph.order[c])
    }

    /// Scene nodes of `nodes` without those below another one of them, in the given order.
    pub fn top_level(&self, nodes: &[NodeId]) -> Vec<NodeId> {
        let set: HashSet<NodeId> = nodes.iter().copied().collect();
        let below = |n| std::iter::successors(self.parent(n), |&p| self.parent(p)).any(|p| set.contains(&p));
        nodes.iter().copied().filter(|&n| self.is_node(n) && !below(n)).collect()
    }

    /// Scene parent (`None` for top-level nodes and non-nodes).
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        let p = self.graph.parent_of(self.graph.pos(id)?)?;
        Some(self.graph.order[p])
    }

    /// All scene nodes of the subtree of `id` (pre-order, including `id`).
    pub fn subtree(&self, id: NodeId) -> &[NodeId] {
        match self.graph.pos(id) {
            Some(p) => &self.graph.order[p..self.graph.end[p] as usize],
            None => &[],
        }
    }

    /// Element tag (works for any live element).
    pub fn tag(&self, id: NodeId) -> &str {
        self.doc.tag(id)
    }

    pub fn kind(&self, id: NodeId) -> NodeKind {
        self.graph.pos(id).map_or_else(|| NodeKind::from_tag(self.doc.tag(id)), |p| self.graph.kind[p])
    }

    /// `name` attribute (empty if absent).
    pub fn name(&self, id: NodeId) -> String {
        self.doc.get(id, "name").map(|s| s.into_owned()).unwrap_or_default()
    }

    /// `nodeId` attribute.
    pub fn node_id_attr(&self, id: NodeId) -> Option<u32> {
        match self.graph.pos(id) {
            Some(p) => self.graph.node_id[p],
            None => self.doc.get_raw(id, "nodeId")?.parse().ok(),
        }
    }

    /// Unescaped attribute value.
    pub fn attr(&self, id: NodeId, name: &str) -> Option<String> {
        self.doc.get(id, name).map(|s| s.into_owned())
    }

    /// All attributes `(name, unescaped value)` in stored order.
    pub fn attrs(&self, id: NodeId) -> Vec<(String, String)> {
        self.doc.attrs(id).map(|(k, v)| (k.to_string(), i3dxml::unescape(v).into_owned())).collect()
    }

    /// Local transform as stored in the i3d.
    pub fn local_transform(&self, id: NodeId) -> Transform {
        read_attrs(&self.doc, id).transform
    }

    /// Own `visibility` attribute (default true).
    pub fn own_visibility(&self, id: NodeId) -> bool {
        read_attrs(&self.doc, id).visible
    }

    /// Effective visibility (all ancestors visible).
    pub fn is_visible(&self, id: NodeId) -> bool {
        self.graph.pos(id).is_some_and(|p| self.graph.visible[p])
    }

    pub fn local_matrix(&self, id: NodeId) -> Option<Mat4> {
        self.graph.pos(id).map(|p| self.graph.local[p])
    }

    pub fn world_matrix(&self, id: NodeId) -> Option<Mat4> {
        self.graph.pos(id).map(|p| self.graph.world[p])
    }

    /// World matrices of all scene nodes, parallel to [`nodes`](Self::nodes).
    pub fn world_matrices(&self) -> &[Mat4] {
        &self.graph.world
    }

    /// Recompute all world matrices from the stored local matrices (normally done incrementally; exposed
    /// for benchmarks). Returns the elapsed time in ms.
    pub fn recompute_world_matrices(&mut self) -> f64 {
        let t = Instant::now();
        self.graph.update_range(0, self.graph.order.len());
        t.elapsed().as_secs_f64() * 1e3
    }

    /// Re-read all local transforms from the document and recompute world matrices. Returns ms.
    pub fn rebuild_scenegraph(&mut self) -> f64 {
        let t = Instant::now();
        self.graph = SceneGraph::build(&self.doc);
        t.elapsed().as_secs_f64() * 1e3
    }

    /// First scene node with the given `name`.
    pub fn find_by_name(&self, name: &str) -> Option<NodeId> {
        self.graph.order.iter().copied().find(|&n| self.doc.get(n, "name").as_deref() == Some(name))
    }

    /// Scene node with the given `nodeId` attribute.
    pub fn find_by_node_id(&self, node_id: u32) -> Option<NodeId> {
        self.graph.node_id.iter().position(|&id| id == Some(node_id)).map(|p| self.graph.order[p])
    }

    /// Scene nodes matching `filter` in scene order. Runs in parallel, for attribute scans over a whole map.
    pub fn find_nodes(&self, filter: impl Fn(NodeId) -> bool + Sync) -> Vec<NodeId> {
        self.graph.order.par_iter().with_min_len(4096).copied().filter(|&n| filter(n)).collect()
    }

    /// Every scene node followed by its data children, in document order.
    pub(crate) fn scene_elements(&self) -> impl ParallelIterator<Item = NodeId> + '_ {
        let data = |n| self.doc.children(n).filter(|&c| !self.is_node(c)).flat_map(|c| self.doc.descendants(c));
        self.graph.order.par_iter().with_min_len(4096).flat_map_iter(move |&n| std::iter::once(n).chain(data(n)))
    }

    /// Scene nodes of one kind in scene order.
    pub fn nodes_of_kind(&self, kind: NodeKind) -> impl Iterator<Item = NodeId> + '_ {
        self.graph.kind.iter().zip(&self.graph.order).filter(move |(k, _)| **k == kind).map(|(_, &n)| n)
    }

    /// `shapeId` of a node.
    pub fn shape_id(&self, id: NodeId) -> Option<u32> {
        self.doc.get_raw(id, "shapeId")?.trim().parse().ok()
    }

    /// Shapes mit Physik (Starrkörper, Verbindungskinder, Trigger) in Dokumentreihenfolge.
    pub fn collision_nodes(&self) -> Vec<crate::cooking::CollisionNode> {
        crate::cooking::collision_nodes(&self.doc, self.graph.scene)
    }

    /// Loaded mesh of a `Shape` node.
    pub fn mesh(&self, id: NodeId) -> Option<&shapes::Mesh> {
        self.shape_entity(self.shape_id(id)?)?.as_mesh()
    }

    /// Nodes listed in `skinBindNodeIds` of each of `nodes` (`None` = not in the map), only for nodes with that
    /// attribute. The first node with an id wins, like [`find_by_node_id`](Self::find_by_node_id).
    pub fn skin_bones(&self, nodes: &[NodeId]) -> HashMap<NodeId, Vec<Option<NodeId>>> {
        let ids = |n: NodeId| {
            let list = self.doc.get_raw(n, "skinBindNodeIds").unwrap_or_default();
            i3dxml::id_list(list)
        };
        let skins = || nodes.iter().copied().filter(|&n| self.graph.pos(n).is_some_and(|p| self.graph.skin[p]));
        let wanted: HashSet<u32> = skins().flat_map(ids).flatten().collect();
        let mut index = HashMap::with_capacity(wanted.len());
        if !wanted.is_empty() {
            let all = self.graph.node_id.par_iter().zip(&self.graph.order).with_min_len(4096);
            for (id, n) in all.filter_map(|(id, &n)| Some((id.filter(|id| wanted.contains(id))?, n))).collect::<Vec<_>>() {
                index.entry(id).or_insert(n);
            }
        }
        skins().map(|n| (n, ids(n).map(|id| index.get(&id?).copied()).collect())).collect()
    }

    /// Resolved file of a `ReferenceNode` (`referenceId` -> `<File>`).
    pub fn reference_file(&self, id: NodeId) -> Option<&FileEntry> {
        let fid: u32 = self.doc.get_raw(id, "referenceId")?.parse().ok()?;
        self.file(fid)
    }

    // ------------------------------------------------------------------ render extraction

    /// Shape instances for rendering (pre-order). See [`ExtractOptions`].
    pub fn render_instances(&self, opts: &ExtractOptions) -> Vec<RenderInstance> {
        let g = &self.graph;
        let mut out = Vec::new();
        for (pos, &kind) in g.kind.iter().enumerate() {
            if kind != NodeKind::Shape || (opts.only_visible && !g.visible[pos]) {
                continue;
            }
            if let Some(inst) = RenderInstance::read(&self.doc, g.order[pos], g.world[pos]) {
                if opts.skip_non_renderable && inst.non_renderable {
                    continue;
                }
                out.push(inst);
            }
        }
        out
    }

    /// Render instance of a single shape node (for incremental updates), regardless of visibility.
    pub fn render_instance(&self, id: NodeId) -> Option<RenderInstance> {
        let pos = self.graph.pos(id)?;
        if self.graph.kind[pos] != NodeKind::Shape {
            return None;
        }
        RenderInstance::read(&self.doc, id, self.graph.world[pos])
    }

    // ------------------------------------------------------------------ camera persp

    /// Opt in only for interactive documents. Format-only loads preserve the original order.
    pub fn pin_editor_camera(&mut self) {
        self.pin_persp = true;
        if self.move_persp_to_end() {
            let scene: Vec<NodeId> = self.graph.scene.into_iter().collect();
            self.after_structure_change(&scene, &[], None, true);
        }
    }

    fn move_persp_to_end(&mut self) -> bool {
        let Some(cam) = self.persp_camera() else { return false };
        let scene = self.graph.scene.unwrap();
        let last = self.doc.children(scene).count() - 1;
        if self.doc.children(scene).last() == Some(cam) {
            return false;
        }
        self.doc.move_node(cam, scene, last).expect("existing direct scene child");
        true
    }

    pub fn has_camera(&self) -> bool {
        self.nodes_of_kind(NodeKind::Camera).next().is_some()
    }

    /// Camera `persp` (direct child of `<Scene>`).
    pub fn persp_camera(&self) -> Option<NodeId> {
        let scene = self.graph.scene?;
        self.doc
            .children(scene)
            .find(|&c| self.doc.tag(c) == "Camera" && self.doc.get_raw(c, "name") == Some("persp"))
    }

    /// Update camera `persp` with the editor camera (like GE on save). Not an undo step and does not mark
    /// the document modified. Creates the camera if missing. Values are written with 6 significant digits.
    pub fn set_persp_camera(&mut self, translation: Vec3, rotation_deg: Vec3) -> Result<NodeId> {
        let cam = match self.persp_camera() {
            Some(c) => c,
            None => {
                let scene = self.graph.scene.ok_or_else(|| SceneError::Invalid(t!("document has no <Scene>").into()))?;
                self.max_node_id += 1;
                let id = self.max_node_id.to_string();
                let cam = self.doc.create_element("Camera");
                for (k, v) in [
                    ("name", "persp"),
                    ("visibility", "false"),
                    ("nodeId", id.as_str()),
                    ("fov", "60"),
                    ("nearClip", "0.01"),
                    ("farClip", "1000"),
                    ("orthographicHeight", "1"),
                ] {
                    self.doc.set(cam, k, v);
                }
                // Mod XML addresses existing roots by index (e.g. 0> for the main object).
                self.doc.append_child(scene, cam)?;
                self.after_structure_change(&[cam], &[cam], None, true);
                cam
            }
        };
        self.doc.set(cam, "translation", &fmt_vec3(translation));
        self.doc.set(cam, "rotation", &fmt_vec3(rotation_deg));
        if let Some(r) = self.graph.refresh_local(&self.doc, cam) {
            self.changes.transforms_changed.extend_from_slice(&self.graph.order[r]);
        }
        Ok(cam)
    }

    // ------------------------------------------------------------------ commands

    /// Execute a command as its own undo step (or inside the open transaction).
    pub fn execute(&mut self, cmd: Command) -> Result<CommandOutput> {
        if let Command::SetTransforms { nodes } = &cmd {
            if self.repeat_transforms(nodes) {
                return Ok(CommandOutput::default());
            }
        }
        let label = cmd.label();
        let (out, delta) = self.apply(&cmd)?;
        self.record_edit(label, delta);
        Ok(out)
    }

    /// Nächster Schritt eines Ziehens: Die letzte Änderung der offenen Transaktion betrifft dieselben Nodes und wird
    /// ersetzt. `false`, wenn es keine solche Änderung gibt.
    fn repeat_transforms(&mut self, nodes: &[(NodeId, Transform)]) -> bool {
        let Some(mut delta) = self.history.open.as_mut().and_then(|tx| tx.deltas.pop()) else { return false };
        let repeated = delta.pose && delta.begin_repeat(&mut self.doc, nodes.iter().map(|n| n.0));
        if repeated {
            let edits = pose_edits(&self.doc, nodes);
            for ((n, _), edit) in nodes.iter().zip(&edits) {
                edit.write(&mut self.doc, *n);
            }
            delta.finish_repeat(&self.doc);
            self.count_revision(true);
            for ((n, _), edit) in nodes.iter().zip(&edits) {
                let pos = self.graph.pos(*n).expect("Pose-Änderungen betreffen nur Scene-Nodes");
                if let Some(r) = self.graph.set_local(pos, edit.local, edit.visible) {
                    self.changes.transforms_changed.extend_from_slice(&self.graph.order[r]);
                }
            }
        }
        self.history.open.as_mut().expect("offen").deltas.push(delta);
        repeated
    }

    /// Fly through a camera of the map. Not an undo step (redo stays available), but the map counts as modified.
    pub fn navigate_camera(&mut self, node: NodeId, transform: Transform) -> Result<()> {
        let (_, delta) = self.apply(&Command::SetTransform { node, transform })?;
        self.after_deltas(&[delta]);
        self.camera_moved = true;
        Ok(())
    }

    /// Änderungszähler (steigt bei jeder Änderung von Szene oder Data Planes, auch Undo/Redo).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Wie [`revision`](Self::revision), bleibt aber beim reinen Verschieben, Drehen, Skalieren und Ein-/Ausblenden
    /// gleich. Für Caches, die nicht von Weltmatrizen abhängen: sie überstehen damit das Ziehen von Objekten.
    pub fn content_revision(&self) -> u64 {
        self.revision - self.pose_revisions
    }

    /// Ändert sich bei jeder Bewegung und Sichtbarkeitsänderung im Teilbaum von `id` (0 ohne Scene-Node).
    /// Zusammen mit [`content_revision`](Self::content_revision) Schlüssel für Caches über einen Teilbaum.
    pub fn subtree_revision(&self, id: NodeId) -> u64 {
        self.graph.pos(id).map_or(0, |p| self.graph.subtree_tick(p))
    }

    /// Änderungen an Nodes, Meshes und Splines, ohne Rasterbearbeitungen.
    pub fn scene_revision(&self) -> u64 {
        self.scene_revision
    }

    /// Wie [`scene_revision`](Self::scene_revision), aber ohne reine Bewegungen und Ein-/Ausblenden: für Caches über
    /// Struktur und Attribute der Nodes.
    pub fn node_revision(&self) -> u64 {
        self.scene_revision - self.pose_revisions
    }

    /// Änderungen an Heightmap, Weights, Data Planes, Layern und Placeable-XML, ohne Nodes.
    pub fn raster_revision(&self) -> u64 {
        self.revision - self.scene_revision
    }

    /// Changes when `<Files>`, `<Materials>` or anything else outside the scenegraph may have changed.
    pub fn resource_revision(&self) -> u64 {
        self.resource_revision
    }

    pub fn set_undo_steps(&mut self, steps: usize) {
        self.history.set_limit(steps);
    }

    fn record_edit(&mut self, label: impl Into<String>, delta: Delta) {
        self.after_deltas(std::slice::from_ref(&delta));
        self.record_step(label, |step| {
            let merged = step.deltas.last_mut().is_some_and(|last| last.try_merge(&delta));
            if !merged {
                step.deltas.push(delta);
            }
        });
    }

    /// Add to the open transaction, or to a new undo step without one.
    fn record_step(&mut self, label: impl Into<String>, add: impl FnOnce(&mut history::Step)) {
        match &mut self.history.open {
            Some(tx) => add(tx),
            None => {
                let mut e = self.history.new_entry(label);
                add(&mut e);
                self.history.push(e);
            }
        }
    }

    /// Take a step back (`undo`) or do it again.
    fn apply_step(&mut self, e: &mut history::Step, undo: bool) {
        if let Some(other) = &mut e.animation {
            std::mem::swap(&mut self.animation.current, other);
            self.revision += 1;
        }
        if undo {
            e.deltas.iter().rev().for_each(|d| d.undo(&mut self.doc));
        } else {
            e.deltas.iter().for_each(|d| d.redo(&mut self.doc));
        }
        self.after_deltas(&e.deltas);
        // `set_spline_points` legt nach einem Entity-Tausch kein eigenes Delta an: Spline-Deltas sind immer die älteren
        if undo {
            self.apply_meshes(&e.meshes, true);
            self.apply_splines(&e.splines, true);
        } else {
            self.apply_splines(&e.splines, false);
            self.apply_meshes(&e.meshes, false);
        }
        self.apply_rasters(&e.raster, undo);
        for d in &e.xml {
            self.put_xml_doc(&d.file, if undo { (*d.before).clone() } else { (*d.after).clone() });
            self.revision += 1;
        }
        if !e.xml.is_empty() {
            self.load_store_xmls();
        }
    }

    /// Record a structural edit of the elements `slots` as (part of) one undo step.
    pub(crate) fn edit_structure<T>(&mut self, label: &str, slots: Vec<NodeId>, f: impl FnOnce(&mut Document) -> Result<T>) -> Result<T> {
        let (out, delta) = history::record(&mut self.doc, slots, true, Vec::new(), f)?;
        self.record_edit(label, delta);
        Ok(out)
    }

    pub(crate) fn record_raster_edit(&mut self, label: &str, delta: crate::terrain_edit::RasterDelta) {
        self.revision += 1;
        self.record_step(label, |step| step.raster.push(delta));
    }

    pub(crate) fn record_plane_edit(&mut self, label: &str, delta: crate::planes::PlaneDelta) {
        self.revision += 1;
        self.record_step(label, |step| step.raster.push(crate::terrain_edit::RasterDelta::PlanePixels(delta)));
    }

    pub(crate) fn record_xml_edit(&mut self, label: &str, merge: Option<u64>, delta: history::XmlDelta) {
        self.revision += 1;
        let add = |step: &mut history::Step| match step.xml.iter_mut().find(|d| d.file == delta.file) {
            Some(last) => last.after = delta.after,
            None => step.xml.push(delta),
        };
        let same_field = merge.is_some()
            && self.history.open.is_none()
            && self.history.redo.is_empty()
            && self.history.top_id() != self.history.saved_id
            && self.history.undo.last().is_some_and(|e| e.merge == merge);
        if same_field {
            add(self.history.undo.last_mut().expect("geprüft"));
        } else {
            self.record_step(label, |step| {
                add(step);
                step.merge = merge;
            });
        }
    }

    /// `before`: Animation vor der Bearbeitung.
    pub(crate) fn record_animation_edit(&mut self, label: &str, before: Option<std::sync::Arc<anim::Animation>>) {
        self.revision += 1;
        self.record_step(label, |step| {
            step.animation.get_or_insert(before);
        });
    }

    /// Kennung des letzten Undo-Schritts. Gleich geblieben heißt: Seitdem kam kein Schritt dazu.
    pub fn undo_id(&self) -> u64 {
        self.history.top_id()
    }

    /// Schritte zu einer XML aus dem Verlauf entfernen, weil sie neu gelesen oder geschlossen wurde.
    pub(crate) fn drop_xml_history(&mut self, file: &str) {
        for e in self.history.undo.iter_mut().chain(self.history.redo.iter_mut()).chain(self.history.open.iter_mut()) {
            e.xml.retain(|d| d.file != file);
        }
    }

    // ------------------------------------------------------------------ splines

    /// Spline-Entity eines `<Shape>`-Nodes (None für Meshes, fehlende Shapes, andere Nodes).
    pub fn spline(&self, node: NodeId) -> Option<&shapes::Spline> {
        if self.graph.pos(node).is_none() || self.doc.tag(node) != "Shape" {
            return None;
        }
        self.shape_entity(self.shape_id(node)?)?.as_spline()
    }

    /// Setzt die CVs (lokal zum Node) der Spline eines `<Shape>`-Nodes. Undo-fähig; innerhalb einer Transaktion
    /// verschmelzen aufeinanderfolgende Änderungen derselben Spline (Ziehen = ein Undo-Schritt).
    pub fn set_spline_points(&mut self, node: NodeId, points: Vec<[f32; 3]>) -> Result<()> {
        self.check_node(node)?;
        if self.spline(node).is_none() {
            return Err(SceneError::Invalid(t!("Node is not a spline").into()));
        }
        if points.len() < 2 || points.iter().flatten().any(|v| !v.is_finite()) {
            return Err(SceneError::Invalid(t!("Spline needs at least 2 finite points").into()));
        }
        let shape_id = self.shape_id(node).expect("geprüft");
        let s = self.spline_entity_mut(shape_id).expect("geprüft");
        if s.points == points {
            return Ok(());
        }
        let before = std::mem::replace(&mut s.points, points.clone());
        self.shapes_dirty = true;
        self.scene_revision += 1;
        self.revision += 1;
        self.changes.splines_changed.push(shape_id);
        let delta = history::SplineDelta { shape_id, before, after: points };
        match &mut self.history.open {
            Some(tx) => {
                // Entity im selben Schritt schon ersetzt oder angelegt: deren Nachher-Stand fortschreiben
                let replaced = tx.meshes.iter_mut().rev().find(|m| m.shape_id == shape_id).and_then(|m| m.after.as_deref_mut());
                match (replaced, tx.splines.last_mut()) {
                    (Some(Entity::Spline(s)), _) => s.points = delta.after,
                    (_, Some(last)) if last.shape_id == shape_id => last.after = delta.after,
                    _ => tx.splines.push(delta),
                }
            }
            None => {
                let mut e = self.history.new_entry(t!("Edit spline"));
                e.splines.push(delta);
                self.history.push(e);
            }
        }
        Ok(())
    }

    fn spline_entity_mut(&mut self, shape_id: u32) -> Option<&mut shapes::Spline> {
        let shapes = self.shapes.as_mut()?;
        if self.shapes_index.is_empty() {
            self.shapes_index = shapes.id_index();
        }
        let &i = self.shapes_index.get(&shape_id)?;
        match &mut shapes.entities[i] {
            Entity::Spline(s) => Some(s),
            _ => None,
        }
    }

    fn apply_splines(&mut self, deltas: &[history::SplineDelta], undo: bool) {
        if deltas.is_empty() {
            return;
        }
        self.scene_revision += 1;
        self.revision += 1;
        self.shapes_dirty = true;
        let ordered: Vec<&history::SplineDelta> = if undo { deltas.iter().rev().collect() } else { deltas.iter().collect() };
        for d in ordered {
            if let Some(s) = self.spline_entity_mut(d.shape_id) {
                s.points = if undo { d.before.clone() } else { d.after.clone() };
            }
            self.changes.splines_changed.push(d.shape_id);
        }
    }

    /// Capture detached copies of scene subtrees in this map.
    pub fn copy_subtrees(&self, roots: &[NodeId]) -> Result<SceneClipboard> {
        for &root in roots {
            self.check_node(root)?;
        }
        SceneClipboard::capture(&self.doc, roots)
    }

    /// Insert all copies in one undo step. Each destination is a parent and an optional sibling
    /// to insert after; an empty parent refers to the scene and an empty sibling appends.
    pub fn insert_copies(
        &mut self,
        label: &str,
        clipboard: &SceneClipboard,
        targets: &[(Option<NodeId>, Option<NodeId>)],
    ) -> Result<Vec<NodeId>> {
        self.insert_groups(label, &[(clipboard, targets, 1)]).map(|mut created| created.remove(0))
    }

    /// Copies of several nodes at world matrices, in one undo step with two edits however many there are.
    pub fn insert_placed(&mut self, label: &str, copies: &[PlacedCopies]) -> Result<Vec<Vec<NodeId>>> {
        let clipboards = copies.iter().map(|c| self.copy_subtrees(&[c.source])).collect::<Result<Vec<_>>>()?;
        let targets: Vec<_> = copies.iter().map(|c| [(c.parent, c.after)]).collect();
        let groups: Vec<_> = clipboards.iter().zip(&targets).zip(copies).map(|((clip, target), c)| (clip, &target[..], c.matrices.len())).collect();
        self.with_transaction(label, |map| {
            let created = map.insert_groups(label, &groups)?;
            let placed = created.iter().flatten().copied().zip(copies.iter().flat_map(|c| c.matrices.iter().copied()));
            map.set_world_matrices(placed)?;
            Ok(created)
        })
    }

    /// Set the world matrices of nodes, none of them inside another, in one edit.
    pub fn set_world_matrices(&mut self, matrices: impl IntoIterator<Item = (NodeId, Mat4)>) -> Result<()> {
        let mut inverse: HashMap<Option<NodeId>, Mat4> = HashMap::new();
        let mut nodes = Vec::new();
        for (node, m) in matrices {
            let parent = self.parent(node);
            let inverse = inverse.entry(parent).or_insert_with(|| parent.and_then(|p| self.world_matrix(p)).unwrap_or(Mat4::IDENTITY).inverse());
            nodes.push((node, Transform::from_matrix(&(*inverse * m))));
        }
        if nodes.is_empty() {
            return Ok(());
        }
        self.execute(Command::SetTransforms { nodes }).map(|_| ())
    }

    /// Insert every clipboard at its targets the given number of times. Returns the copies of each.
    fn insert_groups(&mut self, label: &str, groups: &[(&SceneClipboard, &[(Option<NodeId>, Option<NodeId>)], usize)]) -> Result<Vec<Vec<NodeId>>> {
        let mut destinations = Vec::with_capacity(groups.len());
        for (clipboard, targets, _) in groups {
            if targets.len() != clipboard.len() {
                return Err(SceneError::Invalid(t!("Number of insert targets does not match the selection").into()));
            }
            let mut places = Vec::with_capacity(targets.len());
            for &(parent, after) in *targets {
                if let Some(parent) = parent {
                    self.check_node(parent)?;
                }
                let parent = self.scene_parent_el(parent)?;
                if let Some(sibling) = after {
                    self.check_node(sibling)?;
                    if self.doc.parent(sibling) != Some(parent) {
                        return Err(SceneError::Invalid(t!("Insert target is in another subtree").into()));
                    }
                }
                places.push((parent, after));
            }
            destinations.push(places);
        }
        if groups.iter().all(|(clipboard, _, count)| clipboard.is_empty() || *count == 0) {
            return Ok(vec![Vec::new(); groups.len()]);
        }
        let mut slots = Vec::new();
        for parent in destinations.iter().flatten().map(|d| d.0).collect::<HashSet<_>>() {
            history::parent_slots(&self.doc, parent, &mut slots);
        }
        if groups.iter().any(|g| g.0.has_user_attributes()) {
            let root = self.doc.root();
            let container = self.doc.find(root, "UserAttributes").unwrap_or(root);
            history::parent_slots(&self.doc, container, &mut slots);
        }
        let mut next = self.last_node_id();
        let created = self.edit_structure(label, slots, |doc| {
            let mut created = Vec::with_capacity(groups.len());
            let mut copies = crate::clipboard::Copies::default();
            for ((clipboard, _, count), places) in groups.iter().zip(&destinations) {
                let mut all = Vec::with_capacity(count * places.len());
                for _ in 0..*count {
                    let (nodes, id, _) = clipboard.copy_into(doc, places, next, None, &mut copies)?;
                    next = id;
                    all.extend(nodes);
                }
                created.push(all);
            }
            copies.place(doc)?;
            Ok(created)
        })?;
        self.max_node_id = next;
        Ok(created)
    }

    /// Raw attributes can have supplied explicit IDs since the last creation.
    fn last_node_id(&self) -> u32 {
        self.graph.node_id.iter().copied().flatten().max().unwrap_or(0).max(self.max_node_id)
    }

    /// Create many nodes at the end of their parents in one edit, see [`Command::CreateNode`].
    pub fn create_nodes(&mut self, label: &str, nodes: &[NewNode]) -> Result<Vec<NodeId>> {
        if nodes.is_empty() {
            return Ok(Vec::new());
        }
        let mut slots = Vec::new();
        let mut seen = HashSet::new();
        for (i, n) in nodes.iter().enumerate() {
            match n.parent {
                NewParent::Node(p) => {
                    let parent = self.scene_parent_el(p)?;
                    if seen.insert(parent) {
                        history::parent_slots(&self.doc, parent, &mut slots);
                    }
                }
                NewParent::Created(p) if p < i => {}
                NewParent::Created(_) => return Err(SceneError::Invalid(t!("Parents must come before their children").into())),
            }
        }
        let scene = self.graph.scene;
        let explicit = nodes.iter().flat_map(|n| &n.attrs).filter(|(k, _)| k == "nodeId").filter_map(|(_, v)| v.parse().ok()).max();
        let mut next = self.last_node_id().max(explicit.unwrap_or(0));
        let created = self.edit_structure(label, slots, |d| {
            let mut created: Vec<NodeId> = Vec::with_capacity(nodes.len());
            let mut children = Vec::with_capacity(nodes.len());
            for n in nodes {
                let parent = match n.parent {
                    NewParent::Node(p) => p.or(scene).expect("checked above"),
                    NewParent::Created(i) => created[i],
                };
                let el = d.create_element(&n.tag);
                for (k, v) in &n.attrs {
                    d.set(el, k, v);
                }
                if d.get_raw(el, "nodeId").is_none() {
                    next += 1;
                    d.set(el, "nodeId", &next.to_string());
                }
                children.push((parent, el));
                created.push(el);
            }
            append_all(d, children)?;
            Ok(created)
        })?;
        self.max_node_id = next;
        Ok(created)
    }

    /// Move each node to the end of its new parent in one edit and keep the local transforms.
    pub fn reparent_nodes(&mut self, label: &str, moves: &[(NodeId, Option<NodeId>)]) -> Result<()> {
        if moves.is_empty() {
            return Ok(());
        }
        let persp = self.persp_camera().filter(|_| self.pin_persp);
        let mut slots = Vec::new();
        let mut targets = Vec::with_capacity(moves.len());
        let mut seen = HashSet::new();
        for &(node, parent) in moves {
            self.check_node(node)?;
            if persp == Some(node) {
                return Err(SceneError::Invalid(t!("The editor camera stays at the end of the scene.").into()));
            }
            let parent = self.scene_parent_el(parent)?;
            for parent in self.doc.parent(node).into_iter().chain([parent]) {
                if seen.insert(parent) {
                    history::parent_slots(&self.doc, parent, &mut slots);
                }
            }
            history::subtree_slots(&self.doc, node, &mut slots);
            targets.push((parent, node));
        }
        self.edit_structure(label, slots, |d| {
            for &(_, node) in &targets {
                d.detach(node)?;
            }
            append_all(d, targets)
        })
    }

    /// Fasst Nodes in einer neuen TransformGroup zusammen und wählt sie aus, ein Undo-Schritt. Die Gruppe entsteht beim
    /// ersten Node, bei verschiedenen Elternteilen unter dem nächsten gemeinsamen. In der Welt bleibt alles, wo es war.
    pub fn group_nodes(&mut self, nodes: &[NodeId], name: &str) -> Result<NodeId> {
        let camera = self.persp_camera();
        let chosen: HashSet<NodeId> = self.top_level(nodes).into_iter().filter(|&n| Some(n) != camera && self.kind(n) != NodeKind::TerrainTransformGroup).collect();
        let nodes: Vec<NodeId> = self.graph.order.iter().copied().filter(|n| chosen.contains(n)).collect();
        let Some(&first) = nodes.first() else {
            return Err(SceneError::Invalid(t!("Nothing selected to group").into()));
        };
        let above = |n| std::iter::successors(self.parent(n), |&p| self.parent(p)).collect::<Vec<_>>();
        let mut common = above(first);
        for &n in &nodes[1..] {
            let other: HashSet<NodeId> = above(n).into_iter().collect();
            common.retain(|p| other.contains(p));
        }
        let parent = common.first().copied();
        let branch = std::iter::successors(Some(first), |&n| self.parent(n)).find(|&n| self.parent(n) == parent).unwrap_or(first);
        let siblings = parent.map_or_else(|| self.roots(), |p| self.children(p));
        let index = siblings.iter().position(|&n| n == branch);
        let group = self.with_transaction(t!("Group##verb"), |m| {
            let attrs = vec![("name".into(), name.into())];
            let out = m.execute(Command::CreateNode { parent, index, tag: "TransformGroup".into(), attrs })?;
            let group = out.created.expect("CreateNode legt einen Node an");
            m.move_scene_nodes(&nodes, Some(group), None)?;
            Ok::<_, SceneError>(group)
        })?;
        self.selection.set([group]);
        Ok(group)
    }

    /// Move a block of scene nodes to one parent, preserving each node's original world transform.
    /// The index counts scene children of the destination after excluding all moved nodes.
    pub fn move_scene_nodes(&mut self, nodes: &[NodeId], parent: Option<NodeId>, index: Option<usize>) -> Result<usize> {
        if nodes.is_empty() {
            return Ok(0);
        }
        if let Some(parent) = parent {
            self.check_node(parent)?;
        }
        let parent = self.scene_parent_el(parent)?;
        let moving: HashSet<_> = nodes.iter().copied().collect();
        if self.pin_persp && self.persp_camera().is_some_and(|cam| moving.contains(&cam)) {
            return Ok(0);
        }
        if moving.len() != nodes.len() {
            return Err(SceneError::Invalid(t!("Move selection contains duplicate nodes").into()));
        }
        for &node in nodes {
            self.check_node(node)?;
        }
        if std::iter::successors(Some(parent), |&n| self.doc.parent(n)).any(|n| moving.contains(&n)) {
            return Err(i3dxml::EditError::Cycle.into());
        }

        let siblings: Vec<_> = self.doc.children(parent).filter(|&n| is_scene_node(&self.doc, n)).collect();
        let remaining = siblings.iter().filter(|&&n| !moving.contains(&n)).count();
        let index = index.unwrap_or(remaining);
        if index > remaining {
            return Err(i3dxml::EditError::IndexOutOfRange.into());
        }
        if siblings.get(index..index + nodes.len()) == Some(nodes) {
            return Ok(0);
        }
        let elements = self.doc.children(parent).filter(|n| !moving.contains(n));
        let mut scene_index = 0;
        let mut insert_at = 0;
        for n in elements {
            if is_scene_node(&self.doc, n) {
                if scene_index == index {
                    break;
                }
                scene_index += 1;
            }
            insert_at += 1;
        }

        let mut slots = Vec::new();
        let mut parents = HashSet::from([parent]);
        let parent_inverse = self.world_matrix(parent).unwrap_or(Mat4::IDENTITY).inverse();
        let mut outside = Vec::new();
        for &node in nodes {
            let old_parent = self.doc.parent(node).expect("scene node has a parent");
            parents.insert(old_parent);
            if !std::iter::successors(Some(old_parent), |&n| self.doc.parent(n)).any(|n| moving.contains(&n)) {
                // This covers re-indentation and detaching selected descendants inside this subtree.
                history::subtree_slots(&self.doc, node, &mut slots);
            }
            if old_parent != parent {
                outside.push(node);
            }
        }
        let parents: Vec<_> = parents.into_iter().collect();
        for &p in &parents {
            history::parent_slots(&self.doc, p, &mut slots);
        }
        let local = |&node: &NodeId| (node, Transform::from_matrix(&(parent_inverse * self.world_matrix(node).expect("validated scene node"))));
        let locals: Vec<_> = outside.par_iter().with_min_len(128).map(local).collect();
        let edits = pose_edits(&self.doc, &locals);
        let (_, mut delta) = history::record(&mut self.doc, slots, true, outside, |doc| {
            doc.detach_elements(nodes)?;
            doc.insert_children(parent, insert_at, nodes)?;
            for (edit, (node, _)) in edits.into_iter().zip(&locals) {
                edit.write(doc, *node);
            }
            Ok::<_, SceneError>(())
        })?;
        delta.scene_move = Some(history::SceneMove { nodes: nodes.to_vec(), parents });
        self.record_edit(t!("Move"), delta);
        Ok(nodes.len())
    }

    /// Execute several commands as one undo step; on error everything is rolled back.
    pub fn execute_all(&mut self, label: &str, cmds: impl IntoIterator<Item = Command>) -> Result<Vec<CommandOutput>> {
        self.with_transaction(label, |doc| doc.execute_batch(cmds))
    }

    fn execute_batch(&mut self, cmds: impl IntoIterator<Item = Command>) -> Result<Vec<CommandOutput>> {
        let mut outs = Vec::new();
        let mut cmds = cmds.into_iter().peekable();
        while let Some(mut c) = cmds.next() {
            // Every structural edit rebuilds the scenegraph: delete neighbouring commands together.
            let mut count = 1;
            if let Command::DeleteNode { node } = c {
                let mut nodes = vec![node];
                while let Some(Command::DeleteNode { node }) = cmds.next_if(|c| matches!(c, Command::DeleteNode { .. })) {
                    nodes.push(node);
                }
                count = nodes.len();
                c = Command::DeleteNodes { nodes };
            }
            outs.extend(std::iter::repeat_n(self.execute(c)?, count));
        }
        Ok(outs)
    }

    /// Start grouping commands into one undo step (e.g. gizmo drag: begin on press, commit on release).
    /// Consecutive attribute-only edits of the same nodes inside a transaction are merged. Nested calls
    /// are ignored (the outer transaction wins).
    pub fn begin_transaction(&mut self, label: &str) {
        if self.history.open.is_none() {
            self.history.open = Some(self.history.new_entry(label));
        }
    }

    /// Close the open transaction (no-op if none / empty).
    pub fn commit_transaction(&mut self) {
        let (raster, planes) = self.take_stroke_deltas();
        if let Some(mut e) = self.history.open.take() {
            e.raster.extend(raster);
            e.raster.extend(planes.into_iter().map(crate::terrain_edit::RasterDelta::PlanePixels));
            self.history.push(e);
        }
    }

    /// `f` as one undo step; on error everything is rolled back. Nested calls run in the outer transaction, which
    /// then also decides about the rollback.
    pub fn with_transaction<T, E>(&mut self, label: &str, f: impl FnOnce(&mut Self) -> std::result::Result<T, E>) -> std::result::Result<T, E> {
        let outer = !self.in_transaction();
        self.begin_transaction(label);
        let first = self.transaction_len().unwrap_or(0);
        self.history.nested += 1;
        let r = f(self);
        self.history.nested -= 1;
        if self.history.nested == 0 {
            self.squash_from(first);
        }
        if outer {
            match &r {
                Ok(_) => self.commit_transaction(),
                Err(_) => self.cancel_transaction(),
            }
        }
        r
    }

    /// Attribute edits of many nodes since `first` become one delta, together with the previous step of the same drag.
    /// Only after the outermost batch: edits node by node would otherwise go through all earlier ones each time.
    fn squash_from(&mut self, first: usize) {
        let Some(tx) = &mut self.history.open else { return };
        let from = first.min(tx.deltas.len()).saturating_sub(1);
        if tx.deltas.len() - from > 1 {
            let steps = tx.deltas.split_off(from);
            match Delta::squash(steps) {
                Ok(delta) => tx.deltas.push(delta),
                Err(steps) => tx.deltas.extend(steps),
            }
        }
    }

    /// Undo everything done in the open transaction and drop it.
    pub fn cancel_transaction(&mut self) {
        self.cancel_stroke();
        if let Some(mut e) = self.history.open.take() {
            self.apply_step(&mut e, true);
            self.sync_surfaces();
        }
    }

    /// Number of deltas recorded in the open transaction (`None` without one).
    pub fn transaction_len(&self) -> Option<usize> {
        self.history.open.as_ref().map(|e| e.deltas.len())
    }

    pub fn in_transaction(&self) -> bool {
        self.history.open.is_some()
    }

    pub fn can_undo(&self) -> bool {
        !self.history.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.history.redo.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.history.undo.last().map(|e| e.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.history.redo.last().map(|e| e.label.as_str())
    }

    /// Undo the last step (commits an open transaction first). Returns `false` if nothing to undo.
    pub fn undo(&mut self) -> bool {
        self.commit_transaction();
        let Some(mut e) = self.history.undo.pop() else { return false };
        self.apply_step(&mut e, true);
        self.history.redo.push(e);
        self.sync_surfaces();
        true
    }

    pub fn redo(&mut self) -> bool {
        self.commit_transaction();
        let Some(mut e) = self.history.redo.pop() else { return false };
        self.apply_step(&mut e, false);
        self.history.undo.push(e);
        self.sync_surfaces();
        true
    }

    /// Drop the undo/redo history.
    pub fn clear_history(&mut self) {
        let modified = self.is_modified();
        self.inactive_rasters.clear();
        self.history.undo.clear();
        self.history.redo.clear();
        self.history.open = None;
        self.history.saved_id = if modified { u64::MAX } else { self.history.top_id() };
    }

    /// Unsaved changes (i3d edits since open/save, or modified shapes).
    pub fn is_modified(&self) -> bool {
        self.shapes_untracked
            || self.camera_moved
            || self.history.top_id() != self.history.saved_id
            || self.history.open.as_ref().is_some_and(|e| !e.is_empty())
            || !self.dirty_planes().is_empty()
            || self.dirty_rasters()
            || self.placeable.as_ref().is_some_and(|p| p.dirty)
            || self.xml_files_dirty()
            || self.animation.is_dirty()
    }

    /// Pending change events since the last call.
    pub fn take_changes(&mut self) -> ChangeSet {
        self.sync_surfaces();
        let mut c = std::mem::take(&mut self.changes);
        // resolve add/remove by final state
        c.added.retain(|&n| self.graph.pos(n).is_some());
        c.removed.retain(|&n| self.graph.pos(n).is_none());
        c.transforms_changed.retain(|&n| self.graph.pos(n).is_some());
        c.attributes_changed.retain(|&n| !self.doc.is_removed(n) && self.doc.is_element(n));
        if !c.terrain_layers_changed {
            c.terrain_layers_changed = c.attributes_changed.iter().any(|&n| {
                matches!(self.doc.tag(n), "Layers" | "Layer" | "CombinedLayer" | "LayerAttributes")
                    || self.doc.parent(n).is_some_and(|p| self.doc.tag(p) == "Layers")
            });
        }
        if !c.foliage_changed {
            c.foliage_changed = c.attributes_changed.iter().any(|&n| {
                matches!(self.doc.tag(n), "FoliageSystem" | "FoliageMultiLayer" | "FoliageType")
                    || self.doc.parent(n).is_some_and(|p| matches!(self.doc.tag(p), "FoliageSystem" | "FoliageMultiLayer"))
            });
        }
        if c.foliage_changed {
            self.refresh_plane_defs();
        }
        c.normalize();
        c
    }

    fn scene_parent_el(&self, parent: Option<NodeId>) -> Result<NodeId> {
        match parent {
            Some(p) => {
                self.check_el(p)?;
                if self.kind(p) == NodeKind::ReferenceNode {
                    return Err(SceneError::Invalid(t!("A reference cannot take its own children").into()));
                }
                Ok(p)
            }
            None => self.graph.scene.ok_or_else(|| SceneError::Invalid(t!("document has no <Scene>").into())),
        }
    }

    fn check_el(&self, id: NodeId) -> Result<()> {
        if id.index() >= self.doc.slot_count() || self.doc.is_removed(id) || !self.doc.is_element(id) {
            return Err(SceneError::InvalidNode(id));
        }
        Ok(())
    }

    fn check_node(&self, id: NodeId) -> Result<()> {
        if self.graph.pos(id).is_none() {
            return Err(SceneError::NotASceneNode(id));
        }
        Ok(())
    }

    /// Element index in `parent` for a scene-node index (`exclude` = node being moved). Outside the scene
    /// (e.g. `<UserAttribute>`), `index` counts element children.
    fn element_index(&self, parent: NodeId, index: Option<usize>, exclude: Option<NodeId>) -> usize {
        let elems: Vec<NodeId> = self.doc.children(parent).filter(|&c| Some(c) != exclude).collect();
        let Some(index) = index else { return elems.len() };
        if self.graph.pos(parent).is_none() && Some(parent) != self.graph.scene {
            return index.min(elems.len());
        }
        elems
            .iter()
            .enumerate()
            .filter(|(_, &e)| is_scene_node(&self.doc, e))
            .nth(index)
            .map_or(elems.len(), |(i, _)| i)
    }

    fn delete_nodes(&mut self, nodes: &[NodeId]) -> Result<(CommandOutput, Delta)> {
        let all: HashSet<NodeId> = nodes.iter().copied().collect();
        let mut seen = HashSet::new();
        let mut roots = Vec::with_capacity(nodes.len());
        let mut parents = Vec::new();
        for &n in nodes {
            self.check_el(n)?;
            if n == self.doc.root() || Some(n) == self.graph.scene {
                return Err(SceneError::Invalid(t!("cannot delete the root or <Scene>").into()));
            }
            if std::iter::successors(self.doc.parent(n), |&p| self.doc.parent(p)).any(|p| all.contains(&p)) || !seen.insert(n) {
                continue;
            }
            roots.push(n);
            parents.extend(self.doc.parent(n).filter(|&p| seen.insert(p)));
        }
        let mut slots = Vec::new();
        for p in parents {
            history::parent_slots(&self.doc, p, &mut slots);
        }
        for &n in &roots {
            history::subtree_slots(&self.doc, n, &mut slots);
        }
        let (_, delta) = history::record(&mut self.doc, slots, true, Vec::new(), |d| d.remove_elements(&roots).map_err(SceneError::from))?;
        Ok((CommandOutput::default(), delta))
    }

    fn set_transforms(&mut self, nodes: &[(NodeId, Transform)]) -> Result<(CommandOutput, Delta)> {
        for (n, _) in nodes {
            self.check_el(*n)?;
        }
        let ids: Vec<NodeId> = nodes.iter().map(|(n, _)| *n).collect();
        let pose = ids.iter().all(|&n| self.graph.pos(n).is_some());
        let (_, mut delta) = history::record(&mut self.doc, ids.iter().copied(), false, ids.clone(), |d| {
            for ((n, _), edit) in nodes.iter().zip(&pose_edits(d, nodes)) {
                edit.write(d, *n);
            }
            Ok::<_, SceneError>(())
        })?;
        delta.pose = pose;
        Ok((CommandOutput::default(), delta))
    }

    fn apply(&mut self, cmd: &Command) -> Result<(CommandOutput, Delta)> {
        let none = CommandOutput::default();
        match cmd {
            Command::SetAttribute { node, name, value } => {
                self.check_el(*node)?;
                if self.kind(*node) == NodeKind::ReferenceNode && !matches!(name.as_str(), "translation" | "rotation" | "scale") {
                    return Err(SceneError::Invalid(t!("Only the transformation of a reference can be edited").into()));
                }
                let (n, name, value) = (*node, name.clone(), value.clone());
                let pose = self.graph.pos(n).is_some() && matches!(name.as_str(), "translation" | "rotation" | "scale" | "visibility");
                let mut r = history::record(&mut self.doc, [n], false, vec![n], |d| {
                    match &value {
                        Some(v) => d.set(n, &name, v),
                        None => {
                            d.remove_attr(n, &name);
                        }
                    }
                    Ok::<_, SceneError>(())
                })?;
                r.1.pose = pose;
                Ok((none, r.1))
            }
            Command::Rename { node, name } => {
                self.apply(&Command::SetAttribute { node: *node, name: "name".into(), value: Some(name.clone()) })
            }
            Command::SetVisibility { node, visible } => self.apply(&Command::SetAttribute {
                node: *node,
                name: "visibility".into(),
                value: (!visible).then(|| "false".to_string()),
            }),
            Command::SetTransform { node, transform } => self.set_transforms(&[(*node, *transform)]),
            Command::SetTransforms { nodes } => self.set_transforms(nodes),
            Command::CreateNode { parent, index, tag, attrs } => {
                let parent = self.scene_parent_el(*parent)?;
                let at = self.element_index(parent, *index, None);
                let mut slots = Vec::new();
                history::parent_slots(&self.doc, parent, &mut slots);
                let needs_id = (crate::graph::NODE_TAGS.contains(&tag.as_str()) || self.graph.pos(parent).is_some())
                    && !attrs.iter().any(|(k, _)| k == "nodeId");
                let new_id = if needs_id { Some(self.max_node_id + 1) } else { None };
                let (tag, attrs) = (tag.clone(), attrs.clone());
                let (id, delta) = history::record(&mut self.doc, slots, true, Vec::new(), |d| {
                    let el = d.create_element(&tag);
                    for (k, v) in &attrs {
                        d.set(el, k, v);
                    }
                    if let Some(nid) = new_id {
                        d.set(el, "nodeId", &nid.to_string());
                    }
                    d.insert_child(parent, at, el)?;
                    Ok::<_, SceneError>(el)
                })?;
                if let Some(nid) = new_id {
                    self.max_node_id = nid;
                }
                if let Some(v) = attrs.iter().find(|(k, _)| k == "nodeId").and_then(|(_, v)| v.parse::<u32>().ok()) {
                    self.max_node_id = self.max_node_id.max(v);
                }
                Ok((CommandOutput { created: Some(id) }, delta))
            }
            Command::DeleteNode { node } => self.delete_nodes(&[*node]),
            Command::DeleteNodes { nodes } => self.delete_nodes(nodes),
            Command::MoveNode { node, new_parent, index, keep_world } => {
                self.check_node(*node)?;
                if self.pin_persp && self.persp_camera() == Some(*node) {
                    return Err(SceneError::Invalid(t!("The editor camera stays at the end of the scene.").into()));
                }
                let parent = self.scene_parent_el(*new_parent)?;
                let at = self.element_index(parent, *index, Some(*node));
                let new_local = if *keep_world {
                    let world = self.world_matrix(*node).unwrap_or(Mat4::IDENTITY);
                    let pw = self.world_matrix(parent).unwrap_or(Mat4::IDENTITY);
                    Some(Transform::from_matrix(&(pw.inverse() * world)))
                } else {
                    None
                };
                let mut slots = Vec::new();
                history::structural_slots(&self.doc, *node, &mut slots);
                history::parent_slots(&self.doc, parent, &mut slots);
                let n = *node;
                let (_, delta) = history::record(&mut self.doc, slots, true, vec![n], |d| {
                    d.move_node(n, parent, at)?;
                    if let Some(t) = &new_local {
                        write_transform(d, n, t);
                    }
                    Ok::<_, SceneError>(())
                })?;
                Ok((none, delta))
            }
            Command::SetMaterialTexture { material, slot, filename } => self.apply_material_texture(*material, slot, None, filename.as_deref()),
            Command::SetCustomMap { material, name, filename } => self.apply_material_texture(*material, "Custommap", Some(name), filename.as_deref()),
            Command::SetCustomParameter { material, name, value } => self.apply_custom_parameter(*material, name, value.as_deref()),
            Command::SetCustomShader { material, filename } => self.apply_custom_shader(*material, filename.as_deref()),
            Command::SetInstanceParameter { shape, material_index, name, value } => {
                self.apply_instance_parameter(*shape, *material_index, name, value.as_deref())
            }
            Command::SetFileRef { node, attr, filename } => self.apply_file_ref(*node, attr, filename.as_deref()),
        }
    }

    fn apply_file_ref(&mut self, el: NodeId, attr: &str, filename: Option<&str>) -> Result<(CommandOutput, Delta)> {
        self.check_el(el)?;
        if attr.is_empty() || !attr.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(SceneError::Invalid(t!("invalid attribute {attr:?}")));
        }
        let Some(name) = filename else {
            let (_, delta) = history::record(&mut self.doc, [el], false, vec![el], |d| {
                d.remove_attr(el, attr);
                Ok::<_, SceneError>(())
            })?;
            return Ok((CommandOutput::default(), delta));
        };
        let mut slots = vec![el];
        let file = self.file_ref(name, &mut slots)?;
        let attr = attr.to_string();
        let (_, delta) = history::record(&mut self.doc, slots, file.is_new(), vec![el], |d| {
            let fid = file.write(d)?;
            d.set(el, &attr, &fid.to_string());
            Ok::<_, SceneError>(())
        })?;
        Ok((CommandOutput::default(), delta))
    }

    /// `<File>` for `name`, a new one if there is none yet. `slots` gets what creating it changes.
    fn file_ref(&self, name: &str, slots: &mut Vec<NodeId>) -> Result<FileRef> {
        if name.is_empty() {
            return Err(SceneError::Invalid(t!("empty filename").into()));
        }
        if let Some(f) = self.tables.files.iter().find(|f| f.filename == name) {
            return Ok(FileRef { id: f.file_id, create: None });
        }
        let files = self.doc.find(self.doc.root(), "Files").ok_or_else(|| SceneError::Invalid(t!("document has no <Files>").into()))?;
        history::parent_slots(&self.doc, files, slots);
        Ok(FileRef { id: self.next_file_id(), create: Some((files, name.to_string())) })
    }

    /// `fileId` von `filename`; trägt die Datei bei Bedarf in `<Files>` ein.
    pub(crate) fn ensure_file(&mut self, filename: &str) -> Result<u32> {
        let mut slots = Vec::new();
        let file = self.file_ref(filename, &mut slots)?;
        if !file.is_new() {
            return Ok(file.id);
        }
        self.edit_structure(t!("Register file"), slots, |d| file.write(d))
    }

    pub(crate) fn next_file_id(&self) -> u32 {
        self.tables.files.iter().map(|f| f.file_id).max().map_or(1, |m| m + 1)
    }

    /// First free `materialId`.
    pub fn next_material_id(&self) -> u32 {
        self.materials().iter().map(|m| m.material_id).max().map_or(1, |m| m + 1)
    }

    fn apply_custom_shader(&mut self, mat: NodeId, filename: Option<&str>) -> Result<(CommandOutput, Delta)> {
        self.check_el(mat)?;
        if self.doc.tag(mat) != "Material" {
            return Err(SceneError::Invalid(t!("{mat:?} is not a <Material>")));
        }
        let Some(name) = filename else {
            if self.doc.get_raw(mat, "customShaderId").is_none() {
                return Err(SceneError::Invalid(t!("material has no custom shader").into()));
            }
            let (_, delta) = history::record(&mut self.doc, [mat], false, vec![mat], |d| {
                d.remove_attr(mat, "customShaderId");
                Ok::<_, SceneError>(())
            })?;
            return Ok((CommandOutput::default(), delta));
        };
        let mut slots = vec![mat];
        let file = self.file_ref(name, &mut slots)?;
        let (_, delta) = history::record(&mut self.doc, slots, file.is_new(), vec![mat], |d| {
            let fid = file.write(d)?;
            d.set(mat, "customShaderId", &fid.to_string());
            Ok::<_, SceneError>(())
        })?;
        Ok((CommandOutput::default(), delta))
    }

    /// `<PerInstanceMaterialParameter>` of a shape (by its `nodeId`).
    fn instance_entry(&self, node_id: u32) -> (Option<NodeId>, Option<NodeId>) {
        let section = self.doc.find(self.doc.root(), "PerInstanceMaterialParameters");
        let entry = section.and_then(|s| {
            self.doc.children(s).find(|&c| {
                self.doc.tag(c) == "PerInstanceMaterialParameter" && self.doc.get_raw(c, "nodeId").and_then(|v| v.parse().ok()) == Some(node_id)
            })
        });
        (section, entry)
    }

    /// Per-shape-instance shader parameters of a `<Shape>` (`<PerInstanceMaterialParameters>`), in document order.
    pub fn instance_parameters(&self, shape: NodeId) -> Vec<InstanceParameter> {
        let Some(node_id) = self.node_id_attr(shape) else { return Vec::new() };
        let Some(entry) = self.instance_entry(node_id).1 else { return Vec::new() };
        self.doc
            .children(entry)
            .filter(|&c| self.doc.tag(c) == "CustomParameter")
            .map(|c| InstanceParameter {
                material_index: self.doc.get_raw(c, "materialIndex").and_then(|v| v.parse().ok()).unwrap_or(0),
                name: self.doc.get(c, "name").map(|s| s.into_owned()).unwrap_or_default(),
                value: self.doc.get(c, "value").map(|s| s.into_owned()).unwrap_or_default(),
            })
            .collect()
    }

    fn apply_instance_parameter(&mut self, shape: NodeId, material_index: u32, name: &str, value: Option<&str>) -> Result<(CommandOutput, Delta)> {
        self.check_el(shape)?;
        if self.doc.tag(shape) != "Shape" {
            return Err(SceneError::Invalid(t!("{shape:?} is not a <Shape>")));
        }
        if name.is_empty() {
            return Err(SceneError::Invalid(t!("empty instance parameter name").into()));
        }
        let node_id = self.node_id_attr(shape).ok_or_else(|| SceneError::Invalid(t!("shape has no nodeId").into()))?;
        let (section, entry) = self.instance_entry(node_id);
        let param = entry.and_then(|e| {
            self.doc.children(e).find(|&c| {
                self.doc.tag(c) == "CustomParameter"
                    && self.doc.get_raw(c, "materialIndex").and_then(|v| v.parse().ok()) == Some(material_index)
                    && self.doc.get(c, "name").as_deref() == Some(name)
            })
        });
        let root = self.doc.root();
        let none = CommandOutput::default();
        match (param, value) {
            (Some(p), Some(v)) => {
                let v = v.to_string();
                let (_, delta) = history::record(&mut self.doc, [p], false, vec![shape, p], |d| {
                    d.set(p, "value", &v);
                    Ok::<_, SceneError>(())
                })?;
                Ok((none, delta))
            }
            (Some(p), None) => {
                let (entry, section) = (entry.expect("param ⇒ entry"), section.expect("entry ⇒ section"));
                // leere Einträge/Abschnitte verschwinden mit (GE schreibt sie nicht)
                let target = if self.doc.children(entry).count() > 1 {
                    p
                } else if self.doc.children(section).count() > 1 {
                    entry
                } else {
                    section
                };
                let mut slots = Vec::new();
                history::structural_slots(&self.doc, target, &mut slots);
                let (_, delta) = history::record(&mut self.doc, slots, true, vec![shape], |d| d.remove(target).map_err(SceneError::from))?;
                Ok((none, delta))
            }
            (None, Some(v)) => {
                let mut slots = Vec::new();
                let (mi, name, v) = (material_index.to_string(), name.to_string(), v.to_string());
                let id = node_id.to_string();
                // Einfügeposition: Einträge nach nodeId sortiert, Abschnitt hinter <Materials>
                let entry_at = section.map(|s| {
                    let kids: Vec<NodeId> = self.doc.children(s).collect();
                    kids.iter()
                        .position(|&c| self.doc.get_raw(c, "nodeId").and_then(|x| x.parse::<u32>().ok()).is_some_and(|n| n > node_id))
                        .unwrap_or(kids.len())
                });
                let section_at = {
                    let kids: Vec<NodeId> = self.doc.children(root).collect();
                    let pos = |t: &str| kids.iter().position(|&c| self.doc.tag(c) == t);
                    pos("Materials").map(|i| i + 1).or_else(|| pos("Shapes")).or_else(|| pos("Scene")).unwrap_or(kids.len())
                };
                match (section, entry) {
                    (_, Some(e)) => history::parent_slots(&self.doc, e, &mut slots),
                    (Some(s), None) => history::parent_slots(&self.doc, s, &mut slots),
                    (None, None) => history::parent_slots(&self.doc, root, &mut slots),
                }
                let (_, delta) = history::record(&mut self.doc, slots, true, vec![shape], |d| {
                    let p = d.create_element_with("CustomParameter", &[("materialIndex", &mi), ("name", &name), ("value", &v)]);
                    match (section, entry) {
                        (_, Some(e)) => d.append_child(e, p)?,
                        (Some(s), None) => {
                            let e = d.create_element_with("PerInstanceMaterialParameter", &[("nodeId", &id)]);
                            d.insert_child(s, entry_at.unwrap_or(0), e)?;
                            d.append_child(e, p)?;
                        }
                        (None, None) => {
                            let s = d.create_element("PerInstanceMaterialParameters");
                            d.insert_child(root, section_at, s)?;
                            let e = d.create_element_with("PerInstanceMaterialParameter", &[("nodeId", &id)]);
                            d.append_child(s, e)?;
                            d.append_child(e, p)?;
                        }
                    }
                    Ok::<_, SceneError>(())
                })?;
                Ok((none, delta))
            }
            (None, None) => Err(SceneError::Invalid(t!("shape has no instance parameter {name:?}"))),
        }
    }

    fn apply_custom_parameter(&mut self, mat: NodeId, name: &str, value: Option<&str>) -> Result<(CommandOutput, Delta)> {
        self.check_el(mat)?;
        if self.doc.tag(mat) != "Material" {
            return Err(SceneError::Invalid(t!("{mat:?} is not a <Material>")));
        }
        if name.is_empty() {
            return Err(SceneError::Invalid(t!("empty custom parameter name").into()));
        }
        let existing = self.doc.children(mat).find(|&c| self.doc.tag(c) == "CustomParameter" && self.doc.get(c, "name").as_deref() == Some(name));
        match (existing, value) {
            (Some(e), Some(v)) => {
                let v = v.to_string();
                let (_, delta) = history::record(&mut self.doc, [e], false, vec![mat, e], |d| {
                    d.set(e, "value", &v);
                    Ok::<_, SceneError>(())
                })?;
                Ok((CommandOutput::default(), delta))
            }
            (Some(e), None) => {
                let mut slots = Vec::new();
                history::structural_slots(&self.doc, e, &mut slots);
                let (_, delta) = history::record(&mut self.doc, slots, true, vec![mat], |d| d.remove(e).map_err(SceneError::from))?;
                Ok((CommandOutput::default(), delta))
            }
            (None, Some(v)) => {
                let elems: Vec<NodeId> = self.doc.children(mat).collect();
                let at = elems.iter().rposition(|&c| self.doc.tag(c) == "CustomParameter").map_or(0, |i| i + 1);
                let mut slots = Vec::new();
                history::parent_slots(&self.doc, mat, &mut slots);
                let (name, v) = (name.to_string(), v.to_string());
                let (_, delta) = history::record(&mut self.doc, slots, true, vec![mat], |d| {
                    let e = d.create_element_with("CustomParameter", &[("name", &name), ("value", &v)]);
                    d.insert_child(mat, at, e).map_err(SceneError::from)
                })?;
                Ok((CommandOutput::default(), delta))
            }
            (None, None) => Err(SceneError::Invalid(t!("material has no custom parameter {name:?}"))),
        }
    }

    fn apply_material_texture(&mut self, mat: NodeId, slot: &str, custom_name: Option<&str>, filename: Option<&str>) -> Result<(CommandOutput, Delta)> {
        self.check_el(mat)?;
        if self.doc.tag(mat) != "Material" {
            return Err(SceneError::Invalid(t!("{mat:?} is not a <Material>")));
        }
        if slot.is_empty() || !slot.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(SceneError::Invalid(t!("invalid texture slot {slot:?}")));
        }
        if custom_name.is_some_and(str::is_empty) {
            return Err(SceneError::Invalid(t!("empty custom map name").into()));
        }
        let existing = self.doc.children(mat).find(|&c| {
            self.doc.tag(c) == slot && custom_name.is_none_or(|name| self.doc.get(c, "name").as_deref() == Some(name))
        });
        let mut slots = Vec::new();
        let mut attr_nodes = vec![mat];
        if let Some(e) = existing {
            slots.push(e);
            attr_nodes.push(e);
        }
        match filename {
            None => {
                let Some(e) = existing else {
                    return Err(SceneError::Invalid(t!("material has no <{slot}>")));
                };
                history::structural_slots(&self.doc, e, &mut slots);
                let (_, delta) = history::record(&mut self.doc, slots, true, attr_nodes, |d| d.remove(e).map_err(SceneError::from))?;
                Ok((CommandOutput::default(), delta))
            }
            Some(name) => {
                let file = self.file_ref(name, &mut slots)?;
                if existing.is_none() {
                    history::parent_slots(&self.doc, mat, &mut slots);
                }
                let structural = file.is_new() || existing.is_none();
                // insertion index (element children) for a new slot element
                let rank = |t: &str| crate::tables::MATERIAL_SLOT_ORDER.iter().position(|s| *s == t);
                let elems: Vec<NodeId> = self.doc.children(mat).collect();
                let at = if custom_name.is_some() {
                    elems.iter().rposition(|&c| matches!(self.doc.tag(c), "CustomParameter" | "Custommap")).map_or(0, |i| i + 1)
                } else {
                    match rank(slot) {
                        Some(r) => elems
                            .iter()
                            .position(|&c| rank(self.doc.tag(c)).is_some_and(|rc| rc > r))
                            .or_else(|| elems.iter().rposition(|&c| rank(self.doc.tag(c)).is_some()).map(|i| i + 1))
                            .unwrap_or(elems.len()),
                        None => elems.len(),
                    }
                };
                let slot = slot.to_string();
                let (_, delta) = history::record(&mut self.doc, slots, structural, attr_nodes, |d| {
                    let fid = file.write(d)?;
                    match existing {
                        Some(e) => d.set(e, "fileId", &fid.to_string()),
                        None => {
                            let fid = fid.to_string();
                            let e = match custom_name {
                                Some(name) => d.create_element_with(&slot, &[("name", name), ("fileId", &fid)]),
                                None => d.create_element_with(&slot, &[("fileId", &fid)]),
                            };
                            d.insert_child(mat, at, e)?;
                        }
                    }
                    Ok::<_, SceneError>(())
                })?;
                Ok((CommandOutput::default(), delta))
            }
        }
    }

    fn count_revision(&mut self, pose: bool) {
        self.scene_revision += 1;
        self.revision += 1;
        self.pose_revisions += u64::from(pose);
    }

    /// Update derived data after deltas were applied/undone/redone and queue change events.
    fn after_deltas(&mut self, deltas: &[Delta]) {
        if deltas.is_empty() { return; }
        self.count_revision(deltas.iter().all(|d| d.pose));
        if deltas.iter().any(|d| d.structural) {
            let attr: Vec<NodeId> = deltas.iter().flat_map(|d| d.attr_nodes.iter().copied()).collect();
            if deltas.iter().all(|d| !d.structural || d.scene_move.is_some()) {
                let moves = deltas.iter().filter_map(|d| d.scene_move.as_ref());
                let parents = moves.clone().flat_map(|m| m.parents.iter().copied()).collect();
                let touched: Vec<_> = moves.flat_map(|m| m.nodes.iter().copied()).chain(attr.iter().copied()).collect();
                self.after_structure_change(&touched, &attr, Some(parents), false);
            } else {
                let touched: Vec<_> = deltas.iter().flat_map(|d| d.slots()).collect();
                let resources = self.touches_resources(&touched);
                self.after_structure_change(&touched, &attr, None, resources);
            }
            self.changes.attributes_changed.extend_from_slice(&attr);
            return;
        }
        let mut tables = false;
        for d in deltas {
            for &n in &d.attr_nodes {
                if !d.pose {
                    self.changes.attributes_changed.push(n);
                }
                if self.graph.pos(n).is_some() {
                    if let Some(r) = self.graph.refresh_local(&self.doc, n) {
                        self.changes.transforms_changed.extend_from_slice(&self.graph.order[r]);
                    }
                } else {
                    tables = true;
                }
            }
        }
        if tables {
            self.rebuild_tables();
        }
    }

    /// Did a structural edit of `touched` reach the tables outside `<Scene>`?
    fn touches_resources(&self, touched: &[NodeId]) -> bool {
        let root = self.doc.root();
        let in_tables = |n: NodeId| {
            let section = std::iter::successors(Some(n), |&n| self.doc.parent(n)).find(|&n| self.doc.parent(n) == Some(root));
            section.is_some_and(|s| matches!(self.doc.tag(s), "Files" | "Materials"))
        };
        touched.iter().any(|&n| self.doc.is_element(n) && self.graph.pos(n).is_none() && (n == root || in_tables(n)))
    }

    /// `attr_changed`: nodes whose attributes changed too (their local transform is re-read).
    fn after_structure_change(&mut self, touched: &[NodeId], attr_changed: &[NodeId], move_parents: Option<Vec<NodeId>>, resources: bool) {
        let mut touched = touched.to_vec();
        touched.extend(move_parents.iter().flatten());
        if self.pin_persp && self.move_persp_to_end() {
            touched.extend(self.graph.scene);
            touched.extend(self.persp_camera());
        }
        let previous = self.terrain_node();
        let changed: std::collections::HashSet<NodeId> = attr_changed.iter().copied().collect();
        let edit = self.graph.update_structure(&self.doc, &touched, &changed);
        #[cfg(debug_assertions)]
        assert_eq!(self.graph.difference(&SceneGraph::build(&self.doc)), None);
        if let Some(edit) = edit {
            self.after_graph_edit(edit, previous, move_parents);
        }
        if resources || attr_changed.iter().any(|&n| !self.is_node(n)) {
            self.rebuild_tables();
        }
    }

    fn after_graph_edit(&mut self, edit: StructureEdit, previous_terrain: Option<NodeId>, move_parents: Option<Vec<NodeId>>) {
        let current = self.terrain_node();
        if previous_terrain != current {
            if let Some(node) = previous_terrain.filter(|_| self.dirty_rasters()) {
                self.inactive_rasters.insert(node, std::mem::take(&mut self.rasters));
            }
            self.rasters = current.and_then(|node| self.inactive_rasters.remove(&node)).unwrap_or_default();
            self.changes.heights_changed.clear();
            self.changes.weights_changed.clear();
        }
        self.changes.move_parents = match (self.changes.structure_changed, self.changes.move_parents.take(), move_parents) {
            (false, _, parents) => parents,
            (true, Some(mut previous), Some(parents)) => {
                previous.extend(parents);
                Some(previous)
            }
            _ => None,
        };
        self.changes.structure_changed = true;
        if !edit.removed.is_empty() {
            let (doc, graph) = (&self.doc, &self.graph);
            self.selection.retain(|n| graph.pos(n).is_some() || (!doc.is_removed(n) && doc.parent(n).is_some()));
            self.changes.removed.extend(edit.removed);
        }
        // Siblings of an inserted or deleted node were read again as well: report only what moved.
        let graph = &self.graph;
        let mut moved_end = 0;
        for (pos, old) in edit.read.iter().flat_map(|r| (r.start..).zip(&r.previous)) {
            let node = graph.order[pos];
            let same = match old {
                Some(old) => {
                    if old.parent != graph.parent_of(pos).map(|p| graph.order[p]) {
                        moved_end = moved_end.max(graph.end[pos] as usize);
                    }
                    old.world == graph.world[pos] && old.visible == graph.visible[pos]
                }
                None => {
                    self.changes.added.push(node);
                    false
                }
            };
            if !same || pos < moved_end {
                self.changes.transforms_changed.push(node);
            }
        }
    }

    fn rebuild_tables(&mut self) {
        self.resource_revision += 1;
        let old_files = self.tables.files.len();
        let old_mats = self.tables.materials.len();
        let new = Tables::build(&self.doc, &self.base_dir(), &self.paths);
        if new.files != self.tables.files || new.files.len() != old_files {
            self.changes.files_changed = true;
        }
        if new.materials != self.tables.materials || new.materials.len() != old_mats {
            self.changes.materials_changed = true;
        }
        self.tables = new;
    }

    // ------------------------------------------------------------------ save

    /// Encode a headless export without writing through paths from the scene or
    /// moving the live document's save point. The caller owns all destinations.
    pub fn export_snapshot(&mut self, target: &Path, standalone: bool) -> Result<Vec<(PathBuf, Vec<u8>)>> {
        let invalid = |e: String| SceneError::Invalid(e);
        let base = self.base_dir();
        let name = target.file_name().ok_or_else(|| invalid("Missing export filename".into()))?.to_string_lossy();
        let mut files = Vec::new();
        let mut xml = self.document().clone();
        crate::program::stamp(&mut xml);
        if self.shapes_dirty {
            if let Some(shapes) = &self.shapes {
                let mut shapes = shapes.clone();
                crate::cooking::cook_missing(self.document(), self.scene_element(), &mut shapes);
                let path = match self.shapes_file_ref() {
                    Some(link) if !standalone && !link.starts_with('$') => self.resolve_path(&link),
                    _ => {
                        let node = xml.find(xml.root(), "Shapes").ok_or_else(|| invalid("Missing Shapes element".into()))?;
                        let link = format!("{name}.shapes");
                        xml.set(node, "externalShapesFile", &link);
                        target.with_file_name(link)
                    }
                };
                let bytes = shapes.to_bytes().map_err(|source| SceneError::Shapes { path: path.clone(), source })?;
                files.push((path, bytes));
            }
        }
        if self.animation.is_dirty() {
            let plan = self.animation_save_plan(target, standalone)?;
            if let Some((node, link)) = plan.link {
                xml.set(node, "externalAnimFile", &link);
            }
            files.extend(plan.write);
        }
        for (path, doc) in self.unsaved_xml_files() {
            if standalone {
                return Err(invalid("To export additional XML files, open the mod folder or ZIP instead of an individual I3D".into()));
            }
            files.push((path, doc.to_bytes().map_err(|e| invalid(e.to_string()))?));
        }
        let mut layers = Vec::new();
        self.encode_rasters(self.raster_save_plan(&base)?, |p, bytes| { layers.push((p, bytes)); Ok(()) })?;
        self.encode_planes(&base, |p, bytes| { layers.push((p, bytes)); Ok(()) })?;
        for (mut path, bytes) in layers {
            if standalone {
                // GDM/GRLE files can be referenced as PNG in the I3D.
                let plane = self.plane_defs().into_iter().chain(self.mask_defs())
                    .find(|d| self.resolve_path(&d.disk_filename()) == path);
                let f = plane.and_then(|d| self.file(d.file_id)).or_else(|| self.files().iter().find(|f| f.path == path))
                    .ok_or_else(|| invalid(format!("No fileId for {}", path.display())))?;
                let link = format!("{name}.{}.{}", f.file_id, Path::new(&f.filename).extension().unwrap_or_default().to_string_lossy());
                xml.set(f.node, "filename", &link);
                path = target.with_file_name(link).with_extension(path.extension().unwrap_or_default());
            }
            files.push((path, bytes));
        }
        files.push((target.to_owned(), xml.to_bytes().map_err(|e| invalid(e.to_string()))?));
        Ok(files)
    }

    /// Save to `path` (i3d lossless; shapes re-encoded if modified, copied on save-as).
    pub fn save(&mut self, path: impl AsRef<Path>) -> Result<SaveReport> {
        self.save_with(path, &SaveOptions::default())
    }

    /// Save with options. Fails with [`SceneError::ProtectedPath`] before writing anything if a target
    /// lies in a protected (basegame) directory.
    pub fn save_with(&mut self, path: impl AsRef<Path>, opts: &SaveOptions) -> Result<SaveReport> {
        if self.history.open.is_some() {
            self.commit_transaction();
        }
        let target = std::path::absolute(path.as_ref()).unwrap_or_else(|_| path.as_ref().to_path_buf());
        if self.paths.is_protected(&target) {
            return Err(SceneError::ProtectedPath(target));
        }
        let new_base = target.parent().map(Path::to_path_buf).unwrap_or_default();
        // A renamed scene must not overwrite the original scene's geometry on the next save.
        let renamed = self.path().is_some_and(|p| p.file_name() != target.file_name() && !same_file(p, &target));
        // Fehlende Kollisionsdaten selbst kochen (sonst kocht GE beim Laden nach, Warnung "Mesh Cooking").
        let mut cooked = crate::cooking::CookStats::default();
        if let Some(shapes) = self.shapes.as_mut() {
            cooked = crate::cooking::cook_missing(&self.doc, self.graph.scene, shapes);
            if cooked.total() > 0 {
                self.shapes_dirty = true;
            }
        }
        let current = self.shapes_file_ref();
        let new_shapes = current.is_none() && self.shapes.as_ref().is_some_and(|s| !s.entities.is_empty());
        let separate_copy = renamed && current.is_some() && self.shapes.is_some();
        let mut shape_link = None;
        if new_shapes || separate_copy {
            let el = self.doc.find(self.doc.root(), "Shapes").ok_or_else(|| SceneError::Invalid(t!("i3d without <Shapes>").into()))?;
            let name = format!("{}.shapes", target.file_name().unwrap_or_default().to_string_lossy());
            shape_link = Some((el, name));
        }
        // shapes target
        let mut shapes_plan: Option<(PathBuf, bool)> = None; // (target, encode)
        if let Some(r) = shape_link.as_ref().map(|(_, name)| name.clone()).or(current) {
            let shapes_target = self.paths.resolve(&new_base, &r);
            let same = self.shapes_source.as_deref().is_some_and(|s| same_file(s, &shapes_target));
            if self.shapes_dirty && self.shapes.is_some() {
                shapes_plan = Some((shapes_target, true));
            } else if !same && self.shapes_source.as_deref().is_some_and(Path::exists) {
                shapes_plan = Some((shapes_target, false));
            }
        }
        if let Some((p, _)) = &shapes_plan {
            if self.paths.is_protected(p) {
                return Err(SceneError::ProtectedPath(p.clone()));
            }
        }
        let animation = self.animation_save_plan(&target, renamed)?;
        // Data Planes zuerst (prüft den Schreibschutz aller Ziele, bevor etwas geschrieben wird).
        let raster_plan = self.raster_save_plan(&new_base)?;
        let planes_written = self.save_planes(&new_base)?;
        let rasters_written = self.save_rasters(raster_plan)?;
        if let Some((t, r)) = opts.persp {
            self.set_persp_camera(t, r)?;
        }
        if opts.stamp {
            crate::program::stamp(&mut self.doc);
        }
        // encode first, then write
        // Storage paths are not user edits. Keep the original link until both writes succeed.
        let links: Vec<(NodeId, &str, String)> = shape_link
            .into_iter()
            .map(|(el, name)| (el, "externalShapesFile", name))
            .chain(animation.link.into_iter().map(|(el, name)| (el, "externalAnimFile", name)))
            .collect();
        let old: Vec<_> = links.iter().map(|(el, ..)| (*el, self.doc.raw_node(*el))).collect();
        for (el, attr, name) in &links {
            self.doc.set(*el, attr, name);
        }
        let result = self.doc.to_bytes();
        for (el, raw) in old {
            self.doc.restore_raw_node(el, raw);
        }
        let bytes = result.map_err(|e| SceneError::Invalid(format!("encoding: {e}")))?;
        let shapes_bytes = match &shapes_plan {
            Some((_, true)) => Some(
                self.shapes
                    .as_ref()
                    .expect("checked")
                    .to_bytes()
                    .map_err(|e| SceneError::Shapes { path: shapes_plan.as_ref().unwrap().0.clone(), source: e })?,
            ),
            _ => None,
        };
        // Vor der i3d, damit deren Verweis nie ins Leere zeigt
        if let Some((to, bytes)) = &animation.write {
            write_atomic(to, bytes)?;
        }
        write_atomic(&target, &bytes)?;
        let mut report = SaveReport { i3d: target.clone(), planes: planes_written, rasters: rasters_written, cooked, ..Default::default() };
        if let Some((p, encode)) = shapes_plan {
            if encode {
                write_atomic(&p, shapes_bytes.as_deref().expect("encoded"))?;
            } else {
                let src = self.shapes_source.clone().expect("checked");
                std::fs::copy(&src, &p).map_err(|e| io_err(&p, e))?;
            }
            report.shapes_encoded = encode;
            report.shapes = Some(p.clone());
            self.shapes_source = Some(p);
            self.shapes_dirty = false;
            self.shapes_untracked = false;
            if encode {
                if let Some(s) = &self.shapes {
                    self.shapes_index = s.id_index();
                }
            }
        } else if let Some(r) = self.shapes_file_ref() {
            self.shapes_source = Some(self.paths.resolve(&new_base, &r));
        }
        report.animation = animation.write.map(|(to, _)| to);
        self.animation.mark_saved();
        for (el, attr, name) in links {
            self.doc.set(el, attr, &name);
        }
        for f in &self.tables.files {
            let rel = !f.filename.starts_with("$data") && !Path::new(&f.filename).is_absolute();
            if rel && !new_base.join(&f.filename).exists() {
                report.missing_relative_files.push(f.filename.clone());
            }
        }
        if let Some(name) = self.animation_file_missing(&new_base) {
            report.missing_relative_files.push(name);
        }
        let moved = self.i3d_path.as_deref().is_none_or(|p| !same_file(p, &target));
        if !moved {
            report.deleted_weights = self.delete_removed_weight_files();
            report.deleted_weights.extend(self.delete_removed_foliage_files());
        }
        self.i3d_path = Some(target);
        if moved {
            self.rebuild_tables();
        }
        self.rasters.saved_weight_files = Some(self.weight_paths());
        self.mark_foliage_files_saved();
        self.mark_rasters_saved();
        self.history.saved_id = self.history.top_id();
        self.camera_moved = false;
        Ok(report)
    }
}

/// New attribute texts of one node for a transform (`None` = stays as it is) and the pose they result in.
struct PoseEdit {
    values: [Option<String>; 3],
    local: Mat4,
    visible: bool,
}

const POSE_ATTRS: [&str; 3] = ["translation", "rotation", "scale"];

impl PoseEdit {
    /// `translation`/`rotation`/`scale` only where the parsed value differs; absent default values stay absent.
    fn new(d: &Document, n: NodeId, t: &Transform) -> PoseEdit {
        let mut current = [None; 3];
        let mut visible = true;
        for (k, v) in d.attrs(n) {
            match POSE_ATTRS.iter().position(|a| *a == k) {
                Some(i) => current[i] = Some(v),
                None if k == "visibility" => visible = v != "false",
                None => {}
            }
        }
        let wanted = [t.translation, t.rotation_deg, t.scale];
        let defaults = [Vec3::ZERO, Vec3::ZERO, Vec3::ONE];
        let mut result = defaults;
        let values = std::array::from_fn(|i| {
            let (v, default) = (wanted[i], defaults[i]);
            let old = current[i].map_or(default, |c| parse_vec3(c, default));
            result[i] = old;
            if old == v || (i == 2 && d.tag(n) == "Camera") {
                return None;
            }
            // keep the text of unchanged components
            let mut parts = current[i].unwrap_or_default().split_ascii_whitespace();
            let mut text = String::with_capacity(36);
            for k in 0..3 {
                if k > 0 {
                    text.push(' ');
                }
                match parts.next() {
                    Some(p) if old[k] == v[k] => text.push_str(p),
                    _ => text.push_str(&fmt_g(v[k])),
                }
            }
            result[i] = parse_vec3(&text, default);
            Some(text)
        });
        let [translation, rotation_deg, scale] = result;
        PoseEdit { values, local: Transform { translation, rotation_deg, scale }.matrix(), visible }
    }

    fn write(&self, d: &mut Document, n: NodeId) {
        for (name, value) in POSE_ATTRS.iter().zip(&self.values) {
            if let Some(v) = value {
                d.set(n, name, v);
            }
        }
    }
}

/// Append detached elements to their parents, one pass per parent.
fn append_all(d: &mut Document, children: Vec<(NodeId, NodeId)>) -> Result<()> {
    let mut blocks: Vec<(NodeId, Vec<NodeId>)> = Vec::new();
    let mut block_of = HashMap::new();
    for (parent, child) in children {
        let i = *block_of.entry(parent).or_insert_with(|| {
            blocks.push((parent, Vec::new()));
            blocks.len() - 1
        });
        blocks[i].1.push(child);
    }
    for (parent, children) in blocks {
        let end = d.children(parent).count();
        d.insert_children(parent, end, &children)?;
    }
    Ok(())
}

/// Parsing and formatting dominate when dragging many nodes, hence in parallel.
fn pose_edits(d: &Document, nodes: &[(NodeId, Transform)]) -> Vec<PoseEdit> {
    nodes.par_iter().with_min_len(128).map(|(n, t)| PoseEdit::new(d, *n, t)).collect()
}

/// Write one transform outside of [`Command::SetTransforms`].
fn write_transform(d: &mut Document, n: NodeId, t: &Transform) {
    PoseEdit::new(d, n, t).write(d, n);
}

/// Mod- oder Map-XML lesen (Kodierung bleibt für [`save_xml`] erhalten).
pub(crate) fn load_xml(path: &Path) -> Result<Document> {
    let bytes = std::fs::read(path).map_err(|e| SceneError::Io { path: path.to_path_buf(), source: e })?;
    Document::from_xml_bytes(&bytes).map_err(|e| SceneError::Invalid(format!("{}: {e}", path.display())))
}

/// XML schreiben, nicht in geschützte Ordner.
pub(crate) fn save_xml(doc: &Document, path: &Path, paths: &PathConfig) -> Result<()> {
    if paths.is_protected(path) {
        return Err(SceneError::ProtectedPath(path.to_path_buf()));
    }
    let bytes = doc.to_bytes().map_err(|e| SceneError::Invalid(format!("{}: {e}", path.display())))?;
    write_atomic(path, &bytes)
}

/// See [`MapDocument::file_ref`].
struct FileRef {
    id: u32,
    /// `<Files>` and file name of a new entry.
    create: Option<(NodeId, String)>,
}

impl FileRef {
    fn is_new(&self) -> bool {
        self.create.is_some()
    }

    /// Creates the element if necessary and returns the `fileId`.
    fn write(&self, d: &mut Document) -> Result<u32> {
        if let Some((files, name)) = &self.create {
            let f = d.create_element_with("File", &[("fileId", &self.id.to_string()), ("filename", name)]);
            d.append_child(*files, f)?;
        }
        Ok(self.id)
    }
}

/// Writes via a temporary file next to `path`, so that a failure never leaves a half-written file. Creates the folder.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| io_err(dir, e))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp-save");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes).map_err(|e| io_err(&tmp, e))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io_err(path, e)
    })
}
