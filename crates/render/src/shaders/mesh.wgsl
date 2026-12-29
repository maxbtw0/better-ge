// Meshes mit Materialien (Standard-Texturen Diffuse/Normal/Gloss, GGX) und Shader-Familien der GIANTS-Custom-
// Shader (siehe docs/format/shaders.md). Vor diesem Text stehen common.wgsl und textures_bindless.wgsl bzw.
// textures_none.wgsl.
//
// FXC (DX12): keine Schleifen – alles ist von Hand entrollt (früherer Bug: „unable to unroll loop“).

// ---------------------------------------------------------------- Materialien (Gruppe 1 der Mesh-Pipelines)

struct Material {
    color: vec4<f32>,
    pbr: vec4<f32>,       // Glätte, Metalligkeit, Verdeckung, Bump-Tiefe
    textures: vec4<u32>,  // Diffuse, Normal, Gloss, Emissive (0 = keine)
    params: vec4<f32>,    // x = Alpha-Test-Schwelle (0 = aus), yz = backfaceDiffuseScale bzw. Transluzenz/AO-Exponent, w = Rückseiten-Normale umdrehen
    shader: vec4<u32>,    // x = Familie, y = Masken-Textur, z = Alpha-Quelle, w = Jahreszeiten-Atlas
    bb_center: vec4<f32>, // Impostor: aabbCenter, w = Rastergröße
    bb_extent: vec4<f32>, // Impostor: aabbHalfExtent
    plant: vec4<f32>,     // Foliage PLANT_ROTATION: Zufall ±x, Winkel y, z = aktiv
    paint_maps: vec4<u32>, // Vertex Paint: Diffuse, Normal, Alpha-Noise, Alpha-Maske
    paint_params: vec4<f32>, // UV-Skalierung, alphaShift, Modus
    paint_alpha: vec4<f32>, // Kontrast und Helligkeit der Alpha-Maske
    water_fog_color: vec4<f32>,
    water_fog_depth: vec4<f32>,
    water_bump: vec4<f32>,
    water_flow: vec4<f32>,
    water_surface: vec4<f32>,
    water_options: vec4<u32>,
    gsl: vec4<u32>, // Programm und Flags
    gsl_params: array<vec4f, 48>,
    gsl_maps: array<vec4u, 4>,
    gsl_layers: array<vec4u, 5>, // Schichten je Texturkennung, 0 = zwei Ebenen übereinander
};

const FAMILY_STANDARD: u32 = 0u;
const FAMILY_TREE_BRANCH: u32 = 1u;
const FAMILY_BILLBOARD: u32 = 2u;
const FAMILY_FOLIAGE: u32 = 3u;

const ALPHA_DIFFUSE: u32 = 0u;
const ALPHA_MASK_RED: u32 = 1u;
const ALPHA_SEASONAL: u32 = 2u;

@group(1) @binding(0) var<storage, read> materials: array<Material>;
@group(1) @binding(1) var tex_sampler: sampler;
// `sample_tex(index, uv, ddx, ddy)` kommt aus textures_bindless.wgsl bzw. textures_none.wgsl.

// ---------------------------------------------------------------- Meshes

struct MeshIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec4<f32>,
    @location(4) uv1: vec2f,
    @location(5) generic: f32,
    @location(6) paint: vec4f,
    // UV2/UV3 (GIANTS texCoords2/3, halbe Genauigkeit)
    @location(7) uv23: vec4f,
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
    @location(7) local_pos: vec3f,
    @location(8) local_normal: vec3f,
    @location(9) uv1: vec2f,
    // GSL-Programme: Placeable-Abschnitte bzw. flache VS_OUTPUT-Felder der allgemeinen Übersetzung
    @location(10) @interpolate(flat) sections: vec4f,
    // GSL-Programme: x = Placeable-Ausblendung, sonst VS_OUTPUT-Felder (mit local_pos, local_normal, uv1, gsl1)
    @location(11) gsl0: vec4f,
    // Debug-Ansichten: Vertexfarbe, Instanz-Id (Bits 0–25) + LOD-Code (Bits 26–31, Stufe + 1), Provoking Vertex
    @location(12) vertex_color: vec4f,
    @location(13) @interpolate(flat) debug_id: u32,
    // w = 1: empfängt Schatten (receiveShadows)
    @location(14) @interpolate(flat) tri_anchor: vec4f,
    // GSL_VARYINGS
};

// Impostor (eigene Pipelines, damit Standard-Meshes keine zusätzlichen Varyings/Register tragen).
struct BillboardOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    // Objekt-Y in Welt (für die Objektraum-Normal-Map)
    @location(1) obj_y: vec3<f32>,
    @location(2) color: vec4<f32>,
    // Objekt-X in Welt
    @location(3) obj_x: vec3<f32>,
    @location(4) @interpolate(flat) material: u32,
    // kachellokale UV der drei überblendeten Kacheln, Gewichte w1/w2 (w3 = 1 − w1 − w2)
    @location(5) uv12: vec4<f32>,
    @location(6) uv3w: vec4<f32>,
    // Kacheln (x | y << 16) im GIANTS-Raster (Zeile 0 = unten im Bild), w = Debug-Id wie MeshOut.debug_id
    @location(7) @interpolate(flat) frames: vec4<u32>,
};

// ---------------------------------------------------------------- Halbkugel-Oktaeder-Impostor
// Nachbildung von billboardSemiOctahedronShader.xml (normalVectorToHemiOctahedronUV, virtualPlaneUV, …).

fn hemi_oct_uv(n: vec3<f32>) -> vec2<f32> {
    let o = n / (abs(n.x) + abs(n.y) + abs(n.z));
    return vec2<f32>(o.x + o.z, o.z - o.x) * 0.5 + 0.5;
}

fn hemi_oct_dir(uv: vec2<f32>) -> vec3<f32> {
    let x = uv.x - uv.y;
    let z = -1.0 + uv.x + uv.y;
    let y = 1.0 - abs(x) - abs(z);
    return normalize(vec3<f32>(x, y, z));
}

// Kachellokale UV (0..1, v nach unten) des Vertex in der virtuellen Ebene der Kachel `frame`.
fn bb_plane_uv(frame: vec2<f32>, n1: f32, pivot_ray: vec3<f32>, vert_ray: vec3<f32>, half: vec2<f32>) -> vec2<f32> {
    let n = hemi_oct_dir(frame / n1);
    let up = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 1.0, 0.0), abs(n.y) <= 0.999);
    let px = normalize(cross(n, up));
    let py = normalize(cross(px, n));
    let off = vert_ray * (dot(n, pivot_ray) / dot(n, vert_ray)) - pivot_ray;
    return vec2<f32>(dot(px, off), dot(py, off)) / (2.0 * half) + 0.5;
}

fn bb_pack(f: vec2<f32>) -> u32 {
    return u32(f.x) | (u32(f.y) << 16u);
}

// Atlas-UV (GPU, Zeile 0 oben) einer Kachel: GIANTS-Zeile f.y liegt im Bild bei Zeile n − 1 − f.y.
fn bb_atlas_uv(local: vec2<f32>, frame: u32, n: f32) -> vec2<f32> {
    let f = vec2<f32>(f32(frame & 0xffffu), f32(frame >> 16u));
    let l = clamp(local, vec2<f32>(0.0), vec2<f32>(1.0));
    return vec2<f32>((f.x + l.x) / n, (n - 1.0 - f.y + l.y) / n);
}

// Debug-Id: Instanz (sortierte GPU-Position) in Bits 0–25, LOD-Code aus Instance.params.y (Bits 2–7) in Bits 26–31.
fn mesh_debug_id(gpu_index: u32, params_y: u32) -> u32 {
    return (gpu_index & 0x03ffffffu) | (((params_y >> 2u) & 63u) << 26u);
}

// castsShadows der Instanz (Instance.params.y Bit 8).
fn debug_casts(debug_id: u32) -> bool {
    let id = debug_id & 0x03ffffffu;
    return id == 0u || (instances[id].params.y & 256u) != 0u; // 0 = Foliage und Decals
}

@vertex
fn vs_mesh(input: MeshIn) -> MeshOut {
    let inst = instances[visible[input.instance]];
    var in = input;
    if (inst.params.y & 2u) != 0u { in.uv1 = input.uv; }
    var out: MeshOut;
    // PLACEABLE_MATERIAL
    var pos = in.position;
    var norm = in.normal;
    var tangent = in.tangent.xyz;
    var tangent_w = in.tangent.w;
    var uv = in.uv;
    var vertex_color = in.paint;
    out.local_pos = pos;
    out.local_normal = norm;
    out.uv1 = in.uv1;
    // GET_POSITION_VS
    let world = inst.model * vec4<f32>(pos, 1.0);
    out.clip = cam.view_proj * world;
    // VS_END
    out.world_pos = world.xyz;
    // Annahme: uniforme Skalierung. Für nicht-uniforme Skalierung kommt später eine Normalenmatrix in Instance.
    out.normal = (inst.model * vec4<f32>(norm, 0.0)).xyz;
    out.uv = uv;
    out.tangent = vec4<f32>((inst.model * vec4<f32>(tangent, 0.0)).xyz, tangent_w);
    out.color = inst.color;
    out.material = inst.params.x;
    out.vertex_color = vertex_color;
    out.debug_id = mesh_debug_id(visible[input.instance], inst.params.y);
    // GSL_VERTEX
    out.tri_anchor = vec4f(out.world_pos, f32(inst.params.z));
    return out;
}

@vertex
fn vs_billboard(in: MeshIn) -> BillboardOut {
    let inst = instances[visible[in.instance]];
    let mat = materials[inst.params.x];
    var out: BillboardOut;
    // Kamera im Objektraum (Pivot = aabbCenter), nur obere Halbkugel
    let a = mat3x3<f32>(inst.model[0].xyz, inst.model[1].xyz, inst.model[2].xyz);
    let pivot = (inst.model * vec4<f32>(mat.bb_center.xyz, 1.0)).xyz;
    let r0 = cross(a[1], a[2]);
    let r1 = cross(a[2], a[0]);
    let r2 = cross(a[0], a[1]);
    let inv = transpose(mat3x3<f32>(r0, r1, r2)) * (1.0 / dot(a[0], r0));
    var cam_os = inv * (cam.position.xyz - pivot);
    cam_os.y = max(cam_os.y, 0.0);
    let dir = normalize(cam_os + vec3<f32>(0.0, 1e-6, 0.0));
    let pivot_ray = cam_os * 20.0;
    // Kacheln: floor + zwei Nachbarn, Dreiecks-Gewichte (quadBlendWeights)
    let n1 = max(mat.bb_center.w - 1.0, 1.0);
    let grid = clamp(hemi_oct_uv(dir) * n1, vec2<f32>(0.0), vec2<f32>(n1));
    let f1 = min(floor(grid), vec2<f32>(n1));
    let fr = fract(grid);
    let w = vec4<f32>(min(1.0 - fr.x, 1.0 - fr.y), abs(fr.x - fr.y), min(fr.x, fr.y), ceil(fr.x - fr.y));
    let f2 = clamp(f1 + mix(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), w.w), vec2<f32>(0.0), vec2<f32>(n1));
    let f3 = clamp(f1 + vec2<f32>(1.0), vec2<f32>(0.0), vec2<f32>(n1));
    // Quad senkrecht zur Blickrichtung (uvToBillboardPosition), GPU-UV: v = 0 oben
    var bx = cross(vec3<f32>(0.0, 1.0, 0.0), dir);
    if (dot(bx, bx) < 1e-10) {
        bx = vec3<f32>(1.0, 0.0, 0.0);
    }
    bx = normalize(bx);
    let by = normalize(cross(bx, dir));
    let half = mat.bb_extent.xy;
    let q = (in.uv - 0.5) * 2.0 * half;
    let vpos = bx * q.x + by * q.y;
    let vert_ray = pivot_ray - vpos;
    out.uv12 = vec4<f32>(bb_plane_uv(f1, n1, pivot_ray, vert_ray, half), bb_plane_uv(f2, n1, pivot_ray, vert_ray, half));
    out.uv3w = vec4<f32>(bb_plane_uv(f3, n1, pivot_ray, vert_ray, half), w.x, w.y);
    out.frames = vec4<u32>(bb_pack(f1), bb_pack(f2), bb_pack(f3), mesh_debug_id(visible[in.instance], inst.params.y));
    let world = inst.model * vec4<f32>(mat.bb_center.xyz + vpos, 1.0);
    out.clip = cam.view_proj * world;
    out.world_pos = world.xyz;
    out.obj_y = normalize(a[1]);
    out.obj_x = normalize(a[0]);
    out.color = inst.color;
    out.material = inst.params.x;
    return out;
}

const PI: f32 = 3.14159265;

// Lichtformel der Engine, gleich wie gsl_light in gsl_host.wgsl: GGX ohne 1/π (Sonnenintensität = Lambert-Skala),
// Schlick-Sichtbarkeit, Fresnel bei rauen Nichtmetallen abgeschwächt.
// `irr` = diffuse Bestrahlung (Standard: N·L; Baum-Shader: Licht von hinten über backfaceDiffuseScale).
fn brdf(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, albedo: vec3<f32>, rough: f32, metal: f32, irr: f32) -> vec3<f32> {
    return brdf_split(n, v, l, albedo, rough, metal, irr, 1.0);
}

// Wie brdf, spiegelnder Anteil mit `spec_scale` (emitSpecular der Lichter).
fn brdf_split(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, albedo: vec3<f32>, rough: f32, metal: f32, irr: f32, spec_scale: f32) -> vec3<f32> {
    let h = normalize(l + v);
    let ndl = max(dot(n, l), 0.0);
    let ndv = clamp(abs(dot(n, v)) + 0.00001, 0.0, 1.0);
    let ndh = clamp(dot(n, h), 0.0, 1.0);
    let a = rough * rough;
    let a2 = a * a;
    let d0 = ndh * ndh * (a2 - 1.0) + 1.0;
    let d = clamp(a2 / max(d0 * d0, 1e-8), 0.0, 150.0);
    let k = 0.5 * a;
    let vis = 0.25 / max((ndv * (1.0 - k) + k) * (ndl * (1.0 - k) + k), 1e-6);
    let f0 = mix(vec3<f32>(0.04), albedo, metal);
    let edge = pow(1.0 - clamp(dot(v, h), 0.0, 1.0), 5.0) * mix(1.0, 0.3, a * (1.0 - metal));
    let f = f0 + (vec3<f32>(1.0) - f0) * edge;
    return albedo * (1.0 - metal) * (vec3<f32>(1.0) - f0) * irr + f * (d * vis * ndl * spec_scale);
}

// Oberfläche an einer UV: Grundfarbe + Alpha (je nach Alpha-Quelle/Jahreszeiten-Atlas), Normal- und Gloss-Map roh.
struct Surface {
    base: vec4<f32>,
    normal: vec4<f32>,
    gloss: vec4<f32>,
};

fn sample_surface(mat: Material, uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>, tex_on: bool) -> Surface {
    var s: Surface;
    s.base = mat.color;
    s.normal = vec4<f32>(0.5, 0.5, 1.0, 1.0);
    s.gloss = vec4<f32>(0.0);
    if (!tex_on) {
        return s;
    }
    var mask = vec4<f32>(1.0);
    if (mat.shader.y != 0u) {
        mask = sample_tex(mat.shader.y, uv, ddx, ddy);
    }
    if (mat.textures.x != 0u) {
        if (mat.shader.w != 0u) {
            // 2×2-Jahreszeiten-Atlas (Bild): oben rechts Sommer, unten rechts Äste. Blätteranteil aus Maske G.
            let summer = sample_tex(mat.textures.x, uv * 0.5 + vec2<f32>(0.5, 0.0), ddx * 0.5, ddy * 0.5);
            let branches = sample_tex(mat.textures.x, uv * 0.5 + vec2<f32>(0.5, 0.5), ddx * 0.5, ddy * 0.5);
            let leaves = clamp(2.0 * mask.g, 0.0, 1.0);
            s.base = vec4<f32>(mix(branches.rgb, summer.rgb, leaves), summer.a);
        } else {
            s.base = sample_tex(mat.textures.x, uv, ddx, ddy);
        }
    }
    if (mat.shader.z == ALPHA_MASK_RED) {
        s.base.a = mask.r;
    } else if (mat.shader.z == ALPHA_SEASONAL) {
        s.base.a = mask.r + mask.g;
    }
    if (mat.textures.y != 0u) {
        s.normal = sample_tex(mat.textures.y, uv, ddx, ddy);
    }
    if (mat.textures.z != 0u) {
        s.gloss = sample_tex(mat.textures.z, uv, ddx, ddy);
    }
    return s;
}

fn selection_glow(ndv: f32) -> vec3<f32> {
    let rim = pow(1.0 - clamp(ndv, 0.0, 1.0), 2.0);
    return mix(cam.selection.rgb, vec3<f32>(1.0), 0.05) * (0.25 + rim * 1.2);
}

// Auswahl einfärben? (Im Drahtgitter-Modus bleibt das Mesh unverändert.)
fn tint_selected(selected: bool) -> bool {
    return selected && cam.selection.w > 0.5;
}

// Beleuchtung (gemeinsam für Meshes und Impostoren). `gloss`: Werte der Gloss Map (falls vorhanden).
// `shadow`: Anteil Sonnenlicht (sun_shadow), 1 = unbeschattet.
// Glätte, Metalligkeit, Verdeckung eines Materials (Werte bzw. Gloss Map), wie in shade_lit verwendet.
fn pbr_values(mat: Material, gloss: vec4<f32>, tex_on: bool) -> vec3<f32> {
    var smoothness = mat.pbr.x;
    var metal = mat.pbr.y;
    var ao = mat.pbr.z;
    if (tex_on && mat.textures.z != 0u) {
        // _specular: R = Glätte, G = Verdeckung, B = Metalligkeit [H]
        smoothness = gloss.r;
        ao = gloss.g;
        if (mat.shader.x == FAMILY_FOLIAGE) {
            // fruitGrowthFoliageShader: aoIntensity.x, 0 deaktiviert die gebackene Verdeckung.
            ao = select(1.0, pow(max(ao, 1e-6), mat.params.z), mat.params.z > 0.0);
        }
        metal = gloss.b;
    }
    if (mat.shader.x != FAMILY_STANDARD) {
        metal = 0.0; // Baum-Shader: „we do not have metalness on the branches“
    }
    return vec3<f32>(smoothness, metal, ao);
}

// diffuse Bestrahlung (GET_LIGHTING_POST_SHADING_ANGLES_FS der Baum-Shader); `ndl` = N·L ungeklemmt.
fn diffuse_irr(mat: Material, ndl: f32) -> f32 {
    let family = mat.shader.x;
    var irr = max(ndl, 0.0);
    if (family == FAMILY_TREE_BRANCH) {
        irr = select(clamp(-ndl * mat.params.y + mat.params.z, 0.0, 1.0), ndl, ndl > 0.0);
    } else if (family == FAMILY_BILLBOARD) {
        irr = mat.params.z * clamp(select(-ndl * mat.params.y, ndl, ndl > 0.0), 0.0, 1.0);
    } else if (family == FAMILY_FOLIAGE) {
        // fruitGrowthFoliageShader: Rückseite mit translucencyAmount (params.y)
        irr = clamp(select(-ndl * mat.params.y, ndl, ndl > 0.0), 0.0, 1.0);
    }
    return irr;
}

// Beitrag der Punkt-/Spotlichter (render::lights); `diffuse_scale` 0 = nur spiegelnd (Debug-Ansicht).
fn local_lit(mat: Material, n: vec3<f32>, v: vec3<f32>, world_pos: vec3<f32>, albedo: vec3<f32>, rough: f32, metal: f32, diffuse_scale: f32, receive: bool) -> vec3<f32> {
    var c = vec3<f32>(0.0);
    let count = local_light_count();
    for (var i = 0u; i < count; i = i + 1u) {
        let a = lamp(i, world_pos, receive, n);
        if (a.w <= 0.0) {
            continue;
        }
        let li = local_lights.lights[i];
        let irr = diffuse_irr(mat, dot(n, a.xyz)) * li.flags.x * diffuse_scale;
        c = c + brdf_split(n, v, a.xyz, albedo, rough, metal, irr, li.flags.y) * li.color_drop.rgb * a.w;
    }
    return c;
}

// `alpha`: Deckkraft. Wie in der Engine (vormultipliziertes Alpha) schwächt sie nur das gestreute Licht, Spiegelungen auf
// Glas bleiben voll erhalten.
fn shade_lit(mat: Material, base: vec3<f32>, gloss: vec4<f32>, n: vec3<f32>, world_pos: vec3<f32>, selected: bool, tex_on: bool, shadow: f32,
    alpha: f32, receive: bool) -> vec3<f32> {
    let pbr = pbr_values(mat, gloss, tex_on);
    let smoothness = pbr.x;
    let metal = pbr.y;
    let ao = pbr.z;
    var albedo = base;
    let tint = tint_selected(selected);
    if (tint) {
        albedo = mix(albedo, cam.selection.rgb, 0.65);
    }
    let v = normalize(cam.position.xyz - world_pos);
    let l = normalize(cam.sun_dir.xyz);
    let rough = clamp(1.0 - smoothness, 0.04, 1.0);
    let sun = cam.sun_color.rgb * cam.sun_dir.w * shadow;
    let irr = diffuse_irr(mat, dot(n, l)) * alpha;
    var c = brdf(n, v, l, albedo, rough, metal, irr) * sun + local_lit(mat, n, v, world_pos, albedo, rough, metal, alpha, receive);
    // Umgebungsbild: Streulicht und Spiegelung passend zur Rauheit
    let ndv = max(dot(n, v), 0.0);
    let f0 = mix(vec3<f32>(0.04), albedo, metal);
    let amb = cam.material_options.w;
    c += (albedo * (1.0 - metal) * sky_ambient(n) * ao * alpha + env_specular(f0, n, v, rough) * specular_occlusion(ndv, ao, rough)) * amb;
    if (tint) {
        c += selection_glow(ndv);
    }
    return c;
}

// Nur die Spiegelung der Lichtquellen aus shade_lit, für Debug-Ansichten.
fn lit_specular(mat: Material, albedo: vec3<f32>, pbr: vec3<f32>, n: vec3<f32>, world_pos: vec3<f32>, shadow: f32) -> vec3<f32> {
    let v = normalize(cam.position.xyz - world_pos);
    let l = normalize(cam.sun_dir.xyz);
    let rough = clamp(1.0 - pbr.x, 0.04, 1.0);
    let sun = cam.sun_color.rgb * cam.sun_dir.w * shadow;
    return brdf(n, v, l, albedo, rough, pbr.y, 0.0) * sun + local_lit(mat, n, v, world_pos, albedo, rough, pbr.y, 0.0, true);
}

// Nur das Umgebungslicht aus shade_lit, für Debug-Ansichten.
fn lit_indirect(albedo: vec3<f32>, pbr: vec3<f32>, n: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    let v = normalize(cam.position.xyz - world_pos);
    let rough = clamp(1.0 - pbr.x, 0.04, 1.0);
    let f0 = mix(vec3<f32>(0.04), albedo, pbr.y);
    return (albedo * (1.0 - pbr.y) * sky_ambient(n) * pbr.z
        + env_specular(f0, n, v, rough) * specular_occlusion(max(dot(n, v), 0.0), pbr.z, rough)) * cam.material_options.w;
}

// Debug-Eingaben einer beleuchteten Material-Oberfläche (Werte wie in shade_lit). `lit`: fertige Farbe.
fn material_debug_in(mat: Material, albedo: vec3<f32>, gloss: vec4<f32>, n: vec3<f32>, geo_n: vec3<f32>, normal_map: vec3<f32>,
    world_pos: vec3<f32>, shadow: f32, tex_on: bool, ddx: vec2<f32>, ddy: vec2<f32>, lit: vec3<f32>) -> DebugIn {
    var d = debug_in_default(world_pos, n, albedo);
    let pbr = pbr_values(mat, gloss, tex_on);
    d.geo_normal = geo_n;
    d.normal_map = normal_map;
    d.pbr = pbr;
    d.shadow = shadow;
    d.irr = diffuse_irr(mat, dot(n, normalize(cam.sun_dir.xyz)));
    d.lit = lit;
    d.spec = lit_specular(mat, albedo, pbr, n, world_pos, shadow);
    d.indirect = lit_indirect(albedo, pbr, n, world_pos);
    if (tex_on && mat.textures.x != 0u) {
        // 2×2-Jahreszeiten-Atlas: Ableitungen ×0,5
        d.texel_level = debug_texel_level(ddx, ddy) - f32(mat.shader.w != 0u);
    }
    return d;
}

// Mode: 0 = deckend, 1 = Alpha-Test, 2 = Alpha-Blending, 3 = projiziertes Decal.
// paint: R, G und A der Vertexfarbe, danach das begrenzte Alpha gewöhnlicher Decals.
// Bodenbewuchs (fs_foliage) statt eines Meshes der Szene.
var<private> is_foliage: bool = false;

fn shade_mesh(in: MeshOut, front: bool, mode: u32, paint: vec4<f32>) -> vec4<f32> {
    let mat = materials[in.material];
    // Ableitungen vorab (uniformer Kontrollfluss), Texturzugriffe per textureSampleGrad.
    let ddx = dpdx(in.uv);
    let ddy = dpdy(in.uv);
    let dpx = dpdx(in.world_pos);
    let dpy = dpdy(in.world_pos);
    let tex_on = cam.material_options.y > 0.5;
    var uv = in.uv;
    var normal_uv = in.uv1;
    let local_dx = dpdx(in.local_pos);
    let local_dy = dpdy(in.local_pos);
    let uv1_dx = dpdx(in.uv1);
    let uv1_dy = dpdy(in.uv1);
    // START_FS
    var surf = sample_surface(mat, uv, ddx, ddy, tex_on);
    // GET_UNNORMALIZED_TANGENT_SPACE_NORMAL_FS
    var detail_normal = vec3<f32>(0.0);
    if (mode == 3u) {
        if (tex_on && mat.paint_params.w != 0.0) {
            // Vertex Paint sampelt die zweite Schicht und das Rauschen entlang der dominanten Weltnormale.
            let an = abs(in.normal);
            let axis = select(select(2u, 1u, an.y > an.z), 0u, an.x > max(an.y, an.z));
            let scale = mat.paint_params.xy;
            let uv = select(select(in.world_pos.xy, in.world_pos.zx, axis == 1u), in.world_pos.zy, axis == 0u) * scale;
            let dx = select(select(dpx.xy, dpx.zx, axis == 1u), dpx.zy, axis == 0u) * scale;
            let dy = select(select(dpy.xy, dpy.zx, axis == 1u), dpy.zy, axis == 0u) * scale;
            if (mat.paint_maps.x != 0u) {
                let detail = sample_tex(mat.paint_maps.x, uv, dx, dy);
                let blend = clamp((1.01 * paint.x - detail.a) / max(0.01 + paint.y, 0.001), 0.0, 1.0);
                surf.base = vec4<f32>(mix(surf.base.rgb, detail.rgb, blend), surf.base.a);
                if (mat.paint_maps.y != 0u) {
                    let normal = sample_tex(mat.paint_maps.y, uv, dx, dy);
                    let terrain_format = mat.paint_params.w == 2.0;
                    detail_normal = blend * (select(normal.xyz, vec3<f32>(normal.xy, 1.0), terrain_format) * 2.0 - 1.0);
                    if (terrain_format) {
                        surf.gloss = mix(surf.gloss, vec4<f32>(normal.b, 1.0, 0.0, 0.0), blend);
                    }
                }
            }
            if (mat.paint_maps.w != 0u) {
                let mask = sample_tex(mat.paint_maps.w, in.uv, ddx, ddy).r;
                surf.base.a = clamp((mask - 0.5) * mat.paint_alpha.x + 0.5 + mat.paint_alpha.y, 0.0, 1.0);
            }
            if (mat.paint_maps.z != 0u) {
                let noise = sample_tex(mat.paint_maps.z, uv, dx, dy).r;
                let shift = mat.paint_params.z;
                surf.base.a *= clamp((paint.z + noise + shift - 1.0) / shift, 0.0, 1.0);
            }
        } else {
            surf.base.a *= paint.w;
        }
    }
    // ALPHA_FS
    let base = surf.base;
    if (mode == 1u && base.a < mat.params.x) {
        discard;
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
        let xy = surf.normal.xy * 2.0 - 1.0;
        let z = sqrt(clamp(1.0 - dot(xy, xy), 0.0, 1.0));
        let surface_normal = vec3<f32>(xy, z) + detail_normal;
        let pert = vec2<f32>(surface_normal.x, surface_normal.y * cam.material_options.x) * mat.pbr.w;
        n = normalize(t * pert.x + b * pert.y + n0 * surface_normal.z);
    }
    // doppelseitig (doubleSided, Pipeline ohne Culling): Rückseiten nur auf Verlangen des Shaders mit umgedrehter Normale
    // beleuchten (Baum-Laub mit isBackFaceNormalFlipped). Einseitige Pipelines cullen Rückseiten, dort ist `front` immer wahr.
    if (!front && mat.params.w > 0.5) {
        n = -n;
    }

    var sh = 1.0;
    if (in.tri_anchor.w != 0.0) {
        // Rückseiten mit der Normale der Vorderseite (Laub hat eigene Regeln).
        let keep = front || (mat.shader.x == FAMILY_STANDARD && mat.params.w < 0.5);
        sh = sun_shadow(in.world_pos, select(-n0, n0, keep));
    }
    var diffuseColor = base.rgb;
    if (is_foliage) {
        diffuseColor = snow_covered(diffuseColor, 0.7);
    }
    // POST_DIFFUSE_COLOR_FS
    var lit_mat = mat;
    // POST_GLOSS_COLOR_FS
    var alpha = 1.0;
    if (mode >= 2u) {
        alpha = base.a;
    }
    // Decals blenden auch die Spiegelung aus (reflectingLightingScale = alpha), ebenso placeableShader (mat.gsl).
    let fade_all = mode == 3u || mat.gsl.x != 0u;
    var c = shade_lit(lit_mat, diffuseColor, surf.gloss, n, in.world_pos, in.color.a > 1.5, tex_on, sh, select(alpha, 1.0, fade_all), in.tri_anchor.w != 0.0) * select(1.0, alpha, fade_all);
    if (tex_on && mat.textures.w != 0u) {
        c += sample_tex(mat.textures.w, in.uv, ddx, ddy).rgb * alpha;
    }
    if (debug_view() == DBG_ALPHA_OVERDRAW) {
        return debug_overdraw(mode >= 2u);
    }
    if (debug_view() != 0u) {
        var dbg_in = material_debug_in(lit_mat, diffuseColor, surf.gloss, n, select(-n0, n0, front), surf.normal.xyz, in.world_pos, sh, tex_on, ddx, ddy, c / max(alpha, 0.01));
        dbg_in.vertex_color = in.vertex_color;
        dbg_in.anchor = in.tri_anchor.xyz;
        dbg_in.pixel_world = max(length(dpx), length(dpy));
        dbg_in.alpha_mode = mode;
        dbg_in.id = (in.debug_id & 0x03ffffffu) * 7919u + in.material;
        dbg_in.lod = in.debug_id >> 26u;
        dbg_in.casts = debug_casts(in.debug_id);
        c = debug_shade(debug_view(), dbg_in);
        if (tint_selected(in.color.a > 1.5)) {
            c = mix(c, cam.selection.rgb / cam.env.y, 0.45);
        }
        c *= alpha;
    }
    // FINAL_POS_FS
    // Durchsichtige Flächen nehmen nur so viel Nebel an, wie sie verdecken.
    c = distance_fog(c, in.world_pos) - distance_fog(vec3<f32>(0.0), in.world_pos) * (1.0 - alpha);
    return vec4<f32>(c, alpha);
}

@fragment
fn fs_mesh(in: MeshOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let mode = 0u;
    // GSL_FRAGMENT_OPAQUE
    return shade_mesh(in, front, mode, vec4<f32>(0.0));
}

@fragment
fn fs_mesh_cutout(in: MeshOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let mode = 1u;
    // GSL_FRAGMENT_OPAQUE
    return shade_mesh(in, front, mode, vec4<f32>(0.0));
}

@fragment
fn fs_mesh_blend(in: MeshOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let mode = 2u;
    // GSL_FRAGMENT_BLEND
    return shade_mesh(in, front, mode, vec4<f32>(0.0));
}

@fragment
fn fs_hidden_highlight(in: MeshOut) -> @location(0) vec4<f32> {
    let v = normalize(cam.position.xyz - in.world_pos);
    let ndv = abs(dot(normalize(in.normal), v));
    return vec4<f32>(post_tonemap((0.6 * cam.selection.rgb + 0.5 * selection_glow(ndv)) / cam.env.y), 0.6);
}

// Auswahl-Drahtgitter: Kanten leicht zur Kamera gezogen, damit sie nicht mit der Fläche um die Tiefe kämpfen.
// Reverse-Z mit unendlicher Far-Plane: z_clip = near (konstant), z_ndc = near / Abstand → Faktor 1,002 entspricht
// 2 mm pro Meter Abstand.
@vertex
fn vs_selection_wire(input: MeshIn) -> MeshOut {
    // Kein Aufruf von vs_mesh über eine Hilfsfunktion: unter DX12 ging dabei der Instanz-Offset verloren.
    let inst = instances[visible[input.instance]];
    var in = input;
    if (inst.params.y & 2u) != 0u { in.uv1 = input.uv; }
    var out: MeshOut;
    // PLACEABLE_MATERIAL
    var pos = in.position;
    var norm = in.normal;
    var tangent = in.tangent.xyz;
    var tangent_w = in.tangent.w;
    var uv = in.uv;
    var vertex_color = in.paint;
    // GET_POSITION_VS
    let world = inst.model * vec4<f32>(pos, 1.0);
    out.clip = cam.view_proj * world;
    // VS_END
    out.world_pos = world.xyz;
    out.normal = (inst.model * vec4<f32>(norm, 0.0)).xyz;
    out.uv = in.uv;
    out.tangent = vec4<f32>(0.0);
    out.color = inst.color;
    out.material = inst.params.x;
    // GSL_VERTEX
    out.clip.z = out.clip.z * 1.002;
    return out;
}

@fragment
fn fs_selection_wire(in: MeshOut) -> @location(0) vec4<f32> {
    return vec4<f32>(post_tonemap(cam.selection.rgb / cam.env.y), 1.0);
}

// Impostor: drei Kacheln überblenden (von Hand entrollt), Alpha-Test mit alphaClamp, Objektraum-Normalen.
@fragment
fn fs_billboard(in: BillboardOut) -> @location(0) vec4<f32> {
    let mat = materials[in.material];
    let n_grid = max(mat.bb_center.w, 1.0);
    let ddx = dpdx(in.uv12.xy) / n_grid;
    let ddy = dpdy(in.uv12.xy) / n_grid;
    let tex_on = cam.material_options.y > 0.5;
    let w1 = in.uv3w.z;
    let w2 = in.uv3w.w;
    let w3 = max(1.0 - w1 - w2, 0.0);
    let s1 = sample_surface(mat, bb_atlas_uv(in.uv12.xy, in.frames.x, n_grid), ddx, ddy, tex_on);
    let s2 = sample_surface(mat, bb_atlas_uv(in.uv12.zw, in.frames.y, n_grid), ddx, ddy, tex_on);
    let s3 = sample_surface(mat, bb_atlas_uv(in.uv3w.xy, in.frames.z, n_grid), ddx, ddy, tex_on);
    let base = s1.base * w1 + s2.base * w2 + s3.base * w3;
    if (base.a < mat.params.x) {
        discard;
    }
    let v = normalize(cam.position.xyz - in.world_pos);
    var n = v;
    if (tex_on && mat.textures.y != 0u) {
        // Normal-Atlas im Objektraum (GIANTS: normalize(tex − 0.5), dann Modellmatrix)
        let t = (s1.normal.xyz * w1 + s2.normal.xyz * w2 + s3.normal.xyz * w3) - 0.5;
        let ox = normalize(in.obj_x);
        let oy = normalize(in.obj_y);
        n = normalize(ox * t.x + oy * t.y + cross(ox, oy) * t.z);
    }
    let gloss = s1.gloss * w1 + s2.gloss * w2 + s3.gloss * w3;
    // Impostoren empfangen keine Schatten: ihre Ebene zeigt zur Kamera, im Shadow-Pass zur Sonne → Selbstschatten-
    // Artefakte. Den Schatten am Boden werfen sie trotzdem.
    var c = shade_lit(mat, base.rgb, gloss, n, in.world_pos, in.color.a > 1.5, tex_on, 1.0, 1.0, true);
    if (debug_view() != 0u) {
        let nm = (s1.normal.xyz * w1 + s2.normal.xyz * w2 + s3.normal.xyz * w3);
        var dbg_in = material_debug_in(mat, base.rgb, gloss, n, n, select(vec3<f32>(0.5, 0.5, 1.0), nm, tex_on && mat.textures.y != 0u),
            in.world_pos, 1.0, tex_on, ddx, ddy, c);
        dbg_in.alpha_mode = 1u;
        dbg_in.id = (in.frames.w & 0x03ffffffu) * 7919u + in.material;
        dbg_in.lod = in.frames.w >> 26u;
        dbg_in.casts = debug_casts(in.frames.w);
        c = debug_shade(debug_view(), dbg_in);
        if (tint_selected(in.color.a > 1.5)) {
            c = mix(c, cam.selection.rgb / cam.env.y, 0.45);
        }
    }
    return vec4<f32>(distance_fog(c, in.world_pos), 1.0);
}

// ---------------------------------------------------------------- Shadow-Pass (nur Tiefe)

// Nur das Alpha (wie sample_surface, aber mit genau einem Texturzugriff); Ableitungen ×2 = eine Mip gröber
// (Shadow Map braucht keine Detailschärfe, spart Bandbreite bei viel Laub-Überzeichnung).
fn shadow_alpha(mat: Material, uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> f32 {
    if (cam.material_options.y < 0.5) {
        return mat.color.a;
    }
    let gx = ddx * 2.0;
    let gy = ddy * 2.0;
    if (mat.shader.z == ALPHA_MASK_RED && mat.shader.y != 0u) {
        return sample_tex(mat.shader.y, uv, gx, gy).r;
    }
    if (mat.shader.z == ALPHA_SEASONAL && mat.shader.y != 0u) {
        let m = sample_tex(mat.shader.y, uv, gx, gy);
        return m.r + m.g;
    }
    if (mat.textures.x != 0u) {
        if (mat.shader.w != 0u) {
            return sample_tex(mat.textures.x, uv * 0.5 + vec2<f32>(0.5, 0.0), gx * 0.5, gy * 0.5).a;
        }
        return sample_tex(mat.textures.x, uv, gx, gy).a;
    }
    return mat.color.a;
}

// Alpha-Test-Caster (Laub, Zäune …): gleicher Ausschnitt wie im Bild.
@fragment
fn fs_shadow_cutout(in: MeshOut) {
    let mat = materials[in.material];
    // GSL_SHADOW
    // SHADOW_ALPHA
    if (shadow_alpha(mat, in.uv, dpdx(in.uv), dpdy(in.uv)) < mat.params.x) {
        discard;
    }
}

// Impostor-Silhouette (Ebene zur Sonne ausgerichtet, da cam.position im Shadow-Pass auf der Sonnenseite liegt).
@fragment
fn fs_shadow_billboard(in: BillboardOut) {
    let mat = materials[in.material];
    let n_grid = max(mat.bb_center.w, 1.0);
    let ddx = dpdx(in.uv12.xy) / n_grid;
    let ddy = dpdy(in.uv12.xy) / n_grid;
    let w1 = in.uv3w.z;
    let w2 = in.uv3w.w;
    let w3 = max(1.0 - w1 - w2, 0.0);
    let a = shadow_alpha(mat, bb_atlas_uv(in.uv12.xy, in.frames.x, n_grid), ddx, ddy) * w1
        + shadow_alpha(mat, bb_atlas_uv(in.uv12.zw, in.frames.y, n_grid), ddx, ddy) * w2
        + shadow_alpha(mat, bb_atlas_uv(in.uv3w.xy, in.frames.z, n_grid), ddx, ddy) * w3;
    if (a < mat.params.x) {
        discard;
    }
}
