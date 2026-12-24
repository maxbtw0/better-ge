use shapes::SplineKind;

use super::*;

fn v(x: f32, z: f32) -> Vec3 {
    Vec3::new(x, 0.0, z)
}

fn linear(closed: bool, p: &[(f32, f32)]) -> Curve {
    Curve::new(SplineKind::Linear, closed, &p.iter().map(|p| v(p.0, p.1)).collect::<Vec<_>>())
}

fn has(p: &[Vec3], x: f32, z: f32) -> bool {
    p.iter().any(|q| q.distance(v(x, z)) < 0.02)
}

/// Kreis aus Spline-Punkten.
fn circle(r: f32) -> Curve {
    let p: Vec<Vec3> = (0..12).map(|i| (i as f32 * std::f32::consts::TAU / 12.0).sin_cos()).map(|(s, c)| v(c * r, s * r)).collect();
    Curve::new(SplineKind::Cubic, true, &crate::spline::cvs_from_edit_points(true, &p))
}

fn raster() -> RasterMap {
    RasterMap { width: 128, height: 128, min: Vec2::splat(-64.0), cell: 1.0, offset: 0.5 }
}

#[test]
fn a_parallel_line_goes_to_the_right_and_keeps_corners() {
    let c = linear(false, &[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0)]);
    let [(right, ring)] = &parallel(&c, 2.0, 5.0)[..] else { panic!() };
    assert!(!ring);
    assert_eq!(right.len(), 3, "{right:?}");
    assert!(has(right, 0.0, 2.0) && has(right, 18.0, 2.0) && has(right, 18.0, 20.0), "Innenseite: {right:?}");
    let [(left, _)] = &parallel(&c, -2.0, 5.0)[..] else { panic!() };
    assert_eq!(left.len(), 3, "{left:?}");
    assert!(has(left, 0.0, -2.0) && has(left, 22.0, -2.0) && has(left, 22.0, 20.0), "Außenseite: {left:?}");
}

#[test]
fn parallels_of_closed_lines_stay_closed_or_vanish() {
    let square = linear(true, &[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)]);
    let [(inside, true)] = &parallel(&square, 3.0, 5.0)[..] else { panic!() };
    assert_eq!(inside.len(), 4, "{inside:?}");
    assert!([(3.0, 3.0), (17.0, 3.0), (17.0, 17.0), (3.0, 17.0)].iter().all(|p| has(inside, p.0, p.1)), "{inside:?}");
    let [(outside, true)] = &parallel(&square, -3.0, 5.0)[..] else { panic!() };
    assert_eq!(outside.len(), 4, "{outside:?}");
    assert!(has(outside, -3.0, -3.0) && has(outside, 23.0, 23.0));
    assert!(parallel(&square, 11.0, 5.0).is_empty(), "innen ist kein Platz");
    let [(ring, true)] = &parallel(&circle(20.0), 5.0, 4.0)[..] else { panic!() };
    assert!(ring.iter().all(|p| (p.length() - 15.0).abs() < 0.1), "{ring:?}");
}

#[test]
fn a_hairpin_has_no_loop_inside() {
    // Kehre mit 3 m Radius, Parallele 6 m innen: die Schenkel liegen 6 m auseinander, innen bleibt nichts übrig
    let mut p = vec![v(0.0, 0.0), v(20.0, 0.0), v(40.0, 0.0)];
    p.extend((1..6).map(|i| (i as f32 * std::f32::consts::PI / 6.0).sin_cos()).map(|(s, c)| v(40.0 + 10.0 * s, 10.0 - 10.0 * c)));
    p.extend([v(40.0, 20.0), v(20.0, 30.0), v(0.0, 45.0)]);
    let c = Curve::new(SplineKind::Cubic, false, &crate::spline::cvs_from_edit_points(false, &p));
    let source = c.polyline(64);
    for offset in [12.0f32, -12.0] {
        let parts = parallel(&c, offset, 2.0);
        assert_eq!(parts.len(), 1, "{offset}: {parts:?}");
        for q in &parts[0].0 {
            let d = source.windows(2).map(|w| {
                let e = w[1] - w[0];
                q.distance(w[0] + e * ((*q - w[0]).dot(e) / e.length_squared()).clamp(0.0, 1.0))
            }).fold(f32::MAX, f32::min);
            assert!((d - 12.0).abs() < 0.35, "{offset}: {q} hat Abstand {d}");
        }
    }
}

#[test]
fn a_band_has_no_holes_in_tight_curves() {
    let strip = Strip::new(&[circle(3.0)], 0.25);
    let m = raster();
    let mut hits = 0;
    for (rect, list) in strip.by_tile(&m, 8.0) {
        for i in 0..rect[2] * rect[3] {
            let q = m.pos(rect[0] + i % rect[2], rect[1] + i / rect[2]);
            let near = strip.nearest(q, &list).unwrap();
            assert!((near.distance - (q.length() - 3.0).abs()).abs() < 0.05 || near.distance > 8.0, "{q}: {near:?}");
            if near.distance < 4.0 {
                hits += 1;
                assert_eq!(near.right, q.length() < 3.0, "{q}: {near:?}");
            }
        }
    }
    let disc = (0..128 * 128).filter(|i| m.pos(i % 128, i / 128).length() < 7.0).count();
    assert!((hits as i32 - disc as i32).abs() <= 4, "Scheibe ohne Loch: {hits} von {disc}");
}

#[test]
fn heights_do_not_jump_between_the_legs_of_a_bend() {
    // Zwei Schenkel 8 m auseinander, der zweite 4 m höher
    let p = [(0.0, 0.0, 0.0), (60.0, 0.0, 0.0), (60.0, 4.0, 8.0), (0.0, 4.0, 8.0)].map(|p| Vec3::new(p.0, p.1, p.2));
    let strip = Strip::new(&[Curve::new(SplineKind::Linear, false, &p)], 0.25);
    let list: Vec<u32> = (0..strip.segments.len() as u32).collect();
    let height = |z: f32| {
        let q = Vec2::new(20.0, z);
        strip.blended_height(q, &strip.nearest(q, &list).unwrap(), &list)
    };
    assert_eq!((height(0.0), height(8.0)), (0.0, 4.0));
    assert!((height(4.0) - 2.0).abs() < 0.1, "{}", height(4.0));
    let steps = (0..80).map(|i| (height((i + 1) as f32 * 0.1) - height(i as f32 * 0.1)).abs());
    let largest = steps.fold(0.0, f32::max);
    assert!(largest < 0.3, "Übergang statt Stufe: {largest}, {:?}", (24..56).map(|i| height(i as f32 * 0.1)).collect::<Vec<_>>());
}

#[test]
fn patches_have_the_requested_share() {
    let n = (0..100_000).filter(|i| patch_value(Vec2::new((i % 400) as f32 * 0.5, (i / 400) as f32 * 0.5), 1.0, 7) < 0.3).count();
    assert!((n as f32 / 100_000.0 - 0.3).abs() < 0.02, "{n}");
}
