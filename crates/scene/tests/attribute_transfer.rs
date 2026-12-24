//! „Attribute übertragen“: Gruppen, unpassende Ziele, unterschiedliche Slot-Zahlen, ein Undo-Schritt.

use scene::attribute_transfer::{Group, Groups};
use scene::{MapDocument, NodeId, PathConfig, RigidBody};

const SRC: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Materials>
    <Material name="a" materialId="1"/><Material name="b" materialId="2"/><Material name="c" materialId="3"/>
  </Materials>
  <PerInstanceMaterialParameters>
    <PerInstanceMaterialParameter nodeId="1"><CustomParameter materialIndex="1" name="uv" value="2 "/></PerInstanceMaterialParameter>
    <PerInstanceMaterialParameter nodeId="3"><CustomParameter materialIndex="0" name="old" value="1 "/><CustomParameter materialIndex="2" name="own" value="1 "/></PerInstanceMaterialParameter>
  </PerInstanceMaterialParameters>
  <Scene>
    <Shape name="src" shapeId="1" translation="1 2 3" visibility="false" static="true" collisionFilterMask="0xff" density="2" castsShadows="true" receiveShadows="true" clipDistance="150" weatherPreventMask="254" materialIds="1,2" nodeId="1"/>
    <Shape name="one" shapeId="2" castsShadows="false" receiveShadows="false" doubleSided="true" clipDistance="50" objectMask="0xff" materialIds="3" nodeId="2"/>
    <Shape name="three" shapeId="3" dynamic="true" compound="true" castsShadows="true" receiveShadows="true" materialIds="3, 3, 3" nodeId="3">
      <Shape name="child" shapeId="4" compoundChild="true" castsShadows="true" receiveShadows="true" materialIds="3" nodeId="4"/>
    </Shape>
    <Light name="light" type="point" nodeId="5"/>
    <TransformGroup name="group" nodeId="6"/>
    <ReferenceNode name="ref" referenceId="1" nodeId="7"/>
  </Scene>
  <UserAttributes>
    <UserAttribute nodeId="1"><Attribute name="score" type="integer" value="5"/></UserAttribute>
    <UserAttribute nodeId="6"><Attribute name="onCreate" type="scriptCallback" value="X.y"/><Attribute name="score" type="string" value="alt"/></UserAttribute>
  </UserAttributes>
</i3D>
"#;

fn open() -> MapDocument {
    MapDocument::from_document(i3dxml::Document::parse(SRC).unwrap(), None, PathConfig::default())
}

fn n(m: &MapDocument, name: &str) -> NodeId {
    m.find_by_name(name).unwrap()
}

fn only(g: Group) -> Groups {
    let mut groups = Groups::NONE;
    *groups.get_mut(g) = true;
    groups
}

#[test]
fn default_groups_apply_to_many_targets_in_one_undo_step() {
    let mut m = open();
    let before = m.document().write();
    let names = ["src", "one", "three", "light", "group", "ref"];
    let nodes = names.map(|x| n(&m, x));
    let r = m.transfer_attributes(nodes[0], &nodes, Groups::default()).unwrap();
    assert_eq!((r.targets, r.applied, r.kept_slots), (5, 4, 1), "Quelle zählt nicht mit, Referenz bleibt gesperrt");
    let skipped = [(Group::Visibility, 1), (Group::RigidBody, 2), (Group::Shape, 3), (Group::Material, 3), (Group::UserAttributes, 1)];
    assert_eq!(r.skipped, skipped);
    assert!(r.to_string().starts_with("4 Objekt(e) übertragen, 1 ohne passenden Typ; übersprungen: Sichtbarkeit und Clipdistanz bei 1, Rigid Body bei 2,"), "{r}");
    let one = nodes[1];
    assert!(!m.own_visibility(one) && !m.own_visibility(nodes[3]));
    assert_eq!(m.attr(one, "clipDistance").as_deref(), Some("150"));
    assert_eq!(m.attr(one, "weatherPreventMask").as_deref(), Some("254"));
    assert_eq!(m.attr(one, "objectMask"), None, "fehlt in der Quelle");
    assert_eq!((m.attr(one, "castsShadows").as_deref(), m.attr(one, "doubleSided")), (Some("true"), None));
    assert_eq!(m.local_transform(one).translation.x, 0.0, "Transformation ist standardmäßig aus");
    assert_eq!(m.attr(nodes[5], "visibility"), None);
    let undone = m.undo_label().map(str::to_string);
    assert_eq!(undone.as_deref(), Some("Attribute übertragen"));
    assert!(m.undo() && !m.can_undo());
    assert_eq!(m.document().write(), before);
}

#[test]
fn materials_keep_the_slot_count_of_the_target() {
    let mut m = open();
    let (src, one, three) = (n(&m, "src"), n(&m, "one"), n(&m, "three"));
    let r = m.transfer_attributes(src, &[one, three], only(Group::Material)).unwrap();
    assert_eq!(m.attr(one, "materialIds").as_deref(), Some("1"));
    assert_eq!(m.attr(three, "materialIds").as_deref(), Some("1,2,3"));
    assert_eq!(r.kept_slots, 1);
    assert!(m.instance_parameters(one).is_empty(), "Parameter eines Slots, den das Ziel nicht hat");
    let params: Vec<_> = m.instance_parameters(three).into_iter().map(|p| (p.material_index, p.name)).collect();
    assert_eq!(params.len(), 2);
    assert!(params.contains(&(1, "uv".into())) && params.contains(&(2, "own".into())), "{params:?}");
    assert_eq!(m.attr(three, "dynamic").as_deref(), Some("true"), "andere Gruppen bleiben");
}

#[test]
fn rigid_body_replaces_the_type_and_can_be_removed() {
    let mut m = open();
    let (src, one, three, child, group) = (n(&m, "src"), n(&m, "one"), n(&m, "three"), n(&m, "child"), n(&m, "group"));
    m.transfer_attributes(src, &[three, group], only(Group::RigidBody)).unwrap();
    assert_eq!((m.rigid_body(three), m.rigid_body(group)), (RigidBody::Static, RigidBody::Static));
    assert_eq!((m.attr(three, "dynamic"), m.attr(three, "compound")), (None, None));
    assert_eq!(m.rigid_body(child), RigidBody::Static, "Verbund wird wie im Attribut-Fenster aufgelöst");
    assert_eq!(m.attr(three, "collisionFilterMask").as_deref(), Some("0xff"));
    assert_eq!(m.attr(three, "density").as_deref(), Some("2"));
    m.transfer_attributes(one, &[three], only(Group::RigidBody)).unwrap();
    assert_eq!((m.rigid_body(three), m.attr(three, "density")), (RigidBody::None, None));
}

#[test]
fn user_attributes_are_merged_and_transform_is_local() {
    let mut m = open();
    let (src, one, group) = (n(&m, "src"), n(&m, "one"), n(&m, "group"));
    m.transfer_attributes(src, &[one, group], only(Group::UserAttributes)).unwrap();
    let attrs = |node| m.user_attributes(node).into_iter().map(|a| (a.name, a.kind, a.value)).collect::<Vec<_>>();
    let score = ("score".to_string(), "integer".to_string(), "5".to_string());
    assert_eq!(attrs(one), [score.clone()]);
    assert_eq!(attrs(group), [("onCreate".into(), "scriptCallback".into(), "X.y".into()), score]);
    m.transfer_attributes(src, &[group], only(Group::Transform)).unwrap();
    assert_eq!(m.local_transform(group), m.local_transform(src));
}

#[test]
fn repeating_adds_no_undo_step_and_bad_nodes_change_nothing() {
    let mut m = open();
    let (src, one) = (n(&m, "src"), n(&m, "one"));
    m.transfer_attributes(src, &[one], Groups::default()).unwrap();
    let r = m.transfer_attributes(src, &[one, one], Groups::default()).unwrap();
    assert_eq!((r.targets, r.applied), (1, 1));
    assert!(m.undo() && !m.can_undo(), "Wiederholung ohne Änderung ist kein eigener Schritt");
    let text = m.document().write();
    let scene = m.scene_element().unwrap();
    assert!(m.transfer_attributes(src, &[one, scene], Groups::default()).is_err());
    assert_eq!(m.document().write(), text);
}
