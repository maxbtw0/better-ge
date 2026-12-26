//! Map-Prüfung auf einer synthetischen Map: ebenes Gelände auf 50 m Höhe.

use std::path::Path;

use scene::fields::paint::Severity;
use scene::glam::{Vec2, Vec3};
use scene::insert::Primitive;
use scene::map_check::{CheckKind, CheckReport};
use scene::{Command, MapDocument, NodeId, OpenOptions, PathConfig};
use terrain::Grid;

#[path = "common/mod.rs"]
mod common;

const MAP: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="data/dem.png"/>
    <File fileId="2" filename="tree.i3d"/>
    <File fileId="3" filename="floor.i3d"/>
  </Files>
  <Materials>
  </Materials>
  <Shapes>
  </Shapes>
  <Scene>
    <TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1"/>
    <TransformGroup name="gameplay" nodeId="2"/>
  </Scene>
</i3D>
"#;

const EMPTY: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
  </Files>
  <Materials>
  </Materials>
  <Shapes>
  </Shapes>
  <Scene>
    <TransformGroup name="root" nodeId="1"/>
  </Scene>
</i3D>
"#;

fn open(p: &Path) -> MapDocument {
    MapDocument::open_with(p, OpenOptions { paths: PathConfig::with_data_dir("C:/nonexistent/data"), load_shapes: true }).unwrap()
}

fn node(map: &mut MapDocument, tag: &str, parent: Option<NodeId>, name: &str, at: [f32; 3], attrs: &[(&str, &str)]) -> NodeId {
    let mut a = vec![("name".to_string(), name.to_string()), ("translation".into(), format!("{} {} {}", at[0], at[1], at[2]))];
    a.extend(attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    map.execute(Command::CreateNode { parent, index: None, tag: tag.into(), attrs: a }).unwrap().created.unwrap()
}

/// Würfel oder Ebene; Würfel liegen mit der Unterseite auf `at`.
fn shape(map: &mut MapDocument, primitive: Primitive, parent: Option<NodeId>, name: &str, at: [f32; 3], attrs: &[(&str, &str)]) -> NodeId {
    let version = map.shapes_version();
    let id = map.add_shape_entity(|id| {
        let mut m = primitive.geometry().to_mesh(name, id, version);
        let low = m.positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
        m.positions.iter_mut().for_each(|p| p[1] -= low);
        if let Some(s) = &mut m.bounding_sphere {
            s[1] -= low;
        }
        shapes::Entity::Mesh(m)
    });
    let id = id.to_string();
    let mut a = vec![("shapeId", id.as_str())];
    a.extend_from_slice(attrs);
    node(map, "Shape", parent, name, at, &a)
}

/// Map mit ebenem Gelände, `tree.i3d` (Stamm von −0,5 m bis zur Wurzel) und `floor.i3d` (großer Quader).
fn make_map(name: &str) -> MapDocument {
    let dir = common::scratch(&format!("check_{name}"));
    std::fs::create_dir_all(dir.join("data")).unwrap();
    let mut dem = Grid::new(513, 513);
    dem.data.fill((50.0f32 / 255.0 * 65535.0).round() as u16);
    terrain::png_io::save_heightmap(dir.join("data/dem.png"), &dem).unwrap();
    for file in ["tree.i3d", "floor.i3d"] {
        std::fs::write(dir.join(file), EMPTY).unwrap();
        let mut m = open(&dir.join(file));
        let root = Some(m.roots()[0]);
        if file == "tree.i3d" {
            shape(&mut m, Primitive::Cube, root, "LOD0", [0.0, -0.5, 0.0], &[("static", "true"), ("splitType", "3")]);
        } else {
            shape(&mut m, Primitive::Cube, root, "floor", [0.0, 0.0, 0.0], &[("scale", "8 4 8")]);
        }
        m.save(dir.join(file)).unwrap();
    }
    std::fs::write(dir.join("t.i3d"), MAP).unwrap();
    open(&dir.join("t.i3d"))
}

fn names(map: &MapDocument, r: &CheckReport, kind: CheckKind) -> Vec<String> {
    let mut v: Vec<String> = r.findings.iter().filter(|f| f.kind == kind).map(|f| f.node.map_or("-".into(), |n| map.name(n))).collect();
    v.sort();
    v
}

fn tree(map: &mut MapDocument, name: &str, at: [f32; 3]) -> NodeId {
    node(map, "ReferenceNode", None, name, at, &[("referenceId", "2")])
}

#[test]
fn trees_float_only_when_the_trunk_ends_above_everything() {
    let mut map = make_map("trees");
    tree(&mut map, "onGround", [0.0, 50.0, 0.0]);
    tree(&mut map, "trunkStillInside", [10.0, 50.4, 0.0]);
    let high = tree(&mut map, "high", [20.0, 53.0, 0.0]);
    tree(&mut map, "slightly", [30.0, 50.56, 0.0]);
    let hidden = node(&mut map, "TransformGroup", None, "hidden", [0.0; 3], &[("visibility", "false")]);
    node(&mut map, "ReferenceNode", Some(hidden), "invisible", [40.0, 60.0, 0.0], &[("referenceId", "2")]);
    // auf einem Felsen der Map bzw. auf dem Quader einer Referenz
    shape(&mut map, Primitive::Cube, None, "rock", [60.0, 50.0, 0.0], &[("scale", "4 5 4")]);
    let top = |m: &MapDocument, name: &str| {
        let n = m.find_by_name(name).unwrap();
        let mesh = m.mesh(n).unwrap();
        mesh.positions.iter().map(|&p| m.world_matrix(n).unwrap().transform_point3(p.into()).y).fold(f32::MIN, f32::max)
    };
    let rock = top(&map, "rock");
    tree(&mut map, "onRock", [60.0, rock, 0.0]);
    node(&mut map, "ReferenceNode", None, "building", [90.0, 50.0, 0.0], &[("referenceId", "3")]);
    let height = (rock - 50.0) / 5.0 * 4.0;
    tree(&mut map, "onBuilding", [91.0, 50.0 + height, 1.0]);
    tree(&mut map, "behindTheTerrain", [900.0, 90.0, 0.0]);
    let r = map.check(&CheckKind::ALL);
    assert_eq!(names(&map, &r, CheckKind::Trees), ["high", "slightly"]);
    assert_eq!((r.tree_count(), r.trees["tree"]), (8, 8), "gezählt werden alle");
    let f = r.findings.iter().find(|f| f.node == Some(high)).unwrap();
    assert!((f.offset.unwrap() - 2.5).abs() < 0.02 && f.severity == Severity::Error, "{f:?}");
    assert!(r.findings.iter().any(|f| f.severity == Severity::Warning && f.kind == CheckKind::Trees));

    assert_eq!(map.place_on_ground(&r.findings).unwrap(), 2);
    assert!((map.world_matrix(high).unwrap().w_axis.y - 50.0).abs() < 0.01, "Pivot auf dem Boden, nicht das Stammende");
    assert!(names_of_floating(&mut map).is_empty());
    assert!(map.undo());
    assert_eq!(names_of_floating(&mut map).len(), 2, "ein Undo-Schritt");
}

fn names_of_floating(map: &mut MapDocument) -> Vec<String> {
    let r = map.check(&[CheckKind::Trees]);
    names(map, &r, CheckKind::Trees)
}

#[test]
fn only_lying_decals_in_the_air_are_reported() {
    let mut map = make_map("decals");
    let decal = [("decalLayer", "1")];
    shape(&mut map, Primitive::Plane, None, "flat", [0.0, 50.01, 0.0], &decal);
    shape(&mut map, Primitive::Plane, None, "floating", [20.0, 50.6, 0.0], &decal);
    shape(&mut map, Primitive::Plane, None, "onTheWall", [40.0, 52.0, 0.0], &[("decalLayer", "1"), ("rotation", "90 0 0")]);
    shape(&mut map, Primitive::Plane, None, "projected", [60.0, 55.0, 0.0], &[("decalLayer", "1"), ("terrainDecal", "true")]);
    shape(&mut map, Primitive::Plane, None, "sheet", [80.0, 55.0, 0.0], &[]);
    shape(&mut map, Primitive::Plane, None, "gravelDecal", [100.0, 50.9, 0.0], &[]);
    // liegt auf der Ebene „sheet“, eine zweite Decal-Ebene trägt dagegen nichts
    shape(&mut map, Primitive::Plane, None, "onPlane", [80.0, 55.01, 0.0], &decal);
    let r = map.check(&[CheckKind::Decals]);
    assert_eq!(names(&map, &r, CheckKind::Decals), ["floating", "gravelDecal"]);
    assert_eq!(r.checked[&CheckKind::Decals], 4);
}

#[test]
fn start_point_is_found_and_created() {
    let mut map = make_map("start");
    let r = map.check(&[CheckKind::StartPoint]);
    assert_eq!((r.findings.len(), r.findings[0].node), (1, None));
    assert!(map.create_start_point(Vec2::splat(5000.0)).is_err());
    let n = map.create_start_point(Vec2::new(10.0, 20.0)).unwrap();
    assert_eq!(map.start_point(), Some(n));
    assert!(map.world_matrix(n).unwrap().w_axis.truncate().distance(Vec3::new(10.0, 50.0, 20.0)) < 0.01);
    assert!(map.check(&[CheckKind::StartPoint]).findings.is_empty());
    assert!(map.create_start_point(Vec2::ZERO).is_err(), "nur einer");
    assert!(map.undo() && map.start_point().is_none());

    let dir = common::scratch("check_no_terrain");
    std::fs::write(dir.join("t.i3d"), EMPTY).unwrap();
    assert!(open(&dir.join("t.i3d")).check(&CheckKind::ALL).findings.is_empty(), "ein Gebäude braucht keinen Startpunkt");
}

#[test]
fn traffic_lanes_and_parked_cars() {
    let mut map = make_map("traffic");
    let gameplay = map.find_by_name("gameplay");
    let system = node(&mut map, "TransformGroup", gameplay, "verkehr", [0.0; 3], &[]);
    map.set_user_attribute(system, "onCreate", "scriptCallback", "TrafficSystem.onCreate").unwrap();
    let lane = |map: &mut MapDocument, name: &str, parent: Option<NodeId>, z: f32, middle: f32| {
        let points = vec![[0.0, 50.0, z], [40.0, middle, z], [80.0, 50.0, z]];
        let id = map.add_shape_entity(|id| shapes::Entity::Spline(shapes::Spline { kind: shapes::SplineKind::Cubic, name: name.into(), id, flags1: 0, points, flags2: Some(0), tail: Vec::new() })).to_string();
        node(map, "Shape", parent, name, [0.0; 3], &[("shapeId", &id)])
    };
    lane(&mut map, "good", Some(system), 0.0, 50.1);
    lane(&mut map, "hump", Some(system), 10.0, 53.0);
    lane(&mut map, "sunken", Some(system), 20.0, 48.0);
    lane(&mut map, "otherSpline", None, 30.0, 53.0);
    let cars = node(&mut map, "TransformGroup", Some(system), "parkedCars", [0.0; 3], &[]);
    for (name, y) in [("ok", 50.02), ("deep", 49.5), ("air", 50.3)] {
        node(&mut map, "TransformGroup", Some(cars), name, [0.0, y, -20.0], &[]);
    }
    let r = map.check(&CheckKind::ALL);
    assert_eq!(names(&map, &r, CheckKind::TrafficSplines), ["hump", "sunken"]);
    assert_eq!(names(&map, &r, CheckKind::ParkedCars), ["air", "deep"]);
    let deep = r.findings.iter().find(|f| f.offset.is_some_and(|o| o < 0.0) && f.kind == CheckKind::ParkedCars).unwrap();
    assert!(deep.text.contains("is 0.50 m in the ground"), "{}", deep.text);
}

#[test]
fn bodies_below_a_dynamic_body() {
    let mut map = make_map("bodies");
    let outer = node(&mut map, "TransformGroup", None, "dynamic", [0.0, 60.0, 0.0], &[("dynamic", "true")]);
    let between = node(&mut map, "TransformGroup", Some(outer), "group", [0.0; 3], &[]);
    node(&mut map, "TransformGroup", Some(between), "badStatic", [0.0; 3], &[("static", "true")]);
    node(&mut map, "TransformGroup", Some(outer), "badDynamic", [0.0; 3], &[("dynamic", "true")]);
    node(&mut map, "TransformGroup", Some(outer), "child", [0.0; 3], &[("compoundChild", "true")]);
    node(&mut map, "TransformGroup", Some(outer), "kinematic", [0.0; 3], &[("kinematic", "true")]);
    node(&mut map, "TransformGroup", None, "behind", [0.0; 3], &[("static", "true")]);
    let r = map.check(&[CheckKind::RigidBodies]);
    assert_eq!(names(&map, &r, CheckKind::RigidBodies), ["badDynamic", "badStatic"]);
}

#[test]
fn the_background_job_can_be_cancelled() {
    let mut map = make_map("cancel");
    tree(&mut map, "tree", [0.0, 60.0, 0.0]);
    let job = map.prepare_check(&CheckKind::ALL);
    let r = std::thread::spawn(move || job.run(&|_, _| false)).join().unwrap();
    assert_eq!(r, None);
}
