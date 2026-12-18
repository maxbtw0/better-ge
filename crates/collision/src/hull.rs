//! Port of Bullet's `btConvexHullComputer` (exact integer convex hull with optional inward shrink).
//!
//! Bullet Physics, Copyright (c) 2011 Ole Kniemeyer, MAXON, www.maxon.net; zlib license (see `LICENSE-bullet.txt`).
//! Pointers of the original are arena indices here (`NIL` = null). Single precision like Bullet's default build.

#![allow(clippy::needless_range_loop)]

use crate::v3::*;

const NIL: u32 = u32::MAX;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct P32 {
    x: i32,
    y: i32,
    z: i32,
    index: i32,
}

#[derive(Clone, Copy, Default, Debug)]
struct P64 {
    x: i64,
    y: i64,
    z: i64,
}

impl P64 {
    fn dot(&self, b: &P64) -> i64 {
        self.x.wrapping_mul(b.x).wrapping_add(self.y.wrapping_mul(b.y)).wrapping_add(self.z.wrapping_mul(b.z))
    }
}

impl P32 {
    fn new(x: i32, y: i32, z: i32) -> Self {
        P32 { x, y, z, index: -1 }
    }
    fn same(&self, b: &P32) -> bool {
        self.x == b.x && self.y == b.y && self.z == b.z
    }
    fn is_zero(&self) -> bool {
        self.x == 0 && self.y == 0 && self.z == 0
    }
    fn cross(&self, b: &P32) -> P64 {
        let (ax, ay, az) = (self.x as i64, self.y as i64, self.z as i64);
        let (bx, by, bz) = (b.x as i64, b.y as i64, b.z as i64);
        P64 { x: ay * bz - az * by, y: az * bx - ax * bz, z: ax * by - ay * bx }
    }
    fn cross64(&self, b: &P64) -> P64 {
        let (ax, ay, az) = (self.x as i64, self.y as i64, self.z as i64);
        P64 {
            x: ay.wrapping_mul(b.z).wrapping_sub(az.wrapping_mul(b.y)),
            y: az.wrapping_mul(b.x).wrapping_sub(ax.wrapping_mul(b.z)),
            z: ax.wrapping_mul(b.y).wrapping_sub(ay.wrapping_mul(b.x)),
        }
    }
    fn dot(&self, b: &P32) -> i64 {
        self.x as i64 * b.x as i64 + self.y as i64 * b.y as i64 + self.z as i64 * b.z as i64
    }
    fn dot64(&self, b: &P64) -> i64 {
        (self.x as i64)
            .wrapping_mul(b.x)
            .wrapping_add((self.y as i64).wrapping_mul(b.y))
            .wrapping_add((self.z as i64).wrapping_mul(b.z))
    }
    fn add(&self, b: &P32) -> P32 {
        P32::new(self.x.wrapping_add(b.x), self.y.wrapping_add(b.y), self.z.wrapping_add(b.z))
    }
    fn sub(&self, b: &P32) -> P32 {
        P32::new(self.x.wrapping_sub(b.x), self.y.wrapping_sub(b.y), self.z.wrapping_sub(b.z))
    }
}

// ---- Int128 helpers (two's complement, wrapping like the C++ class) ----

fn i128_sign(v: i128) -> i32 {
    v.signum() as i32
}

/// `Int128::toScalar`: `float(high) * 2^64 + float(low)` in single precision.
fn i128_to_scalar(v: i128) -> f32 {
    if v >= 0 {
        let high = (v as u128 >> 64) as u64;
        let low = v as u128 as u64;
        (high as f32) * (4294967296.0f32 * 4294967296.0f32) + (low as f32)
    } else {
        -i128_to_scalar(v.wrapping_neg())
    }
}

/// Full 256-bit product of two unsigned 128-bit values, `(low, high)`.
fn mul_u128(a: u128, b: u128) -> (u128, u128) {
    let (al, ah) = (a as u64 as u128, a >> 64);
    let (bl, bh) = (b as u64 as u128, b >> 64);
    let p00 = al * bl;
    let p01 = al * bh;
    let p10 = ah * bl;
    let mut p11 = ah * bh;
    let p0110 = (p01 as u64 as u128) + (p10 as u64 as u128);
    p11 = p11.wrapping_add(p01 >> 64);
    p11 = p11.wrapping_add(p10 >> 64);
    p11 = p11.wrapping_add(p0110 >> 64);
    let shl = p0110 << 64;
    let lo = p00.wrapping_add(shl);
    if lo < shl {
        p11 = p11.wrapping_add(1);
    }
    (lo, p11)
}

#[derive(Clone, Copy, Debug)]
struct Rational64 {
    num: u64,
    den: u64,
    sign: i32,
}

impl Rational64 {
    fn new(numerator: i64, denominator: i64) -> Self {
        let (mut sign, num) = if numerator > 0 {
            (1, numerator as u64)
        } else if numerator < 0 {
            (-1, numerator.wrapping_neg() as u64)
        } else {
            (0, 0)
        };
        let den = if denominator > 0 {
            denominator as u64
        } else if denominator < 0 {
            sign = -sign;
            denominator.wrapping_neg() as u64
        } else {
            0
        };
        Rational64 { num, den, sign }
    }
    fn is_negative_infinity(&self) -> bool {
        self.sign < 0 && self.den == 0
    }
    fn is_nan(&self) -> bool {
        self.sign == 0 && self.den == 0
    }
    fn compare(&self, b: &Rational64) -> i32 {
        if self.sign != b.sign {
            return self.sign - b.sign;
        } else if self.sign == 0 {
            return 0;
        }
        let l = self.num as u128 * b.den as u128;
        let r = self.den as u128 * b.num as u128;
        self.sign * ucmp(l, r)
    }
}

fn ucmp(a: u128, b: u128) -> i32 {
    match a.cmp(&b) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Greater => 1,
        std::cmp::Ordering::Equal => 0,
    }
}

#[derive(Clone, Copy, Debug)]
struct Rational128 {
    num: u128,
    den: u128,
    sign: i32,
    is_int64: bool,
}

impl Rational128 {
    fn from_i64(value: i64) -> Self {
        let (sign, num) = if value > 0 {
            (1, value as i128 as u128)
        } else if value < 0 {
            (-1, (value.wrapping_neg()) as i128 as u128)
        } else {
            (0, 0)
        };
        Rational128 { num, den: 1, sign, is_int64: true }
    }
    fn new(numerator: i128, denominator: i128) -> Self {
        let mut sign = i128_sign(numerator);
        let num = if sign >= 0 { numerator as u128 } else { numerator.wrapping_neg() as u128 };
        let dsign = i128_sign(denominator);
        let den = if dsign >= 0 {
            denominator as u128
        } else {
            sign = -sign;
            denominator.wrapping_neg() as u128
        };
        Rational128 { num, den, sign, is_int64: false }
    }
    fn compare(&self, b: &Rational128) -> i32 {
        if self.sign != b.sign {
            return self.sign - b.sign;
        } else if self.sign == 0 {
            return 0;
        }
        if self.is_int64 {
            return -b.compare_i64((self.sign as i64).wrapping_mul(self.num as u64 as i64));
        }
        let (nbd_lo, nbd_hi) = mul_u128(self.num, b.den);
        let (dbn_lo, dbn_hi) = mul_u128(self.den, b.num);
        let c = ucmp(nbd_hi, dbn_hi);
        if c != 0 {
            return c * self.sign;
        }
        ucmp(nbd_lo, dbn_lo) * self.sign
    }
    fn compare_i64(&self, mut b: i64) -> i32 {
        if self.is_int64 {
            let a = (self.sign as i64).wrapping_mul(self.num as u64 as i64);
            return if a > b {
                1
            } else if a < b {
                -1
            } else {
                0
            };
        }
        if b > 0 {
            if self.sign <= 0 {
                return -1;
            }
        } else if b < 0 {
            if self.sign >= 0 {
                return 1;
            }
            b = -b;
        } else {
            return self.sign;
        }
        ucmp(self.num, (self.den as i128).wrapping_mul(b as i128) as u128) * self.sign
    }
}

#[derive(Clone, Copy, Default, Debug)]
struct PR128 {
    x: i128,
    y: i128,
    z: i128,
    den: i128,
}

#[derive(Clone, Debug)]
struct Vertex {
    next: u32,
    prev: u32,
    edges: u32,
    first_nearby_face: u32,
    last_nearby_face: u32,
    point128: PR128,
    point: P32,
    copy: i32,
}

impl Default for Vertex {
    fn default() -> Self {
        Vertex {
            next: NIL,
            prev: NIL,
            edges: NIL,
            first_nearby_face: NIL,
            last_nearby_face: NIL,
            point128: PR128::default(),
            point: P32::default(),
            copy: -1,
        }
    }
}

#[derive(Clone, Debug)]
struct Edge {
    next: u32,
    prev: u32,
    reverse: u32,
    target: u32,
    face: u32,
    copy: i32,
}

#[derive(Clone, Debug)]
struct Face {
    nearby_vertex: u32,
    next_with_same_nearby_vertex: u32,
    origin: P32,
    dir0: P32,
    dir1: P32,
}

#[derive(Clone, Copy)]
struct IHull {
    min_xy: u32,
    max_xy: u32,
    min_yx: u32,
    max_yx: u32,
}

impl IHull {
    fn empty() -> Self {
        IHull { min_xy: NIL, max_xy: NIL, min_yx: NIL, max_yx: NIL }
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Orientation {
    None,
    Clockwise,
    CounterClockwise,
}

struct Internal {
    scaling: V3,
    center: V3,
    v: Vec<Vertex>,
    e: Vec<Edge>,
    f: Vec<Face>,
    merge_stamp: i32,
    min_axis: usize,
    med_axis: usize,
    max_axis: usize,
    vertex_list: u32,
}

impl Internal {
    // ---- small accessors ----
    fn vsub(&self, a: u32, b: u32) -> P32 {
        self.v[a as usize].point.sub(&self.v[b as usize].point)
    }
    fn pt(&self, a: u32) -> P32 {
        self.v[a as usize].point
    }
    fn link(&mut self, e: u32, n: u32) {
        self.e[e as usize].next = n;
        self.e[n as usize].prev = e;
    }
    fn rev(&self, e: u32) -> u32 {
        self.e[e as usize].reverse
    }
    fn next(&self, e: u32) -> u32 {
        self.e[e as usize].next
    }
    fn prev(&self, e: u32) -> u32 {
        self.e[e as usize].prev
    }
    fn target(&self, e: u32) -> u32 {
        self.e[e as usize].target
    }

    fn vdot(&self, v: u32, b: &P64) -> Rational128 {
        let vx = &self.v[v as usize];
        if vx.point.index >= 0 {
            Rational128::from_i64(vx.point.dot64(b))
        } else {
            let p = &vx.point128;
            let n = p.x.wrapping_mul(b.x as i128).wrapping_add(p.y.wrapping_mul(b.y as i128)).wrapping_add(p.z.wrapping_mul(b.z as i128));
            Rational128::new(n, p.den)
        }
    }

    fn xvalue(&self, v: u32) -> f32 {
        let vx = &self.v[v as usize];
        if vx.point.index >= 0 {
            vx.point.x as f32
        } else {
            i128_to_scalar(vx.point128.x) / i128_to_scalar(vx.point128.den)
        }
    }
    fn yvalue(&self, v: u32) -> f32 {
        let vx = &self.v[v as usize];
        if vx.point.index >= 0 {
            vx.point.y as f32
        } else {
            i128_to_scalar(vx.point128.y) / i128_to_scalar(vx.point128.den)
        }
    }
    fn zvalue(&self, v: u32) -> f32 {
        let vx = &self.v[v as usize];
        if vx.point.index >= 0 {
            vx.point.z as f32
        } else {
            i128_to_scalar(vx.point128.z) / i128_to_scalar(vx.point128.den)
        }
    }

    fn receive_nearby_faces(&mut self, dst: u32, src: u32) {
        let src_first = self.v[src as usize].first_nearby_face;
        let src_last = self.v[src as usize].last_nearby_face;
        let dst_last = self.v[dst as usize].last_nearby_face;
        if dst_last != NIL {
            self.f[dst_last as usize].next_with_same_nearby_vertex = src_first;
        } else {
            self.v[dst as usize].first_nearby_face = src_first;
        }
        if src_last != NIL {
            self.v[dst as usize].last_nearby_face = src_last;
        }
        let mut f = src_first;
        while f != NIL {
            self.f[f as usize].nearby_vertex = dst;
            f = self.f[f as usize].next_with_same_nearby_vertex;
        }
        self.v[src as usize].first_nearby_face = NIL;
        self.v[src as usize].last_nearby_face = NIL;
    }

    fn new_face(&mut self, a: u32, b: u32, c: u32) -> u32 {
        let id = self.f.len() as u32;
        let origin = self.pt(a);
        let dir0 = self.vsub(b, a);
        let dir1 = self.vsub(c, a);
        self.f.push(Face { nearby_vertex: a, next_with_same_nearby_vertex: NIL, origin, dir0, dir1 });
        let last = self.v[a as usize].last_nearby_face;
        if last != NIL {
            self.f[last as usize].next_with_same_nearby_vertex = id;
        } else {
            self.v[a as usize].first_nearby_face = id;
        }
        self.v[a as usize].last_nearby_face = id;
        id
    }

    fn face_normal(&self, f: u32) -> P64 {
        let f = &self.f[f as usize];
        f.dir0.cross(&f.dir1)
    }

    fn new_edge_pair(&mut self, from: u32, to: u32) -> u32 {
        let e = self.e.len() as u32;
        let r = e + 1;
        let stamp = self.merge_stamp;
        self.e.push(Edge { next: NIL, prev: NIL, reverse: r, target: to, face: NIL, copy: stamp });
        self.e.push(Edge { next: NIL, prev: NIL, reverse: e, target: from, face: NIL, copy: stamp });
        e
    }

    fn remove_edge_pair(&mut self, edge: u32) {
        let n = self.next(edge);
        let r = self.rev(edge);
        if n != edge {
            let p = self.prev(edge);
            self.e[n as usize].prev = p;
            self.e[p as usize].next = n;
            let t = self.target(r);
            self.v[t as usize].edges = n;
        } else {
            let t = self.target(r);
            self.v[t as usize].edges = NIL;
        }
        let n = self.next(r);
        if n != r {
            let p = self.prev(r);
            self.e[n as usize].prev = p;
            self.e[p as usize].next = n;
            let t = self.target(edge);
            self.v[t as usize].edges = n;
        } else {
            let t = self.target(edge);
            self.v[t as usize].edges = NIL;
        }
    }

    // ---- divide and conquer ----

    fn merge_projection(&mut self, h0: &mut IHull, h1: &mut IHull, c0: &mut u32, c1: &mut u32) -> bool {
        let mut v0 = h0.max_yx;
        let mut v1 = h1.min_yx;
        if self.pt(v0).x == self.pt(v1).x && self.pt(v0).y == self.pt(v1).y {
            let v1p = self.v[v1 as usize].prev;
            if v1p == v1 {
                *c0 = v0;
                let ed = self.v[v1 as usize].edges;
                if ed != NIL {
                    v1 = self.target(ed);
                }
                *c1 = v1;
                return false;
            }
            let v1n = self.v[v1 as usize].next;
            self.v[v1p as usize].next = v1n;
            self.v[v1n as usize].prev = v1p;
            let (pn, pp) = (self.pt(v1n), self.pt(v1p));
            if v1 == h1.min_xy {
                h1.min_xy = if pn.x < pp.x || (pn.x == pp.x && pn.y < pp.y) { v1n } else { v1p };
            }
            if v1 == h1.max_xy {
                h1.max_xy = if pn.x > pp.x || (pn.x == pp.x && pn.y > pp.y) { v1n } else { v1p };
            }
        }
        v0 = h0.max_xy;
        v1 = h1.max_xy;
        let mut v00 = NIL;
        let mut v10 = NIL;
        let mut sign: i32 = 1;
        for side in 0..=1 {
            let mut dx = (self.pt(v1).x - self.pt(v0).x) * sign;
            if dx > 0 {
                loop {
                    let dy = self.pt(v1).y - self.pt(v0).y;
                    let w0 = if side != 0 { self.v[v0 as usize].next } else { self.v[v0 as usize].prev };
                    if w0 != v0 {
                        let dx0 = (self.pt(w0).x - self.pt(v0).x) * sign;
                        let dy0 = self.pt(w0).y - self.pt(v0).y;
                        if dy0 <= 0 && (dx0 == 0 || (dx0 < 0 && dy0 * dx <= dy * dx0)) {
                            v0 = w0;
                            dx = (self.pt(v1).x - self.pt(v0).x) * sign;
                            continue;
                        }
                    }
                    let w1 = if side != 0 { self.v[v1 as usize].next } else { self.v[v1 as usize].prev };
                    if w1 != v1 {
                        let dx1 = (self.pt(w1).x - self.pt(v1).x) * sign;
                        let dy1 = self.pt(w1).y - self.pt(v1).y;
                        let dxn = (self.pt(w1).x - self.pt(v0).x) * sign;
                        if dxn > 0 && dy1 < 0 && (dx1 == 0 || (dx1 < 0 && dy1 * dx < dy * dx1)) {
                            v1 = w1;
                            dx = dxn;
                            continue;
                        }
                    }
                    break;
                }
            } else if dx < 0 {
                loop {
                    let dy = self.pt(v1).y - self.pt(v0).y;
                    let w1 = if side != 0 { self.v[v1 as usize].prev } else { self.v[v1 as usize].next };
                    if w1 != v1 {
                        let dx1 = (self.pt(w1).x - self.pt(v1).x) * sign;
                        let dy1 = self.pt(w1).y - self.pt(v1).y;
                        if dy1 >= 0 && (dx1 == 0 || (dx1 < 0 && dy1 * dx <= dy * dx1)) {
                            v1 = w1;
                            dx = (self.pt(v1).x - self.pt(v0).x) * sign;
                            continue;
                        }
                    }
                    let w0 = if side != 0 { self.v[v0 as usize].prev } else { self.v[v0 as usize].next };
                    if w0 != v0 {
                        let dx0 = (self.pt(w0).x - self.pt(v0).x) * sign;
                        let dy0 = self.pt(w0).y - self.pt(v0).y;
                        let dxn = (self.pt(v1).x - self.pt(w0).x) * sign;
                        if dxn < 0 && dy0 > 0 && (dx0 == 0 || (dx0 < 0 && dy0 * dx < dy * dx0)) {
                            v0 = w0;
                            dx = dxn;
                            continue;
                        }
                    }
                    break;
                }
            } else {
                let x = self.pt(v0).x;
                let mut y0 = self.pt(v0).y;
                let mut w0 = v0;
                loop {
                    let t = if side != 0 { self.v[w0 as usize].next } else { self.v[w0 as usize].prev };
                    if t != v0 && self.pt(t).x == x && self.pt(t).y <= y0 {
                        w0 = t;
                        y0 = self.pt(t).y;
                    } else {
                        break;
                    }
                }
                v0 = w0;
                let mut y1 = self.pt(v1).y;
                let mut w1 = v1;
                loop {
                    let t = if side != 0 { self.v[w1 as usize].prev } else { self.v[w1 as usize].next };
                    if t != v1 && self.pt(t).x == x && self.pt(t).y >= y1 {
                        w1 = t;
                        y1 = self.pt(t).y;
                    } else {
                        break;
                    }
                }
                v1 = w1;
            }
            if side == 0 {
                v00 = v0;
                v10 = v1;
                v0 = h0.min_xy;
                v1 = h1.min_xy;
                sign = -1;
            }
        }
        self.v[v0 as usize].prev = v1;
        self.v[v1 as usize].next = v0;
        self.v[v00 as usize].next = v10;
        self.v[v10 as usize].prev = v00;
        if self.pt(h1.min_xy).x < self.pt(h0.min_xy).x {
            h0.min_xy = h1.min_xy;
        }
        if self.pt(h1.max_xy).x >= self.pt(h0.max_xy).x {
            h0.max_xy = h1.max_xy;
        }
        h0.max_yx = h1.max_yx;
        *c0 = v00;
        *c1 = v10;
        true
    }

    fn compute_internal(&mut self, order: &[u32], start: usize, end: usize, result: &mut IHull) {
        let n = end - start;
        match n {
            0 => {
                *result = IHull::empty();
                return;
            }
            2 => {
                let mut v = order[start];
                let mut w = order[start + 1];
                if !self.pt(v).same(&self.pt(w)) {
                    let dx = self.pt(v).x - self.pt(w).x;
                    let dy = self.pt(v).y - self.pt(w).y;
                    if dx == 0 && dy == 0 {
                        if self.pt(v).z > self.pt(w).z {
                            std::mem::swap(&mut v, &mut w);
                        }
                        self.v[v as usize].next = v;
                        self.v[v as usize].prev = v;
                        *result = IHull { min_xy: v, max_xy: v, min_yx: v, max_yx: v };
                    } else {
                        self.v[v as usize].next = w;
                        self.v[v as usize].prev = w;
                        self.v[w as usize].next = v;
                        self.v[w as usize].prev = v;
                        if dx < 0 || (dx == 0 && dy < 0) {
                            result.min_xy = v;
                            result.max_xy = w;
                        } else {
                            result.min_xy = w;
                            result.max_xy = v;
                        }
                        if dy < 0 || (dy == 0 && dx < 0) {
                            result.min_yx = v;
                            result.max_yx = w;
                        } else {
                            result.min_yx = w;
                            result.max_yx = v;
                        }
                    }
                    let e = self.new_edge_pair(v, w);
                    self.link(e, e);
                    self.v[v as usize].edges = e;
                    let r = self.rev(e);
                    self.link(r, r);
                    self.v[w as usize].edges = r;
                    return;
                }
                let v = order[start];
                self.v[v as usize].edges = NIL;
                self.v[v as usize].next = v;
                self.v[v as usize].prev = v;
                *result = IHull { min_xy: v, max_xy: v, min_yx: v, max_yx: v };
                return;
            }
            1 => {
                let v = order[start];
                self.v[v as usize].edges = NIL;
                self.v[v as usize].next = v;
                self.v[v as usize].prev = v;
                *result = IHull { min_xy: v, max_xy: v, min_yx: v, max_yx: v };
                return;
            }
            _ => {}
        }
        let split0 = start + n / 2;
        let p = self.pt(order[split0 - 1]);
        let mut split1 = split0;
        while split1 < end && self.pt(order[split1]).same(&p) {
            split1 += 1;
        }
        self.compute_internal(order, start, split0, result);
        let mut hull1 = IHull::empty();
        self.compute_internal(order, split1, end, &mut hull1);
        self.merge(result, &mut hull1);
    }

    fn get_orientation(&self, prev: u32, next: u32, s: &P32, t: &P32) -> Orientation {
        if self.next(prev) == next {
            if self.prev(prev) == next {
                let n = t.cross(s);
                let nr = self.target(self.rev(next));
                let m = self.vsub(self.target(prev), nr).cross(&self.vsub(self.target(next), nr));
                let dot = n.dot(&m);
                return if dot > 0 { Orientation::CounterClockwise } else { Orientation::Clockwise };
            }
            Orientation::CounterClockwise
        } else if self.prev(prev) == next {
            Orientation::Clockwise
        } else {
            Orientation::None
        }
    }

    fn find_max_angle(&self, ccw: bool, start: u32, s: &P32, rxs: &P64, sxrxs: &P64, min_cot: &mut Rational64) -> u32 {
        let mut min_edge = NIL;
        let first = self.v[start as usize].edges;
        let mut e = first;
        if e != NIL {
            loop {
                if self.e[e as usize].copy > self.merge_stamp {
                    let t = self.vsub(self.target(e), start);
                    let cot = Rational64::new(t.dot64(sxrxs), t.dot64(rxs));
                    if !cot.is_nan() {
                        if min_edge == NIL {
                            *min_cot = cot;
                            min_edge = e;
                        } else {
                            let cmp = cot.compare(min_cot);
                            if cmp < 0 {
                                *min_cot = cot;
                                min_edge = e;
                            } else if cmp == 0 && ccw == (self.get_orientation(min_edge, e, s, &t) == Orientation::CounterClockwise) {
                                min_edge = e;
                            }
                        }
                    }
                }
                e = self.next(e);
                if e == first {
                    break;
                }
            }
        }
        min_edge
    }

    #[allow(clippy::too_many_arguments)]
    fn find_edge_for_coplanar_faces(&self, c0: u32, c1: u32, e0: &mut u32, e1: &mut u32, stop0: u32, stop1: u32) {
        let start0 = *e0;
        let start1 = *e1;
        let mut et0 = if start0 != NIL { self.pt(self.target(start0)) } else { self.pt(c0) };
        let mut et1 = if start1 != NIL { self.pt(self.target(start1)) } else { self.pt(c1) };
        let s = self.vsub(c1, c0);
        let st = if start0 != NIL { start0 } else { start1 };
        let normal = self.pt(self.target(st)).sub(&self.pt(c0)).cross(&s);
        let dist = self.pt(c0).dot64(&normal);
        let perp = s.cross64(&normal);
        let mut max_dot0 = et0.dot64(&perp);
        if *e0 != NIL {
            while self.target(*e0) != stop0 {
                let e = self.prev(self.rev(*e0));
                if self.pt(self.target(e)).dot64(&normal) < dist {
                    break;
                }
                if self.e[e as usize].copy == self.merge_stamp {
                    break;
                }
                let dot = self.pt(self.target(e)).dot64(&perp);
                if dot <= max_dot0 {
                    break;
                }
                max_dot0 = dot;
                *e0 = e;
                et0 = self.pt(self.target(e));
            }
        }
        let mut max_dot1 = et1.dot64(&perp);
        if *e1 != NIL {
            while self.target(*e1) != stop1 {
                let e = self.next(self.rev(*e1));
                if self.pt(self.target(e)).dot64(&normal) < dist {
                    break;
                }
                if self.e[e as usize].copy == self.merge_stamp {
                    break;
                }
                let dot = self.pt(self.target(e)).dot64(&perp);
                if dot <= max_dot1 {
                    break;
                }
                max_dot1 = dot;
                *e1 = e;
                et1 = self.pt(self.target(e));
            }
        }
        let mut dx = max_dot1.wrapping_sub(max_dot0);
        if dx > 0 {
            loop {
                let dy = et1.sub(&et0).dot(&s);
                if *e0 != NIL && self.target(*e0) != stop0 {
                    let f0 = self.rev(self.next(*e0));
                    if self.e[f0 as usize].copy > self.merge_stamp {
                        let d = self.pt(self.target(f0)).sub(&et0);
                        let dx0 = d.dot64(&perp);
                        let dy0 = d.dot(&s);
                        let ok = if dx0 == 0 { dy0 < 0 } else { dx0 < 0 && Rational64::new(dy0, dx0).compare(&Rational64::new(dy, dx)) >= 0 };
                        if ok {
                            et0 = self.pt(self.target(f0));
                            dx = et1.sub(&et0).dot64(&perp);
                            *e0 = if *e0 == start0 { NIL } else { f0 };
                            continue;
                        }
                    }
                }
                if *e1 != NIL && self.target(*e1) != stop1 {
                    let f1 = self.next(self.rev(*e1));
                    if self.e[f1 as usize].copy > self.merge_stamp {
                        let d1 = self.pt(self.target(f1)).sub(&et1);
                        if d1.dot64(&normal) == 0 {
                            let dx1 = d1.dot64(&perp);
                            let dy1 = d1.dot(&s);
                            let dxn = self.pt(self.target(f1)).sub(&et0).dot64(&perp);
                            let ok = dxn > 0
                                && if dx1 == 0 { dy1 < 0 } else { dx1 < 0 && Rational64::new(dy1, dx1).compare(&Rational64::new(dy, dx)) > 0 };
                            if ok {
                                *e1 = f1;
                                et1 = self.pt(self.target(*e1));
                                dx = dxn;
                                continue;
                            }
                        }
                    }
                }
                break;
            }
        } else if dx < 0 {
            loop {
                let dy = et1.sub(&et0).dot(&s);
                if *e1 != NIL && self.target(*e1) != stop1 {
                    let f1 = self.rev(self.prev(*e1));
                    if self.e[f1 as usize].copy > self.merge_stamp {
                        let d = self.pt(self.target(f1)).sub(&et1);
                        let dx1 = d.dot64(&perp);
                        let dy1 = d.dot(&s);
                        let ok = if dx1 == 0 { dy1 > 0 } else { dx1 < 0 && Rational64::new(dy1, dx1).compare(&Rational64::new(dy, dx)) <= 0 };
                        if ok {
                            et1 = self.pt(self.target(f1));
                            dx = et1.sub(&et0).dot64(&perp);
                            *e1 = if *e1 == start1 { NIL } else { f1 };
                            continue;
                        }
                    }
                }
                if *e0 != NIL && self.target(*e0) != stop0 {
                    let f0 = self.prev(self.rev(*e0));
                    if self.e[f0 as usize].copy > self.merge_stamp {
                        let d0 = self.pt(self.target(f0)).sub(&et0);
                        if d0.dot64(&normal) == 0 {
                            let dx0 = d0.dot64(&perp);
                            let dy0 = d0.dot(&s);
                            let dxn = et1.sub(&self.pt(self.target(f0))).dot64(&perp);
                            let ok = dxn < 0
                                && if dx0 == 0 { dy0 > 0 } else { dx0 < 0 && Rational64::new(dy0, dx0).compare(&Rational64::new(dy, dx)) < 0 };
                            if ok {
                                *e0 = f0;
                                et0 = self.pt(self.target(*e0));
                                dx = dxn;
                                continue;
                            }
                        }
                    }
                }
                break;
            }
        }
    }

    fn merge(&mut self, h0: &mut IHull, h1: &mut IHull) {
        if h1.max_xy == NIL {
            return;
        }
        if h0.max_xy == NIL {
            *h0 = *h1;
            return;
        }
        self.merge_stamp -= 1;
        let mut c0 = NIL;
        let mut to_prev0 = NIL;
        let mut first_new0 = NIL;
        let mut pending_head0 = NIL;
        let mut pending_tail0 = NIL;
        let mut c1 = NIL;
        let mut to_prev1 = NIL;
        let mut first_new1 = NIL;
        let mut pending_head1 = NIL;
        let mut pending_tail1 = NIL;
        let mut prev_point;
        if self.merge_projection(h0, h1, &mut c0, &mut c1) {
            let s = self.vsub(c1, c0);
            let down = P32::new(0, 0, -1);
            let normal = down.cross(&s);
            let t = s.cross64(&normal);
            let mut start0 = NIL;
            let first = self.v[c0 as usize].edges;
            let mut e = first;
            if e != NIL {
                loop {
                    let d = self.vsub(self.target(e), c0);
                    let dot = d.dot64(&normal);
                    if dot == 0 && d.dot64(&t) > 0 && (start0 == NIL || self.get_orientation(start0, e, &s, &down) == Orientation::Clockwise) {
                        start0 = e;
                    }
                    e = self.next(e);
                    if e == first {
                        break;
                    }
                }
            }
            let mut start1 = NIL;
            let first = self.v[c1 as usize].edges;
            let mut e = first;
            if e != NIL {
                loop {
                    let d = self.vsub(self.target(e), c1);
                    let dot = d.dot64(&normal);
                    if dot == 0
                        && d.dot64(&t) > 0
                        && (start1 == NIL || self.get_orientation(start1, e, &s, &down) == Orientation::CounterClockwise)
                    {
                        start1 = e;
                    }
                    e = self.next(e);
                    if e == first {
                        break;
                    }
                }
            }
            if start0 != NIL || start1 != NIL {
                self.find_edge_for_coplanar_faces(c0, c1, &mut start0, &mut start1, NIL, NIL);
                if start0 != NIL {
                    c0 = self.target(start0);
                }
                if start1 != NIL {
                    c1 = self.target(start1);
                }
            }
            prev_point = self.pt(c1);
            prev_point.z += 1;
        } else {
            prev_point = self.pt(c1);
            prev_point.x += 1;
        }
        let first0 = c0;
        let first1 = c1;
        let mut first_run = true;
        loop {
            let s = self.vsub(c1, c0);
            let r = prev_point.sub(&self.pt(c0));
            let rxs = r.cross(&s);
            let sxrxs = s.cross64(&rxs);
            let mut min_cot0 = Rational64::new(0, 0);
            let min0 = self.find_max_angle(false, c0, &s, &rxs, &sxrxs, &mut min_cot0);
            let mut min_cot1 = Rational64::new(0, 0);
            let min1 = self.find_max_angle(true, c1, &s, &rxs, &sxrxs, &mut min_cot1);
            if min0 == NIL && min1 == NIL {
                let e = self.new_edge_pair(c0, c1);
                self.link(e, e);
                self.v[c0 as usize].edges = e;
                let r = self.rev(e);
                self.link(r, r);
                self.v[c1 as usize].edges = r;
                return;
            }
            let cmp = if min0 == NIL {
                1
            } else if min1 == NIL {
                -1
            } else {
                min_cot0.compare(&min_cot1)
            };
            if first_run || (if cmp >= 0 { !min_cot1.is_negative_infinity() } else { !min_cot0.is_negative_infinity() }) {
                let e = self.new_edge_pair(c0, c1);
                if pending_tail0 != NIL {
                    self.e[pending_tail0 as usize].prev = e;
                } else {
                    pending_head0 = e;
                }
                self.e[e as usize].next = pending_tail0;
                pending_tail0 = e;
                let e = self.rev(e);
                if pending_tail1 != NIL {
                    self.e[pending_tail1 as usize].next = e;
                } else {
                    pending_head1 = e;
                }
                self.e[e as usize].prev = pending_tail1;
                pending_tail1 = e;
            }
            let mut e0 = min0;
            let mut e1 = min1;
            if cmp == 0 {
                self.find_edge_for_coplanar_faces(c0, c1, &mut e0, &mut e1, NIL, NIL);
            }
            if cmp >= 0 && e1 != NIL {
                if to_prev1 != NIL {
                    let mut e = self.next(to_prev1);
                    while e != min1 {
                        let n = self.next(e);
                        self.remove_edge_pair(e);
                        e = n;
                    }
                }
                if pending_tail1 != NIL {
                    if to_prev1 != NIL {
                        self.link(to_prev1, pending_head1);
                    } else {
                        let p = self.prev(min1);
                        self.link(p, pending_head1);
                        first_new1 = pending_head1;
                    }
                    self.link(pending_tail1, min1);
                    pending_head1 = NIL;
                    pending_tail1 = NIL;
                } else if to_prev1 == NIL {
                    first_new1 = min1;
                }
                prev_point = self.pt(c1);
                c1 = self.target(e1);
                to_prev1 = self.rev(e1);
            }
            if cmp <= 0 && e0 != NIL {
                if to_prev0 != NIL {
                    let mut e = self.prev(to_prev0);
                    while e != min0 {
                        let n = self.prev(e);
                        self.remove_edge_pair(e);
                        e = n;
                    }
                }
                if pending_tail0 != NIL {
                    if to_prev0 != NIL {
                        self.link(pending_head0, to_prev0);
                    } else {
                        let n = self.next(min0);
                        self.link(pending_head0, n);
                        first_new0 = pending_head0;
                    }
                    self.link(min0, pending_tail0);
                    pending_head0 = NIL;
                    pending_tail0 = NIL;
                } else if to_prev0 == NIL {
                    first_new0 = min0;
                }
                prev_point = self.pt(c0);
                c0 = self.target(e0);
                to_prev0 = self.rev(e0);
            }
            if c0 == first0 && c1 == first1 {
                if to_prev0 == NIL {
                    self.link(pending_head0, pending_tail0);
                    self.v[c0 as usize].edges = pending_tail0;
                } else {
                    let mut e = self.prev(to_prev0);
                    while e != first_new0 {
                        let n = self.prev(e);
                        self.remove_edge_pair(e);
                        e = n;
                    }
                    if pending_tail0 != NIL {
                        self.link(pending_head0, to_prev0);
                        self.link(first_new0, pending_tail0);
                    }
                }
                if to_prev1 == NIL {
                    self.link(pending_tail1, pending_head1);
                    self.v[c1 as usize].edges = pending_tail1;
                } else {
                    let mut e = self.next(to_prev1);
                    while e != first_new1 {
                        let n = self.next(e);
                        self.remove_edge_pair(e);
                        e = n;
                    }
                    if pending_tail1 != NIL {
                        self.link(to_prev1, pending_head1);
                        self.link(pending_tail1, first_new1);
                    }
                }
                return;
            }
            first_run = false;
        }
    }

    fn compute(points_in: &[V3]) -> Internal {
        let mut mn = [1e30f32; 3];
        let mut mx = [-1e30f32; 3];
        for &p in points_in {
            mn = vmin(mn, p);
            mx = vmax(mx, p);
        }
        let mut s = sub(mx, mn);
        let max_axis = max_axis(s);
        let mut min_axis = min_axis(s);
        if min_axis == max_axis {
            min_axis = (max_axis + 1) % 3;
        }
        let med_axis = 3 - max_axis - min_axis;
        s = scale(s, 1.0 / 10216.0);
        if (med_axis + 1) % 3 != max_axis {
            s = scale(s, -1.0);
        }
        let scaling = s;
        for c in &mut s {
            if *c != 0.0 {
                *c = 1.0 / *c;
            }
        }
        let center = scale(add(mn, mx), 0.5);
        let mut points: Vec<P32> = points_in
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                let p = mul(sub(p, center), s);
                P32 { x: p[med_axis] as i32, y: p[max_axis] as i32, z: p[min_axis] as i32, index: i as i32 }
            })
            .collect();
        let cmp = |p: &P32, q: &P32| p.y < q.y || (p.y == q.y && (p.x < q.x || (p.x == q.x && p.z < q.z)));
        if points.len() > 1 {
            let hi = points.len() - 1;
            bullet_quick_sort(&mut points, &cmp, 0, hi as isize);
        }
        let mut h = Internal {
            scaling,
            center,
            v: Vec::with_capacity(points.len() * 2),
            e: Vec::with_capacity(points.len() * 6),
            f: Vec::new(),
            merge_stamp: -3,
            min_axis,
            med_axis,
            max_axis,
            vertex_list: NIL,
        };
        for p in &points {
            h.v.push(Vertex { point: *p, ..Vertex::default() });
        }
        let order: Vec<u32> = (0..points.len() as u32).collect();
        let mut hull = IHull::empty();
        h.compute_internal(&order, 0, order.len(), &mut hull);
        h.vertex_list = hull.min_xy;
        h
    }

    fn to_bt_vector(&self, v: &P32) -> V3 {
        let mut p = [0.0f32; 3];
        p[self.med_axis] = v.x as f32;
        p[self.max_axis] = v.y as f32;
        p[self.min_axis] = v.z as f32;
        mul(p, self.scaling)
    }

    fn get_bt_normal(&self, f: u32) -> V3 {
        let f = &self.f[f as usize];
        normalize(cross(self.to_bt_vector(&f.dir0), self.to_bt_vector(&f.dir1)))
    }

    fn get_coordinates(&self, v: u32) -> V3 {
        let mut p = [0.0f32; 3];
        p[self.med_axis] = self.xvalue(v);
        p[self.max_axis] = self.yvalue(v);
        p[self.min_axis] = self.zvalue(v);
        add(mul(p, self.scaling), self.center)
    }

    fn shrink(&mut self, mut amount: f32, clamp_amount: f32) -> f32 {
        if self.vertex_list == NIL {
            return 0.0;
        }
        self.merge_stamp -= 1;
        let stamp = self.merge_stamp;
        let mut stack: Vec<u32> = Vec::new();
        let vl = self.vertex_list;
        self.v[vl as usize].copy = stamp;
        stack.push(vl);
        let mut faces: Vec<u32> = Vec::new();
        let reference = self.pt(vl);
        let mut cx: i128 = 0;
        let mut cy: i128 = 0;
        let mut cz: i128 = 0;
        let mut volume: i128 = 0;
        while let Some(v) = stack.pop() {
            let first = self.v[v as usize].edges;
            let mut e = first;
            if e != NIL {
                loop {
                    let t = self.target(e);
                    if self.v[t as usize].copy != stamp {
                        self.v[t as usize].copy = stamp;
                        stack.push(t);
                    }
                    if self.e[e as usize].copy != stamp {
                        let b = self.target(self.prev(self.rev(e)));
                        let face = self.new_face(t, b, v);
                        faces.push(face);
                        let mut f = e;
                        let mut a = NIL;
                        let mut bb = NIL;
                        loop {
                            if a != NIL && bb != NIL {
                                let vol = self.pt(v).sub(&reference).dot64(&self.pt(a).sub(&reference).cross(&self.pt(bb).sub(&reference)));
                                let c = self.pt(v).add(&self.pt(a)).add(&self.pt(bb)).add(&reference);
                                cx = cx.wrapping_add((vol as i128).wrapping_mul(c.x as i128));
                                cy = cy.wrapping_add((vol as i128).wrapping_mul(c.y as i128));
                                cz = cz.wrapping_add((vol as i128).wrapping_mul(c.z as i128));
                                volume = volume.wrapping_add(vol as i128);
                            }
                            self.e[f as usize].copy = stamp;
                            self.e[f as usize].face = face;
                            a = bb;
                            bb = self.target(f);
                            f = self.prev(self.rev(f));
                            if f == e {
                                break;
                            }
                        }
                    }
                    e = self.next(e);
                    if e == first {
                        break;
                    }
                }
            }
        }
        if i128_sign(volume) <= 0 {
            return 0.0;
        }
        let mut hc = [0.0f32; 3];
        hc[self.med_axis] = i128_to_scalar(cx);
        hc[self.max_axis] = i128_to_scalar(cy);
        hc[self.min_axis] = i128_to_scalar(cz);
        hc = scale(hc, 1.0 / (4.0 * i128_to_scalar(volume)));
        hc = mul(hc, self.scaling);
        let face_count = faces.len();
        if clamp_amount > 0.0 {
            let mut min_dist = f32::INFINITY;
            for &f in &faces {
                let normal = self.get_bt_normal(f);
                let dist = dot(normal, sub(self.to_bt_vector(&self.f[f as usize].origin), hc));
                if dist < min_dist {
                    min_dist = dist;
                }
            }
            if min_dist <= 0.0 {
                return 0.0;
            }
            let c = min_dist * clamp_amount;
            amount = if amount < c { amount } else { c };
        }
        let mut seed: u32 = 243703;
        for i in 0..face_count {
            faces.swap(i, seed as usize % face_count);
            seed = 1664525u32.wrapping_mul(seed).wrapping_add(1013904223);
        }
        for i in 0..face_count {
            if !self.shift_face(faces[i], amount) {
                return -amount;
            }
        }
        amount
    }

    fn shift_face(&mut self, face: u32, amount: f32) -> bool {
        let mut stack: Vec<u32> = Vec::new();
        let mut orig_shift = scale(self.get_bt_normal(face), -amount);
        for k in 0..3 {
            if self.scaling[k] != 0.0 {
                orig_shift[k] /= self.scaling[k];
            }
        }
        let shift = P32::new(orig_shift[self.med_axis] as i32, orig_shift[self.max_axis] as i32, orig_shift[self.min_axis] as i32);
        if shift.is_zero() {
            return true;
        }
        let normal = self.face_normal(face);
        let origin = self.f[face as usize].origin;
        let orig_dot = origin.dot64(&normal);
        let shifted_origin = origin.add(&shift);
        let shifted_dot = shifted_origin.dot64(&normal);
        if shifted_dot >= orig_dot {
            return false;
        }
        let mut intersection = NIL;
        let nearby = self.f[face as usize].nearby_vertex;
        let mut start_edge = self.v[nearby as usize].edges;
        let mut opt_dot = self.vdot(nearby, &normal);
        let mut cmp = opt_dot.compare_i64(shifted_dot);
        if cmp >= 0 {
            let mut e = start_edge;
            loop {
                let d = self.vdot(self.target(e), &normal);
                if d.compare(&opt_dot) < 0 {
                    let c = d.compare_i64(shifted_dot);
                    opt_dot = d;
                    e = self.rev(e);
                    start_edge = e;
                    if c < 0 {
                        intersection = e;
                        break;
                    }
                    cmp = c;
                }
                e = self.prev(e);
                if e == start_edge {
                    break;
                }
            }
            if intersection == NIL {
                return false;
            }
        } else {
            let mut e = start_edge;
            loop {
                let d = self.vdot(self.target(e), &normal);
                if d.compare(&opt_dot) > 0 {
                    cmp = d.compare_i64(shifted_dot);
                    if cmp >= 0 {
                        intersection = e;
                        break;
                    }
                    opt_dot = d;
                    e = self.rev(e);
                    start_edge = e;
                }
                e = self.prev(e);
                if e == start_edge {
                    break;
                }
            }
            if intersection == NIL {
                return true;
            }
        }
        if cmp == 0 {
            let mut e = self.next(self.rev(intersection));
            while self.vdot(self.target(e), &normal).compare_i64(shifted_dot) <= 0 {
                e = self.next(e);
                if e == self.rev(intersection) {
                    return true;
                }
            }
        }
        let mut first_intersection = NIL;
        let mut face_edge = NIL;
        let mut first_face_edge = NIL;
        loop {
            if cmp == 0 {
                let mut e = self.next(self.rev(intersection));
                let start = e;
                loop {
                    if self.vdot(self.target(e), &normal).compare_i64(shifted_dot) >= 0 {
                        break;
                    }
                    intersection = self.rev(e);
                    e = self.next(e);
                    if e == start {
                        return true;
                    }
                }
            }
            if first_intersection == NIL {
                first_intersection = intersection;
            } else if intersection == first_intersection {
                break;
            }
            let prev_cmp = cmp;
            let prev_intersection = intersection;
            let prev_face_edge = face_edge;
            let mut e = self.rev(intersection);
            loop {
                e = self.prev(self.rev(e));
                cmp = self.vdot(self.target(e), &normal).compare_i64(shifted_dot);
                if cmp >= 0 {
                    intersection = e;
                    break;
                }
            }
            if cmp > 0 {
                let removed = self.target(intersection);
                let e = self.rev(intersection);
                if self.prev(e) == e {
                    self.v[removed as usize].edges = NIL;
                } else {
                    let p = self.prev(e);
                    let n = self.next(e);
                    self.v[removed as usize].edges = p;
                    self.link(p, n);
                    self.link(e, e);
                }
                let fi = self.e[intersection as usize].face;
                let fr = self.e[self.rev(intersection) as usize].face;
                let n0 = self.face_normal(fi);
                let n1 = self.face_normal(fr);
                let fd = self.f[face as usize].clone();
                let m00 = fd.dir0.dot64(&n0);
                let m01 = fd.dir1.dot64(&n0);
                let m10 = fd.dir0.dot64(&n1);
                let m11 = fd.dir1.dot64(&n1);
                let r0 = self.f[fi as usize].origin.sub(&shifted_origin).dot64(&n0);
                let r1 = self.f[fr as usize].origin.sub(&shifted_origin).dot64(&n1);
                let mul = |a: i64, b: i64| (a as i128).wrapping_mul(b as i128);
                let det = mul(m00, m11).wrapping_sub(mul(m01, m10));
                let comp = |d0: i32, d1: i32, so: i32| {
                    let d0 = d0 as i64;
                    let d1 = d1 as i64;
                    mul(d0.wrapping_mul(r0), m11)
                        .wrapping_sub(mul(d0.wrapping_mul(r1), m01))
                        .wrapping_add(mul(d1.wrapping_mul(r1), m00))
                        .wrapping_sub(mul(d1.wrapping_mul(r0), m10))
                        .wrapping_add(det.wrapping_mul(so as i128))
                };
                let p128 = PR128 {
                    x: comp(fd.dir0.x, fd.dir1.x, shifted_origin.x),
                    y: comp(fd.dir0.y, fd.dir1.y, shifted_origin.y),
                    z: comp(fd.dir0.z, fd.dir1.z, shifted_origin.z),
                    den: det,
                };
                let v = self.v.len() as u32;
                let dd = i128_to_scalar(p128.den);
                let point = P32 {
                    x: (i128_to_scalar(p128.x) / dd) as i32,
                    y: (i128_to_scalar(p128.y) / dd) as i32,
                    z: (i128_to_scalar(p128.z) / dd) as i32,
                    index: -1,
                };
                self.v.push(Vertex { point128: p128, point, copy: -1, edges: e, ..Vertex::default() });
                self.e[intersection as usize].target = v;
                stack.push(v);
                stack.push(removed);
                stack.push(NIL);
            }
            if cmp != 0 || prev_cmp != 0 || self.target(self.next(self.rev(prev_intersection))) != self.target(intersection) {
                face_edge = self.new_edge_pair(self.target(prev_intersection), self.target(intersection));
                if prev_cmp == 0 {
                    let n = self.next(self.rev(prev_intersection));
                    self.link(face_edge, n);
                }
                if prev_cmp == 0 || prev_face_edge != NIL {
                    let r = self.rev(prev_intersection);
                    self.link(r, face_edge);
                }
                if cmp == 0 {
                    let p = self.prev(self.rev(intersection));
                    let fr = self.rev(face_edge);
                    self.link(p, fr);
                }
                let fr = self.rev(face_edge);
                let ir = self.rev(intersection);
                self.link(fr, ir);
            } else {
                face_edge = self.next(self.rev(prev_intersection));
            }
            if prev_face_edge != NIL {
                if prev_cmp > 0 {
                    let r = self.rev(prev_face_edge);
                    self.link(face_edge, r);
                } else if face_edge != self.rev(prev_face_edge) {
                    stack.push(self.target(prev_face_edge));
                    while self.next(face_edge) != self.rev(prev_face_edge) {
                        let n = self.next(face_edge);
                        let removed = self.target(n);
                        self.remove_edge_pair(n);
                        stack.push(removed);
                    }
                    stack.push(NIL);
                }
            }
            self.e[face_edge as usize].face = face;
            let fr = self.rev(face_edge);
            self.e[fr as usize].face = self.e[intersection as usize].face;
            if first_face_edge == NIL {
                first_face_edge = face_edge;
            }
        }
        if cmp > 0 {
            let ffr = self.rev(first_face_edge);
            self.e[ffr as usize].target = self.target(face_edge);
            let fir = self.rev(first_intersection);
            self.link(fir, first_face_edge);
            let fer = self.rev(face_edge);
            self.link(first_face_edge, fer);
        } else if first_face_edge != self.rev(face_edge) {
            stack.push(self.target(face_edge));
            while self.next(first_face_edge) != self.rev(face_edge) {
                let n = self.next(first_face_edge);
                let removed = self.target(n);
                self.remove_edge_pair(n);
                stack.push(removed);
            }
            stack.push(NIL);
        }
        self.vertex_list = stack[0];
        let mut pos = 0usize;
        while pos < stack.len() {
            let end = stack.len();
            while pos < end {
                let kept = stack[pos];
                pos += 1;
                let mut deeper = false;
                loop {
                    let removed = stack[pos];
                    pos += 1;
                    if removed == NIL {
                        break;
                    }
                    self.receive_nearby_faces(kept, removed);
                    while self.v[removed as usize].edges != NIL {
                        if !deeper {
                            deeper = true;
                            stack.push(kept);
                        }
                        let re = self.v[removed as usize].edges;
                        stack.push(self.target(re));
                        self.remove_edge_pair(re);
                    }
                }
                if deeper {
                    stack.push(NIL);
                }
            }
        }
        self.f[face as usize].origin = shifted_origin;
        true
    }
}

fn min_axis(v: V3) -> usize {
    if v[0] < v[1] {
        if v[0] < v[2] {
            0
        } else {
            2
        }
    } else if v[1] < v[2] {
        1
    } else {
        2
    }
}

/// `btAlignedObjectArray::quickSortInternal`.
fn bullet_quick_sort<T: Copy>(a: &mut [T], lt: &impl Fn(&T, &T) -> bool, lo: isize, hi: isize) {
    let mut i = lo;
    let mut j = hi;
    let x = a[((lo + hi) / 2) as usize];
    loop {
        while lt(&a[i as usize], &x) {
            i += 1;
        }
        while lt(&x, &a[j as usize]) {
            j -= 1;
        }
        if i <= j {
            a.swap(i as usize, j as usize);
            i += 1;
            j -= 1;
        }
        if i > j {
            break;
        }
    }
    if lo < j {
        bullet_quick_sort(a, lt, lo, j);
    }
    if i < hi {
        bullet_quick_sort(a, lt, i, hi);
    }
}

/// Result of `btConvexHullComputer::compute`.
#[derive(Debug, Clone, Default)]
pub struct ConvexHull {
    pub vertices: Vec<V3>,
    pub original_vertex_index: Vec<i32>,
    /// Edges as (target vertex, offset to next edge of the source vertex, offset to reverse edge).
    pub edges: Vec<HullEdge>,
    /// One edge index per face.
    pub faces: Vec<i32>,
    /// Shrink amount actually applied (negative if shrinking failed).
    pub shift: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct HullEdge {
    pub next: i32,
    pub reverse: i32,
    pub target_vertex: i32,
}

impl ConvexHull {
    pub fn edge_source(&self, e: usize) -> usize {
        let r = (e as i32 + self.edges[e].reverse) as usize;
        self.edges[r].target_vertex as usize
    }
    pub fn next_edge_of_face(&self, e: usize) -> usize {
        // btConvexHullComputer::Edge::getNextEdgeOfFace = reverse edge's next... : this + reverse, then + next
        let r = (e as i32 + self.edges[e].reverse) as usize;
        (r as i32 + self.edges[r].next) as usize
    }
}

/// `btConvexHullComputer::compute(coords, false, 12, count, shrink, shrinkClamp)`.
pub fn compute(points: &[V3], shrink: f32, shrink_clamp: f32) -> ConvexHull {
    if points.is_empty() {
        return ConvexHull::default();
    }
    let mut hull = Internal::compute(points);
    let mut shift = 0.0;
    if shrink > 0.0 {
        shift = hull.shrink(shrink, shrink_clamp);
        if shift < 0.0 {
            return ConvexHull { shift, ..ConvexHull::default() };
        }
    }
    let mut out = ConvexHull { shift, ..ConvexHull::default() };
    // Edge copy markers: the original reuses `copy` (stamps are negative); reset to -1 semantics:
    // edges with copy < 0 are not yet copied. All stamps are negative, so this holds as in Bullet.
    let mut old_vertices: Vec<u32> = Vec::new();
    let get_vertex_copy = |h: &mut Internal, v: u32, list: &mut Vec<u32>| -> i32 {
        let idx = h.v[v as usize].copy;
        if idx < 0 {
            let i = list.len() as i32;
            h.v[v as usize].copy = i;
            list.push(v);
            i
        } else {
            idx
        }
    };
    let vl = hull.vertex_list;
    get_vertex_copy(&mut hull, vl, &mut old_vertices);
    let mut copied = 0usize;
    while copied < old_vertices.len() {
        let v = old_vertices[copied];
        out.vertices.push(hull.get_coordinates(v));
        out.original_vertex_index.push(hull.v[v as usize].point.index);
        let first_edge = hull.v[v as usize].edges;
        if first_edge != NIL {
            let mut first_copy: i32 = -1;
            let mut prev_copy: i32 = -1;
            let mut e = first_edge;
            loop {
                if hull.e[e as usize].copy < 0 {
                    let s = out.edges.len() as i32;
                    out.edges.push(HullEdge::default());
                    out.edges.push(HullEdge::default());
                    hull.e[e as usize].copy = s;
                    let r = hull.rev(e);
                    hull.e[r as usize].copy = s + 1;
                    let t = hull.target(e);
                    let tv = get_vertex_copy(&mut hull, t, &mut old_vertices);
                    out.edges[s as usize] = HullEdge { next: 0, reverse: 1, target_vertex: tv };
                    out.edges[s as usize + 1] = HullEdge { next: 0, reverse: -1, target_vertex: copied as i32 };
                }
                let ec = hull.e[e as usize].copy;
                if prev_copy >= 0 {
                    out.edges[ec as usize].next = prev_copy - ec;
                } else {
                    first_copy = ec;
                }
                prev_copy = ec;
                e = hull.next(e);
                if e == first_edge {
                    break;
                }
            }
            out.edges[first_copy as usize].next = prev_copy - first_copy;
        }
        copied += 1;
    }
    for i in 0..copied {
        let v = old_vertices[i];
        let first_edge = hull.v[v as usize].edges;
        if first_edge != NIL {
            let mut e = first_edge;
            loop {
                if hull.e[e as usize].copy >= 0 {
                    out.faces.push(hull.e[e as usize].copy);
                    let mut f = e;
                    loop {
                        hull.e[f as usize].copy = -1;
                        f = hull.prev(hull.rev(f));
                        if f == e {
                            break;
                        }
                    }
                }
                e = hull.next(e);
                if e == first_edge {
                    break;
                }
            }
        }
    }
    out
}
