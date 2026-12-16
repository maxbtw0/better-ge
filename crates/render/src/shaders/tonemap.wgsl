// Farbkurve der Anzeige (blit.wgsl und common.wgsl): ACES nach Stephen Hill mit Belichtung 1,5. Kurve und Belichtung an
// den Referenz- und Shader-Kugeln der Testszene T14a gegen den GIANTS Editor gemessen (docs/ge-tests.md). Die Matrizen
// lassen gesättigte Farben ineinanderlaufen: kräftiges Gelb wird etwas orange. Umkehrung: render::renderer::inverse_aces.
const EXPOSURE: f32 = 1.5;

fn tonemap_aces(color: vec3<f32>) -> vec3<f32> {
    let c = color * EXPOSURE;
    let v = max(vec3<f32>(
        dot(c, vec3<f32>(0.59719, 0.35458, 0.04823)),
        dot(c, vec3<f32>(0.07600, 0.90834, 0.01566)),
        dot(c, vec3<f32>(0.02840, 0.13383, 0.83777)),
    ), vec3<f32>(0.0));
    let t = (v * (v + 0.0245786) - 0.000090537) / (v * (0.983729 * v + 0.4329510) + 0.238081);
    return clamp(vec3<f32>(
        dot(t, vec3<f32>(1.60475, -0.53108, -0.07367)),
        dot(t, vec3<f32>(-0.10208, 1.10813, -0.00605)),
        dot(t, vec3<f32>(-0.00327, -0.07276, 1.07602)),
    ), vec3<f32>(0.0), vec3<f32>(1.0));
}
