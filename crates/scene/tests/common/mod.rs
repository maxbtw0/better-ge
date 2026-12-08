//! Shared test helpers (included via `#[path]`/`mod common`).
#![allow(dead_code)]

use std::path::PathBuf;

/// Scratch directory for test outputs: `$BETTEREDITOR_SCRATCH` or cargo's per-target tmp dir.
pub fn scratch(sub: &str) -> PathBuf {
    let base = std::env::var_os("BETTEREDITOR_SCRATCH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
    let d = base.join("scene-tests").join(sub);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// File in the repository root (mapUS.*), if present.
pub fn repo_file(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(name);
    if p.exists() {
        Some(p)
    } else {
        eprintln!("SKIP: {} fehlt", p.display());
        None
    }
}
