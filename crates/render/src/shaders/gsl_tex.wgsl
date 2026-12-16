// Texturzugriffe der GSL-Programme über das Binding-Array. Kennung k siehe gsl_tex_id.

fn gsl_sample(k: u32, uv: vec2f) -> vec4f {
    return gsl_sample_grad(k, uv, dpdx(uv), dpdy(uv));
}

// Ableitungen in GSL-Koordinaten (V nach oben); das Vorzeichen spielt für die Mip-Wahl keine Rolle.
fn gsl_sample_grad(k: u32, uv: vec2f, dx: vec2f, dy: vec2f) -> vec4f {
    let id = gsl_tex_id(k);
    if id == 0u || gsl_engine_off(k) {
        return gsl_neutral(k);
    }
    return textureSampleGrad(textures[id], tex_sampler, gsl_flip(uv), dx, dy);
}

fn gsl_sample_level(k: u32, uv: vec2f, lod: f32) -> vec4f {
    let id = gsl_tex_id(k);
    if id == 0u || gsl_engine_off(k) {
        return gsl_neutral(k);
    }
    return textureSampleLevel(textures[id], tex_sampler, gsl_flip(uv), lod);
}

// Textur-Arrays: Jede Schicht liegt auf einem eigenen Platz (TexturePool::upload_layers).
fn gsl_layer_id(k: u32, layer: i32) -> u32 {
    return gsl_tex_id(k) + u32(clamp(layer, 0, max(i32(gsl_tex_layers(k)), 1) - 1));
}

fn gsl_sample_layer_grad(k: u32, uv: vec2f, layer: f32, dx: vec2f, dy: vec2f) -> vec4f {
    if gsl_tex_id(k) == 0u || gsl_engine_off(k) {
        return gsl_neutral(k);
    }
    return textureSampleGrad(textures[gsl_layer_id(k, i32(floor(layer + 0.5)))], tex_sampler, gsl_flip(uv), dx, dy);
}

fn gsl_sample_layer(k: u32, uv: vec2f, layer: f32) -> vec4f {
    return gsl_sample_layer_grad(k, uv, layer, dpdx(uv), dpdy(uv));
}

// Animations-Arrays: Better GE lädt die ersten beiden Ebenen übereinander (assets::dds::animation_planes).
fn gsl_sample_array_level(k: u32, uv: vec2f, layer: f32, lod: f32) -> vec4f {
    let id = gsl_tex_id(k);
    if id == 0u {
        return vec4f(0.0);
    }
    if gsl_tex_layers(k) > 0u {
        return textureSampleLevel(textures[gsl_layer_id(k, i32(floor(layer + 0.5)))], tex_sampler, gsl_flip(uv), lod);
    }
    let v = (clamp(round(layer), 0.0, 1.0) + fract(1.0 - uv.y)) * 0.5;
    return textureSampleLevel(textures[id], tex_sampler, vec2f(uv.x, v), lod);
}

fn gsl_fetch(k: u32, p: vec2i) -> vec4f {
    let id = gsl_tex_id(k);
    if id == 0u {
        return vec4f(0.0);
    }
    let size = vec2i(textureDimensions(textures[id], 0));
    return textureLoad(textures[id], vec2i(clamp(p.x, 0, size.x - 1), size.y - 1 - clamp(p.y, 0, size.y - 1)), 0);
}

fn gsl_fetch_array(k: u32, p: vec2i, layer: i32) -> vec4f {
    let id = gsl_tex_id(k);
    if id == 0u {
        return vec4f(0.0);
    }
    let size = vec2i(textureDimensions(textures[id], 0));
    if gsl_tex_layers(k) > 0u {
        return textureLoad(textures[gsl_layer_id(k, layer)], vec2i(clamp(p.x, 0, size.x - 1), size.y - 1 - clamp(p.y, 0, size.y - 1)), 0);
    }
    let h = max(size.y / 2, 1);
    let y = clamp(layer, 0, 1) * h + (h - 1 - clamp(p.y, 0, h - 1));
    return textureLoad(textures[id], vec2i(clamp(p.x, 0, size.x - 1), y), 0);
}

fn gsl_tex_size(k: u32, array: bool) -> vec2u {
    let id = gsl_tex_id(k);
    if id == 0u {
        return vec2u(1u);
    }
    let s = textureDimensions(textures[id], 0);
    return select(s, vec2u(s.x, max(s.y / 2u, 1u)), array && gsl_tex_layers(k) == 0u);
}

fn gsl_tex_mips(k: u32) -> u32 {
    let id = gsl_tex_id(k);
    if id == 0u {
        return 1u;
    }
    return textureNumLevels(textures[id]);
}
