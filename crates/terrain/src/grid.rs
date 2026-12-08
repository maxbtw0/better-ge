//! Generisches 2D-Raster (zeilenweise, Ursprung oben links) mit Bitfeld-Zugriff.

/// Pixeltyp eines [`Grid`] (u8, u16, u32).
pub trait Pixel: Copy + Default + Eq + Send + Sync + std::fmt::Debug + 'static {
    const BITS: u32;
    fn to_u32(self) -> u32;
    /// Schneidet auf die Typbreite ab.
    fn from_u32(v: u32) -> Self;
}

macro_rules! impl_pixel {
    ($t:ty) => {
        impl Pixel for $t {
            const BITS: u32 = <$t>::BITS;
            #[inline(always)]
            fn to_u32(self) -> u32 {
                self as u32
            }
            #[inline(always)]
            fn from_u32(v: u32) -> Self {
                v as $t
            }
        }
    };
}
impl_pixel!(u8);
impl_pixel!(u16);
impl_pixel!(u32);

/// Maske für `num` Bits (num ≤ 32).
#[inline(always)]
pub fn bit_mask(num: u32) -> u32 {
    if num >= 32 {
        u32::MAX
    } else {
        (1u32 << num) - 1
    }
}

/// Bildraster `width × height`, Daten zeilenweise (`data[y * width + x]`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Grid<T> {
    pub width: usize,
    pub height: usize,
    pub data: Vec<T>,
}

impl<T: Pixel> Grid<T> {
    pub fn new(width: usize, height: usize) -> Self {
        Self { width, height, data: vec![T::default(); width * height] }
    }

    pub fn filled(width: usize, height: usize, v: T) -> Self {
        Self { width, height, data: vec![v; width * height] }
    }

    /// Panics, wenn `data.len() != width * height`.
    pub fn from_vec(width: usize, height: usize, data: Vec<T>) -> Self {
        assert_eq!(data.len(), width * height, "grid data length mismatch");
        Self { width, height, data }
    }

    #[inline(always)]
    pub fn index(&self, x: usize, y: usize) -> usize {
        debug_assert!(x < self.width && y < self.height);
        y * self.width + x
    }

    #[inline(always)]
    pub fn in_bounds(&self, x: i64, y: i64) -> bool {
        x >= 0 && y >= 0 && (x as usize) < self.width && (y as usize) < self.height
    }

    #[inline(always)]
    pub fn get(&self, x: usize, y: usize) -> T {
        self.data[self.index(x, y)]
    }

    #[inline(always)]
    pub fn set(&mut self, x: usize, y: usize, v: T) {
        let i = self.index(x, y);
        self.data[i] = v;
    }

    /// Wert aus den Kanälen `first_channel .. first_channel + num_channels` (Kanal = Bit, Kanal 0 = LSB).
    #[inline(always)]
    pub fn get_bits(&self, x: usize, y: usize, first_channel: u32, num_channels: u32) -> u32 {
        (self.get(x, y).to_u32() >> first_channel) & bit_mask(num_channels)
    }

    /// Setzt die Kanäle `first_channel .. first_channel + num_channels`; `value` wird auf die Breite maskiert,
    /// die übrigen Bits bleiben erhalten.
    #[inline(always)]
    pub fn set_bits(&mut self, x: usize, y: usize, first_channel: u32, num_channels: u32, value: u32) {
        let i = self.index(x, y);
        self.data[i] = T::from_u32(set_bits_u32(self.data[i].to_u32(), first_channel, num_channels, value));
    }

    pub fn row(&self, y: usize) -> &[T] {
        &self.data[y * self.width..(y + 1) * self.width]
    }

    pub fn row_mut(&mut self, y: usize) -> &mut [T] {
        let w = self.width;
        &mut self.data[y * w..(y + 1) * w]
    }

    /// Füllt das Rechteck (geclippt) mit `v`.
    pub fn fill_rect(&mut self, x: usize, y: usize, w: usize, h: usize, v: T) {
        let x1 = (x + w).min(self.width);
        let y1 = (y + h).min(self.height);
        for yy in y.min(self.height)..y1 {
            self.row_mut(yy)[x.min(x1)..x1].fill(v);
        }
    }
}

#[inline(always)]
pub fn set_bits_u32(old: u32, first_channel: u32, num_channels: u32, value: u32) -> u32 {
    let m = bit_mask(num_channels);
    let sm = m.checked_shl(first_channel).unwrap_or(0);
    (old & !sm) | ((value & m).checked_shl(first_channel).unwrap_or(0))
}
