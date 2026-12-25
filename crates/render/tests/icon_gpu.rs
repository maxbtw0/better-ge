//! Icons an selbst erzeugter Geometrie: Alpha, Ränder, Schatten, Einpassen, und dass die Szene danach unverändert ist.
//! `cargo test -p render --test icon_gpu -- --ignored`

use render::glam::{Mat4, Vec2, Vec3};
use render::icon::{IconImage, IconView};
use render::{wgpu, GeometryBatch, IconTarget, LodRange, MeshId, MeshPart, SceneInstance, SceneRenderer};

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    scene: SceneRenderer,
    icon: IconTarget,
}

/// Würfel mit Kantenlänge 1, Mittelpunkt im Ursprung.
fn cube() -> GeometryBatch {
    let (mut p, mut n, mut idx) = (Vec::new(), Vec::new(), Vec::new());
    for axis in 0..3 {
        for sign in [-1.0f32, 1.0] {
            let normal = Vec3::AXES[axis] * sign;
            let u = Vec3::AXES[(axis + 1) % 3];
            let v = normal.cross(u);
            let base = p.len() as u32;
            for (a, b) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
                p.push((normal * 0.5 + u * a + v * b).to_array());
                n.push(normal.to_array());
            }
            idx.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
        }
    }
    let mut batch = GeometryBatch::default();
    batch.push_mesh(&p, Some(&n), None, None, &idx, &[MeshPart { first_index: 0, index_count: idx.len() as u32, base_vertex: 0 }]);
    batch
}

fn gpu() -> Gpu {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("wgpu-Adapter");
    let mut desc = wgpu::DeviceDescriptor::default();
    render::request_texture_features(adapter.features(), &adapter.limits(), &mut desc);
    let (device, queue) = pollster::block_on(adapter.request_device(&desc)).unwrap();
    let mut scene = SceneRenderer::new(&device, &queue, Default::default());
    scene.set_geometry(&device, &queue, &cube());
    // Roter Lack: daran sind dunkle Säume zu erkennen
    let red = render::MaterialDesc { color: [0.6, 0.05, 0.05, 1.0], ..Default::default() };
    scene.set_materials(&device, &queue, &[red]);
    let icon = IconTarget::new(&device, &scene);
    Gpu { device, queue, scene, icon }
}

impl Gpu {
    fn draw(&mut self, instances: &[SceneInstance], v: &IconView, size: u32) -> Option<IconImage> {
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let image = self.scene.render_icon(&self.device, &self.queue, &mut self.icon, instances, v, size);
        if let Some(e) = pollster::block_on(scope.pop()) {
            panic!("wgpu-Validierung: {e}");
        }
        image
    }
}

fn block(center: Vec3, size: Vec3) -> SceneInstance {
    let mut i = SceneInstance::new(MeshId(0), Mat4::from_translation(center) * Mat4::from_scale(size));
    i.casts_shadows = true;
    i.receive_shadows = true;
    i
}

/// Ränder `[links, oben, rechts, unten]` in Pixeln.
fn margins(i: &IconImage) -> [usize; 4] {
    let [x0, y0, x1, y1] = i.bounds().expect("leer");
    [x0, y0, i.size - x1, i.size - y1]
}

#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn icon_is_centered_with_the_wanted_margin() {
    let mut g = gpu();
    // weit weg vom Ursprung, nicht am Boden
    let long = block(Vec3::new(120.0, 31.0, -40.0), Vec3::new(2.0, 2.0, 6.0));
    let v = IconView { ground: Some(30.0), margin: 0.1, ..Default::default() };
    for shadow in [None, Some(0.2)] {
        let img = g.draw(&[long], &IconView { shadow, ..v }, 512).unwrap();
        assert_eq!(img.size, 512);
        let [l, t, r, b] = margins(&img);
        assert!(l.abs_diff(51) <= 2 && r.abs_diff(51) <= 2, "{shadow:?}: {l} {r}");
        assert!(b <= 1 && t > 51, "steht unten: {t} {b}");
        let img = g.draw(&[long], &IconView { shadow, center: true, ..v }, 512).unwrap();
        let [l, t, r, b] = margins(&img);
        assert!(l.abs_diff(r) <= 2 && t.abs_diff(b) <= 2, "{l} {t} {r} {b}");
    }
    let moved = g.draw(&[long], &IconView { shadow: None, offset: Vec2::new(0.05, 0.1), ..v }, 512).unwrap();
    let [l, _, r, b] = margins(&moved);
    assert!(l.abs_diff(77) <= 2 && r.abs_diff(26) <= 2 && b.abs_diff(51) <= 2, "{l} {r} {b}");
    // Hoch und schmal: Die Höhe bestimmt den Ausschnitt.
    let tower = block(Vec3::new(0.0, 10.0, 0.0), Vec3::new(1.0, 20.0, 1.0));
    let [_, t, _, b] = margins(&g.draw(&[tower], &IconView { shadow: None, margin: 0.1, ..Default::default() }, 512).unwrap());
    assert!(t.abs_diff(51) <= 2 && b <= 1, "{t} {b}");
}

#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn alpha_is_clean_and_the_shadow_is_translucent() {
    let mut g = gpu();
    let cube = block(Vec3::new(0.0, 1.0, 0.0), Vec3::splat(2.0));
    let v = IconView { shadow: Some(0.2), ..Default::default() };
    let big = g.draw(&[cube], &v, 2048).unwrap();
    let img = big.resize(512);
    let px = img.to_rgba8();
    let at = |x: usize, y: usize| <[u8; 4]>::try_from(&px[(y * 512 + x) * 4..][..4]).unwrap();
    let [x0, y0, x1, y1] = img.bounds().unwrap();
    assert_eq!(at(1, 1), [0; 4], "Ecke durchsichtig");
    let body = at((x0 + x1) / 2 + 20, (y0 + y1) / 2);
    assert!(body[3] == 255 && body[0] > 2 * body[1], "{body:?}");
    // Schatten: Schwarz mit der gewünschten Deckkraft
    let shadow = px.chunks_exact(4).filter(|p| p[3].abs_diff(51) <= 1 && p[..3].iter().all(|&c| c == 0)).count();
    assert!(shadow > 200, "{shadow} Schattenpixel");
    // Kanten des roten Würfels: teildurchsichtig, aber nirgends dunkler als seine dunkelste Fläche
    let solid = px.chunks_exact(4).filter(|p| p[3] == 255).map(|p| p[0]).min().unwrap();
    let top = (0..512).map(|x| at(x, y0 + 40)).filter(|p| (30..250).contains(&p[3])).collect::<Vec<_>>();
    assert!(!top.is_empty());
    for p in top {
        assert!(p[0] as i32 >= solid as i32 - 12, "dunkler Saum: {p:?} < {solid}");
    }
    let without = g.draw(&[cube], &IconView { shadow: None, ..v }, 512).unwrap();
    assert!(without.to_rgba8().chunks_exact(4).all(|p| p[3] == 0 || p[0] > p[1]), "kein Schatten");
}

#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn hidden_parts_neither_show_nor_count() {
    let mut g = gpu();
    let cube = block(Vec3::new(0.0, 1.0, 0.0), Vec3::splat(2.0));
    let v = IconView::default();
    let alone = g.draw(&[cube], &v, 512).unwrap();
    let huge = block(Vec3::new(30.0, 0.0, 9.0), Vec3::splat(40.0));
    let far_lod = LodRange { center: Vec3::ZERO, min: 50.0, max: 100.0 };
    for hidden in [
        SceneInstance { visible: false, ..huge },
        SceneInstance { hide_mesh: true, highlight_hidden: true, selected: true, ..huge },
        SceneInstance { shadow_only: true, ..huge },
        SceneInstance { lod: Some(far_lod), ..huge },
    ] {
        assert!(g.draw(&[hidden], &v, 512).is_none(), "nichts zu sehen");
        assert_eq!(g.draw(&[cube, hidden], &v, 512).unwrap(), alone);
    }
    // Sichtweite und Auswahl ändern das Icon nicht
    let near = SceneInstance { clip_distance: 0.5, selected: true, lod: Some(LodRange { min: 0.0, max: 0.1, ..far_lod }), ..cube };
    assert_eq!(g.draw(&[near], &v, 512).unwrap(), alone);
}

#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn automatic_height_puts_the_ground_under_the_lowest_point() {
    let mut g = gpu();
    // Würfel auf der Kante: Der tiefste Punkt liegt √2 unter der Mitte
    let mut tilted = block(Vec3::ZERO, Vec3::splat(2.0));
    tilted.model = Mat4::from_translation(Vec3::new(3.0, 7.0, 1.0)) * Mat4::from_rotation_z(45f32.to_radians()) * Mat4::from_scale(Vec3::splat(2.0));
    let v = IconView { ground: Some(7.0 - 2f32.sqrt()), ..Default::default() };
    let wanted = g.draw(&[tilted], &v, 512).unwrap();
    let auto = g.draw(&[tilted], &IconView { ground: None, ..v }, 512).unwrap();
    let diff = |other: &IconImage| wanted.pixels.iter().zip(&other.pixels).map(|(a, b)| (a[3] - b[3]).abs()).sum::<f32>() / wanted.pixels.len() as f32;
    let low = g.draw(&[tilted], &IconView { ground: Some(7.0 - 2f32.sqrt() - 0.05), ..v }, 512).unwrap();
    assert!(diff(&auto) < 0.002 && diff(&low) > 0.004, "{} {}", diff(&auto), diff(&low));
    assert!(margins(&auto).iter().zip(margins(&wanted)).all(|(a, b)| a.abs_diff(b) <= 1));
    // Ein fester Boden verdeckt, was unter ihm liegt; die automatische Höhe zeigt immer alles.
    let height = |i: &IconImage| i.bounds().map(|b| b[3] - b[1]).unwrap() as f32 / i.bounds().map(|b| b[2] - b[0]).unwrap() as f32;
    let flat = IconView { shadow: None, elevation: 0.02, ..v };
    let full = height(&g.draw(&[tilted], &IconView { ground: None, ..flat }, 512).unwrap());
    let half = height(&g.draw(&[tilted], &IconView { ground: Some(7.0), ..flat }, 512).unwrap());
    assert!((half / full - 0.5).abs() < 0.03, "{half} {full}");
    let wrong = g.draw(&[tilted], &IconView { ground: Some(4.0), ..v }, 512).unwrap();
    assert_ne!(margins(&wrong), margins(&wanted));
}

/// Das Bild der Szene ist vor und nach einem Icon gleich.
#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn the_scene_is_untouched() {
    let mut g = gpu();
    let scene = [block(Vec3::new(0.0, 1.0, 0.0), Vec3::splat(2.0)), block(Vec3::new(3.0, 0.5, 2.0), Vec3::ONE), block(Vec3::new(0.0, -0.05, 0.0), Vec3::new(20.0, 0.1, 20.0))];
    g.scene.set_scene_instances(&scene);
    let v = IconView::default();
    let mut target = render::RenderTarget::new(&g.device, [256, 256], g.scene.config().sample_count);
    let camera = render::CameraParams {
        view: Mat4::look_at_rh(Vec3::new(4.0, 5.0, 9.0), Vec3::ZERO, Vec3::Y),
        proj: render::perspective_reverse_z(1.0, 1.0, 0.1),
        position: Vec3::new(4.0, 5.0, 9.0),
    };
    let mut shot = |g: &mut Gpu| {
        g.scene.viewport_height = 256;
        g.scene.prepare(&g.device, &g.queue, &camera, 0.0);
        let mut e = g.device.create_command_encoder(&Default::default());
        g.scene.render_shadows(&mut e);
        g.scene.render(&g.device, &mut e, &mut target);
        let read = g.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 256 * 256 * 8, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        e.copy_texture_to_buffer(
            target.color_texture().as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &read, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(2048), rows_per_image: None } },
            target.color_texture().size(),
        );
        g.queue.submit([e.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = read.slice(..).get_mapped_range().to_vec();
        bytes
    };
    let before = shot(&mut g);
    let settings = g.scene.settings;
    g.draw(&scene[1..2], &v, 512).unwrap();
    assert_eq!(g.scene.settings, settings);
    assert!(before == shot(&mut g), "Bild der Szene hat sich geändert");
    // Änderungen an der Szene kommen danach noch an
    let mut moved = scene;
    moved[1].visible = false;
    assert!(g.scene.update_instances(&[1], &moved));
    assert!(before != shot(&mut g));
}

/// Einfarbiges Umgebungsbild als BC6H (Modus 11, beide Endpunkte gleich).
fn plain_probe(level: u128) -> render::assets::dds::CubeMap {
    let block = (0..6).fold(3u128, |b, k| b | level << (5 + 10 * k));
    let mips = (0..6).map(|m| {
        let n = (256usize >> m).div_ceil(4);
        block.to_le_bytes().repeat(n * n)
    });
    render::assets::dds::CubeMap { size: 256, faces: vec![mips.collect(); 6] }
}

/// Uhrzeit, Wetter, Nebel, Belichtung und Farbstimmung der Umgebungsvorschau ändern ein Icon nicht, und sie gelten danach weiter.
#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn the_environment_preview_does_not_change_icons() {
    let mut g = gpu();
    let scene = [block(Vec3::new(0.0, 1.0, 0.0), Vec3::splat(2.0))];
    g.scene.set_scene_instances(&scene);
    let v = IconView { shadow: Some(0.5), ..Default::default() };
    let plain = g.draw(&scene, &v, 256).unwrap();

    g.scene.add_day_probe(&g.device, &g.queue, 1, &plain_probe(420)).unwrap();
    g.scene.blend_day_probes(&g.device, &g.queue, &[(1, 1.0)]);
    let day = render::day::DayPreview {
        exposure: 6.0,
        grading: [[0.4, 1.6, 0.7, 1.0]; 12],
        season: 2.0,
        clear_sky: 0.0,
        fog: (0.05, 200.0),
        sun: (Vec3::NEG_Y, 0.0),
        rain: (Vec3::new(0.0, -9.0, 0.0), 1.0),
        ..Default::default()
    };
    g.scene.settings.day = Some(day);
    g.scene.settings.weather = [1.0, 1.0, 1.0, 0.0];
    g.scene.settings.sun_color = Vec3::new(0.1, 0.1, 0.4);
    let settings = g.scene.settings;
    let shown = g.draw(&scene, &v, 256).unwrap();
    assert!(plain.pixels == shown.pixels, "Umgebungsvorschau färbt das Icon");
    assert_eq!(g.scene.settings, settings);
}
