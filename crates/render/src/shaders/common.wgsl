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
    // x = Debug-Ansicht (render::DebugView, 0 = Standard), y = weiche Schatten (1 = PCF, 0 = ein Vergleich),
    // zw = Größe des Viewports in Pixeln
    debug: vec4f,
    // Umgebungsvorschau (render::day). Ohne sie: env = (0, 1, 0,5, 0), wind = (1, 0, 0, 0), sonst 0.
    env: vec4f,        // x = aktiv, y = Belichtungsfaktor, z = Jahreszeit der Shader (cShared3), w = Umgebungsbild der Uhrzeit
    wind: vec4f,       // xy = Windrichtung (XZ), zw = Grenzen der Wolkenbedeckung
    haze: vec4f,       // x = Nebel je Meter am Boden, y = Oberkante des Nebels, z = Anteil wolkenloser Himmel, w = Nacht
    sun_disc: vec4f,   // xyz = Richtung zur sichtbaren Sonne, w = Helligkeit
    moon_disc: vec4f,
    rain: vec4f,       // xyz = Geschwindigkeit (m/s), w = Menge
    rain_kind: vec4f,  // x = Flocken statt Striche, y = Turbulenz
};

fn env_on() -> bool {
    return cam.env.x > 0.5;
}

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

// Kaskade an `world_pos` (0–3), -1 = keine Schatten bzw. außerhalb der Schattendistanz.
fn shadow_cascade(world_pos: vec3<f32>) -> i32 {
    if (shadow.params.x < 0.5) {
        return -1;
    }
    let d = -(cam.view * vec4<f32>(world_pos, 1.0)).z;
    if (d >= shadow.params.z) {
        return -1;
    }
    return i32(d > shadow.splits.x) + i32(d > shadow.splits.y) + i32(d > shadow.splits.z);
}

// Anteil Sonnenlicht (0 = Schatten, 1 = voll) an `world_pos` mit geometrischer Normale `n`.
// Ohne Schleifen (FXC): Kaskade per Vergleich, 4 Vergleichs-Taps (je 2×2 bilinear = weiches PCF);
// weiche Schatten aus (cam.debug.y = 0): ein Vergleichs-Tap (harte Kante, nur 2×2-Hardwarefilter).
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
    let fade = smoothstep(shadow.params.y, shadow.params.z, d);
    if (cam.debug.y < 0.5) {
        return mix(textureSampleCompareLevel(shadow_map, shadow_cmp, uv, c, z), 1.0, fade);
    }
    let o = shadow.params.w * 0.75;
    let s = textureSampleCompareLevel(shadow_map, shadow_cmp, uv + vec2<f32>(-o, -o), c, z)
        + textureSampleCompareLevel(shadow_map, shadow_cmp, uv + vec2<f32>(o, -o), c, z)
        + textureSampleCompareLevel(shadow_map, shadow_cmp, uv + vec2<f32>(-o, o), c, z)
        + textureSampleCompareLevel(shadow_map, shadow_cmp, uv + vec2<f32>(o, o), c, z);
    return mix(s * 0.25, 1.0, fade);
}

// ---------------------------------------------------------------- Punkt- und Spotlichter (render::lights)

const MAX_LOCAL_LIGHTS: u32 = 64u;

struct LocalLight {
    pos_range: vec4<f32>,  // xyz Position, w Reichweite
    dir_cos: vec4<f32>,    // xyz Abstrahlrichtung, w cos(halber Kegelwinkel), -2 = Punktlicht
    color_drop: vec4<f32>, // rgb Farbe (linear), w dropOff
    flags: vec4<f32>,      // x diffus, y spiegelnd, z erste Schattenseite + 1
    right_profile: vec4f,  // lokale X-Achse, Profil + 1
    optics: vec4f,         // Streuintensität, Kegelcosinus, Bias, Schattenweite
};

struct LocalLights {
    count: vec4<u32>,
    lights: array<LocalLight, 64>,
    matrices: array<mat4x4f, 12>,
    profiles: array<array<vec4u, 64>, 8>,
};

@group(0) @binding(6) var<uniform> local_lights: LocalLights;
@group(0) @binding(9) var local_depth: texture_depth_2d_array;

// T15: Auf der Empfängerfläche filtern, damit ein schräg beleuchteter
// Boden bei breiten Schattenkanten nicht selbst zum Hindernis wird.
fn spot_filter(face: u32, p: vec3f, n: vec3f, bias: f32, radius: f32) -> f32 {
    let axis = select(vec3f(0,1,0), vec3f(1,0,0), abs(n.y) > 0.9);
    let tangent = normalize(cross(axis,n));
    let bitangent = cross(n,tangent);
    var sum = 0.0;
    var offset = vec2f(1,0);
    var weight = 0.0;
    for (var k = 0u; k < 32u; k++) {
        let t = (f32(k)+0.5)/32.0;
        let r = radius * sqrt(t);
        let w = 1.0 - t*t;
        weight += w;
        let sample_pos = p + (tangent*offset.x + bitangent*offset.y)*r;
        let q = local_lights.matrices[face] * vec4f(sample_pos,1.0);
        let uv = q.xy/max(q.w,0.001) * vec2f(0.5,-0.5) + 0.5;
        let depth = q.z/max(q.w,0.001) - bias/max(q.w,1.0);
        sum += w * textureSampleCompareLevel(local_depth,shadow_cmp,uv,face,depth);
        offset = mat2x2f(-0.73737,0.67549,-0.67549,-0.73737) * offset;
    }
    return sum / weight;
}

fn lamp_visibility(li: LocalLight, p: vec3f, delta: vec3f, n: vec3f) -> f32 {
    if (li.flags.z < 1.0 || length(delta) >= li.optics.w) { return 1.0; }
    var face = u32(li.flags.z) - 1u;
    if (li.dir_cos.w < -1.5) {
        let a = abs(delta);
        let axis = select(select(2u, 1u, a.y >= a.z), 0u, a.x >= max(a.y,a.z));
        face += axis*2u + u32(delta[axis] < 0.0);
    }
    let q = local_lights.matrices[face] * vec4f(p,1.0);
    if (q.w <= 0.0 || q.z < 0.0 || q.z > q.w || any(abs(q.xy) > vec2f(q.w))) { return 1.0; }
    let uv = q.xy/q.w * vec2f(0.5,-0.5) + 0.5;
    let z = q.z/q.w - li.optics.z / max(q.w,1.0);
    if (cam.debug.y < 0.5) { return textureSampleCompareLevel(local_depth,shadow_cmp,uv,face,z); }
    if (local_lights.count.w != 0u && dot(n,n) > 0.5) {
        let footprint = q.w * sqrt(max(0.0,1.0-li.dir_cos.w*li.dir_cos.w)) / max(li.dir_cos.w,0.01);
        return spot_filter(face,p,n,li.optics.z,min(0.45,0.024*footprint));
    }
    let o = vec2f(0.65,-0.65)/vec2f(textureDimensions(local_depth));
    return 0.25 * (textureSampleCompareLevel(local_depth,shadow_cmp,uv+o.xx,face,z)
                 + textureSampleCompareLevel(local_depth,shadow_cmp,uv+o.xy,face,z)
                 + textureSampleCompareLevel(local_depth,shadow_cmp,uv+o.yx,face,z)
                 + textureSampleCompareLevel(local_depth,shadow_cmp,uv+o.yy,face,z));
}

fn ies_sample(profile:u32, az:u32, v:u32) -> f32 {
    let k = (az%16u)*32u + min(v,31u);
    let packed = local_lights.profiles[profile][k/16u][(k/4u)%4u];
    return f32((packed >> ((k%4u)*8u)) & 255u)/255.0;
}

fn axial_sample(id: u32, i: u32) -> f32 {
    let k = min(i,255u);
    let pair = local_lights.profiles[id][32u+k/8u][(k/2u)%4u];
    return f32((pair >> ((k%2u)*16u)) & 65535u)/65535.0;
}

fn ies_intensity(li: LocalLight, ray: vec3f) -> f32 {
    if (li.right_profile.w < 1.0) { return 1.0; }
    let id = u32(li.right_profile.w)-1u;
    let up = cross(li.right_profile.xyz, li.dir_cos.xyz);
    // Das Vergleichsprofil wirkt in T15e annähernd rotationssymmetrisch.
    // Im erweiterten Modus bleiben alle horizontalen Winkel erhalten.
    let angle = acos(clamp(dot(ray,li.dir_cos.xyz),-1.0,1.0))/3.14159265;
    if (local_lights.count.w != 0u) {
        let x = angle * 255.0;
        let i = u32(x);
        return 2.0 * mix(axial_sample(id,i), axial_sample(id,i+1u),fract(x));
    }
    let az = 16.0 + atan2(dot(ray,up), dot(ray,li.right_profile.xyz)+1e-8)*(8.0/3.14159265);
    let polar = angle * 31.0;
    let a = u32(az);
    let v = u32(polar);
    return mix(mix(ies_sample(id,a,v),ies_sample(id,a,v+1u),fract(polar)),
               mix(ies_sample(id,a+1u,v),ies_sample(id,a+1u,v+1u),fract(polar)),fract(az));
}

fn local_light_count() -> u32 {
    return min(local_lights.count.x, MAX_LOCAL_LIGHTS);
}

// Richtung zum Licht (xyz) und Abschwächung (w) an `world_pos` [H]: weich auf 0 bei der Reichweite,
// Spots zusätzlich (cosθ − cos(Kegel/2)) / (1 − cos(Kegel/2)) hoch dropOff/4.
fn lamp(i: u32, world_pos: vec3<f32>, receive: bool, n: vec3f) -> vec4<f32> {
    let li = local_lights.lights[i];
    let d = li.pos_range.xyz - world_pos;
    let dist = length(d);
    let x = clamp(1.0 - (dist * dist) / max(li.pos_range.w * li.pos_range.w, 1e-6), 0.0, 1.0);
    var att = x * x;
    let l = d / max(dist, 1e-4);
    if (li.dir_cos.w > -1.5) {
        let cosine = dot(-l, li.dir_cos.xyz);
        if (local_lights.count.w != 0u) {
            att *= smoothstep(li.dir_cos.w, max(li.flags.w,li.dir_cos.w+1e-6), cosine);
        } else {
            let t = clamp((cosine - li.dir_cos.w) / max(1.0 - li.dir_cos.w, 1e-4), 0.0, 1.0);
            att *= pow(t, max(li.color_drop.w * 0.25, 0.01));
        }
    }
    if (att > 0.0) {
        att *= ies_intensity(li,-l);
        if (receive) { att *= lamp_visibility(li,world_pos,-d,n); }
    }
    return vec4<f32>(l, att);
}

fn local_light(i: u32, world_pos: vec3f) -> vec4f {
    return lamp(i,world_pos,true,vec3f(0));
}

// Näherung: Streuung nur auf dem Abschnitt des Sichtstrahls innerhalb der Lichtreichweite.
fn scattered_light(ray: vec3f, depth: f32) -> vec3f {
    var result = vec3f(0.0);
    if (local_lights.count.z == 0u) { return result; }
    for (var i = 0u; i < local_light_count(); i++) {
        let li = local_lights.lights[i];
        if (li.optics.x <= 0.0) { continue; }
        let delta = li.pos_range.xyz - cam.position.xyz;
        let t = dot(delta,ray);
        let rad = li.pos_range.w;
        let h = sqrt(max(0.0,rad*rad-dot(delta,delta)+t*t));
        let begin = max(t-h,0.0);
        let step_len = (min(depth,t+h)-begin)/12.0;
        if (step_len <= 0.0) { continue; }
        var sum = 0.0;
        for (var j=0u; j<12u; j++) {
            let p = cam.position.xyz + ray*(begin+(f32(j)+0.5)*step_len);
            let a = local_light(i,p);
            let cone = dot(-a.xyz,li.dir_cos.xyz);
            sum += a.w * smoothstep(li.optics.y,li.optics.y+0.08,cone);
        }
        result += li.color_drop.rgb * (0.023*sum*step_len*li.optics.x);
    }
    return result;
}

// Diffuse Bestrahlung aller Punkt-/Spotlichter (Lambert, für Terrain).
fn local_diffuse(world_pos: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    var c = vec3<f32>(0.0);
    let count = local_light_count();
    for (var i = 0u; i < count; i = i + 1u) {
        let a = lamp(i,world_pos,true,n);
        let li = local_lights.lights[i];
        c = c + li.color_drop.rgb * (a.w * max(dot(n, a.xyz), 0.0) * li.flags.x);
    }
    return c;
}

// Vorgefiltertes Umgebungsbild (render::environment): letzte Mip-Stufe = Streulicht, davor Spiegelungen.
@group(0) @binding(7) var env_map: texture_cube<f32>;
@group(0) @binding(8) var env_smp: sampler;

// Nachts dunkler: Das Standardbild zeigt immer den Tag, die Bilder der Umgebungsvorschau die richtige Uhrzeit.
fn env_day() -> f32 {
    if (env_on()) {
        return select(mix(0.015, 1.0, cam.sky.w), 1.0, cam.env.w > 0.5);
    }
    return mix(0.22, 1.0, cam.sky.w);
}

// Streulicht der Umgebung für eine Fläche mit Normale `n` (day_blend.wgsl legt es in die letzte Stufe).
fn sky_ambient(n: vec3<f32>) -> vec3<f32> {
    return textureSampleLevel(env_map, env_smp, n, f32(textureNumLevels(env_map)) - 1.0).rgb * env_day();
}

// Gespiegelte Umgebung in Richtung `r` (getEnvMapMipFromRoughness in baseShader.ogsfx).
fn env_reflection(r: vec3<f32>, rough: f32) -> vec3<f32> {
    let lod = f32(textureNumLevels(env_map)) - 2.0 + 1.2 * log2(max(rough, 1e-3));
    return textureSampleLevel(env_map, env_smp, r, max(lod, 0.0)).rgb * env_day();
}

// Umgebungs-BRDF nach Lazarov 2013 (getEnvBRDF in baseShader.ogsfx).
fn env_brdf(spec: vec3<f32>, rough: f32, ndv: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = rough * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * ndv)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return spec * ab.x + ab.y;
}

fn env_specular(spec: vec3<f32>, n: vec3<f32>, v: vec3<f32>, rough: f32) -> vec3<f32> {
    let ndv = clamp(abs(dot(n, v)) + 0.00001, 0.0, 1.0);
    return env_reflection(reflect(-v, n), rough) * env_brdf(spec, rough, ndv);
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

// Verdeckung der Spiegelung aus der Umgebungsverdeckung (getSpecularOcclusion in baseShader.ogsfx).
fn specular_occlusion(ndv: f32, ao: f32, rough: f32) -> f32 {
    return clamp(pow(ndv + ao + 0.000001, rough * rough) - 1.0 + ao, 0.0, 1.0);
}

// Himmel aus dem Umgebungsbild der Uhrzeit. Am Horizont steht dort eine Baumreihe (bis 18° hoch), deshalb wird der
// Himmel darüber nach unten gezogen. `lod` verwischt.
fn probe_sky(dir: vec3f, lod: f32) -> vec3f {
    let y = 0.33 + 0.67 * clamp(dir.y, 0.0, 1.0);
    let side = dir.xz / max(length(dir.xz), 1e-4) * sqrt(1.0 - y * y);
    return textureSampleLevel(env_map, env_smp, vec3f(side.x, y, side.y), lod).rgb;
}

// Prozeduraler Himmel ohne Sonnenscheibe, auch als Reflexionsfarbe für Wasser.
fn sky_radiance(dir: vec3<f32>) -> vec3<f32> {
    if (cam.env.w > 0.5) {
        // Nachts stärker verwischt: Der Mond im Bild steht zwischen zwei Uhrzeiten doppelt, eine Scheibe kommt dazu.
        return probe_sky(dir, 3.5 * cam.haze.w);
    }
    if (cam.view_pos.w == 0.0) {
        return sky_ambient(dir);
    }
    let altitude = clamp(abs(dir.y), 0.0, 1.0);
    let up = 1.029563 * altitude * inverseSqrt(altitude + 0.06);
    let zenith = mix(vec3<f32>(0.008, 0.015, 0.036), vec3<f32>(0.127, 0.333, 0.747), cam.sky.w);
    let nadir = mix(vec3<f32>(0.007, 0.009, 0.016), vec3<f32>(0.127, 0.147, 0.173), cam.sky.w);
    return mix(cam.sky.rgb, select(nadir, zenith, dir.y >= 0.0), up);
}

// Nebelmenge zwischen zwei Höhen auf der Strecke `d`. Unter Höhe 0 voll, darüber exponentiell abnehmend, über der
// Oberkante nichts. Die Abnahme steht nicht in der environment.xml: 1 % an der Oberkante angenommen [H].
fn fog_depth(from_y: f32, to_y: f32, d: f32) -> f32 {
    let top = max(cam.haze.y, 1.0);
    let k = 4.6 / top;
    let a = vec2f(min(from_y, to_y), max(from_y, to_y));
    let sums = (1.0 - exp(-k * clamp(a, vec2f(0.0), vec2f(top)))) / k + min(a, vec2f(0.0));
    let span = a.y - a.x;
    let mean = select(select(0.0, exp(-k * max(a.x, 0.0)), a.x < top), (sums.y - sums.x) / max(span, 1e-3), span > 0.5);
    return cam.haze.x * d * mean;
}

// Farbe des Nebels in Blickrichtung: verwischter Himmel über dem Horizont.
fn fog_color(ray: vec3f) -> vec3f {
    if (cam.env.w > 0.5) {
        return probe_sky(vec3f(ray.x, 0.0, ray.z), 4.0);
    }
    return cam.sky.rgb;
}

// Schneedecke auf Flächen, die nach oben zeigen (nur Umgebungsvorschau). [H]
fn snow_covered(albedo: vec3f, up: f32) -> vec3f {
    if (!env_on() || cam.weather.y <= 0.0) {
        return albedo;
    }
    return mix(albedo, vec3f(0.72, 0.76, 0.82), clamp(cam.weather.y, 0.0, 1.0) * smoothstep(0.45, 0.8, up));
}

fn distance_fog(color: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    // Debug-Ansichten ohne Nebel
    if (cam.debug.x > 0.5) {
        return color;
    }
    let d = distance(world_pos, cam.position.xyz);
    if (env_on()) {
        let ray = (world_pos - cam.position.xyz) / max(d, 0.001);
        let t = 1.0 - exp(-d * 0.0001 - fog_depth(cam.position.y, world_pos.y, d));
        return mix(color, fog_color(ray), t) + scattered_light(ray, d);
    }
    // T13: bodennaher Dunst ist tagsüber schwächer und wärmer als der Himmel.
    // Objektszenen ohne Himmel und Nacht behalten ihre Hintergrundfarbe.
    let day = select(0.0, cam.sky.w, cam.view_pos.w > 0.5);
    let haze = mix(cam.sky.rgb, vec3f(0.58, 0.50, 0.35), day);
    let f = 1.0 - exp(-d * mix(0.00035, 0.00010, day));
    return mix(color, haze, clamp(f, 0.0, 1.0)) + scattered_light((world_pos-cam.position.xyz)/max(d,0.001),d);
}


// ---------------------------------------------------------------- Debug-Ansichten (Ansicht → Debug, wie im GIANTS Editor)
// Werte = render::DebugView. Bei aktiver Debug-Ansicht verzichtet der Blit auf das ACES-Tonemapping und kodiert nur
// nach sRGB: Debug-Farben erscheinen damit unverfälscht (auf 0..1 begrenzt). Alles andere (Himmel, Gitter, Linien,
// Auswahl, Wasser) wendet ACES dann selbst an (post_tonemap), damit es aussieht wie sonst.

const DBG_ALBEDO: u32 = 1u;
const DBG_NORMALS: u32 = 2u;
const DBG_TANGENT_NORMALS: u32 = 3u;
const DBG_SMOOTHNESS: u32 = 4u;
const DBG_METALNESS: u32 = 5u;
const DBG_AO: u32 = 6u;
const DBG_VERTEX_COLOR: u32 = 7u;
const DBG_VERTEX_ALPHA: u32 = 8u;
const DBG_ALPHA_TEST_BLEND: u32 = 9u;
const DBG_DIFFUSE_LIGHTING: u32 = 10u;
const DBG_SPECULAR_LIGHTING: u32 = 11u;
const DBG_INDIRECT_LIGHTING: u32 = 12u;
const DBG_SHADOW_SPLITS: u32 = 13u;
const DBG_TRIANGLE_DENSITY: u32 = 14u;
const DBG_MIP_LEVELS: u32 = 15u;
const DBG_DRAW_CALLS: u32 = 16u;
const DBG_MESH_LOD: u32 = 17u;
const DBG_DEPTH: u32 = 18u;
const DBG_TERRAIN_SLOPES: u32 = 19u;
const DBG_BAKED_AO: u32 = 20u;
const DBG_SSAO: u32 = 21u;
const DBG_SPECULAR_OCCLUSION: u32 = 22u;
const DBG_WETNESS: u32 = 23u;
const DBG_POROSITY: u32 = 24u;
const DBG_COAT_INTENSITY: u32 = 25u;
const DBG_COAT_SMOOTHNESS: u32 = 26u;
const DBG_PARALLAX_HEIGHT: u32 = 27u;
const DBG_PARALLAX: u32 = 28u;
const DBG_CUSTOM_1: u32 = 29u;
const DBG_CUSTOM_2: u32 = 30u;
const DBG_LIGHT_GRID: u32 = 31u;
const DBG_SHADOW_CASTERS: u32 = 32u;
const DBG_SHADING_RATE: u32 = 33u;
const DBG_QUAD_OVERDRAW: u32 = 34u;
const DBG_ALPHA_OVERDRAW: u32 = 35u;
const DBG_ZPASS_OVERDRAW: u32 = 36u;
const DBG_MOTION_VECTORS: u32 = 37u;

// Shader-Schnipsel „Custom 1/2“ der Basegame-Shader: 1, 2 oder 0 (andere Ansicht).
fn debug_custom() -> u32 {
    let v = debug_view();
    return select(0u, v - DBG_CUSTOM_1 + 1u, v == DBG_CUSTOM_1 || v == DBG_CUSTOM_2);
}

// Überzeichnung (Alpha): deckende Flächen setzen den Zähler auf 1, durchsichtige zählen 1 dazu (vormultipliziertes
// Alpha 0 = Addition). Die Farbskala legt der Blit darüber.
fn debug_overdraw(blended: bool) -> vec4<f32> {
    return vec4<f32>(1.0, 1.0, 1.0, select(1.0, 0.0, blended));
}

fn debug_view() -> u32 {
    return u32(max(cam.debug.x, 0.0) + 0.5);
}

// Separate offscreen pass. Use only normal half-float bit patterns so the existing
// HDR pipelines preserve every bit. Alpha one replaces the ID even for blend draws.
// 0 = background, 1 = terrain, 2 = density foliage, 3+ = sorted mesh instance.
fn object_pixel(id: u32, transparent_z: f32) -> vec4f {
    // Opaque fragments use the native depth attachment. Water, decals and blends
    // do not write depth, so carry their reverse Z logarithmically in 16 bits.
    let z = select(0u, u32(clamp(1.0 - round(log2(max(transparent_z, 1e-12)) * 2048.0), 1.0, 65535.0)), transparent_z > 0.0);
    let bits = id | ((z & 3u) << 26u);
    // 4 exponent and 10 mantissa bits per channel, starting at 2^-14.
    let fields = vec3u(bits & 16383u, bits >> 14u, z >> 2u);
    return vec4f(bitcast<vec3f>((fields << vec3u(13u)) + vec3u(113u << 23u)), 1.0);
}

// Für alles außer Debug-Oberflächen: bei aktiver Debug-Ansicht das Tonemapping des Blits hier vorwegnehmen.
fn post_tonemap(c: vec3<f32>) -> vec3<f32> {
    if (cam.debug.x > 0.5) {
        return film(c);
    }
    return c;
}

// Datenwert (0..1), der nach der sRGB-Kodierung im Blit genau so am Bildschirm stehen soll (Normalen, Masken …).
fn dbg_raw(v: vec3<f32>) -> vec3<f32> {
    let x = clamp(v, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
}

// Verlauf grün (0) → gelb (0,5) → rot (1), Anzeigewerte.
fn dbg_ramp(t: f32) -> vec3<f32> {
    let x = clamp(t, 0.0, 1.0);
    return select(mix(vec3<f32>(1.0, 0.9, 0.1), vec3<f32>(0.95, 0.12, 0.08), x * 2.0 - 1.0),
        mix(vec3<f32>(0.10, 0.80, 0.15), vec3<f32>(1.0, 0.9, 0.1), x * 2.0), x < 0.5);
}

// Zufallsfarbe je Id (PCG-Hash), Anzeigewerte.
fn dbg_hash_color(id: u32) -> vec3<f32> {
    var h = id * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    h = (h >> 22u) ^ h;
    return vec3<f32>(f32(h & 255u), f32((h >> 8u) & 255u), f32((h >> 16u) & 255u)) / 255.0 * 0.8 + 0.2;
}

// Eingaben einer Debug-Ansicht (von Meshes, Impostoren, Foliage und Terrain gefüllt).
struct DebugIn {
    albedo: vec3<f32>,      // Grundfarbe (linear)
    normal: vec3<f32>,      // Weltnormale nach Normal Map
    geo_normal: vec3<f32>,  // geometrische Weltnormale (Hangneigung)
    normal_map: vec3<f32>,  // Rohwert der Normal Map (ohne: 0,5/0,5/1)
    pbr: vec3<f32>,         // Glätte, Metalligkeit, Verdeckung (wie in shade_lit)
    vertex_color: vec4<f32>,
    world_pos: vec3<f32>,
    anchor: vec3<f32>,      // Weltposition des Provoking Vertex des Dreiecks (Dreiecksdichte)
    pixel_world: f32,       // Weltgröße eines Bildpixels an dieser Stelle; 0 = Dreiecksdichte unbekannt
    shadow: f32,            // Sonnenlicht-Anteil (sun_shadow)
    irr: f32,               // diffuse Bestrahlung (N·L bzw. Regel der Shader-Familie)
    lit: vec3<f32>,         // fertig beleuchtete Farbe (linear, vor dem Tonemapping)
    spec: vec3<f32>,        // Spiegelung der Lichtquellen, linear
    indirect: vec3<f32>,    // Umgebungslicht samt Spiegelung, linear
    porosity: f32,          // < 0 = vom Shader nicht gesetzt (der GE zeigt dann die Rauheit)
    wetness: f32,
    coat: vec2<f32>,        // Klarlack: Intensität, Glätte
    parallax: vec2<f32>,    // Höhe, 1 = Parallax Mapping aktiv
    texel_level: f32,       // siehe debug_texel_level, < -100 = keine Textur
    alpha_mode: u32,        // 0 deckend, 1 Alpha-Test, 2/3 Alpha-Blending/Decal
    id: u32,                // Draw-/Instanz-Id (DrawCalls)
    lod: u32,               // LOD-Stufe + 1, 0 = keine LOD-Gruppe (= LOD0)
    casts: bool,            // castsShadows
    terrain: bool,
};

fn debug_in_default(world_pos: vec3<f32>, n: vec3<f32>, albedo: vec3<f32>) -> DebugIn {
    var d: DebugIn;
    d.albedo = albedo;
    d.normal = n;
    d.geo_normal = n;
    d.normal_map = vec3<f32>(0.5, 0.5, 1.0);
    d.pbr = vec3<f32>(0.0, 0.0, 1.0);
    d.vertex_color = vec4<f32>(1.0);
    d.world_pos = world_pos;
    d.anchor = world_pos;
    d.pixel_world = 0.0;
    d.shadow = 1.0;
    d.irr = max(dot(n, normalize(cam.sun_dir.xyz)), 0.0);
    d.lit = albedo;
    d.spec = vec3<f32>(0.0);
    d.indirect = vec3<f32>(0.0);
    d.porosity = -1.0;
    d.wetness = 0.0;
    d.coat = vec2<f32>(0.0, 0.5);
    d.parallax = vec2<f32>(0.0);
    d.texel_level = -1000.0;
    d.alpha_mode = 0u;
    d.id = 0u;
    d.lod = 0u;
    d.casts = true;
    d.terrain = false;
    return d;
}

// Texturauflösung am Bildschirm wie im GE: `numMips - LOD`, also unabhängig von der Texturgröße. 0 = passend,
// negativ = Textur zu stark vergrößert, positiv = zu stark verkleinert. Es zählt die feinere Achse. [V T23]
fn debug_texel_level(ddx: vec2<f32>, ddy: vec2<f32>) -> f32 {
    return 0.5 * log2(max(min(dot(ddx, ddx), dot(ddy, ddy)), 1e-20)) + 9.25;
}

// Zahl der Punkt- und Spotlichter, deren Reichweite `p` erfasst.
fn debug_light_count(p: vec3<f32>) -> f32 {
    var n = 0.0;
    let count = local_light_count();
    for (var i = 0u; i < count; i = i + 1u) {
        let li = local_lights.lights[i].pos_range;
        n += f32(distance(li.xyz, p) < li.w);
    }
    return n;
}

// Verlauf nach Dreiecksfläche in Pixeln: grün ab 88, gelb bei 26, rot gegen 0. [V T23, Messpunkte 0,7 bis 180]
fn debug_triangle_color(area: f32) -> vec3<f32> {
    return vec3<f32>(pow(clamp((88.0 - area) / 62.0, 0.0, 1.0), 1.35), clamp(area / 26.0, 0.0, 1.0), 0.0);
}

// Farbe der Debug-Ansicht `v` (linear; der Blit kodiert ohne Tonemapping nur nach sRGB). Farben und Skalen nach
// Messungen im GE 10.0.14, siehe docs/ge-tests.md (T23).
fn debug_shade(v: u32, d: DebugIn) -> vec3<f32> {
    let sun = cam.sun_color.rgb * cam.sun_dir.w;
    let magenta = vec3<f32>(1.0, 0.0, 1.0);
    var c = d.albedo;
    switch v {
        case 1u: { c = d.albedo; }
        case 2u: { c = dbg_raw(normalize(d.normal) * 0.5 + 0.5); }
        case 3u: { c = dbg_raw(d.normal_map); }
        case 4u: { c = dbg_raw(vec3<f32>(d.pbr.x)); }
        case 5u: { c = dbg_raw(vec3<f32>(d.pbr.y)); }
        // Die Verdeckung aus dem Tiefenbild (6, 21) rechnet der Blit dazu.
        case 6u, 20u: { c = dbg_raw(vec3<f32>(d.pbr.z)); }
        case 7u: { c = d.vertex_color.rgb; }
        case 8u: { c = vec3<f32>(d.vertex_color.a); }
        case 9u: { c = select(d.lit, magenta, d.alpha_mode >= 1u); }
        case 10u: { c = film(sun * d.irr * d.shadow + local_diffuse(d.world_pos, d.normal)); }
        case 11u: { c = film(d.spec); }
        case 12u: { c = film(d.indirect); }
        case 13u: {
            // Beleuchtetes Bild mal Stufenfarbe, dahinter ungefärbt. Der GE hat noch eine fünfte Stufe (Magenta).
            // [V T23: Rot, Gelb, Blau, Magenta; H: Grün, die Stufe lag zwischen den Messpunkten]
            var tint = array<vec3<f32>, 5>(vec3<f32>(1.0), vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 1.0, 0.0),
                vec3<f32>(0.0, 0.0, 1.0));
            c = d.lit * tint[clamp(shadow_cascade(d.world_pos), -1, 3) + 1];
        }
        case 14u: {
            // Nur ohne Baryzentrik-Unterstützung der GPU (sonst overdraw.wgsl): Abstand zum Provoking Vertex als
            // Näherung für die Dreiecksgröße.
            let px = distance(d.world_pos, d.anchor) / max(d.pixel_world, 1e-9);
            c = dbg_raw(debug_triangle_color(select(px * px * 0.5, 1000.0, d.pixel_world <= 0.0)));
        }
        case 15u: {
            var tint = vec4<f32>(1.0, 0.0, 0.0, 0.8);
            if (d.texel_level > 7.5) {
                tint = vec4<f32>(magenta, 0.8);
            } else if (d.texel_level > 0.0) {
                tint = vec4<f32>(0.0, 0.0, 1.0, 0.17 * min(d.texel_level, 4.0));
            } else if (d.texel_level > -100.0) {
                tint.a = 0.8 * min(-d.texel_level / 3.0, 1.0);
            }
            c = mix(d.lit, tint.rgb, tint.a);
        }
        case 16u: { c = dbg_raw(dbg_hash_color(d.id)) * d.pbr.z; }
        case 17u: {
            var level = array<vec3<f32>, 5>(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(1.0, 0.5, 0.0),
                vec3<f32>(1.0, 1.0, 0.0), magenta);
            c = mix(d.lit, level[min(max(d.lod, 1u) - 1u, 4u)], 0.5);
        }
        // Tiefe entlang der Blickrichtung, 100 m = weiß
        case 18u: { c = vec3<f32>(clamp(-(cam.view * vec4<f32>(d.world_pos, 1.0)).z / 100.0, 0.0, 1.0)); }
        case 19u: {
            // Der GE färbt nur das Terrain, alles andere bleibt beleuchtet. [V T3]
            // terrainShader.xml: 0° blau, 45° rot, dazu ein schwacher Verlauf je Höhenmeter
            let r = acos(clamp(normalize(d.geo_normal).y, -1.0, 1.0)) / 0.7853982;
            let slope = clamp(vec3<f32>(r, 0.0, 1.0 - r) + 0.05 * fract(d.world_pos.y), vec3<f32>(0.0), vec3<f32>(1.0));
            c = select(d.lit, slope, d.terrain);
        }
        case 21u: { c = vec3<f32>(1.0); }
        case 22u: {
            let ndv = clamp(abs(dot(d.normal, normalize(cam.position.xyz - d.world_pos))) + 0.00001, 0.0, 1.0);
            c = vec3<f32>(specular_occlusion(ndv, d.pbr.z, clamp(1.0 - d.pbr.x, 0.04, 1.0)));
        }
        case 23u: { c = vec3<f32>(d.wetness); }
        case 24u: { c = vec3<f32>(select(d.porosity, 1.0 - d.pbr.x, d.porosity < 0.0)); }
        // ab 0,5 (Schwelle zwischen 0,25 und 0,5 [H]) Cyan-Anteil, wohl „spiegelt im Bildraum“
        case 25u: { c = vec3<f32>(d.coat.x, vec2<f32>(select(0.0, 1.0, d.coat.x >= 0.5))); }
        case 26u: { c = vec3<f32>(d.coat.y); }
        case 27u: { c = vec3<f32>(d.parallax.x); }
        case 28u: { c = select(d.lit, magenta, d.parallax.y > 0.5); }
        case 31u: { c = vec3<f32>(min(debug_light_count(d.world_pos) / 10.0, 1.0), 0.0, 0.0); }
        case 32u: {
            let irradiance = sun * d.irr * d.shadow + local_diffuse(d.world_pos, d.normal) + sky_ambient(d.normal) * d.pbr.z * cam.material_options.w;
            // Metalle haben keine diffuse Farbe und zeigen nur die getönte Spiegelung. [V T14a]
            let reflected = d.indirect / max(d.albedo, vec3<f32>(0.05));
            let lit = mix(irradiance, reflected, d.pbr.y) + d.spec;
            c = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 1.0, 0.0), d.casts) * dot(lit, vec3<f32>(1.0 / 3.0));
        }
        // Zählansichten: siehe debug_overdraw und overdraw.wgsl
        case 34u, 35u, 36u: { c = vec3<f32>(1.0); }
        // Custom ohne eigenen Code im Shader, Shading Rate (immer 1×1) und Bewegungsvektoren (Standbild): beleuchtetes Bild
        case 29u, 30u, 33u, 37u: { c = d.lit; }
        default: {}
    }
    return clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
}
