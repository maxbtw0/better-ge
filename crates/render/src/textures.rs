//! Textur-Pool für Materialien: Upload (BC direkt oder CPU-dekomprimiert), Slots für ein
//! Binding-Array („bindless“: ein Bind-Group für alle Materialien, Index pro Material im Storage-Buffer).

use assets::{TexFormat, TextureData};

/// Anzahl der Plätze im Textur-Binding-Array (Slot 0 = weiße Ersatztextur). mapUS braucht ~4.100 (mit Foliage ~4.300).
pub const MAX_TEXTURE_SLOTS: u32 = 8192;

/// Handle auf eine Textur im Pool (Index ins Binding-Array, nie 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(pub u32);

/// Was das Gerät für Materialtexturen kann.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureCaps {
    /// Binding-Array mit nicht-uniformer Indizierung (sonst: keine Texturen, nur Farben).
    pub bindless: bool,
    /// BC1–BC7 direkt hochladen (sonst CPU-Dekompression nach RGBA8).
    pub bc: bool,
    /// Plätze im Binding-Array.
    pub slots: u32,
}

impl TextureCaps {
    pub fn from_device(device: &wgpu::Device) -> Self {
        let f = device.features();
        let bindless = f.contains(BINDLESS_FEATURES) && device.limits().max_binding_array_elements_per_shader_stage >= 256;
        let slots = MAX_TEXTURE_SLOTS.min(device.limits().max_binding_array_elements_per_shader_stage);
        TextureCaps { bindless, bc: f.contains(wgpu::Features::TEXTURE_COMPRESSION_BC), slots: if bindless { slots } else { 0 } }
    }
}

const BINDLESS_FEATURES: wgpu::Features = wgpu::Features::TEXTURE_BINDING_ARRAY
    .union(wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING);

/// Fragment-Eingaben der Debug-Pipeline für die Dreiecksdichte.
pub(crate) const DENSITY_VARYINGS: u32 = 18;

/// Ergänzt einen Device-Deskriptor um die optionalen Features/Limits für Materialtexturen
/// (nur was der Adapter kann). Für `egui_wgpu::WgpuSetupCreateNew::device_descriptor`.
pub fn request_texture_features(adapter_features: wgpu::Features, adapter_limits: &wgpu::Limits, desc: &mut wgpu::DeviceDescriptor<'_>) {
    // INDIRECT_FIRST_INSTANCE: Shadow-Pässe zeichnen per multi_draw_indexed_indirect (sonst Einzel-Draws)
    desc.required_features |= adapter_features & (wgpu::Features::TEXTURE_COMPRESSION_BC | BINDLESS_FEATURES | wgpu::Features::INDIRECT_FIRST_INSTANCE | wgpu::Features::PIPELINE_CACHE
        // Debug-Ansichten Dreiecksdichte und Quad-Überzeichnung
        | wgpu::Features::SHADER_BARYCENTRICS | wgpu::Features::PRIMITIVE_INDEX);
    // Geometrie-Arena (Map + ReferenceNodes) kann das WebGPU-Standardlimit von 256 MB pro Puffer übersteigen.
    desc.required_limits.max_buffer_size = desc.required_limits.max_buffer_size.max(adapter_limits.max_buffer_size);
    // Instanzdaten (192 Byte je Instanz): mapUS mit Referenzen ~720k Instanzen = 138 MB > Standardlimit 128 MB
    // pro Storage-Binding. DX12/Vulkan erlauben meist 2–4 GB.
    desc.required_limits.max_storage_buffer_binding_size =
        desc.required_limits.max_storage_buffer_binding_size.max(adapter_limits.max_storage_buffer_binding_size);
    // Dreiecksdichte: 14 Werte des Mesh-Shaders + Baryzentrik (3) + Vorderseite (1)
    desc.required_limits.max_inter_stage_shader_variables = desc.required_limits.max_inter_stage_shader_variables
        .max(adapter_limits.max_inter_stage_shader_variables.min(DENSITY_VARYINGS));
    if adapter_features.contains(BINDLESS_FEATURES) {
        desc.required_limits.max_binding_array_elements_per_shader_stage =
            adapter_limits.max_binding_array_elements_per_shader_stage.min(MAX_TEXTURE_SLOTS.max(desc.required_limits.max_binding_array_elements_per_shader_stage));
    }
}

/// wgpu-Format für Texturdaten.
pub fn wgpu_format(f: TexFormat, srgb: bool) -> wgpu::TextureFormat {
    use wgpu::TextureFormat as W;
    match (f, srgb) {
        (TexFormat::Bc1, false) => W::Bc1RgbaUnorm,
        (TexFormat::Bc1, true) => W::Bc1RgbaUnormSrgb,
        (TexFormat::Bc2, false) => W::Bc2RgbaUnorm,
        (TexFormat::Bc2, true) => W::Bc2RgbaUnormSrgb,
        (TexFormat::Bc3, false) => W::Bc3RgbaUnorm,
        (TexFormat::Bc3, true) => W::Bc3RgbaUnormSrgb,
        (TexFormat::Bc4, _) => W::Bc4RUnorm,
        (TexFormat::Bc5, _) => W::Bc5RgUnorm,
        (TexFormat::Bc7, false) => W::Bc7RgbaUnorm,
        (TexFormat::Bc7, true) => W::Bc7RgbaUnormSrgb,
        (TexFormat::Rgba16Float, _) => W::Rgba16Float,
        (TexFormat::Rgba8, false) => W::Rgba8Unorm,
        (TexFormat::Rgba8, true) => W::Rgba8UnormSrgb,
    }
}

/// Muss die Textur vor dem Upload auf der CPU dekomprimiert werden?
/// (keine BC-Unterstützung, oder Basisgröße kein Vielfaches von 4 – WebGPU-Regel für BC.)
pub fn needs_cpu_decode(data: &TextureData, bc_supported: bool) -> bool {
    data.format.is_compressed() && (!bc_supported || !data.width.is_multiple_of(4) || !data.height.is_multiple_of(4))
}

struct Slot {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bytes: u64,
    /// Plätze des Arrays ab diesem (0 = Schicht eines Arrays, gehört zum ersten Platz).
    layers: u32,
}

/// Plätze des Binding-Arrays mit den hochgeladenen Texturen.
pub struct TexturePool {
    caps: TextureCaps,
    slots: Vec<Option<Slot>>,
    free: Vec<u32>,
    dummy: wgpu::TextureView,
    bytes: u64,
    /// Binding-Array muss neu gebunden werden.
    pub(crate) dirty: bool,
}

impl TexturePool {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, caps: TextureCaps) -> Self {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("white texture"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            tex.as_image_copy(),
            &[255; 4],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        let dummy = tex.create_view(&wgpu::TextureViewDescriptor::default());
        Self { caps, slots: vec![None], free: Vec::new(), dummy, bytes: 0, dirty: true }
    }

    pub fn caps(&self) -> TextureCaps {
        self.caps
    }

    /// Belegter Grafikspeicher (Summe der Mip-Daten) in Bytes.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Schichten der Textur `id` für den Shader: n = Array aus n aufeinanderfolgenden Plätzen, 0 = zwei Ebenen
    /// übereinander (Animationsdaten) oder keine Textur.
    pub fn layers(&self, id: TextureId) -> u32 {
        self.slots.get(id.0 as usize).and_then(Option::as_ref).map_or(0, |s| {
            if s.texture.format() == wgpu::TextureFormat::Rgba16Float { 0 } else { s.layers }
        })
    }

    /// `n` aufeinanderfolgende freie Plätze.
    fn allocate_run(&mut self, n: u32) -> Option<u32> {
        self.free.sort_unstable();
        let run = self.free.windows(n as usize).position(|w| w[w.len() - 1] - w[0] == n - 1);
        if let Some(i) = run {
            return self.free.drain(i..i + n as usize).next();
        }
        let first = self.slots.len() as u32;
        (first + n <= self.caps.slots).then(|| {
            self.slots.resize_with((first + n) as usize, || None);
            first
        })
    }

    /// Textur-Array: jede Schicht belegt einen eigenen Platz, damit Kacheln und Mip-Stufen wie gewohnt arbeiten.
    fn upload_layers(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &TextureData, srgb: bool, label: &str) -> Result<TextureId, String> {
        let n = data.more_layers.len() as u32 + 1;
        let mut made = Vec::with_capacity(n as usize);
        for i in 0..n as usize {
            made.push(self.create(device, queue, &data.layer(i).ok_or("Schicht fehlt")?, srgb, label)?);
        }
        let first = self.allocate_run(n).ok_or_else(|| format!("Textur-Pool: kein Platz für {n} Schichten"))?;
        for (i, mut s) in made.into_iter().enumerate() {
            s.layers = if i == 0 { n } else { 0 };
            self.put(first + i as u32, s);
        }
        Ok(TextureId(first))
    }

    /// Lädt eine Textur hoch. `srgb`: Farbtextur (Diffuse/Emissive) statt Daten (Normal/Gloss).
    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &TextureData, srgb: bool, label: &str) -> Result<TextureId, String> {
        if !self.caps.bindless {
            return Err("Gerät unterstützt keine Textur-Binding-Arrays".into());
        }
        if !data.more_layers.is_empty() {
            return self.upload_layers(device, queue, data, srgb, label);
        }
        let slot = match self.free.pop() {
            Some(s) => s,
            None if (self.slots.len() as u32) < self.caps.slots => {
                self.slots.push(None);
                self.slots.len() as u32 - 1
            }
            None => return Err(format!("Textur-Pool voll ({} Plätze)", self.caps.slots)),
        };
        match self.create(device, queue, data, srgb, label) {
            Ok(s) => {
                self.put(slot, s);
                Ok(TextureId(slot))
            }
            Err(e) => {
                self.free.push(slot);
                Err(e)
            }
        }
    }

    fn put(&mut self, slot: u32, s: Slot) {
        self.bytes += s.bytes;
        if let Some(old) = self.slots[slot as usize].replace(s) {
            self.bytes -= old.bytes;
        }
        self.dirty = true;
    }

    /// Tauscht den Inhalt einer Textur aus (andere Auflösung); Materialien behalten ihren Index.
    pub fn replace(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, id: TextureId, data: &TextureData, srgb: bool, label: &str) -> Result<(), String> {
        if self.slots.get(id.0 as usize).is_none_or(Option::is_none) {
            return Err("Textur ist nicht mehr geladen".into());
        }
        let s = self.create(device, queue, data, srgb, label)?;
        self.put(id.0, s);
        Ok(())
    }

    /// Verwirft die obersten `skip` Mip-Stufen. Die kleineren Stufen kopiert die GPU, ohne Datenträgerzugriff.
    /// Rückgabe je Eintrag: neue Größe in Bytes (`None` = unverändert).
    pub fn shrink(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, items: &[(TextureId, u32)]) -> Vec<Option<u64>> {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("texture streaming") });
        let out = items.iter().map(|&(id, skip)| {
            let old = &self.slots.get(id.0 as usize)?.as_ref()?.texture;
            let mips = old.mip_level_count().checked_sub(skip).filter(|&m| m > 0 && skip > 0)?;
            let (w, h) = ((old.width() >> skip).max(1), (old.height() >> skip).max(1));
            let b = old.format().block_dimensions().0;
            if w % b != 0 || h % b != 0 {
                return None;
            }
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("streamed texture"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: mips,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: old.format(),
                usage: old.usage(),
                view_formats: &[],
            });
            let mut bytes = 0;
            for level in 0..mips {
                let (bw, bh) = ((w >> level).max(1).div_ceil(b), (h >> level).max(1).div_ceil(b));
                let at = |texture, mip_level| wgpu::TexelCopyTextureInfo { texture, mip_level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All };
                enc.copy_texture_to_texture(at(old, level + skip), at(&texture, level), wgpu::Extent3d { width: bw * b, height: bh * b, depth_or_array_layers: 1 });
                bytes += bw as u64 * bh as u64 * old.format().block_copy_size(None).unwrap_or(4) as u64;
            }
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            self.put(id.0, Slot { texture, view, bytes, layers: 1 });
            Some(bytes)
        }).collect();
        queue.submit([enc.finish()]);
        out
    }

    fn create(&self, device: &wgpu::Device, queue: &wgpu::Queue, data: &TextureData, srgb: bool, label: &str) -> Result<Slot, String> {
        let decoded;
        let data = if needs_cpu_decode(data, self.caps.bc) {
            decoded = data.decompressed().map_err(|e| e.to_string())?;
            &decoded
        } else {
            data
        };
        let format = wgpu_format(data.format, srgb);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: data.width, height: data.height, depth_or_array_layers: 1 },
            mip_level_count: data.mips.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            // COPY_SRC: Streaming verkleinert Texturen auf der GPU (siehe `shrink`).
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let b = data.format.block_dim();
        for (level, bytes) in data.mips.iter().enumerate() {
            let (w, h) = ((data.width >> level).max(1), (data.height >> level).max(1));
            let rows = h.div_ceil(b);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: level as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                bytes,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(data.format.row_bytes(w) as u32), rows_per_image: Some(rows) },
                // physische Größe (auf Blockgröße gerundet)
                wgpu::Extent3d { width: w.div_ceil(b) * b, height: rows * b, depth_or_array_layers: 1 },
            );
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Ok(Slot { texture, view, bytes: data.byte_size() as u64, layers: 1 })
    }

    /// Gibt eine Textur frei (Materialien, die sie noch nutzen, zeigen die Ersatztextur).
    pub fn release(&mut self, id: TextureId) {
        let n = self.slots.get(id.0 as usize).and_then(Option::as_ref).map_or(0, |s| s.layers.max(1));
        for slot in id.0..id.0 + n {
            if let Some(s) = self.slots.get_mut(slot as usize).and_then(Option::take) {
                self.bytes -= s.bytes;
                self.free.push(slot);
                self.dirty = true;
            }
        }
    }

    /// Alle Plätze des Binding-Arrays (leere = Ersatztextur).
    pub(crate) fn views(&self) -> Vec<&wgpu::TextureView> {
        (0..self.caps.slots as usize).map(|i| self.slots.get(i).and_then(|s| s.as_ref()).map_or(&self.dummy, |s| &s.view)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_cpu_decode_decision() {
        assert_eq!(wgpu_format(TexFormat::Bc1, true), wgpu::TextureFormat::Bc1RgbaUnormSrgb);
        assert_eq!(wgpu_format(TexFormat::Bc7, false), wgpu::TextureFormat::Bc7RgbaUnorm);
        assert_eq!(wgpu_format(TexFormat::Bc5, true), wgpu::TextureFormat::Bc5RgUnorm, "Normal Maps nie sRGB");
        let t = |w, h, f| TextureData { width: w, height: h, format: f, srgb_hint: None, mips: vec![], more_layers: vec![] };
        assert!(!needs_cpu_decode(&t(8, 8, TexFormat::Bc1), true));
        assert!(needs_cpu_decode(&t(8, 8, TexFormat::Bc1), false));
        assert!(needs_cpu_decode(&t(2, 2, TexFormat::Bc1), true), "BC braucht Vielfache von 4");
        assert!(!needs_cpu_decode(&t(3, 3, TexFormat::Rgba8), false));
    }

    /// Textur-Arrays belegen aufeinanderfolgende Plätze, die nach dem Freigeben wiederverwendet werden.
    #[test]
    #[ignore = "benötigt eine GPU"]
    fn array_layers_use_consecutive_slots_gpu() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let mut desc = wgpu::DeviceDescriptor::default();
        request_texture_features(adapter.features(), &adapter.limits(), &mut desc);
        let (device, queue) = pollster::block_on(adapter.request_device(&desc)).unwrap();
        let mut pool = TexturePool::new(&device, &queue, TextureCaps::from_device(&device));
        let single = TextureData::from_rgba8(1, 1, vec![255; 4]);
        let array = TextureData { more_layers: vec![single.mips.clone(); 3], ..single.clone() };
        let a = pool.upload(&device, &queue, &single, false, "").unwrap();
        let b = pool.upload(&device, &queue, &array, false, "").unwrap();
        let c = pool.upload(&device, &queue, &single, false, "").unwrap();
        assert_eq!((a.0, b.0, c.0), (1, 2, 6));
        assert_eq!((pool.layers(a), pool.layers(b), pool.layers(TextureId(0))), (1, 4, 0));
        assert_eq!((pool.len(), pool.bytes()), (6, 24));
        pool.release(b);
        assert_eq!((pool.len(), pool.bytes()), (2, 8));
        // Ein einzelner Platz zerteilt die Lücke, danach passt das Array nur noch ans Ende.
        assert_eq!(pool.upload(&device, &queue, &array, false, "").unwrap(), b);
        pool.release(b);
        let d = pool.upload(&device, &queue, &single, false, "").unwrap();
        assert!((2..6).contains(&d.0));
        assert_eq!(pool.upload(&device, &queue, &array, false, "").unwrap().0, 7);
    }

    #[test]
    fn requested_features_respect_adapter() {
        let mut d = wgpu::DeviceDescriptor::default();
        let lim = wgpu::Limits { max_binding_array_elements_per_shader_stage: 500_000, ..Default::default() };
        request_texture_features(wgpu::Features::TEXTURE_COMPRESSION_BC, &lim, &mut d);
        assert_eq!(d.required_features, wgpu::Features::TEXTURE_COMPRESSION_BC);
        assert_eq!(d.required_limits.max_binding_array_elements_per_shader_stage, 0, "ohne Bindless-Features");
        request_texture_features(wgpu::Features::all(), &lim, &mut d);
        assert!(d.required_features.contains(BINDLESS_FEATURES));
        assert_eq!(d.required_limits.max_binding_array_elements_per_shader_stage, MAX_TEXTURE_SLOTS);
    }

    /// Regression: mapUS mit allen Referenzen hat ~720k Instanzen à 192 Byte (138 MB) – mehr als das
    /// WebGPU-Standardlimit von 128 MB pro Storage-Binding (Absturz beim Laden).
    #[test]
    fn requested_limits_allow_large_instance_buffers() {
        let mut d = wgpu::DeviceDescriptor::default();
        let lim = wgpu::Limits { max_storage_buffer_binding_size: (1 << 31) - 1, max_buffer_size: 1 << 40, ..Default::default() };
        request_texture_features(wgpu::Features::empty(), &lim, &mut d);
        assert_eq!(d.required_limits.max_storage_buffer_binding_size, (1 << 31) - 1);
        // nie unter das Standardlimit
        let mut d = wgpu::DeviceDescriptor::default();
        request_texture_features(wgpu::Features::empty(), &wgpu::Limits::downlevel_defaults(), &mut d);
        assert_eq!(d.required_limits.max_storage_buffer_binding_size, wgpu::Limits::default().max_storage_buffer_binding_size);
    }
}
