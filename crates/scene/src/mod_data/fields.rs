//! Felder der `modDesc.xml` und der Shop-XMLs lesen und setzen.

use std::collections::BTreeMap;
use std::path::PathBuf;

use i3dxml::{Document, NodeId};

use super::Result;
use crate::{MapDocument, SceneError};

/// Sprachkürzel des Spiels, die häufigsten zuerst.
pub const LANGUAGES: [(&str, &str); 26] = [
    ("en", i18n::tn!("English")), ("de", i18n::tn!("German")), ("fr", i18n::tn!("French")), ("pl", i18n::tn!("Polish")), ("cz", i18n::tn!("Czech")), ("es", i18n::tn!("Spanish")), ("it", i18n::tn!("Italian")),
    ("nl", i18n::tn!("Dutch")), ("ru", i18n::tn!("Russian")), ("br", i18n::tn!("Portuguese (Brazil)")), ("pt", i18n::tn!("Portuguese")), ("hu", i18n::tn!("Hungarian")), ("ro", i18n::tn!("Romanian")),
    ("tr", i18n::tn!("Turkish")), ("da", i18n::tn!("Danish")), ("sv", i18n::tn!("Swedish")), ("no", i18n::tn!("Norwegian")), ("fi", i18n::tn!("Finnish")), ("uk", i18n::tn!("Ukrainian")), ("ea", i18n::tn!("Spanish (Latin America)")),
    ("jp", i18n::tn!("Japanese")), ("kr", i18n::tn!("Korean")), ("cs", i18n::tn!("Chinese (simplified)")), ("ct", i18n::tn!("Chinese (traditional)")), ("fc", i18n::tn!("French (Canada)")), ("id", i18n::tn!("Indonesian")),
];

/// Reihenfolge neu angelegter Abschnitte der `modDesc.xml`.
const DESC_ORDER: [&str; 8] = ["author", "version", "title", "description", "iconFilename", "multiplayer", "maps", "storeItems"];
/// Dasselbe für `<storeData>` und `<map>`.
const STORE_ORDER: [&str; 7] = ["name", "specs", "functions", "image", "price", "lifetime", "category"];
const MAP_ORDER: [&str; 3] = ["title", "description", "iconFilename"];

/// Dateiverweise eines `<map>`-Eintrags (Attribut, Beschriftung).
pub const MAP_FILES: [(&str, &str); 5] = [
    ("configFilename", i18n::tn!("Map XML")),
    ("defaultVehiclesXMLFilename", i18n::tn!("Vehicles")),
    ("defaultHandToolsXMLFilename", i18n::tn!("Hand tools")),
    ("defaultPlaceablesXMLFilename", i18n::tn!("Building")),
    ("defaultItemsXMLFilename", i18n::tn!("Items")),
];

/// Unterelement holen oder an der üblichen Stelle anlegen.
fn ensure_child(doc: &mut Document, parent: NodeId, tag: &str) -> Result<NodeId> {
    if let Some(c) = doc.find(parent, tag) {
        return Ok(c);
    }
    let order: &[&str] = match doc.tag(parent) {
        "modDesc" => &DESC_ORDER,
        "storeData" => &STORE_ORDER,
        "map" => &MAP_ORDER,
        _ => &[],
    };
    let before = order.iter().position(|t| *t == tag).map_or(&[][..], |i| &order[..i]);
    // hinter dem letzten Vorgänger, sonst (bekannte Tags) an den Anfang bzw. ans Ende
    let tags: Vec<&str> = doc.children(parent).map(|c| doc.tag(c)).collect();
    let index = match tags.iter().rposition(|t| before.contains(t)) {
        Some(i) => i + 1,
        None if order.contains(&tag) => 0,
        None => tags.len(),
    };
    let el = doc.create_element(tag);
    doc.insert_child(parent, index, el)?;
    Ok(el)
}

/// Text eines Unterelements (leer, wenn es fehlt oder Unterelemente hat).
pub fn child_text(doc: &Document, parent: NodeId, tag: &str) -> String {
    doc.find(parent, tag).and_then(|c| doc.content(c)).unwrap_or_default()
}

pub fn set_child_text(doc: &mut Document, parent: NodeId, tag: &str, value: &str) -> Result<()> {
    if value.is_empty() && doc.find(parent, tag).is_none() {
        return Ok(());
    }
    let el = ensure_child(doc, parent, tag)?;
    if doc.content(el).as_deref() != Some(value) {
        doc.set_content(el, value, false)?;
    }
    Ok(())
}

pub fn attribute(doc: &Document, el: NodeId, name: &str) -> String {
    doc.get(el, name).map(|v| v.into_owned()).unwrap_or_default()
}

/// Attribut setzen; ein leerer Wert entfernt es.
pub fn set_attribute(doc: &mut Document, el: NodeId, name: &str, value: &str) {
    if value.is_empty() {
        doc.remove_attr(el, name);
    } else if attribute(doc, el, name) != value {
        doc.set(el, name, value);
    }
}

/// Text je Sprache in der Reihenfolge der Datei. Text ohne Sprache (`<name>$l10n_x</name>`) hat das Kürzel `""`.
pub fn localized(doc: &Document, parent: NodeId, tag: &str) -> Vec<(String, String)> {
    let Some(el) = doc.find(parent, tag) else { return Vec::new() };
    match doc.content(el) {
        Some(t) if t.is_empty() => Vec::new(),
        Some(t) => vec![(String::new(), t)],
        None => doc.children(el).filter_map(|c| Some((doc.tag(c).to_string(), doc.content(c)?))).collect(),
    }
}

/// Text einer Sprache setzen, `None` entfernt sie. Neue Sprachen kommen hinter die vorhandenen. `lang` leer = Text ohne
/// Sprache. Beschreibungen mit Umbruch oder Markup werden als CDATA angelegt.
pub fn set_localized(doc: &mut Document, parent: NodeId, tag: &str, lang: &str, value: Option<&str>) -> Result<()> {
    if lang.is_empty() {
        return set_child_text(doc, parent, tag, value.unwrap_or_default());
    }
    if !lang.chars().all(|c| c.is_ascii_lowercase()) {
        return Err(SceneError::Invalid(t!("Not a language code: {lang}")));
    }
    let Some(value) = value else {
        if let Some(l) = doc.find(parent, tag).and_then(|el| doc.find(el, lang)) {
            doc.remove(l)?;
        }
        return Ok(());
    };
    let el = ensure_child(doc, parent, tag)?;
    if doc.content(el).is_some_and(|t| !t.is_empty()) {
        return Err(SceneError::Invalid(t!("<{tag}> contains text without a language; clear it first")));
    }
    let l = ensure_child(doc, el, lang)?;
    if doc.content(l).as_deref() != Some(value) {
        let cdata = tag == "description" || value.contains(['\n', '<', '&']);
        doc.set_content(l, value, cdata)?;
    }
    Ok(())
}

pub fn set_multiplayer(doc: &mut Document, on: bool) -> Result<()> {
    let root = doc.root();
    let el = ensure_child(doc, root, "multiplayer")?;
    set_attribute(doc, el, "supported", if on { "true" } else { "false" });
    Ok(())
}

/// Ein `<storeItem>` der `modDesc.xml`.
#[derive(Clone, Debug, PartialEq)]
pub struct StoreItem {
    pub el: NodeId,
    /// `xmlFilename`, wie es in der modDesc steht.
    pub xml: String,
    /// Datei im Mod, `None` bei Verweisen ins Basegame.
    pub path: Option<PathBuf>,
}

/// Shop-Daten aus `<storeData>` einer Fahrzeug- oder Gebäude-XML.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoreData {
    /// Wurzelelement (`vehicle`, `placeable`, …).
    pub kind: String,
    pub name: Vec<(String, String)>,
    pub price: String,
    pub category: String,
    pub image: String,
}

/// Ein `<map>` der `modDesc.xml`.
#[derive(Clone, Debug, PartialEq)]
pub struct ModMap {
    pub el: NodeId,
    pub id: String,
    pub title: Vec<(String, String)>,
    pub icon: String,
    /// Werte zu [`MAP_FILES`].
    pub files: [String; 5],
}

fn store_section(doc: &Document) -> Option<NodeId> {
    doc.find(doc.root(), "storeData")
}

impl MapDocument {
    pub fn store_items(&self) -> Vec<StoreItem> {
        let (Some(m), Some(doc)) = (self.mod_data(), self.mod_desc()) else { return Vec::new() };
        let Some(list) = doc.find(doc.root(), "storeItems") else { return Vec::new() };
        let items = doc.children(list).filter(|&c| doc.tag(c) == "storeItem");
        items.map(|el| (el, attribute(doc, el, "xmlFilename"))).map(|(el, xml)| StoreItem { el, path: m.file(&xml), xml }).collect()
    }

    /// Shop-Daten eines Eintrags; `None`, wenn die XML fehlt oder kein `<storeData>` hat (z. B. mit `parentFile`).
    pub fn store_data(&self, item: &StoreItem) -> Option<StoreData> {
        let doc = self.mod_xml(item.path.as_deref()?)?;
        let s = store_section(doc)?;
        Some(StoreData {
            kind: doc.tag(doc.root()).to_string(),
            name: localized(doc, s, "name"),
            price: child_text(doc, s, "price"),
            category: child_text(doc, s, "category"),
            image: child_text(doc, s, "image"),
        })
    }

    /// `<storeData>` einer Shop-XML bearbeiten.
    pub fn edit_store_data(&mut self, item: &StoreItem, label: &str, merge: Option<u64>, f: impl FnOnce(&mut Document, NodeId) -> Result<()>) -> Result<()> {
        let path = item.path.clone().ok_or_else(|| SceneError::Invalid(t!("{} is not in the mod", item.xml)))?;
        self.edit_mod_xml(&path, label, merge, |d| {
            let s = store_section(d).ok_or_else(|| SceneError::Invalid(t!("The XML has no <storeData> section").into()))?;
            f(d, s)
        })
    }

    /// Shop-Eintrag für eine XML im Mod anlegen.
    pub fn add_store_item(&mut self, xml: &str) -> Result<()> {
        let xml = xml.trim().replace('\\', "/");
        let known = self.store_items().iter().any(|i| i.xml.eq_ignore_ascii_case(&xml));
        let file = self.mod_data().and_then(|m| m.file(&xml));
        if known {
            return Err(SceneError::Invalid(t!("{xml} is already in the shop entries")));
        }
        if let Some(f) = file.filter(|_| !xml.starts_with('$')) {
            let doc = crate::document::load_xml(&f)?;
            if store_section(&doc).is_none() && doc.find(doc.root(), "parentFile").is_none() {
                return Err(SceneError::Invalid(t!("{xml} is not a shop XML (no <storeData>)")));
            }
        }
        self.edit_mod_desc(t!("Add shop entry"), None, |d| {
            let list = ensure_child(d, d.root(), "storeItems")?;
            let el = d.create_element_with("storeItem", &[("xmlFilename", &xml)]);
            Ok(d.append_child(list, el)?)
        })?;
        self.load_store_xmls();
        Ok(())
    }

    /// Element eines Shop-Eintrags oder einer Map entfernen. Die Dateien bleiben.
    pub fn remove_mod_entry(&mut self, el: NodeId, label: &str) -> Result<()> {
        self.edit_mod_desc(label, None, |d| {
            check_entry(d, el)?;
            Ok(d.remove(el)?)
        })
    }

    /// Eintrag um eine Stelle nach oben oder unten schieben.
    pub fn move_mod_entry(&mut self, el: NodeId, down: bool) -> Result<()> {
        self.edit_mod_desc(t!("Move entry"), None, |d| {
            check_entry(d, el)?;
            let parent = d.parent(el).expect("geprüft");
            let list: Vec<NodeId> = d.children(parent).collect();
            let i = list.iter().position(|&c| c == el).expect("Kind");
            let target = if down { i + 1 } else { i.wrapping_sub(1) };
            if target < list.len() {
                d.move_node(el, parent, target)?;
            }
            Ok(())
        })
    }

    pub fn mod_maps(&self) -> Vec<ModMap> {
        let Some(doc) = self.mod_desc() else { return Vec::new() };
        let Some(list) = doc.find(doc.root(), "maps") else { return Vec::new() };
        doc.children(list)
            .filter(|&c| doc.tag(c) == "map")
            .map(|el| ModMap {
                el,
                id: attribute(doc, el, "id"),
                title: localized(doc, el, "title"),
                icon: child_text(doc, el, "iconFilename"),
                files: MAP_FILES.map(|(a, _)| attribute(doc, el, a)),
            })
            .collect()
    }

    /// Map-Eintrag anlegen; `config` ist die Map-XML im Mod.
    pub fn add_mod_map(&mut self, id: &str, config: &str) -> Result<()> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(SceneError::Invalid(t!("The map ID consists of letters without umlauts, digits and _").into()));
        }
        if self.mod_maps().iter().any(|m| m.id == id) {
            return Err(SceneError::Invalid(t!("The map ID “{id}” already exists")));
        }
        let config = config.trim().replace('\\', "/");
        self.edit_mod_desc(t!("Add map"), None, |d| {
            let list = ensure_child(d, d.root(), "maps")?;
            let el = d.create_element_with("map", &[("id", id), ("className", "Mission00"), ("filename", "$dataS/scripts/mission00.lua")]);
            d.append_child(list, el)?;
            set_attribute(d, el, "configFilename", &config);
            set_localized(d, el, "title", "en", Some(id))
        })
    }
}

fn check_entry(d: &Document, el: NodeId) -> Result<()> {
    if el.index() >= d.slot_count() || d.is_removed(el) || !d.is_element(el) || !matches!(d.tag(el), "storeItem" | "map") || d.parent(el).is_none() {
        return Err(SceneError::Invalid(t!("The entry no longer exists").into()));
    }
    Ok(())
}

/// Texte zu `$l10n_…` aus der `modDesc.xml` und ihren Sprachdateien (nur zur Anzeige).
#[derive(Clone, Debug, Default)]
pub struct L10n(BTreeMap<String, String>);

impl L10n {
    /// Sprache der Oberfläche vor Englisch vor allem anderen.
    pub fn load(map: &MapDocument) -> L10n {
        let mut out = BTreeMap::new();
        let (Some(m), Some(doc)) = (map.mod_data(), map.mod_desc()) else { return L10n::default() };
        let Some(l) = doc.find(doc.root(), "l10n") else { return L10n::default() };
        for t in doc.children(l).filter(|&c| doc.tag(c) == "text") {
            let lang = [i18n::language().code(), "en"].iter().find_map(|l| doc.find(t, l)).or_else(|| doc.children(t).next());
            if let Some(v) = lang.and_then(|c| doc.content(c)) {
                out.insert(attribute(doc, t, "name"), v);
            }
        }
        if let Some(prefix) = m.file(&attribute(doc, l, "filenamePrefix")) {
            for lang in [i18n::language().code(), "en"] {
                let mut file = prefix.clone().into_os_string();
                file.push(format!("_{lang}.xml"));
                let Some(d) = std::fs::read(file).ok().and_then(|b| Document::from_xml_bytes(&b).ok()) else { continue };
                for n in d.iter() {
                    // zwei Schreibweisen: <e k="…" v="…"/> und <text name="…" text="…"/>
                    let pair = d.get(n, "k").zip(d.get(n, "v")).or_else(|| d.get(n, "name").zip(d.get(n, "text")));
                    if let Some((k, v)) = pair {
                        out.entry(k.into_owned()).or_insert_with(|| v.into_owned());
                    }
                }
            }
        }
        L10n(out)
    }

    /// Anzeigetext zu Texten je Sprache.
    pub fn show(&self, texts: &[(String, String)]) -> Option<String> {
        let pick = [i18n::language().code(), "en", ""].iter().find_map(|l| texts.iter().find(|t| t.0 == *l)).or_else(|| texts.first())?;
        let key = pick.1.strip_prefix("$l10n_");
        Some(key.and_then(|k| self.0.get(k)).unwrap_or(&pick.1).clone())
    }
}
