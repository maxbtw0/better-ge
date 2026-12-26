//! Attribute panel model: field mapping, default removal, combined values, index path, rigid body,
//! visibility condition, user attributes – all with undo.

mod common;

use scene::attributes::{self, fields_for, parse_hex, FieldValue, Tab};
use scene::{Command, MapDocument, NodeKind, PathConfig, RigidBody};

const SRC: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Scene>
    <Light name="sun" nodeId="1"/>
    <Camera name="persp" nodeId="2"/>
    <TransformGroup name="map" clipDistance="110" objectMask="0xff00ff" nodeId="3">
      <TransformGroup name="a" nodeId="4">
        <Shape name="s0" shapeId="1" castsShadows="true" receiveShadows="true" nodeId="5"/>
        <Shape name="s1" shapeId="1" castsShadows="true" receiveShadows="true" clipDistance="1000000" objectMask="0xff" minClipDistance="5" static="true" weatherPreventMask="254" nodeId="6"/>
      </TransformGroup>
      <TransformGroup name="b" minClipDistance="2" nodeId="7"/>
    </TransformGroup>
  </Scene>
  <UserAttributes>
    <UserAttribute nodeId="7">
      <Attribute name="onCreate" type="scriptCallback" value="X.onCreate"/>
    </UserAttribute>
  </UserAttributes>
</i3D>
"#;

fn open(src: &str) -> MapDocument {
    MapDocument::from_document(i3dxml::Document::parse(src).unwrap(), None, PathConfig::default())
}

fn text(m: &MapDocument) -> String {
    m.document().write()
}

fn node(m: &MapDocument, n: &str) -> scene::NodeId {
    m.find_by_name(n).unwrap()
}

#[test]
fn field_mapping_and_tabs() {
    let m = open(SRC);
    let s1 = node(&m, "s1");
    let f = |n| attributes::field(n).unwrap();
    assert_eq!(m.field_value(s1, f("castsShadows")), FieldValue::Bool(true));
    assert_eq!(m.field_value(s1, f("doubleSided")), FieldValue::Bool(false), "fehlt = Standard");
    assert_eq!(m.field_value(s1, f("distanceBlending")), FieldValue::Bool(true), "Standard an, nur false wird geschrieben");
    assert_eq!(m.field_value(s1, f("clipDistance")), FieldValue::Num(1_000_000.0));
    assert_eq!(m.field_value(node(&m, "s0"), f("clipDistance")), FieldValue::Num(1_000_000.0), "GE zeigt ohne Attribut 1000000");
    assert_eq!(m.field_value(s1, f("objectMask")), FieldValue::Hex(0xff));
    assert_eq!(m.field_value(s1, f("weatherPreventMask")), FieldValue::Hex(254), "dezimal gelesen");
    assert_eq!(m.field_value(s1, f("minuteOfDayStart")), FieldValue::Unset);
    // Form-Tab nur für Shapes
    assert!(fields_for(Tab::Shape, NodeKind::Shape).any(|f| f.name == "doubleSided"));
    assert_eq!(fields_for(Tab::Shape, NodeKind::TransformGroup).count(), 0);
    assert!(fields_for(Tab::Transform, NodeKind::Light).all(|f| f.name != "lodDistance" && f.name != "joint"));
    // Felder sind eindeutig
    let mut names: Vec<_> = attributes::FIELDS.iter().map(|f| f.name).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), attributes::FIELDS.len());
}

#[test]
fn hex_parse_and_format() {
    assert_eq!(parse_hex("0x3e"), Some(0x3e));
    assert_eq!(parse_hex("0XFFFFFBFF"), Some(0xfffffbff));
    assert_eq!(parse_hex("254"), Some(254));
    assert_eq!(parse_hex("zz"), None);
    let f = attributes::field("weatherPreventMask").unwrap();
    assert_eq!(f.format(&FieldValue::Hex(0x608)).as_deref(), Some("0x608"), "GE schreibt 0x%x");
    assert_eq!(f.format(&FieldValue::Unset), None);
}

#[test]
fn default_values_remove_the_attribute() {
    let mut m = open(SRC);
    let s1 = node(&m, "s1");
    let set = |m: &mut MapDocument, name: &str, v: FieldValue| {
        let c = m.field_command(s1, attributes::field(name).unwrap(), &v);
        m.execute(c).unwrap();
    };
    set(&mut m, "doubleSided", FieldValue::Bool(true));
    assert_eq!(m.attr(s1, "doubleSided").as_deref(), Some("true"));
    set(&mut m, "doubleSided", FieldValue::Bool(false));
    assert_eq!(m.attr(s1, "doubleSided"), None, "Standard false → entfernt");
    set(&mut m, "distanceBlending", FieldValue::Bool(false));
    assert_eq!(m.attr(s1, "distanceBlending").as_deref(), Some("false"));
    set(&mut m, "distanceBlending", FieldValue::Bool(true));
    assert_eq!(m.attr(s1, "distanceBlending"), None);
    // castsShadows schreibt GE immer
    set(&mut m, "castsShadows", FieldValue::Bool(false));
    assert_eq!(m.attr(s1, "castsShadows").as_deref(), Some("false"));
    // clipDistance 1000000 = Standard → entfernt
    set(&mut m, "clipDistance", FieldValue::Num(250.0));
    assert_eq!(m.attr(s1, "clipDistance").as_deref(), Some("250"));
    set(&mut m, "clipDistance", FieldValue::Num(1_000_000.0));
    assert_eq!(m.attr(s1, "clipDistance"), None);
    set(&mut m, "decalLayer", FieldValue::Num(2.0));
    assert_eq!(m.attr(s1, "decalLayer").as_deref(), Some("2"));
    set(&mut m, "weatherPreventMask", FieldValue::Hex(0x400));
    assert_eq!(m.attr(s1, "weatherPreventMask").as_deref(), Some("0x400"));
    set(&mut m, "weatherPreventMask", FieldValue::Unset);
    assert_eq!(m.attr(s1, "weatherPreventMask"), None);
    // alles rückgängig → byte-identisch
    while m.undo() {}
    assert_eq!(text(&m), SRC);
}

#[test]
fn trimmed_history_preserves_modified_state_and_caps_steps_at_256() {
    let mut m = open(SRC);
    m.set_undo_steps(500);
    let s0 = node(&m, "s0");
    let f = attributes::field("clipDistance").unwrap();
    for i in 1..=257 {
        m.execute(m.field_command(s0, f, &FieldValue::Num((1000 + i) as _))).unwrap();
    }
    for _ in 0..256 { assert!(m.undo()); }
    assert!(!m.undo());
    assert_eq!(m.attr(s0, "clipDistance").as_deref(), Some("1001"));
    assert!(m.is_modified());
}

#[test]
fn drag_is_one_undo_step() {
    let mut m = open(SRC);
    let s0 = node(&m, "s0");
    let f = attributes::field("clipDistance").unwrap();
    m.begin_transaction("Clip distance");
    for v in [100.0, 150.0, 200.0, 300.0] {
        let c = m.field_command(s0, f, &FieldValue::Num(v));
        m.execute(c).unwrap();
    }
    m.commit_transaction();
    assert_eq!(m.attr(s0, "clipDistance").as_deref(), Some("300"));
    assert!(m.undo());
    assert!(!m.can_undo(), "ganzer Drag ein Schritt");
    assert_eq!(text(&m), SRC);
}

#[test]
fn combined_values_take_min_clip_and_and_masks() {
    let m = open(SRC);
    // eigene 1000000, Parent-Kette 110 → 110 (GE-Beispiel)
    let c = m.combined_values(node(&m, "s1"));
    assert_eq!(c.clip_distance, 110.0);
    assert_eq!(c.min_clip_distance, 5.0);
    assert_eq!(c.object_mask, Some(0xff00ff & 0xff));
    let c = m.combined_values(node(&m, "s0"));
    assert_eq!((c.clip_distance, c.min_clip_distance, c.object_mask), (110.0, 0.0, Some(0xff00ff)));
    let c = m.combined_values(node(&m, "sun"));
    assert_eq!((c.clip_distance, c.min_clip_distance, c.object_mask), (1_000_000.0, 0.0, None));
}

#[test]
fn index_path_format() {
    let m = open(SRC);
    assert_eq!(m.index_path(node(&m, "sun")).as_deref(), Some("0>"));
    assert_eq!(m.index_path(node(&m, "map")).as_deref(), Some("2>"));
    assert_eq!(m.index_path(node(&m, "a")).as_deref(), Some("2>0"));
    assert_eq!(m.index_path(node(&m, "s1")).as_deref(), Some("2>0|1"));
    assert_eq!(m.index_path(node(&m, "b")).as_deref(), Some("2>1"));
    for n in m.nodes() {
        assert_eq!(m.node_by_index_path(&m.index_path(*n).unwrap()), Some(*n));
    }
    assert_eq!(m.node_by_index_path("9>"), None);
}

#[test]
fn rigid_body_one_step() {
    let mut m = open(SRC);
    let s1 = node(&m, "s1");
    assert_eq!(m.rigid_body(s1), RigidBody::Static);
    m.set_rigid_body(s1, RigidBody::Dynamic).unwrap();
    assert_eq!(m.rigid_body(s1), RigidBody::Dynamic);
    assert_eq!(m.attr(s1, "static"), None);
    assert_eq!(m.attr(s1, "dynamic").as_deref(), Some("true"));
    m.set_rigid_body(s1, RigidBody::None).unwrap();
    assert_eq!(m.rigid_body(s1), RigidBody::None);
    assert!(m.undo() && m.undo());
    assert!(!m.can_undo());
    assert_eq!(text(&m), SRC);
}

#[test]
fn visibility_condition_parent() {
    let mut m = open(SRC);
    let s1 = node(&m, "s1");
    assert!(!m.uses_parent_visibility_condition(s1));
    assert!(m.uses_parent_visibility_condition(node(&m, "s0")));
    m.clear_visibility_condition(s1).unwrap();
    assert!(m.uses_parent_visibility_condition(s1));
    assert!(m.undo());
    assert_eq!(text(&m), SRC);
}

#[test]
fn user_attributes_add_change_remove() {
    let mut m = open(SRC);
    let b = node(&m, "b");
    let s0 = node(&m, "s0");
    let ua = m.user_attributes(b);
    assert_eq!(ua.len(), 1);
    assert_eq!((ua[0].name.as_str(), ua[0].kind.as_str(), ua[0].value.as_str()), ("onCreate", "scriptCallback", "X.onCreate"));
    assert!(m.user_attributes(s0).is_empty());
    // neu für s0 (nodeId 5 < 7 → vor dem Eintrag von b), alphabetisch einsortiert
    m.set_user_attribute(s0, "zeta", "integer", "3").unwrap();
    m.set_user_attribute(s0, "alpha", "boolean", "true").unwrap();
    let names: Vec<String> = m.user_attributes(s0).into_iter().map(|a| a.name).collect();
    assert_eq!(names, ["alpha", "zeta"]);
    let t = text(&m);
    assert!(t.find(r#"<UserAttribute nodeId="5">"#).unwrap() < t.find(r#"<UserAttribute nodeId="7">"#).unwrap());
    assert!(t.contains(r#"<Attribute name="alpha" type="boolean" value="true"/>"#), "{t}");
    // ändern
    m.set_user_attribute(s0, "zeta", "float", "1.5").unwrap();
    assert_eq!(m.user_attributes(s0)[1].value, "1.5");
    // entfernen (letztes Attribut entfernt auch <UserAttribute>)
    m.remove_user_attribute(s0, "alpha").unwrap();
    m.remove_user_attribute(s0, "zeta").unwrap();
    assert!(m.user_attribute_element(s0).is_none());
    // jeder Schritt ein Undo
    for _ in 0..5 {
        assert!(m.undo());
    }
    assert!(!m.can_undo());
    assert_eq!(text(&m), SRC);
}

#[test]
fn user_attributes_container_is_created() {
    let src = SRC.replace(
        "  <UserAttributes>\n    <UserAttribute nodeId=\"7\">\n      <Attribute name=\"onCreate\" type=\"scriptCallback\" value=\"X.onCreate\"/>\n    </UserAttribute>\n  </UserAttributes>\n",
        "",
    );
    let mut m = open(&src);
    let a = node(&m, "a");
    m.set_user_attribute(a, "x", "string", "y").unwrap();
    assert_eq!(m.user_attributes(a).len(), 1);
    assert!(text(&m).contains("<UserAttributes>"));
    assert!(m.undo());
    assert!(!m.can_undo());
    assert_eq!(text(&m), src);
}

#[test]
fn command_label_for_attribute() {
    let m = open(SRC);
    let c = m.field_command(node(&m, "s0"), attributes::field("doubleSided").unwrap(), &FieldValue::Bool(true));
    assert_eq!(c, Command::SetAttribute { node: node(&m, "s0"), name: "doubleSided".into(), value: Some("true".into()) });
}

/// Alle Felder gegen mapUS: bekannte Attribute parsen ohne Verlust (Formatieren des gelesenen Werts ergibt
/// wieder den Text der Datei, außer Standardwerten).
#[test]
fn map_us_fields_roundtrip() {
    let Some(p) = common::repo_file("mapUS.i3d") else { return };
    let m = scene::MapDocument::open_with(p, scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
    let mut checked = 0;
    for &n in m.nodes() {
        for f in attributes::FIELDS {
            if !f.applies.matches(m.kind(n)) {
                continue;
            }
            let Some(raw) = m.document().get_raw(n, f.name) else { continue };
            let v = m.field_value(n, f);
            let back = f.format(&v);
            // dezimal gespeicherte Masken werden hex; 0x0 bleibt 0x0
            if back.as_deref() != Some(raw) {
                assert!(f.format(&f.parse(back.as_deref())) == back, "{} {raw:?} → {back:?}", f.name);
                assert!(back.is_none() || matches!(f.kind, scene::FieldKind::Hex), "{} {raw:?} → {back:?}", f.name);
            }
            checked += 1;
        }
    }
    assert!(checked > 100_000, "{checked}");
}

#[test]
fn light_tab_fields_parse_format_and_type_switch() {
    let src = SRC.replace(r#"<Light name="sun" nodeId="1"/>"#, r#"<Light name="sun" nodeId="1" type="point" color="0.25 0.177083 0.03125" range="6"/>"#);
    let mut m = open(&src);
    let sun = node(&m, "sun");
    let f = |n| attributes::field(n).unwrap();
    // Lichter: Tab „Licht“, kein „Form“; andere Knoten haben keinen Licht-Tab
    assert!(fields_for(Tab::Light, NodeKind::Light).count() > 20);
    assert_eq!(fields_for(Tab::Shape, NodeKind::Light).count(), 0);
    assert_eq!(fields_for(Tab::Light, NodeKind::Shape).count(), 0);
    assert_eq!(m.field_value(sun, f("type")), FieldValue::Text("point".into()));
    assert_eq!(m.field_value(sun, f("color")), FieldValue::Color([0.25, 0.177083, 0.03125]));
    assert_eq!(m.field_value(sun, f("range")), FieldValue::Num(6.0));
    assert_eq!(m.field_value(sun, f("coneAngle")), FieldValue::Num(60.0), "fehlt = GE-Standard");
    assert_eq!(m.field_value(sun, f("emitDiffuse")), FieldValue::Bool(true));
    // Lichtwerte werden auch als Standardwert geschrieben (GE schreibt sie immer)
    let c = m.field_command(sun, f("range"), &FieldValue::Num(500.0));
    m.execute(c).unwrap();
    assert_eq!(m.attr(sun, "range").as_deref(), Some("500"));
    let c = m.field_command(sun, f("color"), &FieldValue::Color([1.0, 0.5, 0.0]));
    m.execute(c).unwrap();
    assert_eq!(m.attr(sun, "color").as_deref(), Some("1 0.5 0"));
    // Typwechsel ergänzt spot-Attribute, ein Undo-Schritt
    m.set_light_type(sun, "spot").unwrap();
    assert_eq!((m.attr(sun, "coneAngle").as_deref(), m.attr(sun, "dropOff").as_deref()), (Some("60"), Some("5")));
    assert!(m.undo());
    assert_eq!(m.attr(sun, "coneAngle"), None);
    assert_eq!(m.attr(sun, "type").as_deref(), Some("point"));
    while m.undo() {}
    assert_eq!(text(&m), src);
}


const RB: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Scene>
    <Shape name="st" shapeId="1" static="true" collisionFilterGroup="0x3e" collisionFilterMask="0xfffffbff" nodeId="1"/>
    <Shape name="plain" shapeId="1" nodeId="2"/>
    <Shape name="child" shapeId="1" compoundChild="true" collisionFilterMask="0xff" nodeId="3"/>
  </Scene>
</i3D>
"#;

#[test]
fn rigid_body_fields_and_defaults() {
    let mut m = open(RB);
    let st = node(&m, "st");
    let f = |n| attributes::field(n).unwrap();
    assert!(fields_for(Tab::RigidBody, NodeKind::Shape).count() >= 13);
    assert_eq!(m.field_value(st, f("collisionFilterGroup")), FieldValue::Hex(0x3e));
    assert_eq!(m.field_value(node(&m, "plain"), f("collisionFilterGroup")), FieldValue::Hex(0xff), "fehlt = ff wie im GE-Panel");
    assert_eq!(m.field_value(st, f("collision")), FieldValue::Bool(true));
    assert_eq!(m.field_value(st, f("staticFriction")), FieldValue::Num(0.5));
    assert_eq!(m.field_value(st, f("angularDamping")), FieldValue::Num(0.01));
    assert_eq!(m.field_value(st, f("solverIterationCount")), FieldValue::Num(4.0));
    // Standardwert entfernt, anderer Wert wird 0x%x
    let c = m.field_command(st, f("collisionFilterGroup"), &FieldValue::Hex(0xff));
    m.execute(c).unwrap();
    assert_eq!(m.attr(st, "collisionFilterGroup"), None);
    m.set_collision_filter(st, 0x2000_0000, 0x10_0000).unwrap();
    assert_eq!(m.attr(st, "collisionFilterGroup").as_deref(), Some("0x20000000"));
    assert_eq!(m.attr(st, "collisionFilterMask").as_deref(), Some("0x100000"));
    assert_eq!(m.undo_label(), Some("Collision filter"));
    assert!(m.undo() && m.undo());
    assert_eq!(text(&m), RB);
}

#[test]
fn compound_child_counts_as_rigid_body() {
    let mut m = open(RB);
    let (st, plain, child) = (node(&m, "st"), node(&m, "plain"), node(&m, "child"));
    assert!(m.is_rigid_body(st) && m.is_rigid_body(child) && !m.is_rigid_body(plain));
    m.set_compound_child(st, true).unwrap();
    assert_eq!(m.attr(st, "static"), None, "Kind hat keinen eigenen Typ");
    assert!(m.is_rigid_body(st));
    m.set_compound_child(st, false).unwrap();
    assert_eq!(m.rigid_body(st), RigidBody::Static);
    m.set_rigid_body(child, RigidBody::None).unwrap();
    assert!(!m.is_rigid_body(child), "Rigid Body aus entfernt auch compoundChild");
    assert_eq!(m.attr(child, "collisionFilterMask").as_deref(), Some("0xff"), "übrige Attribute bleiben (wie GE)");
    assert!(m.undo() && m.undo() && m.undo());
    assert_eq!(text(&m), RB);
}

#[test]
fn mass_from_mesh_volume() {
    let mut m = open(&RB.replace("  <Scene>", "  <Files/>\n  <Materials/>\n  <Shapes externalShapesFile=\"t.i3d.shapes\"/>\n  <Scene>"));
    let cube = m.insert_object(scene::InsertKind::Primitive(scene::Primitive::Cube)).unwrap();
    let (v, c) = m.mesh_volume(cube).unwrap();
    assert!((v - 1.0).abs() < 1e-5, "GE-Würfel: Dichte 1 → Masse 1 (GE-Panel) – {v}");
    assert!(c.iter().all(|x| x.abs() < 1e-5));
    let mut t = m.local_transform(cube);
    t.scale = scene::glam::Vec3::new(2.0, 3.0, 1.0);
    m.execute(Command::SetTransform { node: cube, transform: t }).unwrap();
    assert!((m.mesh_volume(cube).unwrap().0 - 6.0).abs() < 1e-4);
    assert_eq!(m.mesh_volume(node(&m, "plain")), None, "Shape ohne geladene Geometrie");
}

/// GE-Test T12: Static und Verbindung schließen sich aus; GE entfernt `compound` und macht aus den
/// Verbindungskindern eigene statische Körper.
#[test]
fn static_type_dissolves_compound() {
    let src = r#"<i3D name="t" version="1.6"><Scene>
<Shape name="p" shapeId="1" dynamic="true" compound="true" nodeId="1"><Shape name="k" shapeId="1" compoundChild="true" nodeId="2"/><TransformGroup name="g" nodeId="3"><Shape name="k2" shapeId="1" compoundChild="true" nodeId="4"/></TransformGroup><Shape name="own" shapeId="1" kinematic="true" compound="true" nodeId="5"><Shape name="k3" shapeId="1" compoundChild="true" nodeId="6"/></Shape></Shape>
</Scene></i3D>"#;
    let mut m = open(src);
    let p = node(&m, "p");
    m.set_rigid_body(p, RigidBody::Kinematic).unwrap();
    assert_eq!(m.attr(p, "compound").as_deref(), Some("true"), "Kinematic darf Verbindung sein");
    m.set_rigid_body(p, RigidBody::Static).unwrap();
    assert_eq!((m.attr(p, "static").as_deref(), m.attr(p, "compound")), (Some("true"), None));
    for k in ["k", "k2"] {
        let k = node(&m, k);
        assert_eq!((m.attr(k, "static").as_deref(), m.attr(k, "compoundChild")), (Some("true"), None));
    }
    assert_eq!(m.attr(node(&m, "k3"), "compoundChild").as_deref(), Some("true"), "gehört zu einer anderen Verbindung");
    assert!(m.undo() && m.undo());
    assert_eq!(text(&m), src);
}

/// GE-Test T12: Die Masse einer Verbindung enthält die Verbindungskinder.
#[test]
fn compound_mass_includes_children() {
    let mut m = open(&RB.replace("  <Scene>", "  <Files/>\n  <Materials/>\n  <Shapes externalShapesFile=\"t.i3d.shapes\"/>\n  <Scene>"));
    let cube = |m: &mut MapDocument| m.insert_object(scene::InsertKind::Primitive(scene::Primitive::Cube)).unwrap();
    let (parent, child) = (cube(&mut m), cube(&mut m));
    m.execute(Command::MoveNode { node: child, new_parent: Some(parent), index: None, keep_world: false }).unwrap();
    let mut t = m.local_transform(child);
    t.translation = scene::glam::Vec3::new(4.0, 0.0, 0.0);
    m.execute(Command::SetTransform { node: child, transform: t }).unwrap();
    m.set_rigid_body(parent, RigidBody::Dynamic).unwrap();
    m.execute(Command::SetAttribute { node: parent, name: "compound".into(), value: Some("true".into()) }).unwrap();
    assert!((m.rigid_body_mass(parent).unwrap().0 - 1.0).abs() < 1e-5, "Kind ohne compoundChild zählt nicht");
    m.set_compound_child(child, true).unwrap();
    let (mass, c) = m.rigid_body_mass(parent).unwrap();
    assert!((mass - 2.0).abs() < 1e-5, "{mass}");
    assert!((c[0] - 2.0).abs() < 1e-5 && c[1].abs() < 1e-5, "{c:?}");
    m.execute(Command::SetAttribute { node: child, name: "density".into(), value: Some("3".into()) }).unwrap();
    assert!((m.rigid_body_mass(parent).unwrap().0 - 4.0).abs() < 1e-5);
}

/// Kopierte Skins zeigen auf die mitkopierten Bones, auch bei Listen mit Kommas (wie im Basegame).
#[test]
fn copied_skins_follow_their_bones_in_both_list_styles() {
    for (list, sep) in [("2,3", ","), ("2 3", " ")] {
        let mut map = open(&format!(
            r#"<i3D name="t" version="1.6"><Scene><TransformGroup name="g" nodeId="1"><TransformGroup name="a" nodeId="2"/><TransformGroup name="b" nodeId="3"/><Shape name="s" nodeId="4" shapeId="1" skinBindNodeIds="{list}"/></TransformGroup></Scene></i3D>"#
        ));
        let g = node(&map, "g");
        let clip = map.copy_subtrees(&[g]).unwrap();
        let copy = map.insert_copies("copy", &clip, &[(None, Some(g))]).unwrap()[0];
        let ids: Vec<_> = map.children(copy).iter().map(|&n| map.attr(n, "nodeId").unwrap()).collect();
        assert_eq!(map.attr(map.children(copy)[2], "skinBindNodeIds"), Some(ids[..2].join(sep)));
    }
}
