//! GPU-Teil der terrainDecal-Projektion (siehe [`crate::decal`]): Vertexpuffer aller Decals, LOD-Karte,
//! Pipeline (Alpha-Blending, kein Tiefenschreiben, Tiefen-Bias), Culling und Zeichnen nach dem Terrain.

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
    pipeline: wgpu::RenderPipeline,
    vbuf: Option<wgpu::Buffer>,
    ranges: Vec<DecalRange>,
    /// (erster Vertex, Anzahl, Instanz-Index) in Zeichenreihenfolge.
    draws: Vec<(u32, u32, u32)>,
    lod_tex: Option<(wgpu::Texture, u32)>,
    lod_data: Vec<u8>,
    bind_group: Option<wgpu::BindGroup>,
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
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("decal.wgsl"),
            source: wgpu::ShaderSource::Wgsl(Cow::Owned(crate::shaders::decal(bindless))),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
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
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { layout, pipeline, vbuf: None, ranges: Vec::new(), draws: Vec::new(), lod_tex: None, lod_data: Vec::new(), bind_group: None }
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

    /// Ersetzt alle Decals (Zeichenreihenfolge: `layer`, dann `height` aufsteigend, sonst Reihenfolge der Liste).
    pub fn set_decals(&mut self, device: &wgpu::Device, terrain: Option<&TerrainData>, decals: &[TerrainDecal]) {
        self.ranges.clear();
        self.draws.clear();
        self.vbuf = None;
        let Some(t) = terrain else { return };
        let mut order: Vec<usize> = (0..decals.len()).filter(|&i| !decals[i].vertices.is_empty()).collect();
        order.sort_by(|&a, &b| decals[a].layer.cmp(&decals[b].layer).then(decals[a].height.total_cmp(&decals[b].height)));
        let mut all: Vec<DecalVertex> = Vec::with_capacity(order.iter().map(|&i| decals[i].vertices.len()).sum());
        for i in order {
            let d = &decals[i];
            let bounds = d.bounds();
            self.ranges.push(DecalRange {
                slot: d.slot, first: all.len() as u32, count: d.vertices.len() as u32, sphere: bounds.sphere(t),
                order: i, layer: d.layer, height: d.height, bounds, samples: d.samples.clone(),
            });
            all.extend_from_slice(&d.vertices);
        }
        if !all.is_empty() {
            use wgpu::util::DeviceExt;
            self.vbuf = Some(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("terrain decal vertices"),
                contents: bytemuck::cast_slice(&all),
                usage: wgpu::BufferUsages::VERTEX,
            }));
        }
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
        if reorder {
            self.ranges.sort_unstable_by(|a, b| {
                a.layer.cmp(&b.layer).then(a.height.total_cmp(&b.height)).then(a.order.cmp(&b.order))
            });
        }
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
