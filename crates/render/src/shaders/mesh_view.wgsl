// Mesh-Viewer: Flächen, Linien und Punkte in fertigen Bildschirmfarben (Gamma), vormultipliziert.

struct Params {
    view_proj: mat4x4<f32>,
    color: vec4<f32>,
    // xyz = Kameraposition, w = 1: beleuchtet
    eye: vec4<f32>,
    // xy = Bildgröße (Pixel), z = Punktgröße (Pixel), w = Tiefenfaktor (> 1: näher)
    view: vec4<f32>,
    // x = Anteil der Vertexfarbe
    mix: vec4<f32>,
}
@group(0) @binding(0) var<uniform> p: Params;

struct FillOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
}

fn project(position: vec3<f32>) -> vec4<f32> {
    var c = p.view_proj * vec4<f32>(position, 1.0);
    c.z *= p.view.w;
    return c;
}

@vertex
fn vs_fill(@location(0) position: vec3<f32>, @location(1) normal: vec3<f32>, @location(2) color: vec4<f32>) -> FillOut {
    return FillOut(project(position), position, normal, color);
}

@fragment
fn fs_fill(in: FillOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // ohne brauchbare Normale: Fläche aus der Bildschirm-Ableitung
    let face = cross(dpdx(in.world), dpdy(in.world));
    let base = mix(p.color.rgb, in.color.rgb, p.mix.x);
    var light = 1.0;
    if p.eye.w > 0.0 {
        let n = select(in.normal, face, dot(in.normal, in.normal) < 1e-6);
        let to_eye = normalize(p.eye.xyz - in.world);
        let facing = abs(dot(normalize(n + vec3<f32>(1e-12)), to_eye));
        // Rückseiten dunkler, damit falsch herum liegende Dreiecke auffallen
        light = (0.3 + 0.7 * facing) * select(0.45, 1.0, front);
    }
    return vec4<f32>(base * light * p.color.a, p.color.a);
}

@vertex
fn vs_line(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return project(position);
}

@vertex
fn vs_point(@location(0) position: vec3<f32>, @builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    var c = project(position);
    let corner = vec2<f32>(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
    c.x += corner.x * p.view.z / p.view.x * c.w;
    c.y += corner.y * p.view.z / p.view.y * c.w;
    return c;
}

@fragment
fn fs_flat() -> @location(0) vec4<f32> {
    return vec4<f32>(p.color.rgb * p.color.a, p.color.a);
}
