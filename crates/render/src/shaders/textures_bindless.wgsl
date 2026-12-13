// Materialtexturen als Binding-Array („bindless“): ein Bind-Group für alle Materialien.
// Benötigt TEXTURE_BINDING_ARRAY + SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING.

@group(1) @binding(2) var textures: binding_array<texture_2d<f32>>;

fn sample_tex(index: u32, uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> vec4<f32> {
    return textureSampleGrad(textures[index], tex_sampler, uv, ddx, ddy);
}

// Größe (Texel, Mip 0) einer Materialtextur (Debug-Ansicht MipLevels).
fn tex_size(index: u32) -> vec2<f32> {
    return vec2<f32>(textureDimensions(textures[index]));
}
