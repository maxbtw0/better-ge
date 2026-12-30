// Mischt bis zu vier Umgebungsbilder (zwei Uhrzeiten × zwei Wolkenbilder) in eine Cube-Map, je Mip-Stufe ein Aufruf.
// Die Bilder des Spiels sind gegenüber der Welt gedreht: Bild-x = Welt-z (Süden), Bild-z = −Welt-x, dazu 5,3°.
// [V: Mondbahn in den Bildern von mapUS gegen die Drehachse der Sonne]

struct Blend {
    weights: vec4f,
};

@group(0) @binding(0) var<uniform> blend: Blend;
@group(0) @binding(1) var smp: sampler;
@group(0) @binding(2) var a: texture_cube<f32>;
@group(0) @binding(3) var b: texture_cube<f32>;
@group(0) @binding(4) var c: texture_cube<f32>;
@group(0) @binding(5) var d: texture_cube<f32>;
@group(1) @binding(0) var target_mip: texture_storage_2d_array<rgba16float, write>;

fn face_direction(face: u32, uv: vec2f) -> vec3f {
    switch face {
        case 0u: { return vec3f(1.0, -uv.y, -uv.x); }
        case 1u: { return vec3f(-1.0, -uv.y, uv.x); }
        case 2u: { return vec3f(uv.x, 1.0, uv.y); }
        case 3u: { return vec3f(uv.x, -1.0, -uv.y); }
        case 4u: { return vec3f(uv.x, -uv.y, 1.0); }
        default: { return vec3f(-uv.x, -uv.y, -1.0); }
    }
}

// Bilder der Uhrzeiten drehen (siehe oben), das Standardbild nicht.
override TURNED: bool = true;

fn source(w: vec3f, lod: f32) -> vec3f {
    let dir = select(w, vec3f(0.99573 * w.z - 0.0923 * w.x, w.y, -0.99573 * w.x - 0.0923 * w.z), TURNED);
    var sum = textureSampleLevel(a, smp, dir, lod).rgb * blend.weights.x;
    if (blend.weights.y > 0.0) { sum += textureSampleLevel(b, smp, dir, lod).rgb * blend.weights.y; }
    if (blend.weights.z > 0.0) { sum += textureSampleLevel(c, smp, dir, lod).rgb * blend.weights.z; }
    if (blend.weights.w > 0.0) { sum += textureSampleLevel(d, smp, dir, lod).rgb * blend.weights.w; }
    return sum;
}

// Streulicht für eine Fläche mit Normale `n`: Kugelfunktionen erster Ordnung wie in der Engine. Die letzte Stufe der
// Spieldateien taugt dafür nicht, sie ist nach oben zu dunkel und zu blau (docs/format/environment.md).
fn diffuse_light(n: vec3f, lod: f32) -> vec3f {
    let count = 2048u;
    var sum = vec3f(0.0);
    for (var i = 0u; i < count; i++) {
        let y = 1.0 - (2.0 * f32(i) + 1.0) / f32(count);
        let r = sqrt(1.0 - y * y);
        let turn = f32(i) * 2.39996323;
        let w = vec3f(r * cos(turn), y, r * sin(turn));
        sum += source(w, lod) * (1.0 + 2.0 * dot(n, w));
    }
    return max(sum / f32(count), vec3f(0.0));
}

@compute @workgroup_size(8, 8)
fn blend_probes(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(target_mip).x;
    if (id.x >= size || id.y >= size) {
        return;
    }
    let w = normalize(face_direction(id.z, (vec2f(id.xy) + 0.5) / f32(size) * 2.0 - 1.0));
    let full = f32(textureDimensions(a).x);
    var c: vec3f;
    if (size <= 8u) {
        c = diffuse_light(w, log2(full / 128.0));
    } else {
        c = source(w, log2(full / f32(size)));
    }
    textureStore(target_mip, id.xy, id.z, vec4f(c, 1.0));
}
