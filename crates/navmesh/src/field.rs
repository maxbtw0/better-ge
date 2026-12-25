//! Höhenfeld: Voxelisierung, Filter, kompakte Form, Erosion und Distanzfeld.

use crate::{DIR_X, DIR_Y};

const MAX_SPAN: i32 = 0x1FFF;
const MAX_HEIGHT: i32 = 0xFFFF;
/// Mehr übereinanderliegende Ebenen verbindet Recast nicht.
const MAX_LAYERS: usize = 63;

#[derive(Debug, Clone, Copy)]
struct Span {
    min: i32,
    max: i32,
    walkable: bool,
}

pub struct Heightfield {
    w: i32,
    h: i32,
    bb_min: [f32; 3],
    bb_max: [f32; 3],
    cs: f32,
    ch: f32,
    columns: Vec<Vec<Span>>,
}

/// Dreieck flach genug und mit der Vorderseite nach oben?
pub fn is_walkable(t: &[[f32; 3]; 3], threshold: f32) -> bool {
    let e = |a: usize| [t[a][0] - t[0][0], t[a][1] - t[0][1], t[a][2] - t[0][2]];
    let (a, b) = (e(1), e(2));
    let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let inv = 1.0 / (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    n[1] * inv > threshold
}

/// Konvexes Polygon: Dreieck, an vier Seiten beschnitten (mit doppelten Ecken höchstens 11).
#[derive(Clone, Copy)]
struct Clip {
    v: [[f32; 3]; 12],
    n: usize,
}

impl Clip {
    const EMPTY: Clip = Clip { v: [[0.0; 3]; 12], n: 0 };

    fn push(&mut self, p: [f32; 3]) {
        self.v[self.n] = p;
        self.n += 1;
    }

    /// Behält die Seite mit `sign * v[axis] + offset >= 0` (Sutherland-Hodgman).
    ///
    /// Liegt eine Ecke genau auf der Linie, entsteht sie doppelt. Dadurch füllen auch Dreiecke eine Zelle, die sie nur
    /// berühren. Der GE verhält sich so (ältere Recast-Fassung), neuere Fassungen nicht.
    fn clip(&self, axis: usize, sign: f32, offset: f32) -> Clip {
        let mut out = Clip::EMPTY;
        for i in 0..self.n {
            let j = if i == 0 { self.n - 1 } else { i - 1 };
            let (vi, vj) = (self.v[i], self.v[j]);
            let (di, dj) = (sign * vi[axis] + offset, sign * vj[axis] + offset);
            if (dj >= 0.0) != (di >= 0.0) {
                let s = dj / (dj - di);
                out.push([vj[0] + (vi[0] - vj[0]) * s, vj[1] + (vi[1] - vj[1]) * s, vj[2] + (vi[2] - vj[2]) * s]);
            }
            if di >= 0.0 {
                out.push(vi);
            }
        }
        out
    }

    fn range(&self, axis: usize) -> (f32, f32) {
        let mut r = (self.v[0][axis], self.v[0][axis]);
        for v in &self.v[1..self.n] {
            r = (r.0.min(v[axis]), r.1.max(v[axis]));
        }
        r
    }
}

impl Heightfield {
    pub fn new(w: i32, h: i32, bb_min: [f32; 3], bb_max: [f32; 3], cs: f32, ch: f32) -> Self {
        Self { w, h, bb_min, bb_max, cs, ch, columns: vec![Vec::new(); (w * h) as usize] }
    }

    /// Beim Verschmelzen zählt nur die zuletzt gerasterte Fläche. Der GE weicht hier von Recast ab (dort gewinnt „begehbar“):
    /// Eine Wand, die nach dem Boden kommt, sperrt ihre Zellen.
    fn add_span(&mut self, x: i32, y: i32, mut s: Span) {
        let col = &mut self.columns[(x + y * self.w) as usize];
        let mut i = 0;
        while i < col.len() {
            let cur = col[i];
            if cur.min > s.max {
                break;
            }
            if cur.max < s.min {
                i += 1;
                continue;
            }
            s.min = s.min.min(cur.min);
            s.max = s.max.max(cur.max);
            col.remove(i);
        }
        col.insert(i, s);
    }

    pub fn rasterize(&mut self, t: [[f32; 3]; 3], walkable: bool) {
        if self.w == 0 || self.h == 0 {
            return;
        }
        let (ics, ich) = (1.0 / self.cs, 1.0 / self.ch);
        let by = self.bb_max[1] - self.bb_min[1];
        let mut tri = Clip::EMPTY;
        t.iter().for_each(|&p| tri.push(p));
        let cells = |axis: usize, n: i32| {
            let (lo, hi) = tri.range(axis);
            let cell = |v: f32| (((v - self.bb_min[axis]) * ics) as i32).clamp(0, n - 1);
            (cell(lo), cell(hi))
        };
        let ((x0, x1), (y0, y1)) = (cells(0, self.w), cells(2, self.h));
        for y in y0..=y1 {
            let cz = self.bb_min[2] + y as f32 * self.cs;
            let row = tri.clip(2, 1.0, -cz);
            if row.n < 3 {
                continue;
            }
            let row = row.clip(2, -1.0, cz + self.cs);
            if row.n < 3 {
                continue;
            }
            for x in x0..=x1 {
                let cx = self.bb_min[0] + x as f32 * self.cs;
                let part = row.clip(0, 1.0, -cx);
                if part.n < 3 {
                    continue;
                }
                let part = part.clip(0, -1.0, cx + self.cs);
                if part.n < 3 {
                    continue;
                }
                let (lo, hi) = part.range(1);
                let (lo, hi) = (lo - self.bb_min[1], hi - self.bb_min[1]);
                if hi < 0.0 || lo > by {
                    continue;
                }
                let (lo, hi) = (lo.max(0.0), hi.min(by));
                let min = ((lo * ich).floor() as i32).clamp(0, MAX_SPAN);
                let max = ((hi * ich).ceil() as i32).clamp(min + 1, MAX_SPAN.max(min + 1));
                self.add_span(x, y, Span { min, max, walkable });
            }
        }
    }

    /// Niedrige Hindernisse (Bordsteine, Stufen) auf begehbarem Boden zählen als begehbar.
    pub fn filter_low_hanging_obstacles(&mut self, climb: i32) {
        for col in &mut self.columns {
            let (mut prev_walkable, mut prev_area) = (false, false);
            for i in 0..col.len() {
                let walkable = col[i].walkable;
                if !walkable && prev_walkable && (col[i].max - col[i - 1].max).abs() <= climb {
                    col[i].walkable = prev_area;
                }
                prev_walkable = walkable;
                prev_area = col[i].walkable;
            }
        }
    }

    /// Zellen an Absätzen und am Rand des Rasters sind nicht begehbar.
    pub fn filter_ledges(&mut self, walkable_height: i32, climb: i32) {
        let top_of = |c: &[Span], i: usize| c.get(i + 1).map_or(MAX_HEIGHT, |s| s.min);
        let mut blocked = Vec::new();
        for y in 0..self.h {
            for x in 0..self.w {
                let c = (x + y * self.w) as usize;
                for i in 0..self.columns[c].len() {
                    let s = self.columns[c][i];
                    if !s.walkable {
                        continue;
                    }
                    let (bot, top) = (s.max, top_of(&self.columns[c], i));
                    let (mut min_h, mut lo, mut hi) = (MAX_HEIGHT, s.max, s.max);
                    for d in 0..4 {
                        let (nx, ny) = (x + DIR_X[d], y + DIR_Y[d]);
                        if nx < 0 || ny < 0 || nx >= self.w || ny >= self.h {
                            min_h = min_h.min(-climb - bot);
                            continue;
                        }
                        let n = &self.columns[(nx + ny * self.w) as usize];
                        let ntop = n.first().map_or(MAX_HEIGHT, |s| s.min);
                        if top.min(ntop) - bot.max(-climb) > walkable_height {
                            min_h = min_h.min(-climb - bot);
                        }
                        for (k, ns) in n.iter().enumerate() {
                            let nbot = ns.max;
                            if top.min(top_of(n, k)) - bot.max(nbot) > walkable_height {
                                min_h = min_h.min(nbot - bot);
                                if (nbot - bot).abs() <= climb {
                                    lo = lo.min(nbot);
                                    hi = hi.max(nbot);
                                }
                            }
                        }
                    }
                    if min_h < -climb || hi - lo > climb {
                        blocked.push((c, i));
                    }
                }
            }
        }
        for (c, i) in blocked {
            self.columns[c][i].walkable = false;
        }
    }

    /// Unter niedrigen Decken kann der Agent nicht stehen.
    pub fn filter_low_height(&mut self, walkable_height: i32) {
        for col in &mut self.columns {
            for i in 0..col.len() {
                let top = col.get(i + 1).map_or(MAX_HEIGHT, |s| s.min);
                if top - col[i].max <= walkable_height {
                    col[i].walkable = false;
                }
            }
        }
    }
}

/// Nur noch begehbare Zellen mit Verbindungen zu den vier Nachbarn.
pub struct CompactField {
    pub w: i32,
    /// Bereich der Spans je Zelle.
    pub cells: Vec<(u32, u32)>,
    pub y: Vec<i32>,
    /// Index des Nachbar-Spans je Richtung, `u32::MAX` = keiner.
    con: Vec<[u32; 4]>,
    pub walkable: Vec<bool>,
    pub dist: Vec<u16>,
    pub max_dist: u16,
    pub reg: Vec<u16>,
}

impl CompactField {
    pub fn new(hf: &Heightfield, walkable_height: i32, climb: i32) -> Self {
        let (mut cells, mut ys, mut hs) = (Vec::with_capacity(hf.columns.len()), Vec::new(), Vec::new());
        for col in &hf.columns {
            let start = ys.len() as u32;
            for (i, s) in col.iter().enumerate().filter(|(_, s)| s.walkable) {
                ys.push(s.max.clamp(0, 0xFFFF));
                hs.push((col.get(i + 1).map_or(MAX_HEIGHT, |s| s.min) - s.max).clamp(0, 0xFF));
            }
            cells.push((start, ys.len() as u32));
        }
        let mut con = vec![[u32::MAX; 4]; ys.len()];
        for y in 0..hf.h {
            for x in 0..hf.w {
                let (a, b) = cells[(x + y * hf.w) as usize];
                for i in a as usize..b as usize {
                    for d in 0..4 {
                        let (nx, ny) = (x + DIR_X[d], y + DIR_Y[d]);
                        if nx < 0 || ny < 0 || nx >= hf.w || ny >= hf.h {
                            continue;
                        }
                        let (na, nb) = cells[(nx + ny * hf.w) as usize];
                        for k in na as usize..(nb as usize).min(na as usize + MAX_LAYERS) {
                            let bot = ys[i].max(ys[k]);
                            let top = (ys[i] + hs[i]).min(ys[k] + hs[k]);
                            if top - bot >= walkable_height && (ys[k] - ys[i]).abs() <= climb {
                                con[i][d] = k as u32;
                                break;
                            }
                        }
                    }
                }
            }
        }
        let n = ys.len();
        Self { w: hf.w, cells, y: ys, con, walkable: vec![true; n], dist: Vec::new(), max_dist: 0, reg: vec![0; n] }
    }

    #[inline]
    pub fn con(&self, i: usize, dir: usize) -> Option<usize> {
        let c = self.con[i][dir & 3];
        (c != u32::MAX).then_some(c as usize)
    }

    /// Alle Spans mit ihrer Zelle in Rasterreihenfolge.
    pub fn spans(&self) -> impl Iterator<Item = (i32, i32, usize)> + '_ {
        self.cells
            .iter()
            .enumerate()
            .flat_map(move |(c, &(a, b))| (a..b).map(move |i| (c as i32 % self.w, c as i32 / self.w, i as usize)))
    }

    /// Chamfer-Distanz (2 gerade, 3 diagonal) in zwei Durchläufen. Spans liegen in Rasterreihenfolge.
    fn chamfer(&self, dist: &mut [u16]) {
        let mut pass = |i: usize, dirs: [(usize, usize); 2]| {
            for (d, d2) in dirs {
                if let Some(a) = self.con(i, d) {
                    dist[i] = dist[i].min(dist[a].saturating_add(2));
                    if let Some(b) = self.con(a, d2) {
                        dist[i] = dist[i].min(dist[b].saturating_add(3));
                    }
                }
            }
        };
        (0..self.y.len()).for_each(|i| pass(i, [(0, 3), (3, 2)]));
        (0..self.y.len()).rev().for_each(|i| pass(i, [(2, 1), (1, 0)]));
    }

    pub fn erode(&mut self, radius: i32) {
        let mut dist: Vec<u16> =
            (0..self.y.len()).map(|i| if (0..4).all(|d| self.con(i, d).is_some()) { u16::MAX } else { 0 }).collect();
        self.chamfer(&mut dist);
        // Recast rechnet hier mit u8, also höchstens 255
        let limit = (radius * 2).clamp(0, 255) as u16;
        for (w, d) in self.walkable.iter_mut().zip(dist) {
            *w &= d.min(255) >= limit;
        }
    }

    pub fn build_distance_field(&mut self) {
        let mut src: Vec<u16> = (0..self.y.len())
            .map(|i| {
                let inner = (0..4).all(|d| self.con(i, d).is_some_and(|a| self.walkable[a] == self.walkable[i]));
                if inner { u16::MAX } else { 0 }
            })
            .collect();
        self.chamfer(&mut src);
        self.max_dist = src.iter().copied().max().unwrap_or(0);
        self.dist = (0..src.len())
            .map(|i| {
                let cd = src[i];
                if cd <= 2 {
                    return cd;
                }
                let mut d = cd as i32;
                for dir in 0..4 {
                    match self.con(i, dir) {
                        Some(a) => d += src[a] as i32 + self.con(a, dir + 1).map_or(cd, |b| src[b]) as i32,
                        None => d += cd as i32 * 2,
                    }
                }
                ((d + 5) / 9) as u16
            })
            .collect();
    }
}
