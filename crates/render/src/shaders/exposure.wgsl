// Belichtung wie in der Engine: Histogramm der logarithmischen Helligkeit, Mittelwert ohne die dunkelsten und hellsten
// Anteile, in die Grenzen der Karte geklemmt, langsam angeglichen. Belichtung = Zielhelligkeit / Mittelwert.

struct Params {
    key: f32,          // Zielhelligkeit
    lowest: f32,       // Grenzen der angepassten Helligkeit
    highest: f32,
    seconds: f32,      // seit dem letzten Bild, negativ = sofort übernehmen
};

struct State {
    exposure: f32,
    luminance: f32,
};

const BINS: u32 = 256u;
const LOG_MIN: f32 = -10.0;
const LOG_RANGE: f32 = 14.0;
// Anteile, zwischen denen gemittelt wird, und Geschwindigkeit bei zunehmender und abnehmender Helligkeit
override LOW: f32 = 0.1;
override HIGH: f32 = 0.9;
const SPEED_UP: f32 = 3.0;
const SPEED_DOWN: f32 = 1.0;

@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> histogram: array<atomic<u32>, BINS>;
@group(0) @binding(2) var<storage, read_write> state: State;
@group(0) @binding(3) var<uniform> params: Params;

var<workgroup> tile: array<atomic<u32>, BINS>;

@compute @workgroup_size(16, 16)
fn collect(@builtin(global_invocation_id) id: vec3u, @builtin(local_invocation_index) index: u32) {
    if (all(id.xy < textureDimensions(scene))) {
        // Überlagerungen dürfen negative Kanäle haben.
        let luminance = clamp(dot(textureLoad(scene, id.xy, 0).rgb, vec3f(0.2126, 0.7152, 0.0722)), 1e-6, 6e4);
        let at = clamp((log2(luminance) - LOG_MIN) / LOG_RANGE, 0.0, 1.0) * f32(BINS - 1u);
        let bin = u32(at);
        let upper = u32(fract(at) * 64.0);
        atomicAdd(&tile[bin], 64u - upper);
        atomicAdd(&tile[min(bin + 1u, BINS - 1u)], upper);
    }
    workgroupBarrier();
    let n = atomicLoad(&tile[index]);
    if (n != 0u) {
        atomicAdd(&histogram[index], n);
    }
}

@compute @workgroup_size(1)
fn adapt() {
    var sum = 0.0;
    for (var i = 0u; i < BINS; i++) {
        sum += f32(atomicLoad(&histogram[i])) / 64.0;
    }
    var skip = sum * LOW;
    var left = sum * HIGH;
    var total = 0.0;
    var weight = 0.0;
    for (var i = 0u; i < BINS; i++) {
        var n = f32(atomicLoad(&histogram[i])) / 64.0;
        let dark = min(n, skip);
        n -= dark;
        skip -= dark;
        left -= dark;
        n = min(n, left);
        left -= n;
        total += n * exp2(f32(i) / f32(BINS) * LOG_RANGE + LOG_MIN);
        weight += n;
    }
    let goal = clamp(total / max(weight, 1e-4), params.lowest, params.highest);
    var now = goal;
    if (params.seconds >= 0.0) {
        let speed = select(SPEED_DOWN, SPEED_UP, state.luminance < goal);
        now = goal + (state.luminance - goal) * exp2(-params.seconds * speed);
    }
    state.luminance = now;
    state.exposure = params.key / now;
}
