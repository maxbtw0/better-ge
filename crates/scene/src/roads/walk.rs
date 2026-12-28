//! Gehwege um Kreuzungsecken: Ein Gehweg, der an einer Einmündung endet, läuft um die Ecke in die andere Straße.

use glam::Vec2;

use super::layout::{side_of, Arm, JunctionInfo, Layout, Plan, SIGN};
use super::ground::mouth_height;
use super::path::right;
use super::SectionKind;

/// Ecke zwischen zwei benachbarten Zufahrten, an der ein Gehweg ankommt.
#[derive(Clone, Debug, PartialEq)]
pub struct WalkCorner {
    /// Indizes in [`JunctionInfo::arms`].
    pub arms: (usize, usize),
    /// Eintrag für `Junction::walk_off`.
    pub key: [(u32, bool); 2],
    pub on: bool,
}

/// Gehweg entlang einer freien Linie. Gehört zum Abschnitt `section` der Straße `road`.
#[derive(Clone, Debug)]
pub(crate) struct Strip {
    pub road: usize,
    pub section: usize,
    /// Fahrbahnrand mit Höhe.
    pub pts: Vec<(Vec2, f32)>,
    /// Seite des Gehwegs in Laufrichtung (+1 = rechts).
    pub sign: f32,
    pub width: [f32; 2],
    pub height: [f32; 2],
    /// Freies Ende, das zum Boden hin abfällt.
    pub open: [bool; 2],
    /// Abgesenkt vor Zebrastreifen: Mitte am Fahrbahnrand und halbe Breite.
    pub dips: Vec<(Vec2, f32)>,
}

/// So nah muss ein Gehweg an die Ecke reichen, um dort weiterzulaufen (m).
const JOIN: f32 = 1.5;
const STEP: f32 = 0.5;

struct Found {
    section: usize,
    width: f32,
    height: f32,
    /// Ende des vorhandenen Gehwegs, an dem die Ecke anschließt.
    at: f32,
}

/// Ansatz einer Ecke an einer Zufahrt.
pub(crate) struct End<'a> {
    pub arm: &'a Arm,
    pub side: usize,
    pub s: f32,
    radius: f32,
    walk: Option<Found>,
}

impl End<'_> {
    pub fn point(&self, p: &Plan, s: f32) -> (Vec2, f32) {
        let (c, d) = p.path.at(s);
        (c + right(d) * SIGN[self.side] * p.edge(s, self.side), p.height(s))
    }

    /// Vom Fahrbahnrand weg.
    fn outward(&self, p: &Plan) -> Vec2 {
        right(p.path.at(self.s).1) * SIGN[self.side]
    }

    /// Weg von der Kreuzung.
    pub fn away(&self, p: &Plan) -> Vec2 {
        p.path.at(self.s).1 * self.arm.out
    }

    /// Bogenlängen vom freien bzw. angeschlossenen Ende bis zur Ecke; leer, wenn die Ecke dort direkt beginnt.
    fn lead(&self, p: &Plan, length: f32) -> Vec<f32> {
        let to = match &self.walk {
            Some(w) => w.at,
            None => (self.s + self.arm.out * length).clamp(0.0, p.path.len()),
        };
        let n = ((to - self.s).abs() / STEP).ceil() as usize;
        (0..n).map(|k| to + (self.s - to) * k as f32 / n as f32).collect()
    }
}

fn find_walk(p: &Plan, side: usize, s: f32, out: f32) -> Option<Found> {
    p.road.sections.iter().enumerate().find_map(|(i, x)| {
        let SectionKind::Sidewalk { width, height, .. } = x.kind else { return None };
        if !x.side.indices().contains(&side) {
            return None;
        }
        let (a, b) = (p.path.s_at(x.from.min(x.to)), p.path.s_at(x.from.max(x.to)));
        // Muss von der Ecke weg weiterlaufen
        let (near, far) = if out > 0.0 { (a, b) } else { (b, a) };
        let reaches = (near - s) * out <= JOIN && (far - s) * out > JOIN + 0.5;
        reaches.then(|| Found { section: i, width: width.max(0.4), height: height.max(0.01), at: if (near - s) * out > 0.0 { near } else { s } })
    })
}

pub(crate) fn end<'a>(plans: &[Plan], arm: &'a Arm, toward: Vec2) -> Option<End<'a>> {
    let p = &plans[arm.road];
    let side = side_of(arm, toward);
    let (d, radius) = if arm.through {
        let reach = p.gaps.iter().filter(|g| g.side == side && g.s0 <= arm.s + 0.01 && g.s1 >= arm.s - 0.01);
        (reach.map(|g| if arm.out > 0.0 { g.s1 - arm.s } else { arm.s - g.s0 }).fold(0.0, f32::max), 0.0)
    } else {
        let f = p.flares.iter().find(|f| f.side == side && f.out == arm.out && (f.at - arm.s).abs() < 0.01)?;
        (f.end(), f.radius)
    };
    let s = arm.s + arm.out * d;
    (d > 0.1 && s >= 0.0 && s <= p.path.len()).then(|| End { arm, side, s, radius, walk: find_walk(p, side, s, arm.out) })
}

/// Kreisbogen (bei ungleichen Schenkeln: Bézier) von `a` mit Richtung `da` nach `b` mit Richtung `db`, ohne `a`.
pub(crate) fn arc(a: Vec2, da: Vec2, b: Vec2, db: Vec2) -> Vec<Vec2> {
    let (chord, angle) = (a.distance(b), da.angle_to(db).abs());
    let k = if angle < 0.05 { chord / 3.0 } else { 4.0 / 3.0 * (angle * 0.25).tan() * chord / (2.0 * (angle * 0.5).sin()) };
    let (c0, c1) = (a + da * k, b - db * k);
    let n = (chord * 1.2 / STEP).ceil().max(4.0) as usize;
    (1..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            a * (u * u * u) + c0 * (3.0 * u * u * t) + c1 * (3.0 * u * t * t) + b * (t * t * t)
        })
        .collect()
}

/// Höhe wie beim Gelände: am Rand der durchgehenden Straße deren Höhe, dahinter die der Einmündung.
fn height_at(pa: &Plan, pb: &Plan, a: &End, b: &End, q: Vec2) -> f32 {
    let near = |p: &Plan| {
        let (s, d) = p.path.project(q);
        let (c, dir) = p.path.at(s);
        let side = (right(dir).dot(q - c) > 0.0) as usize;
        (p.height(s), (d - p.reach(s, side)).max(0.0))
    };
    let ((h0, d0), (h1, d1)) = (near(pa), near(pb));
    if a.arm.through {
        mouth_height(h0, h1, d0)
    } else if b.arm.through {
        mouth_height(h1, h0, d1)
    } else {
        (h0 * (d1 + 0.1) + h1 * (d0 + 0.1)) / (d0 + d1 + 0.2)
    }
}

/// Winkel, an denen die Rundungen von `a` und `b` den Außenrand des Kreisels berühren, der zweite größer. `None`, wenn die
/// Zufahrten so dicht beisammen liegen, dass kein Ring dazwischen bleibt.
pub(crate) fn ring_touch(j: &JunctionInfo, plans: &[Plan], a: &End, b: &End) -> Option<[f32; 2]> {
    let touch = |e: &End| {
        let p = &plans[e.arm.road];
        (e.point(p, e.s).0 + e.outward(p) * e.radius - j.pos).to_angle()
    };
    let tau = std::f32::consts::TAU;
    let sector = (b.arm.dir.to_angle() - a.arm.dir.to_angle()).rem_euclid(tau);
    let from = touch(a);
    let span = (touch(b) - from).rem_euclid(tau);
    (span < sector).then_some([from, from + span])
}

/// Rand einer Kreuzungsecke zwischen `a` und `b`, ohne den Anfangspunkt.
fn corner(j: &JunctionInfo, plans: &[Plan], a: &End, b: &End) -> Vec<(Vec2, f32)> {
    let (pa, pb) = (&plans[a.arm.road], &plans[b.arm.road]);
    let ((qa, ha), (qb, hb)) = (a.point(pa, a.s), b.point(pb, b.s));
    let (start, stop) = (-a.away(pa), b.away(pb));
    if !j.is_roundabout() {
        return arc(qa, start, qb, stop).into_iter().map(|q| (q, 0.0)).collect();
    }
    let blend = |pts: Vec<Vec2>, h0: f32, h1: f32| {
        let n = pts.len() as f32;
        pts.into_iter().enumerate().map(|(i, p)| (p, h0 + (h1 - h0) * (i + 1) as f32 / n)).collect::<Vec<_>>()
    };
    if let Some([t0, t1]) = ring_touch(j, plans, a, b) {
        let ring = j.ring_radius();
        let at = |t: f32| (j.pos + Vec2::from_angle(t) * ring, Vec2::from_angle(t).perp());
        let ((p0, d0), (p1, d1)) = (at(t0), at(t1));
        let mut out = blend(arc(qa, start, p0, d0), ha, j.height);
        let n = ((t1 - t0) * ring / STEP).ceil().max(1.0) as usize;
        out.extend((1..=n).map(|k| (at(t0 + (t1 - t0) * k as f32 / n as f32).0, j.height)));
        out.extend(blend(arc(p1, d1, qb, stop), j.height, hb));
        return out;
    }
    blend(arc(qa, start, qb, stop), ha, hb)
}

pub(crate) fn add_walks(layout: &mut Layout) {
    for n in 0..layout.junctions.len() {
        let j = layout.junctions[n].clone();
        if j.is_joint() {
            continue;
        }
        let angle = |i: usize| j.arms[i].dir.to_angle();
        let mut order: Vec<usize> = (0..j.arms.len()).collect();
        order.sort_by(|&a, &b| angle(a).total_cmp(&angle(b)));
        for i in 0..order.len() {
            let (ia, ib) = (order[i], order[(i + 1) % order.len()]);
            let (arm_a, arm_b) = (&j.arms[ia], &j.arms[ib]);
            let between = (angle(ib) - angle(ia)).rem_euclid(std::f32::consts::TAU);
            // Gegenüber einer Einmündung läuft der Gehweg einfach weiter
            if !j.is_roundabout() && (between > 3.0 || arm_a.through && arm_b.through) {
                continue;
            }
            let plans = &layout.plans;
            let (Some(a), Some(b)) = (end(plans, arm_a, arm_a.dir.perp()), end(plans, arm_b, -arm_b.dir.perp())) else { continue };
            let (owner, other) = if a.walk.is_some() { (&a, &b) } else { (&b, &a) };
            let Some(walk) = &owner.walk else { continue };
            let id = |x: &Arm| (x.road_id, x.out > 0.0);
            let key = [id(arm_a), id(arm_b)];
            let off = j.settings.walk_off.iter().any(|k| *k == key || *k == [key[1], key[0]]);
            let on = j.settings.walk && !off;
            layout.junctions[n].corners.push(WalkCorner { arms: (ia, ib), key, on });
            if !on {
                continue;
            }
            let length = j.settings.walk_length.clamp(0.0, 200.0);
            let (pa, pb) = (&plans[arm_a.road], &plans[arm_b.road]);
            // Bis hinter den Zebrastreifen, damit er am Gehweg ankommt
            let least = |e: &End| e.arm.zebra.map_or(0.0, |z| z.1 - (e.s - e.arm.s).abs() + 1.5);
            let (lead, mut tail) = (a.lead(pa, length.max(least(&a))), b.lead(pb, length.max(least(&b))));
            tail.reverse();
            let mut pts: Vec<(Vec2, f32)> = lead.iter().map(|&s| a.point(pa, s)).collect();
            pts.push(a.point(pa, a.s));
            pts.extend(corner(&j, plans, &a, &b));
            pts.extend(tail.iter().map(|&s| b.point(pb, s)));
            if !j.is_roundabout() {
                pts.iter_mut().for_each(|p| p.1 = height_at(pa, pb, &a, &b, p.0));
            }
            let second = other.walk.as_ref().unwrap_or(walk);
            let (first, last) = if a.walk.is_some() { (walk, second) } else { (walk, walk) };
            let strip = Strip {
                road: owner.arm.road,
                section: walk.section,
                sign: (right(-a.away(pa)).dot(a.outward(pa))).signum(),
                width: [first.width, last.width],
                height: [first.height, last.height],
                open: [a.walk.is_none(), b.walk.is_none()],
                dips: [(&a, pa), (&b, pb)].iter().filter_map(|(e, p)| e.arm.zebra.map(|z| (e.point(p, e.arm.at((z.0 + z.1) * 0.5)).0, (z.1 - z.0) * 0.5))).collect(),
                pts,
            };
            let mut edits = Vec::new();
            for (e, stations, width) in [(&a, &lead, first.width), (&b, &tail, last.width)] {
                let far = stations.iter().copied().fold(e.s, |x, y| if (y - x) * e.arm.out > 0.0 { y } else { x });
                // An einer Zufahrt gehört auch die Ausrundung selbst zur Ecke
                let near = if e.arm.through { e.s } else { e.arm.s };
                edits.push((e.arm.road, e.side, near.min(far), near.max(far), width));
            }
            for (road, side, s0, s1, width) in edits {
                layout.plans[road].walk_cuts.push((side, s0, s1));
                layout.plans[road].walk_extra.push((side, s0, s1, width));
            }
            if j.is_roundabout() {
                let ring = &mut layout.junctions[n].walk;
                *ring = ring.max(strip.width[0].max(strip.width[1]) + 0.3);
            }
            layout.walks.push(strip);
        }
    }
}
