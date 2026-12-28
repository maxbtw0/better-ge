//! Straßennetz: Kreuzungen finden und Querschnitte längs jeder Straße bestimmen (Breite, Mittelstreifen,
//! Abbiegestreifen, Eckausrundungen, Höhen). Reine Geometrie ohne Zugriff aufs Dokument.

use std::sync::Arc;

use glam::Vec2;

use super::path::{right, Path};
use super::profile::{probe, Terrain};
use super::{Control, Junction, JunctionKind, LineStyle, Network, Road, RoadKind, SectionKind, SNAP};

/// Zwei Straßen mit mehr Höhenunterschied kreuzen sich nicht (Brücke, m).
const LEVEL_GAP: f32 = 4.0;
/// Länge des Höhenausgleichs vor Kreuzungen (m).
const HEIGHT_BLEND: f32 = 25.0;
/// Abstand der Wartelinie vom Rand der durchgehenden Straße (m).
pub(crate) const STOP_DISTANCE: f32 = 0.6;

pub(crate) const SIGN: [f32; 2] = [-1.0, 1.0];

pub(crate) fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Aufweitung mit weicher Verziehung.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Widening {
    /// Bereich voller Breite.
    pub s0: f32,
    pub s1: f32,
    pub taper0: f32,
    pub taper1: f32,
    pub width: f32,
}

impl Widening {
    pub fn at(&self, s: f32) -> f32 {
        let k = if s < self.s0 {
            if self.taper0 <= 0.0 { 0.0 } else { smooth(1.0 - (self.s0 - s) / self.taper0) }
        } else if s > self.s1 {
            if self.taper1 <= 0.0 { 0.0 } else { smooth(1.0 - (s - self.s1) / self.taper1) }
        } else {
            1.0
        };
        self.width * k
    }

    fn stations(&self, out: &mut Vec<f32>) {
        out.extend([self.s0 - self.taper0, self.s0, self.s1, self.s1 + self.taper1]);
        for k in 1..8 {
            let f = k as f32 / 8.0;
            out.extend([self.s0 - self.taper0 * f, self.s1 + self.taper1 * f]);
        }
    }
}

/// Was im aufgeweiteten Mittelstreifen liegt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MedianUse {
    /// Linksabbiegestreifen für den Verkehr in Richtung `toward` (+1 = Spline-Richtung).
    Lane { toward: f32 },
    Hatched,
    Raised,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Median {
    pub shape: Widening,
    pub usage: MedianUse,
    /// Pfeile auf dem Abbiegestreifen.
    pub arrows: bool,
}

/// Zusätzlicher Streifen am Rand (Rechtsabbieger).
#[derive(Clone, Copy, Debug)]
pub(crate) struct OuterLane {
    pub shape: Widening,
    pub side: usize,
    pub toward: f32,
    pub arrows: bool,
}

/// Pfeile auf dem normalen Fahrstreifen neben einem Abbiegestreifen. `turns`: links, geradeaus, rechts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LaneArrow {
    pub shape: Widening,
    pub toward: f32,
    pub turns: [bool; 3],
}

/// Eckausrundung am Ende einer Zufahrt. `d` = Abstand von der Kreuzungsmitte.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Flare {
    pub at: f32,
    pub out: f32,
    pub side: usize,
    /// Hier beginnt der Bogen, davor gilt die normale Breite.
    end: f32,
    /// Ab hier zur Mitte hin liegt der Rand in der anderen Fahrbahn; volle Breite `full`.
    bend: f32,
    pub full: f32,
    pub radius: f32,
}

impl Flare {
    /// Bogen zwischen dem Rand der Zufahrt und einer Geraden im Winkel mit Kosinus `cos`.
    fn line(arm: &Arm, side: usize, corner: f32, tangent: f32, radius: f32, cos: f32) -> Flare {
        // Bei spitzem Winkel hängt der Bogen über: Er beginnt erst dort, wo er am weitesten zur Kreuzung reicht
        let bend = corner + if cos > 0.0 { tangent - radius } else { tangent * cos };
        Flare { at: arm.s, out: arm.out, side, end: corner + tangent, bend, full: radius * (1.0 + cos), radius }
    }

    /// Bogen zwischen dem Rand der Zufahrt (`half` neben der Achse) und einem Kreisel mit Außenradius `ring`.
    fn ring(arm: &Arm, side: usize, half: f32, ring: f32, radius: f32) -> Flare {
        let end = ((ring + radius).powi(2) - (half + radius).powi(2)).max(1.0).sqrt();
        let k = ring / (ring + radius);
        Flare { at: arm.s, out: arm.out, side, end, bend: end * k, full: (half + radius) * k - half, radius }
    }

    fn at_distance(&self, d: f32) -> f32 {
        // Vor der Mitte liegt die Zufahrt gegenüber, die nicht mit breiter werden darf
        if d >= self.end || d < 0.05 {
            0.0
        } else if d <= self.bend {
            self.full
        } else {
            self.radius - (self.radius * self.radius - (self.end - d).powi(2)).max(0.0).sqrt()
        }
    }

    /// Abstand von der Mitte, ab dem die Straße ihre normale Breite hat.
    pub fn end(&self) -> f32 {
        self.end
    }
}

/// Lücke im Rand einer durchgehenden Straße (Einmündung).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Gap {
    pub s0: f32,
    pub s1: f32,
    pub side: usize,
    /// Einmündende Zufahrt: Straße und Richtung.
    pub from: (usize, f32),
}

/// Bis wohin eine Zufahrt reicht.
#[derive(Clone, Debug)]
pub(crate) enum Mouth {
    /// Gerade durch die Kreuzungsmitte, der Rand liegt auf der Seite `normal`. `edges` = sein Abstand je Meter längs
    /// `along` ab −[`MOUTH_SPAN`]: Mit Abbiegestreifen auf nur einer Seite ist die Fahrbahn links und rechts der
    /// Einmündung verschieden breit.
    Line { normal: Vec2, along: Vec2, edges: Arc<[f32]> },
    /// Kreis um die Mitte.
    Circle { radius: f32 },
    /// Bis zur Mitte (gleichrangige Zufahrten).
    Centre,
}

/// Halbe Länge, über die der Rand der durchgehenden Fahrbahn abgetastet ist (m).
const MOUTH_SPAN: i32 = 60;

fn sampled(edges: &[f32], x: f32) -> f32 {
    let x = (x + MOUTH_SPAN as f32).clamp(0.0, (edges.len() - 1) as f32);
    let i = (x as usize).min(edges.len() - 2);
    edges[i] + (edges[i + 1] - edges[i]) * (x - i as f32)
}

impl Mouth {
    /// Abstand von `p` (relativ zur Mitte) zum Rand der durchgehenden Fahrbahn, negativ = darin.
    pub fn distance(&self, p: Vec2) -> f32 {
        match self {
            Mouth::Line { normal, along, edges } => p.dot(*normal) - sampled(edges, p.dot(*along)),
            Mouth::Circle { radius } => p.length() - radius,
            Mouth::Centre => p.length(),
        }
    }

    /// Mit geradem Rand auf Höhe der breitesten Stelle vor der Einmündung (für Wartelinien).
    pub fn straight(&self, half: f32) -> Mouth {
        match self {
            Mouth::Line { normal, along, edges } => {
                let widest = (-4..=4).map(|k| sampled(edges, k as f32 * half * 0.25)).fold(0.0, f32::max);
                Mouth::Line { normal: *normal, along: *along, edges: Arc::from([widest, widest]) }
            }
            other => other.clone(),
        }
    }
}

/// Zufahrt einer Kreuzung.
#[derive(Clone, Debug)]
pub struct Arm {
    /// Index der Straße.
    pub road: usize,
    pub road_id: u32,
    /// Lage auf der Straße.
    pub s: f32,
    /// +1: Zufahrt liegt in Spline-Richtung, −1: dagegen.
    pub out: f32,
    pub dir: Vec2,
    /// Läuft durch (hat Vorfahrt).
    pub through: bool,
    pub(crate) mouth: Option<Mouth>,
    /// Abstand von der Mitte, ab dem Linien beginnen.
    pub(crate) cut: f32,
    /// Abstand von der Mitte, ab dem Verkehrs-Splines beginnen: am Anfang der Eckausrundung.
    pub(crate) drive: f32,
    /// Bis hierhin (Abstand von der Mitte) reicht die Kreuzungsfläche, ab hier beginnt die Straße.
    pub(crate) limit: f32,
    /// Zebrastreifen: Abstand von der Mitte, Anfang und Ende.
    pub(crate) zebra: Option<(f32, f32)>,
}

/// So weit reicht die Kreuzungsfläche über Ausrundung und Zebrastreifen hinaus (m).
const LIMIT_MARGIN: f32 = 3.0;
/// Höchstens so weit vor der Wartelinie biegt der Verkehr ab, sonst hielte er bei sehr großen Radien mitten auf der Strecke (m).
const DRIVE_BEFORE: f32 = 15.0;
/// Überblendung vom Belag der Kreuzung in den der Straße (m).
const LIMIT_BLEND: f32 = 2.5;

impl Arm {
    /// Länge der Überblendung.
    pub(crate) fn blend(&self) -> f32 {
        LIMIT_BLEND.min(self.limit * 0.4)
    }

    /// Bogenlänge im Abstand `d` von der Mitte.
    pub(crate) fn at(&self, d: f32) -> f32 {
        self.s + self.out * d
    }
}

/// Erkannte Kreuzung mit ihren Einstellungen.
#[derive(Clone, Debug)]
pub struct JunctionInfo {
    pub pos: Vec2,
    pub height: f32,
    pub arms: Vec<Arm>,
    pub settings: Junction,
    /// Ecken, um die ein Gehweg laufen kann.
    pub corners: Vec<super::WalkCorner>,
    /// Breite des Gehwegs am Außenrand eines Kreisels (m).
    pub(crate) walk: f32,
    /// Linksabbieger: Zufahrt und Richtung zu der Seite, auf der ihr Geradeausverkehr fährt.
    pub(crate) lane_sides: Vec<(usize, Vec2)>,
    /// Ränder der Kreuzungsfläche, nur in [`super::RoadOverview`] gefüllt.
    pub rims: Vec<Vec<glam::Vec3>>,
}

/// Abbiegerichtung an einer Kreuzung.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Left,
    Straight,
    Right,
}

impl JunctionInfo {
    /// Richtung der Fahrt von Zufahrt `a` nach `b`.
    pub fn turn(&self, a: usize, b: usize) -> Turn {
        let (x, y) = (&self.arms[a], &self.arms[b]);
        let angle = (-x.dir).angle_to(y.dir);
        // Eine spitz abzweigende Nebenstraße bleibt Abbiegen, auch bei kleinem Winkel
        if x.through && y.through || x.through == y.through && angle.abs() < 0.6 {
            Turn::Straight
        } else if angle > 0.0 {
            Turn::Right
        } else {
            Turn::Left
        }
    }

    /// Ob von Zufahrt `a` aus eine Straße in Richtung `turn` abgeht.
    pub fn has_turn(&self, a: usize, turn: Turn) -> bool {
        (0..self.arms.len()).any(|b| b != a && self.turn(a, b) == turn)
    }

    /// Nur zwei aneinander anschließende Straßenenden.
    pub fn is_joint(&self) -> bool {
        self.arms.len() == 2
    }

    pub fn is_roundabout(&self) -> bool {
        !self.is_joint() && self.settings.kind == JunctionKind::Roundabout
    }

    pub(crate) fn ring_width(&self) -> f32 {
        self.settings.lane_width()
    }

    pub(crate) fn ring_radius(&self) -> f32 {
        self.settings.outer_radius()
    }

    /// Radius der Mittelinsel, wenn sie frei bleibt.
    pub(crate) fn free_island(&self) -> Option<f32> {
        self.settings.free_island().filter(|_| self.is_roundabout()).map(|i| i.1)
    }

    /// Kurzname, z. B. „T-Kreuzung“.
    pub fn label(&self) -> &'static str {
        match (self.is_joint(), self.settings.kind, self.arms.len()) {
            (true, ..) => t!("Approach"),
            (_, JunctionKind::Roundabout, _) => t!("Roundabout"),
            (_, _, 3) => t!("T junction"),
            (_, _, 4) => t!("X junction"),
            _ => t!("Junction"),
        }
    }
}

/// Eine Straße mit allem, was ihren Querschnitt bestimmt.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub road: Road,
    pub path: Path,
    /// Höhe je Achspunkt.
    pub h: Vec<f32>,
    pub medians: Vec<Median>,
    pub outer: Vec<OuterLane>,
    pub flares: Vec<Flare>,
    pub gaps: Vec<Gap>,
    /// (Kreuzung, Zufahrt), nach Lage sortiert.
    pub nodes: Vec<(usize, usize)>,
    pub arrows: Vec<LaneArrow>,
    /// Hier übernimmt eine Gehweg-Ecke: (Seite, Anfang, Ende). Der Gehweg der Straße selbst endet davor ohne Rampe.
    pub walk_cuts: Vec<(usize, f32, f32)>,
    /// Gehweg außerhalb der Abschnitte: (Seite, Anfang, Ende, Breite).
    pub walk_extra: Vec<(usize, f32, f32, f32)>,
    /// Maße anliegender Kreisel, damit eine Änderung daran als neuer Geländestand zählt.
    pub rings: Vec<f32>,
    /// Kreuzung am Anfang bzw. Ende: Mitte und Richtung zur eigenen Seite.
    pub joined: [Option<(Vec2, Vec2)>; 2],
    /// Zebrastreifen: Anfang und Ende.
    pub zebras: Vec<(f32, f32)>,
}

impl Plan {
    pub fn plain(road: Road, path: Path, h: Vec<f32>) -> Plan {
        Plan { road, path, h, medians: vec![], outer: vec![], flares: vec![], gaps: vec![], nodes: vec![], arrows: vec![], walk_cuts: vec![], walk_extra: vec![], rings: vec![], joined: [None; 2], zebras: vec![] }
    }

    pub fn half(&self) -> f32 {
        self.road.width.clamp(1.5, 40.0) * 0.5
    }

    /// Breite des Mittelstreifens.
    pub fn median(&self, s: f32) -> f32 {
        self.medians.iter().map(|m| m.shape.at(s)).fold(0.0, f32::max)
    }

    /// Mittelstreifen und seine Nutzung an der breitesten Stelle.
    pub fn median_use(&self, s: f32) -> Option<(MedianUse, f32)> {
        let best = self.medians.iter().map(|m| (m.usage, m.shape.at(s))).max_by(|a, b| a.1.total_cmp(&b.1))?;
        (best.1 > 0.05).then_some(best)
    }

    /// Fahrbahn von der Achse bis zum Rand, ohne Eckausrundung.
    pub fn core(&self, s: f32, side: usize) -> f32 {
        let lanes = self.outer.iter().filter(|o| o.side == side).map(|o| o.shape.at(s)).fold(0.0, f32::max);
        self.half() + self.median(s) * 0.5 + lanes
    }

    pub fn flare(&self, s: f32, side: usize) -> f32 {
        let near = self.flares.iter().filter(|f| f.side == side);
        near.map(|f| f.at_distance((s - f.at) * f.out)).fold(0.0, f32::max)
    }

    pub fn edge(&self, s: f32, side: usize) -> f32 {
        self.core(s, side) + self.flare(s, side)
    }

    /// Wie weit Fahrbahn und Gehweg reichen.
    pub fn reach(&self, s: f32, side: usize) -> f32 {
        let t = self.path.t_at(s);
        let walk = self.road.sections.iter().filter(|x| x.side.indices().contains(&side) && t >= x.from && t <= x.to);
        let walk = walk.filter_map(|x| if let SectionKind::Sidewalk { width, .. } = x.kind { Some(width + 0.3) } else { None });
        let extra = self.walk_extra.iter().filter(|x| x.0 == side && s >= x.1 && s <= x.2).map(|x| x.3 + 0.3);
        self.edge(s, side) + walk.chain(extra).fold(0.0, f32::max)
    }

    pub fn height(&self, s: f32) -> f32 {
        let (i, f) = self.path.segment(s);
        self.h[i] + (self.h[i + 1] - self.h[i]) * f
    }

    /// Bogenlängen für das Mesh zwischen `a` und `b`: gleichmäßig, dichter an Aufweitungen und Kreuzungen.
    pub fn stations(&self, a: f32, b: f32, step: f32) -> Vec<f32> {
        let mut out = vec![a, b];
        let n = ((b - a) / step).ceil().max(1.0) as usize;
        out.extend((1..n).map(|k| a + (b - a) * k as f32 / n as f32));
        for m in &self.medians {
            m.shape.stations(&mut out);
        }
        for o in &self.outer {
            o.shape.stations(&mut out);
        }
        for f in &self.flares {
            let n = (f.end() / 0.4).ceil() as usize;
            out.extend((0..=n).map(|k| f.at + f.out * f.end() * k as f32 / n.max(1) as f32));
            out.extend([f.bend, f.bend + 0.06].map(|d| f.at + f.out * d));
        }
        for g in &self.gaps {
            out.extend([g.s0, g.s1]);
        }
        out.retain(|s| *s >= a && *s <= b);
        out.sort_by(f32::total_cmp);
        out.dedup_by(|x, y| *x - *y < 0.05);
        if let Some(l) = out.last_mut() {
            *l = b;
        }
        out
    }

    /// Teile von `a..b` ohne die Einmündungen auf `side`.
    pub fn without_gaps(&self, a: f32, b: f32, side: Option<usize>) -> Vec<(f32, f32)> {
        let mut parts = vec![(a, b)];
        for g in self.gaps.iter().filter(|g| side.is_none_or(|s| s == g.side)) {
            parts = parts.into_iter().flat_map(|(x, y)| [(x, y.min(g.s0)), (x.max(g.s1), y)]).filter(|(x, y)| y - x > 0.1).collect();
        }
        parts.sort_by(|x, y| x.0.total_cmp(&y.0));
        parts
    }
}

pub(crate) struct RoadInput {
    pub road: Road,
    pub path: Path,
    /// Ursprüngliches Gelände je Achspunkt, soweit bekannt.
    pub natural: Vec<Option<f32>>,
    /// Bekannte Höhen an Anfang und Ende, falls die Straße bis in eine Kreuzungsmitte verlängert wird.
    pub ends: [Option<(Vec2, f32)>; 2],
}

pub(crate) struct Layout {
    pub plans: Vec<Plan>,
    pub junctions: Vec<JunctionInfo>,
    pub walks: Vec<super::walk::Strip>,
}

/// Eine Berührung: Straße, Bogenlänge, Ende der Straße.
type Touch = (usize, f32, bool);

fn find_junctions(roads: &[RoadInput], net: &Network) -> Vec<JunctionInfo> {
    let half = |i: usize| roads[i].road.width * 0.5;
    let mut contacts: Vec<(Vec2, Vec<Touch>)> = Vec::new();
    for i in 0..roads.len() {
        for j in i + 1..roads.len() {
            let (a, b) = (&roads[i].path, &roads[j].path);
            let reach = half(i) + half(j) + SNAP;
            let ((alo, ahi), (blo, bhi)) = (a.bounds(), b.bounds());
            if (alo - reach).cmpgt(bhi).any() || (blo - reach).cmpgt(ahi).any() {
                continue;
            }
            let level = |sa: f32, sb: f32| (a.height(sa) - b.height(sb)).abs() < LEVEL_GAP;
            let near_end = |p: &Path, s: f32, limit: f32| if p.closed { None } else if s < limit { Some(0.0) } else if s > p.len() - limit { Some(p.len()) } else { None };
            let mut found: Vec<(Vec2, Touch, Touch)> = Vec::new();
            for (x, y, rx, ry) in [(i, j, a, b), (j, i, b, a)] {
                if rx.closed {
                    continue;
                }
                for s in [0.0, rx.len()] {
                    let q = rx.at(s).0;
                    let (sy, d) = ry.project(q);
                    if d > half(y) + SNAP || !(if x == i { level(s, sy) } else { level(sy, s) }) {
                        continue;
                    }
                    let end = near_end(ry, sy, half(x) + SNAP);
                    let ty = (y, end.unwrap_or(sy), end.is_some());
                    found.push((ry.at(ty.1).0, (x, s, true), ty));
                }
            }
            for (sa, sb) in a.crossings(b) {
                let p = a.at(sa).0;
                if level(sa, sb) && !found.iter().any(|f| f.0.distance(p) < reach + 2.0) {
                    found.push((p, (i, sa, false), (j, sb, false)));
                }
            }
            contacts.extend(found.into_iter().map(|(p, x, y)| (p, vec![x, y])));
        }
    }
    // Berührungen derselben Kreuzung zusammenfassen
    let mut groups: Vec<(Vec2, Vec<Touch>)> = Vec::new();
    for (p, touches) in contacts {
        let radius = touches.iter().map(|t| half(t.0)).fold(0.0, f32::max) + SNAP;
        match groups.iter_mut().find(|g| g.0.distance(p) < radius) {
            Some(g) => {
                for t in touches {
                    match g.1.iter_mut().find(|o| o.0 == t.0 && (o.1 - t.1).abs() < 2.0 * radius) {
                        Some(o) if t.2 && !o.2 => *o = t,
                        Some(_) => {}
                        None => g.1.push(t),
                    }
                }
            }
            None => groups.push((p, touches)),
        }
    }
    let mut out = Vec::new();
    for (pos, touches) in groups {
        let mut arms = Vec::new();
        for &(road, s, end) in &touches {
            let path = &roads[road].path;
            for out in [1.0f32, -1.0] {
                let exists = if end { (out > 0.0) == (s < path.len() * 0.5) } else { true };
                if exists {
                    let dir = path.at(s).1 * out;
                    arms.push(Arm { road, road_id: roads[road].road.id, s, out, dir, through: false, mouth: None, cut: 0.0, drive: 0.0, limit: 0.0, zebra: None });
                }
            }
        }
        if arms.len() < 2 {
            continue;
        }
        // Mitte auf der durchgehenden Straße, sonst Mittel der Enden
        let inner = touches.iter().filter(|t| !t.2).max_by(|a, b| {
            let key = |t: &Touch| (roads[t.0].road.kind.rank(), (roads[t.0].road.width * 100.0) as i32);
            key(a).cmp(&key(b))
        });
        let pos = match inner {
            Some(&(road, s, _)) => roads[road].path.at(s).0,
            None if touches.len() > 2 => touches.iter().map(|t| roads[t.0].path.at(t.1).0).sum::<Vec2>() / touches.len() as f32,
            None => pos,
        };
        out.push(JunctionInfo { pos, height: 0.0, arms, settings: net.junction_at(pos), corners: Vec::new(), walk: 0.0, lane_sides: Vec::new(), rims: Vec::new() });
    }
    out
}

/// Verlängert Straßen, die kurz vor der Kreuzungsmitte enden, bis dorthin: Alle Maße der Kreuzung zählen ab der Mitte.
fn reach_centres(roads: &mut [RoadInput], junctions: &[JunctionInfo]) -> bool {
    let mut any = false;
    for j in junctions.iter().filter(|j| !j.is_joint()) {
        for a in &j.arms {
            let r = &mut roads[a.road];
            let at_end = if a.out > 0.0 { a.s < 0.01 } else { a.s > r.path.len() - 0.01 };
            if !at_end || r.path.closed || (r.path.at(a.s).0 - j.pos).dot(a.dir) < 0.3 {
                continue;
            }
            r.path.extend_to(j.pos, a.out > 0.0);
            if !r.natural.is_empty() {
                // Auf einer bearbeiteten Mittelinsel sagt das heutige Gelände nichts über die Straße
                let end = r.ends[(a.out < 0.0) as usize].filter(|e| j.is_roundabout() && e.0.distance(j.pos) < 0.05);
                r.natural.insert(if a.out > 0.0 { 0 } else { r.natural.len() }, end.map(|e| e.1));
            }
            any = true;
        }
    }
    any
}

/// Das durchgehende Zufahrtenpaar: möglichst gerade, hoher Rang, dieselbe Straße.
fn choose_through(arms: &[Arm], roads: &[RoadInput]) -> Option<(usize, usize)> {
    let mut best: Option<(f32, (usize, usize))> = None;
    for i in 0..arms.len() {
        for j in i + 1..arms.len() {
            let straight = -arms[i].dir.dot(arms[j].dir);
            if straight < 0.7 {
                continue;
            }
            let rank = |a: &Arm| f32::from(roads[a.road].road.kind.rank()) * 10.0 + roads[a.road].road.width * 0.2;
            let score = rank(&arms[i]).min(rank(&arms[j])) + straight * 2.0 + if arms[i].road == arms[j].road { 4.0 } else { 0.0 };
            if best.is_none_or(|b| score > b.0) {
                best = Some((score, (i, j)));
            }
        }
    }
    best.map(|b| b.1)
}

/// Seite der Spline, auf der `d` von der Zufahrt aus liegt.
pub(crate) fn side_of(arm: &Arm, d: Vec2) -> usize {
    ((right(arm.dir * arm.out).dot(d)) > 0.0) as usize
}

impl Layout {
    /// `terrain`: Geländehöhe an x/z.
    pub fn new(mut roads: Vec<RoadInput>, net: &Network, terrain: Terrain) -> Layout {
        let mut junctions = find_junctions(&roads, net);
        if reach_centres(&mut roads, &junctions) {
            junctions = find_junctions(&roads, net);
        }
        for j in &mut junctions {
            if !j.is_roundabout() {
                if let Some((a, b)) = choose_through(&j.arms, &roads) {
                    j.arms[a].through = true;
                    j.arms[b].through = true;
                }
            }
        }
        let mut plans: Vec<Plan> = roads
            .into_iter()
            .map(|r| {
                let h = base_heights(&r.road, &r.path, &r.natural, terrain);
                Plan::plain(r.road, r.path, h)
            })
            .collect();
        for (n, j) in junctions.iter().enumerate() {
            for (a, arm) in j.arms.iter().enumerate() {
                plans[arm.road].nodes.push((n, a));
            }
        }
        for p in &mut plans {
            let at = |&(n, a): &(usize, usize)| (junctions[n].arms[a].s, junctions[n].arms[a].out);
            p.nodes.sort_by(|x, y| at(x).partial_cmp(&at(y)).unwrap());
            add_islands(p);
        }
        for j in &mut junctions {
            add_turn_lanes(j, &mut plans, net.left_hand_traffic);
        }
        for j in &mut junctions {
            add_corners(j, &mut plans);
        }
        set_limits(&mut junctions, &mut plans);
        let mut out = Layout { plans, junctions, walks: Vec::new() };
        out.match_heights();
        super::walk::add_walks(&mut out);
        for a in out.junctions.iter().filter(|j| !j.is_joint()).flat_map(|j| j.arms.iter().map(move |a| (j.pos, a))) {
            let (pos, a) = a;
            let p = &mut out.plans[a.road];
            let end = [0.0, p.path.len()].iter().position(|s| (a.s - s).abs() < 0.01);
            if let (Some(k), false) = (end, p.path.closed) {
                p.joined[k] = Some((pos, if let Some(Mouth::Line { normal, .. }) = &a.mouth { *normal } else { a.dir }));
            }
        }
        for j in out.junctions.iter().filter(|j| j.is_roundabout()) {
            for a in &j.arms {
                out.plans[a.road].rings.extend([j.ring_radius(), j.walk, j.height]);
                out.plans[a.road].rings.extend(j.free_island());
            }
        }
        out
    }

    /// Straßen auf die Höhe ihrer Kreuzungen ziehen: Die durchgehende Straße gibt vor, die Zufahrten gleichen an.
    fn match_heights(&mut self) {
        // Vorgaben zuerst aus unveränderten Verläufen, damit die Reihenfolge keine Rolle spielt
        for j in &mut self.junctions {
            let main: Vec<&Arm> = if j.arms.iter().any(|a| a.through) { j.arms.iter().filter(|a| a.through).collect() } else { j.arms.iter().collect() };
            j.height = main.iter().map(|a| self.plans[a.road].height(a.s)).sum::<f32>() / main.len() as f32;
        }
        for p in &mut self.plans {
            let fixed: Vec<(f32, f32, f32)> = p
                .nodes
                .iter()
                .map(|&(n, a)| {
                    let (j, arm) = (&self.junctions[n], &self.junctions[n].arms[a]);
                    let flat = if j.is_roundabout() { j.ring_radius() + 1.0 } else if arm.through { 0.0 } else { arm.cut };
                    (arm.s, j.height - p.height(arm.s), flat)
                })
                .collect();
            if fixed.is_empty() {
                continue;
            }
            let own = p.h.clone();
            for (i, h) in p.h.iter_mut().enumerate() {
                let s = p.path.s[i];
                let (mut sum, mut weight, mut strongest) = (0.0, 0.0, 0.0f32);
                for &(at, offset, flat) in &fixed {
                    let d = (s - at).abs();
                    let k = 1.0 - smooth((d - flat) / HEIGHT_BLEND);
                    if k > 0.0 {
                        // Im ebenen Bereich gilt die Kreuzungshöhe selbst, nicht nur ihr Unterschied
                        let level = self_height(&own, &p.path, at) + offset - own[i];
                        let inside = if flat > 0.0 { 1.0 - smooth((d - flat) / 8.0) } else { 0.0 };
                        let w = k * k / (d + 0.5);
                        sum += w * (offset + (level - offset) * inside);
                        weight += w;
                        strongest = strongest.max(k);
                    }
                }
                if weight > 0.0 {
                    *h = own[i] + sum / weight * strongest;
                }
            }
        }
    }
}

fn self_height(h: &[f32], path: &Path, s: f32) -> f32 {
    let (i, f) = path.segment(s);
    h[i] + (h[i + 1] - h[i]) * f
}

/// Gelände unter der Achse vor dem ersten Generieren.
pub(crate) fn natural_heights(road: &Road, path: &Path, known: &[Option<f32>], terrain: Terrain) -> Vec<f32> {
    let at = |i: usize| known.get(i).copied().flatten().or_else(|| probe(terrain, path.p[i], road.width)).unwrap_or(path.y[i]);
    (0..path.p.len()).map(at).collect()
}

/// Höhenverlauf der Achse: geglättetes Gelände oder die Spline selbst.
fn base_heights(road: &Road, path: &Path, known: &[Option<f32>], terrain: Terrain) -> Vec<f32> {
    if !road.ground.follow_terrain {
        return path.y.clone();
    }
    let raw = natural_heights(road, path, known, terrain);
    let span = road.ground.smoothing.clamp(0.0, 200.0);
    if span < 0.5 {
        return raw;
    }
    // Zwei Durchgänge gleitender Mittelwert über die Bogenlänge. An den Enden schrumpft das Fenster, damit
    // Anfang und Ende auf dem Gelände bleiben.
    let blur = |v: &[f32]| -> Vec<f32> {
        let mut sums = vec![0.0f64];
        let mut lens = vec![0.0f64];
        for i in 0..v.len() {
            let w = f64::from(path.s[(i + 1).min(v.len() - 1)] - path.s[i.saturating_sub(1)]);
            sums.push(sums[i] + f64::from(v[i]) * w);
            lens.push(lens[i] + w);
        }
        (0..v.len())
            .map(|i| {
                let s = path.s[i];
                let r = span.min(s).min(path.len() - s) + 1e-3;
                let a = path.s.partition_point(|&x| x < s - r);
                let b = path.s.partition_point(|&x| x <= s + r);
                ((sums[b] - sums[a]) / (lens[b] - lens[a]).max(1e-9)) as f32
            })
            .collect()
    };
    blur(&blur(&raw))
}

fn add_islands(p: &mut Plan) {
    for x in &p.road.sections {
        let SectionKind::Island { width, taper, raised, .. } = x.kind else { continue };
        let (a, b) = (p.path.s_at(x.from), p.path.s_at(x.to));
        let taper = taper.clamp(0.0, (b - a) * 0.5);
        p.medians.push(Median {
            shape: Widening { s0: a + taper, s1: b - taper, taper0: taper, taper1: taper, width },
            usage: if raised { MedianUse::Raised } else { MedianUse::Hatched },
            arrows: false,
        });
    }
}

fn add_turn_lanes(j: &mut JunctionInfo, plans: &mut [Plan], left_hand: bool) {
    if j.is_joint() || j.is_roundabout() {
        return;
    }
    let (own_width, taper, arrows) = (j.settings.lane_width, j.settings.taper.clamp(2.0, 200.0), j.settings.arrows);
    let lane = |p: &Plan| if own_width > 0.0 { own_width.clamp(1.5, 8.0) } else { (p.road.width / f32::from(p.road.lanes.max(1))).min(3.5) };
    // Rechtsabbieger an der durchgehenden Straße: Der breitere Rand läuft innerhalb der Einmündung aus
    let across = j.arms.iter().filter(|a| !a.through).map(|a| plans[a.road].half()).fold(0.0, f32::max);
    // Bereich ab der Mitte nach außen, voll bis `length` hinter dem Rand der Kreuzung
    let shape = |arm: &Arm, length: f32, taper: f32, width: f32| {
        let (a, b) = (arm.s, arm.s + arm.out * length);
        let mut w = Widening { s0: a.min(b), s1: a.max(b), taper0: 0.0, taper1: 0.0, width };
        if arm.out > 0.0 { w.taper1 = taper } else { w.taper0 = taper }
        w
    };
    let mut lane_sides = Vec::new();
    let widest = j.arms.iter().map(|a| plans[a.road].half()).fold(0.0, f32::max);
    for (i, arm) in j.arms.iter().enumerate() {
        let p = &plans[arm.road];
        if p.road.lanes < 2 || p.road.one_way {
            continue;
        }
        let set = j.settings.arm(arm.road_id, arm.out > 0.0);
        let (to_left, to_right) = (set.left && j.has_turn(i, Turn::Left), set.right && j.has_turn(i, Turn::Right));
        let (inner, mut outer) = if left_hand { (to_right, to_left) } else { (to_left, to_right) };
        // Geht es nicht geradeaus, dient der normale Fahrstreifen schon einer der beiden Richtungen
        outer &= !inner || j.has_turn(i, Turn::Straight);
        let length = set.length.clamp(5.0, 300.0) + widest;
        let width = lane(p);
        let toward = -arm.out;
        // Der normale Fahrstreifen bekommt Pfeile für alles, was keinen eigenen Streifen hat
        let own = if left_hand { [outer, false, inner] } else { [inner, false, outer] };
        let turns = [Turn::Left, Turn::Straight, Turn::Right].map(|t| j.has_turn(i, t));
        let turns = [0, 1, 2].map(|k| turns[k] && !own[k]);
        if arrows && (inner || outer) && turns.contains(&true) {
            plans[arm.road].arrows.push(LaneArrow { shape: shape(arm, length, taper, width), toward, turns });
        }
        if inner {
            lane_sides.push((i, right(arm.dir * arm.out) * SIGN[((toward > 0.0) != left_hand) as usize]));
            plans[arm.road].medians.push(Median { shape: shape(arm, length, taper, width), usage: MedianUse::Lane { toward }, arrows });
            // Gegenüber muss die Fahrbahn denselben Versatz haben, sonst springt die Achse der Fahrstreifen
            let across = (0..j.arms.len()).find(|&k| k != i && j.arms[k].through && arm.through);
            if let Some(k) = across {
                let o = &j.arms[k];
                let own = j.settings.arm(o.road_id, o.out > 0.0);
                let lane = if left_hand { own.right && j.has_turn(k, Turn::Right) } else { own.left && j.has_turn(k, Turn::Left) };
                if !lane {
                    plans[o.road].medians.push(Median { shape: shape(o, widest + 2.0, taper, width), usage: MedianUse::Hatched, arrows });
                }
            }
        }
        if outer {
            // Verkehr zur Kreuzung fährt rechts (bzw. links): Seite relativ zur Spline
            let side = ((toward > 0.0) != left_hand) as usize;
            let mut shape = shape(arm, length, taper * 0.75, width);
            if arm.through {
                if arm.out > 0.0 { shape.taper0 = across } else { shape.taper1 = across }
            }
            plans[arm.road].outer.push(OuterLane { shape, side, toward, arrows });
        }
    }
    j.lane_sides = lane_sides;
}

fn add_corners(j: &mut JunctionInfo, plans: &mut [Plan]) {
    if j.is_joint() {
        return;
    }
    let settings = j.settings.clone();
    let radius = |arm: &Arm| {
        let own = settings.arm(arm.road_id, arm.out > 0.0).radius;
        if own > 0.0 { own } else { settings.radius }.clamp(0.5, 40.0)
    };
    if j.is_roundabout() {
        let ring = j.ring_radius();
        for arm in &mut j.arms {
            let radius = radius(arm);
            for side in 0..2 {
                let half = plans[arm.road].core(arm.s + arm.out * (ring + radius), side);
                plans[arm.road].flares.push(Flare::ring(arm, side, half, ring, radius));
            }
            arm.mouth = Some(Mouth::Circle { radius: ring });
            arm.cut = ring;
        }
        return;
    }
    let arms = j.arms.clone();
    let through: Vec<usize> = (0..arms.len()).filter(|&i| arms[i].through).collect();
    for i in 0..arms.len() {
        if arms[i].through {
            continue;
        }
        let arm = &arms[i];
        let radius = radius(arm);
        // Nachbarn: die beiden Seiten der durchgehenden Straße, sonst die im Winkel nächsten Zufahrten
        let neighbours: Vec<usize> = if through.len() == 2 {
            through.clone()
        } else {
            [-1.0f32, 1.0]
                .into_iter()
                .filter_map(|sign| {
                    let turn = |k: usize| (arm.dir.angle_to(arms[k].dir) * sign).rem_euclid(std::f32::consts::TAU);
                    (0..arms.len()).filter(|&k| k != i).min_by(|&a, &b| turn(a).total_cmp(&turn(b)))
                })
                .collect()
        };
        let mut cut = 0.0f32;
        let lengths: Vec<f32> = plans.iter().map(|p| p.path.len()).collect();
        let room = |a: &Arm| (if a.out > 0.0 { lengths[a.road] - a.s } else { a.s }) * 0.45;
        for k in neighbours {
            let other = &arms[k];
            let side = side_of(arm, other.dir);
            // Breite dort messen, wo die Ecke liegt: In der Mitte läuft ein einseitiger Abbiegestreifen erst aus
            let far = (plans[arm.road].half() / arm.dir.perp_dot(other.dir).abs().max(0.35) + 1.0).min(room(other));
            let edge = plans[other.road].core(other.s + other.out * if other.through { far } else { 0.5 }, side_of(other, arm.dir));
            let half = plans[arm.road].core(arm.s + arm.out * edge, side);
            let angle = arm.dir.angle_to(other.dir).abs();
            if angle > 3.0 {
                continue; // gegenüber: keine Ecke
            }
            let angle = angle.max(0.35);
            let (sin, cos) = angle.sin_cos();
            let corner = (edge + half * cos) / sin;
            let tan = (angle * 0.5).tan();
            let tangent = (radius / tan).min((room(arm) - corner).max(1.0)).min(room(other).max(1.0));
            let r = tangent * tan;
            plans[arm.road].flares.push(Flare::line(arm, side, corner, tangent, r, cos));
            cut = cut.max((edge + STOP_DISTANCE) / sin);
            if other.through {
                let along = corner * cos + half * sin + tangent;
                let (a, b) = (other.s, other.s + other.out * along.max(0.5));
                plans[other.road].gaps.push(Gap { s0: a.min(b), s1: a.max(b), side: side_of(other, arm.dir), from: (arm.road, arm.out) });
            }
        }
        let arm = &mut j.arms[i];
        arm.cut = cut;
        arm.mouth = Some(if let [a, b] = through[..] {
            let (main, back) = (&arms[a], &arms[b]);
            let mut normal = right(main.dir);
            if normal.dot(arm.dir) < 0.0 {
                normal = -normal;
            }
            // Wahre Lage des Rands, auch wenn die Hauptstraße hier eine Kurve macht
            let mut rim: Vec<Vec2> = (-MOUTH_SPAN..=MOUTH_SPAN).map(|x| {
                let (arm, x) = if x >= 0 { (main, x as f32) } else { (back, -x as f32) };
                let (p, s, side) = (&plans[arm.road], arm.s + arm.out * x, side_of(arm, normal));
                let beyond = if p.path.closed { 0.0 } else { (s - s.clamp(0.0, p.path.len())) * arm.out };
                let (c, d) = p.path.at(s);
                let q = c + d * arm.out * beyond + right(d) * SIGN[side] * p.core(s, side) - j.pos;
                Vec2::new(q.dot(main.dir), q.dot(normal))
            }).collect();
            // An Knicken der Spline kann der Rand ein Stück zurückspringen
            let mut last = f32::MIN;
            rim.retain(|q| q.x > last && { last = q.x; true });
            let mut k = 0;
            let edges = (-MOUTH_SPAN..=MOUTH_SPAN).map(|x| {
                let x = x as f32;
                while k + 2 < rim.len() && rim[k + 1].x < x {
                    k += 1;
                }
                let (a, b) = (rim[k], rim[k + 1]);
                a.y + (b.y - a.y) * ((x - a.x) / (b.x - a.x).max(1e-3)).clamp(0.0, 1.0)
            });
            Mouth::Line { normal, along: main.dir, edges: edges.collect() }
        } else {
            Mouth::Centre
        });
    }
    // Durchgehende Zufahrten: Verkehr hält vor dem Einmündungsbereich
    for &k in &through {
        let arm = &j.arms[k];
        let reach = plans[arm.road].gaps.iter().filter(|g| g.s0 <= arm.s + 0.01 && g.s1 >= arm.s - 0.01);
        let reach = reach.map(|g| if arm.out > 0.0 { g.s1 - arm.s } else { arm.s - g.s0 }).fold(1.0, f32::max);
        j.arms[k].cut = reach;
    }
}

/// Bestimmt, wo die Kreuzungsflächen enden, und setzt die Zebrastreifen.
fn set_limits(junctions: &mut [JunctionInfo], plans: &mut [Plan]) {
    let nodes: Vec<Vec<f32>> = plans.iter().map(|p| p.nodes.iter().map(|&(n, a)| junctions[n].arms[a].s).collect()).collect();
    for j in junctions.iter_mut().filter(|j| !j.is_joint()) {
        for arm in &mut j.arms {
            let p = &mut plans[arm.road];
            let corner = p.flares.iter().filter(|f| (f.at - arm.s).abs() < 0.01 && f.out == arm.out).map(|f| f.end()).fold(0.0, f32::max);
            let corner = if arm.through { arm.cut } else { corner.max(arm.cut) };
            // Höchstens bis zur Mitte vor der nächsten Kreuzung
            let end = if arm.out > 0.0 { p.path.len() - arm.s } else { arm.s };
            let next = nodes[arm.road].iter().map(|s| (s - arm.s) * arm.out).filter(|d| *d > 0.5).fold(f32::MAX, f32::min);
            let room = end.min(next * 0.5);
            // Ein Abbiegestreifen braucht davor noch etwas Länge
            let toward = -arm.out;
            let lanes = p.medians.iter().filter(|m| m.usage == MedianUse::Lane { toward }).map(|m| m.shape);
            let lanes = lanes.chain(p.outer.iter().filter(|o| o.toward == toward).map(|o| o.shape));
            let full = lanes.filter(|w| (w.s0 - 0.5..=w.s1 + 0.5).contains(&arm.at(arm.cut))).map(|w| if arm.out > 0.0 { w.s1 - arm.s } else { arm.s - w.s0 });
            let most = full.map(|f| f - 5.0).fold((arm.cut + DRIVE_BEFORE).min(room - 2.0), f32::min);
            arm.drive = corner.min(most).max(arm.cut);
            let set = j.settings.arm(arm.road_id, arm.out > 0.0);
            let from = corner + set.zebra_gap.clamp(0.0, 50.0);
            let to = from + set.zebra_width.clamp(1.0, 12.0);
            arm.zebra = (set.zebra && to < room).then_some((from, to));
            if let Some((a, b)) = arm.zebra {
                let (a, b) = (arm.at(a), arm.at(b));
                p.zebras.push((a.min(b), a.max(b)));
            }
            // Auch ein weit draußen liegender Belagswechsel gehört noch zur Kreuzungsfläche
            let change = arm.cut + set.cut + set.soft.max(0.0) * 0.5 + 1.0;
            arm.limit = (arm.zebra.map_or(corner, |z| z.1) + LIMIT_MARGIN).max(change).min(room);
        }
    }
}

/// Fahrspur-Mitte (positiv = rechts der Spline) für Verkehr in Richtung `toward`.
pub(crate) fn lane_offset(p: &Plan, s: f32, toward: f32, left_hand: bool) -> f32 {
    if p.road.lanes < 2 || p.road.one_way {
        return 0.0;
    }
    let side = if left_hand { -toward } else { toward };
    side * (p.median(s) * 0.5 + p.half() * 0.5)
}

/// Ob an dieser Zufahrt Linien gezeichnet werden.
pub(crate) fn has_lines(p: &Plan) -> bool {
    let l = &p.road.lines;
    p.road.kind != RoadKind::Track && [l.left, l.right, l.centre_left, l.centre_right].iter().any(|s| *s != LineStyle::None)
}

/// Wartelinie dieser Zufahrt.
pub(crate) fn stop_style(j: &JunctionInfo, p: &Plan) -> Option<Control> {
    (p.road.kind != RoadKind::Track && j.settings.control != Control::Equal).then_some(j.settings.control)
}
