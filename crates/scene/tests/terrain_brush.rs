//! Terrain-Pinsel auf einer synthetischen Mini-Map (64 m Terrain, Heightmap 65², Weights 64², Planes 256²).

use std::path::{Path, PathBuf};

use scene::brush::{Brush, BrushShape, Dab, Erosion, HeightOp, PaintFilter, PaintOp, PlanePaint, ReplaceLimit};
use scene::glam::Vec2;
use scene::{MapDocument, OpenOptions, PathConfig};
use terrain::{Gdm, GdmHeader, Grid, Grle};

const I3D: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="data/dem.png"/>
    <File fileId="2" filename="data/infoLayer_farmlands.png"/>
    <File fileId="5" filename="data/densityMap_stones.png"/>
    <File fileId="10" filename="data/grass_weight.png"/>
    <File fileId="11" filename="data/sand01_weight.png"/>
    <File fileId="12" filename="data/sand02_weight.png"/>
  </Files>
  <Scene>
    <TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1">
      <Layers>
        <Layer name="grass" weightMapId="10"/>
        <Layer name="sand01" weightMapId="11"/>
        <Layer name="sand02" weightMapId="12"/>
        <CombinedLayer name="SAND" layers="sand01;sand02"/>
        <InfoLayer name="farmlands" fileId="2" numChannels="8"/>
        <FoliageSystem cellSize="8">
          <FoliageMultiLayer densityMapId="5" numChannels="3" numTypeIndexChannels="0">
            <FoliageType name="stone"/>
          </FoliageMultiLayer>
        </FoliageSystem>
      </Layers>
    </TerrainTransformGroup>
  </Scene>
</i3D>
"#;

fn make_map(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("t.i3d"), I3D).unwrap();
    // Rampe in x: 0 … 64 m
    let mut dem = Grid::<u16>::new(65, 65);
    for y in 0..65 {
        for x in 0..65 {
            dem.data[y * 65 + x] = (x as f32 / 255.0 * 65535.0) as u16;
        }
    }
    terrain::png_io::save_heightmap(dir.join("data/dem.png"), &Grid::new(65, 65)).unwrap();
    terrain::png_io::save_heightmap(dir.join("data/ramp.png"), &dem).unwrap();
    terrain::png_io::save_weight(dir.join("data/grass_weight.png"), &Grid::filled(64, 64, 255u8)).unwrap();
    terrain::png_io::save_weight(dir.join("data/sand01_weight.png"), &Grid::new(64, 64)).unwrap();
    terrain::png_io::save_weight(dir.join("data/sand02_weight.png"), &Grid::new(64, 64)).unwrap();
    std::fs::write(dir.join("data/infoLayer_farmlands.grle"), Grle::new(256, 256).encode().unwrap()).unwrap();
    std::fs::write(dir.join("data/densityMap_stones.gdm"), Gdm::new(GdmHeader::new_fs25(256, 3, vec![], 0).unwrap()).encode()).unwrap();
    dir.join("t.i3d")
}

fn open(p: &Path) -> MapDocument {
    let mut map = MapDocument::open_with(p, OpenOptions { paths: PathConfig::with_data_dir("C:/nonexistent/data"), load_shapes: false }).unwrap();
    map.load_heightmap().unwrap();
    let dir = p.parent().unwrap().join("data");
    let maps: Vec<Option<Grid<u8>>> = ["grass", "sand01", "sand02"].iter().map(|n| terrain::png_io::load_weight(dir.join(format!("{n}_weight.png"))).ok()).collect();
    map.attach_terrain_weights(terrain::weights::pack_weights(&maps).unwrap());
    map
}

fn dab(x: f32, z: f32, radius: f32, opacity: f32, seed: u32) -> Dab {
    Dab { brush: Brush { center: Vec2::new(x, z), radius, hardness: 0.5, opacity, shape: BrushShape::Round }, dt: 0.1, seed, noise: None }
}

fn heights(map: &MapDocument) -> Vec<u16> {
    map.heightmap().unwrap().data.clone()
}

#[test]
fn raster_strokes_keep_scene_caches_and_limit_history() {
    let mut map = open(&make_map("bettereditor_brush_limits"));
    let rev = map.scene_revision();
    map.set_undo_steps(2);
    for i in 1..=4 {
        map.begin_stroke("height");
        map.edit_heights("x", [0, 0, 1, 1], |g, _| g.data[0] = i).unwrap();
        map.end_stroke();
    }
    map.take_changes();
    assert!(map.undo());
    assert_eq!(map.take_changes().heights_changed, [[0, 0, 1, 1]]);
    assert!(map.undo() && !map.undo());
    assert_eq!(map.heightmap().unwrap().data[0], 2);
    map.set_undo_steps(1);
    assert!(map.redo() && !map.redo());
    assert_eq!(map.heightmap().unwrap().data[0], 3);
    assert_eq!(map.scene_revision(), rev);
}

#[test]
fn a_raise_stroke_is_one_undo_step_and_undo_restores_exactly() {
    let p = make_map("bettereditor_brush_raise");
    let mut map = open(&p);
    let before = heights(&map);
    map.begin_stroke("Terrain formen");
    for i in 0..10 {
        map.brush_heights(&dab(i as f32 * 0.5, 0.0, 6.0, 0.5, i), &HeightOp::Raise).unwrap();
    }
    assert!(map.in_stroke());
    map.end_stroke();
    let after = heights(&map);
    let c = map.terrain_height_at(2.0, 0.0).unwrap();
    assert!(c > 1.0, "Mitte angehoben: {c}");
    assert_eq!(map.terrain_height_at(25.0, 25.0), Some(0.0), "außerhalb unverändert");
    assert!(!map.take_changes().heights_changed.is_empty());
    assert_eq!(map.undo_label(), Some("Terrain formen"));
    assert!(map.is_modified() && map.dirty_rasters());
    assert!(map.undo());
    assert_eq!(heights(&map), before, "ein Undo stellt den ganzen Strich wieder her");
    assert!(!map.can_undo());
    assert!(map.redo());
    assert_eq!(heights(&map), after);
}

#[test]
fn cancelling_a_transaction_drops_the_stroke() {
    let p = make_map("bettereditor_brush_cancel");
    let mut map = open(&p);
    let before = heights(&map);
    map.begin_stroke("Terrain formen");
    map.brush_heights(&dab(0.0, 0.0, 5.0, 1.0, 1), &HeightOp::Raise).unwrap();
    map.brush_plane(&dab(0.0, 0.0, 5.0, 1.0, 1), &PlanePaint { file_id: 5, first: 0, num: 3, value: 2, remove_where: None }, PaintOp::Add, &PaintFilter::default()).unwrap();
    assert_ne!(heights(&map), before);
    map.cancel_transaction();
    assert_eq!(heights(&map), before);
    assert_eq!(map.plane_value_at(5, 0.0, 0.0).unwrap(), Some(0));
    assert!(!map.can_undo());
}

#[test]
fn smooth_flattens_and_replace_respects_its_limit() {
    let p = make_map("bettereditor_brush_smooth");
    let mut map = open(&p);
    map.begin_stroke("Spitze");
    map.brush_heights(&Dab { brush: Brush { center: Vec2::ZERO, radius: 1.0, hardness: 1.0, opacity: 1.0, shape: BrushShape::Square }, dt: 1.0, seed: 0, noise: None }, &HeightOp::Replace { height: 20.0, limit: ReplaceLimit::None }).unwrap();
    map.end_stroke();
    let spike = map.terrain_height_at(0.0, 0.0).unwrap();
    assert!((spike - 20.0).abs() < 0.01, "{spike}");
    for i in 0..20 {
        map.brush_heights(&dab(0.0, 0.0, 10.0, 1.0, i), &HeightOp::Smooth).unwrap();
    }
    let smooth = map.terrain_height_at(0.0, 0.0).unwrap();
    assert!(smooth < 10.0 && smooth > 0.0, "{smooth}");
    // Nur absenken: Ziel 30 m liegt über allem → nichts passiert
    let before = heights(&map);
    map.brush_heights(&dab(0.0, 0.0, 10.0, 1.0, 1), &HeightOp::Replace { height: 30.0, limit: ReplaceLimit::OnlyLower }).unwrap();
    assert_eq!(heights(&map), before);
    map.brush_heights(&dab(0.0, 0.0, 10.0, 1.0, 1), &HeightOp::Replace { height: 30.0, limit: ReplaceLimit::OnlyRaise }).unwrap();
    assert!(map.terrain_height_at(0.0, 0.0).unwrap() > 29.0);
}

#[test]
fn erosion_stays_inside_the_brush() {
    let p = make_map("bettereditor_brush_erode");
    let mut map = open(&p);
    map.attach_heightmap(terrain::png_io::load_heightmap(p.parent().unwrap().join("data/ramp.png")).unwrap());
    let before = heights(&map);
    for i in 0..30 {
        map.brush_heights(&Dab { dt: 1.0, ..dab(0.0, 0.0, 10.0, 1.0, i) }, &HeightOp::Erode(Erosion::default())).unwrap();
    }
    let after = heights(&map);
    let changed: Vec<usize> = (0..after.len()).filter(|&i| after[i] != before[i]).collect();
    assert!(!changed.is_empty(), "Erosion verändert den Hang");
    for i in changed {
        let (x, z) = ((i % 65) as f32 - 32.0, (i / 65) as f32 - 32.0);
        assert!(x.hypot(z) <= 12.5, "Änderung außerhalb des Pinsels bei ({x}, {z})");
    }
}

#[test]
fn texture_paint_remove_filter_and_save() {
    let p = make_map("bettereditor_brush_texture");
    let mut map = open(&p);
    assert_eq!(map.texture_layer_at(0.0, 0.0), Some(0));
    // CombinedLayer SAND = sand01 + sand02 (Layer 1, 2)
    map.begin_stroke("Textur");
    map.brush_texture(&dab(0.0, 0.0, 8.0, 1.0, 1), &[1, 2], PaintOp::Add, &PaintFilter::default()).unwrap();
    map.end_stroke();
    let painted: Vec<Option<usize>> = (-4..4).flat_map(|z| (-4..4).map(move |x| (x, z))).map(|(x, z)| map.texture_layer_at(x as f32 + 0.5, z as f32 + 0.5)).collect();
    assert!(painted.iter().all(|l| matches!(l, Some(1) | Some(2))), "{painted:?}");
    assert_eq!(map.texture_layer_at(20.0, 20.0), Some(0));
    // Nur auf Sand: Gras ringsum bleibt, Sand wird zu Gras
    let only_sand = PaintFilter { on_layers: Some(vec![1, 2]), ..Default::default() };
    map.brush_texture(&dab(0.0, 0.0, 16.0, 1.0, 2), &[0], PaintOp::Add, &only_sand).unwrap();
    assert_eq!(map.texture_layer_at(0.5, 0.5), Some(0));
    assert!(map.undo());
    assert!(matches!(map.texture_layer_at(0.5, 0.5), Some(1) | Some(2)));
    // Entfernen → Standard-Layer
    map.brush_texture(&dab(0.0, 0.0, 3.0, 1.0, 3), &[1, 2], PaintOp::Remove, &PaintFilter::default()).unwrap();
    assert_eq!(map.texture_layer_at(0.5, 0.5), None);
    assert!(map.undo());
    // Speichern in eine Kopie: alle drei Weight-Maps betroffen (Gras verloren, Sand gewonnen)
    map.brush_heights(&dab(0.0, 0.0, 4.0, 1.0, 1), &HeightOp::Raise).unwrap();
    let dir2 = std::env::temp_dir().join("bettereditor_brush_texture_saved");
    let _ = std::fs::remove_dir_all(&dir2);
    let rep = map.save(dir2.join("t.i3d")).unwrap();
    let names: Vec<String> = rep.rasters.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert!(names.contains(&"dem.png".to_string()) && names.contains(&"grass_weight.png".to_string()), "{names:?}");
    assert!(!map.dirty_rasters() && !map.is_modified());
    let grass = terrain::png_io::load_weight(dir2.join("data/grass_weight.png")).unwrap();
    let s1 = terrain::png_io::load_weight(dir2.join("data/sand01_weight.png")).unwrap();
    let s2 = terrain::png_io::load_weight(dir2.join("data/sand02_weight.png")).unwrap();
    let i = 32 * 64 + 32;
    assert_eq!((grass.data[i], s1.data[i] as u32 + s2.data[i] as u32), (0, 255));
    assert_eq!(grass.data[0], 255, "unberührte Texel aus dem Original");
    let both = (0..64 * 64).filter(|&i| s1.data[i] > 0).count() > 0 && (0..64 * 64).filter(|&i| s2.data[i] > 0).count() > 0;
    assert!(both, "beide Varianten kommen vor");
    let dem = terrain::png_io::load_heightmap(dir2.join("data/dem.png")).unwrap();
    assert_eq!(&dem.data, &map.heightmap().unwrap().data);
}

#[test]
fn info_and_foliage_planes_with_remove_condition() {
    let p = make_map("bettereditor_brush_planes");
    let mut map = open(&p);
    let farm = |v| PlanePaint { file_id: 2, first: 0, num: 8, value: v, remove_where: Some(scene::brush::BitsMatch { first: 0, num: 8, value: v }) };
    map.begin_stroke("Info");
    map.brush_plane(&dab(-5.0, 0.0, 4.0, 1.0, 1), &farm(3), PaintOp::Add, &PaintFilter::default()).unwrap();
    map.brush_plane(&dab(5.0, 0.0, 4.0, 1.0, 1), &farm(4), PaintOp::Add, &PaintFilter::default()).unwrap();
    map.end_stroke();
    assert_eq!(map.plane_value_at(2, -5.0, 0.0).unwrap(), Some(3));
    assert_eq!(map.plane_value_at(2, 5.0, 0.0).unwrap(), Some(4));
    // Entfernen von 3 lässt 4 stehen
    map.brush_plane(&dab(0.0, 0.0, 20.0, 1.0, 2), &farm(3), PaintOp::Remove, &PaintFilter::default()).unwrap();
    assert_eq!(map.plane_value_at(2, -5.0, 0.0).unwrap(), Some(0));
    assert_eq!(map.plane_value_at(2, 5.0, 0.0).unwrap(), Some(4));
    assert!(map.undo() && map.undo());
    assert_eq!(map.plane_value_at(2, 5.0, 0.0).unwrap(), Some(0), "Strich = ein Schritt");
    // Halbe Deckkraft dithert: ein Teil der Texel bekommt Steine
    map.brush_plane(&Dab { dt: 0.016, ..dab(0.0, 0.0, 8.0, 0.5, 9) }, &PlanePaint { file_id: 5, first: 0, num: 3, value: 2, remove_where: None }, PaintOp::Add, &PaintFilter::default()).unwrap();
    let img = map.plane(5).unwrap();
    let set = (120..136).flat_map(|y| (120..136).map(move |x| (x, y))).filter(|&(x, y)| img.get(x, y) == 2).count();
    assert!(set > 0 && set < 256, "gedithert: {set} von 256");
}

/// mapUS: Kosten je Abdruck (Höhe, Glätten, Textur, Foliage) und eines Undo. Nur mit Referenzmap, `-- --ignored`.
#[test]
#[ignore]
fn map_us_brush_timings() {
    use scene::brush::{Brush, BrushShape, Dab, HeightOp, PaintFilter, PaintOp, PlanePaint};
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
    if !p.exists() {
        return;
    }
    let mut map = scene::MapDocument::open_with(&p, scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
    let t = std::time::Instant::now();
    map.load_heightmap().unwrap();
    let layers = map.terrain_layers().unwrap();
    let maps: Vec<Option<terrain::Grid<u8>>> = layers.layers.iter().map(|l| l.weight.as_ref().and_then(|w| terrain::png_io::load_weight(w).ok())).collect();
    map.attach_terrain_weights(terrain::weights::pack_weights(&maps).unwrap());
    eprintln!("Laden {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    let dab = |i: u32, r: f32| Dab { brush: Brush { center: scene::glam::Vec2::new(100.0 + i as f32, 50.0), radius: r, hardness: 0.5, opacity: 0.5, shape: BrushShape::Round }, dt: 1.0 / 60.0, seed: i, noise: None };
    let time = |name: &str, n: u32, f: &mut dyn FnMut(u32)| {
        let t = std::time::Instant::now();
        for i in 0..n {
            f(i);
        }
        eprintln!("{name}: {:.2} ms/Abdruck", t.elapsed().as_secs_f64() * 1e3 / n as f64);
    };
    map.begin_stroke("perf");
    time("Höhe r=20", 60, &mut |i| {
        map.brush_heights(&dab(i, 20.0), &HeightOp::Raise).unwrap();
    });
    time("Glätten r=20", 60, &mut |i| {
        map.brush_heights(&dab(i, 20.0), &HeightOp::Smooth).unwrap();
    });
    time("Textur r=10", 60, &mut |i| {
        map.brush_texture(&dab(i, 10.0), &[3, 4], PaintOp::Add, &PaintFilter::default()).unwrap();
    });
    let def = map.plane_defs().into_iter().find(|d| d.kind == scene::PlaneKind::Foliage && d.foliage_types.len() > 1).unwrap();
    map.load_plane(def.file_id).unwrap();
    time("Foliage r=10", 60, &mut |i| {
        map.brush_plane(&dab(i, 10.0), &PlanePaint { file_id: def.file_id, first: 0, num: def.num_channels, value: 1 | (3 << def.type_index_channels), remove_where: None }, PaintOp::Add, &PaintFilter::default()).unwrap();
    });
    let t = std::time::Instant::now();
    map.end_stroke();
    eprintln!("Strich abschließen {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let t = std::time::Instant::now();
    assert!(map.undo());
    eprintln!("Undo {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let c = map.take_changes();
    eprintln!("Rechtecke nach Undo: Höhen {}, Weights {}, Planes {}", c.heights_changed.len(), c.weights_changed.len(), c.planes_changed.len());
}

/// Review: Rechtecke außerhalb des Rasters liefern 0 statt (im Debug-Build) eines Überlaufs.
#[test]
fn rects_outside_the_raster_are_empty() {
    let p = make_map("bettereditor_brush_outside");
    let mut map = open(&p);
    assert_eq!(map.edit_heights("x", [100, 0, 1, 1], |_, _| unreachable!()).unwrap(), 0);
    assert_eq!(map.brush_heights(&dab(500.0, 500.0, 5.0, 1.0, 1), &HeightOp::Raise).unwrap(), 0);
    assert_eq!(map.brush_texture(&dab(-500.0, 0.0, 5.0, 1.0, 1), &[1], PaintOp::Add, &PaintFilter::default()).unwrap(), 0);
}

/// Review: Texel mit mehr als vier Layern zwischen zwei Abdrücken bleiben beim Speichern exakt (das Top-4-Packen
/// verliert das fünfte Gewicht, es darf aber nicht in die Datei zurückgeschrieben werden).
#[test]
fn saving_keeps_untouched_fifth_weights() {
    let dir = std::env::temp_dir().join("bettereditor_brush_fifth");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    let names = ["l0", "l1", "l2", "l3", "l4"];
    let files: String = names.iter().enumerate().map(|(i, n)| format!(r#"<File fileId="{}" filename="data/{n}_weight.png"/>"#, 10 + i)).collect();
    let layers: String = names.iter().enumerate().map(|(i, n)| format!(r#"<Layer name="{n}" weightMapId="{}"/>"#, 10 + i)).collect();
    let xml = format!(r#"<i3D name="t" version="1.6"><Files><File fileId="1" filename="data/dem.png"/>{files}</Files><Scene>
<TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1"><Layers>{layers}</Layers></TerrainTransformGroup></Scene></i3D>"#);
    std::fs::write(dir.join("t.i3d"), xml).unwrap();
    terrain::png_io::save_heightmap(dir.join("data/dem.png"), &Grid::new(65, 65)).unwrap();
    // Texel (32, 32): fünf Layer, l4 am schwächsten; sonst überall l0
    let t = 32 * 64 + 32;
    for (i, n) in names.iter().enumerate() {
        let mut g = Grid::filled(64, 64, if i == 0 { 255u8 } else { 0 });
        g.data[t] = [60, 55, 50, 50, 40][i];
        terrain::png_io::save_weight(dir.join(format!("data/{n}_weight.png")), &g).unwrap();
    }
    let mut map = MapDocument::open_with(dir.join("t.i3d"), OpenOptions { paths: PathConfig::with_data_dir("C:/nonexistent/data"), load_shapes: false }).unwrap();
    let maps: Vec<Option<Grid<u8>>> = names.iter().map(|n| terrain::png_io::load_weight(dir.join(format!("data/{n}_weight.png"))).ok()).collect();
    map.attach_terrain_weights(terrain::weights::pack_weights(&maps).unwrap());
    // l4 links und rechts von (32, 32) malen → Dirty-Rechteck von l4 überdeckt den Texel
    for x in [-20.0, 20.0] {
        map.brush_texture(&dab(x, 0.5, 3.0, 1.0, 1), &[4], PaintOp::Add, &PaintFilter::default()).unwrap();
    }
    map.save(dir.join("t.i3d")).unwrap();
    let l4 = terrain::png_io::load_weight(dir.join("data/l4_weight.png")).unwrap();
    assert_eq!(l4.data[t], 40, "unberührtes fünftes Gewicht bleibt");
    assert_eq!(l4.data[32 * 64 + 12], 255, "gemalter Texel");
}

/// Ein Skriptlauf mischt Malen und Umbauen der Foliage in einem Undo-Schritt.
#[test]
fn painting_around_a_foliage_rebuild_undoes_and_redoes_exactly() {
    let mut map = open(&make_map("bettereditor_brush_rebuild"));
    let stone = |value| PlanePaint { file_id: 5, first: 0, num: 3, value, remove_where: None };
    let all = |m: &MapDocument| {
        let p = m.plane(5).unwrap();
        (0..p.height()).flat_map(|y| (0..p.width()).map(move |x| (x, y))).map(|(x, y)| p.get(x, y)).collect::<Vec<_>>()
    };
    map.load_plane(5).unwrap();
    let before = all(&map);
    map.with_transaction("Skript", |m| {
        m.brush_plane(&dab(-5.0, 0.0, 4.0, 1.0, 1), &stone(2), PaintOp::Add, &PaintFilter::default())?;
        m.set_foliage_channels(0, 0, 4)?;
        m.brush_plane(&dab(5.0, 0.0, 4.0, 1.0, 1), &stone(3), PaintOp::Add, &PaintFilter::default())
    })
    .unwrap();
    let after = all(&map);
    assert_ne!(before, after);
    assert!(map.undo());
    assert!(all(&map) == before, "Undo");
    assert!(map.redo());
    assert!(all(&map) == after, "Redo");
}

#[test]
fn polygons_fill_textures_and_planes_and_respect_filters() {
    let mut map = open(&make_map("bettereditor_brush_polygon"));
    let square = |a: f32, b: f32| [Vec2::new(a, a), Vec2::new(b, a), Vec2::new(b, b), Vec2::new(a, b)];
    assert_eq!(map.fill_texture(&square(-5.0, 5.0), &[1, 2], PaintOp::Add, &PaintFilter::default()).unwrap(), 100);
    assert!(matches!(map.texture_layer_at(0.0, 0.0), Some(1 | 2)));
    let on_sand = PaintFilter { on_layers: Some(vec![1, 2]), ..Default::default() };
    let farm = PlanePaint { file_id: 2, first: 0, num: 8, value: 7, remove_where: None };
    // 0,25 m je Texel: nur die 10 m × 10 m Sand
    assert_eq!(map.fill_plane(&square(-20.0, 20.0), &farm, PaintOp::Add, &on_sand).unwrap(), 1600);
    assert_eq!(map.plane_value_at(2, 6.0, 0.0).unwrap(), Some(0));
    assert_eq!(map.fill_plane(&square(500.0, 600.0), &farm, PaintOp::Add, &PaintFilter::default()).unwrap(), 0, "außerhalb");
    assert!(map.undo() && map.undo() && !map.undo());
    assert_eq!(map.texture_layer_at(0.0, 0.0), Some(0));
}
