//! terrainDecal-Projektion: Mesh-Dreiecke werden senkrecht aufs Terrain projiziert.
//!
//! GIANTS projiziert `terrainDecal="true"`-Meshes aufs Terrain [GE, Nutzer]; die Mesh-Geometrie selbst liegt in
//! mapUS bis zu 7,6 m über/unter dem Terrain (Test `terrain_decals::tests::map_us_decal_clearance_probe`).
//!
//! Umsetzung: Die Dreiecke werden in der x/z-Ebene an den Kanten der Terrain-Triangulierung zerschnitten (Linien
//! x = k, z = k und Diagonale x + z = k in Texeln, siehe [`crate::terrain::patch_mesh`]). Jedes Teildreieck liegt
//! damit in genau einem Terrain-Dreieck jeder LOD-Stufe (die Stride-1-Triangulierung verfeinert alle gröberen).
//! Der Vertex-Shader (`decal.wgsl`) berechnet die Höhe aus derselben Heightmap und der LOD-Stufe des Chunks an
//! dieser Stelle (LOD-Karte) → das Decal liegt exakt auf der gerenderten Oberfläche; Tiefen-Bias gegen Z-Fighting.
//! Für die Wahl des Terrain-Dreiecks trägt jeder Vertex einen Punkt im Inneren seines Teildreiecks (`hint`),
//! damit Vertices auf Zellkanten eindeutig sind (auch an LOD-Grenzen).

use glam::{Mat4, Vec2, Vec3};

use crate::geometry::{gpu_tangent, gpu_uv};
use crate::terrain::{TerrainData, PATCH_QUADS};

/// Vertex eines projizierten Decals. Position relativ zur Terrain-Zelle.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DecalVertex {
    /// Terrain-Dreieck: Zelle x (Bit 0–14), z (Bit 15–29), obere Hälfte (Bit 30, jenseits der Diagonale);
    /// Bit 31 = Bitangenten-Vorzeichen negativ.
    pub cell: u32,
    /// Position in der Zelle (x, z), unorm16 (0..=65535 → 0..=1 Texel).
    pub frac: [u16; 2],
    pub uv: [f32; 2],
    /// xyz = Tangente (Terrain-lokal, snorm8; 0 = keine Tangenten), w = Vertex-Alpha (0..=127).
    pub tangent_alpha: [i8; 4],
    /// Für den Vertex-Paint-Shader: R = Asphaltmischung, G = Weichheit, A = Alpha-Gradient (auch > 1).
    pub paint: [u16; 4],
}

impl DecalVertex {
    const CELL_BITS: u32 = 15;

    /// Zelle (x, z) und obere Hälfte.
    pub fn cell(&self) -> (u32, u32, bool) {
        let m = (1u32 << Self::CELL_BITS) - 1;
        (self.cell & m, (self.cell >> Self::CELL_BITS) & m, self.cell >> (2 * Self::CELL_BITS) & 1 == 1)
    }

    /// Tangente (xyz, w = Bitangenten-Vorzeichen bzw. 0 ohne Tangente), wie der Shader sie liest.
    pub fn tangent(&self) -> [f32; 4] {
        let [x, y, z, _] = self.tangent_alpha.map(|v| v as f32 / 127.0);
        let has = x * x + y * y + z * z > 0.01;
        let sign = if self.cell >> 31 == 1 { -1.0 } else { 1.0 };
        [x, y, z, if has { sign } else { 0.0 }]
    }

    /// Vertex-Alpha 0..1.
    pub fn alpha(&self) -> f32 {
        self.tangent_alpha[3] as f32 / 127.0
    }

    /// Position in Texeln.
    pub fn texel(&self) -> Vec2 {
        let (x, z, _) = self.cell();
        Vec2::new(x as f32 + self.frac[0] as f32 / 65535.0, z as f32 + self.frac[1] as f32 / 65535.0)
    }

    /// Punkt im Inneren des Terrain-Dreiecks (Schwerpunkt), Texel.
    pub fn hint(&self) -> Vec2 {
        let (x, z, upper) = self.cell();
        Vec2::new(x as f32, z as f32) + Vec2::splat(if upper { 2.0 / 3.0 } else { 1.0 / 3.0 })
    }

    fn new(cell: (u32, u32), upper: bool, p: Vec2, uv: Vec2, tangent: [f32; 4], alpha: f32, paint: [f32; 4]) -> Self {
        let f = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
        let sn = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
        DecalVertex {
            cell: cell.0 | cell.1 << Self::CELL_BITS | (upper as u32) << (2 * Self::CELL_BITS) | ((tangent[3] < 0.0) as u32) << 31,
            frac: [f(p.x - cell.0 as f32), f(p.y - cell.1 as f32)],
            uv: uv.into(),
            tangent_alpha: [sn(tangent[0]), sn(tangent[1]), sn(tangent[2]), sn(alpha)],
            paint: paint.map(|value| half::f16::from_f32(value).to_bits()),
        }
    }
}

/// Ein projiziertes Decal für den Renderer.
#[derive(Clone, Debug, Default)]
pub struct TerrainDecal {
    /// Slot der Szeneninstanz (Material, Farbe, Auswahl, Sichtbarkeit, clipDistance kommen von dort).
    pub slot: u32,
    /// `decalLayer`: höhere Ebenen werden später (oben) gezeichnet [H].
    pub layer: i32,
    /// Mittlere Höhe der Mesh-Vertices über dem Terrain (m, Rückgabe von [`drape`]): innerhalb einer Ebene wird
    /// von unten nach oben gezeichnet, damit gestapelte Decals (Straßenmarkierung über Fahrbahn) wie als Mesh
    /// übereinander liegen [H].
    pub height: f32,
    /// Ursprüngliche lokale Dreiecksecken für die höhenabhängige Stapelreihenfolge.
    pub samples: Vec<Vec3>,
    /// Dreiecksliste (je 3 Vertices).
    pub vertices: Vec<DecalVertex>,
}

impl TerrainDecal {
    /// Welt-Bounding-Sphere (Höhen über min/max der Heightmap im Bereich abgeschätzt).
    pub fn world_sphere(&self, t: &TerrainData) -> glam::Vec4 {
        if self.vertices.is_empty() {
            return glam::Vec4::ZERO;
        }
        self.bounds().sphere(t)
    }

    pub(crate) fn bounds(&self) -> DecalBounds {
        let mut lo = Vec2::splat(f32::MAX);
        let mut hi = Vec2::splat(f32::MIN);
        for v in &self.vertices {
            lo = lo.min(v.texel());
            hi = hi.max(v.texel());
        }
        DecalBounds { lo, hi }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DecalBounds {
    lo: Vec2,
    hi: Vec2,
}

impl DecalBounds {
    pub fn intersects(self, [x, z, w, h]: [u32; 4]) -> bool {
        self.lo.x < (x + w) as f32 && self.lo.y < (z + h) as f32
            && self.hi.x + 1.0 > x as f32 && self.hi.y + 1.0 > z as f32
    }

    pub fn sphere(self, t: &TerrainData) -> glam::Vec4 {
        let Self { lo, hi } = self;
        let (h0, h1) = t.height_range_texels(lo, hi);
        let (ax, az) = t.texel_to_local(lo.x, lo.y);
        let (bx, bz) = t.texel_to_local(hi.x, hi.y);
        let a = t.model.transform_point3(Vec3::new(ax, h0, az));
        let b = t.model.transform_point3(Vec3::new(bx, h1, bz));
        let c = (a + b) * 0.5;
        // Weltmatrix kann drehen: Radius über alle 8 Ecken
        let mut r = 0f32;
        for i in 0..8 {
            let p = Vec3::new(if i & 1 == 0 { ax } else { bx }, if i & 2 == 0 { h0 } else { h1 }, if i & 4 == 0 { az } else { bz });
            r = r.max(t.model.transform_point3(p).distance(c));
        }
        c.extend(r)
    }
}

/// Mesh-Daten (lokal), die projiziert werden. UVs/Tangenten wie in der `.i3d.shapes` gespeichert; sie werden wie
/// bei Meshes für die GPU umgerechnet ([`crate::geometry::gpu_uv`], [`crate::geometry::gpu_tangent`]) – an mapUS
/// geprüft: `parkingLineYellow` ist nur so gelb, `crossWalkLine` nur so weiß.
pub struct DecalSource<'a> {
    pub positions: &'a [[f32; 3]],
    pub uvs: Option<&'a [[f32; 2]]>,
    pub tangents: Option<&'a [[f32; 4]]>,
    /// Vertexfarben für den Vertex-Paint-Shader und das Alpha gewöhnlicher Decals.
    pub colors: Option<&'a [[f32; 4]]>,
    /// Dreiecksliste (absolute Vertex-Indizes).
    pub indices: &'a [u32],
}

/// Projiziert die Dreiecke eines Meshes (Weltmatrix `world`) aufs Terrain und hängt sie an `out` an.
/// Rückgabe: mittlere Höhe der verwendeten Mesh-Vertices über dem Terrain (lokal, m; 0 ohne Dreiecke).
pub fn drape(t: &TerrainData, world: Mat4, src: &DecalSource<'_>, out: &mut Vec<DecalVertex>) -> f32 {
    drape_sampled(t, world, src, out, &mut Vec::new())
}

pub fn drape_sampled(t: &TerrainData, world: Mat4, src: &DecalSource<'_>, out: &mut Vec<DecalVertex>, samples: &mut Vec<Vec3>) -> f32 {
    samples.clear();
    let to_local = t.model.inverse() * world;
    let flip = if to_local.determinant() < 0.0 { -1.0 } else { 1.0 };
    let upp = t.units_per_pixel;
    let (cx, cz) = ((t.width as f32 - 1.0) * 0.5, (t.height as f32 - 1.0) * 0.5);
    let to_texel = |p: [f32; 3]| {
        let l = to_local.transform_point3(Vec3::from(p));
        Vec2::new(l.x / upp + cx, l.z / upp + cz)
    };
    let max_cell = Vec2::new((t.width - 2) as f32, (t.height - 2) as f32);
    let mut poly = Vec::with_capacity(8);
    let mut tmp = Vec::with_capacity(8);
    for tri in src.indices.chunks_exact(3) {
        let idx = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        if idx.iter().any(|&i| i >= src.positions.len()) {
            continue;
        }
        let p = idx.map(|i| to_texel(src.positions[i]));
        let area2 = (p[1] - p[0]).perp_dot(p[2] - p[0]);
        if area2.abs() < 1e-8 {
            continue; // senkrecht zum Terrain: keine Projektionsfläche
        }
        let uv = idx.map(|i| src.uvs.and_then(|u| u.get(i)).map_or(Vec2::ZERO, |&u| Vec2::from(gpu_uv(u))));
        let tan = idx.map(|i| {
            src.tangents.and_then(|t| t.get(i)).map_or([0.0; 4], |&tg| {
                let tg = gpu_tangent(tg);
                let v = to_local.transform_vector3(Vec3::new(tg[0], tg[1], tg[2])).normalize_or_zero();
                [v.x, v.y, v.z, tg[3] * flip]
            })
        });
        let colors = idx.map(|i| src.colors.and_then(|c| c.get(i)).copied().unwrap_or([0.0, 0.0, 0.0, 1.0]));
        let alpha = colors.map(|c| c[3].clamp(0.0, 1.0));
        for &i in &idx {
            samples.push(to_local.transform_point3(Vec3::from(src.positions[i])));
        }
        let lo = p[0].min(p[1]).min(p[2]).floor().max(Vec2::ZERO);
        let hi = p[0].max(p[1]).max(p[2]).floor().min(max_cell);
        if lo.x > hi.x || lo.y > hi.y {
            continue;
        }
        let bary = |q: Vec2| {
            let b1 = (q - p[0]).perp_dot(p[2] - p[0]) / area2;
            let b2 = (p[1] - p[0]).perp_dot(q - p[0]) / area2;
            [1.0 - b1 - b2, b1, b2]
        };
        for gz in lo.y as u32..=hi.y as u32 {
            for gx in lo.x as u32..=hi.x as u32 {
                let (x0, z0) = (gx as f32, gz as f32);
                for upper in [false, true] {
                    poly.clear();
                    poly.extend_from_slice(&p);
                    // Halbebenen a·x + b·z + c ≥ 0 des Terrain-Dreiecks (Diagonale (x+1, z) – (x, z+1))
                    let planes: [(f32, f32, f32); 3] = if upper {
                        [(-1.0, 0.0, x0 + 1.0), (0.0, -1.0, z0 + 1.0), (1.0, 1.0, -(x0 + z0 + 1.0))]
                    } else {
                        [(1.0, 0.0, -x0), (0.0, 1.0, -z0), (-1.0, -1.0, x0 + z0 + 1.0)]
                    };
                    for (a, b, c) in planes {
                        clip(&poly, a, b, c, &mut tmp);
                        std::mem::swap(&mut poly, &mut tmp);
                        if poly.len() < 3 {
                            break;
                        }
                    }
                    if poly.len() < 3 {
                        continue;
                    }
                    let mut area = 0.0;
                    for k in 1..poly.len() - 1 {
                        area += (poly[k] - poly[0]).perp_dot(poly[k + 1] - poly[0]);
                    }
                    if area.abs() < 1e-9 {
                        continue;
                    }
                    let vert = |q: Vec2| {
                        let w = bary(q);
                        let uvq = uv[0] * w[0] + uv[1] * w[1] + uv[2] * w[2];
                        let mut tg = [0.0f32; 4];
                        for (k, tk) in tan.iter().enumerate() {
                            for (o, v) in tg.iter_mut().zip(tk) {
                                *o += v * w[k];
                            }
                        }
                        tg[3] = tan[0][3];
                        let a = alpha[0] * w[0] + alpha[1] * w[1] + alpha[2] * w[2];
                        let paint = std::array::from_fn(|i| colors[0][i] * w[0] + colors[1][i] * w[1] + colors[2][i] * w[2]);
                        DecalVertex::new((gx, gz), upper, q, uvq, tg, a, paint)
                    };
                    for k in 1..poly.len() - 1 {
                        out.extend_from_slice(&[vert(poly[0]), vert(poly[k]), vert(poly[k + 1])]);
                    }
                }
            }
        }
    }
    sample_height(t, samples)
}

pub(crate) fn sample_height(t: &TerrainData, samples: &[Vec3]) -> f32 {
    let (mut h_sum, mut h_n) = (0f64, 0u32);
    for l in samples {
        if let Some(h) = t.height_at_local(l.x, l.z) {
            h_sum += (l.y - h) as f64;
            h_n += 1;
        }
    }
    if h_n > 0 {
        (h_sum / h_n as f64) as f32
    } else {
        0.0
    }
}

/// Sutherland–Hodgman: behält den Teil mit a·x + b·z + c ≥ 0.
fn clip(input: &[Vec2], a: f32, b: f32, c: f32, out: &mut Vec<Vec2>) {
    out.clear();
    let f = |q: Vec2| a * q.x + b * q.y + c;
    for i in 0..input.len() {
        let (p, q) = (input[i], input[(i + 1) % input.len()]);
        let (fp, fq) = (f(p), f(q));
        if fp >= 0.0 {
            out.push(p);
        }
        if (fp >= 0.0) != (fq >= 0.0) {
            let s = fp / (fp - fq);
            out.push(p + (q - p) * s);
        }
    }
}

/// CPU-Spiegel des Vertex-Shaders: Höhe (lokal, m) eines Decal-Vertex, wenn das Terrain an dieser Stelle mit
/// Schrittweite `stride` gezeichnet wird.
pub fn vertex_height(t: &TerrainData, v: &DecalVertex, stride: u32) -> f32 {
    let s = stride.max(1) as f32;
    let hint = v.hint();
    let g = (hint / s).floor();
    let fh = hint / s - g;
    let f = v.texel() / s - g;
    let h = |dx: f32, dz: f32| t.texel_height(((g.x + dx) * s) as i64, ((g.y + dz) * s) as i64);
    let (a, b, c, d) = (h(0.0, 0.0), h(1.0, 0.0), h(0.0, 1.0), h(1.0, 1.0));
    if fh.x + fh.y <= 1.0 {
        a + (b - a) * f.x + (c - a) * f.y
    } else {
        d + (c - d) * (1.0 - f.x) + (b - d) * (1.0 - f.y)
    }
}

/// LOD-Karte: log2(Stride) je Block à [`PATCH_QUADS`] Texel (Kantenlänge `n` Blöcke), aus der Chunk-Auswahl.
pub fn lod_map(t: &TerrainData, chunks: &[crate::terrain::TerrainChunk], out: &mut Vec<u8>) -> u32 {
    let n = t.lod_blocks();
    out.clear();
    out.resize((n * n) as usize, 0);
    for c in chunks {
        let s = c.stride.max(1.0) as u32;
        let lvl = s.trailing_zeros() as u8;
        let (bx, bz) = (c.x0 as u32 / PATCH_QUADS, c.z0 as u32 / PATCH_QUADS);
        for z in bz..(bz + s).min(n) {
            for x in bx..(bx + s).min(n) {
                out[(z * n + x) as usize] = lvl;
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::TerrainChunk;

    fn bumpy(w: u32) -> TerrainData {
        let heights = (0..w * w)
            .map(|i| {
                let (x, z) = ((i % w) as f32, (i / w) as f32);
                (30000.0 + 2000.0 * (x * 0.4).sin() * (z * 0.3).sin() + 50.0 * x) as u16
            })
            .collect();
        TerrainData::new(w, w, heights, 255.0, 1.0, Mat4::from_translation(Vec3::new(3.0, -2.0, 1.0)))
    }

    /// Ein schräg liegendes 10×6-m-Rechteck 3 m über bzw. unter dem Terrain, gedreht.
    fn quad(world: Mat4, t: &TerrainData) -> Vec<DecalVertex> {
        let pos = [[-5.0, 0.0, -3.0], [5.0, 0.0, -3.0], [5.0, 0.0, 3.0], [-5.0, 0.0, 3.0]];
        let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let tans = [[1.0, 0.0, 0.0, 1.0]; 4];
        let mut out = Vec::new();
        let colors = [[0.0, 0.25, 0.0, 0.0], [1.0, 0.75, 0.0, 2.0], [1.0, 0.75, 0.0, 2.0], [0.0, 0.25, 0.0, 0.0]];
        let src = DecalSource { positions: &pos, uvs: Some(&uvs), tangents: Some(&tans), colors: Some(&colors), indices: &[0, 2, 1, 0, 3, 2] };
        drape(t, world, &src, &mut out);
        out
    }

    #[test]
    fn draped_vertices_lie_exactly_on_rendered_terrain_at_every_lod() {
        let t = bumpy(129);
        let world = Mat4::from_translation(Vec3::new(10.3, 40.0, -7.7)) * Mat4::from_rotation_y(0.7) * Mat4::from_rotation_x(0.1);
        let v = quad(world, &t);
        assert_eq!(v.len() % 3, 0);
        assert!(v.len() > 3 * 2 * 60, "in Terrain-Dreiecke zerschnitten: {}", v.len());
        // Fläche bleibt erhalten (Projektion der Rechteckfläche · cos 0,1)
        let area: f32 = v.chunks_exact(3).map(|c| 0.5 * (c[1].texel() - c[0].texel()).perp_dot(c[2].texel() - c[0].texel()).abs()).sum();
        assert!((area - 60.0 * 0.1f32.cos()).abs() < 1e-2, "{area}");
        for s in [1u32, 2, 4, 8] {
            for x in &v {
                let (lx, lz) = t.texel_to_local(x.texel().x, x.texel().y);
                let h = vertex_height(&t, x, s);
                let surf = t.surface_height_local(lx, lz, s).unwrap();
                // Vertices auf Zellkanten: Fläche ist stetig, gleiche Höhe
                assert!((h - surf).abs() < 2e-3, "stride {s}: {h} vs {surf} at {:?}", x.texel());
            }
        }
    }

    #[test]
    fn uv_and_tangent_are_interpolated() {
        let t = bumpy(65);
        let v = quad(Mat4::from_translation(Vec3::new(0.0, 0.0, 0.0)), &t);
        // Ecke (-5, -3) lokal Terrain → Weltmatrix des Terrains verschoben (3, -2, 1): lokal (-8, -4)
        let corner = v.iter().find(|x| (x.texel() - Vec2::new(32.0 - 8.0, 32.0 - 4.0)).length() < 1e-4).expect("Ecke");
        // GPU-Konvention wie Meshes: v' = 1 − v, Bitangenten-Vorzeichen gedreht
        assert!(Vec2::from(corner.uv).abs_diff_eq(Vec2::new(0.0, 1.0), 1e-5));
        assert!(v.iter().all(|x| x.tangent() == [1.0, 0.0, 0.0, -1.0]));
        // Vertex-Alpha: 0 bei x = −5, 1 bei x = +5 (linear)
        for x in &v {
            let local = x.texel() - Vec2::new(32.0 - 8.0, 32.0 - 4.0);
            assert!(Vec2::from(x.uv).abs_diff_eq(Vec2::new(local.x / 10.0, 1.0 - local.y / 6.0), 1e-4));
            assert!((x.alpha() - local.x / 10.0).abs() < 0.01, "{} vs {}", x.alpha(), local.x / 10.0);
            let [red, green, _, paint_alpha] = x.paint.map(|bits| half::f16::from_bits(bits).to_f32());
            assert!((red - local.x / 10.0).abs() < 0.001);
            assert!((green - (0.25 + 0.05 * local.x)).abs() < 0.001);
            assert!((paint_alpha - local.x / 5.0).abs() < 0.001);
        }
    }

    #[test]
    fn outside_and_vertical_triangles_are_skipped() {
        let t = bumpy(65);
        let far = quad(Mat4::from_translation(Vec3::new(500.0, 0.0, 0.0)), &t);
        assert!(far.is_empty());
        let vertical = quad(Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2), &t);
        assert!(vertical.is_empty());
        // halb draußen: nur der innere Teil
        let half = quad(Mat4::from_translation(Vec3::new(-32.0, 0.0, 0.0)), &t);
        assert!(half.iter().all(|x| x.texel().x >= 0.0));
        assert!(!half.is_empty());
    }

    #[test]
    fn drape_reports_mean_height_above_terrain() {
        // flaches Terrain auf 10 m, Rechteck 0,3 m darüber → Stapelreihenfolge
        let t = TerrainData::new(65, 65, vec![(10.0 / 255.0 * 65535.0) as u16; 65 * 65], 255.0, 1.0, Mat4::IDENTITY);
        let pos = [[-5.0, 0.0, -3.0], [5.0, 0.0, -3.0], [5.0, 0.0, 3.0], [-5.0, 0.0, 3.0]];
        let src = DecalSource { positions: &pos, uvs: None, tangents: None, colors: None, indices: &[0, 2, 1, 0, 3, 2] };
        let mut out = Vec::new();
        let h = drape(&t, Mat4::from_translation(Vec3::new(0.0, 10.3, 0.0)), &src, &mut out);
        assert!((h - 0.3).abs() < 1e-3, "{h}");
        assert!(out.iter().all(|v| (vertex_height(&t, v, 1) - 10.0).abs() < 1e-3 && v.alpha() == 1.0 && v.tangent() == [0.0; 4]));
    }

    #[test]
    fn height_edit_updates_decal_sort_without_rebuilding_vertices() {
        let mut t = TerrainData::new(65, 65, vec![0; 65 * 65], 255.0, 1.0, Mat4::IDENTITY);
        let pos = [[-2.0, 1.0, -2.0], [2.0, 1.0, -2.0], [2.0, 1.0, 2.0]];
        let src = DecalSource { positions: &pos, uvs: None, tangents: None, colors: None, indices: &[0, 2, 1] };
        let mut d = TerrainDecal::default();
        d.height = drape_sampled(&t, Mat4::IDENTITY, &src, &mut d.vertices, &mut d.samples);
        let bounds = d.bounds();
        assert!(!bounds.intersects([0, 0, 2, 2]));
        assert!(bounds.intersects([30, 30, 1, 1]));
        t.update_rect([30, 30, 1, 1], &[65535]);
        let mut rebuilt = Vec::new();
        let height = drape(&t, Mat4::IDENTITY, &src, &mut rebuilt);
        assert_ne!(height, d.height);
        assert_eq!(height, sample_height(&t, &d.samples));
        assert_eq!(rebuilt, d.vertices);
    }

    #[test]
    fn vertex_packing_roundtrip() {
        assert_eq!(std::mem::size_of::<DecalVertex>(), 28);
        let v = DecalVertex::new((2047, 13), true, Vec2::new(2047.25, 13.75), Vec2::new(-3.5, 7.0), [0.0, 0.6, -0.8, -1.0], 0.5, [0.0; 4]);
        assert_eq!(v.cell(), (2047, 13, true));
        assert_eq!(v.tangent_alpha, [0, 76, -102, 64]);
        assert_eq!(v.tangent()[3], -1.0);
        let none = DecalVertex::new((0, 0), false, Vec2::ZERO, Vec2::ZERO, [0.0; 4], 1.0, [0.0; 4]);
        assert_eq!((none.tangent(), none.alpha(), none.cell()), ([0.0; 4], 1.0, (0, 0, false)));
        assert!(v.texel().abs_diff_eq(Vec2::new(2047.25, 13.75), 2e-5));
        assert_eq!(v.hint(), Vec2::new(2047.0 + 2.0 / 3.0, 13.0 + 2.0 / 3.0));
    }

    #[test]
    fn lod_map_marks_chunk_strides() {
        let t = bumpy(257);
        let chunks = [
            TerrainChunk { x0: 0.0, z0: 0.0, stride: 2.0, skirt: 0.0 },
            TerrainChunk { x0: 128.0, z0: 0.0, stride: 1.0, skirt: 0.0 },
            TerrainChunk { x0: 192.0, z0: 0.0, stride: 1.0, skirt: 0.0 },
        ];
        let mut m = Vec::new();
        let n = lod_map(&t, &chunks, &mut m);
        assert_eq!(n, 4);
        assert_eq!(&m[0..4], &[1, 1, 0, 0]);
        assert_eq!(&m[4..8], &[1, 1, 0, 0]);
        assert_eq!(m[8], 0);
    }
}
