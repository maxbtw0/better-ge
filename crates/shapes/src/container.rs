//! Container layer: plain 4-byte header + encrypted entity list.
//!
//! ```text
//! u8 version, u8 0, u8 seed, u8 0              (plain)
//! [call] i32 entityCount                       (encrypted, own cipher call)
//! per entity: [call] i32 type · [call] i32 size · [call] u8[size] payload
//! ```
//! All little endian (version >= 4).

use std::path::Path;

use crate::cipher::{self, Cursor};
use crate::error::{Error, Result};

/// Largest entity count accepted when loading (sanity limit against wrong seeds).
pub const MAX_ENTITIES: i32 = 10_000_000;

/// An entity as stored in the container: type and undecoded (but decrypted) payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEntity {
    pub entity_type: i32,
    pub data: Vec<u8>,
}

/// Container level view of a `.i3d.shapes` file. `to_bytes(from_bytes(x)) == x`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawShapesFile {
    /// Format version (FS25 basegame: 7, 9, 10; older mods: 5).
    pub version: u8,
    /// Cipher seed; 0 = plaintext.
    pub seed: u8,
    pub entities: Vec<RawEntity>,
}

/// Parses the 4-byte header, returns `(version, seed)`.
pub fn read_header(raw: &[u8]) -> Result<(u8, u8)> {
    if raw.len() < 4 {
        return Err(Error::TooShort(raw.len()));
    }
    let h = [raw[0], raw[1], raw[2], raw[3]];
    if h[0] >= 4 {
        return Ok((h[0], h[2]));
    }
    if h[3] == 2 || h[3] == 3 {
        return Err(Error::UnsupportedVersion(h[3]));
    }
    Err(Error::BadHeader(h))
}

/// Minimum total payload size before (de)cryption is spread over threads.
const PARALLEL_THRESHOLD: usize = 1 << 20;

/// Runs `f` on every item, in parallel (scoped std threads) if the payload is large enough.
pub(crate) fn for_each_maybe_parallel<T: Send, F: Fn(&mut T) + Sync>(items: &mut [T], total_bytes: usize, f: F) {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(16);
    if threads <= 1 || total_bytes < PARALLEL_THRESHOLD || items.len() < 2 {
        items.iter_mut().for_each(f);
        return;
    }
    let queue = std::sync::Mutex::new(items.iter_mut());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let next = match queue.lock() {
                    Ok(mut q) => q.next(),
                    Err(_) => None,
                };
                match next {
                    Some(item) => f(item),
                    None => break,
                }
            });
        }
    });
}

fn read_i32(raw: &[u8], pos: usize, cur: &mut Cursor) -> Result<i32> {
    let end = pos.checked_add(4).ok_or(Error::Truncated(pos))?;
    let src = raw.get(pos..end).ok_or(Error::Truncated(pos))?;
    let mut b = [src[0], src[1], src[2], src[3]];
    cur.process(&mut b);
    Ok(i32::from_le_bytes(b))
}

impl RawShapesFile {
    pub fn new(version: u8, seed: u8) -> Self {
        Self { version, seed, entities: Vec::new() }
    }

    /// Reads and decrypts a whole file.
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        Self::from_bytes(&std::fs::read(path)?)
    }

    /// Decrypts a file image.
    pub fn from_bytes(raw: &[u8]) -> Result<Self> {
        let (version, seed) = read_header(raw)?;
        if version < 4 {
            return Err(Error::UnsupportedVersion(version));
        }
        let mut cur = Cursor::new(seed);
        let mut pos = 4usize;
        let count = read_i32(raw, pos, &mut cur)?;
        pos += 4;
        if !(0..=MAX_ENTITIES).contains(&count) {
            return Err(Error::BadEntityCount(count));
        }
        // Every entity needs at least 8 bytes: bound the allocation by the file size.
        let cap = (count as usize).min((raw.len() - pos) / 8);
        let mut entities = Vec::with_capacity(cap);
        let mut blocks = Vec::with_capacity(cap);
        let mut total = 0usize;
        for index in 0..count as usize {
            let entity_type = read_i32(raw, pos, &mut cur)?;
            pos += 4;
            let size = read_i32(raw, pos, &mut cur)?;
            pos += 4;
            if size < 0 || size as usize > raw.len() - pos {
                return Err(Error::BadEntitySize { index, size: size as i64, offset: pos });
            }
            let size = size as usize;
            blocks.push(cur.block());
            cur.skip(size);
            entities.push(RawEntity { entity_type, data: raw[pos..pos + size].to_vec() });
            pos += size;
            total += size;
        }
        if pos != raw.len() {
            return Err(Error::TrailingBytes(raw.len() - pos));
        }
        if seed != 0 {
            let mut jobs: Vec<(u64, &mut RawEntity)> = blocks.into_iter().zip(entities.iter_mut()).collect();
            for_each_maybe_parallel(&mut jobs, total, |(block, e)| {
                cipher::apply(seed, *block, &mut e.data);
            });
        }
        Ok(Self { version, seed, entities })
    }

    /// Encrypts with `self.seed` (0 = plaintext) and serializes the file image.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        self.to_bytes_with_seed(self.seed)
    }

    /// Serializes with a different seed (the header carries `seed`).
    pub fn to_bytes_with_seed(&self, seed: u8) -> Result<Vec<u8>> {
        if self.entities.len() > MAX_ENTITIES as usize {
            return Err(Error::invalid(format!("too many entities: {}", self.entities.len())));
        }
        if let Some(e) = self.entities.iter().find(|e| e.data.len() > i32::MAX as usize) {
            return Err(Error::invalid(format!("entity payload too large: {} bytes", e.data.len())));
        }
        let total: usize = self.entities.iter().map(|e| e.data.len() + 8).sum::<usize>() + 8;
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&[self.version, 0, seed, 0]);
        let mut cur = Cursor::new(seed);
        let push_i32 = |out: &mut Vec<u8>, cur: &mut Cursor, v: i32| {
            let mut b = v.to_le_bytes();
            cur.process(&mut b);
            out.extend_from_slice(&b);
        };
        push_i32(&mut out, &mut cur, self.entities.len() as i32);
        // Layout pass: write the (encrypted) small calls, copy payloads in plain, remember where
        // each payload sits and at which keystream block it starts.
        let mut jobs: Vec<(u64, usize, usize)> = Vec::with_capacity(self.entities.len());
        for e in &self.entities {
            push_i32(&mut out, &mut cur, e.entity_type);
            push_i32(&mut out, &mut cur, e.data.len() as i32);
            jobs.push((cur.block(), out.len(), e.data.len()));
            cur.skip(e.data.len());
            out.extend_from_slice(&e.data);
        }
        if seed != 0 {
            // Carve the output into disjoint payload slices and encrypt them.
            let mut slices: Vec<(u64, &mut [u8])> = Vec::with_capacity(jobs.len());
            let mut rest: &mut [u8] = &mut out;
            let mut consumed = 0usize;
            for (block, off, len) in jobs {
                let tmp = std::mem::take(&mut rest);
                let (_, tail) = tmp.split_at_mut(off - consumed);
                let (payload, tail) = tail.split_at_mut(len);
                consumed = off + len;
                rest = tail;
                slices.push((block, payload));
            }
            for_each_maybe_parallel(&mut slices, total, |(block, data)| {
                cipher::apply(seed, *block, data);
            });
        }
        Ok(out)
    }

    /// Writes the file (encrypted with `self.seed`).
    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        std::fs::write(path, self.to_bytes()?)?;
        Ok(())
    }
}
