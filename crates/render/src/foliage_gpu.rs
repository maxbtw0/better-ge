//! GPU-Seite der Foliage: Instanzpuffer (Slots der Zellen), Sichtbarkeitsliste, Teil-Tabelle, Pipelines.
//! Die Zellen-Logik (Erzeugen, LOD-Wahl) steht CPU-seitig in [`crate::foliage`].

use std::borrow::Cow;

use glam::{Mat4, Vec3};

use crate::culling::Frustum;
use crate::foliage::{FoliageDesc, FoliageDraw, FoliageField, FoliageGroup, FoliageInstance, FoliagePartGpu};
use crate::geometry::MeshRange;
use crate::math::Vertex;
use crate::renderer::{GrowBuffer, RendererConfig};
use crate::terrain::TerrainData;

/// Statistik der Foliage (Statusleiste/Overlay).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FoliageStats {
    /// Erzeugte Instanzen (alle Zellen im Umkreis).
    pub generated: u32,
    /// Gezeichnete Instanz-Teile (nach Frustum/LOD).
    pub visible: u32,
    pub cells: u32,
    /// Noch zu erzeugende Zellen.
    pub pending: u32,
    pub draws: u32,
    pub triangles: u64,
    /// Dauer Erzeugen + Sichtbarkeit im letzten Frame (ms).
    pub cpu_ms: f32,
}

struct Pipelines {
    /// Meshes, Billboards.
    color: [wgpu::RenderPipeline; 2],
    /// Tiefen-Durchlauf: Meshes, Billboards.
    depth: [wgpu::RenderPipeline; 2],
    /// Depth-only-Pipeline für den Shadow-Pass (Gruppe 0 = Shadow-Frame-Layout).
    shadow: wgpu::RenderPipeline,
}

pub(crate) struct FoliageGpu {
    layout: wgpu::BindGroupLayout,
    pipelines: crate::renderer::Pending<Pipelines>,
    instances: GrowBuffer,
    visible: GrowBuffer,
    parts: GrowBuffer,
    bind_group: wgpu::BindGroup,
    bind_dirty: bool,
    field: Option<FoliageField>,
    entries: Vec<[u32; 2]>,
    part_table: Vec<FoliagePartGpu>,
    /// (Draw, Billboard-Pipeline)
    draws: Vec<(FoliageDraw, bool)>,
    key: Option<(Mat4, Vec3, f32)>,
    pub dirty: bool,
    /// Zellen oder Gruppen haben sich geändert (Texturbedarf neu rechnen).
    pub need_changed: bool,
    pub stats: FoliageStats,
}

fn storage(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

impl FoliageGpu {
    pub fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        material_layout: &wgpu::BindGroupLayout,
        shadow_frame_layout: &wgpu::BindGroupLayout,
        config: &RendererConfig,
        bindless: bool,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("foliage layout"),
            entries: &[storage(0), storage(1), storage(2)],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("foliage pipeline layout"),
            bind_group_layouts: &[Some(frame_layout), Some(material_layout), Some(&layout)],
            immediate_size: 0,
        });
        let shadow_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("foliage shadow pipeline layout"),
            bind_group_layouts: &[Some(shadow_frame_layout), Some(material_layout), Some(&layout)],
            immediate_size: 0,
        });
        let (config, thread_device) = (*config, device.clone());
        let pipelines = crate::renderer::Pending::spawn(move || {
            let device = thread_device;
            let source = crate::shaders::foliage(bindless);
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("foliage.wgsl"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(&source)),
            });
            let mk = |vs: &str, fs: &str, depth_only: bool| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("foliage pipeline"),
                    layout: Some(&pl),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some(vs),
                        buffers: &[wgpu::VertexBufferLayout {
                            array_stride: std::mem::size_of::<Vertex>() as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &Vertex::ATTRIBUTES,
                        }],
                        compilation_options: Default::default(),
                    },
                    // Foliage-Shapes sind doppelseitig (doubleSided), Billboards zeigen zur Kamera
                    primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: config.depth_format,
                        depth_write_enabled: Some(depth_only),
                        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                        stencil: wgpu::StencilState::default(),
                        bias: wgpu::DepthBiasState::default(),
                    }),
                    multisample: wgpu::MultisampleState { count: config.sample_count, mask: !0, alpha_to_coverage_enabled: false },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(fs),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: config.color_format,
                            blend: None,
                            write_mask: if depth_only { wgpu::ColorWrites::empty() } else { wgpu::ColorWrites::ALL },
                        })],
                        compilation_options: Default::default(),
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            };
            let mk_shadow = || device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("foliage shadow pipeline"),
                layout: Some(&shadow_pl),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_foliage"),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &Vertex::ATTRIBUTES,
                    }],
                    compilation_options: Default::default(),
                },
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: Some(crate::shadow_gpu::depth_state()),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs_shadow_foliage"), targets: &[], compilation_options: Default::default() }),
                multiview_mask: None,
                cache: None,
            });
            let (mesh, (billboard, depth, shadow)) = std::thread::scope(|s| {
                let mesh = std::thread::Builder::new().stack_size(crate::gslc::STACK)
                    .spawn_scoped(s, || crate::renderer::cached(&device, "foliage", &source, &config, || mk("vs_foliage", "fs_foliage", false)))
                    .expect("Shader-Thread");
                let rest = crate::renderer::cached(&device, "foliage rest", &source, &config, || {
                    let depth = [mk("vs_foliage", "fs_foliage_depth", true), mk("vs_foliage_billboard", "fs_foliage_billboard_depth", true)];
                    (mk("vs_foliage_billboard", "fs_foliage_billboard", false), depth, mk_shadow())
                });
                (mesh.join().unwrap_or_else(|e| std::panic::resume_unwind(e)), rest)
            });
            Pipelines { color: [mesh, billboard], depth, shadow }
        });
        let instances = GrowBuffer::new(device, "foliage instances", wgpu::BufferUsages::STORAGE, 32 * 1024);
        let visible = GrowBuffer::new(device, "foliage visible", wgpu::BufferUsages::STORAGE, 8 * 1024);
        let parts = GrowBuffer::new(device, "foliage parts", wgpu::BufferUsages::STORAGE, 32 * 256);
        let bind_group = Self::make_bind_group(device, &layout, &instances, &visible, &parts);
        Self {
            layout,
            pipelines,
            instances,
            visible,
            parts,
            bind_group,
            bind_dirty: false,
            field: None,
            entries: Vec::new(),
            part_table: Vec::new(),
            draws: Vec::new(),
            key: None,
            dirty: true,
            need_changed: true,
            stats: FoliageStats::default(),
        }
    }

    fn make_bind_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, i: &GrowBuffer, v: &GrowBuffer, p: &GrowBuffer) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("foliage bind group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: i.buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: v.buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: p.buffer.as_entire_binding() },
            ],
        })
    }

    pub fn set_desc(&mut self, desc: Option<FoliageDesc>) {
        self.field = desc.map(FoliageField::new);
        self.entries.clear();
        self.draws.clear();
        self.dirty = true;
        self.stats = FoliageStats::default();
    }

    pub fn set_groups(&mut self, groups: Vec<FoliageGroup>) {
        if let Some(f) = &mut self.field {
            f.desc.groups = groups;
            self.dirty = true;
        }
    }

    pub fn field(&self) -> Option<&FoliageField> {
        self.field.as_ref()
    }

    /// Density-Map-Änderung übernehmen (siehe [`FoliageField::update_density`]).
    pub fn update_density(&mut self, source: &std::path::Path, rect: [usize; 4], value: &dyn Fn(usize, usize) -> u16) -> bool {
        let Some(f) = &mut self.field else { return false };
        let hit = f.update_density(source, rect, value);
        self.dirty |= hit;
        hit
    }

    /// Zellen im lokalen Rechteck `lo..hi` (m) verwerfen, z. B. nach Höhenänderung (Terrain-Pinsel).
    pub fn invalidate_rect(&mut self, lo: glam::Vec2, hi: glam::Vec2) {
        if let Some(f) = &mut self.field {
            if f.invalidate_rect(lo, hi) > 0 {
                self.dirty = true;
            }
        }
    }

    /// Zellen nachführen, Instanzen hochladen, Sichtbarkeit bei Kamera-/Datenänderung neu bauen.
    /// `materials(i)` → (darstellbar, Billboard).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        terrain: Option<&TerrainData>,
        enabled: bool,
        factor: f32,
        view_proj: Mat4,
        cam: Vec3,
        materials: &dyn Fn(u32) -> (bool, bool),
        meshes: &[MeshRange],
    ) {
        let (Some(field), Some(terrain), true) = (self.field.as_mut(), terrain, enabled) else {
            if !self.draws.is_empty() {
                self.draws.clear();
            }
            self.stats.visible = 0;
            self.stats.draws = 0;
            self.stats.triangles = 0;
            self.stats.pending = 0;
            return;
        };
        let t = std::time::Instant::now();
        let factor = factor.max(0.05);
        let up = field.update_cells(terrain, cam, factor);
        let changed = !up.added.is_empty() || !up.removed.is_empty();
        if up.repacked {
            // alles dicht neu hochladen
            let mut all = vec![FoliageInstance { pos: [0.0; 3], yaw: 0.0, width: 0.0, height: 0.0, group: 0, rand: 0.0 }; field.alloc.capacity as usize];
            for c in field.cells.values() {
                all[c.offset as usize..c.offset as usize + c.instances.len()].copy_from_slice(&c.instances);
            }
            self.bind_dirty |= self.instances.write_all(device, queue, bytemuck::cast_slice(&all));
        } else {
            for k in &up.added {
                let c = &field.cells[k];
                if !c.instances.is_empty() {
                    queue.write_buffer(&self.instances.buffer, c.offset as u64 * 32, bytemuck::cast_slice(&c.instances));
                }
            }
        }
        let key = (view_proj, cam, factor);
        self.need_changed |= changed || self.dirty;
        if changed || self.dirty || self.key != Some(key) {
            let frustum = Frustum::from_view_proj(view_proj);
            let mut draws = Vec::new();
            field.build_visible(&frustum, cam, factor, &|m| materials(m).0, &mut self.entries, &mut draws, &mut self.part_table);
            self.draws = draws.into_iter().map(|d| (d, materials(d.material).1)).collect();
            if !self.entries.is_empty() {
                self.bind_dirty |= self.visible.write_all(device, queue, bytemuck::cast_slice(&self.entries));
            }
            if !self.part_table.is_empty() {
                self.bind_dirty |= self.parts.write_all(device, queue, bytemuck::cast_slice(&self.part_table));
            }
            self.key = Some(key);
            self.dirty = false;
            self.stats.visible = self.entries.len() as u32;
            self.stats.draws = self.draws.len() as u32;
            self.stats.triangles = self
                .draws
                .iter()
                .map(|(d, _)| meshes.get(d.mesh.0 as usize).map_or(0, |m| m.index_count as u64 / 3) * d.count as u64)
                .sum();
        }
        if self.bind_dirty {
            self.bind_group = Self::make_bind_group(device, &self.layout, &self.instances, &self.visible, &self.parts);
            self.bind_dirty = false;
        }
        self.stats.generated = field.instance_count() as u32;
        self.stats.cells = field.cells.len() as u32;
        self.stats.pending = field.pending as u32;
        self.stats.cpu_ms = t.elapsed().as_secs_f32() * 1e3;
    }

    /// Tiefe der Foliage vor allem anderen: Danach beleuchtet die GPU weder verdeckte Pflanzen noch Boden und Objekte
    /// hinter ihnen. Dichter Bewuchs überdeckt sich sonst vielfach.
    pub fn draw_depth(&self, pass: &mut wgpu::RenderPass<'_>, material_bg: &wgpu::BindGroup, vertices: &wgpu::Buffer, indices: &wgpu::Buffer, meshes: &[MeshRange]) {
        self.draw_with(|| self.pipelines.depth.each_ref(), pass, material_bg, vertices, indices, meshes);
    }

    /// Zeichnet die Foliage; braucht [`Self::draw_depth`] im selben Pass.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, material_bg: &wgpu::BindGroup, vertices: &wgpu::Buffer, indices: &wgpu::Buffer, meshes: &[MeshRange]) {
        self.draw_with(|| self.pipelines.color.each_ref(), pass, material_bg, vertices, indices, meshes);
    }

    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// `pipelines`: Meshes, Billboards. Gruppe 0 (Frame) ist bereits gesetzt.
    pub fn draw_with<'a>(&self, pipelines: impl FnOnce() -> [&'a wgpu::RenderPipeline; 2], pass: &mut wgpu::RenderPass<'_>, material_bg: &wgpu::BindGroup, vertices: &wgpu::Buffer, indices: &wgpu::Buffer, meshes: &[MeshRange]) {
        if self.draws.is_empty() {
            return;
        }
        pass.set_bind_group(1, material_bg, &[]);
        pass.set_bind_group(2, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        for (pipeline, billboard) in pipelines().into_iter().zip([false, true]) {
            pass.set_pipeline(pipeline);
            for (d, _) in self.draws.iter().filter(|(_, b)| *b == billboard) {
                let Some(m) = meshes.get(d.mesh.0 as usize) else { continue };
                if m.index_count == 0 {
                    continue;
                }
                pass.draw_indexed(m.first_index..m.first_index + m.index_count, m.base_vertex, d.first..d.first + d.count);
            }
        }
    }

    /// Foliage (ohne Billboards) in eine Shadow-Map-Kaskade; Gruppe 0 ist bereits gesetzt.
    pub fn draw_shadow(&self, pass: &mut wgpu::RenderPass<'_>, material_bg: &wgpu::BindGroup, vertices: &wgpu::Buffer, indices: &wgpu::Buffer, meshes: &[MeshRange]) {
        if self.draws.iter().all(|(_, b)| *b) {
            return;
        }
        pass.set_pipeline(&self.pipelines.shadow);
        pass.set_bind_group(1, material_bg, &[]);
        pass.set_bind_group(2, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        for (d, _) in self.draws.iter().filter(|(_, b)| !*b) {
            let Some(m) = meshes.get(d.mesh.0 as usize) else { continue };
            if m.index_count > 0 {
                pass.draw_indexed(m.first_index..m.first_index + m.index_count, m.base_vertex, d.first..d.first + d.count);
            }
        }
    }
}
