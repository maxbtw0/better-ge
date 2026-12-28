//! GPU-Teil der terrainDecal-Projektion (siehe [`crate::decal`]): Vertexpuffer aller Decals, LOD-Karte,
//! Pipeline (Alpha-Blending, kein Tiefenschreiben, Tiefen-Bias), Culling und Zeichnen nach dem Terrain.

use rayon::prelude::*;

use std::borrow::Cow;

use glam::{Vec3, Vec4};

use crate::culling::{within_view_distance, Frustum, LodRange};
use crate::decal::{DecalVertex, TerrainDecal};
use crate::terrain::{TerrainChunk, TerrainData};

/// Tiefen-Bias der Decals (Reverse-Z: positiv = zur Kamera). Die Geometrie liegt in denselben Ebenen wie das
/// Terrain; der Bias verhindert nur Rundungs-Z-Fighting.
const DEPTH_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState { constant: 8, slope_scale: 2.0, clamp: 0.0 };

#[derive(Debug)]
struct DecalRange {
    order: usize,
    layer: i32,
    height: f32,
    bounds: crate::decal::DecalBounds,
    samples: Vec<Vec3>,
    slot: u32,
    first: u32,
    count: u32,
    capacity: u32,
    sphere: Vec4,
}

/// Culling-Informationen des Slots, zu dem ein Decal gehört.
pub(crate) struct SlotCull {
    /// Index in den Instanz-Storage-Buffer.
    pub gpu_index: u32,
    pub visible: bool,
    pub clip_distance: f32,
    pub lod: Option<LodRange>,
}

pub(crate) struct DecalGpu {
    layout: wgpu::BindGroupLayout,
    pipeline: crate::renderer::Pending<wgpu::RenderPipeline>,
    vbuf: Option<wgpu::Buffer>,
    used: u64,
    ranges: Vec<DecalRange>,
    /// (erster Vertex, Anzahl, Instanz-Index) in Zeichenreihenfolge.
    draws: Vec<(u32, u32, u32)>,
    lod_tex: Option<(wgpu::Texture, u32)>,
    lod_data: Vec<u8>,
    bind_group: Option<wgpu::BindGroup>,
}

/// Platz für eine Projektion mit `count` Vertices: Beim Ziehen über das Terrain schwankt die Zahl, mit etwas Reserve
/// behält sie ihren Bereich.
fn reserve(count: u32) -> u32 {
    count + count / 2 + 6
}

impl DecalGpu {
    pub fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        material_layout: &wgpu::BindGroupLayout,
        config: &crate::RendererConfig,
        bindless: bool,
        terrain_uniform_size: u64,
    ) -> Self {
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Uint,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("decal layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(terrain_uniform_size),
                    },
                    count: None,
                },
                tex(1),
                tex(2),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("decal pipeline layout"),
            bind_group_layouts: &[Some(frame_layout), Some(material_layout), Some(&layout)],
            immediate_size: 0,
        });
        let (device, config) = (device.clone(), *config);
        let pipeline = crate::renderer::Pending::spawn(move || {
            let source = crate::shaders::decal(bindless);
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("decal.wgsl"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(&source)),
            });
            crate::renderer::cached(&device, "decal", &source, &config, || device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("decal pipeline"),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_decal"),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<DecalVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Uint32, 1 => Unorm16x2, 2 => Float32x2, 3 => Snorm8x4, 4 => Float16x4],
                    }],
                    compilation_options: Default::default(),
                },
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: config.depth_format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: DEPTH_BIAS,
                }),
                multisample: wgpu::MultisampleState { count: config.sample_count, mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_decal"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: config.color_format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            }))
        });
        Self { layout, pipeline, vbuf: None, used: 0, ranges: Vec::new(), draws: Vec::new(), lod_tex: None, lod_data: Vec::new(), bind_group: None }
    }

    /// Neues Terrain: LOD-Karte und Bind-Group anlegen (bzw. verwerfen).
    pub fn set_terrain(&mut self, device: &wgpu::Device, terrain: Option<(&TerrainData, &wgpu::Buffer, &wgpu::TextureView)>) {
        self.bind_group = None;
        self.lod_tex = None;
        self.lod_data.clear();
        let Some((t, uniform, heights)) = terrain else { return };
        let n = t.lod_blocks();
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("terrain lod map"),
            size: wgpu::Extent3d { width: n, height: n, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        self.bind_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("decal bind group"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(heights) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&view) },
            ],
        }));
        self.lod_tex = Some((tex, n));
    }

    /// Ersetzt alle Decals (Zeichenreihenfolge wie im GE: `height` aufsteigend, bei gleicher Höhe `layer`, sonst Reihenfolge der Liste).
    pub fn set_decals(&mut self, device: &wgpu::Device, terrain: Option<&TerrainData>, decals: &[TerrainDecal]) {
        self.ranges.clear();
        self.draws.clear();
        self.vbuf = None;
        self.used = 0;
        let Some(t) = terrain else { return };
        let size = std::mem::size_of::<DecalVertex>() as u64;
        let bytes = decals.iter().map(|d| d.vertices.len() as u64 * size).sum::<u64>();
        if bytes == 0 { return; }
        // Direkt in den gemappten Puffer schreiben, ohne zweite CPU-Liste.
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain decal vertices"),
            size: bytes,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: true,
        });
        {
            let mut view = buffer.slice(..).get_mapped_range_mut();
            for (order, d) in decals.iter().enumerate().filter(|(_, d)| !d.vertices.is_empty()) {
                let first = (self.used / size) as u32;
                let data = bytemuck::cast_slice(&d.vertices);
                view.slice(self.used as usize..self.used as usize + data.len()).copy_from_slice(data);
                self.used += data.len() as u64;
                let bounds = d.bounds();
                self.ranges.push(DecalRange {
                    slot: d.slot, first, count: d.vertices.len() as u32, capacity: d.vertices.len() as u32,
                    sphere: bounds.sphere(t), order, layer: d.layer, height: d.height, bounds, samples: d.samples.clone(),
                });
            }
        }
        buffer.unmap();
        self.vbuf = Some(buffer);
        self.sort_ranges();
    }

    fn sort_ranges(&mut self) {
        self.ranges.sort_unstable_by(|a, b| {
            a.height.total_cmp(&b.height).then(a.layer.cmp(&b.layer)).then(a.order.cmp(&b.order)).then(a.slot.cmp(&b.slot))
        });
    }

    /// Ersetzt nur bewegte oder neu geladene Projektionen. Bei starker
    /// Fragmentierung übernimmt der Aufrufer einen kompakten Neuaufbau.
    pub fn patch(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, t: &TerrainData,
                 decals: Vec<TerrainDecal>, order: impl Fn(u32) -> usize) -> bool {
        let size = std::mem::size_of::<DecalVertex>() as u64;
        let positions: std::collections::HashMap<_, _> = self.ranges.iter().enumerate().map(|(i,r)| (r.slot, i)).collect();
        let mut seen = std::collections::HashSet::new();
        if decals.iter().any(|d| !seen.insert(d.slot)) { return false; }
        let mut live: u64 = self.ranges.iter().map(|r| r.count as u64 * size).sum();
        let mut needed = self.used;
        for d in &decals {
            let old = positions.get(&d.slot).map(|&i| &self.ranges[i]);
            let n = d.vertices.len() as u64;
            live = live - old.map_or(0, |r| r.count as u64) * size + n * size;
            if n > old.map_or(0, |r| r.capacity as u64) { needed += reserve(n as u32) as u64 * size; }
        }
        let max = device.limits().max_buffer_size;
        if needed > max || needed.saturating_sub(live) > (live / 3).max(4 << 20) { return false; }
        if needed > self.vbuf.as_ref().map_or(0, |b| b.size()) {
            let new = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("terrain decal vertices"),
                size: ((needed + needed / 4 + 255) & !255).min(max & !3),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            if let Some(old) = &self.vbuf {
                let mut enc = device.create_command_encoder(&Default::default());
                enc.copy_buffer_to_buffer(old, 0, &new, 0, self.used);
                queue.submit([enc.finish()]);
            }
            self.vbuf = Some(new);
        }
        let bounds: Vec<_> = decals.par_iter().map(|d| (!d.vertices.is_empty()).then(|| { let b = d.bounds(); (b.sphere(t), b) })).collect();
        for (d, bounds) in decals.into_iter().zip(bounds) {
            let old = positions.get(&d.slot).copied();
            let count = d.vertices.len() as u32;
            let Some((sphere, bounds)) = bounds else {
                if let Some(i) = old { self.ranges[i].count = 0; }
                continue;
            };
            let (first, capacity) = match old.map(|i| &self.ranges[i]) {
                Some(r) if r.capacity >= count => (r.first, r.capacity),
                _ => {
                    let first = (self.used / size) as u32;
                    let capacity = reserve(count);
                    self.used += size * capacity as u64;
                    (first, capacity)
                }
            };
            queue.write_buffer(self.vbuf.as_ref().unwrap(), first as u64 * size, bytemuck::cast_slice(&d.vertices));
            let range = DecalRange { first, count, capacity, order: 0, slot: d.slot, sphere,
                layer: d.layer, height: d.height, bounds, samples: d.samples };
            if let Some(i) = old { self.ranges[i] = range; } else { self.ranges.push(range); }
        }
        self.ranges.retain(|r| r.count > 0);
        for r in &mut self.ranges { r.order = order(r.slot); }
        self.sort_ranges();
        self.draws.clear();
        true
    }

    /// Der Shader liest Höhen direkt. Die unveränderten Dreiecke bleiben im GPU-Puffer.
    pub fn refresh_heights(&mut self, t: &TerrainData, rect: [u32; 4]) {
        let mut reorder = false;
        for r in &mut self.ranges {
            if !r.bounds.intersects(rect) { continue; }
            r.sphere = r.bounds.sphere(t);
            let height = crate::decal::sample_height(t, &r.samples);
            reorder |= r.height != height;
            r.height = height;
        }
        if reorder { self.sort_ranges(); }
    }

    /// LOD-Karte aus der aktuellen Chunk-Auswahl hochladen (nur bei Änderung).
    pub fn update_lod(&mut self, queue: &wgpu::Queue, t: &TerrainData, chunks: &[TerrainChunk]) {
        let Some((tex, n)) = &self.lod_tex else { return };
        let mut data = Vec::new();
        crate::decal::lod_map(t, chunks, &mut data);
        if data == self.lod_data {
            return;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(*n), rows_per_image: Some(*n) },
            wgpu::Extent3d { width: *n, height: *n, depth_or_array_layers: 1 },
        );
        self.lod_data = data;
    }

    /// Sichtbare Decals bestimmen.
    pub fn cull(&mut self, frustum: &Frustum, cam: Vec3, use_view_distance: bool, slot: impl Fn(u32) -> Option<SlotCull>) {
        self.draws.clear();
        for r in &self.ranges {
            let Some(c) = slot(r.slot) else { continue };
            if !c.visible {
                continue;
            }
            let clip = if use_view_distance { c.clip_distance } else { f32::INFINITY };
            if !within_view_distance(r.sphere, clip, c.lod.as_ref(), cam) || !frustum.intersects_sphere(r.sphere.truncate(), r.sphere.w) {
                continue;
            }
            self.draws.push((r.first, r.count, c.gpu_index));
        }
    }

    /// (Decals gesamt, gezeichnet, Dreiecke gezeichnet)
    pub fn stats(&self) -> (u32, u32, u64) {
        (self.ranges.len() as u32, self.draws.len() as u32, self.draws.iter().map(|d| d.1 as u64 / 3).sum())
    }

    /// Zeichnet die Decals (nach dem Terrain). Gruppe 0 (Frame) muss gesetzt sein.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, material_bind_group: &wgpu::BindGroup) {
        let (Some(vb), Some(bg)) = (&self.vbuf, &self.bind_group) else { return };
        if self.draws.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(1, material_bind_group, &[]);
        pass.set_bind_group(2, bg, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        for &(first, count, inst) in &self.draws {
            pass.draw(first..first + count, inst..inst + 1);
        }
    }
}
