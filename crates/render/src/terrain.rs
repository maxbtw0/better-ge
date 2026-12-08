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

use crate::culling::Frustum;

/// Quads pro Chunk-Kante.
pub const PATCH_QUADS: u32 = 64;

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
        let mut l0 = Level { n: n0, minmax: vec![(u16::MAX, 0); (n0 * n0) as usize] };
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
            let mut l = Level { n, minmax: vec![(u16::MAX, 0); (n * n) as usize] };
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
    }

    fn raw_to_m(&self, v: u16) -> f32 {
        v as f32 / 65535.0 * self.height_scale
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

    /// Höhe in Weltkoordinaten an Welt-x/z (nur Translation/Skalierung des Terrains berücksichtigt).
    pub fn height_at_world(&self, x: f32, z: f32) -> Option<f32> {
        let inv = self.model.inverse();
        let l = inv.transform_point3(Vec3::new(x, 0.0, z));
        let h = self.height_at_local(l.x, l.z)?;
        Some(self.model.transform_point3(Vec3::new(l.x, h, l.z)).y)
    }

    /// Wählt die Chunks für eine Kamera. `detail`: Unterteilung, solange Abstand < Chunkgröße · detail.
    pub fn select_chunks(&self, cam_world: Vec3, frustum: &Frustum, detail: f32, out: &mut Vec<TerrainChunk>) {
        out.clear();
        let inv = self.model.inverse();
        let cam = inv.transform_point3(cam_world);
        let top = self.levels.len() - 1;
        self.visit(top, 0, 0, cam, frustum, detail, out);
    }

    #[allow(clippy::too_many_arguments)]
    fn visit(&self, level: usize, x: u32, z: u32, cam: Vec3, frustum: &Frustum, detail: f32, out: &mut Vec<TerrainChunk>) {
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
        if level > 0 && d < chunk_m * detail {
            for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                self.visit(level - 1, x * 2 + dx, z * 2 + dz, cam, frustum, detail, out);
            }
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

    #[test]
    fn patch_mesh_is_consistent() {
        let (v, i) = patch_mesh();
        assert_eq!(v.len(), 65 * 65 + 4 * 65);
        assert!(i.iter().all(|&k| (k as usize) < v.len()));
        assert_eq!(i.len() % 3, 0);
    }
}
