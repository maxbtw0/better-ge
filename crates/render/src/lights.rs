//! Punkt- und Spotlichter der Szene für den Viewport (Gruppe 0, Binding 6; `struct LocalLights` in `common.wgsl`).
//!
//! Pro Bild werden bis zu [`MAX_LOCAL_LIGHTS`] Lichter gewählt, deren Reichweiten-Kugel das Sichtvolumen schneidet –
//! die der Kamera nächsten zuerst. Abschwächung und Spot-Kegel sind Näherungen [H] (siehe `local_light` im Shader):
//! Licht fällt weich bis `range` auf 0 ab (kein 1/d²: GIANTS-Lampen haben Farben ≤ 1 und Reichweiten von wenigen
//! Metern), Spots blenden zwischen Achse und halbem `coneAngle` mit Exponent `dropOff`/4 aus.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

use crate::culling::Frustum;
pub use crate::ies::{read_ies, Profile};

/// Eine Seite je Spot bzw. sechs je Punktlicht. 12 MiB bei 512² Depth32.
pub(crate) const LOCAL_FACES: usize = 12;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Face {
    pub camera: crate::CameraParams,
    pub range: f32,
}

impl LocalLightsUniform {
    /// T15: In der GE-Vorschau bleiben bei Punktlichtern nur Kontaktschatten.
    /// Keine Änderungen an der Szene oder an den gespeicherten Lichtattributen.
    pub(crate) fn ge_preview(&mut self) {
        self.count[2] = 0;
        self.count[3] = 1;
        for l in &mut self.lights[..self.count[0] as usize] {
            if l.dir_cos[3] < -1.5 {
                l.flags[2] = 0.;
            } else {
                let half = l.dir_cos[3].acos();
                let inner = half * (1. - l.color_drop[3] * 0.2).clamp(0., 0.99);
                l.flags[3] = inner.cos();
            }
        }
    }

    pub(crate) fn shadow_faces(&mut self, enabled: bool) -> Vec<Face> {
        let mut faces = Vec::new();
        for l in &mut self.lights[..self.count[0] as usize] {
            if l.flags[2] != -1. {
                continue;
            }
            l.flags[2] = 0.;
            let point = l.dir_cos[3] < -1.;
            let n = if point { 6 } else { 1 };
            let range = l.optics[3];
            if !enabled || faces.len() + n > LOCAL_FACES || range <= 0.05 {
                continue;
            }
            let eye = Vec3::from_array(l.pos_range[..3].try_into().unwrap());
            let axis = Vec3::from_array(l.dir_cos[..3].try_into().unwrap());
            l.flags[2] = (faces.len() + 1) as f32;
            let angle = if point {
                std::f32::consts::FRAC_PI_2
            } else {
                (2. * l.dir_cos[3].acos()).clamp(0.01, 3.14)
            };
            let proj =
                glam::Mat4::perspective_rh(angle, 1., (range * 0.01).clamp(0.02, 0.12), range);
            for dir in [
                Vec3::X,
                Vec3::NEG_X,
                Vec3::Y,
                Vec3::NEG_Y,
                Vec3::Z,
                Vec3::NEG_Z,
            ]
            .into_iter()
            .take(n)
            {
                let dir = if point { dir } else { axis };
                let up = if dir.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
                let view = glam::Mat4::look_to_rh(eye, dir, up);
                let camera = crate::CameraParams {
                    position: eye,
                    view,
                    proj,
                };
                self.matrices[faces.len()] = camera.view_proj().to_cols_array_2d();
                faces.push(Face { camera, range });
            }
        }
        self.count[1] = faces.len() as u32;
        faces
    }
}

/// Höchstzahl gleichzeitig wirkender Punkt-/Spotlichter.
pub const MAX_LOCAL_LIGHTS: usize = 64;

/// Punkt- oder Spotlicht (Welt).
#[derive(Clone, Debug, PartialEq)]
pub struct LocalLight {
    pub right: Vec3,
    pub profile: Option<std::sync::Arc<Profile>>,
    pub scattering: f32,
    pub scatter_angle: f32,
    pub cast_shadow: bool,
    pub shadow_bias: f32,
    pub shadow_far: f32,
    pub position: Vec3,
    /// Abstrahlrichtung (normiert).
    pub direction: Vec3,
    /// Farbe (linear).
    pub color: Vec3,
    pub range: f32,
    /// Voller Öffnungswinkel in Grad; `None` = Punktlicht.
    pub cone_angle: Option<f32>,
    pub drop_off: f32,
    pub diffuse: bool,
    pub specular: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct GpuLocalLight {
    /// xyz = Position, w = Reichweite.
    pub pos_range: [f32; 4],
    /// xyz = Abstrahlrichtung, w = cos(halber Kegelwinkel), −2 = Punktlicht.
    pub dir_cos: [f32; 4],
    /// rgb = Farbe, w = dropOff.
    pub color_drop: [f32; 4],
    /// x = diffus (1/0), y = spiegelnd (1/0).
    pub flags: [f32; 4],
    pub right_profile: [f32; 4],
    pub optics: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct LocalLightsUniform {
    /// x = Anzahl.
    pub count: [u32; 4],
    pub lights: [GpuLocalLight; MAX_LOCAL_LIGHTS],
    pub matrices: [[[f32; 4]; 4]; LOCAL_FACES],
    pub profiles: [Profile; 8],
}

impl LocalLight {
    pub fn gpu(&self) -> GpuLocalLight {
        let cos = self
            .cone_angle
            .map_or(-2.0, |a| (a.clamp(0.0, 179.9) * 0.5).to_radians().cos());
        let b = |v: bool| if v { 1.0 } else { 0.0 };
        GpuLocalLight {
            pos_range: self.position.extend(self.range.max(0.0)).to_array(),
            dir_cos: self
                .direction
                .normalize_or(Vec3::NEG_Z)
                .extend(cos)
                .to_array(),
            color_drop: self
                .color
                .max(Vec3::ZERO)
                .extend(self.drop_off.max(0.0))
                .to_array(),
            flags: [b(self.diffuse), b(self.specular), 0.0, 0.0],
            right_profile: self.right.extend(0.).to_array(),
            optics: [
                self.scattering.clamp(0., 100.),
                if self.scatter_angle > 0. {
                    (self.scatter_angle.min(179.) * 0.5).to_radians().cos()
                } else {
                    cos
                },
                self.shadow_bias.clamp(0., 0.05),
                self.shadow_far.min(self.range),
            ],
        }
    }

    /// Trägt das Licht überhaupt bei (Reichweite, Farbe, diffus oder spiegelnd)?
    fn contributes(&self) -> bool {
        self.range > 0.0 && self.color.max_element() > 0.0 && (self.diffuse || self.specular)
    }
}

/// Wählt die Lichter fürs aktuelle Bild: sichtbare Reichweite, nächste zur Kamera zuerst.
pub fn select(lights: &[LocalLight], frustum: &Frustum, eye: Vec3) -> LocalLightsUniform {
    let mut cand: Vec<(f32, &LocalLight)> = lights
        .iter()
        .filter(|l| l.contributes() && frustum.intersects_sphere(l.position, l.range))
        .map(|l| {
            (
                (l.position.distance(eye) - l.range).max(0.0) + l.position.distance(eye) * 1e-3,
                l,
            )
        })
        .collect();
    cand.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut u = LocalLightsUniform::zeroed();
    let mut profiles = Vec::new();
    for (i, (_, l)) in cand.iter().take(MAX_LOCAL_LIGHTS).enumerate() {
        u.lights[i] = l.gpu();
        if l.cast_shadow {
            u.lights[i].flags[2] = -1.;
        }
        if l.scattering > 0. {
            u.count[2] += 1;
        }
        if let Some(p) = &l.profile {
            let index = profiles
                .iter()
                .position(|v| v == p)
                .unwrap_or(profiles.len());
            if index < u.profiles.len() {
                if index == profiles.len() {
                    profiles.push(p.clone());
                    u.profiles[index] = **p;
                }
                u.lights[i].right_profile[3] = (index + 1) as f32;
            }
        }
    }
    u.count[0] = cand.len().min(MAX_LOCAL_LIGHTS) as u32;
    u
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;

    fn frustum() -> Frustum {
        let proj = crate::perspective_reverse_z(60f32.to_radians(), 1.0, 0.1);
        Frustum::from_view_proj(proj * Mat4::look_at_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y))
    }

    fn point(z: f32, range: f32) -> LocalLight {
        LocalLight {
            position: Vec3::new(0.0, 0.0, z),
            direction: Vec3::NEG_Z,
            color: Vec3::ONE,
            range,
            cone_angle: None,
            drop_off: 5.0,
            diffuse: true,
            specular: true,
            right: Vec3::X,
            profile: None,
            scattering: 0.,
            scatter_angle: 0.,
            cast_shadow: false,
            shadow_bias: 0.0012,
            shadow_far: range,
        }
    }

    #[test]
    fn preview_preserves_spot_shadows_and_skips_point_faces() {
        let mut p = point(-3., 12.);
        p.cast_shadow = true;
        p.scattering = 1.;
        let spot = LocalLight { cone_angle: Some(98.), drop_off: 3., ..p.clone() };
        let mut u = select(&[p, spot], &frustum(), Vec3::ZERO);
        let mut full = u;
        assert_eq!(full.shadow_faces(true).len(), 7);
        u.ge_preview();
        assert_eq!(u.shadow_faces(true).len(), 1);
        assert_eq!(u.count[2], 0);
        assert!((u.lights[1].flags[3] - 19.6f32.to_radians().cos()).abs() < 1e-5);
    }

    #[test]
    fn selects_visible_lights_nearest_first() {
        let lights = [
            point(-50.0, 5.0),
            point(-10.0, 5.0),
            point(40.0, 5.0),
            LocalLight {
                range: 0.0,
                ..point(-5.0, 0.0)
            },
        ];
        let u = select(&lights, &frustum(), Vec3::ZERO);
        assert_eq!(
            u.count[0], 2,
            "hinter der Kamera und ohne Reichweite fallen weg"
        );
        assert_eq!(u.lights[0].pos_range, [0.0, 0.0, -10.0, 5.0]);
        assert_eq!(u.lights[1].pos_range, [0.0, 0.0, -50.0, 5.0]);
        // Reichweite reicht ins Bild: Licht knapp hinter der Kamera zählt
        assert_eq!(
            select(&[point(3.0, 10.0)], &frustum(), Vec3::ZERO).count[0],
            1
        );
    }

    #[test]
    fn caps_the_number_of_lights() {
        let many: Vec<_> = (0..200).map(|i| point(-1.0 - i as f32, 2.0)).collect();
        let u = select(&many, &frustum(), Vec3::ZERO);
        assert_eq!(u.count[0] as usize, MAX_LOCAL_LIGHTS);
        assert_eq!(u.lights[0].pos_range[2], -1.0);
    }

    #[test]
    fn spot_cone_is_cosine_of_half_angle() {
        let s = LocalLight {
            cone_angle: Some(120.0),
            ..point(0.0, 1.0)
        }
        .gpu();
        assert!((s.dir_cos[3] - 0.5).abs() < 1e-6);
        assert_eq!(point(0.0, 1.0).gpu().dir_cos[3], -2.0);
        assert_eq!(
            std::mem::size_of::<LocalLightsUniform>(),
            16 + 96 * MAX_LOCAL_LIGHTS + LOCAL_FACES * 64 + 8 * 1024
        );
    }
}
