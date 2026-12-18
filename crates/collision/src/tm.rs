//! `tm` v3 attachment: welded triangle mesh + quantized Bullet BVH + internal edge info.
//! Layout: `docs/format/collision.md`.

use crate::bvh::Bvh;
use crate::edge::{self, TriangleInfo};
use crate::v3::*;
use crate::weld;

pub const MAGIC: [u8; 4] = *b"tm\x03\x00";

/// Everything that goes into a `tm`, before serialization.
pub struct TriangleMesh {
    pub vertices: Vec<V3>,
    pub triangles: Vec<[u32; 3]>,
    pub bvh: Bvh,
    pub infos: Vec<Option<TriangleInfo>>,
}

pub fn cook(positions: &[V3], indices: &[u32]) -> TriangleMesh {
    let w = weld::weld(positions, indices);
    let mut mn = [crate::BT_LARGE_FLOAT; 3];
    let mut mx = [-crate::BT_LARGE_FLOAT; 3];
    for &v in &w.vertices {
        mn = vmin(mn, v);
        mx = vmax(mx, v);
    }
    if w.vertices.is_empty() {
        mn = [0.0; 3];
        mx = [0.0; 3];
    }
    let bvh = Bvh::build(&w.vertices, &w.triangles, mn, mx);
    let infos = edge::generate(&w.vertices, &w.triangles, &bvh);
    TriangleMesh { vertices: w.vertices, triangles: w.triangles, bvh, infos }
}

/// Edge angle as stored by GE: `i16`, full scale = 2π.
pub fn quantize_angle(a: f32) -> i16 {
    let v = (a * (1.0 / edge::SIMD_2_PI) * 32767.0).round_ties_even();
    v.clamp(-32768.0, 32767.0) as i16
}

/// Flag byte: bit 6 marks triangles that have an info entry, bits 0..5 are Bullet's `TRI_INFO_*`.
pub const INFO_PRESENT: u8 = 0x40;

impl TriangleMesh {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Vec::new();
        let put_u32 = |w: &mut Vec<u8>, v: u32| w.extend_from_slice(&v.to_le_bytes());
        let put_f32 = |w: &mut Vec<u8>, v: f32| w.extend_from_slice(&v.to_le_bytes());
        let put_u16 = |w: &mut Vec<u8>, v: u16| w.extend_from_slice(&v.to_le_bytes());
        w.extend_from_slice(&MAGIC);
        put_u32(&mut w, 0); // total size, patched below
        put_u32(&mut w, self.vertices.len() as u32);
        put_u32(&mut w, self.triangles.len() as u32 * 3);
        for v in &self.vertices {
            for c in v {
                put_f32(&mut w, *c);
            }
        }
        let wide = self.vertices.len() > 65536;
        for t in &self.triangles {
            for &i in t {
                if wide {
                    put_u32(&mut w, i);
                } else {
                    put_u16(&mut w, i as u16);
                }
            }
        }
        while w.len() % 4 != 0 {
            w.push(0);
        }
        for v in [self.bvh.aabb_min, self.bvh.aabb_max, self.bvh.quantization] {
            for c in v {
                put_f32(&mut w, c);
            }
            put_f32(&mut w, 0.0);
        }
        put_u32(&mut w, self.bvh.cur_node_index as u32);
        put_u32(&mut w, 1); // useQuantization
        put_u32(&mut w, 0); // m_leafNodes (cleared after build)
        put_u32(&mut w, self.bvh.nodes.len() as u32);
        put_u32(&mut w, 0); // traversal mode: stackless
        put_u32(&mut w, self.bvh.subtrees.len() as u32);
        for n in &self.bvh.nodes {
            for c in n.qmin.iter().chain(&n.qmax) {
                put_u16(&mut w, *c);
            }
            put_u32(&mut w, n.escape_or_triangle as u32);
        }
        for s in &self.bvh.subtrees {
            put_u32(&mut w, s.root as u32);
            put_u32(&mut w, s.size as u32);
            for c in s.qmin.iter().chain(&s.qmax) {
                put_u16(&mut w, *c);
            }
        }
        for v in [edge::CONVEX_EPSILON, edge::PLANAR_EPSILON, edge::EQUAL_VERTEX_THRESHOLD, edge::EDGE_DISTANCE_THRESHOLD, edge::ZERO_AREA_THRESHOLD] {
            put_f32(&mut w, v);
        }
        put_u32(&mut w, self.infos.len() as u32);
        put_u32(&mut w, 1);
        for info in &self.infos {
            let (flags, angles) = match info {
                Some(i) => (INFO_PRESENT | (i.flags as u8 & 0x3f), i.angles),
                None => (0, TriangleInfo::default().angles),
            };
            w.push(flags);
            w.push(0);
            for a in angles {
                w.extend_from_slice(&quantize_angle(a).to_le_bytes());
            }
        }
        put_u32(&mut w, 0);
        let total = w.len() as u32;
        w[4..8].copy_from_slice(&total.to_le_bytes());
        w
    }
}
