//! Lossless roundtrip of the reference map `mapUS.i3d` (repo root, read only).

use std::path::PathBuf;
use std::time::Instant;

fn repo_file(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(name);
    if p.exists() {
        Some(p)
    } else {
        eprintln!("SKIP: {} fehlt", p.display());
        None
    }
}

#[test]
fn map_us_roundtrip_byte_identical() {
    let Some(path) = repo_file("mapUS.i3d") else { return };
    let raw = std::fs::read(&path).unwrap();
    let t = Instant::now();
    let doc = i3dxml::Document::from_bytes(&raw).unwrap();
    let parse = t.elapsed();
    let t = Instant::now();
    let out = doc.to_bytes().unwrap();
    let write = t.elapsed();
    eprintln!(
        "mapUS.i3d: {} bytes, {} elements, parse {:.0} ms, write {:.0} ms",
        raw.len(),
        doc.element_count(),
        parse.as_secs_f64() * 1e3,
        write.as_secs_f64() * 1e3
    );
    assert_eq!(doc.element_count(), 179_657);
    assert!(out == raw, "roundtrip differs");
    assert_eq!(doc.iter_tag("Shape").count(), 87_328);
    assert_eq!(doc.iter_tag("TransformGroup").count(), 57_826);
}

#[test]
fn map_us_canonical_byte_identical() {
    // mapUS was saved by GE 10.0.14, so the canonical writer must reproduce it too
    let Some(path) = repo_file("mapUS.i3d") else { return };
    let raw = std::fs::read(&path).unwrap();
    let doc = i3dxml::Document::from_bytes(&raw).unwrap();
    let out = i3dxml::canonical::to_bytes(&doc).unwrap();
    assert!(out == raw, "canonical output differs");
}
