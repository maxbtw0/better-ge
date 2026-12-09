//! Startzustände der Felder (`fields.xml`, im Map-XML als `<fields filename=…/>`).
//!
//! ```xml
//! <map><fields>
//!   <field fieldId="3" weedState="0">
//!     <fruit type="WHEAT" growthState="HARVESTREADY"/>
//!     <ground type="HARVEST_READY" angle="0" />
//!     <spray type="NONE" level="0" />
//!   </field>
//! ```
//! Ohne `<field>`-Eintrag hat ein Feld **keine Startfrucht** (Standard). `fieldId` = Position unter der
//! Feld-Wurzel + 1 [H, mapUS: Ids 2–5]. Fruchtnamen = `<fruitType name>` der Foliage-XMLs in Großbuchstaben,
//! Wachstumszustände = `<foliageState name>` in Großbuchstaben (mapUS: `HARVESTREADY`, `HARVESTED`) [H].

use std::path::{Path, PathBuf};

use i3dxml::Document;

use crate::document::MapDocument;
use crate::paths::PathConfig;
use crate::{NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Bodentypen laut `shared/xml/schema/fields.xsd` [V].
pub const GROUND_TYPES: &[&str] = &[
    "CULTIVATED",
    "STUBBLE_TILLAGE",
    "SEEDBED",
    "ROLLED_SEEDBED",
    "PLOWED",
    "RIDGE",
    "SOWN",
    "DIRECT_SOWN",
    "PLANTED",
    "RIDGE_SOWN",
    "ROLLER_LINES",
    "HARVEST_READY",
    "HARVEST_READY_OTHER",
    "GRASS",
    "GRASS_CUT",
];

/// Startzustand eines Felds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldStart {
    /// Fruchttyp (z. B. `WHEAT`); `UNKNOWN` = nur Boden, keine Frucht (Basegame-Muster).
    pub fruit: String,
    pub growth_state: Option<String>,
    pub ground: Option<String>,
}

/// Wählbare Frucht.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FruitChoice {
    pub name: String,
    pub states: Vec<String>,
}

/// Geladene `fields.xml` (verlustfrei, Änderungen nur an `<field>`-Einträgen).
pub struct FieldsConfig {
    pub path: PathBuf,
    doc: Document,
    pub dirty: bool,
}

const EMPTY: &str = "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"no\" ?>\n<map>\n    <fields>\n    </fields>\n</map>\n";

impl FieldsConfig {
    pub fn load(path: &Path) -> Result<FieldsConfig> {
        let bytes = std::fs::read(path).map_err(|e| SceneError::Io { path: path.to_path_buf(), source: e })?;
        let doc = Document::from_bytes(&bytes).map_err(|e| SceneError::Invalid(format!("{}: {e}", path.display())))?;
        Ok(FieldsConfig { path: path.to_path_buf(), doc, dirty: false })
    }

    /// Neue, leere Datei (wird erst beim Speichern geschrieben).
    pub fn new_empty(path: &Path) -> FieldsConfig {
        FieldsConfig { path: path.to_path_buf(), doc: Document::parse(EMPTY).expect("gültig"), dirty: true }
    }

    fn fields_el(&self) -> Option<NodeId> {
        self.doc.find(self.doc.root(), "fields")
    }

    fn field_el(&self, id: u32) -> Option<NodeId> {
        let f = self.fields_el()?;
        self.doc.children(f).find(|&c| self.doc.tag(c) == "field" && self.doc.get_raw(c, "fieldId").and_then(|v| v.trim().parse().ok()) == Some(id))
    }

    /// Alle `fieldId`s mit Eintrag.
    pub fn ids(&self) -> Vec<u32> {
        let Some(f) = self.fields_el() else { return Vec::new() };
        self.doc.children(f).filter(|&c| self.doc.tag(c) == "field").filter_map(|c| self.doc.get_raw(c, "fieldId")?.trim().parse().ok()).collect()
    }

    pub fn get(&self, id: u32) -> Option<FieldStart> {
        let el = self.field_el(id)?;
        let d = &self.doc;
        let fruit = d.find(el, "fruit");
        let ground = d.find(el, "ground");
        Some(FieldStart {
            fruit: fruit.and_then(|f| d.get(f, "type")).map(|s| s.into_owned()).unwrap_or_else(|| "UNKNOWN".into()),
            growth_state: fruit.and_then(|f| d.get(f, "growthState")).map(|s| s.into_owned()),
            ground: ground.and_then(|g| d.get(g, "type")).map(|s| s.into_owned()),
        })
    }

    /// Setzt den Startzustand (`None` = Eintrag entfernen = keine Startfrucht). Andere Attribute/Kinder eines
    /// bestehenden Eintrags (weedState, spray, …) bleiben erhalten.
    pub fn set(&mut self, id: u32, start: Option<&FieldStart>) -> Result<()> {
        let err = |e: i3dxml::EditError| SceneError::Invalid(format!("fields.xml: {e}"));
        let existing = self.field_el(id);
        let Some(start) = start else {
            if let Some(el) = existing {
                self.doc.remove(el).map_err(err)?;
                self.dirty = true;
            }
            return Ok(());
        };
        if existing.and_then(|_| self.get(id)).as_ref() == Some(start) {
            return Ok(());
        }
        let fields = match self.fields_el() {
            Some(f) => f,
            None => {
                let f = self.doc.create_element("fields");
                let root = self.doc.root();
                self.doc.append_child(root, f).map_err(err)?;
                f
            }
        };
        let el = match existing {
            Some(e) => e,
            None => {
                // nach fieldId sortiert einfügen
                let at = self
                    .doc
                    .children(fields)
                    .take_while(|&c| self.doc.get_raw(c, "fieldId").and_then(|v| v.trim().parse::<u32>().ok()).is_some_and(|v| v < id))
                    .count();
                let e = self.doc.create_element_with("field", &[("fieldId", &id.to_string())]);
                self.doc.insert_child(fields, at, e).map_err(err)?;
                e
            }
        };
        let child = |doc: &mut Document, tag: &str, index: usize| -> std::result::Result<NodeId, i3dxml::EditError> {
            if let Some(c) = doc.find(el, tag) {
                return Ok(c);
            }
            let c = doc.create_element(tag);
            let n = doc.children(el).count();
            doc.insert_child(el, index.min(n), c)?;
            Ok(c)
        };
        let fruit = child(&mut self.doc, "fruit", 0).map_err(err)?;
        self.doc.set(fruit, "type", &start.fruit);
        match &start.growth_state {
            Some(g) => self.doc.set(fruit, "growthState", g),
            None => {
                self.doc.remove_attr(fruit, "growthState");
            }
        }
        match &start.ground {
            Some(g) => {
                let ground = child(&mut self.doc, "ground", 1).map_err(err)?;
                self.doc.set(ground, "type", g);
                if self.doc.get_raw(ground, "angle").is_none() {
                    self.doc.set(ground, "angle", "0");
                }
            }
            None => {
                if let Some(g) = self.doc.find(el, "ground") {
                    self.doc.remove(g).map_err(err)?;
                }
            }
        }
        self.dirty = true;
        Ok(())
    }

    /// Schreibt die Datei (nicht in geschützte Ordner).
    pub fn save(&mut self, paths: &PathConfig) -> Result<()> {
        if paths.is_protected(&self.path) {
            return Err(SceneError::ProtectedPath(self.path.clone()));
        }
        let bytes = self.doc.to_bytes().map_err(|e| SceneError::Invalid(format!("fields.xml: {e}")))?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| SceneError::Io { path: dir.to_path_buf(), source: e })?;
        }
        crate::document::write_atomic(&self.path, &bytes)?;
        self.dirty = false;
        Ok(())
    }
}

/// Map-XML (enthält `<fields filename>`) und aufgelöster Pfad der fields.xml – gesucht im Ordner der i3d und bis
/// zu zwei Ebenen darüber; relative Pfade gelten ab dem Mod-Ordner (mit `modDesc.xml`) bzw. dem Map-XML-Ordner.
pub fn find_fields_config(map: &MapDocument) -> Option<(PathBuf, PathBuf)> {
    let i3d = map.path()?;
    let mut dir = i3d.parent()?.to_path_buf();
    for _ in 0..3 {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            let mut xmls: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml"))).collect();
            xmls.sort();
            for x in xmls {
                let Ok(bytes) = std::fs::read(&x) else { continue };
                if bytes.len() > 2_000_000 {
                    continue;
                }
                let Ok(doc) = Document::from_bytes(&bytes) else { continue };
                if doc.tag(doc.root()) != "map" {
                    continue;
                }
                let Some(f) = doc.find(doc.root(), "fields") else { continue };
                let Some(name) = doc.get(f, "filename") else { continue };
                return Some((x.clone(), resolve_config_path(map.path_config(), &x, &name)));
            }
        }
        dir = dir.parent()?.to_path_buf();
    }
    None
}

fn resolve_config_path(paths: &PathConfig, map_xml: &Path, name: &str) -> PathBuf {
    if name.starts_with("$data") || Path::new(name).is_absolute() {
        return paths.resolve(Path::new(""), name);
    }
    // Mod-Ordner = nächster Vorfahre mit modDesc.xml
    let mut d = map_xml.parent();
    while let Some(dir) = d {
        if dir.join("modDesc.xml").exists() {
            return dir.join(name);
        }
        d = dir.parent();
    }
    map_xml.parent().unwrap_or(Path::new("")).join(name)
}

/// Früchte der Map: FoliageTypes aller FoliageMultiLayer, deren Foliage-XML ein `<fruitType>` hat.
pub fn fruit_choices(map: &MapDocument) -> Vec<FruitChoice> {
    let Some(fs) = map.foliage_system() else { return Vec::new() };
    let mut out: Vec<FruitChoice> = Vec::new();
    for ml in &fs.multi_layers {
        for t in &ml.types {
            let Some(xml) = &t.xml else { continue };
            let Ok(doc) = Document::load(xml) else { continue };
            let root = doc.root();
            let Some(ft) = doc.find(root, "fruitType") else { continue };
            let name = doc.get(ft, "name").map_or_else(|| t.name.clone(), |s| s.into_owned()).to_uppercase();
            let states = doc
                .find(root, "foliageLayer")
                .map(|l| doc.children(l).filter(|&c| doc.tag(c) == "foliageState").filter_map(|c| doc.get(c, "name").map(|s| s.to_uppercase())).collect())
                .unwrap_or_default();
            if !out.iter().any(|f| f.name == name) {
                out.push(FruitChoice { name, states });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"no\" ?>\n<map>\n    <fields>\n        <field fieldId=\"2\" weedState=\"0\">\n            <fruit type=\"BARLEY\" growthState=\"HARVESTED\"/>\n            <ground type=\"HARVEST_READY\" angle=\"0\" />\n            <spray type=\"NONE\" level=\"0\" />\n        </field>\n    </fields>\n</map>\n";

    #[test]
    fn read_set_remove_roundtrip() {
        let dir = std::env::temp_dir().join("bettereditor_fields_cfg");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("fields.xml");
        std::fs::write(&p, XML).unwrap();
        let mut c = FieldsConfig::load(&p).unwrap();
        assert_eq!(c.get(2).unwrap(), FieldStart { fruit: "BARLEY".into(), growth_state: Some("HARVESTED".into()), ground: Some("HARVEST_READY".into()) });
        assert_eq!(c.get(1), None, "Standard: keine Startfrucht");
        // unverändert speichern = byte-identisch
        c.dirty = true;
        c.save(&PathConfig { data_dir: dir.join("nope"), protected_dirs: vec![dir.join("nope")] }).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), XML.as_bytes());
        let w = FieldStart { fruit: "WHEAT".into(), growth_state: Some("HARVESTREADY".into()), ground: Some("HARVEST_READY".into()) };
        c.set(1, Some(&w)).unwrap();
        c.set(2, Some(&FieldStart { fruit: "CANOLA".into(), growth_state: None, ground: None })).unwrap();
        assert_eq!(c.ids(), vec![1, 2], "sortiert eingefügt");
        assert_eq!(c.get(1).unwrap(), w);
        let s2 = c.get(2).unwrap();
        assert_eq!((s2.fruit.as_str(), s2.growth_state, s2.ground), ("CANOLA", None, None));
        let text = String::from_utf8_lossy(&c.doc.to_bytes().unwrap()).into_owned();
        assert!(text.contains("weedState=\"0\"") && text.contains("<spray"), "Rest bleibt: {text}");
        c.set(1, None).unwrap();
        assert_eq!(c.ids(), vec![2]);
    }

    #[test]
    fn map_us_config_and_fruits() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let map = MapDocument::open_with(&p, crate::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let fruits = fruit_choices(&map);
        let wheat = fruits.iter().find(|f| f.name == "WHEAT").expect("WHEAT");
        assert!(wheat.states.contains(&"HARVESTREADY".to_string()) && wheat.states.contains(&"HARVESTED".to_string()));
        assert!(!fruits.iter().any(|f| f.name == "STONE"), "Steine sind keine Frucht");
    }
}
