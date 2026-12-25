//! Erzeugt tests/T28_procedural: das mapUS-Terrain ohne Gebäude, Bäume und Bewuchs, mit eigenen Masken und Regeln zum
//! Ausprobieren der prozeduralen Platzierung. Alle beschreibbaren Pfade sind lokal, die Regel `GEN_Roads` des
//! Basegames (schreibt PNGs ins Spiel) ist nicht enthalten.
//! `ge/nav.i3d`: dieselbe Map für den Rückweg über den GE. Protokoll: docs/ge-tests.md (T28).
//! Aufruf (Repo-Root): cargo run --release -p scene --example make_t28
use std::path::Path;

use scene::brush::{Brush, BrushShape};
use scene::glam::Vec2;
use scene::procedural::*;
use scene::{Command, MapDocument};

/// Mitte der Testfläche (Welt x/z).
const C: Vec2 = Vec2::new(-700.0, -650.0);

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let t = to.join(e.file_name());
        if e.file_type()?.is_dir() { copy_dir(&e.path(), &t)? } else { std::fs::copy(e.path(), &t).map(|_| ())? }
    }
    Ok(())
}

/// Schneidet von `start` bis einschließlich `end` heraus.
fn cut(text: &mut String, start: &str, end: &str) {
    if let Some(a) = text.find(start) {
        let b = a + text[a..].find(end).expect("Ende fehlt") + end.len();
        text.replace_range(a..b, "");
    }
}

fn tree(name: &str) -> Source {
    let species = name.split("_stage").next().unwrap();
    Source::Tree { file: format!("$data/maps/trees/{species}/{name}.i3d") }
}

fn foliage(name: &str, state: u32) -> Source {
    Source::Foliage { name: name.into(), state }
}

fn texture(name: &str) -> Source {
    Source::Texture { name: name.into() }
}

fn preset(name: &str, items: &[(Source, f32)]) -> Preset {
    let mut p = Preset { name: name.into(), ..Default::default() };
    for (s, percent) in items {
        let mut i = Item::new(s.clone());
        i.percent = *percent;
        if s.kind() == Kind::Tree {
            (i.scale_min, i.scale_max) = (0.9, 1.1);
        }
        p.items.push(i);
    }
    p
}

const ROWS: &str = r#"# Pflanzt die Bäume der Regel in geraden Reihen statt zufällig verstreut.
import betterGE as ge

rule = ge.getPlacementRule()
points = ge.getPlacementMaskPoints(rule["mask"], 8, jitter=0)
print(ge.placeTreesAt(rule["preset"], points), "Bäume in Reihen")
"#;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let src = Path::new("tests/T3_localTerrain_cultivatedSquare");
    let out = Path::new("tests/T28_procedural");
    if out.exists() {
        std::fs::remove_dir_all(out)?;
    }
    copy_dir(&src.join("data"), &out.join("data"))?;
    let _ = std::fs::remove_dir_all(out.join("data/masks"));
    let game = Path::new(scene::paths::DEFAULT_GAME_DIR).join("data/maps/mapUS/data/densityMap_ground.gdm");
    std::fs::copy(game, out.join("data/densityMap_ground.gdm"))?;

    let bytes = std::fs::read(src.join("mapUS.i3d"))?;
    let mut xml: String = bytes.iter().map(|&b| b as char).collect();
    cut(&mut xml, "      <ProceduralPlacementMasks", "</ProceduralPlacementMasks>\n");
    cut(&mut xml, "  <ProceduralPlacement>", "</ProceduralPlacement>\n");
    // Alle Meshes fallen weg, die Shapes-Datei also auch
    xml = xml.replace(" externalShapesFile=\"mapUS.i3d.shapes\"", "");
    let path = out.join("procedural.i3d");
    std::fs::write(&path, xml.chars().map(|c| c as u8).collect::<Vec<u8>>())?;

    let mut map = MapDocument::open_with(&path, scene::OpenOptions { load_shapes: false, ..Default::default() })?;
    let keep = |t: &str| matches!(t, "TerrainTransformGroup" | "Light" | "Camera");
    let nodes: Vec<_> = map.roots().into_iter().filter(|&n| !keep(map.tag(n)) && map.name(n) != "careerStartPoint").collect();
    println!("{} Gruppen entfernt", nodes.len());
    map.execute(Command::DeleteNodes { nodes })?;
    map.load_heightmap()?;
    let layers = map.terrain_layers().ok_or("keine Terrain-Layer")?;
    let maps: Vec<Option<terrain::Grid<u8>>> = layers.layers.iter().map(|l| l.weight.as_ref().and_then(|w| terrain::png_io::load_weight(w).ok())).collect();
    map.attach_terrain_weights(terrain::weights::pack_weights(&maps)?);
    // Alte Foliage weg, damit nur Platziertes zu sehen ist
    for d in map.plane_defs().into_iter().filter(|d| !d.foliage_types.is_empty()) {
        map.load_plane(d.file_id)?;
        let (w, h) = map.plane(d.file_id).map(|p| (p.width(), p.height())).ok_or("Plane fehlt")?;
        map.edit_plane(d.file_id, "leeren", [0, 0, w, h], |img, _| (0..w * h).for_each(|i| img.set(i % w, i / w, 0)))?;
    }

    let circle = |c: Vec2, r: f32, hardness: f32| Capsule { brush: Brush { center: c, radius: r, hardness, opacity: 1.0, shape: BrushShape::Round }, from: c, to: c };
    let square = |c: Vec2, r: f32| Capsule { brush: Brush { shape: BrushShape::Square, ..circle(c, r, 1.0).brush }, from: c, to: c };
    let paint = |map: &mut MapDocument, id: u32, s: Capsule, bits: u32, value: u32| -> Result<(), scene::SceneError> {
        let (min, max) = s.bounds();
        map.paint_placement_mask(id, &Area { min, max, weight: &|p| s.weight(p) }, bits, value).map(|_| ())
    };
    let wald = map.add_placement_mask("Wald")?;
    let wiese = map.add_placement_mask("Wiese")?;
    let sperre = map.add_placement_mask("Sperrtest")?;
    paint(&mut map, wald, circle(C, 60.0, 0.7), MASK_FULL, MASK_FULL)?;
    paint(&mut map, wiese, circle(C + Vec2::new(130.0, 0.0), 50.0, 0.7), MASK_FULL, MASK_FULL)?;
    // Vier Felder zu 30 m: frei, Textur, Foliage und Bäume gesperrt
    let block = map.ensure_block_mask()?;
    for (i, bit) in [0, LOCK_TEXTURE, LOCK_FOLIAGE, LOCK_TREES].into_iter().enumerate() {
        let c = C + Vec2::new(-60.0 + i as f32 * 40.0, 110.0);
        paint(&mut map, sperre, square(c, 15.0), MASK_FULL, MASK_FULL)?;
        paint(&mut map, block, square(c, 18.0), 7, bit)?;
    }

    let mut wood = preset(
        "Mischwald",
        &[
            (tree("beech_stage05"), 20.0),
            (tree("oak_stage04"), 20.0),
            (tree("pinusSylvestris_stage03"), 25.0),
            (tree("beech_stage02"), 35.0),
            (foliage("forestPlants", 1), 50.0),
            (foliage("forestPlants", 2), 30.0),
            (foliage("decoBushUS", 1), 20.0),
            (texture("FOREST_LEAVES"), 60.0),
            (texture("FOREST_GRASS"), 40.0),
        ],
    );
    wood.density = [100.0, 35.0, 100.0];
    wood.patch = [0.0, 4.0, 6.0];
    let mut meadow = preset("Wiese", &[(foliage("meadow", 3), 70.0), (foliage("decoFoliage", 1), 30.0), (texture("GRASS"), 100.0)]);
    meadow.density = [100.0, 80.0, 100.0];
    let test = preset("Sperrtest", &[(tree("oak_stage02"), 100.0), (foliage("meadow", 3), 100.0), (texture("MUD"), 100.0)]);
    // Namen prüfen, bevor etwas fehlt
    for p in [&wood, &meadow, &test] {
        for i in &p.items {
            if let Source::Texture { name } = &i.source {
                if !layers.combined.iter().any(|c| &c.name == name) {
                    return Err(format!("CombinedLayer {name} fehlt, vorhanden: {:?}", layers.combined.iter().map(|c| &c.name).collect::<Vec<_>>()).into());
                }
            }
        }
    }
    map.set_placement_rule(None, &Rule::new("Wald", wood))?;
    map.set_placement_rule(None, &Rule::new("Wiese", meadow))?;
    map.set_placement_rule(None, &Rule::new("Sperrtest", test))?;
    // Eigenes Python-Skript als Regel: Baumreihen statt zufälliger Verteilung
    let rows = map.add_placement_mask("Python")?;
    paint(&mut map, rows, circle(C + Vec2::new(0.0, -120.0), 40.0, 1.0), MASK_FULL, MASK_FULL)?;
    std::fs::create_dir_all(out.join(SCRIPT_DIR))?;
    std::fs::write(out.join(SCRIPT_DIR).join("baumreihen.py"), ROWS)?;
    let python = Some(format!("{SCRIPT_DIR}/baumreihen.py"));
    map.set_placement_rule(None, &Rule { python, ..Rule::new("Python", preset("Baumreihen", &[(tree("oak_stage03"), 100.0)])) })?;

    let rules = map.placement_rules();
    let o = PlaceOptions::default();
    let mut trees = map.tree_index(&o, &rules.iter().map(|r| &r.preset).collect::<Vec<_>>());
    let s = map.with_stroke("Regeln", |m| m.run_placement_rules(&rules, &o, None, true, &mut trees, None))?;
    println!("{} {:?}", s.text(), s.skipped);
    map.save(&path)?;

    // Rückweg über den GE
    let ge = out.join("ge");
    std::fs::create_dir_all(&ge)?;
    copy_dir(&out.join("data"), &ge.join("data"))?;
    std::fs::copy(&path, ge.join("nav.i3d"))?;
    std::fs::write(ge.join("nav.lua"), "print(\"NAVDONE\")\n")?;
    println!("Testfläche x {} z {} Höhe {:?}", C.x, C.y, map.terrain_height_at(C.x, C.y));
    Ok(())
}
