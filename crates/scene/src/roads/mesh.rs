//! Meshes einer Straße: Fahrbahn, Linien, Gehwege, Leitplanken, Verkehrsinseln und Standorte von Modellen.
//! Bildkoordinaten zählen hier von oben (v = 0 oberer Rand), die Datei speichert `1 − v`.

use glam::{Vec2, Vec3};

use super::layout::{has_lines, lane_offset, stop_style, Gap, JunctionInfo, Layout, MedianUse, Mouth, Plan, SIGN, STOP_DISTANCE};
use super::path::{right, Path};
use super::walk::Strip;
use super::ways::{ribbon, Band, Way};
use super::{Blending, Control, LineStyle, Network, Road, RoadKind, SectionKind, Surface};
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
    /// Bitumenfuge.
    Seam,
    Cracks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PartKind {
    Surface,
    /// Belag einer Kreuzung über den Enden der Straßen, von unten nach oben gezählt ab 1.
    Crossing(u8),
    /// Loser Belag einer Einmündung: überdeckt auch die Linien der Hauptstraße.
    Dirt(u8),
    Patches { over: bool },
    /// Fugen und Risse.
    Seams { over: bool },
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
    pub fn vertex(&mut self, p: Vec3, n: Vec3, uv: Vec2, alpha: f32) -> u32 {
        self.colors.push([0.0, 1.0, 1.0, alpha]);
        self.b.vertex(p, n, Vec2::new(uv.x, 1.0 - uv.y))
    }

    pub fn is_empty(&self) -> bool {
        self.b.idx.is_empty()
    }

    /// Fläche aus gleich langen Zeilen; `None` unterbricht.
    pub fn rows(&mut self, rows: impl IntoIterator<Item = Option<Vec<Vertex>>>) {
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

    pub fn append(&mut self, o: Buf) {
        self.colors.extend(o.colors);
        self.b.append(o.b);
    }

    pub fn quad(&mut self, p: [Vec3; 4], n: Vec3, uv: [Vec2; 4]) {
        let i = [0, 1, 2, 3].map(|k| self.vertex(p[k], n, uv[k], 1.0));
        self.b.tri(i[0], i[1], i[2]);
        self.b.tri(i[0], i[2], i[3]);
    }
}

#[derive(Clone)]
pub(super) struct Vertex {
    pub p: Vec3,
    pub n: Vec3,
    pub uv: Vec2,
    pub alpha: f32,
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
pub(super) fn paint_uv(p: [Vec3; 4]) -> [Vec2; 4] {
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
pub(super) const FADE: f32 = 0.25;

/// Abschnitt einer Straße zwischen zwei Kreuzungen.
pub(crate) struct Span {
    pub a: f32,
    pub b: f32,
    /// Kreuzung und Zufahrt am Anfang bzw. Ende.
    pub ends: [Option<(usize, usize)>; 2],
}

/// Wo eine Straße an Kreuzungen getrennt wird.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Cut {
    /// Nur an Zufahrten, die dort enden, in der Kreuzungsmitte (Gehweg, Leitplanke).
    Ends,
    /// An jeder Kreuzung im Abstand `cut` (Fahrstreifen).
    Lanes,
    /// An jeder Kreuzung am Anfang der Eckausrundung (Verkehr).
    Drive,
    /// Am Ende der Kreuzungsfläche (Randlinien).
    Limit,
    /// Wie `Limit` samt Kreisel, aber etwas darunter, damit die Beläge überlappen.
    Blend,
}

pub(crate) fn spans(p: &Plan, junctions: &[JunctionInfo], cut: Cut) -> Vec<Span> {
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
        let arm = |sign: f32| here.iter().copied().find(|&(_, k)| j.arms[k].out == sign && !(cut == Cut::Ends && j.arms[k].through));
        let (back, ahead) = (arm(-1.0), arm(1.0));
        if back.is_none() && ahead.is_none() {
            continue;
        }
        let s = j.arms[here[0].1].s;
        let gap = |k: Option<(usize, usize)>| k.map_or(0.0, |(_, k)| match cut {
            Cut::Lanes => j.arms[k].cut,
            Cut::Drive => j.arms[k].drive,
            Cut::Limit if !j.is_roundabout() => j.arms[k].limit,
            Cut::Blend => j.arms[k].limit - j.arms[k].blend(),
            _ => 0.0,
        });
        out.push(Span { a, b: s - gap(back), ends: [start, back] });
        let exists = here.iter().any(|&(_, k)| j.arms[k].out > 0.0);
        (a, start) = if exists { (s + gap(ahead), ahead) } else { (f32::MAX, None) };
    }
    out.push(Span { a, b: p.path.len(), ends: [start, None] });
    out.retain(|s| s.b - s.a > 0.2);
    out
}

/// Fahrbahnrand der durchgehenden Straße an einem Abschnittsende.
pub(super) struct MouthAt {
    pos: Vec2,
    s: f32,
    mouth: Mouth,
}

fn mouths(span: &Span, junctions: &[JunctionInfo]) -> Vec<MouthAt> {
    let ends = span.ends.iter().flatten();
    ends.filter_map(|&(n, a)| {
        let (j, arm) = (&junctions[n], &junctions[n].arms[a]);
        arm.mouth.clone().map(|mouth| MouthAt { pos: j.pos, s: arm.s, mouth })
    })
    .collect()
}

/// Kreuzungsumfeld, in dem Punkte gegen die durchgehende Straße geprüft werden (m).
const MOUTH_RANGE: f32 = 80.0;

pub(crate) fn point(p: &Plan, s: f32, lat: f32, up: f32) -> Vec3 {
    let (c, d) = p.path.at(s);
    let q = c + right(d) * lat;
    Vec3::new(q.x, p.height(s) + up, q.y)
}

fn inside_mouth(mouths: &[MouthAt], s: f32, q: Vec3) -> bool {
    mouths.iter().any(|m| (s - m.s).abs() < MOUTH_RANGE && !matches!(m.mouth, Mouth::Centre) && m.mouth.distance(Vec2::new(q.x, q.z) - m.pos) < 0.05)
}

fn surface(p: &Plan, junctions: &[JunctionInfo], tex: &Surface, blend: &Blending) -> Buf {
    let way = Way::road(p);
    let mut out = Buf::default();
    // In Kreuzungen und Kreiseln übernimmt deren eigene Fläche
    for span in spans(p, junctions, Cut::Blend) {
        let open = [span.a <= 0.01 && !touches(p, junctions, 0.0), span.b >= p.path.len() - 0.01 && !touches(p, junctions, p.path.len())];
        let alpha = |_: Vec2, s: f32, lat: f32| {
            let side = (lat > 0.0) as usize;
            let mut a = ((p.core(s, side) - lat.abs()) / FADE).clamp(0.0, 1.0);
            if open[0] {
                a *= ((s - span.a) / 0.5).clamp(0.0, 1.0);
            }
            if open[1] {
                a *= ((span.b - s) / 0.5).clamp(0.0, 1.0);
            }
            a
        };
        let height = |_: Vec2, s: f32| p.height(s);
        ribbon(&way, way.frame(), span.a, span.b, &Band { tex, blend, alpha: &alpha, height: &height, cut: None, splits: Vec::new() }).write(0.02, 1.0, &mut out);
    }
    out
}

fn touches(p: &Plan, junctions: &[JunctionInfo], s: f32) -> bool {
    p.path.closed || p.nodes.iter().any(|&(n, a)| (junctions[n].arms[a].s - s).abs() < 0.01)
}

/// Weiße Linie entlang freier Punkte, bei `dash` (Strich, Lücke) gestrichelt.
pub(super) fn paint_ribbon(pts: &[Vec3], width: f32, dash: Option<(f32, f32)>, out: &mut Buf) {
    let n = pts.len();
    if n < 2 {
        return;
    }
    let mut along = vec![0.0f32];
    for w in pts.windows(2) {
        along.push(along[along.len() - 1] + w[0].distance(w[1]));
    }
    let total = along[n - 1];
    let half = width * WHITE_SCALE * 0.5;
    let at = |s: f32| {
        let i = along.partition_point(|&x| x <= s).clamp(1, n - 1) - 1;
        let f = ((s - along[i]) / (along[i + 1] - along[i]).max(1e-4)).clamp(0.0, 1.0);
        // Richtung an den Punkten mitteln, damit die Linie in der Rundung gleich breit bleibt
        let dir = |k: usize| (pts[(k + 1).min(n - 1)] - pts[k.saturating_sub(1)]).normalize_or(Vec3::X);
        (pts[i].lerp(pts[i + 1], f), dir(i).lerp(dir(i + 1), f))
    };
    let parts: Vec<(f32, f32)> = match dash {
        None => vec![(0.0, total)],
        Some((dash, gap)) => {
            let (dash, gap) = (dash.max(0.2), gap.max(0.1));
            let count = ((total + gap) / (dash + gap)).floor();
            let start = (total - (count * (dash + gap) - gap)) * 0.5;
            (0..count as usize).map(|k| start + k as f32 * (dash + gap)).map(|s| (s, s + dash)).collect()
        }
    };
    for (a, b) in parts {
        let stations = [a].into_iter().chain(along.iter().copied().filter(|s| *s > a + 0.02 && *s < b - 0.02)).chain([b]);
        out.rows(stations.map(|s| {
            let (q, d) = at(s);
            let side = right(Vec2::new(d.x, d.z).normalize_or(Vec2::X)) * half;
            let v = |k: f32, across: f32| Vertex { p: q + Vec3::new(side.x, 0.0, side.y) * k, n: Vec3::Y, uv: Vec2::new(s / (WHITE_REPEAT * width), across), alpha: 1.0 };
            Some(vec![v(-1.0, WHITE_BAND[0]), v(1.0, WHITE_BAND[1])])
        }).collect::<Vec<_>>());
    }
}

/// Zeichner für Linien auf einer Straße.
pub(super) struct Painter<'a> {
    pub p: &'a Plan,
    pub white: Buf,
    pub yellow: Buf,
    pub mouths: Vec<MouthAt>,
    /// Nur diese Bereiche werden gezeichnet: Straße und Kreuzung malen dieselben Linien je für ihren Teil.
    pub windows: Vec<(f32, f32)>,
}

/// Abstand der Linien vor und hinter einem Zebrastreifen (m).
const ZEBRA_CLEAR: f32 = 0.4;
/// Halbe Länge eines Pfeils (m).
const ARROW: f32 = 2.5;
/// Strich und Lücke unterbrochener Breitstriche (m).
const BLOCK: (f32, f32) = (1.5, 1.5);
/// So weit vor einer Einmündung mit losem Belag hört die Randlinie auf (m).
const DIRTY: f32 = 1.0;

/// Breitstrich nach RMS-1: 0,25 m, mindestens das Doppelte des Schmalstrichs.
fn broad(width: f32) -> f32 {
    (2.0 * width).max(0.25)
}

impl<'a> Painter<'a> {
    pub fn new(p: &'a Plan, windows: Vec<(f32, f32)>) -> Self {
        Self { p, white: Buf::default(), yellow: Buf::default(), mouths: Vec::new(), windows }
    }

    pub fn finish(self) -> Vec<(Mat, Buf)> {
        [(Mat::White, self.white), (Mat::Yellow, self.yellow)].into_iter().filter(|(_, b)| !b.is_empty()).collect()
    }

    /// Sichtbare Teile von `a..b`: innerhalb der Fenster, ohne Zebrastreifen.
    fn visible(&self, a: f32, b: f32) -> Vec<(f32, f32)> {
        let mut parts: Vec<(f32, f32)> = self.windows.iter().map(|w| (a.max(w.0), b.min(w.1))).collect();
        for z in &self.p.zebras {
            parts = parts.into_iter().flat_map(|(x, y)| [(x, y.min(z.0 - ZEBRA_CLEAR)), (x.max(z.1 + ZEBRA_CLEAR), y)]).collect();
        }
        parts.retain(|(x, y)| y - x > 0.02);
        parts
    }

    /// Ob ein Zeichen mit halber Länge `half` um `s` hierher gehört.
    fn shows(&self, s: f32, half: f32) -> bool {
        self.windows.iter().any(|w| s >= w.0 && s < w.1) && !self.p.zebras.iter().any(|z| s + half > z.0 - ZEBRA_CLEAR && s - half < z.1 + ZEBRA_CLEAR)
    }

    pub fn stripe(&mut self, a: f32, b: f32, lat: &dyn Fn(f32) -> f32, width: f32, yellow: bool) {
        if b - a < 0.05 {
            return;
        }
        for (a, b) in self.visible(a, b) {
            self.band(a, b, lat, width, yellow);
        }
    }

    fn band(&mut self, a: f32, b: f32, lat: &dyn Fn(f32) -> f32, width: f32, yellow: bool) {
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
    pub fn line(&mut self, style: LineStyle, a: f32, b: f32, lat: &dyn Fn(f32) -> f32, width: f32, dash: (f32, f32), yellow: bool) {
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

    /// Randlinie; läuft auch neben Zebrastreifen durch.
    fn edge(&mut self, style: LineStyle, a: f32, b: f32, side: usize) {
        let p = self.p;
        let l = &p.road.lines;
        let lat = |s: f32| SIGN[side] * (p.edge(s, side) - l.inset - l.width * 0.5);
        if style == LineStyle::Solid {
            if b - a > 0.05 {
                self.band(a, b, &lat, l.width, false);
            }
        } else {
            self.line(style, a, b, &lat, l.width, (l.dash, l.gap), false);
        }
    }

    fn quad(&mut self, q: [Vec3; 4], yellow: bool) {
        if yellow {
            let v = [YELLOW_BAND[0] + 0.03, YELLOW_BAND[1] - 0.03];
            let u = q[0].distance(q[3]) / (YELLOW_REPEAT * self.p.road.lines.width);
            self.yellow.quad(q, Vec3::Y, [Vec2::new(0.0, v[0]), Vec2::new(0.0, v[1]), Vec2::new(u, v[1]), Vec2::new(u, v[0])]);
        } else {
            self.white.quad(q, Vec3::Y, paint_uv(q));
        }
    }

    /// Einfarbig weißes Vieleck aus Punkten (längs in Fahrtrichtung `toward`, quer nach rechts) um `s`/`lat`.
    fn shape(&mut self, s: f32, lat: f32, toward: f32, quad: [[f32; 2]; 4]) {
        let p = self.p;
        let pts = quad.map(|[x, y]| point(p, s + x * toward, lat + y * toward, 0.04));
        self.white.quad(pts, Vec3::Y, paint_uv(pts));
    }

    /// Richtungspfeil von 5 m Länge nach Zeichen 297; `turns`: links, geradeaus, rechts.
    fn arrow(&mut self, s: f32, lat: f32, toward: f32, turns: [bool; 3]) {
        if !self.shows(s, ARROW) {
            return;
        }
        const W: f32 = 0.1;
        let ahead = turns[1];
        // Längs ab dem Fuß des Pfeils
        let mut shape = |q: [[f32; 2]; 4]| self.shape(s, lat, toward, q.map(|[x, y]| [x - ARROW, y]));
        let bend = if ahead { 1.5 } else { 2.7 };
        let top = if ahead { 3.2 } else { bend };
        shape([[0.0, -W], [0.0, W], [top, W], [top, -W]]);
        if ahead {
            for k in [-1.0, 1.0] {
                shape([[3.1, 0.36 * k], [3.2, 0.0], [5.0, 0.0], [5.0, 0.0]]);
            }
        }
        for (_, k) in [(turns[0], -1.0f32), (turns[2], 1.0)].into_iter().filter(|t| t.0) {
            // Quer zur Fahrtrichtung ist der Schaft breiter, weil die Zeichen in der Länge gestreckt sind
            let edge = |x0: f32, to: f32| -> Vec<[f32; 2]> {
                (0..=5).map(|i| {
                    let t = i as f32 / 5.0;
                    let u = 1.0 - t;
                    [u * u * bend + 2.0 * u * t * to + t * t * to, (u * u * x0 + 2.0 * u * t * x0 + t * t * 0.4) * k]
                }).collect()
            };
            let (outer, inner) = (edge(-W, bend + 1.45), edge(W, bend + 0.95));
            for i in 0..5 {
                shape([outer[i], outer[i + 1], inner[i + 1], inner[i]]);
            }
            let tip = [bend + 1.45, 0.88 * k];
            shape([[bend + 0.45, 0.4 * k], [bend + 2.2, 0.36 * k], tip, tip]);
        }
    }

    /// Pfeile eines Fahrstreifens, der bei `end` an der Kreuzung ankommt.
    fn arrows(&mut self, full: (f32, f32), toward: f32, lat: &dyn Fn(f32) -> f32, turns: [bool; 3]) {
        let end = if toward > 0.0 { full.1 } else { full.0 };
        // Vor einem Zebrastreifen statt darauf
        let zebra = self.p.zebras.iter().map(|z| (end - if toward > 0.0 { z.0 } else { z.1 }) * toward).filter(|d| (-1.0..30.0).contains(d)).fold(0.0, f32::max);
        let first = if zebra > 0.0 { (zebra + 4.0).max(7.0) } else { 7.0 };
        for back in [first, first + 20.0] {
            let s = end - toward * back;
            if s - ARROW - 0.5 > full.0 && s + ARROW + 0.5 < full.1 {
                self.arrow(s, lat(s), toward, turns);
            }
        }
    }

    /// Zebrastreifen über die ganze Fahrbahn.
    pub fn zebra(&mut self, a: f32, b: f32) {
        const STRIPE: f32 = 0.5;
        let p = self.p;
        let s = (a + b) * 0.5;
        let l = &p.road.lines;
        let clear = [l.left, l.right].map(|style| if style == LineStyle::None { 0.15 } else { l.inset + l.width + 0.15 });
        let (lo, hi) = (-p.core(s, 0) + clear[0], p.core(s, 1) - clear[1]);
        let count = ((hi - lo + STRIPE) / (2.0 * STRIPE)).floor() as i32;
        let start = (lo + hi - (count as f32 * 2.0 - 1.0) * STRIPE) * 0.5;
        let island = if matches!(p.median_use(s), Some((MedianUse::Raised, _))) { p.median(s) * 0.5 } else { 0.0 };
        for k in 0..count {
            let (l0, l1) = (start + k as f32 * 2.0 * STRIPE, start + (k as f32 * 2.0 + 1.0) * STRIPE);
            if l0 < island && l1 > -island {
                continue;
            }
            let q = [(a, l0), (b, l0), (b, l1), (a, l1)].map(|(s, l)| point(p, s, l, 0.04));
            self.white.quad(q, Vec3::Y, paint_uv(q));
        }
    }

    /// Schraffur zwischen den Rändern des Mittelstreifens.
    fn hatch(&mut self, a: f32, b: f32) {
        const HATCH: f32 = 0.5;
        let p = self.p;
        let mut s = a + 0.5;
        while s < b {
            let m = p.median(s) * 0.5 - 0.15;
            if m > 0.25 {
                let (x0, x1) = (s - m * 0.7, s + m * 0.7);
                if x0 > a && x1 + HATCH < b && self.shows(s, m * 0.7) {
                    let q = [(x0, -m), (x0 + HATCH, -m), (x1 + HATCH, m), (x1, m)].map(|(s, l)| point(p, s, l.clamp(-p.median(s) * 0.5, p.median(s) * 0.5), 0.04));
                    self.white.quad(q, Vec3::Y, paint_uv(q));
                }
            }
            s += 2.0;
        }
    }

    /// Randlinie der durchgehenden Straße vor Einmündungen: unterbrochener Breitstrich, innen bündig mit der Randlinie. Wo
    /// loser Belag auf der Straße liegt, nichts oder eine durchgezogene Linie, die er dann überdeckt.
    pub fn across_mouths(&mut self, layout: &Layout, j: &JunctionInfo, net: &Network, here: impl Fn(&Gap) -> bool) {
        let p = self.p;
        let l = &p.road.lines;
        let main_loose = net.road_surface(&p.road).loose;
        let mut done: Vec<((usize, f32), usize)> = Vec::new();
        for g in p.gaps.iter().filter(|g| here(g)) {
            if done.contains(&(g.from, g.side)) || [l.left, l.right][g.side] == LineStyle::None {
                continue;
            }
            done.push((g.from, g.side));
            // Lücken zweier Ecken einer Einmündung schließen in der Mitte aneinander an
            let (a, b) = p.gaps.iter().filter(|x| here(x) && x.from == g.from && x.side == g.side).fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(x.s0), b.max(x.s1)));
            let road = &layout.plans[g.from.0].road;
            let set = j.settings.arm(road.id, g.from.1 > 0.0);
            let base = |s: f32| p.half() + p.median(s) * 0.5 - l.inset;
            if net.road_surface(road).loose && !main_loose {
                if set.line {
                    let lat = |s: f32| SIGN[g.side] * (p.core(s, g.side) - l.inset - l.width * 0.5);
                    self.band(a - DIRTY - 0.05, b + DIRTY + 0.05, &lat, l.width, false);
                }
                continue;
            }
            if !j.settings.guide {
                continue;
            }
            // Beginnt erst, wo die Rundung ihn freigibt. Neben einem Abbiegestreifen schließt er an dessen Leitlinie an
            let radius = if set.radius > 0.0 { set.radius } else { j.settings.radius };
            let room = (1.4 * radius.clamp(0.5, 40.0)).sqrt();
            let lane = |s: f32| p.outer.iter().any(|o| o.side == g.side && o.shape.at(s) > 0.5);
            let (x0, x1) = (if lane(a) { a } else { a + room }, if lane(b) { b } else { b - room });
            let n = ((x1 - x0 + BLOCK.1) / (BLOCK.0 + BLOCK.1)).round().max(1.0);
            let step = (x1 - x0) / (2.0 * n - 1.0);
            let wide = broad(l.width);
            for k in 0..n as usize {
                let s = x0 + 2.0 * k as f32 * step;
                self.stripe(s, s + step, &|s| SIGN[g.side] * (base(s) - l.width + wide * 0.5), wide, false);
            }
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

fn lines(p: &Plan, layout: &Layout, junctions: &[JunctionInfo], net: &Network) -> Vec<(Mat, Buf)> {
    if !has_lines(p) && p.nodes.is_empty() {
        return Vec::new();
    }
    // Was in einer Kreuzung liegt, zeichnet die Kreuzung
    let mut windows = vec![(0.0, p.path.len())];
    for arm in p.nodes.iter().map(|&(n, a)| (&junctions[n], &junctions[n].arms[a])).filter(|(j, _)| !j.is_joint() && !j.is_roundabout()).map(|x| x.1) {
        let (a, b) = (arm.s.min(arm.at(arm.limit)), arm.s.max(arm.at(arm.limit)));
        windows = windows.into_iter().flat_map(|(x, y): (f32, f32)| [(x, y.min(a)), (x.max(b), y)]).filter(|(x, y)| y > x).collect();
    }
    let mut draw = Painter::new(p, windows);
    let l = &p.road.lines;
    for span in spans(p, junctions, Cut::Limit) {
        draw.mouths = mouths(&span, junctions).into_iter().filter(|m| matches!(m.mouth, Mouth::Circle { .. })).collect();
        for side in 0..2 {
            let style = [l.left, l.right][side];
            for (a, b) in p.without_gaps(span.a, span.b, Some(side)) {
                // Randlinien laufen auch an Zebrastreifen durch
                draw.edge(style, a, b, side);
            }
        }
    }
    lane_lines(&mut draw, junctions, net);
    for &(n, a) in p.nodes.iter().filter(|n| junctions[n.0].is_roundabout()) {
        arm_lines(&mut draw, layout, &junctions[n], a, net);
    }
    draw.finish()
}

/// Mittellinien, Sperrflächen, Abbiegestreifen und Pfeile.
pub(super) fn lane_lines(draw: &mut Painter, junctions: &[JunctionInfo], net: &Network) {
    let p = draw.p;
    let l = &p.road.lines;
    for span in spans(p, junctions, Cut::Lanes) {
        draw.mouths = mouths(&span, junctions);
        let wide: Vec<(f32, f32)> = p.medians.iter().map(|m| (m.shape.s0 - m.shape.taper0, m.shape.s1 + m.shape.taper1)).collect();
        let mut plain = vec![(span.a, span.b)];
        for &(x, y) in &wide {
            plain = plain.into_iter().flat_map(|(a, b)| [(a, b.min(x)), (a.max(y), b)]).filter(|(a, b)| b - a > 0.3).collect();
        }
        if p.road.lanes >= 2 {
            let minor = |k: usize| span.ends[k].is_some_and(|(n, a)| !junctions[n].arms[a].through);
            for (a, b) in plain {
                centre(draw, a, b, [minor(0) && a == span.a, minor(1) && b == span.b]);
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
                    draw.line(LineStyle::Dashed, full0, full1, &boundary(near), broad(l.width), BLOCK, false);
                    let turn = if net.left_hand_traffic { 1.0 } else { -1.0 };
                    if m.arrows {
                        draw.arrows((full0, full1), toward, &|_| 0.0, [turn < 0.0, false, turn > 0.0]);
                    }
                }
                MedianUse::Hatched | MedianUse::Raised if shown => {
                    // An einem Zebrastreifen endet die Sperrfläche davor, ohne Rest zur Kreuzung hin
                    let near = p.zebras.iter().filter(|z| z.0 - all0 < 25.0 || all1 - z.1 < 25.0);
                    let (all0, all1) = near.fold((all0, all1), |(a, b), z| {
                        if z.0 > b || z.1 < a { (a, b) } else if z.0 - a < b - z.1 { (z.1 + ZEBRA_CLEAR, b) } else { (a, z.0 - ZEBRA_CLEAR) }
                    });
                    if all1 - all0 < 0.5 {
                        continue;
                    }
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
            draw.arrows((full0, full1), a.toward, &|s| lane_offset(p, s, a.toward, net.left_hand_traffic), a.turns);
        }
        for o in &p.outer {
            let (full0, full1) = (o.shape.s0.max(span.a), o.shape.s1.min(span.b));
            if full1 - full0 < 3.0 {
                continue;
            }
            let inner = |s: f32| SIGN[o.side] * (p.half() + p.median(s) * 0.5);
            let wide = broad(l.width);
            draw.line(LineStyle::Dashed, full0, full1, &|s| inner(s) + SIGN[o.side] * (wide * 0.5 - l.inset - l.width).min(0.0) , wide, BLOCK, false);
            let turn = if net.left_hand_traffic { -1.0 } else { 1.0 };
            if o.arrows {
                draw.arrows((full0, full1), o.toward, &|s| inner(s) + SIGN[o.side] * o.shape.width * 0.5, [turn < 0.0, false, turn > 0.0]);
            }
        }
    }
}

/// Was zu einer einzelnen Zufahrt gehört: Leitlinie durch die Kreuzung, Abschluss der Sperrfläche, Wartelinie und
/// Zebrastreifen.
pub(super) fn arm_lines(draw: &mut Painter, layout: &Layout, j: &JunctionInfo, index: usize, net: &Network) {
    let (p, arm) = (draw.p, &j.arms[index]);
    let l = &p.road.lines;
    let shown = p.road.kind != RoadKind::Track;
    if let Some((a, b)) = arm.zebra {
        let (a, b) = (arm.at(a), arm.at(b));
        draw.zebra(a.min(b), a.max(b));
    }
    let control = if j.is_roundabout() { Some(Control::GiveWay) } else { stop_style(j, p) };
    let end = arm.at(arm.cut);
    let width = p.median(end);
    if shown && !j.is_roundabout() && width > 0.3 && matches!(p.median_use(end), Some((MedianUse::Hatched, _))) {
        let end = arm.zebra.map_or(end, |z| arm.at(z.1 + ZEBRA_CLEAR));
        let half = (p.median(end) + l.width) * 0.5;
        let q = [(end, -half), (end + arm.out * l.width, -half), (end + arm.out * l.width, half), (end, half)].map(|(s, l)| point(p, s, l, 0.04));
        draw.quad(if arm.out > 0.0 { q } else { [q[3], q[2], q[1], q[0]] }, l.yellow_centre);
    }
    if arm.through {
        let marked = l.centre_left != LineStyle::None || l.centre_right != LineStyle::None;
        if !marked || p.road.lanes < 2 || control.is_none() {
            return;
        }
        let (a, b) = (arm.s.min(end), arm.s.max(end));
        draw.mouths.clear();
        if width < 0.05 {
            // Die Leitlinie läuft wie auf freier Strecke durch
            draw.line(LineStyle::Dashed, a, b, &|_| 0.0, l.width, (l.dash, l.gap), l.yellow_centre);
            return;
        }
        // Neben einem Linksabbieger führt die Leitlinie den Geradeausverkehr an der Sperrfläche vorbei
        for &(road, side) in &j.lane_sides {
            let sign = side.dot(right(arm.dir * arm.out)).signum();
            if j.arms[road].through {
                draw.line(LineStyle::Dashed, a, b, &|_| sign * width * 0.5, l.width, (1.5, 1.5), false);
            }
        }
        return;
    }
    // Eine Wartelinie braucht es nur, wenn der Rand der Hauptstraße nicht schon unterbrochen markiert ist (RMS-1 4.7.1)
    let marked = j.settings.guide && if j.is_roundabout() {
        j.arms.iter().any(|a| layout.plans[a.road].road.kind != RoadKind::Track)
    } else {
        j.arms.iter().filter(|a| a.through).any(|a| {
            let (l, side) = (&layout.plans[a.road].road.lines, super::layout::side_of(a, arm.dir));
            layout.plans[a.road].road.kind != RoadKind::Track && [l.left, l.right][side] != LineStyle::None
        })
    };
    let control = control.filter(|c| shown && !(*c == Control::GiveWay && marked) && !net.road_surface(&p.road).loose);
    let Some(control) = control else { return };
    let toward = -arm.out;
    if p.road.one_way && toward < 0.0 {
        return; // hier fährt nur Verkehr von der Kreuzung weg
    }
    let near = ((toward > 0.0) != net.left_hand_traffic) as usize;
    let margin = 0.2;
    let lat = if p.road.lanes < 2 || p.road.one_way {
        [-p.core(end, 0) + margin, p.core(end, 1) - margin]
    } else {
        let turning = matches!(p.median_use(end), Some((MedianUse::Lane { toward: t }, _)) if t == toward);
        let inner = p.median(end) * 0.5 * if turning { -1.0 } else { 1.0 } + 0.1;
        [SIGN[near] * inner, SIGN[near] * (p.core(end, near) - margin)]
    };
    let mouth = arm.mouth.clone().map(|mouth| MouthAt { pos: j.pos, s: arm.s, mouth });
    draw.mouths = mouth.into_iter().filter(|m| !matches!(m.mouth, Mouth::Centre)).collect();
    draw.stop_line(control, arm.s, arm.out, lat);
}

/// Mittellinie. `minor`: Anfang bzw. Ende liegt an einer untergeordneten Einmündung, davor steht eine Warnlinie.
fn centre(draw: &mut Painter, mut a: f32, mut b: f32, minor: [bool; 2]) {
    let l = draw.p.road.lines.clone();
    let dash = (l.dash, l.gap);
    match (l.centre_left, l.centre_right) {
        (LineStyle::None, style) | (style, LineStyle::None) => {
            let warn = (l.dash, l.dash * 0.5);
            let length = 3.0 * (warn.0 + warn.1);
            if style == LineStyle::Dashed && b - a > length * (minor[0] as u8 + minor[1] as u8) as f32 + 2.0 * l.dash {
                let (from, to) = (a, b);
                if minor[0] {
                    draw.line(style, from, from + length - warn.1, &|_| 0.0, l.width, warn, l.yellow_centre);
                    a = from + length + l.gap - warn.1;
                }
                if minor[1] {
                    draw.line(style, to - length + warn.1, to, &|_| 0.0, l.width, warn, l.yellow_centre);
                    b = to - length - l.gap + warn.1;
                }
            }
            draw.line(style, a, b, &|_| 0.0, l.width, dash, l.yellow_centre);
        }
        (left, right) => {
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
    for span in spans(p, junctions, Cut::Ends) {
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
pub(super) fn uv(tex: &Surface, along: f32, across: f32) -> Vec2 {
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

/// Rampe neben einem abgesenkten Überweg (m).
const DIP: f32 = 1.0;

/// Höhe im Abstand `distance` von einem Zebrastreifen: dort auf 3 cm abgesenkt.
fn dipped(height: f32, distance: f32) -> f32 {
    let low = height.min(0.03);
    low + (height - low) * (distance / DIP).clamp(0.0, 1.0)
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
                stations.extend(p.zebras.iter().flat_map(|z| [z.0 - DIP, z.0, z.1, z.1 + DIP]).filter(|s| *s > a && *s < b));
                stations.sort_by(f32::total_cmp);
                let free = [!joined(a), !joined(b)];
                let rows: Vec<WalkRow> = stations.iter().map(|&s| {
                    let distance = (if free[0] { s - a } else { f32::MAX }).min(if free[1] { b - s } else { f32::MAX });
                    WalkRow { p: point(p, s, SIGN[side] * offset(s), 0.0), side: right(p.path.at(s).1) * SIGN[side], width, height: lowered(height, distance, ramp).min(p.zebras.iter().map(|z| dipped(height, (z.0 - s).max(s - z.1))).fold(f32::MAX, f32::min)), along: s }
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
        let dip = w.dips.iter().map(|d| dipped(mix(w.height), pts[i].0.distance(d.0) - d.1)).fold(f32::MAX, f32::min);
        WalkRow { p: Vec3::new(pts[i].0.x, pts[i].1, pts[i].0.y), side: right(dir(i)) * w.sign, width: mix(w.width).min(limit).max(0.2), height: lowered(mix(w.height), distance, ramp).min(dip), along: s }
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
        for span in spans(p, junctions, Cut::Lanes) {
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
    let tex = net.road_surface(&p.road);
    push("surface".into(), PartKind::Surface, vec![(Mat::Surface(tex.name.clone()), surface(p, junctions, &tex, &net.blending))]);
    for part in super::wear::build(p, junctions, net) {
        push(part.name, part.kind, part.subsets);
    }
    push("markings".into(), PartKind::Lines, lines(p, layout, junctions, net));
    push("islands".into(), PartKind::Solid, islands(p, junctions, net));
    let mut instances = Vec::new();
    // Weder auf dem Gehweg um eine Ecke noch im Weg zum Zebrastreifen
    let free = |q: Vec3| {
        let q = Vec2::new(q.x, q.z);
        let walk = layout.walks.iter().any(|w| w.pts.iter().any(|a| a.0.distance(q) < w.width[0].max(w.width[1]) + 0.3));
        let (s, d) = p.path.project(q);
        !walk && !(d < 15.0 && p.zebras.iter().any(|z| s > z.0 - 0.5 && s < z.1 + 0.5))
    };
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
                instances.push(Instances { name: format!("posts{n:02}"), model: model.clone(), places: posts(p, junctions, x, *offset, *spacing, *closer_in_curves).into_iter().filter(|q| free(q.0)).collect() });
            }
            _ => {}
        }
    }
    out.instances = instances.into_iter().filter(|i| !i.places.is_empty()).collect();
    out
}

/// Kreisfahrbahn als eigene Straße.
fn ring_plan(layout: &Layout, j: &JunctionInfo) -> Option<Plan> {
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
    let path = Path::from_points(pts.collect(), true)?;
    let main = j.arms.iter().map(|a| &layout.plans[a.road].road).max_by_key(|r| r.kind.rank())?;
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
        plan.gaps.push(super::layout::Gap { s0: s - reach, s1: s + reach, side: 1, from: (arm.road, arm.out) });
    }
    Some(plan)
}

/// Höhe am Kreisverkehr: auf dem Ring dessen Höhe, davor die der Zufahrt.
pub(super) fn ring_height(layout: &Layout, j: &JunctionInfo, q: Vec2) -> f32 {
    let outer = j.ring_radius();
    let near = j.arms.iter().max_by(|a, b| a.dir.dot(q - j.pos).total_cmp(&b.dir.dot(q - j.pos)));
    let Some(p) = near.map(|a| &layout.plans[a.road]).filter(|_| q.distance(j.pos) > outer) else { return j.height };
    super::ground::mouth_height(j.height, p.height(p.path.project(q).0), q.distance(j.pos) - outer)
}

/// Kreisfahrbahn und Mittelinsel eines Kreisverkehrs.
pub(crate) fn build_roundabout(layout: &Layout, j: &JunctionInfo, net: &Network) -> RoadMesh {
    let Some(plan) = ring_plan(layout, j) else { return RoadMesh::default() };
    let (outer, width) = (j.ring_radius(), j.ring_width());
    let height = |q: Vec2| ring_height(layout, j, q);
    let rims = super::crossing::rims(layout, j);
    let mut out = RoadMesh { parts: super::crossing::surfaces(layout, j, net, &rims, Some(&plan), &height), ..Default::default() };
    let mut l = lines(&plan, layout, &[], net);
    let mut draw = Painter::new(&plan, vec![(f32::MIN, f32::MAX)]);
    draw.across_mouths(layout, j, net, |_| true);
    match l.iter_mut().find(|x| x.0 == Mat::White) {
        Some(x) => x.1.append(draw.white),
        None => l.extend(draw.finish()),
    }
    if !l.is_empty() {
        out.parts.push(Part { name: "markings".into(), kind: PartKind::Lines, subsets: l });
    }
    if j.free_island().is_some() {
        return out;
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
