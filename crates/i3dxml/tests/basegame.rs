//! Sweeps over the FS25 basegame (read only). Run with
//! `cargo test -p i3dxml --test basegame -- --ignored --nocapture`.
//! Basegame dir: env `FS25_DIR`, default the Steam install path.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use i3dxml::{canonical, Document};

const DEFAULT_DIR: &str = "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25";

fn basegame() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var("FS25_DIR").unwrap_or_else(|_| DEFAULT_DIR.to_string()));
    if dir.is_dir() {
        Some(dir)
    } else {
        eprintln!("SKIP: Basegame nicht gefunden: {} (FS25_DIR setzen)", dir.display());
        None
    }
}

fn i3d_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "i3d") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Run `f` over all files in parallel; returns (file, Some(error)) for failures.
fn par_map<T: Send>(files: &[PathBuf], f: impl Fn(&Path) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::with_capacity(files.len()));
    let n = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= files.len() {
                    break;
                }
                let r = f(&files[i]);
                results.lock().unwrap().push(r);
            });
        }
    });
    results.into_inner().unwrap()
}

fn first_diff(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()))
}

fn context(b: &[u8], at: usize) -> String {
    String::from_utf8_lossy(&b[at.saturating_sub(60).min(b.len())..(at + 40).min(b.len())]).into_owned()
}

#[test]
#[ignore]
fn basegame_lossless_roundtrip() {
    let Some(dir) = basegame() else { return };
    let files = i3d_files(&dir);
    let t = Instant::now();
    let res = par_map(&files, |p| {
        let raw = std::fs::read(p).unwrap();
        let err = match Document::from_bytes(&raw) {
            Ok(d) => {
                let out = d.to_bytes().unwrap();
                (out != raw).then(|| format!("differs at {}", first_diff(&raw, &out)))
            }
            Err(e) => Some(e.to_string()),
        };
        (p.to_path_buf(), err)
    });
    let bad: Vec<_> = res.iter().filter(|r| r.1.is_some()).collect();
    eprintln!("i3d files {} identical {} ({:.1} s)", files.len(), files.len() - bad.len(), t.elapsed().as_secs_f64());
    for (p, e) in bad.iter().take(10) {
        eprintln!("  {}: {}", p.strip_prefix(&dir).unwrap_or(p).display(), e.as_deref().unwrap());
    }
    assert!(bad.is_empty());
}

#[test]
#[ignore]
fn basegame_canonical_ge10() {
    let Some(dir) = basegame() else { return };
    let files = i3d_files(&dir);
    let t = Instant::now();
    // selection like research/xml_canonical_test.py: first <Export> is GIANTS Editor 64bit, version 10.x
    let res = par_map(&files, |p| {
        let raw = std::fs::read(p).unwrap();
        let Ok(d) = Document::from_bytes(&raw) else { return None };
        let ex = d.iter_tag("Export").next()?;
        let ge10 = d.get(ex, "program").as_deref() == Some("GIANTS Editor 64bit")
            && d.get(ex, "version").is_some_and(|v| v.starts_with("10."));
        if !ge10 {
            return None;
        }
        let out = canonical::to_bytes(&d).unwrap();
        let err = (out != raw).then(|| {
            let j = first_diff(&raw, &out);
            format!("at {j}\n     raw : {:?}\n     ours: {:?}", context(&raw, j), context(&out, j))
        });
        Some((p.to_path_buf(), err))
    });
    let ge10: Vec<_> = res.into_iter().flatten().collect();
    let bad: Vec<_> = ge10.iter().filter(|r| r.1.is_some()).collect();
    eprintln!(
        "GE10 files {} canonical identical {} ({:.1} s)",
        ge10.len(),
        ge10.len() - bad.len(),
        t.elapsed().as_secs_f64()
    );
    for (p, e) in bad.iter().take(10) {
        eprintln!("  {}: {}", p.strip_prefix(&dir).unwrap_or(p).display(), e.as_deref().unwrap());
    }
    // the 6 hand-edited "GE-10" files (CRLF, comments, double spaces) are known non-canonical
    assert_eq!(ge10.len() - bad.len(), 202, "expected 202 canonical GE-10 files");
}
