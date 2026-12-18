//! Native collision cooking on save (`scene::cooking`).

mod common;

use scene::{MapDocument, PathConfig};
use shapes::{Attachment, Entity, Indices, Mesh, MeshKind, MeshTrailer, ShapesFile, Subset};

const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files/>
  <Materials>
    <Material name="m" materialId="1" diffuseColor="0.5 0.5 0.5 1"/>
  </Materials>
  <Shapes externalShapesFile="t.i3d.shapes"/>
  <Scene>
    <Shape name="staticBox" shapeId="1" static="true" materialIds="1" nodeId="1"/>
    <Shape name="dynamicBox" shapeId="2" dynamic="true" materialIds="1" nodeId="2"/>
    <TransformGroup name="kinematicGroup" kinematic="true" compound="true" nodeId="3">
      <Shape name="child" shapeId="3" compoundChild="true" materialIds="1" nodeId="4"/>
    </TransformGroup>
    <Shape name="trigger" shapeId="4" static="true" trigger="true" materialIds="1" nodeId="5"/>
    <Shape name="visual" shapeId="5" materialIds="1" nodeId="6"/>
    <Shape name="orphanChild" shapeId="6" compoundChild="true" collision="false" materialIds="1" nodeId="7"/>
    <Shape name="alreadyCooked" shapeId="7" static="true" materialIds="1" nodeId="8"/>
  </Scene>
</i3D>
"#;

fn cube_positions() -> Vec<[f32; 3]> {
    let mut p = Vec::new();
    for z in [0.0, 1.0] {
        for y in [0.0, 2.0] {
            for x in [0.0, 0.5] {
                p.push([x, y, z]);
            }
        }
    }
    p
}

fn cube_indices() -> Vec<u32> {
    vec![0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5]
}

fn cube(id: u32, attachments: Vec<Attachment>) -> Entity {
    let idx = cube_indices();
    let mut m = Mesh {
        kind: MeshKind::Shape,
        name: format!("cube{id}"),
        id,
        bounding_sphere: Some([0.25, 1.0, 0.5, 1.2]),
        options: 0,
        vtx_compression: Some(0.0),
        subsets: vec![Subset { first_vertex: 0, num_vertices: 8, first_index: 0, num_indices: idx.len() as u32, uv_densities: vec![] }],
        material_slots: Some(vec![String::new()]),
        indices: Indices::U16(idx.iter().map(|&i| i as u16).collect()),
        positions: cube_positions(),
        normals: None,
        tangents: None,
        uvs: [None, None, None, None],
        colors: None,
        skin: None,
        generic: None,
        trailer: MeshTrailer::Attachments(attachments),
        tail: vec![],
    };
    m.sync_options();
    Entity::Mesh(m)
}

fn flags(file: &ShapesFile, id: u32) -> Vec<u32> {
    let i = file.id_index()[&id];
    file.entities[i].as_mesh().unwrap().attachments().iter().map(|a| a.flags).collect()
}

#[test]
fn save_cooks_missing_attachments() {
    let d = i3dxml::Document::from_bytes(XML.as_bytes()).unwrap();
    let mut s = ShapesFile::new(10, 0);
    for id in 1..=6 {
        s.entities.push(cube(id, vec![]));
    }
    let kept = Attachment { flags: 1, floats: None, data: b"tm\x03\x00 GE-Daten bleiben".to_vec() };
    s.entities.push(cube(7, vec![kept.clone()]));
    let mut m = MapDocument::from_document_with_shapes(d, None, PathConfig::default(), Some(s));
    let dir = common::scratch("collision_cooking");
    let report = m.save(dir.join("t.i3d")).unwrap();
    assert_eq!(report.cooked.triangle_meshes, 2, "static + compound child without rigid body ancestor");
    assert_eq!(report.cooked.convex_hulls, 3, "dynamic, kinematic compound child, static trigger");
    let file = ShapesFile::load(dir.join("t.i3d.shapes")).unwrap();
    assert_eq!(flags(&file, 1), [1]);
    assert_eq!(flags(&file, 2), [2]);
    assert_eq!(flags(&file, 3), [2]);
    assert_eq!(flags(&file, 4), [2]);
    assert!(flags(&file, 5).is_empty(), "no rigid body, no collision data");
    assert_eq!(flags(&file, 6), [1]);
    let i = file.id_index()[&7];
    assert_eq!(file.entities[i].as_mesh().unwrap().attachments(), [kept], "existing attachment untouched");
    let tm = &file.entities[file.id_index()[&1]].as_mesh().unwrap().attachments()[0].data;
    assert_eq!(*tm, collision::cook_triangle_mesh(&cube_positions(), &cube_indices()));
    let cm = &file.entities[file.id_index()[&2]].as_mesh().unwrap().attachments()[0].data;
    assert_eq!(*cm, collision::cook_convex_hull(&cube_positions()));
    // nothing left to cook on the next save
    let report = m.save(dir.join("t.i3d")).unwrap();
    assert_eq!(report.cooked.total(), 0);
}

#[test]
fn static_and_dynamic_use_of_one_shape_gets_tm_then_cm() {
    let xml = XML.replace(r#"shapeId="2" dynamic="true""#, r#"shapeId="1" dynamic="true""#);
    let d = i3dxml::Document::from_bytes(xml.as_bytes()).unwrap();
    let mut s = ShapesFile::new(10, 0);
    s.entities.push(cube(1, vec![]));
    let scene = d.find(d.root(), "Scene");
    let stats = scene::cooking::cook_missing(&d, scene, &mut s);
    assert_eq!((stats.triangle_meshes, stats.convex_hulls), (1, 1));
    assert_eq!(flags(&s, 1), [1, 2]);
}

/// The rule reproduces which attachments GE wrote into mapUS (847 of 847).
#[test]
fn map_us_required_collisions_match_ge() {
    let Some(i3d) = common::repo_file("mapUS.i3d") else { return };
    let Some(shp) = common::repo_file("mapUS.i3d.shapes") else { return };
    let d = i3dxml::Document::from_bytes(&std::fs::read(i3d).unwrap()).unwrap();
    let file = ShapesFile::load(shp).unwrap();
    let needs = scene::cooking::required_collisions(&d, d.find(d.root(), "Scene"));
    let mut checked = 0;
    for mesh in file.meshes() {
        let has = |f: u32| mesh.attachments().iter().any(|a| a.flags == f);
        let need = needs.get(&mesh.id).copied().unwrap_or_default();
        assert_eq!((need.triangle_mesh, need.convex_hull), (has(1), has(2)), "{} #{}", mesh.name, mesh.id);
        checked += mesh.attachments().len();
    }
    assert_eq!(checked, 849);
}
