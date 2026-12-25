//! Umrisse der Regionen ablaufen und vereinfachen.

use crate::field::CompactField;

/// Ecke im Raster; `tag` ist beim Rohumriss die Nachbarregion, beim vereinfachten der Index im Rohumriss.
#[derive(Debug, Clone, Copy)]
struct Corner {
    x: i32,
    y: i32,
    z: i32,
    tag: usize,
}

pub struct Contour {
    pub verts: Vec<[i32; 3]>,
    reg: u16,
}

pub fn build(chf: &CompactField, max_error: f32, max_edge: i32) -> Vec<Contour> {
    let region = |i: usize, d: usize| chf.con(i, d).map_or(0, |a| chf.reg[a]);
    let mut flags: Vec<u8> = (0..chf.reg.len())
        .map(|i| if chf.reg[i] == 0 { 0 } else { (0..4).filter(|&d| region(i, d) != chf.reg[i]).map(|d| 1 << d).sum() })
        .collect();
    let mut out = Vec::new();
    for (x, z, i) in chf.spans() {
        if flags[i] == 0 || flags[i] == 0xF {
            flags[i] = 0;
            continue;
        }
        let raw = walk(chf, x, z, i, &mut flags);
        let mut verts = simplify(&raw, max_error, max_edge);
        remove_degenerate(&mut verts);
        if verts.len() >= 3 {
            out.push(Contour { verts, reg: chf.reg[i] });
        }
    }
    merge_holes(&mut out);
    out.retain(|c| c.verts.len() >= 3);
    out
}

fn corner_height(chf: &CompactField, i: usize, dir: usize) -> i32 {
    let mut h = chf.y[i];
    for (d, e) in [(dir, dir + 1), (dir + 1, dir)] {
        if let Some(a) = chf.con(i, d) {
            h = h.max(chf.y[a]);
            if let Some(b) = chf.con(a, e) {
                h = h.max(chf.y[b]);
            }
        }
    }
    h
}

fn walk(chf: &CompactField, mut x: i32, mut z: i32, mut i: usize, flags: &mut [u8]) -> Vec<Corner> {
    let start = i;
    let mut dir = flags[i].trailing_zeros() as usize;
    let start_dir = dir;
    let mut out = Vec::new();
    for _ in 1..40_000 {
        if flags[i] & (1 << dir) != 0 {
            let (px, pz) = match dir {
                0 => (x, z + 1),
                1 => (x + 1, z + 1),
                2 => (x + 1, z),
                _ => (x, z),
            };
            let r = chf.con(i, dir).map_or(0, |a| chf.reg[a]);
            out.push(Corner { x: px, y: corner_height(chf, i, dir), z: pz, tag: r as usize });
            flags[i] &= !(1 << dir);
            dir = (dir + 1) & 3;
        } else {
            let Some(a) = chf.con(i, dir) else { return out };
            i = a;
            x += crate::DIR_X[dir];
            z += crate::DIR_Y[dir];
            dir = (dir + 3) & 3;
        }
        if i == start && dir == start_dir {
            break;
        }
    }
    out
}

fn distance_sq(p: Corner, a: Corner, b: Corner) -> f32 {
    let (dx, dz) = ((b.x - a.x) as f32, (b.z - a.z) as f32);
    let (ex, ez) = ((p.x - a.x) as f32, (p.z - a.z) as f32);
    let d = dx * dx + dz * dz;
    let mut t = dx * ex + dz * ez;
    if d > 0.0 {
        t /= d;
    }
    let t = t.clamp(0.0, 1.0);
    let (qx, qz) = (a.x as f32 + t * dx - p.x as f32, a.z as f32 + t * dz - p.z as f32);
    qx * qx + qz * qz
}

fn simplify(raw: &[Corner], max_error: f32, max_edge: i32) -> Vec<[i32; 3]> {
    let n = raw.len();
    let at = |i: usize| Corner { tag: i, ..raw[i] };
    let mut s: Vec<Corner> = Vec::new();
    if raw.iter().any(|c| c.tag != 0) {
        s.extend((0..n).filter(|&i| raw[i].tag != raw[(i + 1) % n].tag).map(at));
    }
    if s.is_empty() {
        // Kein Regionswechsel: unten links und oben rechts als Startpunkte
        let (mut lo, mut hi) = (0, 0);
        for (i, c) in raw.iter().enumerate() {
            if (c.x, c.z) < (raw[lo].x, raw[lo].z) {
                lo = i;
            }
            if (c.x, c.z) > (raw[hi].x, raw[hi].z) {
                hi = i;
            }
        }
        s.extend([at(lo), at(hi)]);
    }
    let mut i = 0;
    while i < s.len() {
        let (a, b) = (s[i], s[(i + 1) % s.len()]);
        let (mut max_d, mut max_i) = (0.0, None);
        // Immer in derselben Richtung laufen, damit beide Seiten einer Kante gleich vereinfacht werden
        let (step, mut c, end) =
            if (b.x, b.z) > (a.x, a.z) { (1, (a.tag + 1) % n, b.tag) } else { (n - 1, (b.tag + n - 1) % n, a.tag) };
        if raw[c].tag == 0 {
            while c != end {
                let d = distance_sq(raw[c], a, b);
                if d > max_d {
                    max_d = d;
                    max_i = Some(c);
                }
                c = (c + step) % n;
            }
        }
        match max_i {
            Some(m) if max_d > max_error * max_error => s.insert(i + 1, at(m)),
            _ => i += 1,
        }
    }
    if max_edge > 0 {
        let mut i = 0;
        while i < s.len() {
            let (a, b) = (s[i], s[(i + 1) % s.len()]);
            let mut split = None;
            let (dx, dz) = ((b.x - a.x) as i64, (b.z - a.z) as i64);
            if raw[(a.tag + 1) % n].tag == 0 && dx * dx + dz * dz > max_edge as i64 * max_edge as i64 {
                let len = if b.tag < a.tag { b.tag + n - a.tag } else { b.tag - a.tag };
                if len > 1 {
                    let half = if (b.x, b.z) > (a.x, a.z) { len / 2 } else { len.div_ceil(2) };
                    split = Some((a.tag + half) % n);
                }
            }
            match split {
                Some(m) => s.insert(i + 1, at(m)),
                None => i += 1,
            }
        }
    }
    s.iter().map(|c| [c.x, c.y, c.z]).collect()
}

fn remove_degenerate(v: &mut Vec<[i32; 3]>) {
    let mut i = 0;
    while i < v.len() {
        let n = v[(i + 1) % v.len()];
        if v[i][0] == n[0] && v[i][2] == n[2] {
            v.remove(i);
        }
        i += 1;
    }
}

fn area(v: &[[i32; 3]]) -> i64 {
    let mut a = 0i64;
    for i in 0..v.len() {
        let (p, q) = (v[i], v[(i + v.len() - 1) % v.len()]);
        a += p[0] as i64 * q[2] as i64 - q[0] as i64 * p[2] as i64;
    }
    (a + 1) / 2
}

/// Löcher (negativer Umlaufsinn) über die kürzeste passende Brücke mit dem Außenumriss derselben Region verbinden.
fn merge_holes(contours: &mut [Contour]) {
    for i in 0..contours.len() {
        if area(&contours[i].verts) >= 0 {
            continue;
        }
        let target = (0..contours.len())
            .find(|&j| j != i && contours[j].reg == contours[i].reg && !contours[j].verts.is_empty() && area(&contours[j].verts) != 0);
        let Some(j) = target else { continue };
        let Some((a, b)) = closest(&contours[j].verts, &contours[i].verts) else { continue };
        let hole = std::mem::take(&mut contours[i].verts);
        let outer = &contours[j].verts;
        let ring = |v: &[[i32; 3]], at: usize| (0..=v.len()).map(|k| v[(at + k) % v.len()]).collect::<Vec<_>>();
        let mut merged = ring(outer, a);
        merged.extend(ring(&hole, b));
        contours[j].verts = merged;
    }
}

fn closest(a: &[[i32; 3]], b: &[[i32; 3]]) -> Option<(usize, usize)> {
    let left = |a: [i32; 3], b: [i32; 3], c: [i32; 3]| {
        (b[0] - a[0]) as i64 * (c[2] - a[2]) as i64 - (c[0] - a[0]) as i64 * (b[2] - a[2]) as i64 <= 0
    };
    let (mut best, mut out) = (0x0FFF_FFFFi64, None);
    for i in 0..a.len() {
        let (v, next, prev) = (a[i], a[(i + 1) % a.len()], a[(i + a.len() - 1) % a.len()]);
        for (j, &w) in b.iter().enumerate() {
            if left(prev, v, w) && left(v, next, w) {
                let (dx, dz) = ((w[0] - v[0]) as i64, (w[2] - v[2]) as i64);
                if dx * dx + dz * dz < best {
                    best = dx * dx + dz * dz;
                    out = Some((i, j));
                }
            }
        }
    }
    out
}
