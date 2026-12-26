//! Kennzahlen und Prüfungen eines Meshes (Mesh-Viewer, Python-API). Rein lesend: [`analyze`] braucht nur die Daten,
//! [`MapDocument::mesh_source`] sammelt sie zu einem Shape-Node ein.

use glam::{Mat4, Vec2, Vec3};
use serde::Serialize;
use shapes::{opt, Mesh, MeshKind, Skin};

use crate::cooking::{ATTACHMENT_CM, ATTACHMENT_TM};
use crate::{MapDocument, NodeId, RigidBody};

/// So weit darf eine UV über 0–1 hinausgehen, ohne als außerhalb zu gelten (Rundung).
const UV_TOLERANCE: f32 = 1e-4;
/// Höhe eines Dreiecks im Verhältnis zu seiner längsten Kante, ab der es keine Fläche mehr hat.
const FLAT: f64 = 1e-6;

/// Was der Viewer vom Material eines Subsets braucht.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SubsetMaterial {
    pub id: Option<u32>,
    /// Leer, wenn es das Material nicht gibt.
    pub name: String,
    /// Hat irgendeine Textur (braucht UVs).
    pub textured: bool,
    /// Hat eine Normalmap (braucht Tangenten).
    pub normal_map: bool,
}

/// Alles, wovon Anzeige und Prüfungen eines Shapes außer dem Mesh abhängen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshContext {
    /// Je Subset, in Reihenfolge.
    pub materials: Vec<SubsetMaterial>,
    /// Namen der `skinBindNodeIds` (`None` = Node fehlt).
    pub bones: Vec<Option<String>>,
    /// Bone-lokales Mesh (Merge Group): Bone-Raum → Shape-Raum je `skinBindNodeIds`-Eintrag.
    pub palette: Vec<Mat4>,
    pub rigid_body: RigidBody,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsetInfo {
    pub first_vertex: u32,
    pub vertices: u32,
    pub first_triangle: u32,
    pub triangles: u32,
    pub material: SubsetMaterial,
    pub slot_name: String,
    pub uv_densities: Vec<f32>,
}

/// Wertebereich eines vorhandenen UV-Satzes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UvSet {
    /// 0–3 (`uv0` im Shader).
    pub index: usize,
    pub min: [f32; 2],
    pub max: [f32; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BoneUse {
    /// Eintrag in `skinBindNodeIds`.
    pub index: u8,
    pub name: Option<String>,
    /// Vertices mit Gewicht auf diesem Bone.
    pub vertices: u32,
}

/// Mitgespeicherte Physikdaten.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CollisionData {
    /// `triangleMesh`, `convexHull` oder `unknown`.
    pub kind: &'static str,
    pub flags: u32,
    pub bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Element {
    Vertex,
    Triangle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    /// Kann so gewollt sein.
    Hint,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Problem {
    InvalidIndex,
    NotFinite,
    DegenerateTriangle,
    MissingNormals,
    ZeroNormal,
    MissingUvs,
    MissingTangents,
    ZeroTangent,
    UvOutside,
    UnusedVertex,
}

/// Befund einer Prüfung mit den betroffenen Stellen (aufsteigend, nie leer).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Check {
    pub problem: Problem,
    pub severity: Severity,
    pub text: String,
    pub element: Element,
    pub items: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshInfo {
    pub name: String,
    pub shape_id: u32,
    /// `shape`, `tree` oder `treeAttachments`.
    pub kind: &'static str,
    pub vertices: usize,
    pub triangles: usize,
    pub subsets: Vec<SubsetInfo>,
    pub uv_sets: Vec<UvSet>,
    pub normals: bool,
    pub tangents: bool,
    pub vertex_colors: bool,
    pub generic: bool,
    /// `none`, `weighted`, `singleBlend` oder `merged` (Vertices im Raum ihres Bones).
    pub skin: &'static str,
    pub bones: Vec<BoneUse>,
    /// Zusammengesetzt im Shape-Raum (bei `merged` mit der aktuellen Lage der Bones).
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    /// `(x, y, z, r)` aus der Datei.
    pub bounding_sphere: Option<[f32; 4]>,
    pub options: u32,
    pub option_names: Vec<String>,
    pub vertex_compression: Option<f32>,
    pub rigid_body: &'static str,
    pub collision: Vec<CollisionData>,
    #[serde(skip)]
    pub checks: Vec<Check>,
}

/// Lesbare Namen der gesetzten Options-Bits. Nur vermutete Bits tragen ein Fragezeichen.
pub fn option_names(options: u32) -> Vec<String> {
    const NAMES: [(u32, &str); 13] = [
        (opt::NORMALS, i18n::tn!("Normals")),
        (opt::UV1, "UV1"),
        (opt::UV2, "UV2"),
        (opt::UV3, "UV3"),
        (opt::UV4, "UV4"),
        (opt::COLOR, i18n::tn!("Vertex Colors")),
        (opt::SKIN, i18n::tn!("Skin")),
        (opt::TANGENTS, i18n::tn!("Tangents")),
        (opt::SINGLE_BLEND, i18n::tn!("Single Blend")),
        (opt::GENERIC, i18n::tn!("Generic")),
        (opt::TREE, i18n::tn!("Tree?")),
        (opt::CPU_MESH, i18n::tn!("CPU mesh?")),
        (opt::NO_BIND_POSE, i18n::tn!("Without bind pose?")),
    ];
    let mut out: Vec<String> = NAMES.iter().filter(|(bit, _)| options & bit != 0).map(|(_, n)| i18n::tr(n).to_string()).collect();
    let rest = NAMES.iter().fold(options, |o, (bit, _)| o & !bit);
    if rest != 0 {
        out.push(t!("unknown 0x{rest:x}"));
    }
    out
}

/// Positionen im Shape-Raum: bei bone-lokalen Meshes mit `palette` zusammengesetzt, sonst wie gespeichert.
pub fn assembled_positions(mesh: &Mesh, palette: &[Mat4]) -> Vec<[f32; 3]> {
    transformed(mesh, palette, &mesh.positions, |m, v| m.transform_point3(v))
}

/// Richtungen (Normalen, Tangenten) passend zu [`assembled_positions`].
pub fn assembled_directions(mesh: &Mesh, palette: &[Mat4], directions: &[[f32; 3]]) -> Vec<[f32; 3]> {
    transformed(mesh, palette, directions, |m, v| m.transform_vector3(v))
}

fn transformed(mesh: &Mesh, palette: &[Mat4], values: &[[f32; 3]], f: impl Fn(&Mat4, Vec3) -> Vec3) -> Vec<[f32; 3]> {
    match &mesh.skin {
        Some(Skin::SingleBlend(bones)) if mesh.is_bone_local() && !palette.is_empty() => values
            .iter()
            .zip(bones)
            .map(|(v, b)| palette.get(*b as usize).map_or(*v, |m| f(m, Vec3::from(*v)).to_array()))
            .collect(),
        _ => values.to_vec(),
    }
}

/// Kein Flächeninhalt: doppelte Ecken oder alle drei auf einer Geraden, unabhängig von der Größe des Meshes.
pub fn is_degenerate([a, b, c]: [Vec3; 3]) -> bool {
    let [a, b, c] = [a, b, c].map(|v| v.as_dvec3());
    let (e, f) = (b - a, c - a);
    let longest = e.length_squared().max(f.length_squared()).max((c - b).length_squared());
    // Fläche·2 / längste Kante = Höhe
    longest == 0.0 || e.cross(f).length() <= FLAT * longest
}

fn select(n: usize, bad: impl Fn(usize) -> bool) -> Vec<u32> {
    (0..n).filter(|&i| bad(i)).map(|i| i as u32).collect()
}

/// `positions`: [`assembled_positions`] des Meshes, `indices`: [`Mesh::absolute_indices`].
pub fn analyze(mesh: &Mesh, positions: &[[f32; 3]], indices: &[u32], cx: &MeshContext) -> MeshInfo {
    let nv = mesh.positions.len();
    let materials = |i: usize| cx.materials.get(i).cloned().unwrap_or_default();
    let subsets: Vec<SubsetInfo> = mesh
        .subsets
        .iter()
        .enumerate()
        .map(|(i, s)| SubsetInfo {
            first_vertex: s.first_vertex,
            vertices: s.num_vertices,
            first_triangle: s.first_index / 3,
            triangles: s.num_indices / 3,
            material: materials(i),
            slot_name: mesh.material_slots.as_ref().and_then(|m| m.get(i)).cloned().unwrap_or_default(),
            uv_densities: s.uv_densities.clone(),
        })
        .collect();
    let finite = positions.iter().map(|p| Vec3::from(*p)).filter(|p| p.is_finite());
    let (lo, hi) = crate::math::bounds3(finite).unwrap_or_default();
    let uv_sets = mesh.uvs.iter().enumerate().filter_map(|(index, uv)| {
        let uv = uv.as_ref()?.iter().map(|v| Vec2::from(*v)).filter(|v| v.is_finite());
        let (min, max) = uv.fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
        let (min, max) = if min.is_finite() { (min, max) } else { (Vec2::ZERO, Vec2::ZERO) };
        Some(UvSet { index, min: min.to_array(), max: max.to_array() })
    });
    MeshInfo {
        name: mesh.name.clone(),
        shape_id: mesh.id,
        kind: match mesh.kind {
            MeshKind::Shape => "shape",
            MeshKind::TreeShape => "tree",
            MeshKind::TreeAttachments => "treeAttachments",
        },
        vertices: nv,
        triangles: mesh.num_triangles(),
        uv_sets: uv_sets.collect(),
        normals: mesh.normals.is_some(),
        tangents: mesh.tangents.is_some(),
        vertex_colors: mesh.colors.is_some(),
        generic: mesh.generic.is_some(),
        skin: match &mesh.skin {
            None => "none",
            Some(Skin::Weighted { .. }) => "weighted",
            Some(Skin::SingleBlend(_)) if mesh.is_bone_local() => "merged",
            Some(Skin::SingleBlend(_)) => "singleBlend",
        },
        bones: bone_use(mesh, &cx.bones),
        bounds_min: lo.to_array(),
        bounds_max: hi.to_array(),
        bounding_sphere: mesh.bounding_sphere,
        options: mesh.options,
        option_names: option_names(mesh.options),
        vertex_compression: mesh.vtx_compression,
        rigid_body: match cx.rigid_body {
            RigidBody::None => "none",
            RigidBody::Static => "static",
            RigidBody::Dynamic => "dynamic",
            RigidBody::Kinematic => "kinematic",
        },
        collision: mesh
            .attachments()
            .iter()
            .map(|a| CollisionData {
                kind: match a.flags & (ATTACHMENT_TM | ATTACHMENT_CM) {
                    ATTACHMENT_TM => "triangleMesh",
                    ATTACHMENT_CM => "convexHull",
                    _ => "unknown",
                },
                flags: a.flags,
                bytes: a.data.len(),
            })
            .collect(),
        checks: checks(mesh, positions, indices, &subsets),
        subsets,
    }
}

fn bone_use(mesh: &Mesh, names: &[Option<String>]) -> Vec<BoneUse> {
    let mut count = [0u32; 256];
    match &mesh.skin {
        None => {}
        Some(Skin::SingleBlend(b)) => b.iter().for_each(|&b| count[b as usize] += 1),
        Some(Skin::Weighted { weights, bone_indices }) => {
            for (w, b) in weights.iter().zip(bone_indices) {
                for k in 0..4 {
                    // derselbe Bone zählt je Vertex nur einmal
                    let again = (0..k).any(|j| b[j] == b[k] && w[j] > 0.0);
                    count[b[k] as usize] += (w[k] > 0.0 && !again) as u32;
                }
            }
        }
    }
    let used = count.iter().enumerate().filter(|(_, n)| **n > 0);
    used.map(|(i, &vertices)| BoneUse { index: i as u8, name: names.get(i).cloned().flatten(), vertices }).collect()
}

fn checks(mesh: &Mesh, positions: &[[f32; 3]], indices: &[u32], subsets: &[SubsetInfo]) -> Vec<Check> {
    use Element::{Triangle, Vertex};
    use Severity::{Error, Hint, Warning};
    let nv = positions.len();
    let mut out = Vec::new();
    let mut add = |problem, severity, element, text: &str, items: Vec<u32>| {
        if !items.is_empty() {
            out.push(Check { problem, severity, text: text.into(), element, items });
        }
    };
    let corners = |t: usize| [0, 1, 2].map(|k| indices[t * 3 + k] as usize);
    let triangles = indices.len() / 3;
    let all = || (0..nv as u32).collect::<Vec<_>>();

    add(Problem::InvalidIndex, Error, Triangle, t!("Triangles with invalid vertex index"), select(triangles, |t| corners(t).iter().any(|&i| i >= nv)));
    let bad = |v: &[f32]| v.iter().any(|v| !v.is_finite());
    let not_finite = select(nv, |i| {
        bad(&mesh.positions[i])
            || mesh.normals.as_ref().is_some_and(|n| bad(&n[i]))
            || mesh.tangents.as_ref().is_some_and(|t| bad(&t[i]))
            || mesh.uvs.iter().flatten().any(|uv| bad(&uv[i]))
    });
    add(Problem::NotFinite, Error, Vertex, t!("Vertices with invalid numbers (NaN, infinite)"), not_finite);
    let degenerate = select(triangles, |t| {
        let c = corners(t);
        // ungültige Indizes und Zahlen sind schon gemeldet
        c.iter().all(|&i| i < nv && !bad(&positions[i])) && is_degenerate(c.map(|i| Vec3::from(positions[i])))
    });
    add(Problem::DegenerateTriangle, Warning, Triangle, t!("Degenerate triangles without area"), degenerate);

    match &mesh.normals {
        None => add(Problem::MissingNormals, Warning, Vertex, t!("No normals"), all()),
        Some(n) => add(Problem::ZeroNormal, Warning, Vertex, t!("Vertices with normals of length 0"), select(nv, |i| Vec3::from(n[i]).length_squared() < 1e-8)),
    }
    if mesh.uvs.iter().all(Option::is_none) {
        let textured = subsets.iter().any(|s| s.material.textured);
        let (severity, text) = if textured { (Warning, t!("No UVs, but the material has textures")) } else { (Hint, t!("No UVs")) };
        add(Problem::MissingUvs, severity, Vertex, text, all());
    }
    let normal_map = subsets.iter().any(|s| s.material.normal_map);
    match &mesh.tangents {
        None if normal_map => add(Problem::MissingTangents, Warning, Vertex, t!("No tangents, but the material has a normal map"), all()),
        None => add(Problem::MissingTangents, Hint, Vertex, t!("No tangents (only needed for normal maps)"), all()),
        Some(t) => {
            let zero = select(nv, |i| Vec3::from_slice(&t[i][..3]).length_squared() < 1e-8);
            add(Problem::ZeroTangent, if normal_map { Warning } else { Hint }, Vertex, t!("Vertices with tangents of length 0"), zero);
        }
    }
    for (k, uv) in mesh.uvs.iter().enumerate().filter_map(|(k, uv)| Some((k, uv.as_ref()?))) {
        let outside = select(nv, |i| uv[i].iter().any(|v| *v < -UV_TOLERANCE || *v > 1.0 + UV_TOLERANCE));
        add(Problem::UvOutside, Hint, Vertex, &t!("UV{} outside 0–1 (normal for tiled textures)", k + 1), outside);
    }
    let mut used = vec![false; nv];
    for s in &mesh.subsets {
        let range = s.first_index as usize..s.first_index.saturating_add(s.num_indices) as usize;
        for &i in indices.get(range).unwrap_or(&[]) {
            if let Some(u) = used.get_mut(i as usize) {
                *u = true;
            }
        }
    }
    add(Problem::UnusedVertex, Hint, Vertex, t!("Unused vertices"), select(nv, |i| !used[i]));
    out.sort_by_key(|c| std::cmp::Reverse(c.severity));
    out
}

impl MapDocument {
    /// Mesh eines Shape-Nodes oder ein verständlicher Grund, warum es keines gibt.
    pub fn mesh_source(&self, node: NodeId) -> Result<&Mesh, String> {
        let name = self.name(node);
        if self.kind(node) != crate::NodeKind::Shape {
            return Err(t!("“{name}” is not a shape"));
        }
        let id = self.shape_id(node).ok_or_else(|| t!("“{name}” has no shapeId"))?;
        if self.shapes().is_none() {
            return Err(t!("The shapes file (.i3d.shapes) is not loaded").into());
        }
        let entity = self.shape_entity(id).ok_or_else(|| t!("shapeId {id} of “{name}” is missing in the shapes file"))?;
        entity.as_mesh().ok_or_else(|| match entity {
            shapes::Entity::Spline(_) => t!("“{name}” is a spline, not a mesh"),
            shapes::Entity::Surface(_) => t!("“{name}” is a spline surface, not a mesh"),
            shapes::Entity::NavMesh(_) => t!("“{name}” is a navmesh, not a mesh"),
            _ => t!("“{name}” has an unknown shape type"),
        })
    }

    /// Materialien, Bones und Physik zu einem Shape-Node.
    pub fn mesh_context(&self, node: NodeId) -> MeshContext {
        let ids = self.attr(node, "materialIds").unwrap_or_default();
        let material = |id: Option<u32>| {
            let m = id.and_then(|id| self.material(id));
            let normal = |n: &str| n.to_ascii_lowercase().contains("normal");
            SubsetMaterial {
                id,
                name: m.map(|m| m.name.clone()).unwrap_or_default(),
                textured: m.is_some_and(|m| !m.textures.is_empty()),
                normal_map: m.is_some_and(|m| m.normal_file.is_some() || m.custom_maps.iter().any(|c| normal(&c.name))),
            }
        };
        let bones = self.skin_bones(&[node]).remove(&node).unwrap_or_default();
        let palette = match (self.mesh(node), self.world_matrix(node)) {
            (Some(m), Some(world)) if m.is_bone_local() => {
                let inverse = world.inverse();
                let to_shape = |b: &Option<NodeId>| b.and_then(|b| self.world_matrix(b)).map_or(Mat4::IDENTITY, |b| inverse * b);
                bones.iter().map(to_shape).collect()
            }
            _ => Vec::new(),
        };
        MeshContext {
            materials: ids.split([',', ' ']).filter(|s| !s.is_empty()).map(|s| material(s.parse().ok())).collect(),
            bones: bones.iter().map(|b| b.map(|b| self.name(b))).collect(),
            palette,
            rigid_body: self.rigid_body(node),
        }
    }

    /// Kennzahlen und Prüfungen eines Shape-Nodes.
    pub fn mesh_info(&self, node: NodeId) -> Result<MeshInfo, String> {
        let mesh = self.mesh_source(node)?;
        let cx = self.mesh_context(node);
        Ok(analyze(mesh, &assembled_positions(mesh, &cx.palette), &mesh.absolute_indices(), &cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shapes::{Attachment, Indices, MeshTrailer, Subset};

    /// Quadrat aus zwei Dreiecken in zwei Subsets.
    fn quad() -> Mesh {
        let mut m = Mesh {
            kind: MeshKind::Shape,
            name: "quad".into(),
            id: 7,
            bounding_sphere: Some([0.5, 0.0, 0.5, 0.71]),
            options: 0,
            vtx_compression: Some(0.0),
            subsets: [0, 3].map(|first_index| Subset { first_vertex: 0, num_vertices: 4, first_index, num_indices: 3, uv_densities: vec![1.0] }).to_vec(),
            material_slots: Some(vec!["a_mat".into(), String::new()]),
            indices: Indices::U16(vec![0, 1, 2, 0, 2, 3]),
            positions: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
            normals: Some(vec![[0.0, 1.0, 0.0]; 4]),
            tangents: Some(vec![[1.0, 0.0, 0.0, 1.0]; 4]),
            uvs: [Some(vec![[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]]), None, None, None],
            colors: None,
            skin: None,
            generic: None,
            trailer: MeshTrailer::None,
            tail: Vec::new(),
        };
        m.sync_options();
        m
    }

    fn info(m: &Mesh, cx: &MeshContext) -> MeshInfo {
        analyze(m, &assembled_positions(m, &cx.palette), &m.absolute_indices(), cx)
    }

    fn found(m: &Mesh, cx: &MeshContext) -> Vec<(Problem, Severity, Vec<u32>)> {
        info(m, cx).checks.into_iter().map(|c| (c.problem, c.severity, c.items)).collect()
    }

    fn material(textured: bool, normal_map: bool) -> MeshContext {
        MeshContext { materials: vec![SubsetMaterial { id: Some(1), name: "m".into(), textured, normal_map }], ..Default::default() }
    }

    #[test]
    fn a_clean_mesh_has_numbers_and_no_findings() {
        let mut m = quad();
        m.trailer = MeshTrailer::Attachments(vec![Attachment { flags: 1, floats: None, data: vec![0; 10] }, Attachment { flags: 2, floats: None, data: vec![0; 5] }]);
        let i = info(&m, &material(true, true));
        assert_eq!((i.vertices, i.triangles, i.subsets.len()), (4, 2, 2));
        assert_eq!((i.subsets[0].slot_name.as_str(), i.subsets[0].material.name.as_str()), ("a_mat", "m"));
        assert_eq!((i.subsets[1].first_triangle, i.subsets[1].material.id), (1, None), "Subset ohne Material");
        assert_eq!((i.bounds_min, i.bounds_max), ([0.0; 3], [1.0, 0.0, 1.0]));
        assert_eq!(i.uv_sets, [UvSet { index: 0, min: [0.0; 2], max: [1.0; 2] }]);
        assert_eq!(i.option_names, ["Normals", "UV1", "Tangents"]);
        assert_eq!(i.collision.iter().map(|c| (c.kind, c.bytes)).collect::<Vec<_>>(), [("triangleMesh", 10), ("convexHull", 5)]);
        assert_eq!(i.checks, []);
    }

    #[test]
    fn degenerate_triangles_do_not_depend_on_size() {
        let tri = |s: f32, h: f32| [Vec3::ZERO, Vec3::X * s, Vec3::new(0.5, h, 0.0) * s];
        for size in [1e-4, 1.0, 1e4] {
            assert!(!is_degenerate(tri(size, 0.01)), "{size}");
            assert!(is_degenerate(tri(size, 0.0)), "auf einer Geraden, {size}");
        }
        assert!(is_degenerate([Vec3::ONE; 3]));
        assert!(is_degenerate([Vec3::ONE, Vec3::ONE, Vec3::ZERO]));
        let mut m = quad();
        m.indices = Indices::U16(vec![0, 1, 2, 0, 3, 3]);
        assert_eq!(found(&m, &Default::default()), [(Problem::DegenerateTriangle, Severity::Warning, vec![1])]);
    }

    #[test]
    fn missing_attributes_only_warn_when_the_material_needs_them() {
        let mut m = quad();
        m.uvs[0] = None;
        m.tangents = None;
        let all = vec![0, 1, 2, 3];
        for (cx, severity) in [(material(false, false), Severity::Hint), (material(true, true), Severity::Warning)] {
            assert_eq!(found(&m, &cx), [(Problem::MissingUvs, severity, all.clone()), (Problem::MissingTangents, severity, all.clone())]);
        }
        let mut m = quad();
        m.normals = None;
        m.tangents.as_mut().unwrap()[2] = [0.0; 4];
        assert_eq!(found(&m, &material(true, true)), [(Problem::MissingNormals, Severity::Warning, all), (Problem::ZeroTangent, Severity::Warning, vec![2])]);
    }

    #[test]
    fn tiling_unused_and_broken_data_name_the_places() {
        let mut m = quad();
        m.uvs[1] = Some(vec![[0.0, 0.0], [0.0, 1.00001], [-0.5, 0.0], [0.0, 3.0]]);
        m.subsets.truncate(1);
        assert_eq!(found(&m, &Default::default()), [(Problem::UvOutside, Severity::Hint, vec![2, 3]), (Problem::UnusedVertex, Severity::Hint, vec![3])]);
        let mut m = quad();
        m.positions[1][0] = f32::NAN;
        m.indices = Indices::U16(vec![0, 1, 2, 0, 2, 9]);
        let i = info(&m, &Default::default());
        assert_eq!((i.checks[0].problem, &i.checks[0].items[..]), (Problem::InvalidIndex, &[1][..]));
        assert_eq!((i.checks[1].problem, &i.checks[1].items[..]), (Problem::NotFinite, &[1][..]));
        assert!(i.bounds_max.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn merged_meshes_are_assembled_and_bones_counted() {
        let mut m = quad();
        m.skin = Some(Skin::SingleBlend(vec![0, 0, 1, 1]));
        m.sync_options();
        m.options |= opt::NO_BIND_POSE;
        let cx = MeshContext {
            bones: vec![Some("shape".into()), None],
            palette: vec![Mat4::IDENTITY, Mat4::from_translation(Vec3::Y * 5.0)],
            ..Default::default()
        };
        let i = info(&m, &cx);
        assert_eq!((i.skin, i.bounds_max), ("merged", [1.0, 5.0, 1.0]));
        assert_eq!(i.bones, [BoneUse { index: 0, name: Some("shape".into()), vertices: 2 }, BoneUse { index: 1, name: None, vertices: 2 }]);
        // gewichtet: Bone mit Gewicht 0 zählt nicht, doppelte Einträge nur einmal
        m.skin = Some(Skin::Weighted { weights: vec![[0.5, 0.5, 0.0, 0.0]; 4], bone_indices: vec![[3, 3, 4, 0]; 4] });
        m.options &= !opt::NO_BIND_POSE;
        m.sync_options();
        let i = info(&m, &cx);
        assert_eq!((i.skin, i.bones.len(), i.bones[0].index, i.bones[0].vertices), ("weighted", 1, 3, 4));
        assert_eq!(option_names(opt::NO_BIND_POSE | 0x4000), ["Without bind pose?", "unknown 0x4000"]);
    }
}
