//! Prozedurale Platzierung auf einer synthetischen Mini-Map (128 m Terrain, Weights und Foliage 256²).

use std::path::PathBuf;

use scene::glam::Vec2;
use scene::procedural::*;
use scene::{MapDocument, OpenOptions, PathConfig, PlaneImage};
use terrain::{Gdm, GdmHeader, Grid};

const I3D: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="data/dem.png"/>
    <File fileId="5" filename="data/densityMap_fruits.png"/>
    <File fileId="6" filename="data/densityMap_ground.png"/>
    <File fileId="10" filename="data/grass_weight.png"/>
    <File fileId="11" filename="data/sand01_weight.png"/>
    <File fileId="12" filename="data/sand02_weight.png"/>
    <File fileId="13" filename="data/mud_weight.png"/>
  </Files>
  <Scene>
    <TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1">
      <Layers>
        <Layer name="grass" weightMapId="10"/>
        <Layer name="sand01" weightMapId="11"/>
        <Layer name="sand02" weightMapId="12"/>
        <Layer name="mud" weightMapId="13"/>
        <CombinedLayer name="SAND" layers="sand01;sand02"/>
        <DetailLayer name="terrainDetail" densityMapId="6" numDensityMapChannels="4" combinedValuesChannels="0 4 0" channelOverlayTypes="groundDetail"/>
        <FoliageSystem cellSize="8">
          <FoliageMultiLayer densityMapId="5" numChannels="8" numTypeIndexChannels="4">
            <FoliageType name="deco"/>
            <FoliageType name="bush"/>
            <FoliageType name="wheat"/>
          </FoliageMultiLayer>
        </FoliageSystem>
      </Layers>
    </TerrainTransformGroup>
  </Scene>
  <UserAttributes/>
</i3D>
"#;

const TREE: &str = r#"<i3D name="x" version="1.6"><Scene><TransformGroup name="x" nodeId="1"/></Scene></i3D>"#;

fn make_map(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bettereditor_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::create_dir_all(dir.join("trees")).unwrap();
    std::fs::write(dir.join("t.i3d"), I3D).unwrap();
    terrain::png_io::save_heightmap(dir.join("data/dem.png"), &Grid::filled(129, 129, 2570u16)).unwrap();
    for (n, v) in [("grass", 255u8), ("sand01", 0), ("sand02", 0), ("mud", 0)] {
        terrain::png_io::save_weight(dir.join(format!("data/{n}_weight.png")), &Grid::filled(256, 256, v)).unwrap();
    }
    for (n, ch) in [("fruits", 8), ("ground", 4)] {
        std::fs::write(dir.join(format!("data/densityMap_{n}.gdm")), Gdm::new(GdmHeader::new_fs25(256, ch, vec![], 0).unwrap()).encode()).unwrap();
    }
    for n in ["small_stage01", "big_stage04"] {
        std::fs::write(dir.join(format!("trees/{n}.i3d")), TREE).unwrap();
    }
    dir.join("t.i3d")
}

fn open(p: &std::path::Path) -> MapDocument {
    let mut map = MapDocument::open_with(p, OpenOptions { paths: PathConfig::with_data_dir("C:/nonexistent/data"), load_shapes: false }).unwrap();
    map.load_heightmap().unwrap();
    let maps: Vec<Option<Grid<u8>>> =
        ["grass", "sand01", "sand02", "mud"].iter().map(|n| terrain::png_io::load_weight(p.parent().unwrap().join(format!("data/{n}_weight.png"))).ok()).collect();
    map.attach_terrain_weights(terrain::weights::pack_weights(&maps).unwrap());
    map
}

fn tex(name: &str) -> Source {
    Source::Texture { name: name.into() }
}
fn fol(name: &str, state: u32) -> Source {
    Source::Foliage { name: name.into(), state }
}
fn tree(name: &str) -> Source {
    Source::Tree { file: format!("trees/{name}.i3d") }
}

/// SAND 30 %, mud 70 % · deco(2) 75 %, bush(1) 25 % · small 60 %, big 40 %
fn preset() -> Preset {
    let mut p = Preset { name: "Wald".into(), ..Default::default() };
    for s in [tex("SAND"), tex("mud"), fol("deco", 2), fol("bush", 1), tree("small_stage01"), tree("big_stage04")] {
        assert!(p.add(s));
    }
    p.set_percent(0, 30.0);
    p.set_percent(2, 75.0);
    p.set_percent(4, 60.0);
    p
}

fn circle(center: Vec2, r: f32) -> impl Fn(Vec2) -> f32 + Sync {
    move |p| (p.distance(center) < r) as u8 as f32
}

fn place(map: &mut MapDocument, p: &Preset, center: Vec2, r: f32, o: &PlaceOptions) -> PlaceStats {
    let mut trees = map.tree_index(o, &[p]);
    let w = circle(center, r);
    map.with_stroke("Paint", |m| m.place_preset(p, &Area { min: center - r, max: center + r, weight: &w }, o, &mut trees)).unwrap()
}

fn foliage(map: &MapDocument) -> Vec<u32> {
    let img = map.plane(5).unwrap();
    (0..256 * 256).map(|i| img.get(i % 256, i / 256)).collect()
}

fn layer_counts(map: &MapDocument) -> [usize; 4] {
    let mut n = [0; 4];
    for (i, w) in map.terrain_weights().unwrap().indices.iter().zip(&map.terrain_weights().unwrap().weights) {
        if w[0] > 0 && (i[0] as usize) < 4 {
            n[i[0] as usize] += 1;
        }
    }
    n
}

fn tree_positions(map: &MapDocument) -> Vec<(String, Vec2, f32)> {
    let Some(g) = map.find_by_name(TARGET_GROUP) else { return Vec::new() };
    let at = |n| map.world_matrix(n).unwrap().w_axis;
    map.children(g).into_iter().map(|n| (map.name(n), Vec2::new(at(n).x, at(n).z), at(n).y)).collect()
}

fn near(a: f32, b: f32, tol: f32, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: {a:.3} statt {b:.3}");
}

#[test]
fn free_painting_matches_the_percentages_and_is_one_undo_step() {
    let mut map = open(&make_map("pp_free"));
    let p = preset();
    let before = (layer_counts(&map), map.nodes().len());
    let s = place(&mut map, &p, Vec2::ZERO, 55.0, &PlaceOptions::default());
    assert!(s.skipped.is_empty(), "{:?}", s.skipped);
    let n = layer_counts(&map);
    let sand = (n[1] + n[2]) as f32;
    near(sand / (sand + n[3] as f32), 0.3, 0.05, "Anteil SAND");
    assert!(n[1] > 100 && n[2] > 100, "beide Varianten: {n:?}");
    let f = foliage(&map);
    let (deco, bush) = (f.iter().filter(|&&v| v == 1 | (2 << 4)).count() as f32, f.iter().filter(|&&v| v == 2 | (1 << 4)).count() as f32);
    near(deco / (deco + bush), 0.75, 0.02, "Anteil deco");
    near((deco + bush) * 0.25, std::f32::consts::PI * 55.0 * 55.0, 60.0, "Fläche voll belegt (m²)");
    let t = tree_positions(&map);
    assert_eq!(t.len(), s.trees);
    let small = t.iter().filter(|t| t.0 == "small_stage01").count() as f32 / t.len() as f32;
    near(small, 0.6, 0.12, "Anteil kleine Bäume");
    let spacing = |n: &str| if n.starts_with("small") { 2.0 } else { 8.0 };
    for (i, a) in t.iter().enumerate() {
        assert!(a.1.length() < 55.0 && (a.2 - 10.0).abs() < 0.01, "auf dem Terrain im Pinsel: {a:?}");
        for b in &t[i + 1..] {
            assert!(a.1.distance(b.1) >= (spacing(&a.0) + spacing(&b.0)) * 0.5 - 0.01, "zu nah: {a:?} {b:?}");
        }
    }
    assert_eq!(map.undo_label(), Some("Paint"));
    assert!(map.undo());
    assert_eq!((layer_counts(&map), map.nodes().len()), before);
    assert!(foliage(&map).iter().all(|&v| v == 0));
    assert!(!map.can_undo(), "ein einziger Schritt");
}

#[test]
fn a_moving_brush_keeps_the_tree_shares_and_distances() {
    let mut map = open(&make_map("pp_stroke"));
    let p = preset();
    let o = PlaceOptions::default();
    let mut trees = map.tree_index(&o, &[&p]);
    map.begin_stroke("Paint");
    for k in 0..200 {
        // Bahnen mit 20 m Breite, 2 m je Abdruck
        let c = Vec2::new(-50.0 + (k % 50) as f32 * 2.0, -40.0 + (k / 50) as f32 * 20.0);
        let w = circle(c, 12.0);
        map.place_preset(&p, &Area { min: c - 12.0, max: c + 12.0, weight: &w }, &o, &mut trees).unwrap();
    }
    map.end_stroke();
    let t = tree_positions(&map);
    let small = t.iter().filter(|t| t.0 == "small_stage01").count() as f32 / t.len() as f32;
    near(small, 0.6, 0.12, "Anteil kleine Bäume");
    assert!(t.len() as f32 > 0.7 * 100.0 * 80.0 / 40.0, "dicht genug: {}", t.len());
    assert_eq!(map.undo_label(), Some("Paint"));
}

#[test]
fn painting_over_the_same_place_changes_nothing() {
    let mut map = open(&make_map("pp_again"));
    let mut p = preset();
    p.density = [60.0, 40.0, 50.0];
    p.patch = [0.0, 8.0, 5.0];
    let o = PlaceOptions::default();
    place(&mut map, &p, Vec2::new(5.0, 5.0), 30.0, &o);
    let state = (layer_counts(&map), foliage(&map), tree_positions(&map).len());
    near(state.1.iter().filter(|&&v| v > 0).count() as f32 * 0.25 / (std::f32::consts::PI * 900.0), 0.4, 0.02, "Dichte 40 %");
    let again = place(&mut map, &p, Vec2::new(5.0, 5.0), 30.0, &o);
    assert_eq!((again.trees, again.foliage, again.textures), (0, 0, 0));
    assert_eq!((layer_counts(&map), foliage(&map), tree_positions(&map).len()), state);
}

#[test]
fn fields_block_mask_and_locks_are_left_alone() {
    let mut map = open(&make_map("pp_locks"));
    let p = preset();
    // Feld links (x < 0), Blockmaske „Bäume“ oben (z < 0)
    map.edit_plane(6, "Field", [0, 0, 128, 256], |img, [x0, y0, w, h]| (0..w * h).for_each(|i| img.set(x0 + i % w, y0 + i / w, 3))).unwrap();
    let block = map.ensure_block_mask().unwrap();
    map.edit_plane(block, "Sperre", [0, 0, 128, 64], |img, [x0, y0, w, h]| (0..w * h).for_each(|i| img.set(x0 + i % w, y0 + i / w, LOCK_TREES))).unwrap();
    let o = PlaceOptions { locks: LOCK_TEXTURE, ..Default::default() };
    let s = place(&mut map, &p, Vec2::ZERO, 50.0, &o);
    assert_eq!(s.textures, 0, "Texturen gesperrt");
    let f = foliage(&map);
    assert!((0..f.len()).all(|i| i % 256 >= 128 || f[i] == 0), "Feld ausgespart");
    assert!((0..f.len()).any(|i| i / 256 < 100 && f[i] > 0), "die Blockmaske sperrt hier nur Bäume");
    let t = tree_positions(&map);
    assert!(t.len() > 20 && t.iter().all(|t| t.1.x > -1.0 && t.1.y >= -0.01), "{:?}", t.iter().find(|t| t.1.y < 0.0));
}

#[test]
fn removing_takes_the_placed_trees_and_foliage_but_no_crops() {
    let mut map = open(&make_map("pp_clear"));
    map.edit_plane(5, "Weizen", [0, 0, 128, 256], |img, [x0, y0, w, h]| (0..w * h).for_each(|i| img.set(x0 + i % w, y0 + i / w, 3 | (4 << 4)))).unwrap();
    let p = preset();
    let o = PlaceOptions { replace_foliage: false, ..Default::default() };
    let mut half = p.clone();
    half.density[Kind::Foliage as usize] = 50.0;
    place(&mut map, &half, Vec2::ZERO, 40.0, &o);
    assert!(!tree_positions(&map).is_empty());
    let mut trees = map.tree_index(&o, &[&p]);
    let w = circle(Vec2::ZERO, 45.0);
    let s = map.with_stroke("Remove", |m| m.clear_placed(&[&p], &Area { min: Vec2::splat(-45.0), max: Vec2::splat(45.0), weight: &w }, &o, &mut trees)).unwrap();
    assert!(tree_positions(&map).is_empty() && s.removed_trees > 10);
    let f = foliage(&map);
    assert!(f.iter().all(|&v| v == 0 || v == 3 | (4 << 4)), "nur Weizen übrig");
    assert!(f.iter().filter(|&&v| v != 0).count() > 10_000);
}

fn paint_mask(map: &mut MapDocument, id: u32, rect: [usize; 4], value: u32) {
    map.edit_plane(id, "Paint mask", rect, |img, [x0, y0, w, h]| (0..w * h).for_each(|i| img.set(x0 + i % w, y0 + i / w, value))).unwrap();
}

fn run(map: &mut MapDocument, clear: bool) -> PlaceStats {
    let rules = map.placement_rules();
    let o = PlaceOptions::default();
    let mut trees = map.tree_index(&o, &rules.iter().map(|r| &r.preset).collect::<Vec<_>>());
    map.with_stroke("Rules", |m| m.run_placement_rules(&rules, &o, None, clear, &mut trees, None)).unwrap()
}

#[test]
fn masks_and_rules_survive_saving_in_the_ge_format() {
    let path = make_map("pp_rules");
    let mut map = open(&path);
    let mask = map.add_placement_mask("PG_Forest").unwrap();
    assert!(map.add_placement_mask("pg_forest").is_err(), "Name vergeben");
    assert!(matches!(map.plane(mask), Some(PlaneImage::Gray(g)) if g.width == 128), "1 Texel je Meter");
    paint_mask(&mut map, mask, [64, 0, 64, 128], 255);
    let mut p = preset();
    p.density = [100.0, 80.0, 100.0];
    p.slope = (0.0, 40.0);
    p.seed = 77_123;
    assert_eq!(map.set_placement_rule(None, &Rule::new("PG_Forest", p.clone())).unwrap(), 0);

    let s = run(&mut map, true);
    assert!(s.trees > 10 && s.foliage > 1000 && s.textures > 1000 && s.skipped.is_empty(), "{s:?}");
    assert!(tree_positions(&map).iter().all(|t| t.1.x >= 0.0), "nur in der Maske");
    let xml = map.document().write();
    for want in [
        r#"<Mask name="PG_Forest" fileId=""#,
        r#"<Object type="terrainFoliage" name="deco_2" foliageTypeName="deco" channels="33" ppType="defaultFoliage""#,
        r#"<Object type="reference" name="big_stage04" fileId=""#,
        r#"<Script name="scatterInMask.lua""#,
        r#"objectName="SAND""#,
    ] {
        assert!(xml.contains(want), "fehlt: {want}\n{}", &xml[xml.find("<ProceduralPlacement").unwrap()..]);
    }
    assert!(xml.find("</Scene>") < xml.find("<ProceduralPlacement>") && xml.find("<ProceduralPlacement>") < xml.find("<UserAttributes"), "Platz wie im GE");
    assert!(!xml[xml.find("<ProceduralPlacement>").unwrap()..].contains("nodeId"));
    assert!(xml.contains("<ProceduralPlacementMasks>"), "Datenelement, kein Szenen-Node");

    // Der GE wirft beim Speichern unbekannte Attribute an <Rule> weg, Skript-Argumente behält er (T28).
    for rule in xml.lines().filter(|l| l.contains("<Rule ")) {
        assert!(!rule.contains("betterGE"), "{rule}");
    }
    assert!(xml.contains(r#"<Arg name="betterGEDensity" type="float" value="80""#));

    let other = path.with_file_name("saved.i3d");
    map.save(&other).unwrap();
    let mut again = open(&other);
    again.load_plane(mask).unwrap();
    assert_eq!((again.plane(mask).unwrap().get(63, 5), again.plane(mask).unwrap().get(64, 5)), (0, 255));
    let rules = again.placement_rules();
    assert_eq!(rules.len(), 1, "drei <Rule>, eine Regel");
    let q = &rules[0].preset;
    assert_eq!((q.name.as_str(), q.density, q.patch, q.slope, q.seed, rules[0].mask.as_str()), ("Wald", p.density, p.patch, p.slope, p.seed, "PG_Forest"));
    for i in &p.items {
        let got = q.items.iter().find(|g| g.source == i.source).unwrap_or_else(|| panic!("{:?} fehlt", i.source));
        near(got.percent, i.percent, 0.51, "Prozent");
        near(got.spacing, i.spacing, 0.001, "Abstand");
    }
    let count = tree_positions(&again).len();
    let s = run(&mut again, true);
    assert_eq!((s.trees, s.removed_trees), (count, count), "nochmal ausführen ersetzt statt verdichtet");
}

#[test]
fn rules_can_be_edited_moved_switched_off_and_undone() {
    let mut map = open(&make_map("pp_edit"));
    let mask = map.add_placement_mask("A").unwrap();
    paint_mask(&mut map, mask, [0, 0, 128, 128], 255);
    let one = |n: &str, s: Source| {
        let mut p = Preset { name: n.into(), ..Default::default() };
        p.add(s);
        p
    };
    map.set_placement_rule(None, &Rule::new("A", preset())).unwrap();
    map.set_placement_rule(None, &Rule::new("A", one("Grass", fol("deco", 3)))).unwrap();
    map.set_placement_rule(None, &Rule::new("A", one("Grass", fol("bush", 3)))).unwrap();
    let names = |m: &MapDocument| m.placement_rules().iter().map(|r| r.preset.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&map), ["Wald", "Grass", "Grass 2"], "gleiche Namen bleiben unterscheidbar");
    assert_eq!(map.move_placement_rule(0, false).unwrap(), 1);
    assert_eq!(names(&map), ["Grass", "Wald", "Grass 2"]);
    assert_eq!(map.move_placement_rule(2, true).unwrap(), 1);
    assert_eq!(names(&map), ["Grass", "Grass 2", "Wald"]);
    let mut r = map.placement_rules()[0].clone();
    r.preset.remove(0);
    r.preset.add(tex("mud"));
    assert_eq!(map.set_placement_rule(Some(0), &r).unwrap(), 0);
    assert_eq!(map.placement_rules()[0].preset.items[0].source, tex("mud"), "bleibt an ihrer Stelle");
    map.enable_placement_rule(2, false).unwrap();
    let s = run(&mut map, false);
    assert_eq!(s.trees, 0, "Wald ist aus");
    assert!(foliage(&map).iter().all(|&v| v == 2 | (3 << 4)));
    map.remove_placement_rule(1).unwrap();
    map.remove_placement_mask("A").unwrap();
    assert!(names(&map).is_empty() && map.placement_masks().is_empty());
    while map.undo() {}
    assert_eq!(map.document().write(), I3D.trim_start_matches('\u{feff}'), "alles rückgängig = Original");
}

#[test]
fn shrinking_the_mask_and_running_again_cleans_up_only_with_the_mask() {
    let mut map = open(&make_map("pp_shrink"));
    let mask = map.add_placement_mask("A").unwrap();
    paint_mask(&mut map, mask, [0, 0, 128, 128], 255);
    map.set_placement_rule(None, &Rule::new("A", preset())).unwrap();
    run(&mut map, true);
    let all = tree_positions(&map).len();
    // „Unmasked löschen“: die App räumt die ausradierte Fläche selbst auf
    paint_mask(&mut map, mask, [0, 0, 64, 128], 0);
    let rules = map.placement_rules();
    let o = PlaceOptions::default();
    let mut trees = map.tree_index(&o, &[&rules[0].preset]);
    let left = |p: Vec2| (p.x < 0.0) as u8 as f32;
    map.clear_placed(&[&rules[0].preset], &Area { min: Vec2::splat(-64.0), max: Vec2::splat(64.0), weight: &left }, &o, &mut trees).unwrap();
    let rest = tree_positions(&map);
    assert!(rest.len() < all && rest.iter().all(|t| t.1.x >= 0.0));
}
