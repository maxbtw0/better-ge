//! Point reduction GE applies around the shrunk hull of a `cm` attachment (T21, `docs/format/collision.md`):
//! 1. [`drop_close_points`] on the mesh positions before the hull is built,
//! 2. [`drop_flat_vertices`] on the shrunk hull: near-coplanar faces are merged (Bullet's
//!    `initializePolyhedralFeatures` idea), and a vertex survives only if it is a real corner of at least one
//!    merged face,
//! 3. [`drop_close_points`] again.
//!
//! Steps 1 and 3 and the thresholds are verified. The rounding of step 2 is not fully known: about 95 % of the
//! Basegame bodies come out bit-identical, the others differ in the choice between nearly equivalent points.

use crate::hull::ConvexHull;
use crate::v3::*;

/// Points closer than √0.001 m to an earlier one are dropped.
const MIN_DISTANCE_SQ: f32 = 0.001;
/// Faces whose normals have a larger dot product are merged (Bullet's `faceWeldThreshold`).
const FACE_WELD_THRESHOLD: f32 = 0.999;
/// A corner is straight if the cross product of its two edges (along the face normal) is at most this.
const STRAIGHT_CROSS: f32 = 0.01;

pub fn drop_close_points(points: &[V3]) -> Vec<V3> {
    let mut out: Vec<V3> = Vec::new();
    for p in points {
        if out.iter().all(|q| length2(sub(*p, *q)) >= MIN_DISTANCE_SQ) {
            out.push(*p);
        }
    }
    out
}

/// First axis of `btPlaneSpace1`.
fn plane_axis(n: V3) -> V3 {
    if n[2].abs() > std::f32::consts::FRAC_1_SQRT_2 {
        let k = 1.0 / (n[1] * n[1] + n[2] * n[2]).sqrt();
        [0.0, -n[2] * k, n[1] * k]
    } else {
        let k = 1.0 / (n[0] * n[0] + n[1] * n[1]).sqrt();
        [-n[1] * k, n[0] * k, 0.0]
    }
}

/// Corners of the outline of `idx` seen along `normal`: `GrahamScanConvexHull2D` of Bullet 2.8x with the
/// tolerance [`STRAIGHT_CROSS`], closed around the start point.
fn outline(v: &[V3], idx: &[usize], normal: V3) -> Vec<usize> {
    let axis = plane_axis(normal);
    let mut pts: Vec<(usize, f32)> = idx.iter().map(|&i| (i, 0.0)).collect();
    for i in 0..pts.len() {
        if dot(v[pts[i].0], axis) < dot(v[pts[0].0], axis) {
            pts.swap(0, i);
        }
    }
    let anchor = v[pts[0].0];
    for p in &mut pts[1..] {
        let ar = sub(v[p.0], anchor);
        p.1 = dot(cross(axis, ar), normal) / length2(ar).sqrt();
    }
    let dist = |i: usize| length2(sub(v[i], anchor));
    pts[1..].sort_by(|a, b| a.1.total_cmp(&b.1).then(dist(a.0).total_cmp(&dist(b.0))).then(a.0.cmp(&b.0)));
    let corner = |a: usize, b: usize, c: usize| dot(cross(sub(v[a], v[b]), sub(v[a], v[c])), normal) > STRAIGHT_CROSS;
    let mut hull: Vec<usize> = pts.iter().take(2).map(|p| p.0).collect();
    for &(p, _) in pts.iter().skip(2) {
        while hull.len() > 1 && !corner(hull[hull.len() - 2], hull[hull.len() - 1], p) {
            hull.pop();
        }
        hull.push(p);
    }
    for i in (0..hull.len()).rev() {
        let n = hull.len();
        if n > 2 && !corner(hull[(i + n - 1) % n], hull[i], hull[(i + 1) % n]) {
            hull.remove(i);
        }
    }
    hull
}

/// Which hull vertices are a corner of at least one merged face.
fn corners(h: &ConvexHull) -> Vec<bool> {
    let v = &h.vertices;
    let faces: Vec<(Vec<usize>, V3)> = h
        .faces
        .iter()
        .map(|&f| {
            let f = f as usize;
            let (mut poly, mut e) = (Vec::new(), f);
            loop {
                poly.push(h.edge_source(e));
                e = h.next_edge_of_face(e);
                if e == f {
                    break;
                }
            }
            let o = v[poly[0]];
            let n = poly[1..].windows(2).fold([0.0; 3], |n, w| add(n, cross(sub(v[w[0]], o), sub(v[w[1]], o))));
            (poly, normalize(n))
        })
        .collect();
    let mut keep = vec![false; v.len()];
    let mut todo: Vec<usize> = (0..faces.len()).collect();
    while let Some(first) = todo.pop() {
        let mut group = vec![first];
        for j in (0..todo.len()).rev() {
            if dot(faces[first].1, faces[todo[j]].1) > FACE_WELD_THRESHOLD {
                group.push(todo.swap_remove(j));
            }
        }
        let (mut pts, mut n) = (Vec::new(), [0.0f32; 3]);
        for &g in &group {
            n = add(n, faces[g].1);
            for &i in &faces[g].0 {
                if !pts.contains(&i) {
                    pts.push(i);
                }
            }
        }
        for i in outline(v, &pts, normalize(n)) {
            keep[i] = true;
        }
    }
    keep
}

/// Removes vertices that are no corner, highest index first, each replaced by the last vertex.
pub fn drop_flat_vertices(h: &ConvexHull) -> Vec<V3> {
    let keep = corners(h);
    let mut v = h.vertices.clone();
    for i in (0..v.len()).rev() {
        if !keep[i] {
            v.swap_remove(i);
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use crate::cm::cook;

    /// 2 m prism whose +x side bulges out by `d` in the middle (GE test T21b, series `fine_1_1_0.5`).
    fn bulged(d: f32) -> usize {
        let side = [(-1.0, -1.0), (1.0, -1.0), (1.0 + d, 0.0), (1.0, 1.0), (-1.0, 1.0)];
        let points: Vec<_> = [-0.5f32, 0.5].iter().flat_map(|&z| side.map(|(x, y)| [x, y, z])).collect();
        cook(&points).vertices.len()
    }

    /// GE drops the middle edge up to a cross product of 0.01, i.e. between these two bulges.
    #[test]
    fn nearly_straight_corners_are_dropped_like_in_ge() {
        assert_eq!(bulged(1e-3 * 1.055f32.powi(31)), 8);
        assert_eq!(bulged(1e-3 * 1.055f32.powi(32)), 10);
    }

    #[test]
    fn close_points_keep_the_first() {
        let p = [[0.0, 0.0, 0.0], [0.031, 0.0, 0.0], [0.032, 0.0, 0.0]];
        assert_eq!(super::drop_close_points(&p), [p[0], p[2]]);
    }
}
