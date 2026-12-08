// Terrain, Bodengitter, Achsen. Vor diesem Text steht common.wgsl.

// ---------------------------------------------------------------- Terrain (Heightmap, Chunk-Instanzen)

struct TerrainParams {
    model: mat4x4<f32>,
    dims: vec4<f32>, // Breite, Höhe (Texel), heightScale, unitsPerPixel
    color: vec4<f32>,
};

@group(1) @binding(0) var<uniform> terr: TerrainParams;
@group(1) @binding(1) var heightmap: texture_2d<u32>;
@group(1) @binding(2) var<storage, read> chunks: array<vec4<f32>>; // x0, z0, stride, Schürzentiefe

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
    return out;
}

@fragment
fn fs_terrain(in: TerrainOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let l = normalize(cam.sun_dir.xyz);
    let ndl = max(dot(n, l), 0.0);
    let sun = vec3<f32>(1.0, 0.96, 0.9) * cam.sun_dir.w;
    // Hänge etwas heller/brauner als Ebenen
    let slope = 1.0 - n.y;
    let albedo = mix(terr.color.rgb, vec3<f32>(0.15, 0.12, 0.085), clamp(slope * 3.0, 0.0, 1.0));
    var c = albedo * (sun * ndl + sky_ambient(n));
    c = distance_fog(c, in.world_pos);
    return vec4<f32>(c, 1.0);
}

// ---------------------------------------------------------------- Bodengitter (prozedural, y = 0)

const GRID_EXTENT: f32 = 4096.0;

struct GridOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
};

@vertex
fn vs_grid(@builtin(vertex_index) vi: u32) -> GridOut {
    // Zwei Dreiecke, um die Kamera zentriert (in XZ), damit das Gitter "unendlich" wirkt.
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let c = corners[vi];
    let center = floor(cam.position.xz / 100.0) * 100.0;
    let p = vec3<f32>(center.x + c.x * GRID_EXTENT, 0.0, center.y + c.y * GRID_EXTENT);
    var out: GridOut;
    out.clip = cam.view_proj * vec4<f32>(p, 1.0);
    out.world_pos = p;
    return out;
}

fn grid_line(coord: vec2<f32>, spacing: f32) -> f32 {
    let g = coord / spacing;
    let w = fwidth(g);
    let d = abs(fract(g - 0.5) - 0.5) / max(w, vec2<f32>(1e-6));
    return 1.0 - min(min(d.x, d.y), 1.0);
}

@fragment
fn fs_grid(in: GridOut) -> @location(0) vec4<f32> {
    let xz = in.world_pos.xz;
    let dist = distance(in.world_pos, cam.position.xyz);
    let height = max(abs(cam.position.y), 1.0);

    // Drei Ebenen: 1 m, 10 m, 100 m. Feine Linien blenden mit Entfernung/Höhe aus.
    let fine_fade = clamp(1.0 - dist / (60.0 + height * 4.0), 0.0, 1.0);
    let mid_fade = clamp(1.0 - dist / (600.0 + height * 8.0), 0.0, 1.0);
    let far_fade = clamp(1.0 - dist / 3000.0, 0.0, 1.0);

    var a = grid_line(xz, 1.0) * 0.18 * fine_fade;
    a = max(a, grid_line(xz, 10.0) * 0.35 * mid_fade);
    a = max(a, grid_line(xz, 100.0) * 0.5 * far_fade);
    var color = vec3<f32>(0.35, 0.36, 0.38);

    // Weltachsen: X rot (z = 0), Z blau (x = 0).
    let w = fwidth(xz) * 1.5;
    let on_x = 1.0 - clamp(abs(xz.y) / max(w.y, 1e-6), 0.0, 1.0);
    let on_z = 1.0 - clamp(abs(xz.x) / max(w.x, 1e-6), 0.0, 1.0);
    if (on_x > 0.0) {
        color = mix(color, vec3<f32>(0.85, 0.18, 0.18), on_x);
        a = max(a, on_x * 0.9 * far_fade);
    }
    if (on_z > 0.0) {
        color = mix(color, vec3<f32>(0.2, 0.35, 0.95), on_z);
        a = max(a, on_z * 0.9 * far_fade);
    }
    if (a <= 0.001) {
        discard;
    }
    return vec4<f32>(color, a);
}

// ---------------------------------------------------------------- Linien (Achsenkreuz am Ursprung)

struct LineIn {
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
};

struct LineOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_line(in: LineIn) -> LineOut {
    var out: LineOut;
    out.clip = cam.view_proj * vec4<f32>(in.position, 1.0);
    out.color = in.color;
    return out;
}

@fragment
fn fs_line(in: LineOut) -> @location(0) vec4<f32> {
    return in.color;
}
