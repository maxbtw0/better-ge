use scene::glam::Vec3;
use scene::{MapDocument, PathConfig};
use scripting::{builtin_scripts, run, Context, Script};

const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Scene>
    <TransformGroup name="root" translation="10 5 0" rotation="0 90 0" nodeId="1">
      <TransformGroup name="a" translation="1 2 3" rotation="0 45 0" nodeId="2">
        <TransformGroup name="child" translation="0 1 0" nodeId="3"/>
      </TransformGroup>
    </TransformGroup>
    <TransformGroup name="tilted" translation="0 0 0" rotation="30 0 0" nodeId="4">
      <TransformGroup name="t" translation="0 0 2" nodeId="5"/>
    </TransformGroup>
    <TransformGroup name="far" translation="5000 0 0" nodeId="6"/>
    <TransformGroup name="flat" translation="0 7 0" nodeId="7"/>
    <TerrainTransformGroup name="terrain" heightMapId="1" nodeId="8"/>
  </Scene>
</i3D>"#;

fn doc() -> MapDocument {
    MapDocument::from_document(i3dxml::Document::from_bytes(XML.as_bytes()).unwrap(), None, PathConfig::default())
}

/// Schiefe Ebene als Terrain, nur innerhalb ±1000 m.
fn height(x: f32, z: f32) -> Option<f32> {
    (x.abs() <= 1000.0 && z.abs() <= 1000.0).then_some(7.0 + 0.1 * x - 0.2 * z)
}

fn world_pos(map: &MapDocument, name: &str) -> Vec3 {
    map.world_matrix(map.find_by_name(name).unwrap()).unwrap().w_axis.truncate()
}

fn place_script() -> Script {
    builtin_scripts().into_iter().find(|s| s.name == "Place Objects on Terrain").expect("eingebautes Skript")
}

fn script(src: &str) -> Script {
    Script::from_source(src.to_string(), "test", None)
}

#[test]
fn header_parsing() {
    let s = place_script();
    assert!(s.is_builtin() && s.description.contains("Terrain"));
    let s = script("#!/usr/bin/env python\n# name : Foo\n#Description:Bar\nprint(1)\n# Name: ignoriert\n");
    assert_eq!((s.name.as_str(), s.description.as_str()), ("Foo", "Bar"));
    assert_eq!(script("print(1)").name, "test");
}

#[test]
fn place_objects_on_terrain_is_one_undo_step() {
    let mut map = doc();
    let before = map.document().to_bytes().unwrap();
    let names = ["child", "a", "t", "far", "flat", "terrain"];
    let ids: Vec<_> = names.iter().map(|n| map.find_by_name(n).unwrap()).collect();
    let old: Vec<Vec3> = names.iter().map(|n| world_pos(&map, n)).collect();
    // Kind vor Elternteil ausgewählt: Reihenfolge darf keine Rolle spielen.
    map.selection.set(ids);
    let out = run(&place_script(), Context { map: &mut map, terrain_height: Some(&height) }).unwrap();
    assert_eq!(out.lines, ["3 Objekt(e) platziert, 1 lagen bereits auf dem Terrain, 1 außerhalb des Terrains"]);
    for (name, old) in names.iter().zip(&old).take(3) {
        let p = world_pos(&map, name);
        assert!((p.x - old.x).abs() < 1e-4 && (p.z - old.z).abs() < 1e-4, "{name}: x/z bleiben");
        assert!((p.y - height(p.x, p.z).unwrap()).abs() < 1e-4, "{name} liegt auf dem Terrain: {p}");
    }
    // Elternteil nur um Y gedreht: nur die Y-Komponente der Translation ändert sich.
    let a = map.local_transform(map.find_by_name("a").unwrap()).translation;
    assert_eq!((a.x, a.z), (1.0, 3.0));
    assert_eq!(world_pos(&map, "far"), old[3], "außerhalb: unverändert");
    assert_eq!(map.undo_label(), Some("Place Objects on Terrain"));
    assert!(map.undo());
    assert!(!map.can_undo(), "genau ein Schritt");
    assert_eq!(map.document().to_bytes().unwrap(), before, "byte-identisch zurück");
}

#[test]
fn place_without_selection_or_terrain_only_prints() {
    let mut map = doc();
    let out = run(&place_script(), Context { map: &mut map, terrain_height: Some(&height) }).unwrap();
    assert_eq!(out.lines, ["Objekte zum Platzieren auswählen"]);
    map.selection.set([map.find_by_name("a").unwrap()]);
    let out = run(&place_script(), Context { map: &mut map, terrain_height: None }).unwrap();
    assert_eq!(out.lines, ["Kein Terrain geladen"]);
    assert!(!map.can_undo());
}

#[test]
fn better_ge_api_and_legacy_import_share_selection() {
    let mut map = doc();
    let src = "import betterGE as ge
import bettereditor as be
assert ge.getSelected() == []
a = ge.findByName('a')
child = ge.findByName('child')
ge.setSelection([child, a])
assert ge.getSelected() == be.get_selection() == [child, a]
assert ge.getName(ge.getParent(child)) == 'a'";
    run(&script(src), Context { map: &mut map, terrain_height: None }).unwrap();
}

#[test]
fn exception_rolls_back_everything() {
    let mut map = doc();
    let before = map.document().to_bytes().unwrap();
    let src = "import betterGE as ge\nn = ge.findByName('a')\nge.setTranslation(n, 1, 2, 3.5)\nge.setName(n, 'b')\nprint('vorher')\nraise ValueError('kaputt')\n";
    let e = run(&script(src), Context { map: &mut map, terrain_height: None }).unwrap_err();
    assert!(e.message.contains("ValueError: kaputt") && e.message.contains("line 6"), "{}", e.message);
    assert_eq!(e.lines, ["vorher"]);
    assert!(!map.can_undo());
    assert_eq!(map.document().to_bytes().unwrap(), before);
    // Syntaxfehler, ungültige Node-Ids
    assert!(run(&script("def ("), Context { map: &mut map, terrain_height: None }).unwrap_err().message.contains("SyntaxError"));
    let e = run(&script("import betterGE as ge\nge.getName(99999)"), Context { map: &mut map, terrain_height: None }).unwrap_err();
    assert!(e.message.contains("kein Scene-Node"), "{}", e.message);
}

#[test]
fn system_exit_ends_normally_and_api_outside_run_fails() {
    let mut map = doc();
    let out = run(&script("import sys\nprint('a')\nsys.exit()\nprint('b')"), Context { map: &mut map, terrain_height: None }).unwrap();
    assert_eq!(out.lines, ["a"]);
    // Aus einem anderen Thread gibt es keinen Zugriff auf die Map.
    let src = "import threading, betterGE as ge\nr = []\ndef f():\n    try: ge.getRootNodes()\n    except RuntimeError as e: r.append(str(e))\nt = threading.Thread(target=f)\nt.start(); t.join()\nprint(r[0])";
    let out = run(&script(src), Context { map: &mut map, terrain_height: None }).unwrap();
    assert_eq!(out.lines, ["Better GE: kein Skriptlauf aktiv"]);
}
