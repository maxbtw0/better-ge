//! Ground textures and field ground.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use i3dxml::{Document, NodeId};
use rayon::prelude::*;
use terrain::{upgrade, Gdm, GdmHeader};

use super::look::{self, Look};
use super::terrain_node::World;
use super::{invalid, number, Kind, Merge, Output, Proposal, Result, Source, Target};

/// A painted `<Layer>` of the old map.
#[derive(Clone, Debug)]
pub(super) struct OldLayer {
    pub name: String,
    pub diffuse: String,
    pub attributes: String,
    pub share: f64,
    pub look: Option<Look>,
}

pub(super) fn read(source: &Source, doc: &Document, terrain: NodeId, files: &HashMap<u32, String>) -> Result<Vec<OldLayer>> {
    let layers = doc.find(terrain, "Layers").expect("checked by the caller");
    let nodes = doc.children(layers).filter(|&n| doc.tag(n) == "Layer").collect::<Vec<_>>();
    let base = source.base();
    let file = |n: NodeId, attr: &str| number::<u32>(doc, n, attr).and_then(|id| files.get(&id)).cloned().unwrap_or_default();
    let list = nodes.into_iter().map(|n| (doc.get(n, "name").unwrap_or_default().into_owned(), file(n, "detailMapId"), file(n, "weightMapId"), doc.get(n, "attributes").unwrap_or_default().into_owned())).collect::<Vec<_>>();
    // Up to 100 pictures of 2048²: never more in memory than there are threads.
    Ok(list
        .into_par_iter()
        .map(|(name, diffuse, weight, attributes)| {
            let share = terrain::png_io::load_weight(source.resolve(&base, &weight))
                .map_or(0.0, |g| g.data.iter().map(|&v| v as u64).sum::<u64>() as f64 / (g.data.len() as f64 * 255.0));
            let look = Look::load(&source.resolve(&base, &diffuse));
            OldLayer { name, diffuse, attributes, share, look }
        })
        .collect())
}

/// Bit field of a density map.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bits {
    first: u32,
    num: u32,
}

impl Bits {
    fn get(self, v: u32) -> u32 {
        v >> self.first & ((1 << self.num) - 1)
    }
}

/// `combinedValuesChannels="0 4 0;4 5 0;9 3 0"`: type, angle, spray and in FS25 water.
fn channels(doc: &Document, layer: NodeId) -> Vec<Bits> {
    let text = doc.get(layer, "combinedValuesChannels").unwrap_or_default();
    text.split(';')
        .filter_map(|p| {
            let mut v = p.split_whitespace().filter_map(|x| x.parse().ok());
            Some(Bits { first: v.next()?, num: v.next()? })
        })
        .collect()
}

/// Names and values in a `fieldGround.xml`, e.g. `sown` → 6.
fn values(file: &Path, group: &str) -> BTreeMap<String, u32> {
    let Ok(doc) = super::configs::load(file) else { return BTreeMap::new() };
    let Some(node) = doc.iter_tag(group).next() else { return BTreeMap::new() };
    doc.children(node).filter_map(|n| Some((doc.tag(n).to_owned(), number(&doc, n, "value")?))).collect()
}

/// Old value → new value of the same name.
fn table(old: &BTreeMap<String, u32>, new: &BTreeMap<String, u32>, size: u32) -> Vec<u32> {
    let mut out = (0..size).collect::<Vec<_>>();
    for (name, &value) in old {
        if let (Some(slot), Some(&to)) = (out.get_mut(value as usize), new.get(name)) {
            *slot = to;
        }
    }
    out
}

pub(super) fn convert(p: &Proposal, m: &mut Merge, world: &World, out: &mut Output) -> Result<()> {
    layers(p, m, world, out)?;
    overlays(m, world)?;
    details(p, m, world, out)
}

/// New textures and settings, name and weight map stay.
fn layers(p: &Proposal, m: &mut Merge, world: &World, out: &mut Output) -> Result<()> {
    let nodes = m.doc.children(world.layers).filter(|&n| m.doc.tag(n) == "Layer").collect::<Vec<_>>();
    // Kept textures have no relief of their own. This asphalt is flat (exactly 0.5).
    let flat = p.grounds.iter().find(|t| t.source == "mapUS" && t.name == "ASPHALT").map(|t| t.layers[0].clone());
    let mut kept = Vec::new();
    for row in p.rows.iter().filter(|r| r.kind == Kind::Ground) {
        for (variant, &member) in row.members.iter().enumerate() {
            let node = nodes[member];
            let (template, textures) = match row.target {
                Target::Template(i) => (&p.grounds[i], true),
                // Behavior (firmness, porosity) of the texture that would replace it.
                Target::Keep | Target::Remove => match row.suggested {
                    Target::Template(i) => (&p.grounds[i], false),
                    Target::Keep | Target::Remove => continue,
                },
            };
            // Four FS22 variants share the two of FS25, in turns.
            let new = &template.layers[variant % template.layers.len()];
            for (name, value) in &new.attrs {
                let own = !textures && (name == "attributes" || name.starts_with("unit") || name == "blendContrast");
                if !own {
                    m.doc.set(node, name, value);
                }
            }
            if textures {
                for old in ["detailMapId", "normalMapId"] {
                    m.dropped.extend(number::<u32>(m.doc, node, old));
                }
                for (attr, file) in [("detailMapId", &new.diffuse), ("normalMapId", &new.normal)] {
                    set_file(m, node, attr, file.as_deref())?;
                }
                for old in ["unitOffsetU", "unitOffsetV"] {
                    if !new.attrs.iter().any(|a| a.0 == old) {
                        m.doc.remove_attr(node, old);
                    }
                }
            }
            if !textures {
                kept.push((node, "detailMapId", new.diffuse.clone()));
                kept.push((node, "normalMapId", new.normal.clone()));
            }
            let relief = if textures { Some(new) } else { flat.as_ref() };
            if let Some(r) = relief {
                set_file(m, node, "heightMapId", r.height.as_deref())?;
                set_file(m, node, "displacementMapId", r.displacement.as_deref())?;
            }
        }
        out.log.push(match row.target {
            Target::Keep => t!("Ground texture {} – FS22 original kept", row.name),
            target => t!("Ground texture {} → {}", row.name, p.target_name(row, target)),
        });
    }
    own_textures(p, m, &kept, out)
}

/// Brings kept textures into the format of the others, see [`look`].
fn own_textures(p: &Proposal, m: &mut Merge, kept: &[(NodeId, &str, Option<String>)], out: &mut Output) -> Result<()> {
    let base = p.source.base();
    let mut jobs = BTreeMap::new();
    for (node, attr, reference) in kept {
        let (Some(id), Some(reference)) = (number::<u32>(m.doc, *node, attr), reference) else { continue };
        if let Some(name) = m.names.get(&id) {
            jobs.entry(id).or_insert_with(|| (name.clone(), p.source.resolve(Path::new(""), reference)));
        }
    }
    let done = jobs
        .into_par_iter()
        .map(|(id, (name, reference))| Ok((id, look::matching(&p.source.resolve(&base, &name), &reference, None)?, name)))
        .collect::<Result<Vec<_>>>()?;
    let mut count = 0;
    for (id, bytes, name) in done {
        let Some(bytes) = bytes else { continue };
        // Textures of FS22 move into the mod.
        let new = match name.strip_prefix("$data/") {
            Some(rel) => format!("textures/fs22/{}", rel.replace('/', "_")),
            None => name.clone(),
        };
        let new = Path::new(&new).with_extension("dds").to_string_lossy().replace('\\', "/");
        out.put(&p.source, &base.join(&new), bytes)?;
        if new != name {
            let to = m.file(&new)?;
            for (node, attr, _) in kept {
                if number::<u32>(m.doc, *node, attr) == Some(id) {
                    m.doc.set(*node, attr, &to.to_string());
                    m.dropped.insert(id);
                }
            }
        }
        count += 1;
    }
    if count > 0 {
        out.log.push(t!("{count} kept ground textures converted to the texture format of FS25"));
    }
    Ok(())
}

fn set_file(m: &mut Merge, node: NodeId, attr: &str, file: Option<&str>) -> Result<()> {
    if let Some(name) = file {
        let id = m.file(name)?;
        m.doc.set(node, attr, &id.to_string());
    } else {
        m.doc.remove_attr(node, attr);
    }
    Ok(())
}

/// Field ground textures: the order of the FS25 types differs, so take them all.
fn overlays(m: &mut Merge, world: &World) -> Result<()> {
    for tag in ["OverlayLayer", "CombinedOverlayLayer"] {
        for n in m.doc.children(world.layers).filter(|&n| m.doc.tag(n) == tag).collect::<Vec<_>>() {
            m.remove(n)?;
        }
    }
    let from = m.from;
    for tag in ["OverlayLayer", "CombinedOverlayLayer"] {
        for n in from.children(world.from_layers).filter(|&n| from.tag(n) == tag) {
            let copy = m.copy(n)?;
            // Texture layers before the combinations, as in the base game.
            let list = m.doc.children(world.layers).collect::<Vec<_>>();
            let after = if tag == "OverlayLayer" { ["Layer", "OverlayLayer"].as_slice() } else { &["CombinedLayer", "CombinedOverlayLayer", "Layer", "OverlayLayer"] };
            let at = list.iter().rposition(|&n| after.contains(&m.doc.tag(n))).map_or(list.len(), |i| i + 1);
            m.doc.insert_child(world.layers, at, copy)?;
        }
    }
    Ok(())
}

fn details(p: &Proposal, m: &mut Merge, world: &World, out: &mut Output) -> Result<()> {
    let find = |doc: &Document, list: NodeId, name: &str| doc.children(list).find(|&n| doc.tag(n) == "DetailLayer" && doc.get_raw(n, "name") == Some(name));
    for name in ["terrainDetail", "terrainDetailHeight"] {
        let (Some(old), Some(new)) = (find(m.doc, world.layers, name), find(m.from, world.from_layers, name)) else {
            out.log.push(t!("Check – terrain layer {name} is missing in the map"));
            continue;
        };
        let id = number::<u32>(m.doc, old, "densityMapId").ok_or_else(|| invalid(t!("{name} without density map")))?;
        let path = world.data_file(p, m, id)?;
        let gdm = Gdm::decode(&std::fs::read(&path).map_err(|source| crate::SceneError::Io { path: path.clone(), source })?).map_err(invalid)?;
        let copy = m.copy(new)?;
        // The copy brought the density map of the base game along.
        m.dropped.extend(number::<u32>(m.doc, copy, "densityMapId"));
        m.doc.set(copy, "densityMapId", &id.to_string());
        let bytes = if name == "terrainDetail" {
            field_ground(p, m, old, copy, &gdm, out)?
        } else {
            tipped(m, old, copy, &gdm, out)?
        };
        let at = m.doc.children(world.layers).position(|n| n == old).unwrap_or(0);
        m.remove(old)?;
        m.doc.insert_child(world.layers, at, copy)?;
        out.put(&p.source, &path, bytes)?;
    }
    if let (None, Some(new)) = (m.doc.find(world.layers, "DisplacementLayer"), m.from.find(world.from_layers, "DisplacementLayer")) {
        let copy = m.copy(new)?;
        if let Some(size) = number::<u32>(m.doc, copy, "size") {
            m.doc.set(copy, "size", &(size * world.factor()).to_string());
        }
        let at = m.doc.children(world.layers).collect::<Vec<_>>().iter().rposition(|&n| m.doc.tag(n) == "DetailLayer").map_or(0, |i| i + 1);
        m.doc.insert_child(world.layers, at, copy)?;
    }
    Ok(())
}

/// Type and spray change their values, the angle keeps its precision, water is new.
fn field_ground(p: &Proposal, m: &mut Merge, old: NodeId, new: NodeId, gdm: &Gdm, out: &mut Output) -> Result<Vec<u8>> {
    let (from, to) = (channels(m.doc, old), channels(m.doc, new));
    let ([ground, angle, spray, ..], [new_ground, new_angle, new_spray, water]) = (from.as_slice(), to.as_slice()) else {
        return Err(invalid(t!("Unknown channels of the field ground")));
    };
    let data = &p.source.paths.data_dir;
    let new_values = |group| values(&data.join("maps/maps_fieldGround.xml"), group);
    let old_values = |group| {
        let mut v = values(&p.source.old.join("maps/maps_fieldGround.xml"), group);
        for config in &p.source.configs {
            if let Some(file) = super::configs::referenced(&p.source, config, "fieldGround") {
                v.extend(values(&file, group));
            }
        }
        v
    };
    let types = table(&old_values("groundTypes"), &new_values("groundTypes"), 1 << ground.num);
    let sprays = table(&old_values("sprayTypes"), &new_values("sprayTypes"), 1 << spray.num);
    // More angles than FS25 uses by default stay, the channel counts are part of the map.
    let extra = angle.num.saturating_sub(new_angle.num);
    let widen = new_angle.num.saturating_sub(angle.num);
    let num = new_ground.num + new_angle.num + extra + new_spray.num + water.num;
    let (spray_at, water_at) = (new_spray.first + extra, water.first + extra);
    let header = GdmHeader::new_fs25(gdm.size(), num as u8, vec![], 0).map_err(invalid)?;
    let result = upgrade::remap(gdm, header, |v| {
        types[ground.get(v) as usize] | (angle.get(v) << widen) << new_angle.first | sprays[spray.get(v) as usize] << spray_at
    })
    .map_err(invalid)?;
    if extra > 0 {
        let bits = new_angle.num + extra;
        m.doc.set(new, "numDensityMapChannels", &num.to_string());
        m.doc.set(new, "compressionChannels", &num.to_string());
        let text = format!("0 {} 0;{} {bits} 0;{spray_at} {} 0;{water_at} {} 0", new_ground.num, new_angle.first, new_spray.num, water.num);
        m.doc.set(new, "combinedValuesChannels", &text);
        for group in m.doc.children(new).filter(|&n| m.doc.tag(n) == "Group").collect::<Vec<_>>() {
            match m.doc.get_raw(group, "name") {
                Some("GroundAngle") => {
                    m.doc.set(group, "numChannels", &bits.to_string());
                    for o in m.doc.children(group).collect::<Vec<_>>() {
                        m.doc.remove(o)?;
                    }
                    for i in 1..1u32 << bits {
                        let name = format!("-{} Degrees", i as f32 * 180.0 / (1 << bits) as f32);
                        let o = m.doc.create_element_with("Option", &[("value", &i.to_string()), ("name", &name)]);
                        m.doc.append_child(group, o)?;
                    }
                }
                Some("Spraytype") => m.doc.set(group, "firstChannel", &spray_at.to_string()),
                Some("Water") => m.doc.set(group, "firstChannel", &water_at.to_string()),
                _ => {}
            }
        }
    }
    out.log.push(t!("Field ground translated, {} field angles", 1u32 << (new_angle.num + extra)));
    Ok(result.encode())
}

/// Tipped goods. Maps are normally delivered without any.
fn tipped(m: &mut Merge, old: NodeId, new: NodeId, gdm: &Gdm, out: &mut Output) -> Result<Vec<u8>> {
    let hist = upgrade::histogram(gdm).map_err(invalid)?;
    let used = hist[1..].iter().any(|&n| n > 0);
    if used {
        // The number of a filling comes from the order of all height types, which differs between the games.
        out.log.push(t!("Check – tipped goods on the ground were removed, their numbers mean something else in FS25").into());
    }
    let _ = old;
    let num = number::<u8>(m.doc, new, "numDensityMapChannels").unwrap_or(12);
    let split = number::<u8>(m.doc, new, "compressionChannels").unwrap_or(6);
    Ok(Gdm::new(GdmHeader::new_fs25(gdm.size(), num, vec![split], 0).map_err(invalid)?).encode())
}
