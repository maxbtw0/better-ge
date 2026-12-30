//! Heights, info layers and the settings of the terrain node.

use std::path::{Path, PathBuf};

use i3dxml::{Document, NodeId};
use terrain::{png_io, upgrade, Grid, Grle};

use super::{invalid, number, Merge, Output, Proposal, Result};
use crate::fields::convert::ConvertOptions;
use crate::MapDocument;

/// Size of the base-game maps (m).
const BASE_SIZE: u32 = 2048;

/// The terrain while it is being converted.
pub(super) struct World {
    pub terrain: NodeId,
    pub from_terrain: NodeId,
    pub layers: NodeId,
    pub from_layers: NodeId,
    heights: Grid<u16>,
    height_scale: f32,
    /// Meters per height sample.
    spacing: f32,
}

impl World {
    fn size(&self) -> f32 {
        (self.heights.width - 1) as f32 * self.spacing
    }

    /// How many times larger than a base-game map.
    pub fn factor(&self) -> u32 {
        (self.size() / BASE_SIZE as f32).round().max(1.0) as u32
    }

    /// Density map on disk. The i3d may name the exchange format (`.png`), the game reads the `.gdm`.
    pub fn data_file(&self, p: &Proposal, m: &Merge, id: u32) -> Result<PathBuf> {
        let name = m.names.get(&id).ok_or_else(|| invalid(t!("File {id} is missing")))?;
        Ok(p.source.resolve(&p.source.base(), name).with_extension("gdm"))
    }

    /// Height of the ground, `None` outside of the map.
    fn height(&self, x: f32, z: f32) -> Option<f32> {
        let half = self.size() * 0.5;
        let (u, v) = ((x + half) / self.spacing, (z + half) / self.spacing);
        let last = (self.heights.width - 1) as f32;
        if !(0.0..=last).contains(&u) || !(0.0..=last).contains(&v) {
            return None;
        }
        let (i, j) = ((u as usize).min(self.heights.width - 2), (v as usize).min(self.heights.height - 2));
        let (fu, fv) = (u - i as f32, v - j as f32);
        let at = |x, y| self.heights.get(x, y) as f32;
        let (a, b) = (at(i, j) * (1.0 - fu) + at(i + 1, j) * fu, at(i, j + 1) * (1.0 - fu) + at(i + 1, j + 1) * fu);
        Some((a * (1.0 - fv) + b * fv) * self.height_scale / u16::MAX as f32)
    }
}

/// Attributes that belong to the map and not to the game version.
const OWN: [&str; 8] = ["name", "nodeId", "heightMapId", "heightScale", "unitsPerPixel", "translation", "rotation", "scale"];

pub(super) fn convert(p: &Proposal, m: &mut Merge, out: &mut Output) -> Result<World> {
    let node = |doc: &Document| {
        let terrain = doc.iter_tag("TerrainTransformGroup").next()?;
        Some((terrain, doc.find(terrain, "Layers")?))
    };
    let (Some((terrain, layers)), Some((from_terrain, from_layers))) = (node(m.doc), node(m.from)) else {
        return Err(invalid(t!("The map has no terrain")));
    };
    let id = number::<u32>(m.doc, terrain, "heightMapId").unwrap_or(0);
    let name = m.names.get(&id).ok_or_else(|| invalid(t!("File {id} is missing")))?;
    let path = p.source.resolve(&p.source.base(), name);
    let mut heights = png_io::load_heightmap(&path).map_err(|e| invalid(format!("{}: {e}", path.display())))?;
    let mut spacing = number::<f32>(m.doc, terrain, "unitsPerPixel").unwrap_or(1.0);
    let before = heights.width;
    if heights.width < 2 || heights.height < 2 {
        return Err(invalid(t!("The height map is empty")));
    }
    while spacing > 1.0 {
        let big = upgrade::double_vertices(&heights);
        // The promise of the converter: every measured height is still there.
        if upgrade::halve_vertices(&big) != heights {
            return Err(invalid(t!("Doubling the height map lost data")));
        }
        (heights, spacing) = (big, spacing * 0.5);
    }
    if heights.width != before {
        let mut bytes = Vec::new();
        png_io::write_heightmap(&mut bytes, &heights).map_err(invalid)?;
        out.put(&p.source, &path, bytes)?;
        m.doc.set(terrain, "unitsPerPixel", &spacing.to_string());
        out.log.push(t!("Height map {before}² → {}², all original heights kept", heights.width));
    }
    let height_scale = number::<f32>(m.doc, terrain, "heightScale").unwrap_or(255.0);
    let world = World { terrain, from_terrain, layers, from_layers, heights, height_scale, spacing };

    m.doc.remove_attr(terrain, "collisionMask");
    let from = m.from;
    for (name, value) in from.attrs(from_terrain).filter(|(n, _)| !OWN.contains(n)) {
        let value = if name == "materialId" { m.material(value)? } else { value.to_owned() };
        m.doc.set(terrain, name, &value);
    }
    replace(m, terrain, from_terrain, "OccluderLods")?;
    occluders(p, m, &world, out)?;
    replace(m, layers, from_layers, "LayerAttributes")?;
    info_layers(p, m, &world, out)?;
    Ok(world)
}

/// Without this file the game stands still for minutes while loading.
fn occluders(p: &Proposal, m: &mut Merge, world: &World, out: &mut Output) -> Result<()> {
    let Some(mesh) = terrain::occluders::Occluders::build(&world.heights, world.height_scale, world.spacing) else {
        out.log.push(t!("Check – no occluders for a height map of {}², the game computes them on every start", world.heights.width));
        return Ok(());
    };
    m.doc.set(world.terrain, "occNumLODs", &mesh.lods.to_string());
    for lod in m.doc.iter_tag("OccluderLod").collect::<Vec<_>>() {
        if number::<u32>(m.doc, lod, "occLodLevel").is_some_and(|l| l > mesh.lods) {
            m.remove(lod)?;
        }
    }
    out.files.insert(PathBuf::from(format!("{}.terrain.occluders.cache", slashes(&p.source.scene))), mesh.write());
    out.log.push(t!("Occluders of the terrain computed, the game loads the map without a long pause").to_string());
    Ok(())
}

/// Exchanges a child element for the one of the base-game map.
fn replace(m: &mut Merge, node: NodeId, from: NodeId, tag: &str) -> Result<()> {
    let Some(new) = m.from.find(from, tag) else { return Ok(()) };
    let at = match m.doc.find(node, tag) {
        Some(old) => {
            let at = m.doc.children(node).position(|n| n == old).unwrap_or(0);
            m.remove(old)?;
            at
        }
        None => 0,
    };
    let copy = m.copy(new)?;
    Ok(m.doc.insert_child(node, at, copy)?)
}

/// Pixels per side of the info layers of a base-game map.
fn layer_size(name: &str) -> Option<usize> {
    match name {
        "environment" => Some(512),
        "placementCollision" | "placementCollisionGenerated" => Some(2048),
        "fieldType" => Some(4096),
        _ => None,
    }
}

fn info_layers(p: &Proposal, m: &mut Merge, world: &World, out: &mut Output) -> Result<()> {
    let from = m.from;
    let list = |doc: &Document, node: NodeId| {
        doc.children(node).filter(|&n| doc.tag(n) == "InfoLayer").map(|n| (doc.get(n, "name").unwrap_or_default().into_owned(), n)).collect::<Vec<_>>()
    };
    let old = list(m.doc, world.layers);
    let data = world_folder(p, m, world);
    for (name, new) in list(from, world.from_layers) {
        let size = layer_size(&name).map(|s| s * world.factor() as usize);
        if let Some(&(_, node)) = old.iter().find(|o| o.0 == name) {
            if m.doc.children(node).next().is_none() {
                for g in from.children(new).collect::<Vec<_>>() {
                    let copy = m.copy(g)?;
                    m.doc.append_child(node, copy)?;
                }
            }
            let file = number::<u32>(m.doc, node, "fileId").and_then(|id| m.names.get(&id));
            let path = file.map(|f| p.source.resolve(&p.source.base(), f).with_extension("grle"));
            let (Some(size), Some(path)) = (size, path.filter(|f| f.is_file())) else { continue };
            let bytes = std::fs::read(&path).map_err(|source| crate::SceneError::Io { path: path.clone(), source })?;
            let mut layer = Grle::decode(&bytes).map_err(invalid)?;
            let small = layer.header.width;
            while layer.header.width < size {
                layer = upgrade::double_texels(&layer).map_err(invalid)?;
            }
            if layer.header.width != small {
                out.put(&p.source, &path, layer.encode().map_err(invalid)?)?;
                out.log.push(t!("Info layer {name} {small}² → {}²", layer.header.width));
            }
            continue;
        }
        let Some(size) = size else {
            out.log.push(t!("Check – terrain layer {name} is missing in the map"));
            continue;
        };
        let file = format!("{data}infoLayer_{name}.grle");
        let copy = m.copy(new)?;
        // The copy brought the file of the base-game map along.
        m.dropped.extend(number::<u32>(m.doc, copy, "fileId"));
        let id = m.file(&file)?;
        m.doc.set(copy, "fileId", &id.to_string());
        out.put(&p.source, &p.source.base().join(&file), Grle::new(size, size).encode().map_err(invalid)?)?;
        let at = m.doc.children(world.layers).collect::<Vec<_>>().iter().position(|&n| matches!(m.doc.tag(n), "DetailLayer" | "FoliageSystem"));
        let at = at.unwrap_or_else(|| m.doc.children(world.layers).count());
        m.doc.insert_child(world.layers, at, copy)?;
        out.log.push(t!("Info layer {name} added, empty"));
    }
    Ok(())
}

/// Folder of the height map as written in the i3d, with a slash at the end.
fn world_folder(p: &Proposal, m: &Merge, world: &World) -> String {
    let name = number::<u32>(m.doc, world.terrain, "heightMapId").and_then(|id| m.names.get(&id)).cloned().unwrap_or_default();
    match name.rsplit_once('/') {
        Some((dir, _)) if p.source.base().join(dir).is_dir() => format!("{dir}/"),
        _ => String::new(),
    }
}

/// Fields drawn with corner nodes become polygons.
pub(super) fn fields(p: &Proposal, doc: &mut Document, world: &World, out: &mut Output) -> Result<()> {
    let path = p.source.root.join(&p.source.scene);
    let owned = std::mem::replace(doc, Document::parse("<i3D/>").map_err(invalid)?);
    let mut map = MapDocument::from_document(owned, Some(path), p.source.paths.clone());
    let result = if map.legacy_fields(&[]).is_empty() {
        out.log.push(t!("Check – the map has no fields in the old format").into());
        Ok(())
    } else {
        let options = ConvertOptions { delete_old: true, ..Default::default() };
        map.convert_legacy_fields(&[], &options, &|x, z| world.height(x, z)).map(|r| {
            out.log.push(t!("{} field(s) converted to polygons", r.converted));
            if !r.skipped.is_empty() {
                out.log.push(t!("Check – {} field(s) without usable area: {}", r.skipped.len(), r.skipped.join(", ")));
            }
        })
    };
    *doc = map.document().clone();
    // The attributes of the deleted fields would stay behind.
    let ids = doc.iter().filter(|&n| doc.tag(n) != "UserAttribute").filter_map(|n| doc.get_raw(n, "nodeId")).collect::<std::collections::HashSet<_>>();
    let orphans = doc.iter_tag("UserAttribute").filter(|&n| doc.get_raw(n, "nodeId").is_none_or(|id| !ids.contains(id))).collect::<Vec<_>>();
    doc.remove_elements(&orphans)?;
    result
}

/// `Path` with slashes, as the game writes it.
pub(super) fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
