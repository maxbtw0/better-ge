// Foliage (Gras, Feldfrüchte, Bodenbewuchs, Steine): Instanzen aus der CPU-Generierung (render::foliage).
// Vor diesem Text stehen common.wgsl, textures_*.wgsl und mesh.wgsl (Material, sample_surface, shade_mesh, shade_lit).
// Nachbildung von fruitGrowthFoliageShader.xml (getFoliagePositionVS, BILLBOARD_180, DISTANCE_BLENDING).
// FXC (DX12): keine Schleifen.

struct FoliageInstance {
    pos_yaw: vec4<f32>,      // xyz = Fußpunkt (Welt), w = Drehung um Y
    size: vec4<f32>,         // x = Breite, y = Höhe, z = Gruppe (bitcast), w = Zufall
};

struct FoliagePartGpu {
    material: vec4<u32>,     // x = Material
    fade: vec4<f32>,         // Einblenden ab/bis, Ausblenden ab/bis (xz-Distanz)
};

@group(2) @binding(0) var<storage, read> f_instances: array<FoliageInstance>;
// [Instanz-Slot, Teil-Index] je gezeichneter Instanz, pro Draw ab first_instance
@group(2) @binding(1) var<storage, read> f_visible: array<vec2<u32>>;
@group(2) @binding(2) var<storage, read> f_parts: array<FoliagePartGpu>;

struct FoliageOut {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec4<f32>,
    @location(4) @interpolate(flat) material: u32,
    // x = Einblend-, y = Ausblendanteil (0..1), z/w: Billboard-Kachelversatz (u) der beiden Kacheln
    @location(5) @interpolate(flat) fade: vec4<f32>,
    // Billboard: Kachelgewicht
    @location(6) @interpolate(flat) tile_w: f32,
    // Provoking Vertex (Debug-Ansicht Dreiecksdichte)
    @location(7) @interpolate(flat) anchor: vec3<f32>,
};

fn foliage_fade(part: FoliagePartGpu, pos: vec3<f32>) -> vec2<f32> {
    let d = distance(pos.xz, cam.view_pos.xz);
    let f = part.fade;
    let fin = clamp((d - f.x) / max(f.y - f.x, 1e-3), 0.0, 1.0);
    let fout = clamp((d - f.z) / max(f.w - f.z, 1e-3), 0.0, 1.0);
    return vec2<f32>(fin, fout);
}

// getPlantRotation: PLANT_ROTATION → lerp(−x, x, Zufall) + y, sonst zufällig
fn foliage_yaw(inst: FoliageInstance, material: u32) -> f32 {
    let p = materials[material].plant;
    if (p.z > 0.5) {
        return mix(-p.x, p.x, inst.size.w) + p.y;
    }
    return inst.pos_yaw.w;
}

fn rot_y(v: vec3<f32>, c: f32, s: f32) -> vec3<f32> {
    return vec3<f32>(c * v.x + s * v.z, v.y, -s * v.x + c * v.z);
}

@vertex
fn vs_foliage(in: MeshIn) -> FoliageOut {
    let e = f_visible[in.instance];
    let inst = f_instances[e.x];
    let part = f_parts[e.y];
    let yaw = foliage_yaw(inst, part.material.x);
    let c = cos(yaw);
    let s = sin(yaw);
    // deformedPos *= widthHeightScale.xyx; Drehung um Y; + Blockposition
    let p = in.position * vec3<f32>(inst.size.x, inst.size.y, inst.size.x);
    let world = inst.pos_yaw.xyz + rot_y(p, c, s);
    var out: FoliageOut;
    out.clip = cam.view_proj * vec4<f32>(world, 1.0);
    out.world_pos = world;
    out.normal = rot_y(in.normal, c, s);
    out.tangent = vec4<f32>(rot_y(in.tangent.xyz, c, s), in.tangent.w);
    out.uv = in.uv;
    out.material = part.material.x;
    out.fade = vec4<f32>(foliage_fade(part, inst.pos_yaw.xyz), 0.0, 0.0);
    out.tile_w = 0.0;
    out.anchor = world;
    return out;
}

// BILLBOARD_180: Quad um Y zur Kamera gedreht, Atlas mit 8 Ansichten nebeneinander (u-Versatz je Kachel 1/8),
// Kachel nach dem Winkel zwischen Blickrichtung und Pflanzenrichtung, Überblendung mit der Nachbarkachel.
@vertex
fn vs_foliage_billboard(in: MeshIn) -> FoliageOut {
    let e = f_visible[in.instance];
    let inst = f_instances[e.x];
    let part = f_parts[e.y];
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let base = inst.pos_yaw.xyz;
    let to = base - cam.position.xyz;
    var side = cross(to, up);
    if (dot(side, side) < 1e-8) {
        side = vec3<f32>(1.0, 0.0, 0.0);
    }
    side = normalize(side);
    let world = base + side * (in.position.x * inst.size.x) + up * (in.position.y * inst.size.y);
    // Kachelwahl (POST_GET_WORLD_POSE_VS des fruitGrowthFoliageShader)
    let yaw = foliage_yaw(inst, part.material.x);
    let plant = vec3<f32>(sin(yaw), 0.0, cos(yaw));
    var pc = vec3<f32>(to.x, 0.0, to.z);
    if (dot(pc, pc) < 1e-8) {
        pc = vec3<f32>(0.0, 0.0, -1.0);
    }
    pc = normalize(pc);
    let eye = acos(clamp(-dot(pc, plant), -1.0, 1.0));
    var tile_f = 4.0 * eye / PI;
    if (cross(pc, plant).y > 0.0) {
        tile_f = -tile_f;
    }
    let t1 = floor(tile_f);
    let shift1 = t1 / 8.0;
    var out: FoliageOut;
    out.clip = cam.view_proj * vec4<f32>(world, 1.0);
    out.world_pos = world;
    out.normal = cross(side, up);
    out.tangent = vec4<f32>(side, 0.0);
    out.uv = in.uv;
    out.material = part.material.x;
    out.fade = vec4<f32>(foliage_fade(part, base), fract(shift1), fract(shift1 + 0.125));
    out.tile_w = clamp(2.0 * (tile_f - t1) - 0.5, 0.0, 1.0);
    out.anchor = world;
    return out;
}

// DISTANCE_BLENDING per Dithering: LOD n blendet ein, während LOD n−1 mit demselben Muster ausblendet.
fn foliage_dither_keep(clip: vec4<f32>, fade: vec2<f32>) -> bool {
    let noise = fract(52.9829189 * fract(dot(floor(clip.xy), vec2<f32>(0.06711056, 0.00583715))));
    return (fade.x >= 1.0 || noise >= 1.0 - fade.x) && noise < 1.0 - fade.y;
}

// Nur das Alpha aus sample_surface
fn foliage_alpha(mat: Material, uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> f32 {
    if (cam.material_options.y < 0.5) {
        return mat.color.a;
    }
    if (mat.shader.z == ALPHA_MASK_RED || mat.shader.z == ALPHA_SEASONAL) {
        if (mat.shader.y == 0u) {
            return select(1.0, 2.0, mat.shader.z == ALPHA_SEASONAL);
        }
        let m = sample_tex(mat.shader.y, uv, ddx, ddy);
        return select(m.r, m.r + m.g, mat.shader.z == ALPHA_SEASONAL);
    }
    if (mat.textures.x == 0u) {
        return mat.color.a;
    }
    if (mat.shader.w != 0u) {
        return sample_tex(mat.textures.x, uv * 0.5 + vec2<f32>(0.5, 0.0), ddx * 0.5, ddy * 0.5).a;
    }
    return sample_tex(mat.textures.x, uv, ddx, ddy).a;
}

@fragment
fn fs_foliage(in: FoliageOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let keep = foliage_dither_keep(in.clip, in.fade.xy);
    var m: MeshOut;
    m.clip = in.clip;
    m.world_pos = in.world_pos;
    m.normal = in.normal;
    m.color = vec4<f32>(1.0);
    m.uv = in.uv;
    m.tangent = in.tangent;
    m.material = in.material;
    m.vertex_color = vec4<f32>(1.0);
    m.debug_id = 0u; // DrawCalls/MeshLod: Farbe je Material (Foliage-Teil), LOD unbekannt
    m.tri_anchor = vec4f(in.anchor, 1.0);
    // Ableitungen in shade_mesh vor dem Verwerfen (uniformer Kontrollfluss)
    is_foliage = true;
    let c = shade_mesh(m, front, 1u, vec4<f32>(0.0));
    if (!keep) {
        discard;
    }
    return c;
}

@fragment
fn fs_foliage_billboard(in: FoliageOut) -> @location(0) vec4<f32> {
    let keep = foliage_dither_keep(in.clip, in.fade.xy);
    let mat = materials[in.material];
    let ddx = dpdx(in.uv);
    let ddy = dpdy(in.uv);
    let tex_on = cam.material_options.y > 0.5;
    let s1 = sample_surface(mat, in.uv + vec2<f32>(in.fade.z, 0.0), ddx, ddy, tex_on);
    let s2 = sample_surface(mat, in.uv + vec2<f32>(in.fade.w, 0.0), ddx, ddy, tex_on);
    let base = mix(s1.base, s2.base, in.tile_w);
    if (!keep || base.a < mat.params.x) {
        discard;
    }
    if cam.debug.x < 0.0 { return object_pixel(2u, 0.0); }
    // BILLBOARD_180: Tangente entlang des Quads, Bitangente nach oben. Beide
    // Atlasansichten vor der Normalisierung mit dem Farbgewicht mischen.
    let nm = mix(s1.normal.xyz, s2.normal.xyz, in.tile_w);
    let up = vec3f(0.0, 1.0, 0.0);
    var n = up;
    if (tex_on && mat.textures.y != 0u) {
        let t = nm - 0.5;
        if (dot(t, t) > 1e-6) {
            n = normalize(in.tangent.xyz * t.x + up * t.y + in.normal * t.z);
        }
    }
    let gloss = mix(s1.gloss, s2.gloss, in.tile_w);
    let sh = sun_shadow(in.world_pos, vec3<f32>(0.0, 1.0, 0.0));
    var c = shade_lit(mat, snow_covered(base.rgb, 0.7), gloss, n, in.world_pos, false, tex_on, sh, 1.0, true);
    if (debug_view() != 0u) {
        var dbg_in = material_debug_in(mat, base.rgb, gloss, n, normalize(in.normal), select(vec3<f32>(0.5, 0.5, 1.0), nm, tex_on && mat.textures.y != 0u),
            in.world_pos, sh, tex_on, ddx, ddy, c);
        dbg_in.alpha_mode = 1u;
        dbg_in.id = in.material;
        c = debug_shade(debug_view(), dbg_in);
    }
    return vec4<f32>(distance_fog(c, in.world_pos), 1.0);
}

// Tiefen-Durchlauf vor dem Zeichnen: gleicher Ausschnitt wie fs_foliage bzw. fs_foliage_billboard, ohne Beleuchtung.
// Danach beleuchtet die GPU je Pixel nur noch die vorderste Pflanze.
@fragment
fn fs_foliage_depth(in: FoliageOut) {
    let mat = materials[in.material];
    let ddx = dpdx(in.uv);
    let ddy = dpdy(in.uv);
    if (!foliage_dither_keep(in.clip, in.fade.xy) || foliage_alpha(mat, in.uv, ddx, ddy) < mat.params.x) {
        discard;
    }
}

@fragment
fn fs_foliage_billboard_depth(in: FoliageOut) {
    let mat = materials[in.material];
    let ddx = dpdx(in.uv);
    let ddy = dpdy(in.uv);
    let a = mix(foliage_alpha(mat, in.uv + vec2<f32>(in.fade.z, 0.0), ddx, ddy), foliage_alpha(mat, in.uv + vec2<f32>(in.fade.w, 0.0), ddx, ddy), in.tile_w);
    if (!foliage_dither_keep(in.clip, in.fade.xy) || a < mat.params.x) {
        discard;
    }
}

// Shadow-Pass: Alpha-Test (ohne Distanz-Dithering).
@fragment
fn fs_shadow_foliage(in: FoliageOut) {
    let mat = materials[in.material];
    if (shadow_alpha(mat, in.uv, dpdx(in.uv), dpdy(in.uv)) < mat.params.x || in.fade.y >= 1.0) {
        discard;
    }
}
