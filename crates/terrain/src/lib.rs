//! Terrain-Datenformate der GIANTS Engine (FS25).
//!
//! - [`grle`]: Info-Layer (`.grle`), RLE-kodiert, 8 Bit pro Pixel.
//! - [`gdm`]: Density Maps (`.gdm`, `"MDF` = FS25 und `!MDF` = alt), chunkweise palettiert.
//! - [`png_io`]: dünne Helfer für Heightmap (16-bit grau) und Weight-Maps (8-bit grau).
//! - [`weights`]: Weight-Maps der Textur-Layer → Top-4 (Index, Gewicht) pro Texel, Fern-Farbkarte.
//! - [`Grid`]: gemeinsames Bildraster mit Bitfeld-Zugriff (`get_bits`/`set_bits`).
//!
//! Alle Encoder schreiben byte-identisch zum Basegame (siehe `docs/format/terrain.md`).

#[macro_use]
extern crate i18n;

pub mod gdm;
pub mod grid;
pub mod grle;
pub mod occluders;
pub mod png_io;
pub mod weights;
pub mod blend;
pub mod raster;
pub mod upgrade;

pub use gdm::{Gdm, GdmChunkCache, GdmFormat, GdmHeader, GdmImage};
pub use grid::{Grid, Pixel};
pub use grle::{Grle, GrleHeader};

use std::fmt;

/// Fehler beim Lesen/Schreiben von Terrain-Dateien.
#[derive(Debug)]
pub enum Error {
    /// Datei endet vor dem erwarteten Ende.
    Truncated { what: &'static str, offset: usize },
    /// Unbekannte Magic-Bytes.
    BadMagic([u8; 4]),
    /// Strukturell ungültiger Inhalt.
    Invalid(String),
    Io(std::io::Error),
    PngDecode(png::DecodingError),
    PngEncode(png::EncodingError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Truncated { what, offset } => write!(f, "truncated data ({what}) at offset {offset}"),
            Error::BadMagic(m) => write!(f, "bad magic {:?}", String::from_utf8_lossy(m)),
            Error::Invalid(s) => write!(f, "invalid data: {s}"),
            Error::Io(e) => write!(f, "io: {e}"),
            Error::PngDecode(e) => write!(f, "png decode: {e}"),
            Error::PngEncode(e) => write!(f, "png encode: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
impl From<png::DecodingError> for Error {
    fn from(e: png::DecodingError) -> Self {
        Error::PngDecode(e)
    }
}
impl From<png::EncodingError> for Error {
    fn from(e: png::EncodingError) -> Self {
        Error::PngEncode(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
