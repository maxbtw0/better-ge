// Meshes mit Materialien (Standard-Texturen Diffuse/Normal/Gloss, GGX). Vor diesem Text stehen
// common.wgsl und textures_bindless.wgsl bzw. textures_none.wgsl.

// ---------------------------------------------------------------- Materialien (Gruppe 1 der Mesh-Pipelines)

struct Material {
    color: vec4<f32>,
    pbr: vec4<f32>,       // Glätte, Metalligkeit, Verdeckung, Bump-Tiefe
    textures: vec4<u32>,  // Diffuse, Normal, Gloss, Emissive (0 = keine)
    params: vec4<f32>,    // x = Alpha-Test-Schwelle (0 = aus)
};

@group(1) @binding(0) var<storage, read> materials: array<Material>;
@group(1) @binding(1) var tex_sampler: sampler;
// `sample_tex(index, uv, ddx, ddy)` kommt aus textures_bindless.wgsl bzw. textures_none.wgsl.

// ---------------------------------------------------------------- Meshes

struct MeshIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec4<f32>,
    @builtin(instance_index) instance: u32,
};

struct MeshOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) tangent: vec4<f32>,
    @location(5) @interpolate(flat) material: u32,
};

// Kachelanzahl des Billboard-Atlas (GIANTS `atlasGridSize`, Standard 8 × 8).
const BILLBOARD_GRID: f32 = 8.0;

@vertex
fn vs_mesh(in: MeshIn) -> MeshOut {
    let inst = instances[visible[in.instance]];
    var out: MeshOut;
    if (inst.params.y == 1u) {
        // Billboard-Näherung: lokale XY-Ebene um die Hochachse (lokales Y) zur Kamera drehen,
        // eine Atlas-Kachel (unten links in GIANTS-UV = unterste Bildzeile) verwenden.
        let c = inst.model[3].xyz;
        let up = inst.model[1].xyz;
        let s = length(inst.model[0].xyz);
        let upn = normalize(up);
        var tc = cam.position.xyz - c;
        tc = tc - upn * dot(tc, upn);
        var fwd = normalize(inst.model[2].xyz);
        if (dot(tc, tc) > 1e-8) {
            fwd = normalize(tc);
        }
        let right = cross(upn, fwd);
        let world = c + right * (in.position.x * s) + up * in.position.y + fwd * (in.position.z * s);
        out.clip = cam.view_proj * vec4<f32>(world, 1.0);
        out.world_pos = world;
        out.normal = fwd;
        out.uv = vec2<f32>(in.uv.x / BILLBOARD_GRID, 1.0 - (1.0 - in.uv.y) / BILLBOARD_GRID);
        out.tangent = vec4<f32>(right, 0.0);
    } else {
        let world = inst.model * vec4<f32>(in.position, 1.0);
        out.clip = cam.view_proj * world;
        out.world_pos = world.xyz;
        // Annahme: uniforme Skalierung. Für nicht-uniforme Skalierung kommt später eine Normalenmatrix in Instance.
        out.normal = (inst.model * vec4<f32>(in.normal, 0.0)).xyz;
        out.uv = in.uv;
        out.tangent = vec4<f32>((inst.model * vec4<f32>(in.tangent.xyz, 0.0)).xyz, in.tangent.w);
    }
    out.color = inst.color;
    out.material = inst.params.x;
    return out;
}

const PI: f32 = 3.14159265;

// GGX/Smith/Schlick (Cook-Torrance), mit π multipliziert (Sonnenintensität = Lambert-Skala wie bisher).
fn brdf(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, albedo: vec3<f32>, rough: f32, metal: f32) -> vec3<f32> {
    let h = normalize(l + v);
    let ndl = max(dot(n, l), 0.0);
    let ndv = max(dot(n, v), 1e-4);
    let ndh = max(dot(n, h), 0.0);
    let vdh = max(dot(v, h), 0.0);
    let a = rough * rough;
    let a2 = a * a;
    let d0 = ndh * ndh * (a2 - 1.0) + 1.0;
    let d = a2 / (PI * d0 * d0);
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let g = (ndv / (ndv * (1.0 - k) + k)) * (ndl / (ndl * (1.0 - k) + k));
    let f0 = mix(vec3<f32>(0.04), albedo, metal);
    let f = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vdh, 5.0);
    let spec = d * g * f / max(4.0 * ndl * ndv, 1e-4);
    let kd = (vec3<f32>(1.0) - f) * (1.0 - metal);
    return (kd * albedo + spec * PI) * ndl;
}

// Mode: 0 = deckend, 1 = Alpha-Test, 2 = Alpha-Blending.
fn shade_mesh(in: MeshOut, front: bool, mode: u32) -> vec4<f32> {
    let mat = materials[in.material];
    // Ableitungen vorab (uniformer Kontrollfluss), Texturzugriffe per textureSampleGrad.
    let ddx = dpdx(in.uv);
    let ddy = dpdy(in.uv);
    let dpx = dpdx(in.world_pos);
    let dpy = dpdy(in.world_pos);
    let tex_on = cam.material_options.y > 0.5;
    let s_diffuse = sample_tex(mat.textures.x, in.uv, ddx, ddy);
    let s_normal = sample_tex(mat.textures.y, in.uv, ddx, ddy);
    let s_gloss = sample_tex(mat.textures.z, in.uv, ddx, ddy);
    let s_emissive = sample_tex(mat.textures.w, in.uv, ddx, ddy);

    // GE: Diffuse Color gilt nur ohne Diffuse Map.
    var base = mat.color;
    if (tex_on && mat.textures.x != 0u) {
        base = s_diffuse;
    }
    if (mode == 1u && base.a < mat.params.x) {
        discard;
    }

    var smoothness = mat.pbr.x;
    var metal = mat.pbr.y;
    var ao = mat.pbr.z;
    if (tex_on && mat.textures.z != 0u) {
        // _specular: R = Glätte, G = Verdeckung, B = Metalligkeit [H]
        smoothness = s_gloss.r;
        ao = s_gloss.g;
        metal = s_gloss.b;
    }

    let n0 = normalize(in.normal);
    var n = n0;
    if (tex_on && cam.material_options.z > 0.5 && mat.textures.y != 0u) {
        var t: vec3<f32>;
        var b: vec3<f32>;
        if (abs(in.tangent.w) > 0.5) {
            // Mesh-Tangente: T = dP/du, B = w · (N × T) = dP/dv
            t = normalize(in.tangent.xyz - n0 * dot(n0, in.tangent.xyz));
            b = cross(n0, t) * in.tangent.w;
        } else {
            // ohne Tangenten: Kotangenten-Rahmen aus Bildschirm-Ableitungen (T ~ dP/du, B ~ dP/dv)
            let dp2perp = cross(dpy, n0);
            let dp1perp = cross(n0, dpx);
            let tt = dp2perp * ddx.x + dp1perp * ddy.x;
            let bb = dp2perp * ddx.y + dp1perp * ddy.y;
            let inv = inverseSqrt(max(max(dot(tt, tt), dot(bb, bb)), 1e-20));
            t = tt * inv;
            b = bb * inv;
        }
        let xy = s_normal.xy * 2.0 - 1.0;
        let z = sqrt(clamp(1.0 - dot(xy, xy), 0.0, 1.0));
        let pert = vec2<f32>(xy.x, xy.y * cam.material_options.x) * mat.pbr.w;
        n = normalize(t * pert.x + b * pert.y + n0 * z);
    }
    // doppelseitig (doubleSided, Pipeline ohne Culling): Rückseiten mit umgedrehter Normale beleuchten.
    // Einseitige Pipelines cullen Rückseiten, dort ist `front` immer wahr.
    if (!front) {
        n = -n;
    }

    var albedo = base.rgb;
    let selected = in.color.a > 1.5;
    if (selected) {
        albedo = mix(albedo, vec3<f32>(1.0, 0.45, 0.05), 0.65);
    }
    let l = normalize(cam.sun_dir.xyz);
    let v = normalize(cam.position.xyz - in.world_pos);
    let rough = clamp(1.0 - smoothness, 0.04, 1.0);
    let sun = vec3<f32>(1.0, 0.96, 0.9) * cam.sun_dir.w;
    var c = brdf(n, v, l, albedo, rough, metal) * sun;
    // Umgebung: Halbkugel diffus + einfache spiegelnde Näherung (Fresnel mit Rauheit)
    let ndv = max(dot(n, v), 0.0);
    let f0 = mix(vec3<f32>(0.04), albedo, metal);
    let fr = f0 + (max(vec3<f32>(1.0 - rough), f0) - f0) * pow(1.0 - ndv, 5.0);
    let r = reflect(-v, n);
    let amb = cam.material_options.w;
    c += (albedo * (1.0 - metal) * (vec3<f32>(1.0) - fr) * sky_ambient(n) + fr * sky_ambient(r) * mix(1.6, 0.6, rough)) * ao * amb;
    if (tex_on && mat.textures.w != 0u) {
        c += s_emissive.rgb;
    }
    if (selected) {
        // Rand-Leuchten (Fresnel) als Outline-Ersatz
        let rim = pow(1.0 - max(dot(n, v), 0.0), 2.0);
        c += vec3<f32>(1.0, 0.55, 0.1) * (0.25 + rim * 1.2);
    }
    c = distance_fog(c, in.world_pos);
    var alpha = 1.0;
    if (mode == 2u) {
        alpha = base.a;
    }
    return vec4<f32>(c, alpha);
}

@fragment
fn fs_mesh(in: MeshOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return shade_mesh(in, front, 0u);
}

@fragment
fn fs_mesh_cutout(in: MeshOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return shade_mesh(in, front, 1u);
}

@fragment
fn fs_mesh_blend(in: MeshOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return shade_mesh(in, front, 2u);
}

