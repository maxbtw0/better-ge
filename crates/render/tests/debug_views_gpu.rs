//! GPU-Test der Ansicht-Einstellungen (Debug-Ansichten, Pixel-Lupe, Terrain-Drahtgitter, Auswahl/Decals/Schatten):
//! alle Pipelines/Bindings ohne wgpu-Validierungsfehler, Debug-Farben kommen unverfälscht im Zielbild an.
//! `cargo test -p render --test debug_views_gpu -- --ignored`

use render::glam::{Mat4, Vec3};
use render::target::RenderTarget;
use render::{wgpu, Blitter, DebugView, Magnifier, RenderSettings, SceneRenderer};

const SIZE: u32 = 64;

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

fn gpu() -> Gpu {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("wgpu-Adapter");
    eprintln!("Adapter: {:?}", adapter.get_info());
    let mut desc = wgpu::DeviceDescriptor::default();
    desc.required_features |= adapter.features() & wgpu::Features::POLYGON_MODE_LINE;
    render::request_texture_features(adapter.features(), &adapter.limits(), &mut desc);
    let (device, queue) = pollster::block_on(adapter.request_device(&desc)).unwrap();
    Gpu { device, queue }
}

/// Zeichnet ein Bild und blittet es in ein Rgba8Unorm-Ziel (wie die App: Blitter ohne MSAA); liefert RGBA8-Pixel.
fn frame(g: &Gpu, r: &mut SceneRenderer, target: &mut RenderTarget, blitter: &Blitter, settings: RenderSettings) -> Vec<u8> {
    frame_at(g, r, target, blitter, settings, 1.0)
}

fn frame_at(g: &Gpu, r: &mut SceneRenderer, target: &mut RenderTarget, blitter: &Blitter, settings: RenderSettings, time: f32) -> Vec<u8> {
    let camera = render::CameraParams {
        view: Mat4::look_at_rh(Vec3::new(0.0, 3.0, 10.0), Vec3::new(0.0, 3.0, 0.0), Vec3::Y),
        proj: render::perspective_reverse_z(60f32.to_radians(), 1.0, 0.1),
        position: Vec3::new(0.0, 3.0, 10.0),
    };
    frame_from(g, r, target, blitter, settings, time, &camera, [SIZE, SIZE])
}

/// Wie [`frame_at`] mit eigener Kamera und Bildgröße (Breite: Vielfaches von 64).
#[allow(clippy::too_many_arguments)]
fn frame_from(g: &Gpu, r: &mut SceneRenderer, target: &mut RenderTarget, blitter: &Blitter, settings: RenderSettings, time: f32, camera: &render::CameraParams, [width, height]: [u32; 2]) -> Vec<u8> {
    let (device, queue) = (&g.device, &g.queue);
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    r.settings = settings;
    r.prepare(device, queue, camera, time);
    let mut encoder = device.create_command_encoder(&Default::default());
    r.render_shadows(&mut encoder);
    r.render(device, &mut encoder, target);
    let out = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("blit out"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = out.create_view(&Default::default());
    let bind_group = blitter.bind_group(device, target);
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("blit test"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        blitter.draw(&mut pass, &bind_group);
    }
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: (width * height * 4) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        out.as_image_copy(),
        wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: None } },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    if let Some(e) = pollster::block_on(scope.pop()) {
        panic!("wgpu-Validierung ({:?}): {e}", settings.debug_view);
    }
    let bytes = buffer.slice(..).get_mapped_range().to_vec();
    bytes
}

fn pixel(img: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * SIZE + x) * 4) as usize;
    [img[i], img[i + 1], img[i + 2]]
}

fn near(a: [u8; 3], b: [u8; 3], tol: i32) -> bool {
    a.iter().zip(b).all(|(&x, y)| (x as i32 - y as i32).abs() <= tol)
}

#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn contact_shading_darkens_inside_corner_but_not_flat_floor() {
    let g = gpu();
    for sample_count in [1, 4] {
        let mut r = SceneRenderer::new(&g.device, &g.queue, render::RendererConfig { sample_count, ..Default::default() });
        let mut batch = render::GeometryBatch::default();
        // Die Kamera blickt horizontal von (0,3,10) auf die Ecke.
        for (points, normal) in [
            ([[-4.,2.,6.], [4.,2.,6.], [4.,2.,9.], [-4.,2.,9.]], [0.,1.,0.]),
            ([[-4.,2.,6.], [4.,2.,6.], [4.,5.,6.], [-4.,5.,6.]], [0.,0.,1.]),
        ] {
            let indices = if normal[1] > 0. { [0,2,1,0,3,2] } else { [0,1,2,0,2,3] };
            batch.push_mesh(&points, Some(&[normal; 4]), None, None, &indices,
                &[render::MeshPart { first_index: 0, index_count: 6, base_vertex: 0 }]);
        }
        r.set_geometry(&g.device,&g.queue,&batch);
        r.set_scene_instances(&[0,1].map(|i| render::SceneInstance::new(render::MeshId(i), Mat4::IDENTITY)));
        let mut target = RenderTarget::new(&g.device, [SIZE, SIZE], sample_count);
        let blitter = Blitter::new(&g.device, wgpu::TextureFormat::Rgba8Unorm, 1, &target);
        let mut s = RenderSettings { sun_shadows:false, show_grid:false, show_axes:false, ..Default::default() };
        let shaded = frame(&g,&mut r,&mut target,&blitter,s);
        s.shadows.enabled = false;
        let flat = frame(&g,&mut r,&mut target,&blitter,s);
        let difference = |y| pixel(&flat,32,y)[0] as i32 - pixel(&shaded,32,y)[0] as i32;
        assert!(difference(46) > 3, "MSAA {sample_count}: corner {}", difference(46));
        assert_eq!(difference(59),0);
    }
}

#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn local_shadows_obey_light_and_receiver_flags_without_sun() {
    let g = gpu();
    let mut r = SceneRenderer::new(&g.device, &g.queue, Default::default());
    let mut batch = render::GeometryBatch::default();
    batch.push_mesh(
        &[[-4., -3., 0.], [4., -3., 0.], [0., 4., 0.]],
        Some(&[[0., 0., 1.]; 3]), None, None, &[0, 1, 2],
        &[render::MeshPart { first_index: 0, index_count: 3, base_vertex: 0 }],
    );
    r.set_geometry(&g.device, &g.queue, &batch);
    let mut wall = render::SceneInstance::new(render::MeshId(0), Mat4::from_translation(Vec3::Y * 3.));
    let mut blocker = render::SceneInstance::new(render::MeshId(0), Mat4::from_translation(Vec3::new(0.,3.,2.)));
    blocker.casts_shadows = true;
    blocker.shadow_only = true;
    let mut target = RenderTarget::new(&g.device, [SIZE, SIZE], r.config().sample_count);
    let blitter = Blitter::new(&g.device, wgpu::TextureFormat::Rgba8Unorm, 1, &target);
    let settings = RenderSettings { sun_intensity: 0., show_grid: false, show_axes: false, ..Default::default() };
    for cone_angle in [None, Some(75.)] {
        let mut sample = |cast_shadow, receive| {
            wall.receive_shadows = receive;
            r.set_scene_instances(&[wall, blocker]);
            r.lights = std::sync::Arc::new(vec![render::LocalLight {
                position: Vec3::new(0.,3.,4.), direction: Vec3::NEG_Z, right: Vec3::X, color: Vec3::ONE,
                range: 12., cone_angle, drop_off: 4., diffuse: true, specular: true, cast_shadow,
                shadow_bias: 0.0012, shadow_far: 12., profile: None, scattering: 0., scatter_angle: 0.,
            }]);
            let image = frame(&g, &mut r, &mut target, &blitter, settings);
            pixel(&image, SIZE/2, SIZE/2)[0]
        };
        let lit = sample(false, true);
        let shaded = sample(true, true);
        assert!(lit > shaded.saturating_add(10), "{cone_angle:?}: lit={lit}, shaded={shaded}");
        assert_eq!(sample(true, false), lit);
    }
}

#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn offscreen_ridge_shades_the_valley_until_flattened() {
    let g = gpu();
    let mut r = SceneRenderer::new(&g.device, &g.queue, Default::default());
    let mut heights = vec![0; 257 * 257];
    // Blick nach -Z. Der Grat bei X=76 liegt außerhalb des Bilds und des zentralen Patches.
    for row in heights.chunks_mut(257) {
        row[203..206].fill(65535);
    }
    let terrain = render::TerrainData::new(257, 257, heights, 26.0, 1.0, Mat4::IDENTITY);
    let grid = terrain.heights.clone();
    r.set_terrain(&g.device, &g.queue, Some(terrain));
    let mut target = RenderTarget::new(&g.device, [SIZE, SIZE], r.config().sample_count);
    let blitter = Blitter::new(&g.device, wgpu::TextureFormat::Rgba8Unorm, 1, &target);
    let settings = RenderSettings {
        sun_direction: Vec3::new(1.0, 0.25, 0.0).normalize(),
        show_grid: false, show_axes: false, ..Default::default()
    };
    let mut sample = |r: &mut SceneRenderer, settings| {
        let image = frame(&g, r, &mut target, &blitter, settings);
        pixel(&image, SIZE / 2, SIZE * 3 / 4)[0]
    };
    let lit = sample(&mut r, RenderSettings { sun_shadows: false, ..settings });
    let valley = sample(&mut r, settings);
    assert!(lit > valley.saturating_add(5), "lit={lit}, valley={valley}");
    assert_eq!(sample(&mut r, settings), valley);
    sample(&mut r, RenderSettings { show_terrain: false, ..settings });
    assert_eq!(r.stats().terrain_chunks, 0);
    assert_eq!(sample(&mut r, settings), valley);
    grid.write().unwrap().data.fill(0);
    r.update_terrain_heights(&g.queue, [203, 0, 3, 257]);
    assert_eq!(sample(&mut r, settings), lit);
}

#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn value_overlay_tints_the_whole_terrain_and_follows_edits() {
    let g = gpu();
    let mut r = SceneRenderer::new(&g.device, &g.queue, Default::default());
    r.set_terrain(&g.device, &g.queue, Some(render::TerrainData::new(257, 257, vec![0; 257 * 257], 1.0, 1.0, Mat4::IDENTITY)));
    let mut target = RenderTarget::new(&g.device, [SIZE, SIZE], r.config().sample_count);
    let blitter = Blitter::new(&g.device, wgpu::TextureFormat::Rgba8Unorm, 1, &target);
    let settings = RenderSettings { show_grid: false, show_axes: false, ..Default::default() };
    let mut palette = [[0u8; 4]; 256];
    palette[7] = [255, 0, 0, 255];
    // nah (unterer Bildrand) und fern (knapp unter dem Horizont)
    let mut red = |r: &mut SceneRenderer| {
        let image = frame(&g, r, &mut target, &blitter, settings);
        [SIZE - 2, SIZE / 2 + 3].map(|y| { let p = pixel(&image, SIZE / 2, y); p[0] > 100 && p[1] < 60 })
    };
    assert_eq!(red(&mut r), [false; 2]);
    r.set_terrain_overlay_palette(&g.queue, &palette);
    r.set_terrain_overlay(&g.device, &g.queue, Some((64, 64, &[7; 64 * 64])));
    assert_eq!(red(&mut r), [true; 2]);
    // nur die Hälfte bei der Kamera (Z > 0) leeren
    assert!(r.update_terrain_overlay(&g.queue, [0, 32, 64, 32], &[0; 64 * 32]));
    assert_eq!(red(&mut r), [false, true]);
    r.set_terrain_overlay(&g.device, &g.queue, None);
    assert_eq!(red(&mut r), [false; 2]);
}

#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn still_camera_animates_water_with_and_without_flow_map() {
    let g = gpu();
    let mut r = SceneRenderer::new(&g.device, &g.queue, Default::default());
    let mut batch = render::GeometryBatch::default();
    batch.push_mesh(
        &[[-8., 0., 6.], [8., 0., 6.], [0., 0., -10.]],
        Some(&[[0., 1., 0.]; 3]),
        Some(&[[0., 0.], [1., 0.], [0.5, 1.]]),
        None, &[0, 1, 2],
        &[render::MeshPart { first_index: 0, index_count: 3, base_vertex: 0 }],
    );
    r.set_geometry(&g.device, &g.queue, &batch);
    r.set_scene_instances(&[render::SceneInstance::new(render::MeshId(0), Mat4::IDENTITY)]);
    let pixels = (0..256).flat_map(|i| [(i % 16 * 16) as u8, (i / 16 * 16) as u8, 255, 255]).collect();
    let texture = render::assets::TextureData::from_rgba8(16, 16, pixels);
    let id = r.upload_texture(&g.device, &g.queue, &texture, false, "water test").unwrap();
    let mut target = RenderTarget::new(&g.device, [SIZE, SIZE], r.config().sample_count);
    let blitter = Blitter::new(&g.device, wgpu::TextureFormat::Rgba8Unorm, 1, &target);
    let settings = RenderSettings { show_grid: false, show_axes: false, ..Default::default() };
    for flow in [None, Some(id)] {
        let ocean = render::material::OceanMaterial {
            params: render::material::OceanParams { flow_scale_speed_distort: [0.1, 0.1, 0.75, 1.0], ..Default::default() },
            flow, refraction_scale: 1.0, refraction_bump: 0.01, ssr: false,
        };
        let material = render::MaterialDesc { normal: Some(id), ocean: Some(ocean), ..Default::default() };
        r.set_materials(&g.device, &g.queue, &[material]);
        let mut last = frame_at(&g, &mut r, &mut target, &blitter, settings, 0.0);
        assert_eq!(r.stats().water_draws, 1);
        for i in 1..=90 {
            let next = frame_at(&g, &mut r, &mut target, &blitter, settings, i as f32 / 60.0);
            assert!(next != last, "unchanged water frame {i}, flow={flow:?}");
            last = next;
        }
    }
}

#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn brush_uploads_shared_heights_and_color_mip_edges() {
    let g = gpu();
    let mut r = SceneRenderer::new(&g.device, &g.queue, Default::default());
    let scope = g.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let terrain = render::TerrainData::new(65, 65, vec![0; 65 * 65], 1.0, 1.0, Mat4::IDENTITY);
    let grid = terrain.heights.clone();
    r.set_terrain(&g.device, &g.queue, Some(terrain));
    grid.write().unwrap().data[65 * 65 - 1] = 65535;
    r.update_terrain_heights(&g.queue, [61, 62, 4, 3]);
    assert_eq!(r.terrain().unwrap().texel_height(64, 64), 1.0);
    let color = render::assets::TextureData::from_rgba8(64, 64, vec![0; 64 * 64 * 4]);
    r.set_terrain_color_map(&g.device, &g.queue, &color);
    for level in 0..color.mips.len() {
        let n = 64 >> level;
        r.patch_terrain_color(&g.queue, level, [n - 1, n - 1, 1, 1], &[255; 4]);
    }
    g.queue.submit([]);
    assert!(pollster::block_on(scope.pop()).is_none());
}

#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn view_settings_render_without_validation_errors() {
    let g = gpu();
    let mut r = SceneRenderer::new(&g.device, &g.queue, Default::default());
    // Dreieck in der Bildmitte (Normale +z, zur Kamera), Vertexfarbe rot
    let mut batch = render::GeometryBatch::default();
    batch.push_mesh(
        &[[-4.0, 0.0, 0.0], [4.0, 0.0, 0.0], [0.0, 6.0, 0.0]],
        Some(&[[0.0, 0.0, 1.0]; 3]),
        Some(&[[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]]),
        None,
        &[0, 1, 2],
        &[render::MeshPart { first_index: 0, index_count: 3, base_vertex: 0 }],
    );
    for v in &mut batch.vertices {
        v.color = [255, 0, 0, 128];
    }
    r.set_geometry(&g.device, &g.queue, &batch);
    let mut inst = render::SceneInstance::new(render::MeshId(0), Mat4::IDENTITY);
    inst.receive_shadows = true;
    inst.casts_shadows = true;
    inst.selected = true;
    r.set_scene_instances(&[inst]);
    let heights = vec![0u16; 33 * 33];
    r.set_terrain(&g.device, &g.queue, Some(render::terrain::TerrainData::new(33, 33, heights, 1.0, 1.0, Mat4::IDENTITY)));
    r.wait_for_shaders(&g.device, &g.queue);
    let mut target = RenderTarget::new(&g.device, [SIZE, SIZE], r.config().sample_count);
    let blitter = Blitter::new(&g.device, wgpu::TextureFormat::Rgba8Unorm, 1, &target);

    let base = RenderSettings { show_selection: false, show_grid: false, show_axes: false, ..Default::default() };
    let mut images = Vec::new();
    for view in DebugView::ALL {
        images.push(frame(&g, &mut r, &mut target, &blitter, RenderSettings { debug_view: view, ..base }));
    }
    let center = |img: &Vec<u8>| pixel(img, SIZE / 2, SIZE / 2);
    for (v, img) in DebugView::ALL.iter().zip(&images) {
        eprintln!("{v:?}: Mitte {:?}, unten {:?}", center(img), pixel(img, SIZE / 2, SIZE - 4));
    }
    // Bildmitte = Dreieck (Standardmaterial: Farbe 0,3/0,3/0,29 linear, Glätte 0, Metall 0, AO 1)
    let at = |v: DebugView| center(&images[v as usize]);
    assert!(near(at(DebugView::VertexColor), [255, 0, 0], 2), "Vertexfarbe {:?}", at(DebugView::VertexColor));
    assert!(near(at(DebugView::VertexAlpha), [188, 188, 188], 2), "Vertex-Alpha {:?}", at(DebugView::VertexAlpha));
    assert!(near(at(DebugView::Normals), [128, 128, 255], 3), "Normalen {:?}", at(DebugView::Normals));
    assert!(near(at(DebugView::TangentSpaceNormals), [128, 128, 255], 3), "Normal Map {:?}", at(DebugView::TangentSpaceNormals));
    assert!(near(at(DebugView::Albedo), [149, 149, 147], 3), "Albedo {:?}", at(DebugView::Albedo));
    assert!(near(at(DebugView::Smoothness), [0, 0, 0], 1));
    assert!(near(at(DebugView::Metalness), [0, 0, 0], 1));
    assert!(near(at(DebugView::BakedAmbientOcclusion), [255, 255, 255], 1));
    // Zählansichten: genau eine Schicht = erste Stufe der GE-Skala, Hintergrund schwarz
    for (v, one) in [(DebugView::AlphaOverdraw, [0, 99, 198]), (DebugView::ZPassOverdraw, [0, 99, 198]), (DebugView::QuadOverdraw, [11, 99, 199])] {
        if v.supported(g.device.features()) {
            assert!(near(at(v), one, 2), "{v:?} {:?}", at(v));
        }
        assert_eq!(pixel(&images[v as usize], 2, 2), [0, 0, 0], "{v:?}: Hintergrund");
    }
    assert!(near(at(DebugView::TriangleDensity), [0, 255, 0], 2));
    let casters = at(DebugView::ShadowCasters);
    assert!(casters[1] > 100 && casters[0] == 0 && casters[2] == 0, "Schattenwerfer {casters:?}");
    // Hangneigung nur auf dem Terrain (eben = blau), Meshes bleiben beleuchtet
    let below = |v: DebugView| pixel(&images[v as usize], SIZE / 2, SIZE - 4);
    assert!(near(below(DebugView::TerrainSlopes), [0, 0, 255], 2), "Hang {:?}", below(DebugView::TerrainSlopes));
    assert_eq!(at(DebugView::TerrainSlopes), at(DebugView::ShadingRate));
    // Nahe Schattenstufe: beleuchtetes Bild mal Rot
    let split = at(DebugView::ShadowSplits);
    assert!(split[0].abs_diff(at(DebugView::ShadingRate)[0]) <= 1 && split[1] == 0 && split[2] == 0, "Schattenstufe {split:?}");
    assert_ne!(at(DebugView::Standard), at(DebugView::Albedo));

    // Auswahl eingeblendet: Einfärbung ändert die Albedo-Ansicht
    let sel = frame(&g, &mut r, &mut target, &blitter, RenderSettings { debug_view: DebugView::Albedo, show_selection: true, ..base });
    assert_ne!(center(&sel), at(DebugView::Albedo));

    // Übrige Schalter: harte Schatten, ohne Decals, Terrain-Drahtgitter, Pixel-Lupe
    let lens = Magnifier { center: [32.0, 32.0], radius: 16.0, zoom: 8.0 };
    let img = frame(
        &g,
        &mut r,
        &mut target,
        &blitter,
        RenderSettings { soft_shadows: false, show_decals: false, terrain_wireframe: true, magnifier: Some(lens), ..base },
    );
    // heller Rand auf dem Kreis
    let ring = pixel(&img, 48, 32);
    assert!(ring.iter().all(|&c| c >= 170), "Lupenrand {ring:?}");
    // ohne Lupe kein Rand
    let plain = frame(&g, &mut r, &mut target, &blitter, base);
    assert_ne!(pixel(&plain, 48, 32), ring);
}

#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn decal_buffer_replaces_grows_and_removes_slots() {
    let g = gpu();
    let mut r = SceneRenderer::new(&g.device, &g.queue, Default::default());
    let scope = g.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let terrain = render::TerrainData::new(65, 65, vec![0; 65 * 65], 1.0, 1.0, Mat4::IDENTITY);
    r.set_terrain(&g.device, &g.queue, Some(terrain));
    let decal = |slot, n| render::TerrainDecal {
        slot, vertices: vec![render::DecalVertex::default(); n], ..Default::default()
    };
    r.set_terrain_decals(&g.device, &[decal(0, 6), decal(1, 3)]);
    for patches in [vec![decal(0, 3)], vec![decal(0, 9), decal(2, 6)], vec![decal(1, 0)]] {
        assert!(r.patch_terrain_decals(&g.device, &g.queue, patches, |slot| slot as usize));
    }
    g.queue.submit([]);
    g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    assert!(pollster::block_on(scope.pop()).is_none());
}

/// Regression: Gitter und Weltachsen sprangen bei manchen Kameradrehungen an einer Kante mitten im Bild.
#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn grid_axes_stay_on_their_projected_position_for_every_camera_rotation() {
    const W: u32 = 1472;
    const H: u32 = 696;
    let g = gpu();
    let aspect = W as f32 / H as f32;
    let perspective = Mat4::perspective_rh(60f32.to_radians(), aspect, 1000.0, 0.01);
    let ortho = Mat4::orthographic_rh(-2.0 * aspect, 2.0 * aspect, -2.0, 2.0, 1000.0, 0.01);
    for sample_count in [1, 4] {
        let mut r = SceneRenderer::new(&g.device, &g.queue, render::RendererConfig { sample_count, ..Default::default() });
        let mut target = RenderTarget::new(&g.device, [W, H], sample_count);
        let blitter = Blitter::new(&g.device, wgpu::TextureFormat::Rgba8Unorm, 1, &target);
        let settings = RenderSettings { show_axes: false, background: render::Background::Dark, ..Default::default() };
        for (name, proj, away) in [("Perspektive", perspective, 0.0), ("Fern vom Ursprung", perspective, 1500.0), ("Orthografisch", ortho, 0.0)] {
            let (mut checked, mut wrong) = (0, Vec::new());
            for step in 0..24 {
                let yaw = (step as f32 * 15.0 + 1.0).to_radians();
                let target_pos = Vec3::new(away, 0.3, 0.0);
                let eye = Vec3::new(away + 2.26 * yaw.sin(), 1.2, 2.26 * yaw.cos());
                let camera = render::CameraParams { view: Mat4::look_at_rh(eye, target_pos, Vec3::Y), proj, position: eye };
                let img = frame_from(&g, &mut r, &mut target, &blitter, settings, 1.0, &camera, [W, H]);
                for i in -60..=60 {
                    let t = i as f32 * 0.1 + 0.05;
                    // X-Achse rot (Kanal 0), Z-Achse blau (Kanal 2).
                    for (p, channel) in [(Vec3::X * (away + t), 0usize), (Vec3::Z * t, 2)] {
                        let clip = camera.view_proj() * p.extend(1.0);
                        let ndc = clip.truncate() / clip.w;
                        // Ferne Linien blendet das Gitter absichtlich aus.
                        if p.distance(eye) > 100.0 {
                            continue;
                        }
                        if clip.w <= 0.0 || !(0.0..=1.0).contains(&ndc.z) || ndc.x.abs() > 0.98 || ndc.y.abs() > 0.98 {
                            continue;
                        }
                        let x = ((ndc.x * 0.5 + 0.5) * W as f32) as u32;
                        let y = ((0.5 - ndc.y * 0.5) * H as f32) as u32;
                        let hit = (y - 1..=y + 1).flat_map(|y| (x - 1..=x + 1).map(move |x| (x, y))).any(|(x, y)| {
                            let c = &img[((y * W + x) * 4) as usize..][..3];
                            c[channel] as i32 - c[2 - channel] as i32 > 40
                        });
                        checked += 1;
                        if !hit {
                            wrong.push((step, p, x, y));
                        }
                    }
                }
            }
            assert!(checked > 500, "{name}: nur {checked} Punkte im Bild");
            assert!(wrong.is_empty(), "{name}, MSAA {sample_count}: {} von {checked} Achsenpunkten falsch, z. B. {:?}", wrong.len(), &wrong[..wrong.len().min(5)]);
        }
    }
}

/// Einfarbiges Umgebungsbild als BC6H (Modus 11, beide Endpunkte gleich; `level` = 10-Bit-Wert je Kanal).
fn plain_probe(level: u32) -> render::assets::dds::CubeMap {
    let l = level as u128 & 1023;
    let block = 3 | l << 5 | l << 15 | l << 25 | l << 35 | l << 45 | l << 55;
    let mips = (0..6).map(|m| {
        let n = (256usize >> m).div_ceil(4);
        block.to_le_bytes().repeat(n * n)
    });
    render::assets::dds::CubeMap { size: 256, faces: vec![mips.collect(); 6] }
}

/// Umgebungsvorschau: ohne sie bleibt das Bild gleich, auch nachdem sie an war; Umgebungsbild, Belichtung und Regen wirken.
#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn day_preview_changes_the_image_and_leaves_no_trace() {
    use render::day::DayPreview;
    let g = gpu();
    let mut r = SceneRenderer::new(&g.device, &g.queue, render::RendererConfig { sample_count: 4, ..Default::default() });
    let mut target = RenderTarget::new(&g.device, [SIZE, SIZE], 4);
    let blitter = Blitter::new(&g.device, wgpu::TextureFormat::Rgba8Unorm, 1, &target);
    let off = RenderSettings { show_axes: false, ..Default::default() };
    let before = frame(&g, &mut r, &mut target, &blitter, off);
    r.blend_day_probes(&g.device, &g.queue, &[(7, 1.0)]);
    assert!(!r.has_day_probe(7));

    r.add_day_probe(&g.device, &g.queue, 1, &plain_probe(300)).unwrap();
    r.add_day_probe(&g.device, &g.queue, 2, &plain_probe(420)).unwrap();
    let night = |exposure| DayPreview { exposure, sun: (Vec3::NEG_Y, 0.0), clear_sky: 0.0, ..Default::default() };
    let sky = |r: &mut SceneRenderer, target: &mut RenderTarget, mix: &[(u64, f32)], day| {
        r.blend_day_probes(&g.device, &g.queue, mix);
        pixel(&frame(&g, r, target, &blitter, RenderSettings { day: Some(day), ..off }), 32, 4)[1] as i32
    };
    let dark = sky(&mut r, &mut target, &[(1, 1.0)], night(1.0));
    let mixed = sky(&mut r, &mut target, &[(1, 0.5), (2, 0.5)], night(1.0));
    let bright = sky(&mut r, &mut target, &[(2, 1.0)], night(1.0));
    assert!(dark < mixed && mixed < bright, "{dark} {mixed} {bright}");
    assert!(sky(&mut r, &mut target, &[(1, 1.0)], night(4.0)) > dark + 10);
    let rain = DayPreview { rain: (Vec3::new(0.0, -9.0, 0.0), 1.0), ..night(4.0) };
    let wet = frame(&g, &mut r, &mut target, &blitter, RenderSettings { day: Some(rain), ..off });
    let dry = frame(&g, &mut r, &mut target, &blitter, RenderSettings { day: Some(night(4.0)), ..off });
    assert!(wet.iter().zip(&dry).filter(|(a, b)| a != b).count() > 100, "Regen sichtbar");

    r.blend_day_probes(&g.device, &g.queue, &[]);
    assert!(before == frame(&g, &mut r, &mut target, &blitter, off), "Vorschau aus: gleiches Bild wie zuvor");
}
