// Engine-Teil der allgemeinen GSL-Übersetzung (render::gslc): was der GIANTS-Basisshader um die CodeInjections
// herum bereitstellt. Formeln der Beleuchtung nach data/shaders/baseShader.ogsfx (Maya-Vorschau des Basegames):
// GGX ohne 1/π, Schlick-Sichtbarkeit, Fresnel mit fresnelStrength, specularColor = 0,04 bzw. Grundfarbe (Metall).
// Klarlack als zweite GGX-Schicht mit F0 = 0,04 [Hypothese, der Engine-Code ist nicht veröffentlicht].
//
// GSL-Texturkoordinaten haben V nach oben (FLIP_TEXCOORD_Y, wie die .i3d.shapes); jeder Texturzugriff spiegelt V.

var<private> gsl_mat: u32;

struct GslAngles {
    L: vec3f,
    V: vec3f,
    R: vec3f,
    NdotL: f32,
    NdotH: f32,
    NdotV: f32,
    VdotH: f32,
    VdotL: f32,
};

struct GslSurf {
    n: vec3f,
    v: vec3f,
    // Diffuse-Anteil (Grundfarbe ohne Metallanteil) und spiegelnde Farbe
    diffuse: vec3f,
    spec: vec3f,
    rough: f32,
    fresnel: f32,
    diff_scale: f32,
    spec_scale: f32,
    coat: f32,
    coat_rough: f32,
    coat_n: vec3f,
};

struct GslVsResult {
    pos: vec3f,
    normal: vec3f,
    tangent: vec4f,
    uv: vec2f,
    color: vec4f,
};

fn gsl_time() -> f32 {
    return cam.sun_color.w;
}

fn gsl_flip(uv: vec2f) -> vec2f {
    return vec2f(uv.x, 1.0 - uv.y);
}

fn gsl_mat3(m: mat4x4f) -> mat3x3f {
    return mat3x3f(m[0].xyz, m[1].xyz, m[2].xyz);
}

// Texturkennung k: 0–3 = Diffuse, Normal, Gloss, Emissive des Materials, ab 4 = Custom-Maps (gsl_maps).
fn gsl_tex_id(k: u32) -> u32 {
    let m = materials[gsl_mat];
    if k < 4u {
        return m.textures[k];
    }
    let j = k - 4u;
    return m.gsl_maps[j / 4u][j % 4u];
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

fn gsl_angles(n: vec3f, v: vec3f, l: vec3f) -> GslAngles {
    var a: GslAngles;
    a.L = l;
    a.V = v;
    a.R = reflect(-v, n);
    a.NdotL = dot(n, l);
    a.NdotV = dot(n, v);
    a.VdotL = dot(v, l);
    let inv_h = inverseSqrt(max(2.0 * a.VdotL + 2.0, 1e-8));
    a.NdotH = saturate((a.NdotL + a.NdotV) * inv_h);
    a.VdotH = saturate(inv_h * a.VdotL + inv_h);
    a.NdotL = saturate(a.NdotL);
    a.NdotV = saturate(abs(a.NdotV) + 0.00001);
    return a;
}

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

fn gsl_specular(s: GslSurf, a: GslAngles) -> vec3f {
    return gsl_ggx(s.rough, a.NdotH) * gsl_vis(s.rough, a.NdotL, a.NdotV) * gsl_fresnel_spec(s.spec, a.VdotH, s.fresnel);
}

// Klarlack-Schicht für eine Lichtrichtung: (Dämpfung der Basisschicht, spiegelnder Anteil).
fn gsl_coat(s: GslSurf, l: vec3f) -> vec2f {
    if s.coat <= 0.0 {
        return vec2f(1.0, 0.0);
    }
    let a = gsl_angles(s.coat_n, s.v, l);
    let fc = gsl_fresnel_spec(vec3f(0.04), a.VdotH, 1.0).x * s.coat;
    return vec2f(1.0 - fc, gsl_ggx(s.coat_rough, a.NdotH) * gsl_vis(s.coat_rough, a.NdotL, a.NdotV) * fc * a.NdotL);
}

// Umgebungs-BRDF nach Lazarov 2013 (getEnvBRDF der Maya-Vorschau).
fn gsl_env_brdf(spec: vec3f, rough: f32, ndv: f32) -> vec3f {
    let c0 = vec4f(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4f(1.0, 0.0425, 1.04, -0.04);
    let r = rough * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * ndv)) * r.x + r.y;
    let ab = vec2f(-1.04, 1.04) * a004 + r.zw;
    return spec * ab.x + ab.y;
}

// Umgebungslicht (Himmel) mit spiegelnder Verdeckung (getSpecularOcclusion) und Klarlack.
fn gsl_ambient(s: GslSurf, ao: f32) -> vec3f {
    let ndv = saturate(abs(dot(s.n, s.v)) + 0.00001);
    let spec_occ = saturate(pow(ndv + ao + 0.000001, s.rough * s.rough) - 1.0 + ao);
    let r = reflect(-s.v, s.n);
    var c = s.diffuse * sky_ambient(s.n) * ao * s.diff_scale
        + sky_ambient(r) * gsl_env_brdf(s.spec, s.rough, ndv) * mix(1.6, 0.6, s.rough) * spec_occ * s.spec_scale;
    if s.coat > 0.0 {
        let cv = saturate(abs(dot(s.coat_n, s.v)) + 0.00001);
        let fc = gsl_fresnel_spec(vec3f(0.04), cv, 1.0).x * s.coat;
        c = c * (1.0 - fc) + sky_ambient(reflect(-s.v, s.coat_n)) * fc * mix(1.6, 0.6, s.coat_rough) * spec_occ;
    }
    return c * cam.material_options.w;
}

// Ergebnis des Pixel-Shaders eines Programms: Oberfläche nach allen Einfügepunkten (wie FS_MATERIAL des Basisshaders).
struct GslResult {
    diffuse: vec3f,
    alpha: f32,
    normal: vec3f,
    roughness: f32,
    metalness: f32,
    ao: f32,
    fresnel: f32,
    coat: f32,
    coat_rough: f32,
    coat_n: vec3f,
    emissive: vec3f,
    diff_scale: f32,
    spec_scale: f32,
    // Beleuchtung durch das Programm selbst (Einfügepunkte je Lichtquelle), sonst gsl_finish.
    lit: vec3f,
    custom_lit: bool,
};

fn gsl_surface(in: MeshOut, front: bool, r: GslResult) -> GslSurf {
    var albedo = r.diffuse;
    if tint_selected(in.color.a > 1.5) {
        albedo = mix(albedo, cam.selection.rgb, 0.65);
    }
    let metal = saturate(r.metalness);
    var s: GslSurf;
    s.n = r.normal;
    s.v = normalize(cam.position.xyz - in.world_pos);
    s.diffuse = albedo - albedo * metal;
    s.spec = vec3f(0.04 - 0.04 * metal) + albedo * metal;
    s.rough = clamp(r.roughness, 0.04, 1.0);
    s.fresnel = r.fresnel;
    s.diff_scale = r.diff_scale;
    s.spec_scale = r.spec_scale;
    s.coat = saturate(r.coat);
    s.coat_rough = clamp(r.coat_rough, 0.04, 1.0);
    s.coat_n = normalize(r.coat_n + vec3f(1e-9));
    return s;
}

fn gsl_sun_shadow(in: MeshOut, front: bool) -> f32 {
    if in.tri_anchor.w == 0.0 {
        return 1.0;
    }
    let n0 = normalize(in.normal);
    return sun_shadow(in.world_pos, select(-n0, n0, front));
}

// Lichtquelle ohne Einfügepunkte des Programms (getLighting der Maya-Vorschau, plus Klarlack).
fn gsl_light_default(s: GslSurf, l: vec3f, atten: f32, flags: vec2f) -> vec3f {
    let a = gsl_angles(s.n, s.v, l);
    let coat = gsl_coat(s, l);
    let base = s.diffuse * (vec3f(1.0) - s.spec) * (atten * a.NdotL * s.diff_scale * flags.x)
        + gsl_specular(s, a) * (atten * a.NdotL * s.spec_scale * flags.y);
    return base * coat.x + vec3f(coat.y * atten * flags.y);
}

// Gemeinsamer Abschluss aller Programme: Licht, Umgebung, Leuchten, Auswahl, Debug-Ansichten, Nebel.
fn gsl_finish(in: MeshOut, front: bool, mode: u32, r: GslResult) -> vec4f {
    let mat = materials[in.material];
    let tex_on = cam.material_options.y > 0.5;
    let n0 = normalize(in.normal);
    let selected = in.color.a > 1.5;
    let s = gsl_surface(in, front, r);
    let sh = gsl_sun_shadow(in, front);
    var c = r.lit;
    if !r.custom_lit {
        c = gsl_light_default(s, normalize(cam.sun_dir.xyz), sh, vec2f(1.0)) * cam.sun_color.rgb * cam.sun_dir.w;
        let count = local_light_count();
        for (var i = 0u; i < count; i = i + 1u) {
            let a = local_light(i, in.world_pos);
            if a.w <= 0.0 {
                continue;
            }
            let li = local_lights.lights[i];
            c += gsl_light_default(s, a.xyz, a.w, li.flags.xy) * li.color_drop.rgb;
        }
    }
    c += gsl_ambient(s, saturate(r.ao));
    c += r.emissive * s.diff_scale;
    if tint_selected(selected) {
        c += selection_glow(max(dot(s.n, s.v), 0.0));
    }
    if debug_view() != 0u {
        let metal = saturate(r.metalness);
        var lit_mat = mat;
        lit_mat.pbr = vec4f(1.0 - r.roughness, metal, r.ao, mat.pbr.w);
        lit_mat.textures.z = 0u;
        lit_mat.shader.x = 0u;
        let gloss = vec4f(1.0 - r.roughness, r.ao, metal, 0.0);
        var dbg_in = material_debug_in(lit_mat, r.diffuse, gloss, r.normal, select(-n0, n0, front), vec3f(0.5, 0.5, 1.0),
            in.world_pos, sh, tex_on, dpdx(in.uv), dpdy(in.uv));
        dbg_in.vertex_color = in.vertex_color;
        dbg_in.anchor = in.tri_anchor.xyz;
        dbg_in.pixel_world = max(length(dpdx(in.world_pos)), length(dpdy(in.world_pos)));
        dbg_in.alpha_mode = mode;
        dbg_in.id = (in.debug_id & 0x03ffffffu) * 7919u + in.material;
        dbg_in.lod = in.debug_id >> 26u;
        c = debug_shade(debug_view(), dbg_in);
        if tint_selected(selected) {
            c = mix(c, cam.selection.rgb, 0.45);
        }
    }
    c = distance_fog(c, in.world_pos);
    var alpha = 1.0;
    if mode >= 2u {
        alpha = r.alpha;
    }
    return vec4f(c, alpha);
}
