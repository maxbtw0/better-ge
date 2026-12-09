//! Dünne PNG-Helfer: Heightmap (`dem.png`, 16-bit grau) und Weight-Maps (`*_weight.png`, 8-bit grau).

use crate::grid::Grid;
use crate::{Error, Result};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

fn read_png<R: Read>(r: R, transform: png::Transformations) -> Result<(png::OutputInfo, Vec<u8>)> {
    let mut dec = png::Decoder::new(r);
    dec.set_transformations(transform);
    let mut r = dec.read_info()?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf)?;
    buf.truncate(info.buffer_size());
    Ok((info, buf))
}

fn write_png<W: Write>(w_: W, w: usize, h: usize, depth: png::BitDepth, data: &[u8]) -> Result<()> {
    let mut enc = png::Encoder::new(w_, w as u32, h as u32);
    enc.set_color(png::ColorType::Grayscale);
    enc.set_depth(depth);
    let mut wr = enc.write_header()?;
    wr.write_image_data(data)?;
    wr.finish()?;
    Ok(())
}

/// Lädt eine 16-bit-Graustufen-Heightmap. 8-bit-Graustufen werden auf 16 bit skaliert (v·257).
pub fn load_heightmap(path: impl AsRef<Path>) -> Result<Grid<u16>> {
    read_heightmap(BufReader::new(File::open(path)?))
}

/// Wie [`load_heightmap`], aus einem Reader.
pub fn read_heightmap<R: Read>(r: R) -> Result<Grid<u16>> {
    let (info, buf) = read_png(r, png::Transformations::IDENTITY)?;
    let (w, h) = (info.width as usize, info.height as usize);
    if info.color_type != png::ColorType::Grayscale {
        return Err(Error::Invalid(format!("heightmap: expected grayscale, got {:?}", info.color_type)));
    }
    let data: Vec<u16> = match info.bit_depth {
        png::BitDepth::Sixteen => buf.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect(),
        png::BitDepth::Eight => buf.iter().map(|&v| v as u16 * 257).collect(),
        d => return Err(Error::Invalid(format!("heightmap: unsupported bit depth {d:?}"))),
    };
    Ok(Grid::from_vec(w, h, data))
}

/// Speichert eine Heightmap als 16-bit-Graustufen-PNG.
pub fn save_heightmap(path: impl AsRef<Path>, img: &Grid<u16>) -> Result<()> {
    write_heightmap(BufWriter::new(File::create(path)?), img)
}

/// Wie [`save_heightmap`], in einen Writer.
pub fn write_heightmap<W: Write>(w: W, img: &Grid<u16>) -> Result<()> {
    let mut bytes = Vec::with_capacity(img.data.len() * 2);
    for v in &img.data {
        bytes.extend_from_slice(&v.to_be_bytes());
    }
    write_png(w, img.width, img.height, png::BitDepth::Sixteen, &bytes)
}

/// Lädt eine 8-bit-Graustufen-Weight-Map. Niedrigere Bittiefen/Paletten werden auf 8 bit expandiert,
/// 16 bit auf 8 bit reduziert; Farbbilder werden abgelehnt.
pub fn load_weight(path: impl AsRef<Path>) -> Result<Grid<u8>> {
    read_weight(BufReader::new(File::open(path)?))
}

/// Wie [`load_weight`], aus einem Reader.
pub fn read_weight<R: Read>(r: R) -> Result<Grid<u8>> {
    let (info, buf) = read_png(r, png::Transformations::EXPAND | png::Transformations::STRIP_16)?;
    let (w, h) = (info.width as usize, info.height as usize);
    let data = match info.color_type {
        png::ColorType::Grayscale => buf,
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).map(|c| c[0]).collect(),
        c => return Err(Error::Invalid(format!("weight map: expected grayscale, got {c:?}"))),
    };
    Ok(Grid::from_vec(w, h, data))
}

/// Speichert eine Weight-Map als 8-bit-Graustufen-PNG.
pub fn save_weight(path: impl AsRef<Path>, img: &Grid<u8>) -> Result<()> {
    write_weight(BufWriter::new(File::create(path)?), img)
}

/// Wie [`save_weight`], in einen Writer.
pub fn write_weight<W: Write>(w: W, img: &Grid<u8>) -> Result<()> {
    write_png(w, img.width, img.height, png::BitDepth::Eight, &img.data)
}

/// Bildgröße einer PNG (nur Header lesen).
pub fn image_size(path: impl AsRef<Path>) -> Result<(u32, u32)> {
    let dec = png::Decoder::new(BufReader::new(File::open(path)?));
    let r = dec.read_info()?;
    let i = r.info();
    Ok((i.width, i.height))
}
