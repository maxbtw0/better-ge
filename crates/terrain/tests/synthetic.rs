//! Tests ohne externe Dateien: Encoder-Regeln, '!MDF', Bitfeld-Zugriff, GRLE-RLE.

use terrain::{Gdm, GdmChunkCache, GdmFormat, GdmHeader, Grid, Grle};

/// Deterministischer PRNG (xorshift).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }
}

/// Map mit gemischten Chunks: uniform, 2/3/4 Werte (Palette), viele Werte (roh).
fn fill_mixed(g: &mut Gdm, seed: u64) {
    let mut r = Rng(seed);
    let n = g.header.chunks_per_side();
    let cs = g.header.chunk_size();
    let mask = (1u32 << g.header.num_channels) - 1;
    for cy in 0..n {
        for cx in 0..n {
            let kind = r.next() % 5;
            let base: Vec<u32> = (0..5).map(|_| r.next() & mask).collect();
            for y in 0..cs {
                for x in 0..cs {
                    let v = match kind {
                        0 => base[0],
                        1 => base[(r.next() % 2) as usize],
                        2 => base[(r.next() % 3) as usize],
                        3 => base[(r.next() % 4) as usize],
                        _ => r.next() & mask,
                    };
                    g.set(cx * cs + x, cy * cs + y, v);
                }
            }
        }
    }
}

#[test]
fn gdm_fs25_semantic_roundtrip() {
    let h = GdmHeader::new_fs25(256, 11, vec![6], 6).unwrap();
    let mut g = Gdm::new(h);
    fill_mixed(&mut g, 1);
    let bytes = g.encode();
    let g2 = Gdm::decode(&bytes).unwrap();
    assert_eq!(g2, g);
    assert_eq!(g2.encode(), bytes);
}

#[test]
fn gdm_legacy_roundtrip() {
    let h = GdmHeader {
        format: GdmFormat::Legacy,
        dim_log2: 3,
        chunk_log2: 5,
        max_palette_bits: 2,
        num_channels: 8,
        bounds: vec![4],
    };
    let mut g = Gdm::new(h);
    fill_mixed(&mut g, 7);
    let bytes = g.encode();
    assert_eq!(&bytes[..4], b"!MDF");
    assert_eq!(&bytes[4..10], &[3, 5, 2, 8, 2, 4]);
    let g2 = Gdm::decode(&bytes).unwrap();
    assert_eq!(g2, g);
    assert_eq!(g2.encode(), bytes);
}

#[test]
fn gdm_wide_u32_roundtrip() {
    let h = GdmHeader::new_fs25(64, 20, vec![10], 0).unwrap();
    let mut g = Gdm::new(h);
    assert!(g.image.as_u32().is_some());
    fill_mixed(&mut g, 3);
    assert_eq!(Gdm::decode(&g.encode()).unwrap(), g);
}

#[test]
fn gdm_encoder_rules() {
    // 32x32 = ein Chunk, ein Bereich mit 5 Kanälen
    let h = GdmHeader::new_fs25(32, 5, vec![], 0).unwrap();
    let mut g = Gdm::new(h);
    let hdr_len = g.header.to_bytes().len();
    assert_eq!(hdr_len, 16);

    // uniform → bitDepth 0, Palette [v]
    for y in 0..32 {
        for x in 0..32 {
            g.set(x, y, 9);
        }
    }
    assert_eq!(&g.encode()[hdr_len..], &[0, 1, 9, 0]);

    // 3 Werte, erstes Auftreten 7, 3, 5 → Palette [7,3,5] unsortiert, bitDepth 2
    g.set(1, 0, 3);
    g.set(5, 3, 5);
    for y in 0..32 {
        for x in 0..32 {
            if g.get(x, y) == 9 {
                g.set(x, y, 7);
            }
        }
    }
    let e = g.encode();
    assert_eq!(&e[hdr_len..hdr_len + 8], &[2, 3, 7, 0, 3, 0, 5, 0]);
    assert_eq!(e.len(), hdr_len + 8 + 1024 * 2 / 8);
    assert_eq!(e[hdr_len + 8], 0b0000_0100); // px0 → 0, px1 → 1 (LSB zuerst)

    // 5 Werte → roh, bitDepth = Kanalbreite (5), keine Palette
    g.set(2, 0, 1);
    g.set(3, 0, 31);
    let e = g.encode();
    assert_eq!(&e[hdr_len..hdr_len + 2], &[5, 0]);
    assert_eq!(e.len(), hdr_len + 2 + 1024 * 5 / 8);
    assert_eq!(Gdm::decode(&e).unwrap(), g);
}

#[test]
fn gdm_incremental_cache() {
    let h = GdmHeader::new_fs25(128, 12, vec![6], 0).unwrap();
    let mut g = Gdm::new(h);
    fill_mixed(&mut g, 11);
    let mut cache = GdmChunkCache::build(&g);
    assert_eq!(cache.dirty_count(), 0);
    g.set_bits(40, 70, 6, 6, 33);
    g.set_bits(127, 127, 0, 6, 1);
    cache.mark_dirty_pixel(40, 70);
    cache.mark_dirty_pixel(127, 127);
    assert!(cache.is_dirty(1, 2) && cache.is_dirty(3, 3));
    assert_eq!(cache.dirty_count(), 2);
    assert_eq!(g.encode_with_cache(&mut cache), g.encode());
    assert_eq!(cache.dirty_count(), 0);
    // Rechteck über Chunkgrenzen, geclippt
    cache.mark_dirty_rect(30, 30, 1000, 3);
    assert_eq!(cache.dirty_count(), 8);
}

#[test]
fn gdm_bad_input() {
    assert!(Gdm::decode(b"XXXX").is_err());
    let h = GdmHeader::new_fs25(64, 4, vec![], 0).unwrap();
    let bytes = Gdm::new(h).encode();
    assert!(Gdm::decode(&bytes[..bytes.len() - 1]).is_err());
}

#[test]
fn grid_bits() {
    let mut g: Grid<u16> = Grid::new(4, 4);
    g.set_bits(1, 2, 4, 3, 0b101);
    g.set_bits(1, 2, 0, 4, 0xF);
    g.set_bits(1, 2, 10, 1, 7); // auf 1 Bit maskiert
    assert_eq!(g.get(1, 2), 0b100_0101_1111);
    assert_eq!(g.get_bits(1, 2, 4, 3), 0b101);
    assert_eq!(g.get_bits(1, 2, 0, 4), 0xF);
    g.set_bits(1, 2, 4, 3, 0);
    assert_eq!(g.get(1, 2), 0b100_0000_1111);
    let mut f: Grid<u8> = Grid::new(5, 5);
    f.fill_rect(3, 3, 10, 10, 2);
    assert_eq!(f.data.iter().filter(|&&v| v == 2).count(), 4);
}

#[test]
fn grle_rle_rules() {
    let mut g = Grle::new(256, 256);
    // 1 Einzelwert, dann Lauf
    g.set(0, 0, 5);
    let e = g.encode().unwrap();
    assert_eq!(&e[..4], b"GRLE");
    assert_eq!(&e[4..17], &[1, 0, 1, 0, 0, 0, 1, 0, 0, 1, 0, 0, 0]);
    // payload: 5, dann 0 0 + (65535 - 2) als 0xFF-Folge
    let payload = &e[21..];
    assert_eq!(payload[0], 5);
    assert_eq!(&payload[1..3], &[0, 0]);
    let rest = 65535 - 2;
    assert_eq!(payload.len(), 3 + rest / 255 + 1);
    assert_eq!(*payload.last().unwrap() as usize, rest % 255);
    assert_eq!(Grle::decode(&e).unwrap(), g);

    // Lauf der Länge 257 → Zähler 255 = 0xFF, 0x00
    let mut g = Grle::new(256, 256);
    let mut r = Rng(5);
    for v in g.image.data.iter_mut() {
        *v = (r.next() % 3) as u8;
    }
    g.image.data[1000..1257].fill(9);
    g.image.data[999] = 1;
    g.image.data[1257] = 1;
    let e = g.encode().unwrap();
    assert_eq!(Grle::decode(&e).unwrap(), g);
    assert!(e.windows(4).any(|w| w == [9, 9, 0xFF, 0]));
}
