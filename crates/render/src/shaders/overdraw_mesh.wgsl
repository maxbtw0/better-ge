
@fragment
fn fs_overdraw(in: MeshOut, o: OverdrawIn) -> @location(0) vec4<f32> {
    return overdraw(o, in.debug_id * 31u + in.material);
}

@fragment
fn fs_overdraw_cutout(in: MeshOut, o: OverdrawIn) -> @location(0) vec4<f32> {
    let mat = materials[in.material];
    // shadow_alpha verdoppelt die Ableitungen für die gröbere Shadow Map
    let c = overdraw(o, in.debug_id * 31u + in.material);
    if (shadow_alpha(mat, in.uv, dpdx(in.uv) * 0.5, dpdy(in.uv) * 0.5) < mat.params.x) {
        discard;
    }
    return c;
}

@fragment
fn fs_overdraw_billboard(in: BillboardOut, o: OverdrawIn) -> @location(0) vec4<f32> {
    let mat = materials[in.material];
    let n_grid = max(mat.bb_center.w, 1.0);
    let ddx = dpdx(in.uv12.xy) / n_grid * 0.5;
    let ddy = dpdy(in.uv12.xy) / n_grid * 0.5;
    let c = overdraw(o, in.frames.w * 31u + in.material);
    let a = shadow_alpha(mat, bb_atlas_uv(in.uv12.xy, in.frames.x, n_grid), ddx, ddy) * in.uv3w.z
        + shadow_alpha(mat, bb_atlas_uv(in.uv12.zw, in.frames.y, n_grid), ddx, ddy) * in.uv3w.w
        + shadow_alpha(mat, bb_atlas_uv(in.uv3w.xy, in.frames.z, n_grid), ddx, ddy) * max(1.0 - in.uv3w.z - in.uv3w.w, 0.0);
    if (a < mat.params.x) {
        discard;
    }
    return c;
}
