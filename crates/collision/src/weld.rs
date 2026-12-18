//! Vertex welding as done by GE before cooking a `tm` (verified on mapUS, 701/701 byte-identical).
//!
//! All vertices are sorted with MSVC `std::sort` and a tolerance comparator (|Δ| > 1e-4 per axis, x then y
//! then z); neighbours in sorted order that compare equal are merged. A merged vertex keeps the position of
//! the vertex with the highest original index. Triangles whose corners collapse are dropped.

use crate::msvc_sort;
use crate::v3::V3;

pub const WELD_EPS: f32 = 1e-4;

fn lt(a: &V3, b: &V3) -> bool {
    for k in 0..3 {
        if (a[k] - b[k]).abs() > WELD_EPS {
            return a[k] < b[k];
        }
    }
    false
}

pub struct Welded {
    pub vertices: Vec<V3>,
    /// Triangles (corner indices into `vertices`).
    pub triangles: Vec<[u32; 3]>,
}

pub fn weld(positions: &[V3], indices: &[u32]) -> Welded {
    let mut order: Vec<u32> = (0..positions.len() as u32).collect();
    msvc_sort::sort(&mut order, &|&a, &b| lt(&positions[a as usize], &positions[b as usize]));
    let mut remap = vec![0u32; positions.len()];
    let mut count = 0u32;
    let mut prev: Option<u32> = None;
    for &i in &order {
        let p = &positions[i as usize];
        let same = prev.is_some_and(|q| {
            let q = &positions[q as usize];
            !lt(q, p) && !lt(p, q)
        });
        if !same {
            count += 1;
        }
        remap[i as usize] = count - 1;
        prev = Some(i);
    }
    let mut vertices = vec![[0.0f32; 3]; count as usize];
    for (i, p) in positions.iter().enumerate() {
        vertices[remap[i] as usize] = *p;
    }
    let triangles = indices
        .chunks_exact(3)
        .map(|t| [remap[t[0] as usize], remap[t[1] as usize], remap[t[2] as usize]])
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .collect();
    Welded { vertices, triangles }
}
