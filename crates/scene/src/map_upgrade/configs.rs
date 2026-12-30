//! Map configuration (`map.xml`) and the files it names.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use i3dxml::{Document, NodeId};

use super::foliage::Placed;
use super::terrain_node::{slashes, World};
use super::{invalid, number, Output, Proposal, Result, Source};
use crate::SceneError;

pub(super) fn load(file: &Path) -> Result<Document> {
    let bytes = std::fs::read(file).map_err(|source| SceneError::Io { path: file.to_owned(), source })?;
    let doc = Document::from_xml_bytes(&bytes).or_else(|e| {
        // Some files have blanks before the end of closing tags, which the lossless document refuses.
        let mut fixed = Vec::with_capacity(bytes.len());
        let mut closing = false;
        for &b in &bytes {
            closing = (closing && b != b'>') || (b == b'/' && fixed.last() == Some(&b'<'));
            if !(closing && b.is_ascii_whitespace()) {
                fixed.push(b);
            }
        }
        Document::from_xml_bytes(&fixed).map_err(|_| e)
    });
    doc.map_err(|e| invalid(format!("{}: {e}", file.display())))
}

fn child(doc: &Document, tag: &str) -> Option<NodeId> {
    doc.find(doc.root(), tag)
}

/// File that an element of the map configuration names, e.g. `<fruitTypes filename="…">`.
pub(super) fn referenced(source: &Source, config: &Path, element: &str) -> Option<PathBuf> {
    let doc = load(&source.root.join(config)).ok()?;
    let name = doc.get(child(&doc, element)?, "filename")?.into_owned();
    Some(source.resolve(&source.root, &name))
}

/// File name of the i3d (relative to it) as the XML files write it (relative to the mod).
pub(super) fn from_root(source: &Source, name: &str) -> String {
    if name.starts_with('$') {
        return name.to_owned();
    }
    source.relative(&source.base().join(name)).map_or_else(|| name.to_owned(), |p| slashes(&p))
}

/// Taken from the base-game map: these files changed their structure or name things that do not exist anymore.
const REPLACED: [&str; 12] = [
    "weed", "environment", "sounds", "animals", "wildlife", "npcs", "helpline", "gameplayHints", "motionPathEffects", "bales", "treeTypes", "additionalFiles",
];

/// Without counterpart in FS25 (`growth` is part of the foliage XML now).
/// The helpers name persons of FS22, the game brings its own.
const REMOVED: [&str; 3] = ["growth", "competitiveMultiplayer", "helpers"];

const NPCS: [&str; 6] = ["GRANDPA", "FORESTER", "FARMER", "HELPER", "ANIMAL_DEALER", "FISHERMAN"];

pub(super) fn convert(p: &Proposal, plants: &[Placed], world: &World, out: &mut Output) -> Result<()> {
    let _ = world;
    let name = p.region.map();
    let reference = load(&p.source.paths.data_dir.join(format!("maps/{name}/{name}.xml")))?;
    // Both configurations of a map usually share their files: convert and report each file once.
    let mut log = Vec::new();
    for config in &p.source.configs {
        let mut one = Config { p, plants, reference: &reference, doc: load(&p.source.root.join(config))?, config, out, log: &mut log };
        one.convert()?;
        let bytes = one.doc.to_bytes().map_err(invalid)?;
        out.put(&p.source, &p.source.root.join(config), bytes)?;
    }
    placed_objects(p, out, &mut log)?;
    let mut seen = BTreeSet::new();
    out.log.extend(log.into_iter().filter(|l| seen.insert(l.clone())));
    Ok(())
}

struct Config<'a> {
    p: &'a Proposal,
    plants: &'a [Placed],
    reference: &'a Document,
    doc: Document,
    config: &'a Path,
    out: &'a mut Output,
    log: &'a mut Vec<String>,
}

impl Config<'_> {
    fn convert(&mut self) -> Result<()> {
        for tag in REPLACED {
            self.replace(tag)?;
        }
        for tag in REMOVED {
            if let Some(n) = child(&self.doc, tag) {
                self.doc.remove(n)?;
                self.log.push(t!("Map configuration: <{tag}> removed, FS25 does not use it this way"));
            }
        }
        if let Some(old) = child(&self.doc, "missionVehicles") {
            let at = self.position(old);
            self.doc.remove(old)?;
            let new = self.doc.create_element_with("missions", &[("vehicleFilename", "$dataS/missionVehicles.xml")]);
            self.insert(at, new)?;
        }
        self.collectibles()?;
        self.plates()?;
        self.field_ground()?;
        self.farmlands()?;
        self.fill_types()?;
        self.fruit_types()?;
        self.foliage_lists()?;
        self.store_items()
    }

    fn position(&self, node: NodeId) -> usize {
        self.doc.children(self.doc.root()).position(|n| n == node).unwrap_or(0)
    }

    fn insert(&mut self, at: usize, node: NodeId) -> Result<()> {
        let root = self.doc.root();
        Ok(self.doc.insert_child(root, at, node)?)
    }

    fn replace(&mut self, tag: &str) -> Result<()> {
        let old = child(&self.doc, tag);
        let at = old.map_or_else(|| self.doc.children(self.doc.root()).count(), |n| self.position(n));
        if let Some(old) = old {
            let own = self.doc.descendants(old).filter_map(|n| self.doc.get(n, "filename")).filter(|f| !f.starts_with('$')).map(|f| f.into_owned()).collect::<Vec<_>>();
            if !own.is_empty() {
                self.log.push(t!("Check – <{tag}> now comes from {}, own files unused: {}", self.p.region.map(), own.join(", ")));
                self.out.unused.extend(own.iter().map(PathBuf::from));
            }
            self.doc.remove(old)?;
        }
        if let Some(new) = child(self.reference, tag) {
            let copy = self.doc.copy_subtree(self.reference, new)?;
            self.insert(at, copy)?;
        }
        Ok(())
    }

    /// File of an element if it belongs to the mod.
    fn own_file(&self, tag: &str) -> Option<PathBuf> {
        let name = self.doc.get(child(&self.doc, tag)?, "filename")?;
        (!name.starts_with('$')).then(|| self.p.source.root.join(name.as_ref())).filter(|f| f.is_file())
    }

    fn put(&mut self, file: &Path, doc: &Document) -> Result<()> {
        self.out.put(&self.p.source, file, doc.to_bytes().map_err(invalid)?)
    }

    /// Same format in both games. The list of a base-game map only exists in FS22, the things to find are in the scene.
    fn collectibles(&mut self) -> Result<()> {
        let Some(n) = child(&self.doc, "collectibles") else { return Ok(()) };
        let name = self.doc.get(n, "filename").unwrap_or_default().into_owned();
        if exists(&self.p.source, &name) {
            return Ok(());
        }
        let rel = name.trim_start_matches("$data/");
        match std::fs::read(self.p.source.old.join(rel)) {
            Ok(bytes) => {
                let new = Path::new("fs22").join(rel);
                self.doc.set(n, "filename", &slashes(&new));
                self.out.files.insert(new, bytes);
                self.log.push(t!("Check – list of the collectibles copied from FS22, its texts may be missing").into());
            }
            Err(_) => self.doc.remove(n)?,
        }
        Ok(())
    }

    /// License plates may stay if all their files still exist.
    fn plates(&mut self) -> Result<()> {
        let Some(file) = self.own_file("licensePlates") else { return self.replace("licensePlates") };
        let doc = load(&file)?;
        let missing = doc.iter().flat_map(|n| doc.attrs(n)).any(|(_, v)| v.starts_with("$data/") && !exists(&self.p.source, v));
        if missing { self.replace("licensePlates") } else { Ok(()) }
    }

    /// Channels and values as in FS25, colors of the map, angles as the terrain has them.
    fn field_ground(&mut self) -> Result<()> {
        let data = &self.p.source.paths.data_dir;
        let mut doc = load(&data.join("maps/maps_fieldGround.xml"))?;
        let maps = doc.iter_tag("densityMaps").next().ok_or_else(|| invalid(t!("Unknown field ground file")))?;
        let own = self.own_file("fieldGround").map(|f| load(&f)).transpose()?;
        if let Some(own) = &own {
            for group in ["groundTypes", "sprayTypes"] {
                let (Some(to), Some(from)) = (doc.find(maps, group), own.iter_tag(group).next()) else { continue };
                for n in own.children(from) {
                    if let (Some(color), Some(t)) = (own.get(n, "tireTrackColor"), doc.find(to, own.tag(n))) {
                        doc.set(t, "tireTrackColor", &color);
                    }
                }
            }
            let bits = own.iter_tag("groundAngle").next().and_then(|n| number::<u32>(own, n, "numChannels")).unwrap_or(0);
            let angle = doc.find(maps, "groundAngle").ok_or_else(|| invalid(t!("Unknown field ground file")))?;
            let extra = bits.saturating_sub(number(&doc, angle, "numChannels").unwrap_or(3));
            if extra > 0 {
                doc.set(angle, "numChannels", &bits.to_string());
                for group in ["sprayTypes", "water"] {
                    if let Some(n) = doc.find(maps, group) {
                        let first = number::<u32>(&doc, n, "firstChannel").unwrap_or(0) + extra;
                        doc.set(n, "firstChannel", &first.to_string());
                    }
                }
            }
        }
        // Start values of fertilizer, lime and so on: empty layers of the base-game map.
        let name = self.p.region.map();
        let levels = load(&data.join(format!("maps/{name}/config/fieldGround.xml")))?;
        for list in levels.iter_tag("densityMaps").take(1).collect::<Vec<_>>() {
            for n in levels.children(list).collect::<Vec<_>>() {
                if doc.find(maps, levels.tag(n)).is_none() {
                    let copy = doc.copy_subtree(&levels, n)?;
                    doc.append_child(maps, copy)?;
                }
            }
        }
        let file = self.own_file("fieldGround").unwrap_or_else(|| self.p.source.root.join(self.config).with_file_name("fieldGround.xml"));
        let rel = self.p.source.relative(&file).map(|f| slashes(&f)).unwrap_or_default();
        self.put(&file, &doc)?;
        match child(&self.doc, "fieldGround") {
            Some(n) => self.doc.set(n, "filename", &rel),
            None => {
                let n = self.doc.create_element_with("fieldGround", &[("filename", &rel)]);
                let at = self.doc.children(self.doc.root()).count();
                self.insert(at, n)?;
            }
        }
        Ok(())
    }

    fn farmlands(&mut self) -> Result<()> {
        let Some(file) = self.own_file("farmlands") else { return Ok(()) };
        let mut doc = load(&file)?;
        let list = doc.iter_tag("farmlands").next();
        if let Some(n) = list {
            doc.set(n, "infoLayer", "farmlands");
        }
        // The same old neighbour stays the same person.
        let mut names: BTreeMap<String, usize> = BTreeMap::new();
        for n in doc.iter_tag("farmland").collect::<Vec<_>>() {
            let old = doc.get(n, "npcName").unwrap_or_default().into_owned();
            if old.is_empty() || NPCS.contains(&old.as_str()) {
                continue;
            }
            let next = names.len();
            let i = *names.entry(old).or_insert(next);
            doc.set(n, "npcName", NPCS[i % NPCS.len()]);
        }
        if !names.is_empty() {
            self.log.push(t!("{} neighbours of the farmlands assigned to the persons of FS25", names.len()));
        }
        self.put(&file, &doc)
    }

    /// Only entries that FS25 does not bring itself. The game adds the files of a map to its own ones.
    fn fill_types(&mut self) -> Result<()> {
        let data = self.p.source.paths.data_dir.join("maps");
        let old_data = self.p.source.old.join("maps");
        let known = names(&data.join("maps_fillTypes.xml"), "fillType", "name");
        let gone = self.p.removed_goods();
        let mut own = BTreeSet::new();
        if let Some(file) = self.own_file("fillTypes") {
            let before = names(&old_data.join("maps_fillTypes.xml"), "fillType", "name");
            let mut doc = load(&file)?;
            own = keep_new(&mut doc, "fillType", "name", &|n| !known.contains(n) && !before.contains(n) && !gone.contains(n))?;
            let all = known.union(&own).cloned().collect::<BTreeSet<_>>();
            filter_lists(&mut doc, "fillTypeCategory", None, &own)?;
            filter_lists(&mut doc, "fillTypeSound", Some("fillTypes"), &own)?;
            filter_converters(&mut doc, "fillTypeConverter", &own, &all)?;
            let tippable = names(&data.join("maps_densityMapHeightTypes.xml"), "densityMapHeightType", "fillTypeName");
            let base = load(&data.join("maps_fillTypes.xml"))?;
            super::fills::textures(&self.p.source, &mut doc, &base, &tippable, self.out)?;
            self.data_files(&mut doc)?;
            self.put(&file, &doc)?;
            self.log.push(t!("{} own filling type(s) kept: {}", own.len(), own.iter().cloned().collect::<Vec<_>>().join(", ")));
        }
        if let Some(file) = self.own_file("sprayTypes") {
            let known = names(&data.join("maps_sprayTypes.xml"), "sprayType", "name");
            let mut doc = load(&file)?;
            keep_new(&mut doc, "sprayType", "name", &|n| !known.contains(n) && own.contains(n))?;
            self.put(&file, &doc)?;
        }
        if let Some(file) = self.own_file("densityMapHeightTypes") {
            let known = names(&data.join("maps_densityMapHeightTypes.xml"), "densityMapHeightType", "fillTypeName");
            let mut doc = load(&file)?;
            let added = keep_new(&mut doc, "densityMapHeightType", "fillTypeName", &|n| !known.contains(n) && own.contains(n))?;
            let list = doc.iter_tag("densityMapHeightTypes").next();
            if let Some(n) = list {
                doc.set(n, "numChannels", "6");
            }
            if known.len() + added.len() > 63 {
                self.log.push(t!("Check – {} goods can be tipped on the ground, the terrain has room for 63", known.len() + added.len()));
            }
            self.put(&file, &doc)?;
        }
        Ok(())
    }

    /// Crops are listed by their foliage XML now.
    fn fruit_types(&mut self) -> Result<()> {
        let data = self.p.source.paths.data_dir.join("maps");
        let old = self.own_file("fruitTypes").map(|f| load(&f).map(|d| (f, d))).transpose()?;
        for tag in ["fruitTypes", "fruitTypeCategories", "fruitTypeConverters"] {
            if let Some(n) = child(&self.doc, tag) {
                self.doc.remove(n)?;
            }
        }
        let new = |tag: &str| child(self.reference, tag);
        for tag in ["fruitTypes", "fruitTypeCategories", "fruitTypeConverters"] {
            let node = match new(tag) {
                Some(n) => self.doc.copy_subtree(self.reference, n)?,
                None => self.doc.create_element(tag),
            };
            let at = self.doc.children(self.doc.root()).count();
            self.insert(at, node)?;
        }
        let list = child(&self.doc, "fruitTypes").expect("inserted above");
        // The meadow on the ground decides which file describes it.
        let meadow = self.plants.iter().find(|p| p.new.as_deref() == Some("meadow")).map(|p| p.filename.clone());
        for n in self.doc.children(list).collect::<Vec<_>>() {
            if let Some(old) = self.doc.get(n, "filename").filter(|f| f.contains("/meadow/")).map(|f| f.into_owned()) {
                self.doc.set(n, "filename", &meadow.clone().unwrap_or_else(|| super::foliage::standard(old)));
            }
        }
        let mut own = BTreeSet::new();
        if let Some((file, old)) = &old {
            let crops = old.iter_tag("fruitType").filter_map(|n| old.get(n, "name")).map(|n| n.to_ascii_uppercase()).collect::<BTreeSet<_>>();
            for p in self.plants.iter().filter(|p| p.kept && crops.contains(&p.old.to_ascii_uppercase())) {
                let node = self.doc.create_element_with("fruitType", &[("filename", &p.filename)]);
                self.doc.append_child(list, node)?;
                own.insert(p.old.to_ascii_uppercase());
            }
            let mut fills = names(&data.join("maps_fillTypes.xml"), "fillType", "name");
            if let Some(file) = self.own_file("fillTypes") {
                fills.extend(names(&file, "fillType", "name"));
            }
            let mut lists = old.clone();
            filter_lists(&mut lists, "fruitTypeCategory", None, &own)?;
            filter_converters(&mut lists, "fruitTypeConverter", &own, &fills)?;
            for (group, item) in [("fruitTypeCategories", "fruitTypeCategory"), ("fruitTypeConverters", "fruitTypeConverter")] {
                let to = child(&self.doc, group).expect("inserted above");
                for n in lists.iter_tag(item).collect::<Vec<_>>() {
                    let copy = self.doc.copy_subtree(&lists, n)?;
                    self.doc.append_child(to, copy)?;
                }
            }
            self.out.skip.extend(self.p.source.relative(file));
        }
        if !own.is_empty() {
            self.log.push(t!("{} own crop(s) kept: {}", own.len(), own.into_iter().collect::<Vec<_>>().join(", ")));
        }
        Ok(())
    }

    /// Lists of the plants that machines may remove or that can be painted while building.
    fn foliage_lists(&mut self) -> Result<()> {
        for tag in ["decoFoliages", "paintableFoliages"] {
            let Some(list) = child(&self.doc, tag) else {
                self.replace(tag)?;
                continue;
            };
            let mut seen = BTreeSet::new();
            for n in self.doc.children(list).collect::<Vec<_>>() {
                let Some(old) = self.doc.get(n, "layerName").map(|v| v.into_owned()) else { continue };
                let mapping = self.doc.tag(n) == "mapping";
                let plant = self.plants.iter().find(|p| p.old.eq_ignore_ascii_case(&old));
                let new = match plant {
                    Some(p) => p.new.clone(),
                    None if old == "terrainDetail" => Some(old.clone()),
                    // Never existed on the terrain
                    None => None,
                };
                let Some(new) = new.filter(|n| mapping || seen.insert(n.to_ascii_lowercase())) else {
                    self.doc.remove(n)?;
                    continue;
                };
                self.doc.set(n, "layerName", &new);
                // Stones have three channels, some maps claim four.
                let bits = self.p.old_plants.iter().find(|p| p.single && p.name.eq_ignore_ascii_case(&old)).map(|p| p.channels());
                for key in ["numChannels", "numStateChannels"] {
                    if let Some(bits) = bits.filter(|&b| number::<u32>(&self.doc, n, key).is_some_and(|v| v > b)) {
                        self.doc.set(n, key, &bits.to_string());
                    }
                }
                // The game only reads `numChannels` and takes four without it.
                if self.doc.get_raw(n, "numChannels").is_none() {
                    if let Some(v) = number::<u32>(&self.doc, n, "numStateChannels").filter(|&v| v != 4) {
                        self.doc.set(n, "numChannels", &v.to_string());
                    }
                }
                if let (true, Some(p), Some(s)) = (mapping, plant, number::<usize>(&self.doc, n, "state")) {
                    let state = p.states.get(s).copied().unwrap_or(s as u32);
                    self.doc.set(n, "state", &state.to_string());
                }
            }
        }
        Ok(())
    }

    fn store_items(&mut self) -> Result<()> {
        let Some(file) = self.own_file("storeItems") else { return self.replace("storeItems") };
        let mut doc = load(&file)?;
        let gone = remove_missing(&self.p.source, &mut doc, "storeItem", "xmlFilename")?;
        if gone.is_empty() {
            return Ok(());
        }
        self.log.push(t!("{} shop entries removed, they do not exist in FS25: {}", gone.values().sum::<usize>(), listed(&gone)));
        self.put(&file, &doc)
    }

    /// Game files that only FS22 has move into the mod.
    fn data_files(&mut self, doc: &mut Document) -> Result<()> {
        for n in doc.iter().collect::<Vec<_>>() {
            let missing = doc.attrs(n).filter(|(_, v)| v.starts_with("$data/") && !exists(&self.p.source, v)).map(|(k, v)| (k.to_owned(), v.to_owned())).collect::<Vec<_>>();
            for (attr, name) in missing {
                let rel = name.trim_start_matches("$data/");
                let old = self.p.source.old.join(rel);
                let old = if old.is_file() { old } else { old.with_extension("dds") };
                let plain = matches!(old.extension().and_then(|e| e.to_str()), Some("dds" | "png" | "ogg" | "wav"));
                if plain && old.is_file() {
                    let bytes = std::fs::read(&old).map_err(|source| SceneError::Io { path: old.clone(), source })?;
                    let new = Path::new("fs22").join(rel);
                    self.out.files.insert(new.with_extension(old.extension().unwrap_or_default()), bytes);
                    doc.set(n, &attr, &slashes(&new));
                } else {
                    doc.remove_attr(n, &attr);
                    self.log.push(t!("Check – {name} does not exist in FS25, reference removed"));
                }
            }
        }
        Ok(())
    }
}

/// Traffic and pedestrians: the paths stay, the vehicles and people of FS22 are gone.
pub(super) fn systems(p: &Proposal, doc: &mut Document, out: &mut Output) -> Result<()> {
    let config = format!("$data/maps/{}/config", p.region.map());
    for n in doc.iter_tag("Attribute").collect::<Vec<_>>() {
        let Some(name) = doc.get(n, "value").filter(|v| v.ends_with(".xml")).map(|v| v.replace('\\', "/")) else { continue };
        let Some(system) = ["trafficSystem", "pedestrianSystem"].into_iter().find(|s| name.ends_with(&format!("{s}.xml"))) else { continue };
        let new = format!("{config}/{system}.xml");
        let file = p.source.root.join(&name);
        if name.starts_with('$') || !file.is_file() {
            if !exists(&p.source, &name) || !name.starts_with('$') {
                doc.set(n, "value", &new);
                out.log.push(t!("{system} now uses {new}"));
            }
            continue;
        }
        let mut own = load(&file)?;
        let reference = load(&p.source.paths.data_dir.join(new.trim_start_matches("$data/")))?;
        let list = if system == "trafficSystem" { "vehicles" } else { "pedestrians" };
        let missing = own.iter().flat_map(|n| own.attrs(n)).any(|(_, v)| v.starts_with("$data/") && !exists(&p.source, v));
        if let (true, Some(old), Some(from)) = (missing, child(&own, list), child(&reference, list)) {
            let at = own.children(own.root()).position(|n| n == old).unwrap_or(0);
            own.remove(old)?;
            let copy = own.copy_subtree(&reference, from)?;
            own.insert_child(own.root(), at, copy)?;
            let root = own.root();
            if own.get(root, "licensePlates").is_some_and(|v| !exists(&p.source, &v)) {
                if let Some(plates) = reference.get(reference.root(), "licensePlates") {
                    own.set(root, "licensePlates", &plates);
                }
            }
            out.put(&p.source, &file, own.to_bytes().map_err(invalid)?)?;
            out.log.push(t!("{system} now uses the entries of {new}"));
        }
    }
    Ok(())
}

/// `$data/…` or `data/…` in FS25. Textures are often named `.png` and stored as `.dds`.
fn exists(source: &Source, name: &str) -> bool {
    let rel = name.trim_start_matches('$');
    let Some(rel) = rel.strip_prefix("data/") else { return true };
    let file = source.paths.data_dir.join(rel);
    file.is_file() || (file.extension().is_some_and(|e| e == "png") && file.with_extension("dds").is_file())
}

/// Upper-case values of an attribute.
fn names(file: &Path, tag: &str, attr: &str) -> BTreeSet<String> {
    let Ok(doc) = load(file) else { return BTreeSet::new() };
    let set = doc.iter_tag(tag).filter_map(|n| doc.get(n, attr)).map(|v| v.to_ascii_uppercase()).collect();
    set
}

/// Removes entries the game already has, returns the rest.
fn keep_new(doc: &mut Document, tag: &str, attr: &str, new: &dyn Fn(&str) -> bool) -> Result<BTreeSet<String>> {
    let mut kept = BTreeSet::new();
    let mut gone = Vec::new();
    for n in doc.iter_tag(tag) {
        let name = doc.get(n, attr).unwrap_or_default().to_ascii_uppercase();
        // Lists of mods name some entries twice.
        if !(new(&name) && kept.insert(name)) {
            gone.push(n);
        }
    }
    doc.remove_elements(&gone)?;
    Ok(kept)
}

/// Goods that only the crops among `removed` (in capitals) yield: grain, swath and what becomes of it when chopped or dried.
pub(super) fn goods_of(source: &Source, removed: &BTreeSet<String>) -> BTreeSet<String> {
    if removed.is_empty() {
        return BTreeSet::new();
    }
    let known = names(&source.paths.data_dir.join("maps/maps_fillTypes.xml"), "fillType", "name");
    let (mut gone, mut kept) = (BTreeSet::new(), known);
    let mut dried = Vec::new();
    let pairs = |doc: &Document, tag: &str| {
        let value = |n, a: &str| doc.get(n, a).unwrap_or_default().trim().to_ascii_uppercase();
        doc.iter_tag(tag).flat_map(|l| doc.children(l)).map(|n| (value(n, "from"), value(n, "to"))).collect::<Vec<_>>()
    };
    let read = |config: &PathBuf, element: &str| load(&referenced(source, config, element)?).ok();
    for config in &source.configs {
        if let Some(doc) = read(config, "fruitTypes") {
            let mut yields = pairs(&doc, "fruitTypeConverter");
            for n in doc.iter_tag("fruitType") {
                let name = doc.get(n, "name").unwrap_or_default().to_ascii_uppercase();
                let swath = doc.find(n, "windrow").and_then(|w| doc.get(w, "name")).map(|w| w.to_ascii_uppercase());
                yields.extend(swath.map(|w| (name.clone(), w)));
                yields.push((name.clone(), name));
            }
            for (from, to) in yields {
                if removed.contains(&from) { gone.insert(to) } else { kept.insert(to) };
            }
        }
        if let Some(doc) = read(config, "fillTypes") {
            dried.extend(pairs(&doc, "fillTypeConverter"));
        }
    }
    loop {
        gone.retain(|g| !kept.contains(g));
        let next = dried.iter().filter(|(from, to)| gone.contains(from) && !gone.contains(to) && !kept.contains(to));
        let next = next.filter(|(_, to)| dried.iter().all(|(f, t)| t != to || f == to || gone.contains(f))).map(|p| p.1.clone()).collect::<Vec<_>>();
        if next.is_empty() {
            return gone;
        }
        gone.extend(next);
    }
}

/// Lists of names separated by blanks, as text or in an attribute: keeps those in `own`, drops empty lists.
fn filter_lists(doc: &mut Document, tag: &str, attr: Option<&str>, own: &BTreeSet<String>) -> Result<()> {
    for n in doc.iter_tag(tag).collect::<Vec<_>>() {
        let text = match attr {
            Some(a) => doc.get(n, a).map(|v| v.into_owned()),
            None => doc.element_text(n),
        };
        let left = text.unwrap_or_default().split_whitespace().filter(|w| own.contains(&w.to_ascii_uppercase())).collect::<Vec<_>>().join(" ");
        if left.is_empty() {
            doc.remove(n)?;
        } else if let Some(a) = attr {
            doc.set(n, a, &left);
        } else {
            doc.set_content(n, &left, false)?;
        }
    }
    Ok(())
}

/// Conversions of own goods whose result exists.
fn filter_converters(doc: &mut Document, tag: &str, own: &BTreeSet<String>, all: &BTreeSet<String>) -> Result<()> {
    for list in doc.iter_tag(tag).collect::<Vec<_>>() {
        for n in doc.children(list).collect::<Vec<_>>() {
            let value = |a: &str| doc.get(n, a).unwrap_or_default().to_ascii_uppercase();
            if !own.contains(&value("from")) || !all.contains(&value("to")) {
                doc.remove(n)?;
            }
        }
        if doc.children(list).next().is_none() {
            doc.remove(list)?;
        }
    }
    Ok(())
}

/// Removes entries whose file comes from a missing mod, a DLC or the old game. Returns them with their number.
fn remove_missing(source: &Source, doc: &mut Document, tag: &str, attr: &str) -> Result<BTreeMap<String, usize>> {
    let mut gone = BTreeMap::new();
    for n in doc.iter_tag(tag).collect::<Vec<_>>() {
        let Some(name) = doc.get(n, attr).map(|v| v.into_owned()) else { continue };
        let lower = name.to_ascii_lowercase();
        // The map refers to its own old mod name, the folder is called differently now.
        if let Some((_, rel)) = name.get("$moddir$".len()..).filter(|_| lower.starts_with("$moddir$")).and_then(|r| r.split_once('/')) {
            if source.root.join(rel).is_file() {
                doc.set(n, attr, &format!("$mapdir$/{rel}"));
                continue;
            }
        }
        let foreign = lower.starts_with("$moddir$") || lower.starts_with("$pdlcdir$");
        if foreign || !exists(source, &name) {
            let short = if foreign { name.split(['$', '/']).nth(2).unwrap_or(&name).to_owned() } else { name.rsplit('/').next().unwrap_or(&name).trim_end_matches(".xml").to_owned() };
            *gone.entry(short).or_default() += 1;
            doc.remove(n)?;
        }
    }
    Ok(gone)
}

fn listed(gone: &BTreeMap<String, usize>) -> String {
    gone.iter().map(|(name, n)| if *n > 1 { format!("{name} ({n}×)") } else { name.clone() }).collect::<Vec<_>>().join(", ")
}

/// FS22 named buildings of the map with `mapBoundId`, several could share one. FS25 needs a different `uniqueId` for each.
fn unique_ids(doc: &mut Document, tag: &str) {
    let nodes = doc.iter_tag(tag).collect::<Vec<_>>();
    let mut used = nodes.iter().filter_map(|&n| doc.get(n, "uniqueId").map(|v| v.into_owned())).collect::<BTreeSet<_>>();
    for n in nodes {
        let Some(old) = doc.get(n, "mapBoundId").map(|v| v.into_owned()) else { continue };
        doc.remove_attr(n, "mapBoundId");
        if doc.get_raw(n, "uniqueId").is_none() && !old.trim().is_empty() {
            let id = std::iter::once(old.clone()).chain((2..).map(|i| format!("{old}_{i}"))).find(|id| !used.contains(id)).unwrap_or(old);
            doc.set(n, "uniqueId", &id);
            used.insert(id);
        }
    }
}

/// Vehicles and buildings of a new savegame, named in the modDesc.
fn placed_objects(p: &Proposal, out: &mut Output, log: &mut Vec<String>) -> Result<()> {
    let Ok(desc) = load(&p.source.root.join("modDesc.xml")) else { return Ok(()) };
    let same = |name: &str| p.source.configs.iter().any(|c| slashes(c).eq_ignore_ascii_case(name));
    let mut done = BTreeSet::new();
    for map in desc.iter_tag("map").filter(|&n| desc.get(n, "configFilename").is_some_and(|c| same(&c))) {
        for (attr, tag) in [("defaultPlaceablesXMLFilename", "placeable"), ("defaultVehiclesXMLFilename", "vehicle"), ("defaultItemsXMLFilename", "item")] {
            let Some(name) = desc.get(map, attr).filter(|f| !f.starts_with('$')) else { continue };
            let file = p.source.root.join(name.as_ref());
            if !file.is_file() || !done.insert(name.to_string()) {
                continue;
            }
            let mut doc = load(&file)?;
            let before = doc.write();
            let gone = remove_missing(&p.source, &mut doc, tag, "filename")?;
            unique_ids(&mut doc, tag);
            for n in doc.iter_tag(tag).collect::<Vec<_>>() {
                let state = match doc.get_raw(n, "propertyState") {
                    Some("1") => "OWNED",
                    Some("2") => "LEASED",
                    Some("3") => "MISSION",
                    _ => continue,
                };
                doc.set(n, "propertyState", state);
            }
            if !gone.is_empty() {
                log.push(t!("Check – {name}: {} objects removed that do not exist in FS25: {}", gone.values().sum::<usize>(), listed(&gone)));
            }
            if doc.write() != before {
                out.put(&p.source, &file, doc.to_bytes().map_err(invalid)?)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_building_gets_its_own_id() {
        let mut doc = Document::parse(r#"<placeables><placeable mapBoundId="barn"/><placeable mapBoundId="barn"/><placeable uniqueId="mill" mapBoundId="x"/><placeable mapBoundId="mill"/><placeable/></placeables>"#).unwrap();
        unique_ids(&mut doc, "placeable");
        let ids = doc.iter_tag("placeable").map(|n| doc.get_raw(n, "uniqueId")).collect::<Vec<_>>();
        assert_eq!(ids, [Some("barn"), Some("barn_2"), Some("mill"), Some("mill_2"), None]);
        assert!(!doc.write().contains("mapBoundId"));
    }
}

#[cfg(test)]
pub(super) fn plant_lists(p: &Proposal, text: &str) -> String {
    let plants = [Placed { old: "stone".into(), new: Some("stone".into()), filename: String::new(), kept: false, states: vec![] }];
    let (mut out, mut log) = (Output::default(), vec![]);
    let doc = Document::parse(text).unwrap();
    let reference = Document::parse("<map/>").unwrap();
    let mut c = Config { p, plants: &plants, reference: &reference, doc, config: Path::new("map.xml"), out: &mut out, log: &mut log };
    c.foliage_lists().unwrap();
    c.doc.write()
}
