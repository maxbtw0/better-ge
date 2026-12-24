
@fragment
fn fs_overdraw_terrain(in: TerrainOut, o: OverdrawIn) -> @location(0) vec4<f32> {
    return overdraw(o, in.chunk.x);
}
