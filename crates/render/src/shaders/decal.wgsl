// Aufs Terrain projizierte terrainDecal-Meshes. Vor diesem Text stehen common.wgsl, textures_*.wgsl und mesh.wgsl
// (MeshOut, shade_mesh). Siehe crates/render/src/decal.rs.
//
// Die Geometrie ist an der Terrain-Triangulierung zerschnitten; die Höhe kommt aus derselben Heightmap und der
// LOD-Stufe (Stride) des Terrain-Chunks an dieser Stelle → das Decal liegt exakt auf der gezeichneten Oberfläche.
// Keine Schleifen (FXC/DX12).

struct DecalTerrain {
    model: mat4x4<f32>,
    dims: vec4<f32>, // Breite, Höhe (Texel), heightScale, unitsPerPixel
    color: vec4<f32>,
    layer_params: vec4<f32>,
    lod_params: vec4<f32>,
    detail_params: vec4<f32>,
};

@group(2) @binding(0) var<uniform> dterr: DecalTerrain;
@group(2) @binding(1) var d_heightmap: texture_2d<u32>;
// log2(Stride) je Block à 64 Texel (aus der Chunk-Auswahl des Frames)
@group(2) @binding(2) var d_lod: texture_2d<u32>;

const DECAL_BLOCK: f32 = 64.0;

fn d_height(t: vec2<i32>) -> f32 {
    let c = clamp(t, vec2<i32>(0, 0), vec2<i32>(i32(dterr.dims.x) - 1, i32(dterr.dims.y) - 1));
    return f32(textureLoad(d_heightmap, c, 0).r) / 65535.0 * dterr.dims.z;
}

// Terrain-Normale an einem Gitterpunkt (wie vs_terrain: zentrale Differenzen im Abstand s, lokal).
fn d_normal(t: vec2<i32>, s: i32) -> vec3<f32> {
    let dx = d_height(t + vec2<i32>(s, 0)) - d_height(t - vec2<i32>(s, 0));
    let dz = d_height(t + vec2<i32>(0, s)) - d_height(t - vec2<i32>(0, s));
    return normalize(vec3<f32>(-dx, 2.0 * f32(s) * dterr.dims.w, -dz));
}

// MeshOut + Vertexfarben für die Decal-Überblendung.
struct DecalOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) tangent: vec4<f32>,
    @location(5) @interpolate(flat) material: u32,
    @location(6) paint: vec4<f32>,
    @location(7) @interpolate(flat) anchor: vec3<f32>,
    @location(8) @interpolate(flat) instance: u32,
};

@vertex
fn vs_decal(
    @location(0) cell_bits: u32,     // Zelle x | z << 15 | obere Hälfte << 30 | Bitangente negativ << 31
    @location(1) frac: vec2<f32>,    // Position in der Zelle (unorm16)
    @location(2) uv: vec2<f32>,
    @location(3) tan_alpha: vec4<f32>, // snorm8: Tangente xyz, Vertex-Alpha
    @location(4) paint: vec4<f32>, // float16: ursprüngliche Vertexfarbe
    @builtin(instance_index) ii: u32,
) -> DecalOut {
    let inst = instances[ii];
    let cell = vec2<f32>(f32(cell_bits & 0x7fffu), f32((cell_bits >> 15u) & 0x7fffu));
    let texel = cell + frac;
    let hint = cell + select(vec2<f32>(1.0 / 3.0), vec2<f32>(2.0 / 3.0), ((cell_bits >> 30u) & 1u) == 1u);
    let nb = vec2<i32>(textureDimensions(d_lod));
    let blk = clamp(vec2<i32>(floor(hint / DECAL_BLOCK)), vec2<i32>(0, 0), nb - vec2<i32>(1, 1));
    let si = 1 << textureLoad(d_lod, blk, 0).r;
    let s = f32(si);
    let g = floor(hint / s);
    let fh = hint / s - g;
    let f = texel / s - g;
    let t0 = vec2<i32>(g) * si;
    let a = d_height(t0);
    let b = d_height(t0 + vec2<i32>(si, 0));
    let c = d_height(t0 + vec2<i32>(0, si));
    let d = d_height(t0 + vec2<i32>(si, si));
    var h: f32;
    var n_local: vec3<f32>;
    if (fh.x + fh.y <= 1.0) {
        h = a + (b - a) * f.x + (c - a) * f.y;
        n_local = d_normal(t0, si) * (1.0 - f.x - f.y) + d_normal(t0 + vec2<i32>(si, 0), si) * f.x + d_normal(t0 + vec2<i32>(0, si), si) * f.y;
    } else {
        h = d + (c - d) * (1.0 - f.x) + (b - d) * (1.0 - f.y);
        n_local = d_normal(t0 + vec2<i32>(si, si), si) * (f.x + f.y - 1.0) + d_normal(t0 + vec2<i32>(0, si), si) * (1.0 - f.x)
            + d_normal(t0 + vec2<i32>(si, 0), si) * (1.0 - f.y);
    }
    let upp = dterr.dims.w;
    let local = vec3<f32>((texel.x - (dterr.dims.x - 1.0) * 0.5) * upp, h, (texel.y - (dterr.dims.y - 1.0) * 0.5) * upp);
    let world = dterr.model * vec4<f32>(local, 1.0);
    let has_tangent = dot(tan_alpha.xyz, tan_alpha.xyz) > 0.01;
    let tangent = vec4<f32>(tan_alpha.xyz, select(0.0, select(1.0, -1.0, (cell_bits >> 31u) == 1u), has_tangent));
    var out: DecalOut;
    out.instance = ii;
    out.clip = cam.view_proj * world;
    out.world_pos = world.xyz;
    out.normal = (dterr.model * vec4<f32>(n_local, 0.0)).xyz;
    out.color = inst.color;
    out.uv = uv;
    out.tangent = vec4<f32>((dterr.model * vec4<f32>(tangent.xyz, 0.0)).xyz, tangent.w);
    out.material = inst.params.x;
    out.paint = vec4<f32>(paint.r, paint.g, paint.a, clamp(tan_alpha.w, 0.0, 1.0));
    out.anchor = world.xyz;
    return out;
}

// Decals werden im Blend-Pass gezeichnet.
@fragment
fn fs_decal(d: DecalOut) -> @location(0) vec4<f32> {
    var m: MeshOut;
    m.clip = d.clip;
    m.world_pos = d.world_pos;
    m.normal = d.normal;
    m.color = d.color;
    m.uv = d.uv;
    m.tangent = d.tangent;
    m.material = d.material;
    // Vertexfarbe für Debug-Ansichten: R, G und A der Originalfarbe (Blau wird nicht übertragen)
    m.vertex_color = vec4<f32>(d.paint.x, d.paint.y, 0.0, d.paint.z);
    m.debug_id = select(0u, d.instance, cam.debug.x < 0.0);
    m.tri_anchor = vec4f(d.anchor, 1.0);
    return shade_mesh(m, true, 3u, d.paint);
}
