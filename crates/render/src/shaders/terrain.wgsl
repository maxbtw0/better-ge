// Terrain (Heightmap, Chunk-Instanzen) mit Textur-Layern. Vor diesem Text stehen common.wgsl und
// terrain_tex_bindless.wgsl bzw. terrain_tex_none.wgsl (Funktion `layer_tex`, Konstante `LAYER_TEXTURES`).
//
// Layer-Blending (siehe docs/format/terrain.md):
// - Weight-Maps als Top-4 (Index, Gewicht) pro Texel; die 2×2 Nachbartexel werden bilinear gewichtet
//   zusammengeführt (höchstens 4 verschiedene Layer pro Pixel).
// - Höhen-Blending [H] mit dem Diffuse-Alpha als Höhe (GIANTS texAlpha), Formel = terrain::blend::blend_weights.
// - Ferne: zwischen lodBlendStart und lodBlendEnd Überblendung zur Farbkarte (gewichtete Layer-Mittelfarben, mit Mips).
// - Feldboden (DetailLayer groundDetail, densityMap_ground): Overlay-Layer je Typwert, gedreht nach GroundAngle,
//   Spray-Überblendung, Rand-Rauschen und Parallax Occlusion Mapping aus den Height Maps; in der Ferne die
//   DistanceTextures. Nachbau von terrainShader.xml (readMaterialDetailLayer*, processSpray) – siehe
//   docs/format/terrain.md „Feldboden“.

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
    // x = Feldboden aktiv (1), y = Ground-Map-Kantenlänge (Texel), z = Parallax-Tiefenfaktor, w = Parallax-Reichweite (m)
    ground_params: vec4<f32>,
    // x = Wiederholungen der Distanz-Texturen über das Terrain (GIANTS 16), y = Displacement-Faktor (0 = aus),
    // z = Displacement-Sichtweite (m), w = Ausblendstrecke (m)
    ground_params2: vec4<f32>,
    // xyz = Hauptkamera (Welt; im Shadow-Pass ist cam die Lichtkamera), w = Pflugschar-Anteil (customLayer)
    ground_params3: vec4<f32>,
    // x/y = Größe der Werte-Einfärbung (Texel), z = aktiv (1)
    overlay_params: vec4<f32>,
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
@group(1) @binding(9) var ground_map: texture_2d<u32>;
@group(1) @binding(10) var<storage, read> ground_layers: array<TerrainLayer>; // params: 1/unitSize, blendContrast, noiseScale, Tiefe (m)
// GpuGroundMeta: [0,16) Typen (Variante a+1, b+1, custom+1), [16,24) Spray-Layer+1, [24,56) Distanz-Texturen (Typ·8+Spray),
// [56] erster Kanal, [57] Kanalzahl je Gruppe (Typ, Winkel, Spray, Wasser)
@group(1) @binding(11) var<storage, read> ground_meta: array<vec4<u32>>;

// Displacement-Maps der Overlays (Ebene = Overlay-Index, 0,5 = neutral), nur Vertex-Shader
@group(1) @binding(12) var ground_disp: texture_2d_array<f32>;
@group(1) @binding(13) var disp_sampler: sampler;
// Werte-Einfärbung (Masken, Info-Layer, Farmlands): Farbindex je Texel und 256 Farben mit Deckkraft
@group(1) @binding(14) var overlay_index: texture_2d<u32>;
@group(1) @binding(15) var overlay_palette: texture_2d<f32>;

const GM_SPRAYS: u32 = 16u;
const GM_DIST: u32 = 24u;
const GM_SHIFT: u32 = 56u;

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
    // Debug-Ansichten: x = Chunk-Index (DrawCalls), y = LOD-Stufe (log2 der Schrittweite); Provoking Vertex
    @location(3) @interpolate(flat) chunk: vec2<u32>,
    @location(4) @interpolate(flat) anchor: vec3<f32>,
};

// Höhe der Stride-1-Oberfläche an einer gebrochenen Texelposition (gleiche Diagonale wie patch_mesh: (x+1, z)–(x, z+1)).
fn terrain_surface(t: vec2<f32>) -> f32 {
    let g = floor(t);
    let f = t - g;
    let i = vec2<i32>(g);
    let a = terrain_height(i);
    let b = terrain_height(i + vec2<i32>(1, 0));
    let c = terrain_height(i + vec2<i32>(0, 1));
    let d = terrain_height(i + vec2<i32>(1, 1));
    if (f.x + f.y <= 1.0) {
        return a + (b - a) * f.x + (c - a) * f.y;
    }
    return d + (c - d) * (1.0 - f.x) + (b - d) * (1.0 - f.y);
}

fn terrain_bilinear(t: vec2<f32>) -> f32 {
    let g = floor(t);
    let f = t - g;
    let i = vec2<i32>(g);
    let a = mix(terrain_height(i), terrain_height(i + vec2<i32>(1, 0)), f.x);
    let b = mix(terrain_height(i + vec2<i32>(0, 1)), terrain_height(i + vec2<i32>(1, 1)), f.x);
    return mix(a, b, f.y);
}

// Nur das Höhenfeld. Kleine Furchen und Dämme behandelt displacement_shadow.
@vertex
fn vs_terrain_shadow(@location(0) grid: vec3<f32>, @builtin(instance_index) ii: u32) -> @builtin(position) vec4<f32> {
    let ch = chunks[ii];
    let t = terrain_texel(vec2<i32>(ch.xy + grid.xy * ch.z));
    let xz = (vec2<f32>(t) - (terr.dims.xy - 1.0) * 0.5) * terr.dims.w;
    return cam.view_proj * (terr.model * vec4<f32>(xz.x, terrain_height(t), xz.y, 1.0));
}

@vertex
fn vs_terrain(@location(0) grid: vec3<f32>, @builtin(instance_index) ii: u32) -> TerrainOut {
    let ch = chunks[ii];
    let upp = terr.dims.w;
    var h: f32;
    var n_local: vec3<f32>;
    var tf: vec2<f32>;
    if (ch.z >= 1.0) {
        let s = i32(ch.z);
        let t = terrain_texel(vec2<i32>(i32(ch.x) + i32(grid.x) * s, i32(ch.y) + i32(grid.y) * s));
        h = terrain_height(t);
        // Normale aus zentralen Differenzen im Abstand der LOD-Schrittweite
        let dx = terrain_height(t + vec2<i32>(s, 0)) - terrain_height(t - vec2<i32>(s, 0));
        let dz = terrain_height(t + vec2<i32>(0, s)) - terrain_height(t - vec2<i32>(0, s));
        n_local = normalize(vec3<f32>(-dx, 2.0 * f32(s) * upp, -dz));
        tf = vec2<f32>(t);
    } else {
        // Feinunterteilung (Displacement): Punkte auf der Stride-1-Oberfläche
        tf = clamp(ch.xy + grid.xy * ch.z, vec2<f32>(0.0), terr.dims.xy - 1.0);
        h = terrain_surface(tf);
        let dx = terrain_bilinear(tf + vec2<f32>(1.0, 0.0)) - terrain_bilinear(tf - vec2<f32>(1.0, 0.0));
        let dz = terrain_bilinear(tf + vec2<f32>(0.0, 1.0)) - terrain_bilinear(tf - vec2<f32>(0.0, 1.0));
        n_local = normalize(vec3<f32>(-dx, 2.0 * upp, -dz));
    }
    let lxz = vec2<f32>((tf.x - (terr.dims.x - 1.0) * 0.5) * upp, (tf.y - (terr.dims.y - 1.0) * 0.5) * upp);
    // Displacement (GIANTS DisplacementLayer, Grund-Layer + Feldboden): volle Höhe bis Sichtweite − Ausblendstrecke.
    let df = terr.ground_params2.y;
    if (df > 0.0) {
        let w0 = (terr.model * vec4<f32>(lxz.x, h, lxz.y, 1.0)).xyz;
        let fade = df * clamp((terr.ground_params2.z - distance(w0, terr.ground_params3.xyz)) / terr.ground_params2.w, 0.0, 1.0);
        if (fade > 0.0) {
            let e = 0.0625;
            let d0 = total_displacement(lxz);
            let gx = (total_displacement(lxz + vec2<f32>(e, 0.0)) - total_displacement(lxz - vec2<f32>(e, 0.0))) / (2.0 * e);
            let gz = (total_displacement(lxz + vec2<f32>(0.0, e)) - total_displacement(lxz - vec2<f32>(0.0, e))) / (2.0 * e);
            h += d0 * fade;
            let ny = max(n_local.y, 0.05);
            n_local = normalize(vec3<f32>(n_local.x / ny - gx * fade, 1.0, n_local.z / ny - gz * fade));
        }
    }
    if (grid.z > 0.5) {
        h = h - ch.w;
    }
    let local = vec3<f32>(lxz.x, h, lxz.y);
    let nw = (terr.model * vec4<f32>(n_local, 0.0)).xyz;
    let world = terr.model * vec4<f32>(local, 1.0);
    var out: TerrainOut;
    out.clip = cam.view_proj * world;
    out.world_pos = world.xyz;
    out.normal = nw;
    out.local_xz = local.xz;
    out.chunk = vec2<u32>(ii, u32(max(log2(max(ch.z, 1.0)), 0.0) + 0.5));
    out.anchor = world.xyz;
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
    set_add_id(a, layer_of(raw_id), w);
}

fn set_add_id(a: ptr<function, LayerSet>, id: u32, w: f32) {
    if (w <= 0.0) {
        return;
    }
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

// ---------------------------------------------------------------- Feldboden

struct Ground {
    albedo: vec3<f32>,
    // wie Detail.pert
    pert: vec3<f32>,
    far: vec3<f32>,
    // Anteil Feldboden nah (mit Rand-Rauschen) und fern (bilinear)
    alpha_near: f32,
    alpha_far: f32,
};

fn ground_field(v: u32, g: u32) -> u32 {
    let s = ground_meta[GM_SHIFT][g];
    let n = ground_meta[GM_SHIFT + 1u][g];
    return (v >> s) & ((1u << n) - 1u);
}

// Schlüssel eines Ground-Texels: Typ | Winkel << 4 | Spray << 8; 0 = kein Feldboden (bzw. Typ ohne Layer).
fn ground_key(p: vec2<i32>) -> u32 {
    let sz = i32(terr.ground_params.y);
    let v = textureLoad(ground_map, clamp(p, vec2<i32>(0, 0), vec2<i32>(sz - 1, sz - 1)), 0).r;
    let t = min(ground_field(v, 0u), 15u);
    if (t == 0u || ground_meta[t].x == 0u) {
        return 0u;
    }
    return t | (min(ground_field(v, 1u), 15u) << 4u) | (min(ground_field(v, 2u), 7u) << 8u);
}

// Winkelwert → Bogenmaß: Wert / (1 + Maske) · π (GIANTS applyRot, 3 Bit → 22,5°-Schritte).
fn ground_angle(rot: u32) -> f32 {
    return f32(rot) / f32(1u << ground_meta[GM_SHIFT + 1u].y) * 3.14159265;
}

fn rot2(p: vec2<f32>, a: f32) -> vec2<f32> {
    let s = sin(a);
    let c = cos(a);
    return vec2<f32>(p.x * c - p.y * s, p.x * s + p.y * c);
}

// Textur `slot` (0 Diffuse, 1 Normal, 2 Height) eines Overlay-Layers, UV um `a` gedreht.
fn ground_tex(li: u32, slot: u32, p: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, a: f32) -> vec4<f32> {
    let L = ground_layers[li];
    let id = L.textures[slot];
    if (id == 0u || !LAYER_TEXTURES) {
        if (slot == 0u) {
            return vec4<f32>(L.color.rgb, 0.5);
        }
        return vec4<f32>(0.5, 0.5, 1.0, 0.5);
    }
    let k = L.params.x;
    return layer_tex(id, rot2(p * k, a), rot2(dx * k, a), rot2(dy * k, a));
}

// Textur eines Typs: Varianten 01/02 nach `vb` gemischt [H: Auswahl der Engine unbekannt].
fn ground_mat(key: u32, slot: u32, p: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, vb: f32) -> vec4<f32> {
    let ty = ground_meta[key & 15u];
    let a = ground_angle((key >> 4u) & 15u);
    let w = select(0.0, vb, ty.y != 0u);
    var r = vec4<f32>(0.0);
    if (w < 0.999) {
        r = ground_tex(ty.x - 1u, slot, p, dx, dy, a);
    }
    if (w > 0.001) {
        let b = ground_tex(ty.y - 1u, slot, p, dx, dy, a);
        r = select(mix(r, b, w), b, w >= 0.999);
    }
    // customLayer (Pflugschar bei „plowed“): GIANTS readCustomLayer mischt Farbe, Normale und Höhe mit dem
    // Custom-Flag der Laufzeit-Displacement-Karte; im Editor ein fester Anteil (Ansicht → Pflugschar).
    let cf = terr.ground_params3.w;
    if (cf > 0.0 && ty.z != 0u) {
        let c = ground_tex(ty.z - 1u, slot, p, dx, dy, a);
        r = mix(r, c, cf);
    }
    return r;
}

// Parallax Occlusion Mapping: `dir` = Versatz (m) bei voller Tiefe; Höhe 1 = Oberfläche, 0 = volle Tiefe.
fn ground_parallax(key: u32, p: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, vb: f32, dir: vec2<f32>, steps: u32) -> vec2<f32> {
    var prev_t = 0.0;
    var prev_d = 1.0 - ground_mat(key, 2u, p, dx, dy, vb).r;
    if (prev_d <= 0.0) {
        return vec2<f32>(0.0);
    }
    for (var i = 1u; i <= steps; i++) {
        let t = f32(i) / f32(steps);
        let d = 1.0 - ground_mat(key, 2u, p + dir * t, dx, dy, vb).r;
        if (t >= d) {
            // Schnittpunkt zwischen den beiden letzten Schritten linear eingrenzen
            let f0 = prev_t - prev_d;
            let f1 = t - d;
            return dir * (prev_t + (t - prev_t) * (-f0) / max(f1 - f0, 1e-5));
        }
        prev_t = t;
        prev_d = d;
    }
    return dir;
}

// Spray (Dünger, Mist, Gülle, Kalk, Häcksel) über den Boden blenden [V terrainShader.xml processSpray].
fn ground_spray(color: vec3<f32>, key: u32, p: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, vb: f32) -> vec3<f32> {
    let s = (key >> 8u) & 7u;
    if (s == 0u) {
        return color;
    }
    let li = ground_meta[GM_SPRAYS + s].x;
    if (li == 0u) {
        return color;
    }
    let st = ground_tex(li - 1u, 0u, p, dx, dy, 0.0);
    var f = st.a;
    if (s == 3u) {
        // Gülle sammelt sich in den Senken (getManureLerpFactor)
        let h = ground_mat(key, 2u, p, dx, dy, vb).r;
        let factor = clamp(1.0 - max(0.0, h * 1.375 - 0.375), 0.0, 1.0);
        f = mix(factor, f, 1.0 - factor);
    }
    return mix(color, st.rgb, f);
}

// Fernfarbe eines Schlüssels: DistanceTexture (Typ, Spray) mit defaultTexCoords · 16, Rotation auf 0°/90°
// quantisiert [V terrainShader.xml]; ohne Textur die Mittelfarbe des Layers.
fn ground_far(key: u32, map_uv: vec2<f32>, dmx: vec2<f32>, dmy: vec2<f32>) -> vec3<f32> {
    let t = key & 15u;
    let i = t * 8u + ((key >> 8u) & 7u);
    let id = ground_meta[GM_DIST + i / 4u][i % 4u];
    if (id == 0u || !LAYER_TEXTURES) {
        return ground_layers[ground_meta[t].x - 1u].color.rgb;
    }
    let half = (1u << ground_meta[GM_SHIFT + 1u].y) >> 1u;
    let r = i32((key >> 4u) & 15u);
    let q = select(0u, half, abs(r - i32(half)) * 2 < i32(half));
    let a = ground_angle(q);
    let rep = terr.ground_params2.x;
    return layer_tex(id, rot2(map_uv * rep, a), rot2(dmx * rep, a), rot2(dmy * rep, a)).rgb;
}

fn hash21(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let a = mix(hash21(i), hash21(i + vec2<f32>(1.0, 0.0)), u.x);
    let b = mix(hash21(i + vec2<f32>(0.0, 1.0)), hash21(i + vec2<f32>(1.0, 1.0)), u.x);
    return mix(a, b, u.y);
}

// Variante 01/02 eines Feldbodens [H: Auswahl der Engine unbekannt]: Flecken von ~30 m, in Vertex- und
// Fragment-Shader gleich (lokale Meter).
fn ground_variant(lp: vec2<f32>) -> f32 {
    return smoothstep(0.4, 0.6, value_noise(lp / 32.0));
}

// Displacement-Map `layer` an Kachel-UV, auf −1…1 (0,5 = neutral) [H Maßstab; mapUS: Asphalt/Gras/Sand exakt 0,5,
// Dämme 0,2/0,9]. Weiche Interpolation zwischen den Texeln (Smoothstep statt linear): Extremwerte bleiben, Kanten
// der Rechteckprofile werden rund wie im GE [H].
fn disp_sample(layer: u32, tile_uv: vec2<f32>) -> f32 {
    let sz = vec2<f32>(textureDimensions(ground_disp).xy);
    let p = tile_uv * sz - 0.5;
    let i = floor(p);
    let f = p - i;
    let uv = (i + f * f * (3.0 - 2.0 * f) + 0.5) / sz;
    return textureSampleLevel(ground_disp, disp_sampler, uv, i32(layer), 0.0).r * 2.0 - 1.0;
}

// Verschiebung (m) eines Overlay-Layers: Wert · displacementMaxHeight.
fn disp_layer(li: u32, lp: vec2<f32>, a: f32) -> f32 {
    let L = ground_layers[li];
    if (L.textures.w == 0u) {
        return 0.0;
    }
    return disp_sample(L.textures.w - 1u, rot2(lp * L.params.x, a)) * L.params.w;
}

// Verschiebung (m) des Grundterrains: Displacement der Layer nach den Weight-Maps (2×2 Texel bilinear).
fn base_displacement(lp: vec2<f32>) -> f32 {
    let wsz = terr.lod_params.xy;
    if (terr.layer_params.x < 0.5 || wsz.x < 2.0) {
        return 0.0;
    }
    let ext = (terr.dims.xy - 1.0) * terr.dims.w;
    let f = (lp + ext * 0.5) / ext * wsz - 0.5;
    let fl = floor(f);
    let fr = f - fl;
    let b0 = vec2<i32>(fl);
    let slots = u32(terr.layer_params.y);
    var acc = 0.0;
    var wsum = 0.0;
    for (var c = 0u; c < 4u; c++) {
        let ox = c & 1u;
        let oz = c >> 1u;
        let t = clamp(b0 + vec2<i32>(i32(ox), i32(oz)), vec2<i32>(0, 0), vec2<i32>(wsz) - 1);
        let bw = select(1.0 - fr.x, fr.x, ox == 1u) * select(1.0 - fr.y, fr.y, oz == 1u);
        let ids = textureLoad(weight_index, t, 0);
        let ws = textureLoad(weight_value, t, 0);
        for (var s = 0u; s < slots; s++) {
            let w = ws[s] * bw;
            if (w > 0.0) {
                let L = layers[layer_of(ids[s])];
                if (L.textures.w != 0u) {
                    acc += w * disp_sample(L.textures.w - 1u, lp * L.params.x) * L.params.z;
                }
                wsum += w;
            }
        }
    }
    return acc / max(wsum, 1e-6);
}

// Gesamtverschiebung: Feldboden über dem Grundterrain (Anteil = Gewicht der Feldboden-Texel).
fn total_displacement(lp: vec2<f32>) -> f32 {
    var g = vec2<f32>(0.0);
    if (terr.ground_params.x > 0.5) {
        g = ground_displacement(lp);
    }
    if (g.y >= 0.999) {
        return g.x;
    }
    return g.x + base_displacement(lp) * (1.0 - g.y);
}

fn disp_key(key: u32, lp: vec2<f32>, vb: f32) -> f32 {
    if (key == 0u) {
        return 0.0;
    }
    let ty = ground_meta[key & 15u];
    let a = ground_angle((key >> 4u) & 15u);
    let w = select(0.0, vb, ty.y != 0u);
    var r = 0.0;
    if (w < 0.999) {
        r = disp_layer(ty.x - 1u, lp, a);
    }
    if (w > 0.001) {
        let b = disp_layer(ty.y - 1u, lp, a);
        r = select(mix(r, b, w), b, w >= 0.999);
    }
    return r;
}

// Feldboden-Displacement an lokaler Position: (Summe in m, Anteil Feldboden) aus 2×2 Ground-Texeln bilinear.
fn ground_displacement(lp: vec2<f32>) -> vec2<f32> {
    let ext = (terr.dims.xy - 1.0) * terr.dims.w;
    let f = (lp + ext * 0.5) / ext * terr.ground_params.y - 0.5;
    let fl = floor(f);
    let fr = f - fl;
    let b0 = vec2<i32>(fl);
    let k00 = ground_key(b0);
    let k10 = ground_key(b0 + vec2<i32>(1, 0));
    let k01 = ground_key(b0 + vec2<i32>(0, 1));
    let k11 = ground_key(b0 + vec2<i32>(1, 1));
    if ((k00 | k10 | k01 | k11) == 0u) {
        return vec2<f32>(0.0);
    }
    let vb = ground_variant(lp);
    let d00 = disp_key(k00, lp, vb);
    var d10 = d00;
    if (k10 != k00) { d10 = disp_key(k10, lp, vb); }
    var d01 = d00;
    if (k01 != k00) { d01 = disp_key(k01, lp, vb); }
    var d11 = d00;
    if (k11 != k00) { d11 = disp_key(k11, lp, vb); }
    let bw = vec4<f32>((1.0 - fr.x) * (1.0 - fr.y), fr.x * (1.0 - fr.y), (1.0 - fr.x) * fr.y, fr.x * fr.y);
    let act = vec4<f32>(f32(k00 != 0u), f32(k10 != 0u), f32(k01 != 0u), f32(k11 != 0u));
    return vec2<f32>(dot(bw, vec4<f32>(d00, d10, d01, d11)), dot(bw, act));
}

fn noise_at(uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> f32 {
    if (!LAYER_TEXTURES || terr.detail_params.w < 0.5) {
        return 0.5;
    }
    return layer_tex(u32(terr.detail_params.w), uv, dx, dy).r;
}

// Feldboden an einem Pixel. `vt`: Blickrichtung (zur Kamera) im Tangentenraum (lokal +x, lokal +z, Normale).
fn ground_detail(map_uv: vec2<f32>, lp: vec2<f32>, dlx: vec2<f32>, dly: vec2<f32>, dmx: vec2<f32>, dmy: vec2<f32>, far_t: f32, dist: f32, vt: vec3<f32>) -> Ground {
    var g: Ground;
    g.albedo = vec3<f32>(0.0);
    g.pert = vec3<f32>(0.0);
    g.far = vec3<f32>(0.0);
    g.alpha_near = 0.0;
    g.alpha_far = 0.0;
    let f = map_uv * terr.ground_params.y - 0.5;
    let fl = floor(f);
    let fr = f - fl;
    let b0 = vec2<i32>(fl);
    let k00 = ground_key(b0);
    let k10 = ground_key(b0 + vec2<i32>(1, 0));
    let k01 = ground_key(b0 + vec2<i32>(0, 1));
    let k11 = ground_key(b0 + vec2<i32>(1, 1));
    if ((k00 | k10 | k01 | k11) == 0u) {
        return g;
    }
    var gs = LayerSet(vec4<u32>(0u), vec4<f32>(0.0), 0u);
    if (k00 != 0u) { set_add_id(&gs, k00, (1.0 - fr.x) * (1.0 - fr.y)); }
    if (k10 != 0u) { set_add_id(&gs, k10, fr.x * (1.0 - fr.y)); }
    if (k01 != 0u) { set_add_id(&gs, k01, (1.0 - fr.x) * fr.y); }
    if (k11 != 0u) { set_add_id(&gs, k11, fr.x * fr.y); }
    let cnt = gs.cnt;
    let ids = gs.ids;
    let ws = gs.ws;
    let tot = dot(ws, vec4<f32>(1.0));
    if (cnt == 0u || tot <= 0.0) {
        return g;
    }
    g.alpha_far = clamp(tot, 0.0, 1.0);

    if (far_t > 0.0) {
        for (var j = 0u; j < cnt; j++) {
            g.far += ground_far(ids[j], map_uv, dmx, dmy) * (ws[j] / tot);
        }
    }
    if (far_t >= 1.0) {
        return g;
    }

    // Rand zum Grundterrain: Gewicht + Rauschen · noiseScale, geschärft (sharpness 0,5, midpoint 0,5)
    var ns = 0.0;
    var dom = 0u;
    for (var j = 0u; j < cnt; j++) {
        ns += ground_layers[ground_meta[ids[j] & 15u].x - 1u].params.z * (ws[j] / tot);
        if (ws[j] > ws[dom]) {
            dom = j;
        }
    }
    var lw = tot;
    let all_active = k00 != 0u && k10 != 0u && k01 != 0u && k11 != 0u;
    if (!all_active) {
        let nuv = map_uv * 192.0;
        lw += (noise_at(nuv, dmx * 192.0, dmy * 192.0) - 0.5) * 2.0 * ns;
        lw = clamp((lw - 0.25) / 0.5, 0.0, 1.0);
    }
    g.alpha_near = lw;
    if (lw <= 0.001) {
        return g;
    }

    let vb = ground_variant(lp);

    // Parallax Occlusion Mapping des dominierenden Bodens (GIANTS: Parallax nur für den stärksten Layer)
    var p = lp;
    let kd = ids[dom];
    let pd = terr.ground_params.w;
    let fade = 1.0 - smoothstep(0.6 * pd, pd, dist);
    // Im Displacement-Bereich trägt die Geometrie das Relief → Parallax dort ausblenden (sonst doppelt)
    let disp_fade = select(0.0, clamp((terr.ground_params2.z - dist) / terr.ground_params2.w, 0.0, 1.0), terr.ground_params2.y > 0.0);
    let depth = ground_layers[ground_meta[kd & 15u].x - 1u].params.w * terr.ground_params.z * lw * fade * (1.0 - disp_fade);
    if (LAYER_TEXTURES && depth > 0.002 && vt.z > 0.02) {
        let dir = -vt.xy / max(vt.z, 0.25) * depth;
        let steps = u32(mix(28.0, 10.0, clamp(vt.z, 0.0, 1.0)));
        p = lp + ground_parallax(kd, lp, dlx, dly, vb, dir, steps);
    }

    // Diffuse (Alpha = Blend-Höhe), Höhen-Blending wie das Grundterrain
    var cols = array<vec3<f32>, 4>(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0));
    var hs = array<f32, 4>(0.0, 0.0, 0.0, 0.0);
    var contrast = 0.0;
    var hmax = -1.0;
    for (var j = 0u; j < cnt; j++) {
        let c = ground_mat(ids[j], 0u, p, dlx, dly, vb);
        cols[j] = ground_spray(c.rgb, ids[j], p, dlx, dly, vb);
        hs[j] = c.a;
        hmax = max(hmax, c.a);
        contrast += ground_layers[ground_meta[ids[j] & 15u].x - 1u].params.y * ws[j];
    }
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
        g.albedo += cols[j] * b;
        if (normals_on && b > 0.002) {
            let s = ground_mat(ids[j], 1u, p, dlx, dly, vb);
            let a = ground_angle((ids[j] >> 4u) & 15u);
            g.pert += vec3<f32>(rot2(s.xy * 2.0 - 1.0, -a) * b, b);
        }
    }
    return g;
}

// Anteil des Displacements an einer Weltposition (0 außerhalb der Sichtweite des DisplacementLayer).
fn displacement_fade(world: vec3<f32>) -> f32 {
    let df = terr.ground_params2.y;
    if (df <= 0.0) {
        return 0.0;
    }
    return df * clamp((terr.ground_params2.z - distance(world, terr.ground_params3.xyz)) / terr.ground_params2.w, 0.0, 1.0);
}

// Höhe (lokal, m) der verschobenen Oberfläche: Stride-1-Terrain + Displacement · fade.
fn displaced_height(lp: vec2<f32>, fade: f32) -> f32 {
    let tf = lp / terr.dims.w + (terr.dims.xy - 1.0) * 0.5;
    return terrain_surface(clamp(tf, vec2<f32>(0.0), terr.dims.xy - 1.0)) + total_displacement(lp) * fade;
}

// Selbstschatten des Displacements (Dämme, Furchen, Schollen): Strahl vom Pixel zur Sonne über das Höhenfeld
// verfolgen; ragt die Oberfläche darüber, liegt der Pixel im Schatten.
fn displacement_shadow(lp: vec2<f32>, fade: f32) -> f32 {
    // Sonnenrichtung lokal (Terrain ohne Drehung/Skalierung angenommen: Transponierte der Rotation)
    let m = mat3x3<f32>(terr.model[0].xyz, terr.model[1].xyz, terr.model[2].xyz);
    let ll = transpose(m) * normalize(cam.sun_dir.xyz);
    let hl = length(ll.xz);
    if (ll.y <= 0.0 || hl < 1e-3) {
        return 1.0;
    }
    let dir = ll.xz / hl;
    let rise = ll.y / hl;
    let h0 = displaced_height(lp, fade);
    // höchster Hub ≈ 2 · displacementMaxHeight (0,5 m) → Schattenlänge 0,5 / rise, höchstens 1,5 m
    let len = min(1.5, 0.5 / rise);
    var occ = 0.0;
    for (var i = 1u; i <= 10u; i++) {
        let t = len * f32(i) / 10.0;
        let h = displaced_height(lp + dir * t, fade);
        occ = max(occ, clamp((h - (h0 + t * rise) - 0.01) / 0.03, 0.0, 1.0));
        if (occ >= 1.0) {
            break;
        }
    }
    return 1.0 - occ;
}

// Diese Abfrage nutzen sowohl das Terrain als auch die Terrain-VT-Varianten der Placeables.
struct TerrainSample { color: vec3f, normal: vec3f };
fn terrain_sample(world: vec3f, n0: vec3f, lp: vec2f, dlx: vec2f, dly: vec2f) -> TerrainSample {
    let ext = (terr.dims.xy - 1.0) * terr.dims.w;
    let map_uv = (lp + ext * 0.5) / ext;
    let dmx = dlx / ext;
    let dmy = dly / ext;
    let cm = textureSampleGrad(color_map, map_sampler, map_uv, dmx, dmy).rgb;
    let dist = distance(world, cam.position.xyz);
    // Tangentenrahmen: T = lokale +x, B = lokale +z (uv = lokal / unitSize), auf n0 orthogonalisiert
    let tx = (terr.model * vec4<f32>(1.0, 0.0, 0.0, 0.0)).xyz;
    let tan = normalize(tx - n0 * dot(n0, tx));
    let bit = cross(tan, n0);

    // Ohne Layer: einfarbig, Hänge etwas heller/brauner
    let slope = 1.0 - n0.y;
    var albedo = mix(terr.color.rgb, vec3<f32>(0.15, 0.12, 0.085), clamp(slope * 3.0, 0.0, 1.0));
    var far_t = 0.0;
    let layers_on = terr.layer_params.x > 0.5;
    if (layers_on && terr.detail_params.x > 0.5) {
        albedo = cm;
        far_t = smoothstep(terr.lod_params.z, terr.lod_params.w, dist);
    }
    var near = albedo;
    var pert = vec3<f32>(0.0);
    // Feldboden zuerst: deckt er den Pixel ganz ab, entfällt das Grundterrain
    var g: Ground;
    g.alpha_near = 0.0;
    g.alpha_far = 0.0;
    if (terr.ground_params.x > 0.5) {
        let v = normalize(cam.position.xyz - world);
        g = ground_detail(map_uv, lp, dlx, dly, dmx, dmy, far_t, dist, vec3<f32>(dot(v, tan), dot(v, bit), dot(v, n0)));
    }
    if (layers_on && LAYER_TEXTURES && terr.detail_params.y > 0.5 && far_t < 1.0 && g.alpha_near < 0.999) {
        let d = terrain_detail(map_uv, lp, dlx, dly);
        near = d.albedo;
        pert = d.pert;
    }
    if (g.alpha_near > 0.0) {
        near = mix(near, g.albedo, g.alpha_near);
        pert = mix(pert, g.pert, g.alpha_near);
    }
    if (g.alpha_far > 0.0 && far_t > 0.0) {
        albedo = mix(albedo, g.far, g.alpha_far);
    }
    albedo = mix(near, albedo, far_t);
    var n = n0;
    if (pert.z > 0.0 && far_t < 1.0) {
        let xy = pert.xy / pert.z;
        let z = sqrt(clamp(1.0 - dot(xy, xy), 0.0, 1.0));
        // gleiche Grün-Konvention wie bei Meshes (cam.material_options.x)
        let nd = normalize(tan * xy.x + bit * (xy.y * cam.material_options.x) + n0 * z);
        n = normalize(mix(nd, n0, max(far_t, 1.0 - pert.z)));
    }
    // GIANTS dirtValue: Albedo · ((noise − 0,5) · 0,5 + 1), terrainNoise über die Terrainfläche 8,2-mal
    // wiederholt [V terrainShader.xml]; gibt die großflächige „Wolkung“.
    if (LAYER_TEXTURES && layers_on && terr.detail_params.w > 0.5) {
        let duv = map_uv * 8.2;
        let nz = layer_tex(u32(terr.detail_params.w), duv, dmx * 8.2, dmy * 8.2).r;
        albedo = albedo * ((nz - 0.5) * 0.5 + 1.0);
    }
    return TerrainSample(albedo,n);
}

// Farbe (vormultipliziert) der Werte-Einfärbung. Aus der Ferne über den Pixel gemittelt, sonst flimmern feine Masken.
fn value_overlay(lp: vec2f, dlx: vec2f, dly: vec2f) -> vec4f {
    let size = terr.overlay_params.xy;
    let ext = (terr.dims.xy - 1.0) * terr.dims.w;
    let scale = size / ext;
    let p = (lp + ext * 0.5) * scale;
    let footprint = max(length(dlx * scale), length(dly * scale));
    let n = clamp(i32(ceil(footprint)), 1, 4);
    var sum = vec4f(0.0);
    for (var j = 0; j < n; j++) {
        for (var i = 0; i < n; i++) {
            let o = (vec2f(f32(i), f32(j)) + 0.5) / f32(n) - 0.5;
            let q = p + (dlx * o.x + dly * o.y) * scale;
            if (any(q < vec2f(0.0)) || any(q >= size)) {
                continue;
            }
            let c = textureLoad(overlay_palette, vec2i(i32(textureLoad(overlay_index, vec2i(q), 0).r), 0), 0);
            sum += vec4f(c.rgb * c.a, c.a);
        }
    }
    return sum / f32(n * n);
}

@fragment
fn fs_terrain(in: TerrainOut) -> @location(0) vec4<f32> {
    let n0 = normalize(in.normal);
    let lp = in.local_xz;
    let dlx = dpdx(lp);
    let dly = dpdy(lp);
    let pixel_world = max(length(dpdx(in.world_pos)), length(dpdy(in.world_pos)));
    let surface = terrain_sample(in.world_pos,n0,lp,dlx,dly);
    let n = surface.normal;
    var albedo = snow_covered(surface.color, n0.y);
    let wet = select(0.0, cam.weather.z * (1.0 - clamp(cam.weather.y, 0.0, 1.0)), env_on());
    albedo *= 1.0 - 0.4 * wet;
    let l = normalize(cam.sun_dir.xyz);
    let ndl = max(dot(n, l), 0.0);
    let sun = cam.sun_color.rgb * cam.sun_dir.w;
    var sh = sun_shadow(in.world_pos, n0);
    let dfade = displacement_fade(in.world_pos);
    if (dfade > 0.0 && sh > 0.0) {
        sh = min(sh, displacement_shadow(lp, dfade));
    }
    var c = albedo * (sun * ndl * sh + local_diffuse(in.world_pos, n) + sky_ambient(n) * cam.material_options.w);
    if (wet > 0.0) {
        c += env_specular(vec3f(0.02), n, normalize(cam.position.xyz - in.world_pos), 0.35) * wet;
    }
    if (debug_view() != 0u) {
        // Terrain: keine Glätte/Metalligkeit/Spiegelung, AO = 1, keine Vertexfarbe; Normal Map nicht einzeln abrufbar
        var d = debug_in_default(in.world_pos, n, albedo);
        d.geo_normal = n0;
        d.terrain = true;
        d.shadow = sh;
        d.irr = ndl;
        d.anchor = in.anchor;
        d.pixel_world = pixel_world;
        d.id = in.chunk.x;
        d.lod = in.chunk.y + 1u;
        d.lit = c;
        d.indirect = albedo * sky_ambient(n) * cam.material_options.w;
        if (LAYER_TEXTURES && terr.layer_params.x > 0.5) {
            // Der GE nimmt die erste Schicht des Dreiecks; hier eine übliche Kachelgröße von 2 m [H]
            d.texel_level = debug_texel_level(dlx * 0.5, dly * 0.5);
        }
        c = debug_shade(debug_view(), d);
    }
    c = distance_fog(c, in.world_pos);
    if (terr.overlay_params.z > 0.5) {
        let o = value_overlay(lp, dlx, dly);
        c = c * (1.0 - o.a) + o.rgb;
    }
    return vec4<f32>(c, 1.0);
}

// Terrain-Drahtgitter über dem schattierten Terrain (Ansicht → Anzeigen → Terrain Drahtgitter); dezent dunkelgrün.
@fragment
fn fs_terrain_wire(in: TerrainOut) -> @location(0) vec4<f32> {
    return vec4<f32>(0.004, 0.02, 0.004, 1.0);
}
