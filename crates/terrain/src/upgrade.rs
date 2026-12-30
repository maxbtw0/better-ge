//! Rasters of older maps in the resolution and channel layout of FS25 (map converter).
//!
//! FS22 stores a 2 km terrain with 1025² heights (2 m per pixel), FS25 with 2049² (1 m). Weight and density maps
//! already have the FS25 resolution, only the meaning of their channels differs.

use rayon::prelude::*;

use crate::{Error, Gdm, GdmHeader, GdmImage, Grid, Grle, Result};

/// Twice the resolution of a vertex grid: `n` → `2n − 1` samples per side.
///
/// Every original sample keeps its exact value at twice its index, so nothing is lost ([`halve_vertices`] is the exact
/// inverse). New samples lie on the straight line between their neighbours and therefore on the old surface; objects
/// standing on the ground keep their height. Rounding is below one unit (4 mm at `heightScale` 255).
pub fn double_vertices(src: &Grid<u16>) -> Grid<u16> {
    if src.width == 0 || src.height == 0 {
        return src.clone();
    }
    let (w, h) = (src.width * 2 - 1, src.height * 2 - 1);
    let mut out = Grid::<u16>::new(w, h);
    out.data.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let (a, b) = (src.row(y / 2), src.row(y.div_ceil(2)));
        for (x, v) in row.iter_mut().enumerate() {
            let (l, r) = (x / 2, x.div_ceil(2));
            let sum = a[l] as u32 + a[r] as u32 + b[l] as u32 + b[r] as u32;
            *v = ((sum + 2) / 4) as u16;
        }
    });
    out
}

/// Every second sample, the inverse of [`double_vertices`].
pub fn halve_vertices(src: &Grid<u16>) -> Grid<u16> {
    let (w, h) = (src.width.div_ceil(2), src.height.div_ceil(2));
    Grid::from_vec(w, h, (0..h).flat_map(|y| (0..w).map(move |x| src.get(x * 2, y * 2))).collect())
}

/// Info layer in twice the resolution, each texel becomes 2 × 2 equal ones.
pub fn double_texels(src: &Grle) -> Result<Grle> {
    if src.header.channels != 1 {
        return Err(Error::Invalid("GRLE with several channels cannot be scaled".into()));
    }
    let mut out = Grle::new(src.header.width * 2, src.header.height * 2);
    for (y, row) in out.image.data.chunks_exact_mut(src.header.width * 2).enumerate() {
        let from = src.image.row(y / 2);
        for (x, v) in row.iter_mut().enumerate() {
            *v = from[x / 2];
        }
    }
    Ok(out)
}

/// How often each pixel value occurs (density maps with at most 16 channels).
pub fn histogram(src: &Gdm) -> Result<Vec<u64>> {
    let n = src.header.num_channels as u32;
    if n > 16 {
        return Err(Error::Invalid(format!("GDM with {n} channels")));
    }
    let mut out = vec![0u64; 1 << n];
    match &src.image {
        GdmImage::U8(g) => g.data.iter().for_each(|&v| out[v as usize] += 1),
        GdmImage::U16(g) => g.data.iter().for_each(|&v| out[v as usize] += 1),
        GdmImage::U32(g) => g.data.iter().for_each(|&v| out[v as usize] += 1),
    }
    Ok(out)
}

/// The same picture with other channels: `map` gives the new pixel value for every old one.
pub fn remap(src: &Gdm, header: GdmHeader, map: impl Fn(u32) -> u32) -> Result<Gdm> {
    if header.size() != src.size() || src.header.num_channels > 16 || header.num_channels > 16 {
        return Err(Error::Invalid("GDM layouts do not fit".into()));
    }
    let limit = 1u32 << header.num_channels;
    let table = (0..1u32 << src.header.num_channels).map(&map).collect::<Vec<_>>();
    let mut out = Gdm::new(header);
    let hist = histogram(src)?;
    if let Some(v) = (0..table.len()).find(|&v| hist[v] > 0 && table[v] >= limit) {
        return Err(Error::Invalid(format!("GDM value {v} does not fit into the new channels")));
    }
    let old = src.image.to_u16().expect("at most 16 channels");
    match &mut out.image {
        GdmImage::U8(g) => g.data.par_iter_mut().zip(&old).for_each(|(d, &s)| *d = table[s as usize] as u8),
        GdmImage::U16(g) => g.data.par_iter_mut().zip(&old).for_each(|(d, &s)| *d = table[s as usize] as u16),
        GdmImage::U32(g) => g.data.par_iter_mut().zip(&old).for_each(|(d, &s)| *d = table[s as usize]),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(w: usize, h: usize) -> Grid<u16> {
        let mut seed = 1u32;
        Grid::from_vec(w, h, (0..w * h).map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as u16
        }).collect())
    }

    #[test]
    fn doubling_keeps_every_height() {
        let src = noise(1025, 1025);
        let big = double_vertices(&src);
        assert_eq!((big.width, big.height), (2049, 2049));
        assert_eq!(halve_vertices(&big), src);
    }

    #[test]
    fn new_heights_lie_on_the_old_surface() {
        // A plane stays a plane, including the last row and column.
        let src = Grid::from_vec(5, 5, (0..25).map(|i| ((i % 5) * 40 + (i / 5) * 100) as u16).collect());
        let big = double_vertices(&src);
        for y in 0..9 {
            for x in 0..9 {
                assert_eq!(big.get(x, y) as usize, x * 20 + y * 50, "{x},{y}");
            }
        }
        // Extremes neither overflow nor overshoot.
        let edge = double_vertices(&Grid::from_vec(2, 2, vec![0, u16::MAX, u16::MAX, u16::MAX]));
        assert_eq!(edge.get(2, 2), u16::MAX);
        assert_eq!(edge.get(0, 0), 0);
        assert_eq!(edge.get(1, 0), 32768);
    }

    #[test]
    fn info_layers_repeat_texels() {
        let mut src = Grle::new(256, 256);
        src.image.set(255, 3, 7);
        let big = double_texels(&src).unwrap();
        assert_eq!(big.image.data.iter().filter(|&&v| v == 7).count(), 4);
        assert_eq!((big.image.get(510, 6), big.image.get(511, 7)), (7, 7));
        assert_eq!(Grle::decode(&big.encode().unwrap()).unwrap().image, big.image);
    }

    #[test]
    fn remapping_moves_channels_and_refuses_overflow() {
        let mut src = Gdm::new(GdmHeader::new_fs25(64, 12, vec![6], 6).unwrap());
        src.set(1, 2, 5 | 8 << 6);
        let new = remap(&src, GdmHeader::new_fs25(64, 11, vec![6], 6).unwrap(), |v| if v == 0 { 0 } else { 7 | (v >> 6) << 6 }).unwrap();
        assert_eq!(new.get(1, 2), 7 | 8 << 6);
        assert_eq!(new.get(0, 0), 0);
        assert!(remap(&src, GdmHeader::new_fs25(64, 4, vec![], 0).unwrap(), |v| v).is_err());
    }
}
