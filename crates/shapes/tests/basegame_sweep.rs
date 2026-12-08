//! Read-only sweep over every `*.i3d.shapes` of the FS25 basegame (port of research/scan_all.py).
//! Run: `cargo test -p shapes --release -- --ignored --nocapture`
//! Path from env `FS25_DIR`, default Steam install. Skipped with a note when missing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use shapes::*;

const DEFAULT_DIR: &str = "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25";

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(&p, out);
        } else if p.to_string_lossy().ends_with(".i3d.shapes") {
            out.push(p);
        }
    }
}

#[derive(Default)]
struct Stats {
    files: usize,
    container_ok: usize,
    reseed_ok: usize,
    types: BTreeMap<i32, usize>,
    entity_ok: usize,
    entities: usize,
    errors: Vec<String>,
}

#[test]
#[ignore]
fn basegame_sweep() {
    let dir = std::env::var("FS25_DIR").unwrap_or_else(|_| DEFAULT_DIR.to_string());
    let mut files = Vec::new();
    collect(Path::new(&dir), &mut files);
    if files.is_empty() {
        eprintln!("SKIP: no .i3d.shapes below {dir} (set FS25_DIR)");
        return;
    }
    let t = std::time::Instant::now();
    let next = AtomicUsize::new(0);
    let stats: Mutex<BTreeMap<u8, Stats>> = Mutex::new(BTreeMap::new());
    let fatal: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(path) = files.get(i) else { break };
                let rel = path.strip_prefix(&dir).unwrap_or(path).display().to_string();
                let orig = match std::fs::read(path) {
                    Ok(b) => b,
                    Err(e) => {
                        fatal.lock().unwrap().push(format!("{rel}: {e}"));
                        continue;
                    }
                };
                let raw = match RawShapesFile::from_bytes(&orig) {
                    Ok(r) => r,
                    Err(e) => {
                        fatal.lock().unwrap().push(format!("{rel}: {e}"));
                        continue;
                    }
                };
                let mut local = Stats { files: 1, ..Default::default() };
                local.container_ok += (raw.to_bytes().ok().as_deref() == Some(&orig[..])) as usize;
                let mut typed = Vec::with_capacity(raw.entities.len());
                for (j, e) in raw.entities.iter().enumerate() {
                    *local.types.entry(e.entity_type).or_default() += 1;
                    local.entities += 1;
                    let res = Entity::parse(e, raw.version).and_then(|t| {
                        if let Entity::Mesh(m) = &t {
                            m.validate()?;
                            if !m.tail.is_empty() {
                                return Err(Error::Invalid(format!("{} leftover bytes", m.tail.len())));
                            }
                        }
                        if matches!(t, Entity::Raw(_) | Entity::Unknown(_)) {
                            return Err(Error::Invalid("not typed".into()));
                        }
                        let back = t.to_raw(raw.version)?;
                        if back != *e {
                            return Err(Error::Invalid("parse->write differs".into()));
                        }
                        Ok(t)
                    });
                    match res {
                        Ok(t) => {
                            local.entity_ok += 1;
                            typed.push(t);
                        }
                        Err(err) => local.errors.push(format!("{rel} entity {j} type {}: {err}", e.entity_type)),
                    }
                }
                // typed file -> bytes with original seed must equal the original file
                if local.errors.is_empty() {
                    let f = ShapesFile { version: raw.version, seed: raw.seed, entities: typed };
                    if f.to_bytes().ok().as_deref() == Some(&orig[..]) {
                        local.reseed_ok += 1;
                    } else {
                        local.errors.push(format!("{rel}: typed file roundtrip differs"));
                    }
                }
                let mut st = stats.lock().unwrap();
                let agg = st.entry(raw.version).or_default();
                agg.files += 1;
                agg.container_ok += local.container_ok;
                agg.reseed_ok += local.reseed_ok;
                agg.entity_ok += local.entity_ok;
                agg.entities += local.entities;
                for (k, v) in local.types {
                    *agg.types.entry(k).or_default() += v;
                }
                agg.errors.extend(local.errors);
            });
        }
    });
    let stats = stats.into_inner().unwrap();
    let fatal = fatal.into_inner().unwrap();
    let (mut files_n, mut cont, mut typed_ok, mut ents, mut ents_ok) = (0, 0, 0, 0, 0);
    for (v, s) in &stats {
        eprintln!(
            "v{v}: files {} container_ok {} typed_file_ok {} entities {}/{} ok, types {:?}",
            s.files, s.container_ok, s.reseed_ok, s.entity_ok, s.entities, s.types
        );
        for e in s.errors.iter().take(10) {
            eprintln!("   ERR {e}");
        }
        files_n += s.files;
        cont += s.container_ok;
        typed_ok += s.reseed_ok;
        ents += s.entities;
        ents_ok += s.entity_ok;
    }
    for f in fatal.iter().take(10) {
        eprintln!("   FATAL {f}");
    }
    eprintln!(
        "TOTAL: {} files found, {files_n} loaded, container {cont}/{files_n}, typed file {typed_ok}/{files_n}, entities {ents_ok}/{ents}, fatal {}  ({:?})",
        files.len(),
        fatal.len(),
        t.elapsed()
    );
    assert!(fatal.is_empty());
    assert_eq!(cont, files.len());
    assert_eq!(typed_ok, files.len());
    assert_eq!(ents_ok, ents);
}
