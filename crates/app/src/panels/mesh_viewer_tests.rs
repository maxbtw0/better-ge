use eframe::egui::{Event, Modifiers, PointerButton};
use scene::{OpenOptions, PathConfig};

use super::*;
use crate::mesh_data::tests::grid;

fn map(mesh: shapes::Mesh) -> MapDocument {
    let xml = r#"<i3D name="t" version="1.6"><Files/>
      <Materials><Material name="stone" materialId="1"/><Material name="wood" materialId="2"/></Materials>
      <Scene><Shape name="a" shapeId="1" materialIds="1,2" nodeId="1"/><TransformGroup name="g" nodeId="2"/><Shape name="lost" shapeId="9" nodeId="3"/></Scene></i3D>"#;
    let mut shapes = shapes::ShapesFile::new(10, 0);
    shapes.entities.push(shapes::Entity::Mesh(mesh));
    let doc = i3dxml::Document::from_bytes(xml.as_bytes()).unwrap();
    MapDocument::from_document_with_shapes(doc, None, PathConfig::default(), Some(shapes))
}

fn select(map: &mut MapDocument, name: &str) {
    let n = map.find_by_name(name).unwrap();
    map.selection.set([n]);
}

/// Ein Bild ohne Fenster; gibt alle gezeichneten Texte zurück.
struct Stage {
    ctx: egui::Context,
    st: MeshViewerState,
    size: egui::Vec2,
    output: Option<egui::FullOutput>,
}

impl Stage {
    fn new(size: egui::Vec2) -> Self {
        let ctx = egui::Context::default();
        Theme::default().apply(&ctx);
        let mut fonts = egui::FontDefinitions::default();
        egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
        ctx.set_fonts(fonts);
        Self { ctx, st: Default::default(), size, output: None }
    }

    fn frame(&mut self, map: &MapDocument, events: Vec<Event>) -> Vec<(String, egui::Rect)> {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)), events, ..Default::default() };
        let st = &mut self.st;
        let theme = Theme::default();
        let mut out = self.ctx.run_ui(input, |root| {
            egui::CentralPanel::default().show(root, |root| ui(root, st, Some(map), &theme));
        });
        let texts = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if s.clip_rect.intersects(t.visual_bounding_rect()) => Some((t.galley.text().to_string(), t.visual_bounding_rect())),
            _ => None,
        });
        let texts = texts.collect();
        if let Some(old) = self.output.take() {
            let mut delta = old.textures_delta;
            delta.append(out.textures_delta);
            out.textures_delta = delta;
        }
        self.output = Some(out);
        texts
    }

    fn click(&mut self, map: &MapDocument, pos: egui::Pos2) -> Vec<(String, egui::Rect)> {
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(map, vec![Event::PointerMoved(pos)]);
        self.frame(map, vec![button(true)]);
        self.frame(map, vec![button(false)]);
        self.frame(map, vec![Event::PointerGone])
    }
}

fn find(texts: &[(String, egui::Rect)], part: &str) -> egui::Rect {
    texts.iter().find(|t| t.0.contains(part)).unwrap_or_else(|| panic!("{part:?} fehlt in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>())).1
}

#[test]
fn unsuitable_selections_say_why() {
    let mut m = map(grid(3));
    let mut stage = Stage::new(vec2(1200.0, 800.0));
    find(&stage.frame(&m, vec![]), "Kein Objekt ausgewählt");
    select(&mut m, "g");
    find(&stage.frame(&m, vec![]), "„g“ ist kein Shape");
    select(&mut m, "lost");
    find(&stage.frame(&m, vec![]), "shapeId 9 von „lost“ fehlt");
    let nodes = m.nodes().to_vec();
    m.selection.set(nodes);
    find(&stage.frame(&m, vec![]), "3 Objekte ausgewählt");
    select(&mut m, "a");
    find(&stage.frame(&m, vec![]), "Dreiecke (8)");
}

#[test]
fn a_finding_selects_its_places_and_the_table_follows() {
    let mut mesh = grid(60);
    let mut indices = mesh.indices_u32().into_owned();
    let last = indices.len() - 3;
    indices[last + 1] = indices[last];
    mesh.indices = shapes::Indices::for_vertex_count(indices, 3600).unwrap();
    let mut m = map(mesh);
    select(&mut m, "a");
    let revision = m.revision();
    let mut stage = Stage::new(vec2(1200.0, 900.0));
    stage.frame(&m, vec![]);
    let texts = stage.frame(&m, vec![]);
    find(&texts, "3.600");
    find(&texts, "1 · wood");
    let check = find(&texts, "Degenerierte Dreiecke ohne Fläche: 1");
    let texts = stage.click(&m, check.center());
    let bad = last as u32 / 3;
    assert_eq!((stage.st.selection.element, stage.st.selection.items()), (Element::Triangle, &[bad][..]));
    find(&texts, &format!("Dreieck {bad}"));
    let row = find(&texts, &bad.to_string());
    assert!(row.top() > 0.0, "Zeile sichtbar");
    // Klick auf eine Tabellenzeile wählt um
    let other = texts.iter().find(|t| t.0 == (bad - 3).to_string()).expect("Nachbarzeile").1;
    stage.click(&m, other.center());
    assert_eq!(stage.st.selection.single(), Some(bad - 3));
    assert_eq!(m.revision(), revision, "rein lesend");
}

#[test]
fn clicks_in_both_views_select_the_same_kind_of_element() {
    let mut m = map(grid(3));
    select(&mut m, "a");
    let mut stage = Stage::new(vec2(1200.0, 900.0));
    stage.st.select(Element::Triangle, Vec::new());
    stage.frame(&m, vec![]);
    let texts = stage.frame(&m, vec![]);
    // Mitte des Feldes 0–1 in der UV-Ansicht, etwas daneben (Dreieck 6: untere Hälfte im letzten Quadrat)
    let uv = stage.st.uv;
    assert!(uv.scale > 50.0 && (uv.center - Vec2::splat(0.5)).length() < 1e-5, "eingepasst");
    let table = find(&texts, "Dreiecke (8)");
    let right = pos2(1200.0 * 0.82, table.top() * 0.5);
    stage.click(&m, right);
    assert!(stage.st.selection.single().is_some(), "UV-Ansicht");
    assert_eq!(stage.st.selection.element, Element::Triangle);
    stage.st.click(None, Modifiers::NONE, false);
    stage.click(&m, pos2(330.0 + (1200.0 - 330.0) * 0.25, table.top() * 0.5));
    assert!(stage.st.selection.single().is_some(), "3D-Ansicht");
}

#[test]
fn only_a_changed_mesh_is_analyzed_again() {
    let mut m = map(grid(3));
    select(&mut m, "a");
    let mut stage = Stage::new(vec2(1200.0, 900.0));
    stage.frame(&m, vec![]);
    let first = stage.st.generation;
    let a = m.find_by_name("a").unwrap();
    m.execute(scene::Command::SetTransform { node: a, transform: scene::Transform { translation: Vec3::ONE, ..Default::default() } }).unwrap();
    m.execute(scene::Command::Rename { node: a, name: "b".into() }).unwrap();
    stage.frame(&m, vec![]);
    assert_eq!(stage.st.generation, first, "verschoben und umbenannt");
    stage.st.select(Element::Vertex, vec![4]);
    m.execute(scene::Command::SetAttribute { node: a, name: "materialIds".into(), value: Some("2,2".into()) }).unwrap();
    stage.frame(&m, vec![]);
    assert_eq!((stage.st.generation, stage.st.selection.single()), (first + 1, Some(4)), "anderes Material, Auswahl bleibt");
    let mut mesh = grid(4);
    mesh.name = "neu".into();
    m.set_shape_entity(1, Some(shapes::Entity::Mesh(mesh))).unwrap();
    stage.frame(&m, vec![]);
    assert_eq!((stage.st.generation, stage.st.selection.items().len()), (first + 2, 0), "neues Mesh");
}

#[test]
fn large_meshes_only_draw_visible_rows_and_load_in_the_background() {
    let mut m = map(grid(400));
    select(&mut m, "a");
    let mut stage = Stage::new(vec2(1200.0, 900.0));
    find(&stage.frame(&m, vec![]), "wird ausgewertet");
    let start = std::time::Instant::now();
    while stage.st.data.is_none() && start.elapsed().as_secs() < 60 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        stage.frame(&m, vec![]);
    }
    let texts = stage.frame(&m, vec![]);
    find(&texts, "160.000");
    assert!(texts.len() < 600, "{} Texte", texts.len());
    stage.st.select(Element::Vertex, vec![150_000]);
    stage.frame(&m, vec![]);
    find(&stage.frame(&m, vec![]), "150000");
    let t = std::time::Instant::now();
    (0..20).for_each(|_| drop(stage.frame(&m, vec![])));
    assert!(t.elapsed().as_millis() < 20 * 16, "{:?} je Bild", t.elapsed() / 20);
}

#[test]
fn narrow_windows_show_one_page_at_a_time() {
    let mut m = map(grid(3));
    select(&mut m, "a");
    let mut stage = Stage::new(vec2(420.0, 600.0));
    stage.frame(&m, vec![]);
    let texts = stage.frame(&m, vec![]);
    assert!(!texts.iter().any(|t| t.0.contains("Prüfungen")));
    let texts = stage.click(&m, find(&texts, "Kennzahlen").center());
    find(&texts, "Prüfungen");
    assert_eq!(thousands(1_234_567), "1.234.567");
}

/// Bilder des Fensters ohne Betriebssystem-Fenster: `MESH_VIEWER_OUT` = Zielordner, wahlweise `MESH_VIEWER_I3D` und
/// `MESH_VIEWER_NODE` für ein echtes Shape (nur gelesen).
#[test]
#[ignore = "benötigt wgpu-Adapter, schreibt Bilder"]
fn pictures() {
    let dir = PathBuf::from(std::env::var("MESH_VIEWER_OUT").expect("MESH_VIEWER_OUT"));
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("wgpu-Adapter");
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let renderer = eframe::egui_wgpu::Renderer::new(&device, format, Default::default());
    let rs = RenderState {
        adapter,
        available_adapters: Vec::new(),
        device,
        queue,
        target_format: format,
        renderer: Arc::new(egui::mutex::RwLock::new(renderer)),
        surface_config: eframe::egui_wgpu::SurfaceConfig::HIGH_THROUGHPUT,
    };
    let mut m = match std::env::var("MESH_VIEWER_I3D") {
        Ok(path) => MapDocument::open_with(&path, OpenOptions { load_shapes: true, ..Default::default() }).unwrap(),
        Err(_) => map(grid(12)),
    };
    select(&mut m, &std::env::var("MESH_VIEWER_NODE").unwrap_or("a".into()));
    let mut stage = Stage::new(vec2(1240.0, 800.0));
    stage.st.gpu = Some(rs.clone());
    let scope = rs.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let settle = |stage: &mut Stage, m: &MapDocument| {
        stage.frame(m, vec![]);
        for _ in 0..200 {
            if stage.st.pending.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            stage.frame(m, vec![]);
        }
        (0..12).for_each(|_| {
            std::thread::sleep(std::time::Duration::from_millis(30));
            stage.frame(m, vec![]);
        });
    };
    settle(&mut stage, &m);
    save(&rs, &mut stage, &dir.join("1-subsets.png"));
    let data = stage.st.data.clone().unwrap();
    stage.st.wire = true;
    stage.st.shading = Shading::Shaded;
    stage.st.texture = stage.st.textures(&m, &data).first().map(|t| t.0.clone());
    let n = data.info.triangles as u32;
    stage.st.select(Element::Triangle, (n / 2..(n / 2 + 40).min(n)).collect());
    settle(&mut stage, &m);
    save(&rs, &mut stage, &dir.join("2-auswahl.png"));
    (stage.st.shading, stage.st.normals, stage.st.tangents, stage.st.wire) = (Shading::Normals, true, true, false);
    stage.st.select(Element::Vertex, vec![0, 5, 9]);
    settle(&mut stage, &m);
    save(&rs, &mut stage, &dir.join("3-normalen.png"));
    stage.st.shading = Shading::Wireframe;
    (stage.st.normals, stage.st.tangents, stage.st.fit_model) = (false, false, true);
    stage.st.click(None, Modifiers::NONE, false);
    stage.size = vec2(460.0, 620.0);
    settle(&mut stage, &m);
    save(&rs, &mut stage, &dir.join("4-schmal.png"));
    if let Some(e) = pollster::block_on(scope.pop()) {
        panic!("wgpu-Validierung: {e}");
    }
}

fn save(rs: &RenderState, stage: &mut Stage, path: &std::path::Path) {
    let out = stage.output.take().unwrap();
    let jobs = stage.ctx.tessellate(out.shapes, out.pixels_per_point);
    let [width, height] = [stage.size.x as u32, stage.size.y as u32];
    let screen = eframe::egui_wgpu::ScreenDescriptor { size_in_pixels: [width, height], pixels_per_point: 1.0 };
    let extent = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let target = rs.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: rs.target_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let mut encoder = rs.device.create_command_encoder(&Default::default());
    let mut renderer = rs.renderer.write();
    for (id, delta) in &out.textures_delta.set {
        renderer.update_texture(&rs.device, &rs.queue, *id, delta);
    }
    renderer.update_buffers(&rs.device, &rs.queue, &mut encoder, &jobs, &screen);
    let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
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
    renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
    let stride = (width * 4).next_multiple_of(256);
    let buffer = rs.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (stride * height) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: None } },
        extent,
    );
    rs.queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    rs.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let bytes = buffer.slice(..).get_mapped_range();
    let pixels: Vec<u8> = bytes.chunks_exact(stride as usize).flat_map(|r| &r[..width as usize * 4]).copied().collect();
    let mut png = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path).unwrap()), width, height);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header().unwrap().write_image_data(&pixels).unwrap();
}
