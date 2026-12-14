//! GIANTS-Mesh → Darstellung in Blender.
//!
//! - [`Display`]: Vertex-Daten je GIANTS-Vertex im **Shape-Raum** (Merged Meshes speichern ihre Vertices im Raum
//!   ihres Bones und werden hier mit der Bind-Matrix des Bones umgerechnet), Skin als (Bone, Gewicht)-Paare.
//! - [`BlenderMesh`]: verschweißte Blender-Vertices (gleiche Position, gleicher Skin, gleiches Generic), Corners mit
//!   ihrem GIANTS-Vertex (`corner_vid` = Index + 1) und Dreiecke mit ihrem Subset (= Material-Slot). Dreiecke mit
//!   doppeltem Index (in Blender nicht darstellbar) werden nicht exportiert und beim Zurückholen unverändert
//!   übernommen.

use std::collections::HashMap;

use glam::{Mat3, Mat4, Vec3};
use shapes::{Mesh, Skin};

use crate::package::BinWriter;

/// Unbenutzter Skin-Eintrag.
pub const NO_BONE: u16 = u16::MAX;

/// Bis zu vier (Bone-Index in `skinBindNodeIds`, Gewicht), absteigend nach Gewicht, Rest [`NO_BONE`].
pub type SkinVal = [(u16, f32); 4];

pub const NO_SKIN: SkinVal = [(NO_BONE, 0.0); 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkinMode {
    None,
    /// Vier Gewichte je Vertex, Shape-Raum.
    Weighted,
    /// Ein Bone je Vertex, Shape-Raum.
    Single,
    /// Ein Bone je Vertex, Vertex im lokalen Raum des Bones (`NO_BIND_POSE`).
    Merged,
}

impl SkinMode {
    pub fn of(mesh: &Mesh) -> SkinMode {
        match &mesh.skin {
            None => SkinMode::None,
            Some(Skin::Weighted { .. }) => SkinMode::Weighted,
            Some(Skin::SingleBlend(_)) if mesh.options & shapes::opt::NO_BIND_POSE != 0 => SkinMode::Merged,
            Some(Skin::SingleBlend(_)) => SkinMode::Single,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            SkinMode::None => "none",
            SkinMode::Weighted => "weighted",
            SkinMode::Single => "single",
            SkinMode::Merged => "merged",
        }
    }

    pub fn single_bone(self) -> bool {
        matches!(self, SkinMode::Single | SkinMode::Merged)
    }
}

/// Daten eines Vertex im Shape-Raum.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VertexData {
    pub pos: [f32; 3],
    pub nrm: Option<[f32; 3]>,
    pub uv: [Option<[f32; 2]>; 4],
    pub col: Option<[f32; 4]>,
    pub gen: Option<f32>,
    pub skin: SkinVal,
}

/// Ein Dreieck: Subset, laufende Nummer im Subset und absolute Vertex-Indizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tri {
    pub subset: u32,
    pub ordinal: u32,
    pub v: [u32; 3],
}

/// Basis der Indizes eines Subsets: 0 = absolut (Regelfall [H]), sonst `first_vertex` (relativ). Gleiche Erkennung
/// wie beim Rendern (`app::render_sync::push_mesh`).
pub fn subset_base(mesh: &Mesh, indices: &[u32], s: usize) -> u32 {
    let sub = &mesh.subsets[s];
    let n = mesh.positions.len() as u32;
    let slice = indices.get(sub.first_index as usize..(sub.first_index + sub.num_indices) as usize).unwrap_or(&[]);
    let (lo, hi) = slice.iter().fold((u32::MAX, 0), |(a, b), &i| (a.min(i), b.max(i)));
    let in_abs = !slice.is_empty() && lo >= sub.first_vertex && hi < sub.first_vertex + sub.num_vertices;
    if in_abs || sub.first_vertex == 0 || slice.is_empty() || hi + sub.first_vertex >= n {
        0
    } else {
        sub.first_vertex
    }
}

/// Alle Dreiecke der Subsets (absolute Indizes) und die Index-Basis je Subset.
pub fn triangles(mesh: &Mesh) -> (Vec<Tri>, Vec<u32>) {
    let idx = mesh.indices_u32();
    let mut tris = Vec::with_capacity(idx.len() / 3);
    let mut bases = Vec::with_capacity(mesh.subsets.len());
    for (s, sub) in mesh.subsets.iter().enumerate() {
        let base = subset_base(mesh, &idx, s);
        bases.push(base);
        let start = sub.first_index as usize;
        let end = (start + sub.num_indices as usize).min(idx.len());
        for (k, t) in idx[start.min(end)..end].chunks_exact(3).enumerate() {
            tris.push(Tri { subset: s as u32, ordinal: k as u32, v: [t[0] + base, t[1] + base, t[2] + base] });
        }
    }
    (tris, bases)
}

/// Normalenmatrix (invers-transponiert) einer affinen Matrix.
pub fn normal_matrix(m: &Mat4) -> Mat3 {
    Mat3::from_mat4(*m).inverse().transpose()
}

fn norm3(v: Vec3) -> [f32; 3] {
    let l = v.length();
    if l > 0.0 { (v / l).to_array() } else { v.to_array() }
}

/// Skin eines Vertex als normalisierte Paare.
pub fn skin_of(mesh: &Mesh, i: usize) -> SkinVal {
    let mut out = NO_SKIN;
    match &mesh.skin {
        None => {}
        Some(Skin::SingleBlend(b)) => out[0] = (b[i] as u16, 1.0),
        Some(Skin::Weighted { weights, bone_indices }) => {
            let (w, b) = (weights[i], bone_indices[i]);
            let pairs: Vec<(u16, f32)> = (0..4).map(|k| (b[k] as u16, w[k])).collect();
            out = normalize_skin(&pairs);
        }
    }
    out
}

/// Bis zu vier stärkste Einflüsse (Gewicht > 0), normalisiert, absteigend nach Gewicht (bei Gleichstand Bone).
pub fn normalize_skin(pairs: &[(u16, f32)]) -> SkinVal {
    let mut v: Vec<(u16, f32)> = Vec::new();
    for &(b, w) in pairs {
        if w <= 0.0 || b == NO_BONE {
            continue;
        }
        match v.iter_mut().find(|p| p.0 == b) {
            Some(p) => p.1 += w,
            None => v.push((b, w)),
        }
    }
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(4);
    let sum: f32 = v.iter().map(|p| p.1).sum();
    let mut out = NO_SKIN;
    for (k, p) in v.iter().enumerate() {
        out[k] = (p.0, if sum > 0.0 { p.1 / sum } else { 0.0 });
    }
    out
}

/// GIANTS-Mesh im Shape-Raum.
#[derive(Clone, Debug)]
pub struct Display {
    pub mode: SkinMode,
    /// Bind-Matrix je Bone im Shape-Raum (`Shape⁻¹ · Bone`).
    pub bone_mats: Vec<Mat4>,
    pub verts: Vec<VertexData>,
    pub tris: Vec<Tri>,
    pub bases: Vec<u32>,
}

impl Display {
    pub fn new(mesh: &Mesh, bone_mats: &[Mat4]) -> Display {
        let mode = SkinMode::of(mesh);
        let nmats: Vec<Mat3> = bone_mats.iter().map(normal_matrix).collect();
        let n = mesh.positions.len();
        let mut verts = Vec::with_capacity(n);
        for i in 0..n {
            let skin = skin_of(mesh, i);
            let mut pos = mesh.positions[i];
            let mut nrm = mesh.normals.as_ref().map(|v| v[i]);
            if mode == SkinMode::Merged {
                let b = skin[0].0 as usize;
                if let Some(m) = bone_mats.get(b) {
                    pos = m.transform_point3(Vec3::from(pos)).to_array();
                    nrm = nrm.map(|v| norm3(nmats[b] * Vec3::from(v)));
                }
            }
            verts.push(VertexData {
                pos,
                nrm,
                uv: std::array::from_fn(|k| mesh.uvs[k].as_ref().map(|u| u[i])),
                col: mesh.colors.as_ref().map(|c| c[i]),
                gen: mesh.generic.as_ref().map(|g| g[i]),
                skin,
            });
        }
        let (tris, bases) = triangles(mesh);
        Display { mode, bone_mats: bone_mats.to_vec(), verts, tris, bases }
    }

    /// Exportierte (in Blender darstellbare) Dreiecke: keine doppelten Indizes, alle Indizes gültig.
    pub fn exportable(&self, t: &Tri) -> bool {
        let [a, b, c] = t.v;
        let n = self.verts.len() as u32;
        a != b && b != c && a != c && a < n && b < n && c < n
    }
}

/// Verschweißte Darstellung für Blender.
#[derive(Clone, Debug, Default)]
pub struct BlenderMesh {
    pub verts: Vec<[f32; 3]>,
    pub vert_skin: Vec<SkinVal>,
    /// GIANTS-Vertex → Blender-Vertex.
    pub vert_of_gv: Vec<u32>,
    /// Exportierte Dreiecke (Index in [`Display::tris`]).
    pub tris: Vec<u32>,
}

type WeldKey = ([u32; 3], [u32; 8], u32);

fn weld_key(v: &VertexData) -> WeldKey {
    let mut s = [0u32; 8];
    for (k, (b, w)) in v.skin.iter().enumerate() {
        s[2 * k] = *b as u32;
        s[2 * k + 1] = w.to_bits();
    }
    (v.pos.map(f32::to_bits), s, v.gen.map_or(0, f32::to_bits))
}

impl BlenderMesh {
    pub fn new(d: &Display) -> BlenderMesh {
        let tris: Vec<u32> = (0..d.tris.len() as u32).filter(|&i| d.exportable(&d.tris[i as usize])).collect();
        // 1. Durchgang: verschweißen; Dreiecke, deren Ecken auf denselben Blender-Vertex fallen, entschweißen
        let mut own = vec![false; d.verts.len()];
        loop {
            let map = Self::weld(d, &own);
            let mut changed = false;
            for &t in &tris {
                let v = d.tris[t as usize].v;
                let w = v.map(|g| map.0[g as usize]);
                if w[0] == w[1] || w[1] == w[2] || w[0] == w[2] {
                    for g in v {
                        if !own[g as usize] {
                            own[g as usize] = true;
                            changed = true;
                        }
                    }
                }
            }
            if !changed {
                let (vert_of_gv, verts, vert_skin) = map;
                return BlenderMesh { verts, vert_skin, vert_of_gv, tris };
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn weld(d: &Display, own: &[bool]) -> (Vec<u32>, Vec<[f32; 3]>, Vec<SkinVal>) {
        let mut map = HashMap::with_capacity(d.verts.len());
        let mut of_gv = Vec::with_capacity(d.verts.len());
        let mut verts = Vec::new();
        let mut skins = Vec::new();
        for (g, v) in d.verts.iter().enumerate() {
            let id = if own[g] {
                None
            } else {
                map.get(&weld_key(v)).copied()
            };
            let id = id.unwrap_or_else(|| {
                let id = verts.len() as u32;
                verts.push(v.pos);
                skins.push(v.skin);
                if !own[g] {
                    map.insert(weld_key(v), id);
                }
                id
            });
            of_gv.push(id);
        }
        (of_gv, verts, skins)
    }

    /// Binärdatei für Blender.
    pub fn write(&self, d: &Display) -> BinWriter {
        let mut w = BinWriter::default();
        w.f32s("verts", &self.verts);
        if d.mode != SkinMode::None {
            let bones: Vec<[i32; 4]> =
                self.vert_skin.iter().map(|s| s.map(|(b, _)| if b == NO_BONE { -1 } else { b as i32 })).collect();
            let weights: Vec<[f32; 4]> = self.vert_skin.iter().map(|s| s.map(|(_, w)| w)).collect();
            w.i32s("vert_bones", &bones);
            w.f32s("vert_weights", &weights);
        }
        let mut corner_vert = Vec::with_capacity(self.tris.len() * 3);
        let mut corner_vid = Vec::with_capacity(self.tris.len() * 3);
        let mut tri_subset = Vec::with_capacity(self.tris.len());
        for &t in &self.tris {
            let tri = &d.tris[t as usize];
            tri_subset.push(tri.subset as i32);
            for g in tri.v {
                corner_vert.push(self.vert_of_gv[g as usize] as i32);
                corner_vid.push(g as i32 + 1);
            }
        }
        w.i32_1("corner_vert", &corner_vert);
        w.i32_1("corner_vid", &corner_vid);
        w.i32_1("tri_subset", &tri_subset);
        let corners = || self.tris.iter().flat_map(|&t| d.tris[t as usize].v).map(|g| &d.verts[g as usize]);
        if d.verts.first().is_some_and(|v| v.nrm.is_some()) {
            let n: Vec<[f32; 3]> = corners().map(|v| v.nrm.unwrap_or([0.0, 1.0, 0.0])).collect();
            w.f32s("corner_normal", &n);
        }
        for k in 0..4 {
            if d.verts.first().is_some_and(|v| v.uv[k].is_some()) {
                let uv: Vec<[f32; 2]> = corners().map(|v| v.uv[k].unwrap_or_default()).collect();
                w.f32s(&format!("corner_uv{k}"), &uv);
            }
        }
        if d.verts.first().is_some_and(|v| v.col.is_some()) {
            let c: Vec<[f32; 4]> = corners().map(|v| v.col.unwrap_or([1.0; 4])).collect();
            w.f32s("corner_color", &c);
        }
        if d.verts.first().is_some_and(|v| v.gen.is_some()) {
            let g: Vec<f32> = corners().map(|v| v.gen.unwrap_or(0.0)).collect();
            w.f32_1("corner_generic", &g);
        }
        w
    }
}
