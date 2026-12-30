//! Offscreen-Renderziel (HDR-Farbe + MSAA + Reverse-Z-Tiefe) und Blit ins Ausgabebild.
//!
//! Der Viewport rendert immer in ein eigenes Ziel; das Ergebnis wird anschließend per
//! [`Blitter`] in einen beliebigen Pass (z. B. den egui-Pass) kopiert. So ist der Renderer
//! unabhängig vom Framebuffer-Format/MSAA/Tiefenpuffer der UI.

use std::borrow::Cow;

pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub const DEFAULT_MSAA: u32 = 4;
/// Clear-Wert für Reverse-Z (0 = unendlich weit weg).
pub const DEPTH_CLEAR: f32 = 0.0;

struct WaterInput {
    color: wgpu::Texture,
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

pub struct RenderTarget {
    size: [u32; 2],
    sample_count: u32,
    msaa_color: Option<wgpu::TextureView>,
    /// Die Einzelwerte der Kantenglättung nach dem Pass behalten (Quad-Überzeichnung liest sie im Blit).
    pub(crate) keep_samples: bool,
    resolved: wgpu::Texture,
    resolved_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    water_input: Option<WaterInput>,
    /// Parameter des Blits ([`BlitUniform`]); schreibt [`crate::SceneRenderer::render`] aus den RenderSettings.
    blit_params: wgpu::Buffer,
    /// Erhöht sich bei jeder Neuanlage (damit abhängige Bind-Groups neu gebaut werden).
    generation: u64,
}

/// Uniform des Blits (Layout = `BlitParams` in blit.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct BlitUniform {
    pub inv_proj: [[f32; 4]; 4],
    /// xy = Mittelpunkt der Pixel-Lupe (Pixel im Zielbild), z = Radius (Pixel), w = Vergrößerung.
    pub magnifier: [f32; 4],
    /// x = Debug-Ansicht aktiv (kein Tonemapping), y = Lupe aktiv, z = Kontaktverschattung (1 = im Bild, 2 = nur
    /// die Verdeckung), w = Zählansicht (1 = Überzeichnung, 2 = Dreiecke je 2×2 Pixel).
    pub flags: [f32; 4],
    /// Umgebungsvorschau: x = aktiv, y = Belichtungsfaktor, z = Grenze der Schatten, w = Beginn der Lichter.
    pub env: [f32; 4],
    pub grading: [[f32; 4]; 12],
}

impl RenderTarget {
    pub fn new(device: &wgpu::Device, size: [u32; 2], sample_count: u32) -> Self {
        let size = [size[0].max(1), size[1].max(1)];
        let extent = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 };
        let tex = |label: &str, format, samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: extent,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let resolved = tex(
            "viewport color",
            HDR_FORMAT,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        );
        let msaa_color = (sample_count > 1).then(|| {
            tex("viewport color msaa", HDR_FORMAT, sample_count, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING)
                .create_view(&Default::default())
        });
        let depth = tex("viewport depth", DEPTH_FORMAT, sample_count, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING);
        Self {
            size,
            sample_count,
            msaa_color,
            keep_samples: false,
            resolved_view: resolved.create_view(&Default::default()),
            resolved,
            depth_view: depth.create_view(&Default::default()),
            water_input: None,
            blit_params: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("blit params"),
                size: std::mem::size_of::<BlitUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            generation: 0,
        }
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn color_texture(&self) -> &wgpu::Texture {
        &self.resolved
    }

    pub fn color_view(&self) -> &wgpu::TextureView {
        &self.resolved_view
    }

    pub(crate) fn depth_view(&self) -> &wgpu::TextureView {
        &self.depth_view
    }

    pub(crate) fn color_samples(&self) -> &wgpu::TextureView {
        self.msaa_color.as_ref().unwrap_or(&self.resolved_view)
    }

    /// Uniform-Puffer des Blits ([`BlitUniform`]).
    pub fn blit_params(&self) -> &wgpu::Buffer {
        &self.blit_params
    }

    /// Passt die Größe an; `true`, wenn neu angelegt wurde.
    pub fn ensure_size(&mut self, device: &wgpu::Device, size: [u32; 2]) -> bool {
        let size = [size[0].max(1), size[1].max(1)];
        if size == self.size {
            return false;
        }
        let generation = self.generation + 1;
        *self = Self::new(device, size, self.sample_count);
        self.generation = generation;
        true
    }

    pub(crate) fn begin_opaque_pass<'e>(&self, encoder: &'e mut wgpu::CommandEncoder, clear: [f64; 4], keep: bool) -> wgpu::RenderPass<'e> {
        let resolve = if keep { &self.water_input.as_ref().expect("Wasserressourcen vor dem opaken Pass").view } else { &self.resolved_view };
        self.begin_viewport_pass(encoder, wgpu::LoadOp::Clear(wgpu::Color { r: clear[0], g: clear[1], b: clear[2], a: clear[3] }), resolve, false, keep)
    }

    pub(crate) fn begin_water_pass<'e>(&self, encoder: &'e mut wgpu::CommandEncoder) -> wgpu::RenderPass<'e> {
        self.begin_viewport_pass(encoder, wgpu::LoadOp::Load, &self.resolved_view, true, false)
    }

    fn begin_viewport_pass<'e>(
        &self, encoder: &'e mut wgpu::CommandEncoder, load: wgpu::LoadOp<wgpu::Color>,
        resolve: &wgpu::TextureView, read_only_depth: bool, keep: bool,
    ) -> wgpu::RenderPass<'e> {
        let (view, resolve_target) = match &self.msaa_color {
            Some(msaa) => (msaa, Some(resolve)),
            None => (&self.resolved_view, None),
        };
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("viewport pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations {
                    load,
                    store: if keep || self.keep_samples || resolve_target.is_none() { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth_view,
                depth_ops: (!read_only_depth).then_some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                    // Auch ohne Wasser liest der Blit die Tiefe für Kontaktverschattung.
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }

    /// Bei MSAA löst der opake Pass direkt in die Szenenfarbe für den Wasserpass auf.
    pub(crate) fn prepare_water_inputs(&mut self, device: &wgpu::Device, layout: &wgpu::BindGroupLayout) {
        self.water_input.get_or_insert_with(|| {
            let usage = if self.msaa_color.is_some() {
                wgpu::TextureUsages::RENDER_ATTACHMENT
            } else {
                wgpu::TextureUsages::COPY_DST
            };
            let color = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("water refraction color"),
                size: self.resolved.size(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: HDR_FORMAT,
                usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = color.create_view(&Default::default());
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("water scene inputs"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.depth_view) },
                ],
            });
            WaterInput { color, view, bind_group }
        });
    }

    pub(crate) fn water_inputs(&self, encoder: &mut wgpu::CommandEncoder) -> &wgpu::BindGroup {
        let input = self.water_input.as_ref().expect("Wasserressourcen vor dem Wasserpass");
        if self.msaa_color.is_none() {
            encoder.copy_texture_to_texture(self.resolved.as_image_copy(), input.color.as_image_copy(), input.color.size());
        }
        &input.bind_group
    }
}

/// Kopiert ein [`RenderTarget`] (HDR) mit Tonemapping in einen Pass mit beliebigem Farbformat.
pub struct Blitter {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

impl Blitter {
    /// `target_format`: Format des Ziel-Passes; `sample_count`: dessen MSAA-Stufe.
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat, sample_count: u32, source: &RenderTarget) -> Self {
        let msaa = source.sample_count > 1;
        let code = concat!(include_str!("shaders/tonemap.wgsl"), include_str!("shaders/blit.wgsl"));
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blit.wgsl"),
            source: wgpu::ShaderSource::Wgsl(if msaa { Cow::Borrowed(code) } else {
                Cow::Owned(code.replace("texture_depth_multisampled_2d", "texture_depth_2d").replace("texture_multisampled_2d", "texture_2d"))
            }),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blit layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: msaa,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: msaa,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<BlitUniform>() as u64),
                    },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("blit pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("blit pipeline"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState { count: sample_count.max(1), mask: !0, alpha_to_coverage_enabled: false },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(if target_format.is_srgb() { "fs_linear_target" } else { "fs_gamma_target" }),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("blit sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self { pipeline, layout, sampler }
    }

    pub fn bind_group(&self, device: &wgpu::Device, target: &RenderTarget) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blit bind group"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(target.color_view()) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: target.blit_params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&target.depth_view) },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(target.msaa_color.as_ref().unwrap_or(&target.resolved_view)),
                },
            ],
        })
    }

    /// Zeichnet ein Fullscreen-Dreieck in den aktuell gesetzten Viewport des Passes.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, bind_group: &wgpu::BindGroup) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
