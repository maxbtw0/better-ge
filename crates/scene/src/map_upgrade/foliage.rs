//! Plants: types, growth states and crop data.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use i3dxml::{Document, NodeId};
use rayon::prelude::*;
use terrain::{upgrade, Gdm, GdmHeader};

use super::terrain_node::World;
use super::{configs, invalid, number, Kind, Merge, Output, Proposal, Result, Source, Target};
use crate::foliage_edit::{basegame_foliage, read_foliage_template, FoliageTemplate};
use crate::SceneError;

/// Bits of the growth state in the main layer. Further bits belong to the haulm.
const STATE_BITS: u32 = 4;

/// A `<FoliageType>` of the old map.
#[derive(Clone, Debug)]
pub(super) struct OldPlant {
    pub name: String,
    /// `<FoliageMultiLayer>` and index of the type in it.
    layer: usize,
    index: usize,
    /// Own density map without type index (weeds, stones).
    pub single: bool,
    /// The foliage XML is part of the mod.
    pub local: bool,
    filename: String,
    xml: PathBuf,
    pub states: Vec<String>,
    /// Bits the XML uses.
    pub bits: u32,
    /// Pixels per state (0 = nothing).
    used: Vec<u64>,
    pub share: f64,
    /// i3d files of the plant relative to the mod folder.
    pub scenes: Vec<PathBuf>,
}

impl OldPlant {
    /// Channels of its own density map.
    pub fn channels(&self) -> u32 {
        self.bits
    }

    /// States on the map without counterpart among `new`.
    pub fn lost(&self, new: &[String]) -> Vec<String> {
        (1..self.used.len())
            .filter(|&s| self.used[s] > 0)
            .filter_map(|s| match self.states.get(s - 1) {
                Some(name) => find_state(name, new).is_none().then(|| name.clone()),
                // A value without definition is invisible in the game, too.
                None => None,
            })
            .collect()
    }
}

/// Lower case without blanks: `harvest ready 3` = `harvestReady3`.
fn plain(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// State of the same meaning, counted from 1.
fn find_state(old: &str, new: &[String]) -> Option<u32> {
    let find = |name: &str| new.iter().position(|n| plain(n) == name).map(|i| i as u32 + 1);
    let old = plain(old);
    find(&old).or_else(|| {
        let other: &[&str] = match old.as_str() {
            "tiretracks" => &["harvested", "cut"],
            "cut2" => &["cutrolled", "cut"],
            // Extra looks of the meadow in FS22 maps.
            "grassweed" | "grassclover" => &["harvestready"],
            "harvested" => &["cut"],
            "greenbig2" => &["greenbig"],
            "greenmiddle2" => &["greenmiddle"],
            "greensmall2" => &["greensmall"],
            _ => &[],
        };
        other.iter().find_map(|n| find(n))
    })
}

/// Plants of the base game without brushes and without files whose model is missing.
pub(super) fn templates(data: &Path) -> Vec<FoliageTemplate> {
    basegame_foliage(data)
        .into_iter()
        .filter(|t| !t.name.starts_with("paintable") && !t.states.is_empty())
        .filter(|t| {
            let Ok(doc) = configs::load(&t.path) else { return false };
            let ok = doc.iter_tag("foliageLayer").all(|l| {
                doc.get(l, "shapeSource").is_none_or(|s| t.path.with_file_name(s.as_ref()).is_file())
            });
            ok
        })
        .collect()
}

fn system(doc: &Document, terrain: NodeId) -> Option<NodeId> {
    doc.descendants(terrain).find(|&n| doc.tag(n) == "FoliageSystem")
}

fn density_file(source: &Source, files: &HashMap<u32, String>, id: u32) -> Result<PathBuf> {
    let name = files.get(&id).ok_or_else(|| invalid(t!("File {id} is missing")))?;
    Ok(source.resolve(&source.base(), name).with_extension("gdm"))
}

fn load_gdm(path: &Path) -> Result<Gdm> {
    let bytes = std::fs::read(path).map_err(|source| SceneError::Io { path: path.to_owned(), source })?;
    Gdm::decode(&bytes).map_err(|e| invalid(format!("{}: {e}", path.display())))
}

pub(super) fn read(source: &Source, doc: &Document, terrain: NodeId, files: &HashMap<u32, String>) -> Result<Vec<OldPlant>> {
    let Some(system) = system(doc, terrain) else { return Ok(vec![]) };
    let base = source.base();
    let layers = doc.children(system).filter(|&n| doc.tag(n) == "FoliageMultiLayer").collect::<Vec<_>>();
    let layers = layers
        .into_iter()
        .enumerate()
        .map(|(i, n)| {
            let types = doc
                .children(n)
                .filter(|&t| doc.tag(t) == "FoliageType")
                .map(|t| {
                    let file = number::<u32>(doc, t, "foliageXmlId").and_then(|id| files.get(&id)).cloned().unwrap_or_default();
                    (doc.get(t, "name").unwrap_or_default().into_owned(), file)
                })
                .collect::<Vec<_>>();
            Ok((i, number::<u32>(doc, n, "densityMapId").unwrap_or(0), number::<u32>(doc, n, "numTypeIndexChannels").unwrap_or(0), types))
        })
        .collect::<Result<Vec<_>>>()?;
    let lists = layers
        .into_par_iter()
        .map(|(layer, file, type_bits, types)| {
            let gdm = load_gdm(&density_file(source, files, file)?)?;
            let hist = upgrade::histogram(&gdm).map_err(invalid)?;
            let total = (gdm.size() * gdm.size()) as f64;
            let state_mask = (1usize << STATE_BITS) - 1;
            let mut used = vec![vec![0u64; state_mask + 1]; types.len()];
            for (v, &n) in hist.iter().enumerate().filter(|(_, &n)| n > 0) {
                let (t, s) = if type_bits == 0 { (usize::from(v != 0), v) } else { (v & ((1 << type_bits) - 1), v >> type_bits) };
                if let Some(u) = t.checked_sub(1).and_then(|t| used.get_mut(t)) {
                    u[s & state_mask] += n;
                }
            }
            Ok(types
                .into_iter()
                .zip(used)
                .enumerate()
                .map(|(index, ((name, filename), used))| {
                    let xml = source.resolve(&base, &filename);
                    let template = read_foliage_template(&xml, filename.clone());
                    let scenes = configs::load(&xml).map_or(vec![], |d| {
                        let mut list = d.iter_tag("foliageLayer").filter_map(|l| d.get(l, "shapeSource")).filter(|s| !s.starts_with('$'))
                            .filter_map(|s| source.relative(&xml.with_file_name("").join(s.as_ref()))).collect::<Vec<_>>();
                        list.dedup();
                        list
                    });
                    OldPlant {
                        name,
                        layer,
                        index,
                        single: type_bits == 0,
                        local: !filename.starts_with('$'),
                        filename,
                        xml,
                        states: template.as_ref().map_or(vec![], |t| t.states.clone()),
                        bits: template.map_or(STATE_BITS, |t| t.state_channels),
                        share: used[1..].iter().sum::<u64>() as f64 / total,
                        used,
                        scenes,
                    }
                })
                .collect::<Vec<_>>())
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(lists.into_iter().flatten().collect())
}

/// Where a plant went, for the map configuration.
#[derive(Clone, Debug)]
pub(super) struct Placed {
    pub old: String,
    /// Name of the layer, `None` if the plant does not exist anymore.
    pub new: Option<String>,
    /// Foliage XML as seen from the mod folder.
    pub filename: String,
    pub kept: bool,
    /// New state for every old one.
    pub states: Vec<u32>,
}

/// Name without the suffix of the map: `decoFoliageEU` → `decoFoliage`.
fn neutral(name: &str) -> &str {
    ["EU", "US", "AS"].iter().find_map(|s| name.strip_suffix(s)).unwrap_or(name)
}

/// Foliage XML of a type that the base-game map brings along. The meadow is the American one on every map.
pub(super) fn standard(filename: String) -> String {
    if filename.starts_with("$data/foliage/meadow/") { MEADOW.to_owned() } else { filename }
}

const MEADOW: &str = "$data/foliage/meadow/meadowUS/meadowUS.xml";

struct Slot {
    name: String,
    filename: String,
    /// Chosen for a plant of the map, not only part of the base-game list.
    taken: bool,
    bits: u32,
}

pub(super) fn convert(p: &Proposal, m: &mut Merge, world: &World, out: &mut Output) -> Result<Vec<Placed>> {
    let (Some(system), Some(from_system)) = (system(m.doc, world.terrain), system(m.from, world.from_terrain)) else { return Ok(vec![]) };
    let typed = |doc: &Document, n: NodeId| number::<u32>(doc, n, "numTypeIndexChannels").unwrap_or(0) > 0;
    // The base game keeps its crops in the layer with the most types.
    let reference = m
        .from
        .children(from_system)
        .filter(|&n| m.from.tag(n) == "FoliageMultiLayer" && typed(m.from, n))
        .max_by_key(|&n| m.from.children(n).count())
        .ok_or_else(|| invalid(t!("The base-game map has no plants")))?;
    for (name, value) in m.from.attrs(from_system).map(|(k, v)| (k.to_owned(), v.to_owned())).collect::<Vec<_>>() {
        m.doc.set(system, &name, &value);
    }
    let layers = m.doc.children(system).filter(|&n| m.doc.tag(n) == "FoliageMultiLayer").collect::<Vec<_>>();
    let files = m.names.clone();
    let mut placed = Vec::new();
    let mut filled = false;
    for (li, &layer) in layers.iter().enumerate() {
        let id = number::<u32>(m.doc, layer, "densityMapId").unwrap_or(0);
        let path = density_file(&p.source, &files, id)?;
        let gdm = load_gdm(&path)?;
        let plants = p.old_plants.iter().filter(|o| o.layer == li).collect::<Vec<_>>();
        if plants.first().is_some_and(|o| o.single) {
            single(p, m, layer, plants[0], &path, &gdm, &mut placed, out)?;
            continue;
        }
        let type_bits = number::<u32>(m.doc, layer, "numTypeIndexChannels").unwrap_or(0);
        let mut slots = Vec::new();
        if !std::mem::replace(&mut filled, true) {
            for t in m.from.children(reference).filter(|&t| m.from.tag(t) == "FoliageType") {
                let filename = number::<u32>(m.from, t, "foliageXmlId").and_then(|id| m.from_names.get(&id)).cloned().map(standard).unwrap_or_default();
                let bits = p.plants.iter().find(|x| x.filename == filename).map_or(STATE_BITS, |x| x.state_channels);
                slots.push(Slot { name: m.from.get(t, "name").unwrap_or_default().into_owned(), filename, taken: false, bits });
            }
        }
        // For every old type: new type (from 1), new state per old state, haulm.
        let mut moves: Vec<Option<(u32, Vec<u32>, bool)>> = vec![None; plants.len()];
        for plant in &plants {
            let row = p.rows.iter().find(|r| r.kind == Kind::Plant && std::ptr::eq(&p.old_plants[r.members[0]], *plant));
            let target = row.map_or(Target::Keep, |r| r.target);
            let (name, filename, bits, states) = match target {
                Target::Template(i) => {
                    let t = &p.plants[i];
                    let last = t.states.len() as u32;
                    let states = (0..1u32 << STATE_BITS)
                        .map(|s| match (s, plant.states.get((s as usize).wrapping_sub(1))) {
                            (0, _) => 0,
                            (_, Some(old)) => find_state(old, &t.states).unwrap_or(s.min(last)),
                            (_, None) => s.min(last),
                        })
                        .collect::<Vec<_>>();
                    let lost = plant.lost(&t.states);
                    if !lost.is_empty() {
                        out.log.push(t!("Check – {} → {}: no counterpart for {}, replaced by the nearest state", plant.name, t.name, lost.join(", ")));
                    }
                    let name = neutral(&t.name);
                    // The stones on the fields already have this name, in a layer of their own.
                    let taken = p.old_plants.iter().any(|o| o.single && o.name.eq_ignore_ascii_case(name));
                    (if taken { plant.name.clone() } else { name.to_owned() }, t.filename.clone(), t.state_channels, states)
                }
                Target::Keep | Target::Remove if target == Target::Remove || !plant.local => {
                    out.log.push(if target == row.map_or(target, |r| r.suggested) {
                        t!("Check – plant {} does not exist in FS25 and was removed", plant.name)
                    } else {
                        t!("Plant {} removed as chosen", plant.name)
                    });
                    if plant.local {
                        out.unused.extend(p.source.relative(&plant.xml));
                        out.unused.extend(plant.scenes.iter().cloned());
                    }
                    placed.push(Placed { old: plant.name.clone(), new: None, filename: String::new(), kept: false, states: vec![] });
                    continue;
                }
                Target::Keep | Target::Remove => (plant.name.clone(), plant.filename.clone(), plant.bits, (0..1 << STATE_BITS).collect()),
            };
            let free = slots.iter().position(|s| neutral(&s.name).eq_ignore_ascii_case(neutral(&name)) && (!s.taken || s.filename == filename));
            let slot = free.unwrap_or_else(|| {
                let unique = std::iter::once(name.clone()).chain((2..).map(|i| format!("{name}{i}")));
                let name = unique.into_iter().find(|n| !slots.iter().any(|s| s.name.eq_ignore_ascii_case(n))).unwrap_or_default();
                slots.push(Slot { name, filename: String::new(), taken: false, bits: 0 });
                slots.len() - 1
            });
            let entry = &mut slots[slot];
            (entry.taken, entry.bits) = (true, bits);
            entry.filename = filename.clone();
            moves[plant.index] = Some((slot as u32 + 1, states.clone(), bits > STATE_BITS));
            let kept = target == Target::Keep;
            if !kept && plant.local {
                out.unused.extend(p.source.relative(&plant.xml));
                out.unused.extend(plant.scenes.iter().cloned());
            }
            out.log.push(if kept { t!("Plant {} – FS22 original kept", plant.name) } else { t!("Plant {} → {}", plant.name, entry.name) });
            placed.push(Placed { old: plant.name.clone(), new: Some(entry.name.clone()), filename: configs::from_root(&p.source, &filename), kept, states });
            if kept {
                adopt(p, plant, &entry.name.clone(), out)?;
            }
        }
        let new_types = (usize::BITS - slots.len().leading_zeros()).max(if li == 0 { 6 } else { type_bits });
        let state_bits = slots.iter().map(|s| s.bits).max().unwrap_or(0).max(STATE_BITS + 1);
        let header = GdmHeader::new_fs25(gdm.size(), (new_types + state_bits) as u8, vec![new_types as u8], new_types as u8).map_err(invalid)?;
        let result = upgrade::remap(&gdm, header, |v| {
            let (t, s) = (v & ((1 << type_bits) - 1), v >> type_bits);
            let Some((ty, states, haulm)) = t.checked_sub(1).and_then(|t| moves.get(t as usize)).and_then(Option::as_ref) else { return 0 };
            let haulm = if *haulm { s >> STATE_BITS & ((1 << (state_bits - STATE_BITS)) - 1) } else { 0 };
            let s = states[(s & ((1 << STATE_BITS) - 1)) as usize] | haulm << STATE_BITS;
            if s == 0 { 0 } else { ty | s << new_types }
        })
        .map_err(invalid)?;
        out.put(&p.source, &path, result.encode())?;
        for t in m.doc.children(layer).collect::<Vec<_>>() {
            m.remove(t)?;
        }
        for s in &slots {
            let id = m.file(&s.filename)?.to_string();
            let node = m.doc.create_element_with("FoliageType", &[("name", &s.name), ("foliageXmlId", &id)]);
            m.doc.append_child(layer, node)?;
        }
        for (name, value) in [("numChannels", new_types + state_bits), ("numTypeIndexChannels", new_types), ("compressionChannels", new_types)] {
            m.doc.set(layer, name, &value.to_string());
        }
    }
    Ok(placed)
}

/// Weeds and stones: one plant with its own density map.
#[allow(clippy::too_many_arguments)]
fn single(p: &Proposal, m: &mut Merge, layer: NodeId, plant: &OldPlant, path: &Path, gdm: &Gdm, placed: &mut Vec<Placed>, out: &mut Output) -> Result<()> {
    let template = p.plant_candidates(&plant.name).into_iter().next().map(|i| &p.plants[i]);
    let channels = gdm.header.num_channels;
    let states = match template {
        Some(t) => {
            let node = m.doc.children(layer).find(|&n| m.doc.tag(n) == "FoliageType");
            if let Some(node) = node {
                m.dropped.extend(number::<u32>(m.doc, node, "foliageXmlId"));
                let id = m.file(&t.filename)?;
                m.doc.set(node, "foliageXmlId", &id.to_string());
            }
            (0..1u32 << channels).map(|s| plant.states.get((s as usize).wrapping_sub(1)).and_then(|n| find_state(n, &t.states)).unwrap_or(s)).collect()
        }
        None => {
            if plant.local {
                adopt(p, plant, &plant.name, out)?;
            }
            (0..1u32 << channels).collect::<Vec<_>>()
        }
    };
    let header = GdmHeader::new_fs25(gdm.size(), channels, vec![], 0).map_err(invalid)?;
    out.put(&p.source, path, upgrade::remap(gdm, header, |v| states[v as usize]).map_err(invalid)?.encode())?;
    let filename = template.map_or_else(|| configs::from_root(&p.source, &plant.filename), |t| t.filename.clone());
    placed.push(Placed { old: plant.name.clone(), new: Some(plant.name.clone()), filename, kept: template.is_none(), states });
    Ok(())
}

/// `green small 2` → `greenSmall2`, as GIANTS renamed the states.
fn state_name(old: &str) -> String {
    let mut words = old.split(' ').filter(|w| !w.is_empty());
    let mut out = words.next().unwrap_or_default().to_owned();
    for w in words {
        let mut c = w.chars();
        out.extend(c.next().into_iter().flat_map(char::to_uppercase));
        out.push_str(c.as_str());
    }
    out
}

const PERIODS: [&str; 12] = [
    "EARLY_SPRING", "MID_SPRING", "LATE_SPRING", "EARLY_SUMMER", "MID_SUMMER", "LATE_SUMMER", "EARLY_AUTUMN", "MID_AUTUMN", "LATE_AUTUMN",
    "EARLY_WINTER", "MID_WINTER", "LATE_WINTER",
];

/// Crop attributes: element and attribute in `maps_fruitTypes.xml` → element and attribute in the foliage XML.
const CROP: &[(&str, &str, &str, &str)] = &[
    ("", "shownOnMap", "", "shownOnMap"),
    ("", "useForFieldJob", "", "useForFieldMissions"),
    ("mapColors", "default", "mapColors", "default"),
    ("mapColors", "colorBlind", "mapColors", "colorBlind"),
    ("windrow", "name", "windrow", "fillType"),
    ("windrow", "litersPerSqm", "windrow", "litersPerSqm"),
    ("harvest", "literPerSqm", "harvest", "litersPerSqm"),
    ("harvest", "cutHeight", "harvest", "cutHeight"),
    ("harvest", "forageCutHeight", "harvest", "forageCutHeight"),
    ("harvest", "beeYieldBonusPercentage", "harvest", "beeYieldBonusPercentage"),
    ("harvest", "chopperTypeName", "harvest", "chopperType"),
    ("harvestGroundTypeChange", "groundType", "harvest", "groundType"),
    ("growth", "resetsSpray", "growth", "resetsSpray"),
    ("growth", "growthRequiresLime", "growth", "growthRequiresLime"),
    ("options", "lowSoilDensityRequired", "soil", "lowDensityRequired"),
    ("options", "increasesSoilDensity", "soil", "increasesDensity"),
    ("options", "consumesLime", "soil", "consumesLime"),
    ("options", "startSprayState", "soil", "startSprayLevel"),
    ("cultivation", "directionSnapAngle", "seeding", "directionSnapAngle"),
    ("cultivation", "needsRolling", "seeding", "needsRolling"),
    ("cultivation", "seedUsagePerSqm", "seeding", "litersPerSqm"),
    ("cultivation", "allowsSeeding", "seeding", "isAvailable"),
    ("cultivation", "plantsWeed", "seeding", "plantsWeed"),
    ("destruction", "canBeDestroyed", "cultivation", "isAllowed"),
    ("mulcher", "chopperTypeName", "mulcher", "chopperType"),
    ("preparing", "outputName", "haulm", "layerName"),
];

/// Growth states that get a property: first state, last state, property.
const MARKS: &[((&str, &str), (&str, &str), &str)] = &[
    (("", ""), ("growth", "numGrowthStates"), "isGrowing"),
    (("", ""), ("cropCare", "maxWeederState"), "allowsWeeding"),
    (("", ""), ("cropCare", "maxWeederHoeState"), "allowsHoeing"),
    (("growth", "witheredState"), ("growth", "witheredState"), "isWithered"),
    (("harvest", "cutState"), ("harvest", "cutState"), "isCut"),
    (("harvest", "minForageGrowthState"), ("harvest", "minForageGrowthState"), "isForageReady"),
    (("harvest", "minHarvestingGrowthState"), ("harvest", "maxHarvestingGrowthState"), "isHarvestReady"),
    (("growth", "firstRegrowthState"), ("growth", "firstRegrowthState"), "regrowthStart"),
    (("mulcher", "state"), ("mulcher", "state"), "isMulched"),
    (("destruction", "filterStart"), ("destruction", "filterEnd"), "isDestructibleByWheel"),
    (("destruction", "state"), ("destruction", "state"), "isDestructedByWheel"),
    (("preparing", "minGrowthState"), ("preparing", "maxGrowthState"), "isPreparable"),
    (("preparing", "preparedGrowthState"), ("preparing", "preparedGrowthState"), "isPrepared"),
];

/// Writes the foliage XML of a kept plant with the crop data FS25 expects there.
fn adopt(p: &Proposal, plant: &OldPlant, name: &str, out: &mut Output) -> Result<()> {
    let mut doc = configs::load(&plant.xml)?;
    let named = |doc: &Document, tag: &str| doc.iter_tag(tag).find(|&n| doc.get(n, "name").is_some_and(|v| v.eq_ignore_ascii_case(&plant.name)));
    let lookup = |element: &str, tag: &str| {
        p.source.configs.iter().find_map(|c| {
            let doc = configs::load(&configs::referenced(&p.source, c, element)?).ok()?;
            let node = named(&doc, tag)?;
            Some((doc, node))
        })
    };
    upgrade_xml(&mut doc, name, lookup("fruitTypes", "fruitType"), lookup("growth", "fruit"))?;
    let bytes = doc.to_bytes().map_err(invalid)?;
    out.put(&p.source, &plant.xml, bytes)
}

pub(super) fn upgrade_xml(doc: &mut Document, name: &str, fruit: Option<(Document, NodeId)>, growth: Option<(Document, NodeId)>) -> Result<()> {
    let root = doc.root();
    for layer in doc.iter_tag("foliageLayer").collect::<Vec<_>>() {
        // Set once per foliage system in FS25.
        for old in ["cellSize", "objectMask", "decalLayer"] {
            doc.remove_attr(layer, old);
        }
    }
    for s in doc.iter_tag("foliageState").collect::<Vec<_>>() {
        if let Some(old) = doc.get(s, "name").map(|n| n.into_owned()) {
            doc.set(s, "name", &state_name(&old));
        }
    }
    let main = doc.iter_tag("foliageLayer").next();
    let states = main.map_or(vec![], |l| doc.children(l).filter(|&n| doc.tag(n) == "foliageState").collect::<Vec<_>>());
    if doc.find(root, "fruitType").is_some() {
        return Ok(());
    }
    let Some((crops, crop)) = fruit else { return Ok(()) };
    let part = |tag: &str| if tag.is_empty() { Some(crop) } else { crops.find(crop, tag) };
    let value = |tag: &str, attr: &str| part(tag).and_then(|n| crops.get(n, attr)).map(|v| v.trim().to_owned());
    let count = |tag: &str, attr: &str| value(tag, attr).and_then(|v| v.parse::<usize>().ok());

    let node = doc.create_element_with("fruitType", &[("name", name)]);
    for &(from, attr, to, new) in CROP {
        let Some(v) = value(from, attr) else { continue };
        let target = if to.is_empty() {
            node
        } else if let Some(n) = doc.find(node, to) {
            n
        } else {
            let n = doc.create_element(to);
            doc.append_child(node, n)?;
            n
        };
        doc.set(target, new, &v);
    }
    let mark = |doc: &mut Document, first: usize, last: usize, attr: &str, v: &str| {
        for &s in states.iter().take(last).skip(first.max(1) - 1) {
            doc.set(s, attr, v);
        }
    };
    for &((a, b), (c, d), attr) in MARKS {
        let first = if a.is_empty() { Some(1) } else { count(a, b) };
        if let (Some(first), Some(last)) = (first, count(c, d).or(first)) {
            if last > 0 && first > 0 {
                mark(doc, first, last, attr, "true");
            }
        }
    }
    if count("destruction", "state").is_none() {
        if let Some(cut) = count("harvest", "cutState") {
            mark(doc, cut, cut, "isDestructedByWheel", "true");
        }
    }
    if let (Some(s), Some(ground)) = (count("growthGroundTypeChange", "state"), value("growthGroundTypeChange", "groundType")) {
        mark(doc, s, s, "groundType", &ground);
        if let Some(only) = value("growthGroundTypeChange", "groundTypeMask") {
            mark(doc, s, s, "groundTypeMask", &only);
        }
    }
    let state = |doc: &Document, i: usize| states.get(i.wrapping_sub(1)).and_then(|&s| doc.get(s, "name")).map(|n| n.into_owned());
    if let Some(align) = value("cultivation", "alignsToSun") {
        if let Some(l) = main {
            doc.set(l, "alignsToSun", &align);
        }
    }
    if let Some(harvest) = part("harvest") {
        for t in crops.children(harvest).filter(|&n| crops.tag(n) == "transition") {
            let names = (number(&crops, t, "srcState").and_then(|i| state(doc, i)), number(&crops, t, "targetState").and_then(|i| state(doc, i)));
            if let ((Some(a), Some(b)), Some(h)) = (names, doc.find(node, "harvest")) {
                let n = doc.create_element_with("transition", &[("src", &a), ("target", &b)]);
                doc.append_child(h, n)?;
            }
        }
    }
    doc.insert_child(root, 0, node)?;

    let Some((plan, crop)) = growth else { return Ok(()) };
    let seasonal = doc.create_element("seasonal");
    // A range like "1-4" allows several, FS25 takes one.
    if let Some(name) = plan.get(crop, "initialState").and_then(|v| v.rsplit('-').next()?.trim().parse().ok()).and_then(|i| state(doc, i)) {
        doc.set(seasonal, "initialState", &name);
    }
    for (i, name) in PERIODS.iter().enumerate() {
        let period = doc.create_element_with("period", &[("name", name)]);
        doc.append_child(seasonal, period)?;
        let Some(old) = plan.children(crop).find(|&n| plan.tag(n) == "period" && number(&plan, n, "index") == Some(i + 1)) else { continue };
        if plan.get_raw(old, "plantingAllowed") == Some("true") {
            doc.set(period, "plantingAllowed", "true");
        }
        for u in plan.children(old).filter(|&n| plan.tag(n) == "update") {
            let range = plan.get(u, "range").unwrap_or_default();
            let mut ends = range.split('-').filter_map(|v| v.trim().parse::<usize>().ok());
            let Some(first) = ends.next() else { continue };
            for from in first..=ends.next().unwrap_or(first) {
                let to = number(&plan, u, "set").or_else(|| Some(from + number::<usize>(&plan, u, "add")?));
                if let (Some(a), Some(b)) = (state(doc, from), to.and_then(|t| state(doc, t))) {
                    if a != b {
                        let n = doc.create_element_with("update", &[("startState", &a), ("endState", &b)]);
                        doc.append_child(period, n)?;
                    }
                }
            }
        }
    }
    let element = doc.create_element("growth");
    doc.append_child(element, seasonal)?;
    let at = doc.children(root).count();
    Ok(doc.insert_child(root, at, element)?)
}
