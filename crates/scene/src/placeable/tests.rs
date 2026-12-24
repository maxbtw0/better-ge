use std::path::{Path, PathBuf};

use glam::Vec3;
use i3dxml::Document;

use super::animated::{self, Capture};
use super::areas::{self, AreaKind};
use super::fill;
use super::*;
use crate::{Command, MapDocument, PathConfig, Transform};

const I3D: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="shed" version="1.6">
  <Files>
  </Files>
  <Materials>
  </Materials>
  <Shapes>
  </Shapes>
  <Scene>
    <TransformGroup name="shed" nodeId="1">
      <TransformGroup name="clearAreas" nodeId="2">
        <TransformGroup name="clearAreaStart01" translation="-5 0 -5" nodeId="3">
          <TransformGroup name="clearAreaWidth01" translation="10 0 0" nodeId="4"/>
          <TransformGroup name="clearAreaHeight01" translation="0 0 10" nodeId="5"/>
        </TransformGroup>
      </TransformGroup>
      <TransformGroup name="doors" nodeId="6">
        <TransformGroup name="door01" translation="1 0 0" nodeId="7"/>
        <TransformGroup name="doorTrigger01" nodeId="8"/>
        <TransformGroup name="occluder" nodeId="9"/>
      </TransformGroup>
      <TransformGroup name="silo" nodeId="10">
        <TransformGroup name="fillPlane" translation="2 0 3" nodeId="11"/>
      </TransformGroup>
    </TransformGroup>
  </Scene>
</i3D>
"#;

const XML: &str = r#"<?xml version="1.0" encoding="utf-8" standalone="no" ?>
<placeable type="silo">
    <base>
        <filename>shed.i3d</filename>
    </base>

    <clearAreas>
        <clearArea startNode="clearAreaStart01" widthNode="clearAreaWidth01" heightNode="clearAreaHeight01"/>
    </clearAreas>

    <silo>
        <storages>
            <storage node="silo">
                <fillPlane fillType="WHEAT" node="fillPlane" minY="-1" maxY="4" changeVisibility="true"/>
            </storage>
        </storages>
    </silo>

    <i3dMappings>
        <i3dMapping id="clearAreaStart01" node="0>0|0" />
        <i3dMapping id="clearAreaWidth01" node="0>0|0|0" />
        <i3dMapping id="clearAreaHeight01" node="0>0|0|1" />
        <i3dMapping id="silo" node="0>2" />
        <i3dMapping id="fillPlane" node="0>2|0" />
    </i3dMappings>
</placeable>
"#;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("be-placeable-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn map_at(i3d: &Path) -> MapDocument {
    let doc = Document::parse(I3D).unwrap();
    MapDocument::from_document(doc, Some(i3d.to_path_buf()), PathConfig::with_game_dir("G:/game"))
}

fn with_xml(dir: &Path) -> MapDocument {
    let i3d = dir.join("shed.i3d");
    std::fs::write(&i3d, I3D).unwrap();
    std::fs::write(dir.join("shed.xml"), XML).unwrap();
    let mut m = map_at(&i3d);
    m.open_placeable(&dir.join("shed.xml"), XmlSource::Base).unwrap();
    m
}

fn node(m: &MapDocument, name: &str) -> NodeId {
    m.find_by_name(name).unwrap()
}

#[test]
fn index_paths_roundtrip() {
    let m = map_at(Path::new("D:/x/shed.i3d"));
    assert_eq!(m.index_path(node(&m, "shed")).as_deref(), Some("0>"));
    assert_eq!(m.index_path(node(&m, "clearAreaHeight01")).as_deref(), Some("0>0|0|1"));
    assert_eq!(m.index_path(node(&m, "fillPlane")).as_deref(), Some("0>2|0"));
    for &n in m.nodes() {
        assert_eq!(m.node_by_index_path(&m.index_path(n).unwrap()), Some(n));
    }
    assert_eq!(m.node_by_index_path("0>9"), None);
    assert_eq!(m.node_by_index_path("1>"), None);
    assert_eq!(m.node_by_index_path("door01"), None);
}

#[test]
fn finds_xml_by_base_name_and_moddesc() {
    let dir = scratch("find");
    let i3d = dir.join("placeables/shed/shed.i3d");
    std::fs::create_dir_all(i3d.parent().unwrap()).unwrap();
    std::fs::write(&i3d, I3D).unwrap();
    assert_eq!(find_placeable_xml(&i3d), None);

    // modDesc → storeItem, base relativ zum Mod-Ordner
    std::fs::create_dir_all(dir.join("xml")).unwrap();
    let store = XML.replace("<filename>shed.i3d</filename>", "<filename>placeables/shed/shed.i3d</filename>");
    std::fs::write(dir.join("xml/store.xml"), &store).unwrap();
    std::fs::write(dir.join("modDesc.xml"), "<modDesc descVersion=\"92\"><storeItems><storeItem xmlFilename=\"xml/store.xml\"/></storeItems></modDesc>").unwrap();
    assert_eq!(find_placeable_xml(&i3d), Some((dir.join("xml/store.xml"), XmlSource::ModDesc)));

    // ähnlicher Name im Ordner der i3d (ohne gültigen Verweis) gewinnt vor der modDesc
    let nobase = XML.replace("<filename>shed.i3d</filename>", "<filename>$data/x.i3d</filename>");
    std::fs::write(i3d.with_file_name("shed01.xml"), &nobase).unwrap();
    std::fs::write(i3d.with_file_name("other.xml"), &nobase).unwrap();
    std::fs::write(i3d.with_file_name("shed_store.xml"), "<storeData/>").unwrap();
    assert_eq!(find_placeable_xml(&i3d), Some((i3d.with_file_name("shed01.xml"), XmlSource::SimilarName)));

    // Verweis auf die i3d (relativ zum Mod-Ordner) gewinnt vor dem Namen
    std::fs::write(i3d.with_file_name("building.xml"), &store).unwrap();
    assert_eq!(find_placeable_xml(&i3d), Some((i3d.with_file_name("building.xml"), XmlSource::Base)));
    assert_eq!(find::i3d_reference(&i3d), "placeables/shed/shed.i3d");
}

#[test]
fn similarity_of_names() {
    assert!(find::similarity("sentinelGarage", "sentinelGarage") > 0.99);
    assert!(find::similarity("shed", "shed01") >= 0.75);
    assert!(find::similarity("sentinelGarage", "sentinelGarageShop") >= 0.75);
    assert!(find::similarity("barn", "barnLarge02") >= 0.75);
    assert!(find::similarity("pig", "pigBarn") < 0.75, "zu kurz für die Teilwort-Regel");
    assert!(find::similarity("dutchShed", "dutch_shed") > 0.99);
    assert!(find::similarity("shed", "cowBarn") < 0.5);
}

#[test]
fn rejects_non_placeable_xml() {
    let dir = scratch("reject");
    std::fs::write(dir.join("a.xml"), "<vehicle/>").unwrap();
    let mut m = map_at(&dir.join("shed.i3d"));
    let e = m.open_placeable(&dir.join("a.xml"), XmlSource::User).unwrap_err();
    assert!(e.to_string().contains("keine Placeable-XML"), "{e}");
    assert!(m.placeable().is_none());
}

#[test]
fn edits_share_undo_history_and_save() {
    let dir = scratch("undo");
    let mut m = with_xml(&dir);
    assert!(!m.is_modified());
    let door = node(&m, "door01");
    m.edit_placeable("Neues Animated Object", |x, _| x.add_animated_object("door01", 1.5).map(|_| ())).unwrap();
    assert!(m.is_modified());
    assert_eq!(animated::animated_objects(m.placeable().unwrap().doc()).len(), 1);
    assert!(m.undo());
    assert!(animated::animated_objects(m.placeable().unwrap().doc()).is_empty());
    assert_eq!(m.placeable().unwrap().doc().write(), XML);
    assert!(m.redo());
    assert_eq!(animated::animated_objects(m.placeable().unwrap().doc()).len(), 1);

    // Szene + XML in einer Transaktion = ein Schritt
    m.begin_transaction("Tür");
    m.execute(Command::Rename { node: door, name: "door02".into() }).unwrap();
    m.edit_placeable("x", |x, map| x.ensure_mapping(map, door)).unwrap();
    m.edit_placeable("x", |x, map| x.ensure_mapping(map, node(map, "doorTrigger01"))).unwrap();
    m.commit_transaction();
    let ids: Vec<String> = m.placeable().unwrap().mappings().into_iter().map(|(_, id, _)| id).collect();
    assert!(ids.contains(&"door02".to_string()) && ids.contains(&"doorTrigger01".to_string()), "{ids:?}");
    m.undo();
    assert!(m.find_by_name("door01").is_some());
    assert!(!m.placeable().unwrap().doc().write().contains("door02"));
    m.redo();

    // fehlschlagende Bearbeitung ändert nichts
    let before = m.placeable().unwrap().doc().write();
    let r = m.edit_placeable("kaputt", |x, _| {
        x.add_animated_object("tmp", 1.0)?;
        Err::<(), _>(SceneError::Invalid("nein".into()))
    });
    assert!(r.is_err());
    assert_eq!(m.placeable().unwrap().doc().write(), before);

    // Speichern schreibt die XML (Einrückung der Datei: vier Leerzeichen)
    let (saved, warn) = m.save_placeable().unwrap();
    assert_eq!(saved.as_deref(), Some(dir.join("shed.xml").as_path()));
    assert!(warn.is_empty());
    let text = std::fs::read_to_string(dir.join("shed.xml")).unwrap();
    assert!(text.contains("\n    <animatedObjects>\n        <animatedObject saveId=\"door01\">\n            <animation duration=\"1.5\"/>"), "{text}");
    assert!(text.contains("<i3dMapping id=\"door02\" node=\"0>1|0\"/>"), "{text}");
    assert!(text.find("<animatedObjects>").unwrap() < text.find("<i3dMappings>").unwrap());
    assert!(!m.placeable().unwrap().is_dirty());
}

#[test]
fn mappings_follow_scenegraph_moves() {
    let dir = scratch("sync");
    let mut m = with_xml(&dir);
    // „silo“ vor „clearAreas“ schieben: Indexpfade aller Kinder ändern sich
    let silo = node(&m, "silo");
    m.move_scene_nodes(&[silo], Some(node(&m, "shed")), Some(0)).unwrap();
    m.edit_placeable("x", |x, _| x.set_attr(x.doc.find(x.doc.root(), "base").unwrap(), "test", Some("1"))).unwrap();
    m.save_placeable().unwrap();
    let text = std::fs::read_to_string(dir.join("shed.xml")).unwrap();
    assert!(text.contains("id=\"silo\" node=\"0>0\""), "{text}");
    assert!(text.contains("id=\"fillPlane\" node=\"0>0|0\""), "{text}");
    assert!(text.contains("id=\"clearAreaWidth01\" node=\"0>1|0|0\""), "{text}");
    // gelöschter Node → Warnung, Eintrag bleibt
    m.execute(Command::DeleteNode { node: node(&m, "fillPlane") }).unwrap();
    let (_, warn) = m.save_placeable().unwrap();
    assert_eq!(warn.len(), 1, "{warn:?}");
}

#[test]
fn keyframes_capture_prune_and_sample() {
    let dir = scratch("keys");
    let mut m = with_xml(&dir);
    let door = node(&m, "door01");
    let obj = m.edit_placeable("ao", |x, _| x.add_animated_object("door01", 2.0)).unwrap();
    let closed = m.local_transform(door);
    m.edit_placeable("k1", |x, map| x.set_key(map, obj, door, 0.0, Capture { transform: closed, visible: true }, false)).unwrap();
    assert!(!m.placeable().unwrap().doc().write().contains("visibility"));
    let open = Transform { rotation_deg: Vec3::new(0.0, 90.0, 0.0), ..closed };
    m.edit_placeable("k2", |x, map| x.set_key(map, obj, door, 1.0, Capture { transform: open, visible: true }, false)).unwrap();
    let x = m.placeable().unwrap();
    let objs = animated::animated_objects(x.doc());
    let o = &objs[0];
    assert_eq!(o.duration, 2.0);
    assert_eq!(o.parts.len(), 1);
    assert_eq!(o.parts[0].node, "door01");
    let k = &o.parts[0].keys;
    assert_eq!(k.len(), 2);
    assert_eq!(k[0].rotation, Some(Vec3::ZERO));
    assert_eq!(k[1].rotation, Some(Vec3::new(0.0, 90.0, 0.0)));
    assert_eq!(k[0].translation, None, "konstante Translation entfernt");
    assert!(x.doc().write().contains("<keyFrame time=\"1\" rotation=\"0 90 0\"/>"), "{}", x.doc().write());

    // Abtasten: linear, begrenzt, Basis aus der i3d
    let (t, _) = animated::sample(&o.parts[0], 0.5, closed, true);
    assert_eq!(t.rotation_deg, Vec3::new(0.0, 45.0, 0.0));
    assert_eq!(t.translation, Vec3::new(1.0, 0.0, 0.0));
    assert_eq!(animated::sample(&o.parts[0], 1.7, closed, true).0.rotation_deg.y, 90.0);

    // Keyframe in der Mitte wird nach Zeit einsortiert; vorhandene Zeit wird ersetzt
    let mid = Transform { rotation_deg: Vec3::new(0.0, 30.0, 0.0), ..closed };
    m.edit_placeable("k3", |x, map| x.set_key(map, obj, door, 0.25, Capture { transform: mid, visible: true }, false)).unwrap();
    m.edit_placeable("k3b", |x, map| x.set_key(map, obj, door, 0.25, Capture { transform: mid, visible: false }, true)).unwrap();
    // vor dem ersten Sichtbarkeits-Keyframe gilt dessen Wert (wie bei den anderen Kanälen)
    assert!(!animated::sample(&animated::animated_objects(m.placeable().unwrap().doc())[0].parts[0], 0.1, closed, true).1);
    m.edit_placeable("k1v", |x, map| x.set_key(map, obj, door, 0.0, Capture { transform: closed, visible: true }, true)).unwrap();
    let o = &animated::animated_objects(m.placeable().unwrap().doc())[0];
    let times: Vec<f32> = o.parts[0].keys.iter().map(|k| k.time).collect();
    assert_eq!(times, [0.0, 0.25, 1.0]);
    assert_eq!(o.parts[0].keys[1].visibility, Some(false));
    // Sichtbarkeit springt am Keyframe
    assert!(animated::sample(&o.parts[0], 0.1, closed, true).1);
    assert!(!animated::sample(&o.parts[0], 0.3, closed, true).1);

    // Zeit ändern sortiert um
    let k = o.parts[0].keys[1].el;
    m.edit_placeable("t", |x, _| x.set_key_time(k, 0.9)).unwrap();
    let o = &animated::animated_objects(m.placeable().unwrap().doc())[0];
    let times: Vec<f32> = o.parts[0].keys.iter().map(|k| k.time).collect();
    assert_eq!(times, [0.0, 0.9, 1.0]);

    // Trigger und Sounds über Mappings
    let trig = node(&m, "doorTrigger01");
    m.edit_placeable("trig", |x, map| x.set_trigger(map, obj, Some(trig))).unwrap();
    m.edit_placeable("snd", |x, map| x.set_sound(map, obj, "posEnd", Some(door), Some("woodDoorOpen"))).unwrap();
    m.edit_placeable("snd", |x, map| x.set_sound(map, obj, "moving", Some(door), Some("woodDoorSqueaksSmall"))).unwrap();
    let o = &animated::animated_objects(m.placeable().unwrap().doc())[0];
    assert_eq!(o.controls.trigger.as_deref(), Some("doorTrigger01"));
    assert_eq!(o.controls.pos_action.as_deref(), Some("ACTIVATE_HANDTOOL"));
    let kinds: Vec<&str> = o.sounds.iter().map(|s| s.kind.as_str()).collect();
    assert_eq!(kinds, ["moving", "posEnd"], "Reihenfolge wie im Basegame");
    assert_eq!(o.sounds[1].template.as_deref(), Some("woodDoorOpen"));
    m.edit_placeable("snd", |x, map| x.set_sound(map, obj, "moving", None, None)).unwrap();
    assert_eq!(animated::animated_objects(m.placeable().unwrap().doc())[0].sounds.len(), 1);

    // Posen für die Vorschau
    let x = m.placeable().unwrap();
    let o = &animated::animated_objects(x.doc())[0];
    let p = animated::poses(&m, x, o, 1.0);
    assert_eq!(p, vec![(door, open, false)], "letzter Sichtbarkeits-Keyframe (0.9) gilt bis zum Ende");
}

#[test]
fn preview_never_touches_the_i3d() {
    let dir = scratch("preview");
    let mut m = with_xml(&dir);
    let door = node(&m, "door01");
    let before = m.document().write();
    let t = Transform { rotation_deg: Vec3::new(0.0, 90.0, 0.0), ..m.local_transform(door) };
    m.set_preview_pose(&[(door, t, false)]);
    assert!(m.has_preview());
    assert!(!m.is_visible(door));
    assert!(m.world_matrix(door).unwrap().abs_diff_eq(t.matrix() * Transform::IDENTITY.matrix(), 1e-5));
    assert_eq!(m.document().write(), before);
    assert!(!m.is_modified());
    assert!(m.take_changes().transforms_changed.contains(&door));
    m.clear_preview();
    assert!(!m.has_preview());
    assert!(m.is_visible(door));
    assert_eq!(m.local_matrix(door), Some(m.local_transform(door).matrix()));
}

#[test]
fn add_area_uses_existing_nodes_or_creates_them() {
    let dir = scratch("areas");
    let mut m = with_xml(&dir);
    let x = m.placeable().unwrap();
    assert_eq!(areas::areas(x.doc(), AreaKind::Clear).len(), 1);
    // Clear Area ist schon eingetragen → für den Ordner wird nichts Vorhandenes mehr gefunden
    let group = node(&m, "clearAreas");
    let used: Vec<NodeId> = vec![node(&m, "clearAreaStart01")];
    assert_eq!(areas::detect(&m, AreaKind::Clear, group, &used), None);
    // Als Indoor Area (noch nicht eingetragen) werden die vorhandenen TGs übernommen
    let r = m.add_area(AreaKind::Indoor, group, (Vec3::ZERO, Vec3::splat(8.0))).unwrap();
    assert!(!r.created);
    assert_eq!(r.start, node(&m, "clearAreaStart01"));
    let text = m.placeable().unwrap().doc().write();
    assert!(text.contains("<indoorAreas>\n        <indoorArea startNode=\"clearAreaStart01\" widthNode=\"clearAreaWidth01\" heightNode=\"clearAreaHeight01\"/>\n    </indoorAreas>"), "{text}");

    // Gruppe mit zwei beliebigen Kindern ist kein Start (Regressionstest: „doors“ wurde als Start erkannt)
    assert_eq!(areas::detect(&m, AreaKind::Clear, node(&m, "silo"), &[]), None);
    let shed = node(&m, "doors");
    assert_eq!(areas::detect(&m, AreaKind::Clear, shed, &[]), None);
    // Leere Gruppe → neue TGs + Mappings + XML, ein Undo-Schritt
    let nodes_before = m.node_count();
    let doors = node(&m, "doors");
    let r = m.add_area(AreaKind::Level, doors, (Vec3::new(0.0, 0.0, 2.0), Vec3::new(6.0, 3.0, 4.0))).unwrap();
    assert!(r.created);
    assert_eq!(m.node_count(), nodes_before + 3);
    assert_eq!(m.name(r.start), "levelAreaStart01");
    assert_eq!(m.local_transform(r.start).translation, Vec3::new(-3.0, 0.0, 0.0));
    let kids = m.children(r.start);
    assert_eq!(m.local_transform(kids[0]).translation, Vec3::new(6.0, 0.0, 0.0));
    assert_eq!(m.local_transform(kids[1]).translation, Vec3::new(0.0, 0.0, 4.0));
    let text = m.placeable().unwrap().doc().write();
    assert!(text.contains("<leveling requireLeveling=\"true\" maxSmoothDistance=\"3\" maxSlope=\"75\" maxEdgeAngle=\"30\">"), "{text}");
    assert!(text.contains("<levelArea startNode=\"levelAreaStart01\" widthNode=\"levelAreaWidth01\" heightNode=\"levelAreaHeight01\" groundType=\"dirt\"/>"), "{text}");
    assert!(text.contains("<i3dMapping id=\"levelAreaHeight01\" node=\"0>1|3|1\"/>"), "{text}");
    let shape = areas::AreaShape::of(&m, AreaKind::Level, (r.start, kids[0], Some(kids[1]))).unwrap();
    let areas::AreaShape::Quad(q) = shape else { panic!() };
    assert_eq!(q[2] - q[0], Vec3::new(6.0, 0.0, 4.0));
    m.undo();
    assert_eq!(m.node_count(), nodes_before);
    assert!(!m.placeable().unwrap().doc().write().contains("leveling"));

    // Zwei Punkte: Start/End
    let r = m.add_area(AreaKind::Test, doors, (Vec3::ZERO, Vec3::new(4.0, 5.0, 4.0))).unwrap();
    assert_eq!(m.name(m.children(r.start)[0]), "testAreaEnd01");
    let text = m.placeable().unwrap().doc().write();
    assert!(text.contains("<placement>\n        <testAreas>\n            <testArea startNode=\"testAreaStart01\" endNode=\"testAreaEnd01\"/>"), "{text}");
    // zweite Test Area aus demselben Ordner: Start schon benutzt → neue TGs mit nächster Nummer
    let r2 = m.add_area(AreaKind::Test, doors, (Vec3::ZERO, Vec3::ONE)).unwrap();
    assert!(r2.created);
    assert_eq!(m.name(r2.start), "testAreaStart02");
}

#[test]
fn fill_plane_levels() {
    let dir = scratch("fill");
    let m = with_xml(&dir);
    let x = m.placeable().unwrap();
    let planes = fill::fill_planes(x.doc());
    assert_eq!(planes.len(), 1);
    assert_eq!(planes[0].context, "silo/storages/storage");
    assert_eq!(planes[0].fill_types.as_deref(), Some("WHEAT"));
    let (n, t, vis) = fill::pose(&m, x, &planes[0], 0.5).unwrap();
    assert_eq!(n, node(&m, "fillPlane"));
    assert_eq!(t.translation, Vec3::new(2.0, 1.5, 3.0));
    assert!(vis);
    assert!(!fill::pose(&m, x, &planes[0], 0.0).unwrap().2, "changeVisibility");
}

#[test]
fn new_empty_xml() {
    let dir = scratch("new");
    let mut m = map_at(&dir.join("shed.i3d"));
    m.set_placeable(Some(PlaceableXml::new_empty(&dir.join("shed.xml"), "shed.i3d")));
    assert!(m.is_modified());
    let door = node(&m, "door01");
    let obj = m.edit_placeable("ao", |x, _| x.add_animated_object("door", 1.0)).unwrap();
    m.edit_placeable("k", |x, map| x.set_key(map, obj, door, 0.0, Capture { transform: map.local_transform(door), visible: true }, false)).unwrap();
    m.save_placeable().unwrap();
    let text = std::fs::read_to_string(dir.join("shed.xml")).unwrap();
    assert!(text.contains("<filename>shed.i3d</filename>"));
    assert!(text.contains("<keyFrame time=\"0\" rotation=\"0 0 0\" translation=\"1 0 0\"/>"), "{text}");
    assert!(text.contains("<i3dMapping id=\"door01\" node=\"0>1|0\"/>"), "{text}");
    let re = PlaceableXml::load(&dir.join("shed.xml"), XmlSource::User).unwrap();
    assert_eq!(animated::animated_objects(re.doc()).len(), 1);
}

/// Alle Basegame-Placeables: verlustfrei lesen, Animated Objects/Areas/Füllstände parsen.
#[test]
#[ignore]
fn basegame_placeables_parse() {
    let root = Path::new("C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/placeables");
    let mut stack = vec![root.to_path_buf()];
    let (mut files, mut objects, mut keys, mut area_count, mut planes) = (0, 0, 0, 0, 0);
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if !p.extension().is_some_and(|x| x == "xml") {
                continue;
            }
            let bytes = std::fs::read(&p).unwrap();
            let Ok(doc) = Document::from_bytes(&bytes) else { continue };
            if doc.tag(doc.root()) != "placeable" {
                continue;
            }
            assert_eq!(doc.to_bytes().unwrap(), bytes, "{}", p.display());
            files += 1;
            for o in animated::animated_objects(&doc) {
                objects += 1;
                assert!(o.duration > 0.0, "{}", p.display());
                keys += o.parts.iter().map(|p| p.keys.len()).sum::<usize>();
            }
            area_count += AreaKind::ALL.iter().map(|&k| areas::areas(&doc, k).len()).sum::<usize>();
            planes += fill::fill_planes(&doc).len();
        }
    }
    eprintln!("{files} Placeables, {objects} Animated Objects, {keys} Keyframes, {area_count} Areas, {planes} Füllebenen");
    assert!(files > 400 && objects > 300 && area_count > 2000, "{files} {objects} {area_count}");
}

/// Regressionstest (Bavarian Cowshed Door05): Keyframe-Zeiten 0–3 statt 0–1. Das Spiel skaliert die
/// Animationszeit auf den größten Keyframe; die Tür (Keyframes 1 → 2) muss sich in der Mitte bewegen.
#[test]
fn key_times_beyond_one_scale_to_the_last_keyframe() {
    let xml = r#"<placeable>
    <animatedObjects>
        <animatedObject saveId="Door05">
            <animation duration="3">
                <part node="0>1|0">
                <keyFrame time="0" rotation="-90 90 0" />
                <keyFrame time="1" rotation="-90 50 0" />
                </part>
                <part node="0>1">
                <keyFrame time="1" rotation="90 0 -90" />
                <keyFrame time="2" rotation="0 0 -90" />
                </part>
            </animation>
        </animatedObject>
    </animatedObjects>
</placeable>"#;
    let dir = scratch("scale");
    std::fs::write(dir.join("b.xml"), xml).unwrap();
    let mut m = map_at(&dir.join("shed.i3d"));
    m.open_placeable(&dir.join("b.xml"), XmlSource::User).unwrap();
    let x = m.placeable().unwrap();
    let o = &animated::animated_objects(x.doc())[0];
    assert_eq!(o.time_scale(), 2.0);
    let doors = node(&m, "doors");
    let at = |t: f32| animated::poses(&m, x, o, t).into_iter().find(|p| p.0 == doors).unwrap().1.rotation_deg;
    assert_eq!(at(0.0), Vec3::new(90.0, 0.0, -90.0));
    assert_eq!(at(0.75), Vec3::new(45.0, 0.0, -90.0), "Tür bewegt sich zwischen 50 % und 100 %");
    assert_eq!(at(1.0), Vec3::new(0.0, 0.0, -90.0));
    assert_eq!(o.key_times(), [0.0, 0.5, 1.0]);
}

#[test]
fn triggers_by_kind() {
    let i3d = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="barn" version="1.6">
  <Files/>
  <Scene>
    <TransformGroup name="barn" nodeId="1">
      <Shape name="trigger5" shapeId="9" trigger="true" nonRenderable="true" nodeId="2"/>
      <Shape name="milkTrigger" shapeId="9" trigger="true" nonRenderable="true" nodeId="3"/>
      <Shape name="exactFillRootNodeFood" shapeId="9" nodeId="4"/>
      <Shape name="light01Trigger" shapeId="9" trigger="true" nodeId="5"/>
      <Shape name="baleTrigger" shapeId="9" trigger="true" nodeId="6"/>
      <TransformGroup name="markerMilk" nodeId="7"/>
      <Shape name="infoTrigger" shapeId="9" trigger="true" nodeId="8"/>
    </TransformGroup>
  </Scene>
</i3D>
"#;
    let xml = r#"<placeable>
    <triggerMarkers>
        <triggerMarker node="markerMilk" filename="$data/shared/assets/marker/markerIconMilk.i3d" />
    </triggerMarkers>
    <animatedObjects>
        <animatedObject saveId="Door05"><controls triggerNode="trigger5"/></animatedObject>
    </animatedObjects>
    <lights><group name="x" triggerNode="light01Trigger"/></lights>
    <husbandry>
        <loadingStation><loadTrigger triggerNode="milkTrigger" fillTypes="MILK BUFFALOMILK"/></loadingStation>
        <food><unloadTrigger exactFillRootNode="exactFillRootNodeFood"/></food>
    </husbandry>
    <i3dMappings>
        <i3dMapping id="trigger5" node="0>0" />
        <i3dMapping id="milkTrigger" node="0>1" />
        <i3dMapping id="exactFillRootNodeFood" node="0>2" />
        <i3dMapping id="light01Trigger" node="0>3" />
        <i3dMapping id="markerMilk" node="0>5" />
    </i3dMappings>
</placeable>"#;
    let dir = scratch("triggers");
    std::fs::write(dir.join("b.xml"), xml).unwrap();
    let doc = Document::parse(i3d).unwrap();
    let mut m = MapDocument::from_document(doc, Some(dir.join("barn.i3d")), PathConfig::with_game_dir("G:/game"));
    m.open_placeable(&dir.join("b.xml"), XmlSource::User).unwrap();
    let t = triggers::triggers(&m, m.placeable().unwrap());
    let got: Vec<(triggers::TriggerKind, String)> = t.iter().map(|t| (t.kind, m.name(t.node))).collect();
    use triggers::TriggerKind::*;
    assert_eq!(
        got,
        [
            (Door, "trigger5".to_string()),
            (Load, "milkTrigger".into()),
            (Unload, "exactFillRootNodeFood".into()),
            (Light, "light01Trigger".into()),
            (Unreferenced, "baleTrigger".into()),
            (Unreferenced, "infoTrigger".into()),
            (Marker, "markerMilk".into()),
        ]
    );
    assert_eq!(t.iter().find(|t| t.kind == Marker).unwrap().label, "Milk");
    assert_eq!(t.iter().find(|t| t.kind == Load).unwrap().label, "loadTrigger · MILK BUFFALOMILK");
    assert_eq!(t[0].label, "Door05 · controls");
}

#[test]
fn trigger_markers_set_change_remove() {
    use super::markers::{self, marker_file};
    let dir = scratch("markers");
    let mut m = with_xml(&dir);
    let trig = node(&m, "doorTrigger01");
    assert_eq!(markers::icon_name("$data/shared/assets/marker/markerIconMilk.i3d"), "Milk");
    assert_eq!(markers::icon_name("my/own/icon.i3d"), "icon");
    let el = m.edit_placeable("Marker", |x, map| x.set_marker(map, trig, &marker_file("Milk"))).unwrap();
    let text = m.placeable().unwrap().doc().write();
    assert!(text.contains("<triggerMarkers>\n        <triggerMarker node=\"doorTrigger01\" filename=\"$data/shared/assets/marker/markerIconMilk.i3d\"/>\n    </triggerMarkers>"), "{text}");
    assert!(text.contains("<i3dMapping id=\"doorTrigger01\""), "{text}");
    // derselbe Node: Eintrag wird umgestellt, nicht verdoppelt
    let el2 = m.edit_placeable("Marker", |x, map| x.set_marker(map, trig, &marker_file("Food"))).unwrap();
    assert_eq!(el, el2);
    let list = markers::markers(m.placeable().unwrap().doc());
    assert_eq!(list.len(), 1);
    assert_eq!(markers::icon_name(&list[0].filename), "Food");
    m.edit_placeable("Marker", |x, _| x.set_marker_file(el, &marker_file("Water"))).unwrap();
    assert_eq!(markers::icon_name(&markers::markers(m.placeable().unwrap().doc())[0].filename), "Water");
    m.edit_placeable("Marker entfernen", |x, _| x.remove_marker(el)).unwrap();
    assert!(!m.placeable().unwrap().doc().write().contains("triggerMarkers"));
    m.undo();
    assert_eq!(markers::markers(m.placeable().unwrap().doc()).len(), 1);
}

/// Bug: UTF-8-XMLs wurden als Latin-1 gelesen und geschrieben, neue Umlaute machten die Datei ungültig.
#[test]
fn umlauts_stay_utf8() {
    let dir = scratch("umlaut");
    let path = dir.join("shed.xml");
    std::fs::write(&path, XML.replace("type=\"silo\"", "type=\"Getreidehöhe\"")).unwrap();
    let mut x = PlaceableXml::load(&path, XmlSource::Created).unwrap();
    let root = x.doc.root();
    assert_eq!(x.doc.get_raw(root, "type"), Some("Getreidehöhe"));
    x.doc.set(root, "type", "Größe €");
    x.write(&PathConfig::default()).unwrap();
    let text = String::from_utf8(std::fs::read(&path).unwrap()).expect("gültiges UTF-8");
    assert_eq!(text, XML.replace("type=\"silo\"", "type=\"Größe €\""));
}

/// `<clip>` aus einer fremden i3d: Nodes heißen anders und haben andere nodeIds, die Lage im Baum entscheidet.
#[test]
fn clips_play_on_the_same_place_in_the_tree() {
    use anim::{Animation, AnimationSet, Clip, Key, Pose, Track};
    let dir = scratch("clip");
    std::fs::write(
        dir.join("gate.i3d"),
        r#"<i3D name="g" version="1.6"><Files/><Materials/><Scene><TransformGroup name="g" nodeId="1"><TransformGroup name="a" nodeId="2"/><TransformGroup name="b" nodeId="3"/></TransformGroup></Scene><Animation externalAnimFile="gate.i3d.anim"/></i3D>"#,
    )
    .unwrap();
    let key = |time, x| Key { time, pose: Pose { translation: Some([x, 0.0, 0.0]), ..Default::default() }, linear: 0 };
    let tracks = vec![Track { node_id: 2, keys: vec![key(0.0, 1.0), key(800.0, 9.0)] }, Track { node_id: 3, keys: vec![key(0.0, 0.0), key(800.0, 4.0)] }];
    let a = Animation { sets: vec![AnimationSet { name: "s".into(), clips: vec![Clip { name: "c".into(), duration: 800.0, tracks }] }], ..Default::default() };
    std::fs::write(dir.join("gate.i3d.anim"), a.to_bytes()).unwrap();
    let xml = XML
        .replace("    <i3dMappings>", "    <animatedObjects><animatedObject saveId=\"x\"><animation duration=\"2\"><clip rootNode=\"0>1|0\" name=\"c\" filename=\"gate.i3d\"/><clip rootNode=\"0>\" name=\"c\" filename=\"gate.i3d\"/><clip rootNode=\"0>1|0\" name=\"c\"/></animation></animatedObject></animatedObjects>\n    <i3dMappings>");
    std::fs::write(dir.join("shed.xml"), xml).unwrap();
    std::fs::write(dir.join("shed.i3d"), I3D).unwrap();
    let mut m = MapDocument::open_with(dir.join("shed.i3d"), crate::OpenOptions { paths: PathConfig::with_game_dir(dir.join("game")), load_shapes: false }).unwrap();
    m.open_placeable(&dir.join("shed.xml"), XmlSource::User).unwrap();
    m.open_animation().unwrap();
    let x = m.placeable().unwrap();
    let clips = animated::animated_objects(x.doc())[0].clips.clone();
    let source = animated::ClipSource::load(&animated::ClipSource::path(&m, x, &clips[0].filename), m.path_config()).unwrap();
    let poses = animated::clip_poses(&m, x, &clips[0], Some(&source), 0.5).unwrap();
    let got: Vec<_> = poses.iter().map(|p| (m.name(p.0), p.1.translation.x)).collect();
    assert_eq!(got, [("door01".to_string(), 5.0), ("doorTrigger01".to_string(), 2.0)]);
    let missing = animated::clip_poses(&m, x, &clips[1], Some(&source), 0.5).unwrap_err().to_string();
    assert!(missing.contains("1 von 2"), "{missing}");
    assert!(animated::clip_poses(&m, x, &clips[2], None, 0.5).unwrap_err().to_string().contains("keine Animation"));
}

/// Alle Placeable-Clips des Basegames finden ihre Nodes.
#[test]
#[ignore = "braucht das Basegame"]
fn basegame_clips_find_their_nodes() {
    let paths = PathConfig::default();
    let mut count = 0;
    for f in ["agi/sentinelGarage/sentinelGarage", "rudolfHormann/garageSmall/garageSmall", "rudolfHormann/garageBigStorageService/garageBigStorageService", "rudolfHormann/garageContractor/garageContractor", "meridian/archwall/archwall", "brandless/constructibles/farmBuildingsConstructable02/farmBuildingsConstructable02"] {
        let file = paths.data_dir.join("placeables").join(f);
        let mut m = MapDocument::open_with(file.with_extension("i3d"), crate::OpenOptions { paths: paths.clone(), load_shapes: false }).unwrap();
        m.open_placeable(&file.with_extension("xml"), XmlSource::User).unwrap();
        m.open_animation().unwrap();
        let x = m.placeable().unwrap();
        for clip in animated::animated_objects(x.doc()).iter().flat_map(|o| &o.clips) {
            let source = (!clip.filename.is_empty()).then(|| animated::ClipSource::load(&animated::ClipSource::path(&m, x, &clip.filename), &paths).unwrap());
            for t in [0.0, 0.5, 1.0] {
                assert!(animated::clip_poses(&m, x, clip, source.as_ref(), t).unwrap().len() >= 3, "{f} {}", clip.root_node);
            }
            count += 1;
        }
    }
    assert!(count >= 17, "{count}");
}
