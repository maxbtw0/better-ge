//! PNG → RGBA8 (Palette, Graustufen, 16 Bit werden expandiert/gekürzt).

use crate::TextureError;

/// Dekodiert ein PNG nach RGBA8; liefert (Breite, Höhe, Pixel).
pub fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), TextureError> {
    let e = |e: png::DecodingError| TextureError::Png(e.to_string());
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().map_err(e)?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(e)?;
    let (w, h) = (info.width, info.height);
    let n = (w * h) as usize;
    let line = info.line_size;
    let mut out = Vec::with_capacity(n * 4);
    for y in 0..h as usize {
        let row = &buf[y * line..(y + 1) * line];
        match info.color_type {
            png::ColorType::Rgba => out.extend_from_slice(&row[..w as usize * 4]),
            png::ColorType::Rgb => row.chunks_exact(3).take(w as usize).for_each(|c| out.extend_from_slice(&[c[0], c[1], c[2], 255])),
            png::ColorType::GrayscaleAlpha => {
                row.chunks_exact(2).take(w as usize).for_each(|c| out.extend_from_slice(&[c[0], c[0], c[0], c[1]]))
            }
            png::ColorType::Grayscale => row.iter().take(w as usize).for_each(|&g| out.extend_from_slice(&[g, g, g, 255])),
            png::ColorType::Indexed => return Err(TextureError::Png("Palette wurde nicht expandiert".into())),
        }
    }
    Ok((w, h, out))
}

#[cfg(test)]
pub(crate) fn encode_png(w: u32, h: u32, color: png::ColorType, depth: png::BitDepth, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(depth);
        let mut wr = enc.write_header().unwrap();
        wr.write_image_data(data).unwrap();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_gray_and_16bit_to_rgba8() {
        let p = encode_png(2, 1, png::ColorType::Rgb, png::BitDepth::Eight, &[1, 2, 3, 4, 5, 6]);
        assert_eq!(decode_png(&p).unwrap(), (2, 1, vec![1, 2, 3, 255, 4, 5, 6, 255]));
        let p = encode_png(1, 2, png::ColorType::GrayscaleAlpha, png::BitDepth::Eight, &[7, 8, 9, 10]);
        assert_eq!(decode_png(&p).unwrap().2, vec![7, 7, 7, 8, 9, 9, 9, 10]);
        let p = encode_png(1, 1, png::ColorType::Grayscale, png::BitDepth::Sixteen, &[0xab, 0xcd]);
        assert_eq!(decode_png(&p).unwrap().2, vec![0xab, 0xab, 0xab, 255]);
        assert!(decode_png(b"nope").is_err());
    }
}
