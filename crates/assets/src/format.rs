//! Pixelformate der geladenen Texturdaten (GPU-unabhängig; `render` bildet sie auf wgpu ab).

/// Format der Mip-Daten in [`crate::TextureData`]. Unkomprimierte Quellen werden immer nach `Rgba8`
/// umgewandelt (BGRA, BGR, Luminanz, Masken-Formate …).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TexFormat {
    /// BC1 / DXT1 (RGB + 1-bit Alpha), 8 Byte pro 4×4-Block.
    Bc1,
    /// BC2 / DXT3, 16 Byte pro Block.
    Bc2,
    /// BC3 / DXT5, 16 Byte pro Block.
    Bc3,
    /// BC4 (ein Kanal, unsigned), 8 Byte pro Block.
    Bc4,
    /// BC5 (zwei Kanäle, unsigned – typisch für Normal Maps), 16 Byte pro Block.
    Bc5,
    /// BC7, 16 Byte pro Block.
    Bc7,
    /// 8 Bit pro Kanal, RGBA.
    Rgba8,
    /// Zwei gestapelte Ebenen der Placeable-Animation (Position, Quaternion).
    Rgba16Float,
}

impl TexFormat {
    pub fn is_compressed(self) -> bool {
        !matches!(self, TexFormat::Rgba8 | TexFormat::Rgba16Float)
    }

    /// Bytes pro 4×4-Block (komprimiert) bzw. pro Pixel (`Rgba8`).
    pub fn block_bytes(self) -> usize {
        match self {
            TexFormat::Bc1 | TexFormat::Bc4 => 8,
            TexFormat::Bc2 | TexFormat::Bc3 | TexFormat::Bc5 | TexFormat::Bc7 => 16,
            TexFormat::Rgba8 => 4,
            TexFormat::Rgba16Float => 8,
        }
    }

    /// Kantenlänge eines Blocks in Pixeln.
    pub fn block_dim(self) -> u32 {
        if self.is_compressed() {
            4
        } else {
            1
        }
    }

    /// Größe einer Mip-Stufe in Bytes.
    pub fn level_size(self, width: u32, height: u32) -> usize {
        let b = self.block_dim();
        let bw = width.max(1).div_ceil(b) as usize;
        let bh = height.max(1).div_ceil(b) as usize;
        bw * bh * self.block_bytes()
    }

    /// Bytes pro Block-Zeile (bzw. Pixel-Zeile).
    pub fn row_bytes(self, width: u32) -> usize {
        width.max(1).div_ceil(self.block_dim()) as usize * self.block_bytes()
    }

    /// Format kann einen Alpha-Kanal tragen (BC1: 1-bit Punch-Through).
    pub fn can_have_alpha(self) -> bool {
        !matches!(self, TexFormat::Bc4 | TexFormat::Bc5 | TexFormat::Rgba16Float)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_sizes() {
        assert_eq!(TexFormat::Bc1.level_size(256, 256), 64 * 64 * 8);
        assert_eq!(TexFormat::Bc7.level_size(2, 1), 16, "angebrochener Block");
        assert_eq!(TexFormat::Bc3.level_size(6, 6), 4 * 16);
        assert_eq!(TexFormat::Rgba8.level_size(3, 2), 24);
        assert_eq!(TexFormat::Bc1.row_bytes(16), 32);
        assert!(!TexFormat::Bc5.can_have_alpha());
    }
}
