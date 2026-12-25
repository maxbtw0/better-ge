//! Typed entity payloads (inverse pairs `parse` / `write`, byte-identical roundtrip).
//!
//! Every payload starts with the part header:
//! `i32 nameLen · char[nameLen] name (latin-1) · pad to 4 · u32 id` (id == `shapeId` in the i3d XML).
//! Bytes that are not understood (attachments, tree data, unknown types, leftovers) are kept raw.

use std::borrow::Cow;

use crate::container::RawEntity;
use crate::error::{Error, Result};
use crate::io::{latin1_decode, latin1_encode, Reader, Writer};

// ---------------------------------------------------------------------------------------------
// Option bits
// ---------------------------------------------------------------------------------------------

/// Vertex-attribute option bits of a mesh (`Mesh::options`).
pub mod opt {
    pub const NORMALS: u32 = 0x001;
    pub const UV1: u32 = 0x002;
    pub const UV2: u32 = 0x004;
    pub const UV3: u32 = 0x008;
    pub const UV4: u32 = 0x010;
    pub const COLOR: u32 = 0x020;
    pub const SKIN: u32 = 0x040;
    pub const TANGENTS: u32 = 0x080;
    /// Skinning with one bone index per vertex (merge groups), no weights.
    pub const SINGLE_BLEND: u32 = 0x100;
    pub const GENERIC: u32 = 0x200;
    /// Bits whose layout is known.
    pub const KNOWN: u32 = 0x3FF;
    /// All UV set bits, in order UV1..UV4.
    pub const UVS: [u32; 4] = [UV1, UV2, UV3, UV4];
    /// Hypothesis (community): "CPU mesh".
    pub const CPU_MESH: u32 = 0x0100_0000;
    /// Hypothesis (community): no bind pose (merge group vertices in bone-local space).
    pub const NO_BIND_POSE: u32 = 0x8000_0000;
    /// Seen on tree LOD0 shapes (type 4).
    pub const TREE: u32 = 0x0010_0000;
}

/// Entity type ids of the container.
pub mod etype {
    pub const SHAPE: i32 = 1;
    pub const SPLINE_CUBIC: i32 = 2;
    pub const NAVMESH: i32 = 3;
    pub const TREE_SHAPE: i32 = 4;
    pub const TREE_ATTACHMENTS: i32 = 5;
    pub const SPLINE_LINEAR: i32 = 6;
    pub const NURB_SURFACE: i32 = 7;
}

// ---------------------------------------------------------------------------------------------
// Part header
// ---------------------------------------------------------------------------------------------

fn read_part_header(r: &mut Reader) -> Result<(String, u32)> {
    let n = r.i32()?;
    if n < 0 {
        return Err(Error::invalid(format!("negative name length {n}")));
    }
    let name = latin1_decode(r.bytes(n as usize)?);
    r.align(4);
    Ok((name, r.u32()?))
}

fn write_part_header(w: &mut Writer, name: &str, id: u32) -> Result<()> {
    let nb = latin1_encode(name)?;
    w.i32(i32::try_from(nb.len()).map_err(|_| Error::invalid("name too long"))?);
    w.raw(&nb);
    w.align(4);
    w.u32(id);
    Ok(())
}

fn len_u32(n: usize, what: &str) -> Result<u32> {
    u32::try_from(n).map_err(|_| Error::invalid(format!("{what} too large: {n}")))
}

// ---------------------------------------------------------------------------------------------
// Mesh (types 1, 4, 5)
// ---------------------------------------------------------------------------------------------

/// Which of the mesh-like entity types this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MeshKind {
    /// Type 1: regular shape with physics attachments.
    Shape,
    /// Type 4: tree shape LOD0; tree data instead of attachments.
    TreeShape,
    /// Type 5: tree attachments (branches/leaves); no bounding sphere, tree data instead of attachments.
    TreeAttachments,
}

impl MeshKind {
    pub fn from_type(t: i32) -> Option<Self> {
        match t {
            etype::SHAPE => Some(Self::Shape),
            etype::TREE_SHAPE => Some(Self::TreeShape),
            etype::TREE_ATTACHMENTS => Some(Self::TreeAttachments),
            _ => None,
        }
    }
    pub fn entity_type(self) -> i32 {
        match self {
            Self::Shape => etype::SHAPE,
            Self::TreeShape => etype::TREE_SHAPE,
            Self::TreeAttachments => etype::TREE_ATTACHMENTS,
        }
    }
    pub fn is_tree(self) -> bool {
        self != Self::Shape
    }
}

/// A draw range of a mesh (one per material).
#[derive(Debug, Clone, PartialEq)]
pub struct Subset {
    pub first_vertex: u32,
    pub num_vertices: u32,
    pub first_index: u32,
    pub num_indices: u32,
    /// One UV density per UV set present in `Mesh::options` (UV1..UV4 order).
    pub uv_densities: Vec<f32>,
}

/// Index buffer in its on-disk width. The format uses u32 iff `numVertices > 65536`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Indices {
    U16(Vec<u16>),
    U32(Vec<u32>),
}

impl Indices {
    pub fn len(&self) -> usize {
        match self {
            Self::U16(v) => v.len(),
            Self::U32(v) => v.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Indices as u32; borrows when already stored as u32.
    pub fn as_u32(&self) -> Cow<'_, [u32]> {
        match self {
            Self::U16(v) => Cow::Owned(v.iter().map(|&i| i as u32).collect()),
            Self::U32(v) => Cow::Borrowed(v),
        }
    }
    pub fn get(&self, i: usize) -> Option<u32> {
        match self {
            Self::U16(v) => v.get(i).map(|&x| x as u32),
            Self::U32(v) => v.get(i).copied(),
        }
    }
    pub fn max(&self) -> Option<u32> {
        match self {
            Self::U16(v) => v.iter().max().map(|&x| x as u32),
            Self::U32(v) => v.iter().max().copied(),
        }
    }
    /// Builds indices from u32, choosing the width the format requires for `num_vertices`.
    pub fn for_vertex_count(indices: Vec<u32>, num_vertices: usize) -> Result<Self> {
        if Self::needs_u32(num_vertices) {
            Ok(Self::U32(indices))
        } else {
            indices
                .into_iter()
                .map(|i| u16::try_from(i).map_err(|_| Error::invalid(format!("index {i} does not fit u16"))))
                .collect::<Result<Vec<_>>>()
                .map(Self::U16)
        }
    }
    /// Format rule: u32 indices iff more than 65536 vertices.
    pub fn needs_u32(num_vertices: usize) -> bool {
        num_vertices > 0x10000
    }
}

/// Skinning data (option bit 0x40).
#[derive(Debug, Clone, PartialEq)]
pub enum Skin {
    /// Option 0x100 set: one bone index per vertex (merge groups).
    SingleBlend(Vec<u8>),
    /// Four weights and four bone indices per vertex.
    Weighted { weights: Vec<[f32; 4]>, bone_indices: Vec<[u8; 4]> },
}

/// Pre-cooked physics data appended to type-1 shapes (`tm` triangle mesh, `cm` convex hull).
#[derive(Debug, Clone, PartialEq)]
pub struct Attachment {
    pub flags: u32,
    /// Present iff `flags & 4`.
    pub floats: Option<[f32; 3]>,
    pub data: Vec<u8>,
}

/// What follows the vertex data.
#[derive(Debug, Clone, PartialEq)]
pub enum MeshTrailer {
    /// Type 1 with fewer than 4 bytes left (no attachment count).
    None,
    /// Type 1: attachment list.
    Attachments(Vec<Attachment>),
    /// Types 4/5: tree data, layout unknown, kept raw.
    Tree(Vec<u8>),
}

/// Mesh entity (types 1, 4, 5).
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    pub kind: MeshKind,
    pub name: String,
    /// shapeId referenced from the i3d XML.
    pub id: u32,
    /// `(cx, cy, cz, r)`; `None` for type 5.
    pub bounding_sphere: Option<[f32; 4]>,
    /// Option bitfield, see [`opt`]. Unknown bits are preserved.
    pub options: u32,
    /// Only version >= 9 (`None` on write for v>=9 means 0.0).
    pub vtx_compression: Option<f32>,
    pub subsets: Vec<Subset>,
    /// Material slot names per subset, only version >= 9 (`None` on write for v>=9 means empty names).
    pub material_slots: Option<Vec<String>>,
    pub indices: Indices,
    pub positions: Vec<[f32; 3]>,
    pub normals: Option<Vec<[f32; 3]>>,
    pub tangents: Option<Vec<[f32; 4]>>,
    /// UV sets 1..4.
    pub uvs: [Option<Vec<[f32; 2]>>; 4],
    pub colors: Option<Vec<[f32; 4]>>,
    pub skin: Option<Skin>,
    pub generic: Option<Vec<f32>>,
    pub trailer: MeshTrailer,
    /// Unparsed bytes after the trailer (empty in all known files).
    pub tail: Vec<u8>,
}

/// UV density of a triangle list [H]: √(UV area / world area), at most 1.
pub fn uv_density(positions: &[[f32; 3]], uv: &[[f32; 2]], indices: &[u32]) -> f32 {
    let (mut world, mut texture) = (0.0f64, 0.0f64);
    for t in indices.chunks_exact(3) {
        let corner = |i: u32| Some((positions.get(i as usize)?, uv.get(i as usize)?));
        let (Some(a), Some(b), Some(c)) = (corner(t[0]), corner(t[1]), corner(t[2])) else {
            continue;
        };
        let edge = |p: &[f32; 3]| [0, 1, 2].map(|k| f64::from(p[k] - a.0[k]));
        let (e, f) = (edge(b.0), edge(c.0));
        let cross = [e[1] * f[2] - e[2] * f[1], e[2] * f[0] - e[0] * f[2], e[0] * f[1] - e[1] * f[0]];
        world += cross.iter().map(|v| v * v).sum::<f64>().sqrt();
        let flat = |p: &[f32; 2]| [0, 1].map(|k| f64::from(p[k] - a.1[k]));
        let (e, f) = (flat(b.1), flat(c.1));
        texture += (e[0] * f[1] - e[1] * f[0]).abs();
    }
    let density = (texture / world).sqrt() as f32;
    if density.is_finite() { density.min(1.0) } else { 1.0 }
}

impl Mesh {
    pub fn entity_type(&self) -> i32 {
        self.kind.entity_type()
    }
    pub fn num_vertices(&self) -> usize {
        self.positions.len()
    }
    pub fn num_triangles(&self) -> usize {
        self.indices.len() / 3
    }
    /// Index buffer as u32 (borrowed if already u32).
    pub fn indices_u32(&self) -> Cow<'_, [u32]> {
        self.indices.as_u32()
    }
    /// Vertices are stored in the local space of their bone ("merged mesh"): one bone per vertex, no bind pose.
    pub fn is_bone_local(&self) -> bool {
        matches!(self.skin, Some(Skin::SingleBlend(_))) && self.options & opt::NO_BIND_POSE != 0
    }
    /// What to add to the indices of every subset. [H] Usually they are absolute and lie in
    /// `first_vertex..first_vertex + num_vertices` (0), otherwise relative to `first_vertex`.
    pub fn subset_bases(&self) -> Vec<u32> {
        let indices = self.indices_u32();
        let base = |s: &Subset| {
            let slice = indices.get(s.first_index as usize..s.first_index.saturating_add(s.num_indices) as usize).unwrap_or(&[]);
            let (lo, hi) = slice.iter().fold((u32::MAX, 0), |(a, b), &i| (a.min(i), b.max(i)));
            let absolute = lo >= s.first_vertex && hi < s.first_vertex.saturating_add(s.num_vertices);
            let fits = hi.saturating_add(s.first_vertex) < self.positions.len() as u32;
            if slice.is_empty() || absolute || !fits { 0 } else { s.first_vertex }
        };
        self.subsets.iter().map(base).collect()
    }
    /// Index buffer with [`subset_bases`](Self::subset_bases) applied: every index addresses `positions`.
    pub fn absolute_indices(&self) -> Cow<'_, [u32]> {
        let mut indices = self.indices_u32();
        for (s, base) in self.subsets.iter().zip(self.subset_bases()).filter(|(_, base)| *base > 0) {
            for i in &mut indices.to_mut()[s.first_index as usize..(s.first_index + s.num_indices) as usize] {
                *i += base;
            }
        }
        indices
    }
    pub fn attachments(&self) -> &[Attachment] {
        match &self.trailer {
            MeshTrailer::Attachments(a) => a,
            _ => &[],
        }
    }
    /// Number of UV sets present according to `options`.
    pub fn num_uv_sets(&self) -> usize {
        opt::UVS.iter().filter(|&&b| self.options & b != 0).count()
    }

    /// Sets the attribute bits of `options` from the attribute data present (keeps unknown bits).
    pub fn sync_options(&mut self) {
        let mut o = self.options;
        let mut set = |bit: u32, on: bool| {
            if on {
                o |= bit
            } else {
                o &= !bit
            }
        };
        set(opt::NORMALS, self.normals.is_some());
        set(opt::TANGENTS, self.tangents.is_some());
        for (i, b) in opt::UVS.iter().enumerate() {
            set(*b, self.uvs[i].is_some());
        }
        set(opt::COLOR, self.colors.is_some());
        set(opt::GENERIC, self.generic.is_some());
        match &self.skin {
            Some(Skin::SingleBlend(_)) => {
                set(opt::SKIN, true);
                set(opt::SINGLE_BLEND, true);
            }
            Some(Skin::Weighted { .. }) => {
                set(opt::SKIN, true);
                set(opt::SINGLE_BLEND, false);
            }
            None => set(opt::SKIN, false),
        }
        self.options = o;
    }

    /// Semantic checks beyond what is needed to (de)serialize: index and subset ranges.
    pub fn validate(&self) -> Result<()> {
        let nv = self.positions.len();
        if let Some(m) = self.indices.max() {
            if m as usize >= nv {
                return Err(Error::invalid(format!("index {m} out of range ({nv} vertices)")));
            }
        }
        for (i, s) in self.subsets.iter().enumerate() {
            let vend = s.first_vertex as u64 + s.num_vertices as u64;
            let iend = s.first_index as u64 + s.num_indices as u64;
            if vend > nv as u64 || iend > self.indices.len() as u64 {
                return Err(Error::invalid(format!("subset {i} out of range")));
            }
        }
        Ok(())
    }

    pub fn parse(data: &[u8], kind: MeshKind, version: u8) -> Result<Self> {
        let mut r = Reader::new(data);
        let (name, id) = read_part_header(&mut r)?;
        let bounding_sphere = if kind == MeshKind::TreeAttachments { None } else { Some(r.f32s::<4>()?) };
        let corners = r.u32()? as usize;
        let nsub = r.u32()? as usize;
        let nvert = r.u32()? as usize;
        let options = r.u32()?;
        let vtx_compression = if version >= 9 { Some(r.f32()?) } else { None };
        let nuv = opt::UVS.iter().filter(|&&b| options & b != 0).count();

        let mut subsets = Vec::with_capacity(nsub.min(r.left() / 16));
        for _ in 0..nsub {
            subsets.push(Subset {
                first_vertex: r.u32()?,
                num_vertices: r.u32()?,
                first_index: r.u32()?,
                num_indices: r.u32()?,
                uv_densities: if version >= 6 { r.vec_f32(nuv)? } else { Vec::new() },
            });
        }
        let material_slots = if version >= 9 {
            let mut names = Vec::with_capacity(nsub.min(r.left() / 2));
            for _ in 0..nsub {
                let n = r.u16()? as usize;
                names.push(latin1_decode(r.bytes(n)?));
                r.align(2);
            }
            Some(names)
        } else {
            None
        };
        r.align(4);
        let indices =
            if Indices::needs_u32(nvert) { Indices::U32(r.vec_u32(corners)?) } else { Indices::U16(r.vec_u16(corners)?) };
        r.align(4);
        let positions = r.vec_f32n::<3>(nvert)?;
        let normals = if options & opt::NORMALS != 0 { Some(r.vec_f32n::<3>(nvert)?) } else { None };
        let tangents = if options & opt::TANGENTS != 0 { Some(r.vec_f32n::<4>(nvert)?) } else { None };
        let mut uvs: [Option<Vec<[f32; 2]>>; 4] = Default::default();
        for (i, b) in opt::UVS.iter().enumerate() {
            if options & b != 0 {
                uvs[i] = Some(r.vec_f32n::<2>(nvert)?);
            }
        }
        let colors = if options & opt::COLOR != 0 { Some(r.vec_f32n::<4>(nvert)?) } else { None };
        let skin = if options & opt::SKIN != 0 {
            if options & opt::SINGLE_BLEND != 0 {
                Some(Skin::SingleBlend(r.vec_u8(nvert)?))
            } else {
                let weights = r.vec_f32n::<4>(nvert)?;
                let bone_indices = r.vec_u8n::<4>(nvert)?;
                Some(Skin::Weighted { weights, bone_indices })
            }
        } else {
            None
        };
        let generic = if options & opt::GENERIC != 0 { Some(r.vec_f32(nvert)?) } else { None };

        let trailer = if kind.is_tree() {
            MeshTrailer::Tree(r.rest().to_vec())
        } else if r.left() >= 4 {
            let na = r.u32()? as usize;
            let mut atts = Vec::with_capacity(na.min(r.left() / 8));
            for _ in 0..na {
                let flags = r.u32()?;
                let floats = if flags & 4 != 0 { Some(r.f32s::<3>()?) } else { None };
                let n = r.i32()?;
                if n < 0 {
                    return Err(Error::invalid(format!("negative attachment size {n}")));
                }
                atts.push(Attachment { flags, floats, data: r.vec_u8(n as usize)? });
            }
            MeshTrailer::Attachments(atts)
        } else {
            MeshTrailer::None
        };
        let tail = r.rest().to_vec();
        let mut mesh = Self {
            kind,
            name,
            id,
            bounding_sphere,
            options,
            vtx_compression,
            subsets,
            material_slots,
            indices,
            positions,
            normals,
            tangents,
            uvs,
            colors,
            skin,
            generic,
            trailer,
            tail,
        };
        if version < 6 {
            // Derived values: the file has none, newer versions require them.
            mesh.fill_uv_densities();
        }
        Ok(mesh)
    }

    /// Sets the UV density of every subset from its geometry: √(UV area / world area).
    fn fill_uv_densities(&mut self) {
        let indices = self.absolute_indices().into_owned();
        for subset in &mut self.subsets {
            let first = subset.first_index as usize;
            let part = indices.get(first..first.saturating_add(subset.num_indices as usize)).unwrap_or(&[]);
            subset.uv_densities = self.uvs.iter().flatten().map(|uv| uv_density(&self.positions, uv, part)).collect();
        }
    }

    pub fn write(&self, version: u8) -> Result<Vec<u8>> {
        let nv = self.positions.len();
        let o = self.options;
        let check = |bit: u32, present: bool, len: usize, what: &str| -> Result<()> {
            if (o & bit != 0) != present {
                return Err(Error::invalid(format!("option bit {bit:#x} does not match presence of {what} (call sync_options)")));
            }
            if present && len != nv {
                return Err(Error::invalid(format!("{what}: {len} entries for {nv} vertices")));
            }
            Ok(())
        };
        check(opt::NORMALS, self.normals.is_some(), self.normals.as_ref().map_or(0, Vec::len), "normals")?;
        check(opt::TANGENTS, self.tangents.is_some(), self.tangents.as_ref().map_or(0, Vec::len), "tangents")?;
        for (i, b) in opt::UVS.iter().enumerate() {
            check(*b, self.uvs[i].is_some(), self.uvs[i].as_ref().map_or(0, Vec::len), "uv set")?;
        }
        check(opt::COLOR, self.colors.is_some(), self.colors.as_ref().map_or(0, Vec::len), "colors")?;
        check(opt::GENERIC, self.generic.is_some(), self.generic.as_ref().map_or(0, Vec::len), "generic")?;
        match &self.skin {
            None => check(opt::SKIN, false, 0, "skin")?,
            Some(Skin::SingleBlend(b)) => {
                check(opt::SKIN, true, b.len(), "skin")?;
                check(opt::SINGLE_BLEND, true, b.len(), "single blend indices")?;
            }
            Some(Skin::Weighted { weights, bone_indices }) => {
                check(opt::SKIN, true, weights.len(), "skin weights")?;
                check(opt::SINGLE_BLEND, false, 0, "weighted skin")?;
                check(opt::SKIN, true, bone_indices.len(), "skin bone indices")?;
            }
        }
        if self.bounding_sphere.is_some() == (self.kind == MeshKind::TreeAttachments) {
            return Err(Error::invalid("bounding sphere must be present iff type != 5"));
        }
        let nuv = self.num_uv_sets();
        if self.subsets.iter().any(|s| s.uv_densities.len() != nuv) {
            return Err(Error::invalid(format!("each subset needs {nuv} uv densities")));
        }
        if version < 9 && (self.vtx_compression.is_some() || self.material_slots.is_some()) {
            return Err(Error::invalid("vtxCompression/material slots require version >= 9"));
        }
        if let Some(m) = &self.material_slots {
            if m.len() != self.subsets.len() {
                return Err(Error::invalid("material slot count != subset count"));
            }
        }
        match (&self.trailer, self.kind.is_tree()) {
            (MeshTrailer::Tree(_), true) | (MeshTrailer::None | MeshTrailer::Attachments(_), false) => {}
            _ => return Err(Error::invalid("tree data only for types 4/5, attachments only for type 1")),
        }

        let est = 64 + self.name.len() + self.indices.len() * 4 + nv * 4 * 20 + self.tail.len();
        let mut w = Writer::with_capacity(est);
        write_part_header(&mut w, &self.name, self.id)?;
        if let Some(bv) = &self.bounding_sphere {
            w.f32s(bv);
        }
        w.u32(len_u32(self.indices.len(), "index count")?);
        w.u32(len_u32(self.subsets.len(), "subset count")?);
        w.u32(len_u32(nv, "vertex count")?);
        w.u32(o);
        if version >= 9 {
            w.f32(self.vtx_compression.unwrap_or(0.0));
        }
        for s in &self.subsets {
            w.u32(s.first_vertex);
            w.u32(s.num_vertices);
            w.u32(s.first_index);
            w.u32(s.num_indices);
            if version >= 6 {
                w.f32s(&s.uv_densities);
            }
        }
        if version >= 9 {
            for i in 0..self.subsets.len() {
                let nb = match &self.material_slots {
                    Some(m) => latin1_encode(&m[i])?,
                    None => Vec::new(),
                };
                w.u16(u16::try_from(nb.len()).map_err(|_| Error::invalid("material slot name too long"))?);
                w.raw(&nb);
                w.align(2);
            }
        }
        w.align(4);
        match (&self.indices, Indices::needs_u32(nv)) {
            (Indices::U16(v), false) => w.u16s(v),
            (Indices::U32(v), true) => w.u32s(v),
            (Indices::U16(v), true) => {
                for &i in v {
                    w.u32(i as u32)
                }
            }
            (Indices::U32(v), false) => {
                for &i in v {
                    w.u16(u16::try_from(i).map_err(|_| Error::invalid(format!("index {i} does not fit u16")))?)
                }
            }
        }
        w.align(4);
        w.f32n(&self.positions);
        if let Some(v) = &self.normals {
            w.f32n(v);
        }
        if let Some(v) = &self.tangents {
            w.f32n(v);
        }
        for v in self.uvs.iter().flatten() {
            w.f32n(v);
        }
        if let Some(v) = &self.colors {
            w.f32n(v);
        }
        match &self.skin {
            Some(Skin::SingleBlend(b)) => w.raw(b),
            Some(Skin::Weighted { weights, bone_indices }) => {
                w.f32n(weights);
                for b in bone_indices {
                    w.raw(b);
                }
            }
            None => {}
        }
        if let Some(v) = &self.generic {
            w.f32s(v);
        }
        match &self.trailer {
            MeshTrailer::None => {}
            MeshTrailer::Tree(b) => w.raw(b),
            MeshTrailer::Attachments(atts) => {
                w.u32(len_u32(atts.len(), "attachment count")?);
                for a in atts {
                    w.u32(a.flags);
                    match (a.flags & 4 != 0, &a.floats) {
                        (true, Some(f)) => w.f32s(f),
                        (false, None) => {}
                        _ => return Err(Error::invalid("attachment floats must be present iff flags & 4")),
                    }
                    w.i32(i32::try_from(a.data.len()).map_err(|_| Error::invalid("attachment too large"))?);
                    w.raw(&a.data);
                }
            }
        }
        w.raw(&self.tail);
        Ok(w.b)
    }
}

// ---------------------------------------------------------------------------------------------
// Spline (types 2, 6)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SplineKind {
    /// Type 2.
    Cubic,
    /// Type 6.
    Linear,
}

impl SplineKind {
    pub fn entity_type(self) -> i32 {
        match self {
            Self::Cubic => etype::SPLINE_CUBIC,
            Self::Linear => etype::SPLINE_LINEAR,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spline {
    pub kind: SplineKind,
    pub name: String,
    pub id: u32,
    /// Bit 0 = closed.
    pub flags1: u32,
    pub points: Vec<[f32; 3]>,
    /// Only version >= 10 (so far always 0; `None` on write for v>=10 means 0).
    pub flags2: Option<u32>,
    pub tail: Vec<u8>,
}

impl Spline {
    pub fn is_closed(&self) -> bool {
        self.flags1 & 1 != 0
    }

    pub fn parse(data: &[u8], kind: SplineKind, version: u8) -> Result<Self> {
        let mut r = Reader::new(data);
        let (name, id) = read_part_header(&mut r)?;
        let flags1 = r.u32()?;
        let n = r.u32()? as usize;
        let points = r.vec_f32n::<3>(n)?;
        let flags2 = if version >= 10 { Some(r.u32()?) } else { None };
        Ok(Self { kind, name, id, flags1, points, flags2, tail: r.rest().to_vec() })
    }

    pub fn write(&self, version: u8) -> Result<Vec<u8>> {
        if version < 10 && self.flags2.is_some() {
            return Err(Error::invalid("spline flags2 requires version >= 10"));
        }
        let mut w = Writer::with_capacity(32 + self.name.len() + self.points.len() * 12 + self.tail.len());
        write_part_header(&mut w, &self.name, self.id)?;
        w.u32(self.flags1);
        w.u32(len_u32(self.points.len(), "point count")?);
        w.f32n(&self.points);
        if version >= 10 {
            w.u32(self.flags2.unwrap_or(0));
        }
        w.raw(&self.tail);
        Ok(w.b)
    }
}

// ---------------------------------------------------------------------------------------------
// Navigation mesh (type 3)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavPoly {
    pub vertices: Vec<u16>,
    /// Neighbour polygon per edge, `0xFFFF` = border.
    pub neighbours: Vec<u16>,
}

/// Recast-like polygon navmesh, identical layout in v7/v9/v10.
#[derive(Debug, Clone, PartialEq)]
pub struct NavMesh {
    pub name: String,
    pub id: u32,
    pub cell_size: f32,
    pub cell_height: f32,
    pub bb_min: [f32; 3],
    pub bb_max: [f32; 3],
    pub vertices: Vec<[f32; 3]>,
    pub polys: Vec<NavPoly>,
    pub tail: Vec<u8>,
}

impl NavMesh {
    pub fn parse(data: &[u8], _version: u8) -> Result<Self> {
        let mut r = Reader::new(data);
        let (name, id) = read_part_header(&mut r)?;
        let cell_size = r.f32()?;
        let cell_height = r.f32()?;
        let bb_min = r.f32s::<3>()?;
        let bb_max = r.f32s::<3>()?;
        let nv = r.u32()? as usize;
        let npoly = r.u32()? as usize;
        let num_poly_verts = r.u32()?;
        let vertices = r.vec_f32n::<3>(nv)?;
        let mut polys = Vec::with_capacity(npoly.min(r.left() / 4));
        let mut sum = 0u64;
        for _ in 0..npoly {
            let n = r.u32()? as usize;
            sum += n as u64;
            polys.push(NavPoly { vertices: r.vec_u16(n)?, neighbours: r.vec_u16(n)? });
        }
        if sum != num_poly_verts as u64 {
            return Err(Error::invalid(format!("numPolyVerts {num_poly_verts} != sum of polygon sizes {sum}")));
        }
        Ok(Self { name, id, cell_size, cell_height, bb_min, bb_max, vertices, polys, tail: r.rest().to_vec() })
    }

    pub fn write(&self, _version: u8) -> Result<Vec<u8>> {
        let mut w = Writer::with_capacity(64 + self.vertices.len() * 12 + self.polys.len() * 16 + self.tail.len());
        write_part_header(&mut w, &self.name, self.id)?;
        w.f32(self.cell_size);
        w.f32(self.cell_height);
        w.f32s(&self.bb_min);
        w.f32s(&self.bb_max);
        w.u32(len_u32(self.vertices.len(), "vertex count")?);
        w.u32(len_u32(self.polys.len(), "polygon count")?);
        let sum: usize = self.polys.iter().map(|p| p.vertices.len()).sum();
        w.u32(len_u32(sum, "polygon vertex count")?);
        w.f32n(&self.vertices);
        for p in &self.polys {
            if p.vertices.len() != p.neighbours.len() {
                return Err(Error::invalid("navmesh polygon: vertices/neighbours length differ"));
            }
            w.u32(len_u32(p.vertices.len(), "polygon size")?);
            w.u16s(&p.vertices);
            w.u16s(&p.neighbours);
        }
        w.raw(&self.tail);
        Ok(w.b)
    }
}

// ---------------------------------------------------------------------------------------------
// Spline surface (type 7)
// ---------------------------------------------------------------------------------------------

/// Spline surface of the GE; the tessellation lives in `scene::spline_surface`.
#[derive(Debug, Clone, PartialEq)]
pub struct NurbSurface {
    pub name: String,
    pub id: u32,
    pub num_u: u32,
    pub num_v: u32,
    /// Control vertices, u first.
    pub points: Vec<[f32; 3]>,
}

impl NurbSurface {
    pub fn parse(data: &[u8], _version: u8) -> Result<Self> {
        let mut r = Reader::new(data);
        let (name, id) = read_part_header(&mut r)?;
        let (num_u, num_v) = (r.u32()?, r.u32()?);
        let count = u64::from(num_u) * u64::from(num_v);
        if count * 12 != r.left() as u64 {
            return Err(Error::invalid(format!("surface {num_u} x {num_v} does not fit {} bytes", r.left())));
        }
        Ok(Self { name, id, num_u, num_v, points: r.vec_f32n::<3>(count as usize)? })
    }

    pub fn write(&self, _version: u8) -> Result<Vec<u8>> {
        if u64::from(self.num_u) * u64::from(self.num_v) != self.points.len() as u64 {
            return Err(Error::invalid("surface: point count does not match the grid"));
        }
        let mut w = Writer::with_capacity(32 + self.name.len() + self.points.len() * 12);
        write_part_header(&mut w, &self.name, self.id)?;
        w.u32(self.num_u);
        w.u32(self.num_v);
        w.f32n(&self.points);
        Ok(w.b)
    }
}

// ---------------------------------------------------------------------------------------------
// Unknown types + Entity enum
// ---------------------------------------------------------------------------------------------

/// Entity of an unknown type whose part header could be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownEntity {
    pub entity_type: i32,
    pub name: String,
    pub id: u32,
    /// Everything after the part header.
    pub data: Vec<u8>,
}

/// A typed entity. (`Mesh` is not boxed: nearly all entities are meshes.)
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Entity {
    Mesh(Mesh),
    Spline(Spline),
    NavMesh(NavMesh),
    Surface(NurbSurface),
    /// Unknown type with readable part header.
    Unknown(UnknownEntity),
    /// Not parsed at all (unknown type without readable header, or lenient fallback after a parse error).
    Raw(RawEntity),
}

impl Entity {
    /// Parses a container entity. Errors for known types whose payload does not parse.
    pub fn parse(raw: &RawEntity, version: u8) -> Result<Self> {
        let t = raw.entity_type;
        if let Some(kind) = MeshKind::from_type(t) {
            return Mesh::parse(&raw.data, kind, version).map(Entity::Mesh);
        }
        match t {
            etype::SPLINE_CUBIC => Spline::parse(&raw.data, SplineKind::Cubic, version).map(Entity::Spline),
            etype::SPLINE_LINEAR => Spline::parse(&raw.data, SplineKind::Linear, version).map(Entity::Spline),
            etype::NAVMESH => NavMesh::parse(&raw.data, version).map(Entity::NavMesh),
            etype::NURB_SURFACE => NurbSurface::parse(&raw.data, version).map(Entity::Surface),
            _ => {
                let mut r = Reader::new(&raw.data);
                Ok(match read_part_header(&mut r) {
                    Ok((name, id)) => Entity::Unknown(UnknownEntity { entity_type: t, name, id, data: r.rest().to_vec() }),
                    Err(_) => Entity::Raw(raw.clone()),
                })
            }
        }
    }

    /// Serializes to a container entity.
    pub fn to_raw(&self, version: u8) -> Result<RawEntity> {
        let (entity_type, data) = match self {
            Entity::Mesh(m) => (m.entity_type(), m.write(version)?),
            Entity::Spline(s) => (s.kind.entity_type(), s.write(version)?),
            Entity::NavMesh(n) => (etype::NAVMESH, n.write(version)?),
            Entity::Surface(s) => (etype::NURB_SURFACE, s.write(version)?),
            Entity::Unknown(u) => {
                let mut w = Writer::with_capacity(16 + u.name.len() + u.data.len());
                write_part_header(&mut w, &u.name, u.id)?;
                w.raw(&u.data);
                (u.entity_type, w.b)
            }
            Entity::Raw(r) => return Ok(r.clone()),
        };
        Ok(RawEntity { entity_type, data })
    }

    pub fn entity_type(&self) -> i32 {
        match self {
            Entity::Mesh(m) => m.entity_type(),
            Entity::Spline(s) => s.kind.entity_type(),
            Entity::NavMesh(_) => etype::NAVMESH,
            Entity::Surface(_) => etype::NURB_SURFACE,
            Entity::Unknown(u) => u.entity_type,
            Entity::Raw(r) => r.entity_type,
        }
    }

    /// Part-header id (= shapeId); `None` for raw entities.
    pub fn id(&self) -> Option<u32> {
        match self {
            Entity::Mesh(m) => Some(m.id),
            Entity::Spline(s) => Some(s.id),
            Entity::NavMesh(n) => Some(n.id),
            Entity::Surface(s) => Some(s.id),
            Entity::Unknown(u) => Some(u.id),
            Entity::Raw(_) => None,
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Entity::Mesh(m) => Some(&m.name),
            Entity::Spline(s) => Some(&s.name),
            Entity::NavMesh(n) => Some(&n.name),
            Entity::Surface(s) => Some(&s.name),
            Entity::Unknown(u) => Some(&u.name),
            Entity::Raw(_) => None,
        }
    }

    pub fn as_mesh(&self) -> Option<&Mesh> {
        match self {
            Entity::Mesh(m) => Some(m),
            _ => None,
        }
    }
    pub fn as_spline(&self) -> Option<&Spline> {
        match self {
            Entity::Spline(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_navmesh(&self) -> Option<&NavMesh> {
        match self {
            Entity::NavMesh(n) => Some(n),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Entity geschrieben vom GE 10.0.14 (T27, Raster 4 × 3).
    #[test]
    fn surface_roundtrip_matches_the_ge() {
        const GE: &str = "1500000073706c696e655375726661636547656f6d6574727900000001000000040000000300000000000000000000000000000000000040cdcccc3f0000000000008040cdcc4c40000000000000c040cdcc4c3f00000000000000009a9919400000404000000040000000000000404000008040cdcccc3f000040400000c040cdcc4c400000404000000000cdcc4c3f0000c040000000409a9919400000c04000008040000000000000c0400000c040cdcccc3f0000c040";
        let data: Vec<u8> = (0..GE.len()).step_by(2).map(|i| u8::from_str_radix(&GE[i..i + 2], 16).unwrap()).collect();
        let raw = RawEntity { entity_type: etype::NURB_SURFACE, data };
        let Entity::Surface(s) = Entity::parse(&raw, 10).unwrap() else { panic!("Typ") };
        assert_eq!((s.name.as_str(), s.id, s.num_u, s.num_v), ("splineSurfaceGeometry", 1, 4, 3));
        assert_eq!((s.points[1], s.points[11]), ([2.0, 1.6, 0.0], [6.0, 1.6, 6.0]));
        assert_eq!(Entity::Surface(s).to_raw(10).unwrap(), raw);
        let short = RawEntity { data: raw.data[..raw.data.len() - 4].to_vec(), ..raw };
        assert!(Entity::parse(&short, 10).is_err());
    }
}
