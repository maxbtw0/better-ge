//! Erzeugt tests/T13_terrain_brushes aus tests/T3_localTerrain_cultivatedSquare (alle Pfade lokal → Speichern im GE
//! sicher) und malt mit den Terrain-Pinseln (`scene::brush`, dieselben Aufrufe wie im Editor): Hügel, Plateau,
//! Asphaltstreifen (CombinedLayer ASPHALT), Weizenkreis, Farmland-Fleck. Protokoll: docs/ge-tests.md (T13).
//! Aufruf (Repo-Root): cargo run --release -p scene --example make_t13
use std::path::Path;

use scene::brush::{Brush, BrushShape, Dab, HeightOp, PaintFilter, PaintOp, PlanePaint, ReplaceLimit};
use scene::glam::Vec2;
use scene::{MapDocument, PlaneKind};

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let t = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &t)?;
        } else if !e.file_name().to_string_lossy().ends_with(".cache") {
            std::fs::copy(e.path(), &t)?;
        }
    }
    Ok(())
}

/// Mittelpunkt der Testfläche (Welt x/z).
const C: Vec2 = Vec2::new(-700.0, -650.0);

fn dab(c: Vec2, radius: f32, hardness: f32, seed: u32) -> Dab {
    Dab { brush: Brush { center: c, radius, hardness, opacity: 1.0, shape: BrushShape::Round }, dt: 1.0 / 30.0, seed, noise: None }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let src = Path::new("tests/T3_localTerrain_cultivatedSquare");
    let out = Path::new("tests/T13_terrain_brushes");
    if out.exists() {
        std::fs::remove_dir_all(out)?;
    }
    copy_dir(src, out)?;
    let game = Path::new(scene::paths::DEFAULT_GAME_DIR).join("data/maps/mapUS/data/densityMap_ground.gdm");
    std::fs::copy(&game, out.join("data/densityMap_ground.gdm"))?;

    let path = out.join("mapUS.i3d");
    let mut map = MapDocument::open(&path)?;
    map.load_heightmap()?;
    let layers = map.terrain_layers().ok_or("keine Terrain-Layer")?;
    let maps: Vec<Option<terrain::Grid<u8>>> = layers.layers.iter().map(|l| l.weight.as_ref().and_then(|w| terrain::png_io::load_weight(w).ok())).collect();
    map.attach_terrain_weights(terrain::weights::pack_weights(&maps)?);
    let y0 = map.terrain_height_at(C.x, C.y).ok_or("C außerhalb")?;
    println!("Testfläche x {} z {}: Höhe vorher {y0:.2} m, Textur {:?}", C.x, C.y, map.texture_layer_at(C.x, C.y).map(|i| layers.layers[i].name.clone()));

    // 1. Hügel: 18 Abdrücke „Hinzufügen“, Radius 25 m (≈ 15 m hoch)
    map.begin_stroke("Hügel");
    for i in 0..18 {
        map.brush_heights(&dab(C, 25.0, 0.3, i), &HeightOp::Raise)?;
    }
    map.end_stroke();
    // 2. Plateau 40 m östlich: harte Kante, auf Ausgangshöhe + 3 m
    let plateau = C + Vec2::new(45.0, 0.0);
    map.begin_stroke("Plateau");
    map.brush_heights(&Dab { dt: 1.0, ..dab(plateau, 10.0, 0.9, 1) }, &HeightOp::Replace { height: y0 + 3.0, limit: ReplaceLimit::None })?;
    map.end_stroke();
    // 3. Asphaltstreifen 60 m lang, 8 m breit, 35 m nördlich (z +)
    let asphalt: Vec<usize> = ["asphalt01", "asphalt02"].iter().filter_map(|n| layers.index_of(n)).collect();
    map.begin_stroke("Asphalt");
    for k in 0..=60 {
        let p = C + Vec2::new(-30.0 + k as f32, 35.0);
        map.brush_texture(&dab(p, 4.0, 0.8, k), &asphalt, PaintOp::Add, &PaintFilter::default())?;
    }
    map.end_stroke();
    // 4. Weizen (Zustand 5) im Kreis r = 8 m, 40 m südlich
    let defs = map.plane_defs();
    let fruits = defs.iter().find(|d| d.kind == PlaneKind::Foliage && d.foliage_types.iter().any(|t| t == "wheat")).ok_or("kein wheat")?;
    let t = fruits.foliage_types.iter().position(|t| t == "wheat").unwrap() as u32 + 1;
    let value = t | (5 << fruits.type_index_channels);
    map.begin_stroke("Weizen");
    map.brush_plane(&dab(C + Vec2::new(0.0, -40.0), 8.0, 0.9, 3), &PlanePaint { file_id: fruits.file_id, first: 0, num: fruits.num_channels, value, remove_where: None }, PaintOp::Add, &PaintFilter::default())?;
    map.end_stroke();
    // 5. farmlands = 250 im Kreis r = 6 m, südöstlich
    let farm = defs.iter().find(|d| d.name == "farmlands").ok_or("keine farmlands")?;
    map.begin_stroke("Farmland");
    map.brush_plane(&dab(C + Vec2::new(40.0, -40.0), 6.0, 1.0, 4), &PlanePaint { file_id: farm.file_id, first: 0, num: farm.num_channels.max(1), value: 250, remove_where: None }, PaintOp::Add, &PaintFilter::default())?;
    map.end_stroke();

    println!("Hügelkuppe {:.2} m, Plateau {:.2} m, Asphalt {:?}, Weizen {:?}, Farmland {:?}",
        map.terrain_height_at(C.x, C.y).unwrap_or(f32::NAN),
        map.terrain_height_at(plateau.x, plateau.y).unwrap_or(f32::NAN),
        map.texture_layer_at(C.x, C.y + 35.0).map(|i| layers.layers[i].name.clone()),
        map.plane_value_at(fruits.file_id, C.x, C.y - 40.0)?,
        map.plane_value_at(farm.file_id, C.x + 40.0, C.y - 40.0)?);
    let rep = map.save(&path)?;
    println!("gespeichert: {} Raster, {} Planes", rep.rasters.len(), rep.planes.len());
    for p in rep.rasters.iter().chain(&rep.planes) {
        println!("  {}", p.display());
    }
    Ok(())
}
