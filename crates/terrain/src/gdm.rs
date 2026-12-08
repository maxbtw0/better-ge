//! GDM-Density-Maps (FS25 `"MDF` und alt `!MDF`), siehe `docs/format/terrain.md`.
//!
//! ```text
//! '"MDF': char[4] · u32 version · u8 dimLog2 · u8 chunkLog2 · u8 maxPaletteBits · u8 numChannels
//!         · u8 numRanges · u8 typeIndexChannels · u8[2] · u8 bounds[numRanges−1]
//! '!MDF': char[4] · u8 dimLog2 · u8 chunkLog2 · u8 maxPaletteBits · u8 numChannels · u8 numRanges · bounds
//! Größe = 1 << (dimLog2+5), Chunk = 1 << chunkLog2
//! je Chunk (zeilenweise), je Kompressionsbereich ein Block:
//!     u8 bitDepth · u8 paletteCount · u16 palette[paletteCount] · bitmap (chunk²·bitDepth/8, LSB zuerst)
//! ```
//! Encoder-Regeln (byte-identisch zum Basegame):
//! - 1 Wert → bitDepth 0, Palette `[v]`
//! - ≤ 2^maxPaletteBits Werte → Palette in Reihenfolge des ersten Auftretens, bitDepth = ceil(log2(n)) (min. 1)
//! - sonst → keine Palette, bitDepth = Kanalbreite des Bereichs
//!
//! Der Encoder arbeitet chunkweise ([`Gdm::encode_chunk`]); [`GdmChunkCache`] hält die kodierten Chunks und
//! kodiert nach Änderungen nur die als „dirty“ markierten neu.

use crate::grid::{bit_mask, Grid, Pixel};
use crate::{Error, Result};

/// Dateivariante.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GdmFormat {
    /// `"MDF` (FS25).
    Fs25 {
        /// u32 bei Offset 4 (bisher immer 0).
        version: u32,
        /// Header-Byte 13 = `numTypeIndexChannels` der i3d.
        type_index_channels: u8,
        /// Bytes 14..16 (bisher immer 0).
        reserved: [u8; 2],
    },
    /// `!MDF` (ältere Spiele).
    Legacy,
}

/// Header-Metadaten einer GDM-Datei.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GdmHeader {
    pub format: GdmFormat,
    /// Kantenlänge = 1 << (dim_log2 + 5).
    pub dim_log2: u8,
    /// Chunk-Kantenlänge = 1 << chunk_log2 (Basegame: 5 → 32).
    pub chunk_log2: u8,
    /// Max. Palettenbits (Header-Byte „byte10“, Basegame: 2 → bis zu 4 Palettenwerte).
    pub max_palette_bits: u8,
    /// Bits pro Pixel insgesamt.
    pub num_channels: u8,
    /// Kanalgrenzen der Kompressionsbereiche (Länge = numRanges − 1), z. B. `[6]` = Bereiche 0..6, 6..num_channels.
    pub bounds: Vec<u8>,
}

impl GdmHeader {
    /// FS25-Header für eine `size × size`-Map (size = Zweierpotenz ≥ 32), Chunk 32, maxPaletteBits 2.
    pub fn new_fs25(size: usize, num_channels: u8, bounds: Vec<u8>, type_index_channels: u8) -> Result<Self> {
        if !size.is_power_of_two() || size < 32 {
            return Err(Error::Invalid(format!("GDM size {size} must be a power of two >= 32")));
        }
        let h = Self {
            format: GdmFormat::Fs25 { version: 0, type_index_channels, reserved: [0; 2] },
            dim_log2: (size.trailing_zeros() - 5) as u8,
            chunk_log2: 5,
            max_palette_bits: 2,
            num_channels,
            bounds,
        };
        h.validate()?;
        Ok(h)
    }

    pub fn size(&self) -> usize {
        1usize << (self.dim_log2 as u32 + 5)
    }
    pub fn chunk_size(&self) -> usize {
        1usize << self.chunk_log2
    }
    /// Chunks pro Kante.
    pub fn chunks_per_side(&self) -> usize {
        self.size() / self.chunk_size()
    }
    pub fn num_ranges(&self) -> usize {
        self.bounds.len() + 1
    }
    /// `numTypeIndexChannels` (nur FS25-Format).
    pub fn type_index_channels(&self) -> Option<u8> {
        match self.format {
            GdmFormat::Fs25 { type_index_channels, .. } => Some(type_index_channels),
            GdmFormat::Legacy => None,
        }
    }

    /// Kompressionsbereiche als `(first_channel, num_channels)`.
    pub fn ranges(&self) -> Vec<(u32, u32)> {
        let mut b = Vec::with_capacity(self.bounds.len() + 2);
        b.push(0u32);
        b.extend(self.bounds.iter().map(|&x| x as u32));
        b.push(self.num_channels as u32);
        b.windows(2).map(|w| (w[0], w[1].saturating_sub(w[0]))).collect()
    }

    fn validate(&self) -> Result<()> {
        if self.dim_log2 as u32 + 5 > 20 || self.chunk_log2 as u32 > self.dim_log2 as u32 + 5 || self.chunk_log2 > 12 {
            return Err(Error::Invalid(format!("GDM dims dimLog2={} chunkLog2={}", self.dim_log2, self.chunk_log2)));
        }
        if self.num_channels > 32 {
            return Err(Error::Invalid(format!("GDM numChannels {} > 32", self.num_channels)));
        }
        let mut prev = 0u8;
        for &b in &self.bounds {
            if b < prev || b > self.num_channels {
                return Err(Error::Invalid(format!("GDM bounds {:?} invalid", self.bounds)));
            }
            prev = b;
        }
        if self.ranges().iter().any(|&(_, w)| w > 16) {
            return Err(Error::Invalid("GDM compression range wider than 16 bits".into()));
        }
        Ok(())
    }

    /// Parst den Header; liefert zusätzlich den Offset des ersten Chunks.
    pub fn parse(d: &[u8]) -> Result<(Self, usize)> {
        let need = |n: usize, what| if d.len() < n { Err(Error::Truncated { what, offset: d.len() }) } else { Ok(()) };
        need(4, "GDM magic")?;
        let magic: [u8; 4] = d[0..4].try_into().unwrap();
        let (format, dim_log2, chunk_log2, mpb, nch, nrng, p) = match &magic {
            b"\"MDF" => {
                need(16, "GDM header")?;
                let version = u32::from_le_bytes(d[4..8].try_into().unwrap());
                let f = GdmFormat::Fs25 { version, type_index_channels: d[13], reserved: [d[14], d[15]] };
                (f, d[8], d[9], d[10], d[11], d[12], 16)
            }
            b"!MDF" => {
                need(9, "GDM header")?;
                (GdmFormat::Legacy, d[4], d[5], d[6], d[7], d[8], 9)
            }
            _ => return Err(Error::BadMagic(magic)),
        };
        if nrng == 0 {
            return Err(Error::Invalid("GDM numRanges = 0".into()));
        }
        let nb = nrng as usize - 1;
        need(p + nb, "GDM bounds")?;
        let h = Self {
            format,
            dim_log2,
            chunk_log2,
            max_palette_bits: mpb,
            num_channels: nch,
            bounds: d[p..p + nb].to_vec(),
        };
        h.validate()?;
        Ok((h, p + nb))
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(16 + self.bounds.len());
        let nrng = self.num_ranges() as u8;
        match &self.format {
            GdmFormat::Fs25 { version, type_index_channels, reserved } => {
                b.extend_from_slice(b"\"MDF");
                b.extend_from_slice(&version.to_le_bytes());
                b.extend_from_slice(&[self.dim_log2, self.chunk_log2, self.max_palette_bits, self.num_channels, nrng]);
                b.push(*type_index_channels);
                b.extend_from_slice(reserved);
            }
            GdmFormat::Legacy => {
                b.extend_from_slice(b"!MDF");
                b.extend_from_slice(&[self.dim_log2, self.chunk_log2, self.max_palette_bits, self.num_channels, nrng]);
            }
        }
        b.extend_from_slice(&self.bounds);
        b
    }
}

/// Pixeldaten einer GDM; der Typ richtet sich nach `num_channels` (≤8 → u8, ≤16 → u16, sonst u32).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GdmImage {
    U8(Grid<u8>),
    U16(Grid<u16>),
    U32(Grid<u32>),
}

macro_rules! dispatch {
    ($img:expr, $g:ident => $e:expr) => {
        match $img {
            GdmImage::U8($g) => $e,
            GdmImage::U16($g) => $e,
            GdmImage::U32($g) => $e,
        }
    };
}

impl GdmImage {
    pub fn new(size: usize, num_channels: u8) -> Self {
        match num_channels {
            0..=8 => GdmImage::U8(Grid::new(size, size)),
            9..=16 => GdmImage::U16(Grid::new(size, size)),
            _ => GdmImage::U32(Grid::new(size, size)),
        }
    }
    pub fn width(&self) -> usize {
        dispatch!(self, g => g.width)
    }
    pub fn height(&self) -> usize {
        dispatch!(self, g => g.height)
    }
    #[inline]
    pub fn get(&self, x: usize, y: usize) -> u32 {
        dispatch!(self, g => g.get(x, y).to_u32())
    }
    #[inline]
    pub fn set(&mut self, x: usize, y: usize, v: u32) {
        dispatch!(self, g => g.set(x, y, Pixel::from_u32(v)))
    }
    #[inline]
    pub fn get_bits(&self, x: usize, y: usize, first_channel: u32, num_channels: u32) -> u32 {
        dispatch!(self, g => g.get_bits(x, y, first_channel, num_channels))
    }
    #[inline]
    pub fn set_bits(&mut self, x: usize, y: usize, first_channel: u32, num_channels: u32, value: u32) {
        dispatch!(self, g => g.set_bits(x, y, first_channel, num_channels, value))
    }
    pub fn as_u8(&self) -> Option<&Grid<u8>> {
        if let GdmImage::U8(g) = self { Some(g) } else { None }
    }
    pub fn as_u16(&self) -> Option<&Grid<u16>> {
        if let GdmImage::U16(g) = self { Some(g) } else { None }
    }
    pub fn as_u32(&self) -> Option<&Grid<u32>> {
        if let GdmImage::U32(g) = self { Some(g) } else { None }
    }
    pub fn as_u8_mut(&mut self) -> Option<&mut Grid<u8>> {
        if let GdmImage::U8(g) = self { Some(g) } else { None }
    }
    pub fn as_u16_mut(&mut self) -> Option<&mut Grid<u16>> {
        if let GdmImage::U16(g) = self { Some(g) } else { None }
    }
    pub fn as_u32_mut(&mut self) -> Option<&mut Grid<u32>> {
        if let GdmImage::U32(g) = self { Some(g) } else { None }
    }
    /// Alle Werte als u32 (Kopie).
    pub fn to_u32_grid(&self) -> Grid<u32> {
        dispatch!(self, g => Grid::from_vec(g.width, g.height, g.data.iter().map(|v| v.to_u32()).collect()))
    }
}

/// Dekodierte Density Map. Pixelwert = Bereichswerte zusammengesetzt (Bereich 0 in den unteren Bits).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gdm {
    pub header: GdmHeader,
    pub image: GdmImage,
    /// Bytes nach dem letzten Chunk (bisher nie vorhanden), werden beim Schreiben angehängt.
    pub trailing: Vec<u8>,
}

/// Abgeleitete Geometrie für (De-)Kodierung.
struct Layout {
    size: usize,
    cs: usize,
    n: usize,
    ranges: Vec<(u32, u32)>,
    max_pal: usize,
}

impl Layout {
    fn new(h: &GdmHeader) -> Self {
        Self {
            size: h.size(),
            cs: h.chunk_size(),
            n: h.chunks_per_side(),
            ranges: h.ranges(),
            max_pal: 1usize << (h.max_palette_bits.min(16) as u32),
        }
    }
}

impl Gdm {
    /// Leere Map (alle Pixel 0).
    pub fn new(header: GdmHeader) -> Self {
        let image = GdmImage::new(header.size(), header.num_channels);
        Self { header, image, trailing: Vec::new() }
    }

    pub fn size(&self) -> usize {
        self.header.size()
    }

    pub fn decode(data: &[u8]) -> Result<Self> {
        Self::decode_impl(data, None)
    }

    /// Dekodiert und liefert zusätzlich einen [`GdmChunkCache`] mit den Original-Chunkbytes
    /// (unveränderte Chunks werden beim Schreiben 1:1 übernommen).
    pub fn decode_with_cache(data: &[u8]) -> Result<(Self, GdmChunkCache)> {
        let mut chunks = Vec::new();
        let g = Self::decode_impl(data, Some(&mut chunks))?;
        let (n, cs) = (g.header.chunks_per_side(), g.header.chunk_size());
        Ok((g, GdmChunkCache { n, cs, dirty: vec![false; chunks.len()], chunks }))
    }

    fn decode_impl(data: &[u8], mut chunk_out: Option<&mut Vec<Vec<u8>>>) -> Result<Self> {
        let (header, start) = GdmHeader::parse(data)?;
        let lay = Layout::new(&header);
        let mut image = GdmImage::new(lay.size, header.num_channels);
        let mut p = start;
        if let Some(c) = chunk_out.as_deref_mut() {
            c.reserve(lay.n * lay.n);
        }
        for cy in 0..lay.n {
            for cx in 0..lay.n {
                let c0 = p;
                p = dispatch!(&mut image, g => decode_chunk(g, &lay, cx, cy, data, p))?;
                if let Some(c) = chunk_out.as_deref_mut() {
                    c.push(data[c0..p].to_vec());
                }
            }
        }
        Ok(Self { header, image, trailing: data[p..].to_vec() })
    }

    /// Kodiert die komplette Datei.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = self.header.to_bytes();
        out.reserve(self.size() * self.size() / 16);
        let lay = Layout::new(&self.header);
        let mut scratch = Scratch::default();
        for cy in 0..lay.n {
            for cx in 0..lay.n {
                dispatch!(&self.image, g => encode_chunk(g, &lay, cx, cy, &mut scratch, &mut out));
            }
        }
        out.extend_from_slice(&self.trailing);
        out
    }

    /// Kodiert einen einzelnen Chunk (alle Kompressionsbereiche) und hängt ihn an `out` an.
    pub fn encode_chunk(&self, cx: usize, cy: usize, out: &mut Vec<u8>) {
        let lay = Layout::new(&self.header);
        let mut scratch = Scratch::default();
        dispatch!(&self.image, g => encode_chunk(g, &lay, cx, cy, &mut scratch, out));
    }

    /// Kodiert über einen Cache: nur dirty Chunks werden neu kodiert.
    pub fn encode_with_cache(&self, cache: &mut GdmChunkCache) -> Vec<u8> {
        cache.refresh(self);
        cache.assemble(&self.header, &self.trailing)
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize) -> u32 {
        self.image.get(x, y)
    }
    #[inline]
    pub fn set(&mut self, x: usize, y: usize, v: u32) {
        self.image.set(x, y, v & bit_mask(self.header.num_channels as u32))
    }
    #[inline]
    pub fn get_bits(&self, x: usize, y: usize, first_channel: u32, num_channels: u32) -> u32 {
        self.image.get_bits(x, y, first_channel, num_channels)
    }
    #[inline]
    pub fn set_bits(&mut self, x: usize, y: usize, first_channel: u32, num_channels: u32, value: u32) {
        self.image.set_bits(x, y, first_channel, num_channels, value)
    }
}

/// LSB-first-Bitleser.
struct BitReader<'a> {
    d: &'a [u8],
    pos: usize,
    acc: u64,
    n: u32,
}
impl<'a> BitReader<'a> {
    #[inline(always)]
    fn read(&mut self, bits: u32) -> u32 {
        while self.n < bits {
            self.acc |= (self.d[self.pos] as u64) << self.n;
            self.pos += 1;
            self.n += 8;
        }
        let v = (self.acc & ((1u64 << bits) - 1)) as u32;
        self.acc >>= bits;
        self.n -= bits;
        v
    }
}

fn decode_chunk<T: Pixel>(g: &mut Grid<T>, lay: &Layout, cx: usize, cy: usize, d: &[u8], mut p: usize) -> Result<usize> {
    let cs = lay.cs;
    let npx = cs * cs;
    let x0 = cx * cs;
    let y0 = cy * cs;
    let mut pal = [0u32; 256];
    for &(shift, _w) in &lay.ranges {
        if p + 2 > d.len() {
            return Err(Error::Truncated { what: "GDM block header", offset: p });
        }
        let bd = d[p] as u32;
        let pc = d[p + 1] as usize;
        p += 2;
        if p + 2 * pc > d.len() {
            return Err(Error::Truncated { what: "GDM palette", offset: p });
        }
        for (i, e) in pal.iter_mut().take(pc).enumerate() {
            *e = u16::from_le_bytes([d[p + 2 * i], d[p + 2 * i + 1]]) as u32;
        }
        p += 2 * pc;
        if bd == 0 {
            let v = if pc > 0 { pal[0] } else { 0 };
            if v != 0 {
                let add = v << shift;
                for ly in 0..cs {
                    let row = &mut g.data[(y0 + ly) * lay.size + x0..][..cs];
                    for px in row {
                        *px = T::from_u32(px.to_u32() | add);
                    }
                }
            }
            continue;
        }
        if bd > 32 {
            return Err(Error::Invalid(format!("GDM bitDepth {bd} at offset {}", p - 2 - 2 * pc)));
        }
        let nb = (npx * bd as usize).div_ceil(8);
        if p + nb > d.len() {
            return Err(Error::Truncated { what: "GDM bitmap", offset: p });
        }
        let mut br = BitReader { d: &d[p..p + nb], pos: 0, acc: 0, n: 0 };
        for ly in 0..cs {
            let row = &mut g.data[(y0 + ly) * lay.size + x0..][..cs];
            if pc > 0 {
                for px in row {
                    let idx = br.read(bd) as usize;
                    if idx >= pc {
                        return Err(Error::Invalid(format!("GDM palette index {idx} >= {pc} at offset {p}")));
                    }
                    *px = T::from_u32(px.to_u32() | (pal[idx] << shift));
                }
            } else {
                for px in row {
                    *px = T::from_u32(px.to_u32() | (br.read(bd) << shift));
                }
            }
        }
        p += nb;
    }
    Ok(p)
}

#[derive(Default)]
struct Scratch {
    vals: Vec<u32>,
    pal: Vec<u32>,
}

/// LSB-first-Bitschreiber.
struct BitWriter<'a> {
    out: &'a mut Vec<u8>,
    acc: u64,
    n: u32,
}
impl BitWriter<'_> {
    #[inline(always)]
    fn write(&mut self, v: u32, bits: u32) {
        self.acc |= (v as u64) << self.n;
        self.n += bits;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }
    fn finish(self) {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
    }
}

fn encode_chunk<T: Pixel>(g: &Grid<T>, lay: &Layout, cx: usize, cy: usize, s: &mut Scratch, out: &mut Vec<u8>) {
    let cs = lay.cs;
    let x0 = cx * cs;
    let y0 = cy * cs;
    for &(shift, w) in &lay.ranges {
        let m = bit_mask(w);
        s.vals.clear();
        for ly in 0..cs {
            let row = &g.data[(y0 + ly) * lay.size + x0..][..cs];
            s.vals.extend(row.iter().map(|v| (v.to_u32() >> shift) & m));
        }
        encode_block(&s.vals, w, lay.max_pal, &mut s.pal, out);
    }
}

/// Kodiert einen Block (ein Chunk, ein Kompressionsbereich). `vals` = Bereichswerte in Chunk-Zeilenreihenfolge.
fn encode_block(vals: &[u32], width: u32, max_pal: usize, pal: &mut Vec<u32>, out: &mut Vec<u8>) {
    // distinct values in order of first appearance, abort once more than max_pal
    pal.clear();
    let mut prev = None;
    for &v in vals {
        if prev == Some(v) {
            continue;
        }
        prev = Some(v);
        if !pal.contains(&v) {
            pal.push(v);
            if pal.len() > max_pal {
                break;
            }
        }
    }
    if pal.len() == 1 {
        out.extend_from_slice(&[0, 1]);
        out.extend_from_slice(&(pal[0] as u16).to_le_bytes());
        return;
    }
    if pal.len() <= max_pal {
        let bd = (usize::BITS - (pal.len() - 1).leading_zeros()).max(1);
        out.push(bd as u8);
        out.push(pal.len() as u8);
        for &v in pal.iter() {
            out.extend_from_slice(&(v as u16).to_le_bytes());
        }
        let mut bw = BitWriter { out, acc: 0, n: 0 };
        let mut last = (u32::MAX, 0u32);
        for &v in vals {
            if v != last.0 {
                last = (v, pal.iter().position(|&p| p == v).unwrap() as u32);
            }
            bw.write(last.1, bd);
        }
        bw.finish();
    } else {
        out.push(width as u8);
        out.push(0);
        let mut bw = BitWriter { out, acc: 0, n: 0 };
        for &v in vals {
            bw.write(v, width);
        }
        bw.finish();
    }
}

/// Kodierte Chunks einer GDM mit Dirty-Markierung für inkrementelles Speichern.
#[derive(Clone, Debug)]
pub struct GdmChunkCache {
    n: usize,
    cs: usize,
    chunks: Vec<Vec<u8>>,
    dirty: Vec<bool>,
}

impl GdmChunkCache {
    /// Kodiert alle Chunks von `gdm`.
    pub fn build(gdm: &Gdm) -> Self {
        let n = gdm.header.chunks_per_side();
        let mut c = Self { n, cs: gdm.header.chunk_size(), chunks: vec![Vec::new(); n * n], dirty: vec![true; n * n] };
        c.refresh(gdm);
        c
    }

    pub fn chunks_per_side(&self) -> usize {
        self.n
    }

    /// Markiert alle Chunks, die das Pixelrechteck berühren (geclippt).
    pub fn mark_dirty_rect(&mut self, x: usize, y: usize, w: usize, h: usize) {
        if w == 0 || h == 0 {
            return;
        }
        let size = self.n * self.cs;
        if x >= size || y >= size {
            return;
        }
        let cx1 = ((x + w).min(size) - 1) / self.cs;
        let cy1 = ((y + h).min(size) - 1) / self.cs;
        for cy in y / self.cs..=cy1 {
            for cx in x / self.cs..=cx1 {
                self.dirty[cy * self.n + cx] = true;
            }
        }
    }

    pub fn mark_dirty_pixel(&mut self, x: usize, y: usize) {
        self.mark_dirty_rect(x, y, 1, 1);
    }

    pub fn mark_all_dirty(&mut self) {
        self.dirty.fill(true);
    }

    pub fn is_dirty(&self, cx: usize, cy: usize) -> bool {
        self.dirty[cy * self.n + cx]
    }

    pub fn dirty_count(&self) -> usize {
        self.dirty.iter().filter(|&&d| d).count()
    }

    /// Kodierte Bytes eines Chunks (Stand der letzten Aktualisierung).
    pub fn chunk_bytes(&self, cx: usize, cy: usize) -> &[u8] {
        &self.chunks[cy * self.n + cx]
    }

    /// Kodiert alle dirty Chunks neu. Panics, wenn die Geometrie nicht zu `gdm` passt.
    pub fn refresh(&mut self, gdm: &Gdm) {
        assert_eq!(self.n, gdm.header.chunks_per_side(), "chunk cache does not match GDM geometry");
        assert_eq!(self.cs, gdm.header.chunk_size(), "chunk cache does not match GDM geometry");
        let lay = Layout::new(&gdm.header);
        let mut scratch = Scratch::default();
        for i in 0..self.chunks.len() {
            if self.dirty[i] {
                let buf = &mut self.chunks[i];
                buf.clear();
                dispatch!(&gdm.image, g => encode_chunk(g, &lay, i % self.n, i / self.n, &mut scratch, buf));
                self.dirty[i] = false;
            }
        }
    }

    /// Setzt Header + Chunks + `trailing` zusammen (ohne neu zu kodieren; vorher [`Self::refresh`]).
    pub fn assemble(&self, header: &GdmHeader, trailing: &[u8]) -> Vec<u8> {
        let mut out = header.to_bytes();
        out.reserve(self.chunks.iter().map(Vec::len).sum::<usize>() + trailing.len());
        for c in &self.chunks {
            out.extend_from_slice(c);
        }
        out.extend_from_slice(trailing);
        out
    }
}
