// Engine-Teil der allgemeinen GSL-Übersetzung (render::gslc): Werte und Funktionen, die shaders/base.gsl und
// gslc/host.rs mit dem Präfix `bg` ansprechen. Formeln der Beleuchtung nach data/shaders/baseShader.ogsfx (Maya-Vorschau
// des Basegames): GGX ohne 1/π, Schlick-Sichtbarkeit, Fresnel mit fresnelStrength, specularColor = 0,04 bzw. Grundfarbe
// (Metall). Klarlack als zweite GGX-Schicht mit F0 = 0,04, die beim Ein- und Austritt Licht wegnimmt.
//
// GSL-Texturkoordinaten haben V nach oben (wie die .i3d.shapes); jeder Texturzugriff spiegelt V. Positionen sind wie in
// der Engine relativ zur Kamera.

struct GslSurf {
    n: vec3f,
    v: vec3f,
    // Diffuse-Anteil (Grundfarbe ohne Metallanteil) und spiegelnde Farbe
    diffuse: vec3f,
    spec: vec3f,
    albedo: vec3f,
    rough: f32,
    fresnel: f32,
    diff_scale: f32,
    spec_scale: f32,
    coat: f32,
    coat_rough: f32,
    coat_n: vec3f,
    coat_spec: vec3f,
};

// Werte der Debug-Ansichten
struct GslDebug {
    n: vec3f,
    rough: f32,
    metal: f32,
    ao: f32,
    wetness: f32,
    porosity: f32,
    coat: vec2f,
    parallax: vec2f,
};

var<private> gsl_mat: u32;
var<private> gsl_mode: u32;
var<private> gsl_kill: bool;
var<private> gsl_sun: f32;
var<private> gsl_front: bool;
var<private> gsl_selected: bool;
var<private> gsl_s: GslSurf;
var<private> gsl_dbg: GslDebug;
// Fläche relativ zur Kamera und Ableitungen je Pixel
var<private> gsl_world: vec3f;
var<private> gsl_world_dx: vec3f;
var<private> gsl_world_dy: vec3f;

// ---------------------------------------------------------------- Szene

fn gsl_time() -> f32 {
    return cam.sun_color.w;
}

fn gsl_flip(uv: vec2f) -> vec2f {
    return vec2f(uv.x, 1.0 - uv.y);
}

fn gsl_normalize(v: vec3f) -> vec3f {
    let l = length(v);
    return select(vec3f(0.0), v / max(l, 1e-20), l > 1e-20);
}

// float3x4 der Engine: Drehung und Skalierung, Verschiebung relativ zur Kamera
fn gsl_model(inst: Instance) -> mat4x3f {
    return mat4x3f(inst.model[0].xyz, inst.model[1].xyz, inst.model[2].xyz, inst.model[3].xyz - cam.position.xyz);
}

fn gsl_view() -> mat4x3f {
    return mat4x3f(cam.view[0].xyz, cam.view[1].xyz, cam.view[2].xyz, vec3f(0.0));
}

fn gsl_inv_view() -> mat4x3f {
    let r = transpose(mat3x3f(cam.view[0].xyz, cam.view[1].xyz, cam.view[2].xyz));
    return mat4x3f(r[0], r[1], r[2], cam.position.xyz);
}

fn gsl_view_proj() -> mat4x4f {
    let vp = cam.view_proj;
    return mat4x4f(vp[0], vp[1], vp[2], vp * vec4f(cam.position.xyz, 1.0));
}

fn gsl_proj() -> mat4x4f {
    let i = gsl_inv_view();
    let vp = gsl_view_proj();
    return mat4x4f(vp * vec4f(i[0], 0.0), vp * vec4f(i[1], 0.0), vp * vec4f(i[2], 0.0), vp[3]);
}

fn gsl_project(p: vec3f) -> vec4f {
    return cam.view_proj * vec4f(p + cam.position.xyz, 1.0);
}

// Tiefenwert (Reverse-Z, unendliche Far-Plane) → Entfernung entlang der Blickrichtung
fn gsl_eye_z(depth: f32) -> f32 {
    return cam.position.w / max(depth, 1e-9);
}

fn gsl_viewport() -> vec2f {
    return max(cam.debug.zw, vec2f(1.0));
}

// screenPos der Engine: Bildschirmkoordinate (Y nach oben) mal W
fn gsl_screen(clip: vec4f) -> vec2f {
    let p = clip.xy / gsl_viewport();
    return vec2f(p.x, 1.0 - p.y) / max(clip.w, 1e-9);
}

fn gsl_inverse(m: mat4x4f) -> mat4x4f {
    let s0 = m[0][0] * m[1][1] - m[1][0] * m[0][1];
    let s1 = m[0][0] * m[1][2] - m[1][0] * m[0][2];
    let s2 = m[0][0] * m[1][3] - m[1][0] * m[0][3];
    let s3 = m[0][1] * m[1][2] - m[1][1] * m[0][2];
    let s4 = m[0][1] * m[1][3] - m[1][1] * m[0][3];
    let s5 = m[0][2] * m[1][3] - m[1][2] * m[0][3];
    let c5 = m[2][2] * m[3][3] - m[3][2] * m[2][3];
    let c4 = m[2][1] * m[3][3] - m[3][1] * m[2][3];
    let c3 = m[2][1] * m[3][2] - m[3][1] * m[2][2];
    let c2 = m[2][0] * m[3][3] - m[3][0] * m[2][3];
    let c1 = m[2][0] * m[3][2] - m[3][0] * m[2][2];
    let c0 = m[2][0] * m[3][1] - m[3][0] * m[2][1];
    let d = 1.0 / (s0 * c5 - s1 * c4 + s2 * c3 + s3 * c2 - s4 * c1 + s5 * c0);
    return mat4x4f(
        vec4f(m[1][1] * c5 - m[1][2] * c4 + m[1][3] * c3, -m[0][1] * c5 + m[0][2] * c4 - m[0][3] * c3,
            m[3][1] * s5 - m[3][2] * s4 + m[3][3] * s3, -m[2][1] * s5 + m[2][2] * s4 - m[2][3] * s3) * d,
        vec4f(-m[1][0] * c5 + m[1][2] * c2 - m[1][3] * c1, m[0][0] * c5 - m[0][2] * c2 + m[0][3] * c1,
            -m[3][0] * s5 + m[3][2] * s2 - m[3][3] * s1, m[2][0] * s5 - m[2][2] * s2 + m[2][3] * s1) * d,
        vec4f(m[1][0] * c4 - m[1][1] * c2 + m[1][3] * c0, -m[0][0] * c4 + m[0][1] * c2 - m[0][3] * c0,
            m[3][0] * s4 - m[3][1] * s2 + m[3][3] * s0, -m[2][0] * s4 + m[2][1] * s2 - m[2][3] * s0) * d,
        vec4f(-m[1][0] * c3 + m[1][1] * c1 - m[1][2] * c0, m[0][0] * c3 - m[0][1] * c1 + m[0][2] * c0,
            -m[3][0] * s3 + m[3][1] * s1 - m[3][2] * s0, m[2][0] * s3 - m[2][1] * s1 + m[2][2] * s0) * d,
    );
}

// Tangente mit Vorzeichen in GSL-Koordinaten. Ohne Mesh-Tangenten aus den Bildschirm-Ableitungen.
fn gsl_tangent(in: MeshOut, n0: vec3f) -> vec4f {
    let dpx = dpdx(in.world_pos);
    let dpy = dpdy(in.world_pos);
    let ux = dpdx(in.uv);
    let uy = dpdy(in.uv);
    if dot(in.tangent.xyz, in.tangent.xyz) > 1e-8 {
        return vec4f(normalize(in.tangent.xyz), -in.tangent.w);
    }
    let a = cross(dpy, n0);
    let b = cross(n0, dpx);
    let t = a * ux.x + b * uy.x;
    let down = a * ux.y + b * uy.y;
    let l = length(t);
    if l < 1e-12 {
        return vec4f(normalize(cross(n0, select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(n0.y) > 0.9))), 1.0);
    }
    return vec4f(t / l, select(1.0, -1.0, dot(cross(n0, t), down) > 0.0));
}

// ---------------------------------------------------------------- Material

// Texturkennung k: 0–3 = Diffuse, Normal, Gloss, Emissive des Materials, ab 4 = Custom-Maps (gsl_maps).
fn gsl_tex_id(k: u32) -> u32 {
    let m = materials[gsl_mat];
    if k < 4u {
        return m.textures[k];
    }
    let j = k - 4u;
    return m.gsl_maps[j / 4u][j % 4u];
}

// Schichten der Textur (TexturePool::layers): 0 = zwei Ebenen übereinander (Animationsdaten)
fn gsl_tex_layers(k: u32) -> u32 {
    return materials[gsl_mat].gsl_layers[k / 4u][k % 4u];
}

// Wert ohne Textur: Materialfarbe, flache Normale, specularColor des Materials, kein Leuchten; Custom-Maps weiß.
fn gsl_neutral(k: u32) -> vec4f {
    let m = materials[gsl_mat];
    switch k {
        case 0u: { return m.color; }
        case 1u: { return vec4f(0.5, 0.5, 1.0, 1.0); }
        case 2u: { return vec4f(m.pbr.x, m.pbr.z, m.pbr.y, 1.0); }
        case 3u: { return vec4f(0.0, 0.0, 0.0, 1.0); }
        default: { return vec4f(1.0); }
    }
}

// Ansicht „Texturen aus“ bzw. „Normal Maps aus“ betrifft die Material-Texturen.
fn gsl_engine_off(k: u32) -> bool {
    return k < 4u && (cam.material_options.y < 0.5 || (k == 1u && cam.material_options.z < 0.5));
}

// `clamp`- und `point`-Sampler der Engine mit dem einen wiederholenden, linearen Sampler nachgebildet
fn gsl_clamp_uv(k: u32, uv: vec2f, point: bool) -> vec2f {
    let size = vec2f(gsl_tex_size(k, false));
    let half = 0.5 / size;
    return clamp(select(uv, (floor(uv * size) + 0.5) / size, point), half, 1.0 - half);
}

fn gsl_material_color() -> vec4f {
    return materials[gsl_mat].color;
}

// Glätte, Verdeckung, Metalligkeit (specularColor der i3d)
fn gsl_material_specular() -> vec3f {
    return materials[gsl_mat].pbr.xzy;
}

fn gsl_normal_maps() -> bool {
    return cam.material_options.z > 0.5;
}

// Rückseiten mit umgedrehter Normale beleuchten (nur mit DOUBLE_SIDED_FLIP_NORMALS)
fn gsl_flip_normal(front: bool) -> bool {
    return !front;
}

fn gsl_alpha_tested() -> bool {
    return gsl_mode == 1u;
}

fn gsl_alpha_test(alpha: f32) {
    if alpha < materials[gsl_mat].params.x {
        gsl_kill = true;
    }
}

// ---------------------------------------------------------------- Beleuchtung

fn gsl_ggx(rough: f32, ndh: f32) -> f32 {
    let a = rough * rough;
    let a2 = a * a;
    let d = (ndh * a2 - ndh) * ndh + 1.0;
    return clamp(a2 / max(d * d, 1e-8), 0.0, 150.0);
}

fn gsl_vis(rough: f32, ndl: f32, ndv: f32) -> f32 {
    let a = rough * rough * 0.5;
    return 0.25 / max((ndv * (1.0 - a) + a) * (ndl * (1.0 - a) + a), 1e-6);
}

fn gsl_fresnel_spec(spec: vec3f, vdh: f32, strength: f32) -> vec3f {
    let f = 1.0 - vdh;
    let f2 = f * f;
    let fc = f * f2 * f2 * strength;
    return vec3f(fc) + (1.0 - fc) * spec;
}

fn gsl_specular(spec: vec3f, rough: f32, strength: f32, ndl: f32, ndh: f32, ndv: f32, vdh: f32) -> vec3f {
    let r = clamp(rough, 0.04, 1.0);
    return gsl_ggx(r, ndh) * gsl_vis(r, ndl, ndv) * gsl_fresnel_spec(spec, vdh, strength);
}

// N·L, N·H, N·V, V·H
fn gsl_dots(n: vec3f, v: vec3f, l: vec3f) -> vec4f {
    let ndl = dot(n, l);
    let ndv = dot(n, v);
    let vdl = dot(v, l);
    let inv_h = inverseSqrt(max(2.0 * vdl + 2.0, 1e-8));
    return vec4f(saturate(ndl), saturate((ndl + ndv) * inv_h), saturate(abs(ndv) + 0.00001), saturate(inv_h * vdl + inv_h));
}

// Klarlack-Schicht für eine Lichtrichtung: (Dämpfung der Basisschicht, spiegelnder Anteil).
fn gsl_coat(l: vec3f) -> vec3f {
    if gsl_s.coat <= 0.0 {
        return vec3f(1.0, 0.0, 0.0);
    }
    let d = gsl_dots(gsl_s.coat_n, gsl_s.v, l);
    // Was der Lack spiegelt, fehlt der Basisschicht zweimal: beim Eintritt und beim Austritt.
    let through = 1.0 - gsl_fresnel_spec(gsl_s.coat_spec, d.w, gsl_s.fresnel).x;
    return vec3f(mix(1.0, through * through, gsl_s.coat),
        gsl_specular(gsl_s.coat_spec, gsl_s.coat_rough, gsl_s.fresnel, d.x, d.y, d.z, d.w).x * gsl_s.coat * d.x, 0.0);
}

// Oberfläche nach allen Einfügepunkten: gestreute und spiegelnde Farbe (ohne bzw. mit Metallanteil)
fn gsl_surface(n: vec3f, v: vec3f, diffuse: vec3f, spec: vec3f, rough: f32, fresnel: f32, diff_scale: f32, spec_scale: f32,
    coat: f32, coat_rough: f32, coat_n: vec3f, coat_spec: vec3f) {
    gsl_s.n = n;
    gsl_s.v = v;
    gsl_s.albedo = diffuse + max(spec - vec3f(0.04), vec3f(0.0));
    gsl_s.diffuse = diffuse;
    gsl_s.spec = spec;
    if tint_selected(gsl_selected) {
        gsl_s.diffuse = mix(diffuse, cam.selection.rgb, 0.65);
    }
    gsl_s.rough = clamp(rough, 0.04, 1.0);
    gsl_s.fresnel = fresnel;
    gsl_s.diff_scale = diff_scale;
    gsl_s.spec_scale = spec_scale;
    gsl_s.coat = saturate(coat);
    gsl_s.coat_rough = clamp(coat_rough, 0.04, 1.0);
    gsl_s.coat_n = normalize(coat_n + vec3f(1e-9));
    gsl_s.coat_spec = coat_spec;
}

fn gsl_surface_diffuse() -> vec3f {
    return gsl_s.diffuse;
}

fn gsl_surface_specular() -> vec3f {
    return gsl_s.spec;
}

// Lichtquellen: 0 = Sonne, danach Punkt- und Spotlichter. xyz = Richtung zum Licht, w = Abschwächung samt Schatten.
fn gsl_light_count() -> i32 {
    return 1 + i32(local_light_count());
}

fn gsl_light_direction(i: i32, p: vec3f) -> vec4f {
    if i == 0 {
        return vec4f(normalize(cam.sun_dir.xyz), gsl_sun);
    }
    return local_light(u32(i - 1), p + cam.position.xyz);
}

fn gsl_light_color(i: i32) -> vec3f {
    if i == 0 {
        return cam.sun_color.rgb * cam.sun_dir.w;
    }
    return local_lights.lights[u32(i - 1)].color_drop.rgb;
}

// Wirkt auf Diffuse bzw. Spiegelung (emitDiffuse/emitSpecular der Lichter)
fn gsl_light_flags(i: i32) -> vec2f {
    if i == 0 {
        return vec2f(1.0);
    }
    return local_lights.lights[u32(i - 1)].flags.xy;
}

// Eine Lichtquelle ohne Einfügepunkte des Programms (getLighting der Maya-Vorschau, plus Klarlack).
fn gsl_light(l: vec3f, atten: f32, flags: vec2f) -> vec3f {
    let s = gsl_s;
    let d = gsl_dots(s.n, s.v, l);
    let coat = gsl_coat(l);
    let base = s.diffuse * (vec3f(1.0) - s.spec) * (atten * d.x * s.diff_scale * flags.x)
        + gsl_specular(s.spec, s.rough, s.fresnel, d.x, d.y, d.z, d.w) * (atten * d.x * s.spec_scale * flags.y);
    return base * coat.x + vec3f(coat.y * atten * s.spec_scale * flags.y);
}

fn gsl_lighting(p: vec3f) -> vec3f {
    var c = gsl_light(normalize(cam.sun_dir.xyz), gsl_sun, vec2f(1.0)) * cam.sun_color.rgb * cam.sun_dir.w;
    let count = local_light_count();
    for (var i = 0u; i < count; i = i + 1u) {
        let a = local_light(i, p + cam.position.xyz);
        if a.w <= 0.0 {
            continue;
        }
        let li = local_lights.lights[i];
        c += gsl_light(a.xyz, a.w, li.flags.xy) * li.color_drop.rgb;
    }
    return c;
}

// Anteil des Umgebungslichts, den der Klarlack spiegelt und der der Basisschicht fehlt
fn gsl_coat_ambient() -> f32 {
    if gsl_s.coat <= 0.0 {
        return 0.0;
    }
    let ndv = saturate(abs(dot(gsl_s.n, gsl_s.v)) + 0.00001);
    return env_brdf(gsl_s.coat_spec, gsl_s.coat_rough, ndv).x * gsl_s.coat;
}

// Umgebungsbild, gestreut und gespiegelt mit Verdeckung und Klarlack.
fn gsl_ambient_diffuse(ao: f32) -> vec3f {
    let s = gsl_s;
    return s.diffuse * sky_ambient(s.n) * (saturate(ao) * s.diff_scale * cam.material_options.w * (1.0 - gsl_coat_ambient()));
}

fn gsl_ambient_specular(occlusion: f32) -> vec3f {
    let s = gsl_s;
    let ao = saturate(occlusion);
    var c = env_specular(s.spec, s.n, s.v, s.rough) * (1.0 - gsl_coat_ambient());
    if s.coat > 0.0 {
        c += env_specular(s.coat_spec, s.coat_n, s.v, s.coat_rough) * s.coat;
    }
    return c * (specular_occlusion(saturate(dot(s.n, s.v)), ao, s.rough) * s.spec_scale * cam.material_options.w);
}

fn gsl_sky_reflection(n: vec3f, v: vec3f) -> vec3f {
    return env_reflection(reflect(-v, n), 0.0);
}

// Nebel. `inscatter` = Anteil der Nebelfarbe (durchsichtige Flächen nur so viel, wie sie verdecken).
fn gsl_fog(c: vec3f, p: vec3f, inscatter: f32) -> vec3f {
    let w = p + cam.position.xyz;
    let haze = distance_fog(vec3f(0.0), w);
    return distance_fog(c, w) - haze * (1.0 - inscatter);
}

// ---------------------------------------------------------------- Stufenanfang und -ende

fn gsl_begin(in: MeshOut, front: bool, mode: u32) {
    gsl_mat = in.material;
    gsl_mode = mode;
    gsl_kill = false;
    gsl_front = front;
    gsl_selected = in.color.a > 1.5;
    gsl_sun = 1.0;
    gsl_world = in.world_pos - cam.position.xyz;
    gsl_world_dx = dpdx(in.world_pos);
    gsl_world_dy = dpdy(in.world_pos);
}

// Nur im Hauptpass: der Schattenpass bindet die Shadow Map nicht.
fn gsl_begin_light(in: MeshOut, front: bool) {
    if in.tri_anchor.w != 0.0 {
        let n0 = normalize(in.normal);
        // Rückseiten: Versatz gegen Eigenschatten immer zur Sonne hin
        gsl_sun = sun_shadow(in.world_pos, select(n0, -n0, !front && dot(n0, cam.sun_dir.xyz) < 0.0));
    }
}

fn gsl_debug_values(n: vec3f, rough: f32, metal: f32, ao: f32) {
    gsl_dbg.n = n;
    gsl_dbg.rough = rough;
    gsl_dbg.metal = metal;
    gsl_dbg.ao = ao;
}

fn gsl_debug_extra(wetness: f32, porosity: f32, coat: f32, coat_rough: f32, height: f32, parallax: f32) {
    gsl_dbg.wetness = wetness;
    gsl_dbg.porosity = porosity;
    gsl_dbg.coat = vec2f(coat, 1.0 - coat_rough);
    gsl_dbg.parallax = vec2f(height, parallax);
}

// Läuft gerade die Ansicht „Custom 1“ bzw. „Custom 2“?
fn gsl_debug_custom(i: i32) -> bool {
    return debug_custom() == u32(i);
}

// Auswahl und Debug-Ansichten; deckende Pässe schreiben Alpha 1.
fn gsl_end(in: MeshOut, front: bool, mode: u32, color: vec4f) -> vec4f {
    let mat = materials[in.material];
    let tex_on = cam.material_options.y > 0.5;
    var c = color.rgb;
    var alpha = 1.0;
    if mode >= 2u {
        alpha = color.a;
    }
    if tint_selected(gsl_selected) {
        c += selection_glow(max(dot(gsl_s.n, gsl_s.v), 0.0));
    }
    if cam.debug.x < 0.0 {
        if mode >= 2u && alpha < 0.1 { discard; }
        return object_pixel(3u + (in.debug_id & 0x03ffffffu), select(0.0, in.clip.z, mode >= 2u));
    }
    if debug_view() == DBG_ALPHA_OVERDRAW {
        return debug_overdraw(mode >= 2u);
    }
    if debug_view() != 0u {
        let n0 = normalize(in.normal);
        let d = gsl_dbg;
        var lit_mat = mat;
        lit_mat.pbr = vec4f(1.0 - d.rough, saturate(d.metal), d.ao, mat.pbr.w);
        lit_mat.textures.z = 0u;
        lit_mat.shader.x = 0u;
        let gloss = vec4f(1.0 - d.rough, d.ao, saturate(d.metal), 0.0);
        var dbg_in = material_debug_in(lit_mat, gsl_s.albedo, gloss, d.n, select(-n0, n0, front), vec3f(0.5, 0.5, 1.0),
            in.world_pos, gsl_sun, tex_on, dpdx(in.uv), dpdy(in.uv), color.rgb / max(alpha, 0.01));
        dbg_in.indirect = gsl_ambient_diffuse(d.ao) + gsl_ambient_specular(d.ao);
        dbg_in.wetness = d.wetness;
        dbg_in.porosity = d.porosity;
        dbg_in.coat = d.coat;
        dbg_in.parallax = d.parallax;
        dbg_in.casts = debug_casts(in.debug_id);
        dbg_in.vertex_color = in.vertex_color;
        dbg_in.anchor = in.tri_anchor.xyz;
        dbg_in.pixel_world = max(length(dpdx(in.world_pos)), length(dpdy(in.world_pos)));
        dbg_in.alpha_mode = mode;
        dbg_in.id = (in.debug_id & 0x03ffffffu) * 7919u + in.material;
        dbg_in.lod = in.debug_id >> 26u;
        // Der Blend-Pass erwartet vormultipliziertes Alpha.
        c = debug_shade(debug_view(), dbg_in) * alpha;
        if tint_selected(gsl_selected) {
            c = mix(c, cam.selection.rgb / cam.env.y * alpha, 0.45);
        }
    }
    return vec4f(c, alpha);
}
