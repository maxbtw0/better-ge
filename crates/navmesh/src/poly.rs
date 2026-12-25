//! Umrisse triangulieren und zu konvexen Polygonen verschmelzen, dann Nachbarn bestimmen.

use crate::contour::Contour;
use crate::{Poly, MAX_POLY_VERTS, NO_NEIGHBOUR};
use std::collections::HashMap;

type V = [i32; 3];

fn area2(a: V, b: V, c: V) -> i64 {
    (b[0] - a[0]) as i64 * (c[2] - a[2]) as i64 - (c[0] - a[0]) as i64 * (b[2] - a[2]) as i64
}

fn left(a: V, b: V, c: V) -> bool {
    area2(a, b, c) < 0
}

fn left_on(a: V, b: V, c: V) -> bool {
    area2(a, b, c) <= 0
}

fn collinear(a: V, b: V, c: V) -> bool {
    area2(a, b, c) == 0
}

fn intersect(a: V, b: V, c: V, d: V) -> bool {
    let proper = !(collinear(a, b, c) || collinear(a, b, d) || collinear(c, d, a) || collinear(c, d, b))
        && left(a, b, c) != left(a, b, d)
        && left(c, d, a) != left(c, d, b);
    let between = |a: V, b: V, c: V| {
        let k = if a[0] != b[0] { 0 } else { 2 };
        collinear(a, b, c) && ((a[k] <= c[k] && c[k] <= b[k]) || (a[k] >= c[k] && c[k] >= b[k]))
    };
    proper || between(a, b, c) || between(a, b, d) || between(c, d, a) || between(c, d, b)
}

struct Ear {
    vert: usize,
    removable: bool,
}

fn same(a: V, b: V) -> bool {
    a[0] == b[0] && a[2] == b[2]
}

/// Darf die Diagonale i–j gezogen werden?
fn diagonal(v: &[V], e: &[Ear], i: usize, j: usize) -> bool {
    let n = e.len();
    let at = |k: usize| v[e[k % n].vert];
    let (pi, pj, next, prev) = (at(i), at(j), at(i + 1), at(i + n - 1));
    let in_cone = if left_on(prev, pi, next) {
        left(pi, pj, prev) && left(pj, pi, next)
    } else {
        !(left_on(pi, pj, next) && left_on(pj, pi, prev))
    };
    in_cone
        && (0..n).all(|k| {
            let k1 = (k + 1) % n;
            if k == i || k1 == i || k == j || k1 == j {
                return true;
            }
            let (p, q) = (at(k), at(k1));
            same(pi, p) || same(pj, p) || same(pi, q) || same(pj, q) || !intersect(pi, pj, p, q)
        })
}

/// Ohrenabschneiden, immer die kürzeste Diagonale zuerst. Bricht bei kaputten Umrissen mit dem bisherigen Ergebnis ab.
fn triangulate(v: &[V]) -> Vec<[usize; 3]> {
    let mut e: Vec<Ear> = (0..v.len()).map(|vert| Ear { vert, removable: false }).collect();
    let n = e.len();
    for i in 0..n {
        e[(i + 1) % n].removable = diagonal(v, &e, i, (i + 2) % n);
    }
    let mut tris = Vec::new();
    while e.len() > 3 {
        let n = e.len();
        let mut best: Option<(i64, usize)> = None;
        for i in 0..n {
            if e[(i + 1) % n].removable {
                let (p, q) = (v[e[i].vert], v[e[(i + 2) % n].vert]);
                let (dx, dz) = ((q[0] - p[0]) as i64, (q[2] - p[2]) as i64);
                let len = dx * dx + dz * dz;
                if best.is_none_or(|b| len < b.0) {
                    best = Some((len, i));
                }
            }
        }
        let Some((_, i)) = best else { return tris };
        let i1 = (i + 1) % n;
        tris.push([e[i].vert, e[i1].vert, e[(i + 2) % n].vert]);
        e.remove(i1);
        let n = e.len();
        let i1 = if i1 >= n { 0 } else { i1 };
        let i = (i1 + n - 1) % n;
        e[i].removable = diagonal(v, &e, (i + n - 1) % n, i1);
        e[i1].removable = diagonal(v, &e, i, (i1 + 1) % n);
    }
    tris.push([e[0].vert, e[1].vert, e[2].vert]);
    tris
}

/// Gemeinsame Kante und Quadrat ihrer Länge, wenn die Vereinigung konvex bleibt.
fn merge_value(a: &[u16], b: &[u16], v: &[V]) -> Option<(i64, usize, usize)> {
    let (na, nb) = (a.len(), b.len());
    if na + nb - 2 > MAX_POLY_VERTS {
        return None;
    }
    let edge = |p: &[u16], i: usize| {
        let (x, y) = (p[i], p[(i + 1) % p.len()]);
        (x.min(y), x.max(y))
    };
    let mut shared = None;
    for i in 0..na {
        if let Some(j) = (0..nb).find(|&j| edge(a, i) == edge(b, j)) {
            shared = Some((i, j));
        }
    }
    let (ea, eb) = shared?;
    let at = |i: u16| v[i as usize];
    if !left(at(a[(ea + na - 1) % na]), at(a[ea]), at(b[(eb + 2) % nb])) || !left(at(b[(eb + nb - 1) % nb]), at(b[eb]), at(a[(ea + 2) % na])) {
        return None;
    }
    let (p, q) = (at(a[ea]), at(a[(ea + 1) % na]));
    let (dx, dz) = ((p[0] - q[0]) as i64, (p[2] - q[2]) as i64);
    Some((dx * dx + dz * dz, ea, eb))
}

/// `None`, wenn u16-Indizes nicht reichen.
pub fn build(contours: &[Contour]) -> Option<(Vec<V>, Vec<Poly>)> {
    let mut verts: Vec<V> = Vec::new();
    let mut lookup: HashMap<(i32, i32), Vec<u16>> = HashMap::new();
    let mut polys: Vec<Vec<u16>> = Vec::new();
    for c in contours {
        let mut index = Vec::with_capacity(c.verts.len());
        for &v in &c.verts {
            let known = lookup.entry((v[0], v[2])).or_default();
            // Höhen bis 2 Zellen auseinander gelten als dieselbe Ecke
            let found = known.iter().rev().copied().find(|&i| (verts[i as usize][1] - v[1]).abs() <= 2);
            index.push(match found {
                Some(i) => i,
                None => {
                    let i = u16::try_from(verts.len()).ok().filter(|&i| i < 0xFFFE)?;
                    verts.push(v);
                    known.push(i);
                    i
                }
            });
        }
        let mut own: Vec<Vec<u16>> = triangulate(&c.verts)
            .into_iter()
            .map(|t| t.map(|i| index[i]).to_vec())
            .filter(|t| t[0] != t[1] && t[0] != t[2] && t[1] != t[2])
            .collect();
        loop {
            let mut best: Option<(i64, usize, usize, usize, usize)> = None;
            for j in 0..own.len() {
                for k in j + 1..own.len() {
                    if let Some((len, ea, eb)) = merge_value(&own[j], &own[k], &verts) {
                        if len > best.map_or(0, |b| b.0) {
                            best = Some((len, j, k, ea, eb));
                        }
                    }
                }
            }
            let Some((_, j, k, ea, eb)) = best else { break };
            let (a, b) = (&own[j], &own[k]);
            let mut m: Vec<u16> = (0..a.len() - 1).map(|i| a[(ea + 1 + i) % a.len()]).collect();
            m.extend((0..b.len() - 1).map(|i| b[(eb + 1 + i) % b.len()]));
            own[j] = m;
            own.swap_remove(k);
        }
        polys.append(&mut own);
    }
    if polys.len() >= NO_NEIGHBOUR as usize {
        return None;
    }
    let neighbours = adjacency(&polys);
    let polys = polys.into_iter().zip(neighbours).map(|(vertices, neighbours)| Poly { vertices, neighbours }).collect();
    Some((verts, polys))
}

fn adjacency(polys: &[Vec<u16>]) -> Vec<Vec<u16>> {
    let mut out: Vec<Vec<u16>> = polys.iter().map(|p| vec![NO_NEIGHBOUR; p.len()]).collect();
    // Kante (klein, groß) → noch nicht gepaarte Polygone; jede Kante verbindet genau zwei gegenläufige
    let mut open: HashMap<(u16, u16), Vec<(usize, usize)>> = HashMap::new();
    let edges = |p: &[u16], i: usize| (p[i], p[(i + 1) % p.len()]);
    for (pi, p) in polys.iter().enumerate() {
        for i in 0..p.len() {
            let (a, b) = edges(p, i);
            if a < b {
                open.entry((a, b)).or_default().push((pi, i));
            }
        }
    }
    for (pi, p) in polys.iter().enumerate() {
        for i in 0..p.len() {
            let (a, b) = edges(p, i);
            if a > b {
                if let Some((qi, j)) = open.get_mut(&(b, a)).and_then(|l| l.pop()) {
                    out[pi][i] = qi as u16;
                    out[qi][j] = pi as u16;
                }
            }
        }
    }
    out
}
