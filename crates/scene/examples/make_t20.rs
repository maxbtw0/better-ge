//! Erzeugt die GE-Testmap für das Road Toolkit (Protokoll: docs/ge-tests.md, T20) aus
//! tests/T3_localTerrain_cultivatedSquare: Hauptstraße mit Kurve, T-Kreuzung mit Abbiegestreifen, schräge X-Kreuzung,
//! Kreisverkehr, Feldweg, Gehweg, Leitplanke, Insel und AI-Verkehr.
//! Aufruf (Repo-Root): cargo run --release -p scene --example make_t20
use std::path::Path;

use scene::glam::{Vec2, Vec3};
use scene::roads::*;
use scene::{MapDocument, NodeId};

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

/// Fläche mit wenig Objekten und wenig Gefälle.
fn free_spot(map: &MapDocument) -> Vec2 {
    let objects: Vec<Vec2> = map.nodes().iter().filter(|&&n| map.shape_id(n).is_some() || map.attr(n, "referenceId").is_some()).filter_map(|&n| map.world_matrix(n)).map(|m| Vec2::new(m.w_axis.x, m.w_axis.z)).collect();
    let score = |c: Vec2| {
        let near = objects.iter().filter(|p| (**p - c).abs().max_element() < 200.0).count() as f32;
        let h: Vec<f32> = (0..81).filter_map(|k| map.terrain_height_at(c.x + (k % 9) as f32 * 50.0 - 200.0, c.y + (k / 9) as f32 * 50.0 - 200.0)).collect();
        let span = h.iter().fold(f32::MIN, |a, &b| a.max(b)) - h.iter().fold(f32::MAX, |a, &b| a.min(b));
        near + span * 3.0 + if h.len() < 81 { 1e6 } else { 0.0 }
    };
    let all = (-15..=15).flat_map(|x| (-15..=15).map(move |y| Vec2::new(x as f32, y as f32) * 50.0));
    all.map(|c| (score(c), c)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Straßen einer schon vorhandenen (z. B. im GE gespeicherten) T20-Map (oder der angegebenen Kopie) neu erzeugen
    if std::env::args().any(|a| a == "--regenerate") {
        let given = std::env::args().skip(1).find(|a| a.ends_with(".i3d"));
        let given = given.unwrap_or_else(|| "tests/T20_roads/mapUS.i3d".into());
        let file = Path::new(&given);
        let mut map = MapDocument::open(file)?;
        map.load_heightmap()?;
        let mut time = std::time::Instant::now();
        let mut lap = |what: &str| println!("{what}: {:?}", std::mem::replace(&mut time, std::time::Instant::now()).elapsed());
        println!("{} Straßen, {} warten", map.roads().len(), map.road_ground_preview().pending.len());
        lap("Vorschau");
        println!("{:?}", map.generate_roads(None, true)?);
        lap("Generieren");
        println!("noch einmal: {:?}", map.generate_roads(None, true)?.heights);
        lap("Generieren ohne Änderung");
        map.road_overview();
        lap("Übersicht");
        map.save(file)?;
        return Ok(());
    }
    let out = Path::new("tests/T20_roads");
    if out.exists() {
        std::fs::remove_dir_all(out)?;
    }
    copy_dir(Path::new("tests/T3_localTerrain_cultivatedSquare"), out)?;
    let mut map = MapDocument::open(out.join("mapUS.i3d"))?;
    map.load_heightmap()?;
    let c = free_spot(&map);
    println!("Mitte: {c}");
    let make = |map: &mut MapDocument, points: &[[f32; 2]], road: &Road| -> Result<NodeId, scene::SceneError> {
        let p: Vec<Vec3> = points.iter().map(|p| Vec3::new(c.x + p[0], map.terrain_height_at(c.x + p[0], c.y + p[1]).unwrap_or(0.0), c.y + p[1])).collect();
        map.create_road(&p, road)
    };
    let main = Road { traffic: true, ..Road::preset(RoadKind::Main, 2) };
    let side = Road { traffic: true, ..Road::preset(RoadKind::Side, 2) };
    let double = Lines { centre_left: LineStyle::Solid, centre_right: LineStyle::Dashed, ..Lines::default() };
    let a = make(&mut map, &[[-190.0, 0.0], [-60.0, 0.0], [60.0, 0.0], [130.0, -30.0], [160.0, -100.0], [160.0, -190.0]], &Road { lines: double, ..main.clone() })?;
    make(&mut map, &[[-60.0, 0.0], [-60.0, 60.0], [-70.0, 120.0], [-60.0, 190.0]], &side)?;
    make(&mut map, &[[-60.0, -190.0], [-10.0, -90.0], [40.0, 0.0], [90.0, 90.0], [110.0, 190.0]], &side)?;
    make(&mut map, &[[-68.0, 110.0], [0.0, 120.0], [98.0, 120.0]], &side)?;
    make(&mut map, &[[-190.0, 90.0], [-130.0, 80.0], [-69.0, 112.0]], &Road::preset(RoadKind::Track, 1))?;

    let path = map.road_path(a).ok_or("keine Achse")?;
    let t = |s: f32| path.t_at(s);
    let mut r = map.road(a).ok_or("keine Straße")?;
    r.sections = vec![
        Section { kind: SectionKind::sidewalk(), side: Side::Left, from: t(60.0), to: t(215.0) },
        Section { kind: SectionKind::guardrail(), side: Side::Right, from: t(265.0), to: t(370.0) },
        Section { kind: SectionKind::island(), side: Side::Both, from: t(10.0), to: t(60.0) },
    ];
    let prefab = Path::new("dist/prefabs/leitpfosten");
    if prefab.is_dir() {
        copy_dir(prefab, &out.join("roads/leitpfosten"))?;
        r.sections.push(Section { kind: SectionKind::Posts { offset: 0.5, spacing: 50.0, closer_in_curves: true, model: "roads/leitpfosten/leitpfosten.i3d".into() }, side: Side::Both, from: t(230.0), to: t(path.len()) });
    }
    map.set_road(a, &r)?;
    let mut net = map.road_network();
    for j in map.road_junctions() {
        let mut s = j.settings.clone();
        println!("{} bei {}", j.label(), j.pos);
        if j.pos.distance(c + Vec2::new(-60.0, 0.0)) < 5.0 {
            for (road, forward) in [(1, true), (1, false), (2, true)] {
                s.set_arm(ArmSettings { road, forward, left: true, right: true, length: 25.0, ..Default::default() });
            }
        } else if j.pos.distance(c + Vec2::new(-68.0, 110.0)) < 15.0 {
            (s.kind, s.ring_radius) = (JunctionKind::Roundabout, 15.0);
        } else {
            continue;
        }
        net.set_junction(s);
    }
    map.set_road_network(&net)?;
    let start = std::time::Instant::now();
    println!("{:?} in {:?}", map.generate_roads(None, true)?, start.elapsed());
    let start = std::time::Instant::now();
    map.generate_roads(Some(&[a]), false)?;
    println!("nur Meshes: {:?}", start.elapsed());
    map.save(out.join("mapUS.i3d"))?;
    Ok(())
}
