//! Transforms as stored in the i3d (`translation`, `rotation` in degrees, `scale`, `visibility`) and GE's
//! number formatting.
//!
//! Rotation convention [H]: Euler XYZ in degrees, X applied first (extrinsic), i.e. for column vectors
//! `R = Rz * Ry * Rx`; local matrix `M = T * R * S`, world = parent_world * local. Backed by the community
//! Blender exporter/importer (both use Blender's Euler 'XYZ', which is exactly this), not yet by a GE test.
//! See `docs/format/i3d-scene.md`.

use glam::{Mat3, Mat4, Vec3};

/// Axis-aligned box (min, max) of points, `None` without points.
pub fn bounds3(points: impl IntoIterator<Item = Vec3>) -> Option<(Vec3, Vec3)> {
    let mut points = points.into_iter();
    let first = points.next()?;
    Some(points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
}

/// Corners of a box; bit 0/1/2 of the index selects `hi` for x/y/z.
pub fn box_corners(lo: Vec3, hi: Vec3) -> [Vec3; 8] {
    std::array::from_fn(|i| Vec3::select(glam::BVec3::new(i & 1 != 0, i & 2 != 0, i & 4 != 0), hi, lo))
}

/// The 12 edges between [`box_corners`].
pub fn box_edges(corners: &[Vec3; 8]) -> impl Iterator<Item = [Vec3; 2]> + '_ {
    (0..8usize).flat_map(move |i| [1, 2, 4].into_iter().filter(move |bit| i & bit == 0).map(move |bit| [corners[i], corners[i | bit]]))
}

/// Local transform of a scene node as written in the i3d.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub translation: Vec3,
    /// Euler angles in degrees (see module docs for the order).
    pub rotation_deg: Vec3,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Transform = Transform { translation: Vec3::ZERO, rotation_deg: Vec3::ZERO, scale: Vec3::ONE };

    /// Local matrix `T * Rz * Ry * Rx * S`.
    pub fn matrix(&self) -> Mat4 {
        let r = rotation_matrix(self.rotation_deg);
        let s = Mat3::from_diagonal(self.scale);
        let m = r * s;
        Mat4::from_cols(m.x_axis.extend(0.0), m.y_axis.extend(0.0), m.z_axis.extend(0.0), self.translation.extend(1.0))
    }

    /// Decompose an affine matrix (shear is dropped).
    pub fn from_matrix(m: &Mat4) -> Transform {
        let (scale, rot, translation) = m.to_scale_rotation_translation();
        Transform { translation, rotation_deg: euler_xyz_deg(&Mat3::from_quat(rot)), scale }
    }
}

/// `Rz * Ry * Rx` for angles in degrees.
pub fn rotation_matrix(deg: Vec3) -> Mat3 {
    Mat3::from_rotation_z(deg.z.to_radians())
        * Mat3::from_rotation_y(deg.y.to_radians())
        * Mat3::from_rotation_x(deg.x.to_radians())
}

/// Inverse of [`rotation_matrix`]: Euler angles (degrees) of a pure rotation matrix.
pub fn euler_xyz_deg(r: &Mat3) -> Vec3 {
    // R = Rz Ry Rx: r20 = -sin y, r21 = sin x cos y, r22 = cos x cos y, r10 = cos y sin z, r00 = cos y cos z
    // glam is column-major: r.col(c)[row]. Computed in f64 with atan2 only (asin is ill-conditioned near 90 deg).
    let e = |row: usize, col: usize| r.col(col)[row] as f64;
    let cy = (e(0, 0) * e(0, 0) + e(1, 0) * e(1, 0)).sqrt();
    let y = (-e(2, 0)).atan2(cy);
    let (x, z) = if cy > 1e-6 {
        (e(2, 1).atan2(e(2, 2)), e(1, 0).atan2(e(0, 0)))
    } else if e(2, 0) < 0.0 {
        // y = +90: only x - z is defined (r01 = sin(x - z), r11 = cos(x - z)); put it into x
        (e(0, 1).atan2(e(1, 1)), 0.0)
    } else {
        // y = -90: x + z = atan2(-r01, r11)
        ((-e(0, 1)).atan2(e(1, 1)), 0.0)
    };
    Vec3::new(x.to_degrees() as f32, y.to_degrees() as f32, z.to_degrees() as f32)
}

/// Parse a whitespace separated float vector (`"1 2 3"`). Missing/invalid components fall back to `default`.
pub fn parse_vec3(s: &str, default: Vec3) -> Vec3 {
    let mut out = default;
    for (i, part) in s.split_ascii_whitespace().take(3).enumerate() {
        if let Ok(v) = part.parse::<f32>() {
            out[i] = v;
        }
    }
    out
}

/// Parse up to 4 floats (`"r g b a"`).
pub fn parse_floats(s: &str) -> Vec<f32> {
    s.split_ascii_whitespace().filter_map(|p| p.parse().ok()).collect()
}

/// Format like C's `printf("%g")` with 6 significant digits, which is what GE writes for transform values
/// (`-491.341`, `1.28564e-06`, `35`). [V] on mapUS, see tests.
pub fn fmt_g(v: f32) -> String {
    fmt_g_prec(v as f64, 6)
}

fn fmt_g_prec(v: f64, prec: usize) -> String {
    if v == 0.0 {
        return if v.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    if !v.is_finite() {
        return if v.is_nan() { "nan".into() } else if v > 0.0 { "inf".into() } else { "-inf".into() };
    }
    // exponent after rounding to `prec` significant digits
    let sci = format!("{:.*e}", prec - 1, v);
    let (mant, exp) = sci.split_once('e').expect("exp format");
    let exp: i32 = exp.parse().expect("exp");
    if exp < -4 || exp >= prec as i32 {
        let mant = strip_zeros(mant);
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{mant}e{sign}{:02}", exp.abs())
    } else {
        let decimals = (prec as i32 - 1 - exp).max(0) as usize;
        strip_zeros(&format!("{:.*}", decimals, v)).to_string()
    }
}

fn strip_zeros(s: &str) -> &str {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        s
    }
}

/// `"x y z"` with [`fmt_g`] components.
pub fn fmt_vec3(v: Vec3) -> String {
    format!("{} {} {}", fmt_g(v.x), fmt_g(v.y), fmt_g(v.z))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g_format() {
        for (v, s) in [
            (-491.341f32, "-491.341"),
            (1.28564e-06, "1.28564e-06"),
            (35.0, "35"),
            (0.0, "0"),
            (0.001, "0.001"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (123456.0, "123456"),
            (1234567.0, "1.23457e+06"),
            (-0.5, "-0.5"),
            (65.4774, "65.4774"),
            (999999.5, "1e+06"),
        ] {
            assert_eq!(fmt_g(v), s, "{v}");
        }
    }

    #[test]
    fn euler_roundtrip() {
        for deg in [
            Vec3::new(10.0, 20.0, 30.0),
            Vec3::new(-23.81, 65.48, 0.0),
            Vec3::new(170.0, -80.0, -95.0),
            Vec3::new(30.0, 90.0, 10.0),
            Vec3::new(30.0, -90.0, 10.0),
        ] {
            let back = euler_xyz_deg(&rotation_matrix(deg));
            let a = rotation_matrix(back);
            let b = rotation_matrix(deg);
            assert!(a.abs_diff_eq(b, 1e-5), "{deg} -> {back}");
        }
        // X first: rotating +Y by 90 deg about X gives +Z, then 90 deg about Y gives +X
        let v = rotation_matrix(Vec3::new(90.0, 90.0, 0.0)) * Vec3::Y;
        assert!(v.abs_diff_eq(Vec3::X, 1e-6), "{v}");
    }

    #[test]
    fn decompose() {
        let t = Transform { translation: Vec3::new(1.0, 2.0, 3.0), rotation_deg: Vec3::new(10.0, -20.0, 30.0), scale: Vec3::new(2.0, 1.0, 0.5) };
        let back = Transform::from_matrix(&t.matrix());
        assert!(back.translation.abs_diff_eq(t.translation, 1e-5));
        assert!(back.rotation_deg.abs_diff_eq(t.rotation_deg, 1e-3));
        assert!(back.scale.abs_diff_eq(t.scale, 1e-5));
    }
}
