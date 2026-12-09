//! Foliage-XMLs aus dem Basegame (nur lesen). Wird übersprungen, wenn das Basegame fehlt.
//! Schnell: die mapUS-Typen (alle `<FoliageType>` der Map). Sweep über alle Foliage-XMLs: `-- --ignored`.

use std::path::{Path, PathBuf};

use assets::foliage_xml::{parse_index_path, shape_source_path, FoliageXml};
use scene::{MapDocument, OpenOptions};

fn map_us() -> Option<MapDocument> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
    let map = MapDocument::open_with(&p, OpenOptions { load_shapes: false, ..Default::default() }).ok()?;
    if !map.resolve_path("$data/foliage/wheat/wheat.xml").is_file() {
        eprintln!("SKIP: Basegame fehlt");
        return None;
    }
    Some(map)
}

/// Prüft eine XML: jeder blockShape-Pfad ist lesbar und zeigt auf einen Shape-Knoten der shapeSource-i3d.
/// Rückgabe: (Zustände, Shapes, LODs).
fn check(xml_path: &Path) -> (usize, usize, usize) {
    let x = FoliageXml::load(xml_path).unwrap_or_else(|e| panic!("{}: {e}", xml_path.display()));
    assert!(!x.layers.is_empty(), "{}: keine foliageLayer", xml_path.display());
    let (mut states, mut shapes, mut lods) = (0, 0, 0);
    for l in &x.layers {
        let src = shape_source_path(xml_path, l);
        if !src.is_file() {
            // Basegame: forestPlants/mediumGroundPlants.xml verweist auf eine fehlende i3d (von keiner Map genutzt)
            eprintln!("WARNUNG {}: shapeSource fehlt ({})", xml_path.display(), src.display());
            continue;
        }
        let doc = MapDocument::open_with(&src, OpenOptions { load_shapes: false, ..Default::default() })
            .unwrap_or_else(|e| panic!("{}: {e}", src.display()));
        assert!(l.num_channels >= 1 && l.num_channels <= 8, "{}", xml_path.display());
        assert!(l.states.len() < (1 << l.num_channels), "{}: mehr Zustände als Bits", xml_path.display());
        for s in &l.states {
            states += 1;
            let e = l.effective(s);
            assert!(e.spacing[0] > 0.05 && e.spacing[0] < 5.0, "{} {}: Abstand {:?}", xml_path.display(), s.name, e.spacing);
            for sh in &s.shapes {
                shapes += 1;
                assert!(sh.probability > 0.0);
                for (i, lod) in sh.lods.iter().enumerate() {
                    lods += 1;
                    let path = parse_index_path(&lod.block_shape).unwrap_or_else(|| panic!("{}: {}", xml_path.display(), lod.block_shape));
                    let node = resolve(&doc, &path).unwrap_or_else(|| panic!("{} {}: Pfad {} fehlt", xml_path.display(), s.name, lod.block_shape));
                    assert_eq!(doc.tag(node), "Shape", "{} {}", xml_path.display(), lod.block_shape);
                    let (vd, bo) = l.lod_distance(lod, i);
                    assert!(vd > 0.0 && bo >= 0.0 && bo < vd, "{}", xml_path.display());
                }
            }
        }
    }
    (states, shapes, lods)
}

fn resolve(doc: &MapDocument, path: &[u32]) -> Option<scene::NodeId> {
    let mut n = *doc.roots().get(path[0] as usize)?;
    for &i in &path[1..] {
        n = *doc.children(n).get(i as usize)?;
    }
    Some(n)
}

#[test]
fn map_us_foliage_types_parse_and_resolve() {
    let Some(map) = map_us() else { return };
    let fs = map.foliage_system().expect("FoliageSystem");
    let types: Vec<_> = fs.multi_layers.iter().flat_map(|m| m.types.iter()).collect();
    assert_eq!(types.len(), 33);
    let mut total = (0, 0, 0);
    for t in types {
        let p = t.xml.as_ref().unwrap_or_else(|| panic!("{}: keine Datei", t.name));
        let (s, sh, l) = check(p);
        total = (total.0 + s, total.1 + sh, total.2 + l);
    }
    eprintln!("mapUS: {} Zustände, {} Shapes, {} LODs", total.0, total.1, total.2);
    // Stichproben gegen die Dateien
    let wheat = FoliageXml::load(&map.resolve_path("$data/foliage/wheat/wheat.xml")).unwrap();
    let l = &wheat.layers[0];
    assert_eq!(l.state(8).unwrap().name, "harvestReady", "Zustandswert 8 = 8. foliageState [GE, T4]");
    assert_eq!(l.lod_defaults.iter().map(|d| (d.view_distance, d.blend_out_distance)).collect::<Vec<_>>(), [(18.0, 2.0), (80.0, 2.0)]);
    let sun = FoliageXml::load(&map.resolve_path("$data/foliage/sunflower/sunflower.xml")).unwrap();
    assert_eq!(sun.layers[0].state(7).unwrap().name, "greenBig2", "[GE, T4]");
    let meadow = FoliageXml::load(&map.resolve_path("$data/foliage/meadow/meadowUS/meadowUS.xml")).unwrap();
    assert_eq!(meadow.layers[0].state(4).unwrap().name, "harvestReady");
    assert!((meadow.layers[0].state(4).unwrap().shapes.iter().map(|s| s.probability).sum::<f32>() - 180.8).abs() < 1e-3, "Gras 180 + 8 Blumen à 0,1");
    let potato = FoliageXml::load(&map.resolve_path("$data/foliage/potato/potato.xml")).unwrap();
    assert_eq!(potato.layers.len(), 2, "Hauptlayer + Kraut");
    assert_eq!(potato.layers[0].effective(&potato.layers[0].states[1]).spacing, [0.75, 0.65], "plantSeparation");
}

#[test]
#[ignore]
fn basegame_foliage_sweep() {
    let Some(map) = map_us() else { return };
    let root = map.resolve_path("$data/foliage");
    let mut files = Vec::new();
    let mut stack = vec![root];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "xml") && std::fs::read(&p).is_ok_and(|b| String::from_utf8_lossy(&b).contains("<foliageLayer")) {
                files.push(p);
            }
        }
    }
    files.sort();
    let mut total = (0, 0, 0);
    for f in &files {
        let (s, sh, l) = check(f);
        total = (total.0 + s, total.1 + sh, total.2 + l);
    }
    eprintln!("{} Foliage-XMLs: {} Zustände, {} Shapes, {} LODs", files.len(), total.0, total.1, total.2);
    assert!(files.len() >= 40);
}
