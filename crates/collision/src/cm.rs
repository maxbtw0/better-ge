//! `cm` v4 attachment: convex hull for dynamic rigid bodies.
//!
//! Layout: magic, `u32 numVertices`, `f32 margin`, `f32 volume`, `f32[3] centerOfMass`,
//! `f32[9] inertia` (about the shape origin, divided by the volume, row-major), `f32[3] vertices[n]`.
//!
//! Vertices and margin come from Bullet's `btConvexHullComputer` with `shrink = 0.04`, `shrinkClamp = 0.2`
//! (the margin is the shrink actually applied); mass properties from the unshrunk hull.
//! GE thins the points before and after ([`crate::simplify`]). Verified on 7833 Basegame bodies: margin bit-identical
//! for all, volume within 2e-6, vertices bit-identical for 95 % (`docs/format/collision.md`).

use crate::hull::{self, ConvexHull};
use crate::simplify;
use crate::v3::V3;

pub const MAGIC: [u8; 4] = *b"cm\x04\x00";
pub const SHRINK: f32 = 0.04;
pub const SHRINK_CLAMP: f32 = 0.2;
/// Margin GE writes when the hull has no volume (flat shapes).
pub const FLAT_MARGIN: f32 = 0.04 * 0.001;

#[derive(Debug, Clone)]
pub struct ConvexMesh {
    pub margin: f32,
    pub volume: f32,
    pub center_of_mass: V3,
    /// Inertia tensor about the shape origin per unit volume (row-major).
    pub inertia: [f32; 9],
    pub vertices: Vec<V3>,
}

/// Volume, centroid and second moments of a closed hull (fan triangulation of each face, f64).
fn mass_properties(h: &ConvexHull) -> (f64, [f64; 3], [f64; 9]) {
    let (mut vol, mut c) = (0.0f64, [0.0f64; 3]);
    let mut s = [[0.0f64; 3]; 3];
    let pv = |i: usize| {
        let p = h.vertices[i];
        [p[0] as f64, p[1] as f64, p[2] as f64]
    };
    for &f in &h.faces {
        let f = f as usize;
        let mut poly = vec![h.edge_source(f), h.edges[f].target_vertex as usize];
        let mut e = h.next_edge_of_face(f);
        while e != f {
            poly.push(h.edges[e].target_vertex as usize);
            e = h.next_edge_of_face(e);
        }
        poly.pop();
        for k in 1..poly.len().saturating_sub(1) {
            let (a, b, cc) = (pv(poly[0]), pv(poly[k]), pv(poly[k + 1]));
            let d = (a[0] * (b[1] * cc[2] - b[2] * cc[1]) - a[1] * (b[0] * cc[2] - b[2] * cc[0]) + a[2] * (b[0] * cc[1] - b[1] * cc[0])) / 6.0;
            vol += d;
            for i in 0..3 {
                c[i] += d * (a[i] + b[i] + cc[i]) / 4.0;
                for j in 0..3 {
                    s[i][j] += d / 20.0 * (a[i] * a[j] + b[i] * b[j] + cc[i] * cc[j] + (a[i] + b[i] + cc[i]) * (a[j] + b[j] + cc[j]));
                }
            }
        }
    }
    let tr = s[0][0] + s[1][1] + s[2][2];
    let mut inertia = [0.0f64; 9];
    for i in 0..3 {
        c[i] /= vol;
        for j in 0..3 {
            inertia[3 * i + j] = ((if i == j { tr } else { 0.0 }) - s[i][j]) / vol;
        }
    }
    (vol, c, inertia)
}

pub fn cook(positions: &[V3]) -> ConvexMesh {
    let positions = &simplify::drop_close_points(positions);
    let full = hull::compute(positions, 0.0, 0.0);
    let (vol, c, inertia) = mass_properties(&full);
    let shrunk = hull::compute(positions, SHRINK, SHRINK_CLAMP);
    let (margin, vertices) = if shrunk.shift > 0.0 {
        (shrunk.shift, simplify::drop_close_points(&simplify::drop_flat_vertices(&shrunk)))
    } else {
        (FLAT_MARGIN, full.vertices)
    };
    let f = |x: f64| x as f32;
    ConvexMesh {
        margin,
        volume: f(vol.max(0.0)),
        center_of_mass: [f(c[0]), f(c[1]), f(c[2])],
        inertia: inertia.map(f),
        vertices,
    }
}

impl ConvexMesh {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Vec::with_capacity(64 + 12 * self.vertices.len());
        w.extend_from_slice(&MAGIC);
        w.extend_from_slice(&(self.vertices.len() as u32).to_le_bytes());
        let mut put = |v: f32| w.extend_from_slice(&v.to_le_bytes());
        put(self.margin);
        put(self.volume);
        self.center_of_mass.iter().for_each(|&v| put(v));
        self.inertia.iter().for_each(|&v| put(v));
        self.vertices.iter().flatten().for_each(|&v| put(v));
        w
    }
}
