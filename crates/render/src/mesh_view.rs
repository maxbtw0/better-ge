//! Kleiner Renderer für ein einzelnes Mesh (Mesh-Viewer): Flächen, Kanten, Striche und Punkte in ein eigenes Bild
//! (`Rgba8Unorm`, vormultipliziert, Farben wie auf dem Bildschirm). Die 3D- und die UV-Ansicht benutzen je eine
//! [`MeshView`]; für UVs sind die Positionen `(u, v, 0)`. Projektionen mit Reverse-Z.

use glam::{Mat4, Vec3};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
/// Abstand der Parameterblöcke im Uniform-Puffer (größte übliche Ausrichtung).
const STRIDE: u64 = 256;

/// Eigene Strichlisten neben den Kanten des Meshes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Segments {
    Normals,
    Tangents,
    Selection,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    /// Bereich der Dreiecksindizes.
    Fill { first: u32, count: u32 },
    /// Bereich der Kantenindizes.
    Edges { first: u32, count: u32 },
    Segments(Segments),
    SelectedTriangles,
    /// Quadrate mit dieser Kantenlänge (Pixel).
    SelectedPoints { size: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draw {
    pub what: What,
    /// RGBA, nicht vormultipliziert.
    pub color: [f32; 4],
    /// Nur Flächen: mit der Kamera als Licht.
    pub lit: bool,
    /// Nur Flächen: Farben aus [`MeshView::set_colors`] statt `color`.
    pub vertex_colors: bool,
    /// Auch hinter anderen Flächen zeichnen.
    pub through: bool,
}

impl Draw {
    pub fn new(what: What, color: [f32; 4]) -> Self {
        Self { what, color, lit: false, vertex_colors: false, through: false }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    view_proj: [[f32; 4]; 4],
    color: [f32; 4],
    eye: [f32; 4],
    view: [f32; 4],
    mix: [f32; 4],
}

struct Buffer(wgpu::Buffer, u32);

fn upload<T: bytemuck::Pod>(device: &wgpu::Device, data: &[T], usage: wgpu::BufferUsages) -> Option<Buffer> {
    let bytes: &[u8] = bytemuck::cast_slice(data);
    if bytes.is_empty() || bytes.len() as u64 > device.limits().max_buffer_size {
        return None;
    }
    let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("mesh view"), size: bytes.len() as u64, usage, mapped_at_creation: true });
    buffer.slice(..).get_mapped_range_mut().copy_from_slice(bytes);
    buffer.unmap();
    Some(Buffer(buffer, data.len() as u32))
}

struct Target {
    size: [u32; 2],
    resolved: wgpu::Texture,
    view: wgpu::TextureView,
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
}

impl Target {
    fn new(device: &wgpu::Device, size: [u32; 2]) -> Self {
        let texture = |format, sample_count, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("mesh view target"),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let resolved = texture(FORMAT, 1, attachment | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC);
        Self {
            size,
            view: resolved.create_view(&Default::default()),
            resolved,
            msaa: texture(FORMAT, SAMPLES, attachment).create_view(&Default::default()),
            depth: texture(DEPTH, SAMPLES, attachment).create_view(&Default::default()),
        }
    }
}

/// Pipeline mit und ohne Tiefentest.
type Pair = [wgpu::RenderPipeline; 2];

pub struct MeshView {
    fill: Pair,
    line: Pair,
    point: Pair,
    layout: wgpu::BindGroupLayout,
    params: Option<(wgpu::Buffer, wgpu::BindGroup, usize)>,
    target: Option<Target>,
    positions: Option<Buffer>,
    normals: Option<Buffer>,
    colors: Option<Buffer>,
    triangles: Option<Buffer>,
    edges: Option<Buffer>,
    segments: [Option<Buffer>; 3],
    selected_triangles: Option<Buffer>,
    selected_points: Option<Buffer>,
}

impl MeshView {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mesh_view.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/mesh_view.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mesh view"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Params>() as u64),
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh view"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        const POSITION: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x3];
        const NORMAL: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![1 => Float32x3];
        const COLOR: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![2 => Unorm8x4];
        let buffer = |array_stride, step_mode, attributes| wgpu::VertexBufferLayout { array_stride, step_mode, attributes };
        let (vertex, instance) = (wgpu::VertexStepMode::Vertex, wgpu::VertexStepMode::Instance);
        let pair = |vs: &str, fs: &str, topology, buffers: &[wgpu::VertexBufferLayout]| -> Pair {
            [true, false].map(|tested| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(vs),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState { module: &shader, entry_point: Some(vs), buffers, compilation_options: Default::default() },
                    primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: DEPTH,
                        depth_write_enabled: Some(tested),
                        depth_compare: Some(if tested { wgpu::CompareFunction::GreaterEqual } else { wgpu::CompareFunction::Always }),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(fs),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: FORMAT,
                            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                        compilation_options: Default::default(),
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            })
        };
        use wgpu::PrimitiveTopology::{LineList, TriangleList, TriangleStrip};
        Self {
            fill: pair("vs_fill", "fs_fill", TriangleList, &[buffer(12, vertex, &POSITION), buffer(12, vertex, &NORMAL), buffer(4, vertex, &COLOR)]),
            line: pair("vs_line", "fs_flat", LineList, &[buffer(12, vertex, &POSITION)]),
            point: pair("vs_point", "fs_flat", TriangleStrip, &[buffer(12, instance, &POSITION)]),
            layout,
            params: None,
            target: None,
            positions: None,
            normals: None,
            colors: None,
            triangles: None,
            edges: None,
            segments: [None, None, None],
            selected_triangles: None,
            selected_points: None,
        }
    }

    /// Neues Mesh; Auswahl und Striche sind danach leer. `normals` und `colors` je Vertex. Alle Indizes müssen
    /// gültig sein.
    pub fn set_mesh(&mut self, device: &wgpu::Device, positions: &[[f32; 3]], normals: &[[f32; 3]], triangles: &[u32], edges: &[u32]) {
        assert_eq!(positions.len(), normals.len());
        let (vertex, index) = (wgpu::BufferUsages::VERTEX, wgpu::BufferUsages::INDEX);
        self.positions = upload(device, positions, vertex);
        self.normals = upload(device, normals, vertex);
        self.triangles = upload(device, triangles, index);
        self.edges = upload(device, edges, index);
        self.segments = [None, None, None];
        self.selected_triangles = None;
        self.selected_points = None;
        self.set_colors(device, &vec![[255; 4]; positions.len()]);
    }

    /// Farbe je Vertex für [`Draw::vertex_colors`].
    pub fn set_colors(&mut self, device: &wgpu::Device, colors: &[[u8; 4]]) {
        self.colors = upload(device, colors, wgpu::BufferUsages::VERTEX);
    }

    /// Striche als Punktpaare.
    pub fn set_segments(&mut self, device: &wgpu::Device, which: Segments, points: &[[f32; 3]]) {
        self.segments[which as usize] = upload(device, points, wgpu::BufferUsages::VERTEX);
    }

    pub fn set_selection(&mut self, device: &wgpu::Device, triangles: &[u32], points: &[[f32; 3]]) {
        self.selected_triangles = upload(device, triangles, wgpu::BufferUsages::INDEX);
        self.selected_points = upload(device, points, wgpu::BufferUsages::VERTEX);
    }

    /// Bild des letzten [`render`](Self::render).
    pub fn texture(&self) -> Option<(&wgpu::Texture, &wgpu::TextureView)> {
        self.target.as_ref().map(|t| (&t.resolved, &t.view))
    }

    /// Zeichnet `draws` der Reihe nach. `true`: das Zielbild wurde neu angelegt (Größe geändert).
    #[allow(clippy::too_many_arguments)]
    pub fn render(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, size: [u32; 2], view_proj: Mat4, eye: Vec3, clear: [f32; 4], draws: &[Draw]) -> bool {
        let max = device.limits().max_texture_dimension_2d;
        let size = size.map(|s| s.clamp(1, max));
        let resized = self.target.as_ref().is_none_or(|t| t.size != size);
        if resized {
            self.target = Some(Target::new(device, size));
        }
        if self.params.as_ref().is_none_or(|p| p.2 < draws.len()) {
            let capacity = draws.len().max(16);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("mesh view params"),
                size: capacity as u64 * STRIDE,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let binding = wgpu::BufferBinding { buffer: &buffer, offset: 0, size: wgpu::BufferSize::new(std::mem::size_of::<Params>() as u64) };
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mesh view params"),
                layout: &self.layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(binding) }],
            });
            self.params = Some((buffer, group, capacity));
        }
        let (Some(target), Some((params, group, _))) = (&self.target, &self.params) else { return resized };
        for (i, d) in draws.iter().enumerate() {
            // Linien und Auswahl etwas näher als ihre Flächen, sonst flimmern sie
            let (point, lift) = match d.what {
                What::Fill { .. } => (0.0, 1.0),
                What::SelectedTriangles => (0.0, 1.0005),
                What::Edges { .. } => (0.0, 1.001),
                What::Segments(_) => (0.0, 1.0015),
                What::SelectedPoints { size } => (size, 1.002),
            };
            let value = Params {
                view_proj: view_proj.to_cols_array_2d(),
                color: d.color,
                eye: eye.extend(d.lit as u8 as f32).to_array(),
                view: [size[0] as f32, size[1] as f32, point, lift],
                mix: [d.vertex_colors as u8 as f32, 0.0, 0.0, 0.0],
            };
            queue.write_buffer(params, i as u64 * STRIDE, bytemuck::bytes_of(&value));
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("mesh view") });
        {
            let [r, g, b, a] = clear.map(f64::from);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mesh view"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.msaa,
                    depth_slice: None,
                    resolve_target: Some(&target.view),
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: r * a, g: g * a, b: b * a, a }), store: wgpu::StoreOp::Discard },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            for (i, d) in draws.iter().enumerate() {
                pass.set_bind_group(0, group, &[(i as u64 * STRIDE) as u32]);
                self.draw(&mut pass, d);
            }
        }
        queue.submit([encoder.finish()]);
        resized
    }

    /// `None`: nichts zu zeichnen (leerer Puffer).
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, d: &Draw) -> Option<()> {
        let through = d.through as usize;
        let indexed = |pass: &mut wgpu::RenderPass<'_>, indices: &Buffer, first: u32, count: u32| {
            pass.set_index_buffer(indices.0.slice(..), wgpu::IndexFormat::Uint32);
            let first = first.min(indices.1);
            pass.draw_indexed(first..first.saturating_add(count).min(indices.1), 0, 0..1);
        };
        let positions = self.positions.as_ref();
        match d.what {
            What::Fill { .. } | What::SelectedTriangles => {
                let (indices, first, count) = match d.what {
                    What::Fill { first, count } => (self.triangles.as_ref()?, first, count),
                    _ => (self.selected_triangles.as_ref()?, 0, u32::MAX),
                };
                pass.set_pipeline(&self.fill[through]);
                for (slot, b) in [positions?, self.normals.as_ref()?, self.colors.as_ref()?].into_iter().enumerate() {
                    pass.set_vertex_buffer(slot as u32, b.0.slice(..));
                }
                indexed(pass, indices, first, count);
            }
            What::Edges { first, count } => {
                pass.set_pipeline(&self.line[through]);
                pass.set_vertex_buffer(0, positions?.0.slice(..));
                indexed(pass, self.edges.as_ref()?, first, count);
            }
            What::Segments(s) => {
                let points = self.segments[s as usize].as_ref()?;
                pass.set_pipeline(&self.line[through]);
                pass.set_vertex_buffer(0, points.0.slice(..));
                pass.draw(0..points.1, 0..1);
            }
            What::SelectedPoints { .. } => {
                let points = self.selected_points.as_ref()?;
                pass.set_pipeline(&self.point[through]);
                pass.set_vertex_buffer(0, points.0.slice(..));
                pass.draw(0..4, 0..points.1);
            }
        }
        Some(())
    }
}

/// Eindeutige Kanten der Dreiecke (`a < b`), aufsteigend; Dreiecke mit Indizes ab `vertices` fehlen.
pub fn unique_edges(indices: &[u32], vertices: usize) -> Vec<u32> {
    let mut edges: Vec<u64> = Vec::with_capacity(indices.len());
    for t in indices.chunks_exact(3).filter(|t| t.iter().all(|&i| (i as usize) < vertices)) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            edges.push((a.min(b) as u64) << 32 | a.max(b) as u64);
        }
    }
    edges.sort_unstable();
    edges.dedup();
    edges.into_iter().flat_map(|e| [(e >> 32) as u32, e as u32]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_edges_are_drawn_once() {
        assert_eq!(unique_edges(&[0, 1, 2, 2, 1, 3], 4), [0, 1, 0, 2, 1, 2, 1, 3, 2, 3]);
        assert_eq!(unique_edges(&[0, 1, 2, 2, 1, 9], 4), [0, 1, 0, 2, 1, 2], "ungültiger Index");
    }

    /// Alle Zeichenarten ohne wgpu-Fehler, Farben kommen unverändert im Bild an, Verdecktes bleibt verdeckt.
    #[test]
    #[ignore = "benötigt wgpu-Adapter"]
    fn draws_arrive_unchanged_on_the_gpu() {
        const SIZE: u32 = 64;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("wgpu-Adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut view = MeshView::new(&device);
        // vorne ein kleines, dahinter ein großes Dreieck
        let positions = [[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0], [-4.0, -4.0, -1.0], [4.0, -4.0, -1.0], [0.0, 6.0, -1.0]];
        let triangles = [0, 1, 2, 3, 4, 5];
        view.set_mesh(&device, &positions, &[[0.0, 0.0, 1.0]; 6], &triangles, &unique_edges(&triangles, 6));
        view.set_colors(&device, &[[10, 200, 30, 255]; 6]);
        let eye = Vec3::Z * 5.0;
        let view_proj = crate::perspective_reverse_z(0.8, 1.0, 0.1) * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y);
        let shot = |view: &mut MeshView, draws: &[Draw]| {
            view.render(&device, &queue, [SIZE, SIZE], view_proj, eye, [0.0; 4], draws);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (SIZE * SIZE * 4) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                view.texture().unwrap().0.as_image_copy(),
                wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE * 4), rows_per_image: None } },
                wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
            );
            queue.submit([encoder.finish()]);
            buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let bytes = buffer.slice(..).get_mapped_range().to_vec();
            move |x: u32, y: u32| -> [u8; 4] { bytes[((y * SIZE + x) * 4) as usize..][..4].try_into().unwrap() }
        };
        let all = What::Fill { first: 0, count: 6 };
        let front = What::Fill { first: 0, count: 3 };
        let back = What::Fill { first: 3, count: 3 };
        let red = [1.0, 0.0, 0.0, 1.0];
        assert_eq!(shot(&mut view, &[Draw::new(front, red)])(1, 1), [0; 4], "durchsichtiger Grund");
        let px = shot(&mut view, &[Draw::new(front, red), Draw::new(back, [0.0, 0.0, 1.0, 1.0])]);
        assert_eq!((px(32, 32), px(32, 60)), ([255, 0, 0, 255], [0, 0, 255, 255]), "Tiefe");
        let px = shot(&mut view, &[Draw::new(front, red), Draw { through: true, ..Draw::new(back, [0.0, 0.0, 1.0, 0.5]) }]);
        assert!(px(32, 32)[0].abs_diff(128) < 2 && px(32, 32)[2].abs_diff(128) < 2, "scheint durch: {:?}", px(32, 32));
        let px = shot(&mut view, &[Draw { vertex_colors: true, ..Draw::new(all, red) }]);
        assert_eq!(px(32, 32), [10, 200, 30, 255]);
        let px = shot(&mut view, &[Draw { lit: true, ..Draw::new(front, red) }]);
        assert!(px(32, 32)[0] > 245, "der Kamera zugewandt: {:?}", px(32, 32));
        let count = |px: &dyn Fn(u32, u32) -> [u8; 4]| (0..SIZE * SIZE).filter(|i| px(i % SIZE, i / SIZE)[3] > 0).count();
        let edges = shot(&mut view, &[Draw::new(What::Edges { first: 0, count: u32::MAX }, red)]);
        assert!((50..800).contains(&count(&edges)), "{}", count(&edges));
        view.set_segments(&device, Segments::Normals, &[[-1.0, 0.0, 1.0], [1.0, 0.0, 1.0]]);
        assert!(count(&shot(&mut view, &[Draw::new(What::Segments(Segments::Normals), red)])) > 20);
        view.set_selection(&device, &[0, 1, 2], &[[0.0; 3]]);
        let px = shot(&mut view, &[Draw::new(all, red), Draw::new(What::SelectedTriangles, [0.0, 1.0, 0.0, 1.0]), Draw::new(What::SelectedPoints { size: 6.0 }, [1.0; 4])]);
        assert_eq!((px(32, 32), px(32, 40)), ([255; 4], [0, 255, 0, 255]));
        if let Some(e) = pollster::block_on(scope.pop()) {
            panic!("wgpu-Validierung: {e}");
        }
    }
}
