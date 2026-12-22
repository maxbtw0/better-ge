//! Picking auf der CPU: Strahl gegen Bounding-Spheres, dann gegen die Dreiecke des Meshes (lokal).

use render::glam::{Mat4, Vec3, Vec4};
use render::culling::within_view_distance;
use rayon::prelude::*;
use scene::{MapDocument, NodeId};

use crate::references::RefLibrary;
use crate::render_sync::RenderSync;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub origin: Vec3,
    /// normalisiert
    pub dir: Vec3,
}

impl Ray {
    /// Durch `ndc` (−1…1, y nach oben) einer Kamera in `eye`. `axes`: halbe Bildbreite und -höhe (perspektivisch im
    /// Abstand 1) und die Blickrichtung.
    pub fn through(eye: Vec3, [right, up, forward]: [Vec3; 3], ndc: render::glam::Vec2, orthographic: bool) -> Ray {
        let offset = right * ndc.x + up * ndc.y;
        if orthographic {
            Ray { origin: eye + offset, dir: forward }
        } else {
            Ray { origin: eye, dir: (forward + offset).normalize() }
        }
    }

    /// Schnittpunkt mit der Ebene durch `origin`, nur vor dem Strahlanfang.
    pub fn plane(&self, origin: Vec3, normal: Vec3) -> Option<Vec3> {
        let d = self.dir.dot(normal);
        if d.abs() < 1e-6 {
            return None;
        }
        let t = (origin - self.origin).dot(normal) / d;
        (t > 0.0).then(|| self.origin + self.dir * t)
    }

    /// Parameter `s` des Punkts auf der Linie `origin + s·dir`, der dem Strahl am nächsten liegt.
    pub fn closest_on_line(&self, origin: Vec3, dir: Vec3) -> Option<f32> {
        let w0 = origin - self.origin;
        let b = dir.dot(self.dir);
        let denom = 1.0 - b * b;
        (denom >= 1e-5).then(|| (b * self.dir.dot(w0) - dir.dot(w0)) / denom)
    }

    #[cfg(test)]
    pub fn at(&self, t: f32) -> Vec3 {
        self.origin + self.dir * t
    }
}

/// BVH over contiguous scene slots. Keeping slot order preserves ties and makes
/// appends and refitting moved objects independent of the rest of the map.
#[derive(Clone, Debug, Default)]
pub struct PickTree {
    levels: Vec<Vec<Bounds>>,
}

#[derive(Clone, Copy, Debug)]
struct Bounds(Vec3, Vec3);

impl Bounds {
    fn intersects(self, ray: &Ray) -> bool {
        let mut near = 0.0_f32;
        let mut far = f32::INFINITY;
        for axis in 0..3 {
            let origin = ray.origin[axis];
            let dir = ray.dir[axis];
            if dir == 0.0 {
                if origin < self.0[axis] || origin > self.1[axis] {
                    return false;
                }
            } else {
                let a = (self.0[axis] - origin) / dir;
                let b = (self.1[axis] - origin) / dir;
                near = near.max(a.min(b));
                far = far.min(a.max(b));
                if far < near {
                    return false;
                }
            }
        }
        true
    }
}

impl PickTree {
    const WIDTH: usize = 8;

    pub fn refit(&mut self, spheres: &[Vec4], first: usize, end: usize) {
        if first >= end { return; }
        let (mut lo, mut hi, mut count) = (first, end, spheres.len());
        let mut level = 0;
        loop {
            lo /= Self::WIDTH;
            hi = hi.div_ceil(Self::WIDTH);
            if level == self.levels.len() {
                self.levels.push(Vec::new());
                lo = 0;
            }
            let (lower, upper) = self.levels.split_at_mut(level);
            let dst = &mut upper[0];
            dst.resize(count.div_ceil(Self::WIDTH), Bounds(Vec3::ZERO, Vec3::ZERO));
            dst[lo..hi].par_iter_mut().with_min_len(1024).enumerate().for_each(|(k, out)| {
                let i = lo + k;
                let mut bounds = Bounds(Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
                for j in i * Self::WIDTH..((i + 1) * Self::WIDTH).min(count) {
                    let b = if level == 0 {
                        let s = spheres[j];
                        let r = Vec3::splat(s.w.abs() + 0.001);
                        Bounds(s.truncate() - r, s.truncate() + r)
                    } else {
                        lower[level - 1][j]
                    };
                    bounds.0 = bounds.0.min(b.0);
                    bounds.1 = bounds.1.max(b.1);
                }
                *out = bounds;
            });
            count = dst.len();
            if count == 1 { break; }
            level += 1;
        }
    }

    fn candidates(&self, ray: &Ray, count: usize) -> Vec<usize> {
        let mut out = Vec::new();
        if self.levels.is_empty() { return (0..count).collect(); }
        let mut stack = vec![(self.levels.len() - 1, 0)];
        while let Some((level, i)) = stack.pop() {
            if !self.levels[level][i].intersects(ray) { continue; }
            let start = i * Self::WIDTH;
            if level == 0 {
                out.extend(start..(start + Self::WIDTH).min(count));
            } else {
                let end = (start + Self::WIDTH).min(self.levels[level - 1].len());
                stack.extend((start..end).rev().map(|j| (level - 1, j)));
            }
        }
        out
    }
}

#[test]
fn pick_tree_preserves_hits_after_append_and_move() {
    let mut spheres: Vec<_> = (0..1031).map(|i| Vec4::new(i as f32, 0., 0., 0.5)).collect();
    let mut tree = PickTree::default();
    tree.refit(&spheres[..61], 0, 61);
    tree.refit(&spheres, 61, spheres.len());
    spheres[1000].x = 0.;
    tree.refit(&spheres, 1000, 1001);
    for origin in [Vec3::ZERO, Vec3::new(0.5, 0., -3.), Vec3::new(1030., 0., -4.)] {
        let ray = Ray { origin, dir: Vec3::Z };
        let hits = |indices: Vec<usize>| indices.into_iter().filter(|&i| ray_sphere(&ray, spheres[i].truncate(), spheres[i].w).is_some()).collect::<Vec<_>>();
        let candidates = tree.candidates(&ray, spheres.len());
        assert!(candidates.len() < 32);
        assert_eq!(hits(candidates), hits((0..spheres.len()).collect()));
    }
}

/// Eintritts-Parameter `t` des Strahls in die Kugel (0, wenn der Ursprung darin liegt), sonst `None`.
pub fn ray_sphere(ray: &Ray, center: Vec3, radius: f32) -> Option<f32> {
    let oc = ray.origin - center;
    let b = oc.dot(ray.dir);
    let c = oc.length_squared() - radius * radius;
    if c <= 0.0 {
        return Some(0.0);
    }
    if b > 0.0 {
        return None;
    }
    let disc = b * b - c;
    (disc >= 0.0).then(|| -b - disc.sqrt())
}

/// Möller–Trumbore, beidseitig. `t` entlang `dir` (nicht normalisiert erlaubt).
pub fn ray_triangle(origin: Vec3, dir: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let e1 = b - a;
    let e2 = c - a;
    let p = dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = origin - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = dir.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 0.0).then_some(t)
}

/// Schnittpunkt-Abstand (Welt) eines Strahls mit einem Mesh unter `model`.
pub fn ray_mesh(ray: &Ray, model: &Mat4, positions: &[[f32; 3]], indices: &[u32]) -> Option<f32> {
    ray_triangles(ray, model, positions, indices)
}

fn ray_indexed(ray: &Ray, model: &Mat4, positions: &[[f32; 3]], indices: &shapes::Indices, part: Option<(u32, u32)>) -> Option<f32> {
    let (a, n) = part.map_or((0, indices.len()), |(a,n)| (a as usize, n as usize));
    let range = a..a.checked_add(n)?;
    match indices {
        shapes::Indices::U16(v) => ray_triangles(ray, model, positions, v.get(range)?),
        shapes::Indices::U32(v) => ray_triangles(ray, model, positions, v.get(range)?),
    }
}

fn ray_triangles<I: Copy + Into<u32>>(ray: &Ray, model: &Mat4, positions: &[[f32; 3]], indices: &[I]) -> Option<f32> {
    let inv = model.inverse();
    let o = inv.transform_point3(ray.origin);
    let d = inv.transform_vector3(ray.dir);
    let mut best: Option<f32> = None;
    for t in indices.chunks_exact(3) {
        let (Some(a), Some(b), Some(c)) = (positions.get(t[0].into() as usize), positions.get(t[1].into() as usize), positions.get(t[2].into() as usize)) else {
            continue;
        };
        if let Some(tt) = ray_triangle(o, d, Vec3::from(*a), Vec3::from(*b), Vec3::from(*c)) {
            if best.is_none_or(|b| tt < b) {
                best = Some(tt);
            }
        }
    }
    // t ist im lokalen Raum entlang d = inv * dir parametrisiert → derselbe Punkt in Welt: origin + dir * t
    best
}

#[cfg(test)]
/// Wählt das nächste sichtbare Shape unter dem Strahl. `cam` für Sichtweite/LOD (wie beim Rendern).
/// Treffer auf Inhalte einer Referenz wählen den ReferenceNode (Slot-Zuordnung in [`RenderSync`]).
pub fn pick(map: &MapDocument, sync: &RenderSync, refs: Option<&RefLibrary>, ray: &Ray, cam: Vec3, use_view_distance: bool) -> Option<(NodeId, f32)> {
    pick_excluding(map, sync, refs, ray, cam, use_view_distance, &|_| false)
}

/// Wie [`pick`], überspringt aber Slots, deren Node `skip` ist (Strg+B: die verschobenen Objekte selbst).
pub fn pick_excluding(
    map: &MapDocument,
    sync: &RenderSync,
    refs: Option<&RefLibrary>,
    ray: &Ray,
    cam: Vec3,
    use_view_distance: bool,
    skip: &dyn Fn(NodeId) -> bool,
) -> Option<(NodeId, f32)> {
    pick_with(map, sync, refs, ray, cam, use_view_distance, &|i| !sync.selection_only(i) && !skip(sync.slot_node[i]))
}

/// Wie [`pick`] mit eigenem Filter je Slot (`allow(slot)`); nonRenderable-Shapes sind nur über den Filter
/// ausgeschlossen (Ansicht → Auswählbar → Nicht darstellbar).
pub fn pick_with(
    map: &MapDocument,
    sync: &RenderSync,
    refs: Option<&RefLibrary>,
    ray: &Ray,
    cam: Vec3,
    use_view_distance: bool,
    allow: &dyn Fn(usize) -> bool,
) -> Option<(NodeId, f32)> {
    let mut cands: Vec<(f32, usize)> = Vec::new();
    for i in sync.pick_tree.candidates(ray, sync.spheres.len()) {
        let (inst, s) = (&sync.instances[i], &sync.spheres[i]);
        // Ausgeblendete Meshes können im Szenengraphen gewählt werden; projizierte Decals sind weiterhin anklickbar.
        if inst.invalid_attributes || !inst.visible || inst.shadow_only || !allow(i) {
            continue;
        }
        let clip = if use_view_distance { inst.clip_distance } else { f32::INFINITY };
        if !within_view_distance(*s, clip, inst.lod.as_ref(), cam) {
            continue;
        }
        if let Some(t) = ray_sphere(ray, s.truncate(), s.w) {
            cands.push((t, i));
        }
    }
    // Streaming order depends on worker completion. Preserve scene order on ties.
    cands.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| {
        map.scene_position(sync.slot_node[a.1]).cmp(&map.scene_position(sync.slot_node[b.1]))
    }));
    let mut best: Option<(NodeId, f32)> = None;
    let mut done_nodes = std::collections::HashSet::new();
    for (t_enter, i) in cands {
        if best.is_some_and(|(_, bt)| t_enter > bt) {
            break;
        }
        let node = sync.slot_node[i];
        let hit = match sync.slot_ref[i] {
            // Referenz-Inhalte: jede Instanz einzeln (verschiedene Meshes unter einem ReferenceNode)
            Some(file) => {
                let Some(pm) = refs.and_then(|r| r.pick_mesh(file, sync.slot_shape[i])) else { continue };
                ray_indexed(ray, &sync.instances[i].model, &pm.positions, &pm.indices, sync.slot_tris[i])
            }
            // Merged-Mesh-Teil: eigene Weltmatrix (Bone), nur seine Dreiecke
            None if sync.slot_tris[i].is_some() => {
                let (a, n) = sync.slot_tris[i].unwrap_or_default();
                let Some(mesh) = map.shape_entity(sync.slot_shape[i]).and_then(|e| e.as_mesh()) else { continue };
                let Some(idx) = sync.merged_indices.get(&sync.slot_shape[i]) else { continue };
                ray_mesh(ray, &sync.instances[i].model, &mesh.positions, idx.get(a as usize..(a + n) as usize).unwrap_or(&[]))
            }
            None => {
                if !done_nodes.insert(node) {
                    continue; // alle Subsets eines Nodes werden zusammen getestet
                }
                let Some(mesh) = map.shape_entity(sync.slot_shape[i]).and_then(|e| e.as_mesh()) else { continue };
                // verformter Skin (CPU-Skinning) statt Ruhelage
                let positions = sync.skinned_positions.get(&node).map_or(&mesh.positions[..], |p| &p[..]);
                ray_triangles(ray, &sync.instances[i].model, positions, &mesh.absolute_indices())
            }
        };
        if let Some(t) = hit {
            if best.is_none_or(|(_, bt)| t < bt) {
                best = Some((node, t));
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use render::glam::Quat;

    #[test]
    fn sphere_hits_and_misses() {
        let r = Ray { origin: Vec3::ZERO, dir: Vec3::NEG_Z };
        assert_eq!(ray_sphere(&r, Vec3::new(0.0, 0.0, -10.0), 2.0), Some(8.0));
        assert_eq!(ray_sphere(&r, Vec3::new(0.0, 0.0, 10.0), 2.0), None, "hinter dem Ursprung");
        assert_eq!(ray_sphere(&r, Vec3::new(5.0, 0.0, -10.0), 2.0), None);
        assert_eq!(ray_sphere(&r, Vec3::new(0.0, 1.0, 0.0), 2.0), Some(0.0), "Ursprung innen");
    }

    #[test]
    fn triangle_hit_both_sides() {
        let (a, b, c) = (Vec3::new(-1.0, -1.0, -5.0), Vec3::new(1.0, -1.0, -5.0), Vec3::new(0.0, 1.0, -5.0));
        assert_eq!(ray_triangle(Vec3::ZERO, Vec3::NEG_Z, a, b, c), Some(5.0));
        assert_eq!(ray_triangle(Vec3::ZERO, Vec3::NEG_Z, a, c, b), Some(5.0), "Rückseite");
        assert_eq!(ray_triangle(Vec3::new(3.0, 0.0, 0.0), Vec3::NEG_Z, a, b, c), None);
        assert_eq!(ray_triangle(Vec3::ZERO, Vec3::Z, a, b, c), None);
    }

    #[test]
    fn mesh_hit_respects_model_matrix() {
        // Quad in der Ebene z = 0 (lokal), Instanz verschoben, skaliert und gedreht
        let pos = [[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]];
        let idx = [0, 1, 2, 0, 2, 3];
        let model = Mat4::from_scale_rotation_translation(Vec3::splat(2.0), Quat::from_rotation_y(0.3), Vec3::new(0.0, 0.0, -10.0));
        let r = Ray { origin: Vec3::ZERO, dir: Vec3::NEG_Z };
        let t = ray_mesh(&r, &model, &pos, &idx).unwrap();
        assert!((r.at(t).z + 10.0).abs() < 1e-4, "Treffer bei z = -10: {}", r.at(t));
        let miss = Ray { origin: Vec3::new(5.0, 0.0, 0.0), dir: Vec3::NEG_Z };
        assert!(ray_mesh(&miss, &model, &pos, &idx).is_none());
    }
}
