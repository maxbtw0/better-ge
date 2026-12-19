//! Skriptfenster: Aufbau, Callbacks (Undo/Rollback) und das eingebaute „Export i3d Mapping“.
//! Der Fensterzustand ist prozessweit: jeder Test nutzt eigene Fenstertitel.

use scene::{MapDocument, PathConfig};
use scripting::ui::{dispatch, with_windows, UiEvent, WidgetKind};
use scripting::{builtin_scripts, run, Context, Script};

fn doc(xml: &str) -> MapDocument {
    MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), None, PathConfig::default())
}

fn ctx(map: &mut MapDocument) -> Context<'_> {
    Context { map, terrain_height: None }
}

fn script(src: &str) -> Script {
    Script::from_source(src.to_string(), "test", None)
}

/// (Fenster-Id, Widget-Index) des ersten Widgets, dessen Text/Titel `text` ist.
fn find(title: &str, text: &str) -> (u64, usize) {
    with_windows(|ws| {
        let w = ws.iter().find(|w| w.title == title).unwrap_or_else(|| panic!("Fenster {title:?} fehlt"));
        let i = w
            .widgets
            .iter()
            .position(|x| match &x.kind {
                WidgetKind::Button { text: t, .. } | WidgetKind::Label { text: t } | WidgetKind::Checkbox { text: t, .. } => t == text,
                _ => false,
            })
            .unwrap_or_else(|| panic!("Widget {text:?} fehlt"));
        (w.id, i)
    })
}

fn window_count(title: &str) -> usize {
    with_windows(|ws| ws.iter().filter(|w| w.title == title).count())
}

fn text_area(title: &str) -> String {
    with_windows(|ws| {
        let w = ws.iter().find(|w| w.title == title).unwrap();
        w.widgets
            .iter()
            .find_map(|x| match &x.kind {
                WidgetKind::TextArea { value, .. } => Some(value.clone()),
                _ => None,
            })
            .unwrap()
    })
}

fn click(map: &mut MapDocument, title: &str, text: &str) -> Vec<String> {
    let (window, widget) = find(title, text);
    let d = dispatch(UiEvent::Clicked { window, widget }, Some(ctx(map))).expect("Callback");
    assert_eq!(d.title, title);
    d.result.unwrap_or_else(|e| panic!("{}", e.message)).lines
}

const SIMPLE: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Scene>
    <TransformGroup name="a" nodeId="1"/>
  </Scene>
</i3D>"#;

#[test]
fn window_callbacks_are_undo_steps_and_survive_the_script() {
    let mut map = doc(SIMPLE);
    let src = r#"import betterGE as ge
win = ge.Window("UI-Test", width=300, onClose=lambda: print("zu"))
win.label("Hallo")
row = win.row()
name = row.textField("Name", "neu")
def rename():
    ge.setName(ge.findByName("a"), name.getValue())
    print("umbenannt")
row.button("Umbenennen", rename)
def fail():
    ge.setName(ge.findByName(name.getValue()), "x")
    raise ValueError("kaputt")
win.button("Fehler", fail)
win.checkbox("An", False, onChange=lambda v: print("an" if v else "aus"))
print("fertig")
"#;
    let out = run(&script(src), ctx(&mut map)).unwrap();
    assert_eq!(out.lines, ["fertig"]);
    assert!(!map.can_undo(), "Fenster bauen ist keine Änderung");
    assert_eq!(window_count("UI-Test"), 1);
    with_windows(|ws| {
        let w = ws.iter().find(|w| w.title == "UI-Test").unwrap();
        assert_eq!(w.width, Some(300.0));
        assert_eq!(w.widgets[0].children.len(), 4, "Label, Zeile, Button, Checkbox");
        assert!(matches!(w.widgets[2].kind, WidgetKind::Row));
        assert_eq!(w.widgets[2].children.len(), 2);
    });

    assert_eq!(click(&mut map, "UI-Test", "Umbenennen"), ["umbenannt"]);
    assert!(map.find_by_name("neu").is_some());
    assert_eq!(map.undo_label(), Some("UI-Test"));

    // Exception: Änderungen des Callbacks werden zurückgerollt.
    let (window, widget) = find("UI-Test", "Fehler");
    let e = dispatch(UiEvent::Clicked { window, widget }, Some(ctx(&mut map))).unwrap().result.unwrap_err();
    assert!(e.message.contains("ValueError: kaputt"), "{}", e.message);
    assert!(map.find_by_name("neu").is_some() && map.find_by_name("x").is_none());

    // Werte aus der Oberfläche: Checkbox umschalten → onChange mit dem neuen Wert.
    let (window, widget) = find("UI-Test", "An");
    with_windows(|ws| {
        let w = ws.iter_mut().find(|w| w.id == window).unwrap();
        let WidgetKind::Checkbox { value, .. } = &mut w.widgets[widget].kind else { unreachable!() };
        *value = true;
    });
    let d = dispatch(UiEvent::Changed { window, widget }, None).unwrap();
    assert_eq!(d.result.unwrap().lines, ["an"]);

    // Undo stellt den Namen wieder her.
    assert!(map.undo());
    assert!(map.find_by_name("a").is_some());

    // Erneuter Lauf ersetzt das Fenster, Schließen ruft onClose und entfernt es.
    run(&script(src), ctx(&mut map)).unwrap();
    assert_eq!(window_count("UI-Test"), 1);
    let (window, _) = find("UI-Test", "Hallo");
    let d = dispatch(UiEvent::Closed { window }, None).unwrap();
    assert_eq!(d.result.unwrap().lines, ["zu"]);
    assert_eq!(window_count("UI-Test"), 0);
}

#[test]
fn widget_values_roundtrip_from_python() {
    let mut map = doc(SIMPLE);
    let src = r#"import betterGE as ge
win = ge.Window("UI-Werte")
t = win.textArea("abc", readOnly=True)
n = win.number("Zahl", 5, min=0, max=10)
c = win.choice("Wahl", ["x", "y", "z"], selected=1)
assert t.getValue() == "abc" and n.getValue() == 5.0 and c.getValue() == 1
t.setValue("neu"); n.setValue(42); c.setValue(2)
assert (t.getValue(), n.getValue(), c.getValue()) == ("neu", 10.0, 2), "Zahl wird begrenzt"
c.setOptions(["nur"]); assert c.getValue() == 0
win.close()
assert not win.isOpen()
try:
    t.setValue("x")
    raise AssertionError("Fenster ist zu")
except ValueError:
    pass
"#;
    run(&script(src), ctx(&mut map)).unwrap();
    assert_eq!(window_count("UI-Werte"), 0);
}

// ------------------------------------------------------------------ Export i3d Mapping

/// 12 Nodes auf oberster Ebene (zweistelliger Index), verschachtelte Kinder, doppelter Name, Sonderzeichen.
fn mapping_doc() -> MapDocument {
    let mut scene = String::new();
    for i in 0..11 {
        scene.push_str(&format!("    <TransformGroup name=\"top{i}\" nodeId=\"{}\"/>\n", i + 1));
    }
    scene.push_str(
        r#"    <TransformGroup name="vehicle" nodeId="20">
      <Shape name="body" nodeId="21">
        <TransformGroup name="wheel&amp;1" nodeId="22"/>
        <TransformGroup name="top3" nodeId="23"/>
      </Shape>
      <TransformGroup name="a1" nodeId="24"/>
      <TransformGroup name="a2" nodeId="25"/>
      <TransformGroup name="a3" nodeId="26"/>
      <TransformGroup name="a4" nodeId="27"/>
      <TransformGroup name="a5" nodeId="28"/>
      <TransformGroup name="a6" nodeId="29"/>
      <TransformGroup name="a7" nodeId="30"/>
      <TransformGroup name="a8" nodeId="31"/>
      <TransformGroup name="a9" nodeId="32"/>
      <TransformGroup name="a10" nodeId="33"/>
    </TransformGroup>
"#,
    );
    doc(&format!("<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>\n<i3D name=\"t\" version=\"1.6\">\n  <Scene>\n{scene}  </Scene>\n</i3D>"))
}

const MAP_TITLE: &str = "i3d-Mapping exportieren";

fn m(id: &str, node: &str) -> String {
    format!("\t\t<i3dMapping id=\"{id}\" node=\"{node}\"/>")
}

#[test]
fn export_i3d_mapping_window() {
    let script = builtin_scripts().into_iter().find(|s| s.name == "Export i3d Mapping").expect("eingebautes Skript");
    let mut map = mapping_doc();
    run(&script, ctx(&mut map)).unwrap();
    for b in ["Aktives Objekt", "Auswahl", "Alle exportieren", "Kopieren"] {
        find(MAP_TITLE, b);
    }

    // Ohne Auswahl nur ein Hinweis.
    assert_eq!(click(&mut map, MAP_TITLE, "Auswahl"), ["Bitte ein Objekt auswählen!"]);
    assert_eq!(text_area(MAP_TITLE), "");

    // Aktives Objekt: das Objekt mit echtem Pfad (Index 11 → "11>"), Kinder in Baumreihenfolge.
    let vehicle = map.find_by_name("vehicle").unwrap();
    map.selection.set([vehicle]);
    let out = click(&mut map, MAP_TITLE, "Aktives Objekt");
    assert_eq!(out, ["14 Mapping(s) erzeugt"]);
    let text = text_area(MAP_TITLE);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], m("vehicle", "11>"));
    assert_eq!(lines[1], m("body", "11>0"));
    assert_eq!(lines[2], m("wheel&amp;1", "11>0|0"));
    assert_eq!(lines[3], m("top3", "11>0|1"), "im Teilbaum noch nicht doppelt");
    assert_eq!(lines[4], m("a1", "11>1"));
    assert_eq!(lines.last().copied(), Some(m("a10", "11>10").as_str()), "Baumreihenfolge statt Textsortierung");
    assert_eq!(lines.len(), 14);
    assert!(!map.can_undo(), "nur lesend");

    // Auswahl: Auswahlreihenfolge, nur die Nodes selbst.
    let wheel = map.find_by_name("wheel&1").unwrap();
    let top10 = map.find_by_name("top10").unwrap();
    map.selection.set([wheel, top10]);
    assert_eq!(click(&mut map, MAP_TITLE, "Auswahl"), ["2 Mapping(s) erzeugt"]);
    assert_eq!(text_area(MAP_TITLE), [m("wheel&amp;1", "11>0|0"), m("top10", "10>")].join("\n"));

    // Alles, mit Klammer: doppelter Name wird gemeldet und übersprungen.
    let (window, widget) = find(MAP_TITLE, "Mit <i3dMappings>-Klammer");
    with_windows(|ws| {
        let w = ws.iter_mut().find(|w| w.id == window).unwrap();
        let WidgetKind::Checkbox { value, .. } = &mut w.widgets[widget].kind else { unreachable!() };
        *value = true;
    });
    let out = click(&mut map, MAP_TITLE, "Alle exportieren");
    assert_eq!(out, ["Name „top3“ existiert bereits! Bitte Node 11>0|1 umbenennen", "24 Mapping(s) erzeugt"]);
    let text = text_area(MAP_TITLE);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "\t<i3dMappings>");
    assert_eq!(lines[1], m("top0", "0>"));
    assert_eq!(lines[11], m("top10", "10>"));
    assert_eq!(lines[12], m("vehicle", "11>"));
    assert_eq!(lines.last().copied(), Some("\t</i3dMappings>"));
    assert_eq!(lines.len(), 26);

    // Kopieren legt den Text in die Zwischenablage.
    click(&mut map, MAP_TITLE, "Kopieren");
    assert_eq!(scripting::ui::take_clipboard().as_deref(), Some(text.as_str()));
}

/// Live-Ziehen: jeder Zwischenwert ruft den Callback auf, das ganze Ziehen ist ein Undo-Schritt.
#[test]
fn dragging_a_number_is_one_undo_step() {
    let mut map = doc(SIMPLE);
    let src = r#"import betterGE as ge
win = ge.Window("Drag-Test")
def moved(v):
    ge.setTranslation(ge.findByName("a"), v, 0, 0)
n = win.number("x", 0, onChange=moved)
win.button("Klick", lambda: ge.setName(ge.findByName("a"), "b"))
"#;
    run(&script(src), ctx(&mut map)).unwrap();
    let (window, widget) = with_windows(|ws| {
        let w = ws.iter().find(|w| w.title == "Drag-Test").unwrap();
        (w.id, w.widgets.iter().position(|x| matches!(x.kind, WidgetKind::Number { .. })).unwrap())
    });
    let set = |v: f64| {
        with_windows(|ws| {
            let w = ws.iter_mut().find(|w| w.id == window).unwrap();
            if let WidgetKind::Number { value, .. } = &mut w.widgets[widget].kind {
                *value = v;
            }
        })
    };
    let a = map.find_by_name("a").unwrap();
    for v in [1.0, 2.0, 3.0] {
        set(v);
        let d = dispatch(UiEvent::Dragging { window, widget }, Some(ctx(&mut map))).expect("Callback");
        d.result.unwrap();
        assert_eq!(map.local_transform(a).translation.x, v as f32, "Vorschau schon während des Ziehens");
    }
    assert!(map.in_transaction(), "Ziehen läuft noch");
    set(4.0);
    dispatch(UiEvent::Changed { window, widget }, Some(ctx(&mut map))).unwrap().result.unwrap();
    assert!(!map.in_transaction());
    assert_eq!(map.local_transform(a).translation.x, 4.0);
    assert_eq!(map.undo_label(), Some("Drag-Test"));
    assert!(map.undo());
    assert!(!map.can_undo(), "ein Undo-Schritt für das ganze Ziehen");
    assert_eq!(map.local_transform(a).translation.x, 0.0);

    // Ziehen ohne abschließende Änderung: DragEnd schließt den Schritt ab, ein Klick ebenfalls.
    set(5.0);
    dispatch(UiEvent::Dragging { window, widget }, Some(ctx(&mut map))).unwrap().result.unwrap();
    assert!(dispatch(UiEvent::DragEnd, Some(ctx(&mut map))).is_none());
    assert!(!map.in_transaction());
    set(6.0);
    dispatch(UiEvent::Dragging { window, widget }, Some(ctx(&mut map))).unwrap().result.unwrap();
    let (_, button) = find("Drag-Test", "Klick");
    dispatch(UiEvent::Clicked { window, widget: button }, Some(ctx(&mut map))).unwrap().result.unwrap();
    assert!(!map.in_transaction());
    assert_eq!(map.undo_label(), Some("Drag-Test"));
    assert!(map.undo());
    assert_eq!(map.name(a), "a", "Klick ist ein eigener Schritt");
    assert_eq!(map.local_transform(a).translation.x, 6.0);
    assert!(scripting::ui::drag_window().is_none());
}
