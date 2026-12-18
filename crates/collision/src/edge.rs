//! Port of Bullet's `btGenerateInternalEdgeInfo` (`btConnectivityProcessor`) for a single-part mesh.
//!
//! Bullet Physics, Copyright (c) 2010 Erwin Coumans, zlib license (see `LICENSE-bullet.txt`).

#![allow(clippy::needless_range_loop)]

use crate::bvh::Bvh;
use crate::v3::*;

pub const TRI_INFO_V0V1_CONVEX: i32 = 1;
pub const TRI_INFO_V1V2_CONVEX: i32 = 2;
pub const TRI_INFO_V2V0_CONVEX: i32 = 4;
pub const TRI_INFO_V0V1_SWAP_NORMALB: i32 = 8;
pub const TRI_INFO_V1V2_SWAP_NORMALB: i32 = 16;
pub const TRI_INFO_V2V0_SWAP_NORMALB: i32 = 32;

pub const SIMD_PI: f32 = std::f32::consts::PI;
pub const SIMD_2_PI: f32 = 2.0 * std::f32::consts::PI;

/// `btTriangleInfoMap` defaults.
pub const CONVEX_EPSILON: f32 = 0.0;
pub const PLANAR_EPSILON: f32 = 0.0001;
pub const EQUAL_VERTEX_THRESHOLD: f32 = 1e-8;
pub const EDGE_DISTANCE_THRESHOLD: f32 = 0.1;
pub const ZERO_AREA_THRESHOLD: f32 = 1e-8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TriangleInfo {
    pub flags: i32,
    /// V0V1, V1V2, V2V0
    pub angles: [f32; 3],
}

impl Default for TriangleInfo {
    fn default() -> Self {
        Self { flags: 0, angles: [SIMD_2_PI; 3] }
    }
}

type Quat = [f32; 4];

fn quat_axis_angle(axis: V3, angle: f32) -> Quat {
    let d = length2(axis).sqrt();
    let s = (angle * 0.5).sin() / d;
    [axis[0] * s, axis[1] * s, axis[2] * s, (angle * 0.5).cos()]
}

fn quat_rotate(q: Quat, w: V3) -> V3 {
    // btQuaternion * btVector3
    let p = [
        q[3] * w[0] + q[1] * w[2] - q[2] * w[1],
        q[3] * w[1] + q[2] * w[0] - q[0] * w[2],
        q[3] * w[2] + q[0] * w[1] - q[1] * w[0],
        -q[0] * w[0] - q[1] * w[1] - q[2] * w[2],
    ];
    // p *= q.inverse()
    let r = [-q[0], -q[1], -q[2], q[3]];
    [
        p[3] * r[0] + p[0] * r[3] + p[1] * r[2] - p[2] * r[1],
        p[3] * r[1] + p[1] * r[3] + p[2] * r[0] - p[0] * r[2],
        p[3] * r[2] + p[2] * r[3] + p[0] * r[1] - p[1] * r[0],
    ]
}

fn calc_normal(v: [V3; 3]) -> V3 {
    normalize(cross(sub(v[1], v[0]), sub(v[2], v[0])))
}

fn get_angle(edge_a: V3, normal_a: V3, normal_b: V3) -> f32 {
    dot(normal_b, edge_a).atan2(dot(normal_b, normal_a))
}

/// Reads the triangle like Bullet's mesh callbacks (corner 2 first, irrelevant for the values).
fn tri(vertices: &[V3], t: [u32; 3]) -> [V3; 3] {
    [vertices[t[0] as usize], vertices[t[1] as usize], vertices[t[2] as usize]]
}

/// Returns one entry per triangle; `None` where Bullet would not create a map entry.
pub fn generate(vertices: &[V3], triangles: &[[u32; 3]], bvh: &Bvh) -> Vec<Option<TriangleInfo>> {
    let mut map: Vec<Option<TriangleInfo>> = vec![None; triangles.len()];
    for (ia, &ta) in triangles.iter().enumerate() {
        let va = tri(vertices, ta);
        let mut mn = [crate::BT_LARGE_FLOAT; 3];
        let mut mx = [-crate::BT_LARGE_FLOAT; 3];
        for v in va {
            mn = vmin(mn, v);
            mx = vmax(mx, v);
        }
        bvh.query(mn, mx, |ib| {
            if ib == ia {
                return;
            }
            process(&va, ia, &tri(vertices, triangles[ib]), &mut map);
        });
    }
    map
}

fn process(a: &[V3; 3], ia: usize, b: &[V3; 3], map: &mut [Option<TriangleInfo>]) {
    let cross_b = length2(cross(sub(b[1], b[0]), sub(b[2], b[0])));
    if cross_b < EQUAL_VERTEX_THRESHOLD {
        return;
    }
    let cross_a = length2(cross(sub(a[1], a[0]), sub(a[2], a[0])));
    if cross_a < EQUAL_VERTEX_THRESHOLD {
        return;
    }
    let mut numshared = 0usize;
    let mut sa = [-1i32; 3];
    let mut sb = [-1i32; 3];
    for i in 0..3 {
        for j in 0..3 {
            if length2(sub(a[i], b[j])) < EQUAL_VERTEX_THRESHOLD {
                sa[numshared] = i as i32;
                sb[numshared] = j as i32;
                numshared += 1;
                if numshared >= 3 {
                    return;
                }
            }
        }
        if numshared >= 3 {
            return;
        }
    }
    if numshared != 2 {
        return;
    }
    if sa[0] == 0 && sa[1] == 2 {
        sa[0] = 2;
        sa[1] = 0;
        sb.swap(0, 1);
    }
    let info = map[ia].get_or_insert_with(TriangleInfo::default);
    let sumverts_a = sa[0] + sa[1];
    let other_a = (3 - sumverts_a) as usize;
    let (sa0, sa1) = (sa[0] as usize, sa[1] as usize);
    let (sb0, sb1) = (sb[0] as usize, sb[1] as usize);
    let mut edge = sub(a[sa1], a[sa0]);
    let other_b = 3 - (sb0 + sb1);
    let tb = [b[sb1], b[sb0], b[other_b]];
    let normal_a = calc_normal(*a);
    let normal_b = calc_normal(tb);
    edge = normalize(edge);
    let mut edge_cross_a = normalize(cross(edge, normal_a));
    if dot(edge_cross_a, sub(a[other_a], a[sa0])) < 0.0 {
        edge_cross_a = scale(edge_cross_a, -1.0);
    }
    let mut edge_cross_b = normalize(cross(edge, normal_b));
    if dot(edge_cross_b, sub(b[other_b], b[sb0])) < 0.0 {
        edge_cross_b = scale(edge_cross_b, -1.0);
    }
    let mut calculated_edge = cross(edge_cross_a, edge_cross_b);
    let len2 = length2(calculated_edge);
    let mut corrected_angle = 0.0f32;
    let mut is_convex = false;
    if len2 >= PLANAR_EPSILON {
        calculated_edge = normalize(calculated_edge);
        let calculated_normal_a = normalize(cross(calculated_edge, edge_cross_a));
        let angle2 = get_angle(calculated_normal_a, edge_cross_a, edge_cross_b);
        let ang4 = SIMD_PI - angle2;
        let dot_a = dot(normal_a, edge_cross_b);
        is_convex = dot_a < 0.0;
        corrected_angle = if is_convex { ang4 } else { -ang4 };
    }
    let (edge_vec, slot, swap_flag, convex_flag) = match sumverts_a {
        1 => (sub(a[0], a[1]), 0, TRI_INFO_V0V1_SWAP_NORMALB, TRI_INFO_V0V1_CONVEX),
        2 => (sub(a[2], a[0]), 2, TRI_INFO_V2V0_SWAP_NORMALB, TRI_INFO_V2V0_CONVEX),
        3 => (sub(a[1], a[2]), 1, TRI_INFO_V1V2_SWAP_NORMALB, TRI_INFO_V1V2_CONVEX),
        _ => return,
    };
    let orn = quat_axis_angle(edge_vec, -corrected_angle);
    let computed_normal_b = quat_rotate(orn, normal_a);
    if dot(computed_normal_b, normal_b) < 0.0 {
        info.flags |= swap_flag;
    }
    info.angles[slot] = -corrected_angle;
    if is_convex {
        info.flags |= convex_flag;
    }
}
