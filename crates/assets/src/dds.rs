//! DDS (DirectDraw Surface): Header-Parser und Mip-Extraktion.
//!
//! Unterstützt: FourCC `DXT1`/`DXT2`/`DXT3`/`DXT4`/`DXT5`/`ATI1`/`BC4U`/`ATI2`/`BC5U`, den DX10-Header
//! (DXGI BC1–BC5/BC7 inkl. `_SRGB`, RGBA8/BGRA8/BGRX8, R8, RG8) und unkomprimierte Masken-Formate
//! (8/16/24/32 Bit, RGB/Luminanz/Alpha). Arrays: alle Schichten; Cube-Maps nur über [`cube_map`], sonst die erste Fläche.
//! Volumen-Texturen werden abgelehnt.
//!
//! Layout: `"DDS "`, 124 Byte `DDS_HEADER` (Pixelformat ab Offset 76), optional 20 Byte
//! `DDS_HEADER_DXT10`, danach pro Schicht/Fläche die Mip-Kette (größte Stufe zuerst).

use crate::format::TexFormat;
use crate::texture::TextureData;
use crate::TextureError;

const MAGIC: &[u8; 4] = b"DDS ";
const HEADER_LEN: usize = 128;
const DX10_LEN: usize = 20;

const DDSD_MIPMAPCOUNT: u32 = 0x2_0000;
const DDPF_ALPHAPIXELS: u32 = 0x1;
const DDPF_ALPHA: u32 = 0x2;
const DDPF_FOURCC: u32 = 0x4;
const DDPF_RGB: u32 = 0x40;
const DDPF_LUMINANCE: u32 = 0x2_0000;
const DDSCAPS2_CUBEMAP: u32 = 0x200;
const DDSCAPS2_VOLUME: u32 = 0x20_0000;
const DDS_RESOURCE_MISC_TEXTURECUBE: u32 = 0x4;

/// Pixel-Kodierung laut Header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DdsPixels {
    /// Block-komprimiert (BC1–BC7).
    Block(TexFormat),
    /// RGBA8 in Byte-Reihenfolge R, G, B, A.
    Rgba8,
    /// B, G, R, A.
    Bgra8,
    /// B, G, R, X (Alpha = 255).
    Bgrx8,
    R8,
    Rg8,
    /// Unkomprimiert über Bitmasken (Legacy-Header ohne FourCC).
    Masks { bits: u32, r: u32, g: u32, b: u32, a: u32, luminance: bool },
}

impl DdsPixels {
    pub(crate) fn level_size(self, w: u32, h: u32) -> usize {
        let (w, h) = (w.max(1) as usize, h.max(1) as usize);
        match self {
            DdsPixels::Block(f) => f.level_size(w as u32, h as u32),
            DdsPixels::Rgba8 | DdsPixels::Bgra8 | DdsPixels::Bgrx8 => w * h * 4,
            DdsPixels::R8 => w * h,
            DdsPixels::Rg8 => w * h * 2,
            DdsPixels::Masks { bits, .. } => w * h * (bits as usize / 8),
        }
    }
}

/// Geparster Header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DdsInfo {
    pub width: u32,
    pub height: u32,
    /// Mip-Stufen laut Header (mindestens 1).
    pub mip_count: u32,
    /// Schichten × Flächen (Cube = 6).
    pub layers: u32,
    pub is_cube: bool,
    pub pixels: DdsPixels,
    /// DX10-Format mit `_SRGB`.
    pub srgb: bool,
    /// DXGI-Format (nur mit DX10-Header).
    pub dxgi_format: Option<u32>,
    /// FourCC (falls gesetzt).
    pub fourcc: Option<[u8; 4]>,
    /// Beginn der Pixeldaten.
    pub data_offset: usize,
}

/// DX10 R16G16B16A16_FLOAT. Die ersten zwei Array-Slices bleiben bitgenau erhalten.
/// Das Basegame-Default-Array hat eine dritte Ebene, die Placeables nicht abfragen.
pub(crate) fn animation_planes(b: &[u8]) -> Result<Option<TextureData>, TextureError> {
    let start = HEADER_LEN + DX10_LEN;
    if b.len() < start || &b[84..88] != b"DX10" || u32_at(b, 128) != 10
        || u32_at(b, 132) != 3 || u32_at(b, 140) < 2 || u32_at(b, 136) & 4 != 0 {
        return Ok(None);
    }
    let (w,h,levels) = (u32_at(b,16),u32_at(b,12),u32_at(b,28).max(1));
    if w == 0 || h == 0 || w > 16384 || h > 8192 || levels > 15 {
        return Err(err(t!("Invalid size of the animation data")));
    }
    let format = TexFormat::Rgba16Float;
    let stride: usize = (0..levels).map(|i| format.level_size(w>>i,h>>i)).sum();
    let size = format.level_size(w,h);
    if b.len() < start + stride + size { return Err(err(t!("Animation data incomplete"))); }
    let pixels = [&b[start..start+size], &b[start+stride..start+stride+size]].concat();
    Ok(Some(TextureData { width:w, height:h*2, format, srgb_hint:Some(false), mips:vec![pixels], more_layers:Vec::new() }))
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn err(msg: impl Into<String>) -> TextureError {
    TextureError::Dds(msg.into())
}

/// DXGI-Format → (Pixel, sRGB).
pub fn dxgi_pixels(dxgi: u32) -> Option<(DdsPixels, bool)> {
    use TexFormat::*;
    Some(match dxgi {
        70 | 71 => (DdsPixels::Block(Bc1), false),
        72 => (DdsPixels::Block(Bc1), true),
        73 | 74 => (DdsPixels::Block(Bc2), false),
        75 => (DdsPixels::Block(Bc2), true),
        76 | 77 => (DdsPixels::Block(Bc3), false),
        78 => (DdsPixels::Block(Bc3), true),
        79 | 80 => (DdsPixels::Block(Bc4), false),
        82 | 83 => (DdsPixels::Block(Bc5), false),
        97 | 98 => (DdsPixels::Block(Bc7), false),
        99 => (DdsPixels::Block(Bc7), true),
        27 | 28 | 30 => (DdsPixels::Rgba8, false),
        29 => (DdsPixels::Rgba8, true),
        87 | 90 => (DdsPixels::Bgra8, false),
        91 => (DdsPixels::Bgra8, true),
        88 | 92 => (DdsPixels::Bgrx8, false),
        93 => (DdsPixels::Bgrx8, true),
        60..=62 => (DdsPixels::R8, false),
        48..=50 => (DdsPixels::Rg8, false),
        _ => return None,
    })
}

/// Liest den Header (prüft Magic, Größen, Format).
pub fn parse_header(b: &[u8]) -> Result<DdsInfo, TextureError> {
    if b.len() < HEADER_LEN || &b[0..4] != MAGIC {
        return Err(err(t!("not a DDS file (magic missing)")));
    }
    if u32_at(b, 4) != 124 {
        return Err(err(t!("invalid header size {}", u32_at(b, 4))));
    }
    let flags = u32_at(b, 8);
    let height = u32_at(b, 12);
    let width = u32_at(b, 16);
    let mips = if flags & DDSD_MIPMAPCOUNT != 0 || u32_at(b, 28) > 1 { u32_at(b, 28).max(1) } else { 1 };
    if mips > 32 { return Err(err(t!("Too many mip levels"))); }
    if width == 0 || height == 0 || width > 65536 || height > 65536 {
        return Err(err(t!("invalid size {width}x{height}")));
    }
    let pf_flags = u32_at(b, 80);
    let four: [u8; 4] = b[84..88].try_into().expect("4 Byte");
    let caps2 = u32_at(b, 112);
    if caps2 & DDSCAPS2_VOLUME != 0 && u32_at(b, 24) > 1 {
        return Err(TextureError::Unsupported(t!("DDS volume texture").into()));
    }
    let mut is_cube = caps2 & DDSCAPS2_CUBEMAP != 0;
    let mut layers = if is_cube { 6 } else { 1 };
    let mut srgb = false;
    let mut dxgi_format = None;
    let mut data_offset = HEADER_LEN;
    let fourcc = (pf_flags & DDPF_FOURCC != 0).then_some(four);
    let pixels = if let Some(fc) = fourcc {
        use TexFormat::*;
        match &fc {
            b"DXT1" => DdsPixels::Block(Bc1),
            b"DXT2" | b"DXT3" => DdsPixels::Block(Bc2),
            b"DXT4" | b"DXT5" => DdsPixels::Block(Bc3),
            b"ATI1" | b"BC4U" => DdsPixels::Block(Bc4),
            b"ATI2" | b"BC5U" => DdsPixels::Block(Bc5),
            b"DX10" => {
                if b.len() < HEADER_LEN + DX10_LEN {
                    return Err(err(t!("DX10 header cut off")));
                }
                let dxgi = u32_at(b, 128);
                let dim = u32_at(b, 132);
                if dim == 4 {
                    return Err(TextureError::Unsupported(t!("DDS volume texture (DX10)").into()));
                }
                if u32_at(b, 136) & DDS_RESOURCE_MISC_TEXTURECUBE != 0 {
                    is_cube = true;
                }
                layers = u32_at(b, 140).max(1) * if is_cube { 6 } else { 1 };
                data_offset += DX10_LEN;
                dxgi_format = Some(dxgi);
                let (p, s) = dxgi_pixels(dxgi).ok_or_else(|| TextureError::Unsupported(t!("DXGI format {dxgi}")))?;
                srgb = s;
                p
            }
            other => {
                return Err(TextureError::Unsupported(format!(
                    "FourCC {:?} ({})",
                    String::from_utf8_lossy(other),
                    u32::from_le_bytes(*other)
                )))
            }
        }
    } else if pf_flags & (DDPF_RGB | DDPF_LUMINANCE | DDPF_ALPHA) != 0 {
        let bits = u32_at(b, 88);
        if !matches!(bits, 8 | 16 | 24 | 32) {
            return Err(TextureError::Unsupported(t!("{bits} bits per pixel")));
        }
        let a = if pf_flags & (DDPF_ALPHAPIXELS | DDPF_ALPHA) != 0 { u32_at(b, 104) } else { 0 };
        let (r, g, bl) = (u32_at(b, 92), u32_at(b, 96), u32_at(b, 100));
        match (bits, r, g, bl, a) {
            (32, 0xff, 0xff00, 0xff_0000, 0xff00_0000) => DdsPixels::Rgba8,
            (32, 0xff_0000, 0xff00, 0xff, 0xff00_0000) => DdsPixels::Bgra8,
            (32, 0xff_0000, 0xff00, 0xff, 0) => DdsPixels::Bgrx8,
            _ => DdsPixels::Masks { bits, r, g, b: bl, a, luminance: pf_flags & DDPF_LUMINANCE != 0 },
        }
    } else {
        return Err(TextureError::Unsupported(t!("Pixel format flags {pf_flags:#x}")));
    };
    Ok(DdsInfo { width, height, mip_count: mips, layers, is_cube, pixels, srgb, dxgi_format, fourcc, data_offset })
}

/// Größe einer kompletten Mip-Kette (einer Schicht/Fläche) in Bytes.
pub fn chain_size(info: &DdsInfo) -> usize {
    (0..info.mip_count).map(|l| info.pixels.level_size(info.width >> l, info.height >> l)).sum()
}

/// Lädt die erste Schicht/Fläche. `skip` = Anzahl der größten Mip-Stufen, die übersprungen werden
/// (Speicherbudget; es bleibt immer mindestens eine Stufe). Abgeschnittene Dateien: alle vollständig
/// vorhandenen Stufen werden übernommen (mindestens Stufe `skip`, sonst Fehler).
pub fn decode(bytes: &[u8], skip: u32) -> Result<TextureData, TextureError> {
    let info = parse_header(bytes)?;
    let skip = skip.min(info.mip_count - 1);
    let offset = info.mip_offset(skip);
    decode_tail(&info, skip, bytes.get(offset..).unwrap_or_default())
}

/// Höchste Anzahl geladener Schichten eines Textur-Arrays.
const MAX_LAYERS: u32 = 256;

/// Weitere Schichten eines Arrays zu `first` (Schicht 0, aus `decode`/`decode_tail` mit demselben `skip`).
/// `bytes` beginnt am Dateianfang. Unvollständige Schichten am Dateiende entfallen.
pub(crate) fn add_layers(info: &DdsInfo, skip: u32, bytes: &[u8], first: &mut TextureData) {
    if info.is_cube || first.mips.len() != (info.mip_count - skip) as usize {
        return;
    }
    let chain = chain_size(info);
    for layer in 1..info.layers.min(MAX_LAYERS) as usize {
        let Some(src) = bytes.get(info.mip_offset(skip) + layer * chain..info.data_offset + (layer + 1) * chain) else { break };
        let Ok(t) = decode_tail(info, skip, src) else { break };
        first.more_layers.push(t.mips);
    }
}

/// HDR-Cube-Map (BC6H ohne Vorzeichen, DXGI 94/95), z. B. `shared/default_env.dds`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CubeMap {
    pub size: u32,
    /// Mip-Ketten der Flächen +X, -X, +Y, -Y, +Z, -Z.
    pub faces: Vec<Vec<Vec<u8>>>,
}

pub fn cube_map(b: &[u8]) -> Result<CubeMap, TextureError> {
    let start = HEADER_LEN + DX10_LEN;
    if b.len() < start || &b[0..4] != MAGIC || &b[84..88] != b"DX10" {
        return Err(err(t!("Environment image: not a DX10 DDS")));
    }
    if u32_at(b, 136) & DDS_RESOURCE_MISC_TEXTURECUBE == 0 || !matches!(u32_at(b, 128), 94 | 95) {
        return Err(TextureError::Unsupported(t!("Environment image: a cube map in BC6H is expected").into()));
    }
    let (size, mips) = (u32_at(b, 12), u32_at(b, 28).max(1));
    if size != u32_at(b, 16) || !size.is_power_of_two() || !(4..=4096).contains(&size) || mips > size.ilog2() + 1 {
        return Err(err(t!("Environment image: invalid size {size}, {mips} levels")));
    }
    let mut at = start;
    let mut faces = Vec::with_capacity(6);
    for _ in 0..6 {
        let mut chain = Vec::with_capacity(mips as usize);
        for l in 0..mips {
            let n = TexFormat::Bc7.level_size((size >> l).max(1), (size >> l).max(1));
            chain.push(b.get(at..at + n).ok_or_else(|| err(t!("Environment image cut off")))?.to_vec());
            at += n;
        }
        faces.push(chain);
    }
    Ok(CubeMap { size, faces })
}

impl DdsInfo {
    pub(crate) fn mip_offset(&self, skip: u32) -> usize {
        self.data_offset + (0..skip).map(|i| self.pixels.level_size(self.width >> i, self.height >> i)).sum::<usize>()
    }
}

pub(crate) fn decode_tail(info: &DdsInfo, skip: u32, bytes: &[u8]) -> Result<TextureData, TextureError> {
    let mut off = 0;
    let mut mips = Vec::new();
    for level in skip..info.mip_count {
        let (w, h) = ((info.width >> level).max(1), (info.height >> level).max(1));
        let size = info.pixels.level_size(w, h);
        let Some(src) = bytes.get(off..off + size) else { break };
        off += size;
        mips.push(convert_level(info.pixels, src, w, h));
    }
    if mips.is_empty() {
        return Err(err(t!("Pixel data cut off ({} bytes, level {skip} missing)", bytes.len())));
    }
    let format = match info.pixels {
        DdsPixels::Block(f) => f,
        _ => TexFormat::Rgba8,
    };
    Ok(TextureData {
        width: (info.width >> skip).max(1),
        height: (info.height >> skip).max(1),
        format,
        srgb_hint: info.dxgi_format.map(|_| info.srgb),
        mips,
        more_layers: Vec::new(),
    })
}

fn convert_level(p: DdsPixels, src: &[u8], w: u32, h: u32) -> Vec<u8> {
    let n = (w * h) as usize;
    match p {
        DdsPixels::Block(_) | DdsPixels::Rgba8 => src.to_vec(),
        DdsPixels::Bgra8 => src.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], c[3]]).collect(),
        DdsPixels::Bgrx8 => src.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], 255]).collect(),
        DdsPixels::R8 => src.iter().flat_map(|&r| [r, 0, 0, 255]).collect(),
        DdsPixels::Rg8 => src.chunks_exact(2).flat_map(|c| [c[0], c[1], 0, 255]).collect(),
        DdsPixels::Masks { bits, r, g, b, a, luminance } => {
            let bpp = bits as usize / 8;
            let mut out = Vec::with_capacity(n * 4);
            for px in src.chunks_exact(bpp).take(n) {
                let mut v = 0u32;
                for (i, &byte) in px.iter().enumerate() {
                    v |= (byte as u32) << (8 * i);
                }
                let ch = |m: u32, default: u8| if m == 0 { default } else { mask_to_u8(v, m) };
                if luminance {
                    let l = ch(r, 0);
                    out.extend_from_slice(&[l, l, l, ch(a, 255)]);
                } else if r == 0 && g == 0 && b == 0 {
                    // reines Alpha-Format (A8)
                    out.extend_from_slice(&[255, 255, 255, ch(a, 255)]);
                } else {
                    out.extend_from_slice(&[ch(r, 0), ch(g, 0), ch(b, 0), ch(a, 255)]);
                }
            }
            out
        }
    }
}

/// Wert unter der Bitmaske auf 0..255 skalieren.
fn mask_to_u8(v: u32, mask: u32) -> u8 {
    let shift = mask.trailing_zeros();
    let max = mask >> shift;
    let x = (v & mask) >> shift;
    ((x as u64 * 255 + max as u64 / 2) / max as u64) as u8
}

/// Test-/Werkzeug-Hilfe: schreibt einen DDS-Header (Legacy-FourCC oder DX10) vor die Daten.
pub fn build(width: u32, height: u32, mips: u32, fourcc: &[u8; 4], dxgi: Option<u32>, data: &[u8]) -> Vec<u8> {
    let mut h = vec![0u8; HEADER_LEN];
    h[0..4].copy_from_slice(MAGIC);
    let put = |h: &mut Vec<u8>, o: usize, v: u32| h[o..o + 4].copy_from_slice(&v.to_le_bytes());
    put(&mut h, 4, 124);
    put(&mut h, 8, 0x1 | 0x2 | 0x4 | 0x1000 | if mips > 1 { DDSD_MIPMAPCOUNT } else { 0 });
    put(&mut h, 12, height);
    put(&mut h, 16, width);
    put(&mut h, 28, mips);
    put(&mut h, 76, 32);
    put(&mut h, 80, DDPF_FOURCC);
    h[84..88].copy_from_slice(fourcc);
    put(&mut h, 108, if mips > 1 { 0x40_1000 } else { 0x1000 });
    if let Some(d) = dxgi {
        let mut x = vec![0u8; DX10_LEN];
        x[0..4].copy_from_slice(&d.to_le_bytes());
        x[4..8].copy_from_slice(&3u32.to_le_bytes()); // TEXTURE2D
        x[12..16].copy_from_slice(&1u32.to_le_bytes()); // arraySize
        h.extend_from_slice(&x);
    }
    h.extend_from_slice(data);
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unkomprimierter Legacy-Header mit Masken.
    fn build_masks(w: u32, h: u32, bits: u32, masks: [u32; 4], pf_flags: u32, data: &[u8]) -> Vec<u8> {
        let mut b = build(w, h, 1, b"\0\0\0\0", None, data);
        let put = |b: &mut Vec<u8>, o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut b, 80, pf_flags);
        put(&mut b, 88, bits);
        for (i, m) in masks.iter().enumerate() {
            put(&mut b, 92 + 4 * i, *m);
        }
        b
    }

    #[test]
    fn animation_keeps_half_floats_and_skips_lower_mips() {
        let mut b = build(2, 1, 2, b"DX10", Some(10), &[1;48]);
        b[140..144].copy_from_slice(&2u32.to_le_bytes());
        b[148+24..].fill(2);
        let t = animation_planes(&b).unwrap().unwrap();
        assert_eq!((t.width,t.height,t.format),(2,2,TexFormat::Rgba16Float));
        assert_eq!(t.mips[0], [[1;16],[2;16]].concat());
        assert!(animation_planes(&b[..180]).is_err());
    }

    #[test]
    fn bc1_mip_chain_and_skip() {
        // 16x8 BC1, volle Kette: 16x8 (4x2 Blöcke), 8x4 (2x1), 4x2 (1), 2x1 (1), 1x1 (1)
        let sizes = [64usize, 16, 8, 8, 8];
        let data: Vec<u8> = sizes.iter().enumerate().flat_map(|(i, &s)| vec![i as u8; s]).collect();
        let f = build(16, 8, 5, b"DXT1", None, &data);
        let info = parse_header(&f).unwrap();
        assert_eq!((info.width, info.height, info.mip_count, info.layers), (16, 8, 5, 1));
        assert_eq!(info.pixels, DdsPixels::Block(TexFormat::Bc1));
        assert_eq!(chain_size(&info), 104);
        let t = decode(&f, 0).unwrap();
        assert_eq!(t.mips.len(), 5);
        assert_eq!(t.mips.iter().map(Vec::len).collect::<Vec<_>>(), sizes);
        assert_eq!(t.srgb_hint, None);
        let t = decode(&f, 2).unwrap();
        assert_eq!((t.width, t.height, t.mips.len()), (4, 2, 3));
        assert!(t.mips[0].iter().all(|&b| b == 2));
        // überspringen nie bis "nichts"
        assert_eq!(decode(&f, 99).unwrap().mips.len(), 1);
    }

    #[test]
    fn dx10_bc7_srgb_and_formats() {
        let f = build(4, 4, 1, b"DX10", Some(99), &[7u8; 16]);
        let info = parse_header(&f).unwrap();
        assert_eq!(info.pixels, DdsPixels::Block(TexFormat::Bc7));
        assert!(info.srgb);
        assert_eq!(info.data_offset, 148);
        let t = decode(&f, 0).unwrap();
        assert_eq!((t.format, t.srgb_hint), (TexFormat::Bc7, Some(true)));
        assert_eq!(dxgi_pixels(98), Some((DdsPixels::Block(TexFormat::Bc7), false)));
        assert_eq!(dxgi_pixels(83), Some((DdsPixels::Block(TexFormat::Bc5), false)));
        assert_eq!(dxgi_pixels(80), Some((DdsPixels::Block(TexFormat::Bc4), false)));
        assert_eq!(dxgi_pixels(77), Some((DdsPixels::Block(TexFormat::Bc3), false)));
        assert!(dxgi_pixels(95).is_none(), "BC6H nicht unterstützt");
        for (fc, fmt) in [(b"DXT5", TexFormat::Bc3), (b"ATI2", TexFormat::Bc5), (b"ATI1", TexFormat::Bc4), (b"DXT3", TexFormat::Bc2)] {
            let f = build(4, 4, 1, fc, None, &[0u8; 16]);
            assert_eq!(parse_header(&f).unwrap().pixels, DdsPixels::Block(fmt));
        }
    }

    #[test]
    fn arrays_keep_every_layer() {
        // 8x8 BC1 mit zwei Stufen (32 + 8 Byte), drei Schichten
        let data: Vec<u8> = (0..3u8).flat_map(|l| [vec![10 * l; 32], vec![10 * l + 1; 8]].concat()).collect();
        let mut f = build(8, 8, 2, b"DX10", Some(71), &data);
        f[140..144].copy_from_slice(&3u32.to_le_bytes());
        for (max_size, level) in [(8, 0), (4, 1)] {
            let t = crate::load_texture_bytes(&f, &crate::LoadOptions { max_size }).unwrap();
            assert_eq!(t.more_layers.len(), 2);
            assert_eq!(t.mips[0][0], level);
            assert_eq!((t.more_layers[0][0][0], t.more_layers[1].last().unwrap()[0]), (10 + level, 21));
            assert_eq!(t.byte_size(), 3 * t.mips.iter().map(Vec::len).sum::<usize>());
            let rgba = t.decompressed().unwrap();
            assert_eq!(rgba.more_layers[1].len(), rgba.mips.len());
        }
        // abgeschnittene letzte Schicht entfällt
        assert_eq!(crate::load_texture_bytes(&f[..f.len() - 1], &Default::default()).unwrap().more_layers.len(), 1);
    }

    #[test]
    fn cube_maps_split_into_faces() {
        let data: Vec<u8> = (0..6u8).flat_map(|f| [vec![f; 64], vec![f + 10; 16]].concat()).collect();
        let mut f = build(8, 8, 2, b"DX10", Some(95), &data);
        assert!(cube_map(&f).is_err(), "kein Cube-Flag");
        f[136..140].copy_from_slice(&4u32.to_le_bytes());
        let c = cube_map(&f).unwrap();
        assert_eq!((c.size, c.faces.len(), c.faces[5][0].len(), c.faces[5][1][0]), (8, 6, 64, 15));
        assert!(cube_map(&f[..f.len() - 1]).is_err());
    }

    #[test]
    fn truncated_and_invalid() {
        let f = build(8, 8, 4, b"DXT1", None, &[0u8; 32 + 8]); // Stufe 0 + 1 vollständig, Rest fehlt
        let t = decode(&f, 0).unwrap();
        assert_eq!(t.mips.len(), 2);
        assert!(decode(&build(8, 8, 1, b"DXT1", None, &[0u8; 10]), 0).is_err());
        assert!(parse_header(b"PNG").is_err());
        assert!(matches!(parse_header(&build(4, 4, 1, b"XYZW", None, &[])), Err(TextureError::Unsupported(_))));
        assert!(matches!(parse_header(&build(4, 4, 1, b"DX10", Some(95), &[])), Err(TextureError::Unsupported(_))));
    }

    #[test]
    fn uncompressed_masks_are_converted_to_rgba() {
        // BGRA8 (A8R8G8B8)
        let f = build_masks(2, 1, 32, [0xff_0000, 0xff00, 0xff, 0xff00_0000], DDPF_RGB | DDPF_ALPHAPIXELS, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(parse_header(&f).unwrap().pixels, DdsPixels::Bgra8);
        assert_eq!(decode(&f, 0).unwrap().mips[0], vec![3, 2, 1, 4, 7, 6, 5, 8]);
        // BGR 24 Bit
        let f = build_masks(1, 1, 24, [0xff_0000, 0xff00, 0xff, 0], DDPF_RGB, &[10, 20, 30]);
        assert_eq!(decode(&f, 0).unwrap().mips[0], vec![30, 20, 10, 255]);
        // L8
        let f = build_masks(2, 1, 8, [0xff, 0, 0, 0], DDPF_LUMINANCE, &[9, 200]);
        assert_eq!(decode(&f, 0).unwrap().mips[0], vec![9, 9, 9, 255, 200, 200, 200, 255]);
        // R5G6B5
        let f = build_masks(1, 1, 16, [0xf800, 0x07e0, 0x001f, 0], DDPF_RGB, &0xf81fu16.to_le_bytes());
        assert_eq!(decode(&f, 0).unwrap().mips[0], vec![255, 0, 255, 255]);
    }
}
