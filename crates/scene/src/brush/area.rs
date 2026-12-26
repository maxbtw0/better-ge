//! Gelände, Bodentexturen und Data Planes in einem Streifen entlang von Splines oder auf der ganzen Karte bearbeiten.
//!
//! Jeder Texel wird genau einmal betrachtet und dem nächsten Punkt der Splines zugeordnet. Deshalb gibt es in engen
//! Kurven weder Löcher noch doppelt bearbeitete Stellen, anders als bei Pinselabdrücken quer zur Spline.

use std::collections::HashMap;

use glam::{Vec2, Vec3};
use rayon::prelude::*;

use super::{hash01, paint_weights, NoiseParams, PaintFilter, PaintOp, PlaneCondition, PlanePaint, RasterMap, ReplaceLimit};
use crate::document::MapDocument;
use crate::spline::Curve;
use crate::terrain_edit::{tiles, TILE};
use crate::SceneError;

type Result<T> = std::result::Result<T, SceneError>;

/// Rechts der Laufrichtung `d` (x/z, Y zeigt nach oben).
fn right(d: Vec2) -> Vec2 {
    Vec2::new(-d.y, d.x)
}

fn xz(p: Vec3) -> Vec2 {
    Vec2::new(p.x, p.z)
}

// ------------------------------------------------------------------ Splines als Strecken

/// Kurve in Strecken von höchstens `step` Metern, alle Knoten sind enthalten.
fn polyline(curve: &Curve, step: f32) -> Vec<Vec3> {
    let mut out: Vec<Vec3> = Vec::new();
    for seg in 0..curve.segments() {
        let length: f32 = (0..8).map(|k| curve.eval(seg, k as f32 / 8.0).distance(curve.eval(seg, (k + 1) as f32 / 8.0))).sum();
        let n = ((length / step).ceil() as usize).clamp(1, 20_000);
        out.extend((0..n).map(|k| curve.eval(seg, k as f32 / n as f32)));
    }
    if let Some(last) = curve.segments().checked_sub(1) {
        out.push(curve.eval(last, 1.0));
    }
    // Senkrechte Stücke haben von oben gesehen keine Richtung
    out.dedup_by(|b, a| xz(*a).distance_squared(xz(*b)) < 1e-8);
    out
}

#[derive(Clone, Copy, Debug)]
struct Segment {
    a: Vec3,
    b: Vec3,
    /// Tangente an beiden Enden, gemittelt mit der Nachbarstrecke.
    ta: Vec2,
    tb: Vec2,
    path: u32,
    /// Weg bis `a`.
    s: f32,
    length: f32,
    /// Offenes Ende der Spline bei `a` bzw. `b`.
    open: (bool, bool),
}

/// Lage eines Punkts zur nächsten Spline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Near {
    pub distance: f32,
    /// Rechts der Laufrichtung.
    pub right: bool,
    /// Höhe der Spline am nächsten Punkt.
    pub height: f32,
    /// Weg über ein offenes Ende hinaus (0 = neben der Spline).
    pub beyond: f32,
    path: u32,
    s: f32,
}

/// Splines, von oben gesehen.
#[derive(Clone, Debug, Default)]
pub struct Strip {
    segments: Vec<Segment>,
    /// Länge je Spline, geschlossen oder nicht.
    paths: Vec<(f32, bool)>,
}

impl Strip {
    pub fn new(curves: &[Curve], step: f32) -> Strip {
        let mut out = Strip::default();
        for curve in curves {
            out.push(&polyline(curve, step), curve.is_closed());
        }
        out
    }

    fn push(&mut self, points: &[Vec3], closed: bool) {
        let n = points.len().saturating_sub(1);
        if n == 0 {
            return;
        }
        let path = self.paths.len() as u32;
        let dir = |i: usize| (xz(points[i + 1]) - xz(points[i])).normalize_or_zero();
        let joint = |a: usize, b: usize| (dir(a) + dir(b)).try_normalize().unwrap_or(dir(b));
        let mut s = 0.0;
        for i in 0..n {
            let ta = if i > 0 { joint(i - 1, i) } else if closed { joint(n - 1, 0) } else { dir(0) };
            let tb = if i + 1 < n { joint(i, i + 1) } else if closed { joint(n - 1, 0) } else { dir(i) };
            let length = xz(points[i]).distance(xz(points[i + 1]));
            self.segments.push(Segment { a: points[i], b: points[i + 1], ta, tb, path, s, length, open: (!closed && i == 0, !closed && i + 1 == n) });
            s += length;
        }
        self.paths.push((s, closed));
    }

    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    /// Nächster Punkt unter den Strecken `list`.
    fn nearest(&self, q: Vec2, list: &[u32]) -> Option<Near> {
        let mut best: Option<(f32, usize, f32)> = None;
        for &i in list {
            let (f, d) = self.segments[i as usize].project(q);
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, i as usize, f));
            }
        }
        let (d2, i, f) = best?;
        let g = &self.segments[i];
        let (a, b) = (xz(g.a), xz(g.b));
        let k = f.clamp(0.0, 1.0);
        let tangent = if f <= 0.0 { g.ta } else if f >= 1.0 { g.tb } else { b - a };
        let beyond = if f < 0.0 && g.open.0 { -f * g.length } else if f > 1.0 && g.open.1 { (f - 1.0) * g.length } else { 0.0 };
        Some(Near {
            distance: d2.sqrt(),
            right: right(tangent).dot(q - a.lerp(b, k)) >= 0.0,
            height: g.a.y + (g.b.y - g.a.y) * k,
            beyond,
            path: g.path,
            s: g.s + g.length * k,
        })
    }

    /// Höhe für `q`. Liegt ein anderer Teil der Spline (oder eine andere Spline) fast gleich nah, wird gemittelt:
    /// Sonst entstünde innen in Kehren eine Stufe, wo der nächste Punkt umspringt.
    fn blended_height(&self, q: Vec2, near: &Near, list: &[u32]) -> f32 {
        /// Gemittelt wird, was höchstens um diesen Anteil weiter weg ist als der nächste Punkt.
        const REACH: f32 = 1.0;
        /// Gewicht einer geraden Strecke im Abstand 1 mit der Rampe unten.
        const STRAIGHT: f32 = 2.147;
        let d = near.distance;
        if d < 1e-3 {
            return near.height;
        }
        let (mut sum, mut weight) = (near.height * STRAIGHT * d, STRAIGHT * d);
        let (total, closed) = self.paths[near.path as usize];
        for &i in list {
            let g = &self.segments[i as usize];
            let (f, d2) = g.project(q);
            let w = 1.0 - (d2.sqrt() - d) / (REACH * d);
            if w <= 0.0 {
                continue;
            }
            let k = f.clamp(0.0, 1.0);
            let other = if g.path == near.path {
                // Die nähere Umgebung des nächsten Punkts gehört zum selben Abschnitt
                let along = (g.s + g.length * k - near.s).abs();
                let along = if closed { along.min(total - along) } else { along };
                (along / d - 1.75).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let w = w * other * g.length;
            sum += w * (g.a.y + (g.b.y - g.a.y) * k);
            weight += w;
        }
        sum / weight
    }

    /// Strecken je Kachel von `m`, die ihr näher als `radius` kommen können.
    fn by_tile(&self, m: &RasterMap, radius: f32) -> Vec<([usize; 4], Vec<u32>)> {
        let mut found: HashMap<(usize, usize), Vec<u32>> = HashMap::new();
        for (i, g) in self.segments.iter().enumerate() {
            let (a, b) = (xz(g.a), xz(g.b));
            let lo = ((a.min(b) - radius - m.min) / m.cell - m.offset).floor();
            let hi = ((a.max(b) + radius - m.min) / m.cell - m.offset).ceil();
            if hi.x < 0.0 || hi.y < 0.0 || lo.x >= m.width as f32 || lo.y >= m.height as f32 {
                continue;
            }
            let (x0, y0) = (lo.x.max(0.0) as usize, lo.y.max(0.0) as usize);
            let (x1, y1) = ((hi.x as usize).min(m.width - 1), (hi.y as usize).min(m.height - 1));
            for ty in y0 / TILE..=y1 / TILE {
                for tx in x0 / TILE..=x1 / TILE {
                    found.entry((ty, tx)).or_default().push(i as u32);
                }
            }
        }
        let mut out: Vec<_> = found.into_iter().collect();
        out.sort_unstable_by_key(|t| t.0);
        let rect = |(ty, tx): (usize, usize)| [tx * TILE, ty * TILE, TILE.min(m.width - tx * TILE), TILE.min(m.height - ty * TILE)];
        out.into_iter().map(|(t, list)| (rect(t), list)).collect()
    }
}

impl Segment {
    /// Lage auf der Strecke (ohne Grenze) und Abstand zum Quadrat.
    fn project(&self, q: Vec2) -> (f32, f32) {
        let (a, d) = (xz(self.a), xz(self.b) - xz(self.a));
        let f = (q - a).dot(d) / d.length_squared();
        (f, q.distance_squared(a + d * f.clamp(0.0, 1.0)))
    }
}

/// Schrittweite der Strecken für ein Raster.
fn step(m: &RasterMap) -> f32 {
    (m.cell * 0.5).clamp(0.25, 1.0)
}

// ------------------------------------------------------------------ Gelände

/// Gelände auf die Höhe der Spline bringen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainStrip {
    /// Breite, die ganz auf Splinehöhe liegt.
    pub width: f32,
    /// Weicher Übergang zum vorhandenen Gelände auf jeder Seite.
    pub falloff: f32,
    /// Gelände relativ zur Spline.
    pub offset: f32,
    pub limit: ReplaceLimit,
}

impl MapDocument {
    /// Gelände entlang der Splines formen, auch über offene Enden hinaus weich. Rückgabe: geänderte Texel.
    pub fn shape_terrain_along(&mut self, curves: &[Curve], shape: &TerrainStrip) -> Result<usize> {
        let (geo, m) = self.need_geo()?;
        let strip = Strip::new(curves, step(&m));
        // Schmaler als die Diagonale eines Texels träfe der Streifen stellenweise keinen
        let half = (shape.width * 0.5).max(m.cell * 0.7072);
        let falloff = shape.falloff.max(0.0);
        let radius = half + falloff;
        let per_m = 65535.0 / geo.height_scale;
        let targets: Vec<_> = strip
            .by_tile(&m, radius)
            .into_par_iter()
            .map(|(rect, list)| {
                let [x0, y0, w, h] = rect;
                let hit = |i: usize| {
                    let (x, y) = (x0 + i % w, y0 + i / w);
                    let q = m.pos(x, y);
                    let near = strip.nearest(q, &list).filter(|n| n.distance <= radius)?;
                    let t = ((near.distance - half) / falloff.max(1e-6)).clamp(0.0, 1.0);
                    let keep = t * t * (3.0 - 2.0 * t);
                    (keep < 1.0).then(|| (x, y, strip.blended_height(q, &near, &list), keep))
                };
                (rect, (0..w * h).filter_map(hit).collect::<Vec<_>>())
            })
            .collect();
        self.with_stroke(t!("Terrain along spline"), |map| {
            targets.into_iter().filter(|t| !t.1.is_empty()).try_fold(0, |sum, (rect, texels)| {
                let changed = map.edit_heights(t!("Terrain along spline"), rect, |g, _| {
                    for (x, y, height, keep) in texels {
                        let v = &mut g.data[y * g.width + x];
                        let old = f32::from(*v);
                        let new = (height + shape.offset - geo.origin.y) * per_m;
                        let new = new + (old - new) * keep;
                        let new = match shape.limit {
                            ReplaceLimit::None => new,
                            ReplaceLimit::OnlyRaise => new.max(old),
                            ReplaceLimit::OnlyLower => new.min(old),
                        };
                        *v = new.round().clamp(0.0, 65535.0) as u16;
                    }
                })?;
                Ok(sum + changed)
            })
        })
    }
}

// ------------------------------------------------------------------ Malen

/// Seite des Streifens in Laufrichtung.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Both,
    Left,
    Right,
}

/// Streifen neben den Splines von `inner` bis `outer` Meter Abstand. Offene Enden sind gerade abgeschnitten.
#[derive(Clone, Debug)]
pub struct Band {
    pub curves: Vec<Curve>,
    pub inner: f32,
    pub outer: f32,
    pub side: Side,
    /// Ränder um bis zu so viele Meter unregelmäßig verschieben.
    pub fray: f32,
}

/// Welche Texel gemalt werden.
#[derive(Clone, Debug)]
pub struct PaintArea {
    /// `None` = ganze Karte.
    pub band: Option<Band>,
    /// Alle müssen gelten.
    pub only_on: Vec<PlaneCondition>,
    /// Keine darf gelten.
    pub not_on: Vec<PlaneCondition>,
    /// Anteil der Fläche: Jeder Fleck hat eine Zufallszahl in [0, 1) und wird gemalt, wenn sie in `share` liegt.
    /// Aneinandergrenzende Bereiche mit gleichem `seed` ergeben so eine Mischung ohne Überdeckung.
    pub share: (f32, f32),
    /// Größe der Flecken in Metern (0 = einzelne Texel).
    pub patch: f32,
    pub seed: u32,
}

impl Default for PaintArea {
    fn default() -> Self {
        PaintArea { band: None, only_on: Vec::new(), not_on: Vec::new(), share: (0.0, 1.0), patch: 0.0, seed: 0 }
    }
}

/// Zufallszahl des Flecks an `p`: unregelmäßige Zellen von etwa `size` Metern.
fn patch_value(p: Vec2, size: f32, seed: u32) -> f32 {
    let q = p / size;
    let cell = q.floor();
    let (mut best, mut value) = (f32::INFINITY, 0.0);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let c = (cell.x as i64 + dx, cell.y as i64 + dy);
            let jitter = Vec2::new(hash01(c.0, c.1, seed ^ 0x51ed), hash01(c.0, c.1, seed ^ 0xa3c7));
            let d = q.distance_squared(Vec2::new(c.0 as f32, c.1 as f32) + jitter);
            if d < best {
                (best, value) = (d, hash01(c.0, c.1, seed));
            }
        }
    }
    value
}

impl Band {
    fn contains(&self, near: &Near, q: Vec2, cell: f32) -> bool {
        // Ein Texel breit ist der Streifen mindestens, sonst reißt er ab
        let outer = if self.inner <= 0.0 { self.outer.max(cell * 0.5001) } else { self.outer.max(self.inner + cell) };
        let shift = if self.fray > 0.0 {
            let noise = NoiseParams { seed: 0x6672, persistence: 0.5, frequency: 1.0 / (self.fray * 2.0).max(cell * 2.0), octaves: 2 };
            (noise.sample(q) - 0.5) * 2.0 * self.fray
        } else {
            0.0
        };
        let d = near.distance + shift;
        let side = match self.side {
            Side::Both => true,
            Side::Right => near.right,
            Side::Left => !near.right,
        };
        side && near.beyond <= 1e-3 && d < outer && (self.inner <= 0.0 || d >= self.inner)
    }
}

type Texels = Vec<(usize, usize, Vec2)>;

impl MapDocument {
    /// Führt `edit` für jede Kachel von `m` mit den Texeln der Fläche aus.
    fn paint_area(&mut self, m: &RasterMap, area: &PaintArea, filter: &PaintFilter, label: &str, edit: impl Fn(&mut MapDocument, [usize; 4], Texels) -> Result<usize>) -> Result<usize> {
        for c in area.only_on.iter().chain(&area.not_on) {
            self.load_plane(c.file_id)?;
        }
        let strip = area.band.as_ref().map(|b| Strip::new(&b.curves, step(m)));
        let jobs: Vec<([usize; 4], Vec<u32>)> = match (&strip, &area.band) {
            (Some(s), Some(b)) => s.by_tile(m, b.outer.max(b.inner + m.cell) + b.fray),
            _ => tiles([0, 0, m.width, m.height], m.width, m.height).map(|(_, rect)| (rect, Vec::new())).collect(),
        };
        let whole = area.share.0 <= 0.0 && area.share.1 >= 1.0;
        self.with_stroke(label, |map| {
            let mut changed = 0;
            for batch in jobs.chunks(256) {
                let geo = map.terrain_geo().ok_or_else(|| SceneError::Invalid(t!("no terrain").into()))?;
                let conditions: Vec<_> = area.only_on.iter().map(|c| (c, true)).chain(area.not_on.iter().map(|c| (c, false))).map(|(c, want)| {
                    let img = map.plane(c.file_id).expect("geladen");
                    (c, want, img, RasterMap::texels(geo, img.width(), img.height()))
                }).collect();
                let allowed = |q: Vec2| conditions.iter().all(|(c, want, img, raster)| {
                    let v = raster.texel(q).map(|(x, y)| img.get(x, y));
                    v.is_some_and(|v| (!c.nonzero || v != 0) && c.bits.iter().all(|b| b.test(v))) == *want
                });
                let hits: Vec<Texels> = batch.par_iter().map(|([x0, y0, w, h], list)| {
                    let hit = |i: usize| {
                        let (x, y) = (x0 + i % w, y0 + i / w);
                        let q = m.pos(x, y);
                        if let (Some(strip), Some(band)) = (&strip, &area.band) {
                            if !band.contains(&strip.nearest(q, list)?, q, m.cell) {
                                return None;
                            }
                        }
                        if !whole {
                            let v = if area.patch > m.cell { patch_value(q, area.patch, area.seed) } else { hash01(x as i64, y as i64, area.seed) };
                            if v < area.share.0 || v >= area.share.1 {
                                return None;
                            }
                        }
                        allowed(q).then_some((x, y, q))
                    };
                    (0..w * h).filter_map(hit).collect()
                }).collect();
                for ((rect, _), mut texels) in batch.iter().zip(hits) {
                    if texels.is_empty() {
                        continue;
                    }
                    if let Some(mask) = map.filter_mask(filter, m, *rect)? {
                        texels.retain(|&(x, y, _)| mask[(y - rect[1]) * rect[2] + x - rect[0]]);
                    }
                    changed += edit(map, *rect, texels)?;
                }
            }
            Ok(changed)
        })
    }

    /// Bodentextur auf der Fläche malen oder entfernen, siehe [`Self::brush_texture`].
    pub fn paint_texture_area(&mut self, area: &PaintArea, layers: &[usize], op: PaintOp, filter: &PaintFilter) -> Result<usize> {
        if layers.is_empty() {
            return Ok(0);
        }
        let geo = self.terrain_geo().ok_or_else(|| SceneError::Invalid(t!("no terrain").into()))?;
        let p = self.terrain_weights().ok_or_else(|| SceneError::Invalid(t!("texture weights not loaded yet").into()))?;
        let m = RasterMap::texels(geo, p.width, p.height);
        self.paint_area(&m, area, filter, t!("Paint texture"), |map, rect, texels| {
            map.edit_weights(t!("Paint texture"), rect, |pw, _| paint_weights(pw, layers, op, texels.into_iter()))
        })
    }

    /// Data Plane auf der Fläche malen, siehe [`Self::brush_plane`].
    pub fn paint_plane_area(&mut self, area: &PaintArea, paint: &PlanePaint, op: PaintOp, filter: &PaintFilter) -> Result<usize> {
        self.load_plane(paint.file_id)?;
        let geo = self.terrain_geo().ok_or_else(|| SceneError::Invalid(t!("no terrain").into()))?;
        let img = self.plane(paint.file_id).expect("geladen");
        let m = RasterMap::texels(geo, img.width(), img.height());
        let label = if op == PaintOp::Add { t!("Paint") } else { t!("Remove") };
        self.paint_area(&m, area, filter, label, |map, rect, texels| {
            map.edit_plane(paint.file_id, label, rect, |img, _| paint.apply(img, op, texels.into_iter().map(|(x, y, _)| (x, y))))
        })
    }
}

// ------------------------------------------------------------------ Parallele Spline

/// Strecken in einem groben Gitter, für Abstandsprüfungen bis `cell` Meter.
struct Grid<'a> {
    strip: &'a Strip,
    cell: f32,
    cells: HashMap<(i32, i32), Vec<u32>>,
}

impl<'a> Grid<'a> {
    fn new(strip: &'a Strip, cell: f32) -> Grid<'a> {
        let mut cells: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for (i, g) in strip.segments.iter().enumerate() {
            let (lo, hi) = (xz(g.a).min(xz(g.b)) / cell, xz(g.a).max(xz(g.b)) / cell);
            for y in lo.y.floor() as i32..=hi.y.floor() as i32 {
                for x in lo.x.floor() as i32..=hi.x.floor() as i32 {
                    cells.entry((x, y)).or_default().push(i as u32);
                }
            }
        }
        Grid { strip, cell, cells }
    }

    /// Ob eine Strecke näher als `limit` (höchstens `cell`) liegt.
    fn closer(&self, q: Vec2, limit: f32) -> bool {
        let c = (q / self.cell).floor().as_ivec2();
        (-1..=1).any(|dy| {
            (-1..=1).any(|dx| {
                let list = self.cells.get(&(c.x + dx, c.y + dy));
                list.is_some_and(|l| l.iter().any(|&i| self.strip.segments[i as usize].project(q).1 < limit * limit))
            })
        })
    }
}

/// Schnittpunkt der Geraden durch `a` (Richtung `da`) und `b` (Richtung `db`).
fn meet(a: Vec2, da: Vec2, b: Vec2, db: Vec2) -> Option<Vec2> {
    let den = da.perp_dot(db);
    (den.abs() > 1e-3).then(|| a + da * ((b - a).perp_dot(db) / den))
}

/// Punkte ohne überflüssige auf geraden Stücken (Ramer-Douglas-Peucker).
fn simplify(p: &[Vec3], eps: f32) -> Vec<Vec3> {
    let mut keep = vec![false; p.len()];
    let mut stack = vec![(0, p.len() - 1)];
    (keep[0], keep[p.len() - 1]) = (true, true);
    while let Some((a, b)) = stack.pop() {
        let d = p[b] - p[a];
        let off = |q: Vec3| {
            let f = if d.length_squared() > 0.0 { ((q - p[a]).dot(d) / d.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
            q.distance(p[a] + d * f)
        };
        if let Some((i, e)) = (a + 1..b).map(|i| (i, off(p[i]))).max_by(|x, y| x.1.total_cmp(&y.1)) {
            if e > eps {
                keep[i] = true;
                stack.extend([(a, i), (i, b)]);
            }
        }
    }
    p.iter().zip(keep).filter(|x| x.1).map(|x| *x.0).collect()
}

/// Gleichmäßig verteilte Punkte im Abstand von etwa `spacing` auf dem Linienzug (ein Ring wiederholt den Anfang nicht).
fn resample(p: &[Vec3], ring: bool, spacing: f32) -> Vec<Vec3> {
    let length: f32 = p.windows(2).map(|w| w[0].distance(w[1])).sum();
    let parts = ((length / spacing).round() as usize).max(if ring { 4 } else { 1 });
    let (mut out, mut i, mut walked) = (Vec::with_capacity(parts + 1), 0, 0.0);
    for k in 0..if ring { parts } else { parts + 1 } {
        let at = length * k as f32 / parts as f32;
        while i + 2 < p.len() && walked + p[i].distance(p[i + 1]) < at {
            walked += p[i].distance(p[i + 1]);
            i += 1;
        }
        let l = p[i].distance(p[i + 1]);
        out.push(p[i].lerp(p[i + 1], if l > 0.0 { ((at - walked) / l).clamp(0.0, 1.0) } else { 0.0 }));
    }
    out
}

/// Punkte einer Spline neben `curve`, `offset` Meter rechts (negativ: links) der Laufrichtung, mit der Höhe von
/// `curve`. Schleifen, die innen in zu engen Kurven entstünden, sind herausgeschnitten; dabei kann die Linie in
/// mehrere Teile zerfallen. Runde Splines bekommen alle `spacing` Meter einen Punkt, gerade behalten ihre Ecken.
/// Rückgabe je Teil: Punkte und ob er geschlossen ist, der längste zuerst.
pub fn parallel(curve: &Curve, offset: f32, spacing: f32) -> Vec<(Vec<Vec3>, bool)> {
    let r = offset.abs();
    let linear = curve.is_linear();
    let closed = curve.is_closed();
    let total = curve.length();
    if r < 1e-4 || total <= 0.0 {
        return vec![(curve.edit_points(), closed)];
    }
    let h = (r / 8.0).clamp(0.05, 0.25).max(total / 200_000.0);
    let source = polyline(curve, h);
    let mut strip = Strip::default();
    strip.push(&source, closed);
    if strip.is_empty() {
        return Vec::new();
    }
    // ---- alle Punkte seitlich verschieben, außen an Ecken bis zur Spitze verlängern
    let mut raw: Vec<Vec3> = Vec::new();
    let shifted = |p: Vec3, d: Vec2| {
        let q = xz(p) + right(d) * offset;
        Vec3::new(q.x, p.y, q.y)
    };
    let n = strip.segments.len();
    let dir = |g: &Segment| (xz(g.b) - xz(g.a)) / g.length;
    for (i, g) in strip.segments.iter().enumerate() {
        let d = dir(g);
        let before = if i > 0 { Some(i - 1) } else { closed.then_some(n - 1) }.map(|k| dir(&strip.segments[k]));
        if linear {
            if let Some(b) = before.filter(|b| b.perp_dot(d) * offset < -1e-4 && b.dot(d) > -0.875) {
                let q = xz(g.a) + (right(b) + right(d)) / (1.0 + b.dot(d)) * offset;
                raw.push(Vec3::new(q.x, g.a.y, q.y));
            }
            raw.extend([shifted(g.a, d), shifted(g.b, d)]);
        } else {
            raw.push(shifted(g.a, g.ta));
            if i + 1 == n && !closed {
                raw.push(shifted(g.b, g.tb));
            }
        }
    }
    raw.dedup_by(|b, a| a.distance_squared(*b) < 1e-8);
    // ---- was näher an der Spline liegt als der Abstand, gehört zu einer Schleife
    let grid = Grid::new(&strip, r);
    let keep: Vec<bool> = raw.par_iter().map(|&p| !grid.closer(xz(p), r - (r * 0.005).clamp(0.002, 0.02))).collect();
    let mut runs: Vec<Vec<Vec3>> = Vec::new();
    let mut open_run = false;
    for (p, k) in raw.iter().zip(&keep) {
        match (k, open_run) {
            (true, true) => runs.last_mut().expect("offen").push(*p),
            (true, false) => runs.push(vec![*p]),
            _ => {}
        }
        open_run = *k;
    }
    if closed && runs.len() > 1 && keep[0] && *keep.last().expect("nicht leer") {
        let first = runs.remove(0);
        runs.last_mut().expect("mindestens einer").extend(first);
    }
    runs.retain(|r| r.len() > 1);
    // ---- Stücke dort verbinden, wo die Schleifen herausgefallen sind
    let near = 4.0 * h + r * 0.1;
    let uncut = keep.iter().all(|k| *k);
    let length = |p: &[Vec3]| p.windows(2).map(|w| w[0].distance(w[1])).sum::<f32>();
    let gap = |a: &[Vec3], b: &[Vec3]| xz(a[a.len() - 1]).distance(xz(b[0]));
    // Ecke zwischen dem Ende von `a` und dem Anfang von `b`
    let corner = |a: &[Vec3], b: &[Vec3]| {
        let (p, q) = (a[a.len() - 1], b[0]);
        let c = meet(xz(p), xz(p) - xz(a[a.len() - 2]), xz(q), xz(b[1]) - xz(q))?;
        (c.distance(xz(p)) < near && c.distance(xz(q)) < near).then(|| Vec3::new(c.x, (p.y + q.y) * 0.5, c.y))
    };
    let mut parts: Vec<(Vec<Vec3>, bool)> = Vec::new();
    while !runs.is_empty() {
        let mut line = runs.remove(0);
        let mut ring = uncut && closed;
        while !uncut {
            let own = if length(&line) > near * 3.0 { gap(&line, &line) } else { f32::INFINITY };
            let next = (0..runs.len()).map(|i| (i, gap(&line, &runs[i]))).min_by(|a, b| a.1.total_cmp(&b.1));
            match next {
                Some((i, g)) if g < near && g < own => {
                    let r = runs.remove(i);
                    line.extend(corner(&line, &r));
                    line.extend(r);
                }
                _ => {
                    ring = own < near;
                    if ring {
                        line.extend(corner(&line, &line));
                    }
                    break;
                }
            }
        }
        if ring {
            line.push(line[0]);
        }
        let points = if linear {
            let mut p = simplify(&line, 1e-3);
            if ring {
                p.pop();
                // Der Anfang kann mitten auf einer geraden Strecke liegen
                if p.len() > 3 {
                    let (a, b, c) = (p[p.len() - 1], p[0], p[1]);
                    if (b - a).cross(c - b).length() < 1e-3 * a.distance(c).max(1e-3) {
                        p.remove(0);
                    }
                }
            }
            p
        } else {
            resample(&line, ring, spacing.max(0.1))
        };
        if points.len() >= if ring { 3 } else { 2 } {
            parts.push((points, ring));
        }
    }
    parts.sort_by(|a, b| length(&b.0).total_cmp(&length(&a.0)));
    parts
}

#[cfg(test)]
mod tests;
