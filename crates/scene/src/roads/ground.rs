//! Gelände beim Generieren: quer waagerecht legen, Foliage entfernen, Bodentextur setzen.

use std::collections::HashMap;

use glam::Vec2;

use super::layout::{smooth, Layout, Plan};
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
}

#[derive(Default)]
pub(crate) struct GroundReport {
    pub heights: usize,
    pub foliage: usize,
    pub texture: usize,
    pub notes: Vec<String>,
}

/// Bereiche je Straße, die angepasst werden (Bogenlängen); leer = Straße nur schützen.
pub(crate) type Ranges = Vec<Vec<(f32, f32)>>;

/// Texel von `m` bis `margin` neben der Straße.
fn cover(p: &Plan, m: &RasterMap, ranges: &[(f32, f32)], margin: f32) -> HashMap<usize, Hit> {
    let mut out: HashMap<usize, Hit> = HashMap::new();
    let reach: Vec<[f32; 2]> = p.path.s.iter().map(|&s| [p.reach(s, 0), p.reach(s, 1)]).collect();
    for i in 0..p.path.p.len() - 1 {
        let (s0, s1) = (p.path.s[i], p.path.s[i + 1]);
        if !ranges.iter().any(|r| s1 >= r.0 && s0 <= r.1) {
            continue;
        }
        let (a, d) = (p.path.p[i], p.path.p[i + 1] - p.path.p[i]);
        let r = reach[i][0].max(reach[i][1]).max(reach[i + 1][0]).max(reach[i + 1][1]) + margin;
        let lo = ((a.min(a + d) - r - m.min) / m.cell - m.offset).floor().max(Vec2::ZERO);
        let hi = ((a.max(a + d) + r - m.min) / m.cell - m.offset).ceil();
        if hi.x < 0.0 || hi.y < 0.0 {
            continue;
        }
        let side = right(d);
        for y in lo.y as usize..=(hi.y as usize).min(m.height - 1) {
            for x in lo.x as usize..=(hi.x as usize).min(m.width - 1) {
                let q = m.pos(x, y) - a;
                let f = (q.dot(d) / d.length_squared()).clamp(0.0, 1.0);
                let axis = q.distance(d * f);
                let k = (q.dot(side) > 0.0) as usize;
                let outside = (axis - (reach[i][k] + (reach[i + 1][k] - reach[i][k]) * f)).max(0.0);
                if outside > margin {
                    continue;
                }
                let hit = Hit { axis, outside, height: p.h[i] + (p.h[i + 1] - p.h[i]) * f };
                let e = out.entry(y * m.width + x).or_insert(hit);
                if axis < e.axis {
                    *e = hit;
                }
            }
        }
    }
    out
}

/// Kreisverkehre als Scheiben.
fn discs(layout: &Layout, ranges: &Ranges, m: &RasterMap, margin: f32) -> HashMap<usize, Hit> {
    let mut out = HashMap::new();
    for j in layout.junctions.iter().filter(|j| j.is_roundabout() && j.arms.iter().any(|a| !ranges[a.road].is_empty())) {
        let r = j.ring_radius();
        let lo = ((j.pos - r - margin - m.min) / m.cell).floor().max(Vec2::ZERO);
        let hi = ((j.pos + r + margin - m.min) / m.cell).ceil().max(Vec2::ZERO);
        for y in lo.y as usize..=(hi.y as usize).min(m.height - 1) {
            for x in lo.x as usize..=(hi.x as usize).min(m.width - 1) {
                let axis = m.pos(x, y).distance(j.pos);
                if axis <= r + margin {
                    out.insert(y * m.width + x, Hit { axis, outside: (axis - r).max(0.0), height: j.height });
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

impl MapDocument {
    pub(crate) fn shape_ground(&mut self, layout: &Layout, ranges: &Ranges) -> Result<GroundReport> {
        let mut report = GroundReport::default();
        let Some(geo) = self.terrain_geo() else {
            report.notes.push("Kein Terrain: Gelände unverändert".into());
            return Ok(report);
        };
        let active = |i: usize| !ranges[i].is_empty();
        let mut order: Vec<usize> = (0..layout.plans.len()).collect();
        order.sort_by_key(|&i| layout.plans[i].road.kind.rank());

        // ---- Höhen
        if (0..layout.plans.len()).any(|i| active(i) && layout.plans[i].road.ground.level) {
            self.load_heightmap()?;
            let (w, h) = self.heightmap().map(|g| (g.width, g.height)).expect("geladen");
            let m = RasterMap::heights(geo, w, h);
            // (Summe Gewicht, Summe Höhe, kleinster Abstand, Höhe darauf, Übergang)
            struct Cell {
                weight: f32,
                sum: f32,
                outside: f32,
                height: f32,
                blend: f32,
            }
            let mut cells: HashMap<usize, Cell> = HashMap::new();
            let mut protected: std::collections::HashSet<usize> = Default::default();
            let mut merge = |hits: HashMap<usize, Hit>, shoulder: f32, slope: f32| {
                for (i, hit) in hits {
                    let blend = 1.0 - smooth((hit.outside - shoulder) / slope.max(0.01));
                    let k = 1.0 / (hit.outside + 0.1).powi(2);
                    let c = cells.entry(i).or_insert(Cell { weight: 0.0, sum: 0.0, outside: f32::MAX, height: hit.height, blend: 0.0 });
                    c.weight += k;
                    c.sum += k * hit.height;
                    if hit.outside <= c.outside {
                        (c.outside, c.height) = (hit.outside, hit.height);
                    }
                    c.blend = c.blend.max(blend);
                }
            };
            // Mindestens eine Texelbreite neben der Straße eben, sonst kippt der Rand
            let shoulder = |p: &Plan| p.road.ground.shoulder.clamp(0.0, 50.0).max(m.cell * 1.5);
            for &i in &order {
                let p = &layout.plans[i];
                if active(i) && p.road.ground.level {
                    let slope = p.road.ground.slope.clamp(0.0, 200.0);
                    merge(cover(p, &m, &ranges[i], shoulder(p) + slope), shoulder(p), slope);
                } else {
                    let near: Vec<(f32, f32)> = vec![(0.0, p.path.len())];
                    protected.extend(cover(p, &m, &near, m.cell).into_keys());
                }
            }
            merge(discs(layout, ranges, &m, 2.0 * m.cell + 6.0), 2.0 * m.cell, 6.0);
            let raw = |y: f32| (y - geo.origin.y) / geo.height_scale * 65535.0;
            let values: HashMap<usize, (f32, f32)> = cells
                .into_iter()
                .filter(|(i, _)| !protected.contains(i))
                .map(|(i, c)| (i, (raw(if c.outside <= 0.0 { c.height } else { c.sum / c.weight }), c.blend)))
                .collect();
            for (rect, texels) in by_tile(w, values) {
                report.heights += self.edit_heights("Gelände an Straße", rect, |g, _| {
                    for (x, y, (target, blend)) in texels {
                        let v = &mut g.data[y * g.width + x];
                        *v = (f32::from(*v) + (target - f32::from(*v)) * blend).round().clamp(0.0, 65535.0) as u16;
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
                    texels.extend(cover(p, &m, &ranges[i], margin).into_keys().map(|k| (k, ())));
                }
                texels.extend(discs(layout, ranges, &m, 0.5).into_keys().map(|k| (k, ())));
                let bits = def.num_channels.max(1);
                for (rect, texels) in by_tile(w, texels) {
                    report.foliage += self.edit_plane(def.file_id, "Foliage entfernen", rect, |img, _| {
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
                report.notes.push("Bodentexturen sind noch nicht geladen: Boden unverändert".into());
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
                    report.notes.push(format!("Bodentextur „{name}“ gibt es in dieser Map nicht"));
                    continue;
                }
                let seed = ids[0] as u32 * 7919 + 17;
                let hits = cover(p, &m, &ranges[i], p.road.ground.texture_margin.clamp(0.0, 50.0));
                texels.extend(hits.into_keys().map(|k| (k, ids[variant(m.pos(k % w, k / w), ids.len(), seed)] as u8)));
            }
            for (rect, texels) in by_tile(w, texels) {
                report.texture += self.edit_weights("Boden unter Straße", rect, |pw, _| {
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
