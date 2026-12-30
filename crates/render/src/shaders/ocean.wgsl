// Ocean-Materialien liegen vor der durch Farbe und Reverse-Z-Tiefe beschriebenen opaken Szene.
@group(2) @binding(0) var water_color: texture_2d<f32>;

struct OceanOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) local_xz: vec2<f32>,
    @location(5) @interpolate(flat) material: u32,
    @location(6) @interpolate(flat) receive: u32,
    @location(7) @interpolate(flat) selected: u32,
    @location(8) @interpolate(flat) instance: u32,
};

@vertex
fn vs_ocean(in: MeshIn) -> OceanOut {
    let inst = instances[visible[in.instance]];
    let world = inst.model * vec4<f32>(in.position, 1.0);
    var out: OceanOut;
    out.instance = visible[in.instance];
    out.clip = cam.view_proj * world;
    out.world = world.xyz;
    out.normal = (inst.model * vec4<f32>(in.normal, 0.0)).xyz;
    out.tangent = vec4<f32>((inst.model * vec4<f32>(in.tangent.xyz, 0.0)).xyz, in.tangent.w);
    out.uv = in.uv;
    out.local_xz = in.position.xz;
    out.material = inst.params.x;
    out.receive = inst.params.z;
    out.selected = u32(inst.color.a > 1.5);
    return out;
}

fn water_depth_at(uv: vec2<f32>) -> f32 {
    let size = vec2<i32>(textureDimensions(water_depth));
    let pixel = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - 1);
    return textureLoad(water_depth, pixel, 0);
}

fn water_scene_color(uv: vec2<f32>) -> vec3<f32> {
    let inset = 0.5 / vec2<f32>(textureDimensions(water_color));
    return textureSampleLevel(water_color, tex_sampler, clamp(uv, inset, 1.0 - inset), 0.0).rgb;
}

fn water_scene_point(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let p = cam.inv_view_proj * vec4<f32>(2.0 * uv.x - 1.0, 1.0 - 2.0 * uv.y, depth, 1.0);
    return p.xyz / p.w;
}

// Reconstruct view-space depth for finite perspective and orthographic cameras.
fn water_thickness(uv: vec2<f32>, depth: f32, surface: vec3<f32>) -> f32 {
    if (depth <= 0.0) { return 100.0; }
    let delta = water_scene_point(uv, depth) - surface;
    return clamp(-(cam.view * vec4<f32>(delta, 0.0)).z, 0.0, 100.0);
}

fn ocean_normal(in: OceanOut, mat: Material, base: vec3<f32>) -> vec3<f32> {
    let uv_dx = dpdx(in.uv);
    let uv_dy = dpdy(in.uv);
    let local_dx = dpdx(in.local_xz);
    let local_dy = dpdy(in.local_xz);
    if (cam.material_options.y <= 0.5 || cam.material_options.z <= 0.5 || mat.textures.y == 0u) {
        return base;
    }
    let time = cam.sun_color.w;
    var slope: vec2<f32>;
    if (mat.water_options.x != 0u) {
        let flow = sample_tex(mat.water_options.x, in.uv, uv_dx, uv_dy).rg * 2.0 - 1.0;
        let uv_scale = 10.0 * mat.water_flow.xy;
        let uv = in.uv * uv_scale;
        let phase = fract(time * mat.water_flow.z);
        let other_phase = fract(phase + 0.5);
        let shift = flow * mat.water_flow.w;
        let a = sample_tex(mat.textures.y, uv - shift * phase, uv_dx * uv_scale, uv_dy * uv_scale).xy;
        let b = sample_tex(mat.textures.y, uv - shift * other_phase + vec2<f32>(0.31, 0.47), uv_dx * uv_scale, uv_dy * uv_scale).xy;
        slope = (mix(a, b, abs(2.0 * phase - 1.0)) - 0.5) * 3.0;
    } else {
        let scale = mat.water_bump.z;
        let uv = in.local_xz * scale;
        let dx = local_dx * scale;
        let dy = local_dy * scale;
        let shift = time * mat.water_bump.xy * scale;
        let a = sample_tex(mat.textures.y, uv + vec2<f32>(shift.x, 0.0), dx, dy).xy;
        let b = sample_tex(mat.textures.y, uv * 2.0 + vec2<f32>(shift.x * 4.0, 0.0), dx * 2.0, dy * 2.0).xy;
        let c = sample_tex(mat.textures.y, uv * 4.0 - shift, dx * 4.0, dy * 4.0).xy;
        slope = (a + b + c) * 2.0 - 3.0;
    }
    let wind = max(mat.water_surface.y, mat.water_surface.x);
    let normal_xy = slope * wind * vec2<f32>(1.0, cam.material_options.x);
    let axis = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(base.x) > 0.9);
    let t0 = select(axis, in.tangent.xyz, abs(in.tangent.w) > 0.5);
    let t = normalize(t0 - base * dot(base, t0));
    let b = cross(base, t) * select(-1.0, in.tangent.w, abs(in.tangent.w) > 0.5);
    return normalize(base + t * normal_xy.x + b * normal_xy.y);
}

// Prüft einen Punkt des reflektierten Strahls. Nur Treffer oberhalb der Wasserfläche zählen.
fn ocean_reflection_hit(ray: vec3<f32>, surface: vec3<f32>, normal: vec3<f32>, tolerance: f32) -> vec3<f32> {
    let clip = cam.view_proj * vec4<f32>(ray, 1.0);
    if (clip.w <= 0.0) {
        return vec3<f32>(0.0);
    }
    let uv = clip.xy / clip.w * vec2<f32>(0.5, -0.5) + 0.5;
    if (any(uv <= vec2<f32>(0.001)) || any(uv >= vec2<f32>(0.999))) {
        return vec3<f32>(0.0);
    }
    let depth = water_depth_at(uv);
    if (depth <= clip.z / clip.w || depth <= 0.0) {
        return vec3<f32>(0.0);
    }
    let hit = water_scene_point(uv, depth);
    if (dot(hit - surface, normal) < 0.05 || distance(hit, ray) > tolerance) {
        return vec3<f32>(0.0);
    }
    let edge = min(uv, 1.0 - uv);
    return vec3<f32>(uv, smoothstep(0.0, 0.08, min(edge.x, edge.y)));
}

fn ocean_reflection(in: OceanOut, mat: Material, base: vec3<f32>, normal: vec3<f32>, view: vec3<f32>, weight: f32) -> vec3<f32> {
    let ray = reflect(-view, normal);
    // Himmelsreflexion als Fallback für Bildränder und Geometrie außerhalb des Bildes.
    let sky = sky_radiance(ray);
    var color = sky;
    let ssr_weight = smoothstep(0.04, 0.10, weight);
    if (ssr_weight > 0.0 && mat.water_options.z != 0u && dot(ray, base) > 0.0) {
        var hit = ocean_reflection_hit(in.world + 0.8 * ray, in.world, base, 0.75);
        if (hit.z == 0.0) { hit = ocean_reflection_hit(in.world + 3.5 * ray, in.world, base, 2.5); }
        if (hit.z == 0.0) { hit = ocean_reflection_hit(in.world + 12.0 * ray, in.world, base, 6.0); }
        if (hit.z == 0.0 && weight >= 0.15) { hit = ocean_reflection_hit(in.world + 30.0 * ray, in.world, base, 14.0); }
        if (hit.z > 0.0) {
            let roughness = clamp(bitcast<f32>(mat.water_options.w), 0.0, 0.15);
            var reflected = water_scene_color(hit.xy);
            if (roughness > 0.001) {
                let offset = vec2<f32>(1.0, -1.0) * (0.04 * roughness);
                reflected = 0.5 * reflected + 0.25 * (water_scene_color(hit.xy - offset) + water_scene_color(hit.xy + offset));
            }
            color = mix(sky, reflected, hit.z * ssr_weight);
        }
    }
    let sun = max(dot(ray, cam.sun_dir.xyz), 0.0);
    if (sun > 0.90) {
        var sun_factor = 1.0;
        if (in.receive != 0u) {
            sun_factor = sun_shadow(in.world, base);
        }
        color += cam.sun_color.rgb * cam.sun_dir.w * (2.0 * pow(sun, 190.0) * sun_factor);
    }
    return color;
}

@fragment
fn fs_ocean(in: OceanOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if cam.debug.x < 0.0 { return object_pixel(3u + in.instance, in.clip.z); }
    let mat = materials[in.material];
    let base = normalize(in.normal) * select(-1.0, 1.0, front);
    let normal = ocean_normal(in, mat, base);
    let view = normalize(cam.position.xyz - in.world);
    let screen = in.clip.xy / vec2<f32>(textureDimensions(water_depth));
    let scene_depth = water_depth_at(screen);
    let distance_in_water = water_thickness(screen, scene_depth, in.world);
    let normal_delta = (cam.view * vec4<f32>(normal - base, 0.0)).xy;
    let original = water_scene_color(screen);
    var floor_color = original;
    var depth = distance_in_water;
    let offset = vec2<f32>(normal_delta.x, -normal_delta.y) * mat.water_bump.w * min(distance_in_water, 1.0);
    if (scene_depth > 0.0 && dot(offset, offset) > 1e-9) {
        let distorted = clamp(screen + offset, vec2<f32>(0.0), vec2<f32>(1.0));
        let distorted_depth = water_depth_at(distorted);
        // Keine vor der Wasserfläche liegenden Uferpixel in die Brechung ziehen.
        if (distorted_depth > 0.0 && dot(water_scene_point(distorted, distorted_depth) - in.world, base) < 0.0) {
            floor_color = water_scene_color(distorted);
            depth = water_thickness(distorted, distorted_depth, in.world);
        }
    }
    let fog = clamp(mat.water_fog_color.rgb * mat.water_fog_color.w, vec3<f32>(0.01), vec3<f32>(1.0));
    let beta = 0.0703125 / fog;
    let optical_depth = depth * max(mat.water_fog_depth.z, 0.0) / max(mat.water_fog_depth.x, 0.01);
    let transmission = exp(-beta * optical_depth);
    var scattering = fog * mat.water_fog_depth.w * (1.0 - transmission);
    if (env_on()) {
        // Die Wasserfarbe ist für volles Tageslicht (Beleuchtung 1) angegeben.
        scattering *= sky_ambient(vec3f(0.0, 1.0, 0.0)) + cam.sun_color.rgb * cam.sun_dir.w * max(cam.sun_dir.y, 0.0);
    }
    let underwater = mix(floor_color, floor_color * transmission + scattering, clamp(depth * mat.water_fog_depth.y, 0.0, 1.0));
    let fresnel = 0.0204 + 0.9796 * pow(1.0 - clamp(dot(view, normal), 0.0, 1.0), 5.0);
    let shore = clamp(distance_in_water * mat.water_surface.z, 0.0, 1.0);
    let weight = fresnel * select(shore, 0.75, mat.water_options.y != 0u);
    var effect = underwater;
    if (weight > 0.001) {
        let reflection = ocean_reflection(in, mat, base, normal, view, weight);
        effect = mix(underwater, reflection, weight);
    }
    var color = mix(original, effect, clamp(mat.water_surface.w, 0.0, 1.0));
    if (in.selected != 0u && cam.selection.w > 0.5) {
        color = mix(color, cam.selection.rgb / cam.env.y, 0.4);
    }
    return vec4<f32>(color, 1.0);
}
