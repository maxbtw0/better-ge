//! Skriptordner (Standard-/Nutzerskripte mit Unterordnern), die API-Erweiterungen und die mitgelieferten
//! Werkzeuge (Array Tool, Clip Distances, Random Rotation).
//! Der Fensterzustand ist prozessweit: jedes Werkzeug-Fenster wird nur in einem Test geöffnet.

use scene::glam::Vec3;
use scene::{InsertKind, MapDocument, NodeId, PathConfig, Primitive};
use scripting::ui::{dispatch, with_windows, UiEvent, WidgetKind};
use scripting::{builtin_scripts, run, scripts_in_dir, standard_scripts, Context, Script, ScriptFolder};

const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files/>
  <Materials/>
  <Scene>
    <TransformGroup name="root" nodeId="1">
      <TransformGroup name="hidden" visibility="false" nodeId="2">
        <TransformGroup name="deep" visibility="false" nodeId="3"/>
      </TransformGroup>
      <TransformGroup name="clip" clipDistance="50" nodeId="4"/>
    </TransformGroup>
    <TransformGroup name="other" visibility="false" nodeId="5"/>
  </Scene>
</i3D>"#;

fn doc() -> MapDocument {
    MapDocument::from_document(i3dxml::Document::from_bytes(XML.as_bytes()).unwrap(), None, PathConfig::default())
}

fn builtin(name: &str) -> Script {
    builtin_scripts().into_iter().find(|s| s.name == name).unwrap_or_else(|| panic!("Standardskript {name:?} fehlt"))
}

fn run_ok(map: &mut MapDocument, script: &Script, terrain: Option<&dyn Fn(f32, f32) -> Option<f32>>) -> Vec<String> {
    run(script, Context { map, terrain_height: terrain }).unwrap_or_else(|e| panic!("{}", e.message)).lines
}

fn exec(map: &mut MapDocument, src: &str) -> Vec<String> {
    run_ok(map, &Script::from_source(src.to_string(), "test", None), None)
}

fn id(map: &MapDocument, name: &str) -> NodeId {
    map.find_by_name(name).unwrap_or_else(|| panic!("{name} fehlt"))
}

fn world_pos(map: &MapDocument, n: NodeId) -> Vec3 {
    map.world_matrix(n).unwrap().w_axis.truncate()
}

/// Würfel (1 m) als oberste Ebene, Name `name`.
fn cube(map: &mut MapDocument, name: &str) -> NodeId {
    let n = map.insert_object(InsertKind::Primitive(Primitive::Cube)).unwrap();
    map.execute(scene::Command::Rename { node: n, name: name.into() }).unwrap();
    map.clear_history();
    n
}

// ------------------------------------------------------------------ Fenster-Helfer

fn widget(title: &str, pred: impl Fn(&WidgetKind) -> bool) -> (u64, usize) {
    with_windows(|ws| {
        let w = ws.iter().find(|w| w.title == title).unwrap_or_else(|| panic!("Fenster {title:?} fehlt"));
        (w.id, w.widgets.iter().position(|x| pred(&x.kind)).unwrap_or_else(|| panic!("Widget fehlt in {title:?}")))
    })
}

fn by_text(title: &str, text: &str) -> (u64, usize) {
    widget(title, |k| match k {
        WidgetKind::Button { text: t, .. }
        | WidgetKind::Checkbox { text: t, .. }
        | WidgetKind::Number { text: t, .. }
        | WidgetKind::Choice { text: t, .. } => t == text,
        _ => false,
    })
}

fn is_open(title: &str) -> bool {
    with_windows(|ws| ws.iter().any(|w| w.title == title))
}

fn fire(map: &mut MapDocument, event: UiEvent, terrain: Option<&dyn Fn(f32, f32) -> Option<f32>>) -> Vec<String> {
    let d = dispatch(event, Some(Context { map, terrain_height: terrain })).expect("Callback");
    d.result.unwrap_or_else(|e| panic!("{}", e.message)).lines
}

fn click(map: &mut MapDocument, title: &str, text: &str) -> Vec<String> {
    let (window, widget) = by_text(title, text);
    fire(map, UiEvent::Clicked { window, widget }, None)
}

/// Setzt den Wert eines Eingabe-Widgets (wie die Oberfläche) und meldet die Änderung.
fn set(map: &mut MapDocument, title: &str, text: &str, value: f64, terrain: Option<&dyn Fn(f32, f32) -> Option<f32>>) -> Vec<String> {
    let (window, i) = by_text(title, text);
    with_windows(|ws| {
        let w = ws.iter_mut().find(|w| w.id == window).unwrap();
        match &mut w.widgets[i].kind {
            WidgetKind::Number { value: v, .. } => *v = value,
            WidgetKind::Checkbox { value: v, .. } => *v = value != 0.0,
            WidgetKind::Choice { selected, .. } => *selected = value as usize,
            k => panic!("{k:?} hat keinen Wert"),
        }
    });
    // Widgets ohne onChange haben keinen Callback.
    match dispatch(UiEvent::Changed { window, widget: i }, Some(Context { map, terrain_height: terrain })) {
        Some(d) => d.result.unwrap_or_else(|e| panic!("{}", e.message)).lines,
        None => Vec::new(),
    }
}

fn label_text(title: &str, prefix: &str) -> String {
    with_windows(|ws| {
        let w = ws.iter().find(|w| w.title == title).unwrap();
        w.widgets
            .iter()
            .find_map(|x| match &x.kind {
                WidgetKind::Label { text } if text.starts_with(prefix) => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default()
    })
}

// ------------------------------------------------------------------ Skriptordner

#[test]
fn user_scripts_support_nested_folders() {
    let dir = std::env::temp_dir().join(format!("betterge-scripts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (rel, src) in [
        ("zeta.py", "# Name: Zeta\n"),
        ("alpha.py", "print(1)\n"),
        ("Map/b.py", "# Name: B\n"),
        ("Map/Felder/c.py", "# Name: C\n"),
        ("Map/notes.txt", "kein Skript"),
        ("__pycache__/x.py", ""),
        (".git/y.py", ""),
    ] {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, src).unwrap();
    }
    let scripts = scripts_in_dir(&dir);
    let mut found: Vec<(Vec<String>, String)> = scripts.iter().map(|s| (s.folder.clone(), s.name.clone())).collect();
    found.sort();
    let f = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        found,
        [
            (f(&[]), "Zeta".to_string()),
            (f(&[]), "alpha".to_string()),
            (f(&["Map"]), "B".to_string()),
            (f(&["Map", "Felder"]), "C".to_string()),
        ]
    );
    assert!(scripts.iter().all(|s| !s.is_builtin()));

    let tree = ScriptFolder::build("Nutzerskripte", scripts);
    assert_eq!(tree.len(), 4);
    assert_eq!(tree.scripts.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["alpha", "Zeta"], "ohne Groß/Klein sortiert");
    assert_eq!(tree.folders.len(), 1);
    let map = &tree.folders[0];
    assert_eq!((map.name.as_str(), map.scripts.len(), map.folders[0].name.as_str()), ("Map", 1, "Felder"));
    assert_eq!(map.folders[0].scripts[0].name, "C");
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(scripts_in_dir(&dir).is_empty(), "fehlender Ordner = leer");
}

#[test]
fn standard_scripts_are_complete_and_unique() {
    let tree = ScriptFolder::build("Standardskripte", builtin_scripts());
    let names: Vec<&str> = tree.scripts.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Array Tool",
            "Clip Distances",
            "Export i3d Mapping",
            "Place Objects on Terrain",
            "Random Rotation",
            "Rename Numbered",
        ]
    );
    let [splines] = &tree.folders[..] else { panic!("{:?}", tree.folders) };
    assert_eq!(splines.name, "Splines");
    assert_eq!(
        splines.scripts.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        [
            "Align Spline to Collision",
            "Fence and Power Line",
            "Paint by Spline",
            "Parallel Spline",
            "Place Objects along Spline",
            "River from Spline",
            "Simplify Spline",
            "Terrain Height by Spline",
        ]
    );
    assert!(splines.scripts.iter().all(|s| s.is_builtin() && !s.description.is_empty()));
    assert!(tree.scripts.iter().all(|s| s.is_builtin() && !s.description.is_empty()));
}

// ------------------------------------------------------------------ API

#[test]
fn duplicate_delete_and_ids_survive_undo() {
    let mut map = doc();
    let out = exec(
        &mut map,
        r#"import betterGE as ge
root = ge.findByName("root")
c = ge.duplicate(root)
print(c != root, ge.getName(c), ge.getParent(c), [ge.getName(x) for x in ge.getChildren(c)])
print([ge.getName(x) for x in ge.getRootNodes()])
ge.delete(ge.findByName("other"))
print(ge.isNode(c), ge.isNode(10**6), ge.getIndexPath(ge.getChildren(c)[1]))
g = ge.createTransformGroup("grp", root)
ge.setTranslation(g, 5, 0, 0)
ge.setParent(c, g)
print(ge.getParent(c) == g, ge.getTranslation(c))
"#,
    );
    assert_eq!(
        out,
        [
            "True root None ['hidden', 'clip']",
            "['root', 'root', 'other']",
            "True False 1>1",
            "True (-5.0, 0.0, 0.0)",
        ]
    );
    assert!(map.undo());
    assert!(!map.can_undo(), "ein Skriptlauf = ein Undo-Schritt");
    assert_eq!(map.roots().len(), 2);
    assert!(map.redo());
    assert_eq!(map.find_by_name("grp").map(|g| map.children(g).len()), Some(1));
}

#[test]
fn visibility_clip_distance_and_matrices() {
    let mut map = doc();
    let out = exec(
        &mut map,
        r#"import betterGE as ge
h, c, r = ge.findByName("hidden"), ge.findByName("clip"), ge.findByName("root")
print(ge.getVisibility(h), ge.getVisibility(r))
ge.setVisibility(h, True)
print(ge.getAttribute(h, "visibility"), ge.getVisibility(h))
print(ge.getClipDistance(c), ge.getClipDistance(r), ge.getCombinedClipDistance(c))
ge.setClipDistance(r, 30)
print(ge.getCombinedClipDistance(c), ge.getAttribute(r, "clipDistance"))
ge.setClipDistance(r, 1000000)
print(ge.getAttribute(r, "clipDistance"))
ge.setTranslation(r, 1, 2, 3)
ge.setRotation(r, 0, 90, 0)
m = ge.getWorldMatrix(c)
print([round(v, 3) + 0.0 for v in m[0]], [round(v, 3) + 0.0 for v in m[3]])
ge.setWorldMatrix(c, [[1, 0, 0, 10], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]])
print([round(v, 3) + 0.0 for v in ge.getWorldTranslation(c)], [round(v, 3) + 0.0 for v in ge.getRotation(c)])
print(ge.getShapeType(c), ge.getBoundingSphere(c), ge.getBoundingBox(r))
"#,
    );
    assert_eq!(
        out,
        [
            "False True",
            "None True",
            "50.0 1000000.0 (50.0, 0.0)",
            "(30.0, 0.0) 30",
            "None",
            "[0.0, 0.0, 1.0, 1.0] [0.0, 0.0, 0.0, 1.0]",
            "[10.0, 0.0, 0.0] [0.0, -90.0, 0.0]",
            "None None None",
        ]
    );
}

#[test]
fn bounding_box_and_sphere_of_meshes() {
    let mut map = doc();
    let c = cube(&mut map, "box");
    map.execute(scene::Command::SetTransform {
        node: c,
        transform: scene::Transform { translation: Vec3::new(10.0, 0.0, 0.0), rotation_deg: Vec3::ZERO, scale: Vec3::new(2.0, 1.0, 1.0) },
    })
    .unwrap();
    let out = exec(
        &mut map,
        r#"import betterGE as ge
b = ge.findByName("box")
print(ge.getShapeType(b))
x, y, z, r = ge.getBoundingSphere(b)
print(round(x, 3), round(y, 3), round(z, 3), round(r, 3))
print(ge.getBoundingBox(b))
g = ge.createTransformGroup("g")
ge.setParent(b, g)
lo, hi = ge.getBoundingBox(g)
print([round(v, 3) + 0.0 for v in lo], [round(v, 3) + 0.0 for v in hi])
"#,
    );
    assert_eq!(out[0], "mesh");
    assert_eq!(out[1], format!("10.0 0.0 0.0 {:.3}", 3f32.sqrt() / 2.0 * 2.0), "Radius mit größter Skalierung");
    assert_eq!(out[2], "((-0.5, -0.5, -0.5), (0.5, 0.5, 0.5))", "lokal zum Node: ohne eigene Skalierung");
    assert_eq!(out[3], "[9.0, -0.5, -0.5] [11.0, 0.5, 0.5]", "Teilbaum im Raum der Gruppe");
}

#[test]
fn number_widget_live_flag_reaches_the_model() {
    let mut map = doc();
    exec(&mut map, "import betterGE as ge\nw = ge.Window('Live-Test')\nw.number('a', 1)\nw.number('b', 2, live=False)\n");
    let lives = with_windows(|ws| {
        let w = ws.iter().find(|w| w.title == "Live-Test").unwrap();
        w.widgets
            .iter()
            .filter_map(|x| match x.kind {
                WidgetKind::Number { live, .. } => Some(live),
                _ => None,
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(lives, [true, false]);
}

// ------------------------------------------------------------------ Werkzeuge

#[test]
fn random_rotation_only_changes_chosen_axes_on_the_grid() {
    let mut map = doc();
    run_ok(&mut map, &builtin("Random Rotation"), None);
    const T: &str = "Random Rotation";
    let nodes = [id(&map, "root"), id(&map, "other")];
    for &n in &nodes {
        map.execute(scene::Command::SetTransform {
            node: n,
            transform: scene::Transform { translation: Vec3::ZERO, rotation_deg: Vec3::new(10.0, 0.0, 20.0), scale: Vec3::ONE },
        })
        .unwrap();
    }
    map.selection.set(nodes.to_vec());
    set(&mut map, T, "Step", 90.0, None);
    for _ in 0..5 {
        assert_eq!(click(&mut map, T, "Rotate randomly"), ["2 object(s) rotated randomly around Y"]);
        for &n in &nodes {
            let r = map.local_transform(n).rotation_deg;
            assert_eq!((r.x, r.z), (10.0, 20.0));
            assert!([0.0, 90.0, 180.0, 270.0, 360.0].contains(&r.y), "{r}");
        }
    }
    set(&mut map, T, "Y", 0.0, None);
    assert_eq!(click(&mut map, T, "Rotate randomly"), ["Please choose at least one axis."]);
}

#[test]
fn clip_distances_are_checked_and_set() {
    let mut map = doc();
    // Würfel: Bounding-Sphere-Radius √3/2 → 1,73 m × 55 = 95 → 100 m.
    for name in ["big", "ok", "hiddenShape", "lodShape", "nonRender", "minClip"] {
        cube(&mut map, name);
    }
    let set_attr = |map: &mut MapDocument, n: &str, a: &str, v: &str| {
        let node = id(map, n);
        map.execute(scene::Command::SetAttribute { node, name: a.into(), value: Some(v.into()) }).unwrap();
    };
    set_attr(&mut map, "ok", "clipDistance", "80");
    set_attr(&mut map, "hiddenShape", "visibility", "false");
    set_attr(&mut map, "nonRender", "nonRenderable", "true");
    set_attr(&mut map, "minClip", "minClipDistance", "20");
    let lod = map.insert_object(InsertKind::TransformGroup).unwrap();
    set_attr(&mut map, "transform", "lodDistance", "0 50");
    map.execute(scene::Command::MoveNode { node: id(&map, "lodShape"), new_parent: Some(lod), index: None, keep_world: true }).unwrap();
    map.clear_history();

    run_ok(&mut map, &builtin("Clip Distances"), None);
    const T: &str = "Clip Distances";
    assert_eq!(click(&mut map, T, "Check"), ["1 shape(s) with a clip distance that is too high."]);
    assert!(!map.can_undo(), "Trockenlauf ändert nichts");
    let text = with_windows(|ws| {
        ws.iter().find(|w| w.title == T).unwrap().widgets.iter().find_map(|x| match &x.kind {
            WidgetKind::TextArea { value, .. } => Some(value.clone()),
            _ => None,
        })
    })
    .unwrap();
    assert!(text.contains("CD 1000000 -> 100 'big' (2>) BB radius 0.866"), "{text}");
    click(&mut map, T, "Select found");
    assert_eq!(map.selection.nodes(), [id(&map, "big")]);

    set(&mut map, T, "Log ignored nodes", 1.0, None);
    click(&mut map, T, "Check");
    let text = with_windows(|ws| {
        ws.iter().find(|w| w.title == T).unwrap().widgets.iter().find_map(|x| match &x.kind {
            WidgetKind::TextArea { value, .. } => Some(value.clone()),
            _ => None,
        })
    })
    .unwrap();
    for (name, reason) in [("transform/lodShape", "LOD"), ("nonRender", "nonRenderable"), ("minClip", "minClipDistance"), ("root", "TransformGroup")] {
        assert!(text.contains(&format!("ignoring node '{name}'")) && text.contains(&format!("[{reason}]")), "{name}: {text}");
    }
    assert!(!text.contains("hiddenShape"), "unsichtbare Nodes werden gar nicht betrachtet");

    assert_eq!(click(&mut map, T, "Adjust"), ["1 clip distance(s) adjusted."]);
    assert_eq!(map.attr(id(&map, "big"), "clipDistance").as_deref(), Some("100"));
    assert_eq!(map.attr(id(&map, "ok"), "clipDistance").as_deref(), Some("80"));
    assert!(map.undo());
    assert_eq!(map.attr(id(&map, "big"), "clipDistance"), None);

    // Fester Wert für die Auswahl, mit und ohne Kinder
    let mut map = doc();
    map.selection.set(vec![id(&map, "root")]);
    assert_eq!(click(&mut map, T, "Set on selection"), ["Clip distance 600 m: 4 of 4 node(s) changed"]);
    for n in ["root", "hidden", "deep", "clip"] {
        assert_eq!(map.attr(id(&map, n), "clipDistance").as_deref(), Some("600"), "{n}");
    }
    assert_eq!(map.undo_label(), Some(T));
    assert!(map.undo());
    set(&mut map, T, "Also for all children", 0.0, None);
    set(&mut map, T, "Clip distance (m)", 250.0, None);
    assert_eq!(click(&mut map, T, "Set on selection"), ["Clip distance 250 m: 1 of 1 node(s) changed"]);
    assert_eq!(map.attr(id(&map, "root"), "clipDistance").as_deref(), Some("250"));
    assert_eq!(map.attr(id(&map, "clip"), "clipDistance").as_deref(), Some("50"));
    set(&mut map, T, "Clip distance (m)", 1_000_000.0, None);
    click(&mut map, T, "Set on selection");
    assert_eq!(map.attr(id(&map, "root"), "clipDistance"), None, "Standard entfernt das Attribut");
}

/// Höhe 0,5·x (nur |x|, |z| ≤ 100).
fn slope(x: f32, z: f32) -> Option<f32> {
    (x.abs() <= 100.0 && z.abs() <= 100.0).then_some(0.5 * x)
}

fn copies(map: &MapDocument, name: &str) -> Vec<NodeId> {
    map.nodes().iter().copied().filter(|&n| map.name(n) == name).collect()
}

#[test]
fn many_copies_are_one_edit() {
    let mut map = doc();
    let before = map.document().write();
    let out = exec(
        &mut map,
        r#"import betterGE as ge
root = ge.findByName("root")
at = lambda x: [[1, 0, 0, x], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]
copies = ge.duplicateTo(root, [at(5), at(6), at(7)])
print([ge.getWorldMatrix(c)[0][3] for c in copies], [ge.getName(x) for x in ge.getRootNodes()])
print(len({ge.getIndexPath(c) for c in copies}), ge.getRootNodes()[1:4] == copies)
ge.setWorldMatrices(copies, [at(1), at(2), at(3)])
inside = ge.duplicateTo(ge.getChildren(root)[0], [at(9)], copies[0])
print([ge.getWorldMatrix(c)[0][3] for c in copies + inside], ge.getParent(inside[0]) == copies[0])
ge.delete(copies)
print([ge.isNode(c) for c in copies])
"#,
    );
    assert_eq!(out[1], "3 True", "{out:?}");
    assert_eq!(out[2], "[1.0, 2.0, 3.0, 9.0] True", "{out:?}");
    assert_eq!(out[3], "[False, False, False]", "{out:?}");
    assert!(out[0].starts_with("[5.0, 6.0, 7.0] ['root', 'root', 'root', 'root'"), "{out:?}");
    assert_eq!(map.document().write(), before);
}

#[test]
fn array_tool_works_like_blenders_array_modifier() {
    let mut map = doc();
    let src = cube(&mut map, "pole");
    map.selection.set(vec![src]);
    const T: &str = "Array Tool";
    let terrain: Option<&dyn Fn(f32, f32) -> Option<f32>> = Some(&slope);
    run_ok(&mut map, &builtin("Array Tool"), terrain);

    // Standard wie Blender: relativer Versatz X = 1 Objektgröße, hier 5 Stück inkl. Original.
    let xs = |map: &MapDocument| copies(map, "pole").iter().map(|&n| world_pos(map, n).x.round() as i32).collect::<Vec<_>>();
    assert_eq!(xs(&map), [0, 1, 2, 3, 4]);
    assert_eq!(label_text(T, "Preview"), "Preview: 4 copies");
    assert_eq!(map.selection.nodes(), [src], "Quelle bleibt ausgewählt");

    // Live-Vorschau: Änderungen ersetzen die Vorschau.
    set(&mut map, T, "Count (with original)", 3.0, terrain);
    assert_eq!(xs(&map), [0, 1, 2]);
    set(&mut map, T, "Constant offset (m)", 1.0, terrain);
    set(&mut map, T, "Z", 2.0, terrain); // erstes „Z“ = konstanter Versatz
    let p = copies(&map, "pole").iter().map(|&n| world_pos(&map, n)).collect::<Vec<_>>();
    assert!((p[2] - Vec3::new(2.0, 0.0, 4.0)).length() < 1e-4, "{p:?}");

    // Länge einpassen: Schritt √5 m, 10 m Länge → 4 Schritte + Original.
    set(&mut map, T, "Mode", 1.0, terrain);
    set(&mut map, T, "Length (m)", 10.0, terrain);
    assert_eq!(copies(&map, "pole").len(), 5);
    set(&mut map, T, "Mode", 0.0, terrain);

    // Rotation pro Schritt: 4 × 90° um Y mit 2 m konstantem Versatz in X → Quadrat, die Kopien drehen mit.
    set(&mut map, T, "Relative offset (× object size)", 0.0, terrain);
    set(&mut map, T, "Z", 0.0, terrain);
    set(&mut map, T, "X", 2.0, terrain);
    set(&mut map, T, "Y °", 90.0, terrain);
    set(&mut map, T, "Count (with original)", 4.0, terrain);
    let nodes = copies(&map, "pole");
    let p: Vec<Vec3> = nodes.iter().map(|&n| world_pos(&map, n)).collect();
    let want = [Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, -2.0), Vec3::new(0.0, 0.0, -2.0)];
    for (a, b) in p.iter().zip(want) {
        assert!((*a - b).length() < 1e-3, "{p:?}");
    }
    assert!((map.local_transform(nodes[3]).rotation_deg.y.abs() - 90.0).abs() < 1e-3);

    // Auf Terrain setzen.
    set(&mut map, T, "Place on terrain", 1.0, terrain);
    for &n in &copies(&map, "pole")[1..] {
        let w = world_pos(&map, n);
        assert!((w.y - 0.5 * w.x).abs() < 1e-4, "{w}");
    }
    assert_eq!(world_pos(&map, src), Vec3::ZERO, "Original bleibt");

    // Gruppe.
    set(&mut map, T, "Collect in a group", 1.0, terrain);
    let group = id(&map, "pole_array");
    assert_eq!(map.children(group).len(), 3);
    assert_eq!(copies(&map, "pole").len(), 4);

    // Undo eines Vorschauschritts und danach eine Änderung: keine verwaisten Kopien.
    assert!(map.undo());
    assert!(map.find_by_name("pole_array").is_none());
    assert_eq!(copies(&map, "pole").len(), 4);
    set(&mut map, T, "Count (with original)", 2.0, terrain);
    assert_eq!(copies(&map, "pole").len(), 2);

    // Live-Ziehen: die vorhandenen Kopien wandern mit (keine neuen Nodes), das ganze Ziehen ist ein Undo-Schritt.
    let before: Vec<NodeId> = copies(&map, "pole");
    let at_rest = world_pos(&map, before[1]);
    let (window, x) = by_text(T, "X");
    for v in [3.0, 4.0, 5.0] {
        with_windows(|ws| {
            let w = ws.iter_mut().find(|w| w.id == window).unwrap();
            if let WidgetKind::Number { value, .. } = &mut w.widgets[x].kind {
                *value = v;
            }
        });
        fire(&mut map, UiEvent::Dragging { window, widget: x }, terrain);
        assert_eq!(copies(&map, "pole"), before, "beim Ziehen nur verschieben");
        assert!((world_pos(&map, before[1]).x - v as f32).abs() < 1e-4, "Vorschau folgt dem Ziehen");
    }
    assert!(dispatch(UiEvent::DragEnd, Some(Context { map: &mut map, terrain_height: terrain })).is_none());
    assert_eq!(map.undo_label(), Some(T));
    assert!(map.undo());
    assert!((world_pos(&map, before[1]) - at_rest).length() < 1e-4, "ein Undo nimmt das ganze Ziehen zurück");
    assert!(map.redo());

    // Anwenden behält die Kopien; das Fenster bleibt offen und wartet auf eine neue Quelle.
    assert_eq!(click(&mut map, T, "Apply"), ["Array applied: 1 copies"]);
    assert!(is_open(T));
    assert_eq!(label_text(T, "Source"), "Source: –");
    set(&mut map, T, "Count (with original)", 3.0, terrain);
    assert_eq!(copies(&map, "pole").len(), 2, "ohne Quelle entsteht nichts");
    map.selection.set(vec![src]);
    click(&mut map, T, "Use selection");
    assert_eq!(copies(&map, "pole").len(), 4, "neues Array neben dem angewendeten");

    // Schließen und das X entfernen eine nicht angewendete Vorschau (gleicher Test: Fensterzustand ist prozessweit).
    click(&mut map, T, "Close");
    assert!(!is_open(T));
    assert_eq!(copies(&map, "pole").len(), 2);
    run_ok(&mut map, &builtin("Array Tool"), terrain);
    assert_eq!(copies(&map, "pole").len(), 6);
    let (window, _) = by_text(T, "Apply");
    fire(&mut map, UiEvent::Closed { window }, terrain);
    assert_eq!(copies(&map, "pole").len(), 2);
}

// ------------------------------------------------------------------ Modell-Import

#[test]
fn import_model_places_a_glb_and_can_be_undone() {
    let mut map = doc();
    let glb = concat!(env!("CARGO_MANIFEST_DIR"), "/../model_import/tests/data/scene.glb").replace('\\', "/");
    let lines = exec(
        &mut map,
        &format!(
            "import betterGE as ge\nnew = ge.importModel('{glb}', position=(10, 20, 30), scale=0.5, textures=False)\nprint(len(new), ge.getSelected() == new, len(ge.getChildren(new[0])))"
        ),
    );
    assert_eq!(lines, ["1 True 2"]);
    assert!(map.mesh(id(&map, "body")).is_some());
    assert!(map.undo());
    assert!(map.find_by_name("body").is_none());
}

#[test]
fn installed_default_scripts_replace_embedded_ones() {
    assert_eq!(standard_scripts(None), builtin_scripts());
    let dir = std::env::temp_dir().join(format!("bettereditor-standard-scripts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("array_tool.py"), "# Name: Array Tool\nprint('installed')\n").unwrap();
    std::fs::write(dir.join("extra.py"), "# Name: Extra\n").unwrap();
    let scripts = standard_scripts(Some(&dir));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(scripts.len(), builtin_scripts().len() + 1);
    let array: Vec<_> = scripts.iter().filter(|s| s.name == "Array Tool").collect();
    assert!(array.len() == 1 && array[0].source.contains("installed"));
    assert!(scripts.iter().all(Script::is_builtin), "im Editor schreibgeschützt");
}
