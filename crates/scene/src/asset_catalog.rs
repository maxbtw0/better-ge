//! Asset-Katalog: Kaufobjekte und Karten-Props des Basegames, Inhalte des geöffneten Mods und ein eigener Asset-Ordner.
//!
//! Kaufobjekte stehen in XMLs mit `<storeData>` (Name, Vorschaubild, Kategorie bzw. Baumenü-Reiter) und
//! `<base><filename>` (i3d). Varianten erben über `<parentFile>` und überschreiben einzelne Werte.
//! Die Spieltexte (`$l10n_…`) des Basegames liegen in einem verschlüsselten Archiv: Der Name entsteht dann aus dem
//! Dateinamen, die Suche kennt zusätzlich deutsche Begriffe.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use i3dxml::{Document, NodeId};
use rayon::prelude::*;

use crate::paths::{lexical, mod_root};
use crate::PathConfig;

/// Ordner für gespeicherte Prefabs neben der Map.
pub const PREFAB_DIR: &str = "prefabs";
/// Ordner für Dateien, die aus dem Asset-Ordner in die Map übernommen wurden.
pub const INSTALL_DIR: &str = "assets";

const MAX_DEPTH: usize = 16;

/// Woraus sich ein eigener Mod machen lässt (siehe [`crate::new_mod`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    Vehicle,
    Building,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub category: String,
    /// Unterkategorie (leer = direkt in der Kategorie).
    pub group: String,
    pub file: PathBuf,
    /// Nur dieser Node der Datei (GE-Indexpfad `1|0`), z. B. ein Busch aus einer Sammeldatei.
    pub node: Option<String>,
    /// Mitgeliefertes Vorschaubild; die Datei kann als `.dds` statt `.png` vorliegen.
    pub image: Option<PathBuf>,
    /// Store-XML.
    pub xml: Option<PathBuf>,
    /// Fahrzeug oder Gebäude des Basegames; sonst `None` (Paletten, Pflanzen, Props …).
    pub kind: Option<ObjectKind>,
    /// Normalisierter Suchtext.
    search: String,
}

impl Asset {
    /// Eindeutiger Schlüssel: Datei, bei einem einzelnen Node `datei#indexpfad`.
    pub fn id(&self) -> String {
        let file = self.file.to_string_lossy().replace('\\', "/");
        match &self.node {
            Some(node) => format!("{file}#{node}"),
            None => file,
        }
    }

    /// Alle Wörter von `query` kommen in Name, Marke, Kategorie, Dateiname oder deutschen Begriffen vor.
    pub fn matches(&self, query: &str) -> bool {
        fold(query).split_whitespace().all(|word| self.search.contains(word))
    }

    fn new(name: String, category: &str, group: &str, file: PathBuf) -> Asset {
        Asset { name, category: category.into(), group: group.into(), file, node: None, image: None, xml: None, kind: None, search: String::new() }
    }

    fn index(mut self, extra: &str) -> Asset {
        let stem = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let file = stem(&self.file);
        let xml = self.xml.as_deref().map(stem).unwrap_or_default();
        let words = humanize(&format!("{file} {xml} {extra} {}", self.name)).to_lowercase();
        let german: HashSet<&str> = GERMAN.iter().filter(|(en, _)| words.split(' ').any(|w| w == *en || w.strip_suffix('s') == Some(en))).map(|(_, de)| *de).collect();
        let german: Vec<&str> = german.into_iter().collect();
        self.search = fold(&format!("{} {} {} {file} {xml} {words} {}", self.name, self.category, self.group, german.join(" ")));
        self
    }
}

/// Kleinbuchstaben, Umlaute ausgeschrieben.
fn fold(s: &str) -> String {
    s.to_lowercase().replace('ä', "ae").replace('ö', "oe").replace('ü', "ue").replace('ß', "ss")
}

/// `farmHouse01_big` → `Farm House 01 Big`.
pub fn humanize(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if matches!(c, '_' | '-' | ' ') {
            if !out.ends_with(' ') {
                out.push(' ');
            }
            continue;
        }
        let prev = i.checked_sub(1).map(|p| chars[p]);
        let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
        let split = prev.is_some_and(|p| {
            (c.is_uppercase() && (p.is_lowercase() || p.is_ascii_digit() || (p.is_uppercase() && next_lower)))
                || (c.is_ascii_digit() && p.is_alphabetic())
        });
        if split && !out.ends_with(' ') {
            out.push(' ');
        }
        if out.is_empty() || out.ends_with(' ') {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

/// Englische Wörter der Dateinamen → deutsche Suchbegriffe.
const GERMAN: &[(&str, &str)] = &[
    ("barn", "scheune stall"), ("shed", "schuppen halle unterstand"), ("house", "haus"), ("farmhouse", "wohnhaus bauernhaus"), ("garage", "garage"),
    ("silo", "silo"), ("greenhouse", "gewaechshaus"), ("fence", "zaun"), ("gate", "tor"), ("door", "tuer"), ("wall", "wand mauer"),
    ("bench", "bank sitzbank"), ("table", "tisch"), ("chair", "stuhl"), ("lamp", "lampe laterne"), ("light", "licht lampe beleuchtung"),
    ("lantern", "laterne"), ("tree", "baum"), ("bush", "busch strauch"), ("flower", "blume"), ("pot", "topf"), ("stone", "stein"), ("rock", "fels stein"),
    ("wood", "holz"), ("log", "baumstamm holz"), ("water", "wasser"), ("tank", "tank"), ("well", "brunnen"), ("tower", "turm"), ("bridge", "bruecke"),
    ("street", "strasse"), ("road", "strasse"), ("sign", "schild"), ("trash", "muell"), ("garbage", "muell"), ("bin", "tonne eimer"), ("can", "tonne kanister"),
    ("barrel", "fass"), ("crate", "kiste"), ("box", "kiste karton"), ("pallet", "palette"), ("bale", "ballen"), ("hay", "heu"), ("straw", "stroh"),
    ("grass", "gras"), ("cow", "kuh"), ("pig", "schwein"), ("sheep", "schaf"), ("horse", "pferd"), ("chicken", "huhn"), ("goat", "ziege"), ("dog", "hund"),
    ("bee", "biene"), ("beehive", "bienenstock"), ("mill", "muehle"), ("sawmill", "saegewerk"), ("bakery", "baeckerei"), ("dairy", "molkerei"),
    ("carpenter", "schreinerei tischlerei"), ("factory", "fabrik"), ("workshop", "werkstatt"), ("shop", "laden geschaeft"), ("store", "laden geschaeft"),
    ("station", "station"), ("gas", "tankstelle gas"), ("church", "kirche"), ("school", "schule"), ("boat", "boot"), ("ship", "schiff"), ("car", "auto"),
    ("tractor", "traktor schlepper"), ("truck", "lkw"), ("trailer", "anhaenger"), ("harvester", "ernter drescher"), ("plow", "pflug"), ("mower", "maehwerk"),
    ("manure", "mist guelle"), ("slurry", "guelle"), ("fertilizer", "duenger"), ("seed", "saatgut"), ("oak", "eiche"), ("beech", "buche"), ("birch", "birke"),
    ("pine", "kiefer"), ("spruce", "fichte"), ("maple", "ahorn"), ("poplar", "pappel"), ("willow", "weide"), ("apple", "apfel"), ("cherry", "kirsche"),
    ("walnut", "walnuss"), ("linden", "linde"), ("grape", "wein rebe traube"), ("olive", "olive"), ("rice", "reis"), ("umbrella", "schirm"), ("parasol", "sonnenschirm"),
    ("playground", "spielplatz"), ("swing", "schaukel"), ("slide", "rutsche"), ("statue", "statue"), ("fountain", "springbrunnen"), ("solar", "solar photovoltaik"),
    ("wind", "wind"), ("turbine", "windrad"), ("generator", "generator"), ("scale", "waage"), ("weighing", "waage"), ("bunker", "fahrsilo"), ("tool", "werkzeug"),
    ("shelf", "regal"), ("ladder", "leiter"), ("bucket", "eimer schaufel"), ("wheel", "rad"), ("tire", "reifen"), ("pipe", "rohr"), ("cable", "kabel"),
    ("pylon", "strommast"), ("pole", "mast"), ("container", "container"), ("bus", "bus"), ("tent", "zelt"), ("flag", "fahne"), ("mailbox", "briefkasten"),
    ("hydrant", "hydrant"), ("bicycle", "fahrrad"), ("bike", "fahrrad"), ("path", "weg"), ("doghouse", "hundehuette"), ("pond", "teich"), ("bank", "bank"),
];

/// Reiter des Baumenüs (`<brush>`): Kategorie, Reiter → Kategorie, Gruppe.
const BRUSHES: &[(&str, &str, &str, &str)] = &[
    ("buildings", "farmhouses", i18n::tn!("Building"), i18n::tn!("Residential buildings")),
    ("buildings", "sheds", i18n::tn!("Building"), i18n::tn!("Halls and sheds")),
    ("buildings", "silos", i18n::tn!("Building"), i18n::tn!("Silos")),
    ("buildings", "siloExtensions", i18n::tn!("Building"), i18n::tn!("Silo extensions")),
    ("buildings", "containers", i18n::tn!("Building"), i18n::tn!("Tanks")),
    ("buildings", "tools", i18n::tn!("Building"), i18n::tn!("Workshop and service")),
    ("buildings", "constructibles", i18n::tn!("Building"), i18n::tn!("Construction kits")),
    ("production", "factories", i18n::tn!("Production"), i18n::tn!("Factories")),
    ("production", "greenhouses", i18n::tn!("Production"), i18n::tn!("Greenhouses")),
    ("production", "generators", i18n::tn!("Production"), i18n::tn!("Energy")),
    ("production", "sellingPoints", i18n::tn!("Production"), i18n::tn!("Selling points")),
    ("production", "cultivation", i18n::tn!("Production"), i18n::tn!("Attachment")),
    ("animals", "cows", i18n::tn!("Animals"), i18n::tn!("Cows")),
    ("animals", "pigs", i18n::tn!("Animals"), i18n::tn!("Pigs")),
    ("animals", "sheeps", i18n::tn!("Animals"), i18n::tn!("Sheep and goats")),
    ("animals", "horses", i18n::tn!("Animals"), i18n::tn!("Horses")),
    ("animals", "chickens", i18n::tn!("Animals"), i18n::tn!("Chickens")),
    ("animals", "bees", i18n::tn!("Animals"), i18n::tn!("Bees")),
    ("animals", "others", i18n::tn!("Animals"), i18n::tn!("Other##animals")),
    ("decoration", "decoration", i18n::tn!("Decoration"), i18n::tn!("Decoration")),
    ("decoration", "lights", i18n::tn!("Decoration"), i18n::tn!("Lighting")),
    ("decoration", "newFences", i18n::tn!("Decoration"), i18n::tn!("Fences and gates")),
    ("decoration", "fences", i18n::tn!("Decoration"), i18n::tn!("Fences and gates")),
    ("decoration", "uncategorized", i18n::tn!("Decoration"), i18n::tn!("Other##animals")),
    ("landscaping", "trees", i18n::tn!("Landscape"), i18n::tn!("Trees")),
    ("landscaping", "plants", i18n::tn!("Landscape"), i18n::tn!("Bushes and plants")),
];

/// Shop-Kategorien der Fahrzeuge → Gruppe.
const VEHICLES: &[(&str, &str)] = &[
    ("tractorsS", i18n::tn!("Tractors (small)")), ("tractorsM", i18n::tn!("Tractors (medium)")), ("tractorsL", i18n::tn!("Tractors (large)")), ("cars", i18n::tn!("Cars")), ("trucks", "LKW"),
    ("miscDrivables", i18n::tn!("Other vehicles")), ("harvesters", i18n::tn!("Combine harvesters")), ("cutters", i18n::tn!("Headers")), ("cornHeaders", i18n::tn!("Headers")), ("specialHeaders", i18n::tn!("Headers")),
    ("cutterTrailers", i18n::tn!("Header trailers")), ("forageHarvesters", i18n::tn!("Forage harvesters")), ("forageHarvesterCutters", i18n::tn!("Forage harvesters")), ("forageHarvesterCutterTrailers", i18n::tn!("Forage harvesters")),
    ("trailers", i18n::tn!("Trailers")), ("trailersSemi", i18n::tn!("Semi-trailers")), ("trailersFlatbed", i18n::tn!("Trailers")), ("trailersChangingSystem", i18n::tn!("Trailers")), ("lowloaders", i18n::tn!("Low loaders")),
    ("augerWagons", i18n::tn!("Auger wagons")), ("loaderWagons", i18n::tn!("Loading wagons")), ("animalTransport", i18n::tn!("Animal transport")), ("plows", i18n::tn!("Plows")), ("cultivators", i18n::tn!("Cultivators")),
    ("discHarrows", i18n::tn!("Disc harrows")), ("powerHarrows", i18n::tn!("Power harrows")), ("subsoilers", i18n::tn!("Subsoilers")), ("spaders", i18n::tn!("Spaders")), ("rollers", i18n::tn!("Rollers")),
    ("mulchers", i18n::tn!("Mulchers")), ("weeders", i18n::tn!("Harrows and hoes")), ("stonePickers", i18n::tn!("Stone pickers")), ("seeders", i18n::tn!("Seeders")), ("planters", i18n::tn!("Planters")),
    ("sprayers", i18n::tn!("Sprayers")), ("fertilizerSpreaders", i18n::tn!("Fertilizer spreaders")), ("manureSpreaders", i18n::tn!("Manure spreaders")), ("slurryTanks", i18n::tn!("Slurry equipment")), ("slurryTools", i18n::tn!("Slurry equipment")),
    ("slurryTransport", i18n::tn!("Slurry equipment")), ("mowers", i18n::tn!("Mowers")), ("tedders", i18n::tn!("Tedders")), ("windrowers", i18n::tn!("Windrowers")), ("grasslandCare", i18n::tn!("Grassland care")),
    ("balers", i18n::tn!("Balers")), ("balersRound", i18n::tn!("Balers")), ("balersSquare", i18n::tn!("Balers")), ("baleWrappers", i18n::tn!("Bale equipment")), ("baleLoaders", i18n::tn!("Bale equipment")),
    ("balingMisc", i18n::tn!("Bale equipment")), ("forageMixers", i18n::tn!("Mixer wagons")), ("strawBlowers", i18n::tn!("Straw blowers")), ("frontLoaders", i18n::tn!("Front loader")), ("frontLoaderTools", i18n::tn!("Front loader")),
    ("frontLoaderVehicles", i18n::tn!("Front loader")), ("wheelLoaderVehicles", i18n::tn!("Wheel loaders")), ("wheelLoaderTools", i18n::tn!("Wheel loaders")), ("teleLoaderVehicles", i18n::tn!("Telehandlers")),
    ("teleLoaderTools", i18n::tn!("Telehandlers")), ("skidSteerVehicles", i18n::tn!("Skid steers")), ("skidSteerTools", i18n::tn!("Skid steers")), ("forklifts", i18n::tn!("Forklifts")), ("belts", i18n::tn!("Conveyors")),
    ("weights", i18n::tn!("Weights")), ("winterEquipment", i18n::tn!("Winter service")), ("leveler", i18n::tn!("Silage equipment")), ("silocompaction", i18n::tn!("Silage equipment")), ("woodChippers", i18n::tn!("Forestry")), ("woodTransport", i18n::tn!("Forestry")),
    ("potatoHarvesting", i18n::tn!("Potatoes and beets")), ("potatoPlanting", i18n::tn!("Potatoes and beets")), ("beetHarvesters", i18n::tn!("Potatoes and beets")),
    ("beetHarvesterCutters", i18n::tn!("Potatoes and beets")), ("beetLoading", i18n::tn!("Potatoes and beets")), ("fillableTanks", i18n::tn!("Tanks")), ("dieselTanks", i18n::tn!("Tanks")), ("waterTanks", i18n::tn!("Tanks")),
    ("seedTanks", i18n::tn!("Tanks")), ("vegetableHarvesters", i18n::tn!("Vegetables")), ("vegetablePlanters", i18n::tn!("Vegetables")), ("spinachHarvesters", i18n::tn!("Vegetables")), ("peaHarvesters", i18n::tn!("Vegetables")),
    ("greenBeanHarvesters", i18n::tn!("Vegetables")), ("grapeTools", i18n::tn!("Grapes and olives")), ("grapeHarvesters", i18n::tn!("Grapes and olives")), ("grapeTrailers", i18n::tn!("Grapes and olives")), ("oliveHarvesters", i18n::tn!("Grapes and olives")),
    ("cottonHarvesters", i18n::tn!("Cotton")), ("cottonTransport", i18n::tn!("Cotton")), ("sugarcaneHarvesters", i18n::tn!("Sugarcane")), ("sugarcanePlanters", i18n::tn!("Sugarcane")), ("sugarcaneTransport", i18n::tn!("Sugarcane")),
    ("ricePlanters", i18n::tn!("Rice")), ("riceHarvesters", i18n::tn!("Rice")),
];

fn vehicle_group(category: &str) -> String {
    let first = category.split_whitespace().next().unwrap_or_default();
    match VEHICLES.iter().find(|(key, _)| *key == first) {
        Some((_, group)) => (*group).into(),
        None if first.starts_with("forestry") => i18n::tn!("Forestry").into(),
        None if first.starts_with("pallet") || first.starts_with("bigbag") => i18n::tn!("Pallets").into(),
        None => i18n::tn!("Other##animals").into(),
    }
}

// ------------------------------------------------------------------ Store-XML

/// Werte einer Store-XML nach Auflösung von `<parentFile>`.
#[derive(Clone, Debug, Default)]
struct Item {
    root: String,
    name: Option<String>,
    image: Option<PathBuf>,
    file: Option<PathBuf>,
    category: String,
    brush: [String; 3],
    node: Option<String>,
}

fn is_store_xml(bytes: &[u8]) -> bool {
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    has(b"<storeData") || has(b"<parentFile")
}

/// Datei aus einer XML: `$data`, sonst ab dem Mod-Ordner bzw. dem Ordner der XML.
fn resolve(xml: &Path, root: Option<&Path>, paths: &PathConfig, name: &str) -> PathBuf {
    let dir = xml.parent().unwrap_or(Path::new(""));
    let from_root = root.map(|r| paths.resolve(r, name)).filter(|p| p.exists() || name.starts_with("$data"));
    lexical(&from_root.unwrap_or_else(|| paths.resolve(dir, name)))
}

/// Name eines Kaufobjekts: Klartext oder je Sprache (`<name><de>…`), Sprache der Oberfläche vor Englisch.
fn text_name(doc: &Document, name: NodeId) -> Option<String> {
    let lang = |tag: &str| doc.find(name, tag).and_then(|n| doc.element_text(n));
    lang(i18n::language().code()).or_else(|| lang("en")).or_else(|| doc.children(name).find_map(|n| doc.element_text(n))).or_else(|| doc.element_text(name))
}

fn read_item(xml: &Path, root: Option<&Path>, paths: &PathConfig, depth: usize) -> Option<Item> {
    let bytes = std::fs::read(xml).ok()?;
    if !is_store_xml(&bytes) {
        return None;
    }
    let doc = Document::from_xml_bytes(&bytes).ok()?;
    let top = doc.root();
    let file = |name: &str| resolve(xml, root, paths, name);
    let mut item = Item::default();
    if let Some(parent) = doc.find(top, "parentFile") {
        if let Some(name) = doc.get(parent, "xmlFilename").filter(|_| depth < 8) {
            item = read_item(&file(&name), root, paths, depth + 1).unwrap_or_default();
        }
        for set in doc.descendants(parent).filter(|&n| doc.tag(n) == "set") {
            let (Some(path), Some(value)) = (doc.get(set, "path"), doc.get(set, "value")) else { continue };
            let value = value.into_owned();
            match path.split_once('.').map_or("", |p| p.1) {
                "storeData.name" => item.name = Some(value),
                "storeData.image" => item.image = Some(file(&value)),
                "storeData.category" => item.category = value,
                "storeData.brush.type" => item.brush[0] = value,
                "storeData.brush.category" => item.brush[1] = value,
                "storeData.brush.tab" => item.brush[2] = value,
                "base.filename" => item.file = Some(file(&value)),
                _ => {}
            }
        }
    }
    item.root = doc.tag(top).to_string();
    let text = |parent: NodeId, tag: &str| doc.find(parent, tag).and_then(|n| doc.element_text(n));
    if let Some(store) = doc.find(top, "storeData") {
        if let Some(name) = doc.find(store, "name").and_then(|n| text_name(&doc, n)) {
            item.name = Some(name);
        }
        if let Some(image) = text(store, "image") {
            item.image = Some(file(&image));
        }
        if let Some(category) = text(store, "category") {
            item.category = category;
        }
        if let Some(brush) = doc.find(store, "brush") {
            item.brush = ["type", "category", "tab"].map(|tag| text(brush, tag).unwrap_or_default());
        }
        // Büsche verweisen alle auf eine Sammeldatei; welcher gemeint ist, steht nur in den Angaben zum Shop-Bild.
        if item.brush[0] == "foliage" {
            item.node = doc.descendants(store).find(|&n| doc.tag(n) == "node").and_then(|n| doc.get(n, "node").map(|v| v.into_owned()));
        }
    }
    let base = doc.find(top, "base").unwrap_or(top);
    // `filename` im i3dMappings-Stil direkt unter der Wurzel kommt bei Handwerkzeugen vor.
    if let Some(name) = text(base, "filename").or_else(|| text(top, "filename")) {
        item.file = Some(file(&name));
    }
    Some(item)
}

/// Die i3d eines Fahrzeugs oder Gebäudes des Basegames, auch über `<parentFile>`.
pub(crate) fn model_file(xml: &Path, paths: &PathConfig) -> Option<PathBuf> {
    read_item(xml, None, paths, 0)?.file
}

/// Die i3d zu einer Gebäude-XML des Spiels oder eines Mods.
pub(crate) fn placeable_i3d(xml: &Path, paths: &PathConfig) -> Option<PathBuf> {
    let item = read_item(xml, mod_root(xml).as_deref(), paths, 0)?;
    item.file.filter(|_| item.root == "placeable")
}

fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// Alle Dateien unter `dir`, sortiert; versteckte Ordner werden übersprungen.
fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        // `file_type` folgt keinen Verknüpfungen: keine Schleifen.
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            if depth < MAX_DEPTH && !e.file_name().to_string_lossy().starts_with('.') {
                walk(&e.path(), depth + 1, out);
            }
        } else if has_ext(&e.path(), "xml") || has_ext(&e.path(), "i3d") {
            out.push(e.path());
        }
    }
}

pub(crate) fn file_key(path: &Path) -> String {
    lexical(path).to_string_lossy().replace('\\', "/").to_lowercase()
}

/// Vorschaubild neben einer i3d: gleicher Name oder mit `store_`/`icon_`.
fn image_beside(file: &Path) -> Option<PathBuf> {
    let stem = file.file_stem()?.to_string_lossy().into_owned();
    let names = [stem.clone(), format!("store_{stem}"), format!("icon_{stem}")];
    names.iter().flat_map(|n| ["png", "dds"].map(|ext| file.with_file_name(format!("{n}.{ext}")))).find(|p| p.is_file())
}

fn sort(list: &mut [Asset]) {
    list.sort_by_cached_key(|a| (fold(&a.name), a.id()));
}

// ------------------------------------------------------------------ Basegame

/// Kategorie und Gruppe eines Basegame-Kaufobjekts.
fn basegame_category(item: &Item, rel: &str) -> (&'static str, String) {
    if let Some((.., category, group)) = BRUSHES.iter().find(|(c, t, ..)| *c == item.brush[1] && *t == item.brush[2]) {
        return (category, (*group).into());
    }
    if let Some(rest) = rel.strip_prefix("objects/") {
        let group = match rest.split('/').next().unwrap_or_default() {
            "pallets" => i18n::tn!("Pallets"),
            "bigBag" => i18n::tn!("Big bags"),
            "bigBagPallet" => i18n::tn!("Big bag pallets"),
            "buyableBales" => i18n::tn!("Bales##category"),
            "shippingContainer" => i18n::tn!("Container"),
            _ => i18n::tn!("Other##animals"),
        };
        return (i18n::tn!("Pallets and goods"), group.into());
    }
    match item.root.as_str() {
        "handTool" => (i18n::tn!("Hand tools"), String::new()),
        "vehicle" if rel.starts_with("vehicles/train/") => (i18n::tn!("Vehicles and implements"), i18n::tn!("Trains").into()),
        "vehicle" => (i18n::tn!("Vehicles and implements"), vehicle_group(&item.category)),
        _ => {
            let group = match item.category.as_str() {
                "productionPoints" => i18n::tn!("Productions"),
                "sellingPoints" => i18n::tn!("Selling points"),
                _ => i18n::tn!("Fixed buildings"),
            };
            (i18n::tn!("From the maps"), group.into())
        }
    }
}

/// Props und Gebäude der Basegame-Karten, die kein Kaufobjekt sind.
fn map_object_group(rel: &str) -> Option<String> {
    let rest = rel.strip_prefix("maps/")?;
    let (map, rest) = rest.split_once('/')?;
    let region = match map {
        "mapUS" => "USA",
        "mapEU" => t!("Europe"),
        "mapAS" => t!("Asia"),
        "textures" => return rest.starts_with("shared/props/").then(|| t!("Props (all maps)").into()),
        _ => return None,
    };
    if rest.starts_with("textures/props/") {
        Some(t!("Props ({region})"))
    } else if rest.starts_with("textures/buildings/") {
        Some(t!("Buildings ({region})"))
    } else {
        None
    }
}

fn scan_basegame(paths: &PathConfig) -> Vec<Asset> {
    let data = lexical(&paths.data_dir);
    let mut files = Vec::new();
    for dir in ["foliage", "handTools", "maps", "objects", "placeables", "vehicles"] {
        walk(&data.join(dir), 0, &mut files);
    }
    let rel = |p: &Path| p.strip_prefix(&data).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    let mut list: Vec<Asset> = files
        .par_iter()
        .filter(|p| has_ext(p, "xml"))
        .filter_map(|xml| {
            let item = read_item(xml, None, paths, 0)?;
            let file = item.file.clone().filter(|f| f.is_file())?;
            let rel = rel(xml);
            let (category, group) = basegame_category(&item, &rel);
            let stem = xml.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let key = item.name.clone().unwrap_or_default();
            let name = match item.name.as_deref().filter(|n| !n.starts_with('$')) {
                // Der Markenordner ist lesbarer als die Kennung der Marke (NEWHOLLAND).
                Some(name) => match rel.strip_prefix("vehicles/").and_then(|r| r.split('/').next()) {
                    Some(brand) if !matches!(brand, "train" | "brandless") => format!("{} {name}", humanize(brand)),
                    _ => name.to_string(),
                },
                None => humanize(stem.trim_start_matches("paintable_")),
            };
            let mut asset = Asset::new(name, i18n::tr(category), i18n::tr(&group), file);
            asset.node = item.node;
            asset.image = item.image;
            asset.xml = Some(xml.clone());
            asset.kind = match category {
                "Vehicles and implements" => Some(ObjectKind::Vehicle),
                "Landscape" => None,
                _ if item.root == "placeable" => Some(ObjectKind::Building),
                _ => None,
            };
            Some(asset.index(&key))
        })
        .collect();
    let sold: HashSet<String> = list.iter().map(|a| file_key(&a.file)).collect();
    list.extend(files.iter().filter(|p| has_ext(p, "i3d") && !sold.contains(&file_key(p))).filter_map(|file| {
        let group = map_object_group(&rel(file))?;
        let name = humanize(&file.file_stem()?.to_string_lossy());
        let mut asset = Asset::new(name, t!("From the maps"), i18n::tr(&group), file.clone());
        asset.image = image_beside(file);
        Some(asset.index(""))
    }));
    sort(&mut list);
    // Varianten ohne sichtbaren Unterschied (z. B. dieselbe Palette zum Mehrfachkauf) nur einmal zeigen.
    let mut seen = HashSet::new();
    list.retain(|a| seen.insert((a.id().to_lowercase(), a.image.clone(), a.category.clone(), a.group.clone())));
    list
}

/// Kaufobjekte und Karten-Props des Basegames; je Spielordner und Sprache einmal eingelesen.
pub fn basegame(paths: &PathConfig) -> Arc<Vec<Asset>> {
    static CACHE: Mutex<Option<HashMap<(PathBuf, i18n::Language), Arc<Vec<Asset>>>>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.get_or_insert_default().entry((paths.data_dir.clone(), i18n::language())).or_insert_with(|| Arc::new(scan_basegame(paths))).clone()
}

// ------------------------------------------------------------------ Mod und Asset-Ordner

/// Ordner, dessen Inhalt zur Map gehört: der Mod-Ordner, sonst der Ordner der i3d.
pub fn project_dir(map: &Path) -> Option<PathBuf> {
    mod_root(map).or_else(|| map.parent().map(Path::to_path_buf)).filter(|p| !p.as_os_str().is_empty())
}

/// Texte aus der `modDesc.xml` (`<l10n><text name="…"><de>`).
fn mod_texts(root: &Path) -> HashMap<String, String> {
    let doc = std::fs::read(root.join("modDesc.xml")).ok().and_then(|b| Document::from_xml_bytes(&b).ok());
    let Some(doc) = doc else { return HashMap::new() };
    doc.iter_tag("text").filter_map(|n| Some((doc.get(n, "name")?.into_owned(), text_name(&doc, n)?))).collect()
}

/// Assets eines Ordners samt Unterordnern: Kaufobjekte über ihre XML, alle übrigen i3ds einzeln. Kategorie und Gruppe
/// sind die ersten beiden Unterordner. `skip` (die geöffnete Map) erscheint nicht.
pub fn folder(dir: &Path, paths: &PathConfig, skip: Option<&Path>) -> Vec<Asset> {
    let dir = lexical(dir);
    let mut files = Vec::new();
    walk(&dir, 0, &mut files);
    let texts = mod_texts(&dir);
    let place = |path: &Path| {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        let rel = path.parent().and_then(|p| p.strip_prefix(&dir).ok()).unwrap_or(Path::new(""));
        let mut parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        // `Bänke/bank01/bank01.i3d`: der eigene Ordner des Objekts ist keine Gruppe.
        if parts.last().is_some_and(|p| p.to_lowercase() == stem) {
            parts.pop();
        }
        let mut parts = parts.into_iter();
        (parts.next().unwrap_or_else(|| t!("Without folder").into()), parts.next().unwrap_or_default())
    };
    let mut list: Vec<Asset> = files
        .par_iter()
        .filter(|p| has_ext(p, "xml"))
        .filter_map(|xml| {
            let root = mod_root(xml).unwrap_or_else(|| dir.clone());
            let item = read_item(xml, Some(&root), paths, 0)?;
            // Eine Variante eines Basegame-Objekts ist kein Inhalt dieses Ordners.
            let file = item.file.clone().filter(|f| f.is_file() && file_key(f).starts_with(&file_key(&dir)))?;
            let (category, group) = place(xml);
            let name = item.name.as_deref().map(|n| match n.strip_prefix("$l10n_") {
                Some(key) => texts.get(key).cloned().unwrap_or_default(),
                None => n.to_string(),
            });
            let name = name.filter(|n| !n.is_empty()).unwrap_or_else(|| humanize(&xml.file_stem().unwrap_or_default().to_string_lossy()));
            let mut asset = Asset::new(name, &category, &group, file);
            asset.node = item.node;
            asset.image = item.image;
            asset.xml = Some(xml.clone());
            Some(asset.index(""))
        })
        .collect();
    let sold: HashSet<String> = list.iter().map(|a| file_key(&a.file)).collect();
    let skip = skip.map(file_key);
    list.extend(files.iter().filter(|p| has_ext(p, "i3d")).filter_map(|file| {
        let key = file_key(file);
        if sold.contains(&key) || skip.as_ref() == Some(&key) {
            return None;
        }
        let (category, group) = place(file);
        let mut asset = Asset::new(humanize(&file.file_stem()?.to_string_lossy()), &category, &group, file.clone());
        asset.image = image_beside(file);
        Some(asset.index(""))
    }));
    sort(&mut list);
    list
}

/// Kategorien mit ihren Gruppen und der jeweiligen Anzahl, alphabetisch.
pub fn categories<'a>(assets: impl IntoIterator<Item = &'a Asset>) -> BTreeMap<&'a str, (usize, BTreeMap<&'a str, usize>)> {
    let mut out: BTreeMap<&str, (usize, BTreeMap<&str, usize>)> = BTreeMap::new();
    for a in assets {
        let (count, groups) = out.entry(&a.category).or_default();
        *count += 1;
        if !a.group.is_empty() {
            *groups.entry(&a.group).or_default() += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("asset-catalog-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn find<'a>(list: &'a [Asset], name: &str) -> &'a Asset {
        list.iter().find(|a| a.name == name).unwrap_or_else(|| panic!("{name} fehlt in {:?}", list.iter().map(|a| &a.name).collect::<Vec<_>>()))
    }

    #[test]
    fn file_names_become_readable() {
        assert_eq!(humanize("farmHouse01_big"), "Farm House 01 Big");
        assert_eq!(humanize("bakeryUS"), "Bakery US");
        assert_eq!(humanize("newHolland"), "New Holland");
        assert_eq!(humanize("beech_stage02_var02"), "Beech Stage 02 Var 02");
    }

    #[test]
    fn basegame_items_are_sorted_into_categories() {
        let game = temp("game");
        let data = game.join("data");
        let bench = "placeables/brandless/decoration/bench01";
        write(
            data.join(format!("{bench}.xml")),
            &format!(
                r#"<placeable><storeData><name>$l10n_shopItem_bench</name><image>$data/{bench}.png</image><category>decoration</category>
<brush><type>placeable</type><category>decoration</category><tab>decoration</tab></brush></storeData><base><filename>$data/{bench}.i3d</filename></base></placeable>"#
            ),
        );
        write(data.join(format!("{bench}.i3d")), "");
        // Variante: erbt i3d und Kategorie, eigener Name
        write(
            data.join("vehicles/newHolland/t5/t5.xml"),
            "<vehicle><storeData><name>T5</name><category>tractorsS</category></storeData><base><filename>$data/vehicles/newHolland/t5/t5.i3d</filename></base></vehicle>",
        );
        write(data.join("vehicles/newHolland/t5/t5.i3d"), "");
        write(
            data.join("vehicles/newHolland/t5/t5Blue.xml"),
            r#"<vehicle><parentFile xmlFilename="$data/vehicles/newHolland/t5/t5.xml"><attributes><set path="vehicle.storeData.name" value="T5 Blue"/>
<set path="vehicle.storeData.image" value="$data/vehicles/newHolland/t5/blue.png"/></attributes></parentFile></vehicle>"#,
        );
        write(data.join("maps/mapUS/textures/props/canoe.i3d"), "");
        write(data.join("maps/mapUS/mapUS.i3d"), "");
        write(data.join("placeables/x/broken.xml"), "<placeable><storeData><name>Weg</name></storeData><base><filename>$data/fehlt.i3d</filename></base></placeable>");

        let list = basegame(&PathConfig::with_game_dir(&game));
        assert_eq!(list.len(), 4, "{list:#?}");
        let b = find(&list, "Bench 01");
        assert_eq!((b.category.as_str(), b.group.as_str()), ("Decoration", "Decoration"));
        assert!(b.matches("BANK") && b.matches("decoration bank") && !b.matches("bank traktor"), "deutsche Suche");
        let v = find(&list, "New Holland T5 Blue");
        assert_eq!((v.category.as_str(), v.group.as_str()), ("Vehicles and implements", "Tractors (small)"));
        assert_eq!(v.file, find(&list, "New Holland T5").file);
        assert_eq!(find(&list, "Canoe").group, "Props (USA)");
        let tree = categories(list.iter());
        assert_eq!(tree["Vehicles and implements"].0, 2);
        let _ = std::fs::remove_dir_all(&game);
    }

    #[test]
    fn folders_become_categories_and_the_open_map_is_hidden() {
        let dir = temp("mod");
        write(dir.join("modDesc.xml"), r#"<modDesc><l10n><text name="barn"><en>Barn</en><de>Große Scheune</de></text></l10n></modDesc>"#);
        write(dir.join("maps/map.i3d"), "");
        write(dir.join("prefabs/Zäune/tor/tor.i3d"), "");
        write(dir.join("prefabs/Zäune/tor/tor.png"), "");
        write(dir.join("placeables/barn.xml"), "<placeable><storeData><name>$l10n_barn</name></storeData><base><filename>placeables/barn.i3d</filename></base></placeable>");
        write(dir.join("placeables/barn.i3d"), "");
        let map = dir.join("maps/map.i3d");
        assert_eq!(project_dir(&map), Some(dir.clone()));
        let list = folder(&dir, &PathConfig::default(), Some(&map));
        assert_eq!(list.len(), 2, "{list:#?}");
        let gate = find(&list, "Tor");
        assert_eq!((gate.category.as_str(), gate.group.as_str()), ("prefabs", "Zäune"));
        assert!(gate.image.is_some() && gate.matches("zaeune") && gate.matches("Zäune"));
        let barn = find(&list, "Barn");
        assert!(barn.xml.is_some() && barn.file.ends_with("barn.i3d"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Echtes Basegame: alle Reiter bekannt, Dateien und Bilder vorhanden.
    #[test]
    #[ignore = "braucht das Basegame"]
    fn basegame_catalog_is_complete() {
        let paths = PathConfig::default();
        let t = std::time::Instant::now();
        let list = scan_basegame(&paths);
        println!("{} Assets in {:?}", list.len(), t.elapsed());
        for (category, (n, groups)) in categories(list.iter()) {
            println!("{category}: {n} {groups:?}");
        }
        assert!(list.len() > 1500);
        let no_image = list.iter().filter(|a| a.xml.is_some()).filter(|a| a.image.as_ref().is_none_or(|p| !p.with_extension("dds").is_file() && !p.is_file())).count();
        println!("{no_image} Kaufobjekte ohne Bild");
        assert!(no_image < 20);
    }
}
