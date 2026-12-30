use super::{spatial::*, *};
use crate::{camera::EditorCamera, panels::OpenMap, viewport_render::ViewportResources};
use eframe::egui_wgpu::{wgpu, RenderState};
use egui::{Color32, ColorImage};

pub fn camera(o: &OpenMap, mut c: EditorCamera, p: &Value) -> Result<EditorCamera, String> {
    if p.get("camera").is_some() {
        let [x, y, z, yaw, pitch] = vector(p, "camera")?;
        c.position = scene::glam::Vec3::new(x, y, z);
        c.yaw = yaw.to_radians();
        c.pitch = pitch.clamp(-90., 90.).to_radians();
        c.roll = 0.;
        c.orthographic = false;
    }
    if p.get("node").is_some() || p.get("stableId").is_some() {
        let n = target(o, p)?;
        let b = o
            .sync
            .bounds_of(&o.map, &[n])
            .ok_or("Node has no visible geometry")?;
        c.focus(b.truncate(), b.w);
    }
    Ok(c)
}

fn render_view(rs: &RenderState, c: &EditorCamera, time: f32) -> Result<ColorImage, String> {
    let (device, queue) = (&rs.device, &rs.queue);
    let mut renderer = rs.renderer.write();
    let scene = &mut renderer
        .callback_resources
        .get_mut::<ViewportResources>()
        .ok_or("No viewport renderer")?
        .scene;
    draw(scene, device, queue, c, time, [W, H])
}

pub(crate) fn draw(
    scene: &mut render::SceneRenderer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    c: &EditorCamera,
    time: f32,
    [w, h]: [u32; 2],
) -> Result<ColorImage, String> {
    let mut target = render::RenderTarget::new(device, [w, h], scene.config().sample_count);
    let stride = (4 * w).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let blit = render::Blitter::new(device, format, 1, &target);
    let group = blit.bind_group(device, &target);
    let out = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("MCP view"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = out.create_view(&Default::default());
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("MCP pixels"),
        size: (stride * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    let height = scene.viewport_height;
    scene.viewport_height = h;
    scene.reset_exposure();
    scene.prepare(device, queue, &c.params(w as f32 / h as f32), time);
    scene.render_shadows(&mut encoder);
    scene.render(device, &mut encoder, &mut target);
    scene.viewport_height = height;
    scene.reset_exposure();
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("MCP blit"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        blit.draw(&mut pass, &group);
    }
    encoder.copy_texture_to_buffer(
        out.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &read,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: None,
            },
        },
        out.size(),
    );
    queue.submit([encoder.finish()]);

    let slice = read.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| e.to_string())?;
    rx.try_recv()
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let data = slice.get_mapped_range();
    let size = [w as usize, h as usize];
    let image = if stride == 4 * w {
        ColorImage::from_rgba_unmultiplied(size, &data)
    } else {
        let rgba: Vec<u8> = data
            .chunks_exact(stride as usize)
            .flat_map(|row| row[..4 * w as usize].iter().copied())
            .collect();
        ColorImage::from_rgba_unmultiplied(size, &rgba)
    };
    drop(data);
    read.unmap();
    Ok(image)
}

// Three-by-five digits, doubled for contrast at native image size.
pub(crate) fn label(
    image: &mut ColorImage,
    [x, y]: [u32; 2],
    id: usize,
    used: &mut Vec<[usize; 4]>,
) -> bool {
    const DIGITS: [u16; 10] = [
        0o75557, 0o26227, 0o71747, 0o71717, 0o55711, 0o74717, 0o74757, 0o71111, 0o75757, 0o75717,
    ];
    let text = id.to_string();
    let w = text.len() * 8 + 6;
    let left = (x as usize).saturating_sub(w / 2).min(image.size[0] - w);
    let top = (y as usize).saturating_sub(9).min(image.size[1] - 18);
    if used
        .iter()
        .any(|&[a, b, r, d]| left < r && a < left + w && top < d && b < top + 18)
    {
        return false;
    }
    used.push([left, top, left + w, top + 18]);
    for j in 0..18 {
        for i in 0..w {
            let border = i == 0 || j == 0 || i == w - 1 || j == 17;
            image[(left + i, top + j)] = if border {
                Color32::WHITE
            } else {
                Color32::BLACK
            };
        }
    }
    for (k, d) in text.bytes().enumerate() {
        let bits = DIGITS[(d - b'0') as usize];
        for i in 0..6 {
            for j in 0..10 {
                if bits & (1 << (14 - j / 2 * 3 - i / 2)) != 0 {
                    image[(left + 4 + 8 * k + i, top + 4 + j)] = Color32::YELLOW
                }
            }
        }
    }
    true
}

pub fn capture(rs: &RenderState, o: &OpenMap, c: &EditorCamera, time: f32, ids: bool) -> Reply {
    let mut image = render_view(rs, c, time)?;
    let mut labels = Vec::new();
    if ids {
        let mut used = Vec::new();
        for (n, pos, _) in visible(o, c) {
            if label(&mut image, pos, n.index(), &mut used) {
                labels.push(json!({"object":object(o,n),"pixel":pos}));
                if labels.len() == 60 {
                    break;
                }
            }
        }
    }
    let mut reply = mcp::encode(&image, None)?;
    reply["labels"] = json!(labels);
    reply["camera"] = json!([
        c.position.x,
        c.position.y,
        c.position.z,
        c.yaw.to_degrees(),
        c.pitch.to_degrees()
    ]);
    Ok(reply)
}

#[test]
fn labels_stay_in_frame_and_do_not_overlap() {
    let mut image = ColorImage::filled([128, 72], Color32::GRAY);
    let mut used = vec![];
    assert!(label(&mut image, [0, 0], 123, &mut used));
    assert!(!label(&mut image, [1, 1], 2, &mut used));
    assert!(label(&mut image, [127, 71], 4294967295, &mut used));
    assert!(image.pixels.contains(&Color32::YELLOW));
}

#[test]
#[ignore = "requires GPU"]
fn mcp_gpu_readback() {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let mut desc = wgpu::DeviceDescriptor::default();
    desc.required_features |= adapter.features() & wgpu::Features::POLYGON_MODE_LINE;
    render::request_texture_features(adapter.features(), &adapter.limits(), &mut desc);
    let (device, queue) = pollster::block_on(adapter.request_device(&desc)).unwrap();
    let mut scene = render::SceneRenderer::new(&device, &queue, Default::default());
    let image = draw(
        &mut scene,
        &device,
        &queue,
        &EditorCamera::default(),
        0.,
        [W, H],
    )
    .unwrap();
    assert_eq!(image.size, [1280, 720]);
    assert!(image
        .pixels
        .iter()
        .any(|p| p.r() > 0 || p.g() > 0 || p.b() > 0));
}
