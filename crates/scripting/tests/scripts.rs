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
    assert_eq!(out.lines, ["Better GE: keine Map im aktuellen Python-Kontext geöffnet"]);
}

#[test]
fn material_slot_name_api() {
    use shapes::{Entity, Indices, Mesh, MeshKind, MeshTrailer, ShapesFile, Subset};
    let xml = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Materials>
    <Material name="a" materialId="1"/>
    <Material name="b" materialId="2"/>
  </Materials>
  <Shapes externalShapesFile="t.i3d.shapes"/>
  <Scene>
    <Shape name="s" shapeId="1" materialIds="1,2" nodeId="1"/>
    <TransformGroup name="tg" nodeId="2"/>
  </Scene>
</i3D>"#;
    let sub = |first: u32| Subset { first_vertex: 0, num_vertices: 3, first_index: first, num_indices: 3, uv_densities: vec![] };
    let mut m = Mesh {
        kind: MeshKind::Shape,
        name: "sShape".into(),
        id: 1,
        bounding_sphere: Some([0.0, 0.0, 0.0, 1.0]),
        options: 0,
        vtx_compression: Some(0.0),
        subsets: vec![sub(0), sub(3)],
        material_slots: Some(vec![String::new(), "paint_mat".into()]),
        indices: Indices::U16(vec![0, 1, 2, 0, 2, 1]),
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
    let mut s = ShapesFile::new(10, 1);
    s.entities.push(Entity::Mesh(m));
    let mut map = MapDocument::from_document_with_shapes(
        i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(),
        None,
        PathConfig::default(),
        Some(s),
    );
    let src = "import betterGE as ge
s = ge.findByName('s')
assert ge.getMaterialSlotName(s) == ''
assert ge.getMaterialSlotName(s, 1) == 'paint_mat'
ge.setMaterialSlotName(s, 'chassis_mat')
ge.setMaterialSlotName(s, 'decal_mat', subset=1)
try:
    ge.getMaterialSlotName(ge.findByName('tg'))
    raise AssertionError('TransformGroup hat keinen Slot')
except ValueError:
    pass";
    run(&script(src), Context { map: &mut map, terrain_height: None }).unwrap();
    assert_eq!(map.material_slot_name(1, 0), Some("chassis_mat"));
    assert_eq!(map.material_slot_name(1, 1), Some("decal_mat"));
    assert!(map.undo());
    assert!(!map.can_undo(), "ein Undo-Schritt für den ganzen Skriptlauf");
    assert_eq!(map.material_slot_name(1, 1), Some("paint_mat"));
}

#[test]
fn console_keeps_variables_and_displays_expressions_without_a_map() {
    let mut shell = scripting::Console::default();
    assert!(shell.completions("ge.getSel").iter().any(|s| s.starts_with("ge.getSelected")));
    assert!(shell.submit("for i in range(2):", None).is_none());
    let run = shell.submit("for i in range(2):\n    print(i)", None).unwrap().unwrap();
    assert_eq!(run.lines, ["0", "1"]);
    assert_eq!(shell.submit("x = i + 2\nx * 4", None).unwrap().unwrap().lines, ["12"]);
    assert!(shell.submit("ge.getSelected()", None).unwrap().unwrap_err().message.contains("keine Map"));
    assert_eq!(shell.submit("x", None).unwrap().unwrap().lines, ["3"]);
}

#[test]
fn console_edits_are_atomic_and_undoable() {
    let mut shell = scripting::Console::default();
    let mut map = doc();
    let mut submit = |source| shell.submit(source, Some(Context { map: &mut map, terrain_height: Some(&height) })).unwrap();
    submit("n = ge.findByName('root')").unwrap();
    let failure = submit("ge.setName(n, 'bad')\nprint(42)\n1/0").unwrap_err();
    assert!(failure.message.contains("ZeroDivisionError"));
    assert_eq!(failure.lines, ["42"]);
    assert_eq!(submit("ge.getName(n)").unwrap().lines, ["'root'"]);
    submit("ge.setName(n, 'first')\nge.setName(n, 'last')").unwrap();
    assert!(map.find_by_name("last").is_some());
    assert!(map.undo());
    assert!(map.find_by_name("root").is_some());
    assert!(!map.can_undo());
}

#[test]
fn ground_texture_api() {
    let xml = r#"<i3D name="t" version="1.6"><Files><File fileId="2" filename="data/a01_weight.png"/><File fileId="3" filename="data/a02_weight.png"/><File fileId="4" filename="data/b_weight.png"/></Files>
<Scene><TerrainTransformGroup name="terrain" heightMapId="1" nodeId="8"><Layers>
<Layer name="a01" weightMapId="2"/><Layer name="a02" weightMapId="3"/><Layer name="b" weightMapId="4"/><CombinedLayer name="A" layers="a01;a02"/>
</Layers></TerrainTransformGroup></Scene></i3D>"#;
    let mut map = MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), None, PathConfig::default());
    let grid = |v: [u8; 4]| Some(terrain::Grid::from_vec(2, 2, v.to_vec()));
    map.attach_terrain_weights(terrain::weights::pack_weights(&[grid([255, 0, 0, 0]), grid([0; 4]), grid([0, 255, 255, 255])]).unwrap());
    let src = "import betterGE as ge
assert ge.getGroundTextures() == [('A', ['a01', 'a02'], 1), ('b', ['b'], 3)], ge.getGroundTextures()
ge.setGroundTextureFile('b', 'normal', 'tex/b_normal.png')
assert ge.deleteGroundTexture('A', 'b') == 1
assert ge.getGroundTextures() == [('b', ['b'], 4)]
try:
    ge.deleteGroundTexture('gibtsnicht')
    raise AssertionError('kein Fehler')
except ValueError:
    pass";
    run(&script(src), Context { map: &mut map, terrain_height: None }).unwrap();
    let l = map.terrain_layers().unwrap();
    assert_eq!(l.layers.len(), 1);
    assert!(l.layers[0].normal.as_ref().unwrap().ends_with("tex/b_normal.png"));
}

#[test]
fn foliage_api() {
    let xml = r#"<i3D name="t" version="1.6"><Files><File fileId="5" filename="data/densityMap_fruits.png"/><File fileId="10" filename="$data/foliage/wheat/wheat.xml"/></Files>
<Scene><TerrainTransformGroup name="terrain" heightMapId="1" nodeId="8"><Layers><FoliageSystem>
<FoliageMultiLayer densityMapId="5" numChannels="11" numTypeIndexChannels="6" compressionChannels="6"><FoliageType name="wheat" foliageXmlId="10"/></FoliageMultiLayer>
</FoliageSystem></Layers></TerrainTransformGroup></Scene></i3D>"#;
    let mut map = MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), None, PathConfig::default());
    let src = "import betterGE as ge
assert ge.getFoliageLayers() == [('data/densityMap_fruits.png', 6, 5, 63, ['wheat'])], ge.getFoliageLayers()
try:
    ge.addFoliageType('x', 'gibtsnicht/x.xml', 0)
    raise AssertionError('kein Fehler')
except ValueError:
    pass";
    run(&script(src), Context { map: &mut map, terrain_height: None }).unwrap();
}

#[test]
fn road_api() {
    let xml = r#"<i3D name="t" version="1.6"><Files></Files><Materials></Materials><Shapes></Shapes><Scene></Scene></i3D>"#;
    let mut map = MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), None, PathConfig::default());
    let src = "import betterGE as ge
a = ge.createRoad([(-80, 0, 0), (0, 0, 0), (80, 0, 0)], settings={'width': 9, 'traffic': True, 'lines': {'centre_right': 'Solid'}})
b = ge.createRoad([(0, 0, 4), (0, 0, 90)], 'Side')
assert ge.getRoads() == [a, b]
s = ge.getRoadSettings(a)
assert s['width'] == 9 and s['lines']['centre_left'] == 'Dashed' and s['lines']['centre_right'] == 'Solid', s
s['sections'].append({'kind': {'Island': {'width': 2, 'taper': 10, 'raised': True}}, 'side': 'Both', 'from': 0.2, 'to': 0.8})
ge.setRoadSettings(a, {'sections': s['sections']})
assert len(ge.getRoadSettings(a)['sections']) == 1 and ge.getRoadSettings(a)['width'] == 9
kind, pos, arms = ge.getRoadJunctions()[0]
assert kind == 'T-Kreuzung' and sorted(arms) == sorted([(a, True), (a, False), (b, True)]), (kind, arms)
ge.setRoadNetwork({'junctions': [{'pos': pos, 'kind': 'Roundabout'}]})
assert ge.getRoadJunctions()[0][0] == 'Kreisverkehr'
roads, junctions, traffic = ge.generateRoads()
assert (roads, junctions) == (2, 1) and traffic > 4
ge.deleteRoad(b)
assert ge.getRoads() == [a]
for bad in ({'width': 'breit'}, {'kind': 'Autobahn'}):
    try:
        ge.setRoadSettings(a, bad)
        raise AssertionError('kein Fehler')
    except ValueError:
        pass";
    run(&script(src), Context { map: &mut map, terrain_height: None }).unwrap();
}

/// Prefab speichern, im Ordner finden und wieder einfügen.
#[test]
fn assets_are_saved_listed_and_inserted() {
    let dir = std::env::temp_dir().join(format!("scripting-assets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut map = MapDocument::from_document(i3dxml::Document::from_bytes(XML.as_bytes()).unwrap(), Some(dir.join("map.i3d")), PathConfig::with_game_dir(dir.join("game")));
    let src = format!(
        r#"import betterGE as ge
folder = "{}/prefabs"
path = ge.saveAsset("prefabs/Deko/bench01.i3d", [ge.findByName("a")])
found = ge.getAssets("bank", folder)
print(len(found), found[0][:3], found[0][3] == path)
print(ge.getAssets("traktor", folder), ge.getAssets())
new = ge.insertAsset(path, 1, 2, 3)
print(ge.getType(new[0]), ge.getWorldTranslation(new[0]), ge.getSelected() == new)
new = ge.insertAsset("prefabs/Deko/bench01.i3d", 4, 5, 6, reference=False)
print(ge.getType(new[0]), ge.getWorldTranslation(new[0]))
"#,
        dir.to_string_lossy().replace('\\', "/")
    );
    let out = run(&script(&src), Context { map: &mut map, terrain_height: None }).unwrap();
    assert_eq!(
        out.lines,
        ["1 ('Bench 01', 'Deko', '') True", "[] []", "ReferenceNode (1.0, 2.0, 3.0) True", "TransformGroup (4.0, 5.0, 6.0)"]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Neuer Mod aus einem Basegame-Objekt, über die XML oder die i3d aus `getAssets`.
#[test]
fn mods_are_created_from_basegame_objects() {
    let dir = std::env::temp_dir().join(format!("scripting-new-mod-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let data = dir.join("game/data/placeables/shed");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("shed.xml"), "<placeable><storeData/><base><filename>$data/placeables/shed/shed.i3d</filename></base></placeable>").unwrap();
    std::fs::write(data.join("shed.i3d"), "<i3D><Scene/></i3D>").unwrap();
    let mut map = MapDocument::from_document(i3dxml::Document::from_bytes(XML.as_bytes()).unwrap(), Some(dir.join("map.i3d")), PathConfig::with_game_dir(dir.join("game")));
    let src = format!(
        r#"import betterGE as ge
folder = "{}"
a = ge.createMod("$data/placeables/shed/shed.xml", folder)
b = ge.createMod(ge.getAssets("shed")[0][3], folder, "FS25_zwei", title="Zwei", textures=False)
print(a[len(folder):], b[len(folder):])
try:
    ge.createMod("$data/placeables/shed/shed.xml", folder)
except RuntimeError:
    print("schon da")
"#,
        dir.to_string_lossy().replace('\\', "/")
    );
    let out = run(&script(&src), Context { map: &mut map, terrain_height: None }).unwrap();
    assert_eq!(out.lines, ["/FS25_shed/shed.i3d /FS25_zwei/shed.i3d", "schon da"]);
    let _ = std::fs::remove_dir_all(&dir);
}
