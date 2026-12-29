//! Layer-Überblendung des Terrains – CPU-Referenz zu `crates/render/src/shaders/terrain.wgsl`
//! (`texel_triangle`, `blend_weights`). Der Shader muss dieselbe Rechnung machen; Änderungen immer in beiden Dateien.
//!
//! Verhalten der Engine 10.0.14 [V], eigene Umsetzung: Zwischen den 2×2 Nachbartexeln der Index-Karte wird in einem
//! Dreieck interpoliert. Danach verschiebt das Alpha der Diffuse Map die Gewichte, und `blendContrast` bestimmt die
//! Breite des Übergangs.

/// Dreieck eines Pixels zwischen den 2×2 Nachbartexeln: Ecken (Bit 0 = +x, Bit 1 = +z) und Gewichte (Summe 1).
/// `flip`: Die Diagonale verbindet (1,0) mit (0,1) statt (0,0) mit (1,1).
pub fn triangle(fx: f32, fy: f32, flip: bool) -> ([usize; 3], [f32; 3]) {
    let y = if flip { 1.0 - fy } else { fy };
    let (hi, lo) = (fx.max(y), fx.min(y));
    let turn = if flip { 2 } else { 0 };
    ([turn, if fx > y { 1 } else { 2 } ^ turn, 3 ^ turn], [1.0 - hi, hi - lo, lo])
}

/// Die Diagonale läuft zwischen den ähnlicheren Layern. `layers`: (0,0), (1,0), (0,1), (1,1).
pub fn flipped(layers: [u8; 4]) -> bool {
    layers[0].abs_diff(layers[3]) > layers[1].abs_diff(layers[2])
}

/// Überblendgewichte (Summe 1) der drei Ecken aus linearem Gewicht, Alpha der Diffuse Map und `blendContrast`.
/// Gewicht 0 und 1 bleiben unabhängig von der Höhe, in der Mitte kann die Höhe den ganzen Bereich verschieben.
pub fn blend_weights(linear: [f32; 3], height: [f32; 3], contrast: [f32; 3]) -> [f32; 3] {
    let w: [f32; 3] = std::array::from_fn(|j| linear[j] + (height[j] - 0.5) * 1.9 * (0.5 - (linear[j] - 0.5).abs()));
    let top = w[0].max(w[1]).max(w[2]);
    let r = std::array::from_fn::<f32, 3, _>(|j| {
        let t = (top * contrast[j]).max(1e-4);
        ((w[j] - top + t) / t).clamp(0.0, 1.0)
    });
    let sum: f32 = r.iter().sum();
    r.map(|v| v / sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gewicht je Texelecke an einer Stelle der Zelle.
    fn corners(fx: f32, fy: f32, flip: bool) -> [f32; 4] {
        let (c, w) = triangle(fx, fy, flip);
        let mut out = [0.0; 4];
        for j in 0..3 {
            out[c[j]] += w[j];
        }
        out
    }

    #[test]
    fn triangle_reaches_every_corner_and_is_continuous() {
        for flip in [false, true] {
            for (i, (x, y)) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].into_iter().enumerate() {
                assert!((corners(x, y, flip)[i] - 1.0).abs() < 1e-6, "Ecke {i}, flip {flip}");
            }
            for i in 0..50 {
                for k in 0..50 {
                    let (x, y) = (i as f32 / 50.0, k as f32 / 50.0);
                    let (a, b) = (corners(x, y, flip), corners(x + 0.02, y + 0.02, flip));
                    assert!((a.iter().sum::<f32>() - 1.0).abs() < 1e-5);
                    assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.041), "Sprung bei {x} {y}");
                    // Schwerpunkt der Ecken = Position: lineare Interpolation
                    assert!((a[1] + a[3] - x).abs() < 1e-5 && (a[2] + a[3] - y).abs() < 1e-5);
                }
            }
        }
    }

    /// An einer gemeinsamen Texelkante zählen nur deren beide Ecken, egal wie die Diagonale der Zelle liegt.
    /// Sonst entstünden Nähte zwischen den Zellen.
    #[test]
    fn neighbouring_cells_agree_on_their_edge() {
        for i in 0..=20 {
            let t = i as f32 / 20.0;
            for flip in [false, true] {
                let (l, r) = (corners(1.0, t, flip), corners(0.0, t, !flip));
                assert!((l[1] - r[0]).abs() < 1e-6 && (l[3] - r[2]).abs() < 1e-6 && l[0] < 1e-6 && r[1] < 1e-6);
            }
        }
    }

    #[test]
    fn weights_sum_to_one_and_follow_linear_extremes() {
        for (a, b) in [(0.0, 1.0), (0.3, 0.7), (1.0, 0.0)] {
            for contrast in [0.0, 0.2, 1.0] {
                for i in 0..=20 {
                    let t = i as f32 / 20.0;
                    let w = blend_weights([1.0 - t, t, 0.0], [a, b, 1.0], [contrast; 3]);
                    assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-5 && w.iter().all(|v| v.is_finite()));
                    if i == 0 { assert_eq!(w, [1.0, 0.0, 0.0]); }
                    if i == 20 { assert_eq!(w, [0.0, 1.0, 0.0]); }
                }
            }
        }
    }

    /// Nutzer-Bug (Händlerfläche): 1-Texel-Blöcke, weil der Wechsel zwischen den Asphalt-Varianten immer auf der
    /// Texelkante lag. Maßgeblich ist das Alpha der Diffuse Map (asphalt01/02: σ 0,19, asphaltTwigs: σ 0,37), nicht
    /// die flache Height Map. Schon bei einer Streuung um ± 0,2 wandert die Grenze quer durch den Texel und
    /// zeichnet die Struktur nach.
    #[test]
    fn border_follows_the_texture_not_the_texel_edge() {
        let border = |a: f32, b: f32| (0..=100).map(|i| i as f32 / 100.0).find(|&t| blend_weights([1.0 - t, t, 0.0], [a, b, 0.0], [0.2; 3])[1] >= 0.5).unwrap();
        assert!((border(0.5, 0.5) - 0.5).abs() < 0.011);
        assert!(border(0.7, 0.3) - border(0.3, 0.7) > 0.25, "{} {}", border(0.7, 0.3), border(0.3, 0.7));
    }

    /// Kleiner `blendContrast` = schmaler Übergang.
    #[test]
    fn contrast_sets_the_width_of_the_transition() {
        let width = |c: f32| (0..=1000).map(|i| i as f32 / 1000.0).filter(|&t| { let w = blend_weights([1.0 - t, t, 0.0], [0.5; 3], [c; 3])[0]; w > 0.02 && w < 0.98 }).count();
        assert!(width(0.2) > 80 && width(0.2) < 130, "{}", width(0.2));
        assert!(width(0.5) > 2 * width(0.2));
    }

    #[test]
    fn diagonal_connects_similar_layers() {
        assert!(!flipped([4, 60, 9, 5]));
        assert!(flipped([4, 9, 10, 60]));
    }
}
