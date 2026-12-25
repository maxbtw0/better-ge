use std::path::{Path, PathBuf};

use glam::{Mat4, Vec3};
use i3dxml::Document;

use super::lights::*;
use super::*;
use crate::{MapDocument, PathConfig};

const I3D: &str = r#"<i3D name="hall" version="1.6"><Files/><Materials/><Shapes/><Scene>
  <TransformGroup name="hall" translation="100 0 50" rotation="0 90 0" nodeId="1">
    <TransformGroup name="lights" nodeId="2">
      <TransformGroup name="lamps" nodeId="3">
        <TransformGroup name="lightNode01" translation="0 5 0" nodeId="4"/>
        <TransformGroup name="lightNode02" translation="4 5 0" rotation="0 0 30" nodeId="5"/>
        <TransformGroup name="lightNode03" translation="8 5 0" nodeId="6"/>
      </TransformGroup>
    </TransformGroup>
    <TransformGroup name="door" translation="0 1 -3" nodeId="7"/>
  </TransformGroup>
</Scene></i3D>"#;
const XML: &str = r#"<placeable type="simplePlaceable">
    <base><filename>hall.i3d</filename></base>
    <i3dMappings/>
</placeable>
"#;
const LAMP: &str = "lamp.xml";

fn setup(name: &str) -> (MapDocument, PathBuf) {
    let dir = std::env::temp_dir().join(format!("be-lights-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("hall.xml"), XML).unwrap();
    std::fs::write(dir.join(LAMP), r#"<light><filename>lamp.i3d</filename><rootNode node="0"/><defaultLight node="0|0|0"/><rotationNode name="head" node="0|0"/></light>"#).unwrap();
    std::fs::write(
        dir.join("lamp.i3d"),
        r#"<i3D name="lamp" version="1.6"><Scene><TransformGroup name="lamp" nodeId="1"><TransformGroup name="head" translation="0 -1 0" rotation="10 0 0" nodeId="2"><TransformGroup name="glow" translation="0 -0.5 0" nodeId="3"/></TransformGroup></TransformGroup></Scene></i3D>"#,
    )
    .unwrap();
    let mut m = MapDocument::from_document(Document::parse(I3D).unwrap(), Some(dir.join("hall.i3d")), PathConfig::with_game_dir("G:/game"));
    m.open_placeable(&dir.join("hall.xml"), XmlSource::Base).unwrap();
    (m, dir)
}

fn node(m: &MapDocument, name: &str) -> NodeId {
    m.find_by_name(name).unwrap_or_else(|| panic!("{name}"))
}

fn read(m: &MapDocument) -> Lights {
    lights(m.placeable().unwrap().doc())
}

fn lamps(m: &mut MapDocument, names: &[&str], group: usize) -> (usize, usize) {
    let nodes: Vec<NodeId> = names.iter().map(|n| node(m, n)).collect();
    m.edit_placeable("Lampen", |x, map| x.add_lamps(map, &nodes, LAMP, group)).unwrap()
}

fn tags(m: &MapDocument) -> Vec<String> {
    let d = m.placeable().unwrap().doc();
    d.children(d.find(d.root(), "lights").unwrap()).map(|c| d.tag(c).to_string()).collect()
}

#[test]
fn lamps_are_added_once_and_groups_renumbered() {
    let (mut m, _) = setup("lamps");
    m.edit_placeable("g", |x, _| x.add_light_group().and_then(|_| x.add_light_group())).unwrap();
    assert_eq!(lamps(&mut m, &["lightNode01", "lightNode02"], 1), (2, 0));
    assert_eq!(lamps(&mut m, &["lightNode02", "lightNode03"], 2), (1, 1), "vorhandene Lampe wechselt nur die Gruppe");
    let l = read(&m);
    assert_eq!(l.lamps.iter().map(|a| (a.link.as_deref().unwrap(), a.group)).collect::<Vec<_>>(), [("lightNode01", 1), ("lightNode02", 2), ("lightNode03", 2)]);
    assert_eq!(tags(&m), ["sharedLight", "sharedLight", "sharedLight", "group", "group"]);

    let el = l.lamps[1].el;
    m.edit_placeable("Lampe", |x, _| x.set_lamp_color(el, Some(Vec3::X)).and_then(|_| x.set_lamp_rotation(el, "head", Some(Vec3::new(0.0, 0.0, -15.0))))).unwrap();
    let lamp = read(&m).lamps[1].clone();
    assert_eq!((lamp.color, lamp.rotations), (Some(Vec3::X), vec![("head".into(), Vec3::new(0.0, 0.0, -15.0))]));
    m.edit_placeable("Typ", |x, _| x.set_lamp_type(el, "other.xml")).unwrap();
    assert!(read(&m).lamps[1].rotations.is_empty(), "Drehung gehört zum alten Modell");

    m.edit_placeable("weg", |x, _| x.remove_light_group(1)).unwrap();
    let l = read(&m);
    assert_eq!((l.groups.len(), l.lamps.iter().map(|a| a.group).collect::<Vec<_>>()), (1, vec![1, 1]));
    assert!(m.undo());
    assert_eq!(read(&m).groups.len(), 2);
}

#[test]
fn a_group_switches_in_exactly_one_way() {
    let (mut m, _) = setup("switch");
    m.edit_placeable("g", |x, _| x.add_light_group()).unwrap();
    let g = read(&m).groups[0].el;
    assert_eq!(light_problems(&m, m.placeable().unwrap()), ["Gruppe 1 hat keinen Trigger"]);
    let door = node(&m, "door");
    let trigger = m.create_light_trigger(g, door).unwrap();
    assert_eq!((m.name(trigger).as_str(), m.parent(trigger)), ("lightTrigger", m.parent(door)));
    assert!(m.world_matrix(trigger).unwrap().w_axis.distance(m.world_matrix(door).unwrap().w_axis) < 1e-3);
    for (k, v) in [("trigger", "true"), ("static", "true"), ("nonRenderable", "true"), ("collisionFilterGroup", "0x20000000"), ("collisionFilterMask", "0x110000")] {
        assert_eq!(m.attr(trigger, k).as_deref(), Some(v), "{k}");
    }
    m.edit_placeable("s", |x, _| x.set_light_sound(g, Some("lizardFloodLight"))).unwrap();
    let l = read(&m).groups[0].clone();
    assert_eq!((l.switch, l.trigger.as_deref(), l.sound.as_deref()), (Switch::Trigger, Some("lightTrigger"), Some("lizardFloodLight")));
    assert!(light_problems(&m, m.placeable().unwrap()).is_empty());

    m.edit_placeable("t", |x, _| x.set_light_switch(g, Switch::Time)).unwrap();
    let l = read(&m).groups[0].clone();
    assert_eq!((l.switch, l.trigger, l.sound, l.times), (Switch::Time, None, None, [Some("17:30".into()), Some("8:20".into())]));
    m.edit_placeable("n", |x, _| x.set_light_switch(g, Switch::Night)).unwrap();
    let l = read(&m).groups[0].clone();
    assert_eq!((l.switch, l.times), (Switch::Night, [None, None]));
    assert!(valid_time("8:20") && !valid_time("24:00") && !valid_time("8:2") && !valid_time("8.20"));

    m.undo();
    m.undo();
    m.undo();
    assert!(m.undo() && m.find_by_name("lightTrigger").is_none(), "Trigger und XML in einem Schritt");
    assert_eq!(read(&m).groups[0].trigger, None);
}

#[test]
fn real_lights_hang_below_their_lamps_and_are_replaced() {
    let (mut m, dir) = setup("real");
    m.edit_placeable("g", |x, _| x.add_light_group()).unwrap();
    lamps(&mut m, &["lightNode01", "lightNode02"], 1);
    let model = LampModel::load(LAMP, &m.placeable_base(), m.path_config()).unwrap();
    assert_eq!(model.rotations(), [("head".to_string(), Vec3::new(10.0, 0.0, 0.0))]);
    let straight = [("head".to_string(), Vec3::ZERO)];
    assert!(model.pose(&straight).light.w_axis.truncate().distance(Vec3::new(0.0, -1.5, 0.0)) < 1e-5);
    let pose = |_: &Lamp| model.pose(&straight).light;

    let before = m.document().write();
    let r = m.generate_real_lights(1, &RealLightSettings::default(), pose).unwrap();
    assert_eq!((r.lamps, r.replaced, r.foreign), (2, 0, 0));
    let high = node(&m, "realLightsHigh");
    assert_eq!(m.name(m.parent(m.parent(high).unwrap()).unwrap()), "lights");
    let spot = node(&m, "realLightsHigh01");
    let world = m.world_matrix(spot).unwrap();
    let source = m.world_matrix(node(&m, "lightNode01")).unwrap() * Mat4::from_translation(Vec3::new(0.0, -1.5, 0.0));
    assert!((source.w_axis - world.w_axis).truncate().distance(Vec3::Y * 0.1) < 1e-3, "10 cm unter der Lichtquelle");
    assert!((-world.z_axis.truncate()).distance(Vec3::NEG_Y) < 1e-3, "leuchtet nach unten");
    let get = |n, k| m.attr(n, k).unwrap_or_default();
    assert_eq!([get(spot, "type"), get(spot, "coneAngle"), get(spot, "range"), get(spot, "rotation")], ["spot", "130", "10", "-90 0 0"]);
    let point = node(&m, "realLightsLow02");
    assert_eq!([get(point, "type"), get(point, "range"), get(point, "clipDistance")], ["point", "18", "75"]);
    let l = read(&m);
    assert_eq!(l.real.iter().map(|r| (r.node.as_str(), r.high, r.group)).collect::<Vec<_>>(), [("realLightsLow", false, 1), ("realLightsHigh", true, 1)]);
    assert_eq!(tags(&m), ["sharedLight", "sharedLight", "realLights", "group"]);

    // Eigenes Licht bleibt, die erzeugten werden ersetzt; die Lampe hängt schräg
    m.execute(crate::Command::CreateNode { parent: Some(high), index: None, tag: "Light".into(), attrs: vec![("name".into(), "mine".into()), ("type".into(), "point".into())] }).unwrap();
    let settings = RealLightSettings { direction: SpotDirection::Lamp, fill: None, ..Default::default() };
    let r = m.generate_real_lights(1, &settings, pose).unwrap();
    assert_eq!((r.replaced, r.foreign), (6, 1));
    assert_eq!(m.children(high).len(), 3);
    let tilted = -m.world_matrix(node(&m, "realLightsHigh02")).unwrap().z_axis.truncate();
    assert!((tilted.y + 30f32.to_radians().cos()).abs() < 1e-3, "{tilted}");
    assert_eq!(read(&m).real.len(), 2);

    // Nach einem Undo gelten wieder die Werte der Lichter
    let wide = RealLightSettings { high_range: 14.0, cone: 90.0, low_below: 1.25, low_color: [0.1, 0.2, 0.3], ..settings };
    m.generate_real_lights(1, &wide, pose).unwrap();
    let mut shown = RealLightSettings { direction: SpotDirection::Lamp, ..Default::default() };
    m.read_real_lights(1, &mut shown);
    assert_eq!(shown, wide);
    m.undo();
    m.read_real_lights(1, &mut shown);
    assert_eq!(shown, settings);
    m.read_real_lights(2, &mut shown);
    assert_eq!(shown, settings);

    for _ in 0..3 {
        assert!(m.undo());
    }
    assert_eq!(m.document().write(), before);
    assert!(m.generate_real_lights(2, &settings, pose).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

/// Jede Lampe des Basegames lässt sich laden und hat ein Modell.
#[test]
#[ignore]
fn basegame_lamps_load() {
    let paths = PathConfig::default();
    let types = lamp_types(&paths);
    let building: Vec<_> = types.iter().filter(|t| t.building).collect();
    assert!(building.len() >= 12, "{}", building.len());
    for t in building {
        let model = LampModel::load(&t.filename, Path::new(""), &paths).unwrap();
        assert!(!model.pose(&[]).triangles.is_empty(), "{}", t.label);
        println!("{} {} {:?}", t.label, model.pose(&[]).triangles.len(), model.rotations());
    }
}
