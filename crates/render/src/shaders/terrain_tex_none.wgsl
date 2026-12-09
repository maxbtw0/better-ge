// Ohne Binding-Arrays: keine Layertexturen (nur Farbkarte bzw. einfarbig).

const LAYER_TEXTURES: bool = false;

fn layer_tex(index: u32, uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(0.5, 0.5, 0.5, 1.0);
}
