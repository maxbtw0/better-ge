// Ersatz ohne Binding-Arrays: keine Materialtexturen (nur Farben/Zahlenwerte der Materialien).

fn sample_tex(index: u32, uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(1.0);
}
