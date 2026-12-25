// Himmel, Bodengitter und Achsen. Vor diesem Text steht common.wgsl.

struct SkyOut {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) ray: vec3<f32>,
    @location(1) sun_offset: vec2<f32>,
    @location(2) @interpolate(flat) sun_in_front: u32,
};

@vertex
fn vs_sky(@builtin(vertex_index) vertex: u32) -> SkyOut {
    let xy = vec2<f32>(f32((vertex << 1u) & 2u), f32(vertex & 2u));
    let clip = vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
    // Reverse-Z bei unendlicher Entfernung. Die Kamera verschiebt den Himmel nicht.
    let p = cam.inv_view_proj * clip;
    let sun = cam.view_proj * vec4<f32>(cam.sun_dir.xyz, 0.0);
    let projection_scale = vec2<f32>(
        length(vec3<f32>(cam.view_proj[0].x, cam.view_proj[1].x, cam.view_proj[2].x)),
        length(vec3<f32>(cam.view_proj[0].y, cam.view_proj[1].y, cam.view_proj[2].y)),
    );
    // Bildausschnitt und Seitenverhältnis dürfen die Sonnenscheibe nicht oval ziehen.
    let depth = max(sun.w, 0.4);
    let offset = (clip.xy - sun.xy / max(sun.w, 0.001)) / projection_scale * depth * sqrt(depth);
    return SkyOut(clip, p.xyz - cam.position.xyz * p.w, offset, u32(sun.w > 0.0));
}

fn cloud_hash(cell: vec2<i32>) -> f32 {
    // Nachbarzellen teilen dieselben Gitterwerte, auch wenn der Shader-Compiler Ausdrücke umordnet.
    let bits = bitcast<vec2<u32>>(cell);
    let seed = bits.x * 1597334677u ^ bits.y * 3812015801u;
    let h = (seed ^ (seed >> 16u)) * 2246822519u;
    let mixed = (h ^ (h >> 13u)) * 3266489917u;
    return f32((mixed ^ (mixed >> 16u)) >> 8u) * (1.0 / 16777216.0);
}

fn cloud_noise(position: vec2<f32>) -> f32 {
    let cell = vec2<i32>(floor(position));
    let f = fract(position);
    let w = f * f * (3.0 - 2.0 * f);
    let near = mix(cloud_hash(cell), cloud_hash(cell + vec2<i32>(1, 0)), w.x);
    let far = mix(cloud_hash(cell + vec2<i32>(0, 1)), cloud_hash(cell + vec2<i32>(1, 1)), w.x);
    return mix(near, far, w.y);
}

fn sky_cloud(ray: vec3<f32>, uv: vec2<f32>, footprint: f32) -> vec4<f32> {
    // Eine ortsfeste Wolkenschicht über dem Horizont. Nach unten bleibt der Hintergrund klar.
    if (ray.y <= 0.015) {
        return vec4<f32>(0.0);
    }
    let fade = smoothstep(0.015, 0.31, ray.y);
    let broad = cloud_noise(uv);
    let detail = mix(cloud_noise(uv * 2.17 + vec2<f32>(-9.2, 14.8)), 0.5, smoothstep(0.16, 0.48, footprint * 2.17));
    let fine = mix(cloud_noise(uv * 4.65 + vec2<f32>(21.7, 5.3)), 0.5, smoothstep(0.16, 0.48, footprint * 4.65));
    let mass = 0.59 * broad + 0.27 * detail + 0.14 * fine;
    let coverage = smoothstep(0.39, 0.75, mass) * fade;
    let sun_facing = dot(ray.xz, cam.sun_dir.xz);
    let light = smoothstep(0.42, 0.79, mass + 0.045 * sun_facing);
    let day = mix(vec3<f32>(0.52, 0.627, 0.747), vec3<f32>(1.213, 1.28, 1.36), light);
    let dusk = cam.sky.rgb * mix(0.60, 1.37, light);
    return vec4<f32>(mix(dusk, day, cam.sky.w), coverage);
}

// Leuchtende Scheibe mit weichem Rand (x) und Hof (y); `radius` in Rad.
fn disc(ray: vec3f, dir: vec3f, radius: f32) -> vec2f {
    let a = distance(ray, dir);
    let edge = max(fwidth(a), 0.0002);
    let halo = max(1.0 - a / (radius * 9.0), 0.0);
    return vec2f(1.0 - smoothstep(radius - edge, radius + edge, a), halo * halo * halo);
}

fn stars(ray: vec3f) -> f32 {
    // Gitter auf den Würfelflächen, damit die Sterne überall gleich dicht stehen
    let a = abs(ray);
    let face = select(select(2, 1, a.y >= a.z), 0, a.x >= max(a.y, a.z));
    let p = select(select(ray.xy / a.z, ray.xz / a.y, face == 1), ray.yz / a.x, face == 0) * 90.0;
    let cell = vec2<i32>(floor(p)) + vec2<i32>(face * 401, face * 977);
    let h = cloud_hash(cell);
    let center = 0.3 + 0.4 * vec2f(cloud_hash(cell + vec2<i32>(7919, 13)), cloud_hash(cell - vec2<i32>(3571, 29)));
    let size = max(0.07, 0.7 * length(fwidth(ray)) * 90.0);
    return step(0.965, h) * (1.0 - smoothstep(0.0, size, distance(fract(p), center))) * (0.3 + 20.0 * (h - 0.965));
}

// Himmel der Umgebungsvorschau: Umgebungsbild der Uhrzeit, davor Sterne, Mond, Sonne, Wolken und Höhennebel.
fn preview_sky(ray: vec3f, cloud_uv: vec2f, footprint: f32) -> vec3f {
    let up = smoothstep(-0.02, 0.03, ray.y);
    // Unter dem Horizont ohne Gelände: der verwischte Boden des Umgebungsbildes
    let ground = sky_ambient(vec3f(0.0, -1.0, 0.0));
    var c = mix(ground, sky_radiance(ray), smoothstep(-0.12, 0.0, ray.y));
    let sun = disc(ray, cam.sun_disc.xyz, 0.017);
    let moon = disc(ray, cam.moon_disc.xyz, 0.016);
    let low = smoothstep(0.0, 0.30, cam.sun_disc.y);
    let sun_color = mix(vec3f(1.0, 0.47, 0.16), vec3f(1.0, 0.94, 0.82), low) * min(cam.sun_disc.w, 1.5);
    var lights = sun_color * (12.0 * sun.x + 0.5 * sun.y) + vec3f(0.75, 0.86, 1.0) * cam.moon_disc.w * (0.55 * moon.x + 0.02 * moon.y);
    lights += vec3f(0.12) * stars(ray) * cam.haze.w * (1.0 - moon.x);
    var cover = 0.0;
    if (cam.haze.z > 0.0 && ray.y > 0.015) {
        // Der wolkenlose Teil des Umgebungsbildes bekommt Wolken nach den Grenzen der Voreinstellung. [H]
        let mass = 0.62 * cloud_noise(cloud_uv) + 0.26 * mix(cloud_noise(cloud_uv * 2.17 + vec2f(-9.2, 14.8)), 0.5, smoothstep(0.16, 0.48, footprint * 2.17))
            + 0.12 * mix(cloud_noise(cloud_uv * 4.65 + vec2f(21.7, 5.3)), 0.5, smoothstep(0.16, 0.48, footprint * 4.65));
        cover = smoothstep(cam.wind.z, max(cam.wind.w, cam.wind.z + 0.05), mass) * smoothstep(0.015, 0.31, ray.y) * cam.haze.z;
        c = mix(c, sky_ambient(vec3f(0.0, 1.0, 0.0)) * 1.3 + cam.sun_color.rgb * cam.sun_dir.w * mix(0.55, 0.3, cover), cover);
    }
    // Dichte Wolken aus dem Umgebungsbild verdecken die Scheiben ebenfalls.
    c += lights * up * (1.0 - cover) * cam.haze.z;
    if (cam.haze.x > 0.0) {
        let to_top = max(cam.haze.y - cam.position.y, 0.0) / max(ray.y, 0.002);
        let d = min(to_top, 20000.0);
        c = mix(c, fog_color(ray), 1.0 - exp(-fog_depth(cam.position.y, cam.position.y + max(ray.y, 0.0) * d, d)));
    }
    return c + scattered_light(ray, 10000.0);
}

@fragment
fn fs_sky(in: SkyOut) -> @location(0) vec4<f32> {
    let ray = normalize(in.ray);
    if (env_on()) {
        let cloud_uv = ray.xz * (2.05 / (max(ray.y, 0.0) + 0.27)) + vec2<f32>(17.4, -11.2);
        return vec4f(post_tonemap(preview_sky(ray, cloud_uv, length(fwidth(cloud_uv)))), 1.0);
    }
    let separation = distance(ray, cam.sun_dir.xyz);
    // 8 Grad Winkeldurchmesser mit einem glatten, an die Pixelgröße angepassten Rand.
    let radius = 0.06993;
    let disk_distance = length(in.sun_offset);
    let feather = max(1.25 * fwidth(disk_distance), 0.0001);
    let edge = 1.0 - smoothstep(radius - feather, radius + feather, disk_distance);
    let disk = edge * edge * smoothstep(-radius, radius, ray.y) * f32(in.sun_in_front);
    let glow = (1.0 - smoothstep(radius, 0.21, separation)) * smoothstep(-0.15, 0.0, cam.sun_dir.y);
    let warm = mix(vec3<f32>(1.0, 0.47, 0.16), vec3<f32>(1.0, 0.94, 0.82), smoothstep(0.0, 0.30, cam.sun_dir.y));
    let sun = warm * cam.sun_color.rgb * cam.sun_dir.w * (8.0 * disk + 0.42 * glow * glow * max(cam.sky.w, 0.2));
    let uv = ray.xz * (2.05 / (max(ray.y, 0.0) + 0.27)) + vec2<f32>(17.4, -11.2);
    let cloud = sky_cloud(ray, uv, length(fwidth(uv)));
    let atmosphere = mix(sky_radiance(ray), cloud.rgb, cloud.a);
    return vec4<f32>(post_tonemap(atmosphere + sun * (1.0 - 0.78 * cloud.a) + scattered_light(ray, 10000.0)), 1.0);
}

// ---------------------------------------------------------------- Bodengitter (prozedural, y = 0)

// Bildschirmfüllend: Jedes Pixel schneidet seinen Sehstrahl mit der Bodenebene. Ein großes Boden-Quad wäre hier
// falsch, denn die GPU zerschneidet es dicht an der Kamera und interpoliert die Teile zu ungenau (Sprünge im Gitter).

struct GridIn {
    @builtin(position) clip: vec4<f32>,
    @location(0) origin: vec3<f32>,
    @location(1) ray: vec3<f32>,
};

struct GridOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@vertex
fn vs_grid(@builtin(vertex_index) vertex: u32) -> GridIn {
    let xy = vec2<f32>(f32((vertex << 1u) & 2u), f32(vertex & 2u)) * 2.0 - 1.0;
    // Perspektive: alle Strahlen starten in der Kamera. Orthografisch: parallele Strahlen ab der Near-Ebene.
    let near = cam.inv_view_proj * vec4<f32>(xy, 1.0, 1.0);
    let orthographic = all(vec3<f32>(cam.view_proj[0].w, cam.view_proj[1].w, cam.view_proj[2].w) == vec3<f32>(0.0));
    let origin = select(cam.position.xyz, near.xyz / near.w, orthographic);
    let far = cam.inv_view_proj * vec4<f32>(xy, 0.0, 1.0);
    return GridIn(vec4<f32>(xy, 0.0, 1.0), origin, far.xyz - origin * far.w);
}

// Änderung des Bodentreffers `origin + ray * t` pro Pixel. Analytisch, weil Nachbarpixel über dem Horizont
// keinen Treffer haben.
fn grid_step(in: GridIn, t: f32, d_origin: vec3<f32>, d_ray: vec3<f32>) -> vec2<f32> {
    let d = d_origin + d_ray * t;
    return d.xz - in.ray.xz * (d.y / in.ray.y);
}

fn grid_line(coord: vec2<f32>, footprint: vec2<f32>, spacing: f32) -> f32 {
    let g = coord / spacing;
    let w = footprint / spacing;
    let d = abs(fract(g - 0.5) - 0.5) / max(w, vec2<f32>(1e-6));
    return 1.0 - min(min(d.x, d.y), 1.0);
}

@fragment
fn fs_grid(in: GridIn) -> GridOut {
    let dx_origin = dpdx(in.origin);
    let dy_origin = dpdy(in.origin);
    let dx_ray = dpdx(in.ray);
    let dy_ray = dpdy(in.ray);
    let t = -in.origin.y / in.ray.y;
    if (in.ray.y == 0.0 || t <= 0.0) {
        discard;
    }
    let xz = in.origin.xz + in.ray.xz * t;
    let world_pos = vec3<f32>(xz.x, 0.0, xz.y);
    let clip = cam.view_proj * vec4<f32>(world_pos, 1.0);
    let depth = clip.z / clip.w;
    if (depth < 0.0 || depth > 1.0) {
        discard;
    }
    let footprint = abs(grid_step(in, t, dx_origin, dx_ray)) + abs(grid_step(in, t, dy_origin, dy_ray));
    let dist = distance(world_pos, cam.position.xyz);
    let height = max(abs(cam.position.y), 1.0);

    // Drei Ebenen: 1 m, 10 m, 100 m. Feine Linien blenden mit Entfernung/Höhe aus.
    let fine_fade = clamp(1.0 - dist / (60.0 + height * 4.0), 0.0, 1.0);
    let mid_fade = clamp(1.0 - dist / (600.0 + height * 8.0), 0.0, 1.0);
    let far_fade = clamp(1.0 - dist / 3000.0, 0.0, 1.0);

    var a = grid_line(xz, footprint, 1.0) * 0.18 * fine_fade;
    a = max(a, grid_line(xz, footprint, 10.0) * 0.35 * mid_fade);
    a = max(a, grid_line(xz, footprint, 100.0) * 0.5 * far_fade);
    // Vor grauem Hintergrund (kein Himmel, helle Dunstfarbe) dunkle Linien.
    let grey = cam.view_pos.w == 0.0 && cam.sky.g > 0.2;
    var color = select(vec3<f32>(0.35, 0.36, 0.38), vec3<f32>(0.06, 0.06, 0.065), grey);

    // Weltachsen: X rot (z = 0), Z blau (x = 0).
    let w = footprint * 1.5;
    let on_x = 1.0 - clamp(abs(xz.y) / max(w.y, 1e-6), 0.0, 1.0);
    let on_z = 1.0 - clamp(abs(xz.x) / max(w.x, 1e-6), 0.0, 1.0);
    if (on_x > 0.0) {
        color = mix(color, vec3<f32>(0.85, 0.18, 0.18), on_x);
        a = max(a, on_x * 0.9 * far_fade);
    }
    if (on_z > 0.0) {
        color = mix(color, vec3<f32>(0.2, 0.35, 0.95), on_z);
        a = max(a, on_z * 0.9 * far_fade);
    }
    if (a <= 0.001) {
        discard;
    }
    return GridOut(vec4<f32>(post_tonemap(color / cam.env.y), a), depth);
}

// ---------------------------------------------------------------- Linien (Achsenkreuz am Ursprung)

struct LineIn {
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
};

struct LineOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_line(in: LineIn) -> LineOut {
    var out: LineOut;
    out.clip = cam.view_proj * vec4<f32>(in.position, 1.0);
    out.color = in.color;
    return out;
}

// Kollisionslinien liegen oft genau auf dem sichtbaren Mesh: 0,2 % näher an die Kamera (Reverse-Z: größer = näher)
@vertex
fn vs_line_near(in: LineIn) -> LineOut {
    var out: LineOut;
    out.clip = cam.view_proj * vec4<f32>(in.position, 1.0);
    out.color = in.color;
    out.clip.z = min(out.clip.z * 1.002, out.clip.w);
    return out;
}

@fragment
fn fs_line(in: LineOut) -> @location(0) vec4<f32> {
    return vec4<f32>(post_tonemap(in.color.rgb / cam.env.y), in.color.a);
}

// ---------------------------------------------------------------- Niederschlag der Umgebungsvorschau

// Vier Zylinder um die Kamera, deren Achse in Fallrichtung zeigt. Jeder zeichnet Striche (Regen) oder Flocken in ein
// Raster aus Zellen, die mit der Fallgeschwindigkeit wandern. Die Tiefe eines Zylinders lässt nahe Dinge davor stehen.
// Dächer halten den Regen hier nicht ab.
struct RainOut {
    @builtin(position) clip: vec4f,
    @location(0) ray: vec3f,
    @location(1) @interpolate(flat) layer: u32,
};

fn rain_radius(layer: u32) -> f32 {
    return 4.0 * exp2(f32(layer) * 1.1);
}

@vertex
fn vs_rain(@builtin(vertex_index) vertex: u32, @builtin(instance_index) layer: u32) -> RainOut {
    let xy = vec2f(f32((vertex << 1u) & 2u), f32(vertex & 2u)) * 2.0 - 1.0;
    let p = cam.inv_view_proj * vec4f(xy, 0.0, 1.0);
    // Reverse-Z mit unendlicher Ferne: Tiefe = Near / Abstand
    return RainOut(vec4f(xy, clamp(cam.position.w / rain_radius(layer), 0.0, 1.0), 1.0), p.xyz - cam.position.xyz * p.w, layer);
}

@fragment
fn fs_rain(in: RainOut) -> @location(0) vec4f {
    let speed = max(length(cam.rain.xyz), 0.1);
    let down = cam.rain.xyz / speed;
    let side = normalize(cross(down, select(vec3f(1.0, 0.0, 0.0), vec3f(0.0, 0.0, 1.0), abs(down.x) > 0.7)));
    let front = cross(down, side);
    let ray = normalize(in.ray);
    let pixel = length(fwidth(ray)) * 0.7; // Winkel eines Pixels
    let across = vec2f(dot(ray, side), dot(ray, front));
    let r = rain_radius(in.layer);
    let reach = max(length(across), 1e-3);
    let flakes = cam.rain_kind.x > 0.5;
    // Ganzzahlige Zahl von Spalten, damit das Muster rundum schließt
    let columns = round(6.28318 * r / select(0.16, 0.3, flakes));
    let height = select(1.6, 0.45, flakes);
    let time = cam.sun_color.w;
    let u = (atan2(across.y, across.x) / 6.28318 + 0.5) * columns;
    let column = i32(floor(u));
    let shift = cloud_hash(vec2<i32>(column, i32(in.layer) * 131 + 17));
    let v = (dot(ray, down) * r / reach + dot(cam.position.xyz, down) - time * speed) / height + shift * 37.0;
    let cell = vec2<i32>(column, i32(floor(v)) * 8 + i32(in.layer));
    let present = step(cloud_hash(cell), cam.rain.w * select(0.8, 0.45, flakes));
    var q = vec2f(fract(u), fract(v)) - vec2f(0.2 + 0.6 * cloud_hash(cell + vec2<i32>(311, 5)), 0.5);
    let px = pixel * columns * 0.16 / reach + 0.001;
    var a = 0.0;
    if (flakes) {
        q.x += 0.18 * sin(time * (1.0 + 2.0 * shift) + shift * 6.28) * min(cam.rain_kind.y * 3.0, 1.0);
        let size = 0.025 + 0.03 * cloud_hash(cell + vec2<i32>(7, 77));
        a = 0.85 * (1.0 - smoothstep(size * 0.4, size + px, length(q * vec2f(0.3 / height, 1.0))));
    } else {
        let half_length = clamp(speed / 60.0 / height * 2.5, 0.05, 0.45);
        a = 0.22 * (1.0 - smoothstep(0.0, 0.02 + px, abs(q.x))) * (1.0 - smoothstep(half_length * 0.5, half_length, abs(q.y)));
        // Unter Pixelbreite dünner statt breiter
        a *= min(0.05 / (0.02 + px), 1.0);
    }
    // Entlang der Fallrichtung laufen die Spalten zusammen.
    a *= present * smoothstep(0.25, 0.6, reach);
    if (a <= 0.003) {
        discard;
    }
    let light = sky_ambient(vec3f(0.0, 1.0, 0.0)) * 1.4 + cam.sun_color.rgb * cam.sun_dir.w * 0.25 + local_diffuse(cam.position.xyz + ray * r, vec3f(0.0, 1.0, 0.0)) * 0.3;
    return vec4f(post_tonemap(light), a);
}

// ---------------------------------------------------------------- Schattenfänger für Icons (render::icon)

struct CatcherIn {
    @builtin(position) clip: vec4<f32>,
    @location(0) origin: vec3<f32>,
    @location(1) ray: vec3<f32>,
    @location(2) @interpolate(flat) plane: vec2<f32>, // Bodenhöhe, Deckkraft
};

@vertex
fn vs_catcher(@builtin(vertex_index) vertex: u32, @location(0) plane: vec2<f32>) -> CatcherIn {
    let xy = vec2<f32>(f32((vertex << 1u) & 2u), f32(vertex & 2u)) * 2.0 - 1.0;
    let far = cam.inv_view_proj * vec4<f32>(xy, 0.0, 1.0);
    return CatcherIn(vec4<f32>(xy, 0.0, 1.0), cam.position.xyz, far.xyz - cam.position.xyz * far.w, plane);
}

// Der Boden selbst ist unsichtbar, nur der Schatten darauf dunkelt ab.
@fragment
fn fs_catcher(in: CatcherIn) -> GridOut {
    let t = (in.plane.x - in.origin.y) / in.ray.y;
    if (in.ray.y == 0.0 || t <= 0.0) {
        discard;
    }
    let world_pos = in.origin + in.ray * t;
    let clip = cam.view_proj * vec4<f32>(world_pos, 1.0);
    let depth = clip.z / clip.w;
    let a = in.plane.y * (1.0 - sun_shadow(world_pos, vec3<f32>(0.0, 1.0, 0.0)));
    if (depth < 0.0 || depth > 1.0 || a < 0.002) {
        discard;
    }
    return GridOut(vec4<f32>(0.0, 0.0, 0.0, a), depth);
}

// Was unter dem Boden liegt (Fundamente), verdeckt er wie im Spiel. Schreibt nur Tiefe.
@fragment
fn fs_ground_depth(in: CatcherIn) -> GridOut {
    let t = (in.plane.x - in.origin.y) / in.ray.y;
    if (in.ray.y == 0.0 || t <= 0.0 || in.origin.y <= in.plane.x) {
        discard;
    }
    let clip = cam.view_proj * vec4<f32>(in.origin + in.ray * t, 1.0);
    return GridOut(vec4<f32>(0.0), clamp(clip.z / clip.w, 0.0, 1.0));
}
