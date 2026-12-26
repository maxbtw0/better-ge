//! GPU-Teil der Sonnenschatten: Shadow-Map-Array (Depth32Float, eine Schicht je Kaskade), Kamera-Uniform und
//! Bind-Group je Kaskade, Depth-only-Pipelines (deckend, Alpha-Test, Impostor) und die Shadow-Pässe.
//! Mathematik und Kaskaden: [`crate::shadow`].

use crate::geometry::MeshRange;
use crate::material::MaterialPass;
use crate::math::{DrawCommand, Vertex};
use crate::renderer::{GrowBuffer, PipelineRun, ShaderManager, split_draws};
use crate::shadow::{Cascade, ShadowUniform, CASCADES};

pub const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Caster-Arten = Pipelines im Shadow-Pass: deckend, Alpha-Test, Impostor.
pub const SHADOW_KINDS: usize = 3;

/// Pipeline-Art eines Material-Passes im Shadow-Pass (`None` = wirft keinen Schatten: Blending).
pub fn shadow_kind(pass: MaterialPass) -> Option<usize> {
    match pass {
        MaterialPass::Opaque => Some(0),
        MaterialPass::Cutout => Some(1),
        MaterialPass::Impostor => Some(2),
        MaterialPass::Blend | MaterialPass::Water | MaterialPass::Hidden => None,
    }
}

pub(crate) struct TerrainShadow<'a> {
    pub pipeline: &'a wgpu::RenderPipeline,
    pub group: &'a wgpu::BindGroup,
    pub vertices: &'a wgpu::Buffer,
    pub indices: &'a wgpu::Buffer,
    pub ranges: &'a [std::ops::Range<u32>; CASCADES],
}

pub(crate) struct ShadowGpu {
    pub local_view: wgpu::TextureView,
    local_layers: Vec<wgpu::TextureView>,
    pub faces: Vec<crate::lights::Face>,
    pub local_draws: Vec<Vec<(usize, usize, DrawCommand)>>,
    pub local_dirty: bool,
    pub local_casters: crate::renderer::LocalCasters,
    /// Gruppe 0 der Shadow-Pipelines: Kamera, Instanzen, sichtbare Indizes (= Binding 0–2 des Frame-Layouts).
    pub layout: wgpu::BindGroupLayout,
    cams: Vec<wgpu::Buffer>,
    bind_groups: Vec<wgpu::BindGroup>,
    /// Schattendaten für die Empfänger (Frame-Binding 3).
    pub uniform: wgpu::Buffer,
    _texture: wgpu::Texture,
    /// Alle Kaskaden (Frame-Binding 4).
    pub array_view: wgpu::TextureView,
    layer_views: Vec<wgpu::TextureView>,
    /// Vergleichs-Sampler (Frame-Binding 5).
    pub cmp_sampler: wgpu::Sampler,
    pub resolution: u32,
    /// Index = Art; setzt der Renderer nach dem Anlegen.
    pub(crate) pipelines: Option<crate::renderer::Pending<Vec<wgpu::RenderPipeline>>>,
    /// Draws je Kaskade und Caster-Art (`first_instance` zeigt in den gemeinsamen Visible-Puffer).
    runs: [[Vec<PipelineRun>; SHADOW_KINDS]; CASCADES],
    pub draws: [[Vec<DrawCommand>; SHADOW_KINDS]; CASCADES],
    /// Kaskaden des aktuellen Frames (`None` = Schatten aus).
    pub cascades: Option<[Cascade; CASCADES]>,
    pub foliage: bool,
    /// Alle Draws hintereinander (Kaskade × Art) für `multi_draw_indexed_indirect`; `None` ohne
    /// `INDIRECT_FIRST_INSTANCE` (dann Einzel-Draws).
    indirect: Option<GrowBuffer>,
    /// Start (Draw-Index) je Kaskade × Art im Indirect-Puffer.
    indirect_start: [[u32; SHADOW_KINDS]; CASCADES],
    /// Shadow Map entspricht dem aktuellen Stand (Kamera, Caster, Materialien) → Pässe überspringen.
    pub valid: bool,
    /// Womit jede Kaskade zuletzt gezeichnet wurde (`None` = veraltet).
    rendered: [Option<Cascade>; CASCADES],
    /// Kaskaden (Bitmaske) mit geänderten Schattenwerfern, siehe [`outdated_now`].
    pub outdated: u32,
    /// Zuletzt wegen geänderter Schattenwerfer gezeichnete ferne Kaskade.
    last_far: usize,
    /// In diesem Frame neu zeichnen.
    pub redraw: [bool; CASCADES],
    /// Casterlisten in [`Self::draws`] vorhanden.
    pub listed: [bool; CASCADES],
}

/// Welche der geänderten Kaskaden (Bitmaske) in diesem Bild neu gezeichnet werden: nahe sofort, von mehreren fernen
/// (große, dreieckreiche Bereiche mit groben Schatten) reihum eine. Beim Ziehen von Objekten bleibt es so flüssig.
fn outdated_now(outdated: u32, last_far: &mut usize) -> u32 {
    const NEAR: usize = 2;
    let far = CASCADES - NEAR;
    let next = (1..=far).map(|i| NEAR + (*last_far + i) % far).find(|k| outdated & 1 << k != 0);
    if let Some(k) = next {
        *last_far = k - NEAR;
    }
    outdated & ((1 << NEAR) - 1) | next.map_or(0, |k| 1 << k)
}

#[test]
fn far_cascades_take_turns() {
    let mut last = 0;
    assert_eq!(outdated_now(0b0000, &mut last), 0);
    assert_eq!(outdated_now(0b0100, &mut last), 0b0100);
    let turns: Vec<u32> = (0..4).map(|_| outdated_now(0b1111, &mut last)).collect();
    assert_eq!(turns, [0b1011, 0b0111, 0b1011, 0b0111]);
}

fn make_texture(device: &wgpu::Device, res: u32, count: usize) -> (wgpu::Texture, wgpu::TextureView, Vec<wgpu::TextureView>) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shadow map"),
        size: wgpu::Extent3d { width: res, height: res, depth_or_array_layers: count as u32 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SHADOW_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let array = tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
    let layers = (0..count as u32)
        .map(|i| {
            tex.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: i,
                array_layer_count: Some(1),
                ..Default::default()
            })
        })
        .collect();
    (tex, array, layers)
}

impl ShadowGpu {
    fn pipeline(&self, kind: usize) -> &wgpu::RenderPipeline {
        &self.pipelines.as_ref().expect("Schatten-Pipelines")[kind]
    }

    pub(crate) fn group_draws(&mut self, visible: &[u32], slot: impl Fn(u32) -> usize) {
        for (lists, runs) in self.draws.iter_mut().zip(&mut self.runs) {
            for (kind, (list, run)) in lists.iter_mut().zip(runs).enumerate() {
                split_draws(list, run, visible, |p| if kind == 2 { 0 } else { slot(p) }, true);
            }
        }
    }

    pub(crate) fn mesh_pipelines(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, material_layout: &wgpu::BindGroupLayout, mesh_shader: &wgpu::ShaderModule, cache: Option<&wgpu::PipelineCache>) -> Vec<wgpu::RenderPipeline> {
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow pipeline layout"),
            bind_group_layouts: &[Some(layout), Some(material_layout)],
            immediate_size: 0,
        });
        let mk = |vs: &str, fs: Option<&str>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("shadow pipeline"),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: mesh_shader,
                    entry_point: Some(vs),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &Vertex::ATTRIBUTES,
                    }],
                    compilation_options: Default::default(),
                },
                // ohne Culling: einseitige Meshes werfen von beiden Seiten Schatten (geschlossene Hüllen dicht)
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: Some(depth_state()),
                multisample: wgpu::MultisampleState::default(),
                fragment: fs.map(|fs| wgpu::FragmentState { module: mesh_shader, entry_point: Some(fs), targets: &[], compilation_options: Default::default() }),
                multiview_mask: None,
                cache,
            })
        };
        vec![mk("vs_mesh", None), mk("vs_mesh", Some("fs_shadow_cutout")), mk("vs_billboard", Some("fs_shadow_billboard"))]
    }

    pub fn new(
        device: &wgpu::Device,
        layout: wgpu::BindGroupLayout,
        camera_size: u64,
    ) -> Self {
        let cams = (0..CASCADES + crate::lights::LOCAL_FACES)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("shadow camera"),
                    size: camera_size,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow uniform"),
            size: std::mem::size_of::<ShadowUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cmp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow compare sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let (texture, array_view, layer_views) = make_texture(device, 1, CASCADES);
        let (_, local_view, local_layers) = make_texture(device, 512, crate::lights::LOCAL_FACES);
        let indirect = device
            .features()
            .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
            .then(|| GrowBuffer::new(device, "shadow indirect", wgpu::BufferUsages::INDIRECT, 64 * 1024));
        Self {
            local_view, local_layers, faces: Vec::new(), local_draws: Vec::new(), local_dirty: false, local_casters: Default::default(),
            layout,
            cams,
            bind_groups: Vec::new(),
            uniform,
            _texture: texture,
            array_view,
            layer_views,
            cmp_sampler,
            resolution: 1,
            pipelines: None,
            draws: Default::default(),
            runs: Default::default(),
            cascades: None,
            foliage: false,
            indirect,
            indirect_start: [[0; SHADOW_KINDS]; CASCADES],
            valid: false,
            rendered: [None; CASCADES],
            outdated: 0,
            last_far: 0,
            redraw: [false; CASCADES],
            listed: [false; CASCADES],
        }
    }

    /// Wählt die Kaskaden für `wanted`: gezeichnete bleiben, solange sie den Blick abdecken und sich nichts an der
    /// Szene geändert hat. Setzt [`Self::cascades`] und [`Self::redraw`].
    pub fn select(&mut self, wanted: Option<[Cascade; CASCADES]>) {
        let Some(wanted) = wanted else {
            (self.cascades, self.redraw, self.outdated) = (None, [false; CASCADES], 0);
            return;
        };
        if !self.valid {
            self.rendered = [None; CASCADES];
        }
        let now = outdated_now(self.outdated, &mut self.last_far);
        for (k, r) in self.rendered.iter_mut().enumerate() {
            if now & 1 << k != 0 {
                *r = None;
            }
        }
        self.cascades = Some(std::array::from_fn(|k| {
            let kept = self.rendered[k].filter(|r| !(self.foliage && k < 2) && r.covers(&wanted[k]));
            self.redraw[k] = kept.is_none();
            if kept.is_none() {
                self.outdated &= !(1 << k);
            }
            kept.map_or(wanted[k], |r| Cascade { split_far: wanted[k].split_far, ..r })
        }));
    }

    /// Kaskaden, die der Schatten geänderter Instanzen treffen kann.
    pub fn drawn(&self) -> crate::renderer::DrawnCascades {
        self.rendered.map(|c| c.map(|c| (c.cull, c.min_caster_radius())))
    }

    /// Draw-Listen in den Indirect-Puffer schreiben (nach dem Culling).
    pub fn upload_draws(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let Some(buf) = &mut self.indirect else { return };
        let mut all: Vec<DrawCommand> = Vec::new();
        for k in 0..CASCADES {
            for t in 0..SHADOW_KINDS {
                self.indirect_start[k][t] = all.len() as u32;
                all.extend_from_slice(&self.draws[k][t]);
            }
        }
        if !all.is_empty() {
            buf.write_all(device, queue, bytemuck::cast_slice(&all));
        }
    }

    /// Shadow Map in der gewünschten Auflösung anlegen (1 = aus, Platzhalter). `true` → Frame-Bind-Group neu bauen.
    pub fn ensure_resolution(&mut self, device: &wgpu::Device, res: u32) -> bool {
        let res = res.clamp(1, device.limits().max_texture_dimension_2d);
        if res == self.resolution {
            return false;
        }
        let (t, a, l) = make_texture(device, res, CASCADES);
        self._texture = t;
        self.array_view = a;
        self.layer_views = l;
        self.resolution = res;
        self.valid = false;
        true
    }

    /// Bind-Groups der Kaskaden (nach Wachsen der Instanz-/Visible-Puffer neu bauen).
    pub fn rebind(&mut self, device: &wgpu::Device, instances: wgpu::BufferBinding<'_>, visible: &wgpu::Buffer) {
        self.bind_groups = self
            .cams
            .iter()
            .map(|cam| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("shadow frame bind group"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: cam.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Buffer(instances.clone()) },
                        wgpu::BindGroupEntry { binding: 2, resource: visible.as_entire_binding() },
                    ],
                })
            })
            .collect();
    }

    pub fn write_camera(&self, queue: &wgpu::Queue, k: usize, bytes: &[u8]) {
        queue.write_buffer(&self.cams[k], 0, bytes);
    }

    /// Rendert die Kaskaden, die [`Self::select`] als veraltet markiert hat (vor dem Hauptpass, im selben Encoder).
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        shaders: &ShaderManager,
        encoder: &mut wgpu::CommandEncoder,
        material_bg: &wgpu::BindGroup,
        vertices: &wgpu::Buffer,
        indices: &wgpu::Buffer,
        foliage: &crate::foliage_gpu::FoliageGpu,
        meshes: &[MeshRange],
        terrain: Option<TerrainShadow<'_>>,
    ) {
        if std::mem::take(&mut self.local_dirty) {
            for (k, draws) in self.local_draws.iter().enumerate() {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("local shadow"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.local_layers[k],
                        depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                pass.set_bind_group(0, &self.bind_groups[CASCADES+k], &[]);
                pass.set_bind_group(1, material_bg, &[]);
                pass.set_vertex_buffer(0, vertices.slice(..));
                pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                let mut last = None;
                for &(kind, slot, ref d) in draws {
                    if last != Some((kind,slot)) {
                        pass.set_pipeline(shaders.get(slot).map_or_else(|| self.pipeline(kind), |s| &s.shadow[kind]));
                        last = Some((kind,slot));
                    }
                    pass.draw_indexed(d.first_index..d.first_index+d.index_count, d.base_vertex, d.first_instance..d.first_instance+d.instance_count);
                }
            }
        }
        let Some(cascades) = self.cascades else { return };
        self.valid = true;
        for k in 0..CASCADES {
            if !std::mem::take(&mut self.redraw[k]) {
                continue;
            }
            self.rendered[k] = Some(cascades[k]);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.layer_views[k],
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind_groups[k], &[]);
            if let Some(t) = terrain.as_ref().filter(|t| !t.ranges[k].is_empty()) {
                pass.set_pipeline(t.pipeline);
                pass.set_bind_group(1, t.group, &[]);
                pass.set_vertex_buffer(0, t.vertices.slice(..));
                pass.set_index_buffer(t.indices.slice(..), wgpu::IndexFormat::Uint32);
                // Keine Schürzen an den Patch-Rändern.
                pass.draw_indexed(0..6 * crate::terrain::PATCH_QUADS.pow(2), 0, t.ranges[k].clone());
            }
            pass.set_bind_group(1, material_bg, &[]);
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
            for kind in 0..SHADOW_KINDS {
                for run in &self.runs[k][kind] {
                    pass.set_pipeline(shaders.get(run.slot).map_or_else(|| self.pipeline(kind), |s| &s.shadow[kind]));
                    let draws = &self.draws[k][kind][run.range.clone()];
                    if let Some(buf) = &self.indirect {
                        let start = self.indirect_start[k][kind] as usize + run.range.start;
                        let offset = (start * std::mem::size_of::<DrawCommand>()) as u64;
                        pass.multi_draw_indexed_indirect(&buf.buffer, offset, draws.len() as u32);
                    } else {
                        for d in draws {
                            pass.draw_indexed(d.first_index..d.first_index + d.index_count, d.base_vertex, d.first_instance..d.first_instance + d.instance_count);
                        }
                    }
                }
            }
            // Foliage nur in den beiden nahen Kaskaden (Instanzen gibt es nur im Kamera-Umkreis)
            if self.foliage && k < 2 {
                foliage.draw_shadow(&mut pass, material_bg, vertices, indices, meshes);
            }
        }
    }
}

/// Tiefenzustand der Shadow-Pipelines (Standard-Z: 0 = zur Sonne).
pub(crate) fn depth_state() -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: SHADOW_FORMAT,
        depth_write_enabled: Some(true),
        depth_compare: Some(wgpu::CompareFunction::LessEqual),
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState { constant: 0, slope_scale: 1.5, clamp: 0.0 },
    }
}
