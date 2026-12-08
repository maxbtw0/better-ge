//! Golden roundtrip against the reference map (repo root `mapUS.i3d.shapes`, read only).
//! Skipped with a note when the file is missing.

use std::path::PathBuf;
use std::time::Instant;

use shapes::*;

fn mapus() -> Option<Vec<u8>> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d.shapes");
    match std::fs::read(&p) {
        Ok(b) => Some(b),
        Err(_) => {
            eprintln!("SKIP: {} not found", p.display());
            None
        }
    }
}

#[test]
fn mapus_container_roundtrip() {
    let Some(orig) = mapus() else { return };
    let t = Instant::now();
    let raw = RawShapesFile::from_bytes(&orig).unwrap();
    eprintln!("container load: {:?}, {} entities, v{} seed {}", t.elapsed(), raw.entities.len(), raw.version, raw.seed);
    assert_eq!(raw.version, 10);
    assert_ne!(raw.seed, 0);
    // re-encrypt with the original seed -> byte-identical
    assert!(raw.to_bytes().unwrap() == orig, "container roundtrip differs");
}

#[test]
fn mapus_entity_roundtrip() {
    let Some(orig) = mapus() else { return };
    let raw = RawShapesFile::from_bytes(&orig).unwrap();
    let mut counts = std::collections::BTreeMap::new();
    for (i, e) in raw.entities.iter().enumerate() {
        let typed = Entity::parse(e, raw.version).unwrap_or_else(|err| panic!("entity {i}: {err}"));
        assert!(!matches!(typed, Entity::Raw(_) | Entity::Unknown(_)), "entity {i} type {} not typed", e.entity_type);
        if let Entity::Mesh(m) = &typed {
            m.validate().unwrap_or_else(|err| panic!("entity {i}: {err}"));
            assert!(m.tail.is_empty());
        }
        let back = typed.to_raw(raw.version).unwrap();
        assert!(back == *e, "entity {i} (type {}) parse->write differs", e.entity_type);
        *counts.entry(e.entity_type).or_insert(0) += 1;
    }
    eprintln!("entity types: {counts:?}");
    assert_eq!(counts.get(&1), Some(&3004));
    assert_eq!(counts.get(&2), Some(&1125));
    assert_eq!(counts.get(&3), Some(&4));
    assert_eq!(counts.get(&6), Some(&150));
}

#[test]
fn mapus_typed_file_roundtrip_and_reseed() {
    let Some(orig) = mapus() else { return };
    let t = Instant::now();
    let file = ShapesFile::from_bytes(&orig).unwrap();
    eprintln!("typed load: {:?} ({} meshes)", t.elapsed(), file.meshes().count());
    let t = Instant::now();
    let bytes = file.to_bytes().unwrap();
    eprintln!("typed save: {:?}", t.elapsed());
    assert!(bytes == orig, "typed roundtrip differs");

    // lookup by shapeId
    let idx = file.id_index();
    let first = file.meshes().next().unwrap();
    assert_eq!(file.mesh(first.id).unwrap().name, first.name);
    assert_eq!(file.entities[idx[&first.id]].id(), Some(first.id));

    // other seeds (incl. plaintext) reload to the same content
    for seed in [0u8, 1, 99] {
        let mut f2 = file.clone();
        f2.seed = seed;
        let b2 = f2.to_bytes().unwrap();
        assert_eq!(b2[2], seed);
        let back = ShapesFile::from_bytes(&b2).unwrap();
        assert!(back.entities == file.entities, "seed {seed} reload differs");
    }
}
