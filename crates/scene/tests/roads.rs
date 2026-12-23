//! Road Toolkit auf einer synthetischen Map (512 m Terrain mit Querneigung, Foliage 0,5 m/Texel).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use scene::glam::{Vec2, Vec3};
use scene::roads::*;
use scene::{Command, MapDocument, NodeId, OpenOptions, PathConfig};
use terrain::{Gdm, GdmHeader, Grid};

#[path = "common/mod.rs"]
mod common;

const I3D: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="data/dem.png"/>
    <File fileId="4" filename="data/densityMap_fruits.png"/>
  </Files>
  <Materials>
  </Materials>
  <Shapes>
  </Shapes>
  <Scene>
    <TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1">
      <Layers>
        <FoliageSystem cellSize="8">
          <FoliageMultiLayer densityMapId="4" numChannels="11" numTypeIndexChannels="6" compressionChannels="6">
            <FoliageType name="wheat"/>
          </FoliageMultiLayer>
        </FoliageSystem>
      </Layers>
    </TerrainTransformGroup>
    <TransformGroup name="gameplay" nodeId="2"/>
  </Scene>
</i3D>
"#;

fn make_map(name: &str) -> (PathBuf, MapDocument) {
    let dir = common::scratch(&format!("roads_{name}"));
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("t.i3d"), I3D).unwrap();
    // Hang quer zur x-Achse (6 %) und leicht längs
    let mut dem = Grid::new(513, 513);
    for y in 0..513 {
        for x in 0..513 {
            dem.data[y * 513 + x] = ((50.0 + y as f32 * 0.06 + x as f32 * 0.01) / 255.0 * 65535.0) as u16;
        }
    }
    terrain::png_io::save_heightmap(dir.join("data/dem.png"), &dem).unwrap();
    let mut fruits = Gdm::new(GdmHeader::new_fs25(1024, 11, vec![6], 6).unwrap());
    for y in 0..1024 {
        for x in 0..1024 {
            fruits.set(x, y, 1 | (8 << 6));
        }
    }
    std::fs::write(dir.join("data/densityMap_fruits.gdm"), fruits.encode()).unwrap();
    let mut map = open(&dir.join("t.i3d"));
    map.load_heightmap().unwrap();
    (dir, map)
}

fn open(p: &Path) -> MapDocument {
    MapDocument::open_with(p, OpenOptions { paths: PathConfig::with_data_dir("C:/nonexistent/data"), load_shapes: true }).unwrap()
}

fn line(points: &[[f32; 2]]) -> Vec<Vec3> {
    points.iter().map(|p| Vec3::new(p[0], 60.0, p[1])).collect()
}

fn traffic_road(kind: RoadKind) -> Road {
    Road { traffic: true, ..Road::preset(kind, 2) }
}

/// Hauptstraße entlang x, Nebenstraße vom Rand im Winkel `degrees` zur +x-Achse.
fn t_junction(map: &mut MapDocument, degrees: f32) -> (NodeId, NodeId) {
    let main = map.create_road(&line(&[[-160.0, 0.0], [-50.0, 0.0], [50.0, 0.0], [160.0, 0.0]]), &traffic_road(RoadKind::Main)).unwrap();
    let d = Vec2::from_angle(degrees.to_radians());
    let p = [d * 3.0, d * 40.0, d * 90.0, d * 150.0].map(|v| v.to_array());
    let side = map.create_road(&line(&p), &traffic_road(RoadKind::Side)).unwrap();
    (main, side)
}

fn group(map: &MapDocument, name: &str) -> Option<NodeId> {
    let root = map.roads_root()?;
    map.children(root).into_iter().find(|&c| map.name(c) == name)
}

fn part(map: &MapDocument, road: &str, name: &str) -> Option<NodeId> {
    map.children(group(map, road)?).into_iter().find(|&c| map.name(c) == name)
}

/// Dreiecke eines Straßenteils in Weltkoordinaten.
fn triangles(map: &MapDocument, node: NodeId) -> Vec<[Vec3; 3]> {
    let m = map.shape_entity(map.shape_id(node).unwrap()).unwrap().as_mesh().unwrap();
    let world = map.world_matrix(node).unwrap();
    let p: Vec<Vec3> = m.positions.iter().map(|&p| world.transform_point3(Vec3::from(p))).collect();
    let i: Vec<usize> = m.indices.as_u32().iter().map(|&i| i as usize).collect();
    i.chunks(3).map(|t| [p[t[0]], p[t[1]], p[t[2]]]).collect()
}

fn covers(tris: &[[Vec3; 3]], q: Vec2) -> bool {
    tris.iter().any(|t| {
        let [a, b, c] = t.map(|v| Vec2::new(v.x, v.z));
        let s = [(b - a).perp_dot(q - a), (c - b).perp_dot(q - b), (a - c).perp_dot(q - c)];
        s.iter().all(|v| *v >= -1e-3) || s.iter().all(|v| *v <= 1e-3)
    })
}

#[test]
fn settings_survive_json_save_and_reload() {
    let (dir, mut map) = make_map("json");
    let mut road = traffic_road(RoadKind::Main);
    road.surface = "Größer & \"schöner\" 道".into();
    road.sections.push(Section { kind: SectionKind::Sidewalk { width: 2.0, height: 0.15, paving: Paving::Cobble }, side: Side::Left, from: 0.5, to: 1.5 });
    let node = map.create_road(&line(&[[0.0, 0.0], [50.0, 0.0], [90.0, 20.0]]), &road).unwrap();
    let mut net = Network { left_hand_traffic: true, ..Default::default() };
    net.surfaces.push(Surface { name: "Größer & \"schöner\" 道".into(), diffuse: "tex/a.png".into(), ..Default::default() });
    map.set_road_network(&net).unwrap();
    let stored = map.road(node).unwrap();
    assert_eq!(stored, Road { id: 1, ..road });
    map.generate_roads(None, true).unwrap();
    map.save(dir.join("t.i3d")).unwrap();
    let map = open(&dir.join("t.i3d"));
    assert_eq!(map.roads().len(), 1);
    assert_eq!(map.roads()[0].road, stored);
    assert_eq!(map.road_network(), net);
    assert!(part(&map, "road01", "surface").is_some());
}

#[test]
fn hierarchy_is_map_roads_and_reused() {
    let (_, mut map) = make_map("hierarchy");
    let root = map.execute(Command::CreateNode { parent: None, index: None, tag: "TransformGroup".into(), attrs: vec![("name".into(), "Map".into())] }).unwrap().created.unwrap();
    t_junction(&mut map, 90.0);
    let roads = map.roads_root().unwrap();
    assert_eq!(map.parent(roads), Some(root), "vorhandene Gruppe Map wird benutzt");
    assert_eq!(map.children(root).len(), 1);
}

#[test]
fn t_junctions_at_every_angle() {
    for degrees in [35.0, 60.0, 90.0, 120.0, 145.0, -90.0] {
        let (_, mut map) = make_map("angles");
        t_junction(&mut map, degrees);
        let j = map.road_junctions();
        assert_eq!(j.len(), 1, "{degrees}°");
        assert_eq!(j[0].label(), "T-Kreuzung", "{degrees}°");
        assert_eq!(j[0].arms.iter().filter(|a| a.through).count(), 2);
        assert!(j[0].arms.iter().filter(|a| a.through).all(|a| a.road == 0));
        let r = map.generate_roads(None, false).unwrap();
        assert_eq!((r.roads, r.junctions), (2, 1));
        let main = triangles(&map, part(&map, "road01", "surface").unwrap());
        let side = triangles(&map, part(&map, "road02", "surface").unwrap());
        // Lückenlos vom Rand der Hauptstraße in die Nebenstraße
        let d = Vec2::from_angle(degrees.to_radians());
        for k in 0..60 {
            let q = d * (k as f32 * 0.5);
            assert!(covers(&main, q) || covers(&side, q), "Loch bei {q} ({degrees}°)");
        }
        for t in main.iter().chain(&side) {
            assert!(t.iter().all(|v| v.is_finite()));
            let n = (t[1] - t[0]).cross(t[2] - t[0]);
            assert!(n.y > -1e-4, "Dreieck zeigt nach unten: {t:?} ({degrees}°)");
        }
    }
}

#[test]
fn crossing_splines_make_an_x_junction() {
    for degrees in [40.0f32, 90.0, 130.0] {
        let (_, mut map) = make_map("x");
        map.create_road(&line(&[[-150.0, 0.0], [0.0, 0.0], [150.0, 0.0]]), &traffic_road(RoadKind::Main)).unwrap();
        let d = Vec2::from_angle(degrees.to_radians());
        map.create_road(&line(&[(-d * 120.0).to_array(), (-d * 40.0).to_array(), (d * 40.0).to_array(), (d * 120.0).to_array()]), &traffic_road(RoadKind::Side)).unwrap();
        let j = map.road_junctions();
        assert_eq!((j.len(), j[0].label()), (1, "X-Kreuzung"), "{degrees}°");
        map.generate_roads(None, false).unwrap();
        let main = triangles(&map, part(&map, "road01", "surface").unwrap());
        let side = triangles(&map, part(&map, "road02", "surface").unwrap());
        for k in -60..60 {
            let q = d * (k as f32 * 0.5);
            assert!(covers(&main, q) || covers(&side, q), "Loch bei {q} ({degrees}°)");
        }
        // Eckausrundungen ragen weder auf die Gegenseite noch über den Bogen hinaus
        let area = |t: &[[Vec3; 3]]| t.iter().map(|t| (t[1] - t[0]).cross(t[2] - t[0]).y * 0.5).sum::<f32>();
        let radius = 8.0f32;
        let angle = degrees.to_radians();
        let sector = |a: f32| radius * radius / (a * 0.5).tan() - radius * radius * (std::f32::consts::PI - a) * 0.5;
        let road = 6.0 * 2.0 * (120.0 - 3.75 / angle.sin());
        let expected = road + 2.0 * (sector(angle) + sector(std::f32::consts::PI - angle));
        let overlap = 2.0 * 45.0;
        let got = area(&side);
        assert!(got > expected - 5.0 && got < expected + overlap, "Fläche {got} statt {expected} ({degrees}°)");
        // Die Nebenstraße liegt nicht quer über der Hauptstraße
        assert!(!covers(&side, Vec2::ZERO));
        assert_eq!(traffic_groups(&map).len(), 1);
        // Je Zufahrt drei Ziele
        assert_eq!(map.children(traffic_groups(&map)[0]).len(), 12);
    }
}

fn traffic_groups(map: &MapDocument) -> Vec<NodeId> {
    let Some(t) = map.traffic_system() else { return vec![] };
    map.children(t).into_iter().filter(|&c| map.tag(c) == "TransformGroup").collect()
}

/// Alle Verkehrs-Splines: Name, Punkte.
fn lanes(map: &MapDocument) -> HashMap<String, Vec<Vec3>> {
    let t = map.traffic_system().unwrap();
    map.subtree(t).iter().filter_map(|&n| Some((map.name(n), map.spline(n)?.points.iter().map(|&p| Vec3::from(p)).collect()))).collect()
}

/// Jedes Spline-Ende ist entweder ein Straßenende oder deckt sich mit einem Anfang.
fn check_traffic(map: &MapDocument, open_ends: usize) {
    let l = lanes(map);
    let starts: Vec<Vec3> = l.values().map(|p| p[0]).collect();
    let open: Vec<_> = l.iter().filter(|(_, p)| !starts.iter().any(|s| s == p.last().unwrap())).map(|x| (x.0, x.1.last())).collect();
    assert_eq!(open.len(), open_ends, "offen: {open:?}");
    for (n, p) in &l {
        assert!(p.len() >= 3 && p.windows(2).all(|w| w[0].distance(w[1]) > 0.02 && w[0].distance(w[1]) < 5.0), "{n}: {p:?}");
        assert!(p.windows(3).all(|w| (w[1] - w[0]).dot(w[2] - w[1]) > 0.0), "{n} knickt");
    }
}

#[test]
fn traffic_connects_with_and_without_turn_lanes() {
    let (_, mut map) = make_map("traffic");
    t_junction(&mut map, 90.0);
    map.generate_roads(None, false).unwrap();
    check_traffic(&map, 3);
    // Rechtsverkehr: Spur in +x-Richtung liegt südlich (+z)
    let l = lanes(&map);
    let east: Vec<_> = l.iter().filter(|(n, p)| n.contains("road01") && p.last().unwrap().x > p[0].x).collect();
    assert!(!east.is_empty() && east.iter().all(|(_, p)| p[0].z > 1.0), "{:?}", east[0]);

    let mut j = map.road_junctions().remove(0).settings;
    for (road, forward) in [(1, true), (1, false), (2, true)] {
        j.set_arm(ArmSettings { road, forward, left: true, right: true, length: 30.0 });
    }
    let mut net = map.road_network();
    net.set_junction(j);
    map.set_road_network(&net).unwrap();
    map.generate_roads(None, false).unwrap();
    check_traffic(&map, 3);
    // Fahrbahn vor der Kreuzung um beide Streifen breiter
    let main = triangles(&map, part(&map, "road01", "surface").unwrap());
    let width = |x: f32| (0..400).filter(|k| covers(&main, Vec2::new(x, -20.0 + *k as f32 * 0.1))).count() as f32 * 0.1;
    assert!((width(-140.0) - 7.5).abs() < 0.3, "{}", width(-140.0));
    // Westlich nur Rechtsabbieger (links geht nichts ab), östlich nur Linksabbieger
    assert!((width(-28.0) - 11.0).abs() < 0.4, "{}", width(-28.0));
    assert!((width(30.0) - 11.0).abs() < 0.4, "{}", width(30.0));

    // Verkehr abschalten entfernt die Splines wieder
    for r in map.roads() {
        map.set_road(r.node, &Road { traffic: false, ..r.road }).unwrap();
    }
    map.generate_roads(None, false).unwrap();
    assert!(lanes(&map).is_empty());
}

#[test]
fn roundabout_has_ring_and_connected_traffic() {
    let (_, mut map) = make_map("ring");
    t_junction(&mut map, 90.0);
    let mut j = map.road_junctions().remove(0).settings;
    j.kind = JunctionKind::Roundabout;
    let mut net = map.road_network();
    net.set_junction(j.clone());
    map.set_road_network(&net).unwrap();
    map.generate_roads(None, true).unwrap();
    check_traffic(&map, 3);
    let ring = group(&map, "roundabout01").expect("Kreisverkehr");
    let surface = map.children(ring).into_iter().find(|&c| map.name(c) == "surface").unwrap();
    let tris = triangles(&map, surface);
    assert!(covers(&tris, Vec2::new(0.0, 12.0)) && covers(&tris, Vec2::new(-9.0, -9.0)));
    assert!(tris.iter().all(|t| (t[1] - t[0]).cross(t[2] - t[0]).y > -1e-4));
    let main = triangles(&map, part(&map, "road01", "surface").unwrap());
    assert!(!covers(&main, Vec2::ZERO), "Straße endet am Ring");
    // Eckbogen (8 m) zwischen Straße und Ring (16 m): Mitte bei z = 11,75, innerhalb des Bogenkreises liegt nichts
    let corner = Vec2::new((24.0f32 * 24.0 - 11.75 * 11.75).sqrt(), 11.75);
    for k in 0..36 {
        let q = corner + Vec2::from_angle(k as f32 * 0.1745) * 7.6;
        if q.length() > 16.1 && q.x < corner.x && q.y > 3.75 {
            assert!(!covers(&main, q), "Fahrbahn neben dem Eckbogen bei {q}");
        }
        let q = corner + (q - corner) * (8.4 / 7.6);
        let toward_ring = (q - corner).dot(-corner) > 0.0;
        if toward_ring && q.y * corner.x < q.x * corner.y && q.y > 3.9 && q.x < corner.x - 0.5 {
            assert!(covers(&main, q) || covers(&tris, q), "Loch am Eckbogen bei {q}");
        }
    }
    assert!((map.terrain_height_at(0.0, 12.0).unwrap() - map.terrain_height_at(0.0, -12.0).unwrap()).abs() < 0.05);
    // Zurück zur Kreuzung entfernt den Ring
    j.kind = JunctionKind::Crossing;
    net.set_junction(j);
    map.set_road_network(&net).unwrap();
    map.generate_roads(None, false).unwrap();
    assert!(group(&map, "roundabout01").is_none());
}

#[test]
fn ground_is_level_across_and_free_of_foliage() {
    let (_, mut map) = make_map("ground");
    t_junction(&mut map, 90.0);
    let before = map.terrain_height_at(-100.0, 3.5).unwrap() - map.terrain_height_at(-100.0, -3.5).unwrap();
    assert!(before > 0.35);
    let far = map.terrain_height_at(-100.0, 40.0).unwrap();
    let r = map.generate_roads(None, true).unwrap();
    assert!(r.heights > 0 && r.foliage > 0 && r.notes.is_empty(), "{r:?}");
    for x in [-150.0, -100.0, -30.0, 30.0, 100.0] {
        let h: Vec<f32> = (-4..=4).map(|k| map.terrain_height_at(x, k as f32).unwrap()).collect();
        let (lo, hi) = h.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        assert!(hi - lo < 0.04, "x={x}: {h:?}");
    }
    for z in [20.0, 60.0, 120.0] {
        assert!((map.terrain_height_at(2.5, z).unwrap() - map.terrain_height_at(-2.5, z).unwrap()).abs() < 0.04, "z={z}");
    }
    assert_eq!(map.terrain_height_at(-100.0, 40.0).unwrap(), far, "abseits unverändert");
    let p = map.plane(4).unwrap();
    let at = |x: f32, z: f32| p.get(((x + 256.0) * 2.0) as usize, ((z + 256.0) * 2.0) as usize);
    for x in [-150.0, -60.0, 0.0, 90.0] {
        assert_eq!((at(x, 0.0), at(x, 3.5), at(x, -3.5)), (0, 0, 0), "x={x}");
    }
    assert_ne!(at(-60.0, 8.0), 0);
}

#[test]
fn regenerating_twice_changes_nothing_and_undo_is_one_step() {
    let (_, mut map) = make_map("undo");
    t_junction(&mut map, 75.0);
    let before = map.document().to_bytes().unwrap();
    let height = map.terrain_height_at(-100.0, 3.5).unwrap();
    map.generate_roads(None, true).unwrap();
    let nodes = map.nodes().len();
    let ids: Vec<_> = ["road01", "road02"].map(|r| map.shape_id(part(&map, r, "surface").unwrap())).to_vec();
    map.generate_roads(None, false).unwrap();
    assert_eq!(map.nodes().len(), nodes);
    assert_eq!(ids, ["road01", "road02"].map(|r| map.shape_id(part(&map, r, "surface").unwrap())).to_vec(), "Meshes behalten ihre shapeId");
    while map.undo_label() == Some("Straßen generieren") {
        assert!(map.undo());
    }
    assert_eq!(map.document().to_bytes().unwrap(), before);
    assert_eq!(map.terrain_height_at(-100.0, 3.5).unwrap(), height);
}

#[test]
fn moved_road_returns_unless_it_hangs_elsewhere() {
    let (_, mut map) = make_map("moved");
    let node = map.create_road(&line(&[[-50.0, 0.0], [50.0, 0.0]]), &Road::default()).unwrap();
    map.generate_roads(None, false).unwrap();
    let road = group(&map, "road01").unwrap();
    map.execute(Command::SetAttribute { node: road, name: "translation".into(), value: Some("0 0 30".into()) }).unwrap();
    assert!(covers(&triangles(&map, part(&map, "road01", "surface").unwrap()), Vec2::new(0.0, 30.0)));
    map.generate_roads(Some(&[node]), false).unwrap();
    assert_eq!(group(&map, "road01"), Some(road));
    assert!(covers(&triangles(&map, part(&map, "road01", "surface").unwrap()), Vec2::ZERO));

    // Woanders eingehängt: bleibt samt Mesh, an der Spline entsteht eine neue
    let gameplay = map.roots().into_iter().find(|&r| map.name(r) == "gameplay").unwrap();
    map.execute(Command::MoveNode { node: road, new_parent: Some(gameplay), index: None, keep_world: true }).unwrap();
    let kept = map.shape_id(map.children(road)[0]);
    map.generate_roads(Some(&[node]), false).unwrap();
    let fresh = group(&map, "road01").expect("neue Straße");
    assert_ne!(fresh, road);
    assert_eq!(map.parent(road), Some(gameplay));
    assert_eq!(map.shape_id(map.children(road)[0]), kept);
    assert_ne!(map.shape_id(part(&map, "road01", "surface").unwrap()), kept);

    // Spline gelöscht: nur die Straße unter roads verschwindet
    map.execute(Command::DeleteNode { node }).unwrap();
    map.generate_roads(None, false).unwrap();
    assert!(group(&map, "road01").is_none());
    assert!(map.shape_entity(kept.unwrap()).is_some());
}

#[test]
fn sections_stay_within_their_range_and_skip_the_junction() {
    let (_, mut map) = make_map("sections");
    let (main, _) = t_junction(&mut map, 90.0);
    let mut road = map.road(main).unwrap();
    let path = map.road_path(main).unwrap();
    let t = |x: f32| path.t_at(x + 160.0);
    let rail = SectionKind::Guardrail { offset: 0.8, model: String::new(), length: 4.0, turn: 0.0, shift: 0.0 };
    road.sections = vec![
        Section { kind: SectionKind::Sidewalk { width: 2.0, height: 0.15, paving: Paving::Slabs }, side: Side::Right, from: t(-60.0), to: t(60.0) },
        Section { kind: rail, side: Side::Left, from: t(-100.0), to: t(-50.0) },
        Section { kind: SectionKind::Posts { offset: 0.6, spacing: 25.0, closer_in_curves: true, model: "post/post.i3d".into() }, side: Side::Both, from: t(-150.0), to: t(150.0) },
        Section { kind: SectionKind::Island { width: 2.5, taper: 15.0, raised: true }, side: Side::Both, from: t(80.0), to: t(140.0) },
    ];
    map.set_road(main, &road).unwrap();
    map.generate_roads(None, true).unwrap();
    let names: Vec<String> = map.children(group(&map, "road01").unwrap()).into_iter().map(|c| map.name(c)).collect();
    let find = |prefix: &str| map.children(group(&map, "road01").unwrap()).into_iter().find(|&c| map.name(c).starts_with(prefix)).unwrap_or_else(|| panic!("{prefix} fehlt in {names:?}"));
    let walk = triangles(&map, find("sidewalk"));
    assert!(covers(&walk, Vec2::new(-40.0, 4.8)) && covers(&walk, Vec2::new(40.0, 4.8)));
    assert!(!covers(&walk, Vec2::new(0.0, 4.8)), "Gehweg über der Einmündung");
    assert!(!covers(&walk, Vec2::new(-70.0, 4.8)) && !covers(&walk, Vec2::new(-40.0, -4.8)));
    let rail = triangles(&map, find("guardrail"));
    assert!(rail.iter().flatten().all(|v| v.z < -3.75 && v.x > -101.0 && v.x < -49.0));
    let posts = find("posts");
    assert!(map.children(posts).len() >= 20, "{}", map.children(posts).len());
    for c in map.children(posts) {
        let p = map.world_matrix(c).unwrap().w_axis;
        assert!(p.z.abs() > 4.2 && p.x.abs() < 151.0);
        assert!(!(p.z > 0.0 && p.x.abs() < 6.0), "Pfosten auf der Einmündung: {p}");
        assert!((p.y - map.terrain_height_at(p.x, p.z).unwrap()).abs() < 0.15, "Pfosten schwebt: {p}");
        assert_eq!(map.reference_file(c).unwrap().filename, "post/post.i3d");
    }
    let main_tris = triangles(&map, part(&map, "road01", "surface").unwrap());
    let width = (0..300).filter(|k| covers(&main_tris, Vec2::new(110.0, -15.0 + *k as f32 * 0.1))).count() as f32 * 0.1;
    assert!((width - 10.0).abs() < 0.3, "Insel verbreitert: {width}");
    // Ohne Abschnitte verschwinden die Teile
    road.sections.clear();
    map.set_road(main, &road).unwrap();
    map.generate_roads(None, false).unwrap();
    assert!(map.children(group(&map, "road01").unwrap()).into_iter().all(|c| ["surface", "markings"].contains(&map.name(c).as_str())));
}

#[test]
fn ends_join_and_copies_get_their_own_road() {
    let (_, mut map) = make_map("joint");
    let road = traffic_road(RoadKind::Side);
    map.create_road(&line(&[[-100.0, 0.0], [0.0, 0.0]]), &road).unwrap();
    let second = map.create_road(&line(&[[0.5, 0.2], [60.0, 10.0], [110.0, 40.0]]), &road).unwrap();
    let j = map.road_junctions();
    assert_eq!((j.len(), j[0].label()), (1, "Anschluss"));
    map.generate_roads(None, false).unwrap();
    check_traffic(&map, 2);
    // Kopierte Spline: gleiche ID wie das Original
    let copy = map.create_road(&line(&[[0.0, 90.0], [60.0, 100.0]]), &road).unwrap();
    map.set_road(copy, &map.road(second).unwrap()).unwrap();
    map.generate_roads(None, false).unwrap();
    let ids: Vec<u32> = map.roads().iter().map(|r| r.road.id).collect();
    assert_eq!(ids.len(), 3);
    assert!(ids.iter().collect::<std::collections::HashSet<_>>().len() == 3, "{ids:?}");
}

#[test]
fn editing_points_keeps_sections_in_place() {
    let (_, mut map) = make_map("points");
    let mut road = Road::default();
    road.sections.push(Section { kind: SectionKind::Sidewalk { width: 2.0, height: 0.15, paving: Paving::Slabs }, side: Side::Left, from: 1.25, to: 1.75 });
    let node = map.create_road(&line(&[[0.0, 0.0], [40.0, 0.0], [80.0, 0.0], [120.0, 0.0]]), &road).unwrap();
    let ends = |map: &MapDocument| {
        let (p, s) = (map.road_path(node).unwrap(), map.road(node).unwrap().sections[0].clone());
        [s.from, s.to].map(|t| p.at(p.s_at(t)).0.x)
    };
    let before = ends(&map);
    let same = |map: &MapDocument, what: &str| assert!(ends(map).iter().zip(before).all(|(a, b)| (a - b).abs() < 1.5), "{what}: {:?} statt {before:?}", ends(map));
    map.insert_road_point(node, 1.5).unwrap();
    same(&map, "eingefügt");
    map.extend_road(node, Vec3::new(-40.0, 60.0, 0.0), true).unwrap();
    same(&map, "vorn verlängert");
    map.extend_road(node, Vec3::new(160.0, 60.0, 0.0), false).unwrap();
    same(&map, "hinten verlängert");
    map.remove_road_point(node, 0).unwrap();
    same(&map, "ersten Punkt gelöscht");
    assert_eq!(map.road_path(node).unwrap().len().round(), 160.0);
}

/// Bugreport: Im GE waren Mesh und Projektion gleichzeitig zu sehen.
#[test]
fn decals_hide_their_mesh_and_lines_lie_on_top() {
    let (_dir, mut map) = make_map("decal_attributes");
    t_junction(&mut map, 90.0);
    map.generate_roads(None, false).unwrap();
    let get = |part_name: &str, a: &str| map.attr(part(&map, "road01", part_name).unwrap(), a);
    for p in ["surface", "markings"] {
        assert_eq!(get(p, "terrainDecal").as_deref(), Some("true"), "{p}");
        assert_eq!(get(p, "nonRenderable").as_deref(), Some("true"), "{p}");
    }
    let layer = |p: &str| get(p, "decalLayer").unwrap().parse::<i32>().unwrap();
    assert!(layer("markings") > layer("surface"));
}

/// Wie im Basegame: weiße Linien ohne vertexPaintShader, auch wenn die Map noch das alte Material hat.
#[test]
fn white_lines_use_a_plain_material() {
    let (_dir, mut map) = make_map("line_material");
    t_junction(&mut map, 90.0);
    map.generate_roads(None, false).unwrap();
    let node = part(&map, "road01", "markings").unwrap();
    let id: u32 = map.attr(node, "materialIds").unwrap().parse().unwrap();
    let material = map.materials().into_iter().find(|m| m.material_id == id).unwrap().node;
    assert_eq!(map.attr(material, "customShaderId"), None);
    assert_eq!(map.attr(material, "customShaderVariation"), None);
}

/// Bugreport: Pfeile, Schraffuren und Haltelinien zogen einen schmalen Texturstreifen in die Breite.
#[test]
fn line_textures_are_not_stretched() {
    let (_dir, mut map) = make_map("line_texture");
    let (main, _) = t_junction(&mut map, 90.0);
    let mut road = map.road(main).unwrap();
    road.sections.push(Section { kind: SectionKind::Island { width: 3.0, taper: 15.0, raised: false }, side: Side::Both, from: 0.1, to: 0.7 });
    map.set_road(main, &road).unwrap();
    let mut net = map.road_network();
    let j = map.road_junctions()[0].clone();
    let mut settings = scene::roads::Junction { control: Control::Stop, ..j.settings.clone() };
    for forward in [true, false] {
        settings.set_arm(ArmSettings { road: road.id, forward, left: true, right: true, length: 25.0 });
    }
    net.set_junction(settings);
    map.set_road_network(&net).unwrap();
    map.generate_roads(None, false).unwrap();
    let mut checked = 0;
    for name in ["road01", "road02"] {
        let node = part(&map, name, "markings").unwrap();
        let m = map.shape_entity(map.shape_id(node).unwrap()).unwrap().as_mesh().unwrap();
        let uvs = m.uvs[0].as_ref().unwrap();
        let idx: Vec<usize> = m.indices.as_u32().iter().map(|&i| i as usize).collect();
        for t in idx.chunks(3) {
            let p = |k: usize| Vec3::from(m.positions[t[k]]);
            let uv = |k: usize| Vec2::new(uvs[t[k]][0] * 4096.0, uvs[t[k]][1] * 512.0);
            let (e1, e2) = (p(1) - p(0), p(2) - p(0));
            if e1.cross(e2).length() < 1e-3 {
                continue;
            }
            // Pixel je Meter längs und quer zur ersten Kante
            let x = e1.normalize();
            let y = (e2 - x * e2.dot(x)).normalize();
            let du = (uv(1) - uv(0)) / e1.length();
            let dv = (uv(2) - uv(0) - du * e2.dot(x)) / e2.dot(y);
            let (a, b, c) = (du.length_squared(), dv.length_squared(), du.dot(dv));
            let d = ((a - b).powi(2) + 4.0 * c * c).sqrt();
            let ratio = ((a + b + d) / (a + b - d).max(1e-6)).sqrt();
            assert!(ratio < 1.6, "{name}: Textur {ratio:.1}-fach verzerrt bei {}", p(0));
            checked += 1;
        }
    }
    assert!(checked > 100);
}

/// Der GE speichert Attributwerte unmaskiert: Anführungszeichen machten die i3d unlesbar.
#[test]
fn settings_survive_saving_in_ge() {
    let (dir, mut map) = make_map("ge_save");
    let (main, _) = t_junction(&mut map, 90.0);
    let mut net = map.road_network();
    net.surfaces.push(Surface { name: "Bäcker's \"Straße\" <a> & b\\c".into(), ..builtin_surfaces().remove(0) });
    map.set_road_network(&net).unwrap();
    let road = Road { surface: net.surfaces[0].name.clone(), ..map.road(main).unwrap() };
    map.set_road(main, &road).unwrap();
    map.save(dir.join("t.i3d")).unwrap();
    let text = std::fs::read_to_string(dir.join("t.i3d")).unwrap();
    let line = |name: &str| text.lines().find(|l| l.contains(&format!("<Attribute name=\"{name}\""))).unwrap().to_string();
    for name in ["road", "roadToolkit"] {
        assert!(!line(name).contains(['&']), "maskiertes Zeichen: {}", line(name));
        assert_eq!(line(name).matches('"').count(), 6, "{}", line(name));
    }
    let again = open(&dir.join("t.i3d"));
    assert_eq!(again.road_network(), net);
    assert!(again.roads().iter().any(|r| r.road == road));

    // Erste Fassung (JSON mit doppelten Anführungszeichen), im GE gespeichert
    let old = serde_json::to_string(&Road::default()).unwrap();
    let l = line("road");
    let start = l.find("value=\"").unwrap() + 7;
    let broken = text.replace(&l, &format!("{}{old}\"/>", &l[..start]));
    std::fs::write(dir.join("old.i3d"), broken).unwrap();
    std::fs::copy(dir.join("t.i3d.shapes"), dir.join("old.i3d.shapes")).unwrap();
    let mut map = open(&dir.join("old.i3d"));
    assert!(map.roads().iter().any(|r| r.road == Road::default()));
    map.load_heightmap().unwrap();
    map.generate_roads(None, false).unwrap();
    map.save(dir.join("old.i3d")).unwrap();
    assert!(!std::fs::read_to_string(dir.join("old.i3d")).unwrap().contains("&quot;"), "alte Schreibweise bleibt stehen");
}

/// Straßen aus der ersten Fassung hatten „Nicht darstellbar“ nicht; Generieren holt das nach.
#[test]
fn regenerating_hides_the_mesh_of_older_roads() {
    let (_dir, mut map) = make_map("older_roads");
    t_junction(&mut map, 90.0);
    map.generate_roads(None, false).unwrap();
    let node = part(&map, "road01", "surface").unwrap();
    for (name, value) in [("nonRenderable", None), ("clipDistance", Some("700".to_string()))] {
        map.execute(Command::SetAttribute { node, name: name.into(), value }).unwrap();
    }
    map.generate_roads(None, false).unwrap();
    let node = part(&map, "road01", "surface").unwrap();
    assert_eq!(map.attr(node, "nonRenderable").as_deref(), Some("true"));
    assert_eq!(map.attr(node, "clipDistance").as_deref(), Some("700"), "eigene Werte bleiben");
}
