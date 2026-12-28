//! Kreuzung als eigenes Bauteil: eine geschlossene Fläche zwischen allen Zufahrten mit durchgehenden Randlinien. Die
//! Straßen enden an ihrem Rand, ihre Splines laufen unverändert hindurch.

use glam::{Vec2, Vec3};

use super::ground::mouth_height;
use super::layout::{side_of, Arm, JunctionInfo, Layout, Plan, SIGN};
use super::mesh::{arm_lines, lane_lines, paint_ribbon, Buf, Mat, Painter, Part, PartKind, RoadMesh};
use super::path::{right, Path};
use super::walk::{arc, end, End};
use super::{LineStyle, Network};

const STEP: f32 = 0.5;
/// So viele Schritte vor einer Einmündung mit losem Belag endet die Randlinie.
const DIRTY: usize = 2;

/// Fahrbahnrand zwischen zwei benachbarten Zufahrten, von außen an `a` nach außen an `b`. Die Fläche liegt rechts.
pub(super) struct Rim {
    pub a: usize,
    pub b: usize,
    /// Seite der Spline an `a` und `b`.
    pub side: [usize; 2],
    pub pts: Vec<Vec2>,
    /// Punkte, zwischen denen der Rand um die Ecke läuft. Ohne Ecke: Anfang und Ende.
    pub bend: [usize; 2],
    /// Kreisverkehr: zwischen diesen Punkten läuft der Rand am Ring entlang.
    pub ring: Option<[usize; 2]>,
}

/// Ausschnitt des Verlaufs rund um die Kreuzung, damit Projektionen schnell bleiben.
pub(super) fn near(p: &Plan, arms: &[&Arm]) -> Path {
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

pub(super) fn rims(layout: &Layout, j: &JunctionInfo) -> Vec<Rim> {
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
            return Rim { a, b, side, bend: [0, pts.len() - 1], pts, ring: None };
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
        let mut ring = None;
        let (da, db) = (-px.path.at(from).1 * x.out, py.path.at(to).1 * y.out);
        match ends.0.as_ref().zip(ends.1.as_ref()).filter(|_| j.is_roundabout()).and_then(|(e, f)| super::walk::ring_touch(j, &layout.plans, e, f)) {
            Some([t0, t1]) => {
                let r = j.ring_radius();
                let at = |t: f32| (j.pos + Vec2::from_angle(t) * r, Vec2::from_angle(t).perp());
                pts.extend(arc(pts[start], da, at(t0).0, at(t0).1));
                let first = pts.len() - 1;
                let n = ((t1 - t0) * r / STEP).ceil().max(1.0) as usize;
                pts.extend((1..=n).map(|k| at(t0 + (t1 - t0) * k as f32 / n as f32).0));
                ring = Some([first, pts.len() - 1]);
                pts.extend(arc(at(t1).0, at(t1).1, tail[0], db));
            }
            None => pts.extend(arc(pts[start], da, tail[0], db)),
        }
        let stop = pts.len() - 1;
        pts.extend(&tail[1..]);
        Rim { a, b, side, bend: [start, stop], pts, ring }
    }).collect()
}

/// Um `inset` nach innen (rechts) versetzte Linie.
pub(super) fn shifted(pts: &[Vec2], inset: impl Fn(usize) -> f32) -> Vec<Vec2> {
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
pub(super) fn triangulate(pts: &[Vec2]) -> Vec<[usize; 3]> {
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

struct Shape<'a> {
    layout: &'a Layout,
    j: &'a JunctionInfo,
    /// Je Straße: Index, Ausschnitt des Verlaufs, durchgehend.
    roads: Vec<(usize, Path, bool)>,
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
        Self { layout, j, roads }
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

    /// Randlinien: von einer Straße um die Ecke in die andere.
    fn edges(&self, net: &Network, rims: &[Rim], out: &mut Buf) {
        let loose = |arm: usize| net.road_surface(&self.layout.plans[self.j.arms[arm].road].road).loose;
        for r in rims {
            let line = |arm: usize, side: usize| {
                let l = &self.layout.plans[self.j.arms[arm].road].road.lines;
                ([l.left, l.right][side], l)
            };
            let (a, b) = (line(r.a, r.side[0]), line(r.b, r.side[1]));
            let last = r.pts.len() - 1;
            // Hat nur eine Straße Randlinien, endet die Rundung dort, wo die andere gerade weiterläuft
            let (from, to, a, b) = match (a.0 != LineStyle::None, b.0 != LineStyle::None) {
                // Wo Erde auf der Straße liegt, hört die Linie vorher auf
                (true, _) if loose(r.b) && !loose(r.a) => (0, r.bend[0].saturating_sub(DIRTY), a, a),
                (_, true) if loose(r.a) && !loose(r.b) => ((r.bend[1] + DIRTY).min(last), last, b, b),
                (true, true) => (0, last, a, b),
                (true, false) => (0, r.bend[1], a, a),
                (false, true) => (r.bend[0], last, b, b),
                _ => continue,
            };
            if to < from + 1 {
                continue;
            }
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

/// Höhe der Kreuzungsfläche.
pub(super) fn surface_height<'a>(layout: &'a Layout, j: &'a JunctionInfo) -> impl Fn(Vec2) -> f32 + 'a {
    let shape = Shape::new(layout, j);
    move |q| shape.height(q)
}

/// Fahrbahnränder der Kreuzung mit Höhe, für die Anzeige im Viewport.
pub(crate) fn outlines(layout: &Layout, j: &JunctionInfo) -> Vec<Vec<Vec3>> {
    let shape = Shape::new(layout, j);
    rims(layout, j).iter().map(|r| r.pts.iter().map(|&q| Vec3::new(q.x, shape.height(q), q.y)).collect()).collect()
}

/// Belagslagen einer Kreuzung oder eines Kreisverkehrs als einzelne Objekte, dazu die Fugen an Belagswechseln.
pub(super) fn surfaces(layout: &Layout, j: &JunctionInfo, net: &Network, rims: &[Rim], ring: Option<&Plan>, height: &dyn Fn(Vec2) -> f32) -> Vec<Part> {
    let paving = super::ways::pave(layout, j, net, rims, ring, height);
    let mut out: Vec<Part> = Vec::new();
    let mut count = [0usize; 2];
    // Lagen stapeln, bei sehr vielen dichter, damit sie unter den Linien bleiben
    let tall = [false, true].map(|over| paving.courses.iter().filter(|c| c.over == over).map(|c| c.sheet.top).sum::<f32>());
    let tight = (super::build::CROSSING_SPACE / tall[0].max(0.01)).min(1.0);
    let mut top = [0.0f32; 2];
    for c in &paving.courses {
        let n = &mut count[c.over as usize];
        *n += 1;
        let name = match (c.over, *n) {
            (true, n) => format!("dirt{n:02}"),
            (false, 1) => "surface".into(),
            (false, n) => format!("surface{n:02}"),
        };
        let kind = if c.over { PartKind::Dirt(*n as u8) } else { PartKind::Crossing(*n as u8) };
        let mut buf = Buf::default();
        let k = if c.over { 1.0 } else { tight };
        c.sheet.write(0.02 + top[c.over as usize] * k, k, &mut buf);
        top[c.over as usize] += c.sheet.top;
        out.push(Part { name, kind, subsets: vec![(Mat::Surface(c.tex.name.clone()), buf)] });
    }
    let mut seams = Buf::default();
    for line in &paving.seams {
        super::wear::seam(line, 0.16, &|q| height(q) + 0.03, &mut seams);
    }
    if !seams.is_empty() {
        out.push(Part { name: "seams".into(), kind: PartKind::Seams { over: false }, subsets: vec![(Mat::Seam, seams)] });
    }
    out
}

pub(crate) fn build_crossing(layout: &Layout, j: &JunctionInfo, net: &Network) -> RoadMesh {
    let shape = Shape::new(layout, j);
    let rims = rims(layout, j);
    let mut out = RoadMesh { parts: surfaces(layout, j, net, &rims, None, &|q| shape.height(q)), ..Default::default() };
    let (mut white, mut yellow) = (Buf::default(), Buf::default());
    shape.edges(net, &rims, &mut white);
    let mut guided = Vec::new();
    for (i, arm) in j.arms.iter().enumerate() {
        let (a, b) = (arm.s, arm.at(arm.limit));
        let p = &layout.plans[arm.road];
        let mut draw = Painter::new(p, vec![(a.min(b), a.max(b))]);
        (draw.white, draw.yellow) = (white, yellow);
        lane_lines(&mut draw, &layout.junctions, net);
        arm_lines(&mut draw, layout, j, i, net);
        if arm.through && !guided.contains(&arm.road) {
            guided.push(arm.road);
            draw.windows = vec![(0.0, p.path.len())];
            draw.across_mouths(layout, j, net, |g| g.s0 <= arm.s + 0.01 && g.s1 >= arm.s - 0.01);
        }
        (white, yellow) = (draw.white, draw.yellow);
    }
    let subsets: Vec<_> = [(Mat::White, white), (Mat::Yellow, yellow)].into_iter().filter(|(_, b)| !b.is_empty()).collect();
    if !subsets.is_empty() {
        out.parts.push(Part { name: "markings".into(), kind: PartKind::Lines, subsets });
    }
    out
}
