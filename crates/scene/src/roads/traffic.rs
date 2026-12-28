//! AI-Verkehr: Fahrspur-Splines je Straße und Kreuzungsgruppen.
//!
//! [V mapUS] Fahrspuren liegen direkt unter dem TrafficSystem-Node, Kreuzungen als Gruppen `crossroadsNN` mit einer
//! Spline je Fahrbeziehung. Eine Spline endet exakt dort, wo die nächste beginnt (94 von 363 Fahrspuren gehen direkt
//! in die nächste über, 265 in eine Kreuzungsgruppe).
//! [V T30] Als letztes Kind muss die Gruppe `parkedCars` stehen: Das Spiel wertet die letzte Gruppe als Stellplätze.

use std::collections::HashMap;

use glam::{Vec2, Vec3};

use super::layout::{lane_offset, side_of, JunctionInfo, Layout, MedianUse, Plan, Turn, Widening, SIGN};
use super::mesh::{point, spans, Cut, Span};

pub(crate) struct Lane {
    pub name: String,
    pub points: Vec<Vec3>,
    pub speed: f32,
}

#[derive(Default)]
pub(crate) struct Traffic {
    pub lanes: Vec<Lane>,
    pub crossroads: Vec<(String, Vec<Lane>)>,
}

/// Höhe der Splines über der Fahrbahn (m).
const LIFT: f32 = 0.1;
const SPACING: f32 = 3.0;

#[derive(Clone, Copy)]
struct End {
    p: Vec3,
    d: Vec2,
    /// Abstand zum linken und rechten Fahrbahnrand in Fahrtrichtung.
    edge: [f32; 2],
}

/// Ankommende Fahrstreifen einer Zufahrt (gleich, wenn es keine eigenen Abbiegestreifen gibt).
#[derive(Clone, Copy)]
struct Approach {
    left: End,
    straight: End,
    right: End,
}

type Key = (usize, usize);

fn trace(p: &Plan, from: f32, to: f32, lat: &dyn Fn(f32) -> f32) -> Vec<Vec3> {
    let n = ((to - from).abs() / SPACING).ceil().max(1.0) as usize;
    (0..=n).map(|k| if k == n { to } else { from + (to - from) * k as f32 / n as f32 }).map(|s| point(p, s, lat(s), LIFT)).collect()
}

/// Darunter lohnt sich ein Kreisbogen nur, wenn die freie Kurve noch enger wäre (m).
const TIGHT: f32 = 4.0;

/// Abbiegebogen von `a` nach `b`, höchstens mit Radius `most`.
fn curve(a: End, b: End, most: f32) -> Vec<Vec3> {
    let free = free_curve(a, b);
    match arc_curve(a, b, most) {
        Some(arc) if tightest(&arc) > tightest(&free).min(TIGHT) => arc,
        _ => free,
    }
}

/// Legt einen Verlauf auf die Fläche mit der Höhe `height`. Die Enden bleiben, ihre Abweichung klingt dazwischen aus.
fn settle(mut points: Vec<Vec3>, height: &dyn Fn(Vec2) -> f32) -> Vec<Vec3> {
    let last = points.len() - 1;
    let ground = |p: Vec3| height(Vec2::new(p.x, p.z)) + LIFT;
    let (a, b) = (points[0].y - ground(points[0]), points[last].y - ground(points[last]));
    for (i, p) in points.iter_mut().enumerate().take(last).skip(1) {
        let t = i as f32 / last as f32;
        p.y = ground(*p) + a + (b - a) * t;
    }
    points
}

/// Größter Radius um die Ecke zwischen den Zufahrten `a` und `b`, ohne sie zu schneiden: parallel zur Eckausrundung.
fn corner_radius(layout: &Layout, j: &JunctionInfo, a: usize, b: usize, from: End, to: End) -> f32 {
    let inside = usize::from(from.d.angle_to(to.d) > 0.0);
    let corner = [(a, b), (b, a)].into_iter().filter_map(|(x, y)| {
        let (arm, side) = (&j.arms[x], side_of(&j.arms[x], j.arms[y].dir));
        let flares = layout.plans[arm.road].flares.iter().filter(|f| (f.at - arm.s).abs() < 0.01 && f.out == arm.out && f.side == side);
        flares.map(|f| f.radius).reduce(f32::min)
    });
    corner.reduce(f32::min).map_or(f32::MAX, |r| r + from.edge[inside].min(to.edge[inside]).max(0.0))
}

/// Engster Radius von oben.
fn tightest(p: &[Vec3]) -> f32 {
    let p: Vec<Vec2> = p.iter().map(|v| Vec2::new(v.x, v.z)).collect();
    p.windows(3).map(|w| {
        let (a, b, c) = (w[1] - w[0], w[2] - w[1], w[2] - w[0]);
        a.length() * b.length() * c.length() / (2.0 * a.perp_dot(b).abs()).max(1e-6)
    }).fold(f32::MAX, f32::min)
}

/// Größter Kreisbogen, der beide Richtungen berührt. Was davor und dahinter übrig bleibt, ist gerade.
fn arc_curve(a: End, b: End, most: f32) -> Option<Vec<Vec3>> {
    let (pa, pb) = (Vec2::new(a.p.x, a.p.z), Vec2::new(b.p.x, b.p.z));
    let sin = a.d.perp_dot(b.d);
    let angle = a.d.angle_to(b.d);
    if angle.abs() < 0.2 || sin.abs() < 0.05 {
        return None;
    }
    // Schnittpunkt der beiden Richtungen: `u` vor `a`, `v` hinter `b`
    let u = (pb - pa).perp_dot(b.d) / sin;
    let v = a.d.perp_dot(pb - pa) / sin;
    if u < 1.0 || v < 1.0 {
        return None;
    }
    let tan = (angle.abs() * 0.5).tan();
    let r = (u.min(v) / tan).min(most);
    let leg = r * tan;
    let (from, to) = (pa + a.d * (u - leg), pb - b.d * (v - leg));
    let centre = from + Vec2::new(-a.d.y, a.d.x) * angle.signum() * r;
    let mut flat = vec![pa];
    let line = |x: Vec2, y: Vec2, out: &mut Vec<Vec2>| {
        let n = (x.distance(y) / SPACING).ceil() as usize;
        out.extend((1..=n).map(|k| x.lerp(y, k as f32 / n as f32)));
    };
    if u - leg > 0.5 {
        line(pa, from, &mut flat);
    }
    let n = ((angle.abs() * r / 2.0).ceil() as usize).max((angle.abs() / 0.25).ceil() as usize);
    flat.extend((1..n).map(|k| centre + Vec2::from_angle(angle * k as f32 / n as f32).rotate(from - centre)));
    flat.push(to);
    if v - leg > 0.5 {
        line(to, pb, &mut flat);
    }
    let last = flat.len() - 1;
    let mut way = vec![0.0];
    for w in flat.windows(2) {
        way.push(way[way.len() - 1] + w[0].distance(w[1]));
    }
    let mut out: Vec<Vec3> = flat.iter().zip(&way).map(|(q, s)| Vec3::new(q.x, a.p.y + (b.p.y - a.p.y) * s / way[last], q.y)).collect();
    // Enden bitgleich mit den Fahrspuren
    (out[0], out[last]) = (a.p, b.p);
    Some(out)
}

fn free_curve(a: End, b: End) -> Vec<Vec3> {
    let dist = a.p.distance(b.p);
    let k = dist * 0.39;
    let (c0, c1) = (a.p + Vec3::new(a.d.x, 0.0, a.d.y) * k, b.p - Vec3::new(b.d.x, 0.0, b.d.y) * k);
    let n = (dist * 1.15 / 2.0).ceil().max(2.0) as usize;
    let mut out: Vec<Vec3> = (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            a.p * (u * u * u) + c0 * (3.0 * u * u * t) + c1 * (3.0 * u * t * t) + b.p * (t * t * t)
        })
        .collect();
    // Enden bitgleich mit den Fahrspuren
    out[0] = a.p;
    out[n] = b.p;
    out
}

impl Traffic {
    pub fn new(layout: &Layout, left_hand: bool, name: &dyn Fn(usize) -> String) -> Traffic {
        let mut out = Traffic::default();
        let mut arrive: HashMap<Key, Approach> = HashMap::new();
        let mut leave: HashMap<Key, End> = HashMap::new();
        // Anschlüsse ohne Kreuzung: (Spline, Ende) je Zufahrt
        let mut joint_in: HashMap<Key, usize> = HashMap::new();
        let mut joint_out: HashMap<Key, usize> = HashMap::new();
        let mut splits = Vec::new();
        // Rundkurs: Spur am Ende und am Anfang der Spline, je Fahrtrichtung
        let mut loops: HashMap<(usize, bool), [Option<usize>; 2]> = HashMap::new();
        for (i, p) in layout.plans.iter().enumerate().filter(|(_, p)| p.road.traffic) {
            let joint = |s: f32| p.nodes.iter().copied().find(|&(n, a)| layout.junctions[n].is_joint() && (layout.junctions[n].arms[a].s - s).abs() < 0.01);
            let mut parts = spans(p, &layout.junctions, Cut::Drive);
            if p.path.closed && parts.len() == 1 {
                // Ohne Kreuzung zwei Hälften, damit keine Spur in sich selbst mündet
                let (a, b) = (parts[0].a, parts[0].b);
                parts = vec![Span { a, b: (a + b) * 0.5, ends: [None; 2] }, Span { a: (a + b) * 0.5, b, ends: [None; 2] }];
            }
            for (k, span) in parts.iter().enumerate() {
                for toward in [1.0f32, -1.0] {
                    if toward < 0.0 && p.road.one_way {
                        continue;
                    }
                    let (from, to) = if toward > 0.0 { (span.a, span.b) } else { (span.b, span.a) };
                    let (start, end) = if toward > 0.0 { (span.ends[0], span.ends[1]) } else { (span.ends[1], span.ends[0]) };
                    let base = format!("{}_{}{}", name(i), k + 1, if toward > 0.0 { "a" } else { "b" });
                    let main = |s: f32| lane_offset(p, s, toward, left_hand);
                    let state = |s: f32, lat: f32| {
                        let sides = [0, 1].map(|k| p.core(s, k) - SIGN[k] * lat);
                        End { p: point(p, s, lat, LIFT), d: p.path.at(s).1 * toward, edge: if toward > 0.0 { sides } else { [sides[1], sides[0]] } }
                    };
                    // Eigene Abbiegestreifen dieser Fahrtrichtung vor der Kreuzung `end`
                    let inner = p.medians.iter().find(|m| m.usage == MedianUse::Lane { toward } && end.is_some() && covers(&m.shape, to));
                    let outer = p.outer.iter().find(|o| o.toward == toward && end.is_some() && covers(&o.shape, to));
                    let zone = inner.map(|m| m.shape).or(outer.map(|o| o.shape)).map(|w| if toward > 0.0 { (w.s0 - w.taper0, w.s0) } else { (w.s1 + w.taper1, w.s1) });
                    let zone = zone.filter(|&(taper, full)| (taper - from) * toward > 6.0 && (to - full) * toward > 4.0);
                    let speed = p.road.speed.clamp(5.0, 200.0);
                    let first = out.lanes.len();
                    let stop = zone.map_or(to, |z| z.0);
                    out.lanes.push(Lane { name: base.clone(), points: trace(p, from, stop, &main), speed });
                    let mut approach = Approach { left: state(to, main(to)), straight: state(to, main(to)), right: state(to, main(to)) };
                    if let Some((taper, full)) = zone {
                        let mut group = vec![Lane { name: format!("{base}_to_straight"), points: trace(p, taper, full, &main), speed }];
                        out.lanes.push(Lane { name: format!("{base}_straight"), points: trace(p, full, to, &main), speed });
                        // Jeder Streifen zieht sich so auseinander wie die Fahrbahn für ihn
                        let mut add = |tag: &str, shape: &Widening, lat: &dyn Fn(f32) -> f32| {
                            let shift = |s: f32| {
                                let k = shape.at(s) / shape.width.max(0.01);
                                main(s) + (lat(s) - main(s)) * k
                            };
                            group.push(Lane { name: format!("{base}_to_{tag}"), points: trace(p, taper, full, &shift), speed });
                            out.lanes.push(Lane { name: format!("{base}_{tag}"), points: trace(p, full, to, lat), speed: speed.min(50.0) });
                            state(to, lat(to))
                        };
                        if let Some(m) = inner {
                            let e = add(if left_hand { "right" } else { "left" }, &m.shape, &|_| 0.0);
                            if left_hand { approach.right = e } else { approach.left = e }
                        }
                        if let Some(o) = outer {
                            let lat = |s: f32| SIGN[o.side] * (p.half() + p.median(s) * 0.5 + o.shape.width * 0.5);
                            let e = add(if left_hand { "left" } else { "right" }, &o.shape, &lat);
                            if left_hand { approach.left = e } else { approach.right = e }
                        }
                        splits.push((format!("split_{base}"), group));
                    }
                    if p.path.closed {
                        let edge = |s: f32| s < 0.01 || s > p.path.len() - 0.01;
                        let l = loops.entry((i, toward > 0.0)).or_default();
                        if end.is_none() && edge(to) {
                            l[0] = Some(out.lanes.len() - 1);
                        }
                        if start.is_none() && edge(from) {
                            l[1] = Some(first);
                        }
                    }
                    if let Some(key) = end {
                        arrive.insert(key, approach);
                    } else if let Some(key) = joint(to) {
                        joint_in.insert(key, out.lanes.len() - 1);
                    }
                    if let Some(key) = start {
                        leave.insert(key, state(from, main(from)));
                    } else if let Some(key) = joint(from) {
                        joint_out.insert(key, first);
                    }
                }
            }
        }
        for l in loops.values() {
            if let [Some(x), Some(y)] = *l {
                let p = *out.lanes[x].points.last().unwrap();
                out.lanes[y].points[0] = p;
            }
        }
        for (n, j) in layout.junctions.iter().enumerate() {
            if j.is_joint() {
                for (a, b) in [(0, 1), (1, 0)] {
                    if let (Some(&x), Some(&y)) = (joint_in.get(&(n, a)), joint_out.get(&(n, b))) {
                        let p = *out.lanes[x].points.last().unwrap();
                        out.lanes[y].points[0] = p;
                    }
                }
                continue;
            }
            let label = format!("crossroads{:02}", n + 1);
            if j.is_roundabout() {
                roundabout(&mut out, n, j, &label, &arrive, &leave, left_hand, &|q| super::mesh::ring_height(layout, j, q));
                continue;
            }
            let height = super::crossing::surface_height(layout, j);
            let mut group = Vec::new();
            for a in 0..j.arms.len() {
                let Some(from) = arrive.get(&(n, a)) else { continue };
                for b in (0..j.arms.len()).filter(|&b| b != a) {
                    let Some(&to) = leave.get(&(n, b)) else { continue };
                    let turn = j.turn(a, b);
                    let start = match turn {
                        Turn::Left => from.left,
                        Turn::Straight => from.straight,
                        Turn::Right => from.right,
                    };
                    let speed = if turn == Turn::Straight { layout.plans[j.arms[a].road].road.speed } else { 25.0 };
                    group.push(Lane { name: format!("{label}_{}{}", a + 1, b + 1), points: settle(curve(start, to, corner_radius(layout, j, a, b, start, to)), &height), speed });
                }
            }
            if !group.is_empty() {
                out.crossroads.push((label, group));
            }
        }
        out.crossroads.extend(splits);
        out
    }
}

fn covers(w: &Widening, s: f32) -> bool {
    s >= w.s0 - 0.5 && s <= w.s1 + 0.5
}

fn roundabout(out: &mut Traffic, n: usize, j: &JunctionInfo, label: &str, arrive: &HashMap<Key, Approach>, leave: &HashMap<Key, End>, left_hand: bool, height: &dyn Fn(Vec2) -> f32) {
    const SPEED: f32 = 25.0;
    let r = j.ring_radius() - j.ring_width() * 0.5;
    // Rechtsverkehr fährt gegen den Uhrzeigersinn von oben: Winkel in x/z fallen
    let spin = if left_hand { 1.0 } else { -1.0 };
    let angle = |k: usize| (j.arms[k].dir.to_angle() * spin).rem_euclid(std::f32::consts::TAU);
    let mut order: Vec<usize> = (0..j.arms.len()).filter(|&a| arrive.contains_key(&(n, a)) || leave.contains_key(&(n, a))).collect();
    order.sort_by(|&a, &b| angle(a).total_cmp(&angle(b)));
    if order.len() < 2 {
        return;
    }
    let step = |i: usize| {
        let d = angle(order[(i + 1) % order.len()]) - angle(order[i]);
        if d <= 0.0 { d + std::f32::consts::TAU } else { d }
    };
    let at = |a: f32| {
        let v = Vec2::from_angle(a * spin);
        let q = j.pos + v * r;
        End { p: Vec3::new(q.x, j.height + LIFT, q.y), d: Vec2::new(-v.y, v.x) * spin, edge: [0.0; 2] }
    };
    // Vor jeder Zufahrt verlässt man den Ring, dahinter fährt man auf
    let half: Vec<f32> = (0..order.len()).map(|i| (7.0 / r).min(step(i) * 0.4).min(step((i + order.len() - 1) % order.len()) * 0.4)).collect();
    let before: Vec<End> = (0..order.len()).map(|i| at(angle(order[i]) - half[i])).collect();
    let after: Vec<End> = (0..order.len()).map(|i| at(angle(order[i]) + half[i])).collect();
    let arc = |from: f32, to: f32, a: End, b: End| {
        let k = ((to - from) * r / 2.0).ceil().max(2.0) as usize;
        let mut v: Vec<Vec3> = (0..=k).map(|i| at(from + (to - from) * i as f32 / k as f32).p).collect();
        (v[0], v[k]) = (a.p, b.p);
        v
    };
    for (i, &a) in order.iter().enumerate() {
        let c = angle(a);
        let mut group = vec![Lane { name: format!("{label}_{}ring", i + 1), points: arc(c - half[i], c + half[i], before[i], after[i]), speed: SPEED }];
        if let Some(&e) = leave.get(&(n, a)) {
            group.push(Lane { name: format!("{label}_{}out", i + 1), points: settle(curve(before[i], e, f32::MAX), height), speed: SPEED });
        }
        if let Some(e) = arrive.get(&(n, a)) {
            group.push(Lane { name: format!("{label}_{}in", i + 1), points: settle(curve(e.straight, after[i], f32::MAX), height), speed: SPEED });
        }
        out.crossroads.push((format!("{label}_{}", i + 1), group));
        let next = (i + 1) % order.len();
        let end = c + step(i) - half[next];
        out.lanes.push(Lane { name: format!("{label}_ring{}", i + 1), points: arc(c + half[i], end, after[i], before[next]), speed: SPEED });
    }
}
