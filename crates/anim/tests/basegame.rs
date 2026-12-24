//! Alle `.anim` des Basegames (nur lesen). `cargo test -p anim -- --ignored --nocapture`, Pfad aus `FS25_DIR`.

use std::path::{Path, PathBuf};

const DEFAULT_DIR: &str = "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25";

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().is_some_and(|e| e == "anim") {
            out.push(p);
        }
    }
}

#[test]
#[ignore = "braucht das Basegame"]
fn every_file_survives_a_roundtrip() {
    let dir = std::env::var("FS25_DIR").unwrap_or_else(|_| DEFAULT_DIR.into());
    let mut files = Vec::new();
    collect(&Path::new(&dir).join("data"), &mut files);
    assert!(files.len() >= 19, "nur {} Dateien unter {dir}", files.len());
    for f in &files {
        let raw = std::fs::read(f).unwrap();
        let a = anim::Animation::from_bytes(&raw).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        assert!(a.to_bytes() == raw, "{} weicht ab", f.display());
        // Auf jedem Key kommen genau dessen Werte heraus
        for t in a.sets.iter().flat_map(|s| &s.clips).flat_map(|c| &c.tracks) {
            assert!(t.keys.iter().all(|k| t.sample(k.time) == Some(k.pose)), "{} Node {}", f.display(), t.node_id);
        }
    }
    println!("{} Dateien byte-identisch", files.len());
}
