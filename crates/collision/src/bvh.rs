//! Port of Bullet's quantized `btOptimizedBvh` (`btQuantizedBvh::buildTree` and helpers) in single precision.
//!
//! Bullet Physics, Copyright (c) 2003-2009 Erwin Coumans, zlib license (see `LICENSE-bullet.txt`).

use crate::v3::*;

pub const MAX_SUBTREE_SIZE_IN_BYTES: usize = 2048;
const NODE_SIZE: usize = 16;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QNode {
    pub qmin: [u16; 3],
    pub qmax: [u16; 3],
    /// Leaf: `(partId << 21) | triangleIndex` (partId is always 0 here); internal: `-escapeIndex`.
    pub escape_or_triangle: i32,
}

impl QNode {
    pub fn is_leaf(&self) -> bool {
        self.escape_or_triangle >= 0
    }
    pub fn escape_index(&self) -> i32 {
        -self.escape_or_triangle
    }
    pub fn triangle_index(&self) -> i32 {
        // MAX_NUM_PARTS_IN_BITS = 10 in the build GIANTS uses (mask of the lower 21 bits).
        self.escape_or_triangle & ((1 << 21) - 1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subtree {
    pub qmin: [u16; 3],
    pub qmax: [u16; 3],
    pub root: i32,
    pub size: i32,
}

#[derive(Debug, Clone)]
pub struct Bvh {
    pub aabb_min: V3,
    pub aabb_max: V3,
    pub quantization: V3,
    pub cur_node_index: usize,
    /// `2 * numLeafNodes` entries; the unused tail stays zero.
    pub nodes: Vec<QNode>,
    pub subtrees: Vec<Subtree>,
    leaves: Vec<QNode>,
}

impl Bvh {
    fn set_quantization_values(&mut self, bmin: V3, bmax: V3, margin: f32) {
        let clamp = [margin; 3];
        self.aabb_min = sub(bmin, clamp);
        self.aabb_max = add(bmax, clamp);
        let q = |s: &Self| {
            let size = sub(s.aabb_max, s.aabb_min);
            [65533.0 / size[0], 65533.0 / size[1], 65533.0 / size[2]]
        };
        self.quantization = q(self);
        let v = self.unquantize(self.quantize(self.aabb_min, false));
        self.aabb_min = vmin(self.aabb_min, sub(v, clamp));
        self.quantization = q(self);
        let v = self.unquantize(self.quantize(self.aabb_max, true));
        self.aabb_max = vmax(self.aabb_max, add(v, clamp));
        self.quantization = q(self);
    }

    pub fn quantize(&self, p: V3, is_max: bool) -> [u16; 3] {
        let v = mul(sub(p, self.aabb_min), self.quantization);
        // C++ `(unsigned short)(float)` = truncating conversion via int32, then low 16 bits.
        let cv = |x: f32| (x as i32) as u16;
        if is_max {
            [cv(v[0] + 1.0) | 1, cv(v[1] + 1.0) | 1, cv(v[2] + 1.0) | 1]
        } else {
            [cv(v[0]) & 0xfffe, cv(v[1]) & 0xfffe, cv(v[2]) & 0xfffe]
        }
    }

    pub fn quantize_with_clamp(&self, p: V3, is_max: bool) -> [u16; 3] {
        let c = vmin(vmax(p, self.aabb_min), self.aabb_max);
        self.quantize(c, is_max)
    }

    pub fn unquantize(&self, q: [u16; 3]) -> V3 {
        let v = [q[0] as f32 / self.quantization[0], q[1] as f32 / self.quantization[1], q[2] as f32 / self.quantization[2]];
        add(v, self.aabb_min)
    }

    /// `btOptimizedBvh::build` with quantization for a single-part triangle mesh.
    pub fn build(vertices: &[V3], triangles: &[[u32; 3]], aabb_min: V3, aabb_max: V3) -> Self {
        let mut b = Bvh {
            aabb_min: [0.0; 3],
            aabb_max: [0.0; 3],
            quantization: [0.0; 3],
            cur_node_index: 0,
            nodes: Vec::new(),
            subtrees: Vec::new(),
            leaves: Vec::with_capacity(triangles.len()),
        };
        b.set_quantization_values(aabb_min, aabb_max, 1.0);
        const MIN_DIM: f32 = 0.002;
        const MIN_HALF: f32 = 0.001;
        for (ti, t) in triangles.iter().enumerate() {
            let tri = [vertices[t[0] as usize], vertices[t[1] as usize], vertices[t[2] as usize]];
            let mut mn = [crate::BT_LARGE_FLOAT; 3];
            let mut mx = [-crate::BT_LARGE_FLOAT; 3];
            for v in tri {
                mn = vmin(mn, v);
                mx = vmax(mx, v);
            }
            for k in 0..3 {
                if mx[k] - mn[k] < MIN_DIM {
                    mx[k] += MIN_HALF;
                    mn[k] -= MIN_HALF;
                }
            }
            b.leaves.push(QNode { qmin: b.quantize(mn, false), qmax: b.quantize(mx, true), escape_or_triangle: ti as i32 });
        }
        let n = b.leaves.len();
        b.nodes = vec![QNode::default(); 2 * n];
        if n > 0 {
            b.build_tree(0, n);
            if b.subtrees.is_empty() {
                let r = b.nodes[0];
                b.subtrees.push(Subtree { qmin: r.qmin, qmax: r.qmax, root: 0, size: if r.is_leaf() { 1 } else { r.escape_index() } });
            }
        }
        b.leaves.clear();
        b
    }

    fn leaf_aabb(&self, i: usize) -> (V3, V3) {
        (self.unquantize(self.leaves[i].qmin), self.unquantize(self.leaves[i].qmax))
    }

    fn center(&self, i: usize) -> V3 {
        let (mn, mx) = self.leaf_aabb(i);
        scale(add(mx, mn), 0.5)
    }

    fn build_tree(&mut self, start: usize, end: usize) {
        let num = end - start;
        let cur = self.cur_node_index;
        if num == 1 {
            self.nodes[cur] = self.leaves[start];
            self.cur_node_index += 1;
            return;
        }
        let axis = self.calc_splitting_axis(start, end);
        let split = self.sort_and_calc_splitting_index(start, end, axis);
        let internal = self.cur_node_index;
        self.nodes[internal].qmin = self.quantize(self.aabb_max, false);
        self.nodes[internal].qmax = self.quantize(self.aabb_min, true);
        for i in start..end {
            let (mn, mx) = self.leaf_aabb(i);
            let qmn = self.quantize(mn, false);
            let qmx = self.quantize(mx, true);
            let node = &mut self.nodes[internal];
            for k in 0..3 {
                if node.qmin[k] > qmn[k] {
                    node.qmin[k] = qmn[k];
                }
                if node.qmax[k] < qmx[k] {
                    node.qmax[k] = qmx[k];
                }
            }
        }
        self.cur_node_index += 1;
        let left = self.cur_node_index;
        self.build_tree(start, split);
        let right = self.cur_node_index;
        self.build_tree(split, end);
        let escape = self.cur_node_index - cur;
        if escape * NODE_SIZE > MAX_SUBTREE_SIZE_IN_BYTES {
            self.update_subtree_headers(left, right);
        }
        self.nodes[internal].escape_or_triangle = -(escape as i32);
    }

    fn update_subtree_headers(&mut self, left: usize, right: usize) {
        for idx in [left, right] {
            let n = self.nodes[idx];
            let size = if n.is_leaf() { 1 } else { n.escape_index() };
            if size as usize * NODE_SIZE <= MAX_SUBTREE_SIZE_IN_BYTES {
                self.subtrees.push(Subtree { qmin: n.qmin, qmax: n.qmax, root: idx as i32, size });
            }
        }
    }

    fn sort_and_calc_splitting_index(&mut self, start: usize, end: usize, axis: usize) -> usize {
        let num = end - start;
        let mut means = [0.0f32; 3];
        for i in start..end {
            means = add(means, self.center(i));
        }
        means = scale(means, 1.0 / num as f32);
        let split_value = means[axis];
        let mut split = start;
        for i in start..end {
            if self.center(i)[axis] > split_value {
                self.leaves.swap(i, split);
                split += 1;
            }
        }
        let range = num / 3;
        let unbalanced = split <= start + range || split >= end - 1 - range;
        if unbalanced {
            split = start + (num >> 1);
        }
        split
    }

    fn calc_splitting_axis(&self, start: usize, end: usize) -> usize {
        let num = end - start;
        let mut means = [0.0f32; 3];
        for i in start..end {
            means = add(means, self.center(i));
        }
        means = scale(means, 1.0 / num as f32);
        let mut variance = [0.0f32; 3];
        for i in start..end {
            let d = sub(self.center(i), means);
            variance = add(variance, mul(d, d));
        }
        variance = scale(variance, 1.0 / (num as f32 - 1.0));
        max_axis(variance)
    }

    /// `walkStacklessQuantizedTree` over the whole tree: calls `f(triangleIndex)` for every leaf whose
    /// quantized AABB overlaps the query box, in traversal order.
    pub fn query(&self, aabb_min: V3, aabb_max: V3, mut f: impl FnMut(usize)) {
        let qmin = self.quantize_with_clamp(aabb_min, false);
        let qmax = self.quantize_with_clamp(aabb_max, true);
        let mut cur = 0usize;
        while cur < self.cur_node_index {
            let n = &self.nodes[cur];
            let overlap = (0..3).all(|k| qmin[k] <= n.qmax[k] && qmax[k] >= n.qmin[k]);
            let leaf = n.is_leaf();
            if leaf && overlap {
                f(n.triangle_index() as usize);
            }
            if overlap || leaf {
                cur += 1;
            } else {
                cur += n.escape_index() as usize;
            }
        }
    }
}
