// Resolve individual samples without ever averaging distinct IDs. Prefer the
// frontmost covered sample on ties. The result is a packed id/reverse-Z buffer.
@group(0) @binding(0) var ids: texture_multisampled_2d<f32>;
@group(0) @binding(1) var depth: texture_depth_multisampled_2d;
@group(0) @binding(2) var<storage, read_write> pixels: array<vec2u>;

@compute @workgroup_size(8, 8)
fn resolve(@builtin(global_invocation_id) p: vec3u) {
    let size = textureDimensions(ids);
    if any(p.xy >= size) { return; }
    var colors: array<vec4f, 4>;
    let n = textureNumSamples(ids);
    for (var i = 0u; i < n; i++) {
        colors[i] = textureLoad(ids, p.xy, i32(i));
    }
    var best = 0u;
    var result = vec2u(0);
    for (var i = 0u; i < n; i++) {
        let c = colors[i];
        if c.x == 0.0 { continue; }
        var votes = 0u;
        for (var j = 0u; j < n; j++) {
            votes += u32(all(colors[j].xy == c.xy));
        }
        let fields = (bitcast<vec3u>(c.xyz) - vec3u(113u << 23u)) >> vec3u(13u);
        let bits = fields.x | (fields.y << 14u);
        let z = (fields.z << 2u) | (bits >> 26u);
        let d = select(textureLoad(depth, p.xy, i32(i)), exp2((1.0 - f32(z)) / 2048.0), z != 0u);
        if votes > best || (votes == best && d > bitcast<f32>(result.y)) {
            best = votes;
            result = vec2u(bits & 0x03ffffffu, bitcast<u32>(d));
        }
    }
    pixels[p.y * size.x + p.x] = result;
}
