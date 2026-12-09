//! Brücke Dokument → Renderer, ohne GPU (testbar).
//!
//! - [`build_geometry`]: alle Meshes der `.i3d.shapes` in einen [`GeometryBatch`] (ein Bereich pro Subset)
//!   + [`MeshTable`] (shapeId → MeshIds).
//! - [`RenderSync::extract`]: Shape-Nodes → [`SceneInstance`]s (Slot = Index), inkl. Farbe aus dem Material,
//!   eigener `clipDistance` (nicht vererbt, GE-Test T6) und LOD-Bereich aus `lodDistance` der Eltern-TransformGroup.
//! - [`RenderSync::apply_changes`]: inkrementelle Updates nach [`scene::ChangeSet`]; strukturelle Änderungen
//!   verlangen einen Neuaufbau.
//! - [`RenderSync::sync_selection`]: Hervorhebung der Auswahl (ausgewählte Nodes samt Teilbaum).

use std::collections::{HashMap, HashSet};

use render::glam::{Mat4, Vec3, Vec4};
use render::{world_sphere, GeometryBatch, LodRange, MeshId, MeshPart, SceneInstance};
use scene::{ChangeSet, MapDocument, NodeId, NodeKind};

/// Standardfarbe ohne `diffuseColor` (linear).
pub const DEFAULT_COLOR: Vec4 = Vec4::new(0.3, 0.3, 0.29, 1.0);

/// Meshes einer shapeId.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeMeshes {
    /// Ein Eintrag pro Subset (`None` = ungültiges Subset, wird nicht gezeichnet).
    pub parts: Vec<Option<MeshId>>,
    /// Lokale Bounding-Sphere des ganzen Meshes.
    pub sphere: Vec4,
}

#[derive(Clone, Debug, Default)]
pub struct MeshTable {
    pub shapes: HashMap<u32, ShapeMeshes>,
    /// Statistik der Subset-Indexierung: Indizes absolut (bezogen auf das ganze Mesh) bzw. relativ zu
    /// `firstVertex`.
    pub subsets_absolute: usize,
    pub subsets_relative: usize,
}

/// Lädt alle Mesh-Entities (Typ 1/4/5) in einen Batch. Splines/NavMeshes werden (noch) nicht gezeichnet.
pub fn build_geometry(map: &MapDocument) -> (GeometryBatch, MeshTable) {
    let mut batch = GeometryBatch::default();
    let mut table = MeshTable::default();
    let Some(shapes) = map.shapes() else { return (batch, table) };
    for mesh in shapes.meshes() {
        let indices = mesh.indices_u32();
        let n = mesh.positions.len() as u32;
        let mut parts = Vec::new();
        if mesh.subsets.is_empty() {
            parts.push(MeshPart { first_index: 0, index_count: indices.len() as u32, base_vertex: 0 });
        }
        for s in &mesh.subsets {
            let slice = indices.get(s.first_index as usize..(s.first_index + s.num_indices) as usize).unwrap_or(&[]);
            let (lo, hi) = slice.iter().fold((u32::MAX, 0), |(a, b), &i| (a.min(i), b.max(i)));
            // [H] Subset-Indizes sind absolut (liegen in firstVertex..firstVertex+numVertices);
            // Fallback: relativ zu firstVertex.
            let in_abs = !slice.is_empty() && lo >= s.first_vertex && hi < s.first_vertex + s.num_vertices;
            let base = if in_abs || s.first_vertex == 0 || slice.is_empty() || hi + s.first_vertex >= n { 0 } else { s.first_vertex };
            if s.first_vertex > 0 && in_abs {
                table.subsets_absolute += 1;
            } else if base > 0 {
                table.subsets_relative += 1;
            }
            parts.push(MeshPart { first_index: s.first_index, index_count: s.num_indices, base_vertex: base });
        }
        let ids = batch.push_mesh(&mesh.positions, mesh.normals.as_deref(), mesh.uvs[0].as_deref(), mesh.tangents.as_deref(), &indices, &parts);
        let sphere = render::geometry::bounding_sphere(&mesh.positions);
        table.shapes.insert(mesh.id, ShapeMeshes { parts: ids, sphere });
    }
    (batch, table)
}

/// Snapshot der Attribute, die die Extraktion beeinflussen (für die Entscheidung Update vs. Neuaufbau).
#[derive(Clone, Debug, PartialEq)]
struct NodeSig {
    shape_id: Option<String>,
    material_ids: Option<String>,
    non_renderable: Option<String>,
    clip: Option<String>,
    lod: Option<String>,
}

impl NodeSig {
    fn read(map: &MapDocument, n: NodeId) -> NodeSig {
        let d = map.document();
        let g = |k: &str| d.get_raw(n, k).map(str::to_string);
        NodeSig {
            shape_id: g("shapeId"),
            material_ids: g("materialIds"),
            non_renderable: g("nonRenderable"),
            clip: g("clipDistance"),
            lod: g("lodDistance"),
        }
    }

    fn is_empty(&self) -> bool {
        self.shape_id.is_none() && self.clip.is_none() && self.lod.is_none()
    }
}

/// LOD-Zugehörigkeit: (LOD-Gruppe, min, max).
type LodSlot = Option<(NodeId, f32, f32)>;

/// Abgeleitete Render-Instanzen eines Dokuments.
#[derive(Clone, Debug, Default)]
pub struct RenderSync {
    pub instances: Vec<SceneInstance>,
    /// Bounding-Sphere (Welt) pro Slot.
    pub spheres: Vec<Vec4>,
    pub slot_node: Vec<NodeId>,
    /// shapeId pro Slot.
    pub slot_shape: Vec<u32>,
    slot_lod: Vec<Option<NodeId>>,
    /// Slots eines Shape-Nodes (zusammenhängend).
    pub node_slots: HashMap<NodeId, (u32, u32)>,
    sigs: HashMap<NodeId, NodeSig>,
    /// Hervorgehobene Shape-Nodes.
    highlighted: HashSet<NodeId>,
    /// TerrainTransformGroup (für Transform-/Sichtbarkeitsupdates).
    pub terrain: Option<NodeId>,
    /// materialIds in Dokumentreihenfolge beim Extrahieren (Instanzen speichern Positionen darin).
    material_ids: Vec<u32>,
}

/// Ergebnis von [`RenderSync::apply_changes`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncUpdate {
    /// Alles neu extrahieren ([`RenderSync::extract`]) und hochladen.
    pub rebuild: bool,
    /// Geänderte Slots (Instanzdaten in `instances`).
    pub slots: Vec<u32>,
    /// Terrain-Weltmatrix/Sichtbarkeit geändert.
    pub terrain: Option<(Mat4, bool)>,
}

fn parse_f32(s: Option<String>) -> Option<f32> {
    s.and_then(|v| v.trim().parse().ok())
}

impl RenderSync {
    pub fn extract(map: &MapDocument, table: &MeshTable) -> RenderSync {
        let mut rs = RenderSync { material_ids: map.materials().iter().map(|m| m.material_id).collect(), ..Default::default() };
        let nodes = map.nodes();
        let size = nodes.iter().map(|n| n.index() + 1).max().unwrap_or(0);
        let mut lod: Vec<LodSlot> = vec![None; size];
        for &n in nodes {
            let parent = map.parent(n);
            let pl = parent.and_then(|p| lod[p.index()]);
            let sig = NodeSig::read(map, n);
            if lod[n.index()].is_none() {
                lod[n.index()] = pl;
            }
            if let Some(ld) = &sig.lod {
                let dists: Vec<f32> = ld.split_ascii_whitespace().filter_map(|v| v.parse().ok()).collect();
                for (i, c) in map.children(n).into_iter().enumerate() {
                    let Some(&min) = dists.get(i) else { break };
                    let max = dists.get(i + 1).copied().unwrap_or(f32::INFINITY);
                    lod[c.index()] = Some((n, min, max));
                }
            }
            if !sig.is_empty() {
                rs.sigs.insert(n, sig);
            }
            match map.kind(n) {
                NodeKind::TerrainTransformGroup if rs.terrain.is_none() => rs.terrain = Some(n),
                NodeKind::Shape => {}
                _ => continue,
            }
            let Some(inst) = map.render_instance(n) else { continue };
            if inst.non_renderable {
                continue;
            }
            let Some(meshes) = table.shapes.get(&inst.shape_id) else { continue };
            let start = rs.instances.len() as u32;
            let visible = map.is_visible(n);
            for (i, part) in meshes.parts.iter().enumerate() {
                let Some(mesh) = part else { continue };
                let mat = inst.material_ids.get(i).or(inst.material_ids.last()).copied();
                let color = mat
                    .and_then(|m| map.material(m))
                    .and_then(|m| m.diffuse_color)
                    .map_or(DEFAULT_COLOR, |c| Vec4::new(c[0], c[1], c[2], 1.0));
                let lod_info = lod[n.index()];
                let mut si = SceneInstance::new(*mesh, inst.world);
                si.color = color;
                // Renderer-Material: Position in map.materials() + 1 (0 = Standardmaterial)
                si.material = mat.and_then(|m| map.material_position(m)).map_or(0, |p| p as u32 + 1);
                // [GE, T6] nur die eigene clipDistance zählt, keine Vererbung von TransformGroups
                si.clip_distance = parse_f32(map.attr(n, "clipDistance")).filter(|&c| c > 0.0).unwrap_or(f32::INFINITY);
                si.visible = visible;
                si.double_sided = inst.double_sided;
                si.lod = lod_info.map(|(g, min, max)| LodRange { center: group_center(map, g), min, max });
                rs.instances.push(si);
                rs.spheres.push(world_sphere(&inst.world, meshes.sphere));
                rs.slot_node.push(n);
                rs.slot_shape.push(inst.shape_id);
                rs.slot_lod.push(lod_info.map(|l| l.0));
            }
            let count = rs.instances.len() as u32 - start;
            if count > 0 {
                rs.node_slots.insert(n, (start, count));
            }
        }
        rs
    }

    /// Übernimmt Änderungen. Bei `rebuild` sind `instances` veraltet – der Aufrufer extrahiert neu.
    pub fn apply_changes(&mut self, map: &MapDocument, table: &MeshTable, changes: &ChangeSet) -> SyncUpdate {
        let mut up = SyncUpdate::default();
        // Material-Attribute ändern nur die Materialtabelle; neue/entfernte/umsortierte Materialien
        // verschieben die Indizes der Instanzen → Neuaufbau.
        let materials_moved = changes.materials_changed
            && !map.materials().iter().map(|m| m.material_id).eq(self.material_ids.iter().copied());
        if changes.structure_changed || materials_moved {
            up.rebuild = true;
            return up;
        }
        for &n in &changes.attributes_changed {
            if !map.is_node(n) {
                continue;
            }
            let sig = NodeSig::read(map, n);
            let old = self.sigs.get(&n);
            let same = match old {
                Some(o) => *o == sig,
                None => sig.is_empty(),
            };
            if !same {
                up.rebuild = true;
                return up;
            }
        }
        let mut touched = HashSet::new();
        // doubleSided wirkt nur auf die Pipeline-Wahl → Instanz-Update statt Neuaufbau
        for &n in &changes.attributes_changed {
            let Some(&(start, count)) = self.node_slots.get(&n) else { continue };
            let ds = map.attr(n, "doubleSided").as_deref() == Some("true");
            for s in start..start + count {
                let inst = &mut self.instances[s as usize];
                if inst.double_sided != ds {
                    inst.double_sided = ds;
                    if touched.insert(s) {
                        up.slots.push(s);
                    }
                }
            }
        }
        for &n in &changes.transforms_changed {
            if Some(n) == self.terrain {
                if let Some(m) = map.world_matrix(n) {
                    up.terrain = Some((m, map.is_visible(n)));
                }
            }
            let Some(&(start, count)) = self.node_slots.get(&n) else { continue };
            let Some(world) = map.world_matrix(n) else { continue };
            let visible = map.is_visible(n);
            let Some(meshes) = self.slot_shape.get(start as usize).and_then(|s| table.shapes.get(s)) else { continue };
            for s in start..start + count {
                let i = s as usize;
                let inst = &mut self.instances[i];
                inst.model = world;
                inst.visible = visible;
                if let (Some(l), Some(g)) = (&mut inst.lod, self.slot_lod[i]) {
                    l.center = group_center(map, g);
                }
                self.spheres[i] = world_sphere(&world, meshes.sphere);
                if touched.insert(s) {
                    up.slots.push(s);
                }
            }
        }
        up
    }

    /// Hervorhebung an `map.selection` anpassen (ausgewählte Nodes inkl. Teilbaum). Gibt geänderte Slots zurück.
    pub fn sync_selection(&mut self, map: &MapDocument) -> Vec<u32> {
        let mut now = HashSet::new();
        for &sel in map.selection.nodes() {
            for &n in map.subtree(sel) {
                if self.node_slots.contains_key(&n) {
                    now.insert(n);
                }
            }
        }
        if now == self.highlighted {
            return Vec::new();
        }
        let mut changed = Vec::new();
        for (&n, on) in self.highlighted.difference(&now).map(|n| (n, false)).chain(now.difference(&self.highlighted).map(|n| (n, true))) {
            if let Some(&(start, count)) = self.node_slots.get(&n) {
                for s in start..start + count {
                    self.instances[s as usize].selected = on;
                    changed.push(s);
                }
            }
        }
        self.highlighted = now;
        changed
    }

    /// Bounding-Sphere (Welt) über alle Slots im Teilbaum der Nodes; ohne Shapes: Node-Positionen.
    pub fn bounds_of(&self, map: &MapDocument, nodes: &[NodeId]) -> Option<Vec4> {
        let mut spheres = Vec::new();
        for &sel in nodes {
            let before = spheres.len();
            for &n in map.subtree(sel) {
                if let Some(&(start, count)) = self.node_slots.get(&n) {
                    spheres.extend_from_slice(&self.spheres[start as usize..(start + count) as usize]);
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
        t.shapes.insert(5, ShapeMeshes { parts: vec![Some(MeshId(0)), Some(MeshId(1))], sphere: s });
        t.shapes.insert(6, ShapeMeshes { parts: vec![Some(MeshId(2))], sphere: s });
        t
    }

    #[test]
    fn extraction_reads_colors_clip_and_lod() {
        let map = doc(XML);
        let rs = RenderSync::extract(&map, &table());
        // a: 2 Subsets, LOD0, LOD1; col (nonRenderable) und unknownMesh fehlen
        assert_eq!(rs.instances.len(), 4);
        let names: Vec<String> = rs.slot_node.iter().map(|&n| map.name(n)).collect();
        assert_eq!(names, ["a", "a", "LOD0", "LOD1"]);
        assert_eq!(rs.instances[0].color, Vec4::new(1.0, 0.0, 0.0, 1.0));
        assert_eq!(rs.instances[1].color, DEFAULT_COLOR);
        assert_eq!(rs.instances.iter().map(|i| i.material).collect::<Vec<_>>(), [1, 2, 2, 2], "Materialposition + 1");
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
        let up = rs.apply_changes(&map, &t, &c);
        assert!(!up.rebuild);
        assert_eq!(up.slots, vec![0, 1, 2, 3]);
        assert_eq!(rs.instances[0].model.w_axis.truncate(), Vec3::new(0.0, 7.0, 0.0));
        assert_eq!(rs.instances[2].lod.unwrap().center, Vec3::new(0.0, 7.0, 5.0), "LOD-Zentrum folgt");
        let lod = map.find_by_name("lod").unwrap();
        map.execute(Command::SetVisibility { node: lod, visible: false }).unwrap();
        let c = map_changes(&mut map);
        let up = rs.apply_changes(&map, &t, &c);
        assert_eq!(up.slots, vec![2, 3]);
        assert!(!rs.instances[2].visible && !rs.instances[3].visible && rs.instances[0].visible);
        // Umbenennen: keine Render-Änderung
        map.execute(Command::Rename { node: lod, name: "x".into() }).unwrap();
        let c = map_changes(&mut map);
        let up = rs.apply_changes(&map, &t, &c);
        assert_eq!(up, SyncUpdate::default());
        // Undo der Sichtbarkeit
        map.undo();
        map.undo();
        let c = map_changes(&mut map);
        let up = rs.apply_changes(&map, &t, &c);
        assert!(rs.instances[2].visible);
        assert!(!up.rebuild);
    }

    #[test]
    fn extraction_reads_double_sided() {
        let map = doc(XML);
        let rs = RenderSync::extract(&map, &table());
        let ds: Vec<bool> = rs.instances.iter().map(|i| i.double_sided).collect();
        assert_eq!(ds, [false, false, false, true], "nur LOD1 hat doubleSided=\"true\"");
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
        let up = rs.apply_changes(&map, &t, &c);
        assert!(!up.rebuild, "nur Instanz-Update");
        assert_eq!(up.slots, vec![0, 1]);
        assert!(rs.instances[0].double_sided && rs.instances[1].double_sided);
        map.undo();
        let c = map.take_changes();
        let up = rs.apply_changes(&map, &t, &c);
        assert!(!up.rebuild);
        assert_eq!(up.slots, vec![0, 1]);
        assert!(!rs.instances[0].double_sided);
        // Spiegelung (negative Skalierung) kommt über die Weltmatrix in die Instanz
        map.execute(Command::SetTransform { node: a, transform: Transform { scale: Vec3::new(-1.0, 1.0, 1.0), ..Transform::IDENTITY } }).unwrap();
        let c = map.take_changes();
        rs.apply_changes(&map, &t, &c);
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
    /// Bis zur Terrain-Projektion: nonRenderable-Decals nicht zeichnen, andere wie normale Meshes.
    #[test]
    fn terrain_decal_shapes_follow_non_renderable() {
        let xml = XML.replace(
            r#"<Shape name="unknownMesh" shapeId="99" nodeId="7"/>"#,
            r#"<Shape name="decalOnly" shapeId="6" terrainDecal="true" nonRenderable="true" nodeId="9"/>
      <Shape name="decalAndMesh" shapeId="6" terrainDecal="true" renderedInViewports="false" nodeId="10"/>"#,
        );
        let map = doc(&xml);
        let rs = RenderSync::extract(&map, &table());
        let names: Vec<String> = rs.slot_node.iter().map(|&n| map.name(n)).collect();
        assert!(!names.contains(&"decalOnly".to_string()));
        assert!(names.contains(&"decalAndMesh".to_string()));
    }

    fn map_changes(map: &mut MapDocument) -> ChangeSet {
        map.take_changes()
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
        assert!(rs.apply_changes(&map, &t, &c).rebuild);
        rs = RenderSync::extract(&map, &t);
        assert_eq!(rs.instances[0].color, DEFAULT_COLOR);
        // clipDistance an einer TransformGroup neu gesetzt
        let lod = map.find_by_name("lod").unwrap();
        map.execute(Command::SetAttribute { node: lod, name: "clipDistance".into(), value: Some("50".into()) }).unwrap();
        let c = map.take_changes();
        assert!(rs.apply_changes(&map, &t, &c).rebuild);
        rs = RenderSync::extract(&map, &t);
        map.execute(Command::DeleteNode { node: a }).unwrap();
        let c = map.take_changes();
        assert!(rs.apply_changes(&map, &t, &c).rebuild);
        rs = RenderSync::extract(&map, &t);
        assert_eq!(rs.instances.len(), 2);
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
        assert!(!rs.apply_changes(&map, &t, &c).rebuild, "nur die Materialtabelle ändert sich");
        // neues Material verschiebt keine Positionen (angehängt) – Reihenfolge der ids ändert sich aber
        let mats = map.document().find(map.document().root(), "Materials").unwrap();
        map.execute(Command::CreateNode { parent: Some(mats), index: Some(0), tag: "Material".into(), attrs: vec![("materialId".into(), "9".into())] })
            .unwrap();
        let c = map.take_changes();
        assert!(rs.apply_changes(&map, &t, &c).rebuild);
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
