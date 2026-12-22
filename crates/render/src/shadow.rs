//! Sonnenschatten: Cascaded Shadow Maps – reine Mathematik (GPU-frei, testbar).
//!
//! - Aufteilung der Sichtweite in [`CASCADES`] Kaskaden (logarithmisch/linear gemischt wie GIANTS
//!   `shadowMapSplitDistancesParameter`).
//! - Je Kaskade eine orthografische Lichtprojektion um die **Bounding-Sphere** des Frustum-Abschnitts. Der Radius
//!   hängt nur von FOV/Seitenverhältnis/Abschnitt ab → Größe ändert sich beim Drehen nicht; das Zentrum wird im
//!   Lichtraum auf ganze Shadow-Map-Texel gerastet (kein Flimmern beim Bewegen).
//! - Caster-Culling im Lichtraum: Box der Kaskade, zur Sonne hin um `extrusion` verlängert.
//!
//! Konventionen: `sun_dir` = Richtung **zur** Sonne (normiert). Lichtraum-Tiefe wie wgpu-Standard 0 (zur Sonne)
//! … 1 (von der Sonne weg), Vergleich `LessEqual` = beleuchtet.

use glam::{Mat3, Mat4, Vec3, Vec4, Vec4Swizzles};

/// Anzahl Kaskaden (fest; Shader und Uniform-Layout sind darauf ausgelegt).
pub const CASCADES: usize = 4;

/// Darstellungsoptionen der Schatten.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowSettings {
    pub split_lambda: f32,
    pub split_count: usize,
    pub extrusion: f32,
    pub light_far: f32,
    pub enabled: bool,
    /// Kantenlänge einer Kaskade in Texeln.
    pub resolution: u32,
    /// Schattendistanz (m, Ende der letzten Kaskade).
    pub distance: f32,
    /// Foliage wirft Schatten (nur nahe Kaskaden, kostet).
    pub foliage: bool,
}

impl Default for ShadowSettings {
    fn default() -> Self {
        Self { enabled: true, resolution: 2048, distance: 400.0, foliage: false,
            split_lambda: SPLIT_LAMBDA, split_count: CASCADES, extrusion: EXTRUSION, light_far: f32::INFINITY }
    }
}

/// Mischung log/linear der Kaskadengrenzen (GIANTS-Sonne in mapUS: `shadowMapSplitDistancesParameter="0.9"`).
pub const SPLIT_LAMBDA: f32 = 0.9;
/// Verlängerung der Lichtbox zur Sonne hin (Caster außerhalb des Sichtbereichs; GIANTS `shadowExtrusionDistance`
/// 200 m, hier großzügiger wegen Hängen).
pub const EXTRUSION: f32 = 400.0;

/// Rand je Kaskade (Anteil am Radius). Ferne Kaskaden bleiben gültig, solange der Blick darin bleibt
/// ([`Cascade::covers`]), und müssen nicht bei jeder Kamerabewegung neu gezeichnet werden.
pub const MARGIN: [f32; CASCADES] = [0.0, 0.1, 0.15, 0.15];

/// Kaskadengrenzen `[near, s1, …, far]` (Länge `n + 1`), Abstände entlang der Blickrichtung.
pub fn cascade_splits(near: f32, far: f32, n: usize, lambda: f32) -> Vec<f32> {
    let near = near.max(1e-3);
    let far = far.max(near * 1.001);
    (0..=n)
        .map(|i| {
            if i == 0 {
                return near;
            }
            if i == n {
                return far;
            }
            let t = i as f32 / n as f32;
            let log = near * (far / near).powf(t);
            let lin = near + (far - near) * t;
            lambda * log + (1.0 - lambda) * lin
        })
        .collect()
}

/// Bounding-Sphere eines Frustum-Abschnitts `[n, f]` im Kameraraum: Zentrum auf der Blickachse im Abstand
/// `c`, Radius `r`. `tan_x`/`tan_y` = halbe Öffnungstangenten.
pub fn slice_sphere(n: f32, f: f32, tan_x: f32, tan_y: f32) -> (f32, f32) {
    let k2 = tan_x * tan_x + tan_y * tan_y;
    let c = ((n + f) * 0.5 * (1.0 + k2)).min(f);
    let r_far = ((f - c).powi(2) + f * f * k2).sqrt();
    let r_near = ((c - n).powi(2) + n * n * k2).sqrt();
    (c, r_far.max(r_near))
}

/// Rotation Welt → Lichtraum (Blick entlang `-sun_dir`, rechtshändig, ohne Translation).
pub fn light_rotation(sun_dir: Vec3) -> Mat4 {
    let d = sun_dir.normalize_or(Vec3::Y);
    let up = if d.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    Mat4::look_at_rh(Vec3::ZERO, -d, up)
}

/// Eine Kaskade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cascade {
    /// Welt → Clipspace der Shadow Map (Tiefe 0..1).
    pub view_proj: Mat4,
    /// Ende der Kaskade (Abstand entlang der Blickrichtung).
    pub split_far: f32,
    /// Weltgröße eines Shadow-Map-Texels (m).
    pub texel: f32,
    /// Tiefenbereich der Lichtprojektion (m) – Umrechnung Meter → Shadow-Map-Tiefe.
    pub depth_range: f32,
    /// Light-Space-Box für das Caster-Culling (Rotation + min/max inkl. Extrusion).
    pub cull: LightBox,
    /// Bereich, den der aktuelle Blick braucht: [`Self::cull`] ohne Rand, Extrusion zu drei Vierteln.
    pub need: LightBox,
    /// Pseudo-Kameraposition auf der Sonnenseite (für Billboard-Ausrichtung im Shadow-Pass).
    pub light_pos: Vec3,
}

impl Cascade {
    /// Caster unter ~1,5 Texel Radius sind in der Kaskade kaum sichtbar und werden nicht gezeichnet.
    pub fn min_caster_radius(&self) -> f32 {
        self.texel * 1.5
    }

    /// Reicht die mit `self` gezeichnete Shadow Map für den Blick von `wanted`?
    pub fn covers(&self, wanted: &Cascade) -> bool {
        let (have, need) = (&self.cull, &wanted.need);
        self.texel == wanted.texel && have.rot == need.rot && have.min.cmple(need.min).all() && have.max.cmpge(need.max).all()
    }
}

/// Achsenparallele Box im Lichtraum.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightBox {
    pub rot: Mat4,
    pub min: Vec3,
    pub max: Vec3,
}

impl LightBox {
    /// Kugel (Welt) schneidet die Box?
    pub fn intersects_sphere(&self, sphere: Vec4) -> bool {
        let c = self.rot.transform_point3(sphere.xyz());
        let r = sphere.w;
        c.x + r >= self.min.x && c.x - r <= self.max.x && c.y + r >= self.min.y && c.y - r <= self.max.y && c.z + r >= self.min.z && c.z - r <= self.max.z
    }
}

/// Kaskaden für eine Kamera. `view` = Welt → Kameraraum, `proj` = Projektion der Kamera (nur für FOV und
/// Seitenverhältnis), `near` = Beginn der ersten Kaskade.
pub fn cascades(view: &Mat4, proj: &Mat4, near: f32, sun_dir: Vec3, s: &ShadowSettings) -> [Cascade; CASCADES] {
    let tan_x = 1.0 / proj.x_axis.x.abs().max(1e-6);
    let tan_y = 1.0 / proj.y_axis.y.abs().max(1e-6);
    let inv_view = view.inverse();
    let cam_pos = inv_view.w_axis.xyz();
    let fwd = -inv_view.z_axis.xyz().normalize_or(Vec3::NEG_Z);
    let mut splits = cascade_splits(near, s.distance.min(s.light_far).max(near + 1.0), s.split_count.clamp(1, CASCADES), s.split_lambda);
    splits.resize(CASCADES + 1, *splits.last().unwrap());
    let rot = light_rotation(sun_dir);
    let res = s.resolution.max(16) as f32;
    let mut out = [Cascade { view_proj: Mat4::IDENTITY, split_far: 0.0, texel: 0.0, depth_range: 1.0, cull: LightBox { rot, min: Vec3::ZERO, max: Vec3::ZERO }, need: LightBox { rot, min: Vec3::ZERO, max: Vec3::ZERO }, light_pos: Vec3::ZERO }; CASCADES];
    for (i, o) in out.iter_mut().enumerate() {
        let (c, r) = if proj.w_axis.w == 1.0 {
            let half_depth = (splits[i + 1] - splits[i]) * 0.5;
            (splits[i] + half_depth, tan_x.hypot(tan_y).hypot(half_depth))
        } else {
            slice_sphere(splits[i], splits[i + 1], tan_x, tan_y)
        };
        // Radius auf 1/16 m aufrunden: kleinste Rundungsschwankungen ändern die Texelgröße nicht
        let inner = (r * 16.0).ceil() / 16.0;
        let r = (inner * (1.0 + MARGIN[i]) * 16.0).ceil() / 16.0;
        let texel = 2.0 * r / res;
        let center = cam_pos + fwd * c;
        let mut lc = rot.transform_point3(center);
        lc.x = (lc.x / texel).floor() * texel;
        lc.y = (lc.y / texel).floor() * texel;
        let near_z = lc.z + r + s.extrusion; // zur Sonne hin (Lichtraum: +z = zur Sonne)
        let far_z = lc.z - r;
        let ortho = Mat4::orthographic_rh(lc.x - r, lc.x + r, lc.y - r, lc.y + r, -near_z, -far_z);
        o.view_proj = ortho * rot;
        o.split_far = splits[i + 1];
        o.texel = texel;
        o.depth_range = near_z - far_z;
        o.cull = LightBox { rot, min: Vec3::new(lc.x - r, lc.y - r, far_z), max: Vec3::new(lc.x + r, lc.y + r, near_z) };
        o.need = LightBox {
            rot,
            min: Vec3::new(lc.x - inner, lc.y - inner, lc.z - inner),
            max: Vec3::new(lc.x + inner, lc.y + inner, lc.z + inner + 0.75 * s.extrusion),
        };
        o.light_pos = rot.inverse().transform_point3(Vec3::new(lc.x, lc.y, near_z));
    }
    out
}

/// Richtung zur Sonne aus der Weltmatrix eines Richtungslichts: GIANTS-Lichter strahlen entlang ihrer lokalen
/// −Z-Achse, die Sonne liegt also in +Z.
pub fn sun_direction_from_world(world: &Mat4) -> Option<Vec3> {
    let z = Mat3::from_mat4(*world).z_axis;
    (z.length_squared() > 1e-12).then(|| z.normalize())
}

/// GPU-Layout der Schattendaten (Gruppe 0, Binding 3); identisch zu `struct Shadow` in `common.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ShadowUniform {
    pub view_proj: [[[f32; 4]; 4]; CASCADES],
    /// Ende der Kaskaden 0..3 (Blickrichtungs-Abstand).
    pub splits: [f32; 4],
    /// Texelgröße (m) je Kaskade.
    pub texel: [f32; 4],
    /// Tiefen-Bias je Kaskade in Shadow-Map-Tiefe (≈ ½ Texel in Metern).
    pub depth_bias: [f32; 4],
    /// x = aktiv (1), y = Ausblenden ab (m), z = Ausblenden bis (m), w = 1/Auflösung.
    pub params: [f32; 4],
}

impl ShadowUniform {
    pub fn disabled() -> Self {
        Self { view_proj: [Mat4::IDENTITY.to_cols_array_2d(); CASCADES], splits: [0.0; 4], texel: [0.0; 4], depth_bias: [0.0; 4], params: [0.0, 0.0, 1.0, 1.0] }
    }

    pub fn new(c: &[Cascade; CASCADES], s: &ShadowSettings) -> Self {
        let far = c[CASCADES - 1].split_far;
        Self {
            view_proj: c.map(|c| c.view_proj.to_cols_array_2d()),
            splits: c.map(|c| c.split_far),
            texel: c.map(|c| c.texel),
            depth_bias: c.map(|c| 0.5 * c.texel / c.depth_range),
            params: [1.0, far * 0.9, far, 1.0 / s.resolution.max(1) as f32],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::perspective_reverse_z;

    fn cam(pos: Vec3, yaw: f32, pitch: f32) -> (Mat4, Mat4) {
        let r = Mat3::from_rotation_y(yaw) * Mat3::from_rotation_x(pitch);
        let fwd = r * Vec3::NEG_Z;
        (Mat4::look_at_rh(pos, pos + fwd, Vec3::Y), perspective_reverse_z(60f32.to_radians(), 16.0 / 9.0, 0.1))
    }

    fn sun() -> Vec3 {
        Vec3::new(-0.321, 0.734, 0.598)
    }

    #[test]
    fn splits_are_monotonic_and_bounded() {
        let s = cascade_splits(0.1, 400.0, 4, 0.9);
        assert_eq!(s.len(), 5);
        assert_eq!((s[0], s[4]), (0.1, 400.0));
        assert!(s.windows(2).all(|w| w[1] > w[0]), "{s:?}");
        // fast logarithmisch: erste Kaskade deutlich kürzer als ein Viertel
        assert!(s[1] < 30.0, "{s:?}");
    }

    #[test]
    fn slice_sphere_contains_slice_corners() {
        for (n, f) in [(0.1, 10.0), (10.0, 50.0), (100.0, 400.0)] {
            let (tx, ty) = (0.9, 0.55);
            let (c, r) = slice_sphere(n, f, tx, ty);
            for d in [n, f] {
                for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    let p = Vec3::new(sx * tx * d, sy * ty * d, -d);
                    assert!(p.distance(Vec3::new(0.0, 0.0, -c)) <= r + 1e-3);
                }
            }
        }
    }

    /// Jede Kaskade deckt ihren Frustum-Abschnitt vollständig ab (Ecken im Clipraum der Shadow Map, Tiefe 0..1),
    /// und alle Kaskaden zusammen den ganzen Bereich bis zur Schattendistanz.
    #[test]
    fn cascades_cover_view_frustum() {
        let st = ShadowSettings::default();
        for (pos, yaw, pitch) in [(Vec3::new(912.0, 54.0, -40.0), 0.3, -0.2), (Vec3::new(-120.0, 85.0, -160.0), 0.0, -1.5), (Vec3::new(0.0, 300.0, 0.0), 2.0, -0.6)] {
            let (view, proj) = cam(pos, yaw, pitch);
            let cs = cascades(&view, &proj, 0.1, sun(), &st);
            let inv = view.inverse();
            let (tx, ty) = (1.0 / proj.x_axis.x, 1.0 / proj.y_axis.y);
            let mut prev = 0.1;
            for c in &cs {
                for d in [prev, c.split_far] {
                    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (0.0, 0.0)] {
                        let w = inv.transform_point3(Vec3::new(sx * tx * d, sy * ty * d, -d));
                        let p = c.view_proj.project_point3(w);
                        assert!(p.x.abs() <= 1.0 && p.y.abs() <= 1.0 && (0.0..=1.0).contains(&p.z), "Ecke {w} → {p}");
                        assert!(c.cull.intersects_sphere(w.extend(0.0)));
                    }
                }
                prev = c.split_far;
            }
            assert_eq!(cs[CASCADES - 1].split_far, st.distance);
        }
    }

    /// Ferne Kaskaden überstehen kleine Bewegungen; sobald eine nicht mehr als ausreichend gilt, wird neu gezeichnet.
    /// Solange sie ausreicht, liegt der Frustum-Abschnitt des neuen Blicks vollständig in der alten Shadow Map.
    #[test]
    fn cached_cascades_still_cover_the_moved_view() {
        let st = ShadowSettings::default();
        let pos = Vec3::new(100.0, 60.0, -40.0);
        let (view, proj) = cam(pos, 0.3, -0.3);
        let old = cascades(&view, &proj, 0.1, sun(), &st);
        assert!(old.iter().all(|c| c.covers(c)));
        let mut kept = [0; CASCADES];
        for i in 1..60 {
            let t = i as f32 * 3.0;
            let (view, proj) = cam(pos + Vec3::new(0.3, 0.05, -0.2) * t, 0.3 + 0.004 * t, -0.3);
            let new = cascades(&view, &proj, 0.1, sun(), &st);
            let inv = view.inverse();
            let (tx, ty) = (1.0 / proj.x_axis.x, 1.0 / proj.y_axis.y);
            let mut prev = 0.1;
            for k in 0..CASCADES {
                if old[k].covers(&new[k]) {
                    kept[k] += 1;
                    for (d, sx, sy) in [(prev, -1.0, -1.0), (new[k].split_far, 1.0, -1.0), (new[k].split_far, -1.0, 1.0), (new[k].split_far, 1.0, 1.0)] {
                        let p = old[k].view_proj.project_point3(inv.transform_point3(Vec3::new(sx * tx * d, sy * ty * d, -d)));
                        assert!(p.x.abs() <= 1.0 && p.y.abs() <= 1.0 && (0.0..=1.0).contains(&p.z), "Kaskade {k}, Schritt {i}: {p}");
                    }
                }
                prev = new[k].split_far;
            }
        }
        assert_eq!(kept[0], 0, "nahe Kaskade immer frisch");
        assert!(kept[3] >= 5 && kept[3] < 59, "ferne Kaskade bleibt eine Weile gültig: {kept:?}");
    }

    /// Caster zwischen Sonne und Kaskade (außerhalb des Sichtbereichs) liegen noch in der Box und im Tiefenbereich.
    #[test]
    fn casters_towards_sun_are_included() {
        let (view, proj) = cam(Vec3::new(0.0, 60.0, 0.0), 0.0, -0.5);
        let cs = cascades(&view, &proj, 0.1, sun(), &ShadowSettings::default());
        let target = Vec3::new(0.0, 50.0, -15.0);
        let caster = target + sun() * 150.0;
        let c = &cs[1];
        assert!(c.cull.intersects_sphere(caster.extend(1.0)));
        let p = c.view_proj.project_point3(caster);
        let q = c.view_proj.project_point3(target);
        assert!((0.0..=1.0).contains(&p.z) && p.z < q.z, "Caster näher zur Sonne: {} < {}", p.z, q.z);
        assert!((p.x - q.x).abs() < 1e-3 && (p.y - q.y).abs() < 1e-3, "gleicher Shadow-Map-Punkt");
        // weit seitlich: nicht in der Box
        assert!(!c.cull.intersects_sphere((target + Vec3::new(5000.0, 0.0, 0.0)).extend(1.0)));
    }

    /// Texel-Snapping: kleine Kamerabewegungen verschieben die Shadow Map nur um ganze Texel – ein fester Weltpunkt
    /// behält seine Lage innerhalb des Texels (Bruchteil der Texelkoordinate), Texelgröße bleibt gleich.
    #[test]
    fn texel_snapping_is_stable_under_small_camera_moves() {
        let st = ShadowSettings::default();
        let pts = [Vec3::new(10.0, 50.0, -20.0), Vec3::new(-3.3, 48.2, -7.7), Vec3::new(40.0, 55.0, -90.0)];
        let (v0, p0) = cam(Vec3::new(0.0, 60.0, 0.0), 0.2, -0.4);
        let base = cascades(&v0, &p0, 0.1, sun(), &st);
        let res = st.resolution as f32;
        let frac = |c: &Cascade, w: Vec3| {
            let p = c.view_proj.project_point3(w);
            let t = (p.truncate() * 0.5 + 0.5) * res;
            (t - t.floor(), p.z)
        };
        for k in 1..40 {
            let d = Vec3::new(0.013 * k as f32, 0.004 * k as f32, -0.021 * k as f32);
            let yaw = 0.2 + 0.01 * k as f32; // auch leichtes Drehen
            let (v, p) = cam(Vec3::new(0.0, 60.0, 0.0) + d, yaw, -0.4);
            let cs = cascades(&v, &p, 0.1, sun(), &st);
            for (a, b) in base.iter().zip(&cs) {
                assert_eq!(a.texel, b.texel, "Texelgröße konstant");
                for w in pts {
                    let ((fa, _), (fb, _)) = (frac(a, w), frac(b, w));
                    let diff = (fa - fb).abs();
                    // 1 - ε: Rundung an der Texelkante
                    assert!(diff.x.min(1.0 - diff.x) < 2e-2 && diff.y.min(1.0 - diff.y) < 2e-2, "k={k}: {fa} vs {fb}");
                }
            }
        }
    }

    #[test]
    fn sun_direction_from_giants_light() {
        // mapUS: <Light name="sun" rotation="-47.2604 -28.1861 0"> (Rx·Ry·Rz wie i3d: R = Ry · Rx … hier direkt)
        let (rx, ry) = ((-47.2604f32).to_radians(), (-28.1861f32).to_radians());
        let m = Mat4::from_rotation_y(ry) * Mat4::from_rotation_x(rx);
        let d = sun_direction_from_world(&m).unwrap();
        assert!(d.y > 0.7 && d.y < 0.76, "Sonne ≈ 47° hoch: {d}");
        assert!((d - Vec3::new(-0.321, 0.734, 0.598)).length() < 0.01, "{d}");
        assert!(sun_direction_from_world(&Mat4::ZERO).is_none());
    }

    #[test]
    fn uniform_layout() {
        assert_eq!(std::mem::size_of::<ShadowUniform>(), 4 * 64 + 4 * 16);
        let u = ShadowUniform::disabled();
        assert_eq!(u.params[0], 0.0);
    }
}
