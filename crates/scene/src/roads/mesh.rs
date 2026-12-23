//! Meshes einer Straße: Fahrbahn, Linien, Gehwege, Leitplanken, Verkehrsinseln und Standorte von Modellen.
//! Bildkoordinaten zählen hier von oben (v = 0 oberer Rand), die Datei speichert `1 − v`.

use glam::{Vec2, Vec3};

use super::layout::{has_lines, lane_offset, stop_style, JunctionInfo, Layout, MedianUse, Mouth, Plan, OVERLAP, SIGN, STOP_DISTANCE};
use super::path::{right, Path};
use super::walk::Strip;
use super::{Control, LineStyle, Network, Road, RoadKind, SectionKind, Surface};
use crate::insert::Builder;

/// Material eines Teilnetzes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Mat {
    Surface(String),
    White,
    Yellow,
    /// Pflaster mit Bordstein ([`Network::paving`]).
    Paving(String),
    Rail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PartKind {
    Surface,
    Lines,
    /// Begehbar/befahrbar mit Kollision (Gehweg, Insel).
    Solid,
    Rail,
    RailCollision,
}

#[derive(Default)]
pub(crate) struct Buf {
    pub b: Builder,
    pub colors: Vec<[f32; 4]>,
}

impl Buf {
    fn vertex(&mut self, p: Vec3, n: Vec3, uv: Vec2, alpha: f32) -> u32 {
        self.colors.push([0.0, 1.0, 1.0, alpha]);
        self.b.vertex(p, n, Vec2::new(uv.x, 1.0 - uv.y))
    }

    pub fn is_empty(&self) -> bool {
        self.b.idx.is_empty()
    }

    /// Fläche aus gleich langen Zeilen; `None` unterbricht.
    fn rows(&mut self, rows: impl IntoIterator<Item = Option<Vec<Vertex>>>) {
        let mut previous: Option<Vec<u32>> = None;
        for row in rows {
            let ids: Option<Vec<u32>> = row.map(|r| r.into_iter().map(|v| self.vertex(v.p, v.n, v.uv, v.alpha)).collect());
            if let (Some(a), Some(b)) = (&previous, &ids) {
                for k in 0..a.len() - 1 {
                    self.b.tri(a[k], a[k + 1], b[k + 1]);
                    self.b.tri(a[k], b[k + 1], b[k]);
                }
            }
            previous = ids;
        }
    }

    fn quad(&mut self, p: [Vec3; 4], n: Vec3, uv: [Vec2; 4]) {
        let i = [0, 1, 2, 3].map(|k| self.vertex(p[k], n, uv[k], 1.0));
        self.b.tri(i[0], i[1], i[2]);
        self.b.tri(i[0], i[2], i[3]);
    }
}

struct Vertex {
    p: Vec3,
    n: Vec3,
    uv: Vec2,
    alpha: f32,
}

pub(crate) struct Part {
    pub name: String,
    pub kind: PartKind,
    pub subsets: Vec<(Mat, Buf)>,
}

/// Gereihte Modelle (Leitpfosten, eigene Leitplanken): Position und Drehung um Y (Grad).
pub(crate) struct Instances {
    pub name: String,
    pub model: String,
    pub places: Vec<(Vec3, f32)>,
}

#[derive(Default)]
pub(crate) struct RoadMesh {
    pub parts: Vec<Part>,
    pub instances: Vec<Instances>,
}

/// Band der weißen Linie in `roadsSigns_diffuse` und der gelben in `roadSigns_diffuse` (abgemessen, Bildhöhe 512).
const WHITE_BAND: [f32; 2] = [138.0 / 512.0, 183.0 / 512.0];
const YELLOW_BAND: [f32; 2] = [10.0 / 512.0, 110.0 / 512.0];
/// Verhältnis Band zu sichtbarer Linie.
const WHITE_SCALE: f32 = 45.0 / 39.0;
/// Länge einer Bildwiederholung je Meter Linienbreite: gleiche Pixeldichte längs und quer.
const WHITE_REPEAT: f32 = 4096.0 / 39.0;
const YELLOW_REPEAT: f32 = 4096.0 / 100.0;
/// Breiter Block in `roadsSigns_diffuse` für Haltelinien, Pfeile und Schraffuren (Pixel: links, oben, rechts, unten).
const PAINT_BLOCK: [f32; 4] = [2200.0, 352.0, 4010.0, 478.0];

/// UV einer weißen Fläche: unverzerrt aus dem breiten Block, lange Seite waagerecht.
fn paint_uv(p: [Vec3; 4]) -> [Vec2; 4] {
    let q = p.map(|p| Vec2::new(p.x, p.z));
    let edge = |k: usize| q[(k + 1) % 4] - q[k];
    let along = (0..4).map(edge).max_by(|a, b| a.length().total_cmp(&b.length())).unwrap_or(Vec2::X).normalize_or(Vec2::X);
    let local = q.map(|v| Vec2::new((v - q[0]).dot(along), (v - q[0]).dot(along.perp())));
    let (lo, hi) = local.iter().fold((local[0], local[0]), |(a, b), &v| (a.min(v), b.max(v)));
    let size = (hi - lo).max(Vec2::splat(0.01));
    let [x0, y0, x1, y1] = PAINT_BLOCK;
    let scale = 270.0f32.min((x1 - x0) / size.x).min((y1 - y0) / size.y);
    // Ausschnitt je nach Lage verschieben, damit sich Abnutzung nicht sichtbar wiederholt
    let shift = (q[0].x * 0.37 + q[0].y * 0.61).rem_euclid(1.0) * (x1 - x0 - size.x * scale);
    local.map(|v| Vec2::new((x0 + shift + (v.x - lo.x) * scale) / 4096.0, (y0 + (v.y - lo.y) * scale) / 512.0))
}
/// Sauberes Blech in `trafficGuardrail_diffuse`: Zeilen und Spalten. Rechts davon liegen andere Bauteile.
const METAL: [f32; 2] = [0.63, 0.72];
const METAL_LENGTH: [f32; 2] = [0.02, 0.58];
/// Länge eines Leitplanken-Elements (m).
const RAIL_ELEMENT: f32 = 4.0;
/// Kürzere Leitplanken bestünden nur aus den abgesenkten Enden (m).
const RAIL_MIN: f32 = 5.0;
const KERB_WIDTH: f32 = 0.15;
/// Weicher Rand der Fahrbahn (m).
const FADE: f32 = 0.25;

/// Abschnitt einer Straße zwischen zwei Kreuzungen.
pub(crate) struct Span {
    pub a: f32,
    pub b: f32,
    /// Kreuzung und Zufahrt am Anfang bzw. Ende.
    pub ends: [Option<(usize, usize)>; 2],
}

/// `surface`: nur an Zufahrten trennen, die dort enden; Grenzen in der Kreuzungsmitte. Sonst an jeder Kreuzung mit
/// Abstand `cut`.
pub(crate) fn spans(p: &Plan, junctions: &[JunctionInfo], surface: bool) -> Vec<Span> {
    let mut out = Vec::new();
    let (mut a, mut start) = (0.0f32, None);
    let mut i = 0;
    while i < p.nodes.len() {
        // Beide Zufahrten derselben Straße an derselben Kreuzung gemeinsam behandeln
        let node = p.nodes[i].0;
        let here: Vec<(usize, usize)> = p.nodes[i..].iter().take_while(|n| n.0 == node).copied().collect();
        i += here.len();
        let j = &junctions[node];
        if j.is_joint() {
            continue;
        }
        let arm = |sign: f32| here.iter().copied().find(|&(_, k)| j.arms[k].out == sign && !(surface && j.arms[k].through));
        let (back, ahead) = (arm(-1.0), arm(1.0));
        if back.is_none() && ahead.is_none() {
            continue;
        }
        let s = j.arms[here[0].1].s;
        let cut = |k: Option<(usize, usize)>| k.map_or(0.0, |(_, k)| if surface { 0.0 } else { j.arms[k].cut });
        out.push(Span { a, b: s - cut(back), ends: [start, back] });
        let exists = here.iter().any(|&(_, k)| j.arms[k].out > 0.0);
        (a, start) = if exists { (s + cut(ahead), ahead) } else { (f32::MAX, None) };
    }
    out.push(Span { a, b: p.path.len(), ends: [start, None] });
    out.retain(|s| s.b - s.a > 0.2);
    out
}

/// Fahrbahnrand der durchgehenden Straße an einem Abschnittsende.
struct MouthAt {
    pos: Vec2,
    dir: Vec2,
    s: f32,
    mouth: Mouth,
}

fn mouths(span: &Span, junctions: &[JunctionInfo]) -> Vec<MouthAt> {
    let ends = span.ends.iter().flatten();
    ends.filter_map(|&(n, a)| {
        let (j, arm) = (&junctions[n], &junctions[n].arms[a]);
        arm.mouth.clone().map(|mouth| MouthAt { pos: j.pos, dir: arm.dir, s: arm.s, mouth })
    })
    .collect()
}

/// Kreuzungsumfeld, in dem Punkte gegen die durchgehende Straße geprüft werden (m).
const MOUTH_RANGE: f32 = 80.0;
/// Umfeld, in dem die Fläche einer Einmündung feiner geteilt wird (m).
const MOUTH_FINE: f32 = 40.0;

pub(crate) fn point(p: &Plan, s: f32, lat: f32, up: f32) -> Vec3 {
    let (c, d) = p.path.at(s);
    let q = c + right(d) * lat;
    Vec3::new(q.x, p.height(s) + up, q.y)
}

fn inside_mouth(mouths: &[MouthAt], s: f32, q: Vec3) -> bool {
    mouths.iter().any(|m| (s - m.s).abs() < MOUTH_RANGE && !matches!(m.mouth, Mouth::Centre) && m.mouth.distance(Vec2::new(q.x, q.z) - m.pos) < 0.05)
}

fn surface(p: &Plan, junctions: &[JunctionInfo], tex: &Surface) -> Buf {
    let mut out = Buf::default();
    let uv = |along: f32, across: f32| if tex.horizontal { Vec2::new(along / tex.repeat.max(0.5), across) } else { Vec2::new(across, along / tex.repeat.max(0.5)) };
    for span in spans(p, junctions, true) {
        let near = mouths(&span, junctions);
        let mut stations = p.stations(span.a, span.b, 1.5);
        // Am Rand der durchgehenden Straße blendet der Belag auf einem halben Meter ein: dort dichtere Querschnitte
        let crosses = |s: f32| near.iter().filter(|m| matches!(m.mouth, Mouth::Line { .. }) && (s - m.s).abs() < MOUTH_FINE).any(|m| {
            let (l, r) = (p.reach(s, 0), p.reach(s, 1));
            let d = (0..=8).map(|k| point(p, s, -l + (l + r) * k as f32 / 8.0, 0.0)).map(|q| m.mouth.distance(Vec2::new(q.x, q.z) - m.pos));
            let (lo, hi) = d.fold((f32::MAX, f32::MIN), |(lo, hi), d| (lo.min(d), hi.max(d)));
            lo < 2.0 && hi > -2.0
        });
        stations = stations.windows(2).flat_map(|w| {
            let n = if crosses((w[0] + w[1]) * 0.5) { ((w[1] - w[0]) / 0.4).ceil().max(1.0) as usize } else { 1 };
            let (a, b) = (w[0], w[1]);
            (0..n).map(move |k| a + (b - a) * k as f32 / n as f32)
        }).chain(stations.last().copied()).collect();
        let open = [span.a <= 0.01 && !touches(p, junctions, 0.0), span.b >= p.path.len() - 0.01 && !touches(p, junctions, p.path.len())];
        if open[0] {
            stations.insert(1, (span.a + 0.5).min((stations[0] + stations[1]) * 0.5));
        }
        if open[1] {
            let n = stations.len();
            stations.insert(n - 1, (span.b - 0.5).max((stations[n - 1] + stations[n - 2]) * 0.5));
        }
        let last = stations.len() - 1;
        let sections: Vec<Vec<Vec<(f32, f32, f32)>>> = stations.iter().map(|&s| bands(p, s, tex)).collect();
        // An schrägen oder gekrümmten Rändern der durchgehenden Straße folgen nur genügend Spalten dem Rand
        let fine: Vec<bool> = stations.iter().map(|&s| near.iter().any(|m| matches!(m.mouth, Mouth::Line { .. }) && (s - m.s).abs() < MOUTH_FINE)).collect();
        for band in 0..sections[0].len() {
            let width = |r: &Vec<(f32, f32, f32)>| r.windows(2).map(|w| (w[1].0 - w[0].0).abs()).fold(0.0, f32::max);
            let columns = stations.iter().enumerate().filter(|(i, _)| fine[*i]).map(|(i, _)| width(&sections[i][band])).fold(0.0, f32::max).ceil().clamp(1.0, 12.0) as usize;
            let split = |r: &[(f32, f32, f32)]| -> Vec<(f32, f32, f32)> {
                let mut out: Vec<_> = r.windows(2).flat_map(|w| {
                    let (a, b) = (w[0], w[1]);
                    (0..columns).map(move |k| k as f32 / columns as f32).map(move |f| (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f, a.2 + (b.2 - a.2) * f))
                }).collect();
                out.push(r[r.len() - 1]);
                out
            };
            out.rows(stations.iter().enumerate().map(|(i, &s)| {
                let ended = (open[0] && i == 0) || (open[1] && i == last);
                Some(split(&sections[i][band]).into_iter().map(|(lat, across, alpha)| {
                    let mut q = point(p, s, lat, 0.02);
                    let mut alpha = if ended { 0.0 } else { alpha };
                    for m in near.iter().filter(|m| (s - m.s).abs() < MOUTH_RANGE) {
                        let r = m.mouth.clip(Vec2::new(q.x, q.z) - m.pos, m.dir);
                        (q.x, q.z) = (r.x + m.pos.x, r.y + m.pos.y);
                        if !matches!(m.mouth, Mouth::Centre) {
                            alpha *= ((m.mouth.distance(r) + OVERLAP) / 0.5).clamp(0.0, 1.0);
                        }
                    }
                    // Textur an der wahren Lage, damit abgeschnittene Punkte nichts verzerren
                    let (c, d) = p.path.at(s);
                    let along = s + (Vec2::new(q.x, q.z) - c).dot(d);
                    Vertex { p: q, n: Vec3::Y, uv: uv(along, across), alpha }
                }).collect())
            }));
        }
    }
    out
}

fn touches(p: &Plan, junctions: &[JunctionInfo], s: f32) -> bool {
    p.path.closed || p.nodes.iter().any(|&(n, a)| (junctions[n].arms[a].s - s).abs() < 0.01)
}

/// Querbänder bei `s`: je Band Spalten (seitliche Lage, Bildkoordinate quer, Deckkraft). Von links nach rechts.
fn bands(p: &Plan, s: f32, tex: &Surface) -> Vec<Vec<(f32, f32, f32)>> {
    let [r0, r1] = tex.road;
    let core = [p.core(s, 0), p.core(s, 1)];
    let flare = [p.flare(s, 0), p.flare(s, 1)];
    let total = core[0] + core[1];
    let edge = if tex.edge.is_some() { tex.edge_width.clamp(FADE, total * 0.3) } else { FADE };
    let share = if tex.edge.is_some() { 0.0 } else { edge / total };
    let inner = [r0 + (r1 - r0) * share, r1 - (r1 - r0) * share];
    let x = [core[0] - edge, core[1] - edge];
    // Randband: außen durchsichtig
    let rim = |side: usize| -> Vec<(f32, f32, f32)> {
        let base = x[side] + flare[side];
        // An Einmündungen läuft der Belag weiter, sonst läge der Randstreifen mitten auf der Fahrbahn
        let open = p.gaps.iter().any(|g| g.side == side && s > g.s0 - 0.3 && s < g.s1 + 0.3);
        let at = |k: f32| match tex.edge {
            Some(_) if open => inner[side] + (inner[1 - side] - inner[side]) * edge / total * (1.0 - k),
            Some([outer, inside]) => outer + (inside - outer) * k,
            None => [r0, r1][side] + (inner[side] - [r0, r1][side]) * k,
        };
        let soft = (FADE / edge).min(1.0);
        [(0.0, 0.0), (soft, 1.0), (1.0, 1.0)].iter().map(|&(k, a)| (SIGN[side] * (base + edge * (1.0 - k)), at(k), a)).collect()
    };
    // Eckausrundung: Belag am Rand gespiegelt fortgesetzt
    let corner = |side: usize| -> Vec<(f32, f32, f32)> {
        (0..=4)
            .map(|k| {
                let d = flare[side] * k as f32 / 4.0;
                let f = (d / total).rem_euclid(2.0);
                let f = if f > 1.0 { 2.0 - f } else { f };
                (SIGN[side] * (x[side] + d), inner[side] + (inner[1 - side] - inner[side]) * f, 1.0)
            })
            .collect()
    };
    let mut left_corner = corner(0);
    left_corner.reverse();
    let mut right_rim = rim(1);
    right_rim.reverse();
    let mut out = vec![rim(0), left_corner];
    let mid = (inner[0] + inner[1]) * 0.5;
    match tex.centre {
        Some([c0, c1]) if p.median(s) < 0.05 || total > 1.0 => {
            let w = (tex.centre_width * 0.5).min(total * 0.2);
            out.push(vec![(-x[0], inner[0], 1.0), (-w, mid, 1.0)]);
            out.push(vec![(-w, c0, 1.0), (w, c1, 1.0)]);
            out.push(vec![(w, mid, 1.0), (x[1], inner[1], 1.0)]);
        }
        _ => {
            let middle = (x[1] - x[0]) * 0.5;
            out.push(vec![(-x[0], inner[0], 1.0), (middle, mid, 1.0), (x[1], inner[1], 1.0)]);
        }
    }
    out.push(corner(1));
    out.push(right_rim);
    out
}

/// Zeichner für Linien auf einer Straße.
struct Painter<'a> {
    p: &'a Plan,
    white: Buf,
    yellow: Buf,
    mouths: Vec<MouthAt>,
}

impl Painter<'_> {
    fn stripe(&mut self, a: f32, b: f32, lat: &dyn Fn(f32) -> f32, width: f32, yellow: bool) {
        if b - a < 0.05 {
            return;
        }
        let ([v0, v1], scale, repeat) = if yellow { (YELLOW_BAND, 1.0, YELLOW_REPEAT) } else { (WHITE_BAND, WHITE_SCALE, WHITE_REPEAT) };
        let half = width * scale * 0.5;
        let (p, mouths) = (self.p, &self.mouths);
        let rows = p.stations(a, b, 1.5).into_iter().map(|s| {
            let l = lat(s);
            let (l0, l1) = (point(p, s, l - half, 0.04), point(p, s, l + half, 0.04));
            if inside_mouth(mouths, s, l0) || inside_mouth(mouths, s, l1) {
                return None;
            }
            let u = s / (repeat * width);
            Some(vec![Vertex { p: l0, n: Vec3::Y, uv: Vec2::new(u, v0), alpha: 1.0 }, Vertex { p: l1, n: Vec3::Y, uv: Vec2::new(u, v1), alpha: 1.0 }])
        });
        let rows: Vec<_> = rows.collect();
        if yellow { self.yellow.rows(rows) } else { self.white.rows(rows) }
    }

    #[allow(clippy::too_many_arguments)]
    fn line(&mut self, style: LineStyle, a: f32, b: f32, lat: &dyn Fn(f32) -> f32, width: f32, dash: (f32, f32), yellow: bool) {
        match style {
            LineStyle::None => {}
            LineStyle::Solid => self.stripe(a, b, lat, width, yellow),
            LineStyle::Dashed => {
                let (dash, gap) = (dash.0.max(0.2), dash.1.max(0.1));
                // Striche mittig im Abschnitt, damit beide Enden gleich aussehen
                let n = (((b - a) + gap) / (dash + gap)).floor();
                let start = a + ((b - a) - (n * (dash + gap) - gap)) * 0.5;
                for k in 0..n as usize {
                    let s = start + k as f32 * (dash + gap);
                    self.stripe(s, s + dash, lat, width, yellow);
                }
            }
        }
    }

    /// Einfarbig weißes Vieleck aus Punkten (längs in Fahrtrichtung `toward`, quer nach rechts) um `s`/`lat`.
    fn shape(&mut self, s: f32, lat: f32, toward: f32, quad: [[f32; 2]; 4]) {
        let p = self.p;
        let pts = quad.map(|[x, y]| point(p, s + x * toward, lat + y * toward, 0.04));
        self.white.quad(pts, Vec3::Y, paint_uv(pts));
    }

    /// Abbiegepfeil; `turn` −1 = links, +1 = rechts.
    fn arrow(&mut self, s: f32, lat: f32, toward: f32, turn: f32) {
        self.shape(s, lat, toward, [[-2.0, -0.08], [1.2, -0.08], [1.2, 0.08], [-2.0, 0.08]]);
        self.shape(s, lat, toward, [[1.04, 0.0], [1.2, 0.0], [1.2, 0.45 * turn], [1.04, 0.45 * turn]]);
        self.shape(s, lat, toward, [[0.65, 0.45 * turn], [1.59, 0.45 * turn], [1.12, 1.05 * turn], [1.12, 1.05 * turn]]);
    }

    /// Schraffur zwischen den Rändern des Mittelstreifens.
    fn hatch(&mut self, a: f32, b: f32) {
        let p = self.p;
        let mut s = a + 0.5;
        while s < b {
            let m = p.median(s) * 0.5 - 0.15;
            if m > 0.25 {
                let (x0, x1) = (s - m * 0.7, s + m * 0.7);
                if x0 > a && x1 + 0.35 < b {
                    let q = [(x0, -m), (x0 + 0.35, -m), (x1 + 0.35, m), (x1, m)].map(|(s, l)| point(p, s, l.clamp(-p.median(s) * 0.5, p.median(s) * 0.5), 0.04));
                    self.white.quad(q, Vec3::Y, paint_uv(q));
                }
            }
            s += 2.0;
        }
    }

    /// Warte- oder Haltelinie quer über die ankommenden Fahrstreifen.
    fn stop_line(&mut self, control: Control, at: f32, out: f32, lat: [f32; 2]) {
        let Some(m) = self.mouths.iter().find(|m| (m.s - at).abs() < 0.01) else { return };
        let (p, mouth, pos) = (self.p, m.mouth.straight(self.p.half() + 2.0), m.pos);
        // Lage längs, an der ein Punkt mit seitlicher Lage `l` den Abstand `gap` zum Rand hat
        let place = |l: f32, gap: f32| {
            let (mut lo, mut hi) = (0.0f32, 60.0f32);
            for _ in 0..24 {
                let mid = (lo + hi) * 0.5;
                let q = point(p, at + out * mid, l, 0.0);
                if mouth.distance(Vec2::new(q.x, q.z) - pos) < gap { lo = mid } else { hi = mid }
            }
            point(p, at + out * hi, l, 0.04)
        };
        let (dash, gap, depth): (f32, f32, f32) = if control == Control::Stop { (f32::MAX, 0.0, 0.5) } else { (0.5, 0.25, 0.5) };
        let length = (lat[1] - lat[0]).abs();
        let sign = (lat[1] - lat[0]).signum();
        let dash = dash.min(length);
        let mut x = 0.0;
        while x + dash <= length + 1e-3 {
            let (l0, l1) = (lat[0] + sign * x, lat[0] + sign * (x + dash));
            let q = [place(l0, STOP_DISTANCE), place(l1, STOP_DISTANCE), place(l1, STOP_DISTANCE + depth), place(l0, STOP_DISTANCE + depth)];
            self.white.quad(q, Vec3::Y, paint_uv(q));
            x += dash + gap.max(0.01);
        }
    }
}

fn lines(p: &Plan, junctions: &[JunctionInfo], net: &Network) -> Vec<(Mat, Buf)> {
    if !has_lines(p) && p.nodes.is_empty() {
        return Vec::new();
    }
    let l = &p.road.lines;
    let dash = (l.dash, l.gap);
    let mut painter = Painter { p, white: Buf::default(), yellow: Buf::default(), mouths: Vec::new() };
    let draw = &mut painter;
    // Randlinien
    for span in spans(p, junctions, true) {
        draw.mouths = mouths(&span, junctions);
        for side in 0..2 {
            let style = [l.left, l.right][side];
            for (a, b) in p.without_gaps(span.a, span.b, Some(side)) {
                draw.line(style, a, b, &|s| SIGN[side] * (p.edge(s, side) - l.inset - l.width * 0.5), l.width, dash, false);
            }
        }
    }
    // Mittellinien und Abbiegestreifen
    for span in spans(p, junctions, false) {
        draw.mouths = mouths(&span, junctions);
        let wide: Vec<(f32, f32)> = p.medians.iter().map(|m| (m.shape.s0 - m.shape.taper0, m.shape.s1 + m.shape.taper1)).collect();
        let mut plain = vec![(span.a, span.b)];
        for &(x, y) in &wide {
            plain = plain.into_iter().flat_map(|(a, b)| [(a, b.min(x)), (a.max(y), b)]).filter(|(a, b)| b - a > 0.3).collect();
        }
        if p.road.lanes >= 2 {
            for (a, b) in plain {
                centre(draw, a, b, l.centre_left, l.centre_right);
            }
        }
        for m in &p.medians {
            let (full0, full1) = (m.shape.s0.max(span.a), m.shape.s1.min(span.b));
            let (all0, all1) = ((m.shape.s0 - m.shape.taper0).max(span.a), (m.shape.s1 + m.shape.taper1).min(span.b));
            if all1 - all0 < 0.5 {
                continue;
            }
            let boundary = |side: usize| move |s: f32| SIGN[side] * p.median(s) * 0.5;
            let shown = p.road.kind != RoadKind::Track;
            match m.usage {
                MedianUse::Lane { toward } if shown => {
                    let near = ((toward > 0.0) != net.left_hand_traffic) as usize;
                    draw.stripe(all0, all1, &boundary(1 - near), l.width, l.yellow_centre);
                    // Einfahrt über die Verziehung frei, danach gestrichelt
                    draw.line(LineStyle::Dashed, full0, full1, &boundary(near), l.width, (3.0, 1.5), false);
                    let turn = if net.left_hand_traffic { 1.0 } else { -1.0 };
                    let end = if toward > 0.0 { full1 } else { full0 };
                    for back in [7.0, 27.0] {
                        let s = end - toward * back;
                        if s - 3.0 > full0 && s + 3.0 < full1 {
                            draw.arrow(s, 0.0, toward, turn);
                        }
                    }
                }
                MedianUse::Hatched | MedianUse::Raised if shown => {
                    draw.stripe(all0, all1, &boundary(0), l.width, l.yellow_centre);
                    draw.stripe(all0, all1, &boundary(1), l.width, l.yellow_centre);
                    if m.usage == MedianUse::Hatched {
                        draw.hatch(all0, all1);
                    }
                }
                _ => {}
            }
        }
        for a in &p.arrows {
            let (full0, full1) = (a.shape.s0.max(span.a), a.shape.s1.min(span.b));
            let end = if a.toward > 0.0 { full1 } else { full0 };
            for back in [7.0, 27.0] {
                let s = end - a.toward * back;
                if s - 3.0 > full0 && s + 3.0 < full1 {
                    draw.arrow(s, lane_offset(p, s, a.toward, net.left_hand_traffic), a.toward, a.turn);
                }
            }
        }
        for o in &p.outer {
            let (full0, full1) = (o.shape.s0.max(span.a), o.shape.s1.min(span.b));
            if full1 - full0 < 3.0 {
                continue;
            }
            let inner = |s: f32| SIGN[o.side] * (p.half() + p.median(s) * 0.5);
            draw.line(LineStyle::Dashed, full0, full1, &inner, l.width, (3.0, 1.5), false);
            let turn = if net.left_hand_traffic { -1.0 } else { 1.0 };
            let end = if o.toward > 0.0 { full1 } else { full0 };
            for back in [7.0, 27.0] {
                let s = end - o.toward * back;
                if s - 3.0 > full0 && s + 3.0 < full1 {
                    draw.arrow(s, inner(s) + SIGN[o.side] * o.shape.width * 0.5, o.toward, turn);
                }
            }
        }
    }
    // Durchgehende Leitlinie in Kreuzungen und Wartelinien
    for &(n, a) in &p.nodes {
        let (j, arm) = (&junctions[n], &junctions[n].arms[a]);
        if j.is_joint() {
            continue;
        }
        let control = if j.is_roundabout() { Some(Control::GiveWay) } else { stop_style(j, p) };
        if arm.through {
            let marked = l.centre_left != LineStyle::None || l.centre_right != LineStyle::None;
            if marked && p.road.lanes >= 2 && control.is_some() && p.median(arm.s) < 0.05 {
                let (a, b) = (arm.s.min(arm.s + arm.out * arm.cut), arm.s.max(arm.s + arm.out * arm.cut));
                draw.mouths.clear();
                draw.line(LineStyle::Dashed, a, b, &|_| 0.0, l.width, (1.5, 1.5), l.yellow_centre);
            }
            continue;
        }
        let Some(control) = control.filter(|_| p.road.kind != RoadKind::Track) else { continue };
        let toward = -arm.out;
        if p.road.one_way && toward < 0.0 {
            continue; // hier fährt nur Verkehr von der Kreuzung weg
        }
        let s = arm.s + arm.out * arm.cut;
        let near = ((toward > 0.0) != net.left_hand_traffic) as usize;
        let margin = 0.2;
        let lat = if p.road.lanes < 2 || p.road.one_way {
            [-p.core(s, 0) + margin, p.core(s, 1) - margin]
        } else {
            let turning = matches!(p.median_use(s), Some((MedianUse::Lane { toward: t }, _)) if t == toward);
            let inner = p.median(s) * 0.5 * if turning { -1.0 } else { 1.0 } + 0.1;
            [SIGN[near] * inner, SIGN[near] * (p.core(s, near) - margin)]
        };
        let mouth = arm.mouth.clone().map(|mouth| MouthAt { pos: j.pos, dir: arm.dir, s: arm.s, mouth });
        draw.mouths = mouth.into_iter().filter(|m| !matches!(m.mouth, Mouth::Centre)).collect();
        draw.stop_line(control, arm.s, arm.out, lat);
    }
    [(Mat::White, painter.white), (Mat::Yellow, painter.yellow)].into_iter().filter(|(_, b)| !b.is_empty()).collect()
}

fn centre(draw: &mut Painter, a: f32, b: f32, left: LineStyle, right: LineStyle) {
    let l = draw.p.road.lines.clone();
    let dash = (l.dash, l.gap);
    match (left, right) {
        (LineStyle::None, style) | (style, LineStyle::None) => draw.line(style, a, b, &|_| 0.0, l.width, dash, l.yellow_centre),
        _ => {
            let off = l.width;
            draw.line(left, a, b, &|_| -off, l.width, dash, l.yellow_centre);
            draw.line(right, a, b, &|_| off, l.width, dash, l.yellow_centre);
        }
    }
}

/// Querprofil einer Extrusion: zwei Punkte (seitlich, hoch), Normale, Bildband.
struct Face {
    a: [f32; 2],
    b: [f32; 2],
    normal: [f32; 2],
    band: [f32; 2],
}

/// Zieht ein Profil entlang der Straße. `offset(s)` = seitliche Lage des Profilursprungs, `side` spiegelt.
fn sweep(p: &Plan, stations: &[f32], side: usize, offset: &dyn Fn(f32) -> f32, rise: &dyn Fn(f32) -> f32, faces: &[Face], along: &dyn Fn(f32) -> f32, out: &mut Buf) {
    for f in faces {
        out.rows(stations.iter().map(|&s| {
            let (_, d) = p.path.at(s);
            let r = right(d) * SIGN[side];
            let n = Vec3::new(r.x * f.normal[0], f.normal[1], r.y * f.normal[0]);
            let k = rise(s);
            let up = |y: f32| if y > 0.0 { y * k } else { y };
            let v = |q: [f32; 2], across: f32| Vertex { p: point(p, s, SIGN[side] * (offset(s) + q[0]), up(q[1])), n, uv: Vec2::new(along(s), across), alpha: 1.0 };
            Some(vec![v(f.a, f.band[0]), v(f.b, f.band[1])])
        }));
    }
}

/// Lagen eines Abschnitts auf einer Seite: Einmündungen und Kreuzungen ausgespart.
fn stretches(p: &Plan, junctions: &[JunctionInfo], from: f32, to: f32, side: usize, offset: &dyn Fn(f32) -> f32) -> Vec<(f32, f32)> {
    let (a, b) = (p.path.s_at(from.min(to)), p.path.s_at(from.max(to)));
    let mut out = Vec::new();
    for span in spans(p, junctions, true) {
        let near = mouths(&span, junctions);
        for (x, y) in p.without_gaps(span.a.max(a), span.b.min(b), Some(side)) {
            if y - x < 0.5 {
                continue;
            }
            // Teil außerhalb der durchgehenden Fahrbahn
            let free: Vec<f32> = p.stations(x, y, 0.5).into_iter().filter(|&s| !inside_mouth(&near, s, point(p, s, SIGN[side] * offset(s), 0.0))).collect();
            if let (Some(&s0), Some(&s1)) = (free.first(), free.last()) {
                if s1 - s0 > 0.5 {
                    out.push((s0, s1));
                }
            }
        }
    }
    out
}

/// Fahrbahnrand mit Gehweg dahinter.
struct WalkRow {
    p: Vec3,
    /// Quer von der Fahrbahn weg.
    side: Vec2,
    width: f32,
    height: f32,
    along: f32,
}

/// Bildkoordinaten eines Belags: längs in Metern, quer als Anteil des Bilds.
fn uv(tex: &Surface, along: f32, across: f32) -> Vec2 {
    let u = along / tex.repeat.max(0.5);
    if tex.horizontal { Vec2::new(u, across) } else { Vec2::new(across, u) }
}

fn walk_rows(rows: &[WalkRow], tex: &Surface, out: &mut Buf) {
    let top = tex.road;
    let kerb = tex.edge.unwrap_or([top[0], top[0] + (top[1] - top[0]) * 0.1]);
    let edge = |r: &WalkRow| tex.edge_width.clamp(0.02, 1.0).min(r.width * 0.5);
    // Je Fläche: Normale (quer, hoch), zwei Punkte (quer, hoch, Bildanteil)
    type Line = [f32; 3];
    type Profile = fn(&WalkRow, f32, [f32; 2], [f32; 2]) -> (Line, Line);
    let faces: [([f32; 2], Profile); 4] = [
        ([-1.0, 0.0], |r, _, k, _| ([0.0, -0.3, k[0]], [0.0, r.height, k[1]])),
        ([0.0, 1.0], |r, e, k, _| ([0.0, r.height, k[0]], [e, r.height, k[1]])),
        ([0.0, 1.0], |r, e, _, t| ([e, r.height, t[0]], [r.width, r.height + 0.02, t[1]])),
        ([1.0, 0.0], |r, _, k, _| ([r.width, r.height + 0.02, k[0]], [r.width, -0.3, k[1]])),
    ];
    for (normal, profile) in faces {
        out.rows(rows.iter().map(|r| {
            let (a, b) = profile(r, edge(r), kerb, top);
            let side = Vec3::new(r.side.x, 0.0, r.side.y);
            let v = |[x, y, across]: Line| Vertex { p: r.p + side * x + Vec3::Y * y, n: side * normal[0] + Vec3::Y * normal[1], uv: uv(tex, r.along, across), alpha: 1.0 };
            Some(vec![v(a), v(b)])
        }));
    }
}

/// An freien Enden auf 2 cm abgesenkt.
fn lowered(height: f32, distance: f32, ramp: f32) -> f32 {
    (height * (distance / ramp).clamp(0.0, 1.0)).max(height.min(0.02))
}

fn sidewalk(p: &Plan, junctions: &[JunctionInfo], x: &super::Section, width: f32, height: f32, tex: &Surface, out: &mut Buf) {
    let (width, height) = (width.max(0.4), height.max(0.01));
    for &side in x.side.indices() {
        let offset = |s: f32| p.edge(s, side);
        for (a, b) in stretches(p, junctions, x.from, x.to, side, &offset) {
            let cuts = p.walk_cuts.iter().filter(|c| c.0 == side);
            let mut parts = vec![(a, b)];
            for &(_, c0, c1) in cuts.clone() {
                parts = parts.into_iter().flat_map(|(x, y)| [(x, y.min(c0)), (x.max(c1), y)]).filter(|(x, y)| y - x > 0.05).collect();
            }
            for (a, b) in parts {
                // Wo eine Ecke anschließt, läuft der Gehweg in voller Höhe weiter
                let joined = |s: f32| cuts.clone().any(|c| (c.1 - s).abs() < 0.2 || (c.2 - s).abs() < 0.2);
                let ramp = 1.2f32.min((b - a) * 0.4);
                let mut stations = p.stations(a, b, 2.0);
                stations.extend([a + ramp, b - ramp]);
                stations.sort_by(f32::total_cmp);
                let free = [!joined(a), !joined(b)];
                let rows: Vec<WalkRow> = stations.iter().map(|&s| {
                    let distance = (if free[0] { s - a } else { f32::MAX }).min(if free[1] { b - s } else { f32::MAX });
                    WalkRow { p: point(p, s, SIGN[side] * offset(s), 0.0), side: right(p.path.at(s).1) * SIGN[side], width, height: lowered(height, distance, ramp), along: s }
                }).collect();
                walk_rows(&rows, tex, out);
            }
        }
    }
}

/// Gehweg um eine Kreuzungsecke.
fn corner_walk(w: &Strip, tex: &Surface, out: &mut Buf) {
    let mut pts: Vec<(Vec2, f32)> = Vec::new();
    for &q in &w.pts {
        if pts.last().is_none_or(|l| l.0.distance(q.0) > 0.03) {
            pts.push(q);
        }
    }
    if pts.len() < 2 {
        return;
    }
    let mut along = vec![0.0f32];
    along.extend(pts.windows(2).scan(0.0, |s, w| {
        *s += w[0].0.distance(w[1].0);
        Some(*s)
    }));
    let (n, total) = (pts.len(), along[pts.len() - 1]);
    let dir = |i: usize| (pts[(i + 1).min(n - 1)].0 - pts[i.saturating_sub(1)].0).normalize_or(Vec2::X);
    let ramp = 1.2f32.min(total * 0.4);
    let rows: Vec<WalkRow> = (0..n).map(|i| {
        let (s, t) = (along[i], along[i] / total);
        let mix = |v: [f32; 2]| v[0] + (v[1] - v[0]) * t;
        // In einer engen Kurve darf die Innenkante nicht über ihren Mittelpunkt hinausreichen
        let (k0, k1) = (i.saturating_sub(1), (i + 1).min(n - 1));
        let turn = dir(k0).angle_to(dir(k1)) * w.sign;
        let limit = if turn > 1e-3 { (along[k1] - along[k0]) / turn * 0.95 } else { f32::MAX };
        let distance = (if w.open[0] { s } else { f32::MAX }).min(if w.open[1] { total - s } else { f32::MAX });
        WalkRow { p: Vec3::new(pts[i].0.x, pts[i].1, pts[i].0.y), side: right(dir(i)) * w.sign, width: mix(w.width).min(limit).max(0.2), height: lowered(mix(w.height), distance, ramp), along: s }
    }).collect();
    walk_rows(&rows, tex, out);
}

/// Schutzplanke mit W-Profil und Pfosten; dazu ein einfacher Kollisionskörper.
fn guardrail(p: &Plan, junctions: &[JunctionInfo], x: &super::Section, offset: f32) -> (Buf, Buf) {
    let (mut out, mut hull) = (Buf::default(), Buf::default());
    let profile: [[f32; 2]; 7] = [[0.0, 0.44], [0.08, 0.49], [0.08, 0.55], [0.01, 0.60], [0.08, 0.65], [0.08, 0.71], [0.0, 0.76]];
    let mut faces = Vec::new();
    for w in profile.windows(2) {
        let d = [w[1][0] - w[0][0], w[1][1] - w[0][1]];
        let len = d[0].hypot(d[1]);
        // Vorderseite zeigt zur Fahrbahn; das Profil wölbt sich zu ihr hin
        let n = [-d[1] / len, -d[0] / len];
        let k = |y: f32| METAL[0] + (METAL[1] - METAL[0]) * (y - 0.44) / 0.32;
        for sign in [1.0, -1.0] {
            faces.push(Face { a: [-w[0][0], w[0][1]], b: [-w[1][0], w[1][1]], normal: [n[0] * sign, n[1] * sign], band: [k(w[0][1]), k(w[1][1])] });
        }
    }
    for &side in x.side.indices() {
        let place = |s: f32| p.reach(s, side) + offset.max(0.0) + 0.1;
        for (a, b) in stretches(p, junctions, x.from, x.to, side, &place).into_iter().filter(|(a, b)| b - a >= RAIL_MIN) {
            let drop = 3.0f32.min((b - a) * 0.3);
            let mut stations = p.stations(a, b, 1.0);
            stations.extend([a + drop, b - drop]);
            stations.extend((1..((b - a) / RAIL_ELEMENT).ceil() as usize).map(|k| a + k as f32 * RAIL_ELEMENT));
            stations.sort_by(f32::total_cmp);
            // Enden bis in den Boden abgesenkt
            let rise = |s: f32| ((s - a).min(b - s) / drop).clamp(0.0, 1.0) * 1.05 - 0.05;
            // Elemente abwechselnd vorwärts und rückwärts über das saubere Stück der Textur
            let along = |s: f32| {
                let t = ((s - a) / RAIL_ELEMENT).rem_euclid(2.0);
                METAL_LENGTH[0] + (METAL_LENGTH[1] - METAL_LENGTH[0]) * if t > 1.0 { 2.0 - t } else { t }
            };
            sweep(p, &stations, side, &place, &rise, &faces, &along, &mut out);
            let boxes = [
                Face { a: [-0.09, -0.2], b: [-0.09, 0.78], normal: [-1.0, 0.0], band: METAL },
                Face { a: [-0.09, 0.78], b: [0.09, 0.78], normal: [0.0, 1.0], band: METAL },
                Face { a: [0.09, 0.78], b: [0.09, -0.2], normal: [1.0, 0.0], band: METAL },
            ];
            sweep(p, &p.stations(a, b, 3.0), side, &place, &rise, &boxes, &|_| METAL_LENGTH[0], &mut hull);
            let n = ((b - a - 2.0 * drop) / 4.0).ceil().max(1.0) as usize;
            for k in 0..=n {
                let s = a + drop + (b - a - 2.0 * drop) * k as f32 / n as f32;
                post(p, s, SIGN[side] * (place(s) + 0.07), &mut out);
            }
        }
    }
    (out, hull)
}

fn post(p: &Plan, s: f32, lat: f32, out: &mut Buf) {
    let (_, d) = p.path.at(s);
    let (f, r) = (Vec3::new(d.x, 0.0, d.y) * 0.05, Vec3::new(-d.y, 0.0, d.x) * 0.06);
    let c = point(p, s, lat, 0.0);
    let (lo, hi) = (Vec3::Y * -0.4, Vec3::Y * 0.72);
    let uv = [Vec2::new(0.1, METAL[0]), Vec2::new(0.13, METAL[0]), Vec2::new(0.13, METAL[1]), Vec2::new(0.1, METAL[1])];
    for (a, b) in [(f, r), (r, -f), (-f, -r), (-r, f)] {
        out.quad([c + a - b + lo, c + a + b + lo, c + a + b + hi, c + a - b + hi], a.normalize(), uv);
    }
    out.quad([c - f - r + hi, c + f - r + hi, c + f + r + hi, c - f + r + hi], Vec3::Y, uv);
}

/// Pflaster der Mittelinsel bei `s`: vom Abschnitt, der dort liegt.
fn island_paving(p: &Plan, s: f32) -> String {
    let t = p.path.t_at(s);
    let own = p.road.sections.iter().filter_map(|x| match &x.kind {
        SectionKind::Island { paving, .. } if t >= x.from.min(x.to) - 0.01 && t <= x.from.max(x.to) + 0.01 => Some(paving.clone()),
        _ => None,
    });
    own.into_iter().next().unwrap_or_else(|| super::SLABS.into())
}

/// Erhöhte Mittelinseln je Pflaster.
fn islands(p: &Plan, junctions: &[JunctionInfo], net: &Network) -> Vec<(Mat, Buf)> {
    let mut all: Vec<(Mat, Buf)> = Vec::new();
    for m in p.medians.iter().filter(|m| m.usage == MedianUse::Raised) {
        let tex = net.paving(&island_paving(p, (m.shape.s0 + m.shape.s1) * 0.5));
        let (top, kerb) = (tex.road, tex.edge.unwrap_or(tex.road));
        let mat = Mat::Paving(tex.name.clone());
        let at = all.iter().position(|x| x.0 == mat).unwrap_or_else(|| {
            all.push((mat, Buf::default()));
            all.len() - 1
        });
        let out = &mut all[at].1;
        for span in spans(p, junctions, false) {
            let (a, b) = ((m.shape.s0 - m.shape.taper0).max(span.a), (m.shape.s1 + m.shape.taper1).min(span.b));
            let half = |s: f32| (m.shape.at(s) * 0.5 - 0.3).max(0.0);
            let stations: Vec<f32> = p.stations(a, b.max(a + 0.1), 1.0).into_iter().filter(|&s| half(s) > 0.02).collect();
            if stations.len() < 2 {
                continue;
            }
            let k = 0.12;
            for sign in SIGN {
                out.rows(stations.iter().map(|&s| {
                    let n = right(p.path.at(s).1) * sign;
                    let v = |y: f32, across: f32| Vertex { p: point(p, s, sign * half(s), y), n: Vec3::new(n.x, 0.0, n.y), uv: uv(&tex, s, across), alpha: 1.0 };
                    Some(vec![v(-0.3, kerb[0]), v(k, kerb[1])])
                }));
            }
            out.rows(stations.iter().map(|&s| {
                let v = |l: f32, across: f32| Vertex { p: point(p, s, l, k), n: Vec3::Y, uv: uv(&tex, s, across), alpha: 1.0 };
                Some(vec![v(-half(s), top[0]), v(half(s), top[1])])
            }));
            // Stirnseiten
            for (s, sign) in [(stations[0], -1.0), (*stations.last().unwrap(), 1.0)] {
                let d = p.path.at(s).1 * sign;
                let q = [(-half(s), -0.3), (half(s), -0.3), (half(s), k), (-half(s), k)].map(|(l, y)| point(p, s, l, y));
                let uvs = [(0.0, kerb[0]), (2.0 * half(s), kerb[0]), (2.0 * half(s), kerb[1]), (0.0, kerb[1])].map(|(x, v)| uv(&tex, x, v));
                out.quad(q, Vec3::new(d.x, 0.0, d.y), uvs);
            }
        }
    }
    all
}

/// Drehung um Y (Grad), die +Z auf `d` legt.
pub(crate) fn yaw(d: Vec2) -> f32 {
    d.x.atan2(d.y).to_degrees()
}

/// Abstand der Leitpfosten: in Kurven dichter, angelehnt an die HWBV.
pub(crate) fn post_spacing(spacing: f32, radius: f32) -> f32 {
    let limit = match radius {
        r if r < 30.0 => 5.0,
        r if r < 60.0 => 10.0,
        r if r < 120.0 => 15.0,
        r if r < 250.0 => 20.0,
        r if r < 600.0 => 30.0,
        _ => f32::MAX,
    };
    spacing.min(limit)
}

fn posts(p: &Plan, junctions: &[JunctionInfo], x: &super::Section, offset: f32, spacing: f32, curves: bool) -> Vec<(Vec3, f32)> {
    let mut out = Vec::new();
    let spacing = spacing.clamp(1.0, 500.0);
    for &side in x.side.indices() {
        let place = |s: f32| p.reach(s, side) + offset;
        for (a, b) in stretches(p, junctions, x.from, x.to, side, &place) {
            let mut s = a + 0.01;
            while s <= b {
                let (_, d) = p.path.at(s);
                // Prefab: +X zeigt von der Straße weg, +Z dem Verkehr auf dieser Seite entgegen
                out.push((point(p, s, SIGN[side] * place(s), 0.0), yaw(-d * SIGN[side])));
                s += if curves { post_spacing(spacing, p.path.radius(s, 10.0)) } else { spacing };
            }
        }
    }
    out
}

fn rail_models(p: &Plan, junctions: &[JunctionInfo], x: &super::Section, offset: f32, [length, turn, shift]: [f32; 3]) -> Vec<(Vec3, f32)> {
    let mut out = Vec::new();
    let length = length.clamp(0.2, 100.0);
    for &side in x.side.indices() {
        let place = |s: f32| p.reach(s, side) + offset;
        for (a, b) in stretches(p, junctions, x.from, x.to, side, &place) {
            // Elemente als Sehnen aneinander: das nächste beginnt, wo das vorige endet
            let mut s = a;
            loop {
                let start = point(p, s, SIGN[side] * place(s), 0.0);
                let (mut lo, mut hi) = (s, s + length * 2.0);
                for _ in 0..20 {
                    let mid = (lo + hi) * 0.5;
                    if point(p, mid, SIGN[side] * place(mid), 0.0).distance(start) < length { lo = mid } else { hi = mid }
                }
                if hi > b + 0.05 || hi > p.path.len() + 0.05 {
                    break;
                }
                let end = point(p, hi, SIGN[side] * place(hi), 0.0);
                let d = Vec2::new(end.x - start.x, end.z - start.z) * -SIGN[side];
                let along = d.normalize_or_zero() * shift;
                out.push(((start + end) * 0.5 - Vec3::new(along.x, 0.0, along.y), yaw(d) + turn));
                s = hi;
            }
        }
    }
    out
}

pub(crate) fn build_road(layout: &Layout, index: usize, net: &Network) -> RoadMesh {
    let (p, junctions) = (&layout.plans[index], &layout.junctions[..]);
    let mut out = RoadMesh::default();
    let mut push = |name: String, kind, subsets: Vec<(Mat, Buf)>| {
        let subsets: Vec<_> = subsets.into_iter().filter(|(_, b)| !b.is_empty()).collect();
        if !subsets.is_empty() {
            out.parts.push(Part { name, kind, subsets });
        }
    };
    let tex = net.surface(&p.road.surface);
    push("surface".into(), PartKind::Surface, vec![(Mat::Surface(tex.name.clone()), surface(p, junctions, &tex))]);
    push("markings".into(), PartKind::Lines, lines(p, junctions, net));
    push("islands".into(), PartKind::Solid, islands(p, junctions, net));
    let mut instances = Vec::new();
    for (i, x) in p.road.sections.iter().enumerate() {
        let n = i + 1;
        match &x.kind {
            SectionKind::Sidewalk { width, height, paving } => {
                let tex = net.paving(paving);
                let mut buf = Buf::default();
                sidewalk(p, junctions, x, *width, *height, &tex, &mut buf);
                for w in layout.walks.iter().filter(|w| w.road == index && w.section == i) {
                    corner_walk(w, &tex, &mut buf);
                }
                push(format!("sidewalk{n:02}"), PartKind::Solid, vec![(Mat::Paving(tex.name.clone()), buf)]);
            }
            SectionKind::Guardrail { offset, model, .. } if model.is_empty() => {
                let (rail, hull) = guardrail(p, junctions, x, *offset);
                push(format!("guardrail{n:02}"), PartKind::Rail, vec![(Mat::Rail, rail)]);
                push(format!("guardrail{n:02}Collision"), PartKind::RailCollision, vec![(Mat::Rail, hull)]);
            }
            SectionKind::Guardrail { offset, model, length, turn, shift } => {
                instances.push(Instances { name: format!("guardrail{n:02}"), model: model.clone(), places: rail_models(p, junctions, x, *offset, [*length, *turn, *shift]) });
            }
            SectionKind::Posts { offset, spacing, closer_in_curves, model } if !model.is_empty() => {
                instances.push(Instances { name: format!("posts{n:02}"), model: model.clone(), places: posts(p, junctions, x, *offset, *spacing, *closer_in_curves) });
            }
            _ => {}
        }
    }
    out.instances = instances.into_iter().filter(|i| !i.places.is_empty()).collect();
    out
}

/// Kreisfahrbahn und Mittelinsel eines Kreisverkehrs.
pub(crate) fn build_roundabout(layout: &Layout, j: &JunctionInfo, net: &Network) -> RoadMesh {
    let (outer, width) = (j.ring_radius(), j.ring_width());
    let r = outer - width * 0.5;
    // Naht zwischen zwei Zufahrten, damit keine Lücke über den Anfang reicht
    let mut angles: Vec<f32> = j.arms.iter().map(|a| a.dir.to_angle().rem_euclid(std::f32::consts::TAU)).collect();
    angles.sort_by(f32::total_cmp);
    let next = |i: usize| if i + 1 < angles.len() { angles[i + 1] } else { angles[0] + std::f32::consts::TAU };
    let seam = (0..angles.len()).max_by(|&a, &b| (next(a) - angles[a]).total_cmp(&(next(b) - angles[b]))).map_or(0.0, |i| (angles[i] + next(i)) * 0.5);
    let n = ((r * std::f32::consts::TAU / 0.75) as usize).max(32);
    // Winkel fallend: außen liegt damit rechts der Achse
    let pts = (0..=n).map(|k| {
        let a = seam - k as f32 / n as f32 * std::f32::consts::TAU;
        let q = j.pos + Vec2::from_angle(a) * r;
        (Vec3::new(q.x, j.height, q.y), k as f32)
    });
    let Some(path) = Path::from_points(pts.collect(), true) else { return RoadMesh::default() };
    let main = j.arms.iter().map(|a| &layout.plans[a.road].road).max_by_key(|r| r.kind.rank());
    let Some(main) = main else { return RoadMesh::default() };
    let mut road = Road { width, lanes: 1, sections: Vec::new(), ..main.clone() };
    let marked = main.kind != RoadKind::Track;
    let edge = if marked { LineStyle::Solid } else { LineStyle::None };
    (road.lines.left, road.lines.right) = (edge, edge);
    let h = vec![j.height; path.p.len()];
    let mut plan = Plan::plain(road, path, h);
    for arm in &j.arms {
        let p = &layout.plans[arm.road];
        let flare = p.flares.iter().filter(|f| (f.at - arm.s).abs() < 0.01 && f.out == arm.out).map(|f| f.full).fold(0.0, f32::max);
        let half = p.half() + flare;
        let (s, _) = plan.path.project(j.pos + arm.dir * r);
        let reach = (half / outer).min(1.5).asin_or_quarter() * r;
        plan.gaps.push(super::layout::Gap { s0: s - reach, s1: s + reach, side: 1 });
    }
    let mut out = RoadMesh::default();
    let tex = net.surface(&plan.road.surface);
    out.parts.push(Part { name: "surface".into(), kind: PartKind::Surface, subsets: vec![(Mat::Surface(tex.name.clone()), surface(&plan, &[], &tex))] });
    let l = lines(&plan, &[], net);
    if !l.is_empty() {
        out.parts.push(Part { name: "markings".into(), kind: PartKind::Lines, subsets: l });
    }
    let paving = net.paving(&j.settings.paving);
    out.parts.push(Part { name: "island".into(), kind: PartKind::Solid, subsets: vec![(Mat::Paving(paving.name.clone()), centre_island(j, outer - width + 0.1, &paving))] });
    out
}

trait Quarter {
    fn asin_or_quarter(self) -> f32;
}

impl Quarter for f32 {
    /// Arkussinus, ab 1 ein Viertelkreis.
    fn asin_or_quarter(self) -> f32 {
        if self >= 1.0 { std::f32::consts::FRAC_PI_2 } else { self.asin() }
    }
}

fn centre_island(j: &JunctionInfo, radius: f32, tex: &Surface) -> Buf {
    let mut out = Buf::default();
    let n = 96;
    let kerb = tex.edge.unwrap_or(tex.road);
    let angle = |k: usize| k as f32 / n as f32 * std::f32::consts::TAU;
    let k = 0.15;
    let mut ring = |r0: f32, y0: f32, r1: f32, y1: f32, side: bool| {
        out.rows((0..=n).map(|i| {
            let d = Vec2::from_angle(angle(i));
            let normal = if side { Vec3::new(d.x, 0.0, d.y) } else { Vec3::Y };
            let v = |r: f32, y: f32, across: f32| Vertex { p: Vec3::new(j.pos.x + d.x * r, j.height + y, j.pos.y + d.y * r), n: normal, uv: uv(tex, angle(i) * radius, across), alpha: 1.0 };
            Some(vec![v(r0, y0, kerb[0]), v(r1, y1, kerb[1])])
        }));
    };
    let inner = (radius - KERB_WIDTH).max(0.1);
    ring(radius, -0.3, radius, k, true);
    ring(radius, k, inner, k, false);
    // Pflaster in geraden Bahnen, leicht gewölbt: Ringe würden zur Mitte hin zusammenlaufen. Eine Bahn ist so breit
    // wie das Band der Textur (quadratische Pixel).
    let [t0, t1] = tex.road;
    let lane = ((t1 - t0).abs() * tex.repeat).clamp(0.3, 50.0);
    let count = (inner / lane).ceil() as i32;
    let dome = |x: f32, y: f32| k + 0.25 * (1.0 - (x * x + y * y) / (inner * inner)).max(0.0);
    // Dieselben Winkel wie der Bordstein, damit beide Ränder zusammenfallen
    let columns: Vec<(f32, f32)> = (0..=n / 2).map(|i| (inner * angle(i).cos(), inner * angle(i).sin().max(0.0))).collect();
    for b in -count..count {
        // Höchstens 1 m breit, damit die Wölbung rund bleibt
        let parts = lane.ceil() as i32;
        for part in 0..parts {
            let at = |f: i32| (b as f32 + f as f32 / parts as f32) * lane;
            let (y0, y1) = (at(part), at(part + 1));
            out.rows(columns.iter().map(|&(x, h)| {
                let (a, c) = (y0.clamp(-h, h), y1.clamp(-h, h));
                let v = |y: f32| Vertex { p: Vec3::new(j.pos.x + x, j.height + dome(x, y), j.pos.y + y), n: Vec3::Y, uv: uv(tex, x + inner, t0 + (t1 - t0) * (y / lane - b as f32)), alpha: 1.0 };
                Some(vec![v(a), v(c)])
            }));
        }
    }
    out
}
