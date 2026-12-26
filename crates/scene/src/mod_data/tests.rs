use std::fs;
use std::path::PathBuf;

use super::check::{check, Severity};
use super::pack::pack;
use super::*;
use crate::{OpenOptions, PathConfig, PlaceableXml, XmlSource};

const I3D: &str = "<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>\n<i3D name=\"shed\" version=\"1.6\">\n  <Files>\n    <File fileId=\"1\" filename=\"textures/wall_diffuse.png\"/>\n  </Files>\n  <Scene>\n    <TransformGroup name=\"shed\" nodeId=\"1\"/>\n  </Scene>\n</i3D>\n";

/// Absichtlich uneinheitlich formatiert: BOM, CRLF, Tabs, Kommentare, CDATA, Unbekanntes.
const DESC: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"no\" ?>\r\n<!-- Kopf -->\r\n<modDesc descVersion='91' >\r\n\t<author>Jörg &amp; Co</author>\r\n\t<version>1.0.0.0</version>\r\n\t<title>\r\n\t\t<en>Shed</en>\r\n\t\t<de>Schuppen</de>\r\n\t</title>\r\n\t<description>\r\n\t\t<en><![CDATA[A <b>shed</b>\r\n- nice]]></en>\r\n\t</description>\r\n\t<iconFilename>icon_shed.png</iconFilename>\r\n\t<multiplayer supported=\"true\"/>\r\n\t<fremd   a = \"1\"><!-- bleibt --><x/></fremd>\r\n\r\n\t<l10n><text name=\"shed_name\"><en>Shed</en><de>Schuppen groß</de></text></l10n>\r\n\t<storeItems>\r\n\t\t<!-- alt: a.xml -->\r\n\t\t<storeItem xmlFilename=\"shed.xml\" rootNode='0'/>\r\n\t</storeItems>\r\n</modDesc>\r\n<!-- Ende -->";

const SHED: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<placeable type=\"simplePlaceable\">\n    <storeData>\n        <name>$l10n_shed_name</name>\n        <image>store_shed.png</image>\n        <price>1000</price>\n        <category>sheds</category> <!-- Kategorie -->\n    </storeData>\n    <base>\n        <filename>shed.i3d</filename>\n    </base>\n</placeable>\n";

struct TestMod(PathBuf);

impl Drop for TestMod {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

impl TestMod {
    fn new(name: &str) -> TestMod {
        let root = std::env::temp_dir().join(format!("bge-mod-{name}-{}", std::process::id())).join("FS25_shed");
        let _ = fs::remove_dir_all(root.parent().unwrap());
        fs::create_dir_all(root.join("textures")).unwrap();
        let t = TestMod(root);
        t.write("modDesc.xml", DESC);
        t.write("shed.xml", SHED);
        t.write("shed.i3d", I3D);
        for f in ["icon_shed.dds", "store_shed.dds", "textures/wall_diffuse.dds"] {
            t.write(f, "x");
        }
        t
    }

    fn write(&self, rel: &str, text: &str) {
        fs::write(self.0.join(rel), text).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap()
    }

    fn open(&self) -> MapDocument {
        let opts = OpenOptions { paths: PathConfig::with_game_dir("C:/nonexistent"), load_shapes: false };
        let mut map = MapDocument::open_with(self.0.join("shed.i3d"), opts).unwrap();
        assert_eq!(map.open_mod_data().unwrap(), (true, Vec::new()));
        map
    }
}

#[test]
fn fields_are_read_from_mod_and_store_xml() {
    let t = TestMod::new("read");
    let map = t.open();
    let d = map.mod_desc().unwrap();
    assert_eq!(child_text(d, d.root(), "author"), "Jörg & Co");
    assert_eq!(localized(d, d.root(), "title"), [("en".into(), "Shed".into()), ("de".to_string(), "Schuppen".to_string())]);
    assert_eq!(localized(d, d.root(), "description"), [("en".to_string(), "A <b>shed</b>\n- nice".to_string())]);
    let items = map.store_items();
    let s = map.store_data(&items[0]).unwrap();
    assert_eq!((s.kind.as_str(), s.price.as_str(), s.category.as_str(), s.image.as_str()), ("placeable", "1000", "sheds", "store_shed.png"));
    assert_eq!(L10n::load(&map).show(&s.name).unwrap(), "Shed");
    assert!(!map.is_modified());
}

#[test]
fn edits_touch_only_their_text_and_undo_restores_every_byte() {
    let t = TestMod::new("edit");
    let mut map = t.open();
    map.edit_mod_desc("Author", None, |d| set_child_text(d, d.root(), "author", "Max & Mia")).unwrap();
    map.edit_mod_desc("Description", None, |d| set_localized(d, d.root(), "description", "en", Some("Line 1\nLine <2>"))).unwrap();
    map.edit_mod_desc("Sprache", None, |d| set_localized(d, d.root(), "title", "fr", Some("Hangar"))).unwrap();
    let item = map.store_items().remove(0);
    map.edit_store_data(&item, "Price", None, |d, s| set_child_text(d, s, "price", "2500")).unwrap();
    assert!(map.is_modified() && map.xml_files_dirty());
    assert_eq!(t.read("modDesc.xml"), DESC, "erst Speichern schreibt");
    assert_eq!(map.save_xml_files().unwrap().len(), 2);
    let expected = DESC
        .replace("Jörg &amp; Co", "Max &amp; Mia")
        .replace("A <b>shed</b>\r\n- nice", "Line 1\r\nLine <2>")
        .replace("<de>Schuppen</de>\r\n", "<de>Schuppen</de>\r\n\t\t<fr>Hangar</fr>\r\n");
    assert_eq!(t.read("modDesc.xml"), expected);
    assert_eq!(t.read("shed.xml"), SHED.replace("1000", "2500"));
    assert!(!map.xml_files_dirty());
    while map.undo() {}
    assert!(map.xml_files_dirty());
    map.save_xml_files().unwrap();
    assert_eq!((t.read("modDesc.xml"), t.read("shed.xml")), (DESC.to_string(), SHED.to_string()));
    while map.redo() {}
    map.save_xml_files().unwrap();
    assert_eq!(t.read("modDesc.xml"), expected);
}

#[test]
fn typing_in_one_field_is_one_undo_step() {
    let t = TestMod::new("typing");
    let mut map = t.open();
    let set = |map: &mut MapDocument, field, text: &str| map.edit_mod_desc("Author", Some(field), |d| set_child_text(d, d.root(), "author", text)).unwrap();
    for text in ["M", "Ma", "Max"] {
        set(&mut map, 1, text);
    }
    set(&mut map, 2, "Moritz");
    let author = |map: &MapDocument| child_text(map.mod_desc().unwrap(), map.mod_desc().unwrap().root(), "author");
    assert!(map.undo());
    assert_eq!(author(&map), "Max");
    assert!(map.undo());
    assert_eq!(author(&map), "Jörg & Co");
    assert!(!map.can_undo() && !map.is_modified(), "wieder der Stand der Datei");
}

#[test]
fn store_items_and_maps_are_added_moved_and_removed() {
    let t = TestMod::new("items");
    t.write("barn.xml", &SHED.replace("1000", "7"));
    t.write("other.xml", "<x/>");
    let mut map = t.open();
    assert!(map.add_store_item("SHED.xml").is_err(), "schon vorhanden");
    assert!(map.add_store_item("fehlt.xml").is_err() && map.add_store_item("other.xml").is_err());
    map.add_store_item("barn.xml").unwrap();
    let items = map.store_items();
    assert_eq!(map.store_data(&items[1]).unwrap().price, "7");
    map.move_mod_entry(items[1].el, false).unwrap();
    assert_eq!(map.store_items().iter().map(|i| i.xml.as_str()).collect::<Vec<_>>(), ["barn.xml", "shed.xml"]);
    let shed = map.store_items()[1].el;
    map.remove_mod_entry(shed, "Remove shop entry").unwrap();
    assert!(map.remove_mod_entry(shed, "x").is_err() && map.store_items().len() == 1);
    let root = map.mod_desc().unwrap().root();
    assert!(map.remove_mod_entry(root, "x").is_err());
    map.add_mod_map("ShedMap", "maps/map.xml").unwrap();
    assert!(map.add_mod_map("ShedMap", "").is_err() && map.add_mod_map("mit Leer", "").is_err());
    let m = map.mod_maps().remove(0);
    assert_eq!((m.id.as_str(), m.files[0].as_str(), m.title[0].1.as_str()), ("ShedMap", "maps/map.xml", "ShedMap"));
    let text = map.mod_desc().unwrap().write();
    assert!(text.contains("<!-- alt: a.xml -->") && text.find("<maps>") < text.find("<storeItems>") && text.find("<multiplayer") < text.find("<maps>"));
    while map.undo() {}
    assert_eq!(map.mod_desc().unwrap().write(), DESC);
}

#[test]
fn a_store_xml_open_in_the_placeable_toolkit_has_one_state() {
    let t = TestMod::new("shared");
    let mut map = t.open();
    let item = map.store_items().remove(0);
    let price = |map: &MapDocument| map.store_data(&map.store_items()[0]).unwrap().price;
    map.edit_store_data(&item, "Price", None, |d, s| set_child_text(d, s, "price", "2")).unwrap();
    // das Placeable Toolkit öffnet dieselbe Datei: die ungespeicherte Änderung bleibt
    map.open_placeable(&t.0.join("shed.xml"), XmlSource::User).unwrap();
    assert_eq!((price(&map).as_str(), map.placeable().unwrap().is_dirty()), ("2", true));
    map.edit_store_data(&item, "Price", None, |d, s| set_child_text(d, s, "price", "3")).unwrap();
    assert!(map.save_xml_files().unwrap().is_empty(), "gehört jetzt zur Placeable-XML");
    map.save_placeable().unwrap();
    assert!(t.read("shed.xml").contains("<price>3</price>"));
    map.undo();
    assert_eq!(price(&map), "2");
    map.undo();
    assert_eq!(price(&map), "1000");
    // andere Gebäude-XML gewählt: der offene Stand geht nicht verloren
    map.edit_store_data(&item, "Price", None, |d, s| set_child_text(d, s, "price", "4")).unwrap();
    map.set_placeable(Some(PlaceableXml::new_empty(&t.0.join("neu.xml"), "shed.i3d")));
    assert_eq!(price(&map), "4");
    map.save_xml_files().unwrap();
    assert!(t.read("shed.xml").contains("<price>4</price>"));
}

#[test]
fn changes_by_other_programs_are_never_overwritten_silently() {
    let t = TestMod::new("conflict");
    let mut map = t.open();
    let other = DESC.replace("Jörg &amp; Co", "Fremd");
    t.write("modDesc.xml", &other);
    assert!(map.refresh_xml_files().is_empty(), "ohne eigene Änderung einfach neu lesen");
    assert_eq!(map.mod_desc().unwrap().write(), other);
    map.edit_mod_desc("Version", None, |d| set_child_text(d, d.root(), "version", "2.0.0.0")).unwrap();
    t.write("modDesc.xml", DESC);
    let desc = t.0.join("modDesc.xml");
    assert_eq!(map.refresh_xml_files(), [desc.clone()]);
    assert!(map.save_xml_files().is_err());
    assert_eq!(t.read("modDesc.xml"), DESC, "nicht überschrieben");
    map.resolve_xml_conflict(&desc, false).unwrap();
    map.save_xml_files().unwrap();
    assert_eq!(t.read("modDesc.xml"), other.replace("1.0.0.0", "2.0.0.0"));
    map.edit_mod_desc("Version", None, |d| set_child_text(d, d.root(), "version", "3.0.0.0")).unwrap();
    t.write("modDesc.xml", DESC);
    map.resolve_xml_conflict(&desc, true).unwrap();
    assert_eq!(map.mod_desc().unwrap().write(), DESC);
}

#[test]
fn check_finds_missing_files_wrong_case_and_bad_names() {
    let t = TestMod::new("check");
    assert_eq!(check(&t.0, &Vec::new()).unwrap(), []);
    fs::rename(t.0.join("store_shed.dds"), t.0.join("store_Shed.dds")).unwrap();
    fs::remove_file(t.0.join("textures/wall_diffuse.dds")).unwrap();
    t.write("größe.txt", "");
    let mut map = t.open();
    map.edit_mod_desc("Version", None, |d| {
        set_child_text(d, d.root(), "version", "1.0")?;
        set_child_text(d, d.root(), "author", "")
    })
    .unwrap();
    let found = check(&t.0, &map.unsaved_xml_files()).unwrap();
    let has = |s: Severity, text: &str, file: Option<&str>| {
        assert!(found.iter().any(|f| f.severity == s && f.text.contains(text) && f.file == file.map(|n| t.0.join(n))), "{text}: {found:?}")
    };
    has(Severity::Error, "File missing: textures/wall_diffuse.png", Some("shed.i3d"));
    has(Severity::Error, "Author missing", Some("modDesc.xml"));
    has(Severity::Warning, "“store_shed.png” is called “store_Shed.dds” in the folder", Some("shed.xml"));
    has(Severity::Warning, "not have the form 1.0.0.0", Some("modDesc.xml"));
    has(Severity::Warning, "größe.txt", None);
    assert_eq!(found.len(), 5);
    let bad = t.0.with_file_name("1 Mod");
    fs::rename(&t.0, &bad).unwrap();
    assert!(check(&bad, &Vec::new()).unwrap()[0].text.contains("digit"));
    fs::rename(&bad, &t.0).unwrap();
}

#[test]
fn packing_never_replaces_a_zip_unasked() {
    let t = TestMod::new("pack");
    fs::create_dir(t.0.join(".git")).unwrap();
    t.write(".git/config", "x");
    t.write("Thumbs.db", "x");
    let paths = PathConfig::with_game_dir("C:/nonexistent");
    let zip = t.0.with_file_name("FS25_shed.zip");
    let r = pack(&t.0, &zip, false, &paths, |_, _| true).unwrap();
    assert_eq!((r.files, r.skipped.clone()), (6, vec![".git".to_string(), "Thumbs.db".to_string()]));
    let mut z = zip::ZipArchive::new(fs::File::open(&zip).unwrap()).unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut z.by_name("modDesc.xml").unwrap(), &mut text).unwrap();
    assert_eq!(text, DESC);
    assert!(z.by_name("textures/wall_diffuse.dds").is_ok(), "Schrägstriche, kein Oberordner");
    drop(z);
    fs::write(&zip, "alt").unwrap();
    assert!(pack(&t.0, &zip, false, &paths, |_, _| true).is_err());
    assert!(pack(&t.0, &zip, true, &paths, |i, _| i < 2).is_err(), "abgebrochen");
    assert_eq!(fs::read_to_string(&zip).unwrap(), "alt");
    pack(&t.0, &zip, true, &paths, |_, _| true).unwrap();
    assert!(fs::metadata(&zip).unwrap().len() > 100);
    assert_eq!(fs::read_dir(t.0.parent().unwrap()).unwrap().count(), 2, "keine Reste");
    assert!(pack(&t.0, &t.0.join("x.zip"), false, &paths, |_, _| true).is_err(), "nicht in den Mod selbst");
    assert!(matches!(pack(&t.0, &zip, true, &PathConfig::with_game_dir(t.0.parent().unwrap()), |_, _| true), Err(SceneError::ProtectedPath(_))));
}

/// Liest echte Mods, schreibt nichts: `BGE_MODS=<Ordner> cargo test -p scene real_mods -- --ignored --nocapture`
#[test]
#[ignore]
fn real_mods_survive_reading_and_editing() {
    let dir = PathBuf::from(std::env::var("BGE_MODS").expect("BGE_MODS"));
    let (mut mods, mut xmls) = (0, 0);
    for e in fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().join("modDesc.xml").is_file()) {
        mods += 1;
        let root = e.path();
        let desc = XmlFile::load(&root.join("modDesc.xml")).unwrap();
        let list = desc.doc.iter_tag("storeItem").map(|n| attribute(&desc.doc, n, "xmlFilename")).collect::<Vec<_>>();
        let files = std::iter::once(root.join("modDesc.xml")).chain(list.iter().map(|x| root.join(x)).filter(|p| p.is_file()));
        for p in files {
            xmls += 1;
            let x = XmlFile::load(&p).unwrap();
            assert_eq!(Some(x.doc.to_bytes().unwrap()), x.disk, "{}", p.display());
            // Text ändern und zurück: jedes Byte wieder wie vorher
            for n in x.doc.iter().filter(|&n| matches!(x.doc.tag(n), "author" | "de" | "en" | "price" | "category" | "image" | "name")).collect::<Vec<_>>() {
                let Some(old) = x.doc.content(n).filter(|t| !t.is_empty()) else { continue };
                let mut d = x.doc.clone();
                d.set_content(n, "neu <&>\nzwei", false).unwrap();
                let again = Document::from_xml_bytes(&d.to_bytes().unwrap()).unwrap();
                assert!(again.iter().any(|m| again.content(m).as_deref() == Some("neu <&>\nzwei")), "{}", p.display());
                d.set_content(n, &old, false).unwrap();
                if Some(d.to_bytes().unwrap()) != x.disk {
                    println!("  Schreibweise geändert in {}: <{}>", p.display(), x.doc.tag(n));
                }
            }
        }
        for f in check(&root, &Vec::new()).unwrap() {
            println!("{:?} {} [{}]", f.severity, f.text, f.file.unwrap_or(root.clone()).display());
        }
    }
    println!("{mods} Mods, {xmls} XMLs");
}
