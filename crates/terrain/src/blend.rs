//! Layer-Überblendung des Terrains – CPU-Referenz der Formel in `crates/render/src/shaders/terrain.wgsl`
//! (`terrain_detail`). Der Shader muss dieselbe Rechnung machen; Änderungen immer in beiden Dateien.
//!
//! Eingaben je Pixel: bis zu 4 Layer mit bilinearem Gewicht der 2×2 Nachbartexel (`linear`), dem
//! Höhenwert des Layers an dieser Stelle (`height`, 0..1: Alpha der Diffuse Map) und `blendContrast`.

/// Höchstens so viele Layer pro Pixel.
pub const N: usize = 4;

/// Schärfe der Höhen-Überblendung aus `blendContrast` (0 = rein linear, → 1 = hart) [H, visuell abgestimmt].
pub fn sharpness(contrast: f32) -> f32 {
    let c = contrast.clamp(0.0, 0.98);
    (8.0 * c / (1.0 - c)).min(64.0)
}

/// Überblendgewichte (Summe 1) der `n` Layer.
///
/// GIANTS (`terrainShader.xml`, Basis-Layer): `getBlendWeights(linearWeights, texAlpha, contrast)` mit
/// `texAlpha` = **Alpha der Diffuse Map** des Layers [V Shader-Code]; die Funktion selbst steckt im Engine-Kern
/// (verschlüsselt). Nachbildung [H]: `w_j ∝ linear_j · 2^(s · height_j)`, `s` = [`sharpness`] des gewichteten
/// Kontrasts. Stetig in der Position (Layer mit linearem Gewicht 0 bekommt 0), bei gleich hohen Layern exakt
/// bilinear – keine harten Texelgrenzen zwischen den geditherten 01/02-Varianten.
pub fn blend_weights(linear: &[f32; N], height: &[f32; N], contrast: &[f32; N], n: usize) -> [f32; N] {
    let mut out = [0.0; N];
    let n = n.min(N);
    let tot: f32 = linear[..n].iter().map(|w| w.max(0.0)).sum();
    if tot <= 0.0 {
        if n > 0 {
            out[0] = 1.0;
        }
        return out;
    }
    let c: f32 = (0..n).map(|j| contrast[j] * linear[j].max(0.0)).sum::<f32>() / tot;
    let s = sharpness(c);
    let hmax = height[..n].iter().copied().fold(f32::MIN, f32::max);
    let mut sum = 0.0;
    for j in 0..n {
        out[j] = linear[j].max(0.0) * (s * (height[j] - hmax)).exp2();
        sum += out[j];
    }
    for o in out.iter_mut().take(n) {
        *o /= sum.max(1e-12);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Querschnitt über eine Texelgrenze zwischen zwei Layern (z. B. asphalt01 | asphalt02 der geditherten
    /// Index-Karte): das bilineare Gewicht läuft über einen Texel linear von 1 nach 0. Gewicht von Layer A
    /// an 101 Punkten.
    fn cross_section(height_a: f32, height_b: f32, contrast: f32) -> Vec<f32> {
        (0..=100)
            .map(|i| {
                let t = i as f32 / 100.0;
                blend_weights(&[1.0 - t, t, 0.0, 0.0], &[height_a, height_b, 0.0, 0.0], &[contrast; N], 2)[0]
            })
            .collect()
    }

    /// Nutzer-Bug (Händlerfläche): an den Texelgrenzen der geditherten 01/02-Varianten springt die Darstellung
    /// hart von einer Variante zur anderen (Blockmuster). Bei gleich hohen Layern (asphalt01/02: Höhenkarte
    /// fast flach, σ = 3,5/255) und blendContrast 0,2 (alle mapUS-Layer) muss die Überblendung weich über den
    /// Texel laufen: Änderung des Gewichts je 1/100 Texel höchstens 0,03 (linear wären 0,01).
    #[test]
    fn equal_layers_blend_smoothly_across_texel() {
        let w = cross_section(0.5, 0.5, 0.2);
        let max_step = w.windows(2).map(|p| (p[1] - p[0]).abs()).fold(0.0, f32::max);
        let width = w.iter().filter(|&&v| v > 0.02 && v < 0.98).count() as f32 / 100.0;
        assert!(max_step <= 0.03, "Sprung {max_step:.3} je 1/100 Texel, Übergangsbreite {width:.2} Texel");
        assert!(width >= 0.6, "Übergangsbreite {width:.2} Texel");
    }

    #[test]
    fn weights_sum_to_one_and_follow_linear_extremes() {
        for (a, b) in [(0.0, 1.0), (0.3, 0.7), (1.0, 0.0)] {
            let w = cross_section(a, b, 0.2);
            assert!((w[0] - 1.0).abs() < 1e-4 && w[100].abs() < 1e-4, "Ränder: {} {}", w[0], w[100]);
            for t in [0.0, 0.25, 0.5, 0.9] {
                let s = blend_weights(&[1.0 - t, t, 0.0, 0.0], &[a, b, 0.0, 0.0], &[0.2; N], 2);
                assert!((s.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            }
        }
        assert_eq!(blend_weights(&[0.3, 0.0, 0.0, 0.0], &[0.0; N], &[0.2; N], 1), [1.0, 0.0, 0.0, 0.0]);
    }

    /// Höhere Layer setzen sich durch (Steinchen „ragen“ ins Gras), stärker bei hohem blendContrast.
    #[test]
    fn higher_layer_wins_more_with_contrast() {
        let mid = |c: f32| blend_weights(&[0.5, 0.5, 0.0, 0.0], &[0.8, 0.2, 0.0, 0.0], &[c; N], 2)[0];
        assert!(mid(0.2) > 0.5);
        assert!(mid(0.9) >= mid(0.2));
    }
}
