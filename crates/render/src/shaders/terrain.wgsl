// Terrain (Heightmap, Chunk-Instanzen) mit Textur-Layern. Vor diesem Text stehen common.wgsl und
// terrain_tex_bindless.wgsl bzw. terrain_tex_none.wgsl (Funktion `layer_tex`, Konstante `LAYER_TEXTURES`).
//
// Layer-Blending (siehe docs/format/terrain.md):
// - Weight-Maps als Top-4 (Index, Gewicht) pro Texel; die 2×2 Nachbartexel werden bilinear gewichtet
//   zusammengeführt (höchstens 4 verschiedene Layer pro Pixel).
// - Höhen-Blending [H] mit dem Diffuse-Alpha als Höhe (GIANTS texAlpha), Formel = terrain::blend::blend_weights.
// - Ferne: zwischen lodBlendStart und lodBlendEnd Überblendung zur Farbkarte (gewichtete Layer-Mittelfarben, mit Mips).

struct TerrainParams {
    model: mat4x4<f32>,
    dims: vec4<f32>,   // Breite, Höhe (Texel), heightScale, unitsPerPixel
    color: vec4<f32>,
    // x = Layer aktiv (1), y = Slots pro Texel (1..4), z = Standard-Layer, w = Anzahl Layer
    layer_params: vec4<f32>,
    // x/y = Weight-Map-Größe, z = lodBlendStart, w = lodBlendEnd (m)
    lod_params: vec4<f32>,
    // x = Farbkarte vorhanden (1), y = Detail-Texturen aktiv (1), z = Detail-Normalen aktiv (1), w = Noise-Textur (0 = keine)
    detail_params: vec4<f32>,
};

struct TerrainLayer {
    textures: vec4<u32>, // Diffuse, Normal, Height
    params: vec4<f32>,   // 1/unitSize, blendContrast
    color: vec4<f32>,
};

@group(1) @binding(0) var<uniform> terr: TerrainParams;
@group(1) @binding(1) var heightmap: texture_2d<u32>;
@group(1) @binding(2) var<storage, read> chunks: array<vec4<f32>>; // x0, z0, stride, Schürzentiefe
@group(1) @binding(3) var weight_index: texture_2d<u32>;
@group(1) @binding(4) var weight_value: texture_2d<f32>;
@group(1) @binding(5) var<storage, read> layers: array<TerrainLayer>;
@group(1) @binding(6) var color_map: texture_2d<f32>;
@group(1) @binding(7) var map_sampler: sampler;
@group(1) @binding(8) var gather_sampler: sampler; // nearest, für textureGather der Weights

const FALLBACK_INDEX: u32 = 255u;

fn terrain_texel(t: vec2<i32>) -> vec2<i32> {
    return clamp(t, vec2<i32>(0, 0), vec2<i32>(i32(terr.dims.x) - 1, i32(terr.dims.y) - 1));
}

fn terrain_height(t: vec2<i32>) -> f32 {
    let v = textureLoad(heightmap, terrain_texel(t), 0).r;
    return f32(v) / 65535.0 * terr.dims.z;
}

struct TerrainOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    // lokale x/z-Position (m, zentriert um den Ursprung des TerrainTransformGroup)
    @location(2) local_xz: vec2<f32>,
};

@vertex
fn vs_terrain(@location(0) grid: vec3<f32>, @builtin(instance_index) ii: u32) -> TerrainOut {
    let ch = chunks[ii];
    let s = i32(ch.z);
    let t = terrain_texel(vec2<i32>(i32(ch.x) + i32(grid.x) * s, i32(ch.y) + i32(grid.y) * s));
    var h = terrain_height(t);
    if (grid.z > 0.5) {
        h = h - ch.w;
    }
    let upp = terr.dims.w;
    // Normale aus zentralen Differenzen im Abstand der LOD-Schrittweite
    let dx = terrain_height(t + vec2<i32>(s, 0)) - terrain_height(t - vec2<i32>(s, 0));
    let dz = terrain_height(t + vec2<i32>(0, s)) - terrain_height(t - vec2<i32>(0, s));
    let n_local = normalize(vec3<f32>(-dx, 2.0 * f32(s) * upp, -dz));
    let local = vec3<f32>(
        (f32(t.x) - (terr.dims.x - 1.0) * 0.5) * upp,
        h,
        (f32(t.y) - (terr.dims.y - 1.0) * 0.5) * upp,
    );
    let world = terr.model * vec4<f32>(local, 1.0);
    var out: TerrainOut;
    out.clip = cam.view_proj * world;
    out.world_pos = world.xyz;
    out.normal = (terr.model * vec4<f32>(n_local, 0.0)).xyz;
    out.local_xz = local.xz;
    return out;
}

struct Detail {
    albedo: vec3<f32>,
    // Tangentenraum-Störung (x entlang +x lokal, y entlang +z lokal), z = Gewicht der Normal Maps
    pert: vec3<f32>,
};

fn layer_of(id: u32) -> u32 {
    if (id == FALLBACK_INDEX) {
        return u32(terr.layer_params.z);
    }
    return id;
}

// Bis zu 4 verschiedene Layer eines Pixels (Index, aufsummiertes Gewicht). Vektoren statt Arrays und ohne
// Schleifen, damit FXC (DX12) nicht am Entrollen scheitert.
struct LayerSet {
    ids: vec4<u32>,
    ws: vec4<f32>,
    cnt: u32,
};

const LANES: vec4<u32> = vec4<u32>(0u, 1u, 2u, 3u);

fn set_add(a: ptr<function, LayerSet>, raw_id: u32, w: f32) {
    if (w <= 0.0) {
        return;
    }
    let id = layer_of(raw_id);
    let used = LANES < vec4<u32>((*a).cnt);
    let same = ((*a).ids == vec4<u32>(id)) & used;
    if (any(same)) {
        (*a).ws += select(vec4<f32>(0.0), vec4<f32>(w), same);
        return;
    }
    var slot = (*a).cnt;
    if (slot >= 4u) {
        // voll: schwächsten ersetzen, wenn der neue stärker ist
        let v = (*a).ws;
        let m01 = select(0u, 1u, v.y < v.x);
        let w01 = min(v.x, v.y);
        let m23 = select(2u, 3u, v.w < v.z);
        let w23 = min(v.z, v.w);
        slot = select(m01, m23, w23 < w01);
        if (w <= min(w01, w23)) {
            return;
        }
    } else {
        (*a).cnt = slot + 1u;
    }
    let lane = LANES == vec4<u32>(slot);
    (*a).ids = select((*a).ids, vec4<u32>(id), lane);
    (*a).ws = select((*a).ws, vec4<f32>(w), lane);
}

// Ein Slot der 2×2 Nachbartexel (Gather-Reihenfolge x = (0,1), y = (1,1), z = (1,0), w = (0,0)).
fn set_add_gather(a: ptr<function, LayerSet>, ids: vec4<u32>, ws: vec4<f32>, bil: vec4<f32>) {
    let w = ws * bil;
    set_add(a, ids.w, w.w);
    set_add(a, ids.z, w.z);
    set_add(a, ids.x, w.x);
    set_add(a, ids.y, w.y);
}

// Detail-Albedo und Normalen-Störung aus den Layern der 2×2 Nachbartexel.
fn terrain_detail(map_uv: vec2<f32>, lp: vec2<f32>, dlx: vec2<f32>, dly: vec2<f32>) -> Detail {
    let wsz = terr.lod_params.xy;
    let f = map_uv * wsz - 0.5;
    let fr = f - floor(f);
    // Gather an der gemeinsamen Ecke der 4 Texel (Rand: ClampToEdge)
    let guv = (floor(f) + 1.0) / wsz;
    let bil = vec4<f32>((1.0 - fr.x) * fr.y, fr.x * fr.y, fr.x * (1.0 - fr.y), (1.0 - fr.x) * (1.0 - fr.y));
    let slots = u32(terr.layer_params.y);

    var ls = LayerSet(vec4<u32>(0u), vec4<f32>(0.0), 0u);
    set_add_gather(&ls, textureGather(0, weight_index, gather_sampler, guv), textureGather(0, weight_value, gather_sampler, guv), bil);
    if (slots > 1u) {
        set_add_gather(&ls, textureGather(1, weight_index, gather_sampler, guv), textureGather(1, weight_value, gather_sampler, guv), bil);
    }
    if (slots > 2u) {
        set_add_gather(&ls, textureGather(2, weight_index, gather_sampler, guv), textureGather(2, weight_value, gather_sampler, guv), bil);
    }
    if (slots > 3u) {
        set_add_gather(&ls, textureGather(3, weight_index, gather_sampler, guv), textureGather(3, weight_value, gather_sampler, guv), bil);
    }
    let cnt = ls.cnt;
    let ids = ls.ids;
    let ws = ls.ws;
    var out: Detail;
    out.albedo = vec3<f32>(0.0);
    out.pert = vec3<f32>(0.0);
    if (cnt == 0u) {
        out.albedo = terr.color.rgb;
        return out;
    }
    // Diffuse aller beteiligten Layer; Alpha = Blend-Höhe (GIANTS: texAlpha → getBlendWeights) [V Shader-Code]
    var cols = array<vec3<f32>, 4>(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0));
    var hs = array<f32, 4>(0.0, 0.0, 0.0, 0.0);
    var contrast = 0.0;
    var hmax = -1.0;
    for (var j = 0u; j < cnt; j++) {
        let L = layers[ids[j]];
        let k = L.params.x;
        var a = vec4<f32>(L.color.rgb, 0.5);
        if (L.textures.x != 0u) {
            a = layer_tex(L.textures.x, lp * k, dlx * k, dly * k);
        }
        cols[j] = a.rgb;
        hs[j] = a.a;
        hmax = max(hmax, a.a);
        contrast += L.params.y * ws[j];
    }
    // Nachbildung von getBlendWeights [H] – identisch zu terrain::blend::blend_weights (CPU-Referenz + Tests):
    // w_j ∝ linear_j · 2^(s · (h_j − h_max)), s = sharpness(Kontrast). Gleich hohe Layer → bilinear (stetig).
    let tot = max(dot(ws, vec4<f32>(1.0)), 1e-6);
    let c = clamp(contrast / tot, 0.0, 0.98);
    let sharp = min(8.0 * c / (1.0 - c), 64.0);
    var bw = array<f32, 4>(0.0, 0.0, 0.0, 0.0);
    var bsum = 0.0;
    for (var j = 0u; j < cnt; j++) {
        bw[j] = ws[j] * exp2(sharp * (hs[j] - hmax));
        bsum += bw[j];
    }

    let normals_on = terr.detail_params.z > 0.5;
    for (var j = 0u; j < cnt; j++) {
        let b = bw[j] / max(bsum, 1e-12);
        out.albedo += cols[j] * b;
        let L = layers[ids[j]];
        if (normals_on && L.textures.y != 0u && b > 0.002) {
            let k = L.params.x;
            let s = layer_tex(L.textures.y, lp * k, dlx * k, dly * k);
            out.pert += vec3<f32>((s.xy * 2.0 - 1.0) * b, b);
        }
    }
    return out;
}

@fragment
fn fs_terrain(in: TerrainOut) -> @location(0) vec4<f32> {
    let n0 = normalize(in.normal);
    let lp = in.local_xz;
    let ext = (terr.dims.xy - 1.0) * terr.dims.w;
    let map_uv = (lp + ext * 0.5) / ext;
    // Ableitungen im uniformen Kontrollfluss; Texturzugriffe danach per textureSampleGrad.
    let dlx = dpdx(lp);
    let dly = dpdy(lp);
    let cm = textureSampleGrad(color_map, map_sampler, map_uv, dpdx(map_uv), dpdy(map_uv)).rgb;

    // Ohne Layer: einfarbig, Hänge etwas heller/brauner
    let slope = 1.0 - n0.y;
    var albedo = mix(terr.color.rgb, vec3<f32>(0.15, 0.12, 0.085), clamp(slope * 3.0, 0.0, 1.0));
    var n = n0;
    if (terr.layer_params.x > 0.5) {
        let dist = distance(in.world_pos, cam.position.xyz);
        var far_t = 0.0;
        if (terr.detail_params.x > 0.5) {
            albedo = cm;
            far_t = smoothstep(terr.lod_params.z, terr.lod_params.w, dist);
        }
        if (LAYER_TEXTURES && terr.detail_params.y > 0.5 && far_t < 1.0) {
            let d = terrain_detail(map_uv, lp, dlx, dly);
            albedo = mix(d.albedo, albedo, far_t);
            if (d.pert.z > 0.0) {
                // Tangentenrahmen: T = lokale +x, B = lokale +z (uv = lokal / unitSize), auf n0 orthogonalisiert
                let tx = (terr.model * vec4<f32>(1.0, 0.0, 0.0, 0.0)).xyz;
                let t = normalize(tx - n0 * dot(n0, tx));
                let b = cross(t, n0);
                let xy = d.pert.xy / d.pert.z;
                let z = sqrt(clamp(1.0 - dot(xy, xy), 0.0, 1.0));
                // gleiche Grün-Konvention wie bei Meshes (cam.material_options.x)
                let nd = normalize(t * xy.x + b * (xy.y * cam.material_options.x) + n0 * z);
                n = normalize(mix(nd, n0, max(far_t, 1.0 - d.pert.z)));
            }
        }
    }
    // GIANTS dirtValue: Albedo · ((noise − 0,5) · 0,5 + 1), terrainNoise über die Terrainfläche 8,2-mal
    // wiederholt [V terrainShader.xml]; gibt die großflächige „Wolkung“.
    if (LAYER_TEXTURES && terr.layer_params.x > 0.5 && terr.detail_params.w > 0.5) {
        let duv = map_uv * 8.2;
        let nz = layer_tex(u32(terr.detail_params.w), duv, dpdx(duv), dpdy(duv)).r;
        albedo = albedo * ((nz - 0.5) * 0.5 + 1.0);
    }
    let l = normalize(cam.sun_dir.xyz);
    let ndl = max(dot(n, l), 0.0);
    let sun = cam.sun_color.rgb * cam.sun_dir.w;
    let sh = sun_shadow(in.world_pos, n0);
    var c = albedo * (sun * ndl * sh + sky_ambient(n) * cam.material_options.w);
    c = distance_fog(c, in.world_pos);
    return vec4<f32>(c, 1.0);
}
