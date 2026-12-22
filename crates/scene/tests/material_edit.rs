//! Material pro Objekt (Kopie bei Bedarf), Zusammenfassen gleicher Materialien, Slot-Namen im geteilten Editor.

use scene::{MapDocument, PathConfig};
use shapes::{Entity, Indices, Mesh, MeshKind, MeshTrailer, ShapesFile, Subset};

const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="tex/a_diffuse.png"/>
    <File fileId="2" filename="tex/a_diffuse.png"/>
  </Files>
  <Materials>
    <Material name="red" materialId="1" specularColor="0.5 1 0">
      <Texture fileId="1"/>
      <CustomParameter name="colorScale" value="0.5 0 0"/>
    </Material>
    <Material name="redCopy" materialId="2" specularColor="0.50 1 0">
      <Texture fileId="2"/>
      <CustomParameter name="colorScale" value="0.5 0.0 0"/>
    </Material>
    <Material name="blue" materialId="3" diffuseColor="0 0 1 1"/>
  </Materials>
  <Shapes externalShapesFile="t.i3d.shapes"/>
  <Scene>
    <Shape name="a" shapeId="1" materialIds="1,3" nodeId="1"/>
    <Shape name="b" shapeId="2" materialIds="1" nodeId="2"/>
    <Shape name="c" shapeId="2" materialIds="2" nodeId="3"/>
    <TransformGroup name="tg" nodeId="4">
      <DetailLayer name="d" materialId="2"/>
    </TransformGroup>
  </Scene>
</i3D>
"#;

fn mesh(id: u32, subsets: usize) -> Entity {
    let mut m = Mesh {
        kind: MeshKind::Shape,
        name: format!("m{id}"),
        id,
        bounding_sphere: Some([0.0, 0.0, 0.0, 1.0]),
        options: 0,
        vtx_compression: Some(0.0),
        subsets: (0..subsets)
            .map(|s| Subset { first_vertex: 0, num_vertices: 3, first_index: 3 * s as u32, num_indices: 3, uv_densities: vec![] })
            .collect(),
        material_slots: Some(vec![String::new(); subsets]),
        indices: Indices::U16((0..subsets).flat_map(|_| [0, 1, 2]).collect()),
        positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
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
    s.entities.push(mesh(1, 2));
    s.entities.push(mesh(2, 1));
    MapDocument::from_document_with_shapes(d, None, PathConfig::default(), Some(s))
}

fn node(m: &MapDocument, name: &str) -> scene::NodeId {
    m.find_by_name(name).unwrap()
}

#[test]
fn identical_ignores_name_number_format_and_file_ids() {
    let m = doc();
    assert_eq!(m.identical_material(1), Some(2));
    assert_eq!(m.identical_material(2), Some(1));
    assert_eq!(m.identical_material(3), None);
}

#[test]
fn users_include_shapes_and_material_id_attributes() {
    let m = doc();
    assert_eq!(m.material_users(1), [node(&m, "a"), node(&m, "b")]);
    let d = m.document().iter_tag("DetailLayer").next().unwrap();
    assert_eq!(m.material_users(2), [node(&m, "c"), d]);
}

#[test]
fn isolate_copies_shared_material_for_the_object_only() {
    let mut m = doc();
    let before = m.document().to_bytes().unwrap();
    let a = node(&m, "a");
    let id = m.isolate_material(a, 1).unwrap();
    assert_eq!(id, 4);
    assert_eq!(m.attr(a, "materialIds").as_deref(), Some("4,3"));
    assert_eq!(m.attr(node(&m, "b"), "materialIds").as_deref(), Some("1"));
    let copy = m.material(4).unwrap().clone();
    assert_eq!(copy.name, "red");
    assert_eq!(copy.custom_parameters, m.material(1).unwrap().custom_parameters);
    assert_eq!(copy.diffuse_file, Some(1));
    assert_eq!(m.material_signature(4), m.material_signature(1));
    // direkt hinter dem Original
    let order: Vec<u32> = m.materials().iter().map(|x| x.material_id).collect();
    assert_eq!(order, [1, 4, 2, 3]);
    // jetzt alleiniger Nutzer: keine weitere Kopie
    assert_eq!(m.isolate_material(a, 4).unwrap(), 4);
    assert_eq!(m.isolate_material(node(&m, "b"), 1).unwrap(), 1);
    assert!(m.isolate_material(node(&m, "b"), 3).is_err());
    assert!(m.undo());
    assert!(!m.can_undo(), "ein Schritt");
    assert_eq!(m.document().to_bytes().unwrap(), before);
}

#[test]
fn merge_moves_all_references_and_deletes_the_material() {
    let mut m = doc();
    let before = m.document().to_bytes().unwrap();
    assert_eq!(m.merge_material(2, 1).unwrap(), 2);
    assert!(m.material(2).is_none());
    assert_eq!(m.attr(node(&m, "c"), "materialIds").as_deref(), Some("1"));
    let d = m.document().iter_tag("DetailLayer").next().unwrap();
    assert_eq!(m.attr(d, "materialId").as_deref(), Some("1"));
    assert_eq!(m.undo_label(), Some("Materialien zusammenfassen"));
    assert!(m.undo());
    assert_eq!(m.document().to_bytes().unwrap(), before);
}

#[test]
fn shared_slot_name_covers_every_subset_with_the_material() {
    let mut m = doc();
    // a: Subset 0 (Material 1) in Mesh 1; b: Subset 0 in Mesh 2 (geteilt mit c, Material 2)
    assert_eq!(m.set_material_slot_name_for_material(1, "paint_mat").unwrap(), 2);
    assert_eq!(m.material_slot_name(1, 0), Some("paint_mat"));
    assert_eq!(m.material_slot_name(1, 1), Some(""));
    assert_eq!(m.material_slot_name(2, 0), Some("paint_mat"));
    assert_eq!(m.set_material_slot_name_for_material(1, "paint_mat").unwrap(), 0);
    assert!(m.undo());
    assert_eq!(m.material_slot_name(1, 0), Some(""));
    assert_eq!(m.material_slot_name(2, 0), Some(""));
    assert!(!m.can_undo());
}

#[test]
fn usage_lists_every_material_once_per_element() {
    let m = doc();
    let u = m.material_usage();
    assert_eq!(u.users(1), m.material_users(1));
    assert_eq!(u.users(2), m.material_users(2));
    assert_eq!(u.users(3), [node(&m, "a")]);
    assert_eq!(m.duplicate_materials(), [(2, 1)].into());
}

#[test]
fn replacing_one_subset_keeps_the_old_material() {
    let mut m = doc();
    let before = m.document().to_bytes().unwrap();
    m.set_material_slot_name(2, 0, "paint").unwrap();
    let a = node(&m, "a");
    // b und c teilen Mesh 2; Material 2 hat damit den Slot-Namen „paint“
    m.replace_subset_material(a, 1, 2, true).unwrap();
    assert_eq!(m.attr(a, "materialIds").as_deref(), Some("1,2"));
    assert!(m.material(3).is_some(), "bisheriges Material bleibt");
    assert_eq!(m.material_slot_name(1, 1), Some("paint"));
    assert_eq!(m.undo_label(), Some("Material ersetzen"));
    assert!(m.undo() && m.undo());
    assert_eq!(m.document().to_bytes().unwrap(), before);
    m.replace_subset_material(a, 1, 2, false).unwrap();
    assert_eq!(m.material_slot_name(1, 1), Some(""));
    assert!(m.replace_subset_material(a, 2, 1, false).is_err());
    assert!(m.replace_subset_material(a, 0, 99, false).is_err());
}

#[test]
fn replacing_several_materials_is_one_step_and_resolves_chains() {
    let mut m = doc();
    let before = m.document().to_bytes().unwrap();
    assert_eq!(m.replace_materials(&[(3, 2), (2, 1)], true).unwrap(), 3, "a, c und DetailLayer");
    assert_eq!(m.attr(node(&m, "a"), "materialIds").as_deref(), Some("1,1"));
    assert_eq!(m.attr(node(&m, "c"), "materialIds").as_deref(), Some("1"));
    assert_eq!(m.materials().len(), 1);
    assert!(m.undo());
    assert!(!m.can_undo());
    assert_eq!(m.document().to_bytes().unwrap(), before);
    assert!(m.replace_materials(&[(1, 2), (2, 1)], true).is_err(), "Kreis");
    assert_eq!(m.document().to_bytes().unwrap(), before);
    assert_eq!(m.replace_materials(&[(1, 1)], true).unwrap(), 0);
}

#[test]
fn only_unused_materials_can_be_deleted() {
    let mut m = doc();
    assert!(m.delete_unused_materials(&[3]).is_err());
    m.replace_subset_material(node(&m, "a"), 1, 1, false).unwrap();
    m.delete_unused_materials(&[3]).unwrap();
    assert!(m.material(3).is_none());
    assert!(m.undo());
    assert!(m.material(3).is_some());
}

#[test]
fn suggestions_prefer_equal_names_and_skip_bare_materials() {
    let xml = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files><File fileId="1" filename="a.png"/></Files>
  <Materials>
    <Material name="Wood" materialId="1"><Texture fileId="1"/></Material>
    <Material name="Concrete_mat" materialId="2"><Texture fileId="1"/></Material>
    <Material name="RoofMetal" materialId="3"><Texture fileId="1"/></Material>
    <Material name="Glass" materialId="4"><Texture fileId="1"/></Material>
    <Material name="Glass" materialId="5"><Normalmap fileId="1"/></Material>
    <Material name="wood" materialId="6" diffuseColor="1 1 1 1"/>
    <Material name="concrete.001" materialId="7"/>
    <Material name="roof" materialId="8"/>
    <Material name="glass" materialId="9"/>
    <Material name="lamp" materialId="10"/>
    <Material name="wood" materialId="11"/>
  </Materials>
  <Scene/>
</i3D>"#;
    let d = i3dxml::Document::from_bytes(xml.as_bytes()).unwrap();
    let m = MapDocument::from_document(d, None, PathConfig::default());
    let s = |id| m.suggest_replacement(id, &Default::default());
    assert_eq!(s(6).unwrap().certain(), Some(1), "das leere „wood“ (11) ist kein Ziel");
    assert_eq!(s(7).unwrap().certain(), Some(2));
    let roof = s(8).unwrap();
    assert_eq!((roof.certain(), roof.materials), (None, vec![3]));
    let glass = s(9).unwrap();
    assert_eq!((glass.certain(), glass.materials), (None, vec![4, 5]));
    assert_eq!(s(10), None);
    assert_eq!(m.suggest_replacement(6, &[1].into()), None);
}

/// Editor und Blender-Export zählen gleich: ein mehrfach aufgestelltes Shape zählt je Subset einmal.
#[test]
fn slot_name_of_a_material_does_not_depend_on_the_number_of_instances() {
    let xml = XML.replace(
        "</Scene>",
        r#"<Shape name="b2" shapeId="2" materialIds="3" nodeId="10"/><Shape name="b3" shapeId="2" materialIds="3" nodeId="11"/><Shape name="b4" shapeId="2" materialIds="3" nodeId="12"/><Shape name="e" shapeId="3" materialIds="3" nodeId="13"/></Scene>"#,
    );
    let mut shapes = ShapesFile::new(10, 0);
    shapes.entities = vec![mesh(1, 2), mesh(2, 1), mesh(3, 1)];
    let mut m = MapDocument::from_document_with_shapes(i3dxml::Document::parse(&xml).unwrap(), None, PathConfig::default(), Some(shapes));
    m.set_material_slot_name(1, 1, "y").unwrap();
    m.set_material_slot_name(2, 0, "x").unwrap();
    m.set_material_slot_name(3, 0, "y").unwrap();
    assert_eq!(m.slot_name_of_material(3).as_deref(), Some("y"));
    assert_eq!(m.material_slot_names()[&3], "y");
}
