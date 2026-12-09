//! CPU-Culling: Frustum (Reverse-Z, unendliche Far-Plane), Sichtweite (`clipDistance`) und LOD-Bereiche.
//! Reine Funktionen ohne GPU – testbar.

use glam::{Mat4, Vec3, Vec4, Vec4Swizzles};

/// Sichtpyramide als 5 Ebenen (links, rechts, unten, oben, nah). Die Far-Plane liegt im Unendlichen
/// und wird nicht getestet. Ebene `p`: Punkt `x` liegt innen, wenn `p.xyz · x + p.w >= 0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frustum {
    pub planes: [Vec4; 5],
}

impl Frustum {
    /// Ebenen aus einer wgpu-Clipspace-Matrix (`0 <= z <= w`, Reverse-Z: Near bei `z = w`).
    pub fn from_view_proj(m: Mat4) -> Self {
        let (r0, r1, r2, r3) = (m.row(0), m.row(1), m.row(2), m.row(3));
        let norm = |p: Vec4| {
            let l = p.xyz().length();
            if l > 0.0 {
                p / l
            } else {
                p
            }
        };
        // Reverse-Z: sichtbar für z <= w (Near) → w - z >= 0.
        Frustum { planes: [norm(r3 + r0), norm(r3 - r0), norm(r3 + r1), norm(r3 - r1), norm(r3 - r2)] }
    }

    /// `true`, wenn die Kugel (Zentrum, Radius) die Pyramide schneidet oder darin liegt.
    pub fn intersects_sphere(&self, center: Vec3, radius: f32) -> bool {
        self.planes.iter().all(|p| p.xyz().dot(center) + p.w >= -radius)
    }

    /// `true`, wenn die achsenparallele Box (Welt) die Pyramide schneiden kann (konservativ).
    pub fn intersects_aabb(&self, min: Vec3, max: Vec3) -> bool {
        self.planes.iter().all(|p| {
            // am weitesten in Normalenrichtung liegende Ecke
            let v = Vec3::new(
                if p.x >= 0.0 { max.x } else { min.x },
                if p.y >= 0.0 { max.y } else { min.y },
                if p.z >= 0.0 { max.z } else { min.z },
            );
            p.xyz().dot(v) + p.w >= 0.0
        })
    }

    /// Testet die lokale Box nach ihrer Modelltransformation (auch gedrehte Flächen).
    pub fn intersects_transformed_aabb(&self, model: Mat4, bounds: [Vec3; 2]) -> bool {
        let local = Self { planes: self.planes.map(|plane| model.transpose() * plane) };
        local.intersects_aabb(bounds[0], bounds[1])
    }
}

/// LOD-Bereich einer Instanz (aus `lodDistance` der Eltern-TransformGroup): aktiv, wenn der Abstand der
/// Kamera zu `center` in `[min, max)` liegt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodRange {
    pub center: Vec3,
    pub min: f32,
    pub max: f32,
}

/// Bounding-Sphere in Weltkoordinaten (`xyz` Zentrum, `w` Radius) aus lokaler Kugel und Modellmatrix.
/// Der Radius wird mit der größten Achsenskalierung multipliziert (konservativ).
pub fn world_sphere(model: &Mat4, local: Vec4) -> Vec4 {
    let c = model.transform_point3(local.xyz());
    let s = model.x_axis.xyz().length().max(model.y_axis.xyz().length()).max(model.z_axis.xyz().length());
    c.extend(local.w * s)
}

/// Sichtweiten-/LOD-Test ohne Frustum. `clip_distance` gilt bis zur Kugeloberfläche [H: GE-Verhalten].
pub fn within_view_distance(sphere: Vec4, clip_distance: f32, lod: Option<&LodRange>, cam: Vec3) -> bool {
    let d = sphere.xyz().distance(cam) - sphere.w;
    if d > clip_distance {
        return false;
    }
    match lod {
        Some(l) => {
            let ld = l.center.distance(cam);
            ld >= l.min && ld < l.max
        }
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::perspective_reverse_z;

    fn frustum() -> Frustum {
        let view = Mat4::look_to_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        Frustum::from_view_proj(perspective_reverse_z(90f32.to_radians(), 1.0, 0.1) * view)
    }

    #[test]
    fn sphere_in_front_is_visible_behind_is_not() {
        let f = frustum();
        assert!(f.intersects_sphere(Vec3::new(0.0, 0.0, -10.0), 1.0));
        assert!(f.intersects_sphere(Vec3::new(0.0, 0.0, -5000.0), 1.0), "keine Far-Plane");
        assert!(!f.intersects_sphere(Vec3::new(0.0, 0.0, 10.0), 1.0));
        // 90° FOV: x = -z ist der Rand
        assert!(!f.intersects_sphere(Vec3::new(30.0, 0.0, -10.0), 1.0));
        assert!(f.intersects_sphere(Vec3::new(10.5, 0.0, -10.0), 1.0), "Kugel schneidet den Rand");
        // hinter der Kamera, aber Kugel reicht über die Near-Plane
        assert!(f.intersects_sphere(Vec3::new(0.0, 0.0, 0.5), 1.0));
        assert!(f.intersects_aabb(Vec3::new(-1.0, -1.0, -20.0), Vec3::new(1.0, 1.0, -10.0)));
        assert!(!f.intersects_aabb(Vec3::new(-1.0, -1.0, 5.0), Vec3::new(1.0, 1.0, 10.0)));
        assert!(!f.intersects_aabb(Vec3::new(30.0, -1.0, -11.0), Vec3::new(40.0, 1.0, -10.0)));
    }

    #[test]
    fn world_sphere_scales_radius() {
        let m = Mat4::from_scale_rotation_translation(Vec3::new(1.0, 3.0, 2.0), glam::Quat::IDENTITY, Vec3::new(5.0, 0.0, 0.0));
        let s = world_sphere(&m, Vec4::new(1.0, 0.0, 0.0, 2.0));
        assert_eq!(s, Vec4::new(6.0, 0.0, 0.0, 6.0));
    }

    #[test]
    fn clip_distance_and_lod() {
        let s = Vec4::new(100.0, 0.0, 0.0, 5.0);
        assert!(within_view_distance(s, f32::INFINITY, None, Vec3::ZERO));
        assert!(within_view_distance(s, 96.0, None, Vec3::ZERO));
        assert!(!within_view_distance(s, 90.0, None, Vec3::ZERO));
        let lod0 = LodRange { center: Vec3::new(100.0, 0.0, 0.0), min: 0.0, max: 15.0 };
        let lod1 = LodRange { min: 15.0, max: f32::INFINITY, ..lod0 };
        let near = Vec3::new(90.0, 0.0, 0.0);
        assert!(within_view_distance(s, f32::INFINITY, Some(&lod0), near));
        assert!(!within_view_distance(s, f32::INFINITY, Some(&lod1), near));
        assert!(!within_view_distance(s, f32::INFINITY, Some(&lod0), Vec3::ZERO));
        assert!(within_view_distance(s, f32::INFINITY, Some(&lod1), Vec3::ZERO));
    }
}
