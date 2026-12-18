// Kopiert das HDR-Offscreen-Bild (linear) in das Zielbild (z. B. egui-Framebuffer).
// Tonemapping (tonemap.wgsl) + sRGB-Kodierung, falls das Ziel kein *Srgb-Format ist.
// Debug-Ansichten: kein Tonemapping (die Szene-Shader liefern dann Anzeigewerte, siehe common.wgsl).
// Pixel-Lupe: Kreis um `magnifier.xy` zeigt das Bild um `magnifier.w` vergrößert, ungefiltert, mit hellem Rand.

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_smp: sampler;

struct BlitParams {
    inv_proj: mat4x4f,
    magnifier: vec4<f32>, // xy = Mittelpunkt (Pixel im Quellbild), z = Radius (Pixel), w = Vergrößerung
    flags: vec4<f32>,     // x = Debug-Ansicht aktiv (ohne Tonemapping), y = Lupe aktiv
};

@group(0) @binding(2) var<uniform> blit: BlitParams;
@group(0) @binding(3) var scene_depth: texture_depth_multisampled_2d;

fn view_point(pixel: vec2i, size: vec2f) -> vec3f {
    let z = textureLoad(scene_depth, pixel, 0);
    if (z <= 0.0) { return vec3f(0.0,0.0,-1e6); }
    let xy = ((vec2f(pixel)+0.5)/size-0.5)*vec2f(2.0,-2.0);
    let p = blit.inv_proj * vec4f(xy,z,1.0);
    return p.xyz / max(p.w,1e-7);
}

// An Silhouetten die Ableitung auf der Seite ohne Tiefensprung wählen.
fn surface_axis(p: vec3f, pixel: vec2i, axis: vec2i, size: vec2f) -> vec3f {
    let a = p - view_point(pixel-axis,size);
    let b = view_point(pixel+axis,size) - p;
    return select(a,b,abs(b.z)<abs(a.z));
}

// Screen-space ambient occlusion. Der Radius liegt im Kameraraum (Meter).
// Die nahe Umgebung schirmt diffuses Licht auch auf der Sonnenseite ab.
fn contact_occlusion(pixel: vec2i, size: vec2f) -> f32 {
    let p = view_point(pixel,size);
    if (p.z <= -1e5) { return 0.0; }
    let dx = surface_axis(p,pixel,vec2i(1,0),size);
    let dy = surface_axis(p,pixel,vec2i(0,1),size);
    let normal = cross(dy,dx);
    if (dot(normal,normal) < 1e-24) { return 0.0; }
    let n = normalize(normal);
    // Bei runden Körpern liegt die sichtbare Oberfläche vor dem eigentlichen
    // Berührpunkt. Daher etwas mehr Tiefe als seitliche Ausdehnung zulassen.
    let radius = 1.15;
    let meters = max(1e-6, 2.0*abs(blit.inv_proj[1].y)/size.y *
        select(-p.z,1.0,blit.inv_proj[2].w == 0.0));
    let extent = min(0.55 / meters, 84.0);
    if (extent < 2.0) { return 0.0; }
    var occlusion = 0.0;
    var dir = vec2f(1,0);
    for (var k = 0; k < 40; k++) {
        let t = (f32(k)+0.5)/40.0;
        let offset = vec2i(round(dir * (1.0+t*extent)));
        dir = mat2x2f(-0.73737,0.67549,-0.67549,-0.73737) * dir;
        let sample_pixel = pixel+offset;
        if (any(sample_pixel < vec2i(0)) || any(sample_pixel >= vec2i(size))) { continue; }
        let d = view_point(sample_pixel,size)-p;
        let len = max(length(d),0.0001);
        let elevation = max(0.0, dot(n,d)/len - 0.055);
        occlusion += elevation * (1.0-smoothstep(0.0,radius,len));
    }
    return min(0.62, occlusion * (2.45/40.0) * smoothstep(2.0,6.0,extent));
}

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
    if (blit.flags.z > 0.5) {
        let pixel = select(clamp(vec2i(p),vec2i(0),vec2i(dims)-1),q,inside);
        let ao = contact_occlusion(pixel,size);
        c -= min(c*0.68, vec3f(0.16)) * ao;
    }
    c = select(tonemap_aces(c), clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), blit.flags.x > 0.5);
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
