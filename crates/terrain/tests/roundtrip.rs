//! Byte-Roundtrip-Tests gegen echte Dateien (samples/mapUS/data, optional Basegame-Sweep).

use std::path::{Path, PathBuf};
use std::time::Instant;
use terrain::{png_io, Gdm, GdmChunkCache, Grle};

fn samples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/mapUS/data")
}

fn fs25_dir() -> PathBuf {
    std::env::var_os("FS25_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25"))
}

fn collect(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect(&p, ext, out);
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
            out.push(p);
        }
    }
}

fn first_diff(a: &[u8], b: &[u8]) -> Option<usize> {
    a.iter().zip(b).position(|(x, y)| x != y).or((a.len() != b.len()).then(|| a.len().min(b.len())))
}

/// Returns Err(description) on mismatch.
fn check_grle(p: &Path) -> Result<(), String> {
    let d = std::fs::read(p).map_err(|e| e.to_string())?;
    let g = Grle::decode(&d).map_err(|e| format!("decode: {e}"))?;
    let e = g.encode().map_err(|e| format!("encode: {e}"))?;
    match first_diff(&d, &e) {
        None => Ok(()),
        Some(i) => Err(format!("differs at {i} (orig {} B, new {} B)", d.len(), e.len())),
    }
}

fn check_gdm(p: &Path) -> Result<String, String> {
    let d = std::fs::read(p).map_err(|e| e.to_string())?;
    let t0 = Instant::now();
    let g = Gdm::decode(&d).map_err(|e| format!("decode: {e}"))?;
    let t1 = Instant::now();
    let e = g.encode();
    let t2 = Instant::now();
    if let Some(i) = first_diff(&d, &e) {
        return Err(format!("full encode differs at {i} (orig {} B, new {} B)", d.len(), e.len()));
    }
    // chunk cache built from scratch must give the same bytes
    let mut cache = GdmChunkCache::build(&g);
    if g.encode_with_cache(&mut cache) != d {
        return Err("cache encode differs".into());
    }
    let h = &g.header;
    Ok(format!(
        "{}² ch={} ranges={:?} tic={:?} decode {:.0} ms, encode {:.0} ms",
        h.size(),
        h.num_channels,
        h.ranges(),
        h.type_index_channels(),
        (t1 - t0).as_secs_f64() * 1e3,
        (t2 - t1).as_secs_f64() * 1e3
    ))
}

fn sweep(root: &Path) -> (usize, usize, usize, usize) {
    let (mut grle, mut gdm) = (Vec::new(), Vec::new());
    collect(root, "grle", &mut grle);
    collect(root, "gdm", &mut gdm);
    let mut ok_grle = 0;
    for p in &grle {
        match check_grle(p) {
            Ok(()) => ok_grle += 1,
            Err(e) => eprintln!("GRLE FAIL {}: {e}", p.display()),
        }
    }
    let mut ok_gdm = 0;
    for p in &gdm {
        match check_gdm(p) {
            Ok(info) => {
                ok_gdm += 1;
                eprintln!("GDM ok {}: {info}", p.strip_prefix(root).unwrap_or(p).display());
            }
            Err(e) => eprintln!("GDM FAIL {}: {e}", p.display()),
        }
    }
    eprintln!("GRLE {ok_grle}/{} identical, GDM {ok_gdm}/{} identical", grle.len(), gdm.len());
    (ok_grle, grle.len(), ok_gdm, gdm.len())
}

#[test]
fn samples_roundtrip() {
    let dir = samples_dir();
    if !dir.is_dir() {
        eprintln!("SKIP: {} not found", dir.display());
        return;
    }
    let (og, ng, od, nd) = sweep(&dir);
    assert_eq!(og, ng, "GRLE mismatches");
    assert_eq!(od, nd, "GDM mismatches");
}

#[test]
#[ignore = "sweeps the whole FS25 install (set FS25_DIR)"]
fn basegame_sweep() {
    let dir = fs25_dir();
    assert!(dir.is_dir(), "FS25_DIR {} not found", dir.display());
    let t = Instant::now();
    let (og, ng, od, nd) = sweep(&dir);
    eprintln!("sweep took {:.1} s", t.elapsed().as_secs_f64());
    assert!(ng > 0 && nd > 0, "no files found");
    assert_eq!(og, ng, "GRLE mismatches");
    assert_eq!(od, nd, "GDM mismatches");
}

#[test]
fn samples_incremental_edit() {
    let p = samples_dir().join("densityMap_ground.gdm");
    let Ok(d) = std::fs::read(&p) else {
        eprintln!("SKIP: {} not found", p.display());
        return;
    };
    let (mut g, mut cache) = Gdm::decode_with_cache(&d).unwrap();
    assert_eq!(cache.dirty_count(), 0);
    assert_eq!(g.encode_with_cache(&mut cache), d);
    // GroundType (Kanäle 0..4) in einem Rechteck auf 2 setzen
    let (x0, y0, w, h) = (1000, 2000, 70, 45);
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            g.set_bits(x, y, 0, 4, 2);
        }
    }
    assert_eq!(g.get_bits(x0, y0, 0, 4), 2);
    cache.mark_dirty_rect(x0, y0, w, h);
    assert_eq!(cache.dirty_count(), 3 * 2); // x: Chunks 31..=33, y: 62..=63
    let inc = g.encode_with_cache(&mut cache);
    assert_eq!(inc, g.encode(), "incremental encode must equal full encode");
    assert_eq!(Gdm::decode(&inc).unwrap(), g);
}

#[test]
fn samples_png() {
    let dir = samples_dir();
    let dem = dir.join("dem.png");
    if !dem.is_file() {
        eprintln!("SKIP: {} not found", dem.display());
        return;
    }
    let h = png_io::load_heightmap(&dem).unwrap();
    eprintln!("dem.png {}x{}", h.width, h.height);
    let mut buf = Vec::new();
    png_io::write_heightmap(&mut buf, &h).unwrap();
    assert_eq!(png_io::read_heightmap(&buf[..]).unwrap(), h);

    let wp = dir.join("grass01_weight.png");
    let w = png_io::load_weight(&wp).unwrap();
    eprintln!("grass01_weight.png {}x{}", w.width, w.height);
    let mut buf = Vec::new();
    png_io::write_weight(&mut buf, &w).unwrap();
    assert_eq!(png_io::read_weight(&buf[..]).unwrap(), w);
}
