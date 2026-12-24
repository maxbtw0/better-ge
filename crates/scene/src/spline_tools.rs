//! Splines nachbearbeiten: an der Kollision ausrichten und überzählige Punkte entfernen.
//!
//! Beide Werkzeuge lassen Node, Name und Benutzerattribute stehen und ändern nur die Spline selbst.

use std::collections::HashSet;

use glam::Vec3;
use rayon::prelude::*;
use shapes::{Entity, Spline, SplineKind};

use crate::document::MapDocument;
use crate::ground_probe::{Probe, TerrainHeight};
use crate::spline::{cvs_from_edit_points, Curve};
use crate::{NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlignOptions {
    pub probe: Probe,
    /// Höhe der Punkte über der Kollision (m).
    pub offset: f32,
    /// Punkte, die höchstens so weit danebenliegen, bleiben unverändert (m).
    pub threshold: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AlignReport {
    pub points: usize,
    pub moved: usize,
    /// Punkte ohne Kollision im Suchbereich.
    pub missed: usize,
}

/// Was eine vereinfachte Spline sein soll.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SimplifyKind {
    /// Kurve bleibt Kurve, gerade Strecken bleiben gerade.
    #[default]
    Keep,
    Curve,
    Straight,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SimplifyReport {
    pub splines: usize,
    pub before: usize,
    pub after: usize,
    /// Größte Abweichung vom alten Verlauf (m).
    pub error: f32,
    /// Generierungs-Splines des Road Toolkit: Ihre Abschnitte hängen an den Punkten.
    pub roads: usize,
}

/// Abstand von `p` zum Linienzug.
fn distance(p: Vec3, line: &[Vec3]) -> f32 {
    let to = |a: Vec3, b: Vec3| {
        let d = b - a;
        let k = if d.length_squared() > 0.0 { ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
        p.distance_squared(a + d * k)
    };
    match line {
        [a] => p.distance(*a),
        _ => line.windows(2).map(|w| to(w[0], w[1])).fold(f32::MAX, f32::min).sqrt(),
    }
}

/// Weniger Punkte auf der Kurve, die höchstens `tolerance` vom alten Verlauf abweicht, und die erreichte Abweichung.
/// `None`: Mit weniger Punkten geht es nicht genauer als verlangt.
pub fn simplify(kind: SplineKind, closed: bool, cvs: &[Vec3], tolerance: f32, to: SplineKind) -> Option<(Vec<Vec3>, f32)> {
    let old = Curve::new(kind, closed, cvs);
    let closed = old.is_closed();
    // Alter Verlauf, fein genug für die Abweichung zwischen den Punkten
    let mut line: Vec<Vec3> = Vec::new();
    for w in old.polyline(12).windows(2) {
        let n = if to == SplineKind::Linear { 1 } else { w[0].distance(w[1]).ceil().clamp(1.0, 256.0) as usize };
        line.extend((0..n).map(|k| w[0].lerp(w[1], k as f32 / n as f32)));
    }
    line.push(old.eval(old.segments().max(1) - 1, 1.0));
    let last = line.len() - 1;
    if cvs.len() < 3 || last < 2 {
        return None;
    }
    let mut keep: Vec<usize> = if closed { vec![0, last / 4, last / 2, last * 3 / 4, last] } else { vec![0, last] };
    keep.dedup();
    loop {
        // geschlossen: der letzte Eintrag ist wieder der erste Punkt
        let eps: Vec<Vec3> = keep[..keep.len() - closed as usize].iter().map(|&i| line[i]).collect();
        if to == kind && eps.len() >= cvs.len() && to == SplineKind::Cubic {
            return None;
        }
        let new = match to {
            SplineKind::Linear => Curve::new(to, closed, &eps),
            SplineKind::Cubic => Curve::new(to, closed, &cvs_from_edit_points(closed, &eps)),
        };
        let spans: Vec<(f32, Option<usize>)> = keep.par_windows(2).enumerate().map(|(s, w)| {
            let part = &line[w[0]..=w[1]];
            let steps = if to == SplineKind::Linear { 1 } else { 16 };
            let curve: Vec<Vec3> = (0..=steps).map(|k| new.eval(s, k as f32 / steps as f32)).collect();
            let (at, off) = part.iter().map(|&p| distance(p, &curve)).enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).expect("zwei Punkte");
            let back = curve.iter().map(|&p| distance(p, part)).fold(0.0, f32::max);
            let split = if to == SplineKind::Linear { w[0] + at } else { (w[0] + w[1]) / 2 };
            (off.max(back), Some(split).filter(|&i| i > w[0] && i < w[1]))
        }).collect();
        let error = spans.iter().map(|s| s.0).fold(0.0, f32::max);
        let more: Vec<usize> = spans.iter().filter(|s| s.0 > tolerance).filter_map(|s| s.1).collect();
        if more.is_empty() {
            // Startpunkte und frühe Teilungen können auf einer Geraden liegen
            let spare = (1..keep.len() - 1).find(|&i| {
                let (a, b) = (keep[i - 1], keep[i + 1]);
                to == SplineKind::Linear && eps.len() > 2 + closed as usize && line[a..=b].iter().all(|&p| distance(p, &[line[a], line[b]]) <= tolerance)
            });
            match spare {
                Some(i) => {
                    keep.remove(i);
                    continue;
                }
                None => return (to != kind || eps.len() < cvs.len()).then_some((eps, error)),
            }
        }
        keep.extend(more);
        keep.sort_unstable();
    }
}

impl MapDocument {
    /// Legt die Punkte auf der Kurve in der Höhe auf die Kollision darunter oder knapp darüber. Ein Undo-Schritt.
    pub fn align_splines(&mut self, nodes: &[NodeId], o: &AlignOptions, terrain: TerrainHeight) -> Result<AlignReport> {
        let mut seen = HashSet::new();
        let splines: Vec<(NodeId, Spline, glam::Mat4)> = nodes.iter().filter_map(|&n| {
            let s = self.spline(n)?.clone();
            // Zwei Nodes mit derselben Spline: Der erste bestimmt ihre Lage
            seen.insert(s.id).then(|| (n, s, self.world_matrix(n).unwrap_or_default()))
        }).collect();
        let points: Vec<Vec<Vec3>> = splines.iter().map(|(_, s, world)| Curve::of(s, |p| world.transform_point3(p)).edit_points()).collect();
        let all: Vec<Vec3> = points.iter().flatten().copied().collect();
        let mut heights = self.collision_heights(&all, &o.probe, terrain).into_iter();
        let mut report = AlignReport { points: all.len(), ..Default::default() };
        self.with_transaction("Spline an Kollision ausrichten", |m| {
            for ((node, s, world), eps) in splines.into_iter().zip(points) {
                let mut lift = vec![0.0f32; eps.len()];
                for (p, l) in eps.iter().zip(&mut lift) {
                    match heights.next().flatten() {
                        Some(y) if (y + o.offset - p.y).abs() > o.threshold => *l = y + o.offset - p.y,
                        Some(_) => {}
                        None => report.missed += 1,
                    }
                }
                let moved = lift.iter().filter(|l| **l != 0.0).count();
                if moved == 0 {
                    continue;
                }
                if world.determinant().abs() < 1e-12 {
                    return Err(SceneError::Invalid(format!("{} ist auf 0 skaliert", m.name(node))));
                }
                report.moved += moved;
                // Die Punkte hängen linear von den CVs ab: Nur die Änderung umrechnen, unberührte CVs bleiben bitgleich
                let up: Vec<Vec3> = lift.iter().map(|&l| Vec3::Y * l).collect();
                let delta = if s.kind == SplineKind::Cubic { cvs_from_edit_points(s.is_closed(), &up) } else { up };
                let inverse = world.inverse();
                let cvs = s.points.iter().zip(delta).map(|(&p, d)| if d.y.abs() < 1e-6 { p } else { (Vec3::from(p) + inverse.transform_vector3(d)).to_array() });
                m.set_spline_points(node, cvs.collect())?;
            }
            Ok(())
        })?;
        Ok(report)
    }

    /// Entfernt Punkte, solange der Verlauf höchstens `tolerance` Meter abweicht. Ein Undo-Schritt.
    pub fn simplify_splines(&mut self, nodes: &[NodeId], tolerance: f32, to: SimplifyKind) -> Result<SimplifyReport> {
        if !tolerance.is_finite() || tolerance <= 0.0 {
            return Err(SceneError::Invalid("Die Abweichung muss größer als 0 sein".into()));
        }
        let mut seen = HashSet::new();
        let mut report = SimplifyReport::default();
        self.with_transaction("Spline vereinfachen", |m| {
            for &node in nodes {
                let Some(s) = m.spline(node).cloned().filter(|s| seen.insert(s.id)) else { continue };
                if m.road(node).is_some() {
                    report.roads += 1;
                    continue;
                }
                report.splines += 1;
                report.before += s.points.len();
                let world = m.world_matrix(node).unwrap_or_default();
                let cvs: Vec<Vec3> = s.points.iter().map(|&p| world.transform_point3(p.into())).collect();
                let kind = match to {
                    SimplifyKind::Keep => s.kind,
                    SimplifyKind::Curve => SplineKind::Cubic,
                    SimplifyKind::Straight => SplineKind::Linear,
                };
                let Some((eps, error)) = simplify(s.kind, s.is_closed(), &cvs, tolerance, kind).filter(|_| world.determinant().abs() > 1e-12) else {
                    report.after += s.points.len();
                    continue;
                };
                report.after += eps.len();
                report.error = report.error.max(error);
                let cvs = if kind == SplineKind::Cubic { cvs_from_edit_points(s.is_closed(), &eps) } else { eps };
                let inverse = world.inverse();
                let points: Vec<[f32; 3]> = cvs.iter().map(|&p| inverse.transform_point3(p).to_array()).collect();
                if kind == s.kind {
                    m.set_spline_points(node, points)?;
                } else {
                    m.set_shape_entity(s.id, Some(Entity::Spline(Spline { kind, points, ..s })))?;
                }
            }
            Ok::<_, SceneError>(())
        })?;
        Ok(report)
    }
}
