//! CPU-Skinning: gewichtete Skins und Single-Blend-Meshes im Shape-Raum (siehe `docs/format/i3d-shapes.md`).
//!
//! Bind-Pose = Weltmatrizen von Shape und Bones beim Öffnen der Map [H, passt zur Geometrie der Basegame-Skins].
//! Bewegt sich ein Bone relativ zum Shape, werden die Vertices auf der CPU verformt
//! (`p' = Σ wₖ · Mₖ · p`, `Mₖ = Shape⁻¹ · Bone · Bone_bind⁻¹ · Shape_bind`) und in die Geometrie-Arena geschrieben.
//! Merged Meshes (bone-lokal) laufen über eigene Slots je Bone ([`crate::render_sync::MergedShape`]).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use render::glam::{Mat3, Mat4, Vec3, Vec4};
use render::{MeshPart, Vertex};
use scene::{ChangeSet, MapDocument, NodeId, NodeKind};

use crate::render_sync::MeshTable;

/// Skin-Daten eines Meshes (Teil der [`MeshTable`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SkinSource {
    /// Vertices wie hochgeladen (Ruhelage).
    pub vertices: Vec<Vertex>,
    /// Bis zu vier (Bone-Index, Gewicht) pro Vertex.
    pub influences: Vec<[(u8, f32); 4]>,
    /// `base_vertex` je Teil (parallel zu `ShapeMeshes::parts`).
    pub part_bases: Vec<u32>,
}

impl SkinSource {
    /// Skin eines Meshes, das nicht bone-lokal ist (gewichtet oder Single Blend ohne `NO_BIND_POSE`).
    pub fn from_mesh(mesh: &shapes::Mesh, vertices: &[Vertex], parts: &[MeshPart]) -> Option<SkinSource> {
        if crate::render_sync::is_merged_mesh(mesh) {
            return None;
        }
        let influences: Vec<[(u8, f32); 4]> = match mesh.skin.as_ref()? {
            shapes::Skin::SingleBlend(b) => b.iter().map(|&b| [(b, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)]).collect(),
            shapes::Skin::Weighted { weights, bone_indices } => weights
                .iter()
                .zip(bone_indices)
                .map(|(w, b)| {
                    let sum: f32 = w.iter().sum();
                    let s = if sum > 1e-6 { 1.0 / sum } else { 0.0 };
                    std::array::from_fn(|k| (b[k], w[k] * s))
                })
                .collect(),
        };
        (influences.len() == vertices.len()).then(|| SkinSource {
            vertices: vertices.to_vec(),
            influences,
            part_bases: parts.iter().map(|p| p.base_vertex).collect(),
        })
    }
}

/// Ergebnis von [`Skinning::deform`].
#[derive(Clone, Debug)]
pub struct Deformed {
    pub shape_id: u32,
    pub vertices: Vec<Vertex>,
    /// Positionen (Shape-Raum) fürs Picking.
    pub positions: Arc<Vec<[f32; 3]>>,
    /// Lokale Bounding-Sphere der verformten Geometrie.
    pub sphere: Vec4,
}

#[derive(Clone, Debug)]
struct SkinNode {
    node: NodeId,
    shape_id: u32,
    /// `skinBindNodeIds`, aus dem `bones` stammt.
    list: String,
    bones: Vec<Option<NodeId>>,
}

/// shapeId und `skinBindNodeIds`, falls `n` ein Shape mit Skin ist.
fn skin_attributes(map: &MapDocument, table: &MeshTable, n: NodeId) -> Option<(u32, String)> {
    if map.kind(n) != NodeKind::Shape {
        return None;
    }
    let shape_id = map.shape_id(n)?;
    table.shapes.get(&shape_id)?.skin.as_ref()?;
    Some((shape_id, map.attr(n, "skinBindNodeIds")?.to_string()))
}

/// Skin-Shapes einer Map, ihre Bind-Pose und die zuletzt angewandte Verformung.
#[derive(Default)]
pub struct Skinning {
    bind: HashMap<NodeId, Mat4>,
    nodes: Vec<SkinNode>,
    /// Zuletzt hochgeladene Matrix-Palette je Shape-Node (fehlt = Ruhelage).
    palettes: HashMap<NodeId, Vec<Mat4>>,
}

impl Skinning {
    /// Sammelt die Skins; die aktuelle Pose wird zur Bind-Pose.
    pub fn new(map: &MapDocument, table: &MeshTable) -> Skinning {
        let mut s = Skinning::default();
        s.collect(map, table);
        s
    }

    fn collect(&mut self, map: &MapDocument, table: &MeshTable) {
        self.nodes.clear();
        let mut skins: Vec<_> = map.skin_bones(map.nodes()).into_iter().collect();
        skins.sort_unstable_by_key(|s| map.scene_position(s.0));
        for (n, bones) in skins {
            let Some((shape_id, list)) = skin_attributes(map, table, n) else { continue };
            for b in std::iter::once(n).chain(bones.iter().flatten().copied()) {
                if let Some(w) = map.world_matrix(b) {
                    self.bind.entry(b).or_insert(w);
                }
            }
            self.nodes.push(SkinNode { node: n, shape_id, list, bones });
        }
        self.palettes.retain(|n, _| map.is_node(*n));
    }

    /// Skin-Shapes, deren Verformung sich durch `changes` geändert haben kann. `rebuilt`: Instanzen wurden neu
    /// extrahiert (Struktur geändert) → Skins neu sammeln.
    pub fn affected(&mut self, map: &MapDocument, table: &MeshTable, changes: &ChangeSet, rebuilt: bool) -> Vec<NodeId> {
        // Nur neu sammeln (Suche über die ganze Map), wenn sich Skins wirklich geändert haben.
        let skins_changed = || {
            let known: HashMap<NodeId, &SkinNode> = self.nodes.iter().map(|s| (s.node, s)).collect();
            changes.attributes_changed.iter().copied().filter(|&n| map.is_node(n)).any(|n| {
                let known = known.get(&n);
                skin_attributes(map, table, n) != known.map(|s| (s.shape_id, s.list.clone()))
            })
        };
        // Neue und entfernte Knoten zählen nur, wenn sie zu einem Skin gehören (können).
        let removed = |n: &NodeId| changes.removed.binary_search(n).is_ok();
        let structure_changed = changes.structure_changed
            && (self.nodes.iter().any(|s| {
                removed(&s.node) || s.bones.iter().any(|b| b.as_ref().map_or(!changes.added.is_empty(), removed))
            }) || changes.added.iter().any(|&n| map.is_node(n) && skin_attributes(map, table, n).is_some()));
        if rebuilt || structure_changed || skins_changed() {
            self.collect(map, table);
            return self.nodes.iter().map(|s| s.node).collect();
        }
        if changes.transforms_changed.is_empty() {
            return Vec::new();
        }
        let moved: HashSet<NodeId> = changes.transforms_changed.iter().copied().collect();
        self.nodes
            .iter()
            .filter(|s| moved.contains(&s.node) || s.bones.iter().flatten().any(|b| moved.contains(b)))
            .map(|s| s.node)
            .collect()
    }

    fn palette(&self, map: &MapDocument, s: &SkinNode) -> Option<Vec<Mat4>> {
        let shape_now_inv = map.world_matrix(s.node)?.inverse();
        let shape_bind = *self.bind.get(&s.node)?;
        Some(
            s.bones
                .iter()
                .map(|b| {
                    let Some(b) = *b else { return Mat4::IDENTITY };
                    match (map.world_matrix(b), self.bind.get(&b)) {
                        (Some(now), Some(bind)) => shape_now_inv * now * bind.inverse() * shape_bind,
                        _ => Mat4::IDENTITY,
                    }
                })
                .collect(),
        )
    }

    /// Verformt den Skin von `node`; `None`, wenn sich die Palette seit dem letzten Aufruf nicht geändert hat.
    pub fn deform(&mut self, map: &MapDocument, table: &MeshTable, node: NodeId) -> Option<Deformed> {
        let s = self.nodes.iter().find(|s| s.node == node)?.clone();
        let src = table.shapes.get(&s.shape_id)?.skin.clone()?;
        let palette = self.palette(map, &s)?;
        let rest = palette.iter().all(|m| m.abs_diff_eq(Mat4::IDENTITY, 1e-6));
        let unchanged = match self.palettes.get(&node) {
            Some(last) => last.len() == palette.len() && last.iter().zip(&palette).all(|(a, b)| a.abs_diff_eq(*b, 1e-6)),
            None => rest,
        };
        if unchanged {
            return None;
        }
        let vertices = deform_vertices(&src, &palette);
        let positions: Vec<[f32; 3]> = vertices.iter().map(|v| v.position).collect();
        let sphere = render::geometry::bounding_sphere(&positions);
        if rest {
            self.palettes.remove(&node);
        } else {
            self.palettes.insert(node, palette);
        }
        Some(Deformed { shape_id: s.shape_id, vertices, positions: Arc::new(positions), sphere })
    }

    /// Aktuell verformte Skins (z. B. um Picking-Daten nach einem Neuaufbau wiederherzustellen).
    pub fn deformed_nodes(&self) -> Vec<NodeId> {
        self.palettes.keys().copied().collect()
    }

    /// Verformung von `node` ohne Vergleich mit dem letzten Stand.
    pub fn current(&self, map: &MapDocument, table: &MeshTable, node: NodeId) -> Option<Deformed> {
        let s = self.nodes.iter().find(|s| s.node == node)?;
        let src = table.shapes.get(&s.shape_id)?.skin.clone()?;
        let palette = self.palette(map, s)?;
        let vertices = deform_vertices(&src, &palette);
        let positions: Vec<[f32; 3]> = vertices.iter().map(|v| v.position).collect();
        let sphere = render::geometry::bounding_sphere(&positions);
        Some(Deformed { shape_id: s.shape_id, vertices, positions: Arc::new(positions), sphere })
    }
}

fn deform_vertices(src: &SkinSource, palette: &[Mat4]) -> Vec<Vertex> {
    let normals: Vec<Mat3> = palette.iter().map(|m| Mat3::from_mat4(*m)).collect();
    src.vertices
        .iter()
        .zip(&src.influences)
        .map(|(v, inf)| {
            let (mut p, mut n, mut t) = (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
            let mut total = 0.0;
            for &(b, w) in inf.iter().filter(|(_, w)| *w > 0.0) {
                let (m, m3) = palette.get(b as usize).zip(normals.get(b as usize)).map_or((Mat4::IDENTITY, Mat3::IDENTITY), |(a, c)| (*a, *c));
                p += m.transform_point3(Vec3::from(v.position)) * w;
                n += m3 * Vec3::from(v.normal) * w;
                t += m3 * Vec3::from_slice(&v.tangent[..3]) * w;
                total += w;
            }
            if total <= 0.0 {
                return *v;
            }
            let mut out = *v;
            out.position = p.to_array();
            out.normal = n.normalize_or(Vec3::from(v.normal)).to_array();
            if v.tangent[3] != 0.0 {
                let t = t.normalize_or(Vec3::from_slice(&v.tangent[..3]));
                out.tangent = [t.x, t.y, t.z, v.tangent[3]];
            }
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_sync::{build_geometry, RenderSync};
    use scene::{Command, PathConfig, Transform};

    /// Gewichteter Skin wie `hoses` im jaguar990TT: Bones sind eigene Joints, Vertices im Shape-Raum.
    const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Materials>
    <Material name="m" materialId="1"/>
  </Materials>
  <Scene>
    <TransformGroup name="root" translation="10 0 0" nodeId="1">
      <TransformGroup name="joint0" nodeId="3">
        <TransformGroup name="joint1" translation="0 1 0" nodeId="4"/>
      </TransformGroup>
      <Shape name="hose" shapeId="1" materialIds="1" skinBindNodeIds="3 4" nodeId="2"/>
    </TransformGroup>
  </Scene>
</i3D>"#;

    fn skinned_mesh() -> shapes::Mesh {
        let mut mesh = shapes::Mesh {
            kind: shapes::MeshKind::Shape,
            name: "hoseShape".into(),
            id: 1,
            bounding_sphere: Some([0.0, 0.5, 0.0, 1.0]),
            options: 0,
            vtx_compression: Some(0.0),
            subsets: vec![shapes::Subset { first_vertex: 0, num_vertices: 3, first_index: 0, num_indices: 3, uv_densities: vec![] }],
            material_slots: Some(vec![String::new()]),
            indices: shapes::Indices::U16(vec![0, 1, 2]),
            positions: vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.5, 0.0]],
            normals: None,
            tangents: None,
            uvs: Default::default(),
            colors: None,
            skin: Some(shapes::Skin::Weighted {
                weights: vec![[1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0]],
                bone_indices: vec![[0, 0, 0, 0], [1, 0, 0, 0], [0, 1, 0, 0]],
            }),
            generic: None,
            trailer: shapes::MeshTrailer::None,
            tail: Vec::new(),
        };
        mesh.sync_options();
        mesh
    }

    fn map() -> MapDocument {
        let mut shapes = shapes::ShapesFile::new(10, 0);
        shapes.entities.push(shapes::Entity::Mesh(skinned_mesh()));
        let doc = i3dxml::Document::from_bytes(XML.as_bytes()).unwrap();
        MapDocument::from_document_with_shapes(doc, None, PathConfig::default(), Some(shapes))
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        Vec3::from(a).abs_diff_eq(Vec3::from(b), 1e-5)
    }

    #[test]
    fn weighted_skin_follows_moved_bones() {
        let mut map = map();
        let (_, table) = build_geometry(&map);
        let mut skin = Skinning::new(&map, &table);
        let hose = map.find_by_name("hose").unwrap();
        let joint1 = map.find_by_name("joint1").unwrap();
        assert_eq!(skin.affected(&map, &table, &ChangeSet::default(), false), Vec::<NodeId>::new());
        map.take_changes();

        // Bone 1 um +1 in X: Vertex 1 (voll an Bone 1) folgt ganz, Vertex 2 (50/50) zur Hälfte.
        map.execute(Command::SetTransform { node: joint1, transform: Transform { translation: Vec3::new(1.0, 1.0, 0.0), ..Transform::IDENTITY } }).unwrap();
        let c = map.take_changes();
        assert_eq!(skin.affected(&map, &table, &c, false), vec![hose]);
        let d = skin.deform(&map, &table, hose).expect("verformt");
        assert!(close(d.positions[0], [0.0, 0.0, 0.0]), "{:?}", d.positions[0]);
        assert!(close(d.positions[1], [1.0, 1.0, 0.0]), "{:?}", d.positions[1]);
        assert!(close(d.positions[2], [1.5, 0.5, 0.0]), "{:?}", d.positions[2]);

        // Ganze Gruppe verschieben: Palette bleibt gleich → keine neue Verformung.
        let root = map.find_by_name("root").unwrap();
        map.execute(Command::SetTransform { node: root, transform: Transform { translation: Vec3::new(0.0, 0.0, 4.0), ..Transform::IDENTITY } }).unwrap();
        let c = map.take_changes();
        for n in skin.affected(&map, &table, &c, false) {
            assert!(skin.deform(&map, &table, n).is_none(), "nur mitbewegt");
        }

        // Zurück in die Bind-Pose: wieder Ruhelage.
        map.execute(Command::SetTransform { node: joint1, transform: Transform { translation: Vec3::new(0.0, 1.0, 0.0), ..Transform::IDENTITY } }).unwrap();
        map.take_changes();
        let d = skin.deform(&map, &table, hose).expect("zurück");
        assert!(close(d.positions[1], [0.0, 1.0, 0.0]));
        assert!(skin.deformed_nodes().is_empty());
    }

    /// Kamera und unbeteiligte Nodes dürfen keine Suche über die ganze Map auslösen (27 statt 70 FPS auf mapUS).
    #[test]
    fn unrelated_changes_do_not_touch_skins() {
        let mut map = map();
        let (_, table) = build_geometry(&map);
        let mut skin = Skinning::new(&map, &table);
        let hose = map.find_by_name("hose").unwrap();
        map.set_persp_camera(Vec3::ONE, Vec3::ZERO).unwrap();
        map.take_changes();
        map.set_persp_camera(Vec3::splat(2.0), Vec3::ZERO).unwrap();
        let c = map.take_changes();
        assert!(!c.transforms_changed.is_empty() && !c.structure_changed);
        assert_eq!(skin.affected(&map, &table, &c, false), Vec::<NodeId>::new(), "Kamera bewegt");
        // Andere Bones am Skin: neu sammeln
        map.execute(Command::SetAttribute { node: hose, name: "skinBindNodeIds".into(), value: Some("4 3".into()) }).unwrap();
        let c = map.take_changes();
        assert_eq!(skin.affected(&map, &table, &c, false), vec![hose]);
        assert_eq!(skin.nodes[0].bones[0], map.find_by_name("joint1"));
    }

    /// Basegame-Beispiel des Nutzers: `hoses1` (gewichtet an den Hinterachs-Joints) folgt dem linken Achsschenkel.
    #[test]
    #[ignore]
    fn basegame_jaguar_hose_follows_axle_joint() {
        let p = std::path::Path::new(
            "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/vehicles/claas/jaguar990TT/jaguar990TT.i3d",
        );
        if !p.exists() {
            return;
        }
        let mut map = MapDocument::open(p).unwrap();
        let (_, table) = build_geometry(&map);
        let mut skin = Skinning::new(&map, &table);
        let hose = map.find_by_name("hoses1").unwrap();
        let joint = map.find_by_name("axleBackLeft_joint").unwrap();
        map.take_changes();
        let mut t = map.local_transform(joint);
        t.translation += Vec3::new(0.0, 0.5, 0.0);
        map.execute(Command::SetTransform { node: joint, transform: t }).unwrap();
        let c = map.take_changes();
        assert!(skin.affected(&map, &table, &c, false).contains(&hose));
        let d = skin.deform(&map, &table, hose).expect("verformt");
        let rest = &table.shapes[&d.shape_id].skin.as_ref().unwrap().vertices;
        let moved = rest.iter().zip(d.positions.iter()).filter(|(a, b)| !close(a.position, **b)).count();
        eprintln!("hoses1: {moved} von {} Vertices bewegt", rest.len());
        assert!(moved > 0 && moved < rest.len(), "nur der Teil am Joint bewegt sich");
    }

    /// Picking nutzt die verformten Positionen.
    #[test]
    fn picking_hits_deformed_skin() {
        let mut map = map();
        let (_, table) = build_geometry(&map);
        let mut skin = Skinning::new(&map, &table);
        let mut rs = RenderSync::extract(&map, &table);
        let hose = map.find_by_name("hose").unwrap();
        let joint1 = map.find_by_name("joint1").unwrap();
        map.take_changes();
        map.execute(Command::SetTransform { node: joint1, transform: Transform { translation: Vec3::new(0.0, 6.0, 0.0), ..Transform::IDENTITY } }).unwrap();
        let c = map.take_changes();
        rs.apply_changes(&map, &c);
        let d = skin.deform(&map, &table, hose).unwrap();
        rs.set_skinned(hose, Some(d.positions.clone()), d.sphere);
        // Vertex 1 liegt jetzt bei y = 6: in Ruhelage reicht das Dreieck nur bis y = 1
        let ray = crate::picking::Ray { origin: Vec3::new(10.1, 5.0, 10.0), dir: Vec3::NEG_Z };
        let hit = crate::picking::pick(&map, &rs, None, &ray, Vec3::ZERO, false).map(|h| h.0);
        assert_eq!(hit, Some(hose));
    }
}
