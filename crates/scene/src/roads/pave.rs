//! Belag als Netz mit Textur und Deckkraft: Abschnitte gegen Wiederholung, Querbänder, Schnitte und Vereinfachung.
//! Referenz und Spielwiese: `research/road_junctions/core.js`.
//!
//! Jedes Band besteht aus Abschnitten, die zufällig andere Stellen der Textur zeigen und weich ineinander übergehen
//! ([`cells`]). Straße und Kreuzung benutzen dieselben Abschnitte, haben an der Naht also dieselben Bildkoordinaten.

use std::collections::HashMap;

use glam::Vec2;

use super::mesh::{uv, Buf, Vertex, FADE};
use super::{Blending, Surface};

pub(super) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn hash(x: i32, y: i32, k: i32) -> f32 {
    let h = x.wrapping_mul(374_761_393).wrapping_add(y.wrapping_mul(668_265_263)).wrapping_add(k.wrapping_mul(i32::MAX ^ 1_274_126_177));
    let h = (h ^ ((h as u32) >> 13) as i32).wrapping_mul(1_274_126_177) as u32;
    (h ^ (h >> 16)) as f32 / 4_294_967_296.0
}

/// Zufallszahlen einer Reihe `seed`, wiederholbar.
pub(super) struct Dice(i32, i32);

impl Dice {
    pub fn new(seed: i32) -> Self {
        Self(0, seed)
    }

    pub fn roll(&mut self, a: f32, b: f32) -> f32 {
        self.0 += 1;
        lerp(a, b, hash(self.0, self.1, 991))
    }
}

/// Weiches Rauschen 0..1, `size` = Fleckengröße (m).
pub(super) fn noise(p: Vec2, size: f32, seed: i32) -> f32 {
    let q = p / size;
    let (i, j) = (q.x.floor(), q.y.floor());
    let (u, v) = (super::layout::smooth(q.x - i), super::layout::smooth(q.y - j));
    let (i, j) = (i as i32, j as i32);
    lerp(lerp(hash(i, j, seed), hash(i + 1, j, seed), u), lerp(hash(i, j + 1, seed), hash(i + 1, j + 1, seed), u), v)
}

/// Deckkraft, bei der das Mischrauschen des Spiels (`blendingNoise`) gerade den Anteil `c` der Fläche zeigt. Das Rauschen
/// ist um 0,43 gehäuft; ohne Ausgleich wären weiche Übergänge nur ein Drittel so breit wie eingestellt.
fn spread(c: f32) -> f32 {
    const QUANTILES: [f32; 11] = [1.0, 0.639, 0.569, 0.518, 0.475, 0.431, 0.388, 0.341, 0.29, 0.22, -0.05];
    if c <= 0.001 {
        return 0.0;
    }
    if c >= 0.999 {
        return 1.0;
    }
    let i = (c * 10.0) as usize;
    (0.95 - lerp(QUANTILES[i], QUANTILES[i + 1], c * 10.0 - i as f32)).clamp(0.0, 1.0)
}

/// Ecke eines Belags. `a` = Anteil des Belags an dieser Stelle, im fertigen Netz die Deckkraft.
#[derive(Clone, Copy, Debug)]
pub(super) struct Spot {
    pub q: Vec2,
    pub h: f32,
    pub uv: Vec2,
    pub a: f32,
    /// Anhebung über `h`, siehe [`STEP`].
    pub up: f32,
}

/// Abstand zweier Lagen (m). Der GE zeichnet bei terrainDecals, was höher liegt; gleich hohe Lagen flimmern [V, GE 10.0.14].
pub(super) const STEP: f32 = 0.04;

impl Spot {
    fn mix(&self, o: &Spot, t: f32) -> Spot {
        Spot { q: self.q.lerp(o.q, t), h: lerp(self.h, o.h, t), uv: self.uv.lerp(o.uv, t), a: lerp(self.a, o.a, t), up: lerp(self.up, o.up, t) }
    }
}

/// Linie, an der ein Belag beginnt: unter `lo` nichts, ab `hi` ganz.
pub(super) struct Edge<'a> {
    pub at: &'a dyn Fn(Vec2) -> f32,
    pub lo: f32,
    pub hi: f32,
}

/// Netz eines Belags.
#[derive(Default)]
pub(super) struct Sheet {
    pub spots: Vec<Spot>,
    pub tris: Vec<[usize; 3]>,
    /// Ab hier ist über dem Netz Platz: Jedes weitere Teilnetz liegt höher als alle davor.
    pub top: f32,
}

/// Größte Abweichungen beim Vereinfachen: Lage (m), Höhe (m), Bild längs und quer (Anteil).
struct Limits {
    place: f32,
    height: f32,
    uv: Vec2,
    /// Bild beim Weglassen ganzer Reihen.
    row: f32,
}

impl Limits {
    fn new(tex: &Surface, detail: f32) -> Self {
        let band = (tex.road[1] - tex.road[0]).abs().max(0.01);
        let size = Vec2::new(0.06 / tex.repeat.max(0.5), 0.06 * band / 7.0);
        Self { place: 0.04 * detail, height: 0.008 * detail, uv: if tex.horizontal { size } else { Vec2::new(size.y, size.x) } * detail, row: 0.06 / tex.repeat.max(0.5) * detail }
    }
}

impl Sheet {
    /// Fläche aus gleich langen Zeilen; ganz durchsichtige Vierecke entfallen. `detail` > 0 vereinfacht das Netz.
    pub fn rows(&mut self, rows: &[Vec<Spot>], cut: Option<&Edge>, tex: &Surface, detail: f32) {
        let Some(width) = rows.first().map(Vec::len) else { return };
        let mut spots = Vec::new();
        let mut ids = vec![usize::MAX; rows.len() * width];
        let mut tris = Vec::new();
        for i in 0..rows.len() - 1 {
            for j in 0..width - 1 {
                if rows[i][j].a + rows[i][j + 1].a + rows[i + 1][j].a + rows[i + 1][j + 1].a < 0.004 {
                    continue;
                }
                let mut id = |i: usize, j: usize| {
                    let k = &mut ids[i * width + j];
                    if *k == usize::MAX {
                        *k = spots.len();
                        spots.push(rows[i][j]);
                    }
                    *k
                };
                let (a, b, c, d) = (id(i, j), id(i, j + 1), id(i + 1, j + 1), id(i + 1, j));
                tris.extend([[a, b, c], [a, c, d]]);
            }
        }
        self.add(spots, tris, cut, tex, detail);
    }

    /// Wie [`Self::rows`], lässt aber nur ganze Querreihen und Längslinien weg, die niemand vermisst: ein sauberes Band aus
    /// Vierecken. `along`/`across` = Lage der Reihen und Linien.
    pub fn lattice(&mut self, rows: &[Vec<Spot>], along: &[f32], across: &[f32], cut: Option<&Edge>, tex: &Surface, detail: f32) {
        if detail <= 0.0 || rows.len() < 2 {
            return self.rows(rows, cut, tex, 0.0);
        }
        let l = Limits::new(tex, detail);
        // Auch der Verlauf der Schnittlinie zählt
        let level = |s: &Spot| cut.map_or(0.0, |c| (c.at)(s.q).clamp(c.lo - 1.0, c.hi + 1.0));
        let flat: Vec<Vec<(Spot, f32)>> = rows.iter().map(|r| r.iter().map(|s| (Spot { a: spread(s.a), ..*s }, level(s))).collect()).collect();
        let near = |a: &(Spot, f32), b: &(Spot, f32), c: &(Spot, f32), t: f32| {
            let m = a.0.mix(&b.0, t);
            let (q, uv) = ((m.q - c.0.q).abs(), (m.uv - c.0.uv).abs());
            q.max_element() <= l.place * 0.75 && (m.h - c.0.h).abs() <= l.height && uv.max_element() <= l.row
                && (m.a - c.0.a).abs() <= 0.14 * detail && (lerp(a.1, b.1, t) - c.1).abs() <= 0.1 * detail
        };
        let cols = pick(across, |a, b, m, t| flat.iter().all(|r| near(&r[a], &r[b], &r[m], t)));
        let keep = pick(along, |a, b, m, t| cols.iter().all(|&j| near(&flat[a][j], &flat[b][j], &flat[m][j], t)));
        let rows: Vec<Vec<Spot>> = keep.iter().map(|&i| cols.iter().map(|&j| rows[i][j]).collect()).collect();
        self.rows(&rows, cut, tex, 0.0);
    }

    pub fn add(&mut self, mut spots: Vec<Spot>, mut tris: Vec<[usize; 3]>, cut: Option<&Edge>, tex: &Surface, detail: f32) {
        if let Some(c) = cut {
            tris = slice(&mut spots, tris, c);
        }
        spots.iter_mut().for_each(|s| s.a = spread(s.a));
        if detail > 0.0 {
            tris = simplify(&spots, tris, &Limits::new(tex, detail), detail);
        }
        let base = self.top;
        let mut ids = vec![usize::MAX; spots.len()];
        for t in tris {
            let area = (spots[t[1]].q - spots[t[0]].q).perp_dot(spots[t[2]].q - spots[t[0]].q);
            if area.abs() < 1e-6 {
                continue;
            }
            let t = t.map(|k| {
                if ids[k] == usize::MAX {
                    ids[k] = self.spots.len();
                    let s = spots[k];
                    self.top = self.top.max(base + s.up + STEP);
                    self.spots.push(Spot { up: base + s.up, ..s });
                }
                ids[k]
            });
            // Nach oben zeigend
            self.tris.push(if area > 0.0 { [t[0], t[2], t[1]] } else { t });
        }
    }

    pub fn append(&mut self, o: Sheet) {
        let n = self.spots.len();
        let base = self.top;
        self.top += o.top;
        self.spots.extend(o.spots.into_iter().map(|s| Spot { up: s.up + base, ..s }));
        self.tris.extend(o.tris.into_iter().map(|t| t.map(|k| k + n)));
    }

    /// Hängt das Netz `up` Meter über der Fahrbahn an, den Abstand der Lagen mal `tight`.
    pub fn write(&self, up: f32, tight: f32, out: &mut Buf) {
        let ids: Vec<u32> = self.spots.iter().map(|s| {
            let v = Vertex { p: glam::Vec3::new(s.q.x, s.h + s.up * tight + up, s.q.y), n: glam::Vec3::Y, uv: s.uv, alpha: s.a };
            out.vertex(v.p, v.n, v.uv, v.alpha)
        }).collect();
        for t in &self.tris {
            out.b.tri(ids[t[0]], ids[t[1]], ids[t[2]]);
        }
    }
}

/// Längste Schritte über `pos`, bei denen jede ausgelassene Linie passt.
fn pick(pos: &[f32], same: impl Fn(usize, usize, usize, f32) -> bool) -> Vec<usize> {
    let mut keep = vec![0];
    let mut a = 0;
    while a + 1 < pos.len() {
        let mut b = a + 1;
        for k in a + 2..pos.len() {
            let span = pos[k] - pos[a];
            let share = |m: usize| if span.abs() > 1e-6 { (pos[m] - pos[a]) / span } else { 0.0 };
            if !(a + 1..k).all(|m| same(a, k, m, share(m))) {
                break;
            }
            b = k;
        }
        keep.push(b);
        a = b;
    }
    keep
}

/// Blendet ein Netz entlang `cut` ein. Schmale Übergänge bekommen eigene Kanten, damit ein harter Schnitt gerade bleibt.
fn slice(spots: &mut Vec<Spot>, mut tris: Vec<[usize; 3]>, cut: &Edge) -> Vec<[usize; 3]> {
    let mut at: Vec<f32> = spots.iter().map(|s| (cut.at)(s.q)).collect();
    if cut.hi - cut.lo < 1.5 {
        for level in [cut.lo, cut.hi] {
            let mut cache: HashMap<(usize, usize), usize> = HashMap::new();
            let mut out = Vec::new();
            for t in tris {
                let side = t.map(|k| if (at[k] - level).abs() < 1e-5 { 0 } else if at[k] > level { 1 } else { -1 });
                if !side.contains(&1) || !side.contains(&-1) {
                    out.push(t);
                    continue;
                }
                let mut poly: Vec<(usize, i32)> = Vec::new();
                for k in 0..3 {
                    let n = (k + 1) % 3;
                    poly.push((t[k], side[k]));
                    if side[k] * side[n] < 0 {
                        let (a, b) = (t[k].min(t[n]), t[k].max(t[n]));
                        let m = *cache.entry((a, b)).or_insert_with(|| {
                            let mid = spots[a].mix(&spots[b], (level - at[a]) / (at[b] - at[a]));
                            spots.push(mid);
                            at.push(level);
                            spots.len() - 1
                        });
                        poly.push((m, 0));
                    }
                }
                for sign in [1, -1] {
                    let p: Vec<usize> = poly.iter().filter(|x| x.1 * sign >= 0).map(|x| x.0).collect();
                    out.extend((1..p.len().max(2) - 1).map(|k| [p[0], p[k], p[k + 1]]));
                }
            }
            tris = out;
        }
    }
    for (s, v) in spots.iter_mut().zip(&at) {
        s.a *= super::layout::smooth((v - cut.lo) / (cut.hi - cut.lo));
    }
    tris.retain(|t| t.iter().any(|&k| spots[k].a > 0.001));
    tris
}

fn area(a: &Spot, b: &Spot, c: &Spot) -> f32 {
    (b.q - a.q).perp_dot(c.q - a.q)
}

/// Entfernt Ecken, solange jede entfernte Ecke im neuen Netz höchstens `l` abweicht, und tauscht danach Diagonalen.
fn simplify(spots: &[Spot], tris: Vec<[usize; 3]>, l: &Limits, detail: f32) -> Vec<[usize; 3]> {
    let mut held: Vec<Vec<usize>> = vec![Vec::new(); tris.len()];
    let mut ring: Vec<Vec<usize>> = vec![Vec::new(); spots.len()];
    for (i, t) in tris.iter().enumerate() {
        t.iter().for_each(|&k| ring[k].push(i));
    }
    let mut tris: Vec<Option<[usize; 3]>> = tris.into_iter().map(Some).collect();
    let longest = |t: &[usize; 3]| (0..3).map(|k| spots[t[k]].q.distance_squared(spots[t[(k + 1) % 3]].q)).fold(0.0, f32::max);
    let size = |t: &[usize; 3]| area(&spots[t[0]], &spots[t[1]], &spots[t[2]]);
    let shape = |t: &[usize; 3]| size(t).abs() / longest(t).max(1e-9);
    // Nachbarn und Anzahl gemeinsamer Dreiecke
    let near = |tris: &[Option<[usize; 3]>], ring: &[usize], k: usize| {
        let mut n: Vec<(usize, u32)> = Vec::with_capacity(8);
        for x in ring.iter().filter_map(|&i| tris[i]).flatten().filter(|&x| x != k) {
            match n.iter_mut().find(|y| y.0 == x) {
                Some(y) => y.1 += 1,
                None => n.push((x, 1)),
            }
        }
        n
    };
    // Dreieck unter `p`, wenn dort die Abweichung klein genug ist
    let fits = |p: &Spot, list: &[[usize; 3]]| -> Option<usize> {
        let mut best = (f32::MIN, 0, [0.0; 3]);
        for (n, t) in list.iter().enumerate() {
            let [a, b, c] = t.map(|k| &spots[k]);
            let d = area(a, b, c);
            let (u, v) = (area(p, b, c) / d, area(a, p, c) / d);
            let m = u.min(v).min(1.0 - u - v);
            if m > best.0 {
                best = (m, n, [u, v, 1.0 - u - v]);
            }
            if m >= -1e-5 {
                break;
            }
        }
        let t = list.get(best.1)?;
        let mut w = best.2;
        if best.0 < -1e-5 {
            // Außerhalb: nächster Punkt des Dreiecks
            let mut nearest = f32::MAX;
            for k in 0..3 {
                let (x, y) = (spots[t[k]].q, spots[t[(k + 1) % 3]].q);
                let e = y - x;
                let f = ((p.q - x).dot(e) / e.length_squared().max(1e-9)).clamp(0.0, 1.0);
                let d = (x + e * f).distance(p.q);
                if d < nearest {
                    nearest = d;
                    w = [0.0; 3];
                    (w[k], w[(k + 1) % 3]) = (1.0 - f, f);
                }
            }
            if nearest > l.place {
                return None;
            }
        }
        let sum = |f: &dyn Fn(&Spot) -> f32| (0..3).map(|k| f(&spots[t[k]]) * w[k]).sum::<f32>();
        let ok = (sum(&|s| s.uv.x) - p.uv.x).abs() <= l.uv.x && (sum(&|s| s.uv.y) - p.uv.y).abs() <= l.uv.y
            && (sum(&|s| s.a) - p.a).abs() <= 0.16 * detail && (sum(&|s| s.h) - p.h).abs() <= l.height;
        ok.then_some(best.1)
    };
    for _ in 0..12 {
        let mut any = false;
        for v in 0..spots.len() {
            if ring[v].is_empty() {
                continue;
            }
            let around = near(&tris, &ring[v], v);
            let border = around.iter().any(|x| x.1 == 1);
            let mut to: Vec<(usize, u32)> = around.iter().copied().filter(|x| !border || x.1 == 1).collect();
            to.sort_by(|a, b| spots[a.0].q.distance_squared(spots[v].q).total_cmp(&spots[b.0].q.distance_squared(spots[v].q)).then(a.0.cmp(&b.0)));
            let worst = ring[v].iter().filter_map(|&i| tris[i]).map(|t| shape(&t)).fold(f32::MAX, f32::min);
            for (u, count) in to {
                let other = near(&tris, &ring[u], u);
                if around.iter().filter(|x| other.iter().any(|y| y.0 == x.0)).count() as u32 != count {
                    continue;
                }
                let (gone, keep): (Vec<usize>, Vec<usize>) = ring[v].iter().partition(|&&i| tris[i].is_some_and(|t| t.contains(&u)));
                if keep.is_empty() {
                    continue;
                }
                let old: Vec<[usize; 3]> = keep.iter().filter_map(|&i| tris[i]).collect();
                let next: Vec<[usize; 3]> = old.iter().map(|t| t.map(|k| if k == v { u } else { k })).collect();
                let bad = old.iter().zip(&next).any(|(o, n)| {
                    let (x, y) = (size(o), size(n));
                    // Keine umgeklappten und keine spitzeren Dreiecke als nötig
                    x * y <= 0.0 || y.abs() < 1e-3 || y.abs() / longest(n).sqrt() < 0.04 || shape(n) < 0.12f32.min(worst * 0.9)
                });
                if bad {
                    continue;
                }
                let moved: Vec<usize> = [v].into_iter().chain(keep.iter().chain(&gone).flat_map(|&i| held[i].iter().copied())).collect();
                let Some(place) = moved.iter().map(|&p| fits(&spots[p], &next)).collect::<Option<Vec<usize>>>() else { continue };
                for (&i, t) in keep.iter().zip(&next) {
                    tris[i] = Some(*t);
                    held[i].clear();
                    ring[u].push(i);
                }
                for (p, n) in moved.into_iter().zip(place) {
                    held[keep[n]].push(p);
                }
                for i in gone {
                    for k in tris[i].take().into_iter().flatten() {
                        ring[k].retain(|&x| x != i);
                    }
                    held[i].clear();
                }
                ring[v].clear();
                any = true;
                break;
            }
        }
        if !any {
            break;
        }
    }
    // Diagonalen tauschen, wo dadurch gleichmäßigere Dreiecke entstehen
    for _ in 0..3 {
        for i in 0..tris.len() {
            for k in 0..3 {
                let Some(t) = tris[i] else { break };
                let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                let Some(&j) = ring[a].iter().find(|&&x| x != i && ring[b].contains(&x)) else { continue };
                let Some(o) = tris[j] else { continue };
                let Some(&d) = o.iter().find(|&&x| x != a && x != b) else { continue };
                let next = [[a, d, c], [d, b, c]];
                let sign = size(&[a, b, c]).signum();
                if next.iter().any(|t| size(t) * sign <= 1e-4) || shape(&next[0]).min(shape(&next[1])) < shape(&t).min(shape(&o)) * 1.05 {
                    continue;
                }
                let moved: Vec<usize> = held[i].iter().chain(&held[j]).copied().collect();
                let Some(place) = moved.iter().map(|&p| fits(&spots[p], &next)).collect::<Option<Vec<usize>>>() else { continue };
                // Auch die Mitte der alten Kante muss passen
                if fits(&spots[a].mix(&spots[b], 0.5), &next).is_none() {
                    continue;
                }
                for (x, old) in [(i, t), (j, o)] {
                    old.iter().for_each(|&k| ring[k].retain(|&y| y != x));
                }
                (tris[i], tris[j]) = (Some(next[0]), Some(next[1]));
                held[i].clear();
                held[j].clear();
                for (p, n) in moved.into_iter().zip(place) {
                    held[[i, j][n]].push(p);
                }
                for (x, new) in [(i, next[0]), (j, next[1])] {
                    new.iter().for_each(|&k| ring[k].push(x));
                }
            }
        }
    }
    tris.into_iter().flatten().collect()
}

/// Übergang zwischen zwei Abschnitten (m).
const RAMP: f32 = 3.0;

/// Abschnitt eines Bands. Er blendet ab `a` auf [`RAMP`] Metern ein und liegt dort über dem vorigen, der mit dem Ende des
/// Übergangs aufhört.
#[derive(Clone, Copy, Debug)]
pub(super) struct Cell {
    pub a: f32,
    pub end: f32,
    /// Älteste noch sichtbare Lage: gleich ganz da.
    first: bool,
    shift: f32,
    turn: bool,
    flip: bool,
    /// Beim Kreis: So weit zählt die Bogenlänge für das Bild zurück.
    back: f32,
}

impl Cell {
    /// Bildkoordinaten bei Bogenlänge `u` und Bildlage quer `v`. `fixed`: Randstreifen, nie quer gespiegelt.
    pub fn uv(&self, tex: &Surface, u: f32, v: f32, fixed: bool) -> Vec2 {
        let u = u - self.back;
        let along = if self.turn { -u } else { u } + self.shift;
        uv(tex, along, if self.flip && !fixed { tex.road[0] + tex.road[1] - v } else { v })
    }

    pub fn on(&self, u: f32) -> f32 {
        if self.first { 1.0 } else { ((u - self.a) / RAMP).clamp(0.0, 1.0) }
    }

    /// Anhebung bei `u`: Im Übergang liegt der Abschnitt über dem vorigen, danach sinkt er bis zum nächsten wieder ab.
    /// So wächst der Stapel auch auf langen Straßen nicht.
    pub fn up(&self, u: f32) -> f32 {
        if self.first { 0.0 } else { 4.0 * STEP * ((self.next() - u) / (self.next() - self.ramped()).max(0.01)).clamp(0.0, 1.0) }
    }

    /// Hier beginnt der nächste Abschnitt.
    pub fn next(&self) -> f32 {
        self.end - RAMP
    }

    /// Ende des Übergangs.
    pub fn ramped(&self) -> f32 {
        self.a + RAMP
    }
}

/// Abschnitte zwischen den Bogenlängen `u0` und `u1`. Sie hängen nur von `seed` und der Lage ab, nicht vom Bereich.
pub(super) fn cells(blend: &Blending, tex: &Surface, seed: i32, u0: f32, u1: f32) -> Vec<Cell> {
    let length = blend.section.clamp(2.0 * RAMP, 200.0);
    let start = |j: i32| (j as f32 + 0.4 * hash(j, seed, 5)) * length;
    let mut out: Vec<Cell> = Vec::new();
    let mut j = (u0 / length).floor() as i32 - 2;
    while start(j) < u1 {
        let (a, end) = (start(j), start(j + 1) + RAMP);
        if end >= u0 {
            let free = !tex.loose;
            out.push(Cell { a, end, first: out.is_empty(), shift: hash(j, seed, 6) * tex.repeat, turn: free && hash(j, seed, 7) < 0.5, flip: free && hash(j, seed, 8) < 0.5, back: 0.0 });
        }
        j += 1;
    }
    out
}

/// Abschnitte eines Kreises der Länge `len`: Am Ende läuft wieder der erste ein, so gibt es keine Naht.
pub(super) fn ring_cells(blend: &Blending, tex: &Surface, seed: i32, len: f32) -> Vec<Cell> {
    let mut out = cells(blend, tex, seed, 0.0, len);
    if let Some(&c) = out.iter().find(|c| c.a <= 0.0 && c.end > 0.0) {
        out.push(Cell { a: len - RAMP, end: len, first: false, back: len, ..c });
    }
    out
}

/// Ausschnitt der Textur quer zur Fahrbahn. Asphalt behält seinen Maßstab und wird auf schmalen Straßen beschnitten statt
/// gequetscht, sonst werden aus weichen Schlieren harte Rillen. Feldwege brauchen immer beide Fahrspuren.
pub(super) fn window(tex: &Surface, width: f32) -> [f32; 2] {
    let [r0, r1] = tex.road;
    let native = (r1 - r0).abs() * tex.repeat;
    let k = if tex.loose || width > native * 0.85 { 1.0 } else { width / native };
    let (mid, half) = ((r0 + r1) * 0.5, (r1 - r0) * 0.5 * k);
    [mid - half, mid + half]
}

/// Spalte eines Querbands: Abstand vom linken Rand, Bildlage quer, Deckkraft.
pub(super) type Column = (f32, f32, f32);

/// Breite des Seitenstreifens auf einer Fahrbahn der Breite `full`, 0 ohne Seitenstreifen.
pub(super) fn rim_width(tex: &Surface, full: f32) -> f32 {
    if tex.edge.is_some() { tex.edge_width.clamp(FADE, (full * 0.3).max(FADE)) } else { 0.0 }
}

/// Querbänder einer Fahrbahn der Breite `full` mit `n` Feldern: Fahrbahn, dann linker und rechter Seitenstreifen, dann der
/// Mittelstreifen. Die Streifen liegen auf der Fahrbahn und blenden nach innen aus.
pub(super) fn bands(tex: &Surface, full: f32, n: usize) -> Vec<Vec<Column>> {
    let rim = rim_width(tex, full);
    let w = rim.max(FADE);
    let width = full - 2.0 * rim;
    let [v0, v1] = window(tex, width);
    let (lo, hi) = (tex.road[0].min(tex.road[1]), tex.road[0].max(tex.road[1]));
    let v = |x: f32| lerp(v0, v1, (x - rim) / width).clamp(lo, hi);
    let soft = w > FADE + 0.05;
    let mut base = vec![(0.0, v(0.0), 1.0)];
    if soft {
        base.push((FADE, v(FADE), 1.0));
    }
    base.extend((0..=n).map(|k| w + (full - 2.0 * w) * k as f32 / n as f32).map(|x| (x, v(x), 1.0)));
    if soft {
        base.push((full - FADE, v(full - FADE), 1.0));
    }
    base.push((full, v(full), 1.0));
    let mut out = vec![base];
    if let Some([e0, e1]) = tex.edge {
        let side = [(0.0, e0, 1.0), (FADE, lerp(e0, e1, FADE / w), 1.0), (w * 0.55_f32.max(FADE / w), lerp(e0, e1, 0.55_f32.max(FADE / w)), 1.0), (w, e1, 0.0)];
        out.push(side.to_vec());
        out.push(side.iter().rev().map(|&(x, v, a)| (full - x, v, a)).collect());
    }
    if let Some([c0, c1]) = tex.centre {
        let w = (tex.centre_width * 0.5).min(full * 0.2);
        out.push(vec![(full * 0.5 - w, c0, 1.0), (full * 0.5 + w, c1, 1.0)]);
    }
    out
}

/// Bildlage quer und Deckkraft eines Bands bei Abstand `x` vom linken Rand.
pub(super) fn sample(band: &[Column], x: f32, base: bool) -> (f32, f32) {
    let last = band.len() - 1;
    let i = band[1..last].partition_point(|c| c.0 < x);
    let (a, b) = (band[i], band[i + 1]);
    let t = ((x - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0);
    let outside = x < band[0].0 - 1e-4 || x > band[last].0 + 1e-4;
    (lerp(a.1, b.1, t), if base { 1.0 } else if outside { 0.0 } else { lerp(a.2, b.2, t) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(nx: usize, ny: usize, a: impl Fn(Vec2) -> f32) -> Vec<Vec<Spot>> {
        (0..=ny).map(|i| (0..=nx).map(|j| {
            let q = Vec2::new(j as f32, i as f32) * 0.5;
            Spot { q, h: 0.0, uv: Vec2::new(q.y / 16.0, q.x / 16.0), a: a(q), up: 0.0 }
        }).collect()).collect()
    }

    fn total(s: &Sheet) -> f32 {
        s.tris.iter().map(|t| area(&s.spots[t[0]], &s.spots[t[1]], &s.spots[t[2]]).abs() * 0.5).sum()
    }

    #[test]
    fn simplified_sheets_keep_area_and_texture() {
        let tex = Surface { repeat: 16.0, ..Default::default() };
        let rows = flat(20, 40, |q| ((q.x - 2.0) / 3.0).clamp(0.0, 1.0));
        let count = |detail: f32, lattice: bool| {
            let mut s = Sheet::default();
            let (along, across): (Vec<f32>, Vec<f32>) = ((0..=40).map(|k| k as f32).collect(), (0..=20).map(|k| k as f32).collect());
            if lattice { s.lattice(&rows, &along, &across, None, &tex, detail) } else { s.rows(&rows, None, &tex, detail) }
            assert!((total(&s) - 160.0).abs() < 0.1, "{}", total(&s));
            for p in &s.spots {
                assert!((p.uv - Vec2::new(p.q.y, p.q.x) / 16.0).length() < 1e-4);
            }
            s.tris.len()
        };
        let full = count(0.0, false);
        assert!(count(1.0, false) < full / 6 && count(1.0, true) < full / 6, "{} {} von {full}", count(1.0, false), count(1.0, true));
    }

    /// Ein harter Belagswechsel läuft gerade über das Netz statt in Zacken.
    #[test]
    fn hard_cuts_are_straight() {
        let tex = Surface { repeat: 16.0, ..Default::default() };
        let line = |q: Vec2| q.y * 0.8 + q.x * 0.6 - 5.0;
        let mut s = Sheet::default();
        s.rows(&flat(20, 40, |_| 1.0), Some(&Edge { at: &line, lo: -0.025, hi: 0.025 }), &tex, 1.0);
        assert!(!s.tris.is_empty());
        for p in &s.spots {
            assert!(line(p.q) > -0.08, "{:?}", p.q);
            assert!(line(p.q) < 0.02 || p.a > 0.9, "{:?} {}", p.q, p.a);
        }
    }

    /// Straße und Kreuzung zeigen an der Naht dieselbe Stelle des Bilds, egal wo ihr Bereich beginnt.
    #[test]
    fn sections_do_not_depend_on_the_range() {
        let (blend, tex) = (Blending::default(), Surface { repeat: 16.0, ..Default::default() });
        let top = |list: Vec<Cell>, u: f32| list.into_iter().filter(|c| c.a <= u - RAMP && c.end >= u).map(|c| c.uv(&tex, u, 0.3, false)).next_back();
        for k in 0..400 {
            let u = 20.0 + k as f32 * 0.25;
            let (a, b) = (top(cells(&blend, &tex, 137, 0.0, 200.0), u), top(cells(&blend, &tex, 137, u - 6.0, u + 1.0), u));
            assert!(a == b || a.is_none() || b.is_none(), "{u}: {a:?} {b:?}");
        }
    }
}
