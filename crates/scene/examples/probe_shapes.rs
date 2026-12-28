//! Debug-Werkzeug (nur Entwicklung, weder in der EXE noch im Installer): probiert alle Shapes-Dateien eines Ordners
//! mit einer festen i3d durch. Gelesen wird mit demselben Reader wie im Editor, geschrieben wird nichts.
//!
//! `cargo run --release -p scene --example probe_shapes -- map.i3d ordner [-v]`
//!
//! Geprüft werden alle Dateien im Ordner mit `.shapes` im Namen (auch `test.shapes.bak`), ohne Unterordner:
//! - OK: lesbar, alle shapeIds der i3d vorhanden, Indizes und Positionen brauchbar, neu geschrieben bytegleich
//! - WARN: lesbar, aber etwas davon stimmt nicht
//! - FEHLER: der Reader lehnt die Datei ab (der Editor würde die Map nicht öffnen)
//!
//! `-v` listet alle Probleme statt der ersten fünf je Datei. Exitcode 1, wenn mindestens eine Datei nicht lesbar ist.

use std::collections::BTreeSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use scene::{MapDocument, OpenOptions};
use shapes::{Entity, RawShapesFile, ShapesFile};

const SHORT: usize = 5;

/// `Err`: nicht lesbar. `Ok`: Kurzinfo und Auffälligkeiten.
type Probe = Result<(String, Vec<String>), Vec<String>>;

fn probe(bytes: &[u8], wanted: &BTreeSet<u32>) -> Probe {
    let raw = RawShapesFile::from_bytes(bytes).map_err(|e| vec![format!("Container: {e}")])?;
    let version = raw.version;
    // Einzeln lesen, damit alle kaputten Objekte erscheinen und nicht nur das erste.
    let mut entities = Vec::with_capacity(raw.entities.len());
    let mut errors = Vec::new();
    for (i, e) in raw.entities.iter().enumerate() {
        match catch_unwind(AssertUnwindSafe(|| Entity::parse(e, version))) {
            Ok(Ok(entity)) => entities.push(entity),
            Ok(Err(err)) => errors.push(format!("Objekt {i} (Typ {}, {} Bytes): {err}", e.entity_type, e.data.len())),
            Err(_) => errors.push(format!("Objekt {i} (Typ {}, {} Bytes): PANIC im Reader", e.entity_type, e.data.len())),
        }
    }
    if !errors.is_empty() {
        errors.insert(0, format!("{} von {} Objekten nicht lesbar", errors.len(), raw.entities.len()));
        return Err(errors);
    }

    let file = ShapesFile { version, seed: raw.seed, entities };
    let mut notes = Vec::new();
    // Der Reader nimmt jede Version ab 4 an und behandelt neuere wie 10.
    if ![5, 7, 9, 10].contains(&version) {
        notes.push(format!("Unbekannte Version {version} (bekannt: 5, 7, 9, 10)"));
    }
    let have: BTreeSet<u32> = file.entities.iter().filter_map(Entity::id).collect();
    let missing: Vec<u32> = wanted.difference(&have).copied().collect();
    if !missing.is_empty() {
        let ids: Vec<String> = missing.iter().take(10).map(u32::to_string).collect();
        let more = if missing.len() > ids.len() { ", …" } else { "" };
        notes.push(format!("{} von {} shapeIds der i3d fehlen: {}{more}", missing.len(), wanted.len(), ids.join(", ")));
    }
    for m in file.meshes() {
        let count = m.num_vertices();
        if let Some(max) = m.absolute_indices().iter().max().filter(|&&i| i as usize >= count) {
            notes.push(format!("Mesh {} \"{}\": Index {max} bei nur {count} Vertices", m.id, m.name));
        }
        let bad = m.positions.iter().flatten().filter(|v| !v.is_finite()).count();
        if bad > 0 {
            notes.push(format!("Mesh {} \"{}\": {bad} Positionswerte sind NaN oder unendlich", m.id, m.name));
        }
    }
    let unknown = file.entities.iter().filter(|e| e.id().is_none()).count();
    if unknown > 0 {
        notes.push(format!("{unknown} Objekte mit unbekanntem Typ"));
    }
    match file.to_bytes() {
        Ok(b) if b == bytes => {}
        Ok(_) => notes.push("Neu geschrieben nicht bytegleich".into()),
        Err(e) => notes.push(format!("Lässt sich nicht wieder schreiben: {e}")),
    }
    let info = format!("Version {version}, Seed {}, {} Objekte, {} Meshes", file.seed, file.entities.len(), file.meshes().count());
    Ok((info, notes))
}

fn shapes_files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        if path.is_file() && name.contains(".shapes") {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

fn fail(message: String) -> ! {
    eprintln!("{message}");
    std::process::exit(2);
}

fn main() {
    let (flags, args): (Vec<String>, Vec<String>) = std::env::args().skip(1).partition(|a| a == "-v");
    let [i3d, dir] = args.as_slice() else { fail("Aufruf: probe_shapes <map.i3d> <ordner> [-v]".into()) };
    let limit = if flags.is_empty() { SHORT } else { usize::MAX };

    let map = MapDocument::open_with(i3d, OpenOptions { load_shapes: false, ..Default::default() })
        .unwrap_or_else(|e| fail(format!("i3d: {e}")));
    let wanted: BTreeSet<u32> = map.nodes().iter().filter_map(|&n| map.shape_id(n)).collect();
    let files = shapes_files(Path::new(dir)).unwrap_or_else(|e| fail(format!("{dir}: {e}")));
    if files.is_empty() {
        fail(format!("Keine Datei mit .shapes im Namen in {dir}"));
    }
    println!("{i3d}: {} shapeIds, {} Shapes-Dateien\n", wanted.len(), files.len());

    let (mut ok, mut warn, mut bad) = (0, 0, 0);
    for path in &files {
        let result = std::fs::read(path)
            .map_err(|e| vec![e.to_string()])
            .and_then(|bytes| {
                catch_unwind(AssertUnwindSafe(|| probe(&bytes, &wanted))).unwrap_or_else(|_| Err(vec!["PANIC bei der Prüfung".into()]))
            });
        let (state, info, notes) = match result {
            Ok((info, notes)) if notes.is_empty() => {
                ok += 1;
                ("OK    ", info, notes)
            }
            Ok((info, notes)) => {
                warn += 1;
                ("WARN  ", info, notes)
            }
            Err(notes) => {
                bad += 1;
                ("FEHLER", String::new(), notes)
            }
        };
        println!("{state} {}  {info}", path.file_name().unwrap_or_default().to_string_lossy());
        notes.iter().take(limit).for_each(|n| println!("         {n}"));
        if notes.len() > limit {
            println!("         … {} weitere (mit -v alle)", notes.len() - limit);
        }
    }
    println!("\n{ok} OK, {warn} WARN, {bad} FEHLER");
    if bad > 0 {
        std::process::exit(1);
    }
}
