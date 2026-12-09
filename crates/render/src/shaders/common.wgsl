// Gemeinsame Deklarationen aller Szene-Shader (wird vor mesh.wgsl bzw. scene.wgsl gesetzt).
// Reverse-Z: Tiefe 1 = Near, 0 = unendlich; Depth-Compare = Greater.

struct Camera {
    view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    position: vec4<f32>,
    sun_dir: vec4<f32>, // xyz = Richtung zur Sonne, w = Intensität
    // x = Vorzeichen Normal-Map-Grün bzgl. dP/dv (-1 = OpenGL/Y+), y = Texturen an, z = Normal Maps an,
    // w = Umgebungslicht-Faktor
    material_options: vec4<f32>,
};

struct Instance {
    model: mat4x4<f32>,
    color: vec4<f32>,
    params: vec4<u32>, // x = Material-Index, y = Billboard (1)
};

@group(0) @binding(0) var<uniform> cam: Camera;
@group(0) @binding(1) var<storage, read> instances: array<Instance>;
// Ergebnis des CPU-Cullings: Indizes in `instances`, pro Draw ab `first_instance`.
@group(0) @binding(2) var<storage, read> visible: array<u32>;

fn sky_ambient(n: vec3<f32>) -> vec3<f32> {
    let sky = vec3<f32>(0.20, 0.23, 0.29);
    let ground = vec3<f32>(0.06, 0.055, 0.05);
    return mix(ground, sky, n.y * 0.5 + 0.5);
}

fn distance_fog(color: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    let d = distance(world_pos, cam.position.xyz);
    let f = 1.0 - exp(-d * 0.00035);
    return mix(color, vec3<f32>(0.035, 0.037, 0.042), clamp(f, 0.0, 1.0));
}

