//! Erzeugt tests/T25_freeze: jedes Objekt vor und nach „Freeze Transformations“, zum Vergleich im GE (docs/ge-tests.md, T25).
//! Aufruf (Repo-Root): cargo run -p scene --example make_t25
use scene::freeze::FreezeOptions;
use scene::glam::Vec3;
use scene::insert::Primitive;
use scene::{Command, InsertKind, MapDocument, NodeId, PathConfig, RigidBody, Transform};

const XML: &str = "<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>\n<i3D name=\"T25_freeze\" version=\"1.6\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:noNamespaceSchemaLocation=\"http://i3d.giants.ch/schema/i3d-1.6.xsd\">\n  <Asset>\n    <Export program=\"GIANTS Editor 64bit\" version=\"10.0.14\"/>\n  </Asset>\n  <Files>\n    <File fileId=\"1\" filename=\"bricks_diffuse.dds\"/>\n    <File fileId=\"2\" filename=\"bricks_normal.dds\"/>\n  </Files>\n  <Materials>\n    <Material name=\"bricks\" materialId=\"1\"><Texture fileId=\"1\"/><Normalmap fileId=\"2\"/></Material>\n  </Materials>\n  <Shapes>\n  </Shapes>\n  <Scene>\n  </Scene>\n</i3D>\n";
const TEXTURES: &str = "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/maps/textures/shared";

type Error = Box<dyn std::error::Error>;

fn add(map: &mut MapDocument, parent: NodeId, kind: InsertKind, name: &str, at: [f32; 3], turn: [f32; 3], scale: [f32; 3]) -> Result<NodeId, Error> {
    let node = map.insert_object(kind)?;
    map.execute(Command::Rename { node, name: name.into() })?;
    map.execute(Command::MoveNode { node, new_parent: Some(parent), index: None, keep_world: false })?;
    map.execute(Command::SetTransform { node, transform: Transform { translation: at.into(), rotation_deg: turn.into(), scale: scale.into() } })?;
    if map.mesh(node).is_some() {
        map.execute(Command::SetAttribute { node, name: "materialIds".into(), value: Some("1".into()) })?;
        map.set_rigid_body(node, RigidBody::Static)?;
    }
    Ok(node)
}

/// Eine Reihe; gibt die Objekte zurück, die zurückgesetzt werden.
fn row(map: &mut MapDocument, name: &str, z: f32) -> Result<Vec<NodeId>, Error> {
    let shape = InsertKind::Primitive;
    let group = map.insert_object(InsertKind::TransformGroup)?;
    map.execute(Command::Rename { node: group, name: name.into() })?;
    map.execute(Command::SetTransform { node: group, transform: Transform { translation: Vec3::new(0.0, 0.0, z), ..Transform::IDENTITY } })?;
    let one = [1.0; 3];
    let mut out = vec![
        add(map, group, shape(Primitive::Cube), "1_gedreht", [0.0, 1.0, 0.0], [20.0, 35.0, 10.0], one)?,
        add(map, group, shape(Primitive::Pyramid), "2_ungleich_skaliert", [4.0, 1.0, 0.0], [0.0, 30.0, 25.0], [2.5, 1.0, 0.6])?,
        add(map, group, shape(Primitive::Pyramid), "3_gespiegelt", [8.0, 1.0, 0.0], [0.0, 20.0, 30.0], [-1.5, 1.5, 1.0])?,
        add(map, group, shape(Primitive::Cube), "4_mit_kind", [12.0, 1.0, 0.0], [0.0, 40.0, 0.0], [1.5; 3])?,
    ];
    add(map, out[3], shape(Primitive::Cone), "kind", [0.0, 1.0, 0.0], [0.0, 0.0, 30.0], [0.6; 3])?;
    let a = add(map, group, shape(Primitive::Cylinder), "5a_instanz", [16.0, 1.0, 0.0], [0.0, 0.0, 40.0], [1.0, 2.0, 1.0])?;
    let b = add(map, group, shape(Primitive::Cylinder), "5b_instanz", [19.0, 1.0, 0.0], [0.0, 0.0, 40.0], [1.0, 2.0, 1.0])?;
    let (own, shared) = (map.shape_id(b).ok_or("Mesh")?, map.shape_id(a).ok_or("Mesh")?);
    map.execute(Command::SetAttribute { node: b, name: "shapeId".into(), value: Some(shared.to_string()) })?;
    map.set_shape_entity(own, None)?;
    let moving = add(map, group, shape(Primitive::Pyramid), "6_dynamisch", [23.0, 1.0, 0.0], [0.0, 30.0, 45.0], [2.0, 1.0, 1.0])?;
    map.set_rigid_body(moving, RigidBody::Dynamic)?;
    let spline = add(map, group, InsertKind::Spline, "7_spline", [27.0, 1.0, 0.0], [0.0, 30.0, 45.0], [1.5; 3])?;
    out.extend([a, b, moving, spline]);
    Ok(out)
}

/// Punkte von Mesh oder Spline relativ zur Reihe.
fn points(map: &MapDocument, node: NodeId) -> Vec<Vec3> {
    let world = map.world_matrix(node).unwrap_or_default();
    let local = map.mesh(node).map(|m| &m.positions).or_else(|| map.spline(node).map(|s| &s.points)).expect("Geometrie");
    local.iter().map(|&p| world.transform_point3(p.into())).collect()
}

fn main() -> Result<(), Error> {
    let out = std::path::Path::new("tests/T25_freeze");
    std::fs::create_dir_all(out)?;
    for kind in ["diffuse", "normal"] {
        std::fs::copy(format!("{TEXTURES}/bricksGeneric_{kind}.dds"), out.join(format!("bricks_{kind}.dds")))?;
    }
    let mut map = MapDocument::from_document(i3dxml::Document::from_bytes(XML.as_bytes())?, None, PathConfig::default());
    row(&mut map, "vorher", 0.0)?;
    let nodes = row(&mut map, "nachher", 6.0)?;
    let before: Vec<_> = nodes.iter().map(|&n| points(&map, n)).collect();
    let report = map.freeze_transforms(&nodes, FreezeOptions { translation: false, rotation: true, scale: true, keep_instances: true })?;
    assert_eq!((report.frozen, report.skipped.len()), (nodes.len(), 0), "{report:?}");
    let moved = nodes.iter().zip(&before).flat_map(|(&n, b)| points(&map, n).into_iter().zip(b.clone())).map(|(a, b)| a.distance(b)).fold(0.0, f32::max);
    println!("{} Objekte, größte Abweichung {moved} m", report.frozen);
    let saved = map.save(out.join("T25_freeze.i3d"))?;
    println!("gekocht: {:?}", saved.cooked);
    Ok(())
}
