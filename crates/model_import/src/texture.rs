//! Texturen des Modells als DDS im Aufbau von GIANTS: `_diffuse` (Alpha = Deckkraft), `_normal` (OpenGL),
//! `_specular` (R = Glätte, G = Verdeckung, B = Metall), `_emissive`. Mit Mipmaps, Kanten als Zweierpotenz.

use assets::encode::DdsFormat;
use image::imageops::{self, FilterType};
use image::{ImageFormat, RgbaImage};
use rayon::prelude::*;

use crate::*;

/// Größere Bilder gelten als beschädigt.
const MAX_SOURCE: u32 = 16384;

/// Eine zu schreibende Textur; gleiche Aufträge ergeben dieselbe Datei.
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// `factor` linear.
    Color { map: usize, factor: [f32; 4], alpha: Option<Option<Channel>> },
    Normal { map: usize, flip_green: bool },
    Gloss { roughness: (f32, Option<Channel>), occlusion: Option<Channel>, metallic: (f32, Option<Channel>) },
    Emissive { map: usize, factor: [f32; 3] },
}

impl Job {
    pub fn suffix(&self) -> &'static str {
        match self {
            Job::Color { .. } => "diffuse",
            Job::Normal { .. } => "normal",
            Job::Gloss { .. } => "specular",
            Job::Emissive { .. } => "emissive",
        }
    }

    /// Bild, nach dem die Datei heißt.
    pub fn main_image(&self) -> Option<usize> {
        match self {
            Job::Color { map, .. } | Job::Normal { map, .. } | Job::Emissive { map, .. } => Some(*map),
            Job::Gloss { roughness, occlusion, metallic } => roughness.1.or(metallic.1).or(*occlusion).map(|c| c.image),
        }
    }

    /// DDS-Datei; `Ok(None)`: Das Bild taugt nicht für diesen Zweck.
    pub fn build(&self, images: &[Image], max: u32) -> std::result::Result<Option<Vec<u8>>, String> {
        let open = |i: usize| load(&images[i]);
        Ok(Some(match self {
            Job::Color { map, factor, alpha } => {
                let mut img = open(*map)?;
                let tables: [[u8; 256]; 3] = std::array::from_fn(|c| std::array::from_fn(|v| if factor[c] == 1.0 { v as u8 } else { to_srgb(to_linear(v as f32 / 255.0) * factor[c]) }));
                match alpha {
                    None => img.pixels_mut().for_each(|p| p[3] = 255),
                    Some(None) => {}
                    Some(Some(ch)) => {
                        let mask = plane(&open(ch.image)?, *ch, img.dimensions());
                        img.pixels_mut().zip(mask).for_each(|(p, a)| p[3] = a);
                    }
                }
                img.pixels_mut().for_each(|p| {
                    (0..3).for_each(|c| p[c] = tables[c][p[c] as usize]);
                    p[3] = (p[3] as f32 * factor[3]).round().clamp(0.0, 255.0) as u8;
                });
                let clear = img.pixels().any(|p| p[3] < 255);
                encode(img, max, if clear { DdsFormat::Bc7 } else { DdsFormat::Bc1 })
            }
            Job::Normal { map, flip_green } => {
                let mut img = open(*map)?;
                // Graustufen sind eine Höhenkarte (Bump), als Normal Map ergäben sie falsches Licht.
                let step = (img.pixels().len() / 4096).max(1);
                if img.pixels().step_by(step).all(|p| p[0].abs_diff(p[1]) < 4 && p[1].abs_diff(p[2]) < 4) {
                    return Ok(None);
                }
                if *flip_green {
                    img.pixels_mut().for_each(|p| p[1] = 255 - p[1]);
                }
                img.pixels_mut().for_each(|p| p[3] = 255);
                encode(img, max, DdsFormat::Bc7)
            }
            Job::Gloss { roughness, occlusion, metallic } => {
                let maps = [roughness.1, *occlusion, metallic.1];
                let sources = maps.iter().flatten().map(|c| Ok((c.image, open(c.image)?))).collect::<std::result::Result<Vec<_>, String>>()?;
                let size = sources.iter().map(|(_, i)| i.dimensions()).max_by_key(|(w, h)| *w as u64 * *h as u64).unwrap_or((4, 4));
                let planes = maps.map(|c| c.and_then(|c| sources.iter().find(|(i, _)| *i == c.image).map(|(_, img)| plane(img, c, size))));
                let mut out = RgbaImage::new(size.0, size.1);
                for (i, p) in out.pixels_mut().enumerate() {
                    let at = |k: usize| planes[k].as_ref().map_or(1.0, |p| p[i] as f32 / 255.0);
                    let byte = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
                    p.0 = [byte(1.0 - at(0) * roughness.0), byte(at(1)), byte(at(2) * metallic.0), 255];
                }
                encode(out, max, DdsFormat::Bc1)
            }
            Job::Emissive { map, factor } => {
                let color = Job::Color { map: *map, factor: [factor[0], factor[1], factor[2], 1.0], alpha: None };
                return color.build(images, max);
            }
        }))
    }
}

fn to_linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

/// Ein Kanal in der gewünschten Größe.
fn plane(img: &RgbaImage, c: Channel, size: (u32, u32)) -> Vec<u8> {
    let gray = image::GrayImage::from_fn(img.width(), img.height(), |x, y| {
        let v = img.get_pixel(x, y)[c.channel];
        image::Luma([if c.invert { 255 - v } else { v }])
    });
    if gray.dimensions() == size { gray.into_raw() } else { imageops::resize(&gray, size.0, size.1, FilterType::Triangle).into_raw() }
}

fn load(img: &Image) -> std::result::Result<RgbaImage, String> {
    let err = |e: String| format!("Textur {}: {e}", img.name);
    let read;
    let (bytes, name): (&[u8], &str) = match &img.source {
        ImageSource::Bytes(b) => (b, &img.name),
        ImageSource::File(p) => {
            read = std::fs::read(p).map_err(|e| err(e.to_string()))?;
            (&read, p.to_str().unwrap_or(&img.name))
        }
        ImageSource::Missing => return Err(err("nicht gefunden".into())),
    };
    if bytes.starts_with(b"DDS ") {
        let t = assets::load_texture_bytes(bytes, &assets::LoadOptions::default()).map_err(|e| err(e.to_string()))?;
        let px = t.decode_level(0).map_err(|e| err(e.to_string()))?;
        return RgbaImage::from_raw(t.width, t.height, px).ok_or_else(|| err("beschädigt".into()));
    }
    // TGA hat keine Kennung am Dateianfang.
    let format = image::guess_format(bytes).ok().or_else(|| ImageFormat::from_path(name).ok()).ok_or_else(|| err("unbekanntes Bildformat".into()))?;
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(MAX_SOURCE), Some(MAX_SOURCE), Some(3 << 30));
    reader.limits(limits);
    Ok(reader.decode().map_err(|e| err(e.to_string()))?.into_rgba8())
}

/// Nächste Zweierpotenz, höchstens `max`.
fn edge(v: u32, max: u32) -> u32 {
    let v = v.max(4);
    let up = v.next_power_of_two();
    let nearest = if up - v > v - up / 2 { up / 2 } else { up };
    nearest.clamp(4, max.max(4))
}

fn encode(img: RgbaImage, max: u32, format: DdsFormat) -> Vec<u8> {
    // Seitenverhältnis behalten, wenn die größere Kante über dem Limit liegt.
    let (w, h) = img.dimensions();
    let shrink = (w.max(h) as f32 / max as f32).max(1.0);
    let size = (edge((w as f32 / shrink).round() as u32, max), edge((h as f32 / shrink).round() as u32, max));
    let img = if size == (w, h) { img } else { imageops::resize(&img, size.0, size.1, FilterType::Triangle) };
    let t = assets::TextureData::from_rgba8(size.0, size.1, img.into_raw());
    let mut data = Vec::new();
    for (level, px) in t.mips.iter().enumerate() {
        let (w, _) = t.mip_size(level);
        // Ganze Blockzeilen nebeneinander rechnen, der Encoder selbst ist einfädig.
        let bands: Vec<Vec<u8>> = px.par_chunks(w as usize * 4 * 16).map(|b| assets::encode::compress(w, b.len() as u32 / (w * 4), b, format)).collect();
        bands.into_iter().for_each(|b| data.extend(b));
    }
    let (fourcc, dxgi) = match format {
        DdsFormat::Bc7 => (b"DX10", Some(98)),
        DdsFormat::Bc1 => (b"DXT1", None),
    };
    assets::dds::build(size.0, size.1, t.mips.len() as u32, fourcc, dxgi, &data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_become_powers_of_two_within_the_limit() {
        assert_eq!([1, 5, 300, 400, 512, 1000, 5000].map(|v| edge(v, 2048)), [4, 4, 256, 512, 512, 1024, 2048]);
    }

    #[test]
    fn srgb_factor_round_trip() {
        assert_eq!(to_srgb(to_linear(128.0 / 255.0)), 128);
        assert_eq!(to_srgb(to_linear(1.0) * 0.5), 188);
    }
}
