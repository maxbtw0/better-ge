// Icon zusammensetzen (hinter tonemap.wgsl und blit.wgsl). Dieselbe Szene wurde vor Schwarz und vor Weiß gezeichnet:
// Was durchscheint, ist genau der Unterschied. Das gilt auch für Glas, Kanten und den Bodenschatten.
// Ergebnis: Anzeigefarbe (linear), mit Alpha vormultipliziert.

@group(0) @binding(5) var black_tex: texture_2d<f32>;

@fragment
fn fs_icon(in: VsOut) -> @location(0) vec4<f32> {
    let dims = textureDimensions(src_tex);
    let p = clamp(vec2i(in.uv * vec2f(dims)), vec2i(0), vec2i(dims) - 1);
    let on_black = clamp(textureLoad(black_tex, p, 0).rgb, vec3f(0.0), vec3f(60000.0));
    let on_white = clamp(textureLoad(src_tex, p, 0).rgb, vec3f(0.0), vec3f(60000.0));
    var a = 1.0 - clamp(dot(on_white - on_black, vec3f(1.0 / 3.0)), 0.0, 1.0);
    // Rundung der halben Genauigkeit an sehr hellen Stellen
    if (a > 0.985) { a = 1.0; }
    if (a < 0.002) { return vec4f(0.0); }
    var c = on_black / a;
    c -= min(c * 0.68, vec3f(0.16)) * contact_occlusion(p, vec2f(dims));
    return vec4f(tonemap_aces(c) * a, a);
}
