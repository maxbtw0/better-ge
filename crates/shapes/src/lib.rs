//! Reader/writer for GIANTS Engine `.i3d.shapes` files (Farming Simulator 25, versions 7/9/10).
//!
//! Layers:
//! - [`cipher`]: Salsa20-like stream cipher (seed 0 = plaintext),
//! - [`container`]: header + entity list ([`RawShapesFile`], byte-identical roundtrip),
//! - [`entity`]: typed payloads ([`Mesh`], [`Spline`], [`NavMesh`]); unknown data is kept raw.
//!
//! Format documentation: `docs/format/i3d-shapes.md`.
//!
//! ```no_run
//! let file = shapes::ShapesFile::load("mapUS.i3d.shapes")?;
//! for mesh in file.meshes() {
//!     let idx = mesh.indices_u32();
//!     println!("{} #{}: {} verts, {} tris", mesh.name, mesh.id, mesh.num_vertices(), idx.len() / 3);
//! }
//! let bytes = file.to_bytes()?; // re-encrypted with file.seed
//! # Ok::<(), shapes::Error>(())
//! ```

pub mod cipher;
pub mod container;
pub mod entity;
mod error;
mod io;
mod keys;

use std::collections::HashMap;
use std::path::Path;

pub use container::{RawEntity, RawShapesFile};
pub use entity::{
    etype, opt, uv_density, Attachment, Entity, Indices, Mesh, MeshKind, MeshTrailer, NavMesh, NavPoly, Skin, Spline, SplineKind,
    Subset, UnknownEntity,
};
pub use error::{Error, Result};

/// A `.i3d.shapes` file with typed entities.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapesFile {
    /// Format version (FS25 basegame: 7, 9, 10). Determines the payload layout on write.
    pub version: u8,
    /// Cipher seed; 0 = plaintext.
    pub seed: u8,
    pub entities: Vec<Entity>,
}

impl ShapesFile {
    pub fn new(version: u8, seed: u8) -> Self {
        Self { version, seed, entities: Vec::new() }
    }

    /// Loads, decrypts and parses a file (strict: any payload parse error fails).
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        Self::from_bytes(&std::fs::read(path)?)
    }

    pub fn from_bytes(raw: &[u8]) -> Result<Self> {
        Self::from_raw(RawShapesFile::from_bytes(raw)?)
    }

    /// Parses all entities; fails on the first payload error.
    pub fn from_raw(raw: RawShapesFile) -> Result<Self> {
        let (file, errors) = Self::parse_entities(raw, true);
        match errors.into_iter().next() {
            Some(e) => Err(e),
            None => Ok(file),
        }
    }

    /// Parses all entities; payloads that fail to parse are kept as [`Entity::Raw`] and their
    /// errors returned alongside.
    pub fn from_raw_lenient(raw: RawShapesFile) -> (Self, Vec<Error>) {
        Self::parse_entities(raw, false)
    }

    fn parse_entities(raw: RawShapesFile, strict: bool) -> (Self, Vec<Error>) {
        let version = raw.version;
        let total: usize = raw.entities.iter().map(|e| e.data.len()).sum();
        let mut slots: Vec<(usize, RawEntity, Option<Result<Entity>>)> =
            raw.entities.into_iter().enumerate().map(|(i, e)| (i, e, None)).collect();
        container::for_each_maybe_parallel(&mut slots, total, |(_, e, out)| {
            *out = Some(Entity::parse(e, version));
        });
        let mut entities = Vec::with_capacity(slots.len());
        let mut errors = Vec::new();
        for (i, raw_e, res) in slots {
            match res {
                Some(Ok(e)) => entities.push(e),
                Some(Err(err)) => {
                    errors.push(err.in_entity(i, raw_e.entity_type));
                    if strict {
                        break;
                    }
                    entities.push(Entity::Raw(raw_e));
                }
                None => entities.push(Entity::Raw(raw_e)),
            }
        }
        (Self { version: raw.version, seed: raw.seed, entities }, errors)
    }

    /// Serializes all entities into a container view.
    pub fn to_raw(&self) -> Result<RawShapesFile> {
        let entities = self
            .entities
            .iter()
            .enumerate()
            .map(|(i, e)| e.to_raw(self.version).map_err(|err| err.in_entity(i, e.entity_type())))
            .collect::<Result<Vec<_>>>()?;
        Ok(RawShapesFile { version: self.version, seed: self.seed, entities })
    }

    /// File image, encrypted with `self.seed`.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        self.to_raw()?.to_bytes()
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        std::fs::write(path, self.to_bytes()?)?;
        Ok(())
    }

    /// All mesh entities (types 1, 4, 5).
    pub fn meshes(&self) -> impl Iterator<Item = &Mesh> {
        self.entities.iter().filter_map(Entity::as_mesh)
    }
    pub fn splines(&self) -> impl Iterator<Item = &Spline> {
        self.entities.iter().filter_map(Entity::as_spline)
    }
    pub fn navmeshes(&self) -> impl Iterator<Item = &NavMesh> {
        self.entities.iter().filter_map(Entity::as_navmesh)
    }

    /// First entity with the given shapeId (linear search; use [`Self::id_index`] for many lookups).
    pub fn get(&self, id: u32) -> Option<&Entity> {
        self.entities.iter().find(|e| e.id() == Some(id))
    }
    pub fn get_mut(&mut self, id: u32) -> Option<&mut Entity> {
        self.entities.iter_mut().find(|e| e.id() == Some(id))
    }
    pub fn mesh(&self, id: u32) -> Option<&Mesh> {
        self.get(id).and_then(Entity::as_mesh)
    }

    /// shapeId -> entity index (first occurrence wins). Invalidated by changes to `entities`.
    pub fn id_index(&self) -> HashMap<u32, usize> {
        let mut m = HashMap::with_capacity(self.entities.len());
        for (i, e) in self.entities.iter().enumerate() {
            if let Some(id) = e.id() {
                m.entry(id).or_insert(i);
            }
        }
        m
    }
}
