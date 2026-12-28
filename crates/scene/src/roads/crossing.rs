//! Kreuzung als eigenes Bauteil: eine geschlossene Fläche zwischen allen Zufahrten mit durchgehenden Randlinien. Die
//! Straßen enden an ihrem Rand, ihre Splines laufen unverändert hindurch.

use std::collections::HashMap;

use glam::{Vec2, Vec3};

use super::ground::mouth_height;
use super::layout::{side_of, Arm, JunctionInfo, Layout, Plan, SIGN};
use super::mesh::{arm_lines, lane_lines, paint_ribbon, uv, Buf, Mat, Painter, Part, PartKind, RoadMesh, Vertex, FADE};
use super::path::{right, Path};
use super::walk::{arc, end, End};
use super::{LineStyle, Network, Surface};

/// Längste Dreieckskante der Fläche (m).
const DETAIL: f32 = 1.2;
const STEP: f32 = 0.5;

/// Fahrbahnrand zwischen zwei benachbarten Zufahrten, von außen an `a` nach außen an `b`. Die Fläche liegt rechts.
struct Rim {
    a: usize,
    b: usize,
    /// Seite der Spline an `a` und `b`.
    side: [usize; 2],
    pts: Vec<Vec2>,
    /// Punkte, zwischen denen der Rand um die Ecke läuft. Ohne Ecke: Anfang und Ende.
    bend: [usize; 2],
    /// Bogenlänge auf den beiden Straßen am Anfang und Ende.
    s: [f32; 2],
}

/// Ausschnitt des Verlaufs rund um die Kreuzung, damit Projektionen schnell bleiben.
fn near(p: &Plan, arms: &[&Arm]) -> Path {
    let reach = |a: &Arm| [a.s, a.at(a.limit + 25.0)];
    let (lo, hi) = arms.iter().flat_map(|a| reach(a)).fold((f32::MAX, f32::MIN), |(l, h), s| (l.min(s), h.max(s)));
    let first = p.path.s.partition_point(|&s| s < lo).saturating_sub(1).min(p.path.p.len() - 2);
    let last = (p.path.s.partition_point(|&s| s <= hi)).clamp(first + 1, p.path.p.len() - 1);
    let r = first..=last;
    Path { p: p.path.p[r.clone()].to_vec(), y: p.path.y[r.clone()].to_vec(), s: p.path.s[r.clone()].to_vec(), t: p.path.t[r.clone()].to_vec(), dir: p.path.dir[r].to_vec(), closed: false }
}

fn edge(p: &Plan, side: usize, s: f32) -> Vec2 {
    let (c, d) = p.path.at(s);
    c + right(d) * SIGN[side] * p.core(s, side)
}

/// Punkte des Fahrbahnrands von `from` nach `to`, dichter an Verziehungen.
fn run(p: &Plan, side: usize, from: f32, to: f32) -> Vec<Vec2> {
    if (to - from).abs() < 0.02 {
        return vec![edge(p, side, from)];
    }
    let mut s = p.stations(from.min(to), from.max(to), STEP);
    if to < from {
        s.reverse();
    }
    s.into_iter().map(|s| edge(p, side, s)).collect()
}

fn rims(layout: &Layout, j: &JunctionInfo) -> Vec<Rim> {
    let angle = |i: usize| j.arms[i].dir.to_angle();
    let mut order: Vec<usize> = (0..j.arms.len()).collect();
    order.sort_by(|&a, &b| angle(a).total_cmp(&angle(b)));
    (0..order.len()).map(|k| {
        let (a, b) = (order[k], order[(k + 1) % order.len()]);
        let (x, y) = (&j.arms[a], &j.arms[b]);
        let (px, py) = (&layout.plans[x.road], &layout.plans[y.road]);
        let side = [side_of(x, x.dir.perp()), side_of(y, -y.dir.perp())];
        let s = [x.at(x.limit), y.at(y.limit)];
        // Gegenüber einer Einmündung läuft der Rand gerade durch
        if x.through && y.through && x.road == y.road {
            let pts = run(px, side[0], s[0], s[1]);
            return Rim { a, b, side, bend: [0, pts.len() - 1], pts, s };
        }
        let inside = |e: &End| (e.s - e.arm.s).abs() <= e.arm.limit;
        let ends = (end(&layout.plans, x, x.dir.perp()), end(&layout.plans, y, -y.dir.perp()));
        let (from, to) = match &ends {
            (Some(e), Some(f)) if !(x.through && y.through) && inside(e) && inside(f) => (e.s, f.s),
            _ => (s[0], s[1]),
        };
        let mut pts = run(px, side[0], s[0], from);
        let tail = run(py, side[1], to, s[1]);
        let start = pts.len() - 1;
        let (da, db) = (-px.path.at(from).1 * x.out, py.path.at(to).1 * y.out);
        pts.extend(arc(pts[start], da, tail[0], db));
        let stop = pts.len() - 1;
        pts.extend(&tail[1..]);
        Rim { a, b, side, bend: [start, stop], pts, s }
    }).collect()
}

/// Um `inset` nach innen (rechts) versetzte Linie.
fn shifted(pts: &[Vec2], inset: impl Fn(usize) -> f32) -> Vec<Vec2> {
    let n = pts.len();
    (0..n).map(|i| pts[i] + right((pts[(i + 1).min(n - 1)] - pts[i.saturating_sub(1)]).normalize_or(Vec2::X)) * inset(i)).collect()
}

fn lengths(pts: &[Vec2]) -> Vec<f32> {
    let mut s = 0.0;
    (0..pts.len()).map(|i| {
        s += if i > 0 { pts[i].distance(pts[i - 1]) } else { 0.0 };
        s
    }).collect()
}

/// Zerlegt ein Vieleck mit positivem Umlaufsinn in Dreiecke (Ohren abschneiden).
fn triangulate(pts: &[Vec2]) -> Vec<[usize; 3]> {
    let mut left: Vec<usize> = (0..pts.len()).collect();
    let mut out = Vec::new();
    while left.len() > 3 {
        let n = left.len();
        let corner = |k: usize| [left[(k + n - 1) % n], left[k], left[(k + 1) % n]];
        let ear = |k: usize| {
            let [a, b, c] = corner(k).map(|i| pts[i]);
            (b - a).perp_dot(c - b) > 1e-6 && !left.iter().any(|&i| {
                let q = pts[i];
                q != a && q != b && q != c && (b - a).perp_dot(q - a) >= 0.0 && (c - b).perp_dot(q - b) >= 0.0 && (a - c).perp_dot(q - c) >= 0.0
            })
        };
        // Das rundeste Ohr zuerst: gibt weniger spitze Dreiecke
        let short = |k: usize| pts[corner(k)[0]].distance_squared(pts[corner(k)[2]]);
        let best = (0..n).filter(|&k| ear(k)).min_by(|&a, &b| short(a).total_cmp(&short(b)));
        // Ohne Ohr liegt eine Ecke gerade oder doppelt: weglassen
        let k = best.unwrap_or_else(|| {
            let area = |k: usize| {
                let [a, b, c] = corner(k).map(|i| pts[i]);
                (b - a).perp_dot(c - b).abs()
            };
            (0..n).min_by(|&a, &b| area(a).total_cmp(&area(b))).unwrap_or(0)
        });
        if best.is_some() {
            out.push(corner(k));
        }
        left.remove(k);
    }
    if left.len() == 3 {
        out.push([left[0], left[1], left[2]]);
    }
    out
}

/// Teilt lange Kanten, bis kein Dreieck mehr eine längere als `limit` hat. Nachbarn teilen dieselbe Kante gleich.
fn refine(pts: &mut Vec<Vec2>, tris: Vec<[usize; 3]>, limit: f32) -> Vec<[usize; 3]> {
    let mut middle: HashMap<(usize, usize), usize> = HashMap::new();
    let (mut open, mut out) = (tris, Vec::new());
    while let Some(t) = open.pop() {
        let length = |k: usize| pts[t[k]].distance_squared(pts[t[(k + 1) % 3]]);
        let k = (0..3).max_by(|&a, &b| length(a).total_cmp(&length(b))).unwrap_or(0);
        if length(k) <= limit * limit {
            out.push(t);
            continue;
        }
        let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
        let m = *middle.entry((a.min(b), a.max(b))).or_insert_with(|| {
            pts.push((pts[a] + pts[b]) * 0.5);
            pts.len() - 1
        });
        open.extend([[a, m, c], [m, b, c]]);
    }
    out
}

/// Trennt die Projektionen bei y = 0 oder die Spiegelungen an allen ganzzahligen y-Werten.
fn split_surface(seam: bool, pts: &mut Vec<Vec2>, places: &mut Vec<Vec2>, tris: Vec<[usize; 3]>) -> Vec<[usize; 3]> {
    let mut cuts: HashMap<(usize, usize, i32), usize> = HashMap::new();
    let (mut open, mut out) = (tris, Vec::new());
    while let Some(t) = open.pop() {
        let y = t.map(|i| places[i].y);
        let (lo, hi) = (y.iter().copied().fold(f32::MAX, f32::min), y.iter().copied().fold(f32::MIN, f32::max));
        // −1/1 = diesseits/jenseits des Knicks, 0 = darauf
        let sides = |fold: f32| y.map(|v| if v < fold - 1e-3 { -1 } else if v > fold + 1e-3 { 1 } else { 0 });
        // Nur teilen, wenn Ecken auf beiden Seiten liegen: Sonst entstünde dasselbe Dreieck endlos neu
        let folds = if seam { 0..=0 } else { lo.floor() as i32..=hi.ceil() as i32 };
        let crossed = folds.map(|f| (f as f32, sides(f as f32))).find(|(_, s)| s.contains(&-1) && s.contains(&1));
        let Some((fold, side)) = crossed else {
            out.push(t);
            continue;
        };
        let mut cut = |a: usize, b: usize| {
            *cuts.entry((a.min(b), a.max(b), fold as i32)).or_insert_with(|| {
                let f = (fold - places[a].y) / (places[b].y - places[a].y);
                pts.push(pts[a].lerp(pts[b], f));
                places.push(Vec2::new(places[a].x + (places[b].x - places[a].x) * f, fold));
                pts.len() - 1
            })
        };
        if let Some(k) = (0..3).find(|&k| side[k] == 0) {
            let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            let m = cut(b, c);
            open.extend([[a, b, m], [a, m, c]]);
        } else {
            let k = (0..3).find(|&k| side[k] != side[(k + 1) % 3] && side[k] != side[(k + 2) % 3]).unwrap_or(0);
            let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            let (m, n) = (cut(a, b), cut(a, c));
            open.extend([[a, m, n], [m, b, c], [m, c, n]]);
        }
    }
    out
}

struct Shape<'a> {
    layout: &'a Layout,
    j: &'a JunctionInfo,
    /// Je Straße: Index, Ausschnitt des Verlaufs, durchgehend.
    roads: Vec<(usize, Path, bool)>,
    /// Straße, deren Belag die Kreuzung trägt (Index in `roads`).
    main: usize,
}

impl<'a> Shape<'a> {
    fn new(layout: &'a Layout, j: &'a JunctionInfo) -> Self {
        let mut roads: Vec<(usize, Path, bool)> = Vec::new();
        for a in &j.arms {
            if !roads.iter().any(|r| r.0 == a.road) {
                let own: Vec<&Arm> = j.arms.iter().filter(|b| b.road == a.road).collect();
                roads.push((a.road, near(&layout.plans[a.road], &own), own.iter().any(|b| b.through)));
            }
        }
        let rank = |r: &(usize, Path, bool)| {
            let road = &layout.plans[r.0].road;
            (r.2, road.kind.rank(), (road.width * 100.0) as i32)
        };
        let main = (0..roads.len()).rev().max_by_key(|&i| rank(&roads[i])).unwrap_or(0);
        Self { layout, j, roads, main }
    }

    /// Höhe wie beim Gelände: durchgehende Straße zuerst, daneben Übergang in die Einmündung.
    fn height(&self, q: Vec2) -> f32 {
        let at = |r: &(usize, Path, bool)| {
            let p = &self.layout.plans[r.0];
            let (s, d) = r.1.project(q);
            let (c, dir) = p.path.at(s);
            (p.height(s), (d - p.reach(s, (right(dir).dot(q - c) > 0.0) as usize)).max(0.0))
        };
        let best = |through: bool| self.roads.iter().filter(|r| r.2 == through).map(at).min_by(|a, b| a.1.total_cmp(&b.1));
        match (best(true), best(false)) {
            (Some(m), Some(s)) => mouth_height(m.0, s.0, m.1),
            (Some(m), None) => m.0,
            _ => {
                let (sum, weight) = self.roads.iter().map(at).fold((0.0, 0.0), |(s, w), (h, d)| (s + h / (d + 0.1), w + 1.0 / (d + 0.1)));
                sum / weight
            }
        }
    }

    /// Auf der Hauptfahrbahn bleibt die Projektion durchgehend. In den Rundungen
    /// trennt die Winkelhalbierende die Beläge. Der Abstand zum begrenzten
    /// Pfad verhindert, dass eine Einmündung auf der Gegenseite weiterläuft.
    fn projection(&self, q: Vec2) -> (usize, f32) {
        let main = &self.roads[self.main];
        let (s, distance) = main.1.project(q);
        let p = &self.layout.plans[main.0];
        let (c, d) = p.path.at(s);
        let width = p.core(s, (right(d).dot(q - c) > 0.0) as usize);
        let (axis, other) = self.roads.iter().enumerate()
            .filter(|(i, _)| *i != self.main)
            .map(|(i, r)| (i, r.1.project(q).1))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((self.main, f32::MAX));
        (axis, distance - width.max(other))
    }

    /// Lage auf dem Belag der jeweiligen Straße: längs (m) und quer (0..1 = Fahrbahn, daneben weitergezählt). Gemessen an der
    /// normalen Breite, damit Abbiegestreifen die Textur nicht dehnen.
    fn place(&self, axis: usize, tex: &Surface, q: Vec2) -> Vec2 {
        let (road, path, _) = &self.roads[axis];
        let p = &self.layout.plans[*road];
        let (s, _) = path.project(q);
        let (c, d) = p.path.at(s);
        let (lat, along) = ((q - c).dot(right(d)), s + (q - c).dot(d));
        Vec2::new(along, 0.5 + 0.5 * lat / (p.half() - self.rim(axis, tex)))
    }

    /// Breite des Randstreifens auf der jeweiligen Straße.
    fn rim(&self, axis: usize, tex: &Surface) -> f32 {
        let half = self.layout.plans[self.roads[axis].0].half();
        if tex.edge.is_some() { tex.edge_width.clamp(FADE, half * 0.6) } else { FADE }
    }

    /// Bildkoordinaten zu [`Self::place`]: neben der jeweiligen Straße gespiegelt fortgesetzt.
    fn uv(&self, axis: usize, tex: &Surface, place: Vec2) -> Vec2 {
        let half = self.layout.plans[self.roads[axis].0].half();
        let share = if tex.edge.is_some() { 0.0 } else { self.rim(axis, tex) / (2.0 * half) };
        let f = place.y.rem_euclid(2.0);
        let f = if f > 1.0 { 2.0 - f } else { f };
        let [r0, r1] = tex.road;
        uv(tex, place.x, r0 + (r1 - r0) * (share + (1.0 - 2.0 * share) * f))
    }

    /// Blendet an den Zufahrten in deren Belag über.
    fn fade(&self, q: Vec2) -> f32 {
        self.j.arms.iter().map(|a| {
            let p = &self.layout.plans[a.road];
            let s = a.at(a.limit);
            let (c, d) = p.path.at(s);
            let (ahead, across) = ((c - q).dot(d * a.out), (q - c).dot(right(d)).abs());
            if across > p.core(s, 0).max(p.core(s, 1)) + 1.0 || ahead > 2.0 * a.limit { 1.0 } else { (ahead / a.blend().max(0.1)).clamp(0.0, 1.0) }
        }).fold(1.0, f32::min)
    }

    fn surface(&self, rims: &[Rim], tex: &Surface) -> Buf {
        let mut out = Buf::default();
        let vertex = |q: Vec2, uv: Vec2, alpha: f32| Vertex { p: Vec3::new(q.x, self.height(q) + 0.02, q.y), n: Vec3::Y, uv, alpha: alpha * self.fade(q) };
        let mut inner: Vec<Vec2> = Vec::new();
        for r in rims {
            let width = tex.edge.map_or(FADE, |_| tex.edge_width.max(FADE));
            let soft = shifted(&r.pts, |_| FADE);
            let inside = shifted(&r.pts, |_| width);
            let along = lengths(&r.pts);
            let columns: Vec<(&[Vec2], f32, f32)> = if tex.edge.is_some() { vec![(&r.pts, 0.0, 0.0), (&soft, 1.0, FADE / width), (&inside, 1.0, 1.0)] } else { vec![(&r.pts, 0.0, 0.0), (&inside, 1.0, 1.0)] };
            // Fläche rechts der Laufrichtung: außen zuerst ergibt nach oben zeigende Dreiecke
            out.rows((0..r.pts.len()).map(|i| {
                Some(columns.iter().map(|&(line, alpha, k)| {
                    let q = line[i];
                    let uv = tex.edge.map_or_else(|| {
                        let (branch, offset) = self.projection(q);
                        let axis = if offset > 0.0 { branch } else { self.main };
                        self.uv(axis, tex, self.place(axis, tex, q))
                    }, |[a, b]| uv(tex, r.s[0] + along[i], a + (b - a) * k));
                    vertex(q, uv, alpha)
                }).collect())
            }));
            inner.extend(inside);
        }
        inner.dedup_by(|a, b| a.distance(*b) < 0.02);
        while inner.len() > 3 && inner[0].distance(inner[inner.len() - 1]) < 0.02 {
            inner.pop();
        }
        let tris = triangulate(&inner);
        let tris = refine(&mut inner, tris, DETAIL);
        let mut offsets = inner.iter().map(|&q| Vec2::new(0.0, self.projection(q).1)).collect();
        let tris = split_surface(true, &mut inner, &mut offsets, tris);
        // Getrennte UV-Inseln: identische Positionen an der Naht, aber keine
        // Interpolation zwischen den Längskoordinaten verschiedener Splines.
        let mut patches = vec![Vec::new(); self.roads.len()];
        for t in tris {
            let axis = if t.iter().any(|&i| offsets[i].y > 1e-3) {
                self.projection((inner[t[0]] + inner[t[1]] + inner[t[2]]) / 3.0).0
            } else {
                self.main
            };
            patches[axis].push(t);
        }
        for (axis, patch) in patches.into_iter().enumerate().filter(|(_, p)| !p.is_empty()) {
            let mut local = HashMap::new();
            let mut points = Vec::new();
            let tris = patch.into_iter().map(|t| t.map(|i| *local.entry(i).or_insert_with(|| {
                points.push(inner[i]);
                points.len() - 1
            }))).collect();
            let mut places = points.iter().map(|&q| self.place(axis, tex, q)).collect();
            let tris = split_surface(false, &mut points, &mut places, tris);
            let ids: Vec<u32> = points.iter().zip(&places).map(|(&q, &place)| {
                let v = vertex(q, self.uv(axis, tex, place), 1.0);
                out.vertex(v.p, v.n, v.uv, v.alpha)
            }).collect();
            for [a, b, c] in tris {
                out.b.tri(ids[a], ids[c], ids[b]);
            }
        }
        out
    }

    /// Randlinien: von einer Straße um die Ecke in die andere.
    fn edges(&self, rims: &[Rim], out: &mut Buf) {
        for r in rims {
            let line = |arm: usize, side: usize| {
                let l = &self.layout.plans[self.j.arms[arm].road].road.lines;
                ([l.left, l.right][side], l)
            };
            let (a, b) = (line(r.a, r.side[0]), line(r.b, r.side[1]));
            let last = r.pts.len() - 1;
            // Hat nur eine Straße Randlinien, endet die Rundung dort, wo die andere gerade weiterläuft
            let (from, to, a, b) = match (a.0 != LineStyle::None, b.0 != LineStyle::None) {
                (true, true) => (0, last, a, b),
                (true, false) => (0, r.bend[1], a, a),
                (false, true) => (r.bend[0], last, b, b),
                _ => continue,
            };
            let pts = &r.pts[from..=to];
            let along = lengths(pts);
            let total = along[along.len() - 1].max(0.1);
            let mix = |x: f32, y: f32, i: usize| x + (y - x) * along[i] / total;
            let middle = shifted(pts, |i| mix(a.1.inset + a.1.width * 0.5, b.1.inset + b.1.width * 0.5, i));
            let points: Vec<Vec3> = middle.iter().map(|&q| Vec3::new(q.x, self.height(q) + 0.04, q.y)).collect();
            let width = (a.1.width + b.1.width) * 0.5;
            let solid = a.0 == LineStyle::Solid || b.0 == LineStyle::Solid;
            paint_ribbon(&points, width, if solid { None } else { Some((a.1.dash, a.1.gap)) }, out);
        }
    }
}

/// Fahrbahnränder der Kreuzung mit Höhe, für die Anzeige im Viewport.
pub(crate) fn outlines(layout: &Layout, j: &JunctionInfo) -> Vec<Vec<Vec3>> {
    let shape = Shape::new(layout, j);
    rims(layout, j).iter().map(|r| r.pts.iter().map(|&q| Vec3::new(q.x, shape.height(q), q.y)).collect()).collect()
}

pub(crate) fn build_crossing(layout: &Layout, j: &JunctionInfo, net: &Network) -> RoadMesh {
    let shape = Shape::new(layout, j);
    let rims = rims(layout, j);
    let tex = net.surface(&layout.plans[shape.roads[shape.main].0].road.surface);
    let mut out = RoadMesh::default();
    out.parts.push(Part { name: "surface".into(), kind: PartKind::Crossing, subsets: vec![(Mat::Surface(tex.name.clone()), shape.surface(&rims, &tex))] });
    let (mut white, mut yellow) = (Buf::default(), Buf::default());
    shape.edges(&rims, &mut white);
    let mut guided = Vec::new();
    for (i, arm) in j.arms.iter().enumerate() {
        let (a, b) = (arm.s, arm.at(arm.limit));
        let p = &layout.plans[arm.road];
        let mut draw = Painter::new(p, vec![(a.min(b), a.max(b))]);
        (draw.white, draw.yellow) = (white, yellow);
        lane_lines(&mut draw, &layout.junctions, net);
        arm_lines(&mut draw, j, i, net);
        if j.settings.guide && arm.through && !guided.contains(&arm.road) {
            guided.push(arm.road);
            draw.windows = vec![(0.0, p.path.len())];
            let l = &p.road.lines;
            for g in p.gaps.iter().filter(|g| g.s0 <= arm.s + 0.01 && g.s1 >= arm.s - 0.01) {
                // Lücken zweier Ecken einer Einmündung schließen in der Mitte aneinander an
                if [l.left, l.right][g.side] != LineStyle::None {
                    draw.line(LineStyle::Dashed, g.s0, g.s1, &|s| SIGN[g.side] * (p.core(s, g.side) - l.inset - l.width * 0.5), l.width, (1.5, 1.5), false);
                }
            }
        }
        (white, yellow) = (draw.white, draw.yellow);
    }
    let subsets: Vec<_> = [(Mat::White, white), (Mat::Yellow, yellow)].into_iter().filter(|(_, b)| !b.is_empty()).collect();
    if !subsets.is_empty() {
        out.parts.push(Part { name: "markings".into(), kind: PartKind::Lines, subsets });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eine Ecke genau um die Toleranz neben dem Knick galt als „auf dem Knick“, der Knick aber als noch zu teilen:
    /// Dasselbe Dreieck kam endlos wieder, bis der Speicher voll war.
    #[test]
    fn corners_at_the_fold_tolerance_do_not_split_forever() {
        for fold in -8..=8 {
            for edge in [fold as f32 - 1e-3, fold as f32 + 1e-3] {
                for ulp in -4i32..=4 {
                    let y = f32::from_bits((edge.to_bits() as i32 + ulp) as u32);
                    for (b, c) in [(0.4, 0.6), (-0.4, -0.6), (-0.5, 0.5), (1.7, -1.2)] {
                        let mut pts = vec![Vec2::ZERO, Vec2::X, Vec2::Y];
                        let mut places = vec![Vec2::new(0.0, y), Vec2::new(1.0, fold as f32 + b), Vec2::new(0.0, fold as f32 + c)];
                        let tris = split_at_folds(&mut pts, &mut places, vec![[0, 1, 2]]);
                        let area: f32 = tris.iter().map(|t| (pts[t[1]] - pts[t[0]]).perp_dot(pts[t[2]] - pts[t[0]]) * 0.5).sum();
                        assert!((area - 0.5).abs() < 1e-4, "Fläche {area} bei {y}");
                        for t in &tris {
                            let v = t.map(|i| places[i].y);
                            let crossed = (-12..=12).any(|f| v.iter().any(|&v| v < f as f32 - 2e-3) && v.iter().any(|&v| v > f as f32 + 2e-3));
                            assert!(!crossed, "Dreieck {v:?} liegt über einem Knick");
                        }
                    }
                }
            }
        }
    }
}
