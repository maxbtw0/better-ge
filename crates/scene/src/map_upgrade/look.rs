//! How a ground texture looks, and its conversion into the format of FS25.
//!
//! FS25 stacks the textures of all layers in one array per kind, so size, compression and mip count have to be the
//! same everywhere. A texture that differs is not loaded and its layer turns black. Diffuse maps are BC7 in both
//! games, normal maps moved from BC7 to BC1.

use std::path::Path;

use assets::encode::{compress, DdsFormat, with_mips};
use assets::{dds, LoadOptions, TextureData};

use super::{invalid, Result};

/// Mean color and contrast in CIELAB, so that a distance matches what the eye sees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Look {
    mean: [f32; 3],
    /// Spread of brightness and of color.
    spread: [f32; 2],
}

fn lab(px: &[u8]) -> [f32; 3] {
    let lin = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let (r, g, b) = (lin(px[0]), lin(px[1]), lin(px[2]));
    let f = |t: f32| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
    let x = f((0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.9505);
    let y = f(0.2126 * r + 0.7152 * g + 0.0722 * b);
    let z = f((0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.089);
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

impl Look {
    pub fn of(rgba: &[u8]) -> Option<Look> {
        let points = rgba.chunks_exact(4).map(lab).collect::<Vec<_>>();
        if points.is_empty() {
            return None;
        }
        let n = points.len() as f32;
        let mean: [f32; 3] = std::array::from_fn(|c| points.iter().map(|p| p[c]).sum::<f32>() / n);
        let var: [f32; 3] = std::array::from_fn(|c| points.iter().map(|p| (p[c] - mean[c]).powi(2)).sum::<f32>() / n);
        Some(Look { mean, spread: [var[0].sqrt(), (var[1] + var[2]).sqrt()] })
    }

    /// Small mip of a texture on disk (`.png` names find their `.dds`).
    pub fn load(path: &Path) -> Option<Look> {
        assets::load_rgba(path, 64).ok().and_then(|(_, _, px)| Look::of(&px))
    }

    /// Average of several variants.
    pub fn mean(list: &[Look]) -> Option<Look> {
        let n = list.len() as f32;
        let avg = |f: &dyn Fn(&Look) -> f32| list.iter().map(f).sum::<f32>() / n;
        (!list.is_empty())
            .then(|| Look { mean: std::array::from_fn(|c| avg(&|l| l.mean[c])), spread: std::array::from_fn(|c| avg(&|l| l.spread[c])) })
    }

    /// 0 for equal pictures. From about 10 on the difference is obvious.
    pub fn distance(&self, other: &Look) -> f32 {
        let color = (0..3).map(|c| (self.mean[c] - other.mean[c]).powi(2)).sum::<f32>().sqrt();
        let detail = (0..2).map(|c| (self.spread[c] - other.spread[c]).abs()).sum::<f32>();
        color + 0.5 * detail
    }
}

/// What has to match within a texture array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    size: (u32, u32),
    mips: u32,
    format: DdsFormat,
    /// Marked as four channels.
    alpha: bool,
}

fn layout(bytes: &[u8]) -> Option<Layout> {
    let info = dds::parse_header(bytes).ok()?;
    let format = match (bytes.get(84..88)?, bytes.get(128..132)?) {
        (b"DXT1", _) => DdsFormat::Bc1,
        (b"DX10", [98, 0, 0, 0]) => DdsFormat::Bc7,
        _ => return None,
    };
    // What the engine reads: more than one mip only with the flag for it, the channels of BC7 only from this field.
    let word = |o: usize| u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
    let mips = if word(108) & 0x40_0000 != 0 { info.mip_count.max(1) } else { 1 };
    let alpha = format == DdsFormat::Bc7 && word(40) & 4 != 0;
    Some(Layout { size: (info.width, info.height), mips, format, alpha })
}

/// Bilinear, ground textures tile at their edges.
fn resize(t: &mut TextureData, (w, h): (u32, u32)) {
    t.limit_size(w.max(h));
    let (tw, th) = (t.width, t.height);
    if (tw, th) == (w, h) {
        return;
    }
    let src = &t.mips[0];
    let axis = |v: u32, to: u32, from: u32| {
        let p = (v as f32 + 0.5) * from as f32 / to as f32 - 0.5;
        let low = p.floor();
        ((low as i32).rem_euclid(from as i32) as u32, (low as i32 + 1).rem_euclid(from as i32) as u32, p - low)
    };
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let (y0, y1, fy) = axis(y, h, th);
        for x in 0..w {
            let (x0, x1, fx) = axis(x, w, tw);
            for c in 0..4 {
                let at = |x: u32, y: u32| src[((y * tw + x) * 4 + c) as usize] as f32;
                let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
                let bottom = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
                px.push((top * (1.0 - fy) + bottom * fy).round() as u8);
            }
        }
    }
    *t = TextureData::from_rgba8(w, h, px);
}

fn picture(bytes: &[u8], size: (u32, u32)) -> Result<TextureData> {
    let p = assets::load_texture_bytes(bytes, &LoadOptions { max_size: u32::MAX }).map_err(invalid)?;
    let mut t = TextureData::from_rgba8(p.width, p.height, p.decode_level(0).map_err(invalid)?);
    resize(&mut t, size);
    Ok(t)
}

/// `file` as DDS with the layout of `reference`. `None` if it has that layout already.
///
/// `gloss` is the specular map of a normal map from FS22: its red channel moves into the blue one of the normal map,
/// where FS25 reads how smooth the surface is.
pub(super) fn matching(file: &Path, reference: &Path, gloss: Option<&Path>) -> Result<Option<Vec<u8>>> {
    let read = |path: &Path| -> Result<Vec<u8>> {
        let path = assets::resolve_texture_path(path).ok_or_else(|| invalid(t!("Texture missing: {}", path.display())))?;
        std::fs::read(&path).map_err(|source| crate::SceneError::Io { path, source })
    };
    let bytes = read(file)?;
    let want = layout(&read(reference)?).ok_or_else(|| invalid(t!("Unknown texture format: {}", reference.display())))?;
    if layout(&bytes) == Some(want) && gloss.is_none() {
        return Ok(None);
    }
    let mut t = picture(&bytes, want.size)?;
    if let Some(gloss) = gloss {
        let gloss = picture(&read(gloss)?, want.size)?;
        let mut px = std::mem::take(&mut t.mips[0]);
        px.chunks_exact_mut(4).zip(gloss.mips[0].chunks_exact(4)).for_each(|(p, g)| p[2] = g[0]);
        t = TextureData::from_rgba8(want.size.0, want.size.1, px);
    }
    let mut data = Vec::new();
    for level in 0..want.mips as usize {
        let (w, h) = t.mip_size(level);
        data.extend(compress(w, h, &t.mips[level], want.format));
    }
    Ok(Some(with_mips(want.size.0, want.size.1, want.mips, want.format, &data)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("better_ge_look_{}_{name}.dds", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn plain(size: u32, rgba: [u8; 4], format: DdsFormat, mips: u32) -> Vec<u8> {
        let t = TextureData::from_rgba8(size, size, rgba.repeat((size * size) as usize));
        let data = (0..mips as usize).flat_map(|l| compress(t.mip_size(l).0, t.mip_size(l).1, &t.mips[l], format)).collect::<Vec<_>>();
        with_mips(size, size, mips, format, &data)
    }

    #[test]
    fn kept_normal_maps_take_the_layout_of_fs25() {
        let reference = file("reference", &plain(16, [128, 128, 90, 255], DdsFormat::Bc1, 3));
        for size in [8, 16, 32] {
            let old = file(&format!("old{size}"), &plain(size, [120, 130, 20, 110], DdsFormat::Bc7, 2));
            let new = matching(&old, &reference, None).unwrap().expect("BC7 has to change");
            assert_eq!(layout(&new), Some(Layout { size: (16, 16), mips: 3, format: DdsFormat::Bc1, alpha: false }));
            assert_eq!(new.len(), std::fs::read(&reference).unwrap().len());
            let px = assets::load_texture_bytes(&new, &LoadOptions { max_size: 16 }).unwrap().decode_level(0).unwrap();
            // The gloss in the blue channel stays, the unused alpha is gone.
            assert!(px.chunks(4).all(|p| p[2].abs_diff(20) < 6 && p[3] == 255), "{:?}", &px[..4]);
            std::fs::remove_file(old).unwrap();
        }
        assert_eq!(matching(&reference, &reference, None).unwrap(), None);
        // Same picture data, but the engine would ignore the mips of this header.
        let mut bare = std::fs::read(&reference).unwrap();
        bare[108..112].copy_from_slice(&0x1000u32.to_le_bytes());
        let bare = file("bare", &bare);
        assert!(matching(&bare, &reference, None).unwrap().is_some());
        std::fs::remove_file(bare).unwrap();
        std::fs::remove_file(reference).unwrap();
    }

    #[test]
    fn gloss_moves_into_the_normal_map() {
        let normal = file("gloss_normal", &plain(16, [128, 128, 250, 255], DdsFormat::Bc1, 3));
        let specular = file("gloss_specular", &plain(8, [24, 200, 0, 255], DdsFormat::Bc1, 2));
        let new = matching(&normal, &normal, Some(&specular)).unwrap().unwrap();
        let t = assets::load_texture_bytes(&new, &LoadOptions { max_size: 16 }).unwrap();
        for level in 0..3 {
            assert!(t.decode_level(level).unwrap().chunks(4).all(|p| p[2].abs_diff(24) < 6 && p[0].abs_diff(128) < 6), "{level}");
        }
        std::fs::remove_file(normal).unwrap();
        std::fs::remove_file(specular).unwrap();
    }

    #[test]
    fn distance_follows_the_eye() {
        let look = |c: [u8; 3]| Look::of(&[c[0], c[1], c[2], 255].repeat(16)).unwrap();
        let (brown, similar, dark, green) = (look([100, 85, 65]), look([102, 88, 73]), look([62, 54, 47]), look([85, 100, 50]));
        assert_eq!(brown.distance(&brown), 0.0);
        assert!(brown.distance(&similar) < 6.0);
        assert!(brown.distance(&dark) > 10.0 && brown.distance(&green) > 10.0);
    }
}
