//! Punkte und Eigenschaften einer Spline, in einem Undo-Schritt gemischt (Skriptlauf).

use scene::{InsertKind, MapDocument, NodeId, PathConfig};
use shapes::{Entity, Spline};

fn set_closed(m: &mut MapDocument, n: NodeId, closed: bool) {
    let mut s = m.spline(n).unwrap().clone();
    s.flags1 = closed as u32;
    m.set_shape_entity(s.id, Some(Entity::Spline(s))).unwrap();
}

#[test]
fn points_and_flags_in_one_step_undo_and_redo_in_any_order() {
    let xml = r#"<i3D name="t" version="1.6"><Files/><Materials/><Scene/></i3D>"#;
    let points = |k: f32| vec![[k, 0.0, 0.0], [0.0, 0.0, k], [-k, 0.0, 0.0]];
    for points_first in [true, false] {
        let mut m = MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), None, PathConfig::default());
        let n = m.insert_object(InsertKind::Spline).unwrap();
        let before: Spline = m.spline(n).unwrap().clone();
        m.begin_transaction("Skript");
        if points_first {
            m.set_spline_points(n, points(5.0)).unwrap();
        }
        set_closed(&mut m, n, true);
        m.set_spline_points(n, points(9.0)).unwrap();
        m.commit_transaction();
        let after = m.spline(n).unwrap().clone();
        assert!(after.is_closed() && after.points == points(9.0));
        assert!(m.undo());
        assert_eq!(m.spline(n), Some(&before), "Undo, Punkte zuerst: {points_first}");
        assert!(m.redo());
        assert_eq!(m.spline(n), Some(&after), "Redo, Punkte zuerst: {points_first}");
    }
}

#[test]
fn positions_along_the_curve_match_lengths_and_nearest_points() {
    use scene::{glam::Vec3, spline::Curve};
    use shapes::SplineKind;
    let cvs = [Vec3::ZERO, Vec3::new(10.0, 2.0, 0.0), Vec3::new(20.0, 0.0, 15.0), Vec3::new(5.0, 0.0, 30.0)];
    for closed in [false, true] {
        for kind in [SplineKind::Cubic, SplineKind::Linear] {
            let c = Curve::new(kind, closed, &cvs);
            let eps: Vec<Vec3> = c.sample(&c.ep_distances()).iter().map(|s| s.0).collect();
            for (a, b) in eps.iter().zip(c.edit_points()) {
                assert!(a.distance(b) < 1e-3, "{kind:?} {closed}: {a} {b}");
            }
            let len = c.length();
            let s = c.sample(&[len * 0.3, len + 1.0, 1.0, -5.0]);
            let (d, p) = c.nearest(s[0].0);
            assert!((d - len * 0.3).abs() < 0.05 && p.distance(s[0].0) < 0.02, "{d} {len}");
            assert!((s[0].1.length() - 1.0).abs() < 1e-4);
            assert_eq!(s[1].0.distance(s[2].0) < 1e-3, closed, "nur geschlossene laufen weiter");
            if !closed {
                assert!(s[3].0.distance(cvs[0]) < 1e-5 && s[1].0.distance(cvs[3]) < 1e-4);
            }
        }
    }
}
