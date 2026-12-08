//! Stream cipher of `.i3d.shapes` (Salsa20-like, 10 double rounds, 64-byte blocks).
//!
//! The keystream position is a 64-bit *block* counter (key words 8/9). Format quirk: every
//! read/write call starts at the current block counter and advances it by `ceil(len / 64)`
//! blocks, i.e. a 4-byte int consumes a whole 64-byte keystream block. The sequence of I/O calls
//! is therefore part of the format (see `container`).
//!
//! Seed 0 means "not encrypted" (verified in the GIANTS Editor, test T1c): [`Cursor`] is a no-op.

use crate::keys::KEYS;

/// Computes one 64-byte keystream block (16 little-endian words) for `seed` at `block`.
#[inline]
pub fn keystream_block(seed: u8, block: u64) -> [u32; 16] {
    let mut k = KEYS[seed as usize];
    k[8] = block as u32;
    k[9] = (block >> 32) as u32;
    let mut t = k;

    #[inline(always)]
    fn s1(t: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
        t[c] ^= t[b].wrapping_add(t[a]).rotate_left(7);
        t[d] ^= t[c].wrapping_add(t[a]).rotate_left(9);
        t[b] ^= t[c].wrapping_add(t[d]).rotate_left(13);
        t[a] ^= t[b].wrapping_add(t[d]).rotate_left(18);
    }
    #[inline(always)]
    fn s2(t: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
        t[c] ^= t[b].wrapping_add(t[a]).rotate_left(7);
        t[d] ^= t[b].wrapping_add(t[c]).rotate_left(9);
        t[a] ^= t[c].wrapping_add(t[d]).rotate_left(13);
        t[b] ^= t[d].wrapping_add(t[a]).rotate_left(18);
    }

    for _ in 0..10 {
        s1(&mut t, 0x0, 0xC, 0x4, 0x8);
        s1(&mut t, 0x5, 0x1, 0x9, 0xD);
        s1(&mut t, 0xA, 0x6, 0xE, 0x2);
        s1(&mut t, 0xF, 0xB, 0x3, 0x7);
        s2(&mut t, 0x3, 0x0, 0x1, 0x2);
        s2(&mut t, 0x4, 0x5, 0x6, 0x7);
        s1(&mut t, 0xA, 0x9, 0xB, 0x8);
        s2(&mut t, 0xE, 0xF, 0xC, 0xD);
    }
    for (o, x) in t.iter_mut().zip(k.iter()) {
        *o = o.wrapping_add(*x);
    }
    t
}

/// XORs `data` in place with the keystream of `seed` starting at block `first_block`.
/// Returns the number of blocks consumed (`ceil(len / 64)`).
pub fn apply(seed: u8, first_block: u64, data: &mut [u8]) -> u64 {
    let mut block = first_block;
    let mut chunks = data.chunks_exact_mut(64);
    for chunk in &mut chunks {
        let ks = keystream_block(seed, block);
        for (c, w) in chunk.chunks_exact_mut(4).zip(ks.iter()) {
            let v = u32::from_le_bytes([c[0], c[1], c[2], c[3]]) ^ w;
            c.copy_from_slice(&v.to_le_bytes());
        }
        block += 1;
    }
    let rest = chunks.into_remainder();
    if !rest.is_empty() {
        let ks = keystream_block(seed, block);
        for (i, b) in rest.iter_mut().enumerate() {
            *b ^= (ks[i / 4] >> (8 * (i % 4))) as u8;
        }
        block += 1;
    }
    block - first_block
}

/// Number of keystream blocks a single I/O call of `len` bytes consumes.
#[inline]
pub fn blocks_for(len: usize) -> u64 {
    (len as u64).div_ceil(64)
}

/// Applies the cipher call-by-call and tracks the block counter. Seed 0 = plaintext (no-op).
#[derive(Debug, Clone)]
pub struct Cursor {
    seed: u8,
    block: u64,
}

impl Cursor {
    pub fn new(seed: u8) -> Self {
        Self { seed, block: 0 }
    }

    pub fn seed(&self) -> u8 {
        self.seed
    }

    /// Current block counter.
    pub fn block(&self) -> u64 {
        self.block
    }

    /// One I/O call: en-/decrypts `data` in place (identical operation) and advances the counter.
    pub fn process(&mut self, data: &mut [u8]) {
        if self.seed == 0 {
            return;
        }
        self.block += apply(self.seed, self.block, data);
    }

    /// Advances the counter as if a call of `len` bytes had been made, without touching data.
    pub fn skip(&mut self, len: usize) {
        self.block += blocks_for(len);
    }
}
