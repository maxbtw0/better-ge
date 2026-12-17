//! Editor-Kamera und Navigationsschemata – reine Funktionen, ohne egui (testbar).
//!
//! Konvention: Y oben, rechtshändig, `yaw = 0` blickt entlang -Z, positiver `pitch` blickt nach oben.

use render::glam::{Mat4, Vec2, Vec3};
use render::CameraParams;
use serde::{Deserialize, Serialize};

/// Steuerungsschema des Viewports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NavScheme {
    /// RMB halten = Umsehen (+ WASD/QE fliegen), Mausrad = in Blickrichtung bewegen.
    #[default]
    Giants,
    /// MMB = Orbit, Shift+MMB = Pan, Mausrad = Zoom.
    Blender,
}

impl NavScheme {
    pub fn label(self) -> &'static str {
        match self {
            Self::Giants => "GIANTS",
            Self::Blender => "Blender",
        }
    }
}

const MAX_PITCH: f32 = 89.0 * std::f32::consts::PI / 180.0;
const MIN_ORBIT: f32 = 0.05;
const MAX_ORBIT: f32 = 20_000.0;

#[derive(Clone, Copy)]
pub struct CameraField {
    pub name: &'static str,
    pub label: &'static str,
    pub default: f64,
    pub min: f64,
    pub max: f64,
    pub speed: f64,
}

pub const FOV: CameraField = CameraField { name: "fov", label: "Sichtfeld", default: 60.0, min: 1.0, max: 180.0, speed: 0.1 };
pub const NEAR: CameraField = CameraField { name: "nearClip", label: "Near Clip", default: 0.01, min: 0.01, max: 65535.0, speed: 0.01 };
pub const FAR: CameraField = CameraField { name: "farClip", label: "Far Clip", default: 1000.0, speed: 1.0, ..NEAR };
pub const HEIGHT: CameraField = CameraField { name: "orthographicHeight", label: "Ortho. Höhe", default: 1.0, min: 1.0, max: 10000.0, speed: 0.1 };

impl CameraField {
    pub fn validate(self, v: f64) -> f64 {
        if v.is_finite() { v.clamp(self.min, self.max) } else { self.default }
    }

    pub fn read(self, map: &scene::MapDocument, n: scene::NodeId) -> f64 {
        self.validate(map.document().get_raw(n, self.name).and_then(|v| v.parse().ok()).unwrap_or(self.default))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorCamera {
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    #[serde(default)]
    pub roll: f32,
    /// Abstand zum Orbit-Drehpunkt (Blender-Schema) entlang der Blickrichtung.
    pub orbit_distance: f32,
    pub fov_y: f32,
    pub near: f32,
    pub far: f32,
    pub orthographic: bool,
    pub ortho_height: f32,
}

impl Default for EditorCamera {
    fn default() -> Self {
        let mut c = Self {
            position: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            orbit_distance: 120.0,
            fov_y: 60f32.to_radians(),
            near: NEAR.default as f32,
            far: FAR.default as f32,
            orthographic: false,
            ortho_height: HEIGHT.default as f32,
        };
        c.look_at(Vec3::splat(20.0), Vec3::ZERO);
        c
    }
}

impl EditorCamera {
    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(-sy * cp, sp, -cy * cp)
    }

    pub fn right(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let right = Vec3::new(cy, 0.0, -sy);
        let (s, c) = self.roll.sin_cos();
        right * c + right.cross(self.forward()) * s
    }

    pub fn up(&self) -> Vec3 {
        self.right().cross(self.forward())
    }

    pub fn pivot(&self) -> Vec3 {
        self.position + self.forward() * self.orbit_distance
    }

    /// Setzt Position und Blickrichtung auf ein Ziel; der Orbit-Drehpunkt wird das Ziel.
    pub fn look_at(&mut self, eye: Vec3, target: Vec3) {
        let d = target - eye;
        let len = d.length();
        if len < 1e-6 {
            self.position = eye;
            return;
        }
        let f = d / len;
        self.position = eye;
        self.pitch = f.y.clamp(-1.0, 1.0).asin().clamp(-MAX_PITCH, MAX_PITCH);
        self.yaw = (-f.x).atan2(-f.z);
        self.roll = 0.0;
        self.orbit_distance = len.clamp(MIN_ORBIT, MAX_ORBIT);
    }

    pub fn view(&self) -> Mat4 {
        Mat4::look_to_rh(self.position, self.forward(), self.up())
    }

    pub fn read_projection(&mut self, map: &scene::MapDocument, n: scene::NodeId) -> bool {
        let before = *self;
        // At precisely 180 degrees a perspective projection collapses to zero.
        self.fov_y = (FOV.read(map, n) as f32).min(179.99).to_radians();
        self.near = NEAR.read(map, n) as f32;
        self.far = FAR.read(map, n) as f32;
        self.orthographic = map.document().get_raw(n, "orthographic") == Some("true");
        self.ortho_height = HEIGHT.read(map, n) as f32;
        *self != before
    }

    pub fn proj(&self, aspect: f32) -> Mat4 {
        let aspect = aspect.max(1e-6);
        let far = self.far.max(self.near + 0.01);
        // Swap the depth limits for reverse Z (near = 1, far = 0).
        if self.orthographic {
            let h = self.ortho_height * 0.5;
            Mat4::orthographic_rh(-h * aspect, h * aspect, -h, h, far, self.near)
        } else {
            Mat4::perspective_rh(self.fov_y, aspect, far, self.near)
        }
    }

    pub fn params(&self, aspect: f32) -> CameraParams {
        CameraParams { view: self.view(), proj: self.proj(aspect), position: self.position }
    }

    /// Umsehen (Kamera dreht um sich selbst). `delta` in Pixeln, `sensitivity` in rad/Pixel.
    pub fn look(&mut self, delta: Vec2, sensitivity: f32) {
        self.yaw -= delta.x * sensitivity;
        self.pitch = (self.pitch - delta.y * sensitivity).clamp(-MAX_PITCH, MAX_PITCH);
        self.yaw = wrap_angle(self.yaw);
    }

    /// Fliegen in Kamerakoordinaten: x = rechts, y = Welt-oben, z = vorwärts. Die Richtung wird
    /// normalisiert, `distance` ist die zurückgelegte Strecke.
    pub fn fly(&mut self, local_dir: Vec3, distance: f32) {
        let dir = self.right() * local_dir.x + Vec3::Y * local_dir.y + self.forward() * local_dir.z;
        if let Some(n) = dir.try_normalize() {
            self.position += n * distance;
        }
    }

    /// In Blickrichtung bewegen (GIANTS-Mausrad). Der Orbit-Drehpunkt wandert mit.
    pub fn dolly(&mut self, distance: f32) {
        self.position += self.forward() * distance;
    }

    /// Orbit um den Drehpunkt (Blender-MMB).
    pub fn orbit(&mut self, delta: Vec2, sensitivity: f32) {
        let pivot = self.pivot();
        self.look(delta, sensitivity);
        self.position = pivot - self.forward() * self.orbit_distance;
    }

    /// Verschieben parallel zur Bildebene, sodass der Drehpunkt dem Mauszeiger folgt.
    pub fn pan(&mut self, delta: Vec2, viewport_height_px: f32) {
        let height = if self.orthographic { self.ortho_height } else { 2.0 * self.orbit_distance * (self.fov_y * 0.5).tan() };
        let world_per_px = height / viewport_height_px.max(1.0);
        self.position += (-self.right() * delta.x + self.up() * delta.y) * world_per_px;
    }

    /// Zoom zum Drehpunkt (Blender-Mausrad). Positive `notches` = näher heran.
    pub fn zoom(&mut self, notches: f32) {
        let pivot = self.pivot();
        if self.orthographic {
            self.ortho_height = (self.ortho_height * 0.85f32.powf(notches)).clamp(0.01, 100000.0);
            return;
        }
        self.orbit_distance = (self.orbit_distance * 0.85f32.powf(notches)).clamp(MIN_ORBIT, MAX_ORBIT);
        self.position = pivot - self.forward() * self.orbit_distance;
    }
}

impl EditorCamera {
    /// Strahl durch einen Punkt in NDC (`x`, `y` ∈ [-1, 1], y nach oben).
    pub fn ray(&self, ndc: Vec2, aspect: f32) -> crate::picking::Ray {
        if self.orthographic {
            let offset = (self.right() * ndc.x * aspect + self.up() * ndc.y) * (self.ortho_height * 0.5);
            return crate::picking::Ray { origin: self.position + offset, dir: self.forward() };
        }
        let th = (self.fov_y * 0.5).tan();
        let dir = self.forward() + self.right() * (ndc.x * th * aspect) + self.up() * (ndc.y * th);
        crate::picking::Ray { origin: self.position, dir: dir.normalize() }
    }

    /// Übernimmt die i3d-Kamera `persp` (translation, rotation in Grad, R = Rz·Ry·Rx, Blick entlang lokal −Z).
    pub fn set_from_persp(&mut self, translation: Vec3, rotation_deg: Vec3) {
        self.position = translation;
        (self.yaw, self.pitch, self.roll) = scene::math::rotation_matrix(rotation_deg).to_euler(render::glam::EulerRot::YXZ);
    }

    /// Editor-Kamera als i3d-Werte (translation, rotation in Grad).
    pub fn to_persp(self) -> (Vec3, Vec3) {
        let r = render::glam::Mat3::from_euler(render::glam::EulerRot::YXZ, self.yaw, self.pitch, self.roll);
        // +0.0 macht aus -0 eine 0 (GE-Format schreibt sonst "-0")
        (self.position + Vec3::ZERO, scene::math::euler_xyz_deg(&r) + Vec3::ZERO)
    }

    /// Rückt die Kamera so, dass die Kugel (Zentrum, Radius) formatfüllend im Bild liegt (Blickrichtung bleibt).
    pub fn focus(&mut self, center: Vec3, radius: f32) {
        let r = radius.max(0.5);
        let dist = (r / (self.fov_y * 0.5).sin() * 1.1).clamp(MIN_ORBIT, MAX_ORBIT);
        self.position = center - self.forward() * dist;
        self.orbit_distance = dist;
        if self.orthographic { self.ortho_height = 2.2 * r; }
    }
}

fn wrap_angle(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}

/// Momentaufnahme der für die Navigation relevanten Eingaben eines Frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NavInput {
    /// Mausbewegung in Pixeln seit dem letzten Frame.
    pub mouse_delta: Vec2,
    pub rmb_down: bool,
    pub mmb_down: bool,
    pub shift: bool,
    /// Mausrad in "Rasten" (positiv = vom Nutzer weg/nach oben gedreht).
    pub wheel_notches: f32,
    /// WASD / QE als Achsen: x = rechts(D)-links(A), y = hoch(E)-runter(Q), z = vor(W)-zurück(S).
    pub move_axes: Vec3,
    pub dt: f32,
    pub viewport_height_px: f32,
}

/// Navigationseinstellungen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavSettings {
    pub scheme: NavScheme,
    /// Fluggeschwindigkeit in m/s ("Nav. Geschwindigkeit").
    pub speed: f32,
    /// rad/Pixel.
    pub look_sensitivity: f32,
    /// Ansicht → Framed Rotate: RMB-Ziehen ohne Flugtasten dreht um den gerahmten Punkt (F).
    pub framed_rotate: bool,
}

impl Default for NavSettings {
    fn default() -> Self {
        Self { scheme: NavScheme::Giants, speed: 30.0, look_sensitivity: 0.0035, framed_rotate: false }
    }
}

/// Ergebnis eines Navigationsschritts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavOutcome {
    /// Die Kamera hat sich bewegt.
    pub moved: bool,
    /// Es läuft eine kontinuierliche Bewegung (z. B. Taste gehalten) → weiter neu zeichnen.
    pub continuous: bool,
}

/// Wendet die Eingaben gemäß Schema auf die Kamera an.
pub fn apply_navigation(cam: &mut EditorCamera, nav: &NavSettings, input: &NavInput) -> NavOutcome {
    let before = *cam;
    let mut continuous = false;
    match nav.scheme {
        NavScheme::Giants => {
            if input.rmb_down {
                if nav.framed_rotate && input.move_axes == Vec3::ZERO {
                    cam.orbit(input.mouse_delta, nav.look_sensitivity);
                } else {
                    cam.look(input.mouse_delta, nav.look_sensitivity);
                }
                if input.move_axes != Vec3::ZERO {
                    let boost = if input.shift { 3.0 } else { 1.0 };
                    cam.fly(input.move_axes, nav.speed * boost * input.dt.min(0.1));
                    continuous = true;
                }
            }
            if input.wheel_notches != 0.0 {
                // Eine Raste bewegt um 1/10 der Navigationsgeschwindigkeit (in m).
                if cam.orthographic {
                    cam.zoom(input.wheel_notches);
                } else {
                    cam.dolly(input.wheel_notches * nav.speed * 0.1);
                }
            }
        }
        NavScheme::Blender => {
            if input.mmb_down {
                if input.shift {
                    cam.pan(input.mouse_delta, input.viewport_height_px);
                } else {
                    cam.orbit(input.mouse_delta, nav.look_sensitivity);
                }
            }
            if input.wheel_notches != 0.0 {
                cam.zoom(input.wheel_notches);
            }
        }
    }
    NavOutcome { moved: *cam != before, continuous }
}

/// Stufen der Navigationsgeschwindigkeit (Statusleiste +/-).
pub const SPEED_STEPS: [f32; 16] =
    [0.5, 1.0, 2.0, 3.0, 5.0, 10.0, 15.0, 20.0, 30.0, 50.0, 75.0, 100.0, 150.0, 250.0, 500.0, 1000.0];

/// Nächste Geschwindigkeitsstufe nach oben (`up`) bzw. unten.
pub fn step_speed(current: f32, up: bool) -> f32 {
    if up {
        SPEED_STEPS.iter().copied().find(|&s| s > current + 1e-3).unwrap_or(SPEED_STEPS[SPEED_STEPS.len() - 1])
    } else {
        SPEED_STEPS.iter().rev().copied().find(|&s| s < current - 1e-3).unwrap_or(SPEED_STEPS[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f32 = 1e-4;

    fn cam_at_origin() -> EditorCamera {
        EditorCamera { position: Vec3::ZERO, yaw: 0.0, pitch: 0.0, orbit_distance: 10.0, ..Default::default() }
    }

    #[test]
    fn default_orientation_looks_down_negative_z() {
        let c = cam_at_origin();
        assert!(c.forward().abs_diff_eq(Vec3::NEG_Z, EPS));
        assert!(c.right().abs_diff_eq(Vec3::X, EPS));
        assert!(c.up().abs_diff_eq(Vec3::Y, EPS));
    }

    #[test]
    fn basis_is_orthonormal_for_any_angles() {
        for (yaw, pitch) in [(0.3, 0.2), (-2.0, 1.2), (3.0, -1.4)] {
            let c = EditorCamera { yaw, pitch, ..cam_at_origin() };
            let (f, r, u) = (c.forward(), c.right(), c.up());
            assert!((f.length() - 1.0).abs() < EPS && (r.length() - 1.0).abs() < EPS && (u.length() - 1.0).abs() < EPS);
            assert!(f.dot(r).abs() < EPS && f.dot(u).abs() < EPS && r.dot(u).abs() < EPS);
            assert!(u.y >= 0.0, "Kamera steht nie auf dem Kopf");
        }
    }

    #[test]
    fn view_matrix_maps_forward_to_negative_z() {
        let mut c = cam_at_origin();
        c.look_at(Vec3::new(10.0, 5.0, 3.0), Vec3::new(-4.0, 0.0, 1.0));
        let p = c.view().transform_point3(c.position + c.forward() * 7.0);
        assert!(p.abs_diff_eq(Vec3::new(0.0, 0.0, -7.0), 1e-3), "{p:?}");
    }

    #[test]
    fn look_at_points_at_target_and_sets_pivot() {
        let mut c = cam_at_origin();
        let target = Vec3::new(3.0, -2.0, -8.0);
        c.look_at(Vec3::new(1.0, 4.0, 2.0), target);
        assert!(c.pivot().abs_diff_eq(target, 1e-3));
    }

    #[test]
    fn pitch_is_clamped() {
        let mut c = cam_at_origin();
        c.look(Vec2::new(0.0, -100_000.0), 0.01);
        assert!(c.pitch <= MAX_PITCH + EPS);
        c.look(Vec2::new(0.0, 100_000.0), 0.01);
        assert!(c.pitch >= -MAX_PITCH - EPS);
    }

    #[test]
    fn mouse_right_turns_right() {
        let mut c = cam_at_origin();
        c.look(Vec2::new(100.0, 0.0), 0.005);
        // Blick dreht von -Z Richtung +X.
        assert!(c.forward().x > 0.0);
        let mut c = cam_at_origin();
        c.look(Vec2::new(0.0, -100.0), 0.005);
        assert!(c.forward().y > 0.0, "Maus nach oben = nach oben schauen");
    }

    #[test]
    fn orbit_keeps_pivot_and_distance() {
        let mut c = cam_at_origin();
        c.look_at(Vec3::new(5.0, 5.0, 5.0), Vec3::new(1.0, 0.0, -2.0));
        let pivot = c.pivot();
        let dist = c.orbit_distance;
        c.orbit(Vec2::new(140.0, -60.0), 0.004);
        assert!(c.pivot().abs_diff_eq(pivot, 1e-3));
        assert!((c.position.distance(pivot) - dist).abs() < 1e-3);
    }

    #[test]
    fn zoom_moves_towards_pivot_and_is_clamped() {
        let mut c = cam_at_origin();
        let pivot = c.pivot();
        c.zoom(1.0);
        assert!((c.orbit_distance - 8.5).abs() < EPS);
        assert!(c.pivot().abs_diff_eq(pivot, 1e-3));
        c.zoom(10_000.0);
        assert!((c.orbit_distance - MIN_ORBIT).abs() < EPS);
    }

    #[test]
    fn pan_moves_pivot_in_view_plane() {
        let mut c = cam_at_origin();
        c.pan(Vec2::new(100.0, 0.0), 1000.0);
        // Maus nach rechts zieht die Welt mit → Kamera bewegt sich nach links.
        assert!(c.position.x < 0.0);
        assert!(c.position.y.abs() < EPS && c.position.z.abs() < EPS);
        // Ein Pixel am Drehpunkt entspricht genau world_per_px.
        let expected = 2.0 * 10.0 * (c.fov_y * 0.5).tan() / 1000.0 * 100.0;
        assert!((c.position.x + expected).abs() < 1e-4);
    }

    #[test]
    fn giants_wasd_requires_rmb() {
        let nav = NavSettings { speed: 10.0, ..Default::default() };
        let mut c = cam_at_origin();
        let mut input = NavInput { move_axes: Vec3::Z, dt: 0.05, viewport_height_px: 600.0, ..Default::default() };
        assert!(!apply_navigation(&mut c, &nav, &input).moved);
        input.rmb_down = true;
        let out = apply_navigation(&mut c, &nav, &input);
        assert!(out.moved && out.continuous);
        assert!(c.position.abs_diff_eq(Vec3::new(0.0, 0.0, -0.5), EPS), "{:?}", c.position);
    }

    #[test]
    fn giants_q_e_move_along_world_up() {
        let nav = NavSettings { speed: 4.0, ..Default::default() };
        let mut c = EditorCamera { pitch: -0.7, ..cam_at_origin() };
        let input = NavInput { rmb_down: true, move_axes: Vec3::Y, dt: 1.0 / 20.0, ..Default::default() };
        apply_navigation(&mut c, &nav, &input);
        assert!(c.position.abs_diff_eq(Vec3::new(0.0, 0.2, 0.0), EPS));
    }

    #[test]
    fn giants_wheel_moves_along_view() {
        let nav = NavSettings { speed: 30.0, ..Default::default() };
        let mut c = cam_at_origin();
        let input = NavInput { wheel_notches: 2.0, ..Default::default() };
        apply_navigation(&mut c, &nav, &input);
        assert!(c.position.abs_diff_eq(Vec3::new(0.0, 0.0, -6.0), EPS));
    }

    #[test]
    fn large_dt_is_clamped() {
        let nav = NavSettings { speed: 10.0, ..Default::default() };
        let mut c = cam_at_origin();
        let input = NavInput { rmb_down: true, move_axes: Vec3::Z, dt: 5.0, ..Default::default() };
        apply_navigation(&mut c, &nav, &input);
        assert!((c.position.length() - 1.0).abs() < EPS, "Hänger dürfen keinen Kamerasprung auslösen");
    }

    #[test]
    fn blender_scheme_ignores_rmb_and_uses_mmb() {
        let nav = NavSettings { scheme: NavScheme::Blender, ..Default::default() };
        let mut c = cam_at_origin();
        let rmb = NavInput { rmb_down: true, mouse_delta: Vec2::new(50.0, 0.0), move_axes: Vec3::Z, dt: 0.1, ..Default::default() };
        assert!(!apply_navigation(&mut c, &nav, &rmb).moved);
        let pivot = c.pivot();
        let mmb = NavInput { mmb_down: true, mouse_delta: Vec2::new(50.0, 20.0), ..Default::default() };
        assert!(apply_navigation(&mut c, &nav, &mmb).moved);
        assert!(c.pivot().abs_diff_eq(pivot, 1e-3));
        let pan = NavInput { mmb_down: true, shift: true, mouse_delta: Vec2::new(0.0, 30.0), viewport_height_px: 500.0, ..Default::default() };
        apply_navigation(&mut c, &nav, &pan);
        assert!(!c.pivot().abs_diff_eq(pivot, 1e-3));
    }

    #[test]
    fn speed_steps() {
        assert_eq!(step_speed(30.0, true), 50.0);
        assert_eq!(step_speed(30.0, false), 20.0);
        assert_eq!(step_speed(1000.0, true), 1000.0);
        assert_eq!(step_speed(0.5, false), 0.5);
        assert_eq!(step_speed(42.0, false), 30.0);
    }

    #[test]
    fn center_ray_is_forward_and_corner_ray_is_on_frustum_edge() {
        let mut c = cam_at_origin();
        c.look_at(Vec3::new(1.0, 2.0, 3.0), Vec3::new(-5.0, 0.0, -2.0));
        let r = c.ray(Vec2::ZERO, 1.5);
        assert!(r.dir.abs_diff_eq(c.forward(), 1e-5));
        assert_eq!(r.origin, c.position);
        // Ein Punkt auf dem Strahl durch die rechte obere Ecke projiziert auf NDC (1, 1).
        let ray = c.ray(Vec2::new(1.0, 1.0), 1.5);
        let p = c.proj(1.5) * c.view() * (ray.origin + ray.dir * 10.0).extend(1.0);
        assert!((p.x / p.w - 1.0).abs() < 1e-3 && (p.y / p.w - 1.0).abs() < 1e-3, "{p:?}");
    }

    #[test]
    fn persp_roundtrip_matches_map_us_camera() {
        // mapUS: rotation="-23.8101 65.4774 1.28564e-06"
        let mut c = cam_at_origin();
        let rot = Vec3::new(-23.8101, 65.4774, 1.28564e-06);
        c.set_from_persp(Vec3::new(-491.341, 91.8175, -336.652), rot);
        assert!((c.pitch.to_degrees() - rot.x).abs() < 1e-3);
        assert!((c.yaw.to_degrees() - rot.y).abs() < 1e-3);
        let (t, r) = c.to_persp();
        assert!(t.abs_diff_eq(Vec3::new(-491.341, 91.8175, -336.652), 1e-3));
        assert!(r.abs_diff_eq(Vec3::new(rot.x, rot.y, 0.0), 1e-3), "{r:?}");
        // Blickrichtung aus der i3d-Rotation = Editor-Blickrichtung
        let fwd = scene::math::rotation_matrix(r) * Vec3::NEG_Z;
        assert!(fwd.abs_diff_eq(c.forward(), 1e-5));
        let straight = EditorCamera { yaw: 0.0, pitch: -0.4, ..cam_at_origin() };
        let r = straight.to_persp().1;
        assert!(!r.y.is_sign_negative() && !r.z.is_sign_negative(), "keine -0: {r:?}");
    }

    #[test]
    fn focus_frames_sphere() {
        let mut c = cam_at_origin();
        c.focus(Vec3::new(0.0, 0.0, -100.0), 10.0);
        assert!(c.pivot().abs_diff_eq(Vec3::new(0.0, 0.0, -100.0), 1e-3));
        let d = c.position.distance(Vec3::new(0.0, 0.0, -100.0));
        assert!(d > 10.0 / (c.fov_y * 0.5).sin());
    }

    #[test]
    fn camera_input_limits_and_live_projection() {
        for (field, min, max) in [(FOV, 1.0, 180.0), (NEAR, 0.01, 65535.0), (FAR, 0.01, 65535.0), (HEIGHT, 1.0, 10000.0)] {
            assert_eq!(field.validate(0.0), min);
            assert_eq!(field.validate(-1.0), min);
            assert_eq!(field.validate(100000.0), max);
            assert_eq!(field.validate(f64::NAN), field.default);
        }
        let mut map = crate::render_sync::tests::doc(r#"<i3D><Scene><Camera name="persp" nodeId="1"/></Scene></i3D>"#);
        let node = map.persp_camera().unwrap();
        let mut active = crate::active_camera::ActiveCamera::default();
        let mut c = cam_at_origin();
        active.sync(&mut map, &mut c);
        assert_eq!((c.fov_y, c.near, c.far, c.orthographic, c.ortho_height), (60f32.to_radians(), 0.01, 1000.0, false, 1.0));
        for (key, value) in [("fov", "180"), ("nearClip", "2"), ("farClip", "300"), ("orthographicHeight", "12")] {
            map.execute(scene::Command::SetAttribute { node, name: key.into(), value: Some(value.into()) }).unwrap();
        }
        assert!(active.sync(&mut map, &mut c));
        assert!(c.proj(2.0).x_axis.x > 0.0);
        assert_eq!((c.near, c.far), (2.0, 300.0));
        for ortho in [false, true] {
            if ortho {
                map.execute(scene::Command::SetAttribute { node, name: "orthographic".into(), value: Some("true".into()) }).unwrap();
                assert!(active.sync(&mut map, &mut c));
            }
            assert_eq!(c.orthographic, ortho);
            let p = c.proj(2.0);
            assert!((p.project_point3(Vec3::NEG_Z * c.near).z - 1.0).abs() < 1e-5);
            assert!(p.project_point3(Vec3::NEG_Z * c.far).z.abs() < 1e-5);
        }
        let ray = c.ray(Vec2::ONE, 2.0);
        assert_eq!(ray.origin, Vec3::new(12.0, 6.0, 0.0));
        assert_eq!(ray.dir, Vec3::NEG_Z);
        assert!(map.undo());
        assert!(active.sync(&mut map, &mut c));
        assert!(!c.orthographic);
    }

    #[test]
    fn projection_uses_reverse_z() {
        let c = cam_at_origin();
        let clip = c.proj(1.0) * Vec3::new(0.0, 0.0, -c.near).extend(1.0);
        assert!((clip.z / clip.w - 1.0).abs() < 1e-4);
    }

    #[test]
    fn framed_rotate_orbits_around_the_framed_point() {
        let mut cam = cam_at_origin();
        cam.focus(Vec3::new(0.0, 0.0, -20.0), 2.0);
        let pivot = cam.pivot();
        let nav = NavSettings { framed_rotate: true, ..Default::default() };
        let input = NavInput { rmb_down: true, mouse_delta: Vec2::new(120.0, 0.0), dt: 0.016, ..Default::default() };
        apply_navigation(&mut cam, &nav, &input);
        assert!(cam.pivot().abs_diff_eq(pivot, 1e-3), "Drehpunkt bleibt: {} vs {}", cam.pivot(), pivot);
        assert!(cam.position.distance(pivot) > 1.0);
        let mut free = cam_at_origin();
        free.focus(Vec3::new(0.0, 0.0, -20.0), 2.0);
        let start = free.position;
        apply_navigation(&mut free, &NavSettings::default(), &input);
        assert!(free.position.abs_diff_eq(start, 1e-4), "ohne Framed Rotate dreht die Kamera auf der Stelle");
    }

}
