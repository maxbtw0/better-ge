//! Mitgelieferte Werkzeuge entlang von Splines und die kleineren Skripte: Ergebnis im Dokument, Randfälle und Undo.
//! Der Fensterzustand ist prozessweit: jedes Fenster wird nur in einem Test geöffnet.

use std::path::PathBuf;

use scene::glam::{Mat4, Vec3};
use scene::{MapDocument, NodeId, OpenOptions, PathConfig};
use scripting::ui::{dispatch, with_windows, UiEvent, WidgetKind};
use scripting::{builtin_scripts, run, Context, Script};
use terrain::{Gdm, GdmHeader, Grid, Grle};

const TERRAIN: &str = r#"<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="data/dem.png"/><File fileId="2" filename="data/infoLayer_farmlands.png"/>
    <File fileId="5" filename="data/densityMap_fruits.png"/><File fileId="6" filename="data/densityMap_ground.png"/>
    <File fileId="10" filename="data/grass_weight.png"/><File fileId="11" filename="data/sand_weight.png"/><File fileId="12" filename="data/mud_weight.png"/>
  </Files>
  <Materials/>
  <Scene>
    <TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1">
      <Layers>
        <Layer name="grass" weightMapId="10"/><Layer name="sand" weightMapId="11"/><Layer name="mud" weightMapId="12"/>
        <InfoLayer name="plants" fileId="2" numChannels="8"><Group name="Kind" firstChannel="0" numChannels="3"><Option value="1" name="Wiese"/><Option value="2" name="Wald"/></Group></InfoLayer>
        <DetailLayer name="terrainDetail" densityMapId="6" numDensityMapChannels="8"><Group name="GroundType" firstChannel="0" numChannels="4"/></DetailLayer>
        <FoliageSystem cellSize="8">
          <FoliageMultiLayer densityMapId="5" numChannels="6" numTypeIndexChannels="2"><FoliageType name="meadow"/><FoliageType name="fern"/><FoliageType name="bush"/></FoliageMultiLayer>
        </FoliageSystem>
      </Layers>
    </TerrainTransformGroup>
    <TransformGroup name="parent" translation="5 3 -2" rotation="0 90 0" scale="2 2 2" nodeId="2"/>
  </Scene>
</i3D>"#;

type Height<'a> = Option<&'a dyn Fn(f32, f32) -> Option<f32>>;

/// 64 × 64 m, flach auf Höhe 0.
fn terrain_map(name: &str) -> (PathBuf, MapDocument) {
    let dir = std::env::temp_dir().join(format!("betterge-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("t.i3d"), TERRAIN).unwrap();
    terrain::png_io::save_heightmap(dir.join("data/dem.png"), &Grid::new(65, 65)).unwrap();
    std::fs::write(dir.join("data/infoLayer_farmlands.grle"), Grle::new(256, 256).encode().unwrap()).unwrap();
    for (file, channels) in [("fruits", 6), ("ground", 8)] {
        std::fs::write(dir.join(format!("data/densityMap_{file}.gdm")), Gdm::new(GdmHeader::new_fs25(256, channels, vec![], 0).unwrap()).encode()).unwrap();
    }
    let opts = OpenOptions { paths: PathConfig::with_data_dir("C:/nonexistent/data"), load_shapes: false };
    let mut map = MapDocument::open_with(dir.join("t.i3d"), opts).unwrap();
    let weights = [Some(Grid::filled(64, 64, 255u8)), Some(Grid::new(64, 64)), Some(Grid::new(64, 64))];
    map.attach_terrain_weights(terrain::weights::pack_weights(&weights).unwrap());
    (dir, map)
}

fn doc() -> MapDocument {
    let xml = r#"<i3D name="t" version="1.6"><Files/><Materials/><Scene><TransformGroup name="parent" translation="5 3 -2" rotation="0 90 0" scale="2 2 2" nodeId="1"/></Scene></i3D>"#;
    MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), None, PathConfig::default())
}

/// Höhe 0,5 · x, außerhalb von ±100 m nichts.
fn hill(x: f32, z: f32) -> Option<f32> {
    (x.abs() <= 100.0 && z.abs() <= 100.0).then_some(0.5 * x)
}

const HILL: Height = Some(&hill);

fn exec(map: &mut MapDocument, src: &str) {
    let script = Script::from_source(format!("import betterGE as ge\nimport betterGE_tools as tools\n{src}"), "test", None);
    run(&script, Context { map, terrain_height: None }).unwrap_or_else(|e| panic!("{}", e.message));
}

/// Vorbereitung ohne Undo-Verlauf.
fn setup(map: &mut MapDocument, src: &str) {
    exec(map, src);
    map.clear_history();
}

fn open(map: &mut MapDocument, name: &str, height: Height) {
    let script = builtin_scripts().into_iter().find(|s| s.name == name).unwrap_or_else(|| panic!("Standardskript {name:?} fehlt"));
    run(&script, Context { map, terrain_height: height }).unwrap_or_else(|e| panic!("{}", e.message));
}

fn find(title: &str, text: &str, nth: usize) -> (u64, usize) {
    with_windows(|ws| {
        let w = ws.iter().find(|w| w.title == title).unwrap_or_else(|| panic!("Fenster {title:?} fehlt"));
        let hit = |k: &WidgetKind| match k {
            WidgetKind::Button { text: t, .. }
            | WidgetKind::Checkbox { text: t, .. }
            | WidgetKind::Number { text: t, .. }
            | WidgetKind::TextField { text: t, .. }
            | WidgetKind::Choice { text: t, .. } => t == text,
            _ => false,
        };
        let mut found = w.widgets.iter().enumerate().filter(|x| hit(&x.1.kind));
        (w.id, found.nth(nth).unwrap_or_else(|| panic!("{text:?} fehlt in {title:?}")).0)
    })
}

fn fire(map: &mut MapDocument, event: UiEvent, height: Height) -> Vec<String> {
    match dispatch(event, Some(Context { map, terrain_height: height })) {
        Some(d) => d.result.unwrap_or_else(|e| panic!("{}", e.message)).lines,
        None => Vec::new(),
    }
}

fn click(map: &mut MapDocument, title: &str, text: &str, nth: usize, height: Height) -> Vec<String> {
    let (window, widget) = find(title, text, nth);
    fire(map, UiEvent::Clicked { window, widget }, height)
}

/// Wert der `nth` Eingabe mit dieser Beschriftung wie über die Oberfläche setzen.
fn set_nth(map: &mut MapDocument, title: &str, text: &str, nth: usize, value: f64, height: Height) {
    let (window, i) = find(title, text, nth);
    with_windows(|ws| {
        let w = &mut ws.iter_mut().find(|w| w.id == window).unwrap().widgets[i];
        assert!(w.enabled, "{text} ist ausgegraut");
        match &mut w.kind {
            WidgetKind::Number { value: v, .. } => *v = value,
            WidgetKind::Checkbox { value: v, .. } => *v = value != 0.0,
            WidgetKind::Choice { selected, options, .. } => {
                assert!((value as usize) < options.len(), "{text}: {options:?}");
                *selected = value as usize;
            }
            k => panic!("{k:?} hat keine Zahl"),
        }
    });
    fire(map, UiEvent::Changed { window, widget: i }, height);
}

fn set(map: &mut MapDocument, title: &str, text: &str, value: f64, height: Height) {
    set_nth(map, title, text, 0, value, height);
}

fn type_text(map: &mut MapDocument, title: &str, text: &str, value: &str) {
    let (window, i) = find(title, text, 0);
    with_windows(|ws| {
        let w = &mut ws.iter_mut().find(|w| w.id == window).unwrap().widgets[i];
        let WidgetKind::TextField { value: v, .. } = &mut w.kind else { panic!("{text} ist kein Textfeld") };
        *v = value.into();
    });
    fire(map, UiEvent::Changed { window, widget: i }, None);
}

/// Statuszeile: letztes Label des Fensters.
fn status(title: &str) -> String {
    with_windows(|ws| {
        let w = ws.iter().find(|w| w.title == title).unwrap();
        w.widgets.iter().rev().find_map(|x| if let WidgetKind::Label { text } = &x.kind { Some(text.clone()) } else { None }).unwrap()
    })
}

fn enabled(title: &str, text: &str) -> bool {
    let (window, i) = find(title, text, 0);
    with_windows(|ws| ws.iter().find(|w| w.id == window).unwrap().widgets[i].enabled)
}

fn id(map: &MapDocument, name: &str) -> NodeId {
    map.find_by_name(name).unwrap_or_else(|| panic!("{name} fehlt"))
}

fn select(map: &mut MapDocument, names: &[&str]) {
    let nodes: Vec<_> = names.iter().map(|n| id(map, n)).collect();
    map.selection.set(nodes);
}

/// Weltmatrizen der Kinder einer Gruppe.
fn children(map: &MapDocument, group: &str) -> Vec<Mat4> {
    map.find_by_name(group).map(|g| map.children(g).into_iter().map(|n| map.world_matrix(n).unwrap()).collect()).unwrap_or_default()
}

fn at(m: &Mat4) -> Vec3 {
    m.w_axis.truncate()
}

fn close(a: Vec3, b: Vec3) -> bool {
    a.distance(b) < 2e-2
}

fn number_of_nodes(map: &MapDocument) -> usize {
    map.nodes().len()
}

// ------------------------------------------------------------------ Vorschau-Werkzeuge

#[test]
fn objects_are_placed_along_splines() {
    const T: &str = "Objekte entlang Spline";
    let mut map = doc();
    setup(&mut map, "
p = ge.findByName('parent')
ge.createSpline([(0, 7, 0), (90, 7, 0)], 'weg', p, linear=True)
ge.createSpline([(0, 0, 50), (20, 0, 50), (20, 0, 70), (0, 0, 70)], 'ring', closed=True, linear=True)
ge.createSpline([(90, 0, 0), (120, 0, 0)], 'hinaus', linear=True)
box = ge.createObject('cube', 'box', p, (0, 0, -20)); ge.setScale(box, 0.5, 0.5, 2)
ge.createObject('cube', 'kugel', None, (0, 0, -30))");
    let start = map.document().write();
    let nodes = number_of_nodes(&map);

    open(&mut map, "Place Objects along Spline", HILL);
    assert_eq!(status(T), "Splines und Objekte auswählen und „Aus Auswahl“ klicken");
    select(&mut map, &["weg"]);
    click(&mut map, T, "Aus Auswahl", 0, HILL);
    select(&mut map, &["box"]);
    click(&mut map, T, "Aus Auswahl", 1, HILL);

    // Standard: alle 10 m, Z in Laufrichtung, auf dem Terrain, eigene Größe (Welt: 1 × 1 × 4)
    let placed = children(&map, "weg_objects");
    assert_eq!(placed.len(), 10);
    for (i, m) in placed.iter().enumerate() {
        let x = i as f32 * 10.0;
        assert!(close(at(m), Vec3::new(x, x * 0.5, 0.0)), "{i}: {m}");
        assert!(close(m.z_axis.truncate(), Vec3::X * 4.0) && close(m.y_axis.truncate(), Vec3::Y), "{i}: {m}");
    }
    assert_eq!(map.parent(id(&map, "weg_objects")), Some(id(&map, "parent")), "gleichmäßig skaliertes Elternteil bleibt");
    assert_eq!(map.selection.nodes(), [id(&map, "box")]);

    // Reine Lageänderung verschiebt nur; ein Schritt je Änderung
    let same = map.children(id(&map, "weg_objects"));
    set(&mut map, T, "Seitenversatz (m)", 3.0, HILL);
    assert_eq!(map.children(id(&map, "weg_objects")), same);
    assert!(close(at(&children(&map, "weg_objects")[1]), Vec3::new(10.0, 5.0, 3.0)), "rechts von +X ist +Z");
    assert!(map.undo());
    assert!(close(at(&children(&map, "weg_objects")[1]), Vec3::new(10.0, 5.0, 0.0)));
    assert!(map.redo());

    // Beide Seiten, links umgedreht
    set(&mut map, T, "Reihen", 1.0, HILL);
    let both = children(&map, "weg_objects");
    assert_eq!(both.len(), 20);
    assert!(close(at(&both[10]), Vec3::new(0.0, 0.0, -3.0)) && close(both[10].z_axis.truncate(), Vec3::X * -4.0), "{}", both[10]);
    set(&mut map, T, "Reihen", 2.0, HILL);
    let zigzag = children(&map, "weg_objects");
    assert_eq!(zigzag.iter().map(|m| at(m).z.round() as i32).take(4).collect::<Vec<_>>(), [3, -3, 3, -3]);
    set(&mut map, T, "Reihen", 0.0, HILL);
    set(&mut map, T, "Seitenversatz (m)", 0.0, HILL);

    // Anzahl, Spline-Höhe und Restlänge
    set(&mut map, T, "Höhe", 1.0, HILL);
    set(&mut map, T, "Modus", 1.0, HILL);
    assert!(!enabled(T, "Abstand (m)") && enabled(T, "Anzahl je Reihe"));
    set(&mut map, T, "Anzahl je Reihe", 4.0, HILL);
    let x = |map: &MapDocument, g: &str| children(map, g).iter().map(|m| at(m).x.round() as i32).collect::<Vec<_>>();
    assert_eq!(x(&map, "weg_objects"), [0, 30, 60, 90]);
    assert!((at(&children(&map, "weg_objects")[2]).y - 7.0).abs() < 1e-3);
    set(&mut map, T, "Modus", 0.0, HILL);
    set(&mut map, T, "Abstand (m)", 40.0, HILL);
    assert_eq!(x(&map, "weg_objects"), [0, 40, 80]);
    set(&mut map, T, "Abstand anpassen, damit er genau aufgeht", 1.0, HILL);
    assert_eq!(x(&map, "weg_objects"), [0, 45, 90]);
    set(&mut map, T, "Abstand anpassen, damit er genau aufgeht", 0.0, HILL);

    // Objekt an Objekt: 4 m lang + 1 m Lücke, der Pivot sitzt in der Mitte
    set(&mut map, T, "Modus", 2.0, HILL);
    set(&mut map, T, "Abstand (m)", 1.0, HILL);
    assert_eq!(x(&map, "weg_objects")[..3], [2, 7, 12]);
    assert_eq!(x(&map, "weg_objects").len(), 18);
    set(&mut map, T, "Modus", 0.0, HILL);
    set(&mut map, T, "Abstand (m)", 10.0, HILL);

    // Zufall: gleicher Startwert = gleiches Ergebnis
    for (name, v) in [("Abstand (%)", 50.0), ("Versatz (± m)", 2.0), ("Drehung (± °)", 180.0), ("Größe von", 0.5), ("bis", 2.0)] {
        set(&mut map, T, name, v, HILL);
    }
    let random = children(&map, "weg_objects");
    assert!(random.iter().any(|m| at(m).z.abs() > 0.2) && random.iter().all(|m| at(m).z.abs() <= 2.0));
    assert!(random.iter().all(|m| (0.499..=2.001).contains(&m.y_axis.truncate().length())));
    set(&mut map, T, "Startwert", 2.0, HILL);
    assert_ne!(children(&map, "weg_objects"), random);
    set(&mut map, T, "Startwert", 1.0, HILL);
    assert_eq!(children(&map, "weg_objects"), random);
    for (name, v) in [("Abstand (%)", 0.0), ("Versatz (± m)", 0.0), ("Drehung (± °)", 0.0), ("Größe von", 1.0), ("bis", 1.0), ("Höhe", 0.0)] {
        set(&mut map, T, name, v, HILL);
    }

    // Geschlossen: kein doppeltes Objekt am Anfang; außerhalb des Terrains nichts; zwei Quellen abwechselnd
    select(&mut map, &["ring", "hinaus"]);
    click(&mut map, T, "Aus Auswahl", 0, HILL);
    assert_eq!(children(&map, "ring_objects").len(), 8);
    assert_eq!(x(&map, "hinaus_objects"), [90, 100]);
    assert!(status(T).ends_with("an 2 Spline(s), 2 außerhalb des Terrains ausgelassen"), "{}", status(T));
    assert!(map.find_by_name("weg_objects").is_none(), "alte Vorschau ist weg");
    select(&mut map, &["kugel", "box"]);
    click(&mut map, T, "Aus Auswahl", 1, HILL);
    let kinds = map.children(id(&map, "ring_objects")).iter().map(|&n| map.name(n)).collect::<Vec<_>>();
    assert_eq!(kinds.iter().filter(|n| *n == "kugel").count(), 4, "{kinds:?}");

    // Anwenden behält das Ergebnis, danach baut das Fenster nichts mehr um
    assert_eq!(click(&mut map, T, "Anwenden", 0, HILL), ["10 Objekt(e) angelegt."]);
    let done = number_of_nodes(&map);
    set(&mut map, T, "Abstand (m)", 5.0, HILL);
    assert_eq!(number_of_nodes(&map), done);

    // Ohne Live-Vorschau ist ein ganzer Durchgang ein Undo-Schritt
    while map.undo() {}
    assert_eq!(map.document().write(), start);
    map.clear_history();
    set(&mut map, T, "Live-Vorschau", 0.0, HILL);
    select(&mut map, &["weg", "box"]);
    click(&mut map, T, "Aus Auswahl", 0, HILL);
    click(&mut map, T, "Aus Auswahl", 1, HILL);
    set(&mut map, T, "Abstand (m)", 30.0, HILL);
    assert_eq!(number_of_nodes(&map), nodes);
    assert_eq!(click(&mut map, T, "Anwenden", 0, HILL), ["4 Objekt(e) angelegt."]);
    assert!(map.undo() && !map.can_undo());
    assert_eq!(map.document().write(), start);

    // Schließen verwirft die Vorschau
    set(&mut map, T, "Live-Vorschau", 1.0, HILL);
    click(&mut map, T, "Aus Auswahl", 0, HILL);
    select(&mut map, &["weg", "box"]);
    click(&mut map, T, "Aus Auswahl", 0, HILL);
    click(&mut map, T, "Aus Auswahl", 1, HILL);
    assert!(number_of_nodes(&map) > nodes);
    click(&mut map, T, "Schließen", 0, HILL);
    assert_eq!(map.document().write(), start);
}

#[test]
fn fences_span_from_post_to_post() {
    const T: &str = "Zaun und Stromleitung";
    let mut map = doc();
    setup(&mut map, "
p = ge.findByName('parent')
ge.createSpline([(0, 0, 0), (10, 0, 0), (10, 0, 10)], 'zaun', p, linear=True)
ge.createSpline([(-20, 0, 0), (-10, 0, 0), (-10, 0, 10), (-20, 0, 10)], 'ring', linear=True, closed=True)
post = ge.createTransformGroup('post', p); ge.setTranslation(post, 40, 0, 0)
ge.setParent(ge.createObject('cube', 'holz', None, (0, 0, 0)), post, False)
for name, y, z in (('oben', 1.5, 0.1), ('unten', 0.5, 0.1)):
    a = ge.createTransformGroup(name, post); ge.setTranslation(a, 0, y, z)
draht = ge.createObject('cube', 'draht', None, (0, 0, -30)); ge.setScale(draht, 0.1, 0.1, 5)");
    let start = map.document().write();
    select(&mut map, &["post", "draht", "zaun"]);
    open(&mut map, "Fence and Power Line", HILL);
    assert_eq!(status(T), "Vorschau: 8 Pfosten, 14 Feld(er)", "20 m, 3 m Abstand auf 2,86 m angepasst, zwei Drähte");

    // Jeder Draht reicht genau von Befestigung zu Befestigung
    let ends = |map: &MapDocument| {
        let mut out: Vec<(Vec3, Vec3)> = children(map, "fields").iter().map(|m| (m.transform_point3(Vec3::Z * -0.5), m.transform_point3(Vec3::Z * 0.5))).collect();
        out.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
        out
    };
    let mounts = |map: &MapDocument, name: &str| -> Vec<Vec3> {
        let posts = map.children(id(map, "posts"));
        posts.iter().map(|&p| map.children(p).into_iter().find(|&c| map.name(c) == name).map(|c| at(&map.world_matrix(c).unwrap())).unwrap()).collect()
    };
    let check = |map: &MapDocument, spans: usize| {
        let (top, low, ends) = (mounts(map, "oben"), mounts(map, "unten"), ends(map));
        assert_eq!(ends.len(), spans * 2);
        for chain in [&top, &low] {
            for i in 0..spans {
                let (a, b) = (chain[i], chain[(i + 1) % chain.len()]);
                assert!(ends.iter().any(|e| close(e.0, a) && close(e.1, b)), "Lücke zwischen {a} und {b}: {ends:?}");
            }
        }
    };
    check(&map, 7);
    let posts = children(&map, "posts");
    assert!(posts.iter().all(|m| (at(m).y - 0.5 * at(m).x).abs() < 1e-3 && close(m.y_axis.truncate(), Vec3::Y * 2.0)), "aufrecht, auf dem Terrain");
    assert!(close(at(&posts[0]), Vec3::ZERO) && close(at(&posts[7]), Vec3::new(10.0, 5.0, 10.0)));

    // Pfosten genau auf die Ecke, dort in Winkelhalbierende
    set(&mut map, T, "Pfosten auf jeden Spline-Punkt", 1.0, HILL);
    let corner = children(&map, "posts").into_iter().find(|m| close(at(m), Vec3::new(10.0, 5.0, 0.0))).expect("Pfosten auf der Ecke");
    assert!(close(corner.z_axis.truncate().normalize(), Vec3::new(1.0, 0.0, 1.0).normalize()), "{corner}");
    set(&mut map, T, "Pfosten neigen (± °)", 10.0, HILL);
    check(&map, 6);
    set(&mut map, T, "Pfosten neigen (± °)", 0.0, HILL);

    // Fester Abstand: das letzte Feld ist kürzer und reicht trotzdem bis zum Ende
    set(&mut map, T, "Pfosten auf jeden Spline-Punkt", 0.0, HILL);
    set(&mut map, T, "Abstand anpassen, damit er genau aufgeht", 0.0, HILL);
    assert_eq!(status(T), "Vorschau: 8 Pfosten, 14 Feld(er)");
    assert!(close(at(&children(&map, "posts")[1]), Vec3::new(3.0, 1.5, 0.0)));
    check(&map, 7);

    // Stufen: Felder waagerecht
    set(&mut map, T, "Am Hang", 1.0, HILL);
    assert!(ends(&map).iter().all(|e| (e.0.y - e.1.y).abs() < 1e-3));
    set(&mut map, T, "Am Hang", 0.0, HILL);

    // Feste Höhe: nur ein Draht je Feld
    set(&mut map, T, "Befestigung", 1.0, HILL);
    set(&mut map, T, "Höhe am Pfosten (m)", 4.0, HILL);
    assert_eq!(status(T), "Vorschau: 8 Pfosten, 7 Feld(er)");
    assert!(ends(&map).iter().all(|e| (e.0.y - 0.5 * e.0.x - 4.0).abs() < 1e-2), "{:?}", ends(&map));
    set(&mut map, T, "Befestigung", 0.0, HILL);

    // Geschlossen: das letzte Feld führt zum ersten Pfosten
    select(&mut map, &["ring"]);
    set(&mut map, T, "Abstand anpassen, damit er genau aufgeht", 1.0, HILL);
    click(&mut map, T, "Aus Auswahl", 0, HILL);
    assert_eq!(status(T), "Vorschau: 13 Pfosten, 26 Feld(er)");
    check(&map, 13);

    assert_eq!(click(&mut map, T, "Anwenden", 0, HILL), ["13 Pfosten und 26 Feld(er) angelegt."]);
    while map.undo() {}
    assert_eq!(map.document().write(), start);
}

#[test]
fn parallel_splines_follow_their_source() {
    const T: &str = "Paralleler Spline";
    let mut map = doc();
    setup(&mut map, "
p = ge.findByName('parent')
ge.createSpline([(0, 2, 0), (20, 2, 0), (20, 2, 20)], 'ecke', p, linear=True)
ge.createSpline([(0, 0, 40), (10, 0, 40), (10, 0, 50), (0, 0, 50)], 'ring', closed=True, linear=True)");
    let start = map.document().write();
    select(&mut map, &["ecke"]);
    open(&mut map, "Parallel Spline", HILL);
    let points = |map: &MapDocument, name: &str| -> Vec<Vec3> {
        let n = id(map, name);
        let m = map.world_matrix(n).unwrap();
        map.spline(n).unwrap().points.iter().map(|&p| m.transform_point3(p.into())).collect()
    };
    let same = |a: Vec<Vec3>, b: &[[f32; 3]]| assert!(a.len() == b.len() && a.iter().zip(b).all(|(a, b)| close(*a, (*b).into())), "{a:?} statt {b:?}");
    same(points(&map, "ecke_right"), &[[0.0, 2.0, 3.0], [17.0, 2.0, 3.0], [17.0, 2.0, 20.0]]);
    let node = id(&map, "ecke_right");
    set(&mut map, T, "Abstand (m)", 1.0, HILL);
    assert_eq!(id(&map, "ecke_right"), node, "nur verschoben");
    set(&mut map, T, "Seite", 2.0, HILL);
    set(&mut map, T, "Laufrichtung", 2.0, HILL);
    same(points(&map, "ecke_left"), &[[21.0, 2.0, 20.0], [21.0, 2.0, -1.0], [0.0, 2.0, -1.0]]);
    set(&mut map, T, "Höhe", 1.0, HILL);
    set(&mut map, T, "Höhenversatz (m)", 0.5, HILL);
    same(points(&map, "ecke_right"), &[[0.0, 0.5, 1.0], [19.0, 10.0, 1.0], [19.0, 10.0, 20.0]]);
    set(&mut map, T, "Anzahl je Seite", 2.0, HILL);
    assert_eq!(status(T), "Vorschau: 4 Spline(s)");
    assert!(map.find_by_name("ecke_left2").is_some());
    set(&mut map, T, "Anzahl je Seite", 1.0, HILL);
    set(&mut map, T, "Abstand (m)", 6.0, HILL);
    select(&mut map, &["ring"]);
    click(&mut map, T, "Aus Auswahl", 0, HILL);
    assert_eq!(status(T), "Vorschau: 1 Spline(s), 1 ohne Platz bei diesem Abstand");
    assert!(map.spline(id(&map, "ring_left")).unwrap().is_closed());
    assert_eq!(click(&mut map, T, "Anwenden", 0, HILL), ["1 Spline(s) angelegt."]);
    while map.undo() {}
    assert_eq!(map.document().write(), start);
}

// ------------------------------------------------------------------ Gelände, Textur, Foliage

/// Höhe des Geländepunkts an Welt-x/z.
fn height(map: &MapDocument, x: i32, z: i32) -> f32 {
    map.terrain_height_at(x as f32, z as f32).unwrap()
}

#[test]
fn terrain_follows_the_spline_and_fades_out() {
    const T: &str = "Gelände an Spline";
    let (dir, mut map) = terrain_map("height");
    setup(&mut map, "
p = ge.findByName('parent')
ge.createSpline([(-20, 10, 0), (20, 14, 0)], 'weg', p, linear=True)
ge.createSpline([(0, 9, 20), (0.2, 9, 20)], 'kurz', linear=True)
ge.createSpline([(500, 9, 20), (600, 9, 20)], 'fern', linear=True)");
    open(&mut map, "Terrain Height by Spline", None);
    map.selection.clear();
    assert_eq!(click(&mut map, T, "Anpassen", 0, None), ["Keine Spline ausgewählt."]);
    select(&mut map, &["fern"]);
    assert_eq!(click(&mut map, T, "Anpassen", 0, None), ["1 Spline(s) liegen außerhalb des Terrains und werden übergangen."]);
    assert!(!map.can_undo());

    select(&mut map, &["weg", "fern"]);
    set(&mut map, T, "Höhenversatz (m)", -1.0, None);
    click(&mut map, T, "Anpassen", 0, None);
    for x in -20..=20 {
        for z in -3..=3 {
            assert!((height(&map, x, z) - (11.0 + x as f32 * 0.1)).abs() < 0.01, "{x}/{z}: {}", height(&map, x, z));
        }
        // Übergang: monoton, am Fuß flach, nirgends eine Stufe
        let side: Vec<f32> = (3..=12).map(|z| height(&map, x, z)).collect();
        assert!(side.windows(2).all(|w| w[0] >= w[1] && w[0] - w[1] < 2.6), "{side:?}");
        assert_eq!(height(&map, x, 11), 0.0);
        assert!((height(&map, x, 5) - height(&map, x, -5)).abs() < 0.01);
    }
    let end: Vec<f32> = (20..=31).map(|x| height(&map, x, 0)).collect();
    assert!(end.windows(2).all(|w| w[0] - w[1] < 2.6) && *end.last().unwrap() == 0.0, "weich auch am Ende: {end:?}");
    assert!(map.undo() && !map.can_undo());
    assert!(map.heightmap().unwrap().data.iter().all(|&v| v == 0));

    // Nur absenken ändert flaches Gelände unter der Spline nicht; sehr kurze Splines wirken
    set(&mut map, T, "Wirkung", 2.0, None);
    assert_eq!(click(&mut map, T, "Anpassen", 0, None)[1], "Gelände an 1 Spline(s) angepasst: 0 Punkt(e) geändert");
    set(&mut map, T, "Wirkung", 1.0, None);
    set(&mut map, T, "Breite (m)", 0.0, None);
    set(&mut map, T, "Übergang je Seite (m)", 0.0, None);
    set(&mut map, T, "Höhenversatz (m)", 0.0, None);
    select(&mut map, &["kurz"]);
    click(&mut map, T, "Anpassen", 0, None);
    assert!((height(&map, 0, 20) - 9.0).abs() < 0.01, "{}", height(&map, 0, 20));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn textures_are_painted_in_the_middle_and_on_the_edges() {
    const T: &str = "An Spline malen";
    let (dir, mut map) = terrain_map("texture");
    // Kehre mit 4 m Radius
    setup(&mut map, "
import math
bend = [(10 + 4 * math.sin(a * math.pi / 6), 0, 4 - 4 * math.cos(a * math.pi / 6)) for a in range(1, 6)]
ge.createSpline([(-20, 0, 0), (-5, 0, 0), (10, 0, 0)] + bend + [(10, 0, 8), (-5, 0, 8), (-20, 0, 8)], 'kehre', ge.findByName('parent'))");
    select(&mut map, &["kehre"]);
    open(&mut map, "Paint by Spline", None);
    let layer = |map: &MapDocument, x: f32, z: f32| map.texture_layer_at(x, z).unwrap();
    let layers = |map: &MapDocument| -> Vec<usize> { (0..64 * 64).map(|i| layer(map, i as f32 % 64.0 - 31.5, (i / 64) as f32 - 31.5)).collect() };
    let curve = {
        let n = id(&map, "kehre");
        let m = map.world_matrix(n).unwrap();
        scene::spline::Curve::of(map.spline(n).unwrap(), |p| m.transform_point3(p))
    };
    // Mitte sand (6 m), Ränder mud (2 m), kein Ausfransen
    set_nth(&mut map, T, "Textur", 0, 1.0, None);
    set(&mut map, T, "Breite (m)", 6.0, None);
    assert!(!enabled(T, "Breite je Seite (m)") && !enabled(T, "Zustand") && !enabled(T, "Dichte (%)"));
    set(&mut map, T, "Ränder malen", 1.0, None);
    set_nth(&mut map, T, "Textur", 1, 2.0, None);
    assert!(enabled(T, "Breite je Seite (m)"));
    assert!(!enabled(T, "Anteil (%)"));
    click(&mut map, T, "Ausführen", 0, None);
    for i in 0..64 * 64 {
        let (x, z) = ((i % 64) as f32 - 31.5, (i / 64) as f32 - 31.5);
        // Vor dem Anfang und hinter dem Ende ist der Streifen gerade abgeschnitten
        let d = if x < -20.0 { 99.0 } else { curve.nearest(Vec3::new(x, 0.0, z)).1.distance(Vec3::new(x, 0.0, z)) };
        if (d - 3.0).abs() > 0.05 && (d - 5.0).abs() > 0.05 {
            let want = if d < 3.0 { 1 } else if d < 5.0 { 2 } else { 0 };
            assert_eq!(layer(&map, x, z), want, "{x}/{z}, Abstand {d}");
        }
    }
    assert!(map.undo() && !map.can_undo());
    assert!(layers(&map).iter().all(|&l| l == 0));

    // Beimischung: nur Mitte, etwa der gewünschte Anteil, mit gleichem Startwert wiederholbar
    set(&mut map, T, "Ränder malen", 0.0, None);
    set_nth(&mut map, T, "Beimischung", 0, 3.0, None);
    set_nth(&mut map, T, "Anteil (%)", 0, 40.0, None);
    set(&mut map, T, "Fleckgröße (m)", 0.0, None);
    click(&mut map, T, "Ausführen", 0, None);
    let mixed = layers(&map);
    let n = |l: usize| mixed.iter().filter(|&&x| x == l).count() as f32;
    let share = n(2) / (n(1) + n(2));
    assert!((share - 0.4).abs() < 0.07 && n(1) + n(2) > 300.0, "{share}");
    assert!(map.undo());
    click(&mut map, T, "Ausführen", 0, None);
    assert_eq!(layers(&map), mixed);
    assert!(map.undo());
    set(&mut map, T, "Startwert", 77.0, None);
    click(&mut map, T, "Ausführen", 0, None);
    assert_ne!(layers(&map), mixed);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn foliage_and_info_layers_are_painted_and_removed() {
    const T: &str = "An Spline malen (Foliage)";
    let (dir, mut map) = terrain_map("foliage");
    setup(&mut map, "
ge.createSpline([(-20, 0, 0), (20, 0, 0)], 'weg', ge.findByName('parent'), linear=True)
ge.paintDataPlane('terrainDetail', 2, [(15, 0)], 3, 'GroundType')
ge.fillFoliage('bush', [(-30, -30), (30, -30), (30, 30), (-30, 30)], 5)");
    select(&mut map, &["weg"]);
    let mut script = builtin_scripts().into_iter().find(|s| s.name == "Paint by Spline").unwrap();
    // Ein anderer Test benutzt den echten Titel gleichzeitig
    script.source = script.source.replace("An Spline malen", T);
    run(&script, Context { map: &mut map, terrain_height: None }).unwrap();
    set(&mut map, T, "Aktion", 1.0, None);
    assert!(!enabled(T, "Textur") && enabled(T, "Zustand"));
    let foliage = |map: &mut MapDocument, x: f32, z: f32| map.plane_value_at(5, x, z).unwrap().unwrap();
    let (bush, fern) = (3 | 5 << 2, 2 | 4 << 2);

    // Farn 4 m breit mit 1 m Aussparung, Felder bleiben frei
    set(&mut map, T, "Foliage", 1.0, None);
    set(&mut map, T, "Zustand", 4.0, None);
    set(&mut map, T, "Mitte aussparen (m)", 1.0, None);
    click(&mut map, T, "Ausführen", 0, None);
    for (x, z, want) in [(0.1, 0.1, bush), (0.1, 0.9, fern), (0.1, -1.9, fern), (0.1, 2.1, bush), (15.1, 1.1, bush), (-19.9, 1.1, fern), (-20.1, 1.1, bush)] {
        assert_eq!(foliage(&mut map, x, z), want, "{x}/{z}");
    }
    // Typ löschen trifft nur Farn
    set(&mut map, T, "Breite (m)", 8.0, None);
    set(&mut map, T, "Aktion", 2.0, None);
    assert!(!enabled(T, "Zustand"));
    click(&mut map, T, "Ausführen", 0, None);
    assert_eq!((foliage(&mut map, 0.1, 0.9), foliage(&mut map, 0.1, 3.1)), (0, bush));
    // Alles löschen, nur rechts (+Z)
    set(&mut map, T, "Aktion", 3.0, None);
    set(&mut map, T, "Seite", 2.0, None);
    click(&mut map, T, "Ausführen", 0, None);
    assert_eq!((foliage(&mut map, 0.1, 3.1), foliage(&mut map, 0.1, -3.1)), (0, bush));
    assert!(map.undo() && map.undo() && map.undo() && !map.can_undo(), "je Klick ein Schritt");
    assert_eq!(foliage(&mut map, 0.1, 0.9), bush);

    // Info-Layer: Vorgabe setzt den Wert, die übrigen Kanäle bleiben
    exec(&mut map, "ge.setDataPlaneValue('plants', 0.1, 1.1, 0x81)");
    set(&mut map, T, "Aktion", 4.0, None);
    set(&mut map, T, "Vorgabe", 1.0, None);
    click(&mut map, T, "Ausführen", 0, None);
    assert_eq!((map.plane_value_at(2, 0.1, 1.1).unwrap(), map.plane_value_at(2, 0.1, -1.1).unwrap()), (Some(0x82), Some(0)));
    set(&mut map, T, "Aktion", 5.0, None);
    click(&mut map, T, "Ausführen", 0, None);
    assert_eq!(map.plane_value_at(2, 0.1, 1.1).unwrap(), Some(0x80));

    // Dichte
    set(&mut map, T, "Aktion", 1.0, None);
    set(&mut map, T, "Seite", 0.0, None);
    set(&mut map, T, "Mitte aussparen (m)", 0.0, None);
    set(&mut map, T, "Dichte (%)", 50.0, None);
    set(&mut map, T, "Fleckgröße (m)", 0.0, None);
    click(&mut map, T, "Ausführen", 0, None);
    let hits = (0..32 * 120).filter(|i| foliage(&mut map, -19.9 + (i % 120) as f32 * 0.25, -3.9 + (i / 120) as f32 * 0.25) == fern).count();
    assert!((hits as f32 / 3840.0 - 0.5).abs() < 0.04, "{hits}");
    let _ = std::fs::remove_dir_all(dir);
}

// ------------------------------------------------------------------ kleinere Skripte

#[test]
fn nodes_are_renamed_with_numbers() {
    const T: &str = "Nummeriert umbenennen";
    let mut map = doc();
    setup(&mut map, "
a, b = ge.createTransformGroup('a'), ge.createTransformGroup('b')
for n in 'xyz': ge.createTransformGroup(n, a)
ge.createTransformGroup('w', b)");
    let names = |map: &MapDocument, n: &str| map.children(id(map, n)).iter().map(|&c| map.name(c)).collect::<Vec<_>>();
    select(&mut map, &["a"]);
    open(&mut map, "Rename Numbered", None);
    assert_eq!(status(T), "3 Objekt(e), z. B. lightNode001");
    assert_eq!(click(&mut map, T, "Umbenennen", 0, None), ["3 Objekt(e) umbenannt"]);
    assert_eq!(names(&map, "a"), ["lightNode001", "lightNode002", "lightNode003"]);
    assert!(map.undo() && !map.can_undo());
    assert_eq!(names(&map, "a"), ["x", "y", "z"]);

    select(&mut map, &["b", "a"]);
    type_text(&mut map, T, "Vorsatz", "lampe_");
    type_text(&mut map, T, "Nachsatz", "_L");
    set(&mut map, T, "Stellen", 1.0, None);
    set(&mut map, T, "Erste Nummer", 9.0, None);
    click(&mut map, T, "Umbenennen", 0, None);
    assert_eq!((names(&map, "a"), names(&map, "b")), (vec!["lampe_9_L".into(), "lampe_10_L".into(), "lampe_11_L".into()], vec!["lampe_12_L".to_string()]));
    set(&mut map, T, "Ziel", 0.0, None);
    set(&mut map, T, "Reihenfolge", 1.0, None);
    let b = id(&map, "b");
    click(&mut map, T, "Umbenennen", 0, None);
    assert_eq!(map.name(b), "lampe_9_L", "Auswahlreihenfolge");
    map.selection.clear();
    assert_eq!(click(&mut map, T, "Umbenennen", 0, None), ["Nichts zum Umbenennen ausgewählt"]);
}

/// Jedes mitgelieferte Fenster folgt dem Fenster-Stil: Inhalt in Gruppen, Fußleiste mit genau einer Hauptaktion
/// ganz rechts, davor „Schließen“ als erster Button. Die Fenster stehen hier alle unter eigenem Namen.
#[test]
fn windows_have_groups_and_one_primary_action() {
    let (dir, mut map) = terrain_map("style");
    for mut script in builtin_scripts().into_iter().filter(|s| s.source.contains("betterGE_tools") || s.name == "Rename Numbered") {
        let open: Vec<u64> = with_windows(|ws| ws.iter().map(|w| w.id).collect());
        // Andere Tests benutzen die echten Titel gleichzeitig
        script.source = script.source.replace("ge.Window(\"", "ge.Window(\"Stil: ").replace("TITLE = \"", "TITLE = \"Stil: ");
        run(&script, Context { map: &mut map, terrain_height: HILL }).unwrap_or_else(|e| panic!("{}: {}", script.name, e.message));
        with_windows(|ws| {
            let w = ws.iter().find(|w| w.title.starts_with("Stil: ") && !open.contains(&w.id)).unwrap_or_else(|| panic!("{}: kein Fenster", script.name));
            let kinds: Vec<&WidgetKind> = w.widgets[0].children.iter().map(|&c| &w.widgets[c].kind).collect();
            let ok = |k: &&WidgetKind| matches!(k, WidgetKind::Group { .. } | WidgetKind::Label { .. } | WidgetKind::TextArea { .. } | WidgetKind::Footer);
            assert!(kinds.iter().all(ok), "{}: lose Widgets {kinds:?}", w.title);
            let footer = w.widgets.iter().find(|x| x.kind == WidgetKind::Footer).expect("Fußleiste");
            let buttons: Vec<(&str, bool)> = footer.children.iter().filter_map(|&c| if let WidgetKind::Button { text, primary } = &w.widgets[c].kind { Some((text.as_str(), *primary)) } else { None }).collect();
            assert_eq!(buttons[0].0, "Schließen", "{}", w.title);
            assert_eq!(buttons.iter().map(|b| b.1).collect::<Vec<_>>(), (1..=buttons.len()).map(|i| i == buttons.len()).collect::<Vec<_>>(), "{}", w.title);
        });
    }
    let _ = std::fs::remove_dir_all(dir);
}

// ------------------------------------------------------------------ vorhandene Splines ändern

fn points(map: &MapDocument, name: &str) -> Vec<[f32; 3]> {
    map.spline(id(map, name)).unwrap().points.clone()
}

#[test]
fn splines_are_aligned_with_a_preview_that_can_be_discarded() {
    const T: &str = "Spline an Kollision ausrichten";
    let mut map = doc();
    setup(&mut map, "
ge.createSpline([(0, 1, 0), (10, 5, 0), (20, 10.05, 0), (300, 0, 0)], 'fahrspur', ge.findByName('parent'), linear=True)
box = ge.createObject('cube', 'bruecke', None, (0, 0.5, 0)); ge.setRigidBody(box, 'static'); ge.setCollisionFilter(box, 0x2000, 0xff)");
    let start = points(&map, "fahrspur");
    let world = |map: &MapDocument| {
        let n = id(map, "fahrspur");
        points(map, "fahrspur").iter().map(|&p| map.world_matrix(n).unwrap().transform_point3(p.into())).collect::<Vec<Vec3>>()
    };
    select(&mut map, &["fahrspur"]);
    open(&mut map, "Align Spline to Collision", HILL);
    // Punkt 1 liegt schon auf der Brücke, 3 in der Toleranz, 4 außerhalb des Geländes
    assert_eq!(status(T), "Vorschau: 0 von 4 Punkt(en) verschoben, 1 ohne Kollision im Suchbereich");
    set(&mut map, T, "Toleranz (m)", 0.0, HILL);
    set(&mut map, T, "Abstand (m)", 0.5, HILL);
    let y: Vec<f32> = world(&map).iter().map(|p| (p.y * 1e3).round() / 1e3).collect();
    assert_eq!(y, [1.5, 5.5, 10.5, 0.0]);
    // Jede Änderung rechnet ab dem Original
    set(&mut map, T, "Ausrichten an", 1.0, HILL);
    let y: Vec<f32> = world(&map).iter().map(|p| (p.y * 1e3).round() / 1e3).collect();
    assert_eq!(y, [1.5, 5.0, 10.05, 0.0]);
    click(&mut map, T, "Schließen", 0, HILL);
    assert_eq!(points(&map, "fahrspur"), start, "Vorschau ist bitgenau weg");

    open(&mut map, "Align Spline to Collision", HILL);
    set(&mut map, T, "Abstand (m)", 0.5, HILL);
    click(&mut map, T, "Anwenden", 0, HILL);
    let after = points(&map, "fahrspur");
    click(&mut map, T, "Schließen", 0, HILL);
    assert_eq!(points(&map, "fahrspur"), after);
    assert_ne!(after, start);
    while map.undo() {}
    assert_eq!(points(&map, "fahrspur"), start);
}

#[test]
fn closing_the_window_by_its_x_discards_the_simplified_preview() {
    const T: &str = "Spline vereinfachen";
    let mut map = doc();
    setup(&mut map, "ge.createSpline([(i, 0, 0.02 * i * i) for i in range(101)], 'alt')");
    let start = points(&map, "alt");
    select(&mut map, &["alt"]);
    open(&mut map, "Simplify Spline", None);
    assert!(points(&map, "alt").len() < 30, "{}", status(T));
    assert!(status(T).contains(" statt 101 Punkt(e)"), "{}", status(T));
    // Von Hand bewegter Punkt während der Vorschau: Die Bearbeitung gilt, nicht das Original
    let node = id(&map, "alt");
    let mut moved = points(&map, "alt");
    moved[1][1] += 3.0;
    map.set_spline_points(node, moved.clone()).unwrap();
    set(&mut map, T, "Abweichung (m)", 0.01, None);
    let (window, _) = find(T, "Schließen", 0);
    fire(&mut map, UiEvent::Closed { window }, None);
    assert_eq!(points(&map, "alt"), moved);
    while map.undo() {}
    assert_eq!(points(&map, "alt"), start);
}

#[test]
fn river_window_previews_replaces_and_restores() {
    const T: &str = "Fluss aus Spline";
    let mut map = doc();
    setup(&mut map, "ge.createSpline([(0, 2, 0), (150, 2, 0)], 'bach', linear=True)");
    let start = map.document().write();
    let surface = |map: &MapDocument| {
        let n = map.children(id(map, "waterSimulation"))[0];
        let (lo, hi) = scene::math::bounds3(map.mesh(n).unwrap().positions.iter().map(|&p| map.world_matrix(n).unwrap().transform_point3(p.into()))).unwrap();
        ((hi.z - lo.z).round(), lo.y)
    };
    select(&mut map, &["bach"]);
    open(&mut map, "River from Spline", HILL);
    assert_eq!(status(T), "Vorschau: Fluss, 150 m");
    assert_eq!(surface(&map), (10.0, 2.0));
    assert!(!enabled(T, "Glätten über (m)") && enabled(T, "Wellengröße (m)"));
    set(&mut map, T, "Breite (m)", 24.0, HILL);
    set(&mut map, T, "Strömung", 0.0, HILL);
    assert!(!enabled(T, "Wellengröße (m)"));
    assert_eq!(surface(&map), (24.0, 2.0));
    click(&mut map, T, "Schließen", 0, HILL);
    let strip = |t: String| t.split("<Shapes").next().unwrap().to_string();
    assert!(map.find_by_name("rivers").is_none() && map.materials().is_empty(), "Vorschau entfernt");

    select(&mut map, &["bach"]);
    open(&mut map, "River from Spline", HILL);
    set(&mut map, T, "Breite (m)", 6.0, HILL);
    click(&mut map, T, "Anwenden", 0, HILL);
    click(&mut map, T, "Schließen", 0, HILL);
    assert_eq!(surface(&map), (6.0, 2.0));

    // Vorhandener Fluss: Einstellungen erscheinen wieder, Verwerfen stellt ihn her
    open(&mut map, "River from Spline", HILL);
    set(&mut map, T, "Höhenversatz (m)", 1.0, HILL);
    assert_eq!(surface(&map), (6.0, 3.0));
    click(&mut map, T, "Schließen", 0, HILL);
    assert_eq!(surface(&map), (6.0, 2.0));
    exec(&mut map, "assert ge.getRiver(ge.findByName('bach'))['width'] == 6.0\nge.deleteRiver(ge.findByName('bach'))");
    while map.undo() {}
    assert_eq!(strip(map.document().write()), strip(start));
}
