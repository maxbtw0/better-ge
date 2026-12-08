//! Little-endian payload reader/writer. Alignment is relative to the payload start.

use crate::error::{Error, Result};

pub(crate) struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    pub fn new(d: &'a [u8]) -> Self {
        Self { d, p: 0 }
    }

    #[inline]
    pub fn left(&self) -> usize {
        self.d.len() - self.p
    }

    #[inline]
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.left() {
            return Err(Error::Eof { need: n as u64, at: self.p, have: self.left() });
        }
        let b = &self.d[self.p..self.p + n];
        self.p += n;
        Ok(b)
    }

    /// Bytes for `count` elements of `elem` bytes, with overflow-safe bounds checking.
    #[inline]
    fn elems(&mut self, count: usize, elem: usize) -> Result<&'a [u8]> {
        let need = (count as u64).saturating_mul(elem as u64);
        if need > self.left() as u64 {
            return Err(Error::Eof { need, at: self.p, have: self.left() });
        }
        self.bytes(need as usize)
    }

    pub fn rest(&mut self) -> &'a [u8] {
        let b = &self.d[self.p..];
        self.p = self.d.len();
        b
    }

    pub fn u16(&mut self) -> Result<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    pub fn u32(&mut self) -> Result<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }
    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    pub fn f32s<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut a = [0f32; N];
        for x in &mut a {
            *x = self.f32()?;
        }
        Ok(a)
    }

    /// Advances to the next multiple of `n` (clamped to the end; padding is not validated).
    pub fn align(&mut self, n: usize) {
        self.p = self.p.div_ceil(n).saturating_mul(n).min(self.d.len());
    }

    pub fn vec_u8(&mut self, count: usize) -> Result<Vec<u8>> {
        Ok(self.elems(count, 1)?.to_vec())
    }
    pub fn vec_u16(&mut self, count: usize) -> Result<Vec<u16>> {
        let b = self.elems(count, 2)?;
        Ok(b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
    }
    pub fn vec_u32(&mut self, count: usize) -> Result<Vec<u32>> {
        let b = self.elems(count, 4)?;
        Ok(b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
    }
    pub fn vec_f32(&mut self, count: usize) -> Result<Vec<f32>> {
        let b = self.elems(count, 4)?;
        Ok(b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
    }
    pub fn vec_f32n<const N: usize>(&mut self, count: usize) -> Result<Vec<[f32; N]>> {
        let b = self.elems(count, 4 * N)?;
        Ok(b
            .chunks_exact(4 * N)
            .map(|c| {
                let mut a = [0f32; N];
                for (i, x) in a.iter_mut().enumerate() {
                    *x = f32::from_le_bytes([c[4 * i], c[4 * i + 1], c[4 * i + 2], c[4 * i + 3]]);
                }
                a
            })
            .collect())
    }
    pub fn vec_u8n<const N: usize>(&mut self, count: usize) -> Result<Vec<[u8; N]>> {
        let b = self.elems(count, N)?;
        Ok(b.chunks_exact(N).map(|c| c.try_into().unwrap_or([0; N])).collect())
    }
}

#[derive(Default)]
pub(crate) struct Writer {
    pub b: Vec<u8>,
}

impl Writer {
    pub fn with_capacity(n: usize) -> Self {
        Self { b: Vec::with_capacity(n) }
    }
    pub fn raw(&mut self, x: &[u8]) {
        self.b.extend_from_slice(x);
    }
    pub fn u16(&mut self, v: u16) {
        self.raw(&v.to_le_bytes());
    }
    pub fn u32(&mut self, v: u32) {
        self.raw(&v.to_le_bytes());
    }
    pub fn i32(&mut self, v: i32) {
        self.raw(&v.to_le_bytes());
    }
    pub fn f32(&mut self, v: f32) {
        self.raw(&v.to_bits().to_le_bytes());
    }
    pub fn f32s(&mut self, v: &[f32]) {
        self.b.reserve(v.len() * 4);
        for x in v {
            self.f32(*x);
        }
    }
    pub fn f32n<const N: usize>(&mut self, v: &[[f32; N]]) {
        self.b.reserve(v.len() * 4 * N);
        for a in v {
            for x in a {
                self.f32(*x);
            }
        }
    }
    pub fn u16s(&mut self, v: &[u16]) {
        self.b.reserve(v.len() * 2);
        for x in v {
            self.u16(*x);
        }
    }
    pub fn u32s(&mut self, v: &[u32]) {
        self.b.reserve(v.len() * 4);
        for x in v {
            self.u32(*x);
        }
    }
    pub fn align(&mut self, n: usize) {
        while !self.b.len().is_multiple_of(n) {
            self.b.push(0);
        }
    }
}

/// Latin-1 decode (lossless: every byte maps to one char U+0000..U+00FF).
pub(crate) fn latin1_decode(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// Latin-1 encode; fails for chars above U+00FF.
pub(crate) fn latin1_encode(s: &str) -> Result<Vec<u8>> {
    s.chars()
        .map(|c| u8::try_from(c as u32).map_err(|_| Error::invalid(format!("name {s:?} is not latin-1"))))
        .collect()
}
