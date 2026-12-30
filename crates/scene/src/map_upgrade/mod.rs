//! Terrain of an FS22 map for FS25 (map converter).
//!
//! [`Proposal::new`] looks at the map and suggests an FS25 counterpart for every ground texture and every plant.
//! After the user has checked the list, [`Proposal::convert`] rewrites the terrain:
//!
//! - heights get twice the resolution, every old height stays ([`terrain::upgrade`]),
//! - weight maps stay untouched, only the textures of the layers change,
//! - density maps keep their picture, their channels are translated by **name** (plant, growth state, ground type),
//! - field ground, tip layers, weeds and stones take the setup of an FS25 base-game map.
//!
//! Plants without counterpart keep their own model. Their crop data moves from `maps_fruitTypes.xml` and
//! `maps_growth.xml` into the foliage XML, where FS25 expects it.
//! Notes on the format: `docs/format/map-fs22.md`.

mod configs;
mod fills;
mod foliage;
mod ground;
mod look;
mod suggest;
mod terrain_node;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use i3dxml::{Document, NodeId};
use rayon::prelude::*;

use crate::foliage_edit::FoliageTemplate;
use crate::ground_textures::GroundTemplate;
use crate::{PathConfig, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

pub(crate) fn invalid(e: impl std::fmt::Display) -> SceneError {
    SceneError::Invalid(e.to_string())
}

/// Base-game map whose textures and settings are preferred.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Europe,
    America,
    Asia,
}

impl Region {
    pub const ALL: [Region; 3] = [Region::Europe, Region::America, Region::Asia];

    /// Folder of the base-game map.
    pub fn map(self) -> &'static str {
        match self {
            Region::Europe => "mapEU",
            Region::America => "mapUS",
            Region::Asia => "mapAS",
        }
    }
}

/// Where the map lies.
#[derive(Clone, Debug)]
pub struct Source {
    /// Mod folder.
    pub root: PathBuf,
    /// Scene of the map, relative to `root`.
    pub scene: PathBuf,
    /// Map configurations (`map.xml`) that use the scene, relative to `root`.
    pub configs: Vec<PathBuf>,
    pub paths: PathConfig,
    /// `data` folder of FS22.
    pub old: PathBuf,
}

impl Source {
    fn base(&self) -> PathBuf {
        self.root.join(self.scene.parent().unwrap_or(Path::new("")))
    }

    /// File of an i3d or of a map configuration on disk.
    fn resolve(&self, base: &Path, name: &str) -> PathBuf {
        match name.strip_prefix("$data/") {
            Some(rel) => {
                let new = self.paths.data_dir.join(rel);
                // Textures are named `.png` and stored as `.dds`.
                if new.is_file() || new.with_extension("dds").is_file() { new } else { self.old.join(rel) }
            }
            None => base.join(name),
        }
    }

    /// `path` relative to the mod folder, `None` outside of it.
    fn relative(&self, path: &Path) -> Option<PathBuf> {
        crate::paths::lexical(path).strip_prefix(crate::paths::lexical(&self.root)).ok().map(Path::to_owned)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ground,
    Plant,
}

/// What a ground texture or a plant becomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The FS22 original.
    Keep,
    /// Nothing: the plant disappears from the map (plants only).
    Remove,
    /// Index into [`Proposal::grounds`] or [`Proposal::plants`].
    Template(usize),
}

/// One line of the list.
#[derive(Clone, Debug)]
pub struct Row {
    pub kind: Kind,
    pub name: String,
    /// Part of the map covered, 0…1.
    pub share: f64,
    /// The suggestion, and what is currently chosen.
    pub suggested: Target,
    pub target: Target,
    /// The names match. Otherwise the user should have a look.
    pub sure: bool,
    /// Texture on disk.
    pub preview: Option<PathBuf>,
    /// Layers (ground) or index of the type (plant).
    members: Vec<usize>,
}

/// Suggested translation of the terrain, to be checked by the user.
#[derive(Clone, Debug)]
pub struct Proposal {
    source: Source,
    region: Region,
    pub rows: Vec<Row>,
    pub grounds: Vec<GroundTemplate>,
    /// Pictures of [`Proposal::grounds`].
    looks: Vec<Option<look::Look>>,
    pub plants: Vec<FoliageTemplate>,
    layers: Vec<ground::OldLayer>,
    old_plants: Vec<foliage::OldPlant>,
}

/// Result of [`Proposal::convert`].
#[derive(Debug, Default)]
pub struct Output {
    /// New contents, relative to the mod folder.
    pub files: BTreeMap<PathBuf, Vec<u8>>,
    /// Files of the source that must not be copied.
    pub skip: BTreeSet<PathBuf>,
    /// Files of the source that the map itself does not use anymore. Other parts of the mod may still need them.
    pub unused: BTreeSet<PathBuf>,
    pub log: Vec<String>,
}

impl Output {
    fn put(&mut self, source: &Source, path: &Path, bytes: Vec<u8>) -> Result<()> {
        let rel = source.relative(path).ok_or_else(|| invalid(t!("File is outside the mod: {}", path.display())))?;
        self.files.insert(rel, bytes);
        Ok(())
    }
}

impl Proposal {
    /// `None` if the scene has no terrain with layers.
    pub fn new(source: Source, doc: &Document) -> Result<Option<Proposal>> {
        let Some(terrain) = doc.iter_tag("TerrainTransformGroup").next() else { return Ok(None) };
        if doc.find(terrain, "Layers").is_none() {
            return Ok(None);
        }
        let files = file_names(doc);
        let layers = ground::read(&source, doc, terrain, &files)?;
        let old_plants = foliage::read(&source, doc, terrain, &files)?;
        let grounds = crate::ground_textures::basegame_catalog(&source.paths.data_dir)
            .into_iter()
            .filter(|t| t.layers.iter().all(|l| l.diffuse.is_some() && !l.attrs.is_empty()))
            .collect::<Vec<GroundTemplate>>();
        let picture = |f: &Option<String>| look::Look::load(&source.resolve(Path::new(""), f.as_deref()?));
        let looks = grounds.par_iter().map(|t| look::Look::mean(&t.layers.iter().filter_map(|l| picture(&l.diffuse)).collect::<Vec<_>>())).collect();
        let plants = foliage::templates(&source.paths.data_dir);
        let region = suggest::region(&layers);
        let mut out = Proposal { source, region, rows: vec![], grounds, looks, plants, layers, old_plants };
        out.suggest();
        Ok(Some(out))
    }

    pub fn region(&self) -> Region {
        self.region
    }

    /// Suggest everything anew with another base-game map. Choices of the user are lost.
    pub fn set_region(&mut self, region: Region) {
        self.region = region;
        self.suggest();
    }

    /// Texture of a choice on disk, for the preview.
    pub fn preview(&self, row: &Row) -> Option<PathBuf> {
        match row.target {
            Target::Keep => row.preview.clone(),
            Target::Remove => None,
            Target::Template(i) => match row.kind {
                Kind::Ground => self.grounds[i].diffuse().map(|d| self.source.resolve(Path::new(""), d)),
                Kind::Plant => None,
            },
        }
    }

    pub fn target_name(&self, row: &Row, target: Target) -> String {
        match target {
            Target::Remove => t!("None##plant").into(),
            Target::Keep => t!("Keep original").into(),
            Target::Template(i) => match row.kind {
                Kind::Ground => format!("{} · {}", self.grounds[i].name, self.grounds[i].source),
                Kind::Plant => self.plants[i].filename.trim_start_matches("$data/foliage/").trim_end_matches(".xml").to_owned(),
            },
        }
    }

    /// Everything a row can become: nothing (plants), the original, then the textures of the chosen region, then the rest.
    pub fn choices(&self, row: &Row) -> Vec<Target> {
        let mut list = match row.kind {
            Kind::Ground => (0..self.grounds.len()).collect::<Vec<_>>(),
            Kind::Plant => (0..self.plants.len()).collect(),
        };
        if row.kind == Kind::Ground {
            list.sort_by_key(|&i| self.grounds[i].source != self.region.map());
        }
        let plant = row.kind == Kind::Plant;
        // A plant of the old game has no files here that could stay.
        let keep = !plant || self.old_plants[row.members[0]].local;
        let first = [(plant, Target::Remove), (keep, Target::Keep)];
        first.into_iter().filter(|f| f.0).map(|f| f.1).chain(list.into_iter().map(Target::Template)).collect()
    }

    /// Names of the growth states that occur on the map but do not exist in the chosen plant.
    pub fn lost_states(&self, row: &Row) -> Vec<String> {
        match (row.kind, row.target) {
            (Kind::Plant, Target::Template(i)) => {
                let old = &self.old_plants[row.members[0]];
                old.lost(&self.plants[i].states)
            }
            _ => vec![],
        }
    }

    /// Scenes of plants that stay FS22 models, relative to the mod folder.
    pub fn kept_scenes(&self) -> BTreeSet<PathBuf> {
        self.kept_plants().filter_map(|p| p.local.then(|| p.scenes.clone())).flatten().collect()
    }

    fn kept_plants(&self) -> impl Iterator<Item = &foliage::OldPlant> {
        self.rows.iter().filter(|r| r.kind == Kind::Plant && r.target == Target::Keep).map(|r| &self.old_plants[r.members[0]])
    }

    /// Goods (in capitals) that disappear together with the crops the user does not want. Goods of FS25 always stay.
    pub fn removed_goods(&self) -> BTreeSet<String> {
        let removed = self.rows.iter().filter(|r| r.kind == Kind::Plant && r.target == Target::Remove);
        configs::goods_of(&self.source, &removed.map(|r| r.name.to_ascii_uppercase()).collect())
    }

    /// Rewrites terrain and map configuration. `doc` is the scene of the map.
    pub fn convert(&self, doc: &mut Document) -> Result<Output> {
        let name = self.region.map();
        let file = self.source.paths.data_dir.join(format!("maps/{name}/{name}.i3d"));
        let reference = Document::load(&file).map_err(|source| SceneError::Io { path: file.clone(), source })?;
        let mut out = Output::default();
        let mut merge = Merge::new(doc, &reference);
        let world = terrain_node::convert(self, &mut merge, &mut out)?;
        ground::convert(self, &mut merge, &world, &mut out)?;
        let plants = foliage::convert(self, &mut merge, &world, &mut out)?;
        merge.remove_unused()?;
        terrain_node::fields(self, doc, &world, &mut out)?;
        configs::systems(self, doc, &mut out)?;
        configs::convert(self, &plants, &world, &mut out)?;
        // FS22 caches describe the old resolution, FS25 and the GIANTS Editor write new ones.
        let scene = self.source.root.join(&self.source.scene);
        let prefix = format!("{}.", scene.file_name().unwrap_or_default().to_string_lossy());
        for entry in std::fs::read_dir(self.source.base()).into_iter().flatten().flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if file.starts_with(&prefix) && file.ends_with(".cache") {
                out.skip.extend(self.source.relative(&entry.path()));
            }
        }
        Ok(out)
    }
}

/// `fileId` → name.
fn file_names(doc: &Document) -> HashMap<u32, String> {
    let Some(files) = doc.find(doc.root(), "Files") else { return HashMap::new() };
    doc.children(files)
        .filter_map(|n| Some((doc.get_raw(n, "fileId")?.trim().parse().ok()?, doc.get(n, "filename")?.into_owned())))
        .collect()
}

fn number<T: std::str::FromStr>(doc: &Document, node: NodeId, name: &str) -> Option<T> {
    doc.get_raw(node, name)?.trim().parse().ok()
}

/// Copies parts of a base-game scene into the map, together with their files and materials.
struct Merge<'a> {
    doc: &'a mut Document,
    from: &'a Document,
    names: HashMap<u32, String>,
    from_names: HashMap<u32, String>,
    /// Lower-case name → `fileId`.
    ids: HashMap<String, u32>,
    next: u32,
    materials: HashMap<String, String>,
    /// Files of removed elements.
    dropped: BTreeSet<u32>,
}

/// Attributes that refer to an entry of `<Files>`.
const FILE_ATTRS: [&str; 12] = [
    "fileId", "detailMapId", "normalMapId", "heightMapId", "displacementMapId", "weightMapId", "densityMapId", "foliageXmlId",
    "customShaderId", "referenceId", "blockMaskFileId", "clipMaskId",
];

impl<'a> Merge<'a> {
    fn new(doc: &'a mut Document, from: &'a Document) -> Self {
        let names = file_names(doc);
        let ids = names.iter().map(|(&id, n)| (n.to_ascii_lowercase(), id)).collect();
        let next = names.keys().max().map_or(1, |m| m + 1);
        Merge { from_names: file_names(from), doc, from, names, ids, next, materials: HashMap::new(), dropped: BTreeSet::new() }
    }

    /// Entry for a file name, new if necessary.
    fn file(&mut self, name: &str) -> Result<u32> {
        if let Some(&id) = self.ids.get(&name.to_ascii_lowercase()) {
            return Ok(id);
        }
        let id = self.next;
        self.next += 1;
        let files = self.doc.find(self.doc.root(), "Files").ok_or_else(|| invalid(t!("i3d without <Files>")))?;
        let node = self.doc.create_element_with("File", &[("fileId", &id.to_string()), ("filename", name)]);
        self.doc.append_child(files, node)?;
        self.ids.insert(name.to_ascii_lowercase(), id);
        self.names.insert(id, name.to_owned());
        Ok(id)
    }

    /// Copy of an element with its files and materials, not yet inserted.
    fn copy(&mut self, node: NodeId) -> Result<NodeId> {
        let copy = self.doc.copy_subtree(self.from, node)?;
        let nodes = self.doc.descendants(copy).collect::<Vec<_>>();
        for n in nodes {
            for attr in FILE_ATTRS {
                let Some(id) = number::<u32>(self.doc, n, attr) else { continue };
                let Some(name) = self.from_names.get(&id).cloned() else { continue };
                let id = self.file(&name)?;
                self.doc.set(n, attr, &id.to_string());
            }
            if self.doc.tag(n) != "Material" {
                if let Some(id) = self.doc.get_raw(n, "materialId").map(str::to_owned) {
                    let id = self.material(&id)?;
                    self.doc.set(n, "materialId", &id);
                }
            }
        }
        Ok(copy)
    }

    /// New ID of a base-game material.
    fn material(&mut self, id: &str) -> Result<String> {
        if let Some(new) = self.materials.get(id) {
            return Ok(new.clone());
        }
        let node = self
            .from
            .iter_tag("Material")
            .find(|&m| self.from.get_raw(m, "materialId") == Some(id))
            .ok_or_else(|| invalid(t!("Material {id} is missing in the base-game map")))?;
        let new = self.doc.iter_tag("Material").filter_map(|m| number::<u32>(self.doc, m, "materialId")).max().map_or(1, |m| m + 1).to_string();
        let copy = self.copy(node)?;
        self.doc.set(copy, "materialId", &new);
        let list = self.doc.find(self.doc.root(), "Materials").ok_or_else(|| invalid(t!("i3d without <Materials>")))?;
        self.doc.append_child(list, copy)?;
        self.materials.insert(id.to_owned(), new.clone());
        Ok(new)
    }

    fn remove(&mut self, node: NodeId) -> Result<()> {
        for n in self.doc.descendants(node).collect::<Vec<_>>() {
            self.dropped.extend(FILE_ATTRS.iter().filter_map(|a| number::<u32>(self.doc, n, a)));
        }
        Ok(self.doc.remove(node)?)
    }

    /// Drops the files that only removed elements used.
    fn remove_unused(&mut self) -> Result<()> {
        let files = self.doc.find(self.doc.root(), "Files").ok_or_else(|| invalid(t!("i3d without <Files>")))?;
        for n in self.doc.iter().collect::<Vec<_>>() {
            if self.doc.tag(n) != "File" {
                for id in FILE_ATTRS.iter().filter_map(|a| number::<u32>(self.doc, n, a)) {
                    self.dropped.remove(&id);
                }
            }
        }
        let list = self
            .doc
            .children(files)
            .filter(|&f| number::<u32>(self.doc, f, "fileId").is_some_and(|id| self.dropped.contains(&id)))
            .collect::<Vec<_>>();
        Ok(self.doc.remove_elements(&list)?)
    }
}
