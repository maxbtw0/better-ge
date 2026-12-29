// Kopiert das HDR-Offscreen-Bild (linear) in das Zielbild (z. B. egui-Framebuffer).
// Tonemapping (tonemap.wgsl) + sRGB-Kodierung, falls das Ziel kein *Srgb-Format ist.
// Debug-Ansichten: kein Tonemapping (die Szene-Shader liefern dann Anzeigewerte, siehe common.wgsl).
// Pixel-Lupe: Kreis um `magnifier.xy` zeigt das Bild um `magnifier.w` vergrößert, ungefiltert, mit hellem Rand.

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_smp: sampler;

struct BlitParams {
    inv_proj: mat4x4f,
    magnifier: vec4<f32>, // xy = Mittelpunkt (Pixel im Quellbild), z = Radius (Pixel), w = Vergrößerung
    flags: vec4<f32>,     // x = Debug-Ansicht ohne Tonemapping, y = Lupe aktiv, z = Kontaktverschattung, w = Zählansicht
    env: vec4f,           // Umgebungsvorschau: x = aktiv, y = Belichtungsfaktor, z = Grenze der Schatten, w = Beginn der Lichter
    grading: array<vec4f, 12>, // je Schatten, Mitten, Lichter: Sättigung, Kontrast, Gamma, Verstärkung
};

@group(0) @binding(2) var<uniform> blit: BlitParams;
@group(0) @binding(3) var scene_depth: texture_depth_multisampled_2d;
@group(0) @binding(4) var samples: texture_multisampled_2d<f32>;

// Farbskala der Zählansichten (Anzeigewerte, im GE 10.0.14 gemessen): 1 bis 9 und mehr.
fn count_color(n: u32) -> vec3<f32> {
    var scale = array<vec3<f32>, 10>(vec3<f32>(0.0), vec3<f32>(0.0, 99.0, 198.0), vec3<f32>(98.0, 193.0, 250.0), vec3<f32>(0.0, 232.0, 178.0),
        vec3<f32>(93.0, 253.0, 90.0), vec3<f32>(232.0, 232.0, 79.0), vec3<f32>(252.0, 163.0, 91.0), vec3<f32>(193.0, 91.0, 193.0),
        vec3<f32>(219.0, 161.0, 219.0), vec3<f32>(251.0, 241.0, 238.0));
    return scale[min(n, 9u)] / 255.0;
}

// Dreiecke je 2×2 Pixel: 1 blau, 2 grün, 3 gelb, 4 rot
fn quad_color(n: u32) -> vec3<f32> {
    var scale = array<vec3<f32>, 5>(vec3<f32>(0.0), vec3<f32>(11.0, 99.0, 199.0), vec3<f32>(0.0, 232.0, 182.0), vec3<f32>(232.0, 232.0, 79.0),
        vec3<f32>(232.0, 78.0, 78.0));
    return scale[min(n, 4u)] / 255.0;
}

// Zählansicht am Pixel `p` mit der Legende am unteren Rand (1 links, höchste Stufe rechts).
fn counted(p: vec2<i32>, dims: vec2<i32>) -> vec3<f32> {
    let quads = blit.flags.w > 1.5;
    let steps = select(9, 4, quads);
    let bar = vec2<i32>(dims.x * 3 / 100, dims.x * 85 / 100);
    if (dims.y > 200 && p.y >= dims.y - 32 && p.y < dims.y - 12 && p.x >= bar.x && p.x < bar.y) {
        let n = u32((p.x - bar.x) * steps / (bar.y - bar.x)) + 1u;
        return select(count_color(n), quad_color(n), quads);
    }
    if (!quads) {
        return count_color(u32(max(textureLoad(src_tex, p, 0).r, 0.0) + 0.5));
    }
    let q = p - p % 2;
    let last = dims - 1;
    let a = textureLoad(samples, min(q, last), 0).rgb;
    let b = textureLoad(samples, min(q + vec2<i32>(1, 0), last), 0).rgb;
    let c = textureLoad(samples, min(q + vec2<i32>(0, 1), last), 0).rgb;
    let d = textureLoad(samples, min(q + vec2<i32>(1, 1), last), 0).rgb;
    let n = u32(a.x > 0.0) + u32(b.x > 0.0 && any(b != a)) + u32(c.x > 0.0 && any(c != a) && any(c != b))
        + u32(d.x > 0.0 && any(d != a) && any(d != b) && any(d != c));
    return quad_color(n);
}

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

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

// Farbkorrektur nach `colorGrading.xml`: je Helligkeitsbereich Sättigung, Kontrast um 18 % Grau, Gamma, Verstärkung.
// Die Engine rechnet im weiten Farbraum AP1, damit kräftige Farben nicht umschlagen.
const AP1_LUMA: vec3f = vec3f(0.2722287, 0.6740818, 0.0536895);

fn srgb_to_ap1(c: vec3f) -> vec3f {
    return vec3f(
        dot(c, vec3f(0.613100, 0.339520, 0.047380)),
        dot(c, vec3f(0.070191, 0.916359, 0.013450)),
        dot(c, vec3f(0.020620, 0.109570, 0.869810)),
    );
}

fn ap1_to_srgb(c: vec3f) -> vec3f {
    return vec3f(
        dot(c, vec3f(1.705040, -0.621778, -0.083262)),
        dot(c, vec3f(-0.130249, 1.140795, -0.010546)),
        dot(c, vec3f(-0.024013, -0.128966, 1.152979)),
    );
}

fn grade_range(c: vec3f, i: u32) -> vec3f {
    let luma = dot(c, AP1_LUMA);
    var v = max(mix(vec3f(luma), c, blit.grading[i].rgb), vec3f(0.0));
    v = pow(v / 0.18, blit.grading[i + 1u].rgb) * 0.18;
    v = pow(v, 1.0 / max(blit.grading[i + 2u].rgb, vec3f(0.01)));
    return v * blit.grading[i + 3u].rgb;
}

fn grade(c: vec3f) -> vec3f {
    let luma = dot(c, AP1_LUMA);
    let shadows = 1.0 - smoothstep(0.0, max(blit.env.z, 1e-4), luma);
    let highlights = smoothstep(min(blit.env.w, 0.999), 1.0, luma);
    return grade_range(c, 0u) * shadows + grade_range(c, 4u) * (1.0 - shadows - highlights) + grade_range(c, 8u) * highlights;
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
        if (blit.flags.z > 1.5) {
            c *= 1.0 - ao;
        } else {
            c -= min(c*0.68, vec3f(0.16)) * ao;
        }
    }
    if (blit.env.x > 0.5) {
        c = max(ap1_to_srgb(grade(srgb_to_ap1(max(c, vec3f(0.0)) * blit.env.y))), vec3f(0.0));
    }
    c = select(tonemap_aces(c), clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), blit.flags.x > 0.5);
    if (blit.flags.w > 0.5) {
        c = srgb_to_linear(counted(select(clamp(vec2i(p),vec2i(0),vec2i(dims)-1),q,inside), vec2<i32>(dims)));
    }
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
