//! Undo-fähige Änderungen an Shapes-Entities (Blender-Brücke, Einfügen).

use scene::{MapDocument, PathConfig};
use shapes::{Entity, Indices, Mesh, MeshKind, MeshTrailer, ShapesFile, Subset};

const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files/>
  <Materials>
    <Material name="m" materialId="1" diffuseColor="0.5 0.5 0.5 1"/>
  </Materials>
  <Shapes externalShapesFile="t.i3d.shapes"/>
  <Scene>
    <Shape name="tri" shapeId="1" materialIds="1" nodeId="1"/>
  </Scene>
</i3D>
"#;

fn tri(id: u32, y: f32) -> Entity {
    let mut m = Mesh {
        kind: MeshKind::Shape,
        name: "triShape".into(),
        id,
        bounding_sphere: Some([0.0, 0.0, 0.0, 1.0]),
        options: 0,
        vtx_compression: Some(0.0),
        subsets: vec![Subset { first_vertex: 0, num_vertices: 3, first_index: 0, num_indices: 3, uv_densities: vec![] }],
        material_slots: Some(vec![String::new()]),
        indices: Indices::U16(vec![0, 1, 2]),
        positions: vec![[0.0, y, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        normals: None,
        tangents: None,
        uvs: [None, None, None, None],
        colors: None,
        skin: None,
        generic: None,
        trailer: MeshTrailer::Attachments(vec![]),
        tail: vec![],
    };
    m.sync_options();
    Entity::Mesh(m)
}

fn doc() -> MapDocument {
    let d = i3dxml::Document::from_bytes(XML.as_bytes()).unwrap();
    let mut s = ShapesFile::new(10, 1);
    s.entities.push(tri(1, 0.0));
    MapDocument::from_document_with_shapes(d, None, PathConfig::default(), Some(s))
}

fn y0(m: &MapDocument, id: u32) -> Option<f32> {
    Some(m.shape_entity(id)?.as_mesh()?.positions[0][1])
}

#[test]
fn replace_mesh_is_one_undo_step() {
    let mut m = doc();
    m.set_shape_entity(1, Some(tri(1, 2.0))).unwrap();
    assert_eq!(y0(&m, 1), Some(2.0));
    assert!(m.is_modified());
    assert_eq!(m.take_changes().meshes_changed, [1]);
    assert!(m.undo());
    assert_eq!(y0(&m, 1), Some(0.0));
    assert_eq!(m.take_changes().meshes_changed, [1]);
    assert!(m.redo());
    assert_eq!(y0(&m, 1), Some(2.0));
}

#[test]
fn add_and_remove_in_transaction_restore_order() {
    let mut m = doc();
    m.begin_transaction("Blender");
    let id = m.add_shape_entity(|id| tri(id, 5.0));
    assert_eq!(id, 2);
    m.set_shape_entity(1, None).unwrap();
    m.commit_transaction();
    assert!(m.shape_entity(1).is_none());
    assert_eq!(y0(&m, 2), Some(5.0));
    assert!(m.undo());
    assert!(m.shape_entity(2).is_none());
    let ids: Vec<_> = m.shapes().unwrap().entities.iter().filter_map(Entity::id).collect();
    assert_eq!(ids, [1]);
    assert!(m.redo());
    assert!(m.shape_entity(1).is_none());
    assert_eq!(y0(&m, 2), Some(5.0));
}

#[test]
fn cancel_transaction_rolls_back_meshes() {
    let mut m = doc();
    m.begin_transaction("x");
    m.set_shape_entity(1, Some(tri(1, 3.0))).unwrap();
    m.cancel_transaction();
    assert_eq!(y0(&m, 1), Some(0.0));
    assert!(!m.can_undo());
}

#[test]
fn wrong_entity_id_is_rejected() {
    let mut m = doc();
    assert!(m.set_shape_entity(1, Some(tri(7, 0.0))).is_err());
    assert!(!m.can_undo());
}

#[test]
fn unchanged_entity_records_nothing() {
    let mut m = doc();
    m.set_shape_entity(1, Some(tri(1, 0.0))).unwrap();
    assert!(!m.can_undo());
}

#[test]
fn material_slot_name_is_undoable() {
    let mut m = doc();
    assert_eq!(m.material_slot_name(1, 0), Some(""));
    assert_eq!(m.material_slot_name(1, 1), None);
    m.set_material_slot_name(1, 0, "configColorParts_mat").unwrap();
    assert_eq!(m.material_slot_name(1, 0), Some("configColorParts_mat"));
    assert!(m.is_modified());
    // unverändert → kein weiterer Schritt
    m.set_material_slot_name(1, 0, "configColorParts_mat").unwrap();
    assert!(m.undo());
    assert_eq!(m.material_slot_name(1, 0), Some(""));
    assert!(!m.can_undo());
    assert!(m.redo());
    assert_eq!(m.material_slot_name(1, 0), Some("configColorParts_mat"));
    assert!(m.set_material_slot_name(1, 3, "x").is_err());
    assert!(m.set_material_slot_name(2, 0, "x").is_err());
    assert!(m.set_material_slot_name(1, 0, "€").is_err());
}

#[test]
fn material_slot_name_survives_save() {
    let mut m = doc();
    m.set_material_slot_name(1, 0, "paint_mat").unwrap();
    let bytes = m.shapes().unwrap().to_bytes().unwrap();
    let back = ShapesFile::from_bytes(&bytes).unwrap();
    let mesh = back.get(1).and_then(|e| e.as_mesh()).unwrap();
    assert_eq!(mesh.material_slots.as_deref(), Some(&["paint_mat".to_string()][..]));
}
