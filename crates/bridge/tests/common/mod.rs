//! Hilfen für die Integrationstests.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

#[allow(unused_imports)]
pub use bridge::testing::unchanged_return as simulate;

pub fn vario() -> Option<PathBuf> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/vario700/vario700.i3d");
    if p.is_file() {
        Some(p)
    } else {
        eprintln!("samples/vario700 fehlt – Test übersprungen");
        None
    }
}

pub fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bge-bridge-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
