// Terrain-Layertexturen aus dem Material-Binding-Array (Gruppe 2 = Material-Bind-Group).

const LAYER_TEXTURES: bool = true;

@group(2) @binding(1) var tex_sampler: sampler;
@group(2) @binding(2) var textures: binding_array<texture_2d<f32>>;

fn layer_tex(index: u32, uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> vec4<f32> {
    return textureSampleGrad(textures[index], tex_sampler, uv, ddx, ddy);
}
