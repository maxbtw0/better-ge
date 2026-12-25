//! Splines anlegen, auswerten und bearbeiten. Alle Punkte und Längen gelten in Weltkoordinaten.

use scene::ground_probe::Probe;
use scene::spline::{cvs_from_edit_points, move_edit_point, Curve};
use scene::spline_surface::MIN_POINTS;
use scene::spline_tools::{AlignOptions, SimplifyKind};
use scene::InsertKind;
use shapes::{Entity, Spline, SplineKind};

use super::*;

fn spline(c: &Context<'_>, n: usize) -> PyResult<(NodeId, Spline, Mat4)> {
    let id = node(c, n)?;
    let s = c.map.spline(id).ok_or_else(|| PyValueError::new_err(format!("{} ist keine Spline", c.map.name(id))))?;
    Ok((id, s.clone(), frame(c, Some(n))?))
}

pub(super) fn curve(c: &Context<'_>, n: usize) -> PyResult<Curve> {
    let (_, s, world) = spline(c, n)?;
    Ok(Curve::of(&s, |p| world.transform_point3(p)))
}

/// Ersetzt die Control Vertices (Welt) und schreibt Art und Geschlossen-Bit aus `s`.
fn store(c: &mut Context<'_>, mut s: Spline, world: Mat4, cvs: &[Vec3]) -> PyResult<()> {
    let min = if s.is_closed() { 3 } else { 2 };
    if cvs.len() < min || cvs.iter().any(|p| !p.is_finite()) {
        return Err(PyValueError::new_err(format!("Spline braucht mindestens {min} endliche Punkte")));
    }
    if world.determinant().abs() < 1e-12 {
        return Err(PyValueError::new_err("Die Spline ist auf 0 skaliert"));
    }
    let inverse = world.inverse();
    s.points = cvs.iter().map(|&p| inverse.transform_point3(p).to_array()).collect();
    c.map.set_shape_entity(s.id, Some(Entity::Spline(s))).map_err(err)
}

fn control_points(s: &Spline, points: Vec<V3>, on_curve: bool) -> Vec<Vec3> {
    let points: Vec<Vec3> = points.into_iter().map(Vec3::from).collect();
    if on_curve && s.kind == SplineKind::Cubic { cvs_from_edit_points(s.is_closed(), &points) } else { points }
}

/// Spline durch Weltpunkte anlegen; gibt den Node zurück. Der Pivot liegt im ersten Punkt.
#[pyfunction(name = "createSpline")]
#[pyo3(signature = (points, name="spline", parent=None, *, closed=false, linear=false, onCurve=true))]
fn create_spline(points: Vec<V3>, name: &str, parent: Option<usize>, closed: bool, linear: bool, onCurve: bool) -> PyResult<usize> {
    let first = *points.first().ok_or_else(|| PyValueError::new_err("Spline ohne Punkte"))?;
    ctx(|c| {
        let n = objects::insert(c, InsertKind::Spline, Some(name), parent, Some(first))?.index();
        let (_, mut s, world) = spline(c, n)?;
        s.kind = if linear { SplineKind::Linear } else { SplineKind::Cubic };
        s.flags1 = closed as u32;
        let cvs = control_points(&s, points, onCurve);
        store(c, s, world, &cvs)?;
        Ok(n)
    })
}

/// Punkte auf der Kurve (`onCurve=True`, Edit Points) oder die Control Vertices.
#[pyfunction(name = "getSplinePoints")]
#[pyo3(signature = (n, onCurve=true))]
fn get_spline_points(n: usize, onCurve: bool) -> PyResult<Vec<V3>> {
    ctx(|c| {
        let (_, s, world) = spline(c, n)?;
        let points = if onCurve { curve(c, n)?.edit_points() } else { s.points.iter().map(|&p| world.transform_point3(p.into())).collect() };
        Ok(points.into_iter().map(v3).collect())
    })
}

/// Alle Punkte ersetzen, die Anzahl darf sich ändern.
#[pyfunction(name = "setSplinePoints")]
#[pyo3(signature = (n, points, onCurve=true))]
fn set_spline_points(n: usize, points: Vec<V3>, onCurve: bool) -> PyResult<()> {
    ctx(|c| {
        let (_, s, world) = spline(c, n)?;
        let cvs = control_points(&s, points, onCurve);
        store(c, s, world, &cvs)
    })
}

/// Einen Punkt verschieben; mit `onCurve=True` bleiben die übrigen Kurvenpunkte liegen.
#[pyfunction(name = "moveSplinePoint")]
#[pyo3(signature = (n, index, x, y, z, onCurve=true))]
fn move_spline_point(n: usize, index: usize, x: f32, y: f32, z: f32, onCurve: bool) -> PyResult<()> {
    ctx(|c| {
        let (_, s, world) = spline(c, n)?;
        let mut cvs: Vec<Vec3> = s.points.iter().map(|&p| world.transform_point3(p.into())).collect();
        if index >= cvs.len() {
            return Err(PyValueError::new_err(format!("Spline hat keinen Punkt {index}")));
        }
        let target = Vec3::new(x, y, z);
        if onCurve {
            cvs = move_edit_point(s.kind, s.is_closed(), &cvs, index, target);
        } else {
            cvs[index] = target;
        }
        store(c, s, world, &cvs)
    })
}

/// Kontrollpunkte (Welt) einer Spline-Oberfläche als `(numU, numV, Punkte)`, U läuft zuerst.
#[pyfunction(name = "getSplineSurface")]
fn get_spline_surface(n: usize) -> PyResult<(usize, usize, Vec<V3>)> {
    ctx(|c| {
        let id = node(c, n)?;
        let world = frame(c, Some(n))?;
        let s = c.map.spline_surface(id).ok_or_else(|| PyValueError::new_err(format!("{} ist keine Spline-Oberfläche", c.map.name(id))))?;
        Ok((s.num_u, s.num_v, s.points.iter().map(|&p| v3(world.transform_point3(p))).collect()))
    })
}

/// Raster und Kontrollpunkte (Welt) einer Spline-Oberfläche ersetzen.
#[pyfunction(name = "setSplineSurface")]
fn set_spline_surface(n: usize, numU: usize, numV: usize, points: Vec<V3>) -> PyResult<()> {
    ctx(|c| {
        let id = node(c, n)?;
        let world = frame(c, Some(n))?;
        let mut s = c.map.spline_surface(id).cloned().ok_or_else(|| PyValueError::new_err(format!("{} ist keine Spline-Oberfläche", c.map.name(id))))?;
        if world.determinant().abs() < 1e-12 {
            return Err(PyValueError::new_err("Die Oberfläche ist auf 0 skaliert"));
        }
        let inverse = world.inverse();
        (s.num_u, s.num_v) = (numU, numV);
        s.points = points.into_iter().map(|p| inverse.transform_point3(p.into())).collect();
        if numU < MIN_POINTS || numV < MIN_POINTS || !s.is_valid() {
            return Err(PyValueError::new_err(format!("Eine Spline-Oberfläche braucht numU × numV endliche Punkte, mindestens {MIN_POINTS} × {MIN_POINTS}")));
        }
        c.map.set_spline_surface(id, &s).map_err(err)
    })
}

#[pyfunction(name = "isSplineClosed")]
fn is_spline_closed(n: usize) -> PyResult<bool> {
    ctx(|c| Ok(spline(c, n)?.1.is_closed()))
}

#[pyfunction(name = "isSplineLinear")]
fn is_spline_linear(n: usize) -> PyResult<bool> {
    ctx(|c| Ok(spline(c, n)?.1.kind == SplineKind::Linear))
}

/// Punkte auf der Kurve behalten, Art bzw. Ende ändern.
fn reshape(n: usize, change: impl FnOnce(&mut Spline)) -> PyResult<()> {
    ctx(|c| {
        let (_, mut s, world) = spline(c, n)?;
        let old = s.clone();
        let points = curve(c, n)?.edit_points();
        change(&mut s);
        if s == old {
            return Ok(());
        }
        let cvs = control_points(&s, points.into_iter().map(v3).collect(), true);
        store(c, s, world, &cvs)
    })
}

/// Spline schließen oder öffnen; die Punkte auf der Kurve bleiben liegen.
#[pyfunction(name = "setSplineClosed")]
fn set_spline_closed(n: usize, closed: bool) -> PyResult<()> {
    reshape(n, |s| s.flags1 = s.flags1 & !1 | closed as u32)
}

/// Gerade Strecken statt Kurve (oder zurück); die Punkte auf der Kurve bleiben liegen.
#[pyfunction(name = "setSplineLinear")]
fn set_spline_linear(n: usize, linear: bool) -> PyResult<()> {
    reshape(n, |s| s.kind = if linear { SplineKind::Linear } else { SplineKind::Cubic })
}

/// Länge in Metern, gemessen wie im GIANTS Editor.
#[pyfunction(name = "getSplineLength")]
fn get_spline_length(n: usize) -> PyResult<f32> {
    ctx(|c| Ok(curve(c, n)?.length()))
}

/// Position `distance` Meter nach dem Anfang.
#[pyfunction(name = "getSplinePosition")]
fn get_spline_position(n: usize, distance: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(curve(c, n)?.sample(&[distance])[0].0)))
}

/// Richtung (Länge 1) `distance` Meter nach dem Anfang.
#[pyfunction(name = "getSplineDirection")]
fn get_spline_direction(n: usize, distance: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(curve(c, n)?.sample(&[distance])[0].1)))
}

/// `[(Position, Richtung), …]` alle `spacing` Meter ab `start`.
#[pyfunction(name = "sampleSpline")]
#[pyo3(signature = (n, spacing, start=0.0))]
fn sample_spline(n: usize, spacing: f32, start: f32) -> PyResult<Vec<(V3, V3)>> {
    ctx(|c| {
        let curve = curve(c, n)?;
        let length = curve.length();
        if !(spacing > 0.0 && start >= 0.0 && start.is_finite()) || length / spacing > 1e7 {
            return Err(PyValueError::new_err("spacing muss größer als 0 sein, start mindestens 0"));
        }
        // geschlossen: das Ende ist wieder der Anfang
        let end = if spline(c, n)?.1.is_closed() { length - spacing * 1e-3 } else { length + spacing * 1e-3 };
        let distances: Vec<f32> = (0..).map(|i| start + i as f32 * spacing).take_while(|&d| d <= end).collect();
        Ok(curve.sample(&distances).into_iter().map(|(p, d)| (v3(p), v3(d))).collect())
    })
}

/// `[(Position, Richtung), …]` an beliebigen Abständen vom Anfang, viel schneller als einzeln.
#[pyfunction(name = "sampleSplineAt")]
fn sample_spline_at(n: usize, distances: Vec<f32>) -> PyResult<Vec<(V3, V3)>> {
    if distances.iter().any(|d| !d.is_finite()) {
        return Err(PyValueError::new_err("Abstände müssen endliche Zahlen sein"));
    }
    ctx(|c| Ok(curve(c, n)?.sample(&distances).into_iter().map(|(p, d)| (v3(p), v3(d))).collect()))
}

/// Abstand jedes Punkts aus `getSplinePoints` vom Anfang.
#[pyfunction(name = "getSplinePointDistances")]
fn get_spline_point_distances(n: usize) -> PyResult<Vec<f32>> {
    ctx(|c| Ok(curve(c, n)?.ep_distances()))
}

/// Punkte paralleler Splines als `[(Punkte, geschlossen), …]`, `offset` nach rechts (negativ: links).
#[pyfunction(name = "getParallelSplinePoints")]
#[pyo3(signature = (n, offset, spacing=5.0))]
fn get_parallel_spline_points(n: usize, offset: f32, spacing: f32) -> PyResult<Vec<(Vec<V3>, bool)>> {
    if !offset.is_finite() || spacing.is_nan() || spacing <= 0.0 {
        return Err(PyValueError::new_err("offset muss endlich, spacing größer als 0 sein"));
    }
    ctx(|c| {
        let parts = scene::brush::area::parallel(&curve(c, n)?, offset, spacing);
        Ok(parts.into_iter().map(|(p, closed)| (p.into_iter().map(v3).collect(), closed)).collect())
    })
}

/// Nächster Punkt der Kurve als `(Abstand vom Anfang, Position)`.
#[pyfunction(name = "getNearestSplinePoint")]
fn get_nearest_spline_point(n: usize, x: f32, y: f32, z: f32) -> PyResult<(f32, V3)> {
    ctx(|c| {
        let (distance, p) = curve(c, n)?.nearest(Vec3::new(x, y, z));
        Ok((distance, v3(p)))
    })
}

/// (gerade, geschlossen, lokale Control Vertices)
type State = (bool, bool, Vec<V3>);

/// Unveränderter Inhalt einer Spline zum späteren Wiederherstellen mit `setSplineState`.
#[pyfunction(name = "getSplineState")]
fn get_spline_state(n: usize) -> PyResult<State> {
    ctx(|c| {
        let (_, s, _) = spline(c, n)?;
        Ok((s.kind == SplineKind::Linear, s.is_closed(), s.points.iter().map(|&p| v3(p.into())).collect()))
    })
}

/// Stellt einen Stand aus `getSplineState` bitgenau wieder her.
#[pyfunction(name = "setSplineState")]
fn set_spline_state(n: usize, state: State) -> PyResult<()> {
    ctx(|c| {
        let (id, mut s, _) = spline(c, n)?;
        let kind = if state.0 { SplineKind::Linear } else { SplineKind::Cubic };
        let points: Vec<[f32; 3]> = state.2.into_iter().map(|p| p.into()).collect();
        if s.kind == kind && s.is_closed() == state.1 {
            return c.map.set_spline_points(id, points).map_err(err);
        }
        (s.kind, s.flags1, s.points) = (kind, s.flags1 & !1 | state.1 as u32, points);
        c.map.set_shape_entity(s.id, Some(Entity::Spline(s))).map_err(err)
    })
}

/// Kollisionsmaske aus Bits, einem Namen oder mehreren (`"TERRAIN"`, `"ROAD"`, …).
#[derive(FromPyObject)]
enum Mask {
    Bits(u32),
    Name(String),
    Names(Vec<String>),
}

impl Mask {
    fn bits(self) -> PyResult<u32> {
        let names = match self {
            Mask::Bits(b) => return Ok(b),
            Mask::Name(n) => vec![n],
            Mask::Names(n) => n,
        };
        let flags = scene::collision::CollisionFlags::builtin();
        names.iter().try_fold(0, |all, n| {
            let bit = flags.bit_of(&n.to_uppercase()).ok_or_else(|| PyValueError::new_err(format!("unbekannte Kollisionsgruppe {n:?}")))?;
            Ok(all | 1 << bit)
        })
    }
}

fn probe(mask: Option<Mask>, up: f32, down: f32) -> PyResult<Probe> {
    if !(up.is_finite() && down.is_finite() && up + down >= 0.0) {
        return Err(PyValueError::new_err("up und down müssen endliche Abstände sein"));
    }
    let mask = mask.unwrap_or_else(|| Mask::Names(vec!["TERRAIN".into(), "ROAD".into()])).bits()?;
    Ok(Probe { mask, up, down })
}

/// Höhe der obersten Kollision je Punkt, `None` ohne Treffer zwischen `up` darüber und `down` darunter.
#[pyfunction(name = "getCollisionHeights")]
#[pyo3(signature = (points, mask=None, up=2.0, down=5.0))]
fn get_collision_heights(points: Vec<V3>, mask: Option<Mask>, up: f32, down: f32) -> PyResult<Vec<Option<f32>>> {
    let probe = probe(mask, up, down)?;
    let points: Vec<Vec3> = points.into_iter().map(Vec3::from).collect();
    ctx(|c| Ok(c.map.collision_heights(&points, &probe, c.terrain_height)))
}

fn splines(c: &Context<'_>, nodes: OneOrMany) -> PyResult<Vec<NodeId>> {
    nodes.into_vec().into_iter().map(|n| Ok(spline(c, n)?.0)).collect()
}

/// Punkte auf die Kollision legen; gibt `(Punkte, verschoben, ohne Treffer)` zurück.
#[pyfunction(name = "alignSplinesToCollision")]
#[pyo3(signature = (splines, mask=None, offset=0.01, threshold=0.1, up=2.0, down=5.0))]
fn align_splines_to_collision(splines: OneOrMany, mask: Option<Mask>, offset: f32, threshold: f32, up: f32, down: f32) -> PyResult<(usize, usize, usize)> {
    if !offset.is_finite() || !threshold.is_finite() || threshold < 0.0 {
        return Err(PyValueError::new_err("offset muss endlich, threshold mindestens 0 sein"));
    }
    let options = AlignOptions { probe: probe(mask, up, down)?, offset, threshold };
    ctx(|c| {
        let nodes = self::splines(c, splines)?;
        let r = c.map.align_splines(&nodes, &options, c.terrain_height).map_err(err)?;
        Ok((r.points, r.moved, r.missed))
    })
}

/// Überzählige Punkte entfernen; gibt `(Punkte vorher, nachher, größte Abweichung, übergangene Straßen)` zurück.
#[pyfunction(name = "simplifySplines")]
#[pyo3(signature = (splines, tolerance=0.05, linear=None))]
fn simplify_splines(splines: OneOrMany, tolerance: f32, linear: Option<bool>) -> PyResult<(usize, usize, f32, usize)> {
    let to = match linear {
        None => SimplifyKind::Keep,
        Some(true) => SimplifyKind::Straight,
        Some(false) => SimplifyKind::Curve,
    };
    ctx(|c| {
        let nodes = self::splines(c, splines)?;
        let r = c.map.simplify_splines(&nodes, tolerance, to).map_err(err)?;
        Ok((r.before, r.after, r.error, r.roads))
    })
}

/// Fluss entlang der Spline erzeugen oder ändern; nicht genannte Einstellungen bleiben. Gibt die Gruppe zurück.
#[pyfunction(name = "setRiver")]
#[pyo3(signature = (n, settings=None))]
fn set_river(n: usize, settings: Option<Bound<'_, PyAny>>) -> PyResult<usize> {
    ctx(|c| {
        let (id, _, _) = spline(c, n)?;
        let new = merged(&c.map.river(id).unwrap_or_default(), settings.as_ref())?;
        c.map.set_river(id, &new, c.terrain_height).map(|r| r.node.index()).map_err(err)
    })
}

/// Einstellungen des Flusses an der Spline oder `None`.
#[pyfunction(name = "getRiver")]
fn get_river(py: Python<'_>, n: usize) -> PyResult<Option<Py<PyAny>>> {
    ctx(|c| {
        let (id, _, _) = spline(c, n)?;
        c.map.river(id).map(|r| to_py(py, &r)).transpose()
    })
}

/// Fluss samt Meshes entfernen, die Spline bleibt.
#[pyfunction(name = "deleteRiver")]
fn delete_river(n: usize) -> PyResult<()> {
    ctx(|c| {
        let (id, _, _) = spline(c, n)?;
        c.map.delete_river(id).map_err(err)
    })
}

functions!(
    create_spline, get_spline_surface, set_spline_surface, get_spline_points, set_spline_points, move_spline_point, is_spline_closed, set_spline_closed, is_spline_linear, set_spline_linear,
    get_spline_length, get_spline_position, get_spline_direction, sample_spline, get_nearest_spline_point, sample_spline_at,
    get_spline_point_distances, get_parallel_spline_points, get_spline_state, set_spline_state, get_collision_heights,
    align_splines_to_collision, simplify_splines, set_river, get_river, delete_river,
);
