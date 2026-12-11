//! Picking auf der CPU: Strahl gegen Bounding-Spheres, dann gegen die Dreiecke des Meshes (lokal).

use render::glam::{Mat4, Vec3};
use render::culling::within_view_distance;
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
    #[cfg(test)]
    pub fn at(&self, t: f32) -> Vec3 {
        self.origin + self.dir * t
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
    let inv = model.inverse();
    let o = inv.transform_point3(ray.origin);
    let d = inv.transform_vector3(ray.dir);
    let mut best: Option<f32> = None;
    for t in indices.chunks_exact(3) {
        let (Some(a), Some(b), Some(c)) = (positions.get(t[0] as usize), positions.get(t[1] as usize), positions.get(t[2] as usize)) else {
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

/// Wählt das nächste sichtbare Shape unter dem Strahl. `cam` für Sichtweite/LOD (wie beim Rendern).
/// Treffer auf Inhalte einer Referenz wählen den ReferenceNode (Slot-Zuordnung in [`RenderSync`]).
pub fn pick(map: &MapDocument, sync: &RenderSync, refs: Option<&RefLibrary>, ray: &Ray, cam: Vec3, use_view_distance: bool) -> Option<(NodeId, f32)> {
    let mut cands: Vec<(f32, usize)> = Vec::new();
    for (i, (inst, s)) in sync.instances.iter().zip(&sync.spheres).enumerate() {
        // Ausgeblendete Meshes können im Szenengraphen gewählt werden; projizierte Decals sind weiterhin anklickbar.
        if !inst.visible || inst.shadow_only || sync.selection_only(i) {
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
    cands.sort_by(|a, b| a.0.total_cmp(&b.0));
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
                ray_mesh(ray, &sync.instances[i].model, &pm.positions, &pm.indices)
            }
            None => {
                if !done_nodes.insert(node) {
                    continue; // alle Subsets eines Nodes werden zusammen getestet
                }
                let Some(mesh) = map.shape_entity(sync.slot_shape[i]).and_then(|e| e.as_mesh()) else { continue };
                ray_mesh(ray, &sync.instances[i].model, &mesh.positions, &mesh.indices_u32())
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
