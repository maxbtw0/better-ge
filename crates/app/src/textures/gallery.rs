//! Galerie aller übersetzten Basegame-Shader: echte Materialien mit ihren Originaltexturen auf einer Kugel.
//! Prüft, dass jedes Bild gültige Zahlen enthält und der Treiber die Programme annimmt. Mit `SHADER_GALLERY=<Datei>`
//! entstehen `<Datei>.bin` (RGBA16F, je 128×128) und `<Datei>.txt` (Beschriftung) zum Ansehen.
use super::*;
use render::{glam::Mat4, glam::Vec3, wgpu};

const SIZE: u32 = 128;

/// Kugel mit UV, Tangenten und Vertexfarbe Weiß.
fn sphere() -> render::GeometryBatch {
    let (rings, segments) = (24u32, 48u32);
    let (mut p, mut n, mut uv, mut t, mut idx) = (vec![], vec![], vec![], vec![], vec![]);
    for r in 0..=rings {
        for s in 0..=segments {
            let (a, b) = (r as f32 / rings as f32 * std::f32::consts::PI, s as f32 / segments as f32 * std::f32::consts::TAU);
            let v = [a.sin() * b.cos(), a.cos(), a.sin() * b.sin()];
            p.push(v);
            n.push(v);
            t.push([-b.sin(), 0.0, b.cos(), -1.0]);
            uv.push([2.0 * s as f32 / segments as f32, r as f32 / rings as f32]);
        }
    }
    for r in 0..rings {
        for s in 0..segments {
            let a = r * (segments + 1) + s;
            let b = a + segments + 1;
            idx.extend([a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    let mut batch = render::GeometryBatch::default();
    let part = render::MeshPart { first_index: 0, index_count: idx.len() as u32, base_vertex: 0 };
    batch.push_mesh(&p, Some(&n), Some(&uv), Some(&t), &idx, &[part]);
    for v in &mut batch.vertices {
        v.uv1 = v.uv;
        v.uv23 = [v.uv[0], v.uv[1], v.uv[0], v.uv[1]].map(render::math::f16_bits);
        v.color = [255; 4];
    }
    batch
}

#[test]
#[ignore = "benötigt FS25 und wgpu-Adapter"]
fn shader_gallery() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let opts = || scene::OpenOptions { load_shapes: false, ..Default::default() };
    let data = MapDocument::open_with(&root.join("mapUS.i3d"), opts()).unwrap().path_config().data_dir.clone();
    let only = std::env::var("SHADER_ONLY").ok();
    let per_shader: usize = std::env::var("SHADER_COUNT").ok().and_then(|v| v.parse().ok()).unwrap_or(4);

    // Je Shader verschiedene Varianten aus den Basegame-Dateien
    let mut found: std::collections::BTreeMap<String, Vec<(Option<String>, bool)>> = Default::default();
    let mut picks = Vec::new();
    let mut stack = vec![data];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("i3d")) {
                continue;
            }
            let Ok(text) = std::fs::read(&p) else { continue };
            if !String::from_utf8_lossy(&text).contains("customShaderId") {
                continue;
            }
            let Ok(doc) = MapDocument::open_with(&p, opts()) else { continue };
            let doc = Arc::new(doc);
            for m in doc.materials() {
                let Some(f) = m.custom_shader_file.and_then(|id| doc.file(id)) else { continue };
                let name = f.filename.rsplit('/').next().unwrap().trim_end_matches(".xml").to_string();
                if only.as_ref().is_some_and(|o| !o.split(',').any(|x| x == name)) {
                    continue;
                }
                let key = (m.custom_shader_variation.clone(), m.alpha_blending);
                let list = found.entry(name.clone()).or_default();
                if list.len() < per_shader && !list.contains(&key) {
                    list.push(key);
                    picks.push((name, doc.clone(), m.clone()));
                }
            }
        }
    }
    picks.sort_by(|a, b| (&a.0, &a.2.custom_shader_variation).cmp(&(&b.0, &b.2.custom_shader_variation)));

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let mut desc = wgpu::DeviceDescriptor::default();
    render::request_texture_features(adapter.features(), &adapter.limits(), &mut desc);
    let (device, queue) = pollster::block_on(adapter.request_device(&desc)).unwrap();
    let mut renderer = SceneRenderer::new(&device, &queue, Default::default());
    renderer.set_geometry(&device, &queue, &sphere());
    renderer.viewport_height = SIZE;
    let cache = ShaderCache::default();
    let mut textures: HashMap<(PathBuf, bool), Option<(TextureId, bool)>> = HashMap::new();
    let mut materials = Vec::new();
    let mut labels = Vec::new();
    for (name, doc, m) in &picks {
        let ms = cache.material_shader(m, &|id| doc.file(id).map(|f| (f.filename.clone(), f.path.clone()))).unwrap();
        let sr = cache.render(&ms, &|s| doc.resolve_path(s));
        let mut path = |src: &TexSource, srgb: bool| {
            let p = match src {
                TexSource::File(id) => doc.file(*id)?.path.clone(),
                TexSource::Path(p) => p.clone(),
            };
            *textures.entry((p.clone(), srgb)).or_insert_with(|| {
                let t = assets::load_texture(&assets::resolve_texture_path(&p)?, &LoadOptions { max_size: 512 }).ok()?;
                let alpha = srgb && t.alpha_info().is_some_and(|a| a.is_used());
                Some((renderer.upload_texture(&device, &queue, &t, srgb, "").ok()?, alpha))
            })
        };
        let loaded: Vec<((TexSource, bool), Option<(TextureId, bool)>)> =
            material_texture_sources(m, Some(&sr)).into_iter().map(|(s, srgb)| ((s.clone(), srgb), path(&s, srgb))).collect();
        let mut d = material_desc(m, Some(&sr), &|s, srgb| {
            loaded.iter().find(|((a, b), _)| a == s && *b == srgb).and_then(|(_, v)| *v)
        });
        // Wasser und Impostoren haben eigene Pässe, die hier nicht gemeint sind.
        d.ocean = None;
        d.hidden = false;
        let state = match &sr.status {
            GslStatus::Native => "eigene Darstellung".to_string(),
            GslStatus::Full => "übersetzt".into(),
            GslStatus::Partial(p) => format!("teilweise: {}", p.join("; ")),
            GslStatus::Failed(e) => format!("Standard: {}", e.lines().next().unwrap_or("").chars().take(120).collect::<String>()),
        };
        labels.push(format!(
            "{name}|{}|{}|{:?}|{state}|{}",
            m.custom_shader_variation.as_deref().unwrap_or("-"),
            if m.alpha_blending { "blend" } else { "" },
            d.pass(),
            m.name
        ));
        materials.push(d);
    }
    let t = Instant::now();
    renderer.set_materials(&device, &queue, &materials);
    renderer.wait_for_shaders(&device, &queue);
    eprintln!("{} Materialien, Pipelines {:.1} s ({:?})", materials.len(), t.elapsed().as_secs_f32(), adapter.get_info().backend);
    let rejected = renderer.rejected_gsl_programs();

    let mut camera = render::CameraParams::default();
    camera.position = Vec3::new(1200.0, 80.0, -700.0);
    camera.view = Mat4::look_to_rh(camera.position, Vec3::new(0.0, 0.0, -1.0), Vec3::Y);
    camera.proj = render::math::perspective_reverse_z(40f32.to_radians(), 1.0, 0.1);
    let place = Mat4::from_translation(camera.position + Vec3::new(0.0, 0.0, -3.4)) * Mat4::from_rotation_y(0.9);
    let mut target = render::target::RenderTarget::new(&device, [SIZE, SIZE], renderer.config().sample_count);
    let mut dump = Vec::new();
    let mut invalid = Vec::new();
    for (i, label) in labels.iter().enumerate() {
        let mut inst = render::SceneInstance::new(render::MeshId(0), place);
        inst.material = i as u32;
        inst.double_sided = true;
        inst.casts_shadows = true;
        renderer.set_scene_instances(&[inst]);
        renderer.prepare(&device, &queue, &camera, 12.3);
        let mut encoder = device.create_command_encoder(&Default::default());
        renderer.render_shadows(&mut encoder);
        renderer.render(&device, &mut encoder, &mut target);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (SIZE * SIZE * 8) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            target.color_texture().as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE * 8), rows_per_image: None },
            },
            wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = buffer.slice(..).get_mapped_range().to_vec();
        let bad = bytes.chunks_exact(8).filter(|px| px.chunks_exact(2).any(|x| u16::from_le_bytes([x[0], x[1]]) & 0x7c00 == 0x7c00)).count();
        if bad > 0 {
            invalid.push(format!("{bad} Pixel: {label}"));
        }
        dump.extend(bytes);
    }
    if let Some(file) = std::env::var_os("SHADER_GALLERY").map(PathBuf::from) {
        std::fs::write(file.with_extension("bin"), &dump).unwrap();
        std::fs::write(file.with_extension("txt"), labels.join("\n")).unwrap();
    }
    assert_eq!(rejected, 0, "Treiber lehnt GSL-Programme ab");
    assert!(invalid.is_empty(), "NaN/Inf im Bild:\n{}", invalid.join("\n"));
}

/// Zählt über alle Basegame-i3ds, wie Materialien mit Custom-Shader dargestellt werden.
#[test]
#[ignore = "benötigt FS25"]
fn material_coverage() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let opts = || scene::OpenOptions { load_shapes: false, ..Default::default() };
    let data = MapDocument::open_with(&root.join("mapUS.i3d"), opts()).unwrap().path_config().data_dir.clone();
    let cache = ShaderCache::default();
    let mut counts = [0usize; 4];
    let mut failed: std::collections::BTreeMap<String, usize> = Default::default();
    let mut stack = vec![data];
    while let Some(dir) = stack.pop() {
        for p in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("i3d")) {
                continue;
            }
            let Ok(doc) = MapDocument::open_with(&p, opts()) else { continue };
            for m in doc.materials() {
                let Some(ms) = cache.material_shader(m, &|id| doc.file(id).map(|f| (f.filename.clone(), f.path.clone()))) else { continue };
                match cache.status(&ms, &|s| doc.resolve_path(s)) {
                    GslStatus::Full => counts[0] += 1,
                    GslStatus::Partial(_) => counts[1] += 1,
                    GslStatus::Native => counts[2] += 1,
                    GslStatus::Failed(e) => {
                        counts[3] += 1;
                        let shader = ms.filename.rsplit('/').next().unwrap_or_default();
                        *failed.entry(format!("{shader}: {}", e.lines().next().unwrap_or_default())).or_default() += 1;
                    }
                }
            }
        }
    }
    let mut failed: Vec<_> = failed.into_iter().collect();
    failed.sort_by_key(|f| std::cmp::Reverse(f.1));
    for (reason, n) in &failed {
        eprintln!("{n:6}  {reason}");
    }
    let [full, partial, native, bad] = counts;
    eprintln!("{} Materialien: {full} übersetzt, {partial} vereinfacht, {native} eigener Renderpfad, {bad} Standardvorschau", counts.iter().sum::<usize>());
}
