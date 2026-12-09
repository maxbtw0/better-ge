//! GPU-Ressourcen der Terrain-Textur-Layer: gepackte Weight-Maps (Top-4 Index + Gewicht je Texel),
//! Layer-Tabelle (Texturen im Binding-Array, Kachelgröße, Kontrast, Mittelfarbe) und die Fern-Farbkarte.
//!
//! Die Detailtexturen selbst liegen im Material-Textur-Pool ([`crate::TexturePool`], Binding-Array); der
//! Terrain-Shader bekommt dessen Bind-Group als Gruppe 2. Ohne Binding-Arrays bleibt nur die Farbkarte.

use assets::TextureData;

use crate::textures::TextureId;

/// Größte Zahl Layer (Index 255 = Standard-Layer, siehe `terrain::weights::FALLBACK_INDEX`).
pub const MAX_TERRAIN_LAYERS: usize = 255;
/// Index-Wert „Standard-Layer“ in der Index-Textur.
pub const TERRAIN_FALLBACK_INDEX: u8 = 255;

/// Ein Textur-Layer für den Renderer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainLayerDesc {
    pub diffuse: Option<TextureId>,
    pub normal: Option<TextureId>,
    pub height: Option<TextureId>,
    /// Kachelgröße in Metern (`unitSize`).
    pub unit_size: f32,
    /// `blendContrast` (Übergangsschärfe beim Höhen-Blending) [H].
    pub blend_contrast: f32,
    /// Mittlere Farbe (linear), ohne Diffuse Map bzw. für die Farbkarte.
    pub color: [f32; 3],
}

impl Default for TerrainLayerDesc {
    fn default() -> Self {
        Self { diffuse: None, normal: None, height: None, unit_size: 1.0, blend_contrast: 0.2, color: [0.085, 0.11, 0.055] }
    }
}

/// GPU-Layout eines Layers (48 Byte).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuTerrainLayer {
    /// Diffuse, Normal, Height (0 = keine), unbenutzt.
    pub textures: [u32; 4],
    /// 1/unitSize, blendContrast, –, –
    pub params: [f32; 4],
    pub color: [f32; 4],
}

impl TerrainLayerDesc {
    pub fn gpu(&self) -> GpuTerrainLayer {
        let t = |t: Option<TextureId>| t.map_or(0, |t| t.0);
        GpuTerrainLayer {
            textures: [t(self.diffuse), t(self.normal), t(self.height), 0],
            params: [1.0 / self.unit_size.max(1e-3), self.blend_contrast, 0.0, 0.0],
            color: [self.color[0], self.color[1], self.color[2], 1.0],
        }
    }
}

/// Gepackte Weight-Maps in GPU-Form (siehe `terrain::weights::PackedWeights`).
pub struct TerrainWeightsRef<'a> {
    pub width: u32,
    pub height: u32,
    pub indices: &'a [[u8; 4]],
    pub weights: &'a [[u8; 4]],
    /// Größte Zahl Layer pro Texel (1..=4) – begrenzt die Shader-Schleife.
    pub slots: u32,
}

pub(crate) struct TerrainTextures {
    pub index_view: wgpu::TextureView,
    pub weight_view: wgpu::TextureView,
    pub color_view: wgpu::TextureView,
    pub layers: wgpu::Buffer,
    pub sampler: wgpu::Sampler,
    /// Nearest/ClampToEdge für `textureGather` der Weights (Uint/nicht filterbar).
    pub gather_sampler: wgpu::Sampler,
    _weight_textures: Option<(wgpu::Texture, wgpu::Texture)>,
    _color_texture: Option<wgpu::Texture>,
    weight_bytes: u64,
    color_bytes: u64,
    /// Weights vorhanden (Größe, Slots).
    pub weights: Option<(u32, u32, u32)>,
    pub layer_count: u32,
    pub has_color_map: bool,
    /// Noise-Map (Material-Binding-Array) für GIANTS' dirtValue.
    pub noise: Option<TextureId>,
    pub dirty: bool,
}

fn tex2d(device: &wgpu::Device, label: &str, w: u32, h: u32, mips: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn write_level(queue: &wgpu::Queue, tex: &wgpu::Texture, level: u32, w: u32, h: u32, bytes: &[u8]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: tex, mip_level: level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
}

impl TerrainTextures {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let layers = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain layers"),
            size: (MAX_TERRAIN_LAYERS * std::mem::size_of::<GpuTerrainLayer>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("terrain color map sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let gather_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("terrain weight gather sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        Self {
            index_view: dummy(device, queue, wgpu::TextureFormat::Rgba8Uint, [0; 4]),
            weight_view: dummy(device, queue, wgpu::TextureFormat::Rgba8Unorm, [0; 4]),
            color_view: dummy(device, queue, wgpu::TextureFormat::Rgba8UnormSrgb, [255; 4]),
            layers,
            sampler,
            gather_sampler,
            _weight_textures: None,
            _color_texture: None,
            weight_bytes: 0,
            color_bytes: 0,
            weights: None,
            layer_count: 0,
            has_color_map: false,
            noise: None,
            dirty: true,
        }
    }

    /// Belegter Grafikspeicher (Weights + Farbkarte).
    pub fn bytes(&self) -> u64 {
        self.weight_bytes + self.color_bytes
    }

    /// Alles verwerfen (neue Map).
    pub fn clear(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.index_view = dummy(device, queue, wgpu::TextureFormat::Rgba8Uint, [0; 4]);
        self.weight_view = dummy(device, queue, wgpu::TextureFormat::Rgba8Unorm, [0; 4]);
        self.color_view = dummy(device, queue, wgpu::TextureFormat::Rgba8UnormSrgb, [255; 4]);
        self._weight_textures = None;
        self._color_texture = None;
        self.weight_bytes = 0;
        self.color_bytes = 0;
        self.weights = None;
        self.layer_count = 0;
        self.has_color_map = false;
        self.noise = None;
        self.dirty = true;
    }

    pub fn set_weights(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, w: &TerrainWeightsRef<'_>) {
        let n = (w.width * w.height) as usize;
        assert!(w.indices.len() == n && w.weights.len() == n, "Weight-Größe");
        let it = tex2d(device, "terrain weight indices", w.width, w.height, 1, wgpu::TextureFormat::Rgba8Uint);
        write_level(queue, &it, 0, w.width, w.height, bytemuck::cast_slice(w.indices));
        let wt = tex2d(device, "terrain weights", w.width, w.height, 1, wgpu::TextureFormat::Rgba8Unorm);
        write_level(queue, &wt, 0, w.width, w.height, bytemuck::cast_slice(w.weights));
        self.index_view = it.create_view(&Default::default());
        self.weight_view = wt.create_view(&Default::default());
        self.weight_bytes = 8 * n as u64;
        self._weight_textures = Some((it, wt));
        self.weights = Some((w.width, w.height, w.slots.clamp(1, 4)));
        self.dirty = true;
    }

    pub fn set_layers(&mut self, queue: &wgpu::Queue, layers: &[TerrainLayerDesc]) {
        let gpu: Vec<GpuTerrainLayer> = layers.iter().take(MAX_TERRAIN_LAYERS).map(TerrainLayerDesc::gpu).collect();
        if !gpu.is_empty() {
            queue.write_buffer(&self.layers, 0, bytemuck::cast_slice(&gpu));
        }
        self.layer_count = gpu.len() as u32;
    }

    /// Fern-Farbkarte (RGBA8 sRGB mit Mips).
    pub fn set_color_map(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &TextureData) {
        assert_eq!(data.format, assets::TexFormat::Rgba8, "Farbkarte RGBA8");
        let t = tex2d(device, "terrain color map", data.width, data.height, data.mips.len() as u32, wgpu::TextureFormat::Rgba8UnormSrgb);
        for (l, bytes) in data.mips.iter().enumerate() {
            let (w, h) = data.mip_size(l);
            write_level(queue, &t, l as u32, w, h, bytes);
        }
        self.color_view = t.create_view(&Default::default());
        self.color_bytes = data.byte_size() as u64;
        self._color_texture = Some(t);
        self.has_color_map = true;
        self.dirty = true;
    }
}

fn dummy(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat, v: [u8; 4]) -> wgpu::TextureView {
    let t = tex2d(device, "terrain dummy", 1, 1, 1, format);
    write_level(queue, &t, 0, 1, 1, &v);
    t.create_view(&Default::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_gpu_layout() {
        assert_eq!(std::mem::size_of::<GpuTerrainLayer>(), 48);
        let d = TerrainLayerDesc { diffuse: Some(TextureId(3)), height: Some(TextureId(9)), unit_size: 4.0, ..Default::default() };
        let g = d.gpu();
        assert_eq!(g.textures, [3, 0, 9, 0]);
        assert_eq!(g.params[..2], [0.25, 0.2]);
        assert!((TerrainLayerDesc { unit_size: 0.0, ..d }.gpu().params[0] - 1000.0).abs() < 0.1, "unitSize 0 abgefangen");
    }
}
