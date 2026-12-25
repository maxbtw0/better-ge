//! Felder aus FS19/FS22 in FS25-Polygone umwandeln.
//!
//! Früher bestand ein Feld aus Parallelogrammen: Jedes Kind von `fieldDimensions` ist eine Ecke, seine beiden Kinder
//! sind die Nachbarecken. FS25 kennt nur noch ein Polygon ohne Löcher je Feld. Die Parallelogramme werden auf einem
//! Raster vereinigt, der Rand vereinfacht und auf die ursprünglichen Ecken gezogen. Inseln (Bäume, Masten) hängen über
//! einen schmalen Schnitt am Außenrand.

use std::collections::HashMap;

use glam::{Vec2, Vec3};

use super::{edit::HeightFn, geom};
use crate::command::Command;
use crate::document::MapDocument;
use crate::{NodeId, SceneError};

/// Kleinere Teile entfallen (m²).
const MIN_AREA: f32 = 500.0;
/// Kleinere Inseln werden zugefüllt (m²).
const MIN_ISLAND: f32 = 200.0;
/// Breite des Schnitts zu einer Insel (m). Nicht 0, sonst lägen Punkte doppelt.
const CUT: f32 = 0.2;
const CELL: f32 = 0.5;
const MAX_CELLS: f32 = 16e6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConvertOptions {
    /// Erlaubte Abweichung des Randes (m).
    pub tolerance: f32,
    /// Lücken zwischen Teilflächen bis zu dieser Breite schließen (m).
    pub gap: f32,
    /// Inseln aussparen.
    pub islands: bool,
    /// Alte Felder nach dem Umwandeln löschen.
    pub delete_old: bool,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        Self { tolerance: 1.5, gap: 1.0, islands: true, delete_old: false }
    }
}

/// Ein Feld im alten Aufbau.
#[derive(Clone, Debug, PartialEq)]
pub struct LegacyField {
    pub node: NodeId,
    pub name: String,
    /// Parallelogramme in Welt-x/z, Ecken im Umlauf.
    pub parts: Vec<[Vec2; 4]>,
    /// Höhe, falls dort kein Terrain liegt.
    pub y: f32,
    /// Feldangaben mit ihren neuen Namen (Name, Typ, Wert).
    pub attributes: Vec<(&'static str, &'static str, String)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConvertReport {
    pub fields: Vec<NodeId>,
    pub converted: usize,
    /// Namen der Felder ohne brauchbare Fläche; sie bleiben immer erhalten.
    pub skipped: Vec<String>,
}

/// Alte und neue Namen der Feldangaben.
const ATTRIBUTES: [(&str, &str, &str); 3] =
    [("fieldAngle", "angle", "integer"), ("fieldGrassMission", "missionOnlyGrass", "boolean"), ("fieldMissionAllowed", "missionAllowed", "boolean")];

// ------------------------------------------------------------------------------------------------ Umriss

struct Grid {
    min: Vec2,
    cell: f32,
    w: usize,
    h: usize,
    on: Vec<bool>,
}

impl Grid {
    fn of(parts: &[[Vec2; 4]], gap: f32) -> Option<Grid> {
        let (lo, hi) = geom::bounds(parts.as_flattened())?;
        let cell = CELL.max(((hi - lo).element_product() / MAX_CELLS).sqrt());
        let close = (gap * 0.5 / cell).ceil().max(0.0) as usize;
        let pad = close + 1;
        let min = lo - Vec2::splat(pad as f32 * cell);
        let size = ((hi - lo) / cell).ceil();
        let (w, h) = (size.x as usize + 2 * pad, size.y as usize + 2 * pad);
        let mut g = Grid { min, cell, w, h, on: vec![false; w * h] };
        for &[a, s, b, _] in parts {
            let (u, v) = (a - s, b - s);
            let det = u.perp_dot(v);
            if det.abs() < 0.01 {
                continue;
            }
            let (lo, hi) = geom::bounds(&[a, s, b, a + b - s])?;
            let (from, to) = ((lo - min) / cell, (hi - min) / cell);
            for z in from.y as usize..(to.y as usize + 1).min(h) {
                for x in from.x as usize..(to.x as usize + 1).min(w) {
                    let p = g.min + (Vec2::new(x as f32, z as f32) + 0.5) * cell - s;
                    let (i, j) = (p.perp_dot(v) / det, u.perp_dot(p) / det);
                    if (0.0..=1.0).contains(&i) && (0.0..=1.0).contains(&j) {
                        g.on[z * w + x] = true;
                    }
                }
            }
        }
        g.grow(close, true);
        g.grow(close, false);
        Some(g)
    }

    /// `value` um `r` Zellen ausbreiten.
    fn grow(&mut self, r: usize, value: bool) {
        for (step, len) in [(1, self.w), (self.w, self.h)] {
            for _ in 0..r {
                let old = self.on.clone();
                for (i, on) in self.on.iter_mut().enumerate() {
                    let at = i / step % len;
                    if (at > 0 && old[i - step] == value) || (at + 1 < len && old[i + step] == value) {
                        *on = value;
                    }
                }
            }
        }
    }

    fn get(&self, x: isize, z: isize) -> bool {
        x >= 0 && z >= 0 && (x as usize) < self.w && (z as usize) < self.h && self.on[z as usize * self.w + x as usize]
    }

    /// Ränder der Flächen, die Fläche liegt links. Außenränder haben positive Fläche, Löcher negative.
    fn loops(&self) -> Vec<Vec<Vec2>> {
        // Kanten nach Startpunkt: Bit je Richtung (0 = +x, 1 = +z, 2 = −x, 3 = −z)
        let mut edges: HashMap<(isize, isize), u8> = HashMap::new();
        for z in 0..self.h as isize {
            for x in 0..self.w as isize {
                if !self.get(x, z) {
                    continue;
                }
                for (dir, from, outside) in [(0, (x, z), (x, z - 1)), (1, (x + 1, z), (x + 1, z)), (2, (x + 1, z + 1), (x, z + 1)), (3, (x, z + 1), (x - 1, z))] {
                    if !self.get(outside.0, outside.1) {
                        *edges.entry(from).or_default() |= 1 << dir;
                    }
                }
            }
        }
        let mut starts: Vec<_> = edges.keys().copied().collect();
        starts.sort_unstable();
        let mut out = Vec::new();
        for start in starts {
            while let Some(&bits) = edges.get(&start).filter(|b| **b != 0) {
                let (mut at, mut dir) = (start, bits.trailing_zeros() as usize);
                let mut ring = Vec::new();
                loop {
                    let Some(bits) = edges.get_mut(&at).filter(|b| **b != 0) else { break };
                    // Berühren sich zwei Zellen nur an der Ecke, bei der eigenen bleiben (links abbiegen)
                    let next = [dir + 1, dir, dir + 3].map(|d| d % 4).into_iter().find(|d| *bits & (1 << d) != 0).unwrap_or(bits.trailing_zeros() as usize);
                    *bits &= !(1 << next);
                    if ring.is_empty() || next != dir {
                        ring.push(self.min + Vec2::new(at.0 as f32, at.1 as f32) * self.cell);
                    }
                    dir = next;
                    let (dx, dz) = [(1, 0), (0, 1), (-1, 0), (0, -1)][dir];
                    at = (at.0 + dx, at.1 + dz);
                }
                out.push(ring);
            }
        }
        out
    }
}

/// Ring vereinfachen (Douglas-Peucker), Abweichung höchstens `tolerance`.
fn simplify(ring: &[Vec2], tolerance: f32) -> Vec<Vec2> {
    let n = ring.len();
    if n < 4 {
        return ring.to_vec();
    }
    let far = |from: usize| (0..n).max_by(|&a, &b| ring[a].distance_squared(ring[from]).total_cmp(&ring[b].distance_squared(ring[from]))).unwrap_or(0);
    let a = far(0);
    let b = far(a);
    let (a, b) = (a.min(b), a.max(b));
    let mut keep = vec![a, b];
    let mut stack = vec![(a, b), (b, a + n)];
    while let Some((i, j)) = stack.pop() {
        let (p, q) = (ring[i % n], ring[j % n]);
        let worst = (i + 1..j).map(|k| (geom::segment_distance(ring[k % n], p, q), k)).max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((d, k)) = worst.filter(|w| w.0 > tolerance) {
            debug_assert!(d.is_finite());
            keep.push(k % n);
            stack.extend([(i, k), (k, j)]);
        }
    }
    keep.sort_unstable();
    keep.dedup();
    keep.into_iter().map(|i| ring[i]).collect()
}

/// Punkte auf die nahen Ecken der alten Teilflächen ziehen.
fn snap(ring: Vec<Vec2>, corners: &[Vec2], reach: f32) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = Vec::with_capacity(ring.len());
    for p in ring {
        let near = corners.iter().copied().min_by(|a, b| a.distance_squared(p).total_cmp(&b.distance_squared(p)));
        let q = near.filter(|c| c.distance(p) <= reach).unwrap_or(p);
        if out.last().is_none_or(|l| l.distance(q) > 0.01) {
            out.push(q);
        }
    }
    while out.len() > 1 && out[0].distance(out[out.len() - 1]) <= 0.01 {
        out.pop();
    }
    out
}

fn crosses(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).perp_dot(r - p);
    // Kanten auf einer gemeinsamen Geraden treffen sich nur, wenn sich ihre Ausdehnung überdeckt
    let near = a.min(b).cmple(c.max(d)).all() && c.min(d).cmple(a.max(b)).all();
    near && side(a, b, c) * side(a, b, d) <= 0.0 && side(c, d, a) * side(c, d, b) <= 0.0
}

/// Insel über einen schmalen Schnitt mit dem Außenrand verbinden.
fn cut_island(outer: &mut Vec<Vec2>, hole: &[Vec2], others: &[Vec<Vec2>]) -> bool {
    let mut pairs: Vec<(usize, usize)> = (0..outer.len()).flat_map(|i| (0..hole.len()).map(move |j| (i, j))).collect();
    pairs.sort_by(|x, y| outer[x.0].distance_squared(hole[x.1]).total_cmp(&outer[y.0].distance_squared(hole[y.1])));
    let edges = |r: &[Vec2]| (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])).collect::<Vec<_>>();
    let all: Vec<(Vec2, Vec2)> = [edges(outer), edges(hole)].into_iter().chain(others.iter().map(|o| edges(o))).flatten().collect();
    let free = |a: Vec2, b: Vec2| all.iter().all(|&(c, d)| [c, d].iter().any(|p| *p == a || *p == b) || !crosses(a, b, c, d));
    let Some((i, j)) = pairs.into_iter().find(|&(i, j)| free(outer[i], hole[j])) else { return false };
    let toward = |from: Vec2, to: Vec2| from + (to - from).clamp_length_max(CUT.min(from.distance(to) * 0.5));
    let (n, m) = (outer.len(), hole.len());
    let mut path: Vec<Vec2> = (0..m).map(|k| hole[(j + k) % m]).collect();
    path.push(toward(hole[j], hole[(j + m - 1) % m]));
    path.push(toward(outer[i], outer[(i + 1) % n]));
    outer.splice(i + 1..i + 1, path);
    true
}

/// Umrisse der vereinigten Teilflächen, größter zuerst. Getrennte Teile ergeben mehrere Umrisse.
pub fn outlines(parts: &[[Vec2; 4]], o: &ConvertOptions) -> Vec<Vec<Vec2>> {
    if let [only] = parts {
        let a = geom::area_m2(only);
        return if a >= MIN_AREA { vec![only.to_vec()] } else { Vec::new() };
    }
    let Some(grid) = Grid::of(parts, o.gap) else { return Vec::new() };
    let (outer, holes): (Vec<_>, Vec<_>) = grid.loops().into_iter().partition(|l| geom::signed_area2(l) > 0.0);
    let mut outer: Vec<Vec<Vec2>> = outer.into_iter().filter(|l| geom::area_m2(l) >= MIN_AREA).collect();
    outer.sort_by(|a, b| geom::area_m2(b).total_cmp(&geom::area_m2(a)));
    let holes: Vec<Vec<Vec2>> = holes.into_iter().filter(|l| o.islands && geom::area_m2(l) >= MIN_ISLAND).collect();
    // Eine Ecke des Rasters weicht um höchstens eine Zelle ab, die Vereinfachung um die Toleranz
    let finish = |ring: &[Vec2]| snap(simplify(ring, o.tolerance.max(grid.cell)), parts.as_flattened(), o.tolerance.max(grid.cell) + grid.cell);
    outer
        .iter()
        .map(|ring| {
            // Knapp neben dem Lochrand liegt Fläche, und die gehört zu genau einem Außenrand
            let mine = |h: &&Vec<Vec2>| geom::contains(ring, h[0] + ((h[1] - h[0]).normalize() + (h[1] - h[0]).normalize().perp()) * grid.cell * 0.4);
            let mut shape = finish(ring);
            let mut islands: Vec<Vec<Vec2>> = holes.iter().filter(mine).map(|h| finish(h)).filter(|h| h.len() >= 3).collect();
            while let Some(h) = islands.pop() {
                cut_island(&mut shape, &h, &islands);
            }
            shape
        })
        .filter(|s| s.len() >= 3)
        .collect()
}

// ------------------------------------------------------------------------------------------------ Karte

impl MapDocument {
    /// Felder im alten Aufbau unter (oder über) `within`; ohne Angabe alle der Karte.
    pub fn legacy_fields(&self, within: &[NodeId]) -> Vec<LegacyField> {
        let index = self.user_attribute_index();
        let mut out = Vec::new();
        for &n in self.nodes() {
            let attributes = self.user_attributes_in(&index, n);
            let value = |k: &str| attributes.iter().find(|a| a.name == k).map(|a| a.value.clone());
            if value("polygonIndex").is_some() {
                continue;
            }
            let by_index = value("fieldDimensionIndex").and_then(|i| self.node_by_relative_path(n, &i)).filter(|&d| d != n);
            let Some(dims) = by_index.or_else(|| self.children_iter(n).find(|&c| self.name(c) == "fieldDimensions")) else { continue };
            let up = |from: NodeId, to: NodeId| std::iter::successors(Some(from), |&p| self.parent(p)).any(|p| p == to);
            if !within.is_empty() && !within.iter().any(|&w| up(n, w) || up(w, n)) {
                continue;
            }
            let at = |c: NodeId| self.world_matrix(c).unwrap_or_default().w_axis.truncate();
            let xz = |c: NodeId| Vec2::new(at(c).x, at(c).z);
            let parts = self.children_iter(dims).filter_map(|w| {
                let mut kids = self.children_iter(w);
                let (a, s, b) = (xz(w), xz(kids.next()?), xz(kids.next()?));
                let part = [a, s, b, a + b - s];
                (geom::area_m2(&part) > 0.01 && part.iter().all(|p| p.is_finite())).then_some(part)
            });
            let parts = parts.collect();
            let attributes = ATTRIBUTES.iter().filter_map(|(old, new, kind)| Some((*new, *kind, value(old)?))).collect();
            out.push(LegacyField { node: n, name: self.name(n), parts, y: at(n).y, attributes });
        }
        out
    }

    /// Alte Felder in Polygone umwandeln, ein Undo-Schritt. Die neuen Felder tragen die alten Namen und sind danach
    /// ausgewählt; die alten bleiben, außer `delete_old` ist gesetzt.
    pub fn convert_legacy_fields(&mut self, within: &[NodeId], o: &ConvertOptions, height: HeightFn) -> Result<ConvertReport, SceneError> {
        let old = self.legacy_fields(within);
        if old.is_empty() {
            return Err(SceneError::Invalid("Keine alten Felder (fieldDimensions) gefunden".into()));
        }
        let mut report = ConvertReport::default();
        let mut done = Vec::new();
        self.with_transaction("Alte Felder umwandeln", |m| {
            let mut names: Vec<String> = m.field_set().fields.into_iter().map(|f| f.name).collect();
            for f in &old {
                let shapes = outlines(&f.parts, o);
                if shapes.is_empty() {
                    report.skipped.push(f.name.clone());
                    continue;
                }
                for shape in shapes {
                    let ground = |p: Vec2| Vec3::new(p.x, height(p.x, p.y).unwrap_or(f.y), p.y);
                    let points: Vec<Vec3> = shape.iter().map(|&p| ground(p)).collect();
                    let field = m.create_field(&points, ground(geom::polylabel(&shape, 1.0).unwrap_or(shape[0])))?;
                    let name = std::iter::once(f.name.clone()).chain((2..).map(|i| format!("{}_{i}", f.name))).find(|n| !names.contains(n)).unwrap_or_default();
                    m.rename_field(field, &name)?;
                    names.push(name);
                    for (k, kind, v) in &f.attributes {
                        m.set_field_attribute(field, k, kind, v)?;
                    }
                    report.fields.push(field);
                }
                done.push(f.node);
            }
            if o.delete_old && !done.is_empty() {
                m.execute(Command::DeleteNodes { nodes: done.clone() })?;
            }
            Ok::<_, SceneError>(())
        })?;
        report.converted = done.len();
        self.selection.set(report.fields.iter().copied());
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PathConfig;

    fn rect(x: f32, z: f32, w: f32, h: f32) -> [Vec2; 4] {
        [Vec2::new(x + w, z), Vec2::new(x, z), Vec2::new(x, z + h), Vec2::new(x + w, z + h)]
    }

    fn turned(parts: &[[Vec2; 4]], deg: f32) -> Vec<[Vec2; 4]> {
        let r = Vec2::from_angle(deg.to_radians());
        parts.iter().map(|p| p.map(|c| r.rotate(c) + Vec2::new(300.0, -200.0))).collect()
    }

    fn area(s: &[Vec2]) -> f32 {
        geom::area_m2(s)
    }

    /// Keine zwei nicht benachbarten Kanten berühren sich.
    fn is_simple(s: &[Vec2]) -> bool {
        let n = s.len();
        (0..n).all(|i| (i + 2..n).filter(|&j| (j + 1) % n != i).all(|j| !crosses(s[i], s[(i + 1) % n], s[j], s[(j + 1) % n])))
    }

    #[test]
    fn an_l_shape_keeps_its_exact_corners_at_any_angle() {
        for deg in [0.0, 17.0, 45.0, 120.0] {
            let parts = turned(&[rect(0.0, 0.0, 100.0, 40.0), rect(0.0, 40.0, 30.0, 60.0)], deg);
            let s = outlines(&parts, &ConvertOptions::default());
            assert_eq!(s.len(), 1);
            assert_eq!(s[0].len(), 6, "{deg}°: {:?}", s[0]);
            assert!((area(&s[0]) - 5800.0).abs() < 5.0, "{deg}°: {}", area(&s[0]));
        }
        let one = turned(&[rect(0.0, 0.0, 50.0, 20.0)], 33.0);
        assert_eq!(outlines(&one, &ConvertOptions::default()), [one[0].to_vec()]);
    }

    #[test]
    fn overlaps_count_once_and_gaps_close() {
        let s = outlines(&[rect(0.0, 0.0, 60.0, 50.0), rect(40.0, 0.0, 60.0, 50.0), rect(100.6, 0.0, 40.0, 50.0)], &ConvertOptions::default());
        assert_eq!(s.len(), 1);
        assert!((area(&s[0]) - 7030.0).abs() < 40.0, "{}", area(&s[0]));
        let apart = [rect(0.0, 0.0, 60.0, 50.0), rect(70.0, 0.0, 40.0, 50.0), rect(200.0, 0.0, 10.0, 10.0)];
        let s = outlines(&apart, &ConvertOptions::default());
        assert_eq!(s.iter().map(|s| area(s).round()).collect::<Vec<_>>(), [3000.0, 2000.0], "Krümel entfallen");
    }

    #[test]
    fn islands_are_cut_out_of_a_simple_polygon() {
        // Rahmen 100 × 100 mit zwei Löchern (20 × 20 und 30 × 20)
        let parts = [
            rect(0.0, 0.0, 100.0, 20.0),
            rect(0.0, 40.0, 100.0, 60.0),
            rect(0.0, 20.0, 20.0, 20.0),
            rect(40.0, 20.0, 20.0, 20.0),
            rect(90.0, 20.0, 10.0, 20.0),
        ];
        for deg in [0.0, 28.0] {
            let parts = turned(&parts, deg);
            let s = outlines(&parts, &ConvertOptions::default());
            assert_eq!(s.len(), 1);
            assert!((area(&s[0]) - 9000.0).abs() < 25.0, "{}", area(&s[0]));
            assert!(is_simple(&s[0]), "{deg}°: {:?}", s[0]);
            assert!(geom::duplicate_points(&s[0], 1e-4).is_empty());
            let hole = turned(&[rect(20.0, 20.0, 20.0, 20.0)], deg)[0];
            assert!(!geom::contains(&s[0], (hole[0] + hole[2]) * 0.5));
            let full = outlines(&parts, &ConvertOptions { islands: false, ..Default::default() });
            assert!((area(&full[0]) - 10000.0).abs() < 25.0);
        }
    }

    const OLD: &str = r#"<i3D name="t"><Files/><Scene>
  <TransformGroup name="gameplay" nodeId="1"><TransformGroup name="oldFields" translation="10 0 0" nodeId="2">
    <TransformGroup name="field07" translation="0 3 0" nodeId="3">
      <TransformGroup name="fieldDimensions" nodeId="4">
        <TransformGroup name="corner01_1" translation="100 0 0" nodeId="5"><TransformGroup name="corner01_2" translation="-100 0 0" nodeId="6"/><TransformGroup name="corner01_3" translation="-100 0 50" nodeId="7"/></TransformGroup>
        <TransformGroup name="corner02_1" translation="40 0 50" nodeId="8"><TransformGroup name="corner02_2" translation="-40 0 0" nodeId="9"/><TransformGroup name="corner02_3" translation="-40 0 30" nodeId="10"/></TransformGroup>
      </TransformGroup>
    </TransformGroup>
    <TransformGroup name="field08" nodeId="11"><TransformGroup name="fieldDimensions" nodeId="12"/></TransformGroup>
  </TransformGroup></TransformGroup>
</Scene><UserAttributes>
  <UserAttribute nodeId="3"><Attribute name="fieldAngle" type="integer" value="45"/><Attribute name="fieldGrassMission" type="boolean" value="true"/></UserAttribute>
</UserAttributes></i3D>"#;

    #[test]
    fn old_fields_become_polygons_and_stay_unless_asked() {
        let mut m = MapDocument::from_document(i3dxml::Document::from_bytes(OLD.as_bytes()).unwrap(), None, PathConfig::default());
        let ground = |x: f32, _: f32| (x < 100.0).then_some(7.0);
        let before = m.document().write();
        let all = m.legacy_fields(&[]);
        assert_eq!(all.iter().map(|f| (f.name.as_str(), f.parts.len())).collect::<Vec<_>>(), [("field07", 2), ("field08", 0)]);
        assert_eq!(m.legacy_fields(&[all[1].node]).len(), 1);

        let r = m.convert_legacy_fields(&[], &ConvertOptions::default(), &ground).unwrap();
        assert_eq!((r.converted, r.skipped.clone(), r.fields.len()), (1, vec!["field08".to_string()], 1));
        let f = m.field_set().by_node(r.fields[0]).unwrap().clone();
        assert_eq!((f.name.as_str(), f.points.len()), ("field07", 6));
        assert!((f.area_ha() - 0.62).abs() < 0.001, "{}", f.area_ha());
        assert_eq!([f.attribute("angle"), f.attribute("missionOnlyGrass"), f.attribute("missionAllowed")], [Some("45"), Some("true"), Some("true")]);
        assert!(f.points.iter().all(|p| p.world.y == if p.world.x < 100.0 { 7.0 } else { 3.0 }), "Terrain, sonst alte Höhe");
        assert_eq!(m.legacy_fields(&[]).len(), 2, "alte Felder bleiben");
        assert!(m.undo() && !m.can_undo());
        assert_eq!(m.document().write(), before);

        let r = m.convert_legacy_fields(&[], &ConvertOptions { delete_old: true, ..Default::default() }, &ground).unwrap();
        assert_eq!(r.fields.len(), 1);
        assert_eq!(m.legacy_fields(&[]).iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["field08"], "nicht umgewandelte bleiben");
        assert!(m.undo());
        assert_eq!(m.document().write(), before);
    }
}
