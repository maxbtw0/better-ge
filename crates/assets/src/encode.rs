//! Bilder schreiben: BC7 und BC1 als DDS (Kopfdaten wie die Shop-Bilder des Basegames, siehe `docs/format/icons.md`),
//! PNG. Reines Rust, für Icons gedacht (512² in deutlich unter einer Sekunde), nicht für große Texturen.
//!
//! BC7 nutzt Modus 6 (eine Farblinie mit 16 Stufen, RGBA 7 Bit + P-Bit) und bei deckenden Blöcken Modus 1 (zwei
//! Farblinien), wo er genauer ist. Farben zählen nach ihrer Deckkraft: An durchsichtigen Rändern soll die Farbe des
//! sichtbaren Teils stimmen.

use crate::dds;
use crate::TextureError;

/// Kompression einer geschriebenen DDS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DdsFormat {
    /// `DXGI_FORMAT_BC7_UNORM`, Farbe und Alpha: Shop-Bilder.
    Bc7,
    /// DXT1 ohne Alpha: übliche Mod-Icons.
    Bc1,
}

type Px = [f32; 4];

/// Stufen des Modus 6 (4 Bit) bzw. Modus 1 (3 Bit), in 1/64.
const WEIGHTS4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];
const WEIGHTS3: [u32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];

/// Schreibt Bits ab dem niederwertigsten.
#[derive(Default)]
struct Bits {
    value: u128,
    len: u32,
}

impl Bits {
    fn put(&mut self, v: u32, n: u32) {
        self.value |= (v as u128) << self.len;
        self.len += n;
    }
}

/// 4×4-Block an (x, y); über den Rand hinaus wiederholt sich das letzte Pixel.
fn block(rgba: &[u8], w: usize, h: usize, x: usize, y: usize) -> [Px; 16] {
    std::array::from_fn(|i| {
        let (px, py) = ((x + i % 4).min(w - 1), (y + i / 4).min(h - 1));
        let o = (py * w + px) * 4;
        std::array::from_fn(|c| rgba[o + c] as f32)
    })
}

/// Hauptrichtung gewichteter Punkte: (Mittelpunkt, Richtung). Richtung 0 bei einer einzigen Farbe.
fn axis(points: &[(Px, Px)]) -> (Px, Px) {
    let mut mean = [0.0; 4];
    for c in 0..4 {
        let sum: f32 = points.iter().map(|(_, w)| w[c]).sum();
        mean[c] = points.iter().map(|(p, w)| p[c] * w[c]).sum::<f32>() / sum.max(1e-6);
    }
    let mut cov = [[0.0f32; 4]; 4];
    for (p, w) in points {
        for a in 0..4 {
            for b in 0..4 {
                cov[a][b] += (p[a] - mean[a]) * (p[b] - mean[b]) * (w[a] * w[b]).sqrt();
            }
        }
    }
    // Start mit der Zeile der größten Varianz: nie senkrecht zur gesuchten Richtung
    let start = (0..4).max_by(|&a, &b| cov[a][a].total_cmp(&cov[b][b])).unwrap_or(0);
    let mut dir = cov[start];
    for _ in 0..8 {
        let len = dir.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len < 1e-6 {
            return (mean, [0.0; 4]);
        }
        dir = dir.map(|v| v / len);
        dir = std::array::from_fn(|a| (0..4).map(|b| cov[a][b] * dir[b]).sum());
    }
    let len = dir.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
    (mean, dir.map(|v| v / len))
}

/// Endpunkte der Farblinie durch `points`.
fn line_ends(points: &[(Px, Px)]) -> [Px; 2] {
    let (mean, dir) = axis(points);
    let along = |(p, w): &(Px, Px)| (0..4).filter(|&c| w[c] > 0.0).map(|c| (p[c] - mean[c]) * dir[c]).sum::<f32>();
    let (lo, hi) = points.iter().map(along).fold((f32::MAX, f32::MIN), |(l, h), t| (l.min(t), h.max(t)));
    [lo, hi].map(|t| std::array::from_fn(|c| (mean[c] + dir[c] * t).clamp(0.0, 255.0)))
}

/// Beste Endpunkte zu festen Stufen (kleinste Quadrate je Kanal).
fn refit(points: &[(Px, Px)], t: &[f32], old: [Px; 2]) -> [Px; 2] {
    let mut out = old;
    for c in 0..4 {
        let (mut aa, mut ab, mut bb, mut ax, mut bx) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for ((p, w), &t) in points.iter().zip(t) {
            let (a, b, w) = (1.0 - t, t, w[c]);
            aa += w * a * a;
            ab += w * a * b;
            bb += w * b * b;
            ax += w * a * p[c];
            bx += w * b * p[c];
        }
        let det = aa * bb - ab * ab;
        if det > 1e-4 {
            out[0][c] = ((bb * ax - ab * bx) / det).clamp(0.0, 255.0);
            out[1][c] = ((aa * bx - ab * ax) / det).clamp(0.0, 255.0);
        }
    }
    out
}

/// Sucht zu quantisierten Endpunkten die besten Stufen. Rückgabe: Fehler.
fn assign(points: &[(Px, Px)], ends: [[u32; 4]; 2], weights: &[u32], idx: &mut [u8]) -> f32 {
    let palette: Vec<Px> = weights.iter().map(|&w| std::array::from_fn(|c| ((ends[0][c] * (64 - w) + ends[1][c] * w + 32) >> 6) as f32)).collect();
    let mut total = 0.0;
    for ((p, w), out) in points.iter().zip(idx) {
        let mut best = f32::MAX;
        for (i, q) in palette.iter().enumerate() {
            let e: f32 = (0..4).map(|c| w[c] * (p[c] - q[c]) * (p[c] - q[c])).sum();
            if e < best {
                (best, *out) = (e, i as u8);
            }
        }
        total += best;
    }
    total
}

struct Fit {
    error: f32,
    /// Endpunkte ohne P-Bit.
    ends: [[u32; 4]; 2],
    p: [u32; 2],
    idx: Vec<u8>,
}

/// Passt eine Farblinie an. `quantize` liefert (gespeicherte Werte, wiederhergestellte Werte) eines Endpunkts mit P-Bit.
fn fit(points: &[(Px, Px)], weights: &[u32], p_bits: &[[u32; 2]], quantize: impl Fn(&Px, u32) -> ([u32; 4], [u32; 4])) -> Fit {
    let mut best = Fit { error: f32::MAX, ends: [[0; 4]; 2], p: [0; 2], idx: vec![0; points.len()] };
    let mut ends = line_ends(points);
    let mut idx = vec![0u8; points.len()];
    for _ in 0..3 {
        let before = best.error;
        for &p in p_bits {
            let (a, b) = (quantize(&ends[0], p[0]), quantize(&ends[1], p[1]));
            let error = assign(points, [a.1, b.1], weights, &mut idx);
            if error < best.error {
                best = Fit { error, ends: [a.0, b.0], p, idx: idx.clone() };
            }
        }
        if best.error >= before || best.error == 0.0 {
            break;
        }
        let t: Vec<f32> = best.idx.iter().map(|&i| weights[i as usize] as f32 / 64.0).collect();
        ends = refit(points, &t, ends);
    }
    best
}

fn quantize6(e: &Px, p: u32) -> ([u32; 4], [u32; 4]) {
    let q = e.map(|v| (((v - p as f32) / 2.0).round().clamp(0.0, 127.0)) as u32);
    (q, q.map(|v| v << 1 | p))
}

/// Modus 1: 6 Bit je Farbkanal und gemeinsames P-Bit, ohne Alpha.
fn quantize1(e: &Px, p: u32) -> ([u32; 4], [u32; 4]) {
    let expand = |v: u32| {
        let v = (v << 1 | p) << 1;
        v | v >> 7
    };
    let q: [u32; 4] = std::array::from_fn(|c| {
        let guess = (e[c] / 255.0 * 63.0).round() as i32;
        let near = (guess - 1..=guess + 1).map(|v| v.clamp(0, 63) as u32);
        near.min_by(|&a, &b| (expand(a) as f32 - e[c]).abs().total_cmp(&(expand(b) as f32 - e[c]).abs())).unwrap_or(0)
    });
    (q, [expand(q[0]), expand(q[1]), expand(q[2]), 255])
}

fn encode_bc7_block(px: &[Px; 16]) -> [u8; 16] {
    if px.iter().all(|p| p[3] == 0.0) {
        // Modus 6, alles 0: durchsichtiges Schwarz wie im Basegame
        return (1u128 << 6).to_le_bytes();
    }
    let opaque = px.iter().all(|p| p[3] == 255.0);
    // Sichtbarer Farbfehler = Fehler · Deckkraft. Die Farbe durchsichtiger Pixel entscheidet nur bei Gleichstand.
    let points: Vec<(Px, Px)> = px.iter().map(|p| (*p, [(p[3] / 255.0).powi(2) + 1e-5; 3])).map(|(p, w)| (p, [w[0], w[1], w[2], 1.0])).collect();
    let all: &[[u32; 2]] = &[[0, 0], [1, 1], [0, 1], [1, 0]];
    // Volle Deckkraft (255) gibt es nur mit P-Bit 1.
    let six = fit(&points, &WEIGHTS4, if opaque { &all[1..2] } else { all }, quantize6);
    if opaque && six.error > 40.0 {
        if let Some((error, bits)) = mode1(&points, six.error) {
            if error < six.error {
                return bits;
            }
        }
    }
    let Fit { mut ends, mut p, mut idx, .. } = six;
    if idx[0] >= 8 {
        // Das höchste Bit der ersten Stufe wird nicht gespeichert und muss 0 sein.
        ends.swap(0, 1);
        p.swap(0, 1);
        idx.iter_mut().for_each(|i| *i = 15 - *i);
    }
    let mut b = Bits::default();
    b.put(1 << 6, 7);
    for c in 0..4 {
        b.put(ends[0][c], 7);
        b.put(ends[1][c], 7);
    }
    b.put(p[0], 1);
    b.put(p[1], 1);
    for (i, &v) in idx.iter().enumerate() {
        b.put(v as u32, if i == 0 { 3 } else { 4 });
    }
    b.value.to_le_bytes()
}

/// Aufteilungen in zwei Teile (BC7-Spezifikation, Tabelle der 2-Subset-Partitionen), Bit i = Teil des Pixels i.
const PARTITIONS: [u16; 64] = [
    0xCCCC, 0x8888, 0xEEEE, 0xECC8, 0xC880, 0xFEEC, 0xFEC8, 0xEC80, 0xC800, 0xFFEC, 0xFE80, 0xE800, 0xFFE8, 0xFF00, 0xFFF0, 0xF000,
    0xF710, 0x008E, 0x7100, 0x08CE, 0x008C, 0x7310, 0x3100, 0x8CCE, 0x088C, 0x3110, 0x6666, 0x366C, 0x17E8, 0x0FF0, 0x718E, 0x399C,
    0xAAAA, 0xF0F0, 0x5A5A, 0x33CC, 0x3C3C, 0x55AA, 0x9696, 0xA55A, 0x73CE, 0x13C8, 0x324C, 0x3BDC, 0x6996, 0xC33C, 0x9966, 0x0660,
    0x0272, 0x04E4, 0x4E40, 0x2720, 0xC936, 0x936C, 0x39C6, 0x639C, 0x9336, 0x9CC6, 0x817E, 0xE718, 0xCCF0, 0x0FCC, 0x7744, 0xEE22,
];
/// Pixel des zweiten Teils, dessen höchstes Stufen-Bit nicht gespeichert wird.
const ANCHORS: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2,
    15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2, 2, 15, 15, 15, 15, 15, 2, 2, 15,
];

/// Modus 1 mit den aussichtsreichsten Aufteilungen; `limit` = Fehler, den er unterbieten muss.
fn mode1(points: &[(Px, Px)], limit: f32) -> Option<(f32, [u8; 16])> {
    let split = |mask: u16| -> [Vec<(Px, Px)>; 2] {
        let part = |s: u16| points.iter().enumerate().filter(|(i, _)| mask >> i & 1 == s).map(|(_, p)| *p).collect();
        [part(0), part(1)]
    };
    // Vorauswahl: Abstand der Punkte von der Farblinie ihres Teils
    let spread = |pts: &[(Px, Px)]| -> f32 {
        let (mean, dir) = axis(pts);
        pts.iter()
            .map(|(p, _)| {
                let d: [f32; 3] = std::array::from_fn(|c| p[c] - mean[c]);
                let along: f32 = (0..3).map(|c| d[c] * dir[c]).sum();
                d.iter().map(|v| v * v).sum::<f32>() - along * along
            })
            .sum()
    };
    let mut order: Vec<(f32, usize)> = PARTITIONS.iter().enumerate().map(|(i, &m)| (split(m).iter().map(|p| spread(p)).sum(), i)).collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best: Option<(f32, usize, [Fit; 2])> = None;
    for &(_, part) in &order[..6] {
        let fits = split(PARTITIONS[part]).map(|p| fit(&p, &WEIGHTS3, &[[0, 0], [1, 1]], quantize1));
        let error = fits[0].error + fits[1].error;
        if error < best.as_ref().map_or(limit, |b| b.0) {
            best = Some((error, part, fits));
        }
    }
    let (error, part, mut fits) = best?;
    let mask = PARTITIONS[part];
    let mut idx = [0u8; 16];
    for (s, f) in fits.iter_mut().enumerate() {
        let members: Vec<usize> = (0..16).filter(|&i| (mask >> i & 1) as usize == s).collect();
        let anchor = if s == 0 { 0 } else { ANCHORS[part] as usize };
        let at = members.iter().position(|&i| i == anchor)?;
        if f.idx[at] >= 4 {
            f.ends.swap(0, 1);
            f.idx.iter_mut().for_each(|i| *i = 7 - *i);
        }
        members.iter().zip(&f.idx).for_each(|(&i, &v)| idx[i] = v);
    }
    let mut b = Bits::default();
    b.put(1 << 1, 2);
    b.put(part as u32, 6);
    for c in 0..3 {
        for f in &fits {
            b.put(f.ends[0][c], 6);
            b.put(f.ends[1][c], 6);
        }
    }
    b.put(fits[0].p[0], 1);
    b.put(fits[1].p[0], 1);
    for (i, &v) in idx.iter().enumerate() {
        let short = i == 0 || i == ANCHORS[part] as usize;
        b.put(v as u32, if short { 2 } else { 3 });
    }
    Some((error, b.value.to_le_bytes()))
}

fn quantize565(e: &Px, _: u32) -> ([u32; 4], [u32; 4]) {
    let q = |v: f32, bits: u32| (v / 255.0 * ((1 << bits) - 1) as f32).round() as u32;
    let (r, g, b) = (q(e[0], 5), q(e[1], 6), q(e[2], 5));
    ([r, g, b, 0], [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2, 255])
}

fn encode_bc1_block(px: &[Px; 16]) -> [u8; 8] {
    let points: Vec<(Px, Px)> = px.iter().map(|p| (*p, [1.0, 1.0, 1.0, 0.0])).collect();
    let f = fit(&points, &[0, 21, 43, 64], &[[0, 0]], quantize565);
    let word = |e: [u32; 4]| (e[0] << 11 | e[1] << 5 | e[2]) as u16;
    let (mut a, mut b) = (word(f.ends[0]), word(f.ends[1]));
    let mut idx = f.idx;
    // Vier Farben (ohne Transparenz) nur mit a > b
    if a < b {
        std::mem::swap(&mut a, &mut b);
        idx.iter_mut().for_each(|i| *i = 3 - *i);
    } else if a == b {
        idx.fill(0);
    }
    let bits = idx.iter().enumerate().fold(0u32, |v, (i, &s)| v | [0, 2, 3, 1][s as usize] << (2 * i));
    let mut out = [0; 8];
    out[..2].copy_from_slice(&a.to_le_bytes());
    out[2..4].copy_from_slice(&b.to_le_bytes());
    out[4..].copy_from_slice(&bits.to_le_bytes());
    out
}

/// Komprimiert ein RGBA8-Bild (Alpha nicht vormultipliziert). BC1 ignoriert Alpha.
pub fn compress(width: u32, height: u32, rgba: &[u8], format: DdsFormat) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    assert!(w > 0 && h > 0 && rgba.len() == w * h * 4, "RGBA8 with {w}×{h} expected");
    let mut out = Vec::with_capacity(w.div_ceil(4) * h.div_ceil(4) * 16);
    for y in (0..h).step_by(4) {
        for x in (0..w).step_by(4) {
            let b = block(rgba, w, h, x, y);
            match format {
                DdsFormat::Bc7 => out.extend(encode_bc7_block(&b)),
                DdsFormat::Bc1 => out.extend(encode_bc1_block(&b)),
            }
        }
    }
    out
}

/// DDS aus komprimierten Stufen, Kopf wie vom Texture-Tool von GIANTS (`docs/format/icons.md`). Die Engine liest nur so
/// alle Mip-Stufen und die Kanalzahl von BC7.
pub fn with_mips(width: u32, height: u32, mips: u32, format: DdsFormat, data: &[u8]) -> Vec<u8> {
    use std::hash::Hasher;
    let (code, dxgi, flags, block, content) = match format {
        DdsFormat::Bc7 => (b"DX10", Some(98), 0x21007u32, 0, 0xcu32),
        DdsFormat::Bc1 => (b"DXT1", None, 0xa1007, 8, 0x8),
    };
    let mut b = dds::build(width, height, mips, code, dxgi, data);
    let mut put = |o: usize, v: &[u8]| b[o..o + v.len()].copy_from_slice(v);
    put(8, &flags.to_le_bytes());
    // Größe der ersten Stufe, nur bei BC1
    put(20, &(width.div_ceil(4) * height.div_ceil(4) * block).to_le_bytes());
    put(32, &0x288a_e8d9u32.to_le_bytes());
    put(40, &content.to_le_bytes());
    for part in 0..2u8 {
        let mut id = std::hash::DefaultHasher::new();
        id.write_u8(part);
        id.write(data);
        put(44 + 8 * part as usize, &id.finish().to_le_bytes());
    }
    b
}

/// DDS mit einer Stufe (ohne Mipmaps), wie die Icons des Basegames und der meisten Mods.
pub fn dds(width: u32, height: u32, rgba: &[u8], format: DdsFormat) -> Vec<u8> {
    with_mips(width, height, 1, format, &compress(width, height, rgba, format))
}

/// PNG mit Alpha (sRGB).
pub fn png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, TextureError> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let e = |e: png::EncodingError| TextureError::Png(e.to_string());
    let mut w = enc.write_header().map_err(e)?;
    w.write_image_data(rgba).map_err(e)?;
    w.finish().map_err(e)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TexFormat, TextureData};

    /// Runde, farbige Scheibe mit weichem, einfarbigem Rand, Muster und halbdurchsichtigem „Schatten“.
    fn image(n: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for y in 0..n {
            for x in 0..n {
                let (u, v) = (x as f32 / n as f32 - 0.5, y as f32 / n as f32 - 0.5);
                let a = ((0.35 - u.hypot(v)) * n as f32 + 0.5).clamp(0.0, 1.0);
                let stripe = if u.hypot(v) > 0.28 || (x / 5 + y / 7) % 2 == 0 { [200.0, 30.0, 20.0] } else { [40.0, 90.0, 60.0 + 180.0 * (v + 0.5)] };
                let shadow = if u < -0.4 && v > 0.1 { 51.0 } else { 0.0 };
                let alpha = (255.0 * a).max(shadow);
                out.extend(stripe.map(|c| if a > 0.0 { c as u8 } else { 0 }));
                out.push(alpha as u8);
            }
        }
        out
    }

    fn read(bytes: &[u8]) -> (TextureData, Vec<u8>) {
        let t = dds::decode(bytes, 0).unwrap();
        let px = t.decode_level(0).unwrap();
        (t, px)
    }

    /// PSNR der mit Alpha multiplizierten Farben und des Alphas.
    pub(super) fn psnr(a: &[u8], b: &[u8]) -> f32 {
        let mut sum = 0.0f64;
        for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
            for c in 0..3 {
                let d = p[c] as f64 * p[3] as f64 / 255.0 - q[c] as f64 * q[3] as f64 / 255.0;
                sum += d * d;
            }
            sum += (p[3] as f64 - q[3] as f64).powi(2);
        }
        (10.0 * (255.0 * 255.0 / (sum / a.len() as f64)).log10()) as f32
    }

    /// Köpfe, die `textureTool.exe` (GIANTS Editor 10.0.14) zu einem Rauschbild 64×64 schreibt.
    #[test]
    fn headers_with_mips_match_the_texture_tool() {
        let word = |b: &[u8], o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let of = |f, seed: u8| with_mips(64, 64, 7, f, &[seed; 5456]);
        for (format, flags, pitch, content, len) in [(DdsFormat::Bc7, 0x21007, 0, 0xc, 148), (DdsFormat::Bc1, 0xa1007, 0x800, 0x8, 128)] {
            let b = of(format, 1);
            assert_eq!([8, 20, 28, 32, 36, 40, 108].map(|o| word(&b, o)), [flags, pitch, 7, 0x288ae8d9, 0, content, 0x401000]);
            assert_eq!(b.len(), len + 5456);
            assert_ne!(b[44..60], of(format, 2)[44..60], "one id per picture");
            assert_eq!(b[44..60], of(format, 1)[44..60]);
        }
        // Eine Stufe: ohne Mip-Kennzeichen.
        assert_eq!(word(&dds(4, 4, &[9; 64], DdsFormat::Bc7), 108), 0x1000);
        assert_eq!(word(&dds(4, 4, &[9; 64], DdsFormat::Bc7), 40), 0xc);
    }

    #[test]
    fn bc7_keeps_size_format_alpha_and_colors() {
        let src = image(128);
        let bytes = dds(128, 128, &src, DdsFormat::Bc7);
        let info = dds::parse_header(&bytes).unwrap();
        assert_eq!((info.width, info.height, info.mip_count, info.dxgi_format, info.srgb), (128, 128, 1, Some(98), false));
        assert_eq!(bytes.len(), 148 + 128 * 128);
        let (t, px) = read(&bytes);
        assert_eq!(t.format, TexFormat::Bc7);
        assert!(psnr(&src, &px) > 32.0, "{} dB", psnr(&src, &px));
        for (a, b) in src.chunks_exact(4).zip(px.chunks_exact(4)) {
            assert!((a[3] as i32 - b[3] as i32).abs() <= 9, "Alpha {a:?} → {b:?}");
            // 16 Stufen über den ganzen Bereich: höchstens eine halbe Stufe daneben. Deckend bleibt deckend.
            assert!(a[3] != 255 || b[3] >= 250);
        }
        assert_eq!(&px[..4], [0; 4]);
        let center = (64 * 128 + 64) * 4;
        assert_eq!(px[center + 3], 255);
    }

    #[test]
    fn bc1_is_opaque_and_close() {
        let src: Vec<u8> = image(64).chunks_exact(4).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
        let bytes = dds(64, 64, &src, DdsFormat::Bc1);
        assert_eq!(bytes.len(), 128 + 64 * 64 / 2);
        let (t, px) = read(&bytes);
        assert_eq!((t.format, t.width, t.height, t.mips.len()), (TexFormat::Bc1, 64, 64, 1));
        assert!(px.chunks_exact(4).all(|p| p[3] == 255));
        assert!(psnr(&src, &px) > 26.0, "{} dB", psnr(&src, &px));
        // Einfarbig: Reihenfolge der Endpunkte darf nichts durchsichtig machen
        let flat = [90u8, 14, 200, 255].repeat(16);
        let (_, px) = read(&dds(4, 4, &flat, DdsFormat::Bc1));
        assert!(px.chunks_exact(4).all(|p| p[3] == 255 && (p[0] as i32 - 90).abs() < 6), "{px:?}");
    }

    /// Jede Aufteilung von Modus 1 einmal: zwei Farben genau auf den Teilen müssen exakt zurückkommen. Prüft Tabelle
    /// und Anker gegen den fremden Decoder.
    #[test]
    fn mode1_partitions_match_the_decoder() {
        for (n, mask) in PARTITIONS.iter().enumerate() {
            // je Teil ein Verlauf, damit eine einzige Farblinie nicht reicht
            let src: Vec<u8> = (0..16u32)
                .flat_map(|i| {
                    let k = (i * 5 % 16 * 6) as u8;
                    if mask >> i & 1 == 0 { [200, 20 + k, 10, 255] } else { [10, 30, 250 - k, 255] }
                })
                .collect();
            let points: Vec<(Px, Px)> = block(&src, 4, 4, 0, 0).iter().map(|p| (*p, [1.0; 4])).collect();
            let (_, bits) = mode1(&points, f32::MAX).unwrap();
            assert_eq!(bits[0] & 3, 2);
            let part = (bits[0] >> 2) as usize;
            assert!(PARTITIONS[part] == *mask || PARTITIONS[part] == !*mask, "Aufteilung {n} → {part}");
            let (_, px) = read(&dds::build(4, 4, 1, b"DX10", Some(98), &bits));
            assert!(psnr(&src, &px) > 38.0, "Aufteilung {n}: {} dB\n{src:?}\n{px:?}", psnr(&src, &px));
        }
    }

    #[test]
    fn odd_sizes_and_png_roundtrip() {
        let src = [10u8, 200, 30, 255].repeat(6 * 5);
        let (t, px) = read(&dds(6, 5, &src, DdsFormat::Bc7));
        assert_eq!((t.width, t.height, px.len()), (6, 5, 6 * 5 * 4));
        assert!(psnr(&src, &px) > 45.0);
        let src = image(16);
        assert_eq!(crate::png_load::decode_png(&png(16, 16, &src).unwrap()).unwrap(), (16, 16, src));
    }

    /// Shop-Bilder des Basegames dekodieren, neu komprimieren und vergleichen.
    #[test]
    #[ignore = "braucht das Basegame"]
    fn basegame_store_images_survive_recompression() {
        let data = std::path::Path::new("C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/vehicles");
        let mut stack = vec![data.to_path_buf()];
        let mut files = Vec::new();
        while let Some(d) = stack.pop() {
            for p in std::fs::read_dir(d).unwrap().flatten().map(|e| e.path()) {
                if p.is_dir() {
                    stack.push(p);
                } else if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("store_")) && p.extension().is_some_and(|e| e == "dds") {
                    files.push(p);
                }
            }
        }
        files.sort();
        let mut all = Vec::new();
        let t = std::time::Instant::now();
        for p in files.iter().step_by(20) {
            let bytes = std::fs::read(p).unwrap();
            let (tex, px) = read(&bytes);
            let ours = dds(tex.width, tex.height, &px, DdsFormat::Bc7);
            // gleicher Kopf wie das Original (ohne reservierte Felder), wenn es ebenfalls keine Mipmaps hat
            if bytes[28..32] == ours[28..32] {
                assert_eq!((&bytes[..32], &bytes[76..148]), (&ours[..32], &ours[76..148]), "{}", p.display());
                assert_eq!(bytes.len(), ours.len());
            }
            all.push(psnr(&px, &read(&ours).1));
        }
        all.sort_by(f32::total_cmp);
        println!("{} Bilder in {:?}: PSNR min {:.1}, Median {:.1}, max {:.1} dB", all.len(), t.elapsed(), all[0], all[all.len() / 2], all[all.len() - 1]);
        assert!(all[0] > 36.0);
    }
}
