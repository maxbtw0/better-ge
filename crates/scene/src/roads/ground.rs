//! Gelände beim Generieren: quer waagerecht legen, Foliage entfernen, Bodentextur setzen.

use std::collections::HashMap;

use glam::Vec2;

use super::layout::{smooth, Layout, Plan, SIGN};
use super::path::right;
use crate::brush::{variant, RasterMap};
use crate::document::MapDocument;
use crate::planes::PlaneKind;
use crate::terrain_edit::TILE;
use crate::SceneError;

type Result<T> = std::result::Result<T, SceneError>;

/// Nächste Straße zu einem Texel.
#[derive(Clone, Copy)]
struct Hit {
    /// Abstand zur Achse und zum Rand (0 = auf der Straße).
    axis: f32,
    outside: f32,
    height: f32,
    /// Richtung vom Rand weg und der Rand selbst.
    normal: Vec2,
    edge: Vec2,
}

/// Höhen, die „Generieren“ setzen würde, ohne sie zu setzen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroundPreview {
    /// Straßen (Generierungs-Splines), deren Gelände noch nicht angepasst ist.
    pub pending: Vec<crate::NodeId>,
    /// Texel der Heightmap und ihre neue Rohhöhe.
    pub heights: HashMap<usize, u16>,
}

#[derive(Default)]
pub(crate) struct GroundReport {
    pub heights: usize,
    pub foliage: usize,
    pub texture: usize,
    pub notes: Vec<String>,
}

/// Welche Straßen angepasst werden; die übrigen werden nur geschützt.
pub(crate) type Active = [bool];

/// Texel von `m`, deren Rechteck die Punkte samt `margin` umschließt.
fn texels(m: &RasterMap, points: [Vec2; 2], margin: f32) -> impl Iterator<Item = (usize, usize)> {
    let lo = ((points[0].min(points[1]) - margin - m.min) / m.cell - m.offset).floor().max(Vec2::ZERO);
    let hi = ((points[0].max(points[1]) + margin - m.min) / m.cell - m.offset).ceil();
    let end = |v: f32, n: usize| if v < 0.0 { 0 } else { (v as usize + 1).min(n) };
    let (x, y) = (lo.x as usize..end(hi.x, m.width), lo.y as usize..end(hi.y, m.height));
    y.flat_map(move |y| x.clone().map(move |x| (x, y)))
}

/// Texel von `m` auf der Straße und bis `margin` daneben. Der Abstand zählt zum nächsten Punkt des Rands: Quer
/// gemessen sprängen die Werte dort, wo der Rand in einer Ausrundung fast quer zur Straße läuft.
fn cover(p: &Plan, m: &RasterMap, margin: f32) -> HashMap<usize, Hit> {
    let mut out: HashMap<usize, Hit> = HashMap::new();
    let path = &p.path;
    let stations = p.stations(0.0, path.len(), 0.75);
    let points: Vec<(Vec2, Vec2, f32, [f32; 2])> = stations.iter().map(|&s| {
        let (c, d) = path.at(s);
        (c, right(d), p.height(s), [p.reach(s, 0), p.reach(s, 1)])
    }).collect();
    // ---- auf der Straße: Vierecke zwischen zwei Querschnitten
    for w in points.windows(2) {
        let ((c0, n0, h0, r0), (c1, n1, h1, r1)) = (w[0], w[1]);
        for side in 0..2 {
            let sign = SIGN[side];
            let (e0, e1) = (c0 + n0 * sign * r0[side], c1 + n1 * sign * r1[side]);
            let (lo, hi) = (c0.min(c1).min(e0.min(e1)), c0.max(c1).max(e0.max(e1)));
            for (x, y) in texels(m, [lo, hi], 0.0) {
                let q = m.pos(x, y);
                let inside = [[c0, e0, e1], [c0, e1, c1]].iter().any(|t| {
                    let s = [(t[1] - t[0]).perp_dot(q - t[0]), (t[2] - t[1]).perp_dot(q - t[1]), (t[0] - t[2]).perp_dot(q - t[2])];
                    s.iter().all(|v| *v >= -1e-3) || s.iter().all(|v| *v <= 1e-3)
                });
                if !inside {
                    continue;
                }
                let d = c1 - c0;
                let f = ((q - c0).dot(d) / d.length_squared().max(1e-6)).clamp(0.0, 1.0);
                let axis = q.distance(c0 + d * f);
                let hit = Hit { axis, outside: 0.0, height: h0 + (h1 - h0) * f, normal: Vec2::ZERO, edge: q };
                let e = out.entry(y * m.width + x).or_insert(hit);
                if axis < e.axis {
                    *e = hit;
                }
            }
        }
    }
    if margin <= 0.0 {
        return out;
    }
    // ---- daneben: nächster Punkt des Rands
    let mut rim: Vec<((Vec2, f32), (Vec2, f32))> = Vec::new();
    for side in 0..2 {
        let at = |x: &(Vec2, Vec2, f32, [f32; 2])| (x.0 + x.1 * SIGN[side] * x.3[side], x.2);
        rim.extend(points.windows(2).map(|w| (at(&w[0]), at(&w[1]))));
    }
    if !path.closed {
        for (k, x) in [(0, &points[0]), (1, &points[points.len() - 1])] {
            if p.joined[k].is_none() {
                rim.push(((x.0 - x.1 * x.3[0], x.2), (x.0 + x.1 * x.3[1], x.2)));
            }
        }
    }
    let half = path.len() * 0.5;
    let mut beside: HashMap<usize, Hit> = HashMap::new();
    for ((a, ha), (b, hb)) in rim {
        for (x, y) in texels(m, [a, b], margin) {
            let i = y * m.width + x;
            if out.contains_key(&i) {
                continue;
            }
            let (q, d) = (m.pos(x, y), b - a);
            let f = ((q - a).dot(d) / d.length_squared().max(1e-6)).clamp(0.0, 1.0);
            let edge = a + d * f;
            let outside = q.distance(edge);
            if outside > margin || beside.get(&i).is_some_and(|e| e.outside <= outside) {
                continue;
            }
            beside.insert(i, Hit { axis: outside, outside, height: ha + (hb - ha) * f, normal: (q - edge).normalize_or_zero(), edge });
        }
    }
    // Eine einmündende Straße endet in der anderen und wirkt nicht auf deren Gegenseite
    let near = half.min(MOUTH_RANGE);
    beside.retain(|i, _| {
        let q = m.pos(i % m.width, i / m.width);
        p.joined.iter().flatten().all(|(pos, side)| q.distance(*pos) > near || (q - *pos).dot(*side) >= 0.0)
    });
    out.extend(beside);
    out
}

/// Wie [`cover`], aber ohne freie Mittelinseln: Dort hat keine Straße etwas zu ändern.
fn cover_roads(layout: &Layout, index: usize, m: &RasterMap, margin: f32) -> HashMap<usize, Hit> {
    let mut out = cover(&layout.plans[index], m, margin);
    let free: Vec<(Vec2, f32)> = layout.junctions.iter().filter_map(|j| Some((j.pos, j.free_island()?))).collect();
    if !free.is_empty() {
        out.retain(|k, _| free.iter().all(|(c, r)| m.pos(k % m.width, k / m.width).distance(*c) >= *r));
    }
    out
}

/// Kreisverkehre als Scheiben, mit freier Mittelinsel als Ringe. Dazu, wie viel Platz die Böschung hat.
fn discs(layout: &Layout, active: &Active, m: &RasterMap, margin: f32) -> HashMap<usize, (Hit, f32)> {
    let mut out = HashMap::new();
    for j in layout.junctions.iter().filter(|j| j.is_roundabout() && j.arms.iter().any(|a| active[a.road])) {
        let r = j.ring_radius() + j.walk;
        let lo = ((j.pos - r - margin - m.min) / m.cell).floor().max(Vec2::ZERO);
        let hi = ((j.pos + r + margin - m.min) / m.cell).ceil().max(Vec2::ZERO);
        for y in lo.y as usize..=(hi.y as usize).min(m.height - 1) {
            for x in lo.x as usize..=(hi.x as usize).min(m.width - 1) {
                let q = m.pos(x, y) - j.pos;
                let (axis, normal) = (q.length(), q.normalize_or_zero());
                if let Some(inner) = j.free_island().filter(|i| axis < *i) {
                    if inner - axis <= margin {
                        out.insert(y * m.width + x, (Hit { axis, outside: inner - axis, height: j.height, normal: -normal, edge: j.pos + normal * inner }, inner));
                    }
                } else if axis <= r + margin {
                    out.insert(y * m.width + x, (Hit { axis, outside: (axis - r).max(0.0), height: j.height, normal, edge: j.pos + normal * r }, f32::MAX));
                }
            }
        }
    }
    out
}

/// Texelwerte kachelweise schreiben, damit Undo nur berührte Kacheln sichert.
fn by_tile<T>(width: usize, values: HashMap<usize, T>) -> Vec<([usize; 4], Vec<(usize, usize, T)>)> {
    let mut tiles: HashMap<(usize, usize), Vec<(usize, usize, T)>> = HashMap::new();
    for (i, v) in values {
        let (x, y) = (i % width, i / width);
        tiles.entry((x / TILE, y / TILE)).or_default().push((x, y, v));
    }
    let mut out: Vec<_> = tiles.into_iter().map(|((x, y), v)| ([x * TILE, y * TILE, TILE, TILE], v)).collect();
    out.sort_by_key(|t| (t.0[1], t.0[0]));
    out
}

/// Straßen in der Reihenfolge ihres Vorrangs, die wichtigste zuletzt.
fn by_rank(layout: &Layout) -> Vec<usize> {
    let mut order: Vec<usize> = (0..layout.plans.len()).collect();
    order.sort_by_key(|&i| layout.plans[i].road.kind.rank());
    order
}

/// Einmündungen: (einmündende Straße, durchgehende Straße, Mitte).
struct Mouths(Vec<(usize, usize, Vec2)>);

/// So weit um die Mitte gilt der Vorrang der durchgehenden Straße (m).
const MOUTH_RANGE: f32 = 60.0;

impl Mouths {
    fn new(layout: &Layout) -> Mouths {
        let all = layout.junctions.iter().filter(|j| !j.is_joint()).flat_map(|j| {
            let main = |a: usize| j.arms.iter().filter(move |b| b.through && b.road != a).map(move |b| (a, b.road, j.pos));
            j.arms.iter().filter(|a| !a.through).flat_map(move |a| main(a.road)).collect::<Vec<_>>()
        });
        Mouths(all.collect())
    }

    /// Ob Straße `a` bei `q` in Straße `b` einmündet.
    fn yields(&self, a: Option<usize>, b: Option<usize>, q: Vec2) -> bool {
        self.0.iter().any(|m| Some(m.0) == a && Some(m.1) == b && m.2.distance(q) < MOUTH_RANGE)
    }
}

/// Einfluss einer Straße auf einen Texel (`road` leer = Kreisel).
#[derive(Clone, Copy)]
struct Reach {
    road: Option<usize>,
    /// Fertige Straße: gibt Einmündungen nur ihre Höhe vor.
    fixed: bool,
    hit: Hit,
    shoulder: f32,
    slope: f32,
}

/// Übergang von der durchgehenden Straße in die Einmündung (m).
const MOUTH_BLEND: f32 = 5.0;

/// Höhe in einer Einmündung, `outside` m neben der durchgehenden Fahrbahn.
pub(crate) fn mouth_height(main: f32, side: f32, outside: f32) -> f32 {
    main + (side - main) * smooth(outside / MOUTH_BLEND)
}

/// Übergang am Kreiselrand (m).
const RING_SLOPE: f32 = 6.0;

impl MapDocument {
    /// Neue Rohhöhen unter und neben den aktiven Straßen. Hängt nur von den Straßenhöhen und dem Gelände am Fuß der
    /// Böschung ab, nicht vom Gelände dazwischen: Noch einmal ausgeführt kommt dasselbe heraus.
    pub(crate) fn road_heights(&self, layout: &Layout, active: &Active) -> HashMap<usize, u16> {
        let mut out = HashMap::new();
        let (Some(geo), Some((w, h))) = (self.terrain_geo(), self.heightmap().map(|g| (g.width, g.height))) else { return out };
        let Some(terrain) = self.terrain_heights() else { return out };
        let m = RasterMap::heights(geo, w, h);
        // Mindestens eine Texelbreite neben der Straße eben, sonst kippt der Rand
        let least = m.cell * 1.5;
        let mut cells: HashMap<usize, Vec<Reach>> = HashMap::new();
        let mouths = Mouths::new(layout);
        let mut protected: HashMap<usize, (usize, f32)> = HashMap::new();
        for i in by_rank(layout) {
            let p = &layout.plans[i];
            let g = &p.road.ground;
            if active[i] && g.level {
                let (shoulder, slope) = (g.shoulder.clamp(0.0, 50.0).max(least), g.slope.clamp(0.0, 200.0));
                for (k, hit) in cover_roads(layout, i, &m, shoulder + slope) {
                    cells.entry(k).or_default().push(Reach { road: Some(i), fixed: false, hit, shoulder, slope });
                }
            } else {
                let guide = mouths.0.iter().any(|x| x.1 == i && active[x.0]);
                for (k, hit) in cover_roads(layout, i, &m, if guide { MOUTH_BLEND.max(m.cell) } else { m.cell }) {
                    if hit.outside <= m.cell {
                        protected.insert(k, (i, hit.height));
                    }
                    if guide {
                        cells.entry(k).or_default().push(Reach { road: Some(i), fixed: true, hit, shoulder: 0.0, slope: 0.0 });
                    }
                }
            }
        }
        for (k, (hit, room)) in discs(layout, active, &m, 2.0 * m.cell + RING_SLOPE) {
            if hit.outside <= 0.0 {
                protected.remove(&k);
            }
            // In einer freien Mittelinsel endet die Böschung spätestens in der Mitte
            let shoulder = (2.0 * m.cell).min(room);
            let slope = RING_SLOPE.min(room - shoulder);
            if hit.outside > shoulder + slope {
                continue;
            }
            cells.entry(k).or_default().push(Reach { road: None, fixed: false, hit, shoulder, slope });
        }
        // Höhe am Fuß der Böschung; liegt er auf einer anderen Straße, gilt deren Höhe
        let foot = |r: &Reach| {
            let p = r.hit.edge + r.hit.normal * (r.shoulder + r.slope);
            let index = m.texel(p).map(|(x, y)| y * w + x);
            let other = index.and_then(|i| {
                let near = cells.get(&i).and_then(|c| c.iter().filter(|o| !o.fixed && o.hit.outside <= o.shoulder).min_by(|a, b| a.hit.outside.total_cmp(&b.hit.outside)));
                near.map(|o| o.hit.height).or_else(|| protected.get(&i).map(|p| p.1))
            });
            other.or_else(|| terrain.height(p)).unwrap_or(r.hit.height)
        };
        for (&i, reach) in &cells {
            // Auf der Fahrbahn gilt die wichtigste Straße, daneben wird zwischen den Straßen gemittelt
            let q = m.pos(i % w, i / w);
            let mut core = reach.iter().rev().filter(|r| !r.fixed && r.hit.outside <= 0.0);
            let top = core.next().map(|first| core.fold(first, |a, b| if mouths.yields(a.road, b.road, q) { b } else { a }));
            // Fertige Straßen bleiben, wie sie sind, außer in der Fahrbahn der Straße, in die sie einmünden
            if protected.get(&i).is_some_and(|p| !top.is_some_and(|t| mouths.yields(Some(p.0), t.road, q))) {
                continue;
            }
            if reach.iter().all(|r| r.fixed) {
                continue;
            }
            // Eine Einmündung setzt am Rand der durchgehenden Straße auf deren Höhe an, auch wenn die Gefälle hat
            let own = |r: &Reach| {
                let main = reach.iter().filter(|o| mouths.yields(r.road, o.road, q)).min_by(|a, b| a.hit.outside.total_cmp(&b.hit.outside));
                main.map_or(r.hit.height, |o| mouth_height(o.hit.height, r.hit.height, o.hit.outside))
            };
            let height = match top {
                Some(r) => own(r),
                None => {
                    let (mut sum, mut weight) = (0.0, 0.0);
                    for r in reach.iter().filter(|r| !r.fixed) {
                        let height = own(r);
                        let t = smooth((r.hit.outside - r.shoulder) / r.slope.max(0.01));
                        let target = if t > 0.0 { height + (foot(r) - height) * t } else { height };
                        let k = (1.0 - t + 1e-3) / (r.hit.outside + 0.1).powi(2);
                        sum += k * target;
                        weight += k;
                    }
                    sum / weight
                }
            };
            out.insert(i, ((height - geo.origin.y) / geo.height_scale * 65535.0).round().clamp(0.0, 65535.0) as u16);
        }
        out
    }

    /// Straßen, deren Fahrbahn nicht mehr auf dem Gelände liegt, z. B. nach dem Malen von Höhen.
    pub(crate) fn disturbed_roads(&self, layout: &Layout) -> Vec<bool> {
        const TOLERANCE: f32 = 0.12;
        let mut out = vec![false; layout.plans.len()];
        let (Some(geo), Some(grid)) = (self.terrain_geo(), self.heightmap()) else { return out };
        let m = RasterMap::heights(geo, grid.width, grid.height);
        let mouths = Mouths::new(layout);
        let mut owner: HashMap<usize, (Option<usize>, f32)> = HashMap::new();
        for i in by_rank(layout) {
            let own = layout.plans[i].road.ground.level.then_some(i);
            for (k, hit) in cover_roads(layout, i, &m, 0.0) {
                let q = m.pos(k % grid.width, k / grid.width);
                // Einmündungen gleichen sich der durchgehenden Straße an, dort sagt die eigene Höhe nichts
                if hit.outside <= 0.0 && !mouths.0.iter().any(|x| x.0 == i && x.2.distance(q) < MOUTH_RANGE) {
                    owner.insert(k, (own, hit.height));
                }
            }
        }
        for k in discs(layout, &vec![true; layout.plans.len()], &m, 0.0).into_keys() {
            owner.remove(&k);
        }
        for (k, (road, height)) in owner {
            let now = geo.origin.y + f32::from(grid.data[k]) / 65535.0 * geo.height_scale;
            if let Some(i) = road.filter(|_| (now - height).abs() > TOLERANCE) {
                out[i] = true;
            }
        }
        out
    }

    /// Setzt die Höhen; `flat`: Straßen, deren Gelände neu geformt wird, `active`: Foliage und Bodentextur.
    pub(crate) fn shape_ground(&mut self, layout: &Layout, flat: &Active, active: &Active) -> Result<GroundReport> {
        let mut report = GroundReport::default();
        let Some(geo) = self.terrain_geo() else {
            report.notes.push(t!("No terrain: terrain unchanged").into());
            return Ok(report);
        };
        let ranges = active;
        let active = |i: usize| ranges[i];
        let order = by_rank(layout);

        // ---- Höhen
        if (0..layout.plans.len()).any(|i| flat[i] && layout.plans[i].road.ground.level) {
            let values = self.road_heights(layout, flat);
            let w = self.heightmap().map_or(1, |g| g.width);
            for (rect, texels) in by_tile(w, values) {
                report.heights += self.edit_heights(t!("Terrain along road"), rect, |g, _| {
                    for (x, y, v) in texels {
                        g.data[y * g.width + x] = v;
                    }
                })?;
            }
        }

        // ---- Foliage
        let foliage: Vec<_> = self.plane_defs().into_iter().filter(|d| d.kind == PlaneKind::Foliage).collect();
        if (0..layout.plans.len()).any(|i| active(i) && layout.plans[i].road.ground.clear_foliage) && !foliage.is_empty() {
            self.load_planes(&foliage.iter().map(|d| d.file_id).collect::<Vec<_>>())?;
            for def in &foliage {
                let (w, h) = self.plane(def.file_id).map(|p| (p.width(), p.height())).expect("geladen");
                let m = RasterMap::texels(geo, w, h);
                let mut texels: HashMap<usize, ()> = HashMap::new();
                for (i, p) in layout.plans.iter().enumerate().filter(|(i, p)| active(*i) && p.road.ground.clear_foliage) {
                    let margin = p.road.ground.foliage_margin.clamp(0.0, 50.0) + m.cell * 0.5;
                    texels.extend(cover_roads(layout, i, &m, margin).into_keys().map(|k| (k, ())));
                }
                texels.extend(discs(layout, ranges, &m, 0.5).into_keys().map(|k| (k, ())));
                let bits = def.num_channels.max(1);
                for (rect, texels) in by_tile(w, texels) {
                    report.foliage += self.edit_plane(def.file_id, t!("Remove foliage"), rect, |img, _| {
                        for (x, y, ()) in texels {
                            img.set_bits(x, y, 0, bits, 0);
                        }
                    })?;
                }
            }
        }

        // ---- Bodentextur
        if (0..layout.plans.len()).any(|i| active(i) && !layout.plans[i].road.ground.texture.is_empty()) {
            let size = self.terrain_weights().map(|p| (p.width, p.height));
            let (Some((w, h)), Some(layers)) = (size, self.terrain_layers()) else {
                report.notes.push(t!("Ground textures are not loaded yet: ground unchanged").into());
                return Ok(report);
            };
            let m = RasterMap::texels(geo, w, h);
            let mut texels: HashMap<usize, u8> = HashMap::new();
            for &i in &order {
                let p = &layout.plans[i];
                let name = &p.road.ground.texture;
                if !active(i) || name.is_empty() {
                    continue;
                }
                let names = layers.combined.iter().find(|c| &c.name == name).map_or_else(|| vec![name.clone()], |c| c.layers.clone());
                let ids: Vec<usize> = names.iter().filter_map(|n| layers.index_of(n)).filter(|&l| l < 255).collect();
                if ids.is_empty() {
                    report.notes.push(t!("Ground texture “{name}” does not exist in this map"));
                    continue;
                }
                let seed = ids[0] as u32 * 7919 + 17;
                let hits = cover_roads(layout, i, &m, p.road.ground.texture_margin.clamp(0.0, 50.0));
                texels.extend(hits.into_keys().map(|k| (k, ids[variant(m.pos(k % w, k / w), ids.len(), seed)] as u8)));
            }
            for (rect, texels) in by_tile(w, texels) {
                report.texture += self.edit_weights(t!("Ground below road"), rect, |pw, _| {
                    for (x, y, layer) in texels {
                        let i = y * pw.width + x;
                        pw.indices[i] = [layer, 0, 0, 0];
                        pw.weights[i] = [255, 0, 0, 0];
                    }
                })?;
            }
        }
        report.notes.sort();
        report.notes.dedup();
        Ok(report)
    }
}
