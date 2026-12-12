// Gemeinsame Deklarationen aller Szene-Shader (wird vor mesh.wgsl bzw. scene.wgsl gesetzt).
// Reverse-Z: Tiefe 1 = Near, 0 = unendlich; Depth-Compare = Greater.

struct Camera {
    view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    position: vec4<f32>, // xyz = Kameraposition, w = Near-Distanz
    sun_dir: vec4<f32>, // xyz = Richtung zur Sonne, w = Intensität
    // x = Vorzeichen Normal-Map-Grün bzgl. dP/dv (-1 = OpenGL/Y+), y = Texturen an, z = Normal Maps an,
    // w = Umgebungslicht-Faktor
    material_options: vec4<f32>,
    // Sonnenfarbe (linear, rgb; aus <Light type="directional">), w = Zeit der Wasseranimation
    sun_color: vec4<f32>,
    // Position der Hauptkamera (LOD/Ausblenden), w = prozeduraler Himmel aktiv.
    view_pos: vec4<f32>,
    sky: vec4<f32>, // Horizontfarbe (linear, rgb), Tageslichtanteil
    selection: vec4<f32>, // Auswahlfarbe (linear, rgb), w = 1: ausgewählte Meshes einfärben
    weather: vec4f, // Wind, Schnee, Nässe, Diagnose
};

struct Instance {
    model: mat4x4<f32>,
    color: vec4<f32>,
    params: vec4<u32>, // x Material, y Billboard, z Schatten, w Instanzparameter-Maske
    overrides: array<vec4f, 6>,
};

@group(0) @binding(0) var<uniform> cam: Camera;
@group(0) @binding(1) var<storage, read> instances: array<Instance>;
// Ergebnis des CPU-Cullings: Indizes in `instances`, pro Draw ab `first_instance`.
@group(0) @binding(2) var<storage, read> visible: array<u32>;

// ---------------------------------------------------------------- Sonnenschatten (Cascaded Shadow Maps)
// Siehe render::shadow. Nur in den Haupt-Pipelines gebunden (Shadow-Pässe nutzen Binding 0–2).

struct Shadow {
    view_proj: array<mat4x4<f32>, 4>,
    splits: vec4<f32>,     // Ende der Kaskaden (Abstand entlang der Blickrichtung)
    texel: vec4<f32>,      // Texelgröße (m)
    depth_bias: vec4<f32>, // Tiefen-Bias (Shadow-Map-Tiefe) je Kaskade
    params: vec4<f32>,     // x = aktiv, y/z = Ausblenden von/bis (m), w = 1/Auflösung
};

@group(0) @binding(3) var<uniform> shadow: Shadow;
@group(0) @binding(4) var shadow_map: texture_depth_2d_array;
@group(0) @binding(5) var shadow_cmp: sampler_comparison;

// Anteil Sonnenlicht (0 = Schatten, 1 = voll) an `world_pos` mit geometrischer Normale `n`.
// Ohne Schleifen (FXC): Kaskade per Vergleich, 4 Vergleichs-Taps (je 2×2 bilinear = weiches PCF).
fn sun_shadow(world_pos: vec3<f32>, n: vec3<f32>) -> f32 {
    if (shadow.params.x < 0.5) {
        return 1.0;
    }
    let d = -(cam.view * vec4<f32>(world_pos, 1.0)).z;
    if (d >= shadow.params.z) {
        return 1.0;
    }
    let c = u32(d > shadow.splits.x) + u32(d > shadow.splits.y) + u32(d > shadow.splits.z);
    let l = normalize(cam.sun_dir.xyz);
    let ndl = clamp(dot(n, l), 0.0, 1.0);
    let texel = shadow.texel[c];
    // Normal-Offset gegen Akne (stärker bei streifendem Licht)
    let p = world_pos + n * (texel * (0.6 + 1.4 * (1.0 - ndl)));
    let q = shadow.view_proj[c] * vec4<f32>(p, 1.0);
    let uv = vec2<f32>(q.x * 0.5 + 0.5, 0.5 - q.y * 0.5);
    let z = q.z - shadow.depth_bias[c];
    let o = shadow.params.w * 0.75;
    let s = textureSampleCompareLevel(shadow_map, shadow_cmp, uv + vec2<f32>(-o, -o), c, z)
        + textureSampleCompareLevel(shadow_map, shadow_cmp, uv + vec2<f32>(o, -o), c, z)
        + textureSampleCompareLevel(shadow_map, shadow_cmp, uv + vec2<f32>(-o, o), c, z)
        + textureSampleCompareLevel(shadow_map, shadow_cmp, uv + vec2<f32>(o, o), c, z);
    let fade = smoothstep(shadow.params.y, shadow.params.z, d);
    return mix(s * 0.25, 1.0, fade);
}

fn sky_ambient(n: vec3<f32>) -> vec3<f32> {
    let sky = vec3<f32>(0.20, 0.23, 0.29);
    let ground = vec3<f32>(0.06, 0.055, 0.05);
    return mix(ground, sky, n.y * 0.5 + 0.5) * mix(0.22, 1.0, cam.sky.w);
}

// Prozeduraler Himmel ohne Sonnenscheibe, auch als Reflexionsfarbe für Wasser.
fn sky_radiance(dir: vec3<f32>) -> vec3<f32> {
    if (cam.view_pos.w == 0.0) {
        return sky_ambient(dir);
    }
    let altitude = clamp(abs(dir.y), 0.0, 1.0);
    let up = 1.029563 * altitude * inverseSqrt(altitude + 0.06);
    let zenith = mix(vec3<f32>(0.006, 0.011, 0.027), vec3<f32>(0.095, 0.25, 0.56), cam.sky.w);
    let nadir = mix(vec3<f32>(0.005, 0.007, 0.012), vec3<f32>(0.095, 0.11, 0.13), cam.sky.w);
    return mix(cam.sky.rgb, select(nadir, zenith, dir.y >= 0.0), up);
}

fn distance_fog(color: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    let d = distance(world_pos, cam.position.xyz);
    let f = 1.0 - exp(-d * 0.00035);
    return mix(color, cam.sky.rgb, clamp(f, 0.0, 1.0));
}

