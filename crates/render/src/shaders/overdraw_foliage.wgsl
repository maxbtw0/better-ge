
@fragment
fn fs_overdraw_foliage(in: FoliageOut, o: OverdrawIn) -> @location(0) vec4<f32> {
    let mat = materials[in.material];
    let c = overdraw(o, in.material);
    if (!foliage_dither_keep(in.clip, in.fade.xy) || foliage_alpha(mat, in.uv, dpdx(in.uv), dpdy(in.uv)) < mat.params.x) {
        discard;
    }
    return c;
}

@fragment
fn fs_overdraw_foliage_billboard(in: FoliageOut, o: OverdrawIn) -> @location(0) vec4<f32> {
    let mat = materials[in.material];
    let ddx = dpdx(in.uv);
    let ddy = dpdy(in.uv);
    let c = overdraw(o, in.material);
    let a = mix(foliage_alpha(mat, in.uv + vec2<f32>(in.fade.z, 0.0), ddx, ddy), foliage_alpha(mat, in.uv + vec2<f32>(in.fade.w, 0.0), ddx, ddy), in.tile_w);
    if (!foliage_dither_keep(in.clip, in.fade.xy) || a < mat.params.x) {
        discard;
    }
    return c;
}
