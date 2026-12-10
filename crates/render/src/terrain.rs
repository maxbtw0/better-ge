//! Terrain aus einer 16-bit-Heightmap: CPU-Daten (Min/Max-Pyramide, Höhenabfrage) und Quadtree-LOD-Auswahl.
//!
//! Gerendert wird ein festes Gitter-Patch ([`PATCH_QUADS`]² Quads + Schürzen) instanziert pro Chunk; der
//! Vertex-Shader liest die Höhe aus der Heightmap-Textur. Chunks weiter weg verwenden eine größere
//! Schrittweite (`stride`, Texel pro Quad). Risse zwischen LOD-Stufen werden durch Schürzen verdeckt.
//!
//! Lokale Koordinaten [H]: Texel `(px, pz)` liegt bei `x = (px - (W-1)/2) * unitsPerPixel`,
//! `z = (pz - (H-1)/2) * unitsPerPixel` (zentriert um den Ursprung des TerrainTransformGroup),
//! `y = v / 65535 * heightScale`. Siehe `docs/format/terrain.md`.

use glam::{Mat4, Vec3, Vec4};
#[cfg(test)]
use glam::Vec2;

use crate::culling::Frustum;

/// Quads pro Chunk-Kante.
pub const PATCH_QUADS: u32 = 64;

/// Zulässiger Höhenfehler eines LOD-Chunks relativ zum Abstand bei `detail = 1` (Winkel in rad; bei 60° FOV und
/// 1000 px Bildhöhe ≈ 5 px, bei detail 2 ≈ 2,6 px). [`TerrainData::select_chunks`] teilt mit `LOD_ERROR_RATIO / detail`.
pub const LOD_ERROR_RATIO: f32 = 0.006;

/// Kleinste Schrittweite (Texel) der Feinunterteilung für Displacement (mapUS: 0,125 m Vertexabstand).
pub const FINE_MIN_STRIDE: f32 = 0.125;

/// Heightmap + Parameter des TerrainTransformGroup.
#[derive(Clone, Debug)]
pub struct TerrainData {
    pub width: u32,
    pub height: u32,
    pub heights: Vec<u16>,
    pub height_scale: f32,
    pub units_per_pixel: f32,
    /// Weltmatrix des TerrainTransformGroup.
    pub model: Mat4,
    /// Kantenlänge des Quadtree-Wurzelknotens in Texeln (Zweierpotenz ≥ max(W-1, H-1), ≥ PATCH_QUADS).
    root_size: u32,
    /// Min/Max-Rohwerte je Knoten: `levels[0]` = Blöcke à PATCH_QUADS Texel, jede weitere Stufe halbiert.
    levels: Vec<Level>,
}

#[derive(Clone, Debug)]
struct Level {
    n: u32,
    minmax: Vec<(u16, u16)>,
    /// Größter Höhenfehler (m) der gerenderten Oberfläche dieser Stufe (Stride `2^level`) gegenüber der vollen
    /// Heightmap im Knoten. Exakt: Die Stride-1-Triangulierung verfeinert jede gröbere (Kanten auf x = k·s,
    /// z = k·s, x + z = k·s), die Differenz ist also stückweise linear mit Maxima an den Texeln.
    error: Vec<f32>,
}

/// Ein zu zeichnender Chunk (GPU-Layout `vec4<f32>`: x0, z0 in Texeln, stride, Schürzentiefe in m).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TerrainChunk {
    pub x0: f32,
    pub z0: f32,
    pub stride: f32,
    pub skirt: f32,
}

impl TerrainData {
    pub fn new(width: u32, height: u32, heights: Vec<u16>, height_scale: f32, units_per_pixel: f32, model: Mat4) -> Self {
        assert_eq!(heights.len(), width as usize * height as usize, "Heightmap-Größe");
        let quads = width.max(height).saturating_sub(1).max(1);
        let root_size = quads.next_power_of_two().max(PATCH_QUADS);
        let mut t = TerrainData {
            width,
            height,
            heights,
            height_scale,
            units_per_pixel: if units_per_pixel > 0.0 { units_per_pixel } else { 1.0 },
            model,
            root_size,
            levels: Vec::new(),
        };
        t.build_pyramid();
        t
    }

    fn build_pyramid(&mut self) {
        let n0 = self.root_size / PATCH_QUADS;
        let mut l0 = Level { n: n0, minmax: vec![(u16::MAX, 0); (n0 * n0) as usize], error: vec![0.0; (n0 * n0) as usize] };
        // Blöcke inkl. der gemeinsamen Randtexel (x0..=x0+64)
        for bz in 0..n0 {
            for bx in 0..n0 {
                let (x0, z0) = (bx * PATCH_QUADS, bz * PATCH_QUADS);
                if x0 >= self.width || z0 >= self.height {
                    continue;
                }
                let (x1, z1) = ((x0 + PATCH_QUADS).min(self.width - 1), (z0 + PATCH_QUADS).min(self.height - 1));
                let mut mm = (u16::MAX, 0u16);
                for z in z0..=z1 {
                    let row = &self.heights[(z * self.width) as usize..][..self.width as usize];
                    for &h in &row[x0 as usize..=x1 as usize] {
                        mm = (mm.0.min(h), mm.1.max(h));
                    }
                }
                l0.minmax[(bz * n0 + bx) as usize] = mm;
            }
        }
        self.levels.push(l0);
        while self.levels.last().is_some_and(|l| l.n > 1) {
            let prev = self.levels.last().expect("level");
            let n = prev.n / 2;
            let mut l = Level { n, minmax: vec![(u16::MAX, 0); (n * n) as usize], error: vec![0.0; (n * n) as usize] };
            for z in 0..n {
                for x in 0..n {
                    let mut mm = (u16::MAX, 0u16);
                    for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let p = prev.minmax[((z * 2 + dz) * prev.n + x * 2 + dx) as usize];
                        mm = (mm.0.min(p.0), mm.1.max(p.1));
                    }
                    l.minmax[(z * n + x) as usize] = mm;
                }
            }
            self.levels.push(l);
        }
        self.build_errors();
    }

    /// Höhenfehler je Knoten und Stufe (siehe [`Level::error`]).
    fn build_errors(&mut self) {
        let (w, hgt) = (self.width, self.height);
        for level in 1..self.levels.len() {
            let s = 1u32 << level;
            let n = self.levels[level].n;
            let size = PATCH_QUADS << level;
            let mut err = vec![0f32; (n * n) as usize];
            for z in 0..hgt {
                let nz = (z / size).min(n - 1);
                let gz = z / s * s;
                let fz = (z - gz) as f32 / s as f32;
                let z1 = (gz + s).min(hgt - 1);
                for x in 0..w {
                    let gx = x / s * s;
                    let fx = (x - gx) as f32 / s as f32;
                    if fx == 0.0 && fz == 0.0 {
                        continue;
                    }
                    let x1 = (gx + s).min(w - 1);
                    let r = |px: u32, pz: u32| self.heights[(pz * w + px) as usize] as f32;
                    let (a, b, c, d) = (r(gx, gz), r(x1, gz), r(gx, z1), r(x1, z1));
                    let lin = if fx + fz <= 1.0 { a + (b - a) * fx + (c - a) * fz } else { d + (c - d) * (1.0 - fx) + (b - d) * (1.0 - fz) };
                    let e = (lin - r(x, z)).abs();
                    // Texel auf einer Knotengrenze gehören zu beiden Nachbarn
                    let nx = (x / size).min(n - 1);
                    let px = if x % size == 0 && x > 0 { (x / size - 1).min(n - 1) } else { nx };
                    let pz = if z % size == 0 && z > 0 { (z / size - 1).min(n - 1) } else { nz };
                    for kz in [pz, nz] {
                        for kx in [px, nx] {
                            let k = (kz * n + kx) as usize;
                            if e > err[k] {
                                err[k] = e;
                            }
                        }
                    }
                }
            }
            let scale = self.height_scale / 65535.0;
            // Kindfehler einschließen (Knoten kann gröber sein als jedes Kind, nie feiner)
            let child = &self.levels[level - 1];
            for zz in 0..n {
                for xx in 0..n {
                    let mut e = err[(zz * n + xx) as usize] * scale;
                    for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        e = e.max(child.error[((zz * 2 + dz) * child.n + xx * 2 + dx) as usize]);
                    }
                    err[(zz * n + xx) as usize] = e;
                }
            }
            self.levels[level].error = err;
        }
    }

    /// Höhenfehler (m) eines gewählten Chunks gegenüber der vollen Heightmap (0 bei Stride 1).
    pub fn chunk_error(&self, c: &TerrainChunk) -> f32 {
        let level = (c.stride.max(1.0) as u32).trailing_zeros() as usize;
        let Some(l) = self.levels.get(level) else { return 0.0 };
        let size = PATCH_QUADS << level;
        let (x, z) = (c.x0 as u32 / size, c.z0 as u32 / size);
        l.error.get((z.min(l.n - 1) * l.n + x.min(l.n - 1)) as usize).copied().unwrap_or(0.0)
    }

    /// Größter Knotenfehler (m) je Stufe (Statistik).
    pub fn level_errors(&self) -> Vec<Vec<f32>> {
        self.levels.iter().map(|l| l.error.clone()).collect()
    }

    fn raw_to_m(&self, v: u16) -> f32 {
        v as f32 / 65535.0 * self.height_scale
    }

    /// Höhe (lokal, m) eines Texels, Koordinaten auf die Heightmap geklemmt (wie im Shader).
    pub fn texel_height(&self, x: i64, z: i64) -> f32 {
        let x = x.clamp(0, self.width as i64 - 1) as u32;
        let z = z.clamp(0, self.height as i64 - 1) as u32;
        self.raw_to_m(self.heights[(z * self.width + x) as usize])
    }

    /// Min/Max-Höhe (lokal, m) im Texel-Rechteck `lo..=hi` (konservativ über die Blöcke der Min/Max-Pyramide).
    pub fn height_range_texels(&self, lo: glam::Vec2, hi: glam::Vec2) -> (f32, f32) {
        let l = &self.levels[0];
        let b = |v: f32| ((v.max(0.0) as u32) / PATCH_QUADS).min(l.n - 1);
        let (mut mn, mut mx) = (u16::MAX, 0u16);
        for z in b(lo.y)..=b(hi.y + 1.0) {
            for x in b(lo.x)..=b(hi.x + 1.0) {
                let (a, c) = l.minmax[(z * l.n + x) as usize];
                mn = mn.min(a);
                mx = mx.max(c);
            }
        }
        if mn > mx {
            return (0.0, 0.0);
        }
        (self.raw_to_m(mn), self.raw_to_m(mx))
    }

    /// Kantenlänge der LOD-Karte in Blöcken à [`PATCH_QUADS`] Texel.
    pub fn lod_blocks(&self) -> u32 {
        self.levels[0].n
    }

    /// Lokale x/z-Koordinate eines Texels.
    pub fn texel_to_local(&self, px: f32, pz: f32) -> (f32, f32) {
        (
            (px - (self.width as f32 - 1.0) * 0.5) * self.units_per_pixel,
            (pz - (self.height as f32 - 1.0) * 0.5) * self.units_per_pixel,
        )
    }

    /// Höhe (lokal, m) an lokaler Position x/z, bilinear. `None` außerhalb.
    pub fn height_at_local(&self, x: f32, z: f32) -> Option<f32> {
        let px = x / self.units_per_pixel + (self.width as f32 - 1.0) * 0.5;
        let pz = z / self.units_per_pixel + (self.height as f32 - 1.0) * 0.5;
        if !(px >= 0.0 && pz >= 0.0 && px <= (self.width - 1) as f32 && pz <= (self.height - 1) as f32) {
            return None;
        }
        let (x0, z0) = (px.floor() as u32, pz.floor() as u32);
        let (x1, z1) = ((x0 + 1).min(self.width - 1), (z0 + 1).min(self.height - 1));
        let (fx, fz) = (px - x0 as f32, pz - z0 as f32);
        let h = |x: u32, z: u32| self.raw_to_m(self.heights[(z * self.width + x) as usize]);
        let a = h(x0, z0) * (1.0 - fx) + h(x1, z0) * fx;
        let b = h(x0, z1) * (1.0 - fx) + h(x1, z1) * fx;
        Some(a * (1.0 - fz) + b * fz)
    }

    /// Höhe der *gerenderten* Oberfläche an lokaler Position x/z: Dreiecke des Patch-Gitters mit Schrittweite
    /// `stride` (Texel) und derselben Diagonale wie [`patch_mesh`] (von (x+1, z) nach (x, z+1)). `None` außerhalb.
    pub fn surface_height_local(&self, x: f32, z: f32, stride: u32) -> Option<f32> {
        let s = stride.max(1) as f32;
        let px = x / self.units_per_pixel + (self.width as f32 - 1.0) * 0.5;
        let pz = z / self.units_per_pixel + (self.height as f32 - 1.0) * 0.5;
        if !(px >= 0.0 && pz >= 0.0 && px <= (self.width - 1) as f32 && pz <= (self.height - 1) as f32) {
            return None;
        }
        let (gx, gz) = ((px / s).floor(), (pz / s).floor());
        let (fx, fz) = (px / s - gx, pz / s - gz);
        let h = |ix: f32, iz: f32| {
            let tx = ((ix * s) as u32).min(self.width - 1);
            let tz = ((iz * s) as u32).min(self.height - 1);
            self.raw_to_m(self.heights[(tz * self.width + tx) as usize])
        };
        let (a, b, c, d) = (h(gx, gz), h(gx + 1.0, gz), h(gx, gz + 1.0), h(gx + 1.0, gz + 1.0));
        Some(if fx + fz <= 1.0 { a + (b - a) * fx + (c - a) * fz } else { d + (c - d) * (1.0 - fx) + (b - d) * (1.0 - fz) })
    }

    /// Höhe in Weltkoordinaten an Welt-x/z (nur Translation/Skalierung des Terrains berücksichtigt).
    pub fn height_at_world(&self, x: f32, z: f32) -> Option<f32> {
        let inv = self.model.inverse();
        let l = inv.transform_point3(Vec3::new(x, 0.0, z));
        let h = self.height_at_local(l.x, l.z)?;
        Some(self.model.transform_point3(Vec3::new(l.x, h, l.z)).y)
    }

    /// Wählt die Chunks für eine Kamera. `detail`: Unterteilung, solange Abstand < Chunkgröße · detail oder
    /// Höhenfehler des Knotens > Abstand · [`LOD_ERROR_RATIO`] / detail.
    pub fn select_chunks(&self, cam_world: Vec3, frustum: &Frustum, detail: f32, out: &mut Vec<TerrainChunk>) {
        self.select_chunks_fine(cam_world, frustum, detail, 0.0, out);
    }

    /// Wie [`Self::select_chunks`]; zusätzlich werden Chunks näher als `fine_radius` (m, 0 = aus) unter Stride 1
    /// weiter unterteilt (bis [`FINE_MIN_STRIDE`]), damit der Vertex-Shader Displacement darstellen kann. Feine
    /// Chunks liegen exakt auf der Stride-1-Oberfläche (gleiche Diagonalen), Risse nur durch das Displacement selbst,
    /// das bis zum Rand des Radius auf 0 ausgeblendet wird.
    pub fn select_chunks_fine(&self, cam_world: Vec3, frustum: &Frustum, detail: f32, fine_radius: f32, out: &mut Vec<TerrainChunk>) {
        out.clear();
        let inv = self.model.inverse();
        let cam = inv.transform_point3(cam_world);
        let top = self.levels.len() - 1;
        self.visit(top, 0, 0, cam, frustum, detail, fine_radius, out);
    }

    #[allow(clippy::too_many_arguments)]
    fn visit_fine(&self, x0: f32, z0: f32, stride: f32, (lo, hi): (f32, f32), cam: Vec3, frustum: &Frustum, detail: f32, fine_radius: f32, out: &mut Vec<TerrainChunk>) {
        let size = PATCH_QUADS as f32 * stride;
        let (w1, h1) = ((self.width - 1) as f32, (self.height - 1) as f32);
        if x0 >= w1 || z0 >= h1 {
            return;
        }
        let (ax, az) = self.texel_to_local(x0, z0);
        let (bx, bz) = self.texel_to_local((x0 + size).min(w1), (z0 + size).min(h1));
        // Spielraum fürs Displacement (±0,5 m)
        let amin = Vec3::new(ax, lo - 0.5, az);
        let amax = Vec3::new(bx, hi + 0.5, bz);
        let (wmin, wmax) = transform_aabb(&self.model, amin, amax);
        if !frustum.intersects_aabb(wmin, wmax) {
            return;
        }
        let d = cam.clamp(amin, amax).distance(cam);
        let chunk_m = size * self.units_per_pixel;
        if stride > FINE_MIN_STRIDE && d < fine_radius && d < chunk_m * detail {
            let h = size * 0.5;
            for (dx, dz) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                self.visit_fine(x0 + dx * h, z0 + dz * h, stride * 0.5, (lo, hi), cam, frustum, detail, fine_radius, out);
            }
        } else {
            out.push(TerrainChunk { x0, z0, stride, skirt: 1.0 + (hi - lo) * 0.1 });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn visit(&self, level: usize, x: u32, z: u32, cam: Vec3, frustum: &Frustum, detail: f32, fine_radius: f32, out: &mut Vec<TerrainChunk>) {
        let size = PATCH_QUADS << level; // Texel
        let (x0, z0) = (x * size, z * size);
        if x0 >= self.width - 1 || z0 >= self.height - 1 {
            return;
        }
        let l = &self.levels[level];
        let (lo, hi) = l.minmax[(z * l.n + x) as usize];
        let (ax, az) = self.texel_to_local(x0 as f32, z0 as f32);
        let (bx, bz) = self.texel_to_local(((x0 + size).min(self.width - 1)) as f32, ((z0 + size).min(self.height - 1)) as f32);
        let amin = Vec3::new(ax, self.raw_to_m(lo), az);
        let amax = Vec3::new(bx, self.raw_to_m(hi), bz);
        let (wmin, wmax) = transform_aabb(&self.model, amin, amax);
        if !frustum.intersects_aabb(wmin, wmax) {
            return;
        }
        let stride = size / PATCH_QUADS;
        let d = cam.clamp(amin, amax).distance(cam);
        let chunk_m = size as f32 * self.units_per_pixel;
        // Unterteilen bei Nähe oder wenn der Höhenfehler dieser Stufe auf dem Bildschirm zu groß wäre.
        let err = l.error[(z * l.n + x) as usize];
        if level > 0 && (d < chunk_m * detail || err > d * LOD_ERROR_RATIO / detail) {
            for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                self.visit(level - 1, x * 2 + dx, z * 2 + dz, cam, frustum, detail, fine_radius, out);
            }
        } else if level == 0 && fine_radius > 0.0 && d < fine_radius {
            self.visit_fine(x0 as f32, z0 as f32, 1.0, (self.raw_to_m(lo), self.raw_to_m(hi)), cam, frustum, detail, fine_radius, out);
        } else {
            out.push(TerrainChunk {
                x0: x0 as f32,
                z0: z0 as f32,
                stride: stride as f32,
                skirt: (stride as f32 * self.units_per_pixel * 2.0).max(1.0) + (hi - lo) as f32 / 65535.0 * self.height_scale * 0.1,
            });
        }
    }

    /// Lokale Bounding-Sphere des ganzen Terrains.
    pub fn local_sphere(&self) -> Vec4 {
        let l = &self.levels[self.levels.len() - 1];
        let (lo, hi) = l.minmax[0];
        let (ax, az) = self.texel_to_local(0.0, 0.0);
        let (bx, bz) = self.texel_to_local((self.width - 1) as f32, (self.height - 1) as f32);
        let a = Vec3::new(ax, self.raw_to_m(lo), az);
        let b = Vec3::new(bx, self.raw_to_m(hi), bz);
        ((a + b) * 0.5).extend((b - a).length() * 0.5)
    }
}

fn transform_aabb(m: &Mat4, a: Vec3, b: Vec3) -> (Vec3, Vec3) {
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for i in 0..8 {
        let p = Vec3::new(if i & 1 == 0 { a.x } else { b.x }, if i & 2 == 0 { a.y } else { b.y }, if i & 4 == 0 { a.z } else { b.z });
        let w = m.transform_point3(p);
        lo = lo.min(w);
        hi = hi.max(w);
    }
    (lo, hi)
}

/// Patch-Gitter: Vertices `(gx, gz, skirt)` und Indizes (Gitter + Schürzen an allen vier Kanten).
pub fn patch_mesh() -> (Vec<[f32; 3]>, Vec<u32>) {
    let n = PATCH_QUADS + 1;
    let mut v = Vec::with_capacity((n * n + 4 * n) as usize);
    for z in 0..n {
        for x in 0..n {
            v.push([x as f32, z as f32, 0.0]);
        }
    }
    let mut idx = Vec::new();
    let at = |x: u32, z: u32| z * n + x;
    for z in 0..PATCH_QUADS {
        for x in 0..PATCH_QUADS {
            let (a, b, c, d) = (at(x, z), at(x + 1, z), at(x, z + 1), at(x + 1, z + 1));
            idx.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    // Schürzen: Kantenvertices duplizieren (skirt = 1) und mit der Kante verbinden.
    let edges: [Vec<u32>; 4] = [
        (0..n).map(|x| at(x, 0)).collect(),
        (0..n).map(|x| at(x, PATCH_QUADS)).collect(),
        (0..n).map(|z| at(0, z)).collect(),
        (0..n).map(|z| at(PATCH_QUADS, z)).collect(),
    ];
    for e in edges {
        let base = v.len() as u32;
        for &i in &e {
            let p = v[i as usize];
            v.push([p[0], p[1], 1.0]);
        }
        for k in 0..e.len() as u32 - 1 {
            let (a, b) = (e[k as usize], e[k as usize + 1]);
            let (sa, sb) = (base + k, base + k + 1);
            idx.extend_from_slice(&[a, sa, b, b, sa, sb]);
        }
    }
    (v, idx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fine_chunks_near_camera_only() {
        let t = TerrainData::new(513, 513, vec![0; 513 * 513], 255.0, 1.0, Mat4::IDENTITY);
        let eye = Vec3::new(10.0, 3.0, 10.0);
        let view = Mat4::look_at_rh(eye, Vec3::new(10.0, 0.0, 30.0), Vec3::Y);
        let f = Frustum::from_view_proj(perspective_reverse_z(1.2, 1.5, 0.1) * view);
        let mut coarse = Vec::new();
        t.select_chunks(eye, &f, 2.0, &mut coarse);
        assert!(coarse.iter().all(|c| c.stride >= 1.0));
        let mut out = Vec::new();
        t.select_chunks_fine(eye, &f, 2.0, 25.0, &mut out);
        assert!(out.iter().any(|c| c.stride == FINE_MIN_STRIDE), "feinste Stufe direkt unter der Kamera");
        let cam = t.model.inverse().transform_point3(eye);
        for c in out.iter().filter(|c| c.stride < 1.0) {
            let size = PATCH_QUADS as f32 * c.stride;
            let (ax, az) = t.texel_to_local(c.x0, c.z0);
            let (bx, bz) = t.texel_to_local(c.x0 + size, c.z0 + size);
            let p = Vec3::new(cam.x.clamp(ax, bx), cam.y, cam.z.clamp(az, bz));
            // Elternchunk (doppelte Kantenlänge) lag im Radius
            assert!(Vec2::new(p.x - cam.x, p.z - cam.z).length() < 25.0 + 2.0 * size * std::f32::consts::SQRT_2, "{c:?}");
        }
        // Jeder feine Chunk liegt in einem Stride-1-Chunk der groben Auswahl, auf dessen Raster (64 · Stride)
        for c in out.iter().filter(|c| c.stride < 1.0) {
            let s = PATCH_QUADS as f32 * c.stride;
            assert_eq!((c.x0 % s, c.z0 % s), (0.0, 0.0), "{c:?}");
            let p = coarse.iter().find(|p| p.stride == 1.0 && c.x0 >= p.x0 && c.z0 >= p.z0 && c.x0 + s <= p.x0 + 64.0 && c.z0 + s <= p.z0 + 64.0);
            assert!(p.is_some(), "{c:?}");
        }
    }
    use crate::math::perspective_reverse_z;

    fn ramp(w: u32) -> TerrainData {
        // Höhe steigt linear in x: v = x * 10
        let heights = (0..w * w).map(|i| ((i % w) * 10) as u16).collect();
        TerrainData::new(w, w, heights, 65535.0, 1.0, Mat4::IDENTITY)
    }

    #[test]
    fn centered_coordinates_and_bilinear_height() {
        let t = ramp(129);
        assert_eq!(t.texel_to_local(64.0, 64.0), (0.0, 0.0));
        assert_eq!(t.texel_to_local(0.0, 128.0), (-64.0, 64.0));
        // v/65535*65535 = v
        assert!((t.height_at_local(0.0, 0.0).unwrap() - 640.0).abs() < 1e-3);
        assert!((t.height_at_local(0.5, 3.0).unwrap() - 645.0).abs() < 1e-3);
        assert!(t.height_at_local(65.0, 0.0).is_none());
        let moved = TerrainData { model: Mat4::from_translation(Vec3::new(10.0, 5.0, 0.0)), ..t.clone() };
        assert!((moved.height_at_world(10.0, 0.0).unwrap() - 645.0).abs() < 1e-3);
    }

    #[test]
    fn pyramid_minmax() {
        let t = ramp(129);
        assert_eq!(t.root_size, 128);
        assert_eq!(t.levels.len(), 2);
        assert_eq!(t.levels[0].minmax[0], (0, 640));
        assert_eq!(t.levels[0].minmax[1], (640, 1280));
        assert_eq!(t.levels[1].minmax[0], (0, 1280));
    }

    #[test]
    fn lod_selection_refines_near_camera() {
        let heights = vec![0u16; 2049 * 2049];
        let t = TerrainData::new(2049, 2049, heights, 255.0, 1.0, Mat4::IDENTITY);
        let eye = Vec3::new(0.0, 50.0, 0.0);
        let view = Mat4::look_to_rh(eye, Vec3::new(0.0, -0.3, -1.0).normalize(), Vec3::Y);
        let f = Frustum::from_view_proj(perspective_reverse_z(60f32.to_radians(), 1.6, 0.1) * view);
        let mut out = Vec::new();
        t.select_chunks(eye, &f, 2.0, &mut out);
        assert!(!out.is_empty());
        assert!(out.iter().any(|c| c.stride == 1.0), "feinste Stufe in Kameranähe");
        assert!(out.iter().any(|c| c.stride >= 4.0), "grobe Stufen in der Ferne");
        // Chunks hinter der Kamera (z > 200) fallen weg
        let bad: Vec<_> = out.iter().filter(|c| t.texel_to_local(c.x0, c.z0).1 >= 200.0).collect();
        assert!(bad.is_empty(), "{bad:?}");
        // Gesamtfläche ohne Überlappung: Summe der Flächen <= Terrainfläche
        let area: f32 = out.iter().map(|c| (c.stride * 64.0).powi(2)).sum();
        assert!(area <= 2048.0 * 2048.0);
    }

    fn bumpy() -> TerrainData {
        // Hügel mit ~15 m Periode und ±7,8 m Amplitude: grobe Stufen weichen stark ab
        let w = 2049u32;
        let heights = (0..w * w)
            .map(|i| {
                let (x, z) = ((i % w) as f32, (i / w) as f32);
                (30000.0 + 2000.0 * (x * 0.4).sin() * (z * 0.3).sin()) as u16
            })
            .collect();
        TerrainData::new(w, w, heights, 255.0, 1.0, Mat4::IDENTITY)
    }

    #[test]
    fn chunk_error_is_exact_max_deviation() {
        let t = bumpy();
        let c = TerrainChunk { x0: 128.0, z0: 256.0, stride: 2.0, skirt: 0.0 };
        let mut max = 0f32;
        for z in 256..=384u32 {
            for x in 128..=256u32 {
                let (lx, lz) = t.texel_to_local(x as f32, z as f32);
                max = max.max((t.surface_height_local(lx, lz, 2).unwrap() - t.height_at_local(lx, lz).unwrap()).abs());
            }
        }
        assert!(max > 0.5, "{max}");
        assert!((t.chunk_error(&c) - max).abs() < 1e-3, "{} vs {max}", t.chunk_error(&c));
        assert_eq!(t.chunk_error(&TerrainChunk { stride: 1.0, ..c }), 0.0);
    }

    /// Bug (Nutzer): Decals/Straßen „buggen in den Boden“. Ursache (a): grobe LOD-Stufen schneiden durch Objekte,
    /// die auf der vollen Heightmap liegen. Erwartung: Der Höhenfehler jedes gewählten Chunks ist klein relativ
    /// zum Abstand (Bildschirmfehler ≤ ~1 px bei detail 2).
    #[test]
    fn lod_selection_bounds_screen_space_height_error() {
        let t = bumpy();
        let eye = Vec3::new(0.0, 40.0, 0.0);
        let view = Mat4::look_to_rh(eye, Vec3::new(0.0, -0.3, -1.0).normalize(), Vec3::Y);
        let f = Frustum::from_view_proj(perspective_reverse_z(60f32.to_radians(), 1.6, 0.1) * view);
        let mut out = Vec::new();
        t.select_chunks(eye, &f, 2.0, &mut out);
        let ratio = LOD_ERROR_RATIO / 2.0;
        let mut worst = (0f32, 0f32, 0f32);
        for c in &out {
            let size = c.stride * PATCH_QUADS as f32;
            let (ax, az) = t.texel_to_local(c.x0, c.z0);
            let (bx, bz) = t.texel_to_local(c.x0 + size, c.z0 + size);
            let d = Vec3::new(eye.x.clamp(ax, bx), eye.y.clamp(20.0, 60.0), eye.z.clamp(az, bz)).distance(eye);
            let e = t.chunk_error(c);
            if e - ratio * d > worst.0 - ratio * worst.1 {
                worst = (e, d, c.stride);
            }
        }
        assert!(worst.0 <= ratio * worst.1 + 1e-3, "Chunk mit Fehler {:.3} m bei {:.0} m (stride {})", worst.0, worst.1, worst.2);
        assert!(out.len() < 6000, "{} Chunks", out.len());
    }

    #[test]
    fn patch_mesh_is_consistent() {
        let (v, i) = patch_mesh();
        assert_eq!(v.len(), 65 * 65 + 4 * 65);
        assert!(i.iter().all(|&k| (k as usize) < v.len()));
        assert_eq!(i.len() % 3, 0);
    }
}
