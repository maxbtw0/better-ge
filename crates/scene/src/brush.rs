//! Terrain-Pinsel (Fenster „Terrain Brushes“): Falloff, Rauschen und die Operationen auf Heightmap, Textur-Weights
//! und Data Planes (Foliage, Info-Layer). Ein Abdruck ([`Dab`]) wirkt auf alle Texel unter dem Pinsel; Stärke =
//! Deckkraft · Falloff · Rauschen, skaliert mit der Zeit seit dem letzten Abdruck (`dt`), damit das Malen nicht von
//! der Bildrate abhängt. Raten und Erosion sind eigene Festlegungen [H], nicht gegen den GE gemessen.
//!
//! Lage der Raster (wie `fields::paint::sample`): Heightmap-Texel `px` liegt bei `x = min + px · unitsPerPixel`
//! (Eckpunkte), Weight-/Plane-Texel haben ihr Zentrum bei `x = min + (px + 0,5) · Größe/n`.

pub mod area;

use glam::{Vec2, Vec3};
use rayon::prelude::*;
use terrain::weights::{FALLBACK_INDEX, SLOTS};

use crate::document::MapDocument;
use crate::planes::PlaneImage;
use crate::terrain_edit::WeightTexel;
use crate::SceneError;

type Result<T> = std::result::Result<T, SceneError>;

/// Anteil pro Sekunde bei Deckkraft < 1 ([`rate`]).
pub const RATE_PER_SECOND: f32 = 10.0;
/// „Hinzufügen“/„Entfernen“ der Höhe: Meter pro Sekunde je Meter Pinselradius bei Deckkraft 1 [H].
pub const RAISE_RATE: f32 = 1.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrushShape {
    #[default]
    Round,
    Square,
}

/// Pinsel in Weltkoordinaten (x/z), Radius in m.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    pub center: Vec2,
    pub radius: f32,
    /// Anteil des Radius mit voller Stärke (0 = ganz weich, 1 = harte Kante).
    pub hardness: f32,
    pub opacity: f32,
    pub shape: BrushShape,
}

impl Brush {
    /// 1 innerhalb von `hardness · radius`, dann weich (Smoothstep) auf 0 am Rand.
    pub fn falloff(&self, p: Vec2) -> f32 {
        let d = p - self.center;
        let dist = match self.shape {
            BrushShape::Round => d.length(),
            BrushShape::Square => d.x.abs().max(d.y.abs()),
        } / self.radius.max(1e-6);
        if dist >= 1.0 {
            return 0.0;
        }
        let h = self.hardness.clamp(0.0, 1.0);
        if dist <= h {
            return 1.0;
        }
        let t = (1.0 - dist) / (1.0 - h);
        t * t * (3.0 - 2.0 * t)
    }
}

/// Anteil pro Abdruck: Deckkraft 1 wirkt sofort voll, sonst `1 − (1 − a)^(dt · 10)` [H].
pub fn rate(amount: f32, dt: f32) -> f32 {
    let a = amount.clamp(0.0, 1.0);
    if a >= 1.0 {
        return 1.0;
    }
    1.0 - (1.0 - a).powf(dt.max(0.0) * RATE_PER_SECOND)
}

/// Rauschparameter (GE „Rauschen“: Saat, Beständigkeit, Frequenz, Oktaven).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoiseParams {
    pub seed: u32,
    pub persistence: f32,
    /// Grundfrequenz in 1/m.
    pub frequency: f32,
    pub octaves: u32,
}

impl NoiseParams {
    /// fBm aus Value Noise in [0, 1] an Weltposition `p`.
    pub fn sample(&self, p: Vec2) -> f32 {
        let (mut amp, mut freq, mut sum, mut norm) = (1.0f32, self.frequency.max(1e-6), 0.0f32, 0.0f32);
        for o in 0..self.octaves.clamp(1, 12) {
            sum += amp * value_noise(p * freq, self.seed.wrapping_add(o.wrapping_mul(0x9e37)));
            norm += amp;
            amp *= self.persistence.max(0.0);
            freq *= 2.0;
        }
        if norm > 0.0 {
            sum / norm
        } else {
            0.5
        }
    }
}

/// Rauschen als Stärke-Modulation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Noise {
    pub params: NoiseParams,
    /// Nur auf „Hinzufügen“/„Ersetzen“ wirken (GE „Nur Pinseloperation hinzufügen/ersetzen“).
    pub only_add: bool,
}

/// Ein Pinselabdruck.
#[derive(Clone, Copy, Debug)]
pub struct Dab {
    pub brush: Brush,
    /// Sekunden seit dem letzten Abdruck (Stärke).
    pub dt: f32,
    /// Zufallsstartwert (je Abdruck anders).
    pub seed: u32,
    pub noise: Option<Noise>,
}

impl Dab {
    fn noise_at(&self, p: Vec2, additive: bool) -> f32 {
        match self.noise {
            Some(n) if additive || !n.only_add => n.params.sample(p),
            _ => 1.0,
        }
    }
}

fn hash(x: i64, y: i64, seed: u32) -> u32 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ (seed as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^= h >> 33;
    h as u32
}

/// Gleichverteilt in [0, 1).
pub fn hash01(x: i64, y: i64, seed: u32) -> f32 {
    (hash(x, y, seed) >> 8) as f32 / (1u32 << 24) as f32
}

fn value_noise(p: Vec2, seed: u32) -> f32 {
    let (x0, y0) = (p.x.floor(), p.y.floor());
    let (fx, fy) = (p.x - x0, p.y - y0);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (s(fx), s(fy));
    let (ix, iy) = (x0 as i64, y0 as i64);
    let v = |dx, dy| hash01(ix + dx, iy + dy, seed);
    let a = v(0, 0) + (v(1, 0) - v(0, 0)) * sx;
    let b = v(0, 1) + (v(1, 1) - v(0, 1)) * sx;
    a + (b - a) * sy
}

/// Lage des Terrains für Pinsel und Abfragen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainGeo {
    /// Weltposition des TerrainTransformGroup (Mitte der Heightmap).
    pub origin: Vec3,
    /// Kantenlänge in m (`(Breite − 1) · unitsPerPixel`).
    pub size: f32,
    pub units_per_pixel: f32,
    pub height_scale: f32,
}

/// Abbildung Welt ↔ Texel eines Rasters.
#[derive(Clone, Copy, Debug)]
pub struct RasterMap {
    pub width: usize,
    pub height: usize,
    pub min: Vec2,
    pub cell: f32,
    /// 0 = Eckpunkte (Heightmap), 0,5 = Texelmitte (Weights, Planes).
    pub offset: f32,
}

impl RasterMap {
    pub fn heights(g: TerrainGeo, w: usize, h: usize) -> Self {
        Self { width: w, height: h, min: Vec2::new(g.origin.x, g.origin.z) - Vec2::splat(g.size * 0.5), cell: g.units_per_pixel, offset: 0.0 }
    }

    pub fn texels(g: TerrainGeo, w: usize, h: usize) -> Self {
        Self { width: w, height: h, min: Vec2::new(g.origin.x, g.origin.z) - Vec2::splat(g.size * 0.5), cell: g.size / w.max(1) as f32, offset: 0.5 }
    }

    pub fn pos(&self, x: usize, y: usize) -> Vec2 {
        self.min + (Vec2::new(x as f32, y as f32) + self.offset) * self.cell
    }

    /// Texel unter `p` (nächster Eckpunkt bzw. enthaltender Texel).
    pub fn texel(&self, p: Vec2) -> Option<(usize, usize)> {
        let q = (p - self.min) / self.cell - self.offset + 0.5;
        let (x, y) = (q.x.floor(), q.y.floor());
        (x >= 0.0 && y >= 0.0 && (x as usize) < self.width && (y as usize) < self.height).then_some((x as usize, y as usize))
    }

    /// Texel-Rechteck unter dem Pinsel (+ `margin` Texel), geklemmt.
    pub fn rect(&self, b: &Brush, margin: usize) -> Option<[usize; 4]> {
        let lo = (b.center - b.radius - self.min) / self.cell - self.offset;
        let hi = (b.center + b.radius - self.min) / self.cell - self.offset;
        let m = margin as f32;
        let x0 = (lo.x.floor() - m).max(0.0) as usize;
        let y0 = (lo.y.floor() - m).max(0.0) as usize;
        let x1 = ((hi.x.ceil() + m + 1.0).max(0.0) as usize).min(self.width);
        let y1 = ((hi.y.ceil() + m + 1.0).max(0.0) as usize).min(self.height);
        (x0 < x1 && y0 < y1).then(|| [x0, y0, x1 - x0, y1 - y0])
    }
}

/// Grenze für „Ersetzen“ (GE „Limit ersetzen“).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReplaceLimit {
    #[default]
    None,
    /// Nur anheben (Texel unter der Zielhöhe).
    OnlyRaise,
    /// Nur absenken.
    OnlyLower,
}

/// Hydraulische Erosion (Tropfensimulation, eigene Umsetzung [H]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Erosion {
    /// Tropfen pro Sekunde Malen (/10 je Abdruck bei 10 Abdrücken/s).
    pub drops: u32,
    /// Schritte je Tropfen.
    pub lifetime: u32,
    pub erosion: f32,
    pub deposition: f32,
    /// Trägheit der Fließrichtung (0 = folgt dem Gefälle).
    pub inertia: f32,
    pub evaporation: f32,
}

impl Default for Erosion {
    fn default() -> Self {
        Self { drops: 50, lifetime: 30, erosion: 0.3, deposition: 0.3, inertia: 0.05, evaporation: 0.02 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HeightOp {
    Raise,
    Lower,
    Smooth,
    /// Auf Welthöhe `height` (m) ziehen.
    Replace { height: f32, limit: ReplaceLimit },
    Erode(Erosion),
}

impl HeightOp {
    fn additive(&self) -> bool {
        matches!(self, HeightOp::Raise | HeightOp::Replace { .. })
    }
}

/// Hinzufügen bzw. Entfernen (Textur, Foliage, Info).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintOp {
    Add,
    Remove,
}

/// Bits einer Data Plane mit Wert (`first`, `num`, `value`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BitsMatch {
    pub first: u32,
    pub num: u32,
    pub value: u32,
}

impl BitsMatch {
    pub fn test(&self, v: u32) -> bool {
        (v >> self.first) & terrain::grid::bit_mask(self.num) == self.value
    }
}

/// Bedingung auf eine Data Plane (z. B. „nur wo Foliage X im Zustand Y liegt“).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaneCondition {
    pub file_id: u32,
    /// Alle Bedingungen müssen gelten.
    pub bits: Vec<BitsMatch>,
    /// Zusätzlich: Pixel ≠ 0 (z. B. „irgendeine Foliage dieses Layers“).
    pub nonzero: bool,
}

/// Wo gemalt werden darf (GE „Limit-To“, „Neigungslimit“).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaintFilter {
    /// Neigung (Grad, von–bis).
    pub slope: Option<(f32, f32)>,
    /// Nur auf Texeln, deren stärkster Textur-Layer einer dieser ist.
    pub on_layers: Option<Vec<usize>>,
    pub plane: Option<PlaneCondition>,
}

impl PaintFilter {
    pub fn is_empty(&self) -> bool {
        self.slope.is_none() && self.on_layers.is_none() && self.plane.is_none()
    }
}

/// Was eine Data Plane bekommt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanePaint {
    pub file_id: u32,
    /// Hinzufügen: Bits `first..first+num` = `value`; Entfernen: dieselben Bits = 0.
    pub first: u32,
    pub num: u32,
    pub value: u32,
    /// Entfernen nur, wo diese Bits passen (`None` = überall).
    pub remove_where: Option<BitsMatch>,
}

impl PlanePaint {
    fn apply(&self, img: &mut PlaneImage, op: PaintOp, texels: impl Iterator<Item = (usize, usize)>) {
        for (x, y) in texels {
            match op {
                PaintOp::Add => img.set_bits(x, y, self.first, self.num, self.value),
                PaintOp::Remove => {
                    if self.remove_where.is_none_or(|b| b.test(img.get(x, y))) {
                        img.set_bits(x, y, self.first, self.num, 0);
                    }
                }
            }
        }
    }
}

/// Stärkster Layer eines gepackten Texels (`None` = Standard-Layer).
pub fn dominant_layer(t: &WeightTexel) -> Option<usize> {
    (t.1[0] > 0 && t.0[0] != FALLBACK_INDEX).then_some(t.0[0] as usize)
}

/// Variante eines CombinedLayers an `p`: Rauschflecken von einigen Metern (wie in den Basegame-Weights) [H].
pub fn variant(p: Vec2, n: usize, seed: u32) -> usize {
    if n <= 1 {
        return 0;
    }
    let v = NoiseParams { seed, persistence: 0.5, frequency: 1.0 / 3.0, octaves: 2 }.sample(p);
    // Value Noise häuft sich um 0,5 → um die Mitte strecken
    let u = ((v - 0.5) * 2.2 + 0.5).clamp(0.0, 0.999);
    (u * n as f32) as usize
}

impl Dab {
    /// Texel im Rechteck `r`, die dieser Abdruck trifft (Maske, Pinselform, Rauschen und Dichte), mit Weltposition.
    fn hits<'a>(&'a self, m: &'a RasterMap, r: [usize; 4], op: PaintOp, mask: Option<&'a [bool]>) -> impl Iterator<Item = (usize, usize, Vec2)> + 'a {
        let [x0, y0, w, h] = r;
        (0..w * h).filter(move |&i| mask.is_none_or(|mask| mask[i])).filter_map(move |i| {
            let (x, y) = (x0 + i % w, y0 + i / w);
            let pos = m.pos(x, y);
            let f = self.brush.falloff(pos);
            if f <= 0.0 {
                return None;
            }
            let k = rate(self.brush.opacity * f * self.noise_at(pos, op == PaintOp::Add), self.dt);
            (hash01(x as i64, y as i64, self.seed) < k).then_some((x, y, pos))
        })
    }
}

/// Terrain für wiederholte Höhen- und Neigungsabfragen, siehe [`MapDocument::terrain_heights`].
pub struct TerrainHeights<'a> {
    geo: TerrainGeo,
    map: RasterMap,
    grid: std::sync::RwLockReadGuard<'a, terrain::Grid<u16>>,
}

impl<'a> TerrainHeights<'a> {
    /// Für Hintergrundarbeit ohne das Dokument (`grid` aus [`MapDocument::shared_heightmap`]).
    pub(crate) fn of(geo: TerrainGeo, grid: &'a std::sync::RwLock<terrain::Grid<u16>>) -> Self {
        let grid = grid.read().unwrap_or_else(|e| e.into_inner());
        TerrainHeights { geo, map: RasterMap::heights(geo, grid.width, grid.height), grid }
    }

    /// Welthöhe an x/z, bilinear.
    pub fn height(&self, p: Vec2) -> Option<f32> {
        let (geo, g) = (&self.geo, &*self.grid);
        let q = (p - self.map.min) / self.map.cell;
        if q.x < 0.0 || q.y < 0.0 || q.x > (g.width - 1) as f32 || q.y > (g.height - 1) as f32 {
            return None;
        }
        let (x0, y0) = ((q.x.floor() as usize).min(g.width - 2), (q.y.floor() as usize).min(g.height - 2));
        let (fx, fy) = (q.x - x0 as f32, q.y - y0 as f32);
        let v = |x: usize, y: usize| g.data[y * g.width + x] as f32;
        let a = v(x0, y0) + (v(x0 + 1, y0) - v(x0, y0)) * fx;
        let b = v(x0, y0 + 1) + (v(x0 + 1, y0 + 1) - v(x0, y0 + 1)) * fx;
        Some(geo.origin.y + (a + (b - a) * fy) / 65535.0 * geo.height_scale)
    }

    /// Neigung in Grad an x/z.
    pub fn slope(&self, p: Vec2) -> Option<f32> {
        let d = self.geo.units_per_pixel;
        let center = self.height(p);
        let h = |dx: f32, dz: f32| self.height(p + Vec2::new(dx, dz)).or(center);
        let gx = (h(d, 0.0)? - h(-d, 0.0)?) / (2.0 * d);
        let gz = (h(0.0, d)? - h(0.0, -d)?) / (2.0 * d);
        Some(Vec2::new(gx, gz).length().atan().to_degrees())
    }
}

impl MapDocument {
    /// (`unitsPerPixel`, `heightScale`) des Terrains; fehlende und unmögliche Werte gelten als Standard.
    pub fn terrain_scale(&self, terrain: i3dxml::NodeId) -> (f32, f32) {
        let f = |k: &str, d: f32| self.attr(terrain, k).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| *v > 0.0).unwrap_or(d);
        (f("unitsPerPixel", 1.0), f("heightScale", 255.0))
    }

    /// Lage des Terrains (Heightmap angehängt oder PNG-Header lesbar).
    pub fn terrain_geo(&self) -> Option<TerrainGeo> {
        let t = self.terrain_node()?;
        let (upp, height_scale) = self.terrain_scale(t);
        Some(TerrainGeo { origin: self.terrain_origin()?, size: self.terrain_frame()?.size, units_per_pixel: upp, height_scale })
    }

    fn need_geo(&self) -> Result<(TerrainGeo, RasterMap)> {
        let geo = self.terrain_geo().ok_or_else(|| SceneError::Invalid(t!("no terrain").into()))?;
        let g = self.heightmap().ok_or_else(|| SceneError::Invalid(t!("no heightmap loaded").into()))?;
        Ok((geo, RasterMap::heights(geo, g.width, g.height)))
    }

    /// Höhenabfrage für viele Punkte (Heightmap angehängt).
    pub fn terrain_heights(&self) -> Option<TerrainHeights<'_>> {
        let (geo, map) = self.need_geo().ok()?;
        Some(TerrainHeights { geo, map, grid: self.heightmap()? })
    }

    /// Welthöhe des Terrains an x/z (bilinear aus der angehängten Heightmap).
    pub fn terrain_height_at(&self, x: f32, z: f32) -> Option<f32> {
        self.terrain_heights()?.height(Vec2::new(x, z))
    }

    /// Neigung in Grad an x/z.
    pub fn terrain_slope_at(&self, x: f32, z: f32) -> Option<f32> {
        self.terrain_heights()?.slope(Vec2::new(x, z))
    }

    /// Stärkster Textur-Layer an x/z (`None`: keine Weights, außerhalb oder Standard-Layer).
    pub fn texture_layer_at(&self, x: f32, z: f32) -> Option<usize> {
        let geo = self.terrain_geo()?;
        let p = self.terrain_weights()?;
        let (tx, ty) = RasterMap::texels(geo, p.width, p.height).texel(Vec2::new(x, z))?;
        let i = ty * p.width + tx;
        dominant_layer(&(p.indices[i], p.weights[i]))
    }

    /// Wert einer Data Plane an x/z (lädt die Plane).
    pub fn plane_value_at(&mut self, file_id: u32, x: f32, z: f32) -> Result<Option<u32>> {
        self.load_plane(file_id)?;
        let Some(geo) = self.terrain_geo() else { return Ok(None) };
        let img = self.plane(file_id).expect("geladen");
        Ok(RasterMap::texels(geo, img.width(), img.height()).texel(Vec2::new(x, z)).map(|(px, py)| img.get(px, py)))
    }

    /// Maske „darf malen“ je Texel von `rect` in `m` (lädt die Plane der Bedingung).
    pub(crate) fn filter_mask(&mut self, f: &PaintFilter, m: &RasterMap, rect: [usize; 4]) -> Result<Option<Vec<bool>>> {
        if f.is_empty() {
            return Ok(None);
        }
        if let Some(c) = &f.plane {
            self.load_plane(c.file_id)?;
        }
        let heights = f.slope.and_then(|_| self.terrain_heights());
        let geo = self.terrain_geo();
        let weights = geo.zip(self.terrain_weights()).map(|(geo, w)| (RasterMap::texels(geo, w.width, w.height), w));
        let plane = f.plane.as_ref().zip(geo).map(|(c, geo)| {
            let img = self.plane(c.file_id).expect("geladen");
            (c, RasterMap::texels(geo, img.width(), img.height()), img)
        });
        let [x0, y0, w, h] = rect;
        let allowed = |i: usize| {
            let p = m.pos(x0 + i % w, y0 + i / w);
            f.slope.is_none_or(|(lo, hi)| heights.as_ref().and_then(|t| t.slope(p)).is_some_and(|s| s >= lo && s <= hi))
                && f.on_layers.as_ref().is_none_or(|layers| {
                    let texel = weights.as_ref().and_then(|(map, w)| map.texel(p).map(|(x, y)| y * w.width + x).map(|i| (w.indices[i], w.weights[i])));
                    texel.and_then(|t| dominant_layer(&t)).is_some_and(|l| layers.contains(&l))
                })
                && plane.as_ref().is_none_or(|(c, map, img)| {
                    let v = map.texel(p).map(|(px, py)| img.get(px, py));
                    v.is_some_and(|v| (!c.nonzero || v != 0) && c.bits.iter().all(|b| b.test(v)))
                })
        };
        let mask = (0..w * h).into_par_iter().with_min_len(4096).map(allowed).collect();
        Ok(Some(mask))
    }

    /// Ein Abdruck auf der Heightmap. Rückgabe: geänderte Texel.
    pub fn brush_heights(&mut self, dab: &Dab, op: &HeightOp) -> Result<usize> {
        let (geo, m) = self.need_geo()?;
        let b = dab.brush;
        let radius_tx = b.radius / m.cell;
        let kr = (radius_tx * 0.1).round().clamp(1.0, 8.0) as usize;
        let margin = match op {
            HeightOp::Smooth => kr,
            HeightOp::Erode(_) => 2,
            _ => 0,
        };
        let Some(rect) = m.rect(&b, margin) else { return Ok(0) };
        let per_m = 65535.0 / geo.height_scale;
        let additive = op.additive();
        let label = t!("Shape terrain");
        let op = *op;
        let dab = *dab;
        self.edit_heights(label, rect, move |g, r| {
            let [x0, y0, w, h] = r;
            let src: Vec<f32> = (0..w * h).map(|i| g.data[(y0 + i / w) * g.width + x0 + i % w] as f32).collect();
            let mut out = src.clone();
            let weight = |x: usize, y: usize| -> f32 {
                let p = m.pos(x0 + x, y0 + y);
                b.falloff(p) * dab.noise_at(p, additive)
            };
            match op {
                HeightOp::Raise | HeightOp::Lower => {
                    let sign = if op == HeightOp::Raise { 1.0 } else { -1.0 };
                    let amount = b.opacity.clamp(0.0, 1.0) * b.radius.max(0.25) * RAISE_RATE * dab.dt * per_m * sign;
                    for y in 0..h {
                        for x in 0..w {
                            out[y * w + x] += amount * weight(x, y);
                        }
                    }
                }
                HeightOp::Smooth => {
                    // Box-Filter über (2·kr+1)² aus der Summentabelle
                    let mut sat = vec![0f64; (w + 1) * (h + 1)];
                    for y in 0..h {
                        let mut row = 0f64;
                        for x in 0..w {
                            row += src[y * w + x] as f64;
                            sat[(y + 1) * (w + 1) + x + 1] = sat[y * (w + 1) + x + 1] + row;
                        }
                    }
                    for y in 0..h {
                        for x in 0..w {
                            let f = weight(x, y);
                            if f <= 0.0 {
                                continue;
                            }
                            let (ax, ay) = (x.saturating_sub(kr), y.saturating_sub(kr));
                            let (bx, by) = ((x + kr + 1).min(w), (y + kr + 1).min(h));
                            let s = sat[by * (w + 1) + bx] - sat[ay * (w + 1) + bx] - sat[by * (w + 1) + ax] + sat[ay * (w + 1) + ax];
                            let avg = (s / ((bx - ax) * (by - ay)) as f64) as f32;
                            let k = rate(b.opacity * f, dab.dt);
                            out[y * w + x] += (avg - src[y * w + x]) * k;
                        }
                    }
                }
                HeightOp::Replace { height, limit } => {
                    let target = ((height - geo.origin.y) * per_m).clamp(0.0, 65535.0);
                    for y in 0..h {
                        for x in 0..w {
                            let v = src[y * w + x];
                            let allowed = match limit {
                                ReplaceLimit::None => true,
                                ReplaceLimit::OnlyRaise => target > v,
                                ReplaceLimit::OnlyLower => target < v,
                            };
                            if allowed {
                                out[y * w + x] += (target - v) * rate(b.opacity * weight(x, y), dab.dt);
                            }
                        }
                    }
                }
                HeightOp::Erode(e) => {
                    let mut sim: Vec<f32> = src.iter().map(|v| v / per_m * m.cell.recip()).collect();
                    let drops = ((e.drops as f32 * dab.dt).round() as u32).max(1);
                    let c = (b.center - m.min) / m.cell - Vec2::new(x0 as f32, y0 as f32);
                    erode(&mut sim, w, h, &e, dab.seed, drops, |i| {
                        // Startpunkte gleichverteilt im Pinselkreis
                        let a = hash01(i as i64, 1, dab.seed) * std::f32::consts::TAU;
                        let r = hash01(i as i64, 2, dab.seed).sqrt() * radius_tx;
                        c + Vec2::new(a.cos(), a.sin()) * r
                    });
                    for y in 0..h {
                        for x in 0..w {
                            let i = y * w + x;
                            let target = sim[i] * m.cell * per_m;
                            out[i] += (target - src[i]) * (b.opacity.clamp(0.0, 1.0) * weight(x, y));
                        }
                    }
                }
            }
            // Stochastisch runden: kleine Änderungen pro Bild gehen im Mittel nicht verloren
            for y in 0..h {
                for x in 0..w {
                    let v = out[y * w + x];
                    if v == src[y * w + x] {
                        continue;
                    }
                    let base = v.floor();
                    let up = hash01((x0 + x) as i64, (y0 + y) as i64, dab.seed ^ 0x5bd1_e995) < v - base;
                    g.data[(y0 + y) * g.width + x0 + x] = (base + up as u8 as f32).clamp(0.0, 65535.0) as u16;
                }
            }
        })
    }

    /// Ein Abdruck auf den Textur-Weights: `layers` = Layer bzw. Varianten eines CombinedLayers.
    /// Hinzufügen setzt den Texel exklusiv auf eine Variante (geditherte Index-Karte wie im Basegame),
    /// Entfernen nimmt diese Layer weg (leer → Standard-Layer).
    pub fn brush_texture(&mut self, dab: &Dab, layers: &[usize], op: PaintOp, filter: &PaintFilter) -> Result<usize> {
        if layers.is_empty() {
            return Ok(0);
        }
        let geo = self.terrain_geo().ok_or_else(|| SceneError::Invalid(t!("no terrain").into()))?;
        let p = self.terrain_weights().ok_or_else(|| SceneError::Invalid(t!("texture weights not loaded yet").into()))?;
        let m = RasterMap::texels(geo, p.width, p.height);
        let Some(rect) = m.rect(&dab.brush, 0) else { return Ok(0) };
        let mask = self.filter_mask(filter, &m, rect)?;
        let dab = *dab;
        let layers = layers.to_vec();
        self.edit_weights(t!("Paint texture"), rect, move |pw, r| {
            paint_weights(pw, &layers, op, dab.hits(&m, r, op, mask.as_deref()));
        })
    }

    /// Textur im Polygon (Welt-x/z) malen: Texel, deren Mitte im Polygon liegt. Sonst wie [`Self::brush_texture`].
    pub fn fill_texture(&mut self, polygon: &[Vec2], layers: &[usize], op: PaintOp, filter: &PaintFilter) -> Result<usize> {
        if layers.is_empty() {
            return Ok(0);
        }
        let geo = self.terrain_geo().ok_or_else(|| SceneError::Invalid(t!("no terrain").into()))?;
        let p = self.terrain_weights().ok_or_else(|| SceneError::Invalid(t!("texture weights not loaded yet").into()))?;
        let m = RasterMap::texels(geo, p.width, p.height);
        let area = terrain::raster::polygon(&local_points(geo, polygon), geo.size, p.width);
        let rect = [area.x0, area.y0, area.w, area.h];
        let mask = self.filter_mask(filter, &m, rect)?;
        let layers = layers.to_vec();
        self.edit_weights(t!("Paint texture"), rect, move |pw, _| {
            let texels = masked(&area, mask.as_deref()).filter(|&(_, y)| y < m.height).map(|(x, y)| (x, y, m.pos(x, y)));
            paint_weights(pw, &layers, op, texels);
        })
    }

    /// Ein Abdruck auf einer Data Plane (Foliage, Info-Layer).
    pub fn brush_plane(&mut self, dab: &Dab, paint: &PlanePaint, op: PaintOp, filter: &PaintFilter) -> Result<usize> {
        self.load_plane(paint.file_id)?;
        let geo = self.terrain_geo().ok_or_else(|| SceneError::Invalid(t!("no terrain").into()))?;
        let img = self.plane(paint.file_id).expect("geladen");
        let m = RasterMap::texels(geo, img.width(), img.height());
        let Some(rect) = m.rect(&dab.brush, 0) else { return Ok(0) };
        let mask = self.filter_mask(filter, &m, rect)?;
        let dab = *dab;
        let paint = *paint;
        let label = if op == PaintOp::Add { t!("Paint") } else { t!("Remove") };
        self.edit_plane(paint.file_id, label, rect, |img: &mut PlaneImage, r| {
            paint.apply(img, op, dab.hits(&m, r, op, mask.as_deref()).map(|(x, y, _)| (x, y)));
        })
    }

    /// Data Plane im Polygon (Welt-x/z) malen, Flächenregel des GE wie bei den Feldern ([V] T8, `terrain::raster`).
    pub fn fill_plane(&mut self, polygon: &[Vec2], paint: &PlanePaint, op: PaintOp, filter: &PaintFilter) -> Result<usize> {
        self.load_plane(paint.file_id)?;
        let geo = self.terrain_geo().ok_or_else(|| SceneError::Invalid(t!("no terrain").into()))?;
        let plane = &self.planes.loaded[&paint.file_id];
        let (w, h) = (plane.image.width(), plane.image.height());
        let info = plane.def.kind == crate::planes::PlaneKind::Info;
        let grow = if info { terrain::raster::GROW_INFO_LAYER } else { terrain::raster::GROW_DENSITY_MAP };
        let area = terrain::raster::polygon_ge(&local_points(geo, polygon), geo.size, w, grow);
        let rect = [area.x0, area.y0, area.w, area.h];
        let mask = self.filter_mask(filter, &RasterMap::texels(geo, w, h), rect)?;
        let label = if op == PaintOp::Add { t!("Paint") } else { t!("Remove") };
        self.edit_plane(paint.file_id, label, rect, |img, _| paint.apply(img, op, masked(&area, mask.as_deref()).filter(|&(_, y)| y < h)))
    }
}

/// Setzt oder entfernt `layers` an den Texeln (x, y, Weltposition), siehe [`MapDocument::brush_texture`].
fn paint_weights(pw: &mut terrain::weights::PackedWeights, layers: &[usize], op: PaintOp, texels: impl Iterator<Item = (usize, usize, Vec2)>) {
    let variant_seed = layers[0] as u32 * 7919 + 17;
    for (x, y, pos) in texels {
        let i = y * pw.width + x;
        match op {
            PaintOp::Add => {
                let l = layers[variant(pos, layers.len(), variant_seed)] as u8;
                pw.indices[i] = [l, 0, 0, 0];
                pw.weights[i] = [255, 0, 0, 0];
            }
            PaintOp::Remove => {
                let (idx, wt) = (pw.indices[i], pw.weights[i]);
                let keep: Vec<(u8, u8)> = (0..SLOTS).filter(|&s| wt[s] > 0 && idx[s] != FALLBACK_INDEX && !layers.contains(&(idx[s] as usize))).map(|s| (idx[s], wt[s])).collect();
                if keep.len() == (0..SLOTS).filter(|&s| wt[s] > 0 && idx[s] != FALLBACK_INDEX).count() {
                    continue;
                }
                let (mut ni, mut nw) = ([0u8; SLOTS], [0u8; SLOTS]);
                if keep.is_empty() {
                    (ni[0], nw[0]) = (FALLBACK_INDEX, 255);
                }
                for (s, (l, v)) in keep.into_iter().enumerate() {
                    (ni[s], nw[s]) = (l, v);
                }
                pw.indices[i] = ni;
                pw.weights[i] = nw;
            }
        }
    }
}

/// Polygon relativ zur Terrainmitte (`terrain::raster`).
fn local_points(geo: TerrainGeo, polygon: &[Vec2]) -> Vec<(f32, f32)> {
    polygon.iter().map(|p| (p.x - geo.origin.x, p.y - geo.origin.z)).collect()
}

/// Texel der Fläche, die auch die Maske (gleiches Rechteck) erlaubt.
fn masked<'a>(area: &'a terrain::raster::Raster, mask: Option<&'a [bool]>) -> impl Iterator<Item = (usize, usize)> + 'a {
    area.texels().filter(move |&(x, y)| mask.is_none_or(|m| m[(y - area.y0) * area.w + x - area.x0]))
}

/// Tropfen-Erosion auf `hgt` (Höhen in Texel-Einheiten, `w × h`), `spawn(i)` = Startpunkt des i-ten Tropfens.
fn erode(hgt: &mut [f32], w: usize, h: usize, e: &Erosion, seed: u32, drops: u32, spawn: impl Fn(u32) -> Vec2) {
    const CAPACITY: f32 = 4.0;
    const MIN_CAPACITY: f32 = 0.01;
    const GRAVITY: f32 = 4.0;
    if w < 3 || h < 3 {
        return;
    }
    let sample = |hgt: &[f32], p: Vec2| -> (f32, Vec2) {
        let (cx, cy) = (p.x.floor() as usize, p.y.floor() as usize);
        let (fx, fy) = (p.x - cx as f32, p.y - cy as f32);
        let i = cy * w + cx;
        let (a, b, c, d) = (hgt[i], hgt[i + 1], hgt[i + w], hgt[i + w + 1]);
        let gx = (b - a) * (1.0 - fy) + (d - c) * fy;
        let gy = (c - a) * (1.0 - fx) + (d - b) * fx;
        (a * (1.0 - fx) * (1.0 - fy) + b * fx * (1.0 - fy) + c * (1.0 - fx) * fy + d * fx * fy, Vec2::new(gx, gy))
    };
    let inside = |p: Vec2| p.x >= 0.0 && p.y >= 0.0 && p.x < (w - 1) as f32 && p.y < (h - 1) as f32;
    let add = |hgt: &mut [f32], p: Vec2, amount: f32| {
        let (cx, cy) = (p.x.floor() as usize, p.y.floor() as usize);
        let (fx, fy) = (p.x - cx as f32, p.y - cy as f32);
        let i = cy * w + cx;
        hgt[i] += amount * (1.0 - fx) * (1.0 - fy);
        hgt[i + 1] += amount * fx * (1.0 - fy);
        hgt[i + w] += amount * (1.0 - fx) * fy;
        hgt[i + w + 1] += amount * fx * fy;
    };
    for d in 0..drops {
        let mut pos = spawn(d);
        if !inside(pos) {
            continue;
        }
        let (mut dir, mut speed, mut water, mut sediment) = (Vec2::ZERO, 1.0f32, 1.0f32, 0.0f32);
        for step in 0..e.lifetime {
            let (height, grad) = sample(hgt, pos);
            dir = dir * e.inertia - grad * (1.0 - e.inertia);
            if dir.length_squared() < 1e-12 {
                let a = hash01(d as i64, step as i64, seed) * std::f32::consts::TAU;
                dir = Vec2::new(a.cos(), a.sin());
            }
            dir = dir.normalize();
            let old = pos;
            pos += dir;
            if !inside(pos) {
                break;
            }
            let (new_h, _) = sample(hgt, pos);
            let dh = new_h - height;
            let capacity = (-dh * speed * water * CAPACITY).max(MIN_CAPACITY);
            if sediment > capacity || dh > 0.0 {
                let dep = if dh > 0.0 { dh.min(sediment) } else { (sediment - capacity) * e.deposition };
                sediment -= dep;
                add(hgt, old, dep);
            } else {
                let ero = ((capacity - sediment) * e.erosion).min(-dh);
                add(hgt, old, -ero);
                sediment += ero;
            }
            speed = (speed * speed - dh * GRAVITY).max(0.0).sqrt();
            water *= 1.0 - e.evaporation;
        }
    }
}
