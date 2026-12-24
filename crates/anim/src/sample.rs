//! Auswertung: Clip zur Zeit t → Werte je Node.
//!
//! Zwischen zwei Keys: Translation und Skalierung linear, Rotation auf dem kürzesten Weg (Quaternion). Beides ist
//! Hypothese, siehe `docs/format/i3d-anim.md`. Außerhalb der Keys gilt der erste bzw. letzte.

use glam::{DMat3, DQuat, DVec3};

use crate::{Clip, Pose, Track};

/// Abspielzeit einer Schleife: `t` in `0..duration`.
pub fn wrap_time(t: f32, duration: f32) -> f32 {
    if duration > 0.0 && t.is_finite() {
        // rem_euclid darf bei winzigen negativen t auf `duration` runden
        t.rem_euclid(duration).min(duration.next_down())
    } else {
        0.0
    }
}

impl Clip {
    /// Werte aller Spuren zur Zeit `time` (ms), Reihenfolge wie die Spuren. Spuren ohne Keys fehlen.
    pub fn sample(&self, time: f32) -> impl Iterator<Item = (u32, Pose)> + '_ {
        self.tracks.iter().filter_map(move |t| Some((t.node_id, t.sample(time)?)))
    }
}

impl Track {
    /// Werte zur Zeit `time` (ms). `None` ohne Keys. Genau auf einem Key kommen dessen Werte unverändert zurück.
    pub fn sample(&self, time: f32) -> Option<Pose> {
        let after = self.keys.partition_point(|k| k.time <= time);
        let Some(b) = self.keys.get(after) else { return Some(self.keys.last()?.pose) };
        let Some(a) = after.checked_sub(1).map(|i| &self.keys[i]) else { return Some(b.pose) };
        if a.time == time {
            return Some(a.pose);
        }
        let s = (time as f64 - a.time as f64) / (b.time as f64 - a.time as f64);
        let mix = |a: Option<[f32; 3]>, b: Option<[f32; 3]>, f: fn(DVec3, DVec3, f64) -> DVec3| {
            Some(f(wide(a?), wide(b?), s).as_vec3().to_array())
        };
        Some(Pose {
            translation: mix(a.pose.translation, b.pose.translation, DVec3::lerp),
            rotation: mix(a.pose.rotation, b.pose.rotation, turn),
            scale: mix(a.pose.scale, b.pose.scale, DVec3::lerp),
        })
    }
}

fn wide(v: [f32; 3]) -> DVec3 {
    DVec3::from_array(v.map(f64::from))
}

fn quat(e: DVec3) -> DQuat {
    DQuat::from_rotation_z(e.z) * DQuat::from_rotation_y(e.y) * DQuat::from_rotation_x(e.x)
}

/// Kürzeste Drehung von `a` nach `b`, wieder als Euler-Winkel. Von den gleichwertigen Schreibweisen die nächste an `a`,
/// damit die Kurven nicht springen.
fn turn(a: DVec3, b: DVec3, s: f64) -> DVec3 {
    nearest(euler(DMat3::from_quat(quat(a).slerp(quat(b), s))), a)
}

/// Schreibweise der Lage `e`, die am nächsten an `to` liegt.
fn nearest(e: DVec3, to: DVec3) -> DVec3 {
    use std::f64::consts::{PI, TAU};
    let near = |e: DVec3| e + ((to - e) / TAU).round() * TAU;
    let (one, two) = (near(e), near(DVec3::new(e.x + PI, PI - e.y, e.z + PI)));
    if (two - to).length_squared() < (one - to).length_squared() - 1e-9 {
        two
    } else {
        one
    }
}

/// Dieselbe Lage wie `e` in der Schreibweise, die am nächsten an `to` liegt (Radiant). Für neue Keys neben vorhandenen,
/// damit die Winkel nicht um ganze Umdrehungen springen.
pub fn nearest_euler(e: [f32; 3], to: [f32; 3]) -> [f32; 3] {
    let near = nearest(wide(e), wide(to)).as_vec3().to_array();
    // Rundungsreste vermeiden, wenn nichts zu ändern ist
    if near.iter().zip(e).all(|(a, b)| (a - b).abs() < 1e-5) {
        e
    } else {
        near
    }
}

/// Euler-Winkel zu `Rz * Ry * Rx`.
fn euler(m: DMat3) -> DVec3 {
    let e = |row: usize, col: usize| m.col(col)[row];
    let cy = e(0, 0).hypot(e(1, 0));
    let y = (-e(2, 0)).atan2(cy);
    if cy > 1e-9 {
        DVec3::new(e(2, 1).atan2(e(2, 2)), y, e(1, 0).atan2(e(0, 0)))
    } else {
        // y = ±90°: nur x ∓ z ist bestimmt, alles in x
        let sign = y.signum();
        DVec3::new((sign * e(0, 1)).atan2(e(1, 1)), y, 0.0)
    }
}
