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
    tris.iter().any(|t| opacity(t, &[1.0; 3], q).is_some())
}

/// Belag aller Straßen und Kreuzungen zusammen, wie er im Spiel übereinander liegt.
fn pavement(map: &MapDocument) -> Vec<[Vec3; 3]> {
    layers(map).into_iter().flatten().map(|t| t.0).collect()
}

/// Belag, auch einzelne Lagen einer Kreuzung.
fn is_surface(name: &str) -> bool {
    name.starts_with("surface") || name.starts_with("dirt")
}

type Layer = Vec<([Vec3; 3], [f32; 3])>;

/// Je Belagsfläche die Dreiecke mit Deckkraft an den Ecken.
fn layers(map: &MapDocument) -> Vec<Layer> {
    let groups = map.children(map.roads_root().unwrap());
    groups.into_iter().flat_map(|g| map.children(g)).filter(|&c| is_surface(&map.name(c))).map(|node| {
        let m = map.shape_entity(map.shape_id(node).unwrap()).unwrap().as_mesh().unwrap();
        let colors = m.colors.as_ref().unwrap();
        let alpha: Vec<[f32; 3]> = m.indices.as_u32().chunks(3).map(|t| [0, 1, 2].map(|k| colors[t[k] as usize][3])).collect();
        triangles(map, node).into_iter().zip(alpha).collect()
    }).collect()
}

/// Anteil des Geländes, der bei `q` durchscheint.
fn clear(layers: &[Layer], q: Vec2) -> f32 {
    layers.iter().map(|tris| 1.0 - tris.iter().filter_map(|(t, a)| opacity(t, a, q)).fold(0.0, f32::max)).product()
}

/// Deckkraft des Dreiecks bei `q`, `None` außerhalb.
fn opacity(t: &[Vec3; 3], alpha: &[f32; 3], q: Vec2) -> Option<f32> {
    let [a, b, c] = t.map(|v| Vec2::new(v.x, v.z));
    let area = (b - a).perp_dot(c - a);
    if area.abs() < 1e-5 {
        return None;
    }
    let w = [(c - b).perp_dot(q - b), (a - c).perp_dot(q - c), (b - a).perp_dot(q - a)].map(|v| v / area);
    w.iter().all(|v| *v >= -1e-3).then(|| (0..3).map(|k| w[k] * alpha[k]).sum())
}

#[test]
fn settings_survive_json_save_and_reload() {
    let (dir, mut map) = make_map("json");
    let mut road = traffic_road(RoadKind::Main);
    road.surface = "Größer & \"schöner\" 道".into();
    road.sections.push(Section { kind: SectionKind::Sidewalk { width: 2.0, height: 0.15, paving: COBBLE.into() }, side: Side::Left, from: 0.5, to: 1.5 });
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
        assert_eq!(j[0].label(), "T junction", "{degrees}°");
        assert_eq!(j[0].arms.iter().filter(|a| a.through).count(), 2);
        assert!(j[0].arms.iter().filter(|a| a.through).all(|a| a.road == 0));
        let r = map.generate_roads(None, false).unwrap();
        assert_eq!((r.roads, r.junctions), (2, 1));
        let main = triangles(&map, part(&map, "road01", "surface").unwrap());
        let side = triangles(&map, part(&map, "road02", "surface").unwrap());
        let all = layers(&map);
        // Lückenlos vom Rand der Hauptstraße in die Nebenstraße
        let d = Vec2::from_angle(degrees.to_radians());
        for k in 0..60 {
            let q = d * (k as f32 * 0.5);
            assert!(clear(&all, q) < 0.05, "Loch bei {q} ({degrees}°)");
        }
        let cross = triangles(&map, part(&map, "crossing01", "surface").unwrap());
        assert!(!covers(&main, Vec2::ZERO) && !covers(&side, Vec2::ZERO) && covers(&cross, Vec2::ZERO));
        for t in main.iter().chain(&side).chain(&cross) {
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
        assert_eq!((j.len(), j[0].label()), (1, "X junction"), "{degrees}°");
        map.generate_roads(None, false).unwrap();
        let main = triangles(&map, part(&map, "road01", "surface").unwrap());
        let side = triangles(&map, part(&map, "road02", "surface").unwrap());
        let all = layers(&map);
        for k in -60..60 {
            let q = d * (k as f32 * 0.5);
            assert!(clear(&all, q) < 0.05, "Loch bei {q} ({degrees}°)");
        }
        assert!(!covers(&main, Vec2::ZERO) && !covers(&side, Vec2::ZERO));
        // Eckausrundungen: 8 m Radius, der Mittelpunkt liegt neben beiden Fahrbahnen
        let cross = triangles(&map, part(&map, "crossing01", "surface").unwrap());
        for (a, b) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
            let (main_side, side_side) = (Vec2::Y * a, d.perp() * b);
            let det = main_side.perp_dot(side_side);
            let (u, v) = (3.75 + 8.0, 3.0 + 8.0);
            let centre = Vec2::new(u * side_side.y - v * main_side.y, v * main_side.x - u * side_side.x) / det;
            let inward = -centre.normalize();
            assert!(!covers(&cross, centre + inward * 7.7) && covers(&cross, centre + inward * 8.4), "Ecke bei {centre} ({degrees}°)");
        }
        assert_eq!(traffic_groups(&map).len(), 1);
        // Je Zufahrt drei Ziele
        assert_eq!(map.children(traffic_groups(&map)[0]).len(), 12);
    }
}

fn traffic_groups(map: &MapDocument) -> Vec<NodeId> {
    let Some(t) = map.traffic_system() else { return vec![] };
    map.children(t).into_iter().filter(|&c| map.tag(c) == "TransformGroup" && map.name(c) != "parkedCars").collect()
}

/// Alle Verkehrs-Splines: Name, Punkte.
fn lanes(map: &MapDocument) -> HashMap<String, Vec<Vec3>> {
    let t = map.traffic_system().unwrap();
    map.subtree(t).iter().filter_map(|&n| Some((map.name(n), map.spline(n)?.points.iter().map(|&p| Vec3::from(p)).collect()))).collect()
}

/// Jedes Spline-Ende ist entweder ein Straßenende oder deckt sich mit einem Anfang.
fn check_traffic(map: &MapDocument, open_ends: usize) {
    // Die letzte Gruppe hält das Spiel für Parkplätze, egal wie sie heißt
    if let Some(system) = map.traffic_system() {
        assert_eq!(map.children(system).last().map(|&n| map.name(n)).as_deref(), Some("parkedCars"));
    }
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
        j.set_arm(ArmSettings { road, forward, left: true, right: true, length: 30.0, ..Default::default() });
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

/// Engster Radius eines Verlaufs von oben.
fn tightest(p: &[Vec3]) -> f32 {
    let p: Vec<Vec2> = p.iter().map(|v| Vec2::new(v.x, v.z)).collect();
    p.windows(3).map(|w| {
        let (a, b, c) = (w[1] - w[0], w[2] - w[1], w[2] - w[0]);
        a.length() * b.length() * c.length() / (2.0 * a.perp_dot(b).abs()).max(1e-6)
    }).fold(f32::MAX, f32::min)
}

/// Nutzerwunsch 2026-12-28: Bei großer Eckausrundung fuhr der Verkehr trotzdem enge Bögen.
#[test]
fn traffic_turns_follow_wide_corners() {
    for (degrees, radius, turn_lanes) in [(90.0, 6.0, false), (90.0, 12.0, false), (90.0, 12.0, true), (90.0, 25.0, false), (70.0, 12.0, false)] {
        let (_, mut map) = make_map("wide");
        t_junction(&mut map, degrees);
        let mut j = map.road_junctions().remove(0).settings;
        j.radius = radius;
        if turn_lanes {
            for (road, forward) in [(1, true), (1, false), (2, true)] {
                j.set_arm(ArmSettings { road, forward, left: true, right: true, length: 25.0, ..Default::default() });
            }
        }
        let mut net = map.road_network();
        net.set_junction(j);
        map.set_road_network(&net).unwrap();
        map.generate_roads(None, true).unwrap();
        check_traffic(&map, 3);
        let all = layers(&map);
        let l = lanes(&map);
        let turns: Vec<_> = l.iter().filter(|(n, p)| {
            let k = p.len() - 1;
            n.contains("crossroads") && (p[1] - p[0]).normalize().dot((p[k] - p[k - 1]).normalize()) < 0.7
        }).collect();
        assert_eq!(turns.len(), 4, "{degrees}° {radius} m");
        for (n, p) in turns {
            let r = tightest(p);
            // An schrägen Einmündungen begrenzt der Abstand zur Wartelinie den Bogen
            let least = radius.min(15.0) * if degrees == 90.0 { 0.95 } else { 0.75 };
            assert!(r > least, "{n}: {r} m statt {radius} m ({degrees}°, Streifen {turn_lanes})");
            // Der Bogen bleibt mit halber Fahrzeugbreite auf der Fahrbahn und auf ihrer Höhe
            for q in p.iter() {
                let flat = Vec2::new(q.x, q.z);
                for d in [Vec2::ZERO, Vec2::X, Vec2::Y, -Vec2::X, -Vec2::Y] {
                    assert!(clear(&all, flat + d) < 0.5, "{n} neben der Fahrbahn bei {q}");
                }
                let up = q.y - map.terrain_height_at(q.x, q.z).unwrap();
                assert!((0.0..0.35).contains(&up), "{n} {up:.2} m über dem Gelände bei {q}");
            }
        }
    }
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

/// Wunsch: Die Mittelinsel soll sich auch frei lassen, um sie selbst zu bebauen. Was dort entsteht, bleibt beim Generieren.
#[test]
fn free_centre_island_belongs_to_the_user() {
    let (_, mut map) = make_map("free_island");
    t_junction(&mut map, 90.0);
    let mut j = map.road_junctions().remove(0).settings;
    (j.kind, j.island, j.ring_radius) = (JunctionKind::Roundabout, CentreIsland::Free, 24.0);
    let mut net = map.road_network();
    net.set_junction(j.clone());
    map.set_road_network(&net).unwrap();
    let plant = |map: &MapDocument, x: f32, z: f32| map.plane(4).unwrap().get(((x + 256.0) * 2.0) as usize, ((z + 256.0) * 2.0) as usize);
    let height = |map: &MapDocument, x: f32, z: f32| map.terrain_height_at(x, z).unwrap();
    let natural = height(&map, 0.0, 0.0);
    map.generate_roads(None, true).unwrap();
    let ring = group(&map, "roundabout01").expect("Kreisverkehr");
    let parts = |map: &MapDocument, g| map.children(g).into_iter().map(|c| map.name(c).to_string()).collect::<Vec<_>>();
    assert!(!parts(&map, ring).contains(&"island".to_string()), "{:?}", parts(&map, ring));
    assert_ne!(plant(&map, 0.0, 0.0), 0, "Foliage in der Mitte bleibt");
    assert_eq!(plant(&map, 0.0, 20.0), 0, "Foliage auf dem Ring ist weg");
    assert!((height(&map, 0.0, 0.0) - natural).abs() < 0.01, "Gelände in der Mitte bleibt");
    let level = height(&map, 0.0, 20.0);
    for a in 0..24 {
        let q = Vec2::from_angle(a as f32 * 0.2618);
        for r in [17.5, 20.0, 23.0] {
            assert!((height(&map, q.x * r, q.y * r) - level).abs() < 0.05, "Ring uneben bei {q} · {r}");
        }
    }

    assert_eq!(map.generate_roads(None, true).unwrap().heights, 0, "zweites Generieren");
    // Hügel in der Mitte: weder „verändert“ noch beim nächsten Generieren weg, auch wenn das Gelände neu geformt wird
    map.edit_heights("Hügel", [250, 250, 13, 13], |g, _| {
        for y in 252..=260 {
            for x in 252..=260 {
                g.data[y * 513 + x] += 1500;
            }
        }
    }).unwrap();
    let hill = height(&map, 0.0, 0.0);
    assert!(hill > natural + 4.0);
    assert!(map.road_ground_preview().pending.is_empty(), "wartet");
    assert_eq!(map.generate_roads(None, true).unwrap().heights, 0);
    assert_eq!(group(&map, "roundabout01"), Some(ring), "derselbe Kreisel");
    for r in map.roads() {
        let mut road = r.road.clone();
        road.ground.shoulder += 1.0;
        map.set_road(r.node, &road).unwrap();
    }
    assert!(map.generate_roads(None, true).unwrap().heights > 0);
    assert!((height(&map, 0.0, 0.0) - hill).abs() < 0.01, "Hügel bleibt");
    assert!((height(&map, 0.0, 20.0) - level).abs() < 0.05, "Ring bleibt auf seiner Höhe");
    assert_ne!(plant(&map, 0.0, 0.0), 0);

    // Wieder gepflastert: Mesh kommt zurück, das Gelände darunter wird eben
    j.island = CentreIsland::Paved;
    net = map.road_network();
    net.set_junction(j);
    map.set_road_network(&net).unwrap();
    map.generate_roads(None, true).unwrap();
    assert!(parts(&map, ring).contains(&"island".to_string()));
    assert!((height(&map, 0.0, 0.0) - level).abs() < 0.05);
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
    while map.undo_label() == Some("Generate roads") {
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
        Section { kind: SectionKind::Sidewalk { width: 2.0, height: 0.15, paving: SLABS.into() }, side: Side::Right, from: t(-60.0), to: t(60.0) },
        Section { kind: rail, side: Side::Left, from: t(-100.0), to: t(-50.0) },
        Section { kind: SectionKind::Posts { offset: 0.6, spacing: 25.0, closer_in_curves: true, model: "post/post.i3d".into() }, side: Side::Both, from: t(-150.0), to: t(150.0) },
        Section { kind: SectionKind::Island { width: 2.5, taper: 15.0, raised: true, paving: SLABS.into() }, side: Side::Both, from: t(80.0), to: t(140.0) },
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
    assert_eq!((j.len(), j[0].label()), (1, "Approach"));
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
    road.sections.push(Section { kind: SectionKind::Sidewalk { width: 2.0, height: 0.15, paving: SLABS.into() }, side: Side::Left, from: 1.25, to: 1.75 });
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
    road.sections.push(Section { kind: SectionKind::Island { width: 3.0, taper: 15.0, raised: false, paving: SLABS.into() }, side: Side::Both, from: 0.1, to: 0.7 });
    map.set_road(main, &road).unwrap();
    let mut net = map.road_network();
    let j = map.road_junctions()[0].clone();
    let mut settings = scene::roads::Junction { control: Control::Stop, ..j.settings.clone() };
    for forward in [true, false] {
        settings.set_arm(ArmSettings { road: road.id, forward, left: true, right: true, length: 25.0, ..Default::default() });
    }
    net.set_junction(settings);
    map.set_road_network(&net).unwrap();
    map.generate_roads(None, false).unwrap();
    let mut checked = 0;
    for name in ["road01", "road02", "crossing01"] {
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

/// Hügeliges Gelände: Eine Glättung verändert hier sichtbar die Höhe.
fn make_hilly(name: &str) -> (PathBuf, MapDocument) {
    let (dir, mut map) = make_map(name);
    map.edit_heights("Hügel", [0, 0, 513, 513], |g, _| {
        for y in 0..513 {
            for x in 0..513 {
                let h = 60.0 + 4.0 * (x as f32 * 0.09).sin() + 3.0 * (y as f32 * 0.07).cos();
                g.data[y * 513 + x] = (h / 255.0 * 65535.0) as u16;
            }
        }
    }).unwrap();
    (dir, map)
}

fn heights(map: &MapDocument) -> Vec<u16> {
    map.heightmap().unwrap().data.clone()
}

/// Bugreport: „Wenn ich 100 Mal auf Generieren klicke, habe ich auf einmal eine richtige Schneise an der Straße.“
#[test]
fn generating_again_leaves_the_terrain_alone() {
    let (dir, mut map) = make_hilly("again");
    let (main, _) = t_junction(&mut map, 70.0);
    map.create_road(&line(&[[80.0, 3.0], [90.0, -60.0], [100.0, -150.0]]), &traffic_road(RoadKind::Side)).unwrap();
    let mut j = map.road_junctions().into_iter().find(|j| j.pos.x > 40.0).unwrap().settings;
    j.kind = JunctionKind::Roundabout;
    let mut net = map.road_network();
    net.set_junction(j);
    map.set_road_network(&net).unwrap();
    map.generate_roads(None, true).unwrap();
    let first = heights(&map);
    for _ in 0..5 {
        map.generate_roads(None, true).unwrap();
        map.generate_roads(Some(&[main]), true).unwrap();
    }
    let worst = first.iter().zip(heights(&map)).map(|(a, b)| a.abs_diff(b)).max().unwrap();
    assert_eq!(worst, 0, "Gelände wandert um {:.2} m", f32::from(worst) / 257.0);
    // Auch nach Speichern und Laden
    map.save(dir.join("t.i3d")).unwrap();
    let mut map = open(&dir.join("t.i3d"));
    map.load_heightmap().unwrap();
    map.generate_roads(None, true).unwrap();
    assert!(heights(&map) == first);
}

/// Bugreport: Rechtsabbieger nur auf einer Seite rissen neben der Einmündung ein Loch in die Fahrbahn.
#[test]
fn one_sided_turn_lanes_leave_no_hole() {
    // (Rechts auf Zufahrt mit Rechtsabbieger, Links gegenüber), beide Spline-Richtungen der Hauptstraße
    for (flip, left) in [(false, false), (false, true), (true, false), (true, true)] {
        for degrees in [60.0, 90.0, 120.0] {
            let (_, mut map) = make_map("one_sided");
            let x = if flip { -1.0 } else { 1.0 };
            map.create_road(&line(&[[-160.0 * x, 0.0], [-50.0 * x, 0.0], [50.0 * x, 0.0], [160.0 * x, 0.0]]), &traffic_road(RoadKind::Main)).unwrap();
            let d = Vec2::from_angle(f32::to_radians(degrees));
            map.create_road(&line(&[d * 3.0, d * 40.0, d * 90.0].map(|v| v.to_array())), &traffic_road(RoadKind::Side)).unwrap();
            let info = map.road_junctions().remove(0);
            let mut s = info.settings.clone();
            for (i, a) in info.arms.iter().enumerate().filter(|(_, a)| a.through) {
                s.set_arm(ArmSettings { road: a.road_id, forward: a.out > 0.0, left: left && info.has_turn(i, Turn::Left), right: info.has_turn(i, Turn::Right), length: 30.0, ..Default::default() });
            }
            let mut net = map.road_network();
            net.set_junction(s);
            map.set_road_network(&net).unwrap();
            map.generate_roads(None, false).unwrap();
            let all = pavement(&map);
            // Quer über die Einmündung: von der Hauptstraße lückenlos in die Nebenstraße
            for k in -5..=5 {
                for z in 0..40 {
                    let q = d.perp() * (k as f32 * 0.5) + d * (z as f32 * 0.5);
                    assert!(covers(&all, q), "Loch bei {q} (flip {flip}, links {left}, {degrees}°)");
                }
            }
        }
    }
}

/// Bugreport: Die Leitplanke zog quer durch fremde Teile der Texturatlanten.
#[test]
fn guardrails_stay_on_clean_metal() {
    let (_, mut map) = make_map("rail_texture");
    let mut road = Road::default();
    road.sections.push(Section { kind: SectionKind::guardrail(), side: Side::Right, from: 0.1, to: 1.9 });
    map.create_road(&line(&[[-80.0, 0.0], [0.0, 0.0], [80.0, 20.0]]), &road).unwrap();
    map.generate_roads(None, false).unwrap();
    let m = map.shape_entity(map.shape_id(part(&map, "road01", "guardrail01").unwrap()).unwrap()).unwrap().as_mesh().unwrap();
    for uv in m.uvs[0].as_ref().unwrap() {
        let (u, v) = (uv[0], 1.0 - uv[1]);
        assert!((0.0..=0.6).contains(&u) && (0.49..=0.74).contains(&v), "UV {u} {v} liegt neben dem Blech");
    }
}

/// Bugreport: Das Pflaster der Mittelinsel lief zur Mitte hin zusammen.
#[test]
fn centre_island_paving_is_not_distorted() {
    let (_, mut map) = make_map("island_texture");
    t_junction(&mut map, 90.0);
    let mut j = map.road_junctions().remove(0).settings;
    j.kind = JunctionKind::Roundabout;
    let mut net = map.road_network();
    net.set_junction(j);
    map.set_road_network(&net).unwrap();
    map.generate_roads(None, false).unwrap();
    let node = part(&map, "roundabout01", "island").unwrap();
    let m = map.shape_entity(map.shape_id(node).unwrap()).unwrap().as_mesh().unwrap();
    let uvs = m.uvs[0].as_ref().unwrap();
    let mut area = 0.0;
    for t in m.indices.as_u32().chunks(3) {
        let i = [t[0] as usize, t[1] as usize, t[2] as usize];
        let p = i.map(|i| Vec3::from(m.positions[i]));
        let uv = i.map(|i| Vec2::from(uvs[i]));
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        // Nur die Pflasterfläche innerhalb des Bordsteins
        if n.y < n.length() * 0.9 || n.length() < 1e-3 || p.iter().any(|v| Vec2::new(v.x, v.z).length() > 8.0) {
            continue;
        }
        area += n.y * 0.5;
        let density = (uv[1] - uv[0]).perp_dot(uv[2] - uv[0]).abs() / n.y;
        assert!((density * 13.6 * 13.6 - 1.0).abs() < 0.15, "Dichte {density} bei {}", p[0]);
    }
    assert!(area > 100.0, "{area}");
}

/// Bugreport: Mit Links- und Rechtsabbieger an der T-Kreuzung fehlte der Pfeil nach rechts.
#[test]
fn both_lanes_of_the_stem_get_arrows() {
    let arrows = |left: bool, right: bool| {
        let (_, mut map) = make_map("arrows");
        t_junction(&mut map, 90.0);
        let mut j = map.road_junctions().remove(0).settings;
        j.set_arm(ArmSettings { road: 2, forward: true, left, right, length: 35.0, ..Default::default() });
        let mut net = map.road_network();
        net.set_junction(j);
        map.set_road_network(&net).unwrap();
        map.generate_roads(None, false).unwrap();
        let mut tris = triangles(&map, part(&map, "road02", "markings").unwrap());
        tris.extend(triangles(&map, part(&map, "crossing01", "markings").unwrap()));
        // Pfeilspitzen von Abbiegepfeilen nach Zeichen 297, nach West (links... rechts) getrennt
        let tip = |t: &[Vec3; 3]| {
            let area = (t[1] - t[0]).cross(t[2] - t[0]).y * 0.5;
            ((area - 0.44).abs() < 0.005).then(|| (t[0] + t[1] + t[2]) / 3.0)
        };
        tris.iter().filter_map(tip).map(|p| p.x).collect::<Vec<f32>>()
    };
    // Verkehr zur Kreuzung fährt nach −z: rechts ist Osten (+x)
    let both = arrows(true, true);
    assert!(both.iter().any(|x| *x < 0.0) && both.iter().any(|x| *x > 2.5), "{both:?}");
    assert_eq!(both.len(), 4, "je Streifen zwei Pfeile: {both:?}");
    assert!(arrows(false, false).is_empty());
}

/// Höhe der obersten Fläche bei `q`.
fn walk_top(map: &MapDocument, node: NodeId, q: Vec2) -> Option<f32> {
    let at = |t: &[Vec3; 3]| {
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        (n.y.abs() > 1e-4).then(|| t[0].y - (n.x * (q.x - t[0].x) + n.z * (q.y - t[0].z)) / n.y)
    };
    triangles(map, node).iter().filter(|t| covers(&[**t], q)).filter_map(at).reduce(f32::max)
}

/// Gehweg an der Hauptstraße: läuft an der Einmündung um beide Ecken in die Nebenstraße.
#[test]
fn sidewalks_run_around_the_corner() {
    let setup = |edit: &dyn Fn(&mut Junction), side_walk: bool| {
        let (_, mut map) = make_map("walk_corner");
        let (main, side) = t_junction(&mut map, 90.0);
        let walk = |from: f32, to: f32, side: Side| Section { kind: SectionKind::sidewalk(), side, from, to };
        let mut road = map.road(main).unwrap();
        road.sections.push(walk(0.5, 2.5, Side::Right));
        map.set_road(main, &road).unwrap();
        if side_walk {
            let mut road = map.road(side).unwrap();
            road.sections.push(walk(0.0, 1.5, Side::Both));
            map.set_road(side, &road).unwrap();
        }
        let mut j = map.road_junctions().remove(0).settings;
        edit(&mut j);
        let mut net = map.road_network();
        net.set_junction(j);
        map.set_road_network(&net).unwrap();
        map.generate_roads(None, true).unwrap();
        map
    };
    // Mitte der Eckbögen (Radius 8): 3 m halbe Nebenstraße, 3,75 m halbe Hauptstraße
    let on_arc = |sign: f32, k: usize| {
        let a = (k as f32 * 10.0).to_radians();
        Vec2::new(sign * (11.0 - 7.1 * a.cos()), 11.75 - 7.1 * a.sin())
    };
    let map = setup(&|_| {}, false);
    assert_eq!(map.road_junctions()[0].corners.len(), 2);
    let node = part(&map, "road01", "sidewalk01").unwrap();
    for sign in [-1.0, 1.0] {
        for k in 0..=9 {
            let q = on_arc(sign, k);
            let top = walk_top(&map, node, q).unwrap_or_else(|| panic!("Lücke bei {q}"));
            let ground = map.terrain_height_at(q.x, q.y).unwrap();
            assert!((top - ground - 0.15).abs() < 0.09, "{q}: {top} über {ground}");
        }
        assert!(walk_top(&map, node, Vec2::new(sign * 3.9, 15.0)).is_some());
        assert!(walk_top(&map, node, Vec2::new(sign * 3.9, 18.5)).is_none(), "nach 6 m zu Ende");
    }
    assert!((4..12).all(|z| walk_top(&map, node, Vec2::new(0.0, z as f32)).is_none()), "Einmündung bleibt frei");

    let map = setup(&|j| j.walk_length = 20.0, false);
    assert!(walk_top(&map, part(&map, "road01", "sidewalk01").unwrap(), Vec2::new(3.9, 28.0)).is_some());
    let map = setup(&|j| j.walk = false, false);
    assert!(walk_top(&map, part(&map, "road01", "sidewalk01").unwrap(), on_arc(1.0, 4)).is_none());
    // Nur eine Ecke abgeschaltet
    let key = setup(&|_| {}, false).road_junctions()[0].corners.iter().find(|c| c.key.contains(&(1, true))).unwrap().key;
    let map = setup(&|j| j.walk_off = vec![[key[1], key[0]]], false);
    let node = part(&map, "road01", "sidewalk01").unwrap();
    assert!(walk_top(&map, node, on_arc(1.0, 4)).is_none() && walk_top(&map, node, on_arc(-1.0, 4)).is_some());

    // Beide Straßen mit Gehweg: durchgehend in voller Höhe, ohne Rampe und ohne doppelte Fläche in der Ecke
    let map = setup(&|_| {}, true);
    let parts = [("road01", "sidewalk01"), ("road02", "sidewalk01")].map(|(r, p)| part(&map, r, p).unwrap());
    for z in 5..40 {
        let q = Vec2::new(3.9, 9.0 + z as f32);
        let top = parts.iter().filter_map(|&n| walk_top(&map, n, q)).fold(f32::MIN, f32::max);
        assert!((top - map.terrain_height_at(q.x, q.y).unwrap() - 0.15).abs() < 0.06, "{q}: {top} über {:?}", (-3..=3).map(|k| map.terrain_height_at(q.x, q.y + k as f32)).collect::<Vec<_>>());
    }
    assert!(walk_top(&map, parts[1], on_arc(1.0, 6)).is_none());
}

#[test]
fn sidewalks_run_around_a_roundabout() {
    let (_, mut map) = make_map("walk_ring");
    let (main, _) = t_junction(&mut map, 90.0);
    let mut road = map.road(main).unwrap();
    road.sections.push(Section { kind: SectionKind::sidewalk(), side: Side::Left, from: 0.3, to: 2.7 });
    map.set_road(main, &road).unwrap();
    let mut j = map.road_junctions().remove(0).settings;
    j.kind = JunctionKind::Roundabout;
    let mut net = map.road_network();
    net.set_junction(j);
    map.set_road_network(&net).unwrap();
    map.generate_roads(None, true).unwrap();
    let node = part(&map, "road01", "sidewalk01").unwrap();
    // Nordseite (−z): am Außenrand des Rings (16 m) entlang
    for k in -5..=5 {
        let q = Vec2::from_angle((-90.0 + k as f32 * 8.0).to_radians()) * 16.9;
        assert!(walk_top(&map, node, q).is_some(), "Lücke bei {q}");
    }
    assert!(walk_top(&map, node, Vec2::new(12.0, 12.0)).is_none(), "nur auf der Seite mit Gehweg");
}

/// Die Vorschau zeigt genau das, was „Generieren“ setzt, und ändert selbst nichts.
#[test]
fn ground_preview_matches_generating() {
    let (_, mut map) = make_hilly("preview");
    let (main, side) = t_junction(&mut map, 80.0);
    // Volles Raster: Sonst entscheidet der letzte Zentimeter, welche Ecken entfallen, und die Netze sind nicht vergleichbar
    let mut net = map.road_network();
    net.blending.detail = 0.0;
    map.set_road_network(&net).unwrap();
    let before = heights(&map);
    let preview = map.road_ground_preview();
    assert_eq!(preview.pending, vec![main, side]);
    assert!(preview.heights.len() > 1000);
    assert_eq!(map.road_overview().pending, preview.pending);
    // Die Meshes der Live-Vorschau liegen schon auf der späteren Höhe
    map.generate_roads(None, false).unwrap();
    assert!(heights(&map) == before);
    let node = part(&map, "road01", "surface").unwrap();
    let mesh = triangles(&map, node);
    map.generate_roads(None, true).unwrap();
    let after = heights(&map);
    for (i, (a, b)) in before.iter().zip(&after).enumerate() {
        assert!(preview.heights.get(&i).unwrap_or(a).abs_diff(*b) <= 3, "Texel {i}");
    }
    for (a, b) in mesh.iter().flatten().zip(triangles(&map, node).iter().flatten()) {
        assert!(a.distance(*b) < 0.02);
    }
    assert_eq!(map.road_ground_preview(), GroundPreview::default());

    // Nur was das Gelände betrifft, macht ein neues Generieren nötig
    let mut road = map.road(main).unwrap();
    road.lines.width = 0.2;
    map.set_road(main, &road).unwrap();
    assert!(map.road_ground_preview().pending.is_empty());
    road.width = 9.0;
    map.set_road(main, &road).unwrap();
    assert!(map.road_ground_preview().pending.contains(&main));
    map.generate_roads(Some(&[main]), true).unwrap();
    assert_eq!(map.road_ground_preview(), GroundPreview::default(), "Nachbarn an der Kreuzung ziehen mit");
}

/// Glättung lässt sich nach dem Generieren noch ändern: Grundlage bleibt das ursprüngliche Gelände.
#[test]
fn settings_can_be_tried_out_repeatedly() {
    let build = |steps: &[f32]| {
        let (_, mut map) = make_hilly("try");
        let node = map.create_road(&line(&[[-150.0, 0.0], [0.0, 5.0], [150.0, 0.0]]), &Road::default()).unwrap();
        for &smoothing in steps {
            let mut r = map.road(node).unwrap();
            r.ground.smoothing = smoothing;
            map.set_road(node, &r).unwrap();
            map.generate_roads(None, true).unwrap();
        }
        [-120.0, -60.0, 0.0, 60.0, 120.0].map(|x| map.terrain_height_at(x, map.road_path(node).unwrap().project(Vec2::new(x, 0.0)).1).unwrap())
    };
    let (once, often) = (build(&[10.0]), build(&[10.0, 40.0, 5.0, 60.0, 10.0]));
    assert!(once.iter().zip(&often).all(|(a, b)| (a - b).abs() < 0.03), "{once:?} {often:?}");
}

/// Wer das Gelände nach dem Generieren von Hand ändert, bekommt eine Straße, die dem neuen Gelände folgt.
#[test]
fn sculpted_terrain_is_followed() {
    let (_, mut map) = make_map("sculpt");
    let node = map.create_road(&line(&[[-150.0, 0.0], [0.0, 0.0], [150.0, 0.0]]), &Road::default()).unwrap();
    map.generate_roads(None, true).unwrap();
    let before = map.terrain_height_at(50.0, 0.0).unwrap();
    map.edit_heights("Hügel", [256, 200, 100, 112], |g, [x, y, w, h]| {
        for (i, j) in (y..y + h).flat_map(|j| (x..x + w).map(move |i| (i, j))) {
            g.data[j * g.width + i] += 1285; // 5 m
        }
    }).unwrap();
    assert_eq!(map.road_ground_preview().pending, vec![node]);
    map.generate_roads(None, true).unwrap();
    let now = map.terrain_height_at(50.0, 0.0).unwrap();
    assert!((now - before - 5.0).abs() < 0.3, "{before} → {now}");
    assert!(map.road_ground_preview().pending.is_empty());
}

/// Eigenes Pflaster für Gehweg und Mittelinsel.
#[test]
fn own_paving_gets_its_own_material() {
    let (_, mut map) = make_map("paving");
    let (main, _) = t_junction(&mut map, 90.0);
    map.set_road_paving(&Surface { name: "Roter Klinker".into(), diffuse: "tex/klinker_diffuse.png".into(), road: [0.0, 1.0], repeat: 2.0, horizontal: false, ..Default::default() }).unwrap();
    let mut road = map.road(main).unwrap();
    road.sections.push(Section { kind: SectionKind::Sidewalk { width: 2.0, height: 0.12, paving: "Roter Klinker".into() }, side: Side::Left, from: 0.5, to: 2.0 });
    map.set_road(main, &road).unwrap();
    map.generate_roads(None, false).unwrap();
    let texture = |map: &MapDocument| {
        let id: u32 = map.attr(part(map, "road01", "sidewalk01").unwrap(), "materialIds").unwrap().parse().unwrap();
        let m = map.materials().into_iter().find(|m| m.material_id == id).unwrap().clone();
        let file: u32 = map.document().get(map.document().find(m.node, "Texture").unwrap(), "fileId").unwrap().parse().unwrap();
        (m.name.clone(), map.file(file).unwrap().filename.clone())
    };
    assert_eq!(texture(&map).1, "tex/klinker_diffuse.png");
    let name = texture(&map).0;
    map.set_road_paving(&Surface { diffuse: "tex/neu_diffuse.png".into(), ..map.road_network().paving("Roter Klinker") }).unwrap();
    assert_eq!(texture(&map), (name, "tex/neu_diffuse.png".into()));
    // Namen der ersten Fassung
    assert_eq!((map.road_network().paving("Slabs").name.as_str(), map.road_network().paving("Cobble").name.as_str()), (SLABS, COBBLE));
}

#[test]
fn new_roads_carry_traffic_except_tracks() {
    assert_eq!(RoadKind::ALL.map(|k| Road::preset(k, 2).traffic), [true, true, false]);
}

/// Bugreport (Bild): Buckel in der Fahrbahn an der Einmündung, wenn die durchgehende Straße Gefälle hat.
#[test]
fn mouths_follow_the_slope_of_the_through_road() {
    for kind in [RoadKind::Main, RoadKind::Side] {
        let (_, mut map) = make_map("mouth_slope");
        // Durchgehende Straße den Hang hinauf (6 %), Einmündung quer dazu
        map.create_road(&line(&[[0.0, -160.0], [0.0, -50.0], [0.0, 50.0], [0.0, 160.0]]), &Road::preset(RoadKind::Main, 2)).unwrap();
        map.create_road(&line(&[[3.0, 0.0], [40.0, 0.0], [120.0, 0.0]]), &Road::preset(kind, 2)).unwrap();
        map.generate_roads(None, true).unwrap();
        let h = |x: f32, z: f32| map.terrain_height_at(x, z).unwrap();
        for z in -20..=20 {
            let row: Vec<f32> = (-3..=3).map(|x| h(x as f32, z as f32)).collect();
            assert!(row.iter().all(|v| (v - row[3]).abs() < 0.06), "{kind:?}: Hauptstraße bei z={z} quer uneben: {row:?}");
        }
        for z in -9..=9i32 {
            for x in 2..20i32 {
                let step = (h(x as f32 + 1.0, z as f32) - h(x as f32, z as f32)).abs();
                // Außerhalb der Ausrundung liegt Böschung
                if x < 6 || z.abs() <= 3 {
                    assert!(step < 0.16, "{kind:?}: Stufe von {step:.2} m bei {x}/{z}");
                }
            }
        }
    }
}

/// Bugreport (Bild): Gruben und Spitzen neben der Kreuzung. Das Ende der Nebenstraße formte auch die Gegenseite.
#[test]
fn ground_beside_a_junction_has_no_cliffs() {
    for (degrees, both) in [(90.0, false), (65.0, true), (110.0, true)] {
        let (_, mut map) = make_map("cliffs");
        // 6 % Hang quer zur Hauptstraße, dazu Gehweg an der Hauptstraße
        let (main, _) = t_junction(&mut map, degrees);
        let mut road = map.road(main).unwrap();
        road.sections.push(Section { kind: SectionKind::sidewalk(), side: Side::Both, from: 0.5, to: 2.5 });
        map.set_road(main, &road).unwrap();
        if both {
            let mut j = map.road_junctions().remove(0).settings;
            for (road, forward) in [(1, true), (1, false), (2, true)] {
                j.set_arm(ArmSettings { road, forward, left: true, right: true, length: 30.0, ..Default::default() });
            }
            let mut net = map.road_network();
            net.set_junction(j);
            map.set_road_network(&net).unwrap();
        }
        map.generate_roads(None, true).unwrap();
        let h = |x: i32, z: i32| map.terrain_height_at(x as f32, z as f32).unwrap();
        for (x, z) in (-60..60).flat_map(|x| (-40..60).map(move |z| (x, z))) {
            let step = (h(x + 1, z) - h(x, z)).abs().max((h(x, z + 1) - h(x, z)).abs());
            // Eine Böschung im Winkel zwischen zwei Straßen darf steil sein (bis 27°), der Fehler waren Kanten von 1 m
            assert!(step < 0.5, "Stufe von {step:.2} m bei {x}/{z} ({degrees}°, {both})");
        }
    }
}

/// Bugreport (Bild): In der Kurve klaffte zwischen Hauptstraße und Einmündung ein Spalt, und die Randlinie der
/// Nebenstraße lief ein Stück in die Hauptstraße hinein.
#[test]
fn mouths_fit_a_curved_through_road() {
    const RADIUS: f32 = 70.0;
    for (bend, lanes) in [(1.0, true), (-1.0, true), (1.0, false), (-1.0, false)] {
        let (_, mut map) = make_map("curved_mouth");
        let centre = Vec2::new(0.0, RADIUS * bend);
        let arc: Vec<[f32; 2]> = (-8..=8).map(|k| (centre - Vec2::from_angle(k as f32 * 0.15).perp() * RADIUS * bend).to_array()).collect();
        let main = Road { sections: vec![], ..traffic_road(RoadKind::Main) };
        let half = main.width * 0.5;
        map.create_road(&line(&arc), &main).unwrap();
        map.create_road(&line(&[[0.0, 3.0], [2.0, 40.0], [2.0, 60.0]]), &traffic_road(RoadKind::Side)).unwrap();
        let info = map.road_junctions().remove(0);
        if lanes {
            let mut s = info.settings.clone();
            for (i, a) in info.arms.iter().enumerate().filter(|(_, a)| a.through) {
                s.set_arm(ArmSettings { road: a.road_id, forward: a.out > 0.0, left: info.has_turn(i, Turn::Left), right: info.has_turn(i, Turn::Right), length: 30.0, ..Default::default() });
            }
            let mut net = map.road_network();
            net.set_junction(s);
            map.set_road_network(&net).unwrap();
        }
        map.generate_roads(None, false).unwrap();
        let all = layers(&map);
        for x in -11..=11 {
            for z in 0..60 {
                let q = Vec2::new(x as f32 * 0.2, z as f32 * 0.2);
                let gap = clear(&all, q);
                assert!(gap < 0.05, "Loch bei {q}: {gap:.2} durchsichtig (Bogen {bend}, Abbieger {lanes})");
            }
        }
        if !lanes {
            for v in triangles(&map, part(&map, "road02", "markings").unwrap()).iter().flatten() {
                let off = (Vec2::new(v.x, v.z).distance(centre) - RADIUS).abs();
                assert!(off > half - 0.4, "Linie der Nebenstraße {:.2} m in der Hauptstraße bei {v} (Bogen {bend})", half - off);
            }
        }
    }
}

/// Kreuzung mit einstellbaren Zufahrten; liefert die Map nach dem Generieren.
fn junction_map(name: &str, degrees: f32, side: RoadKind, change: impl Fn(&mut scene::roads::Junction, &JunctionInfo)) -> MapDocument {
    let (_, mut map) = make_map(name);
    let (_, node) = t_junction(&mut map, degrees);
    map.set_road(node, &Road { id: 2, ..traffic_road(side) }).unwrap();
    let info = map.road_junctions().remove(0);
    let mut j = info.settings.clone();
    change(&mut j, &info);
    let mut net = map.road_network();
    net.set_junction(j);
    map.set_road_network(&net).unwrap();
    map.generate_roads(None, false).unwrap();
    map
}

/// Alle Linien von Straßen und Kreuzungen.
fn markings(map: &MapDocument) -> Vec<[Vec3; 3]> {
    let groups = map.children(map.roads_root().unwrap());
    groups.into_iter().flat_map(|g| map.children(g)).filter(|&c| map.name(c) == "markings").flat_map(|c| triangles(map, c)).collect()
}

/// Bugreport (Bild): Randlinien hörten vor der Einmündung auf, statt in einer Rundung in die andere Straße zu laufen.
#[test]
fn edge_lines_run_around_the_corner() {
    for degrees in [60.0f32, 90.0, 120.0] {
        for lanes in [false, true] {
            let map = junction_map("edge_lines", degrees, RoadKind::Main, |j, info| {
                for (i, a) in info.arms.iter().enumerate().filter(|_| lanes) {
                    j.set_arm(ArmSettings { road: a.road_id, forward: a.out > 0.0, left: info.has_turn(i, Turn::Left), right: info.has_turn(i, Turn::Right), ..Default::default() });
                }
            });
            // Von der Hauptstraße aus der Linie folgen: jeder Schritt findet den nächsten
            let tris = markings(&map);
            let d = Vec2::from_angle(degrees.to_radians());
            for sign in [-1.0f32, 1.0] {
                let mut q = Vec2::new(sign * 80.0, 3.75 - 0.375);
                assert!(covers(&tris, q), "keine Randlinie bei {q}");
                let mut dir = Vec2::new(-sign, 0.0);
                let mut steps = 0;
                // Bis weit in die Nebenstraße
                while q.dot(d) < 70.0 || q.perp_dot(d).abs() > 5.0 {
                    let next = (-12..=12).map(|k| if k % 2 == 0 { k / 2 } else { -(k + 1) / 2 }).map(|k| Vec2::from_angle(k as f32 * 0.05).rotate(dir)).find(|v| covers(&tris, q + *v * 0.4));
                    let Some(v) = next else { panic!("Randlinie reißt bei {q} ab ({degrees}°, Seite {sign}, Abbieger {lanes})") };
                    // Auf die Mitte der Linie zurück
                    let at = q + v * 0.4;
                    let across: Vec<f32> = (-10..=10).map(|k| k as f32 * 0.02).filter(|k| covers(&tris, at + v.perp() * *k)).collect();
                    let to = at + v.perp() * (across.iter().sum::<f32>() / across.len() as f32);
                    dir = (dir + (to - q).normalize()).normalize();
                    q = to;
                    steps += 1;
                    assert!(steps < 800, "Linie führt nicht in die Nebenstraße: {q} ({degrees}°, Seite {sign}, Abbieger {lanes})");
                }
            }
        }
    }
}

/// Bugreport (Bild): Die Sperrfläche gegenüber dem Linksabbieger endete offen.
#[test]
fn hatched_area_is_closed_at_the_junction() {
    let map = junction_map("hatch_end", 90.0, RoadKind::Side, |j, info| {
        for (i, a) in info.arms.iter().enumerate().filter(|(_, a)| a.through) {
            j.set_arm(ArmSettings { road: a.road_id, forward: a.out > 0.0, left: info.has_turn(i, Turn::Left), right: false, ..Default::default() });
        }
    });
    let tris = markings(&map);
    // Irgendwo auf der Hauptstraße nahe der Kreuzung quert ein Strich die ganze Sperrfläche
    let closed = |x: f32| (-14..=14).all(|k| covers(&tris, Vec2::new(x, k as f32 * 0.1)));
    assert!((-300..300).any(|k| closed(k as f32 * 0.05)), "Sperrfläche ohne Abschluss");
}

#[test]
fn zebra_crossings_span_the_road_and_lower_the_sidewalk() {
    let (_, mut map) = make_map("zebra");
    let (main, _) = t_junction(&mut map, 90.0);
    let mut road = map.road(main).unwrap();
    road.sections.push(Section { kind: SectionKind::sidewalk(), side: Side::Both, from: 0.3, to: 2.7 });
    map.set_road(main, &road).unwrap();
    let before = map.road_junctions().remove(0).settings;
    let mut j = before.clone();
    for (road, forward) in [(1, true), (2, true)] {
        j.set_arm(ArmSettings { road, forward, zebra: true, left: true, right: true, ..before.arm(road, forward) });
    }
    let mut net = map.road_network();
    net.set_junction(j);
    map.set_road_network(&net).unwrap();
    map.generate_roads(None, false).unwrap();
    let tris = markings(&map);
    // Quer über die Straße gezählt: abwechselnd 0,5 m Weiß und Lücke
    let stripes = |p: &dyn Fn(f32) -> Vec2, half: f32| {
        let on: Vec<bool> = (0..(half * 40.0) as usize).map(|k| covers(&tris, p(-half + k as f32 * 0.05))).collect();
        on.windows(2).filter(|w| !w[0] && w[1]).count()
    };
    let best = |across: &dyn Fn(f32, f32) -> Vec2, half: f32| (10..50).map(|k| k as f32 * 0.5).map(|d| (d, stripes(&|l| across(d, l), half))).max_by_key(|x| x.1).unwrap();
    let (at, n) = best(&|d, l| Vec2::new(l, d), 5.0);
    assert!(n >= 5, "Nebenstraße: {n} Streifen bei {at}");
    let (x, n) = best(&|d, l| Vec2::new(d, l), 6.0);
    assert!(n >= 6, "Hauptstraße: {n} Streifen bei {x}");
    // Gehweg am Überweg abgesenkt, weiter weg in voller Höhe
    let walk = part(&map, "road01", "sidewalk01").unwrap();
    // Der Belag ist für den GE angehoben, die Fahrbahn ist das angepasste Gelände
    map.generate_roads(None, true).unwrap();
    let ground = |q: Vec2| map.terrain_height_at(q.x, q.y).unwrap();
    let low = walk_top(&map, walk, Vec2::new(x - 1.0, -6.4)).expect("Gehweg");
    let high = walk_top(&map, walk, Vec2::new(x + 12.0, -6.4)).expect("Gehweg");
    let (g0, g1) = (ground(Vec2::new(x - 1.0, -5.0)), ground(Vec2::new(x + 12.0, -5.0)));
    assert!(low - g0 < 0.07 && high - g1 > 0.1, "abgesenkt {:.2}, normal {:.2}", low - g0, high - g1);
    // Die Sperrfläche endet geschlossen hinter dem Zebrastreifen
    let map = junction_map("zebra_hatch", 90.0, RoadKind::Side, |j, info| {
        for (i, a) in info.arms.iter().enumerate().filter(|(_, a)| a.through) {
            j.set_arm(ArmSettings { road: a.road_id, forward: a.out > 0.0, left: info.has_turn(i, Turn::Left), zebra: true, ..Default::default() });
        }
    });
    let hatch = markings(&map);
    let sign = if best(&|d, l| Vec2::new(d, l), 6.0).0 > 0.0 { -1.0 } else { 1.0 };
    let closed: Vec<f32> = (200..700).map(|k| k as f32 * 0.05).filter(|x| (-10..=10).all(|k| covers(&hatch, Vec2::new(sign * x, k as f32 * 0.1)))).collect();
    let stripe = (200..360).map(|k| k as f32 * 0.05).filter(|x| covers(&hatch, Vec2::new(sign * x, -3.0)) || covers(&hatch, Vec2::new(sign * x, -3.5))).fold(0.0, f32::max);
    assert!(closed.first().is_some_and(|x| *x > stripe), "Abschluss bei {closed:?}, Zebrastreifen bis {stripe}");
    let (_, mut map) = make_map("zebra_off");
    t_junction(&mut map, 90.0);
    // Ausgeschaltet verschwinden sie wieder
    net.set_junction(before);
    map.set_road_network(&net).unwrap();
    map.generate_roads(None, false).unwrap();
    let tris = markings(&map);
    assert!((0..1000).filter(|k| covers(&tris, Vec2::new(x, -5.0 + *k as f32 * 0.01))).count() < 60);
}

/// Vorgabe des Nutzers: Nur die Fläche ist ein eigenes Objekt, die Splines bleiben ganz.
#[test]
fn crossings_are_their_own_object_and_leave_the_splines_alone() {
    let (_, mut map) = make_map("own_object");
    let (main, side) = t_junction(&mut map, 75.0);
    let points = |map: &MapDocument| [main, side].map(|n| map.spline(n).unwrap().points.clone());
    let before = points(&map);
    map.generate_roads(None, false).unwrap();
    assert_eq!(points(&map), before);
    let node = part(&map, "crossing01", "surface").unwrap();
    let layer = |road: &str, p: &str| map.attr(part(&map, road, p).unwrap(), "decalLayer").unwrap().parse::<i32>().unwrap();
    assert!(layer("road01", "surface") < layer("crossing01", "surface") && layer("crossing01", "surface") < layer("road01", "markings"));
    assert_eq!(map.attr(node, "nonRenderable").as_deref(), Some("true"));
    let id = map.shape_id(node);
    map.generate_roads(None, false).unwrap();
    assert_eq!(map.shape_id(part(&map, "crossing01", "surface").unwrap()), id, "bleibt dasselbe Objekt");
    // Ohne Nebenstraße gibt es keine Kreuzung mehr, die Hauptstraße schließt sich
    map.execute(Command::DeleteNode { node: side }).unwrap();
    map.generate_roads(None, false).unwrap();
    assert!(group(&map, "crossing01").is_none());
    assert!(covers(&triangles(&map, part(&map, "road01", "surface").unwrap()), Vec2::ZERO));
}

/// Am langen Abzweig verliefen die Fahrspuren des Asphalts quer zur Fahrbahn. Die Abschnitte dürfen gespiegelt sein.
#[test]
fn long_junction_follows_branch() {
    for degrees in [90.0_f32, 60.0] {
        let (_, mut map) = make_map("long_uv");
        let (_, node) = t_junction(&mut map, degrees);
        map.set_road(node, &Road { id: 2, ..traffic_road(RoadKind::Main) }).unwrap();
        let mut net = map.road_network();
        net.blending.detail = 0.0;
        net.set_junction(scene::roads::Junction { radius: 24.0, flow: Flow::Straight, ..map.road_junctions().remove(0).settings });
        map.set_road_network(&net).unwrap();
        map.generate_roads(None, false).unwrap();
        let node = part(&map, "crossing01", "surface").unwrap();
        let m = map.shape_entity(map.shape_id(node).unwrap()).unwrap().as_mesh().unwrap();
        let (uv, colors) = (m.uvs[0].as_ref().unwrap(), m.colors.as_ref().unwrap());
        let branch = Vec2::from_angle(degrees.to_radians());
        let mut samples = [0; 2];
        for (tri, t) in triangles(&map, node).into_iter().zip(m.indices.as_u32().chunks_exact(3)) {
            let p = tri.map(|q| Vec2::new(q.x, q.z));
            // Unterlage: große Dreiecke mit gerader Textur unter allem
            if t.iter().any(|&k| colors[k as usize][3] < 0.5) || p[0].distance(p[1]).max(p[1].distance(p[2])) > 2.0 {
                continue;
            }
            for (i, axis) in [Vec2::X, branch].into_iter().enumerate() {
                let range = if i == 0 { -6.0..6.0 } else { 12.0..18.0 };
                if p.iter().all(|&q| q.perp_dot(axis).abs() < 0.9 && range.contains(&q.dot(axis))) {
                    for k in 1..3 {
                        // Dunkler Asphalt wiederholt sich längs alle 16 m.
                        let along = (uv[t[k] as usize][0] - uv[t[0] as usize][0]) * 16.0;
                        assert!((along.abs() - (p[k] - p[0]).dot(axis).abs()).abs() < 0.01, "Falsche UV-Richtung bei {degrees}° auf Achse {i}");
                    }
                    samples[i] += 1;
                }
            }
        }
        assert!(samples.iter().all(|&n| n > 10), "Zu wenige Dreiecke bei {degrees}°: {samples:?}");
    }
}

const LIGHT: &str = "Asphalt hell";

/// Kreuzung bei 0/0 aus Zufahrten (Winkel, Straße); die ersten beiden bilden eine durchgehende Straße.
fn star(name: &str, arms: &[(f32, Road)], change: impl Fn(&mut Network, &JunctionInfo)) -> MapDocument {
    let (_, mut map) = make_map(name);
    let at = |degrees: f32, d: f32| (Vec2::from_angle(degrees.to_radians()) * d).to_array();
    map.create_road(&line(&[at(arms[0].0, 150.0), at(arms[0].0, 50.0), at(arms[1].0, 50.0), at(arms[1].0, 150.0)]), &arms[0].1).unwrap();
    for (degrees, road) in &arms[2..] {
        map.create_road(&line(&[at(*degrees, 1.0), at(*degrees, 40.0), at(*degrees, 90.0), at(*degrees, 140.0)]), road).unwrap();
    }
    let info = map.road_junctions().remove(0);
    let mut net = map.road_network();
    net.set_junction(info.settings.clone());
    change(&mut net, &info);
    map.set_road_network(&net).unwrap();
    map.generate_roads(None, false).unwrap();
    map
}

fn track() -> Road {
    Road::preset(RoadKind::Track, 1)
}

/// Kein Gras in der Fahrbahn: Jede Stelle innerhalb der gezeichneten Ränder ist gedeckt, in allen Bauarten und Belägen.
#[test]
fn junctions_of_every_kind_have_no_holes() {
    let (main, side) = (traffic_road(RoadKind::Main), traffic_road(RoadKind::Side));
    let light = Road { surface: LIGHT.into(), ..main.clone() };
    let nothing = |_: &mut Network, _: &JunctionInfo| {};
    let ring = |n: &mut Network, _: &JunctionInfo| n.junctions[0].kind = JunctionKind::Roundabout;
    let renewed = |n: &mut Network, j: &JunctionInfo| {
        let s = &mut n.junctions[0];
        s.core = "Asphalt schwarz".into();
        for a in &j.arms {
            s.set_arm(ArmSettings { cut: 6.0, soft: 0.0, seam: true, ..s.arm(a.road_id, a.out > 0.0) });
        }
    };
    let lanes = |n: &mut Network, j: &JunctionInfo| {
        let s = &mut n.junctions[0];
        s.radius = 16.0;
        for a in &j.arms {
            s.set_arm(ArmSettings { left: true, right: true, ..s.arm(a.road_id, a.out > 0.0) });
        }
    };
    type Change<'a> = &'a dyn Fn(&mut Network, &JunctionInfo);
    let cases: Vec<(&str, Vec<(f32, Road)>, Change)> = vec![
        ("hell", vec![(180.0, main.clone()), (0.0, main.clone()), (90.0, light.clone())], &nothing),
        ("feldweg", vec![(180.0, main.clone()), (0.0, main.clone()), (85.0, track())], &nothing),
        ("feldwege", vec![(180.0, track()), (0.0, track()), (70.0, track())], &nothing),
        ("schräg", vec![(180.0, light.clone()), (0.0, light.clone()), (40.0, side.clone()), (220.0, main.clone())], &nothing),
        ("knick", vec![(180.0, main.clone()), (30.0, main.clone()), (100.0, side.clone())], &nothing),
        ("fünf", vec![(180.0, main.clone()), (0.0, main.clone()), (-60.0, light.clone()), (-120.0, main.clone()), (90.0, track())], &nothing),
        ("neu", vec![(180.0, light.clone()), (0.0, light.clone()), (90.0, side.clone())], &renewed),
        ("abbieger", vec![(180.0, main.clone()), (0.0, main.clone()), (90.0, main.clone()), (-90.0, light.clone())], &lanes),
        ("kreisel", vec![(180.0, main.clone()), (0.0, main.clone()), (90.0, light), (-80.0, track())], &ring),
    ];
    for (name, arms, change) in cases {
        let map = star("holes", &arms, change);
        let all = layers(&map);
        let j = map.road_junctions().remove(0);
        let ring = j.is_roundabout();
        // Ränder als Vieleck; beim Kreisel gibt es keine, dort zählen Ring und Zufahrten nahe ihrer Achse
        let rims: Vec<Vec<Vec2>> = j.rims.iter().map(|r| r.iter().map(|v| Vec2::new(v.x, v.z)).collect()).collect();
        let outline: Vec<Vec2> = rims.concat();
        let edge = |q: Vec2| {
            if ring {
                let arm = j.arms.iter().map(|a| if q.dot(a.dir) > 10.0 { 1.5 - q.perp_dot(a.dir).abs() } else { -1.0 }).fold(f32::MIN, f32::max);
                return arm.max((15.4 - q.length()).min(q.length() - 9.6));
            }
            let mut inside = false;
            for (a, b) in outline.iter().zip(outline.iter().cycle().skip(1)) {
                if (a.y > q.y) != (b.y > q.y) && q.x < (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x {
                    inside = !inside;
                }
            }
            let near = rims.iter().flat_map(|r| r.windows(2)).map(|w| {
                let e = w[1] - w[0];
                (w[0] + e * ((q - w[0]).dot(e) / e.length_squared().max(1e-9)).clamp(0.0, 1.0)).distance(q)
            }).fold(f32::MAX, f32::min);
            if inside { near } else { -1.0 }
        };
        let mut bad = Vec::new();
        for x in (-36..=36).map(|k| k as f32 * 0.55) {
            for y in (-36..=36).map(|k| k as f32 * 0.55) {
                let q = Vec2::new(x, y);
                if clear(&all, q) > 0.06 && edge(q) > 0.45 {
                    bad.push((q, clear(&all, q)));
                }
            }
        }
        assert!(bad.is_empty(), "{name}: {} Löcher, z. B. {:?}", bad.len(), &bad[..bad.len().min(5)]);
        let count: usize = all.iter().map(Vec::len).sum();
        assert!(count < 9000, "{name}: {count} Dreiecke");
    }
}

/// Wunsch des Nutzers: An Feldwegen kann die Randlinie der Hauptstraße durchlaufen, der Dreck liegt darüber.
#[test]
fn edge_line_runs_through_under_the_dirt() {
    let main = traffic_road(RoadKind::Main);
    let arms = [(180.0, main.clone()), (0.0, main.clone()), (90.0, track())];
    let line = |x: f32, map: &MapDocument| (0..30).any(|k| covers(&markings(map), Vec2::new(x, 3.2 + k as f32 * 0.02)));
    for on in [false, true] {
        let map = star("dirt_line", &arms, |n, j| {
            let a = j.arms.iter().find(|a| !a.through).unwrap();
            let s = &mut n.junctions[0];
            s.set_arm(ArmSettings { line: on, ..s.arm(a.road_id, a.out > 0.0) });
        });
        for x in -40..=40 {
            let x = x as f32 * 0.5;
            assert!(line(x, &map) || !on, "Linie reißt bei {x} ab");
        }
        assert_eq!(line(0.0, &map), on, "auf dem Feldweg");
        assert!(line(16.0, &map) && line(-16.0, &map));
        let layer = |p: &str| map.attr(part(&map, "crossing01", p).unwrap(), "decalLayer").unwrap().parse::<i32>().unwrap();
        assert!(layer("dirt01") > layer("markings") && layer("markings") > layer("surface"));
        // Der Dreck deckt am Rand der Hauptstraße
        let dirt = triangles(&map, part(&map, "crossing01", "dirt01").unwrap());
        assert!(covers(&dirt, Vec2::new(0.0, 3.4)));
    }
}

/// Flicken liegen auf der eigenen Fahrbahn, wiederholbar und nur auf festem Belag.
#[test]
fn patches_stay_on_old_asphalt() {
    let wear = Wear { patches: 1.0, cracks: 0.5, seams: 0.5, ..Default::default() };
    let main = Road { wear: wear.clone(), ..traffic_road(RoadKind::Main) };
    let make = |core: &str| star("patches", &[(180.0, main.clone()), (0.0, main.clone()), (90.0, Road { wear: wear.clone(), ..track() })], |n, _| n.junctions[0].core = core.into());
    let map = make("");
    for name in ["patches", "seams"] {
        let node = part(&map, "road01", name).unwrap();
        let tris = triangles(&map, node);
        assert!(tris.len() > 20, "{name}: {}", tris.len());
        assert!(tris.iter().flatten().all(|v| v.z.abs() < 3.8), "{name} neben der Straße");
        assert!(part(&map, "road02", name).is_none(), "Feldweg");
    }
    let again = make("");
    assert_eq!(triangles(&map, part(&map, "road01", "patches").unwrap()), triangles(&again, part(&again, "road01", "patches").unwrap()));
    let new = make("Asphalt schwarz");
    assert!(triangles(&new, part(&new, "road01", "patches").unwrap()).iter().flatten().all(|v| v.x.abs() > 8.0), "Flicken auf neuem Belag");
}

/// Der AI-Verkehr passt zu den Kreuzungen: Alle Spuren schließen an, liegen auf dem Belag und halten Abstand zum Rand.
#[test]
fn traffic_follows_the_new_junction_settings() {
    let main = traffic_road(RoadKind::Main);
    let side = traffic_road(RoadKind::Side);
    for (width, taper, ring, left_hand) in [(0.0, 20.0, false, false), (4.5, 15.0, false, false), (2.75, 60.0, false, true), (3.25, 30.0, true, false), (3.25, 30.0, true, true)] {
        let arms = [(180.0, main.clone()), (0.0, main.clone()), (90.0, main.clone()), (-75.0, side.clone())];
        let map = star("traffic_new", &arms, |n, j| {
            n.left_hand_traffic = left_hand;
            let s = &mut n.junctions[0];
            (s.lane_width, s.taper, s.core) = (width, taper, "Asphalt schwarz".into());
            if ring {
                s.kind = JunctionKind::Roundabout;
            }
            for (i, a) in j.arms.iter().enumerate() {
                s.set_arm(ArmSettings { left: true, right: true, length: 25.0, cut: 6.0, radius: 5.0 + 5.0 * i as f32, ..s.arm(a.road_id, a.out > 0.0) });
            }
        });
        let what = format!("Breite {width}, Verziehung {taper}, Kreisel {ring}, links {left_hand}");
        check_traffic(&map, 4);
        let l = lanes(&map);
        assert_eq!(l.keys().any(|n| n.ends_with("_left")) && l.keys().any(|n| n.ends_with("_right")), !ring, "{what}");
        let all = layers(&map);
        let mut bad = Vec::new();
        for (name, points) in &l {
            for p in points.iter().map(|p| Vec2::new(p.x, p.z)).filter(|p| p.length() < 135.0) {
                // Halbe Fahrzeugbreite rundum; schmale Spuren sind 2,75 m breit, der Belag franst außen aus
                for d in [Vec2::ZERO, Vec2::X, Vec2::Y, -Vec2::X, -Vec2::Y].map(|d| d * 0.9) {
                    if clear(&all, p + d) >= 0.5 { bad.push(format!("{name} {:.1} ({:.1})", p, p.length())); }
                }
            }
        }
        bad.dedup();
        assert!(bad.is_empty(), "{what}: {} Punkte neben der Fahrbahn: {:?}", bad.len(), &bad[..bad.len().min(12)]);
    }
}

/// Vor dem neuen Belag gespeicherte Einstellungen laden weiter, neue Felder bekommen ihre Vorgabe.
#[test]
fn settings_saved_before_the_new_pavement_still_load() {
    let road: Road = serde_json::from_str(r#"{"id":3,"kind":"Main","width":7.0,"surface":"Asphalt hell"}"#).unwrap();
    assert_eq!((road.id, road.width, road.wear), (3, 7.0, Wear::default()));
    let net: Network = serde_json::from_str(r#"{"left_hand_traffic":true,"junctions":[{"pos":[1.0,2.0],"radius":9.0,"arms":[{"road":1,"forward":true,"left":true}]}]}"#).unwrap();
    let j = &net.junctions[0];
    assert_eq!((net.left_hand_traffic, j.radius, j.core.as_str(), j.flow, j.lane_width), (true, 9.0, "", Flow::Auto, 0.0));
    assert!(j.arms[0].left && !j.arms[0].line && j.arms[0].soft > 0.0 && net.blending == Default::default());
}

/// Bug (Nutzer, GE): Belag und Dreck flimmern ineinander, die Linie liegt auf dem Dreck. Der GE zeichnet, was höher liegt,
/// `decalLayer` zählt dort nicht. Übereinander liegende Lagen brauchen deshalb Abstand, Dreck über Linien über Belag.
#[test]
fn overlapping_decals_are_stacked_by_height() {
    let wear = Wear { patches: 1.0, cracks: 1.0, seams: 0.5, ..Default::default() };
    let main = Road { wear: wear.clone(), ..traffic_road(RoadKind::Main) };
    let light = Road { surface: LIGHT.into(), ..main.clone() };
    let set = |n: &mut Network, j: &JunctionInfo| {
        let s = &mut n.junctions[0];
        for a in &j.arms {
            s.set_arm(ArmSettings { line: true, left: true, right: true, seam: true, ..s.arm(a.road_id, a.out > 0.0) });
        }
    };
    let ring = |n: &mut Network, j: &JunctionInfo| {
        set(n, j);
        n.junctions[0].kind = JunctionKind::Roundabout;
    };
    type Change<'a> = &'a dyn Fn(&mut Network, &JunctionInfo);
    let cases: [(&str, Vec<(f32, Road)>, Change); 4] = [
        ("feldweg", vec![(180.0, main.clone()), (0.0, main.clone()), (90.0, track())], &set),
        ("fünf", vec![(180.0, main.clone()), (0.0, main.clone()), (-60.0, light.clone()), (-120.0, main.clone()), (90.0, track())], &set),
        ("knick", vec![(180.0, main.clone()), (30.0, light.clone()), (100.0, main.clone())], &set),
        ("kreisel", vec![(180.0, main.clone()), (0.0, main.clone()), (90.0, light), (-80.0, track())], &ring),
    ];
    for (name, arms, change) in cases {
        let map = star("stack", &arms, change);
        // Rang des Teils, Dreiecke mit Deckkraft
        let mut tris: Vec<(u8, String, [Vec3; 3], [f32; 3])> = Vec::new();
        for g in map.children(map.roads_root().unwrap()) {
            for n in map.children(g) {
                if map.attr(n, "terrainDecal").as_deref() != Some("true") {
                    continue;
                }
                let part = map.name(n);
                let rank = if part.starts_with("dirt") { 3 } else if part == "markings" { 1 } else if part == "patches" || part == "seams" && map.name(g).starts_with("road") { 2 } else { 0 };
                let m = map.shape_entity(map.shape_id(n).unwrap()).unwrap().as_mesh().unwrap();
                let colors = m.colors.as_ref();
                for (t, i) in triangles(&map, n).into_iter().zip(m.indices.as_u32().chunks_exact(3)) {
                    let a = [0, 1, 2].map(|k| colors.map_or(1.0, |c| c[i[k] as usize][3]));
                    tris.push((rank, format!("{}/{part}", map.name(g)), t, a));
                }
            }
        }
        let mut bad = Vec::new();
        for x in (-60..=60).map(|k| k as f32 * 0.713) {
            for y in (-60..=60).map(|k| k as f32 * 0.713) {
                let q = Vec2::new(x, y);
                // Nicht genau auf einer Kante, dort grenzen zwei Dreiecke derselben Lage aneinander
                let well_inside = |t: &[Vec3; 3]| (0..3).all(|k| {
                    let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                    let (a, e, c) = (Vec2::new(a.x, a.z), Vec2::new(b.x - a.x, b.z - a.z), Vec2::new(c.x, c.z));
                    e.perp_dot(q - a) / e.length().max(1e-6) * e.perp_dot(c - a).signum() > 0.005
                });
                let mut here: Vec<(u8, f32, &str, f32)> = tris.iter().filter(|t| well_inside(&t.2)).filter_map(|t| {
                    let a = opacity(&t.2, &t.3, q).filter(|a| *a > 0.05)?;
                    Some((t.0, opacity(&t.2, &t.2.map(|v| v.y), q)?, &t.1[..], a))
                }).collect();
                here.sort_by(|a, b| a.1.total_cmp(&b.1));
                // Was unter einer deckenden Lage liegt, sieht niemand
                if let Some(k) = here.iter().rposition(|l| l.0 == 0 && l.3 > 0.999) {
                    let top = here[k].1;
                    here.retain(|l| l.1 > top - 0.02);
                }
                // Linien derselben Farbe dürfen sich berühren, ebenso Dreiecke an gemeinsamer Kante
                bad.extend(here.windows(2).filter(|w| w[1].1 - w[0].1 < 0.02 && !(w[0].0 == 1 && w[1].0 == 1) || w[1].0 < w[0].0).map(|w| format!("{q}: {:?} {:?}", w[0], w[1])));
            }
        }
        // Einzelne Punkte, an denen sich eine Rundung mit sich selbst faltet, sind erlaubt (0,03 % der Fläche)
        assert!(bad.len() <= 4, "{name}: {} Stellen, z. B. {:#?}", bad.len(), &bad[..bad.len().min(6)]);
    }
}

/// Wunsch des Nutzers: Verkehr fährt nur im Kreis. Eine Straße, die an ihrem Anfang endet, ist geschlossen, und mit
/// Querstraßen und Kreisel darin führt jede Spur weiter.
#[test]
fn closed_road_makes_endless_traffic() {
    let main = traffic_road(RoadKind::Main);
    let ring: Vec<[f32; 2]> = (0..=12).map(|k| Vec2::from_angle(k as f32 / 12.0 * std::f32::consts::TAU) * Vec2::new(130.0, 95.0)).map(|p| p.to_array()).collect();
    for inner in [false, true] {
        for left in [false, true] {
            let (_, mut map) = make_map("loop");
            let node = map.create_road(&line(&ring), &main).unwrap();
            let s = map.spline(node).unwrap();
            assert!(s.is_closed() && s.points.len() == 12, "{} Punkte", s.points.len());
            if inner {
                map.create_road(&line(&[[-129.0, 0.0], [-40.0, 0.0], [40.0, 0.0], [129.0, 0.0]]), &main).unwrap();
                map.create_road(&line(&[[0.0, -94.0], [0.0, -40.0], [0.0, 40.0], [0.0, 94.0]]), &main).unwrap();
            }
            let mut net = map.road_network();
            net.left_hand_traffic = left;
            let found = map.road_junctions();
            assert_eq!(found.len(), if inner { 5 } else { 0 });
            for j in &found {
                let mut s = j.settings.clone();
                if j.pos.length() < 5.0 {
                    s.kind = JunctionKind::Roundabout;
                }
                for a in &j.arms {
                    s.set_arm(ArmSettings { left: true, right: true, length: 20.0, ..s.arm(a.road_id, a.out > 0.0) });
                }
                net.set_junction(s);
            }
            map.set_road_network(&net).unwrap();
            map.generate_roads(None, false).unwrap();
            check_traffic(&map, 0);
            // Auch rückwärts: Jede Spur hat einen Zulauf
            let l = lanes(&map);
            assert!(!l.is_empty() && l.values().all(|p| l.values().any(|q| q.last() == p.first())));
            let all = layers(&map);
            let hole = (0..720).map(|k| Vec2::from_angle(k as f32 / 720.0 * std::f32::consts::TAU)).filter_map(|d| l.values().flatten().map(|p| Vec2::new(p.x, p.z)).min_by(|a, b| a.angle_to(d).abs().total_cmp(&b.angle_to(d).abs()))).find(|&p| clear(&all, p) > 0.5);
            assert_eq!(hole, None, "Loch im Belag");
        }
    }
}

/// Bug aus T30: Neue Kreuzungsgruppen lagen hinter `parkedCars`, das Spiel nahm die letzte als Parkplätze und ihre Spuren
/// fehlten im Netz. Auch schon so gespeicherte Maps kommen beim nächsten Generieren in Ordnung.
#[test]
fn parked_cars_stay_last() {
    let (_, mut map) = make_map("parked");
    t_junction(&mut map, 90.0);
    map.generate_roads(None, false).unwrap();
    check_traffic(&map, 3);
    let system = map.traffic_system().unwrap();
    let parked = *map.children(system).last().unwrap();
    map.execute(Command::MoveNode { node: parked, new_parent: Some(system), index: Some(0), keep_world: true }).unwrap();
    map.generate_roads(None, false).unwrap();
    check_traffic(&map, 3);
    assert_eq!(map.children(system).iter().filter(|&&n| map.name(n) == "parkedCars").count(), 1);
}
