// Kopiert das HDR-Offscreen-Bild (linear) in das Zielbild (z. B. egui-Framebuffer).
// Tonemapping (ACES-Näherung) + sRGB-Kodierung, falls das Ziel kein *Srgb-Format ist.
// Debug-Ansichten: kein Tonemapping (die Szene-Shader liefern dann Anzeigewerte, siehe common.wgsl).
// Pixel-Lupe: Kreis um `magnifier.xy` zeigt das Bild um `magnifier.w` vergrößert, ungefiltert, mit hellem Rand.

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_smp: sampler;

struct BlitParams {
    magnifier: vec4<f32>, // xy = Mittelpunkt (Pixel im Quellbild), z = Radius (Pixel), w = Vergrößerung
    flags: vec4<f32>,     // x = Debug-Ansicht aktiv (ohne Tonemapping), y = Lupe aktiv
};

@group(0) @binding(2) var<uniform> blit: BlitParams;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    // Fullscreen-Dreieck.
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    var out: VsOut;
    out.clip = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

fn aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

// Anzeigefarbe (linear, 0..1) an `uv`. Beide Zugriffe (gefiltert und Texel der Lupe) laufen immer
// (uniformer Kontrollfluss für textureSample), die Auswahl danach per select.
fn display(uv: vec2<f32>) -> vec3<f32> {
    let filtered = textureSample(src_tex, src_smp, uv).rgb;
    let dims = textureDimensions(src_tex);
    let size = vec2<f32>(dims);
    let p = uv * size;
    let m = blit.magnifier;
    let zoom = max(m.w, 1.0);
    let q = clamp(vec2<i32>(floor(m.xy + (p - m.xy) / zoom)), vec2<i32>(0), vec2<i32>(dims) - vec2<i32>(1));
    let texel = textureLoad(src_tex, q, 0).rgb;
    let dist = distance(p, m.xy);
    let lens_on = blit.flags.y > 0.5;
    let inside = lens_on && dist < m.z;
    var c = select(filtered, texel, inside);
    c = select(aces(c), clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), blit.flags.x > 0.5);
    // dünner heller Rand (1,5 px) mit dunkler Kontur nach außen
    let ring = 1.0 - smoothstep(0.75, 1.5, abs(dist - m.z));
    let outer = 1.0 - smoothstep(0.75, 1.5, abs(dist - m.z - 2.0));
    if (lens_on) {
        // Pixel-Raster in der Lupe (ab 4-facher Vergrößerung): feine dunkle Linien zwischen den Quellpixeln
        let cell = fract(m.xy + (p - m.xy) / zoom);
        let edge = min(min(cell.x, 1.0 - cell.x), min(cell.y, 1.0 - cell.y)) * zoom;
        let grid = select(0.0, 0.25 * (1.0 - smoothstep(0.0, 0.75, edge)), inside && zoom >= 4.0);
        c = c * (1.0 - grid);
        c = mix(c, vec3<f32>(0.0), outer * 0.6);
        c = mix(c, vec3<f32>(0.9), ring);
    }
    return c;
}

@fragment
fn fs_linear_target(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(display(in.uv), 1.0);
}

@fragment
fn fs_gamma_target(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(linear_to_srgb(display(in.uv)), 1.0);
}
