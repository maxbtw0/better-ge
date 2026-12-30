//! Filmkurve der Anzeige (tonemap.wgsl) auf der CPU: Umkehrung für Farben, die genau so am Bildschirm stehen sollen.

use glam::{Mat3, Vec3};

const SLOPE: f32 = 0.95;
const TOE_SCALE: f32 = 0.56;
const SHOULDER_SCALE: f32 = 0.36;
const WHITE: f32 = 1.24;
const TOE_MATCH: f32 = -0.257_550_18;
const STRAIGHT_MATCH: f32 = 0.847_023_87;
const SHOULDER_MATCH: f32 = 0.079_291_92;
const LUMA: Vec3 = Vec3::new(0.2722287, 0.6740818, 0.0536895);

/// Zeilen wie im Shader.
fn to_ap1() -> Mat3 {
    Mat3::from_cols_array(&[0.613191, 0.339512, 0.047366, 0.070207, 0.916336, 0.013450, 0.020619, 0.109567, 0.869607]).transpose()
}

fn saturation(s: f32) -> Mat3 {
    let l = LUMA * (1.0 - s);
    Mat3::from_cols(Vec3::splat(l.x), Vec3::splat(l.y), Vec3::splat(l.z)) + Mat3::from_diagonal(Vec3::splat(s))
}

/// Kurve eines Kanals über dem Zehnerlogarithmus der Helligkeit.
fn curve(l: f32) -> f32 {
    let line = SLOPE * (l + STRAIGHT_MATCH);
    let toe = if l < TOE_MATCH { 2.0 * TOE_SCALE / (1.0 + (-2.0 * SLOPE / TOE_SCALE * (l - TOE_MATCH)).exp()) } else { line };
    let shoulder = if l > SHOULDER_MATCH { WHITE - 2.0 * SHOULDER_SCALE / (1.0 + (2.0 * SLOPE / SHOULDER_SCALE * (l - SHOULDER_MATCH)).exp()) } else { line };
    let t = ((l - TOE_MATCH) / (SHOULDER_MATCH - TOE_MATCH)).clamp(0.0, 1.0);
    toe + (shoulder - toe) * t * t * (3.0 - 2.0 * t)
}

/// Linearwert, der nach der Filmkurve die lineare Farbe `y` ergibt. Kräftige Farben liegen außerhalb des erreichbaren
/// Bereichs und werden so gut wie möglich getroffen; einzelne Kanäle sind dann negativ (das HDR-Ziel speichert sie).
pub fn inverse(y: Vec3) -> Vec3 {
    let o = saturation(0.93).inverse() * (to_ap1() * y.clamp(Vec3::ZERO, Vec3::splat(0.95)));
    let channel = |v: f32| {
        let (mut lo, mut hi) = (-6.0f32, 1.0f32);
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            if curve(mid) < v { lo = mid } else { hi = mid }
        }
        10f32.powf(0.5 * (lo + hi))
    };
    to_ap1().inverse() * (saturation(0.96).inverse() * Vec3::new(channel(o.x), channel(o.y), channel(o.z)))
}

/// Anzeigefarbe (linear) zu einem Linearwert, wie `film` im Shader.
#[cfg(test)]
pub fn film(c: Vec3) -> Vec3 {
    let w = saturation(0.96) * (to_ap1() * c).max(Vec3::ZERO);
    let o = saturation(0.93) * Vec3::from(w.to_array().map(|v| curve(v.max(1e-6).log10())));
    (to_ap1().inverse() * o.max(Vec3::ZERO)).clamp(Vec3::ZERO, Vec3::ONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn middle_grey_stays_and_the_curve_rises() {
        assert!((film(Vec3::splat(0.18)) - Vec3::splat(0.18)).abs().max_element() < 2e-3, "{}", film(Vec3::splat(0.18)));
        let v: Vec<f32> = (0..200).map(|i| curve(-4.0 + i as f32 * 0.025)).collect();
        assert!(v.windows(2).all(|w| w[1] > w[0]));
    }

    #[test]
    fn inverse_hits_the_display_colour() {
        for y in [Vec3::splat(0.02), Vec3::splat(0.4), Vec3::splat(0.9), Vec3::new(0.7, 0.45, 0.2), Vec3::new(0.1, 0.3, 0.6)] {
            assert!((film(inverse(y)) - y).abs().max_element() < 3e-3, "{y} -> {}", film(inverse(y)));
        }
    }
}
