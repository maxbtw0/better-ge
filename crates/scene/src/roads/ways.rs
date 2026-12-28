//! Belag der Kreuzungen und Kreisverkehre aus überlappenden Lagen:
//! 1. Eine schlichte Unterlage, damit zwischen zwei auslaufenden Lagen kein Gras durchscheint.
//! 2. Die Hauptstraße läuft als Band ungebrochen durch.
//! 3. Jede Einmündung läuft als Band bis in die Hauptstraße. Wo ihr eigener Belag beginnt und wie hart, ist einstellbar.
//! 4. Rundungen: Asphalt läuft in Richtung der Einmündung weiter, nur ein schmaler Streifen folgt dem Rand. Bei losem
//!    Belag und großen Radien folgt alles dem Rand wie Fahrspuren.
//!
//! Lagen, die aneinander anschließen, benutzen dieselben Texturabschnitte ([`super::pave::cells`]).

use std::collections::HashMap;

use glam::Vec2;

use super::crossing::Rim;
use super::layout::{smooth, Arm, JunctionInfo, Layout, Plan, SIGN};
use super::mesh::FADE;
use super::pave::{bands, cells, lerp, noise, rim_width, ring_cells, sample, window, Edge, Sheet, Spot, STEP};
use super::path::{right, Path};
use super::walk::arc;
use super::{ArmSettings, Blending, Flow, Network, Surface};

/// So weit deckt eine Einmündung die Hauptstraße hinter deren Rand voll ab (m).
const MOUTH: f32 = 0.5;
/// So breit folgt Asphalt in Rundungen dem Fahrbahnrand (m).
const RIM: f32 = 2.8;
/// Ab diesem Radius folgt auch Asphalt der Kurve (m).
const WIDE: f32 = 14.0;

/// Lage im Bild einer Straße: Bogenlänge `u = u0 + du · s`.
#[derive(Clone, Copy)]
pub(super) struct Frame {
    seed: i32,
    u0: f32,
    du: f32,
}

/// Stück eines Wegs mit den Maßen einer Straße. Bogenlänge dort: `at + dir · (s − from)`.
struct Piece<'a> {
    plan: &'a Plan,
    at: f32,
    dir: f32,
    from: f32,
}

impl Piece<'_> {
    fn s(&self, s: f32) -> f32 {
        self.at + self.dir * (s - self.from)
    }

    fn core(&self, s: f32, side: usize) -> f32 {
        self.plan.core(self.s(s), if self.dir > 0.0 { side } else { 1 - side })
    }

    fn frame(&self) -> Frame {
        Frame { seed: seed(self.plan), u0: self.at - self.dir * self.from, du: self.dir }
    }
}

pub(super) fn seed(p: &Plan) -> i32 {
    100 + p.road.id as i32 * 37
}

/// Straße in der Kreuzung. Die Hauptstraße kann aus den Enden zweier Straßen bestehen, dann mit einem Bogen verbunden.
pub(super) struct Way<'a> {
    path: Path,
    pieces: Vec<Piece<'a>>,
    /// Lage der Kreuzungsmitte.
    centre: f32,
    /// Richtung der Zufahrt, bei der Hauptstraße ohne Bedeutung.
    out: f32,
}

impl<'a> Way<'a> {
    pub fn road(plan: &'a Plan) -> Self {
        Self::part(plan, plan.path.clone(), 0.0, 1.0)
    }

    fn part(plan: &'a Plan, path: Path, centre: f32, out: f32) -> Self {
        Self { path, pieces: vec![Piece { plan, at: 0.0, dir: 1.0, from: 0.0 }], centre, out }
    }

    /// Verbindet zwei Zufahrten verschiedener Straßen durch einen Bogen ab `reach` Metern vor der Mitte.
    fn joined(layout: &'a Layout, a: &Arm, b: &Arm, reach: f32, length: f32) -> Option<Self> {
        let (pa, pb) = (&layout.plans[a.road], &layout.plans[b.road]);
        let walk = |p: &Plan, arm: &Arm| -> Vec<Vec2> {
            let n = (length - reach).max(1.0).ceil() as usize;
            (0..=n).map(|k| p.path.at(arm.at(reach + (length - reach) * k as f32 / n as f32)).0).collect()
        };
        let (mut first, last) = (walk(pa, a), walk(pb, b));
        first.reverse();
        let split = first.len() - 1;
        let ((qa, da), (qb, db)) = (pa.path.at(a.at(reach)), pb.path.at(b.at(reach)));
        let bow = arc(qa, -da * a.out, qb, db * b.out);
        let end = split + bow.len();
        first.extend(bow);
        first.extend(&last[1..]);
        let path = Path::from_points(first.iter().enumerate().map(|(i, q)| (glam::Vec3::new(q.x, 0.0, q.y), i as f32)).collect(), false)?;
        // Punkte können zusammenfallen, deshalb über den Parameter suchen
        let (sa, sb) = (path.s_at(split as f32), path.s_at(end as f32));
        let pieces = vec![Piece { plan: pa, at: a.at(reach), dir: -a.out, from: sa }, Piece { plan: pb, at: b.at(reach), dir: b.out, from: sb }];
        Some(Self { path, pieces, centre: (sa + sb) * 0.5, out: 1.0 })
    }

    pub fn frame(&self) -> Frame {
        self.pieces[0].frame()
    }

    fn range(&self) -> (f32, f32) {
        (self.path.s[0], self.path.s[self.path.s.len() - 1])
    }

    fn mix(&self, s: f32, f: impl Fn(&Piece) -> f32) -> f32 {
        match &self.pieces[..] {
            [a, b] => match smooth((s - self.centre + 6.0) / 12.0) {
                0.0 => f(a),
                1.0 => f(b),
                k => lerp(f(a), f(b), k),
            },
            all => f(&all[0]),
        }
    }

    /// Halbe Breite ohne Verbreiterungen.
    fn half(&self, s: f32) -> f32 {
        self.mix(s, |p| p.plan.half())
    }

    fn core(&self, s: f32, side: usize) -> f32 {
        self.mix(s, |p| p.core(s, side))
    }

    /// Achspunkt und Richtung, über die Enden gerade verlängert.
    fn at(&self, s: f32) -> (Vec2, Vec2) {
        let (a, b) = self.range();
        let s = if self.path.closed { s.rem_euclid(b) } else { s };
        let (q, d) = self.path.at(s);
        (q + d * (s - s.clamp(a, b)), d)
    }

    fn point(&self, s: f32, lat: f32) -> Vec2 {
        let (q, d) = self.at(s);
        q + right(d) * lat
    }

    fn rim(&self, s: f32, side: usize) -> Vec2 {
        self.point(s, SIGN[side] * self.core(s, side))
    }

    /// Bogenlänge und seitliche Lage (rechts positiv), über die Enden gerade verlängert.
    fn project(&self, q: Vec2) -> (f32, f32) {
        let p = &self.path;
        let mut best = (f32::MAX, 0.0, 0.0);
        let last = p.p.len() - 2;
        for i in 0..=last {
            let (a, d) = (p.p[i], p.p[i + 1] - p.p[i]);
            let (lo, hi) = (if i == 0 && !p.closed { f32::MIN } else { 0.0 }, if i == last && !p.closed { f32::MAX } else { 1.0 });
            let f = ((q - a).dot(d) / d.length_squared()).clamp(lo, hi);
            let e = q - a - d * f;
            if e.length_squared() < best.0 {
                best = (e.length_squared(), p.s[i] + (p.s[i + 1] - p.s[i]) * f, right(d).dot(e).signum() * e.length());
            }
        }
        (best.1, best.2)
    }

    /// Abstand von der Kreuzungsmitte entlang der Zufahrt.
    fn away(&self, s: f32) -> f32 {
        (s - self.centre) * self.out
    }

    fn s(&self, away: f32) -> f32 {
        self.centre + self.out * away
    }
}

fn side_index(lat: f32) -> usize {
    (lat > 0.0) as usize
}

/// Umgebung eines Bands.
pub(super) struct Band<'a> {
    pub tex: &'a Surface,
    pub blend: &'a Blending,
    /// Anteil des Belags an einem Punkt mit Bogenlänge und seitlicher Lage.
    pub alpha: &'a dyn Fn(Vec2, f32, f32) -> f32,
    pub height: &'a dyn Fn(Vec2, f32) -> f32,
    pub cut: Option<Edge<'a>>,
    /// Zusätzliche Grenzen von Netzstücken, damit freie Strecken nicht das Netz der Kreuzung übernehmen.
    pub splits: Vec<f32>,
}

fn stations(a: f32, b: f32, step: f32) -> Vec<f32> {
    let n = ((b - a) / step).ceil().max(1.0) as usize;
    (0..=n).map(|k| lerp(a, b, k as f32 / n as f32)).collect()
}

/// Band entlang einer Straße, dazu Streifen für Verbreiterungen. Diese sind am Fahrbahnrand ausgerichtet, damit weder
/// Maßstab der Textur noch Seitenstreifen sich mit der Breite ändern.
pub(super) fn ribbon(way: &Way, frame: Frame, a: f32, b: f32, band: &Band) -> Sheet {
    let mut out = Sheet::default();
    if b - a < 0.05 {
        return out;
    }
    let (tex, blend) = (band.tex, band.blend);
    let u = |s: f32| frame.u0 + frame.du * s;
    let local = |x: f32| (x - frame.u0) * frame.du;
    let n = (2.0 * way.half(a).max(way.half(b)) / 0.75).ceil().max(4.0) as usize;
    let (u0, u1) = (u(a).min(u(b)), u(a).max(u(b)));
    let list = if way.path.closed { ring_cells(blend, tex, frame.seed, b) } else { cells(blend, tex, frame.seed, u0, u1) };
    let cut = band.cut.as_ref();
    for c in list {
        let inner = [c.ramped(), c.next()].into_iter().chain(band.splits.iter().map(|&s| u(s)));
        let mut marks = vec![c.a.max(u0), c.end.min(u1)];
        if marks[1] - marks[0] < 0.05 {
            continue;
        }
        marks.extend(inner.filter(|x| *x > c.a.max(u0) + 0.05 && *x < c.end.min(u1) - 0.05));
        marks.sort_by(f32::total_cmp);
        for w in marks.windows(2) {
            let step = if w[1] <= c.ramped() + 0.01 { 0.5 } else { 0.9 };
            let along: Vec<f32> = stations(w[0], w[1], step);
            let ss: Vec<f32> = along.iter().map(|&x| local(x)).collect();
            let spot = |s: f32, x: f32, lat: f32, v: f32, share: f32, fixed: bool, rank: usize| {
                let q = way.point(s, lat);
                Spot { q, h: (band.height)(q, s), uv: c.uv(tex, x, v, fixed), a: if share > 0.0 { share * c.on(x) * (band.alpha)(q, s, lat) } else { 0.0 }, up: c.up(x) + rank as f32 * STEP }
            };
            let sections: Vec<_> = ss.iter().map(|&s| bands(tex, 2.0 * way.half(s), n)).collect();
            for k in 0..sections[0].len() {
                let across: Vec<f32> = sections[0][k].iter().map(|c| c.0).collect();
                let rows: Vec<Vec<Spot>> = ss.iter().zip(&along).zip(&sections).map(|((&s, &x), sec)| {
                    let half = way.half(s);
                    sec[k].iter().map(|&(o, v, m)| spot(s, x, frame.du * (o - half), v, m, k > 0, (k > 0) as usize)).collect()
                }).collect();
                // Die Höhe steht schon in `up`
                out.top = 0.0;
                out.lattice(&rows, &along, &across, cut, tex, blend.detail);
            }
            for side in 0..2 {
                // Seite im Bild der Straße
                let shown = if frame.du > 0.0 { side } else { 1 - side };
                let extra = |s: f32| way.core(s, side) - way.half(s);
                let mut i = 0;
                while i < ss.len() {
                    let mut j = i;
                    while j < ss.len() && extra(ss[j]) > 0.01 {
                        j += 1;
                    }
                    if j == i {
                        i += 1;
                        continue;
                    }
                    let run = i.saturating_sub(1)..(j + 1).min(ss.len());
                    i = j + 1;
                    if run.len() < 2 {
                        continue;
                    }
                    for k in [Some(0), tex.edge.map(|_| 1 + shown)].into_iter().flatten() {
                        let rows: Vec<Vec<Spot>> = run.clone().map(|r| {
                            let s = ss[r];
                            let (half, more) = (way.half(s), extra(s).max(0.0));
                            let full = 2.0 * half;
                            let w = rim_width(tex, full);
                            let reach = (more + w).max(FADE + 0.06) + 0.6;
                            let columns = if k > 0 {
                                let w = w.max(FADE);
                                vec![0.0, FADE, (w * 0.55).max(FADE), w]
                            } else {
                                [0.0, FADE].into_iter().chain((1..=6).map(|j| lerp(FADE, reach - 0.6, j as f32 / 6.0))).chain([reach]).collect()
                            };
                            columns.into_iter().map(|d| {
                                let (v, m) = sample(&sections[r][k], if shown == 0 { d } else { full - d }, k == 0);
                                let soft = if k > 0 { 1.0 } else { smooth((reach - d) / 0.6) };
                                spot(s, along[r], SIGN[side] * (half + more - d), v, m * soft * smooth(more / 0.15), k > 0, 2 + (k > 0) as usize)
                            }).collect()
                        }).collect();
                        let across: Vec<f32> = (0..rows[0].len()).map(|k| k as f32).collect();
                        out.top = 0.0;
                        out.lattice(&rows, &along[run.clone()], &across, cut, tex, blend.detail);
                    }
                }
            }
        }
    }
    out.top = out.spots.iter().map(|s| s.up + STEP).fold(0.0, f32::max);
    out
}

/// Rundung zwischen der Straße `way` und der stärkeren `other`.
struct Corner {
    way: usize,
    side: usize,
    s: f32,
    other: usize,
    other_side: usize,
    other_s: f32,
    /// Richtung auf `other`, in der ihr Rand weiterläuft.
    onward: f32,
    /// Vom Rand von `way` zum Rand von `other`.
    pts: Vec<Vec2>,
    /// +1: Fläche rechts der Punkte.
    turn: f32,
    radius: f32,
}

/// Entfernung zum nächsten Fahrbahnrand, über Zellen beschleunigt.
struct RimField(HashMap<(i32, i32), Vec<[Vec2; 2]>>);

impl RimField {
    const CELL: f32 = 2.0;

    fn key(q: Vec2) -> (i32, i32) {
        ((q.x / Self::CELL).floor() as i32, (q.y / Self::CELL).floor() as i32)
    }

    fn new<'a>(lines: impl IntoIterator<Item = &'a [Vec2]>) -> Self {
        let mut map: HashMap<_, Vec<[Vec2; 2]>> = HashMap::new();
        for w in lines.into_iter().flat_map(|l| l.windows(2)) {
            let (x, y) = Self::key((w[0] + w[1]) * 0.5);
            for (i, j) in (-1..=1).flat_map(|i| (-1..=1).map(move |j| (i, j))) {
                map.entry((x + i, y + j)).or_default().push([w[0], w[1]]);
            }
        }
        Self(map)
    }

    /// 0 am Rand, 1 ab [`FADE`] daneben.
    fn fade(&self, q: Vec2) -> f32 {
        let near = self.0.get(&Self::key(q)).into_iter().flatten().map(|[a, b]| {
            let e = *b - *a;
            (*a + e * ((q - *a).dot(e) / e.length_squared().max(1e-9)).clamp(0.0, 1.0)).distance(q)
        });
        (near.fold(4.0, f32::min) / FADE).min(1.0)
    }
}

/// Eine Lage der Kreuzung.
pub(super) struct Course {
    pub tex: Surface,
    pub sheet: Sheet,
    /// Loser Belag auf festem: liegt über den Linien.
    pub over: bool,
}

pub(super) struct Paving {
    /// Von unten nach oben.
    pub courses: Vec<Course>,
    /// Bitumenfugen an Belagswechseln.
    pub seams: Vec<Vec<Vec2>>,
}

struct Branch<'a> {
    tex: Surface,
    set: ArmSettings,
    /// Seite der Hauptstraße.
    side: usize,
    /// Rand der Hauptstraße, gezählt ab der Mitte.
    rim: f32,
    arm: &'a Arm,
}

/// Beginn eines Belags: unter `lo` nichts, ab `hi` ganz; `rough` = Unregelmäßigkeit.
#[derive(Clone, Copy)]
struct Start {
    lo: f32,
    hi: f32,
    rough: f32,
    /// Zählt nur vom Rand der Hauptstraße, nicht entlang der Zufahrt.
    mouth: bool,
}

impl Start {
    fn new(a: &ArmSettings) -> Self {
        let soft = a.soft.clamp(0.05, 50.0);
        Self { lo: a.cut - soft * 0.5, hi: a.cut + soft * 0.5, rough: (soft * 0.5).min(1.0), mouth: false }
    }
}

struct Site<'a> {
    j: &'a JunctionInfo,
    blend: &'a Blending,
    height: &'a dyn Fn(Vec2) -> f32,
    /// Hauptstraße zuerst, dann die Einmündungen, stärkste zuerst.
    ways: Vec<Way<'a>>,
    branches: Vec<Branch<'a>>,
    corners: Vec<Corner>,
    rims: RimField,
    outline: Vec<Vec2>,
    /// Innenkante eines Kreisrings.
    hole: Option<f32>,
    core: Surface,
}

fn signed_area(p: &[Vec2]) -> f32 {
    (0..p.len()).map(|i| p[i].perp_dot(p[(i + 1) % p.len()])).sum()
}

/// Weniger Punkte, höchstens `off` Meter daneben.
pub(super) fn coarse(pts: &[Vec2], off: f32) -> Vec<Vec2> {
    let mut out = vec![pts[0]];
    let mut a = 0;
    while a + 1 < pts.len() {
        let mut b = a + 1;
        for k in a + 2..pts.len() {
            let d = (pts[k] - pts[a]).normalize_or_zero();
            if pts[a + 1..k].iter().any(|q| d.perp_dot(*q - pts[a]).abs() > off) {
                break;
            }
            b = k;
        }
        out.push(pts[b]);
        a = b;
    }
    out
}

impl Site<'_> {
    fn wobble(&self, q: Vec2, seed: i32) -> f32 {
        (noise(q, 4.0, seed) - 0.5) * 3.0 * self.blend.wobble.clamp(0.0, 3.0)
    }

    fn inside(&self, q: Vec2) -> bool {
        let p = &self.outline;
        let mut on = false;
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + p.len() - 1) % p.len()]);
            if (a.y > q.y) != (b.y > q.y) && q.x < (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x {
                on = !on;
            }
        }
        on && self.hole.is_none_or(|r| q.distance(self.j.pos) > r)
    }

    fn solid(&self, q: Vec2) -> f32 {
        let a = self.rims.fade(q);
        if a > 0.0 && self.inside(q) { a } else { 0.0 }
    }

    /// Tiefe innerhalb der Hauptstraße, vom Rand auf `side` aus gezählt.
    fn depth(&self, q: Vec2, side: usize) -> f32 {
        let (s, lat) = self.ways[0].project(q);
        self.ways[0].core(s, side) - SIGN[side] * lat
    }

    /// Tiefe innerhalb der Straße `t` ab ihrem Rand auf `side`, als auslaufende Deckkraft einer Lage darüber.
    fn beyond(&self, t: &Way, s: f32, depth: f32, side: usize, q: Vec2) -> f32 {
        let h = t.core(s, side);
        1.0 - smooth((depth + self.wobble(q, 23) - h * 0.25) / self.width().min(h * 0.7).max(0.1))
    }

    fn width(&self) -> f32 {
        self.blend.width.clamp(0.1, 20.0)
    }

    /// Schwächere Einmündung blendet in jeder stärkeren aus.
    fn under(&self, i: usize, q: Vec2, skip: Option<usize>) -> f32 {
        (1..i).filter(|&t| Some(t) != skip).map(|t| {
            let way = &self.ways[t];
            let (s, lat) = way.project(q);
            if way.away(s) < 0.0 {
                return 1.0;
            }
            let side = side_index(lat);
            self.beyond(way, s, way.core(s, side) - lat.abs(), side, q)
        }).product()
    }

    /// Abstand zur Hauptstraße: am Rand entlang gemessen, bei weit entferntem `cut` quer zur Einmündung.
    fn away(&self, i: usize, q: Vec2) -> f32 {
        let b = &self.branches[i - 1];
        let near = -self.depth(q, b.side);
        match smooth((b.set.cut - 2.0) / 5.0) {
            0.0 => near,
            far => lerp(near, self.ways[i].away(self.ways[i].project(q).0) - b.rim, far),
        }
    }

    fn field(&self, i: usize, c: Start, q: Vec2, shift: f32) -> f32 {
        let base = if c.mouth { -self.depth(q, self.branches[i - 1].side) } else { self.away(i, q) };
        base - shift - self.wobble(q, 11) * c.rough
    }

    /// Wo eine durchgezogene Randlinie unter dem Schmutz liegt, scheint sie an einzelnen Stellen durch.
    fn worn(&self, i: usize, q: Vec2) -> f32 {
        let b = &self.branches[i - 1];
        if !b.set.line {
            return 1.0;
        }
        let d = self.depth(q, b.side);
        1.0 - 0.45 * smooth((d - 0.1) / 0.2) * smooth((1.2 - d) / 0.5)
    }

    fn underlay(&self) -> Vec<Vec<Vec2>> {
        let offset = |pts: &[Vec2], by: f32| -> Vec<Vec2> {
            let n = pts.len();
            (0..n).map(|i| pts[i] + right((pts[(i + 1).min(n - 1)] - pts[i.saturating_sub(1)]).normalize_or(Vec2::X)) * by).collect()
        };
        self.corners.iter().map(|c| {
            let (r, t) = (&self.ways[c.way], &self.ways[c.other]);
            let mut poly = offset(&c.pts, 0.35 * c.turn);
            let axis = |w: &Way, a: f32, b: f32| (0..25).map(|k| w.at(lerp(a, b, k as f32 / 24.0)).0).collect::<Vec<_>>();
            let to = if c.other == 0 {
                let at = t.project(r.point(r.s(self.branches[c.way - 1].rim), 0.0)).0;
                let len = t.path.len();
                if t.path.closed { at + ((c.other_s - at) / len).round() * len } else { at }
            } else {
                t.centre
            };
            poly.extend(axis(t, c.other_s, to));
            poly.extend(axis(r, r.s(0.0), c.s));
            poly
        }).collect()
    }

    /// Schlichte Fläche mit gerader Textur quer über `poly`.
    fn plain(&self, poly: &[Vec2]) -> Sheet {
        let mut out = Sheet::default();
        let mut p = coarse(poly, 0.12);
        p.dedup_by(|a, b| a.distance(*b) < 0.02);
        while p.len() > 3 && p[0].distance(p[p.len() - 1]) < 0.02 {
            p.pop();
        }
        if p.len() < 3 {
            return out;
        }
        if signed_area(&p) < 0.0 {
            p.reverse();
        }
        let tex = &self.core;
        let (o, d) = self.ways[0].at(self.ways[0].centre);
        let place = |q: Vec2| Vec2::new((q - o).dot(d), (q - o).dot(right(d)));
        let (lo, hi) = p.iter().map(|&q| place(q).y).fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(y), b.max(y)));
        let share = (tex.road[1] - tex.road[0]).abs().max(0.01);
        let span = (share * tex.repeat).max(hi - lo) / share / 0.9;
        let spots = p.iter().map(|&q| {
            let l = place(q);
            Spot { q, h: (self.height)(q), uv: super::mesh::uv(tex, l.x, (tex.road[0] + tex.road[1]) * 0.5 + (l.y - (lo + hi) * 0.5) / span), a: 1.0, up: 0.0 }
        }).collect();
        out.add(spots, super::crossing::triangulate(&p), None, tex, 0.0);
        out
    }

    /// Belag folgt dem Rand der Rundung, am Ansatz mit denselben Bildkoordinaten wie das Band.
    fn sweep(&self, c: &Corner, tex: &Surface, flow: Flow, alpha: &dyn Fn(Vec2, f32) -> f32, cut: Option<&Edge>) -> Sheet {
        let mut out = Sheet::default();
        let (r, t) = (&self.ways[c.way], &self.ways[c.other]);
        let frame = r.frame();
        let half = r.core(c.s, c.side);
        let full = 2.0 * r.half(c.s);
        const LEAD: f32 = 3.5;
        let mut pts = c.pts.clone();
        let corner = pts.len() - 1;
        // Über den Ansatz an der anderen Straße hinaus, dort läuft die Lage aus
        pts.extend((1..=(LEAD / 0.5) as usize).map(|k| t.rim(c.other_s + c.onward * k as f32 * 0.5, c.other_side)));
        let n = pts.len();
        let mut dirs: Vec<Vec2> = (0..n).map(|i| (pts[(i + 1).min(n - 1)] - pts[i.saturating_sub(1)]).normalize_or(Vec2::X)).collect();
        dirs[0] = -r.at(c.s).1 * r.out;
        let normal: Vec<Vec2> = dirs.iter().map(|&d| right(d) * c.turn).collect();
        let bend = dirs[0].angle_to(dirs[corner]).abs();
        let apex = c.radius * (1.0 / (bend * 0.5).cos().max(0.12) - 1.0);
        let deep = (apex + (half * 1.9).max(self.width() + MOUTH + 1.0)).min(45.0);
        let middle = (apex * 0.6).min(2.5);
        let mut along = vec![0.0f32];
        for i in 1..n {
            along.push(along[i - 1] + (pts[i] + normal[i] * middle).distance(pts[i - 1] + normal[i - 1] * middle));
        }
        let (whole, tail) = (along[n - 1], along[corner]);
        let own = |q: Vec2| {
            let (s, lat) = r.project(q);
            let h = r.core(s, c.side);
            1.0 - smooth((h - SIGN[c.side] * lat + self.wobble(q, 31) * 0.5 - h * 0.3) / (h * 1.1))
        };
        // Jenseits der anderen Straße hat die Rundung nichts verloren: Tiefe nur von ihrem eigenen Rand aus zählen
        let beyond = |q: Vec2| {
            if c.other == 0 {
                return 1.0;
            }
            let (s, lat) = t.project(q);
            self.beyond(t, s, t.core(s, c.other_side) - SIGN[c.other_side] * lat, c.other_side, q)
        };
        let w = rim_width(tex, full);
        let lo = w.max(full * 0.04);
        let hi = full - lo;
        let (step, lap) = ((hi - lo) * 0.75, (hi - lo) * 0.25);
        let curved = tex.loose || match flow {
            Flow::Auto => c.radius >= WIDE,
            Flow::Straight => false,
            Flow::Curve => true,
        };
        let count = if curved { ((deep - hi) / step).ceil().max(0.0) as usize + 1 } else { 1 };
        let [v0, v1] = window(tex, full - 2.0 * w);
        let [r0, r1] = tex.road;
        // Vom Rand nach innen, auf derselben Seite wie beim Band
        let across = |d: f32| lerp(v0, v1, ((if c.side == 0 { d } else { full - d }) - w) / (full - 2.0 * w)).clamp(r0.min(r1), r0.max(r1));
        // Zum Ende hin schmaler werden statt stumpf aufzuhören
        let shift = |i: usize| (self.width() + MOUTH) * smooth((along[i] - tail + 3.0) / (whole - tail + 3.0));
        // Wo die Querlinien zusammenlaufen, wäre die Textur gestaucht
        let squash = |i: usize, d: f32| {
            if i < 2 {
                return 1.0;
            }
            let k = i.min(n - 2);
            let a = pts[k + 1].distance(pts[k]).max(1e-3);
            let b = (pts[k + 1] + normal[k + 1] * d - pts[k] - normal[k] * d).dot(dirs[k]);
            smooth((b / a - 0.4) / 0.3)
        };
        // Ausklang entlang des Rands der anderen Straße, gilt für jeden Streifen
        let cover = |q: Vec2, i: usize| {
            let a = self.solid(q);
            let a = if a > 0.0 { a * beyond(q) * alpha(q, shift(i)) } else { 0.0 };
            if a < 0.002 {
                0.0
            } else if along[i] > tail + 1.0 {
                a * (1.0 - smooth((along[i] - tail - 1.0) / (whole - tail - 1.0)))
            } else {
                a
            }
        };
        let u = |s: f32| frame.u0 + frame.du * s;
        // Asphalt: neben dem Band der Einmündung weitere gerade Bahnen in ihrer Richtung, jede im Maßstab der Textur und aus
        // eigenen Abschnitten: Gleiche Stellen liegen so nie nebeneinander
        if !curved {
            struct Knot {
                q: Vec2,
                h: f32,
                u: f32,
                out: f32,
                ramp: f32,
                a: f32,
            }
            let m = (deep / 0.75).ceil().max(3.0) as usize;
            let width = (r1 - r0).abs() * tex.repeat * 0.92;
            let soft = (width * 0.24).min(1.8);
            let pitch = width - 2.0 * soft;
            let grid: Vec<Vec<Knot>> = (0..n).map(|i| (0..=m).map(|j| {
                let d = deep * j as f32 / m as f32;
                let q = pts[i] + normal[i] * d;
                let (s, lat) = r.project(q);
                let ramp = smooth(along[i] / 6.0);
                let a = cover(q, i);
                Knot { q, h: (self.height)(q), u: u(s), out: SIGN[c.side] * lat - (half - w * ramp), ramp, a: if a > 0.0 { a * squash(i, d) } else { 0.0 } }
            }).collect()).collect();
            let shown = || grid.iter().flatten().filter(|g| g.a > 0.0);
            let far = shown().map(|g| g.out).fold(f32::MIN, f32::max);
            let (u0, u1) = shown().fold((f32::MAX, f32::MIN), |(a, b), g| (a.min(g.u), b.max(g.u)));
            let mut k = 0;
            while k as f32 * pitch < far + soft && k < 40 {
                let from = k as f32 * pitch;
                // Ab hier liegt die nächste Bahn voll darüber
                let covered = from + pitch + soft + 1.6;
                for cell in cells(self.blend, tex, frame.seed + 11 * (k + 1) + 5 * c.side as i32, u0, u1) {
                    let rows: Vec<Vec<Spot>> = grid.iter().map(|row| row.iter().map(|g| {
                        let x = g.out - from;
                        let lead = if k > 0 { soft } else { (soft * g.ramp).max(0.05) };
                        let rough = if k > 0 { (noise(g.q, 2.6, k + 40) - 0.5) * 1.4 } else { 0.0 };
                        let hidden = g.a <= 0.0 || g.u < cell.a || g.u > cell.end || g.out > covered;
                        let a = if hidden { 0.0 } else { g.a * smooth((x + lead + rough) / lead) * cell.on(g.u) };
                        Spot { q: g.q, h: g.h, uv: cell.uv(tex, g.u, r0 + (r1 - r0) * (0.04 + 0.92 * (x + soft) / width).clamp(0.0, 1.0), false), a, up: 0.0 }
                    }).collect()).collect();
                    out.rows(&rows, cut, tex, self.blend.detail);
                }
                k += 1;
            }
        }
        let band = RIM.max(w).min(deep);
        let mut strip = |columns: &[(f32, f32, f32)], k: i32, fade_in: Option<f32>, fixed: bool| {
            let us: Vec<f32> = along.iter().map(|x| u(c.s - r.out * x)).collect();
            let grid: Vec<Vec<(Vec2, f32, f32, f32)>> = (0..n).map(|i| columns.iter().map(|&(d, v, m)| {
                let q = pts[i] + normal[i] * d;
                let mut a = if m > 0.0 { m * cover(q, i) } else { 0.0 };
                if a > 0.0 {
                    a *= squash(i, d) * own(q);
                    if !curved {
                        a *= 1.0 - smooth((d + self.wobble(q, 61) * 0.6 - band * 0.25) / (band * 0.75));
                    }
                    if let Some(f) = fade_in {
                        a *= smooth((d - f) / lap);
                    }
                }
                (q, (self.height)(q), v, a)
            }).collect()).collect();
            let (u0, u1) = (us[0].min(us[n - 1]), us[0].max(us[n - 1]));
            for cell in cells(self.blend, tex, frame.seed + 7 * k, u0, u1) {
                let rows: Vec<Vec<Spot>> = grid.iter().zip(&us).map(|(row, &u)| row.iter().map(|&(q, h, v, a)| {
                    let a = if a <= 0.0 || u < cell.a || u > cell.end { 0.0 } else { a * cell.on(u) };
                    Spot { q, h, uv: cell.uv(tex, u, v, fixed), a, up: 0.0 }
                }).collect()).collect();
                out.rows(&rows, cut, tex, self.blend.detail);
            }
        };
        let columns = |a: f32, b: f32, k: usize| -> Vec<(f32, f32, f32)> {
            let m = ((b - a) / 0.75).ceil().max(2.0) as usize;
            (0..=m).map(|j| lerp(a, b, j as f32 / m as f32)).map(|d| (d, across(d - k as f32 * step), 1.0)).collect()
        };
        let mut first = vec![(0.0, across(0.0), 1.0)];
        first.extend(columns(FADE, if curved { deep.min(hi) } else { band }, 0));
        strip(&first, 0, None, false);
        if let Some([e0, e1]) = tex.edge {
            let k = 0.55f32.max(FADE / w);
            strip(&[(0.0, e0, 1.0), (FADE, lerp(e0, e1, FADE / w), 1.0), (w * k, lerp(e0, e1, k), 1.0), (w, e1, 0.0)], 0, None, true);
        }
        for k in 1..count {
            let from = k as f32 * step;
            strip(&columns(from + lo, deep.min(from + hi), k), k as i32, Some(from + lo), false);
        }
        out
    }

    /// Fuge quer über eine Einmündung am Beginn ihres Belags.
    fn seam(&self, i: usize, out: &mut Vec<Vec<Vec2>>) {
        let (way, cut) = (&self.ways[i], self.branches[i - 1].set.cut);
        let edge = |side: usize| way.core(way.s(0.0), side) + 25.0;
        let (lo, hi) = (-edge(0), edge(1));
        let mut part = Vec::new();
        for k in 0..=((hi - lo) / 0.4) as usize {
            let lat = lo + k as f32 * 0.4;
            let (mut x, mut y) = (-30.0f32, 60.0f32);
            for _ in 0..22 {
                let m = (x + y) * 0.5;
                if self.away(i, way.point(way.s(m), lat)) < cut { x = m } else { y = m }
            }
            let q = way.point(way.s(x), lat);
            if (self.away(i, q) - cut).abs() < 0.05 && self.solid(q) > 0.0 && self.under(i, q, None) > 0.5 {
                part.push(q);
            } else if part.len() > 2 {
                out.push(std::mem::take(&mut part));
            } else {
                part.clear();
            }
        }
        if part.len() > 2 {
            out.push(part);
        }
    }
}

/// Die beiden Zufahrten der Hauptstraße: die durchgehenden, sonst die geradesten der höchsten Art.
fn main_pair(layout: &Layout, j: &JunctionInfo) -> (usize, usize) {
    let through: Vec<usize> = (0..j.arms.len()).filter(|&i| j.arms[i].through).collect();
    if let [a, b] = through[..] {
        return (a, b);
    }
    let rank = |i: usize| f32::from(layout.plans[j.arms[i].road].road.kind.rank());
    let all = (0..j.arms.len()).flat_map(|a| (a + 1..j.arms.len()).map(move |b| (a, b)));
    let score = |&(a, b): &(usize, usize)| rank(a).min(rank(b)) * 10.0 - j.arms[a].dir.dot(j.arms[b].dir);
    all.max_by(|x, y| score(x).total_cmp(&score(y)).then(y.cmp(x))).unwrap_or((0, 1))
}

/// Belag der Kreuzung. `ring`: Fahrbahn des Kreisverkehrs, sonst `None`.
pub(super) fn pave(layout: &Layout, j: &JunctionInfo, net: &Network, outlines: &[Rim], ring: Option<&Plan>, height: &dyn Fn(Vec2) -> f32) -> Paving {
    let blend = &net.blending;
    let length = j.arms.iter().map(|a| a.limit).fold(0.0, f32::max) + 30.0;
    let window = |arms: &[&Arm]| super::crossing::near(&layout.plans[arms[0].road], arms);
    // Zu welchem Weg jede Zufahrt gehört, dazu die beiden Enden der Hauptstraße (Zufahrt, Richtung)
    let mut way_of = vec![0usize; j.arms.len()];
    let mut ends: Vec<(usize, f32)> = Vec::new();
    let mut ways: Vec<Way> = Vec::new();
    match ring {
        Some(p) => ways.push(Way::road(p)),
        None => {
            let (a, b) = main_pair(layout, j);
            let (x, y) = (&j.arms[a], &j.arms[b]);
            if x.road == y.road {
                let (a, b) = if x.out < 0.0 { (a, b) } else { (b, a) };
                ways.push(Way::part(&layout.plans[x.road], window(&[x, y]), x.s, 1.0));
                ends = vec![(a, -1.0), (b, 1.0)];
            } else {
                let reach = if x.through { x.limit.min(y.limit) } else { (x.limit.min(y.limit) - 3.0).max(1.0) };
                match Way::joined(layout, x, y, reach, length) {
                    Some(w) => ways.push(w),
                    None => ways.push(Way::part(&layout.plans[x.road], window(&[x]), x.s, 1.0)),
                }
                ends = vec![(a, -1.0), (b, 1.0)];
            }
        }
    }
    let surface = |arm: &Arm| net.road_surface(&layout.plans[arm.road].road);
    let core = match (ring, j.settings.core.is_empty()) {
        (Some(p), _) => net.road_surface(&p.road),
        (_, false) => net.surface(&j.settings.core),
        _ => {
            let rank = |e: &(usize, f32)| layout.plans[j.arms[e.0].road].road.kind.rank();
            surface(&j.arms[if rank(&ends[1]) > rank(&ends[0]) { ends[1].0 } else { ends[0].0 }])
        }
    };
    let mut order: Vec<usize> = (0..j.arms.len()).filter(|i| ends.iter().all(|e| e.0 != *i)).collect();
    let rank = |i: usize| if surface(&j.arms[i]).loose { 0.0 } else { 100.0 } + layout.plans[j.arms[i].road].half();
    order.sort_by(|&a, &b| rank(b).total_cmp(&rank(a)));
    for (k, &i) in order.iter().enumerate() {
        way_of[i] = k + 1;
        let arm = &j.arms[i];
        ways.push(Way::part(&layout.plans[arm.road], window(&[arm]), arm.s, arm.out));
    }
    let branches: Vec<Branch> = order.iter().map(|&i| {
        let arm = &j.arms[i];
        let (main, way) = (&ways[0], &ways[way_of[i]]);
        let far = way.point(way.s(12.0 + if ring.is_some() { j.ring_radius() } else { 0.0 }), 0.0);
        let side = side_index(main.project(far).1);
        let depth = |x: f32| {
            let (s, lat) = main.project(way.point(way.s(x), 0.0));
            main.core(s, side) - SIGN[side] * lat
        };
        // Im Kreisel liegt auch die Mitte „innen“
        let rim = (0..1200).map(|k| k as f32 * 0.1).find(|&x| depth(x) <= 0.0).unwrap_or(0.0);
        Branch { tex: surface(arm), set: j.settings.arm(arm.road_id, arm.out > 0.0), side, rim, arm }
    }).collect();

    let mut corners = Vec::new();
    for o in outlines {
        let add = |corners: &mut Vec<Corner>, pts: Vec<Vec2>, (way, side): (usize, usize), (other, other_side): (usize, usize), onward: f32, turn: f32| {
            let n = pts.len();
            if n < 3 {
                return;
            }
            let (da, db) = (pts[1] - pts[0], pts[n - 1] - pts[n - 2]);
            let radius = pts[0].distance(pts[n - 1]) / (2.0 * (da.angle_to(db).abs() * 0.5).sin()).max(0.05);
            corners.push(Corner { way, side, s: ways[way].project(pts[0]).0, other, other_side, other_s: ways[other].project(pts[n - 1]).0, onward, pts, turn, radius: radius.min(60.0) });
        };
        let bow = |i: [usize; 2]| o.pts[i[0]..=i[1]].to_vec();
        let back = |mut p: Vec<Vec2>| { p.reverse(); p };
        let (wa, wb) = (way_of[o.a], way_of[o.b]);
        if let (Some(_), Some([x, y])) = (ring, o.ring) {
            // Zufahrt a → Ring → Zufahrt b. Der Ring läuft gegen den Umlaufsinn des Rands
            add(&mut corners, bow([o.bend[0], x]), (wa, o.side[0]), (0, 1), -1.0, 1.0);
            add(&mut corners, back(bow([y, o.bend[1]])), (wb, o.side[1]), (0, 1), 1.0, -1.0);
            continue;
        }
        if wa == 0 && wb == 0 {
            continue;
        }
        // Seite und Richtung der stärkeren Straße
        let onto = |arm: usize, way: usize, side: usize| {
            if way > 0 {
                return ((way, side), ways[way].out);
            }
            let dir = ends.iter().find(|e| e.0 == arm).map_or(1.0, |e| e.1);
            let same = ways[0].pieces.len() == 1 || dir == j.arms[arm].out;
            ((0, if same { side } else { 1 - side }), dir)
        };
        if wa > wb {
            let (other, onward) = onto(o.b, wb, o.side[1]);
            add(&mut corners, bow(o.bend), (wa, o.side[0]), other, onward, 1.0);
        } else {
            let (other, onward) = onto(o.a, wa, o.side[0]);
            add(&mut corners, back(bow(o.bend)), (wb, o.side[1]), other, onward, -1.0);
        }
    }

    // Umriss etwas über die Enden hinaus, damit die letzte Reihe jedes Bands noch darin liegt
    let mut outline = Vec::new();
    for o in outlines {
        let n = o.pts.len();
        let (da, db) = (j.arms[o.a].dir, j.arms[o.b].dir);
        outline.push(o.pts[0] + da * 1.5);
        outline.extend(&o.pts);
        outline.push(o.pts[n - 1] + db * 1.5);
    }
    let hole = ring.map(|_| j.ring_radius() - j.ring_width() - 0.01);
    let island: Vec<Vec2> = hole.map(|r| (0..=200).map(|k| j.pos + Vec2::from_angle(k as f32 / 200.0 * std::f32::consts::TAU) * r).collect()).unwrap_or_default();
    let rims = RimField::new(outlines.iter().map(|o| &o.pts[..]).chain([&island[..]]));
    let site = Site { j, blend, height, ways, branches, corners, rims, outline, hole, core: core.clone() };

    let mut courses: Vec<Course> = Vec::new();
    let mut lay = |tex: &Surface, sheet: Sheet, over: bool| {
        if sheet.tris.is_empty() {
            return;
        }
        match courses.last_mut() {
            Some(c) if c.tex.name == tex.name && c.over == over => c.sheet.append(sheet),
            _ => courses.push(Course { tex: tex.clone(), sheet, over }),
        }
    };
    // Unterlage
    let mut under = Sheet::default();
    if ring.is_some() {
        for poly in site.underlay() {
            under.append(site.plain(&poly));
        }
    } else {
        let mut poly = Vec::new();
        for o in outlines {
            // An den Zufahrten endet sie unter dem Belag, seitlich unter dessen weichem Rand
            let ends = [o.pts[0], o.pts[o.pts.len() - 1]];
            let inner = super::crossing::shifted(&o.pts, |_| 0.35);
            let inner: Vec<Vec2> = inner.into_iter().zip(&o.pts).filter(|(_, q)| ends.iter().all(|e| e.distance(**q) >= 1.0)).map(|x| x.0).collect();
            if !inner.is_empty() {
                poly.extend(coarse(&inner, 0.12));
            }
        }
        under = site.plain(&poly);
    }
    // Die großen Dreiecke folgen dem Gelände nur grob, deshalb Abstand
    under.top += 6.0 * STEP;
    lay(&core, under, false);
    // Hauptstraße
    let mut seams = Vec::new();
    let main = &site.ways[0];
    let raised = |q: Vec2, _: f32| height(q);
    let solid = |q: Vec2, _: f32, _: f32| site.solid(q);
    let limit = |k: usize| {
        let (arm, dir) = ends[k];
        let arm = &j.arms[arm];
        let q = layout.plans[arm.road].path.at(arm.at(arm.limit)).0;
        (main.project(q).0 - main.centre) * dir
    };
    if ring.is_some() {
        let sheet = ribbon(main, main.frame(), 0.0, main.path.len(), &Band { tex: &core, blend, alpha: &solid, height: &raised, cut: None, splits: Vec::new() });
        lay(&core, sheet, false);
    } else {
        struct End<'a> {
            dir: f32,
            limit: f32,
            reach: f32,
            tex: Surface,
            set: ArmSettings,
            start: Start,
            piece: &'a Piece<'a>,
            on: bool,
        }
        let list: Vec<End> = (0..2).map(|k| {
            let (i, dir) = ends[k];
            let arm = &j.arms[i];
            let limit = limit(k);
            let reach = site.corners.iter().filter(|c| c.other == 0).map(|c| (c.other_s - main.centre) * dir).fold(3.0, f32::max).min(limit);
            let set = j.settings.arm(arm.road_id, arm.out > 0.0);
            let tex = surface(arm);
            // Andere Straße mit eigenen Texturabschnitten: braucht auch bei gleichem Belag einen Übergang
            let foreign = main.pieces.len() > 1 && k == 1;
            let start = Start::new(&set);
            let start = if foreign && tex.name == core.name { Start { lo: start.lo.min(-1.0), hi: start.hi.max(start.lo.min(-1.0) + 2.0), ..start } } else { start };
            let on = tex.name != core.name || foreign || !j.settings.core.is_empty() && set.seam;
            End { dir, limit, reach, tex, set, start, piece: &main.pieces[k.min(main.pieces.len() - 1)], on }
        }).collect();
        let stop = |e: &End| main.centre + e.dir * if e.on { (e.reach + e.start.hi + 2.0).min(e.limit) } else { e.limit };
        let sheet = ribbon(main, main.frame(), stop(&list[0]), stop(&list[1]), &Band { tex: &core, blend, alpha: &solid, height: &raised, cut: None, splits: Vec::new() });
        lay(&core, sheet, false);
        for e in list.iter().filter(|e| e.on) {
            let field = |q: Vec2| (main.project(q).0 - main.centre) * e.dir - e.reach + site.wobble(q, 41) * e.start.rough;
            let from = main.centre + e.dir * (e.reach + e.start.lo - 2.0).max(0.0);
            let to = main.centre + e.dir * e.limit;
            let cut = Edge { at: &field, lo: e.start.lo, hi: e.start.hi };
            let sheet = ribbon(main, e.piece.frame(), from.min(to), from.max(to), &Band { tex: &e.tex, blend, alpha: &solid, height: &raised, cut: Some(cut), splits: Vec::new() });
            lay(&e.tex, sheet, false);
            if e.set.seam && e.reach + e.set.cut < e.limit {
                let s = main.centre + e.dir * (e.reach + e.set.cut);
                seams.push(vec![main.point(s, 0.05 - main.core(s, 0)), main.point(s, 0.0), main.point(s, main.core(s, 1) - 0.05)]);
            }
        }
    }
    // Einmündungen, stärkste zuerst
    for (k, b) in site.branches.iter().enumerate() {
        let i = k + 1;
        let way = &site.ways[i];
        let full = 2.0 * main.half(main.project(way.point(way.s(b.rim), 0.0)).0);
        let start = Start::new(&b.set);
        let hi = start.hi.max(-full * 0.25);
        let own = Start { lo: start.lo.max(-full * 0.8).min(hi - 0.05), hi, ..start };
        let mouth = Start { lo: -(MOUTH + site.width()).min(full * 0.8), hi: -MOUTH.min(full * 0.25), rough: 1.0, mouth: true };
        let same = b.tex.name == core.name;
        let split = hi > -0.3 && (!same || b.set.seam);
        let mut lays: Vec<(&Surface, Start, f32)> = Vec::new();
        if split {
            let half = way.core(way.s(b.rim), 0).max(way.core(way.s(b.rim), 1));
            lays.push((&core, mouth, (b.rim + hi.max(0.0) + half.max(4.0) + 3.0).min(b.arm.limit)));
            lays.push((&b.tex, own, b.arm.limit));
        } else {
            lays.push((&b.tex, if same { mouth } else { own }, b.arm.limit));
        }
        if b.set.seam && b.set.cut > -full * 0.8 {
            site.seam(i, &mut seams);
        }
        let mine = || site.corners.iter().filter(|c| c.way == i);
        let touched = site.corners.iter().filter_map(|c| if c.way == i { Some(c.s) } else if c.other == i { Some(c.other_s) } else { None });
        let (near, far) = touched.map(|s| way.away(s)).fold((0.0f32, 0.0f32), |(a, b), d| (a.min(d), b.max(d)));
        // Bei stumpfen Winkeln beginnt der Rand schon jenseits der Achse der Hauptstraße
        let near = if ring.is_some() { b.rim - full * 0.9 } else { near };
        for (tex, start, end) in lays {
            let over = tex.loose && !core.loose;
            // Schmale Übergänge schneidet das Netz selbst
            let hard = start.hi - start.lo < 1.5;
            let field = |q: Vec2| site.field(i, start, q, 0.0);
            let soft = |q: Vec2, shift: f32| if hard { 1.0 } else { smooth((site.field(i, start, q, shift) - start.lo) / (start.hi - start.lo)) };
            let edge = || hard.then_some(Edge { at: &field, lo: start.lo, hi: start.hi });
            let worn = |q: Vec2| if over { site.worn(i, q) } else { 1.0 };
            let alpha = |q: Vec2, _: f32, _: f32| {
                let a = site.solid(q);
                if a > 0.0 { a * site.under(i, q, None) * soft(q, 0.0) * worn(q) } else { 0.0 }
            };
            let (x, y) = (way.s(near), way.s(end));
            lay(tex, ribbon(way, way.frame(), x.min(y), x.max(y), &Band { tex, blend, alpha: &alpha, height: &raised, cut: edge(), splits: vec![way.s(far + 0.5)] }), over);
            for c in mine() {
                let bow = |q: Vec2, shift: f32| site.under(i, q, Some(c.other)) * soft(q, if start.hi < 0.0 { shift } else { 0.0 }) * worn(q);
                lay(tex, site.sweep(c, tex, j.settings.flow, &bow, edge().as_ref()), over);
            }
        }
    }
    Paving { courses, seams }
}
