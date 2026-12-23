//! Gelände unter einer Straße vor ihrem ersten Generieren. Ohne dieses Gedächtnis würde jedes Generieren das schon
//! abgesenkte Gelände erneut glätten und die Straße immer tiefer legen.

use std::collections::HashMap;

use glam::Vec2;

use super::layout::Plan;
use super::path::Path;
use super::Road;

/// Abstand der Stationen (m).
const STEP: f32 = 2.0;
/// Weicht das Gelände stärker vom Stand nach dem Generieren ab, hat es jemand bearbeitet (m).
const TOLERANCE: f32 = 0.05;
const CELL: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Station {
    pub p: Vec2,
    /// Höhe des ursprünglichen Geländes.
    pub natural: f32,
    /// Höhe nach dem Generieren.
    pub after: f32,
}

/// Inhalt des Attributs `roadGround`: Prüfsumme des angewendeten Stands und die Stationen.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Profile {
    pub key: String,
    pub stations: Vec<Station>,
}

pub(crate) type Terrain<'a> = &'a dyn Fn(Vec2) -> Option<f32>;

/// Mittlere Geländehöhe unter der Fahrbahn.
pub(crate) fn probe(terrain: Terrain, p: Vec2, width: f32) -> Option<f32> {
    let r = width * 0.3;
    let all = [Vec2::ZERO, Vec2::X * r, Vec2::NEG_X * r, Vec2::Y * r, Vec2::NEG_Y * r].map(|d| terrain(p + d));
    let (sum, n) = all.into_iter().flatten().fold((0.0, 0), |(s, n), h| (s + h, n + 1));
    (n > 0).then(|| sum / n as f32)
}

impl Station {
    /// Liegt das Gelände noch so, wie „Generieren“ es hinterlassen hat?
    pub fn intact(&self, width: f32, islands: &[(Vec2, f32)], terrain: Terrain) -> bool {
        islands.iter().any(|(c, r)| c.distance(self.p) < r + width * 0.3) || probe(terrain, self.p, width).is_some_and(|h| (h - self.after).abs() <= TOLERANCE)
    }
}

impl Profile {
    pub fn parse(text: &str) -> Option<Profile> {
        let (key, rest) = text.split_once(';')?;
        let number = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
        let stations = rest.split(';').filter(|s| !s.is_empty()).map(|s| {
            let v: Vec<f32> = s.split(' ').map(number).collect::<Option<_>>()?;
            let [x, z, natural, after] = v[..] else { return None };
            Some(Station { p: Vec2::new(x, z), natural, after })
        });
        Some(Profile { key: key.into(), stations: stations.collect::<Option<_>>()? })
    }

    pub fn to_text(&self) -> String {
        let mut out = format!("{};", self.key);
        for s in &self.stations {
            out.push_str(&format!("{:.2} {:.2} {:.3} {:.3};", s.p.x, s.p.y, s.natural, s.after));
        }
        out
    }

    /// Ursprüngliche Höhen an den Achspunkten; `None`, wo keine bekannt ist. Was jemand auf einer Mittelinsel
    /// (`islands`: Mitte, Radius) am Gelände ändert, betrifft die Straße nicht.
    pub fn naturals(&self, path: &Path, road: &Road, islands: &[(Vec2, f32)], terrain: Terrain) -> Vec<Option<f32>> {
        let valid: Vec<bool> = self.stations.iter().map(|s| s.intact(road.width, islands, terrain)).collect();
        self.lookup(path, road.width * 0.5, &valid)
    }

    fn lookup(&self, path: &Path, reach: f32, valid: &[bool]) -> Vec<Option<f32>> {
        let cell = |p: Vec2| ((p.x / CELL).floor() as i32, (p.y / CELL).floor() as i32);
        let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for i in (0..self.stations.len().saturating_sub(1)).filter(|&i| valid[i] && valid[i + 1]) {
            grid.entry(cell(self.stations[i].p)).or_default().push(i);
        }
        path.p
            .iter()
            .map(|&q| {
                let (cx, cy) = cell(q);
                let mut best: Option<(f32, f32)> = None;
                for i in (cx - 1..=cx + 1).flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y))).filter_map(|c| grid.get(&c)).flatten() {
                    let (a, b) = (self.stations[*i], self.stations[*i + 1]);
                    let d = b.p - a.p;
                    if d.length() > STEP * 2.0 {
                        continue;
                    }
                    let f = ((q - a.p).dot(d) / d.length_squared().max(1e-6)).clamp(0.0, 1.0);
                    let dist = (a.p + d * f).distance(q);
                    // Ein paar Zentimeter Überstand am Ende stammen nur vom Runden
                    if dist <= reach && best.is_none_or(|b| dist < b.0) {
                        best = Some((dist, a.natural + (b.natural - a.natural) * f));
                    }
                }
                best.map(|b| b.1)
            })
            .collect()
    }

    /// Stationen entlang `path` mit den Höhen `natural` je Achspunkt, gerundet wie in der Datei.
    pub fn along(path: &Path, natural: &[f32]) -> Vec<Station> {
        let n = (path.len() / STEP).ceil().max(1.0) as usize;
        let stations = (0..=n).map(|k| {
            let s = path.len() * k as f32 / n as f32;
            let (i, f) = path.segment(s);
            Station { p: path.p[i].lerp(path.p[i + 1], f), natural: natural[i] + (natural[i + 1] - natural[i]) * f, after: 0.0 }
        });
        let raw = Profile { key: String::new(), stations: stations.collect() };
        Profile::parse(&raw.to_text()).map(|p| p.stations).unwrap_or_default()
    }

    /// Lage und ursprüngliche Höhe der ersten und letzten Station, wo das heutige Gelände nichts mehr über die Straße
    /// sagt: auf einer freien Mittelinsel (`free`) oder nach einer Bearbeitung.
    pub fn ends(&self, width: f32, free: &[(Vec2, f32)], terrain: Terrain) -> [Option<(Vec2, f32)>; 2] {
        let stale = |s: &&Station| free.iter().any(|(c, r)| c.distance(s.p) < *r) || !s.intact(width, &[], terrain);
        [self.stations.first(), self.stations.last()].map(|s| s.filter(stale).map(|s| (s.p, s.natural)))
    }

    /// Wie [`Self::naturals`] direkt nach [`Self::along`]: alle Stationen gelten.
    pub fn fresh(&self, path: &Path, road: &Road) -> Vec<Option<f32>> {
        self.lookup(path, road.width * 0.5, &vec![true; self.stations.len()])
    }
}

/// Prüfsumme über alles, was die Straße am Gelände bewirkt. Leer = Generieren ändert dort nichts.
pub(crate) fn plan_key(p: &Plan) -> String {
    let g = &p.road.ground;
    if !g.level && !g.clear_foliage && g.texture.is_empty() {
        return String::new();
    }
    // FNV-1a: über Programmversionen hinweg gleich
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut add = |bytes: &[u8]| bytes.iter().for_each(|&b| hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    add(serde_json::to_string(g).unwrap_or_default().as_bytes());
    let n = (p.path.len() / STEP).ceil().max(1.0) as usize;
    let mut value = |v: f32, unit: f32| add(&((v / unit).round() as i64).to_le_bytes());
    for k in 0..=n {
        let s = p.path.len() * k as f32 / n as f32;
        let q = p.path.at(s).0;
        [q.x, q.y, p.reach(s, 0), p.reach(s, 1)].into_iter().for_each(|v| value(v, 0.05));
        if g.level {
            value(p.height(s), 0.02);
        }
    }
    for r in &p.rings {
        value(*r, 0.05);
    }
    format!("{hash:016x}")
}
