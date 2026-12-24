//! Splines an der Kollision ausrichten und vereinfachen.

use scene::glam::Vec3;
use scene::ground_probe::{Probe, TERRAIN};
use scene::spline::{cvs_from_edit_points, Curve};
use scene::spline_tools::{AlignOptions, SimplifyKind};
use scene::{Command, InsertKind, MapDocument, NodeId, OpenOptions, PathConfig, Primitive, Transform};
use shapes::{Entity, SplineKind};

const ROAD: u32 = 1 << 13;
const BUILDING: u32 = 1 << 12;

fn doc(files: &str, scene: &str) -> MapDocument {
    let xml = format!(r#"<i3D name="t" version="1.6"><Files>{files}</Files><Materials/><Shapes/><Scene>{scene}</Scene></i3D>"#);
    MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), None, PathConfig::default())
}

fn spline(m: &mut MapDocument, kind: SplineKind, closed: bool, points: &[Vec3]) -> NodeId {
    let node = m.insert_object(InsertKind::Spline).unwrap();
    let mut s = m.spline(node).unwrap().clone();
    s.kind = kind;
    s.flags1 = closed as u32;
    let cvs = if kind == SplineKind::Cubic { cvs_from_edit_points(closed, points) } else { points.to_vec() };
    s.points = cvs.iter().map(|p| p.to_array()).collect();
    m.set_shape_entity(s.id, Some(Entity::Spline(s))).unwrap();
    node
}

fn on_curve(m: &MapDocument, n: NodeId) -> Vec<Vec3> {
    let world = m.world_matrix(n).unwrap();
    Curve::of(m.spline(n).unwrap(), |p| world.transform_point3(p)).edit_points()
}

/// Würfel als Kollision: Mitte, Größe, Attribute.
fn block(m: &mut MapDocument, centre: Vec3, size: Vec3, group: u32, attrs: &[(&str, &str)]) -> NodeId {
    let node = m.insert_object(InsertKind::Primitive(Primitive::Cube)).unwrap();
    m.execute(Command::SetTransform { node, transform: Transform { translation: centre, scale: size, ..Transform::default() } }).unwrap();
    let group = format!("{group:#x}");
    for (k, v) in [("static", "true"), ("collisionFilterGroup", &group)].iter().chain(attrs) {
        m.execute(Command::SetAttribute { node, name: k.to_string(), value: Some(v.to_string()) }).unwrap();
    }
    node
}

fn options(mask: u32) -> AlignOptions {
    AlignOptions { probe: Probe { mask, up: 2.0, down: 5.0 }, offset: 0.0, threshold: 0.1 }
}

#[test]
fn points_land_on_the_highest_matching_collision_and_the_rest_stays() {
    let mut m = doc("", "");
    block(&mut m, Vec3::new(10.0, 0.5, 0.0), Vec3::new(4.0, 1.0, 4.0), ROAD, &[]);
    block(&mut m, Vec3::new(20.0, 1.0, 0.0), Vec3::new(4.0, 1.0, 4.0), BUILDING, &[]);
    block(&mut m, Vec3::new(30.0, 1.0, 0.0), Vec3::new(4.0, 1.0, 4.0), ROAD, &[("trigger", "true")]);
    let points: Vec<Vec3> = [0.0, 10.0, 20.0, 30.0, 40.0, 500.0].map(|x| Vec3::new(x, 0.95, 0.0)).to_vec();
    let n = spline(&mut m, SplineKind::Cubic, false, &points);
    m.clear_history();
    let before = m.spline(n).unwrap().points.clone();
    let terrain = |x: f32, _: f32| (x < 100.0).then_some(-0.5);

    let r = m.align_splines(&[n, n], &options(ROAD | TERRAIN), Some(&terrain)).unwrap();
    assert_eq!((r.points, r.moved, r.missed), (6, 4, 1), "Straße in 5 cm Abstand gilt als passend");
    let y: Vec<f32> = on_curve(&m, n).iter().map(|p| p.y).collect();
    for (a, b) in y.iter().zip([-0.5, 0.95, -0.5, -0.5, -0.5, 0.95]) {
        assert!((a - b).abs() < 1e-4, "{y:?}");
    }
    assert!(on_curve(&m, n).iter().zip(&points).all(|(a, b)| (a.x - b.x).abs() < 1e-3 && a.z == b.z));

    m.undo();
    assert_eq!(m.spline(n).unwrap().points, before);
    // Ohne Terrain-Bit zählt das Gelände nicht, mit Gebäude-Bit das Gebäude
    let r = m.align_splines(&[n], &AlignOptions { offset: 0.2, threshold: 0.01, ..options(ROAD | BUILDING) }, Some(&terrain)).unwrap();
    assert_eq!((r.moved, r.missed), (2, 4));
    let y: Vec<f32> = on_curve(&m, n).iter().map(|p| p.y).collect();
    assert!((y[1] - 1.2).abs() < 1e-4 && (y[2] - 1.7).abs() < 1e-4 && (y[4] - 0.95).abs() < 1e-4, "{y:?}");
}

#[test]
fn a_moved_and_scaled_spline_is_aligned_in_world_space() {
    let mut m = doc("", "");
    let n = spline(&mut m, SplineKind::Linear, false, &[Vec3::ZERO, Vec3::X * 10.0]);
    let transform = Transform { translation: Vec3::new(5.0, 3.0, 1.0), rotation_deg: Vec3::new(0.0, 90.0, 0.0), scale: Vec3::splat(2.0) };
    m.execute(Command::SetTransform { node: n, transform }).unwrap();
    let r = m.align_splines(&[n], &options(TERRAIN), Some(&|x, z| Some(1.0 + 0.01 * (x + z)))).unwrap();
    assert_eq!(r.moved, 2);
    for p in on_curve(&m, n) {
        assert!((p.y - 1.0 - 0.01 * (p.x + p.z)).abs() < 1e-4, "{p}");
    }
}

#[test]
fn collisions_of_reference_files_count() {
    let dir = std::env::temp_dir().join(format!("betterge-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut part = doc("", "");
    block(&mut part, Vec3::new(1.0, 1.0, 0.0), Vec3::splat(2.0), ROAD, &[]);
    part.save(dir.join("part.i3d")).unwrap();
    let map = r#"<i3D name="t" version="1.6"><Files><File fileId="1" filename="part.i3d"/></Files><Materials/><Scene><ReferenceNode name="part" referenceId="1" translation="50 0.5 0" nodeId="1"/></Scene></i3D>"#;
    std::fs::write(dir.join("map.i3d"), map).unwrap();
    let m = MapDocument::open_with(dir.join("map.i3d"), OpenOptions::default()).unwrap();
    let points = [Vec3::new(51.0, 2.0, 0.0), Vec3::new(48.0, 2.0, 0.0)];
    let hit = m.collision_heights(&points, &options(ROAD).probe, None);
    assert!((hit[0].unwrap() - 2.5).abs() < 1e-5 && hit[1].is_none(), "{hit:?}");
    let _ = std::fs::remove_dir_all(dir);
}

/// Größter Abstand des alten vom neuen Verlauf.
fn deviation(old: &[Vec3], new: &Curve) -> f32 {
    let line = new.polyline(64);
    old.iter().map(|p| line.windows(2).map(|w| {
        let d = w[1] - w[0];
        p.distance(w[0] + d * ((*p - w[0]).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0))
    }).fold(f32::MAX, f32::min)).fold(0.0, f32::max)
}

#[test]
fn a_dense_curve_keeps_its_course_with_far_fewer_points() {
    let dense: Vec<Vec3> = (0..=400).map(|i| i as f32).map(|x| Vec3::new(x, (x * 0.02).sin() * 2.0, (x * 0.03).sin() * 30.0)).collect();
    let circle: Vec<Vec3> = (0..200).map(|i| i as f32 * std::f32::consts::TAU / 200.0).map(|a| Vec3::new(50.0 * a.cos(), 0.0, 50.0 * a.sin())).collect();
    for (closed, points) in [(false, dense), (true, circle)] {
        let mut m = doc("", "");
        let n = spline(&mut m, SplineKind::Cubic, closed, &points);
        m.clear_history();
        let before = m.spline(n).unwrap().clone();
        let old = Curve::of(&before, |p| p).polyline(4);
        let r = m.simplify_splines(&[n], 0.05, SimplifyKind::Keep).unwrap();
        assert_eq!((r.splines, r.before), (1, points.len()));
        assert!(r.after * 5 < r.before, "{} Punkte übrig", r.after);
        let s = m.spline(n).unwrap();
        assert_eq!((s.points.len(), s.is_closed(), s.kind), (r.after, closed, SplineKind::Cubic));
        let off = deviation(&old, &Curve::of(s, |p| p));
        assert!(off <= 0.06 && r.error <= 0.05, "{off} {}", r.error);
        // Ein zweiter Durchgang findet nichts mehr, Undo stellt alles her
        let again = m.simplify_splines(&[n], 0.05, SimplifyKind::Keep).unwrap();
        assert!(again.after <= r.after);
        while m.can_undo() {
            m.undo();
        }
        assert_eq!(m.spline(n).unwrap(), &before);
    }
}

#[test]
fn straight_result_has_only_the_corners() {
    let mut points: Vec<Vec3> = (0..=50).map(|i| Vec3::new(i as f32, 0.0, 0.0)).collect();
    points.extend((1..=50).map(|i| Vec3::new(50.0, 0.0, i as f32)));
    let mut m = doc("", "");
    let n = spline(&mut m, SplineKind::Linear, false, &points);
    m.simplify_splines(&[n], 0.01, SimplifyKind::Keep).unwrap();
    assert_eq!(on_curve(&m, n), vec![Vec3::ZERO, Vec3::X * 50.0, Vec3::new(50.0, 0.0, 50.0)]);
    // Geschlossenes Rechteck
    let square: Vec<Vec3> = [(0, 0), (1, 0), (2, 0), (3, 0), (3, 1), (3, 2), (3, 3), (2, 3), (1, 3), (0, 3), (0, 2), (0, 1)].iter().map(|&(x, z)| Vec3::new(x as f32, 0.0, z as f32)).collect();
    let n = spline(&mut m, SplineKind::Linear, true, &square);
    m.simplify_splines(&[n], 0.01, SimplifyKind::Keep).unwrap();
    assert_eq!(on_curve(&m, n).len(), 4, "{:?}", on_curve(&m, n));
    // Kurve in gerade Strecken
    let n = spline(&mut m, SplineKind::Cubic, false, &[Vec3::ZERO, Vec3::new(20.0, 0.0, 10.0), Vec3::new(40.0, 0.0, 0.0)]);
    let old = Curve::of(m.spline(n).unwrap(), |p| p).polyline(16);
    m.simplify_splines(&[n], 0.1, SimplifyKind::Straight).unwrap();
    let s = m.spline(n).unwrap();
    assert_eq!(s.kind, SplineKind::Linear);
    assert!(s.points.len() < 20 && deviation(&old, &Curve::of(s, |p| p)) < 0.12);
}

#[test]
fn sparse_splines_and_roads_stay_untouched() {
    let mut m = doc("", "");
    let points = [Vec3::ZERO, Vec3::new(20.0, 0.0, 30.0), Vec3::new(40.0, 0.0, -10.0), Vec3::new(60.0, 0.0, 20.0)];
    let n = spline(&mut m, SplineKind::Cubic, false, &points);
    let road = m.create_road(&points, &Default::default()).unwrap();
    let before = [n, road].map(|n| m.spline(n).unwrap().clone());
    m.clear_history();
    let r = m.simplify_splines(&[n, road], 0.05, SimplifyKind::Keep).unwrap();
    assert_eq!((r.splines, r.before, r.after, r.roads), (1, 4, 4, 1));
    assert_eq!([n, road].map(|n| m.spline(n).unwrap().clone()), before);
    assert!(!m.can_undo(), "nichts geändert");
    assert!(m.simplify_splines(&[n], 0.0, SimplifyKind::Keep).is_err());
}
