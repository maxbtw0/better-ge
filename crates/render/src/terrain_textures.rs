//! GPU-Ressourcen der Terrain-Textur-Layer: gepackte Weight-Maps (Top-4 Index + Gewicht je Texel),
//! Layer-Tabelle (Texturen im Binding-Array, Kachelgröße, Kontrast, Mittelfarbe) und die Fern-Farbkarte.
//!
//! Die Detailtexturen selbst liegen im Material-Textur-Pool ([`crate::TexturePool`], Binding-Array); der
//! Terrain-Shader bekommt dessen Bind-Group als Gruppe 2. Ohne Binding-Arrays bleibt nur die Farbkarte.

use assets::TextureData;

use bytemuck::Zeroable;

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
    /// Ebene im Displacement-Array (`None` = keine Map).
    pub displacement: Option<u32>,
    /// `displacementMaxHeight` (m).
    pub displacement_height: f32,
}

impl Default for TerrainLayerDesc {
    fn default() -> Self {
        Self {
            diffuse: None,
            normal: None,
            height: None,
            unit_size: 1.0,
            blend_contrast: 0.2,
            color: [0.085, 0.11, 0.055],
            displacement: None,
            displacement_height: 0.0,
        }
    }
}

/// GPU-Layout eines Layers (48 Byte).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuTerrainLayer {
    /// Diffuse, Normal, Height (0 = keine), Displacement-Ebene + 1 (0 = keine).
    pub textures: [u32; 4],
    /// Grund-Layer: 1/unitSize, blendContrast, displacementMaxHeight, –;
    /// Overlay: 1/unitSize, blendContrast, noiseScale, displacementMaxHeight
    pub params: [f32; 4],
    pub color: [f32; 4],
}

impl GpuTerrainLayer {
    fn new(textures: [Option<TextureId>; 3], displacement: Option<u32>, unit_size: f32, [a, b, c]: [f32; 3], [red, green, blue]: [f32; 3]) -> Self {
        let [diffuse, normal, height] = textures.map(|t| t.map_or(0, |t| t.0));
        GpuTerrainLayer {
            textures: [diffuse, normal, height, displacement.map_or(0, |l| l + 1)],
            params: [1.0 / unit_size.max(1e-3), a, b, c],
            color: [red, green, blue, 1.0],
        }
    }
}

impl TerrainLayerDesc {
    pub fn gpu(&self) -> GpuTerrainLayer {
        GpuTerrainLayer::new([self.diffuse, self.normal, self.height], self.displacement, self.unit_size, [self.blend_contrast, self.displacement_height.max(0.0), 0.0], self.color)
    }
}

/// Größte Zahl Feldboden-Overlay-Layer (`<OverlayLayer>`; mapUS: 37).
pub const MAX_GROUND_LAYERS: usize = 128;
/// Feldboden-Typwerte (4 Kanäle → 0..15; 0 = kein Feldboden).
pub const GROUND_TYPE_VALUES: usize = 16;
/// Spraytyp-Werte (3 Kanäle → 0..7).
pub const GROUND_SPRAY_VALUES: usize = 8;

/// Ein `<OverlayLayer>` für den Renderer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundLayerDesc {
    pub diffuse: Option<TextureId>,
    pub normal: Option<TextureId>,
    /// Height Map (Parallax-Relief, 0,5 = neutral).
    pub height: Option<TextureId>,
    pub unit_size: f32,
    pub blend_contrast: f32,
    /// `noiseScale`: Rauschen am Rand zum Grundterrain.
    pub noise_scale: f32,
    /// Relieftiefe in m (`displacementMaxHeight`) für Parallax Occlusion Mapping und Displacement.
    pub depth: f32,
    /// Ebene im Displacement-Array (`None` = keine Map).
    pub displacement: Option<u32>,
    /// Mittlere Farbe (linear).
    pub color: [f32; 3],
}

impl Default for GroundLayerDesc {
    fn default() -> Self {
        Self {
            diffuse: None,
            normal: None,
            height: None,
            unit_size: 1.0,
            blend_contrast: 0.5,
            noise_scale: 0.5,
            depth: 0.0,
            displacement: None,
            color: [0.1, 0.075, 0.05],
        }
    }
}

impl GroundLayerDesc {
    pub fn gpu(&self) -> GpuTerrainLayer {
        GpuTerrainLayer::new([self.diffuse, self.normal, self.height], self.displacement, self.unit_size, [self.blend_contrast, self.noise_scale, self.depth.max(0.0)], self.color)
    }
}

/// Overlay-Layer eines Typwerts: Variante 01, Variante 02, `customLayer`.
pub type GroundTypeLayers = (usize, Option<usize>, Option<usize>);

/// Zuordnung der Density-Map-Werte zu Overlay-Layern (Indizes in die [`GroundLayerDesc`]-Liste).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct GroundTables {
    /// Je Typwert: Varianten (01, 02) und `customLayer`.
    pub types: [Option<GroundTypeLayers>; GROUND_TYPE_VALUES],
    /// Je Spraytyp-Wert: Overlay-Layer.
    pub sprays: [Option<usize>; GROUND_SPRAY_VALUES],
    /// Distanz-Textur je (Typ, Spray): Index `typ * 8 + spray` [H: Winkel ignoriert, mapUS hat dort nur `*`].
    pub distance: Vec<Option<TextureId>>,
    /// (erster Kanal, Anzahl) für Typ, Winkel, Spray, Wasser.
    pub channels: [(u32, u32); 4],
}

/// GPU-Layout der Feldboden-Tabellen (58 × vec4<u32>, siehe terrain.wgsl `GM_*`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuGroundMeta {
    /// Variante a + 1, Variante b + 1, Custom + 1, –
    pub types: [[u32; 4]; GROUND_TYPE_VALUES],
    /// Overlay-Layer + 1
    pub sprays: [[u32; 4]; GROUND_SPRAY_VALUES],
    /// Textur-Id (0 = keine), 128 Einträge
    pub distance: [[u32; 4]; GROUND_TYPE_VALUES * GROUND_SPRAY_VALUES / 4],
    pub shift: [u32; 4],
    pub count: [u32; 4],
}

impl GroundTables {
    pub fn gpu(&self) -> GpuGroundMeta {
        let p = |v: Option<usize>| v.map_or(0, |v| v as u32 + 1);
        let mut m = GpuGroundMeta::zeroed();
        for (i, t) in self.types.iter().enumerate() {
            if let Some((a, b, c)) = t {
                m.types[i] = [*a as u32 + 1, p(*b), p(*c), 0];
            }
        }
        for (i, s) in self.sprays.iter().enumerate() {
            m.sprays[i] = [p(*s), 0, 0, 0];
        }
        for (i, d) in self.distance.iter().take(GROUND_TYPE_VALUES * GROUND_SPRAY_VALUES).enumerate() {
            m.distance[i / 4][i % 4] = d.map_or(0, |t| t.0);
        }
        for (g, (first, num)) in self.channels.iter().enumerate() {
            m.shift[g] = (*first).min(31);
            m.count[g] = (*num).min(8);
        }
        m
    }
}

/// Displacement-Maps (Grund-Layer und Overlays) als Textur-Array (R8, `size`²; 0,5 = neutral).
pub struct TerrainDisplacementRef<'a> {
    pub size: u32,
    pub layers: u32,
    pub data: &'a [u8],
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
    /// Feldboden-Density-Map (R16Uint) und Tabellen.
    pub ground_view: wgpu::TextureView,
    ground_texture: Option<wgpu::Texture>,
    pub ground_layers: wgpu::Buffer,
    pub ground_meta: wgpu::Buffer,
    /// Kantenlänge der Ground-Map (Texel).
    pub ground_size: Option<u32>,
    pub ground_layer_count: u32,
    /// Displacement-Maps aller Layer (2D-Array, Vertex-Shader) und Sampler (linear, Wiederholung).
    pub disp_view: wgpu::TextureView,
    disp_texture: Option<wgpu::Texture>,
    pub disp_sampler: wgpu::Sampler,
    pub has_displacement: bool,
    /// Werte-Einfärbung: Farbindex je Texel (R8Uint) und 256 Farben.
    pub overlay_view: wgpu::TextureView,
    overlay_texture: Option<wgpu::Texture>,
    pub overlay_size: Option<(u32, u32)>,
    overlay_palette: wgpu::Texture,
    pub overlay_palette_view: wgpu::TextureView,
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
        let overlay_palette = tex2d(device, "terrain overlay palette", 256, 1, 1, wgpu::TextureFormat::Rgba8UnormSrgb);
        Self {
            overlay_view: dummy(device, queue, wgpu::TextureFormat::Rgba8Uint, [0; 4]),
            overlay_texture: None,
            overlay_size: None,
            overlay_palette_view: overlay_palette.create_view(&Default::default()),
            overlay_palette,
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
            ground_view: dummy(device, queue, wgpu::TextureFormat::R16Uint, [0; 4]),
            ground_texture: None,
            ground_layers: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("terrain ground layers"),
                size: (MAX_GROUND_LAYERS * std::mem::size_of::<GpuTerrainLayer>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            ground_meta: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("terrain ground meta"),
                size: std::mem::size_of::<GpuGroundMeta>() as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            ground_size: None,
            ground_layer_count: 0,
            disp_view: dummy_array(device, queue),
            disp_texture: None,
            disp_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("terrain displacement sampler"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            has_displacement: false,
            dirty: true,
        }
    }

    /// Displacement-Maps hochladen (`None` = entfernen).
    pub fn set_displacement(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, d: Option<&TerrainDisplacementRef<'_>>) {
        match d.filter(|d| d.layers > 0 && d.size > 0) {
            Some(d) => {
                assert_eq!(d.data.len(), (d.size * d.size * d.layers) as usize, "Displacement-Größe");
                let t = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("terrain ground displacement"),
                    size: wgpu::Extent3d { width: d.size, height: d.size, depth_or_array_layers: d.layers },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::R8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo { texture: &t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                    d.data,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(d.size), rows_per_image: Some(d.size) },
                    wgpu::Extent3d { width: d.size, height: d.size, depth_or_array_layers: d.layers },
                );
                self.disp_view = t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
                self.disp_texture = Some(t);
                self.has_displacement = true;
            }
            None => {
                self.disp_view = dummy_array(device, queue);
                self.disp_texture = None;
                self.has_displacement = false;
            }
        }
        self.dirty = true;
    }

    /// Belegter Grafikspeicher (Weights + Farbkarte + Ground-Map).
    pub fn bytes(&self) -> u64 {
        self.weight_bytes + self.color_bytes + self.ground_size.map_or(0, |s| s as u64 * s as u64 * 2)
    }

    /// Feldboden-Density-Map hochladen (`None` = entfernen). `data`: `size²` Werte, Zeile für Zeile.
    pub fn set_ground_map(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, map: Option<(u32, &[u16])>) {
        match map {
            Some((size, data)) => {
                assert_eq!(data.len(), size as usize * size as usize, "Ground-Map-Größe");
                let t = tex2d(device, "terrain ground map", size, size, 1, wgpu::TextureFormat::R16Uint);
                write_u16(queue, &t, [0, 0, size, size], data);
                self.ground_view = t.create_view(&Default::default());
                self.ground_texture = Some(t);
                self.ground_size = Some(size);
            }
            None => {
                self.ground_view = dummy(device, queue, wgpu::TextureFormat::R16Uint, [0; 4]);
                self.ground_texture = None;
                self.ground_size = None;
            }
        }
        self.dirty = true;
    }

    /// Rechteck `[x, y, w, h]` der Ground-Map ersetzen (nach dem Malen). `false` ohne Ground-Map/außerhalb.
    pub fn update_ground_map(&mut self, queue: &wgpu::Queue, rect: [u32; 4], data: &[u16]) -> bool {
        let (Some(t), Some(size)) = (&self.ground_texture, self.ground_size) else { return false };
        let [x, y, w, h] = rect;
        if w == 0 || h == 0 || x + w > size || y + h > size || data.len() != (w * h) as usize {
            return false;
        }
        write_u16(queue, t, rect, data);
        true
    }

    pub fn set_overlay(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, map: Option<(u32, u32, &[u8])>) {
        match map {
            Some((w, h, data)) => {
                let t = tex2d(device, "terrain overlay", w, h, 1, wgpu::TextureFormat::R8Uint);
                self.overlay_view = t.create_view(&Default::default());
                self.overlay_texture = Some(t);
                self.overlay_size = Some((w, h));
                assert!(self.update_overlay(queue, [0, 0, w, h], data), "Größe der Einfärbung");
            }
            None => {
                self.overlay_view = dummy(device, queue, wgpu::TextureFormat::Rgba8Uint, [0; 4]);
                self.overlay_texture = None;
                self.overlay_size = None;
            }
        }
        self.dirty = true;
    }

    /// Rechteck `[x, y, w, h]` der Einfärbung ersetzen. `false` ohne Einfärbung oder außerhalb.
    pub fn update_overlay(&self, queue: &wgpu::Queue, [x, y, w, h]: [u32; 4], data: &[u8]) -> bool {
        let (Some(texture), Some((tw, th))) = (&self.overlay_texture, self.overlay_size) else { return false };
        if w == 0 || h == 0 || x + w > tw || y + h > th || data.len() != w as usize * h as usize {
            return false;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All },
            data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        true
    }

    pub fn set_overlay_palette(&self, queue: &wgpu::Queue, palette: &[[u8; 4]; 256]) {
        write_level(queue, &self.overlay_palette, 0, 256, 1, bytemuck::cast_slice(palette));
    }

    /// Overlay-Layer und Wert-Tabellen des Feldbodens.
    pub fn set_ground_layers(&mut self, queue: &wgpu::Queue, layers: &[GroundLayerDesc], tables: &GroundTables) {
        let gpu: Vec<GpuTerrainLayer> = layers.iter().take(MAX_GROUND_LAYERS).map(GroundLayerDesc::gpu).collect();
        if !gpu.is_empty() {
            queue.write_buffer(&self.ground_layers, 0, bytemuck::cast_slice(&gpu));
        }
        let mut t = tables.gpu();
        // Verweise auf abgeschnittene Layer entfernen
        let n = gpu.len() as u32;
        for e in t.types.iter_mut().chain(t.sprays.iter_mut()) {
            for v in e.iter_mut().take(3) {
                if *v > n {
                    *v = 0;
                }
            }
        }
        queue.write_buffer(&self.ground_meta, 0, bytemuck::bytes_of(&t));
        self.ground_layer_count = n;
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
        self.set_ground_map(device, queue, None);
        self.set_displacement(device, queue, None);
        self.set_overlay(device, queue, None);
        self.ground_layer_count = 0;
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

    /// Teilupload der gepackten Weights (`false` ohne Weights oder außerhalb).
    pub fn update_weights(&mut self, queue: &wgpu::Queue, [x, y, w, h]: [u32; 4], indices: &[[u8; 4]], weights: &[[u8; 4]]) -> bool {
        let (Some((tw, th, _)), Some((it, wt))) = (self.weights, &self._weight_textures) else { return false };
        if w == 0 || h == 0 || x + w > tw || y + h > th || indices.len() != (w * h) as usize || weights.len() != indices.len() {
            return false;
        }
        for (tex, data) in [(it, indices), (wt, weights)] {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All },
                bytemuck::cast_slice(data),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
        }
        true
    }

    pub fn set_layers(&mut self, queue: &wgpu::Queue, layers: &[TerrainLayerDesc]) {
        let gpu: Vec<GpuTerrainLayer> = layers.iter().take(MAX_TERRAIN_LAYERS).map(TerrainLayerDesc::gpu).collect();
        if !gpu.is_empty() {
            queue.write_buffer(&self.layers, 0, bytemuck::cast_slice(&gpu));
        }
        self.layer_count = gpu.len() as u32;
    }

    pub fn patch_color(&self, queue: &wgpu::Queue, level: u32, [x, y, w, h]: [u32; 4], bytes: &[u8]) {
        let Some(texture) = &self._color_texture else { return };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture, mip_level: level, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All },
            bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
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

fn write_u16(queue: &wgpu::Queue, tex: &wgpu::Texture, [x, y, w, h]: [u32; 4], data: &[u16]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All },
        bytemuck::cast_slice(data),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 2), rows_per_image: Some(h) },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
}

fn dummy_array(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let t = tex2d(device, "terrain dummy array", 1, 1, 1, wgpu::TextureFormat::R8Unorm);
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: &t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        &[128],
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(1), rows_per_image: Some(1) },
        wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
    );
    t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() })
}

fn dummy(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat, v: [u8; 4]) -> wgpu::TextureView {
    let t = tex2d(device, "terrain dummy", 1, 1, 1, format);
    if format == wgpu::TextureFormat::R16Uint {
        write_u16(queue, &t, [0, 0, 1, 1], &[u16::from_le_bytes([v[0], v[1]])]);
    } else {
        write_level(queue, &t, 0, 1, 1, &v);
    }
    t.create_view(&Default::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ground_meta_layout_and_tables() {
        assert_eq!(std::mem::size_of::<GpuGroundMeta>(), 58 * 16, "terrain.wgsl GM_SHIFT = 56");
        let mut t = GroundTables { channels: [(0, 4), (4, 3), (7, 3), (10, 1)], distance: vec![None; 128], ..Default::default() };
        t.types[1] = Some((0, Some(1), None));
        t.types[4] = Some((6, Some(7), Some(36)));
        t.sprays[3] = Some(30);
        t.distance[4 * 8 + 1] = Some(TextureId(42));
        let g = t.gpu();
        assert_eq!(g.types[0], [0; 4]);
        assert_eq!(g.types[1], [1, 2, 0, 0]);
        assert_eq!(g.types[4], [7, 8, 37, 0]);
        assert_eq!(g.sprays[3], [31, 0, 0, 0]);
        assert_eq!(g.distance[33 / 4][33 % 4], 42);
        assert_eq!((g.shift, g.count), ([0, 4, 7, 10], [4, 3, 3, 1]));
        let l = GroundLayerDesc { unit_size: 4.0, noise_scale: 0.25, depth: 0.25, height: Some(TextureId(5)), displacement: Some(40), ..Default::default() }.gpu();
        assert_eq!(l.textures, [0, 0, 5, 41]);
        assert_eq!(l.params, [0.25, 0.5, 0.25, 0.25]);
    }

    #[test]
    fn layer_gpu_layout() {
        assert_eq!(std::mem::size_of::<GpuTerrainLayer>(), 48);
        let d = TerrainLayerDesc { diffuse: Some(TextureId(3)), height: Some(TextureId(9)), unit_size: 4.0, ..Default::default() };
        let g = d.gpu();
        assert_eq!(g.textures, [3, 0, 9, 0]);
        assert_eq!(g.params[..3], [0.25, 0.2, 0.0]);
        let g = TerrainLayerDesc { displacement: Some(0), displacement_height: 0.25, ..d }.gpu();
        assert_eq!((g.textures[3], g.params[2]), (1, 0.25), "Ebene 0 → 1");
        assert!((TerrainLayerDesc { unit_size: 0.0, ..d }.gpu().params[0] - 1000.0).abs() < 0.1, "unitSize 0 abgefangen");
    }
}
