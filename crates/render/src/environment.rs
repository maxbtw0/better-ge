//! Umgebungsbild für Streulicht und Spiegelungen (Gruppe 0, Binding 7/8; `env_*` in `common.wgsl`).
//!
//! GIANTS liefert vorgefilterte Cube-Maps (`shared/default_env.dds`): die letzte Mip-Stufe ist das Streulicht, die
//! Stufen davor sind Spiegelungen steigender Rauheit (belegt: Faltung der Stufe 0 ergibt die kleinen Stufen,
//! Zuordnung wie `getEnvMapMipFromRoughness` in `baseShader.ogsfx`). Ohne Datei: Verlauf Himmel → Boden.

use assets::dds::CubeMap;

/// Kantenlänge des Ersatzverlaufs.
const FALLBACK_SIZE: u32 = 16;

pub(crate) struct Environment {
    pub view: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
}

impl Environment {
    /// Ersatz ohne GIANTS-Dateien: weicher Verlauf, in allen Stufen gleich.
    pub fn gradient(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let mips = FALLBACK_SIZE.ilog2() + 1;
        let faces: Vec<Vec<Vec<u8>>> = (0..6)
            .map(|f| (0..mips).map(|l| (FALLBACK_SIZE >> l).max(1)).map(|n| gradient_face(f, n)).collect())
            .collect();
        Self::create(device, queue, wgpu::TextureFormat::Rgb9e5Ufloat, FALLBACK_SIZE, &faces, 1, 4)
    }

    /// Cube-Map aus einer DDS (BC6H). `Err`, wenn das Gerät das Format nicht kann.
    pub fn from_cube(device: &wgpu::Device, queue: &wgpu::Queue, cube: &CubeMap) -> Result<Self, String> {
        if !device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC) {
            return Err(t!("Device does not support BC6H textures").into());
        }
        if cube.faces[0].len() < 3 {
            return Err(t!("Environment image without prefiltered mip levels").into());
        }
        Ok(Self::create(device, queue, wgpu::TextureFormat::Bc6hRgbUfloat, cube.size, &cube.faces, 4, 16))
    }

    /// Fertige Cube-Map (6 Schichten) als Umgebungsbild.
    pub fn from_texture(device: &wgpu::Device, texture: &wgpu::Texture) -> Self {
        let view = texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::Cube), ..Default::default() });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("environment sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        Self { view, sampler }
    }

    fn create(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat, size: u32, faces: &[Vec<Vec<u8>>], block: u32, block_bytes: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("environment map"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 6 },
            mip_level_count: faces[0].len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (f, mips) in faces.iter().enumerate() {
            for (level, bytes) in mips.iter().enumerate() {
                let blocks = (size >> level).max(1).div_ceil(block);
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: level as u32,
                        origin: wgpu::Origin3d { x: 0, y: 0, z: f as u32 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    bytes,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(blocks * block_bytes), rows_per_image: Some(blocks) },
                    wgpu::Extent3d { width: blocks * block, height: blocks * block, depth_or_array_layers: 1 },
                );
            }
        }
        Self::from_texture(device, &texture)
    }
}

/// Eine Fläche des Verlaufs (RGB9E5). Flächen in D3D-Reihenfolge +X, -X, +Y, -Y, +Z, -Z.
fn gradient_face(face: usize, n: u32) -> Vec<u8> {
    const SKY: [f32; 3] = [0.20, 0.23, 0.29];
    const GROUND: [f32; 3] = [0.06, 0.055, 0.05];
    let c = |i: u32| (i as f32 + 0.5) / n as f32 * 2.0 - 1.0;
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (u, v) = (c(x), c(y));
            let up = match face {
                2 => 1.0,
                3 => -1.0,
                _ => -v,
            } / (1.0 + u * u + v * v).sqrt();
            let t = up * 0.5 + 0.5;
            // Gemeinsamer Exponent 14: Wert = Mantisse / 1024, reicht bis 0,499.
            let m = |i: usize| ((GROUND[i] + (SKY[i] - GROUND[i]) * t) * 1024.0).round() as u32;
            out.extend_from_slice(&(m(0) | m(1) << 9 | m(2) << 18 | 14 << 27).to_le_bytes());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_goes_from_ground_to_sky() {
        let px = |face, n, i: usize| {
            let b = gradient_face(face, n);
            let v = u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
            [v & 511, v >> 9 & 511, v >> 18 & 511].map(|m| m as f32 / 1024.0)
        };
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.002);
        assert!(near(px(2, 1, 0), [0.20, 0.23, 0.29]));
        assert!(near(px(3, 1, 0), [0.06, 0.055, 0.05]));
        assert!(px(0, 16, 0)[2] > px(0, 16, 255)[2], "Zeile 0 einer Seitenfläche liegt oben");
    }
}
