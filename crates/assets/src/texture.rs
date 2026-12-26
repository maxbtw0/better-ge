//! Geladene Texturdaten (CPU), Mip-Begrenzung, CPU-Dekompression und Alpha-Analyse.

use std::path::Path;

use crate::dds;
use crate::format::TexFormat;
use crate::png_load::decode_png;
use crate::TextureError;

/// Optionen für [`load_texture`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadOptions {
    /// Größte Kantenlänge der obersten geladenen Mip-Stufe (größere Stufen werden übersprungen).
    pub max_size: u32,
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self { max_size: 2048 }
    }
}

/// Texturdaten mit Mip-Kette (größte Stufe zuerst).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureData {
    pub width: u32,
    pub height: u32,
    pub format: TexFormat,
    /// `Some(true)`, wenn die Datei ausdrücklich sRGB ist (DX10 `_SRGB`), `Some(false)` bei DX10 ohne sRGB,
    /// `None` ohne Angabe (Legacy-DDS, PNG). Der Aufrufer entscheidet nach Verwendung (Diffuse = sRGB).
    pub srgb_hint: Option<bool>,
    pub mips: Vec<Vec<u8>>,
    /// Weitere Schichten eines Textur-Arrays (je eine Mip-Kette wie `mips`); sonst leer.
    pub more_layers: Vec<Vec<Vec<u8>>>,
}

/// Ergebnis von [`TextureData::alpha_info`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlphaInfo {
    /// Kleinster Alpha-Wert (0..255) der analysierten Stufe.
    pub min_alpha: u8,
    /// Anteil der Texel mit Alpha < 0,5.
    pub below_half: f32,
}

impl AlphaInfo {
    /// Alpha wird tatsächlich genutzt (Ausschnitte/Transparenz) – Grundlage für Alpha-Test [H].
    pub fn is_used(&self) -> bool {
        self.min_alpha < 128
    }
}

impl TextureData {
    pub fn mip_size(&self, level: usize) -> (u32, u32) {
        ((self.width >> level).max(1), (self.height >> level).max(1))
    }

    /// Belegter Speicher aller Stufen in Bytes.
    pub fn byte_size(&self) -> usize {
        self.mips.iter().chain(self.more_layers.iter().flatten()).map(Vec::len).sum()
    }

    /// Schicht `i` eines Arrays als eigene Textur (0 = `mips`).
    pub fn layer(&self, i: usize) -> Option<TextureData> {
        let mips = if i == 0 { &self.mips } else { self.more_layers.get(i - 1)? };
        Some(TextureData { width: self.width, height: self.height, format: self.format, srgb_hint: self.srgb_hint, mips: mips.clone(), more_layers: Vec::new() })
    }

    /// Erzeugt aus RGBA8-Daten mit Mip-Kette (`width`·`height`·4 Bytes Stufe 0), vollständige Kette.
    pub fn from_rgba8(width: u32, height: u32, pixels: Vec<u8>) -> TextureData {
        let mut t = TextureData { width, height, format: TexFormat::Rgba8, srgb_hint: None, mips: vec![pixels], more_layers: Vec::new() };
        t.generate_mips();
        t
    }

    /// Ergänzt die Mip-Kette bis 1×1 (nur `Rgba8`; 2×2-Box-Filter, ungerade Kanten geklemmt).
    pub fn generate_mips(&mut self) {
        if self.format != TexFormat::Rgba8 {
            return;
        }
        loop {
            let level = self.mips.len() - 1;
            let (w, h) = self.mip_size(level);
            if w == 1 && h == 1 {
                break;
            }
            let next = downsample_rgba8(&self.mips[level], w, h);
            self.mips.push(next);
        }
    }

    /// Verwirft zu große Stufen, bis die oberste ≤ `max_size` ist (es bleibt mindestens eine Stufe;
    /// eine einzelne zu große RGBA8-Stufe wird heruntergerechnet).
    pub fn limit_size(&mut self, max_size: u32) {
        let max_size = max_size.max(1);
        while (self.width > max_size || self.height > max_size) && (self.mips.len() > 1 || self.format == TexFormat::Rgba8) {
            if self.mips.len() == 1 {
                for mips in std::iter::once(&mut self.mips).chain(&mut self.more_layers) {
                    let next = downsample_rgba8(&mips[0], self.width, self.height);
                    mips.push(next);
                }
            }
            for mips in std::iter::once(&mut self.mips).chain(&mut self.more_layers) {
                mips.remove(0);
            }
            self.width = (self.width >> 1).max(1);
            self.height = (self.height >> 1).max(1);
        }
    }

    /// Dekodiert eine Stufe nach RGBA8.
    pub fn decode_level(&self, level: usize) -> Result<Vec<u8>, TextureError> {
        let (w, h) = self.mip_size(level);
        let src = self.mips.get(level).ok_or_else(|| TextureError::Decode(t!("Level {level} missing")))?;
        if self.format == TexFormat::Rgba8 {
            return Ok(src.clone());
        }
        let (wu, hu) = (w as usize, h as usize);
        let mut px = vec![0u32; wu * hu];
        let r = match self.format {
            // Punch-Through-Alpha auswerten (DXT1 mit c0 <= c1 → Index 3 transparent)
            TexFormat::Bc1 => texture2ddecoder::decode_bc1a(src, wu, hu, &mut px),
            TexFormat::Bc2 => texture2ddecoder::decode_bc2(src, wu, hu, &mut px),
            TexFormat::Bc3 => texture2ddecoder::decode_bc3(src, wu, hu, &mut px),
            TexFormat::Bc4 => texture2ddecoder::decode_bc4(src, wu, hu, &mut px),
            TexFormat::Bc5 => texture2ddecoder::decode_bc5(src, wu, hu, &mut px),
            TexFormat::Bc7 => texture2ddecoder::decode_bc7(src, wu, hu, &mut px),
            TexFormat::Rgba16Float => return Err(TextureError::Decode(t!("Animation data has no color preview").into())),
            TexFormat::Rgba8 => unreachable!(),
        };
        r.map_err(|e| TextureError::Decode(e.to_string()))?;
        // Decoder liefert u32 mit Bytes B, G, R, A (little endian)
        Ok(px.iter().flat_map(|p| {
            let [b, g, r, a] = p.to_le_bytes();
            [r, g, b, a]
        })
        .collect())
    }

    /// Alle Stufen nach RGBA8 (CPU-Fallback ohne BC-Unterstützung der GPU).
    pub fn decompressed(&self) -> Result<TextureData, TextureError> {
        if self.format == TexFormat::Rgba8 {
            return Ok(self.clone());
        }
        let mips = (0..self.mips.len()).map(|l| self.decode_level(l)).collect::<Result<Vec<_>, _>>()?;
        let more_layers = (1..=self.more_layers.len()).filter_map(|i| self.layer(i)).map(|l| l.decompressed().map(|d| d.mips)).collect::<Result<_, _>>()?;
        Ok(TextureData { width: self.width, height: self.height, format: TexFormat::Rgba8, srgb_hint: self.srgb_hint, mips, more_layers })
    }

    /// Alpha-Analyse auf einer kleinen Stufe (Kante ≤ 256 px, sonst die kleinste vorhandene).
    /// `None` für Formate ohne Alpha (BC4/BC5).
    pub fn alpha_info(&self) -> Option<AlphaInfo> {
        if !self.format.can_have_alpha() {
            return None;
        }
        let level = (0..self.mips.len()).find(|&l| {
            let (w, h) = self.mip_size(l);
            w.max(h) <= 256
        });
        let level = level.unwrap_or(self.mips.len() - 1);
        let px = self.decode_level(level).ok()?;
        let n = px.len() / 4;
        if n == 0 {
            return None;
        }
        let mut min_alpha = 255u8;
        let mut below = 0usize;
        for a in px.chunks_exact(4).map(|c| c[3]) {
            min_alpha = min_alpha.min(a);
            below += (a < 128) as usize;
        }
        Some(AlphaInfo { min_alpha, below_half: below as f32 / n as f32 })
    }
}

fn downsample_rgba8(src: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (nw, nh) = ((w >> 1).max(1), (h >> 1).max(1));
    let (w, h) = (w as usize, h as usize);
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    for y in 0..nh as usize {
        let (y0, y1) = ((2 * y).min(h - 1), (2 * y + 1).min(h - 1));
        for x in 0..nw as usize {
            let (x0, x1) = ((2 * x).min(w - 1), (2 * x + 1).min(w - 1));
            for c in 0..4 {
                let s = src[(y0 * w + x0) * 4 + c] as u32
                    + src[(y0 * w + x1) * 4 + c] as u32
                    + src[(y1 * w + x0) * 4 + c] as u32
                    + src[(y1 * w + x1) * 4 + c] as u32;
                out.push(((s + 2) / 4) as u8);
            }
        }
    }
    out
}

/// Lädt eine Textur aus Bytes (Format nach Magic: DDS oder PNG).
pub fn load_texture_bytes(bytes: &[u8], opts: &LoadOptions) -> Result<TextureData, TextureError> {
    if bytes.starts_with(b"DDS ") {
        if let Some(anim) = dds::animation_planes(bytes)? {
            return Ok(anim);
        }
        let info = dds::parse_header(bytes)?;
        let max = opts.max_size.max(1);
        let skip = mip_skip(&info, max);
        let mut t = dds::decode(bytes, skip)?;
        dds::add_layers(&info, skip, bytes, &mut t);
        t.limit_size(max);
        return Ok(t);
    }
    if bytes.starts_with(b"\x89PNG") {
        let (w, h, px) = decode_png(bytes)?;
        let mut t = TextureData::from_rgba8(w, h, px);
        t.limit_size(opts.max_size);
        return Ok(t);
    }
    Err(TextureError::Unsupported(t!("neither DDS nor PNG").into()))
}

fn mip_skip(info: &dds::DdsInfo, max: u32) -> u32 {
    let mut skip = 0;
    while skip + 1 < info.mip_count && info.width.max(info.height) >> skip > max {
        skip += 1;
    }
    skip
}

/// Breite, Höhe und Mip-Stufen einer DDS nur aus dem Kopf. `None`: keine DDS mit eigenständig ladbaren Mips
/// (PNG, Arrays, Animationsdaten) oder nicht lesbar – solche Texturen werden immer ganz geladen.
pub fn dds_mips(path: &Path) -> Option<(u32, u32, u32)> {
    use std::io::Read;
    let mut b = Vec::with_capacity(148);
    std::fs::File::open(path).ok()?.take(148).read_to_end(&mut b).ok()?;
    if !b.starts_with(b"DDS ") || (b.get(84..88) == Some(b"DX10") && b.get(128..132) == Some(&10u32.to_le_bytes())) {
        return None;
    }
    let i = dds::parse_header(&b).ok().filter(|i| i.layers == 1 || i.is_cube)?;
    Some((i.width, i.height, i.mip_count.max(1)))
}

/// Oberste Stufe ≤ `max_size` als RGBA8 (Breite, Höhe, Pixel). Der Pfad wird wie in der i3d aufgelöst (PNG → DDS).
pub fn load_rgba(path: &Path, max_size: u32) -> Result<(u32, u32, Vec<u8>), TextureError> {
    let missing = || TextureError::Io { path: path.to_path_buf(), source: std::io::ErrorKind::NotFound.into() };
    let file = crate::resolve_texture_path(path).ok_or_else(missing)?;
    let t = load_texture(&file, &LoadOptions { max_size })?;
    let (w, h) = t.mip_size(0);
    Ok((w, h, t.decode_level(0)?))
}

/// Lädt eine Textur von der Platte (Pfad ist bereits aufgelöst, siehe [`crate::resolve_texture_path`]).
pub fn load_texture(path: &Path, opts: &LoadOptions) -> Result<TextureData, TextureError> {
    use std::io::{Read, Seek, SeekFrom};
    let io = |source| TextureError::Io { path: path.to_path_buf(), source };
    let mut file = std::fs::File::open(path).map_err(io)?;
    let mut bytes = Vec::with_capacity(148);
    file.by_ref().take(148).read_to_end(&mut bytes).map_err(io)?;
    // DX10-Animationsdaten verwenden zwei Ebenen und brauchen den Spezialdecoder.
    if bytes.starts_with(b"DDS ") && !(bytes.get(84..88) == Some(b"DX10") && bytes.get(128..132) == Some(&10u32.to_le_bytes())) {
        let info = dds::parse_header(&bytes)?;
        if info.layers > 1 && !info.is_cube {
            file.read_to_end(&mut bytes).map_err(io)?;
            return load_texture_bytes(&bytes, opts);
        }
        let max = opts.max_size.max(1);
        let skip = mip_skip(&info, max);
        let start = info.mip_offset(skip);
        let len = info.data_offset + dds::chain_size(&info) - start;
        if start >= bytes.len() {
            if start != bytes.len() { file.seek(SeekFrom::Start(start as u64)).map_err(io)?; }
            bytes.clear();
        } else {
            bytes.drain(..start);
        }
        let remaining = len.saturating_sub(bytes.len());
        file.take(remaining as u64).read_to_end(&mut bytes).map_err(io)?;
        let mut t = dds::decode_tail(&info, skip, &bytes)?;
        t.limit_size(max);
        return Ok(t);
    }
    file.read_to_end(&mut bytes).map_err(io)?;
    load_texture_bytes(&bytes, opts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::png_load::encode_png;

    #[test]
    fn disk_matches_memory_for_skipped_and_truncated_dds() {
        let path = std::env::temp_dir().join(format!("better-ge-mips-{}.dds", std::process::id()));
        for len in [56, 55, 39, 20] {
            let bytes = dds::build(8, 8, 4, b"DXT1", None, &(0..len).collect::<Vec<u8>>());
            std::fs::write(&path, &bytes).unwrap();
            for max_size in [1, 4, 8] {
                let opts = LoadOptions { max_size };
                assert_eq!(load_texture(&path, &opts).ok(), load_texture_bytes(&bytes, &opts).ok());
            }
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn rgba_mips_and_limit() {
        let mut t = TextureData::from_rgba8(4, 2, (0..32).map(|i| (i * 8) as u8).collect());
        assert_eq!(t.mips.len(), 3);
        assert_eq!(t.mips.iter().map(Vec::len).collect::<Vec<_>>(), vec![32, 8, 4]);
        // Stufe 1 = Mittel aus 2x2: Pixel 0 = (0,1,4,5)
        assert_eq!(t.mips[1][0], ((32 + 128 + 160 + 2) / 4) as u8);
        t.limit_size(2);
        assert_eq!((t.width, t.height, t.mips.len()), (2, 1, 2));
        // einzelne Stufe > max wird heruntergerechnet
        let mut s = TextureData { width: 4, height: 4, format: TexFormat::Rgba8, srgb_hint: None, mips: vec![vec![255; 64]], more_layers: vec![] };
        s.limit_size(1);
        assert_eq!((s.width, s.height, s.mips.len(), s.mips[0].len()), (1, 1, 1, 4));
    }

    /// BC1-Block: c0 = Weiß, c1 = Schwarz; c0 <= c1 nicht erfüllt → 4-Farben-Modus.
    fn bc1_block(c0: u16, c1: u16, idx: u32) -> [u8; 8] {
        let mut b = [0u8; 8];
        b[0..2].copy_from_slice(&c0.to_le_bytes());
        b[2..4].copy_from_slice(&c1.to_le_bytes());
        b[4..8].copy_from_slice(&idx.to_le_bytes());
        b
    }

    #[test]
    fn bc1_decode_and_alpha() {
        // opak: alle Texel = c0 (Rot)
        let red = bc1_block(0xf800, 0x0000, 0);
        let t = TextureData { width: 4, height: 4, format: TexFormat::Bc1, srgb_hint: None, mips: vec![red.to_vec()], more_layers: vec![] };
        let px = t.decode_level(0).unwrap();
        assert_eq!(&px[0..4], &[255, 0, 0, 255]);
        assert!(!t.alpha_info().unwrap().is_used());
        // Punch-Through: c0 <= c1, Index 3 = transparent
        let cut = bc1_block(0x0000, 0xffff, 0xffff_ffff);
        let t = TextureData { mips: vec![cut.to_vec()], ..t };
        let a = t.alpha_info().unwrap();
        assert!(a.is_used());
        assert_eq!(a.below_half, 1.0);
        let d = t.decompressed().unwrap();
        assert_eq!((d.format, d.mips[0].len()), (TexFormat::Rgba8, 64));
        // BC5 ohne Alpha
        let t = TextureData { format: TexFormat::Bc5, mips: vec![vec![0; 16]], ..t };
        assert!(t.alpha_info().is_none());
    }

    #[test]
    fn load_bytes_dispatches_and_limits() {
        let png = encode_png(8, 8, png::ColorType::Rgba, png::BitDepth::Eight, &[128; 256]);
        let t = load_texture_bytes(&png, &LoadOptions { max_size: 4 }).unwrap();
        assert_eq!((t.width, t.mips.len(), t.format), (4, 3, TexFormat::Rgba8));
        let sizes = [128usize, 32, 8, 8];
        let data: Vec<u8> = sizes.iter().flat_map(|&s| vec![0u8; s]).collect();
        let f = dds::build(16, 16, 4, b"DXT1", None, &data);
        let t = load_texture_bytes(&f, &LoadOptions { max_size: 8 }).unwrap();
        assert_eq!((t.width, t.height, t.mips.len()), (8, 8, 3));
        assert!(load_texture_bytes(b"GIF89a", &LoadOptions::default()).is_err());
    }
}
