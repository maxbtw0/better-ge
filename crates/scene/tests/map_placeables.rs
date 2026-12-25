//! Gesetzte Gebäude, `placeables.xml` und Baugrenze an einem kleinen Mod.

use std::path::{Path, PathBuf};

use glam::{Vec2, Vec3};
use scene::map_placeables::{Completed, MapFile, Repair};
use scene::{MapDocument, OpenOptions, PathConfig, PlacedCopies};

const PLACEABLES: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"no\" ?>\r
<placeables version=\"2\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\r
    <!-- Hof: Größe egal -->\r
    <placeable isPreplaced=\"true\" uniqueId=\"preplaced_barn_1\"   boughtWithFarmlandOverwrite=\"true\">\r
        <customImage filename=\"icon.png\"/> <!-- bleibt -->\r
        <eigenes wert=\"ä\"/>\r
    </placeable>\r
    <placeable filename=\"data/placeables/shop.xml\" position=\"1 2 3\" rotation=\"0 90 0\"/>\r
</placeables>\r
";
const MAP_XML: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<map width=\"2048\">\n    <filename>map/m.i3d</filename>\n    <!-- Rest -->\n    <fields filename=\"x.xml\"/>\n</map>\n";
const DESC: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<modDesc descVersion=\"97\">\n    <maps>\n        <map id=\"m\" configFilename=\"map/map.xml\" defaultPlaceablesXMLFilename=\"map/config/placeables.xml\"/>\n    </maps>\n</modDesc>\n";
const MAP: &str = r#"<i3D name="m" version="1.6"><Files/><Materials/><Scene>
<TransformGroup name="preplaced_barn" translation="10 0 0" nodeId="1"><TransformGroup name="placeable" nodeId="2"/><TransformGroup name="props" nodeId="3"/><TransformGroup name="aiSplines" nodeId="4"/></TransformGroup>
</Scene><UserAttributes><UserAttribute nodeId="1"><Attribute name="aiSplines" type="string" value="2"/><Attribute name="onCreate" type="scriptCallback" value="Placeable.onCreate"/><Attribute name="uniqueId" type="string" value="preplaced_barn_1"/><Attribute name="xmlFilename" type="string" value="buildings/barn.xml"/></UserAttribute></UserAttributes></i3D>"#;

fn write(path: PathBuf, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

struct Mod {
    dir: PathBuf,
    map: MapDocument,
}

impl Mod {
    fn new(name: &str) -> Mod {
        Mod::with(name, |_| {})
    }

    fn with(name: &str, change: impl FnOnce(&Path)) -> Mod {
        let dir = std::env::temp_dir().join(format!("betterge-placed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("mod");
        write(root.join("modDesc.xml"), DESC);
        write(root.join("map/map.xml"), MAP_XML);
        write(root.join("map/m.i3d"), MAP);
        write(root.join("map/config/placeables.xml"), PLACEABLES);
        let building = |file: &str| format!("<placeable type=\"simplePlaceable\"><storeData><name>B</name></storeData><base><filename>{file}</filename></base></placeable>");
        let i3d = |name: &str| format!(r#"<i3D name="{name}" version="1.6"><Files/><Materials/><Scene><TransformGroup name="{name}" nodeId="1"><TransformGroup name="door" translation="0 1 2" nodeId="2"/></TransformGroup></Scene></i3D>"#);
        write(root.join("buildings/barn.xml"), &building("buildings/barn.i3d"));
        write(root.join("buildings/barn.i3d"), &i3d("barn"));
        write(dir.join("game/data/placeables/shop.xml"), &building("$data/placeables/shop.i3d"));
        write(dir.join("game/data/placeables/shop.i3d"), &i3d("shop"));
        write(dir.join("elsewhere/hut.xml"), &building("hut.i3d"));
        write(dir.join("elsewhere/hut.i3d"), &i3d("hut"));
        change(&root);
        let opts = OpenOptions { paths: PathConfig::with_game_dir(dir.join("game")), load_shapes: false };
        let map = MapDocument::open_with(root.join("map/m.i3d"), opts).unwrap();
        Mod { dir, map }
    }

    fn text(&self, kind: MapFile) -> String {
        self.map.map_file(kind).unwrap().doc().write()
    }

    fn problems(&mut self) -> Vec<String> {
        self.map.check_placeables().into_iter().map(|i| i.text).collect()
    }

    fn attr(&self, node: scene::NodeId, name: &str) -> Option<String> {
        self.map.user_attributes(node).into_iter().find(|a| a.name == name).map(|a| a.value)
    }
}

impl Drop for Mod {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_complete_map_has_no_findings_and_stays_untouched() {
    let mut m = Mod::new("clean");
    assert_eq!(m.problems(), Vec::<String>::new());
    assert_eq!(m.map.placed_nodes().len(), 1);
    let entries = m.map.placeable_entries();
    assert_eq!((entries.len(), entries[0].preplaced, entries[1].position), (2, true, Some(Vec3::new(1.0, 2.0, 3.0))));
    assert_eq!(m.map.complete_placeables().unwrap(), Completed::default());
    assert!(!m.map.is_modified());
    assert_eq!(m.map.save_xml_files().unwrap(), Vec::<PathBuf>::new());
}

#[test]
fn building_as_reference_or_copy_with_entry() {
    let mut m = Mod::new("place");
    let shop = m.dir.join("game/data/placeables/shop.xml");
    let node = m.map.place_placeable(&shop, Vec3::new(5.0, 1.0, -3.0), 90.0, true).unwrap();
    assert_eq!(m.map.name(node), "preplaced_shop");
    let groups = m.map.children(node);
    assert_eq!(groups.iter().map(|&n| m.map.name(n)).collect::<Vec<_>>(), ["placeable", "props", "aiSplines"]);
    let inner = m.map.children(groups[0])[0];
    assert_eq!(m.map.tag(inner), "ReferenceNode");
    let world = m.map.world_matrix(inner).unwrap();
    assert!(world.w_axis.truncate().abs_diff_eq(Vec3::new(5.0, 1.0, -3.0), 1e-4), "{world}");
    assert!(world.transform_vector3(Vec3::Z).abs_diff_eq(Vec3::X, 1e-4));
    assert_eq!(m.attr(node, "xmlFilename").unwrap(), "$data/placeables/shop.xml");
    let id = m.attr(node, "uniqueId").unwrap();
    // Nur eine Zeile kommt dazu, alles andere bleibt
    let line = format!("    <placeable isPreplaced=\"true\" uniqueId=\"{id}\"/>\r\n");
    assert_eq!(m.text(MapFile::Placeables), PLACEABLES.replace("</placeables>", &format!("{line}</placeables>")));
    assert_eq!(m.problems(), Vec::<String>::new());

    // Eigenes Gebäude aus dem Mod, importiert
    let barn = m.dir.join("mod/buildings/barn.xml");
    let node = m.map.place_placeable(&barn, Vec3::new(0.0, 0.0, 20.0), 0.0, false).unwrap();
    assert_eq!(m.attr(node, "xmlFilename").unwrap(), "buildings/barn.xml");
    let inner = m.map.children(m.map.children(node)[0])[0];
    assert_eq!((m.map.tag(inner), m.map.children(inner).len()), ("TransformGroup", 1));
    assert_eq!(m.problems(), Vec::<String>::new());

    // Je Gebäude ein Undo-Schritt für i3d und XML
    assert!(m.map.undo());
    assert_eq!((m.map.placed_nodes().len(), m.map.placeable_entries().len()), (2, 3));
    assert!(m.map.undo());
    assert_eq!(m.text(MapFile::Placeables), PLACEABLES);
    assert!(m.map.redo());
    assert_eq!((m.map.placed_nodes().len(), m.map.placeable_entries().len()), (2, 3));

    let hut = m.dir.join("elsewhere/hut.xml");
    assert!(m.map.place_placeable(&hut, Vec3::ZERO, 0.0, true).unwrap_err().to_string().contains("Mod"));
    assert_eq!(m.map.placed_nodes().len(), 2);
}

#[test]
fn duplicate_copies_the_settings_of_the_entry() {
    let mut m = Mod::new("duplicate");
    m.map.load_map_files();
    let barn = m.map.placed_nodes()[0].node;
    let copy = m.map.duplicate_placeable(barn).unwrap();
    let id = m.attr(copy, "uniqueId").unwrap();
    assert_ne!(id, "preplaced_barn_1");
    assert!(id.starts_with("preplaced_barn_"), "{id}");
    let text = m.text(MapFile::Placeables);
    assert_eq!(text.matches("<eigenes wert=\"ä\"/>").count(), 2, "{text}");
    assert_eq!(m.map.placeable_entries()[1].unique_id.as_deref(), Some(id.as_str()));
    assert_eq!(m.problems(), Vec::<String>::new());
    assert!(m.map.undo() && !m.map.can_undo());
    assert_eq!(m.text(MapFile::Placeables), PLACEABLES);
}

#[test]
fn missing_and_duplicate_ids_are_completed() {
    let mut m = Mod::new("complete");
    m.map.load_map_files();
    let barn = m.map.placed_nodes()[0].node;
    // Strg+D kopiert die uniqueId mit
    let at = m.map.world_matrix(barn).unwrap();
    let copy = m.map.insert_placed("Duplizieren", &[PlacedCopies { source: barn, parent: None, after: Some(barn), matrices: vec![at] }]).unwrap()[0][0];
    let other = m.map.duplicate_placeable(barn).unwrap();
    m.map.remove_user_attribute(other, "uniqueId").unwrap();
    let issues = m.map.check_placeables();
    assert_eq!(issues.iter().filter(|i| i.repair == Some(Repair::Complete)).count(), 2, "{issues:?}");
    assert_eq!(issues.iter().filter(|i| i.repair == Some(Repair::RemoveEntry)).count(), 1);
    assert_eq!(m.map.complete_placeables().unwrap(), Completed { ids: 2, entries: 2 });
    assert_eq!(m.attr(barn, "uniqueId").as_deref(), Some("preplaced_barn_1"), "das Original behält seine ID");
    assert_ne!(m.attr(copy, "uniqueId"), m.attr(other, "uniqueId"));
    assert_eq!(m.map.remove_orphaned_entries().unwrap(), 1);
    assert_eq!(m.problems(), Vec::<String>::new());
}

#[test]
fn broken_entries_are_reported() {
    let mut m = Mod::with("broken", |root| {
        let xml = PLACEABLES
            .replace("uniqueId=\"preplaced_barn_1\"", "uniqueId=\"weg\"")
            .replace("</placeables>", "<placeable/><placeable filename=\"fehlt.xml\" position=\"0 0 0\"/><placeable filename=\"buildings/barn.xml\" uniqueId=\"weg\"/></placeables>");
        write(root.join("map/config/placeables.xml"), &xml);
        write(root.join("map/m.i3d"), &MAP.replace("value=\"2\"", "value=\"1\"").replace("nodeId=\"1\">", "scale=\"2 2 2\" nodeId=\"1\">").replace("buildings/barn.xml", "nix.xml"));
        write(root.join("modDesc.xml"), &DESC.replace(" defaultPlaceablesXMLFilename=\"map/config/placeables.xml\"", ""));
    });
    let text = m.problems().join("\n");
    for want in ["kein Eintrag", "nix.xml fehlt", "aiSplines „1“", "ist skaliert", "weg kommt mehrfach vor", "Zu weg gibt es kein Gebäude", "Eintrag 3 hat weder", "fehlt.xml fehlt", "keine gültige Position", "modDesc.xml nennt"] {
        assert!(text.contains(want), "{want} fehlt in\n{text}");
    }
    m.map.register_placeables().unwrap();
    assert_eq!(m.text(MapFile::ModDesc), DESC);
}

/// Die automatische Suche darf eine von Hand geöffnete Datei nicht wieder verwerfen.
#[test]
fn a_file_opened_before_the_search_stays() {
    let mut m = Mod::with("opened_first", |root| {
        std::fs::rename(root.join("map/config/placeables.xml"), root.join("eigene.xml")).unwrap();
        write(root.join("modDesc.xml"), &DESC.replace(" defaultPlaceablesXMLFilename=\"map/config/placeables.xml\"", ""));
    });
    let own = m.dir.join("mod/eigene.xml");
    m.map.open_map_file(MapFile::Placeables, &own).unwrap();
    m.map.check_placeables();
    assert_eq!(m.map.map_file(MapFile::Placeables).map(|f| f.path.clone()), Some(own));
    assert_eq!(m.map.placeable_entries().len(), 2);
}

#[test]
fn a_missing_file_is_created_and_saved() {
    let mut m = Mod::with("create", |root| {
        std::fs::remove_file(root.join("map/config/placeables.xml")).unwrap();
        write(root.join("modDesc.xml"), &DESC.replace(" defaultPlaceablesXMLFilename=\"map/config/placeables.xml\"", ""));
    });
    assert_eq!(m.problems(), ["Die Map hat Gebäude, aber keine placeables.xml"]);
    assert_eq!(m.map.complete_placeables().unwrap(), Completed { ids: 0, entries: 1 });
    assert_eq!(m.problems(), Vec::<String>::new());
    assert!(m.map.is_modified());
    let root = m.dir.join("mod");
    assert_eq!(m.map.save_xml_files().unwrap(), [root.join("map/config/placeables.xml"), root.join("modDesc.xml")]);
    assert_eq!(std::fs::read_to_string(root.join("modDesc.xml")).unwrap(), DESC);
    let saved = std::fs::read_to_string(root.join("map/config/placeables.xml")).unwrap();
    assert!(saved.contains("    <placeable isPreplaced=\"true\" uniqueId=\"preplaced_barn_1\"/>"), "{saved}");
    let mut again = MapDocument::open_with(root.join("map/m.i3d"), OpenOptions { paths: m.map.path_config().clone(), load_shapes: false }).unwrap();
    assert!(again.check_placeables().is_empty());
}

#[test]
fn boundary_round_trip_and_undo() {
    let mut m = Mod::new("boundary");
    m.map.load_map_files();
    assert_eq!(m.map.boundary(), None);
    assert!(m.map.set_boundary(&[Vec2::ZERO, Vec2::X]).is_err());
    let points = [Vec2::new(-10.0, -10.0), Vec2::new(10.5, -10.0), Vec2::new(0.0, 12.25)];
    m.map.set_boundary(&points).unwrap();
    let want = "    <placeableSystem>
        <boundary>
            <point translation=\"-10.000 -10.000\"/>
            <point translation=\"10.500 -10.000\"/>
            <point translation=\"0.000 12.250\"/>
            <point translation=\"-10.000 -10.000\"/>
        </boundary>
    </placeableSystem>
</map>";
    assert_eq!(m.text(MapFile::Map), MAP_XML.replace("</map>", want));
    assert_eq!(m.map.boundary().unwrap(), points);
    // Fünf Punkte auf drei: überzählige verschwinden
    m.map.set_boundary(&[points[0], points[1], points[2], Vec2::X, Vec2::Y]).unwrap();
    assert_eq!(m.map.boundary().unwrap().len(), 5);
    m.map.set_boundary(&points).unwrap();
    assert_eq!(m.text(MapFile::Map), MAP_XML.replace("</map>", want));
    m.map.set_boundary(&[]).unwrap();
    assert_eq!(m.text(MapFile::Map), MAP_XML);
    assert!(m.map.undo());
    assert_eq!(m.map.boundary().unwrap(), points);
    assert_eq!(m.map.save_xml_files().unwrap().len(), 1);
}

/// Dateien des Spiels werden gelesen, aber nie bearbeitet; in den Mod übernommen gehen sie.
#[test]
fn game_files_are_read_only() {
    let mut m = Mod::with("readonly", |root| {
        write(root.join("../game/data/maps/placeables.xml"), PLACEABLES);
        std::fs::remove_file(root.join("map/config/placeables.xml")).unwrap();
        write(root.join("modDesc.xml"), &DESC.replace("\"map/config/placeables.xml\"", "\"$data/maps/placeables.xml\""));
    });
    assert_eq!(m.problems(), Vec::<String>::new());
    let barn = m.map.placed_nodes()[0].node;
    assert!(m.map.duplicate_placeable(barn).is_err());
    assert_eq!(m.map.placed_nodes().len(), 1);
    m.map.create_placeables_file().unwrap();
    m.map.duplicate_placeable(barn).unwrap();
    assert_eq!(m.problems(), Vec::<String>::new());
    m.map.save_xml_files().unwrap();
    assert_eq!(std::fs::read_to_string(m.dir.join("game/data/maps/placeables.xml")).unwrap(), PLACEABLES);
    assert_eq!(std::fs::read_to_string(m.dir.join("mod/modDesc.xml")).unwrap(), DESC);
}

/// `BETTERGE_MAP` = mapUS.i3d. Nur lesend.
#[test]
#[ignore = "braucht das Basegame"]
fn basegame_files_round_trip() {
    let maps = PathConfig::default().data_dir.join("maps");
    for name in ["mapUS", "mapEU", "mapAS"] {
        for file in [format!("config/placeables.xml"), format!("{name}.xml")] {
            let bytes = std::fs::read(maps.join(name).join(&file)).unwrap();
            assert_eq!(i3dxml::Document::from_xml_bytes(&bytes).unwrap().to_bytes().unwrap(), bytes, "{name}/{file}");
        }
    }
    let mut map = MapDocument::open(std::env::var("BETTERGE_MAP").unwrap()).unwrap();
    map.open_map_file(MapFile::Placeables, &maps.join("mapUS/config/placeables.xml")).unwrap();
    assert_eq!((map.placed_nodes().len(), map.placeable_entries().len()), (149, 162));
    let t = std::time::Instant::now();
    let issues = map.check_placeables();
    println!("{:?}", t.elapsed());
    assert!(issues.is_empty(), "{issues:#?}");
}

const AUTHOR: &str = "    <author>Mia</author>\n";

/// „Mod-Daten“: Autor eintragen.
fn set_author(map: &mut MapDocument) {
    map.edit_mod_desc("Autor", Some(1), |d| scene::mod_data::set_child_text(d, d.root(), "author", "Mia")).unwrap();
}

fn unregistered(name: &str) -> Mod {
    Mod::with(name, |root| write(root.join("modDesc.xml"), &DESC.replace(" defaultPlaceablesXMLFilename=\"map/config/placeables.xml\"", "")))
}

fn save(m: &mut Mod) -> String {
    m.map.save_xml_files().unwrap();
    assert!(!m.map.xml_files_dirty());
    std::fs::read_to_string(m.dir.join("mod/modDesc.xml")).unwrap()
}

/// Bug: „Mod-Daten“ und „Placeables der Map“ hielten je eine eigene modDesc.xml, die zuletzt gespeicherte gewann.
#[test]
fn both_windows_edit_the_same_mod_desc() {
    for mod_data_first in [true, false] {
        for opened_late in [true, false] {
            let what = format!("Mod-Daten zuerst: {mod_data_first}, spät geöffnet: {opened_late}");
            let mut m = unregistered(&format!("desc-{mod_data_first}-{opened_late}"));
            if mod_data_first {
                m.map.open_mod_data().unwrap();
                if !opened_late {
                    m.map.load_map_files();
                }
                set_author(&mut m.map);
                m.map.load_map_files();
                m.map.register_placeables().unwrap();
            } else {
                m.map.load_map_files();
                if !opened_late && m.map.mod_data().is_none() {
                    m.map.open_mod_data().unwrap();
                }
                m.map.register_placeables().unwrap();
                if m.map.mod_data().is_none() {
                    m.map.open_mod_data().unwrap();
                }
                set_author(&mut m.map);
            }
            let text = save(&mut m);
            assert!(text.contains(AUTHOR.trim()) && text.contains("defaultPlaceablesXMLFilename"), "{what}\n{text}");
            // Undo nimmt genau den letzten Schritt zurück, die andere Änderung bleibt
            assert!(m.map.undo());
            let text = save(&mut m);
            assert_eq!((text.contains(AUTHOR.trim()), text.contains("defaultPlaceablesXMLFilename")), (mod_data_first, !mod_data_first), "{what}\n{text}");
            assert!(m.map.redo());
            let text = save(&mut m);
            assert!(text.contains(AUTHOR.trim()) && text.contains("defaultPlaceablesXMLFilename"), "{what}\n{text}");
            assert!(m.map.undo() && m.map.undo());
            let text = save(&mut m);
            assert!(!text.contains(AUTHOR.trim()) && !text.contains("defaultPlaceablesXMLFilename"), "{what}\n{text}");
        }
    }
}

/// Andere Programme und gescheitertes Speichern: Nichts geht verloren, und die Map bleibt ungespeichert.
#[test]
fn failed_saving_keeps_the_changes() {
    let mut m = unregistered("fail");
    m.map.load_map_files();
    let barn = m.map.placed_nodes()[0].node;
    m.map.duplicate_placeable(barn).unwrap();
    m.map.register_placeables().unwrap();
    let file = m.dir.join("mod/map/config/placeables.xml");
    write(file.clone(), "<placeables/>");
    assert!(m.map.save_xml_files().unwrap_err().to_string().contains("außerhalb"));
    assert!(!std::fs::read_to_string(m.dir.join("mod/modDesc.xml")).unwrap().contains("defaultPlaceables"), "auch die anderen Dateien nicht halb gespeichert");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "<placeables/>");
    assert_eq!(m.map.refresh_xml_files(), [file.clone()], "der Nutzer entscheidet");
    assert!(m.map.is_modified());
    m.map.resolve_xml_conflict(&file, false).unwrap();
    // Schreibgeschützt: Fehler, danach geht es weiter
    let lock = |on: bool| {
        let mut p = std::fs::metadata(&file).unwrap().permissions();
        p.set_readonly(on);
        std::fs::set_permissions(&file, p).unwrap();
    };
    lock(true);
    let failed = m.map.save_xml_files();
    lock(false);
    if failed.is_err() {
        assert!(m.map.is_modified() && m.map.xml_files_dirty());
        m.map.save_xml_files().unwrap();
    }
    assert!(!m.map.xml_files_dirty());
    assert_eq!(std::fs::read_to_string(&file).unwrap().matches("<placeable ").count(), 3);
    // Fremde Änderung an der Map-XML ohne eigene: neu gelesen
    let map_xml = m.dir.join("mod/map/map.xml");
    write(map_xml, &MAP_XML.replace("<!-- Rest -->", "<placeableSystem><boundary><point translation=\"1 2\"/></boundary></placeableSystem>"));
    assert!(m.map.refresh_xml_files().is_empty());
    assert_eq!(m.map.boundary().unwrap(), [Vec2::new(1.0, 2.0)]);
}

#[test]
fn unsaved_entries_are_not_replaced_by_another_file() {
    let mut m = Mod::new("replace");
    m.map.load_map_files();
    let barn = m.map.placed_nodes()[0].node;
    m.map.duplicate_placeable(barn).unwrap();
    let other = m.dir.join("mod/other.xml");
    write(other.clone(), "<placeables/>");
    assert!(m.map.open_map_file(MapFile::Placeables, &other).is_err());
    assert_eq!(m.map.placeable_entries().len(), 3);
    m.map.save_xml_files().unwrap();
    m.map.open_map_file(MapFile::Placeables, &other).unwrap();
    assert!(m.map.placeable_entries().is_empty());
}

/// Undo zwischen den beiden Bearbeitungen nimmt nur die eigene zurück.
#[test]
fn undo_between_the_two_windows() {
    for mod_data_first in [true, false] {
        let mut m = unregistered(&format!("between-{mod_data_first}"));
        m.map.load_map_files();
        let edit = |map: &mut MapDocument, author: bool| if author { set_author(map) } else { map.register_placeables().unwrap() };
        edit(&mut m.map, mod_data_first);
        assert!(m.map.undo());
        edit(&mut m.map, !mod_data_first);
        let text = save(&mut m);
        assert_eq!((text.contains("Mia"), text.contains("defaultPlaceablesXMLFilename")), (!mod_data_first, mod_data_first), "{text}");
        edit(&mut m.map, mod_data_first);
        let text = save(&mut m);
        assert!(text.contains("Mia") && text.contains("defaultPlaceablesXMLFilename"), "{text}");
    }
}

/// Undo und Redo über Gebäude-XML, Map-Dateien und Mod-Daten hinweg: Jeder Schritt trifft genau seine Dateien.
#[test]
fn undo_across_building_and_map_files() {
    let mut m = Mod::with("across", |root| write(root.join("modDesc.xml"), &DESC.replace("</modDesc>", "    <storeItems>\n        <storeItem xmlFilename=\"buildings/barn.xml\"/>\n    </storeItems>\n</modDesc>")));
    let barn = m.dir.join("mod/buildings/barn.xml");
    m.map.load_map_files();
    m.map.open_placeable(&barn, scene::XmlSource::Base).unwrap();
    let props = m.map.find_by_name("props").unwrap();
    let state = |m: &Mod| [m.map.placeable().unwrap().doc().write(), m.text(MapFile::Placeables), m.text(MapFile::Map), m.text(MapFile::ModDesc), m.map.document().write()];
    let steps: [&dyn Fn(&mut MapDocument); 7] = [
        &|map| map.edit_placeable("Gruppe", |x, _| x.add_light_group()).map(drop).unwrap(),
        &|map| map.set_boundary(&[Vec2::ZERO, Vec2::X, Vec2::Y]).unwrap(),
        &|map| map.edit_placeable("Lampe", |x, map| x.add_lamps(map, &[props], "lamp.xml", 1)).map(drop).unwrap(),
        &set_author,
        // Nodes und Gebäude-XML in einem Schritt
        &|map| map.generate_real_lights(1, &Default::default(), |_| glam::Mat4::IDENTITY).map(drop).unwrap(),
        // dieselbe XML aus dem Fenster „Mod-Daten“
        &|map| map.edit_mod_xml(&barn, "Name", None, |d| {
            let store = d.find(d.root(), "storeData").unwrap();
            scene::mod_data::set_child_text(d, store, "name", "Halle")
        }).unwrap(),
        &|map| map.duplicate_placeable(map.find_by_name("preplaced_barn").unwrap()).map(drop).unwrap(),
    ];
    let mut states = vec![state(&m)];
    for step in steps {
        step(&mut m.map);
        states.push(state(&m));
    }
    assert!(states.windows(2).all(|w| w[0] != w[1]));
    for _ in 0..2 {
        for (i, s) in states.iter().enumerate().rev().skip(1) {
            assert!(m.map.undo());
            assert!(state(&m) == *s, "Undo auf Stand {i}");
        }
        assert!(!m.map.can_undo());
        for (i, s) in states.iter().enumerate().skip(1) {
            assert!(m.map.redo());
            assert!(state(&m) == *s, "Redo auf Stand {i}");
        }
    }
    // Ein Fehler in einer Transaktion nimmt Nodes, Gebäude-XML und Map-Dateien zurück
    let r: Result<(), scene::SceneError> = m.map.with_transaction("Fehler", |map| {
        steps[0](map);
        map.set_boundary(&[])?;
        map.insert_object(scene::InsertKind::TransformGroup)?;
        Err(scene::SceneError::Invalid("Abbruch".into()))
    });
    assert!(r.is_err() && state(&m) == *states.last().unwrap());
    // Undo über das Speichern hinweg: Der alte Stand ist wieder ungespeichert und kommt in beide Dateien
    m.map.save_placeable().unwrap();
    m.map.save_xml_files().unwrap();
    while m.map.undo() {}
    assert!(m.map.is_modified());
    m.map.save_placeable().unwrap();
    m.map.save_xml_files().unwrap();
    let read = |p: &str| std::fs::read_to_string(m.dir.join("mod").join(p)).unwrap();
    assert!(!read("buildings/barn.xml").contains("light") && !read("map/map.xml").contains("oundary") && !read("modDesc.xml").contains("Mia"));
}
