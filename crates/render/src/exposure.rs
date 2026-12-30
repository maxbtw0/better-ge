//! Automatische Belichtung der Umgebungsvorschau (exposure.wgsl): misst das fertige Bild und passt sich an wie das Auge.
//!
//! Das Ergebnis geht auf der Grafikkarte direkt in die Blit-Parameter desselben Bildes. Hilfslinien und Auswahl rechnen mit
//! dem Wert des vorigen Bildes.

use crate::target::RenderTarget;

/// So lange (s) nach der letzten Änderung des Bildes gleicht sich die Belichtung sichtbar an.
const SETTLE: f32 = 5.0;

/// Zielhelligkeit und Grenzen in Blendenstufen (`<autoExposure>` der `environment.xml`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoExposure {
    pub key: f32,
    pub min: f32,
    pub max: f32,
}

impl AutoExposure {
    /// Uniform: Die Grenzen gelten für die Belichtung, der Shader begrenzt die Helligkeit.
    fn params(self, seconds: f32) -> [f32; 4] {
        let key = self.key.max(1e-4);
        [key, key / self.max.max(self.min).exp2(), key / self.min.min(self.max).exp2(), seconds]
    }
}

pub(crate) struct Meter {
    collect: wgpu::ComputePipeline,
    adapt: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    histogram: wgpu::Buffer,
    state: wgpu::Buffer,
    params: wgpu::Buffer,
    /// Für dieses Bild messen.
    active: bool,
    /// `state` stammt aus einem früheren Bild.
    valid: bool,
    /// Zeitpunkt des letzten Bildes und der letzten Änderung.
    last: f32,
    changed: f32,
    view: Option<(glam::Mat4, crate::day::DayPreview)>,
}

impl Meter {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("exposure"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/exposure.wgsl").into()) });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None };
        let buffer = |ty| wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None };
        let storage = wgpu::BufferBindingType::Storage { read_only: false };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("exposure"),
            entries: &[
                entry(0, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }),
                entry(1, buffer(storage)),
                entry(2, buffer(storage)),
                entry(3, buffer(wgpu::BufferBindingType::Uniform)),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("exposure"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pl),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let make = |label, size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Self {
            collect: pipeline("collect"),
            adapt: pipeline("adapt"),
            histogram: make("exposure histogram", 1024, wgpu::BufferUsages::STORAGE),
            state: make("exposure state", 8, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC),
            params: make("exposure params", 16, wgpu::BufferUsages::UNIFORM),
            layout,
            active: false,
            valid: false,
            last: 0.0,
            changed: 0.0,
            view: None,
        }
    }

    /// Nächstes Bild sofort richtig belichten, ohne Angleichen.
    pub fn reset(&mut self) {
        self.valid = false;
    }

    /// Vor jedem Bild. Eine andere Uhrzeit oder anderes Wetter gelten sofort, nur Kamerafahrten gleichen sich langsam an.
    /// Rückgabe: Die Belichtung ändert sich noch, es braucht weitere Bilder.
    pub fn prepare(&mut self, queue: &wgpu::Queue, day: Option<&crate::day::DayPreview>, view_proj: glam::Mat4, time: f32) -> bool {
        let Some((day, auto)) = day.and_then(|d| Some((d, d.auto_exposure?))) else {
            self.active = false;
            self.valid = false;
            return false;
        };
        let same_day = self.view.as_ref().is_some_and(|v| v.1 == *day);
        if self.view.as_ref() != Some(&(view_proj, *day)) {
            self.view = Some((view_proj, *day));
            self.changed = time;
        }
        let seconds = if self.valid && same_day { (time - self.last).clamp(0.0, 0.1) } else { -1.0 };
        self.last = time;
        self.active = true;
        queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&auto.params(seconds)));
        (0.0..SETTLE).contains(&(time - self.changed))
    }

    /// Zu Beginn des Bildes: Belichtung des vorigen Bildes für Hilfslinien nach `camera` (Versatz in Bytes).
    pub fn begin(&self, encoder: &mut wgpu::CommandEncoder, camera: &wgpu::Buffer, offset: u64) {
        if self.active && self.valid {
            encoder.copy_buffer_to_buffer(&self.state, 0, camera, offset, 4);
        }
    }

    /// Nach dem Zeichnen: Bild messen und die Belichtung in die Blit-Parameter des Ziels schreiben.
    pub fn measure(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, target: &RenderTarget) {
        if !self.active {
            return;
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("exposure"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(target.color_view()) },
                wgpu::BindGroupEntry { binding: 1, resource: self.histogram.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: self.state.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: self.params.as_entire_binding() },
            ],
        });
        encoder.clear_buffer(&self.histogram, 0, None);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("exposure"), timestamp_writes: None });
            pass.set_bind_group(0, &group, &[]);
            pass.set_pipeline(&self.collect);
            let [w, h] = target.size();
            pass.dispatch_workgroups(w.div_ceil(16), h.div_ceil(16), 1);
            pass.set_pipeline(&self.adapt);
            pass.dispatch_workgroups(1, 1, 1);
        }
        let offset = std::mem::offset_of!(crate::target::BlitUniform, env) as u64 + 4;
        encoder.copy_buffer_to_buffer(&self.state, 0, target.blit_params(), offset, 4);
        self.valid = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_apply_to_the_exposure() {
        let [key, lowest, highest, _] = AutoExposure { key: 0.17, min: -0.5, max: 0.65 }.params(0.0);
        assert!((key / lowest - 0.65f32.exp2()).abs() < 1e-4 && (key / highest - (-0.5f32).exp2()).abs() < 1e-4);
    }

    fn read(device: &wgpu::Device, queue: &wgpu::Queue, m: &Meter) -> f32 {
        let out = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 8, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut e = device.create_command_encoder(&Default::default());
        e.copy_buffer_to_buffer(&m.state, 0, &out, 0, 8);
        queue.submit([e.finish()]);
        out.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let v: Vec<f32> = bytemuck::cast_slice(&out.slice(..).get_mapped_range()).to_vec();
        v[0]
    }

    /// Einfarbige Bilder: Die Belichtung bringt sie auf die Zielhelligkeit, hält die Grenzen ein und folgt der Zeit.
    #[test]
    #[ignore = "benötigt eine Grafikkarte"]
    fn measures_the_image_and_adapts() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let target = RenderTarget::new(&device, [100, 60], 1);
        let mut m = Meter::new(&device);
        let auto = AutoExposure { key: 0.18, min: -2.0, max: 2.0 };
        let day = crate::day::DayPreview { auto_exposure: Some(auto), ..Default::default() };
        let mut time = 0.0;
        let mut frame = |m: &mut Meter, grey: f64, dt: f32| {
            time += dt;
            m.prepare(&queue, Some(&day), glam::Mat4::IDENTITY, time);
            let mut e = device.create_command_encoder(&Default::default());
            e.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target.color_view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: grey, g: grey, b: grey, a: 1.0 }), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            m.measure(&device, &mut e, &target);
            queue.submit([e.finish()]);
            read(&device, &queue, m)
        };
        let near = |a: f32, b: f32| assert!((a / b - 1.0).abs() < 0.04, "{a} statt {b}");
        near(frame(&mut m, 0.18, 0.0), 1.0);
        // Kamera schwenkt ins Dunkle: halber Weg der Helligkeit in einer Sekunde
        let mut now = 0.0;
        for _ in 0..10 {
            now = frame(&mut m, 0.09, 0.1);
        }
        near(now, 0.18 / 0.135);
        m.reset();
        near(frame(&mut m, 0.09, 0.1), 2.0);
        m.reset();
        near(frame(&mut m, 0.0, 0.1), 4.0);
        m.reset();
        near(frame(&mut m, 50.0, 0.1), 0.25);
    }
}
