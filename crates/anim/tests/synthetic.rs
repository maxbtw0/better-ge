//! Selbst erzeugte Daten, ohne Basegame.

use std::f32::consts::{FRAC_PI_2, PI};

use anim::*;

fn moved(x: f32) -> Pose {
    Pose { translation: Some([x, 0.0, 0.0]), ..Default::default() }
}

fn turned(e: [f32; 3]) -> Pose {
    Pose { rotation: Some(e), ..Default::default() }
}

fn track(node_id: u32, keys: &[(f32, Pose)]) -> Track {
    Track { node_id, keys: keys.iter().map(|&(time, pose)| Key { time, pose, linear: 0 }).collect() }
}

fn close(a: [f32; 3], b: [f32; 3]) {
    assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5), "{a:?} statt {b:?}");
}

/// Datei von Hand gebaut: Aufbau, Auffüllen der Namen (3 → 4, 4 → 4) und alle Kanäle samt Linear-Bits.
#[test]
fn bytes_match_the_documented_layout() {
    let mut raw: Vec<u8> = Vec::new();
    let u = |raw: &mut Vec<u8>, v: &[u32]| v.iter().for_each(|v| raw.extend(v.to_le_bytes()));
    u(&mut raw, &[10, 1, 3]);
    raw.extend(b"set\0");
    u(&mut raw, &[1, 4]);
    raw.extend(b"clip");
    raw.extend(500f32.to_le_bytes());
    u(&mut raw, &[2, 7, 1]);
    raw.extend((-20f32).to_le_bytes());
    u(&mut raw, &[0x3f7]);
    (1..=9).for_each(|v| raw.extend((v as f32).to_le_bytes()));
    u(&mut raw, &[9, 1]);
    raw.extend(0f32.to_le_bytes());
    u(&mut raw, &[0x2]);
    (1..=3).for_each(|v| raw.extend((v as f32).to_le_bytes()));

    let a = Animation::from_bytes(&raw).unwrap();
    assert_eq!((a.version, a.sets[0].name.as_str()), (10, "set"));
    let c = a.clip("clip").unwrap();
    assert_eq!((c.duration, c.tracks.len()), (500.0, 2));
    let k = &c.track(7).unwrap().keys[0];
    assert_eq!((k.time, k.linear), (-20.0, 0x3f0));
    assert_eq!(k.pose, Pose { translation: Some([1.0, 2.0, 3.0]), rotation: Some([4.0, 5.0, 6.0]), scale: Some([7.0, 8.0, 9.0]) });
    assert_eq!(c.track(9).unwrap().keys[0].pose, turned([1.0, 2.0, 3.0]));
    assert_eq!(a.to_bytes(), raw);

    for n in 0..raw.len() {
        assert!(Animation::from_bytes(&raw[..n]).is_err(), "abgeschnitten bei {n}");
    }
    raw.push(0);
    assert!(Animation::from_bytes(&raw).is_err(), "Restbytes");
}

#[test]
fn unknown_or_broken_content_is_refused() {
    let file = |t: Track| Animation { sets: vec![AnimationSet { name: "s".into(), clips: vec![Clip { name: "c".into(), duration: 1.0, tracks: vec![t] }] }], ..Default::default() }.to_bytes();
    assert!(Animation::from_bytes(&file(track(1, &[(0.0, moved(0.0)), (1.0, moved(1.0))]))).is_ok());
    assert!(Animation::from_bytes(&file(track(1, &[(1.0, moved(0.0)), (1.0, moved(1.0))]))).is_err(), "gleiche Zeit");
    assert!(Animation::from_bytes(&file(track(1, &[(0.0, moved(0.0)), (1.0, turned([0.0; 3]))]))).is_err(), "Kanalwechsel");
    let mut raw = file(track(1, &[(0.0, moved(0.0))]));
    let at = raw.len() - 16;
    raw[at] |= 8;
    assert!(matches!(Animation::from_bytes(&raw), Err(Error::Invalid { .. })), "Bit 3 ist nicht verstanden");
    raw[0] = 11;
    assert!(matches!(Animation::from_bytes(&raw), Err(Error::Version(11))));
    // Riesige Anzahl darf keinen Speicher reservieren
    assert!(Animation::from_bytes(&[7, 0, 0, 0, 255, 255, 255, 255]).is_err());
}

#[test]
fn samples_between_and_outside_the_keys() {
    let t = track(1, &[(-100.0, moved(0.0)), (100.0, moved(4.0)), (200.0, moved(4.0))]);
    let x = |time| t.sample(time).unwrap().translation.unwrap()[0];
    assert_eq!([x(-500.0), x(-100.0), x(0.0), x(100.0), x(150.0), x(900.0)], [0.0, 0.0, 2.0, 4.0, 4.0, 4.0]);
    assert_eq!(t.sample(0.0).unwrap().rotation, None, "nicht animiert bleibt offen");
    assert_eq!(Track::default().sample(0.0), None);
    let clip = Clip { tracks: vec![t, Track { node_id: 2, keys: vec![] }], ..Default::default() };
    assert_eq!(clip.sample(0.0).collect::<Vec<_>>(), [(1, moved(2.0))]);
}

#[test]
fn rotations_take_the_short_way_and_keep_their_winding() {
    let half = |a, b| track(1, &[(0.0, turned(a)), (10.0, turned(b))]).sample(5.0).unwrap().rotation.unwrap();
    close(half([0.0; 3], [0.0, 0.0, FRAC_PI_2]), [0.0, 0.0, FRAC_PI_2 / 2.0]);
    // -179° → 179° sind 2°, nicht 358°
    let one = 1f32.to_radians();
    close(half([0.0, 0.0, one - PI], [0.0, 0.0, PI - one]), [0.0, 0.0, -PI]);
    // 288° → 360° bleibt in der zweiten Hälfte der Umdrehung (Haspel im Basegame)
    close(half([288f32.to_radians(), 0.0, 0.0], [2.0 * PI, 0.0, 0.0]), [324f32.to_radians(), 0.0, 0.0]);
    // Gleiche Lage in zwei Schreibweisen: keine Bewegung, Winkel bleiben in der Schreibweise des ersten Keys
    close(half([PI, 0.3, PI], [0.0, PI - 0.3, 0.0]), [PI, 0.3, PI]);
}

/// Unabhängig von den Euler-Winkeln geprüft: die halbe Drehung zweimal ausgeführt ergibt die ganze.
#[test]
fn halfway_is_half_the_rotation_on_all_axes() {
    use glam::{DQuat, EulerRot};
    let q = |e: [f32; 3]| DQuat::from_euler(EulerRot::ZYX, e[2] as f64, e[1] as f64, e[0] as f64);
    let (a, b) = ([0.4, -1.2, 2.0], [1.1, 0.7, -2.5]);
    let m = track(1, &[(0.0, turned(a)), (10.0, turned(b))]).sample(5.0).unwrap().rotation.unwrap();
    let step = q(m) * q(a).inverse();
    let end = step * step * q(a);
    assert!(end.dot(q(b)).abs() > 1.0 - 1e-9, "{m:?}");
}

#[test]
fn loops_wrap_in_both_directions() {
    assert_eq!([wrap_time(0.0, 100.0), wrap_time(100.0, 100.0), wrap_time(250.0, 100.0), wrap_time(-30.0, 100.0)], [0.0, 0.0, 50.0, 70.0]);
    assert!(wrap_time(-1e-9, 100.0) < 100.0);
    assert_eq!(wrap_time(5.0, 0.0), 0.0);
}

#[test]
fn keys_are_set_moved_and_removed() {
    let mut c = Clip { duration: 100.0, ..Default::default() };
    let both = Pose { rotation: Some([0.0; 3]), ..moved(0.0) };
    assert_eq!(c.set_key(5, 0.0, both), Ok(0));
    assert_eq!(c.set_key(5, 100.0, Pose { rotation: Some([1.0, 0.0, 0.0]), ..moved(10.0) }), Ok(1));
    c.tracks[0].keys[0].linear = 0x1b0;

    // Neuer Key dazwischen: angegebener Kanal gesetzt, der andere ohne Sprung
    assert_eq!(c.set_key(5, 50.0, moved(9.0)), Ok(1));
    let k = c.tracks[0].keys[1];
    assert_eq!((k.pose.translation, k.linear), (Some([9.0, 0.0, 0.0]), 0x1b0));
    close(k.pose.rotation.unwrap(), [0.5, 0.0, 0.0]);
    // Vorhandener Key: überschreiben statt doppelt anlegen
    assert_eq!(c.set_key(5, 50.0, moved(8.0)), Ok(1));
    assert_eq!((c.tracks[0].keys.len(), c.tracks[0].keys[1].pose.translation), (3, Some([8.0, 0.0, 0.0])));

    // Verschieben, auch am Nachbarn vorbei
    let t = &mut c.tracks[0];
    assert_eq!(t.move_key(1, 60.0), Ok(1));
    assert_eq!(t.move_key(1, 120.0), Ok(2));
    assert_eq!(t.keys.iter().map(|k| k.time).collect::<Vec<_>>(), [0.0, 100.0, 120.0]);

    // Fehler lassen alles, wie es ist
    let before = c.clone();
    let t = &mut c.tracks[0];
    assert_eq!(t.move_key(2, 100.0), Err(EditError::Occupied));
    assert_eq!(t.move_key(9, 1.0), Err(EditError::NoKey));
    assert_eq!(t.move_key(0, f32::NAN), Err(EditError::NotFinite));
    assert_eq!(t.set_key(1.0, Pose { scale: Some([1.0; 3]), ..Default::default() }), Err(EditError::MissingChannel));
    assert_eq!(t.set_key(1.0, Pose::default()), Err(EditError::Empty));
    assert_eq!(t.set_key(1.0, moved(f32::INFINITY)), Err(EditError::NotFinite));
    assert_eq!(c.set_key(6, 1.0, Pose::default()), Err(EditError::Empty));
    assert_eq!(c, before);

    for _ in 0..3 {
        c.remove_key(5, 0).unwrap();
    }
    assert!(c.tracks.is_empty(), "leere Spur verschwindet");
    assert_eq!(c.remove_key(5, 0), Err(EditError::NoKey));
}

#[test]
fn a_new_channel_starts_at_rest() {
    let mut t = track(1, &[(0.0, moved(1.0)), (10.0, moved(2.0))]);
    t.keys[0].linear = 0x90;
    t.add_channels(Pose { translation: Some([7.0; 3]), scale: Some([2.0; 3]), ..Default::default() }).unwrap();
    assert_eq!(t.keys[0].pose, Pose { scale: Some([2.0; 3]), ..moved(1.0) }, "vorhandene Werte bleiben");
    assert_eq!([t.keys[0].linear, t.keys[1].linear], [0x90 | 0x40 | 0x200, 0]);
    t.set_key(5.0, Pose { scale: Some([3.0; 3]), ..Default::default() }).unwrap();
    assert_eq!(t.keys[1].pose.translation, Some([1.5, 0.0, 0.0]));
}
