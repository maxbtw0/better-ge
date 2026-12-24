//! Zusatz-Pipelines für Debug-Ansichten, die Dreiecke bzw. Pixeldurchläufe zählen. Sie entstehen erst beim ersten
//! Einschalten der Ansicht und zeichnen statt der Material-Pipelines (ohne Vertex-Animation der Shader).
use super::{CullVariant, DebugView, MaterialPass, RendererConfig, Vertex};
use std::borrow::Cow;

/// Art des Zusatzpasses, Wert = `OVERDRAW_KIND` im Shader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PassKind {
    TriangleDensity = 0,
    Quads = 1,
    ZPass = 2,
}

impl PassKind {
    pub fn of(view: DebugView, device: &wgpu::Device) -> Option<Self> {
        let kind = match view {
            DebugView::TriangleDensity if device.limits().max_inter_stage_shader_variables >= crate::textures::DENSITY_VARYINGS => Self::TriangleDensity,
            DebugView::QuadOverdraw => Self::Quads,
            DebugView::ZPassOverdraw => Self::ZPass,
            _ => return None,
        };
        device.features().contains(kind.feature()).then_some(kind)
    }

    /// Dafür nötige GPU-Fähigkeit.
    pub fn feature(self) -> wgpu::Features {
        match self {
            Self::TriangleDensity => wgpu::Features::SHADER_BARYCENTRICS,
            Self::Quads => wgpu::Features::PRIMITIVE_INDEX,
            Self::ZPass => wgpu::Features::empty(),
        }
    }
}

pub(crate) struct DebugPasses {
    pub kind: PassKind,
    /// Index = [`super::draw_list_index`]; durchsichtige Flächen nur bei der Dreiecksdichte.
    pub meshes: Vec<Option<wgpu::RenderPipeline>>,
    pub terrain: wgpu::RenderPipeline,
    /// Meshes, Billboards
    pub foliage: [wgpu::RenderPipeline; 2],
}

pub(crate) struct Layouts<'a> {
    pub frame: &'a wgpu::BindGroupLayout,
    pub material: &'a wgpu::BindGroupLayout,
    pub terrain: &'a wgpu::BindGroupLayout,
    pub foliage: &'a wgpu::BindGroupLayout,
}

impl DebugPasses {
    pub fn new(device: &wgpu::Device, config: RendererConfig, bindless: bool, kind: PassKind, layouts: Layouts) -> Self {
        let module = |source: String| device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Debug-Zusatzpass"),
            source: wgpu::ShaderSource::Wgsl(Cow::Owned(source)),
        });
        let layout = |groups: &[Option<&wgpu::BindGroupLayout>]| device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Debug-Zusatzpass"), bind_group_layouts: groups, immediate_size: 0,
        });
        let make = |shader: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, vs: &str, fs: &str, stride: u64, attributes: &[wgpu::VertexAttribute],
            front_face: wgpu::FrontFace, cull_mode: Option<wgpu::Face>, depth_write: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Debug-Zusatzpass"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some(vs),
                    buffers: &[wgpu::VertexBufferLayout { array_stride: stride, step_mode: wgpu::VertexStepMode::Vertex, attributes }],
                    compilation_options: Default::default(),
                },
                primitive: wgpu::PrimitiveState { front_face, cull_mode, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: config.depth_format,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: config.sample_count, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(fs),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: config.color_format,
                        blend: (kind == PassKind::ZPass).then_some(wgpu::BlendState {
                            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
                            alpha: wgpu::BlendComponent::REPLACE,
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let stride = std::mem::size_of::<Vertex>() as u64;
        let k = kind as u32;

        let shader = module(crate::shaders::overdraw(&crate::shaders::mesh(bindless), include_str!("../shaders/overdraw_mesh.wgsl"), k));
        let pl = layout(&[Some(layouts.frame), Some(layouts.material)]);
        let mut meshes: Vec<Option<wgpu::RenderPipeline>> = (0..super::DRAW_LISTS).map(|_| None).collect();
        for pass in [MaterialPass::Opaque, MaterialPass::Cutout, MaterialPass::Blend, MaterialPass::Impostor] {
            let blended = pass == MaterialPass::Blend;
            if blended && kind != PassKind::TriangleDensity {
                continue;
            }
            let (vs, fs) = match pass {
                MaterialPass::Cutout => ("vs_mesh", "fs_overdraw_cutout"),
                MaterialPass::Impostor => ("vs_billboard", "fs_overdraw_billboard"),
                _ => ("vs_mesh", "fs_overdraw"),
            };
            for v in CullVariant::ALL {
                meshes[super::draw_list_index(pass, v)] =
                    Some(make(&shader, &pl, vs, fs, stride, &Vertex::ATTRIBUTES, v.front_face(), v.cull_mode(), !blended));
            }
        }

        let shader = module(crate::shaders::overdraw(&crate::shaders::terrain(bindless), include_str!("../shaders/overdraw_terrain.wgsl"), k));
        let pl = if bindless {
            layout(&[Some(layouts.frame), Some(layouts.terrain), Some(layouts.material)])
        } else {
            layout(&[Some(layouts.frame), Some(layouts.terrain)])
        };
        let terrain = make(&shader, &pl, "vs_terrain", "fs_overdraw_terrain", 12, &wgpu::vertex_attr_array![0 => Float32x3], Default::default(), None, true);

        let shader = module(crate::shaders::overdraw(&crate::shaders::foliage(bindless), include_str!("../shaders/overdraw_foliage.wgsl"), k));
        let pl = layout(&[Some(layouts.frame), Some(layouts.material), Some(layouts.foliage)]);
        let foliage = [("vs_foliage", "fs_overdraw_foliage"), ("vs_foliage_billboard", "fs_overdraw_foliage_billboard")]
            .map(|(vs, fs)| make(&shader, &pl, vs, fs, stride, &Vertex::ATTRIBUTES, Default::default(), None, true));
        Self { kind, meshes, terrain, foliage }
    }
}
