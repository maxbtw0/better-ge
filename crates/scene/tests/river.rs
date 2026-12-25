//! Fluss aus Spline: Aufbau wie die Gewässer des Basegames, Strömungsrichtung, erneutes Erzeugen und Undo.

use scene::glam::{Vec2, Vec3};
use scene::river::{River, Water, RIVER_ATTRIBUTE};
use scene::{MapDocument, NodeId, PathConfig};
use shapes::{Entity, SplineKind};

fn doc() -> MapDocument {
    let xml = r#"<i3D name="t" version="1.6"><Files/><Materials/><Scene/></i3D>"#;
    MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), None, PathConfig::default())
}

fn spline(m: &mut MapDocument, closed: bool, points: &[Vec3]) -> NodeId {
    let node = m.insert_object(scene::InsertKind::Spline).unwrap();
    let mut s = m.spline(node).unwrap().clone();
    (s.kind, s.flags1) = (SplineKind::Linear, closed as u32);
    s.points = points.iter().map(|p| p.to_array()).collect();
    m.set_shape_entity(s.id, Some(Entity::Spline(s))).unwrap();
    m.clear_history();
    node
}

fn path(m: &MapDocument, river: NodeId, part: usize) -> Vec<NodeId> {
    m.children(m.children(river)[part])
}

/// Alle Ecken (Welt) mit UV sowie Dreiecke als Ecken.
fn triangles(m: &MapDocument, nodes: &[NodeId]) -> Vec<[(Vec3, Vec2); 3]> {
    nodes.iter().flat_map(|&n| {
        let (world, mesh) = (m.world_matrix(n).unwrap(), m.mesh(n).unwrap());
        let uvs = mesh.uvs[0].as_ref().unwrap();
        let i = mesh.absolute_indices().into_owned();
        i.chunks(3).map(|t| [0, 1, 2].map(|k| t[k] as usize).map(|i| (world.transform_point3(mesh.positions[i].into()), Vec2::from(uvs[i])))).collect::<Vec<_>>()
    }).collect()
}

fn area(t: &[[(Vec3, Vec2); 3]]) -> f32 {
    t.iter().map(|t| (t[1].0 - t[0].0).cross(t[2].0 - t[0].0).y * 0.5).sum()
}

#[test]
fn a_river_has_a_simulated_surface_and_one_for_mirrors() {
    let mut m = doc();
    let s = spline(&mut m, false, &[Vec3::new(10.0, 5.0, 0.0), Vec3::new(260.0, 5.0, 0.0)]);
    let before = m.document().write();
    let r = m.set_river(s, &River::default(), None).unwrap();
    assert_eq!((r.sections, r.length, m.name(r.node).as_str()), (3, 250.0, "river01"));
    assert_eq!(m.children(r.node).iter().map(|&n| m.name(n)).collect::<Vec<_>>(), ["waterSimulation", "waterInMirror"]);
    let (sim, mirror) = (path(&m, r.node, 0), path(&m, r.node, 1));
    for (&a, &b) in sim.iter().zip(&mirror) {
        assert_eq!((m.shape_id(a), m.attr(a, "translation")), (m.shape_id(b), m.attr(b, "translation")), "gleiches Mesh, gleiche Lage");
        let get = |n, k| m.attr(n, k).unwrap_or_default();
        assert_eq!([get(a, "static"), get(a, "collisionFilterGroup"), get(a, "collisionFilterMask"), get(a, "objectMask")], ["true", "0x80000000", "0x1", ""]);
        assert_eq!([get(b, "static"), get(b, "objectMask"), get(b, "castsShadows")], ["", "0x8000", "false"]);
        let on_create = m.user_attributes(a);
        assert_eq!((on_create[0].name.as_str(), on_create[0].kind.as_str(), on_create[0].value.as_str()), ("onCreate", "scriptCallback", "Environment.onCreateWater"));
        assert!(m.user_attributes(b).is_empty());
    }
    let t = triangles(&m, &sim);
    assert!((area(&t) - 2500.0).abs() < 0.5, "10 m breit, nach oben, ohne Lücke: {}", area(&t));
    assert!(t.iter().flatten().all(|(p, _)| (p.y - 5.0).abs() < 1e-3 && p.z.abs() < 5.001 && (9.999..260.001).contains(&p.x)));

    let material = |n: NodeId| m.material(m.attr(n, "materialIds").unwrap().parse().unwrap()).unwrap().clone();
    let (w, x) = (material(sim[0]), material(mirror[0]));
    assert_eq!((w.custom_shader_variation.as_deref(), x.custom_shader_variation.as_deref()), (Some("flowMap"), Some("simple")));
    let xml = m.document().write();
    assert!(xml.contains("withSSRData=\"true\"") && xml.contains("$data/shaders/oceanShader.xml") && xml.contains("water_normal.png"), "{xml}");

    assert!(m.undo() && !m.can_undo(), "ein Schritt");
    assert_eq!(m.document().write(), before);
}

/// Der Shader verschiebt die Wellen im UV-Raum um (1, 1) · Verschiebung je Durchgang.
#[test]
fn water_runs_downstream_at_the_given_speed() {
    let mut m = doc();
    let s = spline(&mut m, false, &[Vec3::ZERO, Vec3::new(0.0, 0.0, 40.0)]);
    for (reverse, sign) in [(false, 1.0), (true, -1.0)] {
        let r = m.set_river(s, &River { reverse, speed: 1.5, waves: 3.0, ..River::default() }, None).unwrap();
        let nodes = path(&m, r.node, 0);
        let p = m.material(m.attr(nodes[0], "materialIds").unwrap().parse().unwrap()).unwrap().custom_parameters.iter().find(|p| p.0 == "uvScaleSpeedDistort").unwrap().1.clone();
        let p: Vec<f32> = p.split_whitespace().map(|v| v.parse().unwrap()).collect();
        for t in triangles(&m, &nodes) {
            // UV → Welt über das Dreieck
            let (e1, e2, d1, d2) = (t[1].0 - t[0].0, t[2].0 - t[0].0, t[1].1 - t[0].1, t[2].1 - t[0].1);
            let det = d1.perp_dot(d2);
            let world = |uv: Vec2| (e1 * (uv.x * d2.y - uv.y * d2.x) + e2 * (uv.y * d1.x - uv.x * d1.y)) / det;
            let v = world(Vec2::ONE * p[3] * p[2] / (10.0 * p[0]));
            assert!(v.distance(Vec3::Z * 1.5 * sign) < 0.01, "{v}");
            assert!((world(Vec2::X / (10.0 * p[0])).length() - 3.0).abs() < 0.01, "eine Kachel ist 3 m groß");
        }
    }
}

#[test]
fn tight_bends_do_not_fold_and_closed_splines_close() {
    let mut m = doc();
    let hairpin: Vec<Vec3> = (0..=30).map(|i| i as f32 * std::f32::consts::PI / 30.0).map(|a| Vec3::new(3.0 * a.cos(), 0.0, 3.0 * a.sin())).collect();
    let s = spline(&mut m, false, &hairpin);
    let r = m.set_river(s, &River { step: 0.5, ..River::default() }, None).unwrap();
    let t = triangles(&m, &path(&m, r.node, 0));
    assert!(t.iter().all(|t| (t[1].0 - t[0].0).cross(t[2].0 - t[0].0).y > 0.0), "kein Dreieck liegt falsch herum");

    let circle: Vec<Vec3> = (0..90).map(|i| i as f32 * std::f32::consts::TAU / 90.0).map(|a| Vec3::new(50.0 * a.cos(), 2.0, 50.0 * a.sin())).collect();
    let s = spline(&mut m, true, &circle);
    let r = m.set_river(s, &River::default(), None).unwrap();
    let ring = std::f32::consts::PI * (55.0f32.powi(2) - 45.0f32.powi(2));
    let a = area(&triangles(&m, &path(&m, r.node, 0)));
    assert!((a / ring - 1.0).abs() < 0.01, "{a} statt {ring}");
}

#[test]
fn the_surface_follows_the_smoothed_terrain() {
    let mut m = doc();
    let s = spline(&mut m, false, &[Vec3::ZERO, Vec3::new(200.0, 0.0, 0.0)]);
    // Gefälle mit Unebenheiten von ±1 m alle 8 m, ab x = 150 kein Gelände
    let ground = |x: f32, _: f32| (x < 150.0).then(|| 50.0 - 0.1 * x + (x * std::f32::consts::TAU / 8.0).sin());
    let settings = River { on_terrain: true, offset: 2.0, smoothing: 24.0, ..River::default() };
    let r = m.set_river(s, &settings, Some(&ground)).unwrap();
    for (p, _) in triangles(&m, &path(&m, r.node, 0)).iter().flatten().filter(|(p, _)| (20.0..130.0).contains(&p.x)) {
        assert!((p.y - (52.0 - 0.1 * p.x)).abs() < 0.25, "{p}");
    }
}

#[test]
fn a_river_is_replaced_in_place_and_removed_completely() {
    let mut m = doc();
    let s = spline(&mut m, false, &[Vec3::ZERO, Vec3::new(400.0, 0.0, 0.0)]);
    let clean = m.document().write();
    let settings = River { water: Water::Pond, flow: false, width: 6.0, ..River::default() };
    let first = m.set_river(s, &settings, None).unwrap();
    assert_eq!(m.river(s), Some(River { id: 1, ..settings }));
    let node = path(&m, first.node, 0)[0];
    m.execute(scene::Command::SetAttribute { node, name: "clipDistance".into(), value: Some("300".into()) }).unwrap();
    let water: u32 = m.attr(node, "materialIds").unwrap().parse().unwrap();
    let material = m.material(water).unwrap().node;
    m.execute(scene::Command::SetCustomParameter { material, name: "depthScale".into(), value: Some("0.7".into()) }).unwrap();

    // Nur Breite: gleiche Nodes, eigene Änderungen bleiben
    let shapes = m.shapes().unwrap().entities.len();
    let again = m.set_river(s, &River { width: 20.0, ..settings }, None).unwrap();
    assert_eq!((again.node, again.sections, m.shapes().unwrap().entities.len()), (first.node, 4, shapes));
    assert_eq!(m.attr(node, "clipDistance").as_deref(), Some("300"));
    assert!(m.document().write().contains(r#"value="0.7""#));
    assert!((area(&triangles(&m, &path(&m, again.node, 0))) - 8000.0).abs() < 1.0);
    // Anderes Wasser schreibt das Material neu, Strömung an und wieder aus
    m.set_river(s, &River { flow: true, ..settings }, None).unwrap();
    assert!(m.document().write().contains("flowMap"));
    m.set_river(s, &settings, None).unwrap();
    assert!(!m.document().write().contains("flowMap") && !m.document().write().contains("uvScaleSpeedDistort"));

    // Kürzere Spline: überzählige Stücke verschwinden samt Mesh
    m.set_spline_points(s, vec![[0.0; 3], [100.0, 0.0, 0.0]]).unwrap();
    assert_eq!(m.set_river(s, &settings, None).unwrap().sections, 1);
    assert_eq!(m.shapes().unwrap().entities.len(), shapes - 3);

    // Kopierte Spline bekommt ihren eigenen Fluss
    let clipboard = m.copy_subtrees(&[s]).unwrap();
    let copy = m.insert_copies("Kopie", &clipboard, &[(None, Some(s))]).unwrap()[0];
    assert_eq!(m.river(copy), None, "der Fluss gehört dem Original");
    let other = m.set_river(copy, &settings, None).unwrap();
    assert_ne!(other.node, first.node);
    assert_eq!((m.river(s).unwrap().id, m.river(copy).unwrap().id), (1, 2));
    m.delete_river(copy).unwrap();
    assert_eq!(m.river(copy), None);
    m.delete_river(s).unwrap();
    assert!(m.user_attributes(s).iter().all(|a| a.name != RIVER_ATTRIBUTE));
    assert!(m.find_by_name("rivers").is_none() && m.materials().is_empty());
    assert_eq!(m.shapes().unwrap().entities.len(), shapes - 4);
    while m.undo() {}
    let strip = |t: &str| t.split("<Shapes").next().unwrap().to_string();
    assert_eq!(strip(&m.document().write()), strip(&clean));
}

#[test]
fn unusable_input_is_refused_without_traces() {
    let mut m = doc();
    let s = spline(&mut m, false, &[Vec3::ZERO, Vec3::new(0.01, 0.0, 0.0)]);
    let before = m.document().write();
    assert!(m.set_river(s, &River::default(), None).is_err());
    m.set_spline_points(s, vec![[0.0; 3], [50.0, 0.0, 0.0]]).unwrap();
    assert!(m.set_river(s, &River { width: f32::NAN, ..River::default() }, None).is_err());
    assert!(m.set_river(s, &River { waves: 0.0, ..River::default() }, None).is_err());
    assert_eq!(m.document().write(), before);
}
