//! Zusammenführen eines in Blender bearbeiteten Meshes mit dem Original.
//!
//! Jede Blender-Ecke trägt ihren GIANTS-Vertex (`corner_vid`). Unverändertes wird **bitgenau** aus dem Original
//! übernommen; nur Geändertes wird neu geschrieben:
//! - Ein Dreieck bleibt in seinem Subset (Originalreihenfolge), wenn seine drei Ecken ein Original-Dreieck bilden
//!   (zyklisch gleich), es das Material seines Subsets hat und seine Ecken nicht abgespalten wurden.
//! - Ein Vertex, dessen Ecken alle zum Original passen (Toleranz), bleibt unverändert. Weichen alle zusammen ab
//!   (verschoben, neue UV, Gewichte), wird er an Ort und Stelle aktualisiert. Weichen nur einige Ecken ab, werden
//!   deren Dreiecke abgespalten.
//! - Alle übrigen Dreiecke (neues Material, neue/abgespaltene Geometrie) kommen nach Material gruppiert in **neue
//!   Subsets am Ende** mit eigenen Vertices (GIANTS-Subsets haben zusammenhängende Vertex-Bereiche). Ecken, die zum
//!   Original passen, kopieren dessen Vertex bitgenau (inkl. Tangente).
//! - Leer gewordene Subsets entfallen. Bounding Sphere und Tangenten werden nur für geänderte Geometrie neu
//!   berechnet; Kollisions-Attachments entfallen bei geänderter Geometrie und werden beim Speichern neu gekocht
//!   (`scene::cooking`).

#![allow(clippy::needless_range_loop, clippy::type_complexity)]

use std::collections::HashMap;

use glam::{Mat3, Mat4, Vec2, Vec3};
use shapes::{Indices, Mesh, MeshTrailer, Skin, Subset};

use crate::display::{normal_matrix, Display, SkinMode, SkinVal, VertexData, NO_BONE, NO_SKIN};

/// Vom Blender-Add-on zurückgegebenes Mesh (Ecken = 3 je Dreieck).
#[derive(Clone, Debug, Default)]
pub struct Returned {
    pub verts: Vec<[f32; 3]>,
    /// Skin je Blender-Vertex (Bone-Index in die – ggf. erweiterte – Bone-Liste).
    pub vert_skin: Vec<SkinVal>,
    pub corner_vert: Vec<u32>,
    /// GIANTS-Vertex der Ecke laut Export (`None` = neue Geometrie).
    pub corner_claim: Vec<Option<u32>>,
    pub corner_normal: Option<Vec<[f32; 3]>>,
    /// Ecken, deren Normale Blender nicht genau darstellen kann und die seit dem Export gleich blieb: Original-Normale.
    pub normal_same: Vec<bool>,
    pub corner_uv: [Option<Vec<[f32; 2]>>; 4],
    pub corner_color: Option<Vec<[f32; 4]>>,
    pub corner_generic: Option<Vec<f32>>,
    /// Material-Slot je Dreieck.
    pub tri_slot: Vec<u32>,
    /// `vert_skin` stammt aus Vertex-Gruppen (sonst bleibt der Skin des Originals, neue Vertices: Bone 0).
    pub skin_known: bool,
}

impl Returned {
    pub fn num_tris(&self) -> usize {
        self.tri_slot.len()
    }

    /// Setzt an den Ecken mit [`Self::normal_same`] die Normale ihres GIANTS-Vertex ein.
    pub fn restore_normals(&mut self, d: &Display) {
        let Some(n) = &mut self.corner_normal else { return };
        for (c, _) in self.normal_same.iter().enumerate().filter(|(_, s)| **s) {
            if let Some(orig) = self.corner_claim[c].and_then(|g| d.verts.get(g as usize)).and_then(|v| v.nrm) {
                n[c] = orig;
            }
        }
    }

    /// Daten einer Ecke im Shape-Raum (fehlende Kanäle = `None`).
    pub fn corner(&self, c: usize) -> VertexData {
        let v = self.corner_vert[c] as usize;
        VertexData {
            pos: self.verts[v],
            nrm: self.corner_normal.as_ref().map(|n| n[c]),
            uv: std::array::from_fn(|k| self.corner_uv[k].as_ref().map(|u| u[c])),
            col: self.corner_color.as_ref().map(|x| x[c]),
            gen: self.corner_generic.as_ref().map(|x| x[c]),
            skin: self.vert_skin.get(v).copied().unwrap_or(NO_SKIN),
        }
    }
}

/// Eingaben für [`merge`].
pub struct MergeInput<'a> {
    pub mesh: &'a Mesh,
    pub display: &'a Display,
    /// `materialIds` des bearbeiteten Nodes je Original-Subset.
    pub orig_materials: &'a [u32],
    /// Material je Blender-Slot (aufgelöst).
    pub slot_materials: &'a [u32],
    /// Bind-Matrizen aller Bones im Shape-Raum (Original-Liste, ggf. um neue Bones verlängert).
    pub bone_mats: &'a [Mat4],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeStats {
    /// Dreiecke, die in ein neues Subset gewandert sind (gleiche Geometrie, anderes Material o. Ä.).
    pub moved_tris: usize,
    /// Neue oder geometrisch geänderte Dreiecke.
    pub new_tris: usize,
    pub removed_tris: usize,
    /// An Ort und Stelle geänderte Vertices.
    pub updated_verts: usize,
    pub new_verts: usize,
    pub dropped_subsets: usize,
    pub new_subsets: usize,
    /// Subsets mit neuem Material (Slot-Material in Blender getauscht).
    pub material_swaps: usize,
}

#[derive(Clone, Debug)]
pub struct MergeResult {
    pub mesh: Mesh,
    /// Unterscheidet sich vom Original.
    pub changed: bool,
    /// Je neuem Subset: Original-Subset (`None` = neu angelegt).
    pub subset_origin: Vec<Option<usize>>,
    /// Material je neuem Subset (für den bearbeiteten Node).
    pub materials: Vec<u32>,
    pub stats: MergeStats,
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------------------------------------
// Vergleich mit Toleranz
// ---------------------------------------------------------------------------------------------

fn max_abs(v: &[f32]) -> f32 {
    v.iter().fold(1.0f32, |m, x| m.max(x.abs()))
}

fn near(a: &[f32], b: &[f32], tol: f32) -> bool {
    let s = max_abs(b);
    // NaN-UVs kommen im Basegame vor
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol * s || x == y || (x.is_nan() && y.is_nan()))
}

/// Gleichheit zweier Meshes; NaN-Werte (kommen im Basegame vor) zählen als gleich, wenn die gespeicherten Bytes es sind.
pub fn same_mesh(a: &Mesh, b: &Mesh) -> bool {
    let bytes = |m: &Mesh| m.write(if m.vtx_compression.is_some() { 9 } else { 7 }).ok();
    a == b || (a.positions.len() == b.positions.len() && a.indices == b.indices && bytes(a).is_some_and(|x| Some(x) == bytes(b)))
}

fn skin_near(a: &SkinVal, b: &SkinVal) -> bool {
    let w = |s: &SkinVal, bone: u16| s.iter().filter(|p| p.0 == bone).map(|p| p.1).sum::<f32>();
    a.iter().chain(b.iter()).filter(|p| p.0 != NO_BONE && p.1 > 1e-3).all(|p| (w(a, p.0) - w(b, p.0)).abs() <= 2e-3)
}

/// `c` (aus Blender) entspricht `o` (Original oder Cluster-Vertreter). Fehlende Kanäle in `c` gelten als gleich.
pub fn close(c: &VertexData, o: &VertexData, skinned: bool) -> bool {
    if !near(&c.pos, &o.pos, 1e-4) {
        return false;
    }
    if let (Some(a), Some(b)) = (c.nrm, o.nrm) {
        // entartete Original-Normalen (≈ 0, kommen im Basegame vor) kann Blender nicht darstellen: gelten als gleich
        let (a, b) = (Vec3::from(a), Vec3::from(b));
        if b.length() > 1e-6 && a.length() > 1e-6 && a.normalize().dot(b.normalize()) < 0.9999 {
            return false;
        }
    }
    for k in 0..4 {
        if let (Some(a), Some(b)) = (c.uv[k], o.uv[k]) {
            if !near(&a, &b, 1e-5) {
                return false;
            }
        }
    }
    if let (Some(a), Some(b)) = (c.col, o.col) {
        if !near(&a, &b, 1e-4) {
            return false;
        }
    }
    if let (Some(a), Some(b)) = (c.gen, o.gen) {
        if !near(&[a], &[b], 1e-5) {
            return false;
        }
    }
    !skinned || skin_near(&c.skin, &o.skin)
}

// ---------------------------------------------------------------------------------------------
// Vertex-Speicher
// ---------------------------------------------------------------------------------------------

/// Vertex-Puffer im Format des Original-Meshes.
struct Store {
    positions: Vec<[f32; 3]>,
    normals: Option<Vec<[f32; 3]>>,
    tangents: Option<Vec<[f32; 4]>>,
    uvs: [Option<Vec<[f32; 2]>>; 4],
    colors: Option<Vec<[f32; 4]>>,
    generic: Option<Vec<f32>>,
    single: Option<Vec<u8>>,
    weights: Option<(Vec<[f32; 4]>, Vec<[u8; 4]>)>,
}

impl Store {
    fn of(m: &Mesh) -> Store {
        let (single, weights) = match &m.skin {
            None => (None, None),
            Some(Skin::SingleBlend(b)) => (Some(b.clone()), None),
            Some(Skin::Weighted { weights, bone_indices }) => (None, Some((weights.clone(), bone_indices.clone()))),
        };
        Store {
            positions: m.positions.clone(),
            normals: m.normals.clone(),
            tangents: m.tangents.clone(),
            uvs: m.uvs.clone(),
            colors: m.colors.clone(),
            generic: m.generic.clone(),
            single,
            weights,
        }
    }

    fn len(&self) -> usize {
        self.positions.len()
    }

    /// Hängt eine Kopie von Vertex `i` an.
    fn copy(&mut self, i: usize) -> u32 {
        let n = self.len() as u32;
        self.positions.push(self.positions[i]);
        if let Some(v) = &mut self.normals {
            v.push(v[i]);
        }
        if let Some(v) = &mut self.tangents {
            v.push(v[i]);
        }
        for v in self.uvs.iter_mut().flatten() {
            v.push(v[i]);
        }
        if let Some(v) = &mut self.colors {
            v.push(v[i]);
        }
        if let Some(v) = &mut self.generic {
            v.push(v[i]);
        }
        if let Some(v) = &mut self.single {
            v.push(v[i]);
        }
        if let Some((w, b)) = &mut self.weights {
            w.push(w[i]);
            b.push(b[i]);
        }
        n
    }

    /// Schreibt Vertex `i` (`None` = anhängen) aus Shape-Raum-Daten; Tangente als Platzhalter (später berechnet).
    fn put(&mut self, i: Option<usize>, d: &VertexData, conv: &Conv) -> u32 {
        let i = match i {
            Some(i) => i,
            None => {
                let n = self.len();
                self.positions.push([0.0; 3]);
                if let Some(v) = &mut self.normals {
                    v.push([0.0, 1.0, 0.0]);
                }
                if let Some(v) = &mut self.tangents {
                    v.push([1.0, 0.0, 0.0, 1.0]);
                }
                for v in self.uvs.iter_mut().flatten() {
                    v.push([0.0; 2]);
                }
                if let Some(v) = &mut self.colors {
                    v.push([1.0; 4]);
                }
                if let Some(v) = &mut self.generic {
                    v.push(0.0);
                }
                if let Some(v) = &mut self.single {
                    v.push(0);
                }
                if let Some((w, b)) = &mut self.weights {
                    w.push([0.0; 4]);
                    b.push([0; 4]);
                }
                n
            }
        };
        let bone = if d.skin[0].0 == NO_BONE { 0 } else { d.skin[0].0 as usize };
        let (pos, nrm) = conv.to_storage(bone, d.pos, d.nrm);
        self.positions[i] = pos;
        if let (Some(v), Some(n)) = (&mut self.normals, nrm) {
            v[i] = n;
        }
        for k in 0..4 {
            if let (Some(v), Some(u)) = (&mut self.uvs[k], d.uv[k]) {
                v[i] = u;
            }
        }
        if let (Some(v), Some(c)) = (&mut self.colors, d.col) {
            v[i] = c;
        }
        if let (Some(v), Some(g)) = (&mut self.generic, d.gen) {
            v[i] = g;
        }
        if let Some(v) = &mut self.single {
            v[i] = bone.min(255) as u8;
        }
        if let Some((w, b)) = &mut self.weights {
            let mut ww = [0.0; 4];
            let mut bb = [0u8; 4];
            for (k, (bone, weight)) in d.skin.iter().enumerate() {
                if *bone != NO_BONE {
                    ww[k] = *weight;
                    bb[k] = (*bone).min(255) as u8;
                }
            }
            w[i] = ww;
            b[i] = bb;
        }
        i as u32
    }
}

/// Umrechnung Shape-Raum ↔ Speicher (Merged Meshes: Bone-Raum).
struct Conv {
    merged: bool,
    inv: Vec<Mat4>,
    inv_n: Vec<Mat3>,
    fwd: Vec<Mat4>,
    fwd_n: Vec<Mat3>,
}

impl Conv {
    fn new(mode: SkinMode, bone_mats: &[Mat4]) -> Conv {
        let inv: Vec<Mat4> = bone_mats.iter().map(|m| m.inverse()).collect();
        Conv {
            merged: mode == SkinMode::Merged,
            inv_n: inv.iter().map(normal_matrix).collect(),
            inv,
            fwd: bone_mats.to_vec(),
            fwd_n: bone_mats.iter().map(normal_matrix).collect(),
        }
    }

    fn to_storage(&self, bone: usize, pos: [f32; 3], nrm: Option<[f32; 3]>) -> ([f32; 3], Option<[f32; 3]>) {
        if !self.merged || bone >= self.inv.len() {
            return (pos, nrm);
        }
        let p = self.inv[bone].transform_point3(Vec3::from(pos)).to_array();
        let n = nrm.map(|n| (self.inv_n[bone] * Vec3::from(n)).normalize_or_zero().to_array());
        (p, n)
    }

    fn to_shape(&self, bone: usize, pos: [f32; 3]) -> Vec3 {
        if !self.merged || bone >= self.fwd.len() {
            return Vec3::from(pos);
        }
        self.fwd[bone].transform_point3(Vec3::from(pos))
    }

    fn dir_to_shape(&self, bone: usize, v: Vec3) -> Vec3 {
        if !self.merged || bone >= self.fwd.len() {
            return v;
        }
        self.fwd_n[bone] * v
    }

    fn dir_to_storage(&self, bone: usize, v: Vec3) -> Vec3 {
        if !self.merged || bone >= self.inv.len() {
            return v;
        }
        Mat3::from_mat4(self.inv[bone]) * v
    }
}

/// Dreieck zyklisch so gedreht, dass der kleinste Index vorne steht.
fn canonical(v: [u32; 3]) -> [u32; 3] {
    let m = (0..3).min_by_key(|&i| v[i]).unwrap();
    [v[m], v[(m + 1) % 3], v[(m + 2) % 3]]
}

/// UV-Dichte eines Dreiecksnetzes [H]: √(UV-Fläche / Weltfläche) (wie `scene::insert::PrimitiveMesh::uv_density`).
pub fn uv_density(pos: &[[f32; 3]], uv: &[[f32; 2]], tris: &[[u32; 3]]) -> f32 {
    let (mut world, mut area) = (0.0f64, 0.0f64);
    for t in tris {
        let p = t.map(|i| Vec3::from(pos[i as usize]));
        let w = t.map(|i| Vec2::from(uv[i as usize]));
        world += (p[1] - p[0]).cross(p[2] - p[0]).length() as f64 * 0.5;
        area += (w[1] - w[0]).perp_dot(w[2] - w[0]).abs() as f64 * 0.5;
    }
    if world <= 0.0 {
        return 1.0;
    }
    ((area / world).sqrt() as f32).min(1.0)
}

/// Bounding Sphere [H]: Mittelpunkt der AABB, Radius = größter Abstand.
pub fn bounding_sphere(pos: impl Iterator<Item = Vec3> + Clone) -> [f32; 4] {
    let (lo, hi) = pos.clone().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(p), b.max(p)));
    if lo.x > hi.x {
        return [0.0; 4];
    }
    let c = (lo + hi) * 0.5;
    let r = pos.map(|p| p.distance(c)).fold(0.0f32, f32::max);
    [c.x, c.y, c.z, r]
}

// ---------------------------------------------------------------------------------------------
// Merge
// ---------------------------------------------------------------------------------------------

/// Vertex-Kanäle, die das Original nicht hat, aber in Blender ergänzt wurden (nächster UV-Satz, Vertexfarben,
/// Generic): Original mit diesen Kanälen, jeder Vertex mit dem Wert seiner ersten Ecke. `None` = nichts ergänzt.
/// [`merge`] spaltet danach nur noch Ecken ab, die am selben Vertex andere Werte haben (UV-Nähte).
pub fn add_channels(mesh: &Mesh, d: &Display, ret: &Returned) -> Option<(Mesh, Display)> {
    let nv = mesh.positions.len();
    let mut first: Vec<Option<usize>> = vec![None; nv];
    for (c, g) in ret.corner_claim.iter().enumerate() {
        if let Some(g) = g.map(|g| g as usize).filter(|&g| g < nv) {
            first[g].get_or_insert(c);
        }
    }
    if first.iter().all(Option::is_none) {
        return None;
    }
    let mut m = mesh.clone();
    let mut d = d.clone();
    let mut added = false;
    for k in 0..4 {
        let Some(src) = ret.corner_uv[k].as_ref().filter(|_| m.uvs[k].is_none()) else { continue };
        if k > 0 && m.uvs[k - 1].is_none() {
            break; // UV-Sätze müssen lückenlos ab UV0 belegt sein
        }
        let uv: Vec<[f32; 2]> = first.iter().map(|c| c.map_or([0.0; 2], |c| src[c])).collect();
        for (s, sub) in m.subsets.iter_mut().enumerate() {
            let tris: Vec<[u32; 3]> = d.tris.iter().filter(|t| t.subset as usize == s && d.exportable(t)).map(|t| t.v).collect();
            let pos: Vec<[f32; 3]> = d.verts.iter().map(|v| v.pos).collect();
            sub.uv_densities.push(uv_density(&pos, &uv, &tris));
        }
        d.verts.iter_mut().zip(&uv).for_each(|(v, u)| v.uv[k] = Some(*u));
        m.uvs[k] = Some(uv);
        added = true;
    }
    if let Some(src) = ret.corner_color.as_ref().filter(|_| m.colors.is_none()) {
        let col: Vec<[f32; 4]> = first.iter().map(|c| c.map_or([1.0; 4], |c| src[c])).collect();
        d.verts.iter_mut().zip(&col).for_each(|(v, c)| v.col = Some(*c));
        m.colors = Some(col);
        added = true;
    }
    if let Some(src) = ret.corner_generic.as_ref().filter(|_| m.generic.is_none()) {
        let gen: Vec<f32> = first.iter().map(|c| c.map_or(0.0, |c| src[c])).collect();
        d.verts.iter_mut().zip(&gen).for_each(|(v, g)| v.gen = Some(*g));
        m.generic = Some(gen);
        added = true;
    }
    m.sync_options();
    added.then_some((m, d))
}

pub fn merge(inp: &MergeInput, ret: &Returned) -> MergeResult {
    let mesh = inp.mesh;
    let d = inp.display;
    let skinned = d.mode != SkinMode::None && ret.skin_known;
    let keep_skin = d.mode != SkinMode::None && !ret.skin_known;
    let nsub = mesh.subsets.len();
    let nv = d.verts.len();
    let mut warnings = Vec::new();
    let mut stats = MergeStats::default();

    // neues Material je Original-Subset: Material des gleichnamigen Blender-Slots
    let orig_mat = |s: usize| inp.orig_materials.get(s).or(inp.orig_materials.last()).copied().unwrap_or(0);
    let new_mat: Vec<u32> = (0..nsub).map(|s| inp.slot_materials.get(s).copied().unwrap_or_else(|| orig_mat(s))).collect();
    let tri_mat = |r: usize| {
        let slot = ret.tri_slot[r] as usize;
        inp.slot_materials.get(slot).copied().unwrap_or_else(|| new_mat.get(slot).copied().unwrap_or_else(|| orig_mat(0)))
    };

    // Original-Dreiecke nach Ecken
    let mut by_verts: HashMap<[u32; 3], Vec<usize>> = HashMap::with_capacity(d.tris.len());
    for (i, t) in d.tris.iter().enumerate() {
        if d.exportable(t) {
            by_verts.entry(canonical(t.v)).or_default().push(i);
        }
    }
    let mut consumed = vec![false; d.tris.len()];
    // Blender-Dreieck → Original-Dreieck (behalten)
    let nt = ret.num_tris();
    let mut kept: Vec<Option<usize>> = vec![None; nt];
    // Quelle (Original-Subset) für Dreiecke mit Original-Ecken, auch wenn sie nicht behalten werden
    let mut source: Vec<Option<usize>> = vec![None; nt];
    for r in 0..nt {
        let claims = [ret.corner_claim[3 * r], ret.corner_claim[3 * r + 1], ret.corner_claim[3 * r + 2]];
        let Some(v) = claims.iter().map(|c| c.filter(|&g| (g as usize) < nv)).collect::<Option<Vec<u32>>>() else { continue };
        let Some(list) = by_verts.get(&canonical([v[0], v[1], v[2]])) else { continue };
        source[r] = Some(d.tris[list[0]].subset as usize);
        let m = tri_mat(r);
        if let Some(&o) = list.iter().find(|&&o| !consumed[o] && new_mat[d.tris[o].subset as usize] == m) {
            consumed[o] = true;
            kept[r] = Some(o);
        }
    }

    // Ecken behaltener Dreiecke je GIANTS-Vertex clustern
    let mut corners_of: Vec<Vec<u32>> = vec![Vec::new(); nv];
    for r in 0..nt {
        if kept[r].is_some() {
            for k in 0..3 {
                let c = 3 * r + k;
                corners_of[ret.corner_claim[c].unwrap() as usize].push(c as u32);
            }
        }
    }
    let mut demoted = vec![false; nt];
    let mut update: Vec<(usize, VertexData)> = Vec::new();
    for (g, cs) in corners_of.iter().enumerate() {
        if cs.is_empty() {
            continue;
        }
        let orig = &d.verts[g];
        let data: Vec<VertexData> = cs.iter().map(|&c| ret.corner(c as usize)).collect();
        let is_orig: Vec<bool> = data.iter().map(|x| close(x, orig, skinned)).collect();
        if is_orig.iter().all(|&b| b) {
            continue;
        }
        if is_orig.iter().any(|&b| b) {
            for (k, &c) in cs.iter().enumerate() {
                if !is_orig[k] {
                    demoted[c as usize / 3] = true;
                }
            }
            continue;
        }
        // keine Ecke passt mehr: größte Gruppe gleicher Ecken aktualisiert den Vertex
        let mut clusters: Vec<(usize, Vec<usize>)> = Vec::new();
        for k in 0..data.len() {
            match clusters.iter_mut().find(|(rep, _)| close(&data[k], &data[*rep], skinned)) {
                Some((_, m)) => m.push(k),
                None => clusters.push((k, vec![k])),
            }
        }
        let best = (0..clusters.len()).max_by_key(|&i| (clusters[i].1.len(), std::cmp::Reverse(i))).unwrap();
        for (i, (_, members)) in clusters.iter().enumerate() {
            if i != best {
                for &k in members {
                    demoted[cs[k] as usize / 3] = true;
                }
            }
        }
        let mut v = fill_missing(&data[clusters[best].0], orig);
        if keep_skin {
            v.skin = orig.skin;
        }
        update.push((g, v));
    }
    for r in 0..nt {
        if demoted[r] {
            if let Some(o) = kept[r].take() {
                consumed[o] = false;
            }
        }
    }

    // Vertex-Puffer: Original + Aktualisierungen
    let conv = Conv::new(d.mode, inp.bone_mats);
    let mut store = Store::of(mesh);
    let mut dirty = vec![false; nv];
    let mut positions_changed = false;
    for (g, data) in &update {
        let before = store.positions[*g];
        store.put(Some(*g), data, &conv);
        if store.positions[*g] != before {
            positions_changed = true;
        }
        dirty[*g] = true;
    }
    stats.updated_verts = update.len();

    // Original-Subsets mit behaltenen (und nicht exportierbaren) Dreiecken in Originalreihenfolge
    let mut keep_orig = vec![false; d.tris.len()];
    for o in kept.iter().flatten() {
        keep_orig[*o] = true;
    }
    for (i, t) in d.tris.iter().enumerate() {
        if !d.exportable(t) {
            keep_orig[i] = true;
        }
    }
    stats.removed_tris = keep_orig.iter().filter(|&&k| !k).count();
    let mut indices: Vec<u32> = Vec::with_capacity(mesh.indices.len());
    let mut subsets: Vec<Subset> = Vec::new();
    let mut subset_origin = Vec::new();
    let mut bases_out = Vec::new();
    let mut materials = Vec::new();
    let mut ti = 0;
    for s in 0..nsub {
        let base = d.bases[s];
        let start = indices.len() as u32;
        while ti < d.tris.len() && d.tris[ti].subset as usize == s {
            if keep_orig[ti] {
                indices.extend(d.tris[ti].v.map(|v| v - base));
            }
            ti += 1;
        }
        let count = indices.len() as u32 - start;
        if count == 0 && mesh.subsets[s].num_indices > 0 {
            stats.dropped_subsets += 1;
            continue;
        }
        let mut sub = mesh.subsets[s].clone();
        sub.first_index = start;
        sub.num_indices = count;
        subsets.push(sub);
        subset_origin.push(Some(s));
        bases_out.push(base);
        if new_mat[s] != orig_mat(s) {
            stats.material_swaps += 1;
        }
        materials.push(new_mat[s]);
    }
    let mut slots: Vec<String> = match &mesh.material_slots {
        Some(names) => subset_origin.iter().map(|o| o.and_then(|s| names.get(s).cloned()).unwrap_or_default()).collect(),
        None => Vec::new(),
    };

    // übrige Dreiecke → neue Subsets je Material
    let mut groups: Vec<(u32, Vec<usize>)> = Vec::new();
    for r in 0..nt {
        if kept[r].is_none() {
            let m = tri_mat(r);
            match groups.iter_mut().find(|g| g.0 == m) {
                Some(g) => g.1.push(r),
                None => groups.push((m, vec![r])),
            }
            if source[r].is_some() && !demoted[r] {
                stats.moved_tris += 1;
            } else {
                stats.new_tris += 1;
            }
        }
    }
    let n_uv = mesh.num_uv_sets();
    for (mat, tris) in &groups {
        let first_vertex = store.len() as u32;
        let first_index = indices.len() as u32;
        let mut map: HashMap<VKey, u32> = HashMap::new();
        let mut new_tris: Vec<[u32; 3]> = Vec::with_capacity(tris.len());
        for &r in tris {
            let mut t = [0u32; 3];
            for k in 0..3 {
                let c = 3 * r + k;
                let data = ret.corner(c);
                let claim = ret.corner_claim[c].filter(|&g| (g as usize) < nv);
                let reuse = claim.filter(|&g| !dirty[g as usize] && close(&data, &d.verts[g as usize], skinned));
                let key = match reuse {
                    Some(g) => VKey::Orig(g),
                    None => VKey::Data(vkey(&data), claim),
                };
                t[k] = *map.entry(key).or_insert_with(|| match reuse {
                    Some(g) => store.copy(g as usize),
                    None => {
                        let fallback = claim.map(|g| d.verts[g as usize]);
                        let mut full = fallback.map_or(data, |o| fill_missing(&data, &o));
                        if keep_skin {
                            full.skin = fallback.map_or(NO_SKIN, |o| o.skin);
                        }
                        let i = store.put(None, &full, &conv);
                        dirty.resize(store.len(), false);
                        dirty[i as usize] = true;
                        positions_changed = true;
                        i
                    }
                });
            }
            new_tris.push(t);
        }
        dirty.resize(store.len(), false);
        let count = store.len() as u32 - first_vertex;
        stats.new_verts += count as usize;
        for t in &new_tris {
            indices.extend_from_slice(t);
        }
        // UV-Dichte: aus dem häufigsten Quell-Subset, sonst berechnet
        let mut votes: HashMap<usize, usize> = HashMap::new();
        let all_sourced = tris.iter().all(|&r| source[r].is_some());
        for &r in tris {
            if let Some(s) = source[r] {
                *votes.entry(s).or_default() += 1;
            }
        }
        let uv_densities = match votes.iter().max_by_key(|(s, n)| (**n, std::cmp::Reverse(**s))) {
            Some((&s, _)) if all_sourced => mesh.subsets[s].uv_densities.clone(),
            _ => (0..n_uv)
                .map(|k| match &store.uvs[k] {
                    Some(uv) => {
                        let shape: Vec<[f32; 3]> = (0..store.len()).map(|i| shape_pos(&store, &conv, i)).collect();
                        uv_density(&shape, uv, &new_tris)
                    }
                    None => 1.0,
                })
                .collect(),
        };
        subsets.push(Subset { first_vertex, num_vertices: count, first_index, num_indices: new_tris.len() as u32 * 3, uv_densities });
        subset_origin.push(None);
        bases_out.push(0);
        materials.push(*mat);
        if mesh.material_slots.is_some() {
            slots.push(String::new());
        }
        stats.new_subsets += 1;
    }

    // Tangenten geänderter Vertices
    if store.tangents.is_some() && store.uvs[0].is_some() && store.normals.is_some() && dirty.iter().any(|&b| b) {
        recompute_tangents(&mut store, &conv, &indices, &subsets, &bases_out, &dirty);
    }

    let mut out = mesh.clone();
    let nverts = store.len();
    out.positions = store.positions;
    out.normals = store.normals;
    out.tangents = store.tangents;
    out.uvs = store.uvs;
    out.colors = store.colors;
    out.generic = store.generic;
    out.skin = match (store.single, store.weights) {
        (Some(b), _) => Some(Skin::SingleBlend(b)),
        (None, Some((weights, bone_indices))) => Some(Skin::Weighted { weights, bone_indices }),
        _ => None,
    };
    out.subsets = subsets;
    if out.material_slots.is_some() {
        out.material_slots = Some(slots);
    }
    // Indexbreite wie im Original, außer das Format verlangt u32
    let abs_indices = indices;
    out.indices = match (&mesh.indices, Indices::needs_u32(nverts)) {
        (Indices::U16(_), false) => Indices::U16(abs_indices.iter().map(|&i| i as u16).collect()),
        _ => Indices::U32(abs_indices),
    };
    let geometry_changed = positions_changed || out.indices != mesh.indices || out.subsets != mesh.subsets;
    if positions_changed {
        let used: Vec<usize> = out.indices_u32().iter().map(|&i| i as usize).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        let sphere = bounding_sphere(used.iter().map(|&i| {
            let bone = out_bone(&out, i);
            conv.to_shape(bone, out.positions[i])
        }));
        if out.bounding_sphere.is_some() {
            out.bounding_sphere = Some(sphere);
        }
    }
    if geometry_changed {
        if let MeshTrailer::Attachments(a) = &out.trailer {
            if !a.is_empty() {
                warnings.push(format!("{}: vorberechnete Kollision entfernt (GIANTS Editor berechnet sie neu)", mesh.name));
                out.trailer = MeshTrailer::Attachments(Vec::new());
            }
        }
    }
    out.sync_options();
    if let Err(e) = out.validate() {
        warnings.push(format!("{}: {e}", mesh.name));
    }
    let changed = !same_mesh(&out, mesh);
    MergeResult { mesh: out, changed, subset_origin, materials, stats, warnings }
}

/// Neues Mesh aus Blender-Daten (neues Objekt): ein Subset je benutztem Slot, Vertices je Subset entdoppelt,
/// Tangenten aus UV0, Gewichte (falls Vertex-Gruppen auf Bones zeigen).
pub fn build_new(ret: &Returned, slot_materials: &[u32], name: &str, id: u32, version: u8, weighted: bool) -> (Mesh, Vec<u32>) {
    let mut mesh = Mesh {
        kind: shapes::MeshKind::Shape,
        name: name.to_string(),
        id,
        bounding_sphere: Some([0.0; 4]),
        options: 0,
        vtx_compression: (version >= 9).then_some(0.0),
        subsets: Vec::new(),
        material_slots: (version >= 9).then(Vec::new),
        indices: Indices::U16(Vec::new()),
        positions: Vec::new(),
        normals: ret.corner_normal.as_ref().map(|_| Vec::new()),
        tangents: (ret.corner_normal.is_some() && ret.corner_uv[0].is_some()).then(Vec::new),
        uvs: std::array::from_fn(|k| ret.corner_uv[k].as_ref().map(|_| Vec::new())),
        colors: ret.corner_color.as_ref().map(|_| Vec::new()),
        skin: (weighted && ret.skin_known).then(|| Skin::Weighted { weights: Vec::new(), bone_indices: Vec::new() }),
        generic: ret.corner_generic.as_ref().map(|_| Vec::new()),
        trailer: MeshTrailer::Attachments(Vec::new()),
        tail: Vec::new(),
    };
    // UV-Sätze müssen lückenlos ab UV0 belegt sein
    for k in 1..4 {
        if mesh.uvs[k - 1].is_none() {
            mesh.uvs[k] = None;
        }
    }
    let conv = Conv::new(SkinMode::None, &[]);
    let mut store = Store::of(&mesh);
    let mut slots: Vec<u32> = ret.tri_slot.clone();
    slots.sort_unstable();
    slots.dedup();
    let mut indices = Vec::new();
    let mut subsets = Vec::new();
    let mut materials = Vec::new();
    for slot in slots {
        let first_vertex = store.len() as u32;
        let first_index = indices.len() as u32;
        let mut map: HashMap<Vec<u32>, u32> = HashMap::new();
        let mut tris = Vec::new();
        for r in (0..ret.num_tris()).filter(|&r| ret.tri_slot[r] == slot) {
            let t: [u32; 3] = std::array::from_fn(|k| {
                let mut data = ret.corner(3 * r + k);
                if mesh.skin.is_none() {
                    data.skin = NO_SKIN;
                }
                *map.entry(vkey(&data)).or_insert_with(|| store.put(None, &data, &conv))
            });
            tris.push(t);
            indices.extend_from_slice(&t);
        }
        let shape: Vec<[f32; 3]> = store.positions.clone();
        let uv_densities = (0..4)
            .filter_map(|k| store.uvs[k].as_ref().map(|uv| uv_density(&shape, uv, &tris)))
            .collect();
        subsets.push(Subset {
            first_vertex,
            num_vertices: store.len() as u32 - first_vertex,
            first_index,
            num_indices: tris.len() as u32 * 3,
            uv_densities,
        });
        materials.push(slot_materials.get(slot as usize).or(slot_materials.last()).copied().unwrap_or(0));
    }
    let n = store.len();
    let bases = vec![0; subsets.len()];
    if store.tangents.is_some() {
        recompute_tangents(&mut store, &conv, &indices, &subsets, &bases, &vec![true; n]);
    }
    mesh.bounding_sphere = Some(bounding_sphere(store.positions.iter().map(|p| Vec3::from(*p))));
    if let Some(names) = &mut mesh.material_slots {
        *names = vec![String::new(); subsets.len()];
    }
    mesh.indices = if Indices::needs_u32(n) { Indices::U32(indices) } else { Indices::U16(indices.iter().map(|&i| i as u16).collect()) };
    mesh.subsets = subsets;
    mesh.positions = store.positions;
    mesh.normals = store.normals;
    mesh.tangents = store.tangents;
    mesh.uvs = store.uvs;
    mesh.colors = store.colors;
    mesh.generic = store.generic;
    mesh.skin = store.weights.map(|(weights, bone_indices)| Skin::Weighted { weights, bone_indices });
    mesh.sync_options();
    (mesh, materials)
}

fn out_bone(m: &Mesh, i: usize) -> usize {
    match &m.skin {
        Some(Skin::SingleBlend(b)) => b[i] as usize,
        _ => 0,
    }
}

fn shape_pos(store: &Store, conv: &Conv, i: usize) -> [f32; 3] {
    let bone = store.single.as_ref().map_or(0, |b| b[i] as usize);
    conv.to_shape(bone, store.positions[i]).to_array()
}

/// Ergänzt in Blender fehlende Kanäle aus `fallback`.
fn fill_missing(d: &VertexData, fallback: &VertexData) -> VertexData {
    let mut out = *d;
    if out.nrm.is_none() {
        out.nrm = fallback.nrm;
    }
    for k in 0..4 {
        if out.uv[k].is_none() {
            out.uv[k] = fallback.uv[k];
        }
    }
    if out.col.is_none() {
        out.col = fallback.col;
    }
    if out.gen.is_none() {
        out.gen = fallback.gen;
    }
    out
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum VKey {
    Orig(u32),
    Data(Vec<u32>, Option<u32>),
}

fn vkey(d: &VertexData) -> Vec<u32> {
    let mut k: Vec<u32> = d.pos.map(f32::to_bits).to_vec();
    if let Some(n) = d.nrm {
        k.extend(n.map(f32::to_bits));
    }
    for uv in d.uv.iter().flatten() {
        k.extend(uv.map(f32::to_bits));
    }
    if let Some(c) = d.col {
        k.extend(c.map(f32::to_bits));
    }
    if let Some(g) = d.gen {
        k.push(g.to_bits());
    }
    for (b, w) in d.skin {
        k.push(b as u32);
        k.push(w.to_bits());
    }
    k
}

/// Tangenten (xyz = dP/du, w = Vorzeichen von dP/dv bzgl. N×T) der markierten Vertices aus allen Dreiecken, die sie
/// benutzen; gerechnet im Shape-Raum.
fn recompute_tangents(store: &mut Store, conv: &Conv, indices: &[u32], subsets: &[Subset], bases: &[u32], dirty: &[bool]) {
    let n = store.len();
    let bone = |i: usize| store.single.as_ref().map_or(0, |b| b[i] as usize);
    let mut sdir = vec![Vec3::ZERO; n];
    let mut tdir = vec![Vec3::ZERO; n];
    let uv = store.uvs[0].as_ref().unwrap();
    for (s, &base) in subsets.iter().zip(bases) {
        let tris = &indices[s.first_index as usize..(s.first_index + s.num_indices) as usize];
        for t in tris.chunks_exact(3) {
            let v = [t[0] + base, t[1] + base, t[2] + base].map(|i| i as usize);
            if !v.iter().any(|&i| i < dirty.len() && dirty[i]) || v.iter().any(|&i| i >= n) {
                continue;
            }
            let p = v.map(|i| conv.to_shape(bone(i), store.positions[i]));
            let w = v.map(|i| Vec2::from(uv[i]));
            let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
            let (d1, d2) = (w[1] - w[0], w[2] - w[0]);
            let det = d1.x * d2.y - d2.x * d1.y;
            if det.abs() < 1e-20 {
                continue;
            }
            let r = 1.0 / det;
            let sd = (e1 * d2.y - e2 * d1.y) * r;
            let td = (e2 * d1.x - e1 * d2.x) * r;
            for &i in &v {
                sdir[i] += sd;
                tdir[i] += td;
            }
        }
    }
    let normals = store.normals.as_ref().unwrap().clone();
    let tangents = store.tangents.as_mut().unwrap();
    for i in 0..n {
        if i >= dirty.len() || !dirty[i] {
            continue;
        }
        let b = bone(i);
        let nrm = conv.dir_to_shape(b, Vec3::from(normals[i])).normalize_or_zero();
        let mut t = (sdir[i] - nrm * nrm.dot(sdir[i])).normalize_or_zero();
        if t == Vec3::ZERO {
            t = nrm.any_orthonormal_vector();
        }
        let w = if nrm.cross(t).dot(tdir[i]) < 0.0 { -1.0 } else { 1.0 };
        let ts = conv.dir_to_storage(b, t).normalize_or_zero();
        tangents[i] = [ts.x, ts.y, ts.z, w];
    }
}
