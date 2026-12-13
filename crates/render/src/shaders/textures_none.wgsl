// Ersatz ohne Binding-Arrays: keine Materialtexturen (nur Farben/Zahlenwerte der Materialien).

fn sample_tex(index: u32, uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(1.0);
}

// Ohne Texturen: angenommene Größe 1024² (Debug-Ansicht MipLevels).
fn tex_size(index: u32) -> vec2<f32> {
    return vec2<f32>(1024.0);
}
