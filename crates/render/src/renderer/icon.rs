//! Icons zeichnen: ausgewählte Instanzen der offenen Szene allein, ohne Terrain, Himmel, Lampen und Hilfslinien, mit
//! durchsichtigem Hintergrund. Rechnerei dazu in [`crate::icon`].
//!
//! Die Szene bleibt unberührt: Ihre Instanzpuffer werden für die Dauer gegen eigene getauscht, statt sie neu
//! hochzuladen. Texturen, Materialien und Geometrie sind gemeinsam.

use super::*;
use glam::Vec2;
use crate::icon::{compose_shader, fit, side_view, Framing, IconImage, IconView, Window};

/// Kantenlänge der Probebilder zum Einpassen.
const PROBE: u32 = 512;

/// Unsichtbarer Boden: Er verdeckt, was unter ihm liegt, und zeigt nur den Schatten.
pub(super) struct Catcher {
    shadow: Option<wgpu::RenderPipeline>,
    depth: Option<wgpu::RenderPipeline>,
    /// `[Höhe, Deckkraft]` des Schattens, danach die des verdeckenden Bodens.
    plane: wgpu::Buffer,
}

impl Catcher {
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &Option<wgpu::RenderPipeline>, plane: u32) {
        if let Some(p) = pipeline {
            pass.set_pipeline(p);
            pass.set_vertex_buffer(0, self.plane.slice(..));
            pass.draw(0..3, plane..plane + 1);
        }
    }

    pub(super) fn draw_shadow(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw(pass, &self.shadow, 0);
    }

    pub(super) fn draw_depth(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw(pass, &self.depth, 1);
    }
}

/// Zielbilder einer Größe.
struct Frame {
    size: u32,
    target: RenderTarget,
    black: wgpu::Texture,
    out: wgpu::Texture,
    group: wgpu::BindGroup,
    read: wgpu::Buffer,
}

/// Eigene GPU-Ressourcen der Icon-Ausgabe, erst beim ersten Icon angelegt.
pub struct IconTarget {
    shadow: wgpu::RenderPipeline,
    ground_depth: wgpu::RenderPipeline,
    plane: wgpu::Buffer,
    compose: wgpu::RenderPipeline,
    compose_layout: wgpu::BindGroupLayout,
    frames: Vec<Frame>,
    set: InstanceSet,
    instances: GrowBuffer,
    visible: GrowBuffer,
}

impl IconTarget {
    pub fn new(device: &wgpu::Device, scene: &SceneRenderer) -> IconTarget {
        let samples = scene.config.sample_count;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("icon ground"), source: wgpu::ShaderSource::Wgsl(crate::shaders::scene().into()) });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("icon ground layout"),
            bind_group_layouts: &[Some(&scene.frame_layout)],
            immediate_size: 0,
        });
        let ground = |fragment: &str, write_depth: bool, write_mask| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("icon ground"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_catcher"),
                buffers: &[wgpu::VertexBufferLayout { array_stride: 8, step_mode: wgpu::VertexStepMode::Instance, attributes: &wgpu::vertex_attr_array![0 => Float32x2] }],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: scene.config.depth_format,
                depth_write_enabled: Some(write_depth),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(fragment),
                targets: &[Some(wgpu::ColorTargetState { format: scene.config.color_format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("icon.wgsl"), source: wgpu::ShaderSource::Wgsl(compose_shader(samples > 1).into()) });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let texture = |sample_type, multisampled| wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled };
        let color = wgpu::TextureSampleType::Float { filterable: false };
        let uniform = wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None };
        let compose_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("icon compose layout"),
            entries: &[entry(0, texture(color, false)), entry(2, uniform), entry(3, texture(wgpu::TextureSampleType::Depth, samples > 1)), entry(5, texture(color, false))],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("icon compose layout"), bind_group_layouts: &[Some(&compose_layout)], immediate_size: 0 });
        let compose = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("icon compose"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_main"), buffers: &[], compilation_options: Default::default() },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_icon"),
                targets: &[Some(wgpu::ColorTargetState { format: crate::target::HDR_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        IconTarget {
            shadow: ground("fs_catcher", false, wgpu::ColorWrites::ALL),
            ground_depth: ground("fs_ground_depth", true, wgpu::ColorWrites::empty()),
            plane: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("icon ground plane"),
                size: 16,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            compose,
            compose_layout,
            frames: Vec::new(),
            set: InstanceSet::default(),
            instances: GrowBuffer::new(device, "icon instances", wgpu::BufferUsages::STORAGE, std::mem::size_of::<Instance>() as u64 * 64),
            visible: GrowBuffer::new(device, "icon visible", wgpu::BufferUsages::STORAGE, 1024),
        }
    }

    fn swap(&mut self, scene: &mut SceneRenderer) {
        std::mem::swap(&mut scene.set, &mut self.set);
        std::mem::swap(&mut scene.instances, &mut self.instances);
        std::mem::swap(&mut scene.visible_buf, &mut self.visible);
    }

    /// Index der Zielbilder für `size`.
    fn frame(&mut self, device: &wgpu::Device, samples: u32, size: u32) -> usize {
        if let Some(i) = self.frames.iter().position(|f| f.size == size) {
            return i;
        }
        let mut target = RenderTarget::new(device, [size; 2], samples);
        target.keep_samples = false;
        let texture = |label, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::target::HDR_FORMAT,
                usage,
                view_formats: &[],
            })
        };
        let black = texture("icon on black", wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING);
        let out = texture("icon", wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let black_view = black.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("icon compose"),
            layout: &self.compose_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(target.color_view()) },
                wgpu::BindGroupEntry { binding: 2, resource: target.blit_params().as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(target.depth_view()) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&black_view) },
            ],
        });
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("icon readback"),
            size: size as u64 * size as u64 * 8,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        self.frames.push(Frame { size, target, black, out, group, read });
        self.frames.len() - 1
    }
}

/// Bildhöhe, für die Texturen geladen werden: unabhängig von der gewünschten, sonst käme beim Speichern in voller Größe
/// neuer Bedarf dazu, nachdem die Vorschau längst fertig ist.
const DEMAND: u32 = 2048;

/// Nächste erlaubte Bildgröße: Beim Zurücklesen muss eine Zeile (8 Byte je Pixel) ein Vielfaches von 256 Byte sein.
fn aligned(size: u32, max: u32) -> u32 {
    size.clamp(32, max.min(8192)).next_multiple_of(32)
}

/// Was beim Zeichnen des Icons von der Szene beiseitegelegt wird.
struct Saved {
    settings: RenderSettings,
    day_probes: bool,
    lights: std::sync::Arc<Vec<crate::lights::LocalLight>>,
    lines: [Option<(wgpu::Buffer, u32)>; 2],
    viewport_height: u32,
    wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    debug_passes: Option<DebugPasses>,
    stats: RenderStats,
}

impl SceneRenderer {
    /// Zeichnet `instances` als quadratisches Icon mit `size` Pixeln Kantenlänge. `None`, wenn nichts davon sichtbar
    /// ist. LOD und Sichtweite spielen keine Rolle, es gilt immer die nächste Stufe.
    pub fn render_icon(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, icon: &mut IconTarget, instances: &[SceneInstance], v: &IconView, size: u32) -> Option<IconImage> {
        let list = self.icon_instances(instances);
        let points = self.icon_points(&list);
        if points.is_empty() {
            return None;
        }
        icon.set.set(&list, &self.mesh_spheres);
        let saved = self.swap_in(device, icon);
        let image = self.draw_icon(device, queue, icon, &points, v, size);
        self.swap_back(device, icon, saved);
        // Große Zielbilder belegen mehrere hundert Megabyte, das lohnt sich nur fürs Speichern.
        icon.frames.retain(|f| f.size <= 1024);
        image
    }

    fn set_icon_need(&mut self, need: Vec<f32>) {
        let changed = self.icon_need.len() != need.len() || self.icon_need.iter().zip(&need).any(|(a, b)| (a - b).abs() > 0.1 * a.max(*b));
        if changed {
            self.icon_need = need;
            self.icon_need_changed = true;
        }
    }

    /// Kein Icon mehr zu sehen: Texturen wieder nur nach dem Viewport laden.
    pub fn clear_icon(&mut self) {
        self.set_icon_need(Vec::new());
    }

    /// Sichtbare Instanzen in der nächsten LOD-Stufe, ohne Markierung der Auswahl.
    fn icon_instances(&self, instances: &[SceneInstance]) -> Vec<SceneInstance> {
        let shown = |i: &&SceneInstance| {
            i.visible && !i.hide_mesh && !i.shadow_only && !i.invalid_attributes
                && i.lod.is_none_or(|l| l.min <= 0.0)
                && self.passes.get(i.material as usize) != Some(&MaterialPass::Hidden)
                && (i.mesh.0 as usize) < self.meshes.len()
        };
        let clean = |i: &SceneInstance| SceneInstance { lod: None, clip_distance: f32::INFINITY, selected: false, highlight_hidden: false, ..*i };
        instances.iter().filter(shown).map(clean).collect()
    }

    /// Ecken der Hüllquader (Welt).
    fn icon_points(&self, instances: &[SceneInstance]) -> Vec<Vec3> {
        let mut out = Vec::with_capacity(instances.len() * 8);
        for i in instances {
            let m = &self.meshes[i.mesh.0 as usize];
            // Bei Merged Meshes umfasst der Quader alle Teile, die Kugel nur dieses.
            let (c, r) = (m.sphere.truncate(), Vec3::splat(m.sphere.w));
            let (lo, hi) = (m.bounds[0].max(c - r), m.bounds[1].min(c + r));
            if lo.cmpgt(hi).any() {
                continue;
            }
            out.extend((0..8).map(|k| {
                let pick = |bit: usize, a: f32, b: f32| if k >> bit & 1 == 0 { a } else { b };
                i.model.transform_point3(Vec3::new(pick(0, lo.x, hi.x), pick(1, lo.y, hi.y), pick(2, lo.z, hi.z)))
            }));
        }
        out.retain(|p| p.is_finite());
        out
    }

    fn swap_in(&mut self, device: &wgpu::Device, icon: &mut IconTarget) -> Saved {
        icon.swap(self);
        self.cull_dirty = true;
        // Spiegelungen und Umgebungslicht immer vom Standardbild, nicht von der Uhrzeit der Umgebungsvorschau
        let day_probes = std::mem::take(&mut self.day_probes);
        self.rebind_frame(device);
        Saved {
            settings: self.settings,
            day_probes,
            lights: std::mem::take(&mut self.lights),
            lines: [self.scene_lines.take(), self.overlay_lines.take()],
            viewport_height: self.viewport_height,
            wake: self.demand_wake.take(),
            debug_passes: self.debug_passes.take(),
            stats: self.stats,
        }
    }

    fn swap_back(&mut self, device: &wgpu::Device, icon: &mut IconTarget, s: Saved) {
        icon.swap(self);
        self.settings = s.settings;
        self.day_probes = s.day_probes;
        self.lights = s.lights;
        let [scene, overlay] = s.lines;
        (self.scene_lines, self.overlay_lines) = (scene, overlay);
        self.viewport_height = s.viewport_height;
        self.demand_wake = s.wake;
        self.debug_passes = s.debug_passes;
        self.stats = s.stats;
        self.icon_ground = None;
        self.cascade_proj = None;
        // Culling und Shadow Map gehören noch dem Icon
        self.cull_dirty = true;
        self.last_cull = None;
        self.shadow.valid = false;
        self.rebind_frame(device);
    }

    fn draw_icon(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, icon: &mut IconTarget, points: &[Vec3], v: &IconView, size: u32) -> Option<IconImage> {
        let user = self.settings;
        self.settings = RenderSettings {
            background: Background::Dark,
            show_grid: false,
            show_axes: false,
            show_terrain: false,
            show_foliage: false,
            show_decals: false,
            show_selection: false,
            ge_lighting: true,
            normal_map_directx: user.normal_map_directx,
            weather: [0.0; 4],
            ambient: v.ambient,
            sun_intensity: v.sun_intensity,
            sun_color: Vec3::ONE,
            sun_shadows: false,
            ..Default::default()
        };
        let ground = match v.ground {
            Some(y) => y,
            None => {
                let (camera, [bottom, top]) = side_view(points, v.yaw);
                let mut lowest = |w: &Window| {
                    let camera = CameraParams { proj: w.crop() * camera.proj, ..camera };
                    let row = self.icon_pass(device, queue, icon, &camera, PROBE).bounds()?[3] as f32 / PROBE as f32;
                    Some(w.max.y + (w.min.y - w.max.y) * row)
                };
                // Erst grob, dann eine Nahaufnahme der Unterkante: Eine Zeile des ganzen Bilds wäre bei großen
                // Objekten mehrere Zentimeter hoch.
                let y = lowest(&Window::FULL)?;
                let near = Window { min: Vec2::new(-1.0, y - 0.01), max: Vec2::new(1.0, y + 0.01) };
                let y = lowest(&near).unwrap_or(y);
                bottom + (top - bottom) * (y + 1.0) * 0.5
            }
        };
        let framing = Framing::new(v, points, ground);
        // Etwas tiefer als der Schatten, sonst flimmern Flächen, die genau auf dem Boden liegen.
        let below = ground - framing.far * 2e-4;
        queue.write_buffer(&icon.plane, 0, bytemuck::bytes_of(&[ground, v.shadow.unwrap_or(0.0).clamp(0.0, 1.0), below, 0.0]));
        self.icon_ground = Some(Catcher {
            shadow: v.shadow.map(|_| icon.shadow.clone()),
            depth: v.ground.map(|_| icon.ground_depth.clone()),
            plane: icon.plane.clone(),
        });
        if v.shadow.is_some() {
            self.settings.sun_shadows = true;
            self.settings.shadows = ShadowSettings {
                enabled: true,
                resolution: self.shadow.resolution.max(2048),
                // Die letzten 10 % der Reichweite blenden aus.
                distance: framing.far / 0.85,
                split_count: 1,
                extrusion: framing.far,
                ..Default::default()
            };
        }
        self.settings.sun_direction = framing.sun;
        self.cascade_proj = Some(framing.proj);
        // Zweimal einpassen: Das erste Bild zeigt den Inhalt oft klein, seine Pixel wären als Maß zu grob.
        let loose = self.icon_pass(device, queue, icon, &framing.camera(&Window::FULL), PROBE);
        let first = fit(v, &Window::FULL, &loose)?.grow(1.08);
        let closer = self.icon_pass(device, queue, icon, &framing.camera(&first), PROBE);
        let window = fit(v, &first, &closer)?;
        let camera = framing.camera(&window);
        let mut need = vec![0.0; self.passes.len()];
        let view = DemandView::new(&camera.proj, camera.position, DEMAND, false);
        self.set.texture_need(&view, 0..self.set.cull.len(), &self.meshes, &self.passes, &mut need);
        self.set_icon_need(need);
        let max = device.limits().max_texture_dimension_2d;
        Some(self.icon_pass(device, queue, icon, &camera, aligned(size, max)))
    }

    /// Ein Bild: vor Schwarz und vor Weiß zeichnen, zusammensetzen, zurücklesen.
    fn icon_pass(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, icon: &mut IconTarget, camera: &CameraParams, size: u32) -> IconImage {
        let k = icon.frame(device, self.config.sample_count, size);
        let f = &mut icon.frames[k];
        self.viewport_height = size;
        self.settings.clear_color = [0.0, 0.0, 0.0, 1.0];
        self.prepare(device, queue, camera, 0.0);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("icon") });
        self.render_shadows(&mut encoder);
        self.render(device, &mut encoder, &mut f.target);
        encoder.copy_texture_to_texture(f.target.color_texture().as_image_copy(), f.black.as_image_copy(), f.black.size());
        self.settings.clear_color = [1.0; 4];
        self.render(device, &mut encoder, &mut f.target);
        {
            let view = f.out.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("icon compose"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&icon.compose);
            pass.set_bind_group(0, &f.group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            f.out.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &f.read, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size * 8), rows_per_image: None } },
            f.out.size(),
        );
        queue.submit([encoder.finish()]);
        let slice = f.read.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r.is_ok()); });
        let mut pixels = Vec::with_capacity((size * size) as usize);
        let done = device.poll(wgpu::PollType::wait_indefinitely()).is_ok() && rx.try_recv() == Ok(true);
        if !done {
            tracing::error!("{}", t!("Icon not read back from the graphics card"));
        } else {
            let half = |b: &[u8]| half::f16::from_le_bytes([b[0], b[1]]).to_f32();
            pixels.extend(slice.get_mapped_range().chunks_exact(8).map(|p| [half(p), half(&p[2..]), half(&p[4..]), half(&p[6..])]));
        }
        if done {
            f.read.unmap();
        }
        pixels.resize((size * size) as usize, [0.0; 4]);
        IconImage { size: size as usize, pixels }
    }
}
