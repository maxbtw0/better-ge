//! GRLE-Info-Layer (FS25), siehe `docs/format/terrain.md`.
//!
//! ```text
//! 0  "GRLE" · 4 u16 version · 6 u16 width/256 · 8 u16 (0) · 10 u16 height/256 · 12 u8 (0)
//! 13 u8 channels · 14 u8[3] (0) · 17 u32 payloadSize · 21 RLE-Payload
//! ```
//! RLE: ein Wert, der sich wiederholt, wird zweimal geschrieben, danach (Lauflänge − 2) als Zählbytes
//! (jedes 0xFF addiert 255, das erste Byte ≠ 0xFF schließt ab). Einzelwerte werden einmal geschrieben.

use crate::grid::Grid;
use crate::{Error, Result};

pub const MAGIC: &[u8; 4] = b"GRLE";
pub const HEADER_SIZE: usize = 21;

/// Header-Metadaten einer GRLE-Datei (inkl. der reservierten Felder, damit der Roundtrip verlustfrei ist).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrleHeader {
    pub version: u16,
    /// Breite in Pixeln (Datei speichert width/256).
    pub width: usize,
    /// Höhe in Pixeln (Datei speichert height/256).
    pub height: usize,
    /// Bytes pro Pixel. Im Basegame immer 1. Für >1 wird interleaved angenommen [H].
    pub channels: u8,
    /// u16 bei Offset 8 (bisher immer 0).
    pub reserved8: u16,
    /// u8 bei Offset 12 (bisher immer 0).
    pub reserved12: u8,
    /// u8[3] bei Offset 14 (bisher immer 0).
    pub reserved14: [u8; 3],
}

impl GrleHeader {
    /// Standard-Header (version 1, 1 Kanal). `width`/`height` müssen Vielfache von 256 sein.
    pub fn new(width: usize, height: usize) -> Self {
        Self { version: 1, width, height, channels: 1, reserved8: 0, reserved12: 0, reserved14: [0; 3] }
    }

    fn to_bytes(&self, payload_size: u32) -> Result<[u8; HEADER_SIZE]> {
        if !self.width.is_multiple_of(256) || !self.height.is_multiple_of(256) || self.width / 256 > 0xFFFF || self.height / 256 > 0xFFFF {
            return Err(Error::Invalid(format!("GRLE size {}x{} not a multiple of 256", self.width, self.height)));
        }
        let mut b = [0u8; HEADER_SIZE];
        b[0..4].copy_from_slice(MAGIC);
        b[4..6].copy_from_slice(&self.version.to_le_bytes());
        b[6..8].copy_from_slice(&((self.width / 256) as u16).to_le_bytes());
        b[8..10].copy_from_slice(&self.reserved8.to_le_bytes());
        b[10..12].copy_from_slice(&((self.height / 256) as u16).to_le_bytes());
        b[12] = self.reserved12;
        b[13] = self.channels;
        b[14..17].copy_from_slice(&self.reserved14);
        b[17..21].copy_from_slice(&payload_size.to_le_bytes());
        Ok(b)
    }
}

/// Dekodierter Info-Layer. `image` ist `width × height` (bei channels > 1: `width·channels × height`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grle {
    pub header: GrleHeader,
    pub image: Grid<u8>,
    /// Bytes nach dem Payload (bisher nie vorhanden), werden beim Schreiben unverändert angehängt.
    pub trailing: Vec<u8>,
}

impl Grle {
    /// Leerer Layer (alle Pixel 0).
    pub fn new(width: usize, height: usize) -> Self {
        Self { header: GrleHeader::new(width, height), image: Grid::new(width, height), trailing: Vec::new() }
    }

    pub fn decode(data: &[u8]) -> Result<Self> {
        if data.len() < HEADER_SIZE {
            return Err(Error::Truncated { what: "GRLE header", offset: data.len() });
        }
        if &data[0..4] != MAGIC {
            return Err(Error::BadMagic(data[0..4].try_into().unwrap()));
        }
        let u16_at = |o: usize| u16::from_le_bytes([data[o], data[o + 1]]);
        let header = GrleHeader {
            version: u16_at(4),
            width: u16_at(6) as usize * 256,
            reserved8: u16_at(8),
            height: u16_at(10) as usize * 256,
            reserved12: data[12],
            channels: data[13],
            reserved14: [data[14], data[15], data[16]],
        };
        let size = u32::from_le_bytes(data[17..21].try_into().unwrap()) as usize;
        let end = HEADER_SIZE + size;
        if data.len() < end {
            return Err(Error::Truncated { what: "GRLE payload", offset: data.len() });
        }
        let row_w = header.width * header.channels as usize;
        let n = row_w * header.height;
        let out = rle_decode(&data[HEADER_SIZE..end], n)?;
        let image = Grid::from_vec(row_w, header.height, out);
        Ok(Self { header, image, trailing: data[end..].to_vec() })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let row_w = self.header.width * self.header.channels as usize;
        if self.image.width != row_w || self.image.height != self.header.height {
            return Err(Error::Invalid("GRLE image size does not match header".into()));
        }
        let mut out = Vec::with_capacity(HEADER_SIZE + self.image.data.len() / 8);
        out.extend_from_slice(&[0u8; HEADER_SIZE]);
        rle_encode(&self.image.data, &mut out);
        let payload = (out.len() - HEADER_SIZE) as u32;
        out[..HEADER_SIZE].copy_from_slice(&self.header.to_bytes(payload)?);
        out.extend_from_slice(&self.trailing);
        Ok(out)
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize) -> u8 {
        self.image.get(x, y)
    }
    #[inline]
    pub fn set(&mut self, x: usize, y: usize, v: u8) {
        self.image.set(x, y, v)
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

/// Dekodiert einen RLE-Payload auf genau `n` Bytes.
pub fn rle_decode(p: &[u8], n: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    while i < p.len() {
        let a = p[i];
        if i + 1 < p.len() && p[i + 1] == a {
            i += 2;
            let mut c = 2usize;
            loop {
                let Some(&b) = p.get(i) else {
                    return Err(Error::Truncated { what: "GRLE run length", offset: HEADER_SIZE + i });
                };
                i += 1;
                c += b as usize;
                if b != 0xFF {
                    break;
                }
            }
            if out.len() + c > n {
                return Err(Error::Invalid(format!("GRLE run overflows image at payload offset {i}")));
            }
            out.resize(out.len() + c, a);
        } else {
            if out.len() >= n {
                return Err(Error::Invalid(format!("GRLE data overflows image at payload offset {i}")));
            }
            out.push(a);
            i += 1;
        }
    }
    if out.len() != n {
        return Err(Error::Invalid(format!("GRLE payload decodes to {} bytes, expected {n}", out.len())));
    }
    Ok(out)
}

/// Kodiert `data` als RLE-Payload und hängt es an `out` an.
pub fn rle_encode(data: &[u8], out: &mut Vec<u8>) {
    let mut s = 0;
    while s < data.len() {
        let v = data[s];
        let mut e = s + 1;
        while e < data.len() && data[e] == v {
            e += 1;
        }
        let len = e - s;
        if len == 1 {
            out.push(v);
        } else {
            out.push(v);
            out.push(v);
            let mut c = len - 2;
            while c >= 255 {
                out.push(0xFF);
                c -= 255;
            }
            out.push(c as u8);
        }
        s = e;
    }
}
