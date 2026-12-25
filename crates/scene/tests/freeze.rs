//! Transformation zurücksetzen: In der Welt bleibt alles, wo es war.

use scene::freeze::FreezeOptions;
use scene::glam::{Mat4, Vec3};
use scene::{Command, InsertKind, MapDocument, NodeId, PathConfig, Primitive, Transform};

const ALL: FreezeOptions = FreezeOptions { translation: true, rotation: true, scale: true, keep_instances: true };

fn doc() -> MapDocument {
    let xml = r#"<i3D name="t" version="1.6"><Files/><Materials/><Scene/></i3D>"#;
    MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), None, PathConfig::default())
}

fn t(p: [f32; 3], r: [f32; 3], s: [f32; 3]) -> Transform {
    Transform { translation: p.into(), rotation_deg: r.into(), scale: s.into() }
}

fn add(m: &mut MapDocument, kind: InsertKind, parent: Option<NodeId>, transform: Transform) -> NodeId {
    let node = m.insert_object(kind).unwrap();
    m.execute(Command::MoveNode { node, new_parent: parent, index: None, keep_world: false }).unwrap();
    m.execute(Command::SetTransform { node, transform }).unwrap();
    node
}

/// Ecken der Dreiecke und Normalen in der Welt; beide zeigen auf dieselbe Seite.
fn world(m: &MapDocument, n: NodeId) -> Vec<Vec3> {
    let mesh = m.mesh(n).unwrap();
    let w = m.world_matrix(n).unwrap();
    let mut out: Vec<Vec3> = mesh.positions.iter().map(|&p| w.transform_point3(p.into())).collect();
    let normal = scene::glam::Mat3::from_mat4(w).inverse().transpose();
    out.extend(mesh.normals.iter().flatten().map(|&v| (normal * Vec3::from(v)).normalize()));
    out
}

fn same(a: &[Vec3], b: &[Vec3]) {
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        assert!(a.abs_diff_eq(*b, 1e-4), "{a} statt {b}");
    }
}

/// Dreiecke zeigen im lokalen Raum dorthin, wohin ihre Normalen zeigen.
fn faces_match_normals(m: &MapDocument, n: NodeId) -> bool {
    let mesh = m.mesh(n).unwrap();
    let normals = mesh.normals.as_ref().unwrap();
    mesh.indices_u32().chunks_exact(3).all(|i| {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(mesh.positions[i[k] as usize]));
        (b - a).cross(c - a).dot(normals[i[0] as usize].into()) > 0.0
    })
}

#[test]
fn every_part_can_be_reset_without_moving_anything() {
    for bits in 1..8 {
        let mut m = doc();
        let root = add(&mut m, InsertKind::TransformGroup, None, t([5.0, 1.0, -3.0], [0.0, 30.0, 0.0], [2.0; 3]));
        let cube = add(&mut m, InsertKind::Primitive(Primitive::Cube), Some(root), t([1.0, 2.0, 3.0], [10.0, 40.0, -20.0], [1.5; 3]));
        let child = add(&mut m, InsertKind::Primitive(Primitive::Cone), Some(cube), t([0.0, 1.0, 0.0], [0.0, 0.0, 45.0], [1.0, 2.0, 1.0]));
        m.clear_history();
        let before = (world(&m, cube), world(&m, child), m.document().to_bytes().unwrap(), m.local_transform(cube));
        let o = FreezeOptions { translation: bits & 1 != 0, rotation: bits & 2 != 0, scale: bits & 4 != 0, keep_instances: true };
        let r = m.freeze_transforms(&[cube], o).unwrap();
        assert_eq!((r.frozen, r.skipped.len()), (1, 0), "{bits}");
        same(&world(&m, cube), &before.0);
        same(&world(&m, child), &before.1);
        let now = m.local_transform(cube);
        assert_eq!(now.translation, if o.translation { Vec3::ZERO } else { before.3.translation });
        assert_eq!(now.rotation_deg, if o.rotation { Vec3::ZERO } else { before.3.rotation_deg });
        assert_eq!(now.scale, if o.scale { Vec3::ONE } else { before.3.scale });
        let mesh = m.mesh(cube).unwrap();
        let [x, y, z, radius] = mesh.bounding_sphere.unwrap();
        assert!(mesh.positions.iter().all(|&p| Vec3::new(x, y, z).distance(p.into()) <= radius + 1e-4));
        assert!(m.undo() && !m.can_undo(), "ein Schritt");
        assert_eq!(m.document().to_bytes().unwrap(), before.2);
        same(&world(&m, cube), &before.0);
    }
}

#[test]
fn uneven_and_mirrored_scale_go_into_the_mesh() {
    let mut m = doc();
    let cube = add(&mut m, InsertKind::Primitive(Primitive::Cube), None, t([0.0; 3], [0.0, 30.0, 0.0], [3.0, 1.0, 1.0]));
    let mirrored = add(&mut m, InsertKind::Primitive(Primitive::Cone), None, t([4.0, 0.0, 0.0], [0.0; 3], [-1.0, 1.0, 1.0]));
    let outward = faces_match_normals(&m, mirrored);
    let before = [cube, mirrored].map(|n| world(&m, n));
    let density = m.mesh(cube).unwrap().subsets[0].uv_densities[0];
    // Nur die Drehung: Die ungleiche Skalierung bleibt stehen, das Mesh wird dafür geschert
    let turn = FreezeOptions { translation: false, scale: false, ..ALL };
    m.freeze_transforms(&[cube], turn).unwrap();
    same(&world(&m, cube), &before[0]);
    assert_eq!(m.freeze_transforms(&[cube, mirrored], ALL).unwrap().frozen, 2);
    same(&world(&m, cube), &before[0]);
    same(&world(&m, mirrored), &before[1]);
    assert_eq!(faces_match_normals(&m, mirrored), outward, "Vorderseiten bleiben außen");
    assert!(m.mesh(cube).unwrap().subsets[0].uv_densities[0] < density);
    assert_eq!(m.freeze_transforms(&[cube], ALL).unwrap().unchanged, 1);
}

#[test]
fn instances_stay_shared_and_others_stay_untouched() {
    for keep_instances in [true, false] {
        let mut m = doc();
        let turned = t([1.0, 0.0, 0.0], [0.0, 45.0, 0.0], [1.0; 3]);
        let nodes: Vec<NodeId> = (0..4).map(|_| add(&mut m, InsertKind::Primitive(Primitive::Cube), None, turned)).collect();
        let id = m.shape_id(nodes[0]).unwrap();
        for &node in &nodes[1..] {
            m.execute(Command::SetAttribute { node, name: "shapeId".into(), value: Some(id.to_string()) }).unwrap();
        }
        m.execute(Command::SetTransform { node: nodes[2], transform: t([0.0; 3], [0.0, 10.0, 0.0], [1.0; 3]) }).unwrap();
        let before: Vec<_> = nodes.iter().map(|&n| world(&m, n)).collect();
        let entity = m.shape_entity(id).cloned();
        let o = FreezeOptions { translation: false, keep_instances, ..ALL };
        assert_eq!(m.freeze_transforms(&nodes[..3], o).unwrap().frozen, 3);
        for (n, b) in nodes.iter().zip(&before) {
            same(&world(&m, *n), b);
        }
        let ids: Vec<u32> = nodes.iter().map(|&n| m.shape_id(n).unwrap()).collect();
        assert_eq!(ids[0] == ids[1], keep_instances);
        assert!(ids[2] != ids[0] && ids[3] == id && m.shape_entity(id) == entity.as_ref(), "{ids:?}");
        // Alle Nutzer: Das alte Mesh verschwindet mit dem letzten
        m.undo();
        m.freeze_transforms(&nodes, o).unwrap();
        let used: std::collections::HashSet<u32> = nodes.iter().map(|&n| m.shape_id(n).unwrap()).collect();
        assert_eq!(used.len(), if keep_instances { 2 } else { 4 });
        for (n, b) in nodes.iter().zip(&before) {
            same(&world(&m, *n), b);
        }
    }
}

#[test]
fn what_cannot_be_baked_is_skipped() {
    let mut m = doc();
    let light = add(&mut m, InsertKind::SpotLight, None, t([1.0; 3], [0.0, 9.0, 0.0], [1.0; 3]));
    let group = add(&mut m, InsertKind::TransformGroup, None, t([0.0; 3], [0.0; 3], [3.0, 1.0, 1.0]));
    add(&mut m, InsertKind::Primitive(Primitive::Cube), Some(group), t([0.0; 3], [0.0, 45.0, 0.0], [1.0; 3]));
    m.clear_history();
    let r = m.freeze_transforms(&[light, group], ALL).unwrap();
    assert_eq!((r.frozen, r.skipped.len()), (0, 2), "{r:?}");
    assert!(!m.can_undo());
    let spline = add(&mut m, InsertKind::Spline, None, t([3.0, 0.0, 0.0], [0.0, 90.0, 0.0], [1.0; 3]));
    let points = |m: &MapDocument| -> Vec<Vec3> {
        let w: Mat4 = m.world_matrix(spline).unwrap();
        m.spline(spline).unwrap().points.iter().map(|&p| w.transform_point3(p.into())).collect()
    };
    let before = points(&m);
    assert_eq!(m.freeze_transforms(&[spline], ALL).unwrap().frozen, 1);
    same(&points(&m), &before);
}
