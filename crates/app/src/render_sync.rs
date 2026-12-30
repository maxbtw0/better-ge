//! Brücke Dokument → Renderer, ohne GPU (testbar).
//!
//! - [`build_geometry`]: alle Meshes der `.i3d.shapes` in einen [`GeometryBatch`] (ein Bereich pro Subset)
//!   + [`MeshTable`] (shapeId → MeshIds).
//! - [`RenderSync::extract`]: Shape-Nodes → [`SceneInstance`]s (Slot = Index), inkl. Farbe aus dem Material,
//!   eigener `clipDistance` (nicht vererbt, GE-Test T6) und LOD-Bereich aus `lodDistance` der Eltern-TransformGroup.
//!   [`RenderSync::extract_with`] ergänzt die Inhalte der ReferenceNodes (siehe [`crate::references`]): ihre Slots
//!   gehören dem ReferenceNode (Picking/Auswahl), Weltmatrix = ReferenceNode · Vorlage.
//! - [`RenderSync::update`]: inkrementelle Updates nach [`scene::ChangeSet`]. Nur betroffene Knoten bekommen neue Slots.
//! - [`RenderSync::sync_selection`]: Hervorhebung der Auswahl (ausgewählte Nodes samt Teilbaum).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use rayon::prelude::*;
use render::glam::{Mat4, Vec3, Vec4};
use render::{world_sphere, GeometryBatch, LodRange, MeshId, MeshPart, SceneInstance};
use scene::environment::{hides_node, ConditionMasks, DEFAULT_CONDITIONS};
use scene::{ChangeSet, MapDocument, NodeId, NodeKind};

use crate::references::RefLibrary;

/// Standardfarbe ohne `diffuseColor` (linear).
pub const DEFAULT_COLOR: Vec4 = Vec4::new(0.3, 0.3, 0.29, 1.0);

/// Meshes einer shapeId.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeMeshes {
    pub attributes: crate::vertex_check::Attributes,
    /// Ein Eintrag pro Subset (`None` = ungültiges Subset, wird nicht gezeichnet).
    pub parts: Vec<Option<MeshId>>,
    /// Lokale Bounding-Sphere des ganzen Meshes.
    pub sphere: Vec4,
    /// Merged Mesh: Teile pro (Subset, Bone) statt `parts` (dort dann `None`).
    pub merged: Option<Arc<MergedShape>>,
    /// Gewichteter Skin / Single Blend im Shape-Raum: Daten fürs CPU-Skinning.
    pub skin: Option<Arc<crate::skinning::SkinSource>>,
}

/// Merged Mesh (Options `SKIN | SINGLE_BLEND | NO_BIND_POSE`): Jeder Vertex liegt im lokalen Raum seines Bones
/// (ein Bone-Index pro Vertex → `skinBindNodeIds`, Eintrag 0 = Shape selbst) [verifiziert an jaguar990TT, Lage
/// der Teile]. Die Dreiecke sind nach (Subset, Bone) sortiert, jedes Teil wird mit der Weltmatrix seines Bones
/// gezeichnet. Single-Blend ohne `NO_BIND_POSE` (z. B. Schuppentüren in mapEU) liegt im Shape-Raum und bleibt ein
/// gewöhnliches Mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct MergedShape {
    /// Umsortierte Indizes, absolut (bezogen auf das ganze Mesh), für Picking.
    pub indices: Arc<Vec<u32>>,
    pub parts: Vec<MergedPart>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MergedPart {
    pub subset: u32,
    /// Index in `skinBindNodeIds`.
    pub bone: u32,
    /// Bereich in [`MergedShape::indices`].
    pub first_index: u32,
    pub index_count: u32,
    pub mesh: Option<MeshId>,
    /// Bone-lokale Bounding-Sphere des Teils.
    pub sphere: Vec4,
}

/// Sortiert die Dreiecke jedes Subsets (`ranges`: Indexbereich + Vertex-Basis) nach dem Bone ihres ersten Vertex.
/// Rückgabe: absolute Indizes und Teile (ohne MeshIds).
fn merged_layout(mesh: &shapes::Mesh, indices: &[u32], ranges: &[MeshPart]) -> (Vec<u32>, Vec<MergedPart>) {
    let Some(shapes::Skin::SingleBlend(bones)) = &mesh.skin else { return (Vec::new(), Vec::new()) };
    let mut out = Vec::with_capacity(indices.len());
    let mut parts = Vec::new();
    for (subset, r) in ranges.iter().enumerate() {
        let Some(slice) = indices.get(r.first_index as usize..(r.first_index + r.index_count) as usize) else { continue };
        let mut by_bone: BTreeMap<u8, Vec<u32>> = BTreeMap::new();
        for t in slice.chunks_exact(3) {
            let abs = [t[0], t[1], t[2]].map(|i| i + r.base_vertex);
            // [H] alle drei Vertices eines Dreiecks gehören zum selben Bone (Merge Groups trennen ganze Objekte)
            let bone = bones.get(abs[0] as usize).copied().unwrap_or(0);
            by_bone.entry(bone).or_default().extend_from_slice(&abs);
        }
        for (bone, idx) in by_bone {
            let pos: Vec<[f32; 3]> = idx.iter().filter_map(|&i| mesh.positions.get(i as usize).copied()).collect();
            parts.push(MergedPart {
                subset: subset as u32,
                bone: bone as u32,
                first_index: out.len() as u32,
                index_count: idx.len() as u32,
                mesh: None,
                sphere: render::geometry::bounding_sphere(&pos),
            });
            out.extend_from_slice(&idx);
        }
    }
    (out, parts)
}

#[derive(Clone, Debug, Default)]
pub struct MeshTable {
    pub shapes: HashMap<u32, ShapeMeshes>,
    /// CV-Raster der hochgeladenen Spline-Oberflächen. Bei gleichem Raster bleiben die Dreiecke gleich.
    pub surface_grids: HashMap<u32, (usize, usize)>,
    /// Statistik der Subset-Indexierung: Indizes absolut (bezogen auf das ganze Mesh) bzw. relativ zu
    /// `firstVertex`.
    pub subsets_absolute: usize,
    pub subsets_relative: usize,
}

/// Lädt alle Mesh-Entities (Typ 1/4/5) in einen Batch. Splines/NavMeshes werden (noch) nicht gezeichnet.
pub fn build_geometry(map: &MapDocument) -> (GeometryBatch, MeshTable) {
    let mut batch = GeometryBatch::default();
    let mut table = MeshTable::default();
    let meshes = || map.shapes().into_iter().flat_map(|s| s.meshes()).chain(map.surface_meshes());
    batch.vertices.reserve_exact(meshes().map(|m| m.positions.len()).sum());
    batch.indices.reserve_exact(meshes().map(|m| m.indices.len()).sum());
    for mesh in meshes() {
        push_mesh(&mut batch, &mut table, mesh);
    }
    table.surface_grids = map.surface_grids().collect();
    (batch, table)
}

/// shapeIds neuer Shape-Nodes, deren Mesh erst nach dem Laden entstanden ist (Menü „Erstellen“) und noch nicht in
/// der Tabelle steht.
pub fn missing_meshes(map: &MapDocument, table: &MeshTable, added: &[NodeId]) -> Vec<u32> {
    let mut ids: Vec<u32> = added
        .iter()
        .filter(|&&n| map.is_node(n) && map.kind(n) == NodeKind::Shape)
        .filter_map(|&n| map.shape_id(n))
        .filter(|id| !table.shapes.contains_key(id))
        .filter(|&id| map.shape_entity(id).is_some_and(|e| e.as_mesh().is_some()))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// shapeIds aus [`scene::ChangeSet::meshes_changed`], deren Entity (noch) ein Mesh ist – sie werden neu hochgeladen.
pub fn replaced_meshes(map: &MapDocument, changed: &[u32]) -> Vec<u32> {
    changed.iter().copied().filter(|&id| map.shape_entity(id).is_some_and(|e| e.as_mesh().is_some())).collect()
}

/// Nur die Meshes `ids` als eigener Batch (MeshIds ab 0), zum Anhängen an die Geometrie-Arena.
pub fn build_geometry_for(map: &MapDocument, ids: &[u32]) -> (GeometryBatch, MeshTable) {
    let mut batch = GeometryBatch::default();
    let mut table = MeshTable::default();
    for mesh in ids.iter().filter_map(|&id| map.shape_entity(id)?.as_mesh()) {
        push_mesh(&mut batch, &mut table, mesh);
    }
    table.surface_grids = map.surface_grids().filter(|g| ids.contains(&g.0)).collect();
    (batch, table)
}

/// Spline-Oberfläche, deren CVs sich bei gleichem Raster geändert haben: Beim Ziehen werden ihre Vertices
/// überschrieben, sonst wüchse die Geometrie-Arena mit jedem Bild.
pub struct SurfaceUpdate {
    pub part: MeshId,
    pub vertices: Vec<render::Vertex>,
    pub sphere: Vec4,
}

pub fn surface_update(map: &MapDocument, table: &MeshTable, id: u32) -> Option<SurfaceUpdate> {
    let old = table.shapes.get(&id)?;
    let &[Some(part)] = old.parts.as_slice() else { return None };
    let (batch, new) = build_geometry_for(map, &[id]);
    let grid = new.surface_grids.get(&id)?;
    (table.surface_grids.get(&id) == Some(grid)).then(|| SurfaceUpdate { part, vertices: batch.vertices, sphere: new.shapes[&id].sphere })
}

impl MeshTable {
    /// Übernimmt die Einträge eines an die Arena angehängten Batches (seine MeshIds beginnen dort bei `base`).
    pub fn merge_appended(&mut self, other: MeshTable, base: u32) {
        self.surface_grids.retain(|id, _| !other.shapes.contains_key(id));
        self.surface_grids.extend(other.surface_grids);
        for (id, mut s) in other.shapes {
            for p in s.parts.iter_mut().flatten() {
                p.0 += base;
            }
            if let Some(m) = &mut s.merged {
                for id in Arc::make_mut(m).parts.iter_mut().filter_map(|p| p.mesh.as_mut()) {
                    id.0 += base;
                }
            }
            self.shapes.insert(id, s);
        }
    }
}

fn push_mesh(batch: &mut GeometryBatch, table: &mut MeshTable, mesh: &shapes::Mesh) {
    {
        let indices = mesh.indices_u32();
        let mut parts = Vec::new();
        if mesh.subsets.is_empty() {
            parts.push(MeshPart { first_index: 0, index_count: indices.len() as u32, base_vertex: 0 });
        }
        for (s, base_vertex) in mesh.subsets.iter().zip(mesh.subset_bases()) {
            table.subsets_absolute += usize::from(s.first_vertex > 0 && base_vertex == 0);
            table.subsets_relative += usize::from(base_vertex > 0);
            parts.push(MeshPart { first_index: s.first_index, index_count: s.num_indices, base_vertex });
        }
        let first = batch.vertices.len();
        let gpu_parts = parts.clone();
        let merged = mesh.is_bone_local().then(|| merged_layout(mesh, &indices, &parts));
        let ids = match &merged {
            None => batch.push_mesh(&mesh.positions, mesh.normals.as_deref(), mesh.uvs[0].as_deref(), mesh.tangents.as_deref(), &indices, &parts),
            Some((idx, mparts)) => {
                let gpu: Vec<MeshPart> = mparts.iter().map(|p| MeshPart { first_index: p.first_index, index_count: p.index_count, base_vertex: 0 }).collect();
                batch.push_mesh(&mesh.positions, mesh.normals.as_deref(), mesh.uvs[0].as_deref(), mesh.tangents.as_deref(), idx, &gpu)
            }
        };
        for (i, v) in batch.vertices[first..].iter_mut().enumerate() {
            if let Some(uv) = &mesh.uvs[1] { v.uv1 = render::geometry::gpu_uv(uv[i]); }
            for (k, set) in [&mesh.uvs[2], &mesh.uvs[3]].into_iter().enumerate() {
                if let Some(uv) = set {
                    let [u, w] = render::geometry::gpu_uv(uv[i]);
                    v.uv23[2 * k] = render::math::f16_bits(u);
                    v.uv23[2 * k + 1] = render::math::f16_bits(w);
                }
            }
            if let Some(g) = &mesh.generic { v.generic = g[i]; }
            if let Some(c) = &mesh.colors { v.color = c[i].map(|x| (x * 255.0).round() as u8); }
        }
        let sphere = render::geometry::bounding_sphere(&mesh.positions);
        let (parts, merged) = match merged {
            None => (ids, None),
            Some((idx, mut mparts)) => {
                for (p, id) in mparts.iter_mut().zip(ids) {
                    p.mesh = id;
                    if let Some(id) = id {
                        batch.meshes[id.0 as usize].sphere = p.sphere;
                    }
                }
                (vec![None; parts.len()], Some(Arc::new(MergedShape { indices: Arc::new(idx), parts: mparts })))
            }
        };
        let skin = crate::skinning::SkinSource::from_mesh(mesh, &batch.vertices[first..], &gpu_parts).map(Arc::new);
        table.shapes.insert(mesh.id, ShapeMeshes { attributes: crate::vertex_check::Attributes::from_mesh(mesh), parts, sphere, merged, skin });
    }
}

/// terrainDecal-Eigenschaften eines Slots (siehe `docs/format/i3d-scene.md`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecalInfo {
    /// `decalLayer` (Zeichenreihenfolge der Projektion, höhere oben) [H].
    pub layer: i32,
    /// `renderedInViewports` (Standard true). [H] false = Mesh im Viewport nicht zeichnen, nur die Projektion.
    pub rendered_in_viewports: bool,
    /// `nonRenderable`: Mesh nie zeichnen, nur die Projektion [GE, Nutzer].
    pub non_renderable: bool,
    /// Subset-Index im Mesh (Position in [`ShapeMeshes::parts`]).
    pub subset: u32,
}

impl DecalInfo {
    /// Liest die Decal-Attribute eines Shape-Nodes (`None` ohne `terrainDecal="true"`).
    pub fn read(map: &MapDocument, n: NodeId, subset: u32) -> Option<DecalInfo> {
        (map.attr(n, "terrainDecal").as_deref() == Some("true")).then(|| DecalInfo {
            layer: map.attr(n, "decalLayer").and_then(|v| v.trim().parse().ok()).unwrap_or(0),
            rendered_in_viewports: map.attr(n, "renderedInViewports").as_deref() != Some("false"),
            non_renderable: map.attr(n, "nonRenderable").as_deref() == Some("true"),
            subset,
        })
    }

    /// Mesh-Darstellung ausblenden? `projected`: Projektion aufs Terrain aktiv; `hide_not_in_viewports`:
    /// `renderedInViewports="false"` beachten (Menü, [H]).
    pub fn hide_mesh(&self, projected: bool, hide_not_in_viewports: bool) -> bool {
        self.non_renderable || (projected && hide_not_in_viewports && !self.rendered_in_viewports)
    }
}

/// Snapshot der Attribute, die die Extraktion beeinflussen (für die Entscheidung Update vs. Neuaufbau).
#[derive(Clone, Debug, PartialEq)]
struct NodeSig {
    shape_id: Option<String>,
    material_ids: Option<String>,
    non_renderable: Option<String>,
    terrain_decal: Option<String>,
    decal_layer: Option<String>,
    rendered_in_viewports: Option<String>,
    casts_shadows: Option<String>,
    receive_shadows: Option<String>,
    object_mask: Option<String>,
    clip: Option<String>,
    lod: Option<String>,
    reference: Option<String>,
    skin: Option<String>,
    water_mirror_group: bool,
    masks: ConditionMasks,
}

impl NodeSig {
    fn read(map: &MapDocument, n: NodeId) -> NodeSig {
        let d = map.document();
        let g = |k: &str| d.get_raw(n, k).map(str::to_string);
        NodeSig {
            shape_id: g("shapeId"),
            material_ids: g("materialIds"),
            non_renderable: g("nonRenderable"),
            terrain_decal: g("terrainDecal"),
            decal_layer: g("decalLayer"),
            rendered_in_viewports: g("renderedInViewports"),
            casts_shadows: g("castsShadows"),
            receive_shadows: g("receiveShadows"),
            object_mask: g("objectMask"),
            clip: g("clipDistance"),
            lod: g("lodDistance"),
            reference: g("referenceId"),
            skin: g("skinBindNodeIds"),
            water_mirror_group: is_water_mirror_group(map, n),
            masks: own_masks(map, n),
        }
    }

    fn is_empty(&self) -> bool {
        self.shape_id.is_none() && self.clip.is_none() && self.lod.is_none() && self.reference.is_none() && !self.water_mirror_group && self.masks.is_empty()
    }
}

/// Wirkung der Sichtbarkeitsmasken einer Node und ihrer übergeordneten Gruppen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Condition {
    #[default]
    Met,
    /// Nur der Shader schaltet ab (Nachtbeleuchtung am Tag).
    Off,
    /// Nicht sichtbar (Schneehaufen im Sommer).
    Hidden,
}

fn own_masks(map: &MapDocument, n: NodeId) -> ConditionMasks {
    let mask = |k: &str| map.document().get_raw(n, k).and_then(scene::attributes::parse_hex).unwrap_or(0);
    ConditionMasks { required: mask("weatherRequiredMask"), prevent: mask("weatherPreventMask") }
}

/// `conditions`: Bits der Umgebungsvorschau. Ohne sie gilt wie in der Tag-Vorschau des GIANTS Editors ein sonniger
/// Sommertag, und nur der Shader reagiert.
fn own_condition(map: &MapDocument, n: NodeId, conditions: Option<u32>) -> Condition {
    let m = own_masks(map, n);
    match conditions {
        None if m.required & !DEFAULT_CONDITIONS != 0 || m.prevent & DEFAULT_CONDITIONS != 0 => Condition::Off,
        Some(c) if hides_node(m.failing(c)) => Condition::Hidden,
        Some(c) if m.failing(c) != 0 => Condition::Off,
        _ => Condition::Met,
    }
}

/// Schärfste Bedingung der Node und ihrer übergeordneten Gruppen.
pub fn condition(map: &MapDocument, n: NodeId, conditions: Option<u32>) -> Condition {
    std::iter::successors(Some(n), |&n| map.parent(n)).map(|n| own_condition(map, n, conditions)).max().unwrap_or_default()
}

fn is_water_mirror_group(map: &MapDocument, n: NodeId) -> bool {
    map.document().get(n, "name").is_some_and(|name| name == "waterInMirror")
}

/// Platz des ersten Materials der Referenzdateien in der Materialtabelle des Renderers. Davor liegen das Standardmaterial
/// (0) und die Materialien der Map mit Reserve, damit ein neues Material nicht alle Referenzen verschiebt.
pub fn reference_material_base(map: &MapDocument) -> u32 {
    (map.materials().len() as u32 + 1).next_multiple_of(256)
}

/// Materialien der Map: materialId → (Position, Impostor-Shader), beides steht in den Instanzen.
fn material_places(map: &MapDocument) -> HashMap<u32, (usize, bool)> {
    let ids = map.materials().iter().map(|m| m.material_id);
    ids.filter_map(|id| Some((id, (map.material_position(id)?, is_billboard_material(map, id))))).collect()
}

/// LOD-Zugehörigkeit: (LOD-Gruppe, min, max).
type LodSlot = Option<(NodeId, f32, f32)>;

/// Entfernungen einer LOD-Gruppe (`lodDistance`) als Bereiche ihrer Kinder.
fn lod_ranges(distances: &str) -> Vec<(f32, f32)> {
    let min: Vec<f32> = distances.split_ascii_whitespace().filter_map(|v| v.parse().ok()).collect();
    (0..min.len()).map(|i| (min[i], min.get(i + 1).copied().unwrap_or(f32::INFINITY))).collect()
}

/// Was die übergeordneten Gruppen zur Extraktion eines Knotens beitragen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Context {
    lod: LodSlot,
    condition: Condition,
    /// Liegt direkt in einer `waterInMirror`-Gruppe.
    mirror: bool,
}

impl Context {
    fn of(map: &MapDocument, n: NodeId, conditions: Option<u32>) -> Context {
        let mut lod = None;
        let mut child = n;
        while let Some(group) = map.parent(child).filter(|_| lod.is_none()) {
            if let Some(d) = map.document().get_raw(group, "lodDistance") {
                let level = map.children(group).iter().position(|&c| c == child);
                lod = level.and_then(|i| lod_ranges(d).get(i).map(|&(min, max)| (group, min, max)));
            }
            child = group;
        }
        Context { lod, condition: condition(map, n, conditions), mirror: map.parent(n).is_some_and(|p| is_water_mirror_group(map, p)) }
    }
}

/// Nachschlagetabellen, die mehrere extrahierte Knoten gemeinsam nutzen.
struct Lookup<'a> {
    map: &'a MapDocument,
    table: &'a MeshTable,
    refs: Option<&'a RefLibrary>,
    overrides: HashMap<(u32, u32), render::gsl::Overrides>,
    bones: HashMap<NodeId, Vec<Option<NodeId>>>,
    conditions: Option<u32>,
}

impl<'a> Lookup<'a> {
    fn new(map: &'a MapDocument, table: &'a MeshTable, refs: Option<&'a RefLibrary>, nodes: &[NodeId]) -> Self {
        Self { map, table, refs, overrides: instance_overrides(map, nodes), bones: map.skin_bones(nodes), conditions: None }
    }
}

/// Führt `$f` für jede Liste mit einem Eintrag pro Slot aus, bei zwei `RenderSync` für deren gleiche Listen.
macro_rules! each_slot_list {
    (@one ($sync:expr, $list:ident => $f:expr) $($field:ident)*) => {{
        let s = &mut *$sync;
        $( { let $list = &mut s.$field; $f; } )*
    }};
    (@two ($sync:expr, $other:expr, $list:ident, $from:ident => $f:expr) $($field:ident)*) => {{
        let (s, o) = (&mut *$sync, &mut *$other);
        $( { let ($list, $from) = (&mut s.$field, &mut o.$field); $f; } )*
    }};
    (@fields $kind:ident $args:tt) => {
        each_slot_list!(@$kind $args instances spheres slot_node slot_shape slot_source slot_ref slot_local slot_sphere slot_bone slot_tris slot_lod slot_decal)
    };
    ($sync:expr, $list:ident => $f:expr) => { each_slot_list!(@fields one ($sync, $list => $f)) };
    ($sync:expr, $other:expr, $list:ident, $from:ident => $f:expr) => { each_slot_list!(@fields two ($sync, $other, $list, $from => $f)) };
}

/// `slot_shape` freigegebener Slots.
const DEAD: u32 = u32::MAX;
/// Ab so vielen freigegebenen Slots (und einem Viertel aller) wird neu extrahiert.
const MAX_DEAD: usize = 100_000;

/// Woher das LOD-Zentrum eines Slots kommt.
#[derive(Clone, Copy, Debug, PartialEq)]
enum SlotLod {
    None,
    /// LOD-Gruppe der Map (Zentrum = ihre Weltposition).
    Group(NodeId),
    /// LOD-Gruppe innerhalb einer Referenzdatei: Zentrum relativ zum ReferenceNode.
    Local(Vec3),
}

/// Abgeleitete Render-Instanzen eines Dokuments.
#[derive(Clone, Debug, Default)]
pub struct RenderSync {
    pub instances: Vec<SceneInstance>,
    /// Bounding-Sphere (Welt) pro Slot.
    pub spheres: Vec<Vec4>,
    pub pick_tree: crate::picking::PickTree,
    /// Node pro Slot (bei Referenz-Inhalten der ReferenceNode).
    pub slot_node: Vec<NodeId>,
    /// shapeId pro Slot (bei Referenz-Inhalten die shapeId in der Referenzdatei).
    pub slot_shape: Vec<u32>,
    pub slot_source: Vec<crate::vertex_check::Source>,
    /// Referenzdatei (Index in [`RefLibrary`]) pro Slot, `None` für Shapes der Map.
    pub slot_ref: Vec<Option<u32>>,
    /// Matrix relativ zum Node (Identität für Shapes; Vorlage für Referenz-Inhalte).
    pub slot_local: Vec<Mat4>,
    /// Lokale Bounding-Sphere des Meshes pro Slot.
    pub slot_sphere: Vec<Vec4>,
    /// Bone eines Merged-Mesh-Teils, dessen Weltmatrix den Slot bewegt (`None`: der Node selbst).
    pub slot_bone: Vec<Option<NodeId>>,
    /// Indexbereich eines Merged-Mesh-Teils in den umsortierten Indizes seines Shapes (Picking).
    pub slot_tris: Vec<Option<(u32, u32)>>,
    /// Umsortierte Indizes der Merged Meshes der Map (shapeId →, siehe [`MergedShape`]).
    pub merged_indices: HashMap<u32, Arc<Vec<u32>>>,
    /// Slots, die ein Bone bewegt.
    bone_slots: HashMap<NodeId, Vec<u32>>,
    /// Verformte Positionen (Shape-Raum) der Skin-Shapes, siehe [`crate::skinning`] – fürs Picking.
    pub skinned_positions: HashMap<NodeId, Arc<Vec<[f32; 3]>>>,
    slot_lod: Vec<SlotLod>,
    /// Aufbereitete Geometrie der terrainDecal-Shapes der Map (shapeId →), siehe [`crate::terrain_decals`].
    pub decal_meshes: HashMap<u32, Arc<crate::terrain_decals::DecalMesh>>,
    /// terrainDecal-Eigenschaften pro Slot.
    pub slot_decal: Vec<Option<DecalInfo>>,
    /// Slots eines Shape-Nodes (zusammenhängend).
    pub node_slots: HashMap<NodeId, (u32, u32)>,
    sigs: HashMap<NodeId, NodeSig>,
    /// Bits der Umgebungsvorschau, siehe [`Self::set_conditions`].
    conditions: Option<u32>,
    /// Umgebung der Knoten mit Slots beim Extrahieren.
    contexts: HashMap<NodeId, Context>,
    /// Knoten mit `skinBindNodeIds`.
    skins: HashSet<NodeId>,
    /// Kinder der LOD-Gruppen beim Extrahieren (ihre Reihenfolge bestimmt die Entfernungen).
    lod_children: HashMap<NodeId, Vec<NodeId>>,
    /// Pfade der `<Files>` beim Extrahieren.
    files: HashMap<u32, std::path::PathBuf>,
    /// Freigegebene Slots entfernter oder geänderter Knoten. Kommt derselbe Inhalt zurück (Rückgängig), wird der
    /// Bereich wieder benutzt.
    retired: HashMap<NodeId, (u32, u32)>,
    dead: usize,
    // Group by document file ID so repeated props only resolve their path once per batch.
    waiting: std::collections::BTreeMap<u32, Vec<NodeId>>,
    ready: std::collections::VecDeque<(NodeId, usize)>,
    queued_slots: usize,
    /// Hervorgehobene Nodes, sortiert. Maßgeblich sind `selected` und `highlight_hidden` ihrer Slots.
    highlighted: Vec<NodeId>,
    selection_snapshot: Option<Vec<(NodeId, bool)>>,
    /// TerrainTransformGroup (für Transform-/Sichtbarkeitsupdates).
    pub terrain: Option<NodeId>,
    /// [`material_places`] und [`reference_material_base`] beim Extrahieren.
    materials: HashMap<u32, (usize, bool)>,
    material_base: u32,
}

/// Ergebnis von [`RenderSync::apply_changes`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncUpdate {
    /// Alles neu extrahieren ([`RenderSync::extract`]) und hochladen.
    pub rebuild: bool,
    /// Geänderte Slots (Instanzdaten in `instances`).
    pub slots: Vec<u32>,
    /// Der erste Terrain-Knoten hat gewechselt (z. B. Import, Löschen, Undo).
    pub terrain_replaced: bool,
    /// Terrain-Weltmatrix/Sichtbarkeit geändert.
    pub terrain: Option<(Mat4, bool)>,
    /// Die Weltmatrix mindestens eines aufs Terrain projizierten Decals hat sich geändert.
    pub decal_geometry_changed: bool,
    /// Knoten, deren Slots neu angelegt wurden (neue Slots liegen am Ende von `instances`).
    pub extracted: Vec<NodeId>,
    /// Wiederverwendete Slots brauchen eine neue Prüfung ihrer Vertex-Attribute.
    pub recheck_vertices: bool,
}

fn parse_f32(s: Option<String>) -> Option<f32> {
    s.and_then(|v| v.trim().parse().ok())
}

/// Shader-Parameter pro Instanz (`<PerInstanceMaterialParameters>`) nach (nodeId, Subset). Ein gemeinsamer Index
/// verhindert einen linearen Durchlauf der Instanztabelle pro Subset. Nur Einträge von `nodes`.
fn instance_overrides(map: &MapDocument, nodes: &[NodeId]) -> HashMap<(u32, u32), render::gsl::Overrides> {
    let mut overrides = HashMap::<(u32, u32), render::gsl::Overrides>::new();
    let doc = map.document();
    if let Some(section) = doc.find(doc.root(), "PerInstanceMaterialParameters") {
        let wanted: Option<HashSet<u32>> = (nodes.len() < map.nodes().len()).then(|| nodes.iter().filter_map(|&n| map.node_id_attr(n)).collect());
        for entry in doc.children(section) {
            let Some(id) = doc.get_raw(entry, "nodeId").and_then(|v| v.parse().ok()) else { continue };
            if wanted.as_ref().is_some_and(|w| !w.contains(&id)) {
                continue;
            }
            for p in doc.children(entry).filter(|&p| doc.tag(p) == "CustomParameter") {
                let subset = doc.get_raw(p, "materialIndex").and_then(|v| v.parse().ok()).unwrap_or(0);
                if let (Some(name), Some(value)) = (doc.get(p, "name"), doc.get(p, "value")) {
                    overrides.entry((id, subset)).or_default().set(&name, &render::assets::shader_xml::parse_floats(&value));
                }
            }
        }
    }
    overrides
}

impl RenderSync {
    /// Nur die Shapes der Map (ohne Referenz-Inhalte).
    pub fn extract(map: &MapDocument, table: &MeshTable) -> RenderSync {
        Self::extract_with(map, table, None)
    }

    /// Shapes der Map und – falls `refs` gegeben – die geladenen Inhalte der ReferenceNodes.
    pub fn extract_with(map: &MapDocument, table: &MeshTable, refs: Option<&RefLibrary>) -> RenderSync {
        Self::extract_filtered(map, table, refs, |_| true)
    }

    /// Keep parent conditions and LOD ranges even if only a region is resident.
    pub(crate) fn extract_filtered(map: &MapDocument, table: &MeshTable, refs: Option<&RefLibrary>, include: impl Fn(NodeId) -> bool) -> RenderSync {
        let lookup = Lookup::new(map, table, refs, map.nodes());
        let mut rs = RenderSync {
            materials: material_places(map),
            material_base: reference_material_base(map),
            files: map.files().iter().map(|f| (f.file_id, f.path.clone())).collect(),
            terrain: map.terrain_node(),
            ..Default::default()
        };
        let nodes = map.nodes();
        let size = nodes.iter().map(|n| n.index() + 1).max().unwrap_or(0);
        let mut contexts = vec![Context::default(); size];
        let mut work = Vec::with_capacity(nodes.len());
        for &n in nodes {
            // `lod` ist bei Kindern einer LOD-Gruppe schon gesetzt, sonst gilt der Bereich der Eltern.
            let mut context = contexts[n.index()];
            context.condition = own_condition(map, n, None);
            if let Some(p) = map.parent(n) {
                context.lod = context.lod.or(contexts[p.index()].lod);
                context.condition = context.condition.max(contexts[p.index()].condition);
                context.mirror = is_water_mirror_group(map, p);
            }
            contexts[n.index()] = context;
            if let Some(d) = map.document().get_raw(n, "lodDistance") {
                for (c, (min, max)) in map.children(n).into_iter().zip(lod_ranges(d)) {
                    contexts[c.index()].lod = Some((n, min, max));
                }
            }
            if include(n) {
                work.push((n, context));
            }
        }
        rs.extract_nodes(&lookup, &work, &mut SyncUpdate::default());
        rs.pick_tree.refit(&rs.spheres, 0, rs.spheres.len());
        rs
    }

    /// Legt die Slots mehrerer Knoten an, bei vielen parallel in Blöcken. Das Ergebnis hängt nicht davon ab.
    fn extract_nodes(&mut self, lookup: &Lookup, nodes: &[(NodeId, Context)], up: &mut SyncUpdate) {
        const BLOCK: usize = 512;
        for batch in nodes.chunks(BLOCK * 64) {
            let extract = |nodes: &[(NodeId, Context)]| {
                let mut part = RenderSync::default();
                let count = |&(n, context): &(NodeId, Context)| {
                    let start = part.instances.len();
                    part.extract_node(lookup, n, context);
                    part.instances.len() - start
                };
                let counts: Vec<usize> = nodes.iter().map(count).collect();
                (part, counts)
            };
            let parts: Vec<_> = batch.par_chunks(BLOCK).map(extract).collect();
            for ((mut part, counts), nodes) in parts.into_iter().zip(batch.chunks(BLOCK)) {
                let mut start = self.instances.len();
                let mut end = start;
                each_slot_list!(self, &mut part, list, from => list.append(from));
                self.sigs.extend(part.sigs);
                self.contexts.extend(part.contexts);
                self.skins.extend(part.skins);
                self.lod_children.extend(part.lod_children);
                self.merged_indices.extend(part.merged_indices);
                for (file, nodes) in part.waiting {
                    self.waiting.entry(file).or_default().extend(nodes);
                }
                for (&(n, _), count) in nodes.iter().zip(counts) {
                    self.place(n, start, count, &mut end, up);
                    start += count;
                }
                each_slot_list!(self, list => list.truncate(end));
            }
        }
    }

    /// Hängt die Slots eines Knotens an und merkt sich, wovon sie abhängen. Danach [`Self::place`] aufrufen.
    fn extract_node(&mut self, lookup: &Lookup, n: NodeId, context: Context) {
        self.extract_own(lookup, n, context);
        // Bauteile der Config-Preview
        if let Some((lib, parts)) = lookup.refs.and_then(|lib| Some((lib, lib.attached(n)?))) {
            self.contexts.insert(n, context);
            self.conditions = lookup.conditions;
            for (file, local) in parts {
                self.push_reference(lookup.map, lib, n, *file, local);
            }
        }
    }

    fn extract_own(&mut self, lookup: &Lookup, n: NodeId, context: Context) {
        let map = lookup.map;
        let sig = NodeSig::read(map, n);
        if sig.lod.is_some() {
            self.lod_children.insert(n, map.children(n));
        }
        if sig.skin.is_some() {
            self.skins.insert(n);
        }
        if !sig.is_empty() {
            self.sigs.insert(n, sig);
        }
        match map.kind(n) {
            NodeKind::Shape => {}
            NodeKind::ReferenceNode => {
                self.contexts.insert(n, context);
                self.conditions = lookup.conditions;
                let file = lookup.refs.and_then(|lib| lib.node_file(map, n));
                // Solange noch Dateien laden, kann der Inhalt wachsen (siehe `queue_references`).
                if file.is_none() || lookup.refs.is_none_or(|lib| lib.pending() != 0) {
                    if let Some(entry) = map.reference_file(n) {
                        self.waiting.entry(entry.file_id).or_default().push(n);
                    }
                }
                if let (Some(lib), Some(file)) = (lookup.refs, file) {
                    self.push_reference(map, lib, n, file, &Mat4::IDENTITY);
                }
                return;
            }
            _ => return,
        }
        self.contexts.insert(n, context);
        let Some(inst) = map.render_instance(n) else { return };
        // nonRenderable-Meshes bleiben für Auswahl und (bei Decals) Projektion verfügbar.
        let is_decal = map.attr(n, "terrainDecal").as_deref() == Some("true");
        // Die abgesenkten Wasserflächen der Basegame-Spiegel sind in der Hauptkamera doppelte Geometrie.
        let mirror_water = context.mirror && map.attr(n, "objectMask").as_deref().and_then(scene::attributes::parse_hex) == Some(0x8000);
        let Some(meshes) = lookup.table.shapes.get(&inst.shape_id) else { return };
        let visible = map.is_visible(n);
        // (Subset, Mesh, Weltmatrix, lokale Sphere, sichtbar, Bone, Indexbereich)
        let mut items: Vec<(usize, MeshId, Mat4, Vec4, bool, Option<NodeId>, Option<(u32, u32)>)> = Vec::new();
        if let Some(merged) = &meshes.merged {
            let bones = lookup.bones.get(&n).map_or(&[][..], |b| b);
            self.merged_indices.insert(inst.shape_id, merged.indices.clone());
            for p in &merged.parts {
                let Some(mesh) = p.mesh else { continue };
                // Ohne auflösbaren Bone bleibt das Teil am Shape [H].
                let bone = bones.get(p.bone as usize).copied().flatten().filter(|&b| b != n);
                let model = bone.and_then(|b| map.world_matrix(b)).unwrap_or(inst.world);
                let vis = visible && bone.is_none_or(|b| map.is_visible(b));
                items.push((p.subset as usize, mesh, model, p.sphere, vis, bone, Some((p.first_index, p.index_count))));
            }
        } else {
            for (i, part) in meshes.parts.iter().enumerate() {
                let Some(mesh) = part else { continue };
                items.push((i, *mesh, inst.world, meshes.sphere, visible, None, None));
            }
        }
        let node_id = map.node_id_attr(n);
        // [GE, T6] nur die eigene clipDistance zählt, keine Vererbung von TransformGroups
        let clip_distance = parse_f32(map.attr(n, "clipDistance")).filter(|&c| c > 0.0).unwrap_or(f32::INFINITY);
        let lod = context.lod.map(|(g, min, max)| LodRange { center: group_center(map, g), min, max });
        for (i, mesh, model, sphere, visible, bone, tris) in items {
            let mat = inst.material_ids.get(i).or(inst.material_ids.last()).copied();
            let color = mat
                .and_then(|m| map.material(m))
                .and_then(|m| m.diffuse_color)
                .map_or(DEFAULT_COLOR, |c| Vec4::new(c[0], c[1], c[2], 1.0));
            let mut si = SceneInstance::new(mesh, model);
            si.color = color;
            si.overrides = node_id.and_then(|id| lookup.overrides.get(&(id, i as u32))).copied().unwrap_or_default();
            if context.condition != Condition::Met {
                si.overrides.fail_condition();
            }
            // Renderer-Material: Position in map.materials() + 1 (0 = Standardmaterial)
            si.material = mat.and_then(|m| map.material_position(m)).map_or(0, |p| p as u32 + 1);
            si.clip_distance = clip_distance;
            si.visible = visible && context.condition != Condition::Hidden;
            si.billboard = mat.is_some_and(|m| is_billboard_material(map, m));
            si.double_sided = inst.double_sided || si.billboard;
            si.lod = lod;
            si.hide_mesh = inst.non_renderable || mirror_water;
            si.casts_shadows = inst.casts_shadows;
            si.receive_shadows = inst.receive_shadows;
            si.shadow_only = !is_decal && inst.is_shadow_proxy();
            self.instances.push(si);
            self.slot_decal.push(if is_decal && !mirror_water { DecalInfo::read(map, n, i as u32) } else { None });
            self.spheres.push(world_sphere(&model, sphere));
            self.slot_node.push(n);
            self.slot_shape.push(inst.shape_id);
            self.slot_source.push(crate::vertex_check::Source { node: n, attributes: meshes.attributes });
            self.slot_ref.push(None);
            self.slot_local.push(Mat4::IDENTITY);
            self.slot_sphere.push(sphere);
            self.slot_bone.push(bone);
            self.slot_tris.push(tris);
            self.slot_lod.push(context.lod.map_or(SlotLod::None, |l| SlotLod::Group(l.0)));
        }
    }

    /// Ordnet die `count` Slots ab `start` dem Knoten zu. Passen sie in seinen freigegebenen Bereich, ziehen sie dorthin,
    /// sonst rücken sie nach `end` auf. Ab `end` bleibt am Schluss nur Abfall.
    fn place(&mut self, n: NodeId, start: usize, count: usize, end: &mut usize, up: &mut SyncUpdate) {
        let mut first = *end;
        if let Some((old, old_count)) = self.retired.remove(&n) {
            let old = old as usize;
            if count == old_count as usize && (0..count).all(|i| self.instances[old + i].mesh == self.instances[start + i].mesh) {
                for i in 0..count {
                    let (before, now) = (&self.instances[old + i], &self.instances[start + i]);
                    let same = before.material == now.material && self.slot_source[old + i] == self.slot_source[start + i];
                    let flags = (before.invalid_attributes, before.uv0_as_uv1);
                    if same {
                        (self.instances[start + i].invalid_attributes, self.instances[start + i].uv0_as_uv1) = flags;
                    }
                    up.recheck_vertices |= !same;
                }
                each_slot_list!(self, list => {
                    for i in 0..count {
                        list.swap(old + i, start + i);
                    }
                });
                self.dead -= count;
                first = old;
                up.slots.extend((old..old + count).map(|s| s as u32));
            }
        }
        if count == 0 {
            return;
        }
        if first == *end {
            if first != start {
                each_slot_list!(self, list => for i in 0..count {
                    list.swap(first + i, start + i);
                });
            }
            *end += count;
        }
        self.node_slots.insert(n, (first as u32, count as u32));
        for s in first..first + count {
            if let Some(b) = self.slot_bone[s] {
                self.bone_slots.entry(b).or_default().push(s as u32);
            }
            up.decal_geometry_changed |= self.slot_decal[s].is_some();
        }
    }

    /// Gibt die Slots eines entfernten oder geänderten Knotens frei. Sie bleiben unsichtbar liegen, damit alle anderen
    /// Slots ihre Nummer behalten.
    fn release(&mut self, n: NodeId, up: &mut SyncUpdate) {
        self.sigs.remove(&n);
        self.contexts.remove(&n);
        self.skins.remove(&n);
        self.lod_children.remove(&n);
        let Some((start, count)) = self.node_slots.remove(&n) else { return };
        for s in start..start + count {
            let i = s as usize;
            let inst = &mut self.instances[i];
            (inst.visible, inst.hide_mesh, inst.selected, inst.highlight_hidden) = (false, true, false, false);
            self.spheres[i].w = 0.0;
            self.slot_shape[i] = DEAD;
            self.slot_ref[i] = None;
            self.slot_decal[i] = None;
            if let Some(slots) = self.slot_bone[i].take().and_then(|b| self.bone_slots.get_mut(&b)) {
                slots.retain(|&x| x != s);
            }
            up.slots.push(s);
        }
        self.dead += count as usize;
        self.retired.insert(n, (start, count));
    }

    /// Slot eines entfernten Knotens (siehe [`Self::release`]).
    pub fn is_dead(&self, slot: usize) -> bool {
        self.slot_shape[slot] == DEAD
    }

    /// Queue only complete files. A nested graph may still grow while dependencies
    /// are pending. A full extraction during an edit may have emitted a partial
    /// graph already, in which case its contiguous slot range must be rebuilt.
    pub fn queue_references(&mut self, map: &MapDocument, lib: &RefLibrary) -> bool {
        let pending = lib.pending() != 0;
        let mut compatible = true;
        let mut added = 0;
        self.waiting.retain(|&id, nodes| {
            let Some(file) = map.file(id).and_then(|f| lib.file_index(&f.path)) else { return true };
            let Some(loaded) = lib.loaded(file) else { return pending };
            if pending && !loaded.nested.is_empty() { return true; }
            let count = lib.flat(file).len();
            for &n in nodes.iter().filter(|&&n| map.is_node(n)) {
                if let Some(&(_, old)) = self.node_slots.get(&n) {
                    compatible &= old as usize == count;
                } else if count > 0 {
                    self.ready.push_back((n, file));
                    added += count;
                }
            }
            false
        });
        // Reserve before filling batches: avoid a large reallocation in the middle
        // of a frame when many instances of a single prop become available.
        if compatible && added > 0 {
            self.queued_slots += added;
            let n = self.queued_slots;
            each_slot_list!(self, list => list.reserve(n));
        }
        compatible
    }

    pub fn references_pending(&self) -> bool {
        !self.ready.is_empty()
    }

    /// Keep a node's subsets together even when one prop exceeds the batch budget.
    pub fn append_references(&mut self, map: &MapDocument, lib: &RefLibrary, budget: usize) {
        let start = self.instances.len();
        while self.instances.len() - start < budget {
            let Some((n, file)) = self.ready.pop_front() else { break };
            self.queued_slots -= lib.flat(file).len();
            // inzwischen gelöscht oder durch eine Bearbeitung schon angelegt
            if map.is_node(n) && !self.node_slots.contains_key(&n) {
                let first = self.instances.len();
                self.push_reference(map, lib, n, file, &Mat4::IDENTITY);
                self.retired.remove(&n);
                let count = self.instances.len() - first;
                self.place(n, first, count, &mut { first }, &mut SyncUpdate::default());
            }
        }
        if self.instances.len() > start {
            self.selection_snapshot = None;
            self.pick_tree.refit(&self.spheres, start, self.spheres.len());
        }
    }

    /// Slots für den Inhalt eines ReferenceNode oder eines Bauteils der Config-Preview anhängen (alle dem Node
    /// zugeordnet, danach [`Self::place`]). `local`: Lage der Datei relativ zum Node.
    fn push_reference(&mut self, map: &MapDocument, lib: &RefLibrary, n: NodeId, file: usize, local: &Mat4) {
        let flat = lib.flat(file);
        if flat.is_empty() {
            return;
        }
        let Some(world) = map.world_matrix(n) else { return };
        let visible = map.is_visible(n);
        let condition = condition(map, n, self.conditions);
        let mat_base = reference_material_base(map);
        for f in flat.iter() {
            let f = f.composed(local);
            let c = f.composed(&world);
            let mut si = SceneInstance::new(f.mesh, c.model);
            si.color = f.color;
            si.overrides = f.overrides;
            if condition != Condition::Met {
                si.overrides.fail_condition();
            }
            si.material = f.material.map_or(0, |m| mat_base + m);
            si.clip_distance = f.clip_distance;
            si.visible = visible && condition != Condition::Hidden;
            si.double_sided = f.double_sided;
            si.billboard = f.billboard;
            si.lod = c.lod;
            si.hide_mesh = f.decal.is_some_and(|d| d.non_renderable);
            si.casts_shadows = f.casts_shadows;
            si.receive_shadows = f.receive_shadows;
            si.shadow_only = f.shadow_only;
            self.instances.push(si);
            self.slot_decal.push(f.decal);
            self.spheres.push(world_sphere(&c.model, f.sphere));
            self.slot_node.push(n);
            self.slot_shape.push(f.shape_id);
            self.slot_source.push(f.source);
            self.slot_ref.push(Some(f.file));
            self.slot_local.push(f.model);
            self.slot_sphere.push(f.sphere);
            self.slot_bone.push(None);
            self.slot_tris.push(f.tris);
            self.slot_lod.push(f.lod.map_or(SlotLod::None, |l| SlotLod::Local(l.center)));
        }
    }

    /// Verformung eines Skin-Shapes übernehmen (`None` = Ruhelage): Bounding-Spheres und Picking. Rückgabe: Slots.
    pub fn set_skinned(&mut self, node: NodeId, positions: Option<Arc<Vec<[f32; 3]>>>, sphere: Vec4) -> Vec<u32> {
        match positions {
            Some(p) => self.skinned_positions.insert(node, p),
            None => self.skinned_positions.remove(&node),
        };
        let Some(&(start, count)) = self.node_slots.get(&node) else { return Vec::new() };
        for i in start as usize..(start + count) as usize {
            self.slot_sphere[i] = sphere;
            self.spheres[i] = world_sphere(&self.instances[i].model, sphere);
            self.pick_tree.refit(&self.spheres, i, i + 1);
        }
        (start..start + count).collect()
    }

    /// Blendet die Meshes von terrainDecal-Slots je nach Darstellung aus/ein ([`DecalInfo::hide_mesh`]).
    /// Rückgabe: geänderte Slots.
    pub fn apply_decal_visibility(&mut self, projected: bool, hide_not_in_viewports: bool) -> Vec<u32> {
        let mut changed = Vec::new();
        for (s, d) in self.slot_decal.iter().enumerate() {
            let Some(d) = d else { continue };
            let hide = d.hide_mesh(projected, hide_not_in_viewports);
            if self.instances[s].hide_mesh != hide {
                self.instances[s].hide_mesh = hide;
                changed.push(s as u32);
            }
        }
        changed
    }

    pub fn conditions(&self) -> Option<u32> {
        self.conditions
    }

    /// Tageszeit, Jahreszeit und Wetter der Umgebungsvorschau (`None` = aus) auf die Sichtbarkeitsmasken anwenden.
    /// Legt nichts neu an. Rückgabe: geänderte Slots.
    pub fn set_conditions(&mut self, map: &MapDocument, conditions: Option<u32>) -> Vec<u32> {
        if std::mem::replace(&mut self.conditions, conditions) == conditions {
            return Vec::new();
        }
        // Nur Knoten mit Maske und was unter ihnen liegt
        let mut nodes: Vec<NodeId> = self.sigs.iter().filter(|(&n, s)| !s.masks.is_empty() && map.is_node(n)).flat_map(|(&n, _)| map.subtree(n).to_vec()).collect();
        nodes.sort_unstable();
        nodes.dedup();
        let mut changed = Vec::new();
        for n in nodes {
            let Some(context) = self.contexts.get_mut(&n) else { continue };
            let now = condition(map, n, conditions);
            if std::mem::replace(&mut context.condition, now) == now {
                continue;
            }
            let Some(&(start, count)) = self.node_slots.get(&n) else { continue };
            let visible = map.is_visible(n) && now != Condition::Hidden;
            for s in start..start + count {
                let i = &mut self.instances[s as usize];
                i.visible = visible && self.slot_bone[s as usize].is_none_or(|b| map.is_visible(b));
                i.overrides.set_condition_failed(now != Condition::Met);
                changed.push(s);
            }
        }
        changed
    }

    /// Kopie der Instanzen von `n` so, wie sie ohne Umgebungsvorschau wären: Icons hängen nicht von Uhrzeit und Wetter ab.
    pub fn without_preview(&self, map: &MapDocument, n: NodeId) -> Vec<SceneInstance> {
        let Some(&(start, count)) = self.node_slots.get(&n) else { return Vec::new() };
        let mut out = self.instances[start as usize..(start + count) as usize].to_vec();
        let shown = self.contexts.get(&n).map(|c| c.condition);
        if self.conditions.is_some() {
            let now = condition(map, n, None);
            if shown.is_some_and(|s| s != now) {
                let visible = map.is_visible(n) && now != Condition::Hidden;
                for (i, bone) in out.iter_mut().zip(&self.slot_bone[start as usize..]) {
                    i.visible = visible && bone.is_none_or(|b| map.is_visible(b));
                    i.overrides.set_condition_failed(now != Condition::Met);
                }
            }
        }
        out
    }

    /// Anzahl der Slots, die zu ReferenceNodes gehören.
    pub fn reference_slots(&self) -> usize {
        self.slot_ref.iter().filter(|r| r.is_some()).count()
    }

    /// Mesh ist nur für die Auswahl im Szenengraphen angelegt.
    pub fn selection_only(&self, slot: usize) -> bool {
        self.instances[slot].hide_mesh && self.slot_decal[slot].is_none()
    }

    /// Knoten, deren Slots nach `changes` nicht mehr stimmen (auch entfernte). `None`: alles neu extrahieren.
    fn stale_nodes(&self, map: &MapDocument, changes: &ChangeSet) -> Option<Vec<NodeId>> {
        let mut stale: HashSet<NodeId> = changes.added.iter().chain(&changes.removed).copied().collect();
        // Neue, entfernte oder umsortierte Materialien verschieben Indizes. Reine Material-Attribute ändern nur die
        // Materialtabelle.
        if changes.materials_changed || changes.files_changed {
            if reference_material_base(map) != self.material_base {
                return None;
            }
        }
        // Knoten, deren Umgebung sich geändert haben kann
        let mut moved: HashSet<NodeId> = HashSet::new();
        if changes.structure_changed {
            moved.extend(changes.transforms_changed.iter().filter(|n| self.contexts.contains_key(n)));
            let differs = |(&group, children): (&NodeId, &Vec<NodeId>)| {
                (map.is_node(group) && !map.children_iter(group).eq(children.iter().copied())).then_some(group)
            };
            for group in self.lod_children.par_iter().filter_map(differs).collect::<Vec<_>>() {
                stale.insert(group);
                moved.extend(map.subtree(group));
            }
            // Bones von Merged Meshes können dazugekommen oder verschwunden sein.
            if !stale.is_empty() {
                stale.extend(&self.skins);
            }
        }
        let edited = changes.attributes_changed.par_iter().with_min_len(256).filter(|&&n| map.is_node(n)).map(|&n| (n, NodeSig::read(map, n)));
        let edited: Vec<_> = edited.filter(|(n, sig)| self.sigs.get(n).map_or_else(|| !sig.is_empty(), |old| old != sig)).collect();
        for (n, sig) in edited {
            let old = self.sigs.get(&n);
            stale.insert(n);
            let group = |s: &NodeSig| (s.lod.clone(), s.water_mirror_group, s.masks);
            if old.map(group).unwrap_or_default() != group(&sig) {
                moved.extend(map.subtree(n));
            }
        }
        // Geänderte Materialien, Meshes und Dateien betreffen alle Knoten, die auf sie verweisen.
        let mut materials = HashSet::new();
        let mut files = HashSet::new();
        if changes.materials_changed || changes.files_changed {
            let now = material_places(map);
            materials.extend(now.keys().chain(self.materials.keys()).copied().filter(|id| now.get(id) != self.materials.get(id)));
        }
        if changes.files_changed {
            let ids = map.files().iter().map(|f| f.file_id).chain(self.files.keys().copied());
            files.extend(ids.filter(|id| map.file(*id).map(|f| &f.path) != self.files.get(id)));
        }
        if !(materials.is_empty() && files.is_empty() && changes.meshes_changed.is_empty()) {
            let doc = map.document();
            let meshes: HashSet<u32> = changes.meshes_changed.iter().copied().collect();
            stale.extend(map.find_nodes(|n| match map.kind(n) {
                NodeKind::Shape => {
                    map.shape_id(n).is_some_and(|id| meshes.contains(&id))
                        || (!materials.is_empty() && doc.get_raw(n, "materialIds").is_some_and(|v| i3dxml::id_list(v).flatten().any(|id| materials.contains(&id))))
                }
                NodeKind::ReferenceNode => !files.is_empty() && doc.get_raw(n, "referenceId").is_some_and(|v| v.parse().is_ok_and(|id| files.contains(&id))),
                _ => false,
            }));
        }
        moved.retain(|n| !stale.contains(n));
        let moved: Vec<NodeId> = moved.into_iter().collect();
        stale.par_extend(moved.into_par_iter().with_min_len(256).filter(|&n| self.contexts.get(&n).is_some_and(|c| *c != Context::of(map, n, self.conditions))));
        let mut stale: Vec<NodeId> = stale.into_iter().collect();
        stale.sort_unstable_by_key(|&n| map.scene_position(n));
        Some(stale)
    }

    /// Übernimmt Änderungen und legt dabei nur die Slots geänderter Knoten neu an. Bei `rebuild` sind `instances`
    /// veraltet – der Aufrufer extrahiert neu.
    pub fn update(&mut self, map: &MapDocument, table: &MeshTable, refs: Option<&RefLibrary>, changes: &ChangeSet) -> SyncUpdate {
        self.update_with(map, Some((table, refs)), changes)
    }

    /// Wie [`Self::update`], aber ohne Meshes: `rebuild`, sobald Slots neu angelegt werden müssten.
    #[cfg(test)]
    pub fn apply_changes(&mut self, map: &MapDocument, changes: &ChangeSet) -> SyncUpdate {
        self.update_with(map, None, changes)
    }

    fn update_with(&mut self, map: &MapDocument, sources: Option<(&MeshTable, Option<&RefLibrary>)>, changes: &ChangeSet) -> SyncUpdate {
        let mut up = SyncUpdate::default();
        if changes.structure_changed {
            self.selection_snapshot = None;
            let current = map.terrain_node();
            if current != self.terrain {
                up.rebuild = true;
                up.terrain_replaced = true;
                up.terrain = current.and_then(|n| Some((map.world_matrix(n)?, map.is_visible(n))));
                return up;
            }
        }
        let stale = self.stale_nodes(map, changes);
        up.rebuild = match (&stale, sources) {
            (None, _) => true,
            (Some(stale), None) => !stale.is_empty(),
            (Some(_), Some(_)) => self.dead > MAX_DEAD.max(self.instances.len() / 4),
        };
        if up.rebuild {
            return up;
        }
        if let (Some(mut stale), Some((table, refs))) = (stale.filter(|s| !s.is_empty()), sources) {
            let end = self.instances.len();
            for &n in &stale {
                self.release(n, &mut up);
            }
            for id in &changes.meshes_changed {
                self.decal_meshes.remove(id);
            }
            stale.retain(|&n| map.is_node(n));
            let mut lookup = Lookup::new(map, table, refs, &stale);
            lookup.conditions = self.conditions;
            let conditions = self.conditions;
            let work: Vec<_> = stale.par_iter().with_min_len(256).map(|&n| (n, Context::of(map, n, conditions))).collect();
            self.extract_nodes(&lookup, &work, &mut up);
            up.extracted = stale;
            self.selection_snapshot = None;
            if up.slots.len() > end / 64 {
                self.pick_tree.refit(&self.spheres, 0, self.spheres.len());
            } else {
                for &s in &up.slots {
                    self.pick_tree.refit(&self.spheres, s as usize, s as usize + 1);
                }
                self.pick_tree.refit(&self.spheres, end, self.spheres.len());
            }
        }
        if changes.materials_changed || changes.files_changed {
            self.materials = material_places(map);
        }
        if changes.files_changed {
            self.files = map.files().iter().map(|f| (f.file_id, f.path.clone())).collect();
        }
        let mut touched = HashSet::new();
        // doubleSided wirkt nur auf die Pipeline-Wahl → Instanz-Update statt Neuaufbau
        let mut instance_parameters = None;
        for &n in &changes.attributes_changed {
            let Some(&(start, count)) = self.node_slots.get(&n) else { continue };
            let instance_parameters = instance_parameters.get_or_insert_with(|| instance_overrides(map, &changes.attributes_changed));
            let node_id = map.node_id_attr(n);
            let failed = condition(map, n, self.conditions) != Condition::Met;
            let ds = map.attr(n, "doubleSided").as_deref() == Some("true");
            for s in start..start + count {
                if self.slot_ref[s as usize].is_some() {
                    continue; // Referenz-Inhalt: doubleSided kommt aus der Referenzdatei
                }
                let inst = &mut self.instances[s as usize];
                let double_sided = ds || inst.billboard;
                let mut overrides = node_id.and_then(|id| instance_parameters.get(&(id, s - start))).copied().unwrap_or_default();
                if failed {
                    overrides.fail_condition();
                }
                if inst.double_sided != double_sided || inst.overrides != overrides {
                    inst.overrides = overrides;
                    inst.double_sided = double_sided;
                    if touched.insert(s) {
                        up.slots.push(s);
                    }
                }
            }
        }
        if let Some(n) = self.terrain.filter(|n| changes.transforms_changed.binary_search(n).is_ok()) {
            up.terrain = map.world_matrix(n).map(|m| (m, map.is_visible(n)));
        }
        // Betroffene Slots in zusammenhängenden, disjunkten Bereichen (ein Shape kann selbst und über Bones betroffen sein).
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        for n in &changes.transforms_changed {
            ranges.extend(self.node_slots.get(n).map(|&(start, count)| (start, start + count)));
            if !self.bone_slots.is_empty() {
                ranges.extend(self.bone_slots.get(n).into_iter().flatten().map(|&s| (s, s + 1)));
            }
        }
        ranges.sort_unstable();
        let mut end = 0;
        ranges.retain_mut(|r| {
            r.0 = r.0.max(end);
            end = end.max(r.1);
            r.0 < r.1
        });
        let mut parts = Vec::with_capacity(ranges.len());
        let (mut instances, mut spheres, mut first) = (&mut self.instances[..], &mut self.spheres[..], 0);
        for &(start, end) in &ranges {
            let (skip, len) = (start as usize - first, (end - start) as usize);
            let (part, rest) = std::mem::take(&mut instances)[skip..].split_at_mut(len);
            let (part_spheres, rest_spheres) = std::mem::take(&mut spheres)[skip..].split_at_mut(len);
            parts.push((start as usize, part, part_spheres));
            (instances, spheres, first) = (rest, rest_spheres, end as usize);
        }
        let (slot_node, slot_bone, slot_local, slot_lod, slot_sphere) = (&self.slot_node, &self.slot_bone, &self.slot_local, &self.slot_lod, &self.slot_sphere);
        let contexts = &self.contexts;
        let hidden = |n: &NodeId| contexts.get(n).is_some_and(|c| c.condition == Condition::Hidden);
        // (Slot, Weltmatrix geändert)
        let changed: Vec<(u32, bool)> = parts
            .into_par_iter()
            .with_min_len(32)
            .flat_map_iter(|(start, instances, spheres)| {
                instances.iter_mut().zip(spheres).enumerate().filter_map(move |(k, (inst, sphere))| {
                    let i = start + k;
                    let world = map.world_matrix(slot_node[i])?;
                    let driver = slot_bone[i].map_or(Some(world), |b| map.world_matrix(b))?;
                    let visible = map.is_visible(slot_node[i]) && !hidden(&slot_node[i]) && slot_bone[i].is_none_or(|b| map.is_visible(b));
                    let model = driver * slot_local[i];
                    let moved = inst.model != model;
                    let mut changed = moved || inst.visible != visible;
                    if let Some(lod) = &mut inst.lod {
                        let center = match slot_lod[i] {
                            SlotLod::Group(g) => group_center(map, g),
                            SlotLod::Local(c) => world.transform_point3(c),
                            SlotLod::None => lod.center,
                        };
                        changed |= lod.center != center;
                        lod.center = center;
                    }
                    if moved {
                        inst.model = model;
                        *sphere = world_sphere(&model, slot_sphere[i]);
                    }
                    inst.visible = visible;
                    changed.then_some((i as u32, moved))
                })
            })
            .collect();
        up.slots.extend(changed.iter().map(|c| c.0).filter(|s| touched.is_empty() || !touched.contains(s)));
        let moved: Vec<usize> = changed.iter().filter(|c| c.1).map(|c| c.0 as usize).collect();
        up.decal_geometry_changed |= moved.iter().any(|&i| self.slot_decal[i].is_some());
        if moved.len() > self.spheres.len() / 64 {
            self.pick_tree.refit(&self.spheres, 0, self.spheres.len());
        } else {
            for i in moved {
                self.pick_tree.refit(&self.spheres, i, i + 1);
            }
        }
        up
    }

    /// Hervorhebung an `map.selection` anpassen (ausgewählte Nodes inkl. Teilbaum). Gibt geänderte Slots zurück.
    pub fn sync_selection(&mut self, map: &MapDocument) -> Vec<u32> {
        // Even an unchanged selection can gain children or inherit visibility.
        let selected = map.selection.nodes().iter().map(|&n| (n, map.is_visible(n)));
        if self.selection_snapshot.as_ref().is_some_and(|last| selected.clone().eq(last.iter().copied())) {
            return Vec::new();
        }
        self.selection_snapshot = Some(selected.collect());
        // Knoten mit Slots und ob auch ihre ausgeblendeten Meshes markiert werden
        let mut now: Vec<(NodeId, bool)> = Vec::new();
        for &sel in map.selection.nodes() {
            let hidden_subtree = !map.is_visible(sel);
            let nodes = map.subtree(sel).par_iter().with_min_len(1024).filter(|n| self.node_slots.contains_key(n));
            now.par_extend(nodes.map(|&n| (n, n == sel || hidden_subtree)));
        }
        now.par_sort_unstable_by_key(|&(n, hidden)| (n, !hidden));
        now.dedup_by_key(|e| e.0);
        let wanted = |n: NodeId| now.binary_search_by_key(&n, |e| e.0).map_or((false, false), |i| (true, now[i].1));
        let mut nodes = std::mem::take(&mut self.highlighted);
        nodes.extend(now.iter().map(|e| e.0));
        nodes.par_sort_unstable();
        nodes.dedup();
        let instances = &self.instances;
        let changed: Vec<u32> = nodes
            .par_iter()
            .with_min_len(1024)
            .filter_map(|&n| Some((*self.node_slots.get(&n)?, wanted(n))))
            .flat_map_iter(|((start, count), want)| (start..start + count).filter(move |&s| {
                let inst = &instances[s as usize];
                (inst.selected, inst.highlight_hidden) != want
            }))
            .collect();
        let set = |inst: &mut SceneInstance, n: NodeId| (inst.selected, inst.highlight_hidden) = wanted(n);
        if changed.len() < self.instances.len() / 8 {
            for &s in &changed {
                set(&mut self.instances[s as usize], self.slot_node[s as usize]);
            }
        } else {
            let mut marked = vec![false; self.instances.len()];
            changed.iter().for_each(|&s| marked[s as usize] = true);
            let slots = self.instances.par_iter_mut().zip(&self.slot_node).zip(marked);
            slots.filter(|e| e.1).for_each(|((inst, &n), _)| set(inst, n));
        }
        self.highlighted = now.into_iter().map(|e| e.0).collect();
        changed
    }

    /// Bounding-Sphere (Welt) über alle Slots im Teilbaum der Nodes; ohne Shapes: Node-Positionen.
    pub fn bounds_of(&self, map: &MapDocument, nodes: &[NodeId]) -> Option<Vec4> {
        let mut spheres = Vec::new();
        for &sel in nodes {
            let before = spheres.len();
            let hidden_subtree = !map.is_visible(sel);
            for &n in map.subtree(sel) {
                if let Some(&(start, count)) = self.node_slots.get(&n) {
                    spheres.extend(
                        (start as usize..(start + count) as usize)
                            .filter(|&i| n == sel || hidden_subtree || !self.selection_only(i))
                            .map(|i| self.spheres[i]),
                    );
                }
            }
            if spheres.len() == before {
                // Nur nicht gerenderte Meshes (z. B. eine „collisions“-Gruppe): dann eben deren Bounds.
                for &n in map.subtree(sel) {
                    if let Some(&(start, count)) = self.node_slots.get(&n) {
                        spheres.extend((start as usize..(start + count) as usize).map(|i| self.spheres[i]));
                    }
                }
            }
            // Splines haben kein Mesh: ihre Punkte (CVs, die Kurve liegt in deren Hülle) zählen.
            for &n in map.subtree(sel) {
                if let (Some(s), Some(m)) = (map.spline(n), map.world_matrix(n)) {
                    spheres.extend(s.points.iter().map(|&p| m.transform_point3(Vec3::from(p)).extend(0.0)));
                }
            }
            if spheres.len() == before {
                if let Some(m) = map.world_matrix(sel) {
                    spheres.push(m.w_axis.truncate().extend(1.0));
                }
            }
        }
        merge_spheres(&spheres)
    }
}

/// Material mit dem Impostor-Shader `billboardSemiOctahedronShader.xml` (Baum-LOD1): der Vertex-Shader richtet die
/// Kachel zur Kamera aus (siehe `docs/format/shaders.md`), gezeichnet wird ohne Backface-Culling.
pub fn is_billboard_material(map: &MapDocument, material_id: u32) -> bool {
    map.material(material_id)
        .and_then(|m| m.custom_shader_file)
        .and_then(|f| map.file(f))
        .is_some_and(|f| render::ShaderFamily::from_filename(&f.filename) == render::ShaderFamily::BillboardOctahedron)
}

fn group_center(map: &MapDocument, g: NodeId) -> Vec3 {
    map.world_matrix(g).map_or(Vec3::ZERO, |m| m.w_axis.truncate())
}

/// Umhüllende Kugel (AABB-basiert, nicht minimal).
pub fn merge_spheres(spheres: &[Vec4]) -> Option<Vec4> {
    if spheres.is_empty() {
        return None;
    }
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for s in spheres {
        lo = lo.min(s.truncate() - Vec3::splat(s.w));
        hi = hi.max(s.truncate() + Vec3::splat(s.w));
    }
    let c = (lo + hi) * 0.5;
    let r = spheres.iter().map(|s| s.truncate().distance(c) + s.w).fold(0.0f32, f32::max);
    Some(c.extend(r))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use scene::{Command, PathConfig, Transform};

    pub(crate) fn doc(xml: &str) -> MapDocument {
        let d = i3dxml_doc(xml);
        MapDocument::from_document(d, None, PathConfig::default())
    }

    fn i3dxml_doc(xml: &str) -> i3dxml::Document {
        i3dxml::Document::from_bytes(xml.as_bytes()).expect("xml")
    }

    pub(crate) const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Materials>
    <Material name="red" materialId="1" diffuseColor="1 0 0 1"/>
    <Material name="tex" materialId="2"/>
  </Materials>
  <Scene>
    <TransformGroup name="root" translation="10 0 0" clipDistance="300" nodeId="1">
      <Shape name="a" shapeId="5" materialIds="1,2" nodeId="2"/>
      <TransformGroup name="lod" lodDistance="0 20" translation="0 0 5" nodeId="3">
        <Shape name="LOD0" shapeId="6" materialIds="2" clipDistance="100" nodeId="4"/>
        <Shape name="LOD1" shapeId="6" materialIds="2" doubleSided="true" nodeId="5"/>
      </TransformGroup>
      <Shape name="col" shapeId="6" nonRenderable="true" nodeId="6"/>
      <Shape name="unknownMesh" shapeId="99" nodeId="7"/>
    </TransformGroup>
    <TerrainTransformGroup name="terrain" heightMapId="1" nodeId="8"/>
  </Scene>
</i3D>"#;

    pub(crate) fn table() -> MeshTable {
        let mut t = MeshTable::default();
        let s = Vec4::new(0.0, 0.0, 0.0, 1.0);
        t.shapes.insert(5, ShapeMeshes { attributes: Default::default(), parts: vec![Some(MeshId(0)), Some(MeshId(1))], sphere: s, merged: None, skin: None });
        t.shapes.insert(6, ShapeMeshes { attributes: Default::default(), parts: vec![Some(MeshId(2))], sphere: s, merged: None, skin: None });
        t
    }

    /// Blender-Brücke: Ein ersetztes Mesh (gleiche shapeId) wird neu hochgeladen; Undo meldet es erneut.
    /// Gleiches Raster → Vertices überschreiben, anderes Raster oder andere Geometrie → neu hochladen.
    #[test]
    fn surface_vertices_are_reused_only_for_the_same_grid() {
        use scene::spline_surface::Axis;
        let xml = r#"<i3D name="t" version="1.6"><Files/><Materials/><Shapes/><Scene/></i3D>"#;
        let mut map = MapDocument::from_document(i3dxml::Document::parse(xml).unwrap(), None, scene::PathConfig::default());
        let n = map.insert_object(scene::InsertKind::SplineSurface).unwrap();
        let (batch, mut table) = build_geometry(&map);
        let mut s = map.spline_surface(n).unwrap().clone();
        s.points[4].y = 8.0;
        map.set_spline_surface(n, &s).unwrap();
        let up = surface_update(&map, &table, 1).expect("gleiches Raster");
        assert_eq!((up.part, up.vertices.len()), (table.shapes[&1].parts[0].unwrap(), batch.vertices.len()));
        assert!(up.sphere.w > table.shapes[&1].sphere.w);
        s.insert_line(Axis::U, 0);
        map.set_spline_surface(n, &s).unwrap();
        assert!(surface_update(&map, &table, 1).is_none(), "4 × 3");
        table.merge_appended(build_geometry_for(&map, &[1]).1, 1);
        assert!(surface_update(&map, &table, 1).is_some());
        // die shapeId wird nach dem Rückgängigmachen von einem anderen Mesh belegt
        while map.undo() {}
        let cube = map.insert_object(scene::InsertKind::Primitive(scene::Primitive::Cube)).unwrap();
        assert_eq!(map.shape_id(cube), Some(1));
        table.merge_appended(build_geometry_for(&map, &[1]).1, 2);
        assert!(table.surface_grids.is_empty() && surface_update(&map, &table, 1).is_none());
    }

    #[test]
    fn replaced_mesh_is_reported_for_upload() {
        let mut map = doc(XML);
        let n = map.insert_object(scene::InsertKind::Primitive(scene::Primitive::Cube)).unwrap();
        let id: u32 = map.attr(n, "shapeId").unwrap().parse().unwrap();
        map.take_changes();
        let mut mesh = map.shape_entity(id).unwrap().as_mesh().unwrap().clone();
        mesh.positions[0][0] += 1.0;
        map.set_shape_entity(id, Some(shapes::Entity::Mesh(mesh))).unwrap();
        let c = map.take_changes();
        assert_eq!(replaced_meshes(&map, &c.meshes_changed), [id]);
        assert!(map.undo());
        let c = map.take_changes();
        assert_eq!(replaced_meshes(&map, &c.meshes_changed), [id]);
        // Undo des Einfügens entfernt die Entity: nichts mehr hochzuladen
        assert!(map.undo());
        let c = map.take_changes();
        assert_eq!(c.meshes_changed, [id]);
        assert!(replaced_meshes(&map, &c.meshes_changed).is_empty());
    }

    /// Menü „Erstellen“: Das Mesh eines neuen Körpers fehlt in der beim Laden gebauten Tabelle, wird als eigener
    /// Batch gebaut und mit verschobenen MeshIds übernommen; danach entsteht eine Instanz.
    #[test]
    fn inserted_primitive_mesh_is_appended_and_extracted() {
        let mut map = doc(XML);
        let (_, mut t) = build_geometry(&map);
        t.merge_appended(table(), 0);
        map.take_changes();
        let n = map.insert_object(scene::InsertKind::Primitive(scene::Primitive::Cube)).unwrap();
        let c = map.take_changes();
        let id: u32 = map.attr(n, "shapeId").unwrap().parse().unwrap();
        assert_eq!(id, 100, "nach der größten benutzten shapeId (99)");
        assert_eq!(missing_meshes(&map, &t, &c.added), [id]);
        let (batch, new) = build_geometry_for(&map, &[id]);
        assert_eq!(batch.meshes.len(), 1);
        t.merge_appended(new, 3);
        assert_eq!(t.shapes[&id].parts, [Some(MeshId(3))]);
        assert!(missing_meshes(&map, &t, &c.added).is_empty());
        let rs = RenderSync::extract(&map, &t);
        let slot = rs.slot_node.iter().position(|&s| s == n).expect("Instanz des Würfels");
        assert_eq!(rs.instances[slot].mesh, MeshId(3));
    }

    /// Nachtbeleuchtung (`weatherRequiredMask="0x40"`) ist am Tag aus, auch über eine Gruppe und nach Undo.
    #[test]
    fn night_condition_turns_off_glow_by_day() {
        let failed = |rs: &RenderSync| rs.instances[0].overrides.condition_failed();
        for (mask, expected) in [("0x40", true), ("64", true), ("0x20", false), ("0x21", false)] {
            let xml = XML.replacen("name=\"a\"", &format!("name=\"a\" weatherRequiredMask=\"{mask}\""), 1);
            assert_eq!(failed(&RenderSync::extract(&doc(&xml), &table())), expected, "{mask}");
        }
        let xml = XML.replacen("name=\"a\"", "name=\"a\" weatherPreventMask=\"0x408\"", 1);
        assert!(!failed(&RenderSync::extract(&doc(&xml), &table())), "Winter/Schnee ausgeschlossen");
        let xml = XML.replacen("<Scene>", "<Scene><TransformGroup name=\"night\" weatherRequiredMask=\"0x40\" nodeId=\"900\">", 1).replacen("</Scene>", "</TransformGroup></Scene>", 1);
        let mut map = doc(&xml);
        let mut rs = RenderSync::extract(&map, &table());
        assert!(failed(&rs), "Bedingung der Gruppe");
        map.take_changes();
        let group = map.find_by_name("night").unwrap();
        map.execute(Command::SetAttribute { node: group, name: "weatherRequiredMask".into(), value: None }).unwrap();
        let changes = map_changes(&mut map);
        assert!(rs.apply_changes(&map, &changes).rebuild);
        assert!(!failed(&RenderSync::extract(&map, &table())));
    }

    /// Umgebungsvorschau: Nacht schaltet nur den Shader, Jahreszeit und Wetter blenden aus. Ausschalten stellt alles
    /// wieder her, und eine Bearbeitung unter Vorschau ergibt dasselbe wie neues Anlegen.
    #[test]
    fn preview_conditions_switch_glow_and_visibility_in_place() {
        const NIGHT: u32 = 1 | 1 << 6 | 1 << 8;
        const WINTER: u32 = 1 << 3 | 1 << 5 | 1 << 10;
        let state = |rs: &RenderSync| (rs.instances[0].visible, rs.instances[0].overrides.condition_failed());
        for (attribute, night, winter) in [
            ("weatherRequiredMask=\"0x40\"", (true, false), (true, true)),
            ("weatherRequiredMask=\"0x400\"", (false, true), (true, false)),
            ("weatherPreventMask=\"0x408\"", (true, false), (false, true)),
        ] {
            let map = doc(&XML.replacen("name=\"a\"", &format!("name=\"a\" {attribute}"), 1));
            let mut rs = RenderSync::extract(&map, &table());
            let before = rs.instances.clone();
            assert!(!rs.set_conditions(&map, Some(NIGHT)).is_empty() || state(&rs) == state(&RenderSync::extract(&map, &table())));
            assert_eq!(state(&rs), night, "{attribute} nachts");
            assert!(rs.set_conditions(&map, Some(NIGHT)).is_empty());
            let a = map.find_by_name("a").unwrap();
            assert_eq!(rs.without_preview(&map, a), before[..rs.node_slots[&a].1 as usize], "{attribute}: Icon nachts");
            rs.set_conditions(&map, Some(WINTER));
            assert_eq!(rs.without_preview(&map, a), before[..rs.node_slots[&a].1 as usize], "{attribute}: Icon im Winter");
            assert_eq!(state(&rs), winter, "{attribute} im Winter");
            rs.set_conditions(&map, None);
            assert_eq!(rs.instances, before, "{attribute} ohne Vorschau");
        }
        // Verschieben unter der Vorschau blendet nichts wieder ein
        let mut map = doc(&XML.replacen("name=\"a\"", "name=\"a\" weatherRequiredMask=\"0x400\"", 1));
        let mut rs = RenderSync::extract(&map, &table());
        rs.set_conditions(&map, Some(NIGHT));
        map.take_changes();
        let n = map.find_by_name("a").unwrap();
        map.execute(Command::SetVisibility { node: n, visible: false }).unwrap();
        assert!(map.undo());
        let changes = map_changes(&mut map);
        assert!(!rs.apply_changes(&map, &changes).rebuild);
        assert_eq!(state(&rs), (false, true));
    }

    #[test]
    fn placeable_instance_parameter_tracks_subset_and_undo() {
        let mut map = doc(XML);
        let mut rs = RenderSync::extract(&map,&table());
        map.take_changes();
        let shape=map.find_by_name("a").unwrap();
        map.execute(Command::SetInstanceParameter {shape, material_index:1, name:"yOffset".into(),value:Some("0.75".into())}).unwrap();
        let changes=map_changes(&mut map);
        let update=rs.apply_changes(&map,&changes);
        if update.rebuild { rs=RenderSync::extract(&map,&table()); }
        let mut expected=render::gsl::Overrides::default();
        expected.set("yOffset",&[0.75]);
        assert_eq!(rs.instances[0].overrides,Default::default());
        assert_eq!(rs.instances[1].overrides,expected);
        assert_eq!(RenderSync::extract(&map,&table()).instances[1].overrides,expected);
        assert!(map.undo());
        let changes=map_changes(&mut map);
        if rs.apply_changes(&map,&changes).rebuild { rs=RenderSync::extract(&map,&table()); }
        assert_eq!(rs.instances[1].overrides,Default::default());
    }

    #[test]
    fn extraction_reads_colors_clip_and_lod() {
        let map = doc(XML);
        let rs = RenderSync::extract(&map, &table());
        // a: 2 Subsets, LOD0, LOD1 und col für die Auswahl; unknownMesh fehlt
        assert_eq!(rs.instances.len(), 5);
        let names: Vec<String> = rs.slot_node.iter().map(|&n| map.name(n)).collect();
        assert_eq!(names, ["a", "a", "LOD0", "LOD1", "col"]);
        assert_eq!(rs.instances[0].color, Vec4::new(1.0, 0.0, 0.0, 1.0));
        assert_eq!(rs.instances[1].color, DEFAULT_COLOR);
        assert_eq!(rs.instances.iter().map(|i| i.material).collect::<Vec<_>>(), [1, 2, 2, 2, 0], "Materialposition + 1");
        // [GE, T6] clipDistance einer TransformGroup wirkt nicht auf die Kinder
        assert_eq!(rs.instances[0].clip_distance, f32::INFINITY, "nicht vererbt");
        assert_eq!(rs.instances[2].clip_distance, 100.0, "eigener Wert");
        assert_eq!(rs.instances[0].lod, None);
        let l0 = rs.instances[2].lod.unwrap();
        let l1 = rs.instances[3].lod.unwrap();
        assert_eq!((l0.min, l0.max), (0.0, 20.0));
        assert_eq!((l1.min, l1.max), (20.0, f32::INFINITY));
        assert_eq!(l0.center, Vec3::new(10.0, 0.0, 5.0));
        assert_eq!(rs.spheres[0], Vec4::new(10.0, 0.0, 0.0, 1.0));
        assert_eq!(map.name(rs.terrain.unwrap()), "terrain");
    }

    #[test]
    fn transform_and_visibility_changes_update_slots_incrementally() {
        let mut map = doc(XML);
        let t = table();
        let mut rs = RenderSync::extract(&map, &t);
        map.take_changes();
        let root = map.find_by_name("root").unwrap();
        map.execute(Command::SetTransform { node: root, transform: Transform { translation: Vec3::new(0.0, 7.0, 0.0), ..Transform::IDENTITY } })
            .unwrap();
        let c = map_changes(&mut map);
        let up = rs.apply_changes(&map, &c);
        assert!(!up.rebuild);
        assert_eq!(up.slots, vec![0, 1, 2, 3, 4]);
        assert_eq!(rs.instances[0].model.w_axis.truncate(), Vec3::new(0.0, 7.0, 0.0));
        assert_eq!(rs.instances[2].lod.unwrap().center, Vec3::new(0.0, 7.0, 5.0), "LOD-Zentrum folgt");
        let lod = map.find_by_name("lod").unwrap();
        map.execute(Command::SetVisibility { node: lod, visible: false }).unwrap();
        let c = map_changes(&mut map);
        let up = rs.apply_changes(&map, &c);
        assert_eq!(up.slots, vec![2, 3]);
        assert!(!rs.instances[2].visible && !rs.instances[3].visible && rs.instances[0].visible);
        // Umbenennen: keine Render-Änderung
        map.execute(Command::Rename { node: lod, name: "x".into() }).unwrap();
        let c = map_changes(&mut map);
        let up = rs.apply_changes(&map, &c);
        assert_eq!(up, SyncUpdate::default());
        // Undo der Sichtbarkeit
        map.undo();
        map.undo();
        let c = map_changes(&mut map);
        let up = rs.apply_changes(&map, &c);
        assert!(rs.instances[2].visible);
        assert!(!up.rebuild);
    }

    #[test]
    fn extraction_reads_double_sided() {
        let map = doc(XML);
        let rs = RenderSync::extract(&map, &table());
        let ds: Vec<bool> = rs.instances.iter().map(|i| i.double_sided).collect();
        assert_eq!(ds, [false, false, false, true, false], "nur LOD1 hat doubleSided=\"true\"");
        let lod1 = map.find_by_name("LOD1").unwrap();
        assert!(map.render_instance(lod1).unwrap().double_sided);
    }

    #[test]
    fn double_sided_toggle_updates_instances_without_rebuild() {
        let mut map = doc(XML);
        let t = table();
        let mut rs = RenderSync::extract(&map, &t);
        map.take_changes();
        let a = map.find_by_name("a").unwrap();
        map.execute(Command::SetAttribute { node: a, name: "doubleSided".into(), value: Some("true".into()) }).unwrap();
        let c = map.take_changes();
        let up = rs.apply_changes(&map, &c);
        assert!(!up.rebuild, "nur Instanz-Update");
        assert_eq!(up.slots, vec![0, 1]);
        assert!(rs.instances[0].double_sided && rs.instances[1].double_sided);
        map.undo();
        let c = map.take_changes();
        let up = rs.apply_changes(&map, &c);
        assert!(!up.rebuild);
        assert_eq!(up.slots, vec![0, 1]);
        assert!(!rs.instances[0].double_sided);
        // Spiegelung (negative Skalierung) kommt über die Weltmatrix in die Instanz
        map.execute(Command::SetTransform { node: a, transform: Transform { scale: Vec3::new(-1.0, 1.0, 1.0), ..Transform::IDENTITY } }).unwrap();
        let c = map.take_changes();
        rs.apply_changes(&map, &c);
        assert!(render::CullVariant::of(rs.instances[0].double_sided, &rs.instances[0].model).mirrored);
    }

    /// Windungskonvention der mapUS-Meshes: Für Dreiecke (a, b, c) zeigt die Geometrienormale
    /// cross(b − a, c − a) in Richtung der Vertex-Normalen (CCW = Vorderseite)? Flächengewichtet.
    #[test]
    fn map_us_winding_convention() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let map = MapDocument::open(&p).unwrap();
        let (mut ccw, mut cw, mut tris, mut meshes, mut meshes_ccw) = (0f64, 0f64, 0u64, 0, 0);
        for mesh in map.shapes().unwrap().meshes() {
            let Some(nrm) = &mesh.normals else { continue };
            meshes += 1;
            let (mut mc, mut mw) = (0f64, 0f64);
            for t in mesh.indices_u32().chunks_exact(3) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| i as usize);
                if a.max(b).max(c) >= mesh.positions.len() {
                    continue;
                }
                let p = [a, b, c].map(|i| Vec3::from(mesh.positions[i]));
                let g = (p[1] - p[0]).cross(p[2] - p[0]);
                let n = Vec3::from(nrm[a]) + Vec3::from(nrm[b]) + Vec3::from(nrm[c]);
                let area = g.length() as f64;
                if area < 1e-12 || n.length_squared() < 1e-12 {
                    continue;
                }
                tris += 1;
                if g.dot(n) > 0.0 { mc += area } else { mw += area }
            }
            ccw += mc;
            cw += mw;
            if mc >= mw {
                meshes_ccw += 1;
            }
        }
        let f = ccw / (ccw + cw);
        eprintln!(
            "Windung: {tris} Dreiecke in {meshes} Meshes mit Normalen; CCW (Geometrienormale ∥ Vertex-Normale) {:.2} % der Fläche, {meshes_ccw} Meshes überwiegend CCW",
            f * 100.0
        );
        assert!(f > 0.95, "eindeutige Mehrheit CCW");
    }

    /// [GE, Nutzer] terrainDecal projiziert das Mesh aufs Terrain; mit nonRenderable bleibt nur die Projektion.
    /// Beide bekommen einen Slot (Projektion); das Mesh von nonRenderable-Decals ist immer ausgeblendet, das von
    /// `renderedInViewports="false"` nur bei aktiver Projektion und eingeschalteter Option [H].
    #[test]
    fn terrain_decal_shapes_follow_non_renderable() {
        let xml = XML.replace(
            r#"<Shape name="unknownMesh" shapeId="99" nodeId="7"/>"#,
            r#"<Shape name="decalOnly" shapeId="6" terrainDecal="true" nonRenderable="true" nodeId="9"/>
      <Shape name="decalAndMesh" shapeId="6" terrainDecal="true" renderedInViewports="false" nodeId="10"/>"#,
        );
        let map = doc(&xml);
        let mut rs = RenderSync::extract(&map, &table());
        let slot = |rs: &RenderSync, name: &str| rs.slot_node.iter().position(|&n| map.name(n) == name).expect(name);
        let (only, both) = (slot(&rs, "decalOnly"), slot(&rs, "decalAndMesh"));
        assert!(rs.instances[only].hide_mesh && !rs.instances[both].hide_mesh);
        assert_eq!(rs.slot_decal[only].map(|d| (d.non_renderable, d.rendered_in_viewports)), Some((true, true)));
        assert_eq!(rs.slot_decal[both].map(|d| (d.non_renderable, d.rendered_in_viewports)), Some((false, false)));
        assert!(rs.slot_decal.iter().filter(|d| d.is_some()).count() == 2);
        // Projektion aktiv: renderedInViewports=false blendet das Mesh aus
        assert_eq!(rs.apply_decal_visibility(true, true), vec![both as u32]);
        assert!(rs.instances[both].hide_mesh && rs.instances[only].hide_mesh);
        // Option aus bzw. keine Projektion (kein Terrain): Mesh wieder sichtbar, nonRenderable bleibt aus
        assert_eq!(rs.apply_decal_visibility(true, false), vec![both as u32]);
        assert!(rs.apply_decal_visibility(false, true).is_empty());
        assert!(!rs.instances[both].hide_mesh && rs.instances[only].hide_mesh);
    }

    /// Schatten-Proxys (`renderedInViewports="false"` + `castsShadows="true"`, z. B. `proxyMesh` der Bäume) zeichnen
    /// nur im Shadow-Pass [H]; Terrain-Decals mit `renderedInViewports="false"` (ohne Schattenwurf) normal.
    /// castsShadows/receiveShadows gehen in die Instanz.
    #[test]
    fn shadow_proxies_are_shadow_only() {
        let xml = XML.replace(
            r#"<Shape name="unknownMesh" shapeId="99" nodeId="7"/>"#,
            r#"<Shape name="proxyMesh" shapeId="6" castsShadows="true" receiveShadows="false" renderedInViewports="false" nodeId="9"/>
      <Shape name="decalAndMesh" shapeId="6" terrainDecal="true" renderedInViewports="false" castsShadows="false" nodeId="10"/>"#,
        );
        let map = doc(&xml);
        let rs = RenderSync::extract(&map, &table());
        let names: Vec<String> = rs.slot_node.iter().map(|&n| map.name(n)).collect();
        let slot = |name: &str| names.iter().position(|n| n == name).unwrap();
        let proxy = &rs.instances[slot("proxyMesh")];
        assert!(proxy.shadow_only && proxy.casts_shadows && !proxy.receive_shadows);
        let decal = &rs.instances[slot("decalAndMesh")];
        assert!(!decal.shadow_only && !decal.casts_shadows);
    }

    fn map_changes(map: &mut MapDocument) -> ChangeSet {
        map.take_changes()
    }

    /// Merged Mesh (Basegame z. B. `jaguar990TT_vis`): Vertices liegen im lokalen Raum ihres Bones, ein Bone-Index pro
    /// Vertex zeigt in `skinBindNodeIds` (Eintrag 0 = Shape selbst). Jedes Teil folgt der Weltmatrix seines Bones.
    const MERGED_XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Materials>
    <Material name="red" materialId="1" diffuseColor="1 0 0 1"/>
  </Materials>
  <Scene>
    <TransformGroup name="root" translation="10 0 0" nodeId="1">
      <Shape name="merged" shapeId="1" materialIds="1" skinBindNodeIds="2 3" nodeId="2">
        <TransformGroup name="part" translation="0 5 0" nodeId="3"/>
      </Shape>
    </TransformGroup>
  </Scene>
</i3D>"#;

    /// Zwei Dreiecke um den Ursprung ihres Bones: Dreieck 0 an Bone 0 (Shape), Dreieck 1 an Bone 1 (`part`).
    pub(crate) fn merged_mesh() -> shapes::Mesh {
        let tri = [[-1.0, -0.5, 0.0], [1.0, -0.5, 0.0], [0.0, 1.0, 0.0]];
        let positions: Vec<[f32; 3]> = tri.iter().chain(tri.iter()).copied().collect();
        let mut mesh = shapes::Mesh {
            kind: shapes::MeshKind::Shape,
            name: "mergedShape".into(),
            id: 1,
            bounding_sphere: Some([0.0, 0.0, 0.0, 1.0]),
            options: shapes::opt::NO_BIND_POSE | 0x4000_0000,
            vtx_compression: Some(0.0),
            subsets: vec![shapes::Subset { first_vertex: 0, num_vertices: 6, first_index: 0, num_indices: 6, uv_densities: vec![] }],
            material_slots: Some(vec![String::new()]),
            indices: shapes::Indices::U16(vec![0, 1, 2, 3, 4, 5]),
            positions,
            normals: None,
            tangents: None,
            uvs: Default::default(),
            colors: None,
            skin: Some(shapes::Skin::SingleBlend(vec![0, 0, 0, 1, 1, 1])),
            generic: None,
            trailer: shapes::MeshTrailer::None,
            tail: Vec::new(),
        };
        mesh.sync_options();
        mesh
    }

    pub(crate) fn merged_doc() -> MapDocument {
        let mut shapes = shapes::ShapesFile::new(10, 0);
        shapes.entities.push(shapes::Entity::Mesh(merged_mesh()));
        MapDocument::from_document_with_shapes(i3dxml_doc(MERGED_XML), None, PathConfig::default(), Some(shapes))
    }

    #[test]
    fn merged_mesh_parts_follow_their_bones() {
        let mut map = doc_merged_checked();
        let (batch, table) = build_geometry(&map);
        let mut rs = RenderSync::extract(&map, &table);
        let merged = map.find_by_name("merged").unwrap();
        let part = map.find_by_name("part").unwrap();
        let (start, count) = rs.node_slots[&merged];
        assert_eq!(count, 2, "ein Slot pro Bone");
        let slots: Vec<usize> = (start as usize..(start + count) as usize).collect();
        let pos = |rs: &RenderSync, s: usize| rs.instances[s].model.w_axis.truncate();
        assert_eq!(pos(&rs, slots[0]), Vec3::new(10.0, 0.0, 0.0), "Bone 0 = Shape");
        assert_eq!(pos(&rs, slots[1]), Vec3::new(10.0, 5.0, 0.0), "Bone 1 = part");
        for &s in &slots {
            assert_eq!(batch.meshes[rs.instances[s].mesh.0 as usize].index_count, 3, "nur die Dreiecke des eigenen Bones");
        }
        assert_eq!(rs.instances[slots[1]].color, Vec4::new(1.0, 0.0, 0.0, 1.0), "Material des Subsets");

        // Picking trifft das Teil an der Bone-Position und wählt den Shape.
        let ray = |y: f32| crate::picking::Ray { origin: Vec3::new(10.0, y, 10.0), dir: Vec3::NEG_Z };
        let hit = |rs: &RenderSync, map: &MapDocument, y: f32| crate::picking::pick(map, rs, None, &ray(y), Vec3::ZERO, false).map(|h| h.0);
        assert_eq!(hit(&rs, &map, 5.0), Some(merged));
        assert_eq!(hit(&rs, &map, 0.0), Some(merged));
        assert_eq!(hit(&rs, &map, 2.5), None, "zwischen den Teilen ist nichts");

        // Bone verschieben: nur sein Teil folgt, ohne Neuaufbau.
        map.take_changes();
        map.execute(Command::SetTransform { node: part, transform: Transform { translation: Vec3::new(0.0, 8.0, 0.0), ..Transform::IDENTITY } })
            .unwrap();
        let c = map_changes(&mut map);
        let up = rs.apply_changes(&map, &c);
        assert!(!up.rebuild);
        assert_eq!(up.slots, vec![slots[1] as u32]);
        assert_eq!(pos(&rs, slots[1]), Vec3::new(10.0, 8.0, 0.0));
        assert_eq!(hit(&rs, &map, 8.0), Some(merged));
        assert_eq!(hit(&rs, &map, 5.0), None);

        // Bone ausblenden: nur sein Teil verschwindet.
        map.execute(Command::SetVisibility { node: part, visible: false }).unwrap();
        let c = map_changes(&mut map);
        let up = rs.apply_changes(&map, &c);
        assert!(!up.rebuild);
        assert!(rs.instances[slots[0]].visible && !rs.instances[slots[1]].visible);

        // Shape verschieben: Bone 0 und (als Kind) Bone 1 folgen.
        map.execute(Command::SetTransform { node: merged, transform: Transform { translation: Vec3::new(0.0, 0.0, 3.0), ..Transform::IDENTITY } })
            .unwrap();
        let c = map_changes(&mut map);
        rs.apply_changes(&map, &c);
        assert_eq!(pos(&rs, slots[0]), Vec3::new(10.0, 0.0, 3.0));
        assert_eq!(pos(&rs, slots[1]), Vec3::new(10.0, 8.0, 3.0));
    }

    /// Basegame-Beispiel des Nutzers: Die Teile von `jaguar990TT_vis` sitzen an ihren Bones (nur lesen).
    #[test]
    #[ignore]
    fn basegame_jaguar_merged_parts_sit_at_their_bones() {
        let p = std::path::Path::new(
            "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/vehicles/claas/jaguar990TT/jaguar990TT.i3d",
        );
        if !p.exists() {
            return;
        }
        let map = MapDocument::open(p).unwrap();
        let (_, table) = build_geometry(&map);
        let rs = RenderSync::extract(&map, &table);
        let vis = map.find_by_name("jaguar990TT_vis").unwrap();
        let (start, count) = rs.node_slots[&vis];
        eprintln!("jaguar990TT_vis: {count} Slots");
        assert!(count >= 78, "mind. ein Slot pro Bone, {count}");
        let pto = map.find_by_name("ptoFrontLeft").unwrap();
        let slot = (start..start + count).map(|s| s as usize).find(|&s| rs.slot_bone[s] == Some(pto)).expect("Teil von ptoFrontLeft");
        assert_eq!(rs.instances[slot].model, map.world_matrix(pto).unwrap());
        let hoses = map.find_by_name("hoses").unwrap();
        assert!(rs.node_slots[&hoses].1 > 0 && rs.slot_bone[rs.node_slots[&hoses].0 as usize].is_none(), "gewichteter Skin bleibt am Shape");
    }

    fn doc_merged_checked() -> MapDocument {
        let map = merged_doc();
        assert!(map.shape_entity(1).and_then(|e| e.as_mesh()).is_some());
        map
    }

    #[test]
    fn render_relevant_attributes_and_structure_force_rebuild() {
        let mut map = doc(XML);
        let t = table();
        let mut rs = RenderSync::extract(&map, &t);
        map.take_changes();
        let a = map.find_by_name("a").unwrap();
        map.execute(Command::SetAttribute { node: a, name: "materialIds".into(), value: Some("2,2".into()) }).unwrap();
        let c = map.take_changes();
        assert!(rs.apply_changes(&map, &c).rebuild);
        rs = RenderSync::extract(&map, &t);
        assert_eq!(rs.instances[0].color, DEFAULT_COLOR);
        // clipDistance an einer TransformGroup neu gesetzt
        let lod = map.find_by_name("lod").unwrap();
        map.execute(Command::SetAttribute { node: lod, name: "clipDistance".into(), value: Some("50".into()) }).unwrap();
        let c = map.take_changes();
        assert!(rs.apply_changes(&map, &c).rebuild);
        rs = RenderSync::extract(&map, &t);
        map.execute(Command::DeleteNode { node: a }).unwrap();
        let c = map.take_changes();
        assert!(rs.apply_changes(&map, &c).rebuild);
        rs = RenderSync::extract(&map, &t);
        assert_eq!(rs.instances.len(), 3); // LOD0, LOD1 und col
    }

    /// Abgleich pro Knoten muss dasselbe ergeben wie eine vollständige Extraktion.
    #[track_caller]
    pub(crate) fn assert_matches_extraction(sync: &RenderSync, full: &RenderSync) {
        let nodes = |s: &RenderSync| s.node_slots.keys().copied().collect::<std::collections::BTreeSet<_>>();
        assert_eq!(nodes(sync), nodes(full));
        for (n, &(start, count)) in &full.node_slots {
            let (other, other_count) = sync.node_slots[n];
            assert_eq!(count, other_count);
            for (a, b) in (start as usize..).zip(other as usize..(other + count) as usize) {
                assert_eq!(sync.instances[b], full.instances[a]);
                assert_eq!(sync.spheres[b], full.spheres[a]);
                assert_eq!((sync.slot_node[b], sync.slot_shape[b], sync.slot_ref[b], sync.slot_bone[b]), (full.slot_node[a], full.slot_shape[a], full.slot_ref[a], full.slot_bone[a]));
                assert_eq!((sync.slot_local[b], sync.slot_sphere[b], sync.slot_tris[b], sync.slot_decal[b]), (full.slot_local[a], full.slot_sphere[a], full.slot_tris[a], full.slot_decal[a]));
                assert_eq!((sync.slot_lod[b], sync.slot_source[b]), (full.slot_lod[a], full.slot_source[a]));
            }
        }
        let live = (0..sync.instances.len()).filter(|&i| !sync.is_dead(i)).count();
        assert_eq!(live, full.instances.len());
        assert_eq!(sync.dead, sync.instances.len() - live);
        assert!((0..sync.instances.len()).filter(|&i| sync.is_dead(i)).all(|i| !sync.instances[i].visible && sync.instances[i].hide_mesh));
        let bones = |s: &RenderSync| s.bone_slots.iter().filter(|b| !b.1.is_empty()).map(|(&b, v)| (b, v.len())).collect::<BTreeMap<_, _>>();
        assert_eq!(bones(sync), bones(full));
    }

    /// Bug: Das Basegame trennt `materialIds` mit Komma oder Leerzeichen, der Editor verstand nur Kommas.
    #[test]
    fn material_ids_may_be_separated_by_spaces() {
        let table = table();
        let materials = |xml: &str| RenderSync::extract(&doc(xml), &table).instances.iter().map(|i| i.material).collect::<Vec<_>>();
        let commas = materials(XML);
        assert!(XML.contains("materialIds=\"1,2\""));
        assert_eq!(materials(&XML.replace("materialIds=\"1,2\"", "materialIds=\"1 2\"")), commas);
        assert_eq!(materials(&XML.replace("materialIds=\"1,2\"", "materialIds=\"1, 2\"")), commas);
    }

    #[test]
    fn structural_edits_match_a_full_extraction() {
        let table = table();
        let mut map = doc(XML);
        let mut sync = RenderSync::extract(&map, &table);
        map.take_changes();
        let find = |map: &MapDocument, n: &str| map.find_by_name(n).unwrap();
        let (a, lod, lod0) = (find(&map, "a"), find(&map, "lod"), find(&map, "LOD0"));
        let attr = |node, name: &str, value: &str| Command::SetAttribute { node, name: name.into(), value: Some(value.into()) };
        type Edit<'a> = Box<dyn Fn(&mut MapDocument) + 'a>;
        let edits: Vec<Edit> = vec![
            Box::new(|m| { m.selection.set([a]); crate::actions::duplicate_selection(m).unwrap(); }),
            Box::new(|m| { m.move_scene_nodes(&[lod0], Some(lod), None).unwrap(); }),
            Box::new(|m| { m.move_scene_nodes(&[lod0], None, None).unwrap(); }),
            Box::new(|m| { m.move_scene_nodes(&[a], Some(lod), Some(0)).unwrap(); }),
            Box::new(|m| { m.execute(attr(lod, "lodDistance", "0 77")).unwrap(); }),
            Box::new(|m| { m.execute(attr(lod, "weatherPreventMask", "1")).unwrap(); }),
            Box::new(|m| { m.execute(attr(a, "materialIds", "2,2")).unwrap(); }),
            Box::new(|m| { m.selection.set([lod]); crate::actions::duplicate_selection(m).unwrap(); }),
            Box::new(|m| {
                let section = m.document().find(m.document().root(), "Materials");
                let attrs = vec![("name".into(), "neu".into()), ("materialId".into(), "99".into())];
                m.execute(Command::CreateNode { parent: section, index: Some(0), tag: "Material".into(), attrs }).unwrap();
            }),
            Box::new(|m| { m.execute(Command::DeleteNode { node: lod }).unwrap(); }),
            Box::new(|m| { m.undo(); m.execute(Command::DeleteNode { node: a }).unwrap(); }),
        ];
        let mut check = |map: &mut MapDocument, what: &str| {
            let changes = map.take_changes();
            let before = sync.instances.len();
            let up = sync.update(map, &table, None, &changes);
            assert!(!up.rebuild, "{what}");
            assert!(up.slots.iter().all(|&s| (s as usize) < before), "{what}: neue Slots liegen am Ende");
            assert_matches_extraction(&sync, &RenderSync::extract(map, &table));
            sync.sync_selection(map);
            map.selection.clear();
            sync.sync_selection(map);
            sync.instances.len()
        };
        for (i, edit) in edits.iter().enumerate() {
            edit(&mut map);
            check(&mut map, &format!("Schritt {i}"));
        }
        while map.undo() {
            check(&mut map, "Undone");
        }
        while map.redo() {
            check(&mut map, "Redo");
        }
        let len = check(&mut map, "Ende");
        for _ in 0..5 {
            map.undo();
            check(&mut map, "Undone");
            map.redo();
            assert_eq!(check(&mut map, "Redo"), len, "dieselben Slots wieder benutzen");
        }
    }

    #[test]
    fn deleting_and_restoring_bones_matches_a_full_extraction() {
        let mut map = merged_doc();
        let (_, table) = build_geometry(&map);
        let mut sync = RenderSync::extract(&map, &table);
        assert!(!sync.bone_slots.is_empty());
        map.take_changes();
        let part = map.find_by_name("part").unwrap();
        map.execute(Command::DeleteNode { node: part }).unwrap();
        for step in 0..3 {
            let changes = map.take_changes();
            assert!(!sync.update(&map, &table, None, &changes).rebuild);
            assert_matches_extraction(&sync, &RenderSync::extract(&map, &table));
            if step % 2 == 0 { map.undo(); } else { map.redo(); }
        }
    }

    #[test]
    fn moving_groups_updates_only_affected_render_slots() {
        let mut map = doc(r#"<i3D><Scene>
            <TransformGroup name="source">
                <TransformGroup name="moving"><Shape name="inside" shapeId="6" terrainDecal="true"/></TransformGroup>
                <Shape name="other" shapeId="6"/>
            </TransformGroup>
            <TransformGroup name="hidden" visibility="false"/>
        </Scene></i3D>"#);
        let moving = map.find_by_name("moving").unwrap();
        let inside = map.find_by_name("inside").unwrap();
        let other = map.find_by_name("other").unwrap();
        let hidden = map.find_by_name("hidden").unwrap();
        let table = table();
        let mut sync = RenderSync::extract(&map, &table);
        let (start, count) = sync.node_slots[&inside];
        let other_start = sync.node_slots[&other].0;

        assert_eq!(map.move_scene_nodes(&[moving], Some(hidden), None).unwrap(), 1);
        let changes = map.take_changes();
        let update = sync.apply_changes(&map, &changes);
        assert!(!update.rebuild);
        assert_eq!(update.slots, (start..start + count).collect::<Vec<_>>());
        assert!(!update.decal_geometry_changed, "Sichtbarkeit ändert die projizierte Geometrie nicht");
        assert!(!sync.instances[start as usize].visible);
        assert!(sync.instances[other_start as usize].visible);

        assert!(map.undo());
        let changes = map.take_changes();
        let update = sync.apply_changes(&map, &changes);
        assert!(!update.rebuild);
        assert!(sync.instances[start as usize].visible);
    }

    #[test]
    fn reordering_lod_children_refreshes_their_distance_ranges() {
        let mut map = doc(XML);
        let table = table();
        let mut sync = RenderSync::extract(&map, &table);
        let lod = map.find_by_name("lod").unwrap();
        let lod0 = map.find_by_name("LOD0").unwrap();
        map.move_scene_nodes(&[lod0], Some(lod), None).unwrap();
        let changes = map.take_changes();
        assert!(sync.apply_changes(&map, &changes).rebuild);
        sync = RenderSync::extract(&map, &table);
        let slot = sync.node_slots[&lod0].0 as usize;
        assert_eq!(sync.instances[slot].lod.unwrap().min, 20.0);
    }

    #[test]
    #[ignore = "Zeitmessung mit der mapUS-Referenzmap"]
    fn map_us_drop_twenty_fields_timing() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        let mut loaded = crate::loader::load(&path, scene::PathConfig::default(), &|_, _| {}).expect("mapUS");
        let fields = loaded.map.find_by_name("fields").unwrap();
        let children = loaded.map.children(fields);
        assert!(children.len() > 20);
        let nodes = &children[..20];
        let target = crate::actions::DropTarget::After(*children.last().unwrap());
        let start = std::time::Instant::now();
        crate::actions::move_nodes(&mut loaded.map, nodes, target).unwrap();
        let changes = loaded.map.take_changes();
        let model = start.elapsed();
        let start = std::time::Instant::now();
        let update = loaded.sync.apply_changes(&loaded.map, &changes);
        if update.rebuild {
            loaded.sync = RenderSync::extract(&loaded.map, &loaded.table);
        }
        let instances = start.elapsed();
        let start = std::time::Instant::now();
        if update.rebuild || update.decal_geometry_changed || update.terrain.is_some() {
            std::hint::black_box(crate::terrain_decals::build(&loaded.map, &mut loaded.sync, None, loaded.terrain.as_ref()));
        }
        let decals = start.elapsed();
        eprintln!("20 Felder: Modell {model:.1?}, Instanzen {instances:.1?}, Terrain-Decals {decals:.1?}, Vollextraktion {}", update.rebuild);
        assert!(!update.rebuild);
        assert!(update.slots.is_empty(), "reines Umsortieren ändert keine Instanzdaten");
    }

    #[test]
    fn material_attribute_edits_keep_instances() {
        let mut map = doc(XML);
        let t = table();
        let mut rs = RenderSync::extract(&map, &t);
        map.take_changes();
        let red = map.material(1).unwrap().node;
        map.execute(Command::SetAttribute { node: red, name: "diffuseColor".into(), value: Some("0 1 0 1".into()) }).unwrap();
        let c = map.take_changes();
        assert!(c.materials_changed);
        assert!(!rs.apply_changes(&map, &c).rebuild, "nur die Materialtabelle ändert sich");
        // neues Material verschiebt keine Positionen (angehängt) – Reihenfolge der ids ändert sich aber
        let mats = map.document().find(map.document().root(), "Materials").unwrap();
        map.execute(Command::CreateNode { parent: Some(mats), index: Some(0), tag: "Material".into(), attrs: vec![("materialId".into(), "9".into())] })
            .unwrap();
        let c = map.take_changes();
        assert!(rs.apply_changes(&map, &c).rebuild);
    }

    #[test]
    fn selection_highlights_subtree() {
        let mut map = doc(XML);
        let mut rs = RenderSync::extract(&map, &table());
        let lod = map.find_by_name("lod").unwrap();
        map.selection.set([lod]);
        let mut changed = rs.sync_selection(&map);
        changed.sort();
        assert_eq!(changed, vec![2, 3]);
        assert!(rs.instances[2].selected && !rs.instances[0].selected);
        assert!(rs.sync_selection(&map).is_empty(), "unverändert");
        map.selection.set([map.find_by_name("a").unwrap()]);
        let mut changed = rs.sync_selection(&map);
        changed.sort();
        assert_eq!(changed, vec![0, 1, 2, 3]);
        assert!(!rs.instances[2].selected && rs.instances[1].selected);
    }

    #[test]
    fn hidden_mesh_highlight_follows_explicit_selection() {
        let mut map = doc(XML);
        let mut rs = RenderSync::extract(&map, &table());
        let root = map.find_by_name("root").unwrap();
        let collision = map.find_by_name("col").unwrap();
        let slot = rs.node_slots[&collision].0 as usize;
        assert!(rs.instances[slot].hide_mesh);

        map.selection.set([root]);
        rs.sync_selection(&map);
        assert!(rs.instances[slot].selected && !rs.instances[slot].highlight_hidden);

        map.selection.set([root, collision]);
        assert_eq!(rs.sync_selection(&map), [slot as u32]);
        assert!(rs.instances[slot].highlight_hidden && rs.instances[slot].hide_mesh);

        map.selection.set([root]);
        assert_eq!(rs.sync_selection(&map), [slot as u32]);
        assert!(!rs.instances[slot].highlight_hidden);

        map.execute(Command::SetVisibility { node: root, visible: false }).unwrap();
        let changes = map.take_changes();
        rs.apply_changes(&map, &changes);
        assert_eq!(rs.sync_selection(&map).len(), rs.instances.len());
        assert!(rs.instances.iter().all(|i| i.highlight_hidden && !i.visible));
    }

    /// Tangenten-Konvention der mapUS-Meshes (Option 0x080, f32[4]): Zeigt `xyz` entlang dP/du und ist
    /// `w · cross(N, T)` = dP/dv? Statistik über alle Dreiecke mit UV0 und Tangenten (flächengewichtet).
    #[test]
    fn map_us_tangent_convention() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let map = MapDocument::open(&p).unwrap();
        let (mut t_du, mut t_neg, mut b_dv, mut b_neg, mut meshes) = (0f64, 0f64, 0f64, 0f64, 0);
        for mesh in map.shapes().unwrap().meshes() {
            let (Some(tan), Some(nrm), Some(uv)) = (&mesh.tangents, &mesh.normals, &mesh.uvs[0]) else { continue };
            meshes += 1;
            let idx = mesh.indices_u32();
            for t in idx.chunks_exact(3) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| i as usize);
                if c.max(a).max(b) >= mesh.positions.len() {
                    continue;
                }
                let p = [a, b, c].map(|i| Vec3::from(mesh.positions[i]));
                let w = [a, b, c].map(|i| render::glam::Vec2::from(uv[i]));
                let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
                let (d1, d2) = (w[1] - w[0], w[2] - w[0]);
                let det = d1.x * d2.y - d2.x * d1.y;
                if det.abs() < 1e-12 {
                    continue;
                }
                let dpdu = (e1 * d2.y - e2 * d1.y) / det;
                let dpdv = (e2 * d1.x - e1 * d2.x) / det;
                let area = e1.cross(e2).length() as f64;
                let n = Vec3::from(nrm[a]);
                let tv = render::glam::Vec4::from(tan[a]);
                let tt = tv.truncate();
                let bb = n.cross(tt) * tv.w;
                if tt.dot(dpdu) > 0.0 { t_du += area } else { t_neg += area }
                if bb.dot(dpdv) > 0.0 { b_dv += area } else { b_neg += area }
            }
        }
        let tf = t_du / (t_du + t_neg);
        let bf = b_dv / (b_dv + b_neg);
        eprintln!("{meshes} Meshes mit Tangenten: T·dP/du > 0 für {:.1} %, w·(N×T)·dP/dv > 0 für {:.1} % der Fläche", tf * 100.0, bf * 100.0);
        assert!(tf > 0.9, "Tangente = dP/du");
        assert!(!(0.1..=0.9).contains(&bf), "eindeutiges Vorzeichen");
    }

    /// Alpha-Masken (≤ 256 px) der Diffuse Maps von Alpha-Test-Materialien (ohne Blending/Custom-Shader) und
    /// die Mesh-Subsets, die sie verwenden: (shapeId, Subset, materialId).
    /// Alpha-Maske: Breite, Höhe, Alpha-Werte (zeilenweise, Zeile 0 = erste gespeicherte Zeile).
    pub(crate) type AlphaMask = (u32, u32, Vec<u8>);

    /// (shapeId, Subset, materialId) der Alpha-Test-Geometrie.
    pub(crate) type AlphaSubset = (u32, usize, u32);

    pub(crate) fn alpha_test_subsets(map: &MapDocument) -> (Vec<AlphaSubset>, HashMap<u32, AlphaMask>) {
        use render::assets::{self, LoadOptions};
        let mut pairs: HashMap<(u32, usize), u32> = HashMap::new();
        // terrainDecal-Shapes werden aufs Terrain projiziert (eigene Pipeline, crate::terrain_decals) – nicht
        // Gegenstand dieser Alpha-Deckungs-Messung (UV-Konvention dort: map_us_terrain_decal_uv_convention).
        let mut terrain_decal = HashSet::new();
        for &n in map.nodes() {
            let Some(inst) = map.render_instance(n) else { continue };
            if map.attr(n, "terrainDecal").as_deref() == Some("true") {
                terrain_decal.insert(inst.shape_id);
            }
            for (i, &m) in inst.material_ids.iter().enumerate() {
                pairs.entry((inst.shape_id, i)).or_insert(m);
            }
        }
        pairs.retain(|(s, _), _| !terrain_decal.contains(s));
        let mut masks = HashMap::new();
        for &mat in pairs.values() {
            if masks.contains_key(&mat) {
                continue;
            }
            let mask = (|| {
                let m = map.material(mat)?;
                if m.alpha_blending || m.custom_shader_file.is_some() {
                    return None;
                }
                let p = assets::resolve_texture_path(&map.file(m.diffuse_file?)?.path)?;
                let t = assets::load_texture(&p, &LoadOptions { max_size: 256 }).ok()?;
                if !t.alpha_info()?.is_used() {
                    return None;
                }
                let px = t.decode_level(0).ok()?;
                Some((t.width, t.height, px.chunks_exact(4).map(|c| c[3]).collect::<Vec<u8>>()))
            })();
            if let Some(mk) = mask {
                masks.insert(mat, mk);
            }
        }
        let mut list: Vec<AlphaSubset> =
            pairs.into_iter().filter(|(_, m)| masks.contains_key(m)).map(|((s, i), m)| (s, i, m)).collect();
        list.sort_unstable();
        (list, masks)
    }

    /// Flächengewichtete Alpha-Abdeckung eines Mesh-Subsets: Anteil von Stichproben (baryzentrisches Raster
    /// über jedes Dreieck, gewichtet mit der UV-Fläche), die auf Texel mit Alpha ≥ 0,5 fallen. `conv` bildet
    /// die UV der `.i3d.shapes` auf die Textur-Koordinate ab (wgpu: `v = 0` = erste gespeicherte Zeile).
    /// Dreiecke, die über mehr als eine Kachel reichen (Gitter, Netze), zählen nicht. `None` ohne Fläche.
    pub(crate) fn subset_alpha_coverage(
        mesh: &shapes::Mesh,
        sub: usize,
        (w, h, a): &AlphaMask,
        conv: &dyn Fn([f32; 2]) -> [f32; 2],
    ) -> Option<f64> {
        const N: usize = 6;
        let uv = mesh.uvs[0].as_ref()?;
        let s = mesh.subsets.get(sub)?;
        let idx = mesh.indices_u32();
        let slice = idx.get(s.first_index as usize..(s.first_index + s.num_indices) as usize)?;
        let (mut hit, mut total) = (0f64, 0f64);
        for t in slice.chunks_exact(3) {
            let Some(c) = t.iter().map(|&i| uv.get(i as usize).map(|&q| conv(q))).collect::<Option<Vec<_>>>() else { continue };
            let ext = |k: usize| c.iter().map(|q| q[k]).fold(f32::MIN, f32::max) - c.iter().map(|q| q[k]).fold(f32::MAX, f32::min);
            let area = ((c[1][0] - c[0][0]) * (c[2][1] - c[0][1]) - (c[2][0] - c[0][0]) * (c[1][1] - c[0][1])).abs() as f64 * 0.5;
            if ext(0) > 1.0 || ext(1) > 1.0 || area < 1e-9 {
                continue;
            }
            let (mut th, mut tn) = (0u32, 0u32);
            for i in 0..N {
                for j in 0..N - i {
                    let (b1, b2) = ((i as f32 + 1.0 / 3.0) / N as f32, (j as f32 + 1.0 / 3.0) / N as f32);
                    let b0 = 1.0 - b1 - b2;
                    let u = b0 * c[0][0] + b1 * c[1][0] + b2 * c[2][0];
                    let v = b0 * c[0][1] + b1 * c[1][1] + b2 * c[2][1];
                    let x = ((u.rem_euclid(1.0) * *w as f32) as u32).min(w - 1);
                    let y = ((v.rem_euclid(1.0) * *h as f32) as u32).min(h - 1);
                    tn += 1;
                    th += (a[(y * w + x) as usize] >= 128) as u32;
                }
            }
            hit += area * th as f64 / tn as f64;
            total += area;
        }
        (total > 0.0).then(|| hit / total)
    }

    /// [Nutzer-Bug: Schild/Zaun falsch texturiert, gespiegelte Schrift] Die UV-Konvention, mit der wir die
    /// Geometrie für die GPU aufbereiten ([`render::geometry::gpu_uv`]), muss die Dreiecke von
    /// Alpha-Test-Meshes (Zäune, Laub, Netze, Decals) auf die deckenden Texel legen – Modellierer schneiden
    /// die Geometrie an der Alpha-Kontur zu. Geprüft gegen die an V gespiegelte Alternative: In der Mehrheit
    /// der Mesh-Subsets mit deutlichem Unterschied muss unsere Konvention vorn liegen.
    #[test]
    fn map_us_uv_convention_hits_opaque_texels() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let map = MapDocument::open(&p).unwrap();
        let (list, masks) = alpha_test_subsets(&map);
        let ours = render::geometry::gpu_uv;
        let mirrored = |uv: [f32; 2]| {
            let [u, v] = ours(uv);
            [u, 1.0 - v]
        };
        let (mut better, mut worse, mut tie, mut sum_ours, mut sum_mirr, mut n) = (0, 0, 0, 0f64, 0f64, 0);
        for (shape, sub, mat) in list {
            let Some(mesh) = map.shape_entity(shape).and_then(shapes::Entity::as_mesh) else { continue };
            let mask = &masks[&mat];
            let (Some(a), Some(b)) = (subset_alpha_coverage(mesh, sub, mask, &ours), subset_alpha_coverage(mesh, sub, mask, &mirrored))
            else {
                continue;
            };
            n += 1;
            sum_ours += a;
            sum_mirr += b;
            if a > b + 0.1 {
                better += 1;
            } else if b > a + 0.1 {
                worse += 1;
            } else {
                tie += 1;
            }
        }
        eprintln!(
            "Alpha-Abdeckung über {n} Mesh-Subsets: gpu_uv Ø {:.1} %, gespiegelt Ø {:.1} %; gpu_uv deutlich besser in {better}, schlechter in {worse}, gleich in {tie}",
            sum_ours / n as f64 * 100.0,
            sum_mirr / n as f64 * 100.0
        );
        assert!(n > 50, "genug Alpha-Test-Geometrie gefunden");
        assert!(better > 3 * worse, "gpu_uv muss die deckenden Texel treffen: besser {better}, schlechter {worse}");
        assert!(sum_ours > sum_mirr + 0.05 * n as f64, "Ø-Abdeckung deutlich über der gespiegelten Variante");
    }

    /// Tangentenrahmen der für die GPU aufbereiteten Vertices ([`build_geometry`]): Der Shader nimmt
    /// `T = dP/du` und `B = w · (N × T) = dP/dv` *in Sampling-Koordinaten* an (wie der Fallback über
    /// Bildschirm-Ableitungen). Wird V für die GPU gespiegelt, muss das Vorzeichen `w` mitgedreht werden.
    #[test]
    fn map_us_gpu_tangent_frame_matches_gpu_uv() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let map = MapDocument::open(&p).unwrap();
        let (batch, _) = build_geometry(&map);
        let (mut t_ok, mut t_bad, mut b_ok, mut b_bad) = (0f64, 0f64, 0f64, 0f64);
        for r in &batch.meshes {
            let idx = &batch.indices[r.first_index as usize..(r.first_index + r.index_count) as usize];
            for t in idx.chunks_exact(3) {
                let v = [t[0], t[1], t[2]].map(|i| &batch.vertices[(i as i32 + r.base_vertex) as usize]);
                if v[0].tangent[3] == 0.0 {
                    continue;
                }
                let p = v.map(|x| Vec3::from(x.position));
                let w = v.map(|x| render::glam::Vec2::from(x.uv));
                let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
                let (d1, d2) = (w[1] - w[0], w[2] - w[0]);
                let det = d1.x * d2.y - d2.x * d1.y;
                if det.abs() < 1e-12 {
                    continue;
                }
                let dpdu = (e1 * d2.y - e2 * d1.y) / det;
                let dpdv = (e2 * d1.x - e1 * d2.x) / det;
                let area = e1.cross(e2).length() as f64;
                let tv = Vec4::from(v[0].tangent);
                let b = Vec3::from(v[0].normal).cross(tv.truncate()) * tv.w;
                if tv.truncate().dot(dpdu) > 0.0 { t_ok += area } else { t_bad += area }
                if b.dot(dpdv) > 0.0 { b_ok += area } else { b_bad += area }
            }
        }
        let (tf, bf) = (t_ok / (t_ok + t_bad), b_ok / (b_ok + b_bad));
        eprintln!("GPU-Vertices: T·dP/du > 0 für {:.1} %, w·(N×T)·dP/dv > 0 für {:.1} % der Fläche", tf * 100.0, bf * 100.0);
        assert!(tf > 0.9, "T = dP/du");
        assert!(bf > 0.9, "B = w·(N×T) = dP/dv in Sampling-Koordinaten");
    }

    #[test]
    fn billboard_shader_materials_are_flagged() {
        let xml = XML
            .replace("<Materials>", r#"<Files><File fileId="12" filename="$data/shaders/billboardSemiOctahedronShader.xml"/><File fileId="4" filename="$data/shaders/treeBranchShader.xml"/></Files>
  <Materials>"#)
            .replace(r#"<Material name="tex" materialId="2"/>"#, r#"<Material name="bb" materialId="2" customShaderId="12"/><Material name="branch" materialId="3" customShaderId="4"/>"#);
        let map = doc(&xml);
        assert!(is_billboard_material(&map, 2) && !is_billboard_material(&map, 3) && !is_billboard_material(&map, 1));
        let rs = RenderSync::extract(&map, &table());
        let bb: Vec<bool> = rs.instances.iter().map(|i| i.billboard).collect();
        assert_eq!(bb, [false, true, true, true, false], "Subset 2 von a, LOD0, LOD1 nutzen Material 2");
        assert!(rs.instances[1].double_sided);
    }

    /// Nutzer-Bug: F sprang bei Gruppen, die nur nicht gerenderte Meshes enthalten (mapUS: „collisions“,
    /// „ShipStatic_vehicleBarge01“ ohne geladene Referenz), auf den Node-Ursprung statt aufs Mesh.
    #[test]
    fn focus_bounds_use_non_rendered_meshes_when_nothing_else_is_there() {
        let xml = XML.replace(
            r#"<TerrainTransformGroup"#,
            r#"<TransformGroup name="collisions" translation="50 0 0" nodeId="9"><Shape name="col2" shapeId="6" translation="0 7 0" nonRenderable="true" nodeId="10"/></TransformGroup>
    <TerrainTransformGroup"#,
        );
        let map = doc(&xml);
        let rs = RenderSync::extract(&map, &table());
        let b = rs.bounds_of(&map, &[map.find_by_name("collisions").unwrap()]).unwrap();
        assert!(b.truncate().abs_diff_eq(Vec3::new(50.0, 7.0, 0.0), 1e-5), "{b}");
        // Gruppen mit sichtbaren Meshes lassen nonRenderable-Kinder weiterhin außen vor
        let b = rs.bounds_of(&map, &[map.find_by_name("root").unwrap()]).unwrap();
        assert!(b.truncate().abs_diff_eq(Vec3::new(10.0, 0.0, 2.5), 1e-5), "{b}");
    }

    /// Nutzer-Wunsch: F fokussiert bei Splines deren Punkte (Splines haben kein Mesh, vorher: Ursprung).
    #[test]
    fn focus_bounds_of_spline_cover_its_points() {
        let mut map = doc(XML);
        let n = map.insert_object(scene::InsertKind::Spline).unwrap();
        map.set_spline_points(n, vec![[0.0, 0.0, 0.0], [20.0, 0.0, 10.0], [40.0, 0.0, 0.0]]).unwrap();
        let t = Transform { translation: Vec3::new(100.0, 3.0, 0.0), ..map.local_transform(n) };
        map.execute(Command::SetTransform { node: n, transform: t }).unwrap();
        let rs = RenderSync::extract(&map, &table());
        let b = rs.bounds_of(&map, &[n]).unwrap();
        assert!(b.truncate().abs_diff_eq(Vec3::new(120.0, 3.0, 5.0), 1e-4), "{b}");
        assert!(b.w >= 20.0, "alle Punkte im Bild: {b}");
        // Gruppe mit Spline: die Spline zählt mit
        let g = map.insert_object(scene::InsertKind::TransformGroup).unwrap();
        map.execute(Command::MoveNode { node: n, new_parent: Some(g), index: None, keep_world: true }).unwrap();
        let rs = RenderSync::extract(&map, &table());
        let b = rs.bounds_of(&map, &[g]).unwrap();
        assert!(b.truncate().abs_diff_eq(Vec3::new(120.0, 3.0, 5.0), 1e-4), "{b}");
    }

    #[test]
    fn bounds_and_merge() {
        let map = doc(XML);
        let rs = RenderSync::extract(&map, &table());
        let b = rs.bounds_of(&map, &[map.find_by_name("lod").unwrap()]).unwrap();
        assert!(b.truncate().abs_diff_eq(Vec3::new(10.0, 0.0, 5.0), 1e-5));
        let b = rs.bounds_of(&map, &[map.find_by_name("terrain").unwrap()]).unwrap();
        assert_eq!(b.truncate(), Vec3::ZERO);
        let m = merge_spheres(&[Vec4::new(-1.0, 0.0, 0.0, 1.0), Vec4::new(3.0, 0.0, 0.0, 1.0)]).unwrap();
        assert_eq!(m, Vec4::new(1.0, 0.0, 0.0, 3.0));
    }
}
