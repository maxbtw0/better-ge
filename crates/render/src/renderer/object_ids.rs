//! Pixel-accurate offscreen picking. Replay the prepared draw lists including the
//! original material shaders, LODs, cutouts, skinning, decals and water.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectSurface {
    Background,
    Terrain,
    Foliage,
    /// Slot in the original slice passed to set_scene_instances.
    Instance(u32),
}

#[derive(Clone, Copy, Debug)]
pub struct ObjectPixel {
    pub surface: ObjectSurface,
    pub depth: f32,
}

fn resolve_shader(samples: u32) -> Cow<'static, str> {
    let source = include_str!("../shaders/resolve_ids.wgsl");
    if samples == 1 {
        Cow::Owned(
            source
                .replace("multisampled_", "")
                .replace("textureNumSamples(ids)", "1u"),
        )
    } else {
        Cow::Borrowed(source)
    }
}

#[test]
fn object_id_shader_accepts_single_and_multisampled_inputs() {
    for samples in [1, 4] {
        let code = resolve_shader(samples);
        let module = naga::front::wgsl::parse_str(&code).unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap();
    }
}

impl SceneRenderer {
    /// Call after prepare, using the same view. No sky, grid or selection overlays.
    pub fn read_object_ids(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
    ) -> Result<Vec<ObjectPixel>, String> {
        let samples = self.config().sample_count;
        let len = u64::from(size[0]) * u64::from(size[1]) * 8;
        if !matches!(samples, 1 | 4)
            || self.config().color_format != crate::target::HDR_FORMAT
            || self.set.sorted.len() > (1 << 26) - 3
            || len == 0
            || len > u64::from(device.limits().max_storage_buffer_binding_size)
        {
            return Err("Unsupported object buffer size or format".into());
        }
        let mut target = RenderTarget::new(device, size, samples);
        let data = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("object IDs and depth"),
            size: len,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("object readback"),
            size: len,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let code = resolve_shader(samples);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("resolve object IDs"),
            source: wgpu::ShaderSource::Wgsl(code),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("resolve object IDs"),
            layout: None,
            module: &shader,
            entry_point: Some("resolve"),
            compilation_options: Default::default(),
            cache: None,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(target.color_samples()),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(target.depth_view()),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: data.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let offset = std::mem::offset_of!(CameraUniform, debug) as u64;
        self.draw_scene(device, &mut encoder, &mut target, true);
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(size[0].div_ceil(8), size[1].div_ceil(8), 1);
        }
        encoder.copy_buffer_to_buffer(&data, 0, &read, 0, len);
        queue.write_buffer(&self.camera_buf, offset, &(-1f32).to_le_bytes());
        queue.submit([encoder.finish()]);
        queue.write_buffer(
            &self.camera_buf,
            offset,
            &(self.settings.debug_view as u32 as f32).to_le_bytes(),
        );
        let (tx, rx) = std::sync::mpsc::channel();
        read.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        rx.recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let bytes = read.slice(..).get_mapped_range();
        let pixels = bytemuck::cast_slice::<u8, [u32; 2]>(&bytes)
            .iter()
            .map(|&[id, z]| {
                let surface = match id {
                    0 => ObjectSurface::Background,
                    1 => ObjectSurface::Terrain,
                    2 => ObjectSurface::Foliage,
                    _ => ObjectSurface::Instance(
                        *self
                            .set
                            .sorted
                            .get(id as usize - 3)
                            .ok_or("Unknown GPU instance in object buffer")?,
                    ),
                };
                Ok(ObjectPixel {
                    surface,
                    depth: f32::from_bits(z),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        drop(bytes);
        read.unmap();
        Ok(pixels)
    }
}
