//! Umgebungsvorschau (Uhrzeit, Jahreszeit, Wetter): Werte für Shader und Blit sowie das gemischte Umgebungsbild.
//!
//! Ohne Vorschau ([`crate::RenderSettings::day`] = `None`) stehen in [`DayUniform`] neutrale Werte. Alle Shader rechnen
//! dann genau wie ohne diese Datei. Beim Ändern der Uhrzeit ändern sich nur Uniforms und, bei neuem Mischverhältnis,
//! das kleine Umgebungsbild.

use glam::{Vec2, Vec3};

use crate::environment::Environment;

/// Zustand der Vorschau, von der App aus `scene::environment::View` gefüllt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DayPreview {
    /// Faktor auf die Bildhelligkeit vor der Farbkorrektur, geschätzt. Gilt, solange nicht am Bild gemessen wird.
    pub exposure: f32,
    /// Belichtung am fertigen Bild messen.
    pub auto_exposure: Option<crate::exposure::AutoExposure>,
    /// Je Schatten, Mitten, Lichter: Sättigung, Kontrast, Gamma, Verstärkung.
    pub grading: [[f32; 4]; 12],
    pub shadows_max: f32,
    pub highlights_min: f32,
    /// `cShared3` der Shader: 0 = Juni … 4.
    pub season: f32,
    pub wind_direction: Vec2,
    /// Unter-/Obergrenze der Wolkenbedeckung und Anteil des wolkenlosen Himmels, der prozedurale Wolken bekommt.
    pub cloud_edges: (f32, f32),
    pub clear_sky: f32,
    /// Nebel je Meter am Boden und Oberkante (m).
    pub fog: (f32, f32),
    /// Sichtbare Sonne und sichtbarer Mond: Richtung und Helligkeit.
    pub sun: (Vec3, f32),
    pub moon: (Vec3, f32),
    /// Fallgeschwindigkeit (m/s) samt Wind und Menge (0 = trocken).
    pub rain: (Vec3, f32),
    pub flakes: bool,
    pub turbulence: f32,
}

impl Default for DayPreview {
    fn default() -> Self {
        Self {
            exposure: 1.0,
            auto_exposure: None,
            grading: [[1.0; 4]; 12],
            shadows_max: 0.09,
            highlights_min: 0.5,
            season: 0.5,
            wind_direction: Vec2::X,
            cloud_edges: (0.9, 1.0),
            clear_sky: 1.0,
            fog: (0.0, 500.0),
            sun: (Vec3::Y, 1.0),
            moon: (Vec3::NEG_Y, 0.0),
            rain: (Vec3::ZERO, 0.0),
            flakes: false,
            turbulence: 0.0,
        }
    }
}

/// Teil von `struct Camera` in common.wgsl (gleiche Reihenfolge).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DayUniform {
    pub env: [f32; 4],
    pub wind: [f32; 4],
    pub haze: [f32; 4],
    pub sun_disc: [f32; 4],
    pub moon_disc: [f32; 4],
    pub rain: [f32; 4],
    pub rain_kind: [f32; 4],
}

impl Default for DayUniform {
    /// Ohne Vorschau: Wind nach +x, Juli.
    fn default() -> Self {
        Self { env: [0.0, 1.0, 0.5, 0.0], wind: [1.0, 0.0, 0.0, 0.0], haze: [0.0; 4], sun_disc: [0.0; 4], moon_disc: [0.0; 4], rain: [0.0; 4], rain_kind: [0.0; 4] }
    }
}

impl DayUniform {
    /// `probes`: Das Umgebungsbild gehört zur Uhrzeit.
    pub fn new(d: &DayPreview, probes: bool) -> Self {
        // Sterne und verwischter Himmel ab dem Ende der Dämmerung (Sonne 3° bis 10° unter dem Horizont)
        let night = ((-d.sun.0.y - 0.05) / 0.12).clamp(0.0, 1.0);
        Self {
            env: [1.0, d.exposure.max(1e-3), d.season, probes as u32 as f32],
            wind: [d.wind_direction.x, d.wind_direction.y, d.cloud_edges.0, d.cloud_edges.1],
            haze: [d.fog.0, d.fog.1, d.clear_sky, night],
            sun_disc: d.sun.0.extend(d.sun.1).to_array(),
            moon_disc: d.moon.0.extend(d.moon.1).to_array(),
            rain: d.rain.0.extend(d.rain.1).to_array(),
            rain_kind: [d.flakes as u32 as f32, d.turbulence, 0.0, 0.0],
        }
    }
}

const SIZE: u32 = 256;
const MIPS: u32 = 6;
const MAX_SOURCES: usize = 4;
/// So viele Umgebungsbilder bleiben im Grafikspeicher (je 0,5 MB): genug für hin und her um eine Uhrzeit.
const KEPT: usize = 12;

/// Gemischtes Umgebungsbild der Uhrzeit.
pub(crate) struct DaySky {
    pub environment: Environment,
    pipeline: wgpu::ComputePipeline,
    sources_layout: wgpu::BindGroupLayout,
    targets: Vec<wgpu::BindGroup>,
    weights: wgpu::Buffer,
    /// Geladene Bilder, zuletzt benutzte hinten.
    probes: Vec<(u64, Environment)>,
    mixed: Vec<(u64, f32)>,
}

impl DaySky {
    pub fn new(device: &wgpu::Device) -> Self {
        Self::with_turn(device, true)
    }

    /// Standardbild des Spiels: Spiegelungen unverändert, Streulicht neu berechnet.
    pub fn standard(device: &wgpu::Device, queue: &wgpu::Queue, cube: Environment) -> Environment {
        let mut sky = Self::with_turn(device, false);
        sky.add(0, cube);
        sky.blend(device, queue, &[(0, 1.0)]);
        sky.environment
    }

    /// `turned`: Bilder der Uhrzeiten sind gegenüber der Welt gedreht.
    fn with_turn(device: &wgpu::Device, turned: bool) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("day blend"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/day_blend.wgsl").into()) });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None };
        let cube = wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::Cube, multisampled: false };
        let uniform = wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(16) };
        let sources_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("day blend sources"),
            entries: &[entry(0, uniform), entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)), entry(2, cube), entry(3, cube), entry(4, cube), entry(5, cube)],
        });
        let storage = wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: wgpu::TextureFormat::Rgba16Float, view_dimension: wgpu::TextureViewDimension::D2Array };
        let target_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("day blend target"), entries: &[entry(0, storage)] });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("day blend"),
            bind_group_layouts: &[Some(&sources_layout), Some(&target_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("day blend"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("blend_probes"),
            compilation_options: wgpu::PipelineCompilationOptions { constants: &[("TURNED", turned as u8 as f64)], ..Default::default() },
            cache: None,
        });
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("day environment"),
            size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 6 },
            mip_level_count: MIPS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let targets = (0..MIPS)
            .map(|level| {
                let view = texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2Array),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                });
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("day blend target"),
                    layout: &target_layout,
                    entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
                })
            })
            .collect();
        let weights = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("day blend weights"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { environment: Environment::from_texture(device, &texture), pipeline, sources_layout, targets, weights, probes: Vec::new(), mixed: Vec::new() }
    }

    pub fn has(&self, key: u64) -> bool {
        self.probes.iter().any(|p| p.0 == key)
    }

    pub fn add(&mut self, key: u64, probe: Environment) {
        self.probes.retain(|p| p.0 != key);
        self.probes.push((key, probe));
        if self.probes.len() > KEPT {
            self.probes.remove(0);
        }
        self.mixed.clear();
    }

    /// Mischt die geladenen Bilder; unverändertes Verhältnis kostet nichts. `false` ohne passendes Bild.
    pub fn blend(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, wanted: &[(u64, f32)]) -> bool {
        let mut mix: Vec<(u64, f32)> = wanted.iter().copied().filter(|p| p.1 > 0.0 && self.has(p.0)).take(MAX_SOURCES).collect();
        let sum: f32 = mix.iter().map(|p| p.1).sum();
        if sum <= 0.0 {
            return false;
        }
        // Schritte von 1/256 sieht man nicht, sie sparen beim Abspielen aber die meisten Mischungen.
        mix.iter_mut().for_each(|p| p.1 = (p.1 / sum * 256.0).round() / 256.0);
        if mix == self.mixed {
            return true;
        }
        for (key, _) in &mix {
            let i = self.probes.iter().position(|p| p.0 == *key).unwrap();
            let p = self.probes.remove(i);
            self.probes.push(p);
        }
        let source = |i: usize| {
            let key = mix.get(i).unwrap_or(&mix[0]).0;
            wgpu::BindingResource::TextureView(&self.probes.iter().find(|p| p.0 == key).unwrap().1.view)
        };
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let sources = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("day blend sources"),
            layout: &self.sources_layout,
            entries: &[
                entry(0, self.weights.as_entire_binding()),
                entry(1, wgpu::BindingResource::Sampler(&self.environment.sampler)),
                entry(2, source(0)), entry(3, source(1)), entry(4, source(2)), entry(5, source(3)),
            ],
        });
        let w: [f32; 4] = std::array::from_fn(|i| mix.get(i).map_or(0.0, |p| p.1));
        queue.write_buffer(&self.weights, 0, bytemuck::cast_slice(&w));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("day blend") });
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &sources, &[]);
            for (level, target) in self.targets.iter().enumerate() {
                pass.set_bind_group(1, target, &[]);
                let n = (SIZE >> level).div_ceil(8);
                pass.dispatch_workgroups(n, n, 6);
            }
        }
        queue.submit([encoder.finish()]);
        self.mixed = mix;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_uniform_keeps_the_constants_of_the_shaders() {
        let u = DayUniform::default();
        assert_eq!((u.env, u.wind), ([0.0, 1.0, 0.5, 0.0], [1.0, 0.0, 0.0, 0.0]));
        assert_eq!(u.rain[3], 0.0);
    }

    #[test]
    fn night_starts_below_the_horizon() {
        let night = |y: f32| DayUniform::new(&DayPreview { sun: (Vec3::new(0.0, y, 1.0).normalize(), 1.0), ..Default::default() }, true).haze[3];
        assert_eq!((night(0.5), night(0.0), night(-0.5)), (0.0, 0.0, 1.0));
        assert!(night(-0.1) > 0.0 && night(-0.1) < 1.0);
    }
}
