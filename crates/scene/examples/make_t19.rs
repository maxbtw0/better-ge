//! Erzeugt die GE-Testmaps für Foliage-Layer (Protokoll: docs/ge-tests.md, T19) aus tests/T3_localTerrain_cultivatedSquare
//! (alle Terrain-Dateien lokal → Speichern im GE sicher), mit denselben Aufrufen wie das Fenster „Foliage Layers“:
//! - `T19a_foliage_add`: Zwiebel als 31. Typ in densityMap_fruits (Kreis, harvestReady) und neue Density Map
//!   `densityMap_decoBushEU.gdm` (Einzeltyp, 2048², Kreis Buchsbaum groß).
//! - `T19b_foliage_limit`: densityMap_fruits von 6 auf 7 Typ-Kanäle umgebaut (12 Kanäle, max. 127 Typen), danach
//!   Weizen (vorhandener Typ 7) und Zwiebel (neu, Typ 31) gemalt.
//! Aufruf (Repo-Root): cargo run --release -p scene --example make_t19
use std::path::Path;

use scene::brush::{Brush, BrushShape, Dab, PaintFilter, PaintOp, PlanePaint};
use scene::foliage_edit::{read_foliage_template, FoliageTarget};
use scene::glam::Vec2;
use scene::MapDocument;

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

/// Mittelpunkt der Testfläche (wie T13: beim gegrubberten Quadrat).
const C: Vec2 = Vec2::new(-700.0, -650.0);

/// Kreis mit festem Wert auf die Density Map des MultiLayers `layer` malen.
fn paint(map: &mut MapDocument, layer: usize, center: Vec2, radius: f32, value: u32, label: &str) -> Result<usize, Box<dyn std::error::Error>> {
    let ml = map.foliage_system().ok_or("kein FoliageSystem")?.multi_layers[layer].clone();
    let paint = PlanePaint { file_id: ml.file_id.ok_or("ohne densityMapId")?, first: 0, num: ml.num_channels, value, remove_where: None };
    let dab = Dab { brush: Brush { center, radius, hardness: 1.0, opacity: 1.0, shape: BrushShape::Round }, dt: 1.0, seed: 1, noise: None };
    map.begin_stroke(label);
    let n = map.brush_plane(&dab, &paint, PaintOp::Add, &PaintFilter::default())?;
    map.end_stroke();
    Ok(n)
}

fn template(map: &MapDocument, xml: &str) -> Result<scene::foliage_edit::FoliageTemplate, Box<dyn std::error::Error>> {
    read_foliage_template(&map.resolve_path(xml), xml.into()).ok_or_else(|| format!("{xml} fehlt").into())
}

fn state(t: &scene::foliage_edit::FoliageTemplate, name: &str) -> u32 {
    t.states.iter().position(|s| s == name).expect("Zustand") as u32 + 1
}

fn fresh(out: &Path) -> Result<MapDocument, Box<dyn std::error::Error>> {
    if out.exists() {
        std::fs::remove_dir_all(out)?;
    }
    copy_dir(Path::new("tests/T3_localTerrain_cultivatedSquare"), out)?;
    Ok(MapDocument::open(out.join("mapUS.i3d"))?)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // ---------------------------------------------------------------- T19a
    let out = Path::new("tests/T19a_foliage_add");
    let mut map = fresh(out)?;
    let onion = template(&map, "$data/foliage/onion/onion.xml")?;
    let (fruits, t) = map.add_foliage_type(&FoliageTarget::Layer(1), "onion", &onion.filename, onion.state_channels)?;
    let tic = map.foliage_system().unwrap().multi_layers[fruits].num_type_index_channels;
    let v = t | (state(&onion, "harvestReady") << tic);
    let n = paint(&mut map, fruits, C + Vec2::new(0.0, -40.0), 8.0, v, "Zwiebel")?;
    println!("T19a: onion = Typ {t}, Wert {v}, {n} Pixel");
    let bush = template(&map, "$data/foliage/decoBush/decoBushEU/decoBushEU.xml")?;
    let (layer, _) = map.add_foliage_type(&FoliageTarget::New { size: 2048, type_index_channels: 0 }, "decoBushEU", &bush.filename, bush.state_channels)?;
    let v = state(&bush, "boxWoodLarge");
    let n = paint(&mut map, layer, C + Vec2::new(40.0, -40.0), 10.0, v, "Buchsbaum")?;
    println!("T19a: decoBushEU = Layer {layer}, Wert {v}, {n} Pixel");
    let r = map.save(out.join("mapUS.i3d"))?;
    println!("T19a gespeichert: {:?}", r.planes);

    // ---------------------------------------------------------------- T19b
    let out = Path::new("tests/T19b_foliage_limit");
    let mut map = fresh(out)?;
    let ml = map.foliage_system().unwrap().multi_layers[1].clone();
    map.set_foliage_channels(1, ml.num_type_index_channels + 1, ml.state_channels())?;
    let ml = map.foliage_system().unwrap().multi_layers[1].clone();
    println!("T19b: fruits {} Kanäle, {} Typ-Kanäle, max. {} Typen", ml.num_channels, ml.num_type_index_channels, ml.max_types());
    let wheat = ml.types.iter().position(|t| t.name == "wheat").ok_or("kein wheat")? as u32 + 1;
    let n = paint(&mut map, 1, C + Vec2::new(-20.0, -40.0), 8.0, wheat | (8 << ml.num_type_index_channels), "Weizen")?;
    println!("T19b: Weizen Typ {wheat} Zustand 8, {n} Pixel");
    let onion = template(&map, "$data/foliage/onion/onion.xml")?;
    let (_, t) = map.add_foliage_type(&FoliageTarget::Layer(1), "onion", &onion.filename, onion.state_channels)?;
    let n = paint(&mut map, 1, C + Vec2::new(20.0, -40.0), 8.0, t | (state(&onion, "harvestReady") << ml.num_type_index_channels), "Zwiebel")?;
    println!("T19b: onion Typ {t}, {n} Pixel");
    let r = map.save(out.join("mapUS.i3d"))?;
    println!("T19b gespeichert: {:?}", r.planes);
    Ok(())
}
