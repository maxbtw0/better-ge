//! Texturen der Referenzmap (mapUS) aus dem Basegame: Pfadauflösung und DDS-Parsing.
//! Wird übersprungen, wenn mapUS.i3d oder das Basegame fehlen. Basegame wird nur gelesen.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::PathBuf;

use assets::dds::{parse_header, DdsPixels};
use assets::{load_texture, resolve_texture_path, LoadOptions, TexFormat};
use scene::{MapDocument, OpenOptions};

fn map_us() -> Option<MapDocument> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
    if !p.exists() {
        eprintln!("SKIP: mapUS.i3d fehlt");
        return None;
    }
    let m = MapDocument::open_with(&p, OpenOptions { load_shapes: false, ..Default::default() }).expect("mapUS");
    let probe = m.resolve_path("$data/maps/mapUS/textures/props/sunflowerPaintedSilo_diffuse.png");
    if resolve_texture_path(&probe).is_none() {
        eprintln!("SKIP: Basegame fehlt ({})", probe.display());
        return None;
    }
    Some(m)
}

#[test]
fn map_us_material_textures_resolve_and_parse() {
    let Some(map) = map_us() else { return };
    // alle Dateien, die als Texture/Normalmap/Glossmap/Emissivemap eines Materials benutzt werden
    let mut used = BTreeSet::new();
    for m in map.materials() {
        for t in &m.textures {
            if matches!(t.slot.as_str(), "Texture" | "Normalmap" | "Glossmap" | "Emissivemap") {
                used.insert(t.file_id);
            }
        }
    }
    let mut formats: BTreeMap<String, usize> = BTreeMap::new();
    let mut missing = Vec::new();
    let mut via_dds = 0;
    for fid in &used {
        let f = map.file(*fid).expect("fileId");
        let Some(p) = resolve_texture_path(&f.path) else {
            missing.push(f.filename.clone());
            continue;
        };
        if p != f.path {
            via_dds += 1;
        }
        let mut head = vec![0u8; 148];
        std::fs::File::open(&p).unwrap().read_exact(&mut head).unwrap();
        let info = parse_header(&head).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        assert!(info.mip_count >= 1 && !info.is_cube, "{}", p.display());
        *formats.entry(format!("{:?}", info.pixels)).or_default() += 1;
    }
    eprintln!("{} Texturdateien, {via_dds} über .png→.dds, Formate {formats:?}, fehlend {missing:?}", used.len());
    assert!(used.len() > 1000);
    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(via_dds, used.len(), "mapUS referenziert nur .png, auf der Platte liegen .dds");
    assert!(formats.contains_key(&format!("{:?}", DdsPixels::Block(TexFormat::Bc1))));
    assert!(formats.contains_key(&format!("{:?}", DdsPixels::Block(TexFormat::Bc7))));
}

#[test]
fn sunflower_silo_textures_load_with_mips() {
    let Some(map) = map_us() else { return };
    for (name, fmt) in [("diffuse", TexFormat::Bc1), ("normal", TexFormat::Bc1), ("specular", TexFormat::Bc1)] {
        let p = map.resolve_path(&format!("$data/maps/mapUS/textures/props/sunflowerPaintedSilo_{name}.png"));
        let p = resolve_texture_path(&p).unwrap();
        let full = load_texture(&p, &LoadOptions { max_size: 1 << 16 }).unwrap();
        let small = load_texture(&p, &LoadOptions { max_size: 256 }).unwrap();
        eprintln!("{name}: {}x{} {:?}, {} Mips, {} KiB", full.width, full.height, full.format, full.mips.len(), full.byte_size() / 1024);
        assert_eq!(full.format, fmt, "{name}");
        assert!(full.mips.len() > 1);
        assert!(small.width <= 256 && small.height <= 256);
        assert_eq!(small.mips[0], full.mips[full.mips.len() - small.mips.len()], "gleiche Stufe");
        // CPU-Dekompression liefert RGBA8 derselben Größe
        let d = small.decode_level(0).unwrap();
        assert_eq!(d.len(), (small.width * small.height * 4) as usize);
    }
}
