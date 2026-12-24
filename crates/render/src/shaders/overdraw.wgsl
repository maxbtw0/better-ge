// Zusatzpässe der Debug-Ansichten Dreiecksdichte, Quad- und ZPass-Überzeichnung (render::renderer::debug_passes).
// Hängt hinter mesh.wgsl, foliage.wgsl bzw. terrain.wgsl; die normalen Pipelines bleiben davon unberührt.
// Die Platzhalter-Kommentare ersetzt shaders::overdraw() in lib.rs je nach Ansicht.

// 0 = Dreiecksdichte, 1 = Dreiecks-Kennung (der Blit zählt sie je 2×2 Pixel), 2 = Zähler (additiv)
const OVERDRAW_KIND: u32 = 0u; // OVERDRAW_KIND

struct OverdrawIn {
    // OVERDRAW_INPUT
    @builtin(front_facing) front: bool,
};

fn overdraw(o: OverdrawIn, draw_id: u32) -> vec4<f32> {
    var c = vec3<f32>(1.0);
    if (OVERDRAW_KIND == 0u) {
        var area = 1000.0;
        // OVERDRAW_AREA
        c = dbg_raw(debug_triangle_color(area));
    } else if (OVERDRAW_KIND == 1u) {
        var prim = 0u;
        // OVERDRAW_ID
        // Ganze Zahlen bis 2048 sind in Rgba16Float exakt; 0 bleibt dem Hintergrund.
        c = vec3<f32>(vec3<u32>(prim & 2047u, (prim >> 11u) & 2047u, (draw_id * 2654435761u) >> 21u) + 1u);
    }
    return vec4<f32>(c, 1.0);
}
