//! Erzeugt die GE-Testmap für die Kreuzungsbeläge (Protokoll: docs/ge-tests.md, T29) aus
//! tests/T3_localTerrain_cultivatedSquare: neun Kreuzungen im Raster von 150 m.
//! Aufruf (Repo-Root): cargo run --release -p scene --example make_t29 [-- Bodentextur unter den Straßen]
use std::path::Path;

use scene::glam::{Vec2, Vec3};
use scene::roads::*;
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

type Change = fn(&mut Junction, &JunctionInfo);

fn each(s: &mut Junction, j: &JunctionInfo, f: impl Fn(usize, &mut ArmSettings)) {
    for (i, a) in j.arms.iter().enumerate() {
        let mut arm = s.arm(a.road_id, a.out > 0.0);
        f(i, &mut arm);
        s.set_arm(arm);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = Path::new("tests/T29_junctions");
    if out.exists() {
        std::fs::remove_dir_all(out)?;
    }
    copy_dir(Path::new("tests/T3_localTerrain_cultivatedSquare"), out)?;
    let mut map = MapDocument::open(out.join("mapUS.i3d"))?;
    map.load_heightmap()?;
    let main = Road::preset(RoadKind::Main, 2);
    let light = Road { surface: "Asphalt hell".into(), ..main.clone() };
    let side = Road::preset(RoadKind::Side, 2);
    let track = Road::preset(RoadKind::Track, 1);
    let old = Road { wear: Wear { patches: 0.9, cracks: 0.5, ..Default::default() }, ..light.clone() };
    let none: Change = |_, _| {};
    let line: Change = |s, j| each(s, j, |_, a| a.line = true);
    let renewed: Change = |s, j| {
        s.core = "Asphalt dunkel".into();
        each(s, j, |_, a| (a.cut, a.soft, a.seam) = (5.0, 0.0, true));
    };
    let lanes: Change = |s, j| {
        s.radius = 14.0;
        each(s, j, |_, a| (a.left, a.right) = (true, true));
    };
    let wide: Change = |s, _| s.radius = 18.0;
    let ring: Change = |s, _| (s.kind, s.radius) = (JunctionKind::Roundabout, 12.0);
    // Winkel und Straße je Zufahrt; die ersten beiden bilden die durchgehende Straße
    let cases: [(&str, Vec<(f32, &Road)>, Change); 9] = [
        ("Feldweg, Linie endet", vec![(180.0, &main), (0.0, &main), (90.0, &track)], none),
        ("Feldweg, Linie unter dem Dreck", vec![(180.0, &main), (0.0, &main), (90.0, &track)], line),
        ("Dunkel und hell", vec![(180.0, &main), (0.0, &main), (90.0, &side)], none),
        ("Schräge Kreuzung", vec![(180.0, &main), (0.0, &main), (50.0, &main), (230.0, &side)], none),
        ("Neu gebaut, alte Landstraße", vec![(180.0, &old), (0.0, &old), (90.0, &side)], renewed),
        ("Abbiegestreifen", vec![(180.0, &main), (0.0, &main), (90.0, &main), (270.0, &main)], lanes),
        ("Fünf Arme", vec![(180.0, &main), (0.0, &main), (60.0, &side), (120.0, &main), (270.0, &track)], none),
        ("Großer Radius", vec![(180.0, &light), (0.0, &light), (100.0, &light)], wide),
        ("Kreisverkehr", vec![(180.0, &main), (0.0, &main), (90.0, &side), (-80.0, &track)], ring),
    ];
    // Flache Stelle mit wenig Objekten
    let objects: Vec<Vec2> = map.nodes().iter().filter(|&&n| map.shape_id(n).is_some() || map.attr(n, "referenceId").is_some()).filter_map(|&n| map.world_matrix(n)).map(|m| Vec2::new(m.w_axis.x, m.w_axis.z)).collect();
    let busy = |c: Vec2| objects.iter().filter(|p| (**p - c).abs().max_element() < 225.0).count() as f32;
    let relief = |c: Vec2| {
        let h: Vec<f32> = (0..121).filter_map(|k| map.terrain_height_at(c.x + (k % 11) as f32 * 45.0 - 225.0, c.y + (k / 11) as f32 * 45.0 - 225.0)).collect();
        h.iter().fold(f32::MIN, |a, &b| a.max(b)) - h.iter().fold(f32::MAX, |a, &b| a.min(b)) + if h.len() < 121 { 1e6 } else { 0.0 }
    };
    let spots = (-14..=14).flat_map(|x| (-14..=14).map(move |y| Vec2::new(x as f32, y as f32) * 50.0));
    let middle = spots.map(|c| (relief(c) * 10.0 + busy(c), c)).min_by(|a, b| a.0.total_cmp(&b.0)).ok_or("kein Platz")?.1;
    let centre = |i: usize| middle + Vec2::new((i % 3) as f32 - 1.0, (i / 3) as f32 - 1.0) * 150.0;
    let texture = std::env::args().nth(1).unwrap_or_default();
    for (i, (_, arms, _)) in cases.iter().enumerate() {
        let c = centre(i);
        let at = |degrees: f32, d: f32| {
            let q = c + Vec2::from_angle(degrees.to_radians()) * d;
            Vec3::new(q.x, map.terrain_height_at(q.x, q.y).unwrap_or(0.0), q.y)
        };
        let mut roads = vec![(vec![at(arms[0].0, 68.0), at(arms[0].0, 25.0), at(arms[1].0, 25.0), at(arms[1].0, 68.0)], arms[0].1)];
        roads.extend(arms[2..].iter().map(|(w, r)| (vec![at(*w, 1.0), at(*w, 30.0), at(*w, 68.0)], *r)));
        for (points, road) in roads {
            let ground = Ground { texture: texture.clone(), ..Default::default() };
            map.create_road(&points, &Road { ground, ..road.clone() })?;
        }
    }
    let mut net = map.road_network();
    for j in map.road_junctions() {
        let i = (0..9).min_by(|&a, &b| centre(a).distance(j.pos).total_cmp(&centre(b).distance(j.pos))).unwrap_or(0);
        let mut s = j.settings.clone();
        (cases[i].2)(&mut s, &j);
        net.set_junction(s);
    }
    map.set_road_network(&net)?;
    let start = std::time::Instant::now();
    println!("{:?} in {:?}", map.generate_roads(None, true)?, start.elapsed());
    for (i, (name, _, _)) in cases.iter().enumerate() {
        let c = centre(i);
        println!("{name}: {} {} {}", c.x, map.terrain_height_at(c.x, c.y).unwrap_or(0.0), c.y);
    }
    for n in map.children(map.roads_root().ok_or("keine Straßen")?) {
        let count = |c| map.shape_id(c).and_then(|id| map.shape_entity(id)).and_then(|e| e.as_mesh()).map_or(0, |m| m.indices.as_u32().len() / 3);
        let parts: Vec<String> = map.children(n).into_iter().map(|c| format!("{} {}", map.name(c), count(c))).collect();
        println!("  {}: {}", map.name(n), parts.join(", "));
    }
    map.save(out.join("mapUS.i3d"))?;
    Ok(())
}
