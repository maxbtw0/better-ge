//! assets – Laden von Map-Ressourcen ohne GPU-Abhängigkeit.
//!
//! Aktuell: Texturen (DDS mit BC1–BC7 / unkomprimiert, PNG), Pfadauflösung wie GIANTS
//! (`.png`-Referenz → gleichnamige `.dds`), Mip-Begrenzung, CPU-Dekompression (Fallback ohne
//! BC-Unterstützung der GPU) und Alpha-Analyse (Alpha-Test-Erkennung); GIANTS-Shader-XMLs ([`shader_xml`]).
//!
//! ```no_run
//! use assets::{load_texture, resolve_texture_path, LoadOptions};
//! let p = resolve_texture_path(std::path::Path::new("textures/silo_diffuse.png")).unwrap();
//! let tex = load_texture(&p, &LoadOptions { max_size: 2048 })?;
//! println!("{}x{} {:?}, {} Mips", tex.width, tex.height, tex.format, tex.mips.len());
//! # Ok::<(), assets::TextureError>(())
//! ```

#[macro_use]
extern crate i18n;

pub mod dds;
pub mod encode;
pub mod foliage_xml;
mod format;
mod png_load;
mod resolve;
pub mod shader_xml;
mod texture;

pub use format::TexFormat;
pub use png_load::decode_png;
pub use resolve::{resolve_texture_path, texture_candidates};
pub use texture::{dds_mips, load_rgba, load_texture, load_texture_bytes, AlphaInfo, LoadOptions, TextureData};

use std::path::PathBuf;

/// Fehler beim Laden einer Textur.
#[derive(Debug, thiserror::Error)]
pub enum TextureError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("DDS: {0}")]
    Dds(String),
    #[error("PNG: {0}")]
    Png(String),
    #[error("{}", t!("unsupported format: {}", .0))]
    Unsupported(String),
    #[error("{}", t!("Decompression: {}", .0))]
    Decode(String),
}
