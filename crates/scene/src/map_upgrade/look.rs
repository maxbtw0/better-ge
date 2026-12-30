//! How a ground texture looks, and its conversion into the format of FS25.
//!
//! FS25 stacks the textures of all layers in one array per kind, so size, compression and mip count have to be the
//! same everywhere. A texture that differs is not loaded and its layer turns black. Diffuse maps are BC7 in both
//! games, normal maps moved from BC7 to BC1.

use std::path::Path;

use assets::encode::{compress, DdsFormat};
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
}

fn layout(bytes: &[u8]) -> Option<Layout> {
    let info = dds::parse_header(bytes).ok()?;
    let format = match (bytes.get(84..88)?, bytes.get(128..132)?) {
        (b"DXT1", _) => DdsFormat::Bc1,
        (b"DX10", [98, 0, 0, 0]) => DdsFormat::Bc7,
        _ => return None,
    };
    Some(Layout { size: (info.width, info.height), mips: info.mip_count.max(1), format })
}

/// Nearest whole factor per axis: ground textures are powers of two.
fn resize(t: &mut TextureData, (w, h): (u32, u32)) {
    t.limit_size(w.max(h));
    let (tw, th) = (t.width, t.height);
    if (tw, th) == (w, h) {
        return;
    }
    let src = &t.mips[0];
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let at = ((y * th / h * tw + x * tw / w) * 4) as usize;
            px.extend_from_slice(&src[at..at + 4]);
        }
    }
    *t = TextureData::from_rgba8(w, h, px);
}

/// `file` as DDS with the layout of `reference`. `None` if it has that layout already.
pub(super) fn matching(file: &Path, reference: &Path) -> Result<Option<Vec<u8>>> {
    let read = |path: &Path| -> Result<Vec<u8>> {
        let path = assets::resolve_texture_path(path).ok_or_else(|| invalid(t!("Texture missing: {}", path.display())))?;
        std::fs::read(&path).map_err(|source| crate::SceneError::Io { path, source })
    };
    let bytes = read(file)?;
    let want = layout(&read(reference)?).ok_or_else(|| invalid(t!("Unknown texture format: {}", reference.display())))?;
    if layout(&bytes) == Some(want) {
        return Ok(None);
    }
    let picture = assets::load_texture_bytes(&bytes, &LoadOptions { max_size: u32::MAX }).map_err(invalid)?;
    let mut t = TextureData::from_rgba8(picture.width, picture.height, picture.decode_level(0).map_err(invalid)?);
    resize(&mut t, want.size);
    let mut data = Vec::new();
    for level in 0..want.mips as usize {
        let (w, h) = t.mip_size(level);
        data.extend(compress(w, h, &t.mips[level], want.format));
    }
    let (code, dxgi) = match want.format {
        DdsFormat::Bc1 => (b"DXT1", None),
        DdsFormat::Bc7 => (b"DX10", Some(98)),
    };
    Ok(Some(dds::build(want.size.0, want.size.1, want.mips, code, dxgi, &data)))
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
        match format {
            DdsFormat::Bc1 => dds::build(size, size, mips, b"DXT1", None, &data),
            DdsFormat::Bc7 => dds::build(size, size, mips, b"DX10", Some(98), &data),
        }
    }

    #[test]
    fn kept_normal_maps_take_the_layout_of_fs25() {
        let reference = file("reference", &plain(16, [128, 128, 90, 255], DdsFormat::Bc1, 3));
        for size in [8, 16, 32] {
            let old = file(&format!("old{size}"), &plain(size, [120, 130, 20, 110], DdsFormat::Bc7, 2));
            let new = matching(&old, &reference).unwrap().expect("BC7 has to change");
            assert_eq!(layout(&new), Some(Layout { size: (16, 16), mips: 3, format: DdsFormat::Bc1 }));
            assert_eq!(new.len(), std::fs::read(&reference).unwrap().len());
            let px = assets::load_texture_bytes(&new, &LoadOptions { max_size: 16 }).unwrap().decode_level(0).unwrap();
            // The gloss in the blue channel stays, the unused alpha is gone.
            assert!(px.chunks(4).all(|p| p[2].abs_diff(20) < 6 && p[3] == 255), "{:?}", &px[..4]);
            std::fs::remove_file(old).unwrap();
        }
        assert_eq!(matching(&reference, &reference).unwrap(), None);
        std::fs::remove_file(reference).unwrap();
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
