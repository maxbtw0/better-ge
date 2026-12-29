//! Punkte hinzufügen und entfernen. Rote Punkte bearbeiten die Kurve, blaue das Kontrollpolygon.

use super::*;
use crate::gizmo::{GizmoFrame, GizmoMode, GizmoSpace, ModalTransform, Targets};
use scene::spline::cvs_from_edit_points;
use scene::SceneError;

fn write_eps(map: &mut MapDocument, node: NodeId, mut points: Vec<Vec3>) -> Result<(), SceneError> {
    let s = map.spline(node).expect("ausgewählte Spline");
    if s.kind == SplineKind::Cubic {
        points = cvs_from_edit_points(s.is_closed(), &points);
    }
    map.set_spline_points(node, points.iter().map(|p| p.to_array()).collect())
}

/// Nähere Seite nach Punktindex. Bei Gleichstand und ohne Auswahl geht es am Ende weiter.
fn extend(map: &mut MapDocument, node: NodeId, selected: Option<PointHandle>, extrude: bool) -> Result<PointHandle, SceneError> {
    let s = map.spline(node).expect("ausgewählte Spline");
    let curve = Curve::of(s, |p| p);
    let mut eps = curve.edit_points();
    let last = eps.len() - 1;
    let at = selected.map_or(last, |h| h.index);
    let (index, point) = if s.is_closed() {
        // Ein Ring hat kein Ende. Das Segment nach dem Punkt (sonst die Schlusskante) teilen.
        (at + 1, curve.eval(at, 0.5))
    } else {
        let start = at < last - at;
        if start {
            eps.reverse();
        }
        let end = eps[last];
        let step = eps.iter().rev().map(|&p| end - p).find(|v| v.length_squared() > 1e-10)
            .unwrap_or(if start { Vec3::NEG_X } else { Vec3::X });
        if start {
            eps.reverse();
        }
        (if start { 0 } else { last + 1 }, if extrude { end } else { end + step })
    };
    if map.road(node).is_some() && !s.is_closed() {
        let world = map.world_matrix(node).expect("Spline-Node");
        map.extend_road(node, world.transform_point3(point), index == 0)?;
    } else {
        eps.insert(index, point);
        write_eps(map, node, eps)?;
    }
    Ok(PointHandle { node, index, kind: PointKind::Edit })
}

fn remove(map: &mut MapDocument, h: PointHandle) -> Result<PointHandle, SceneError> {
    let s = map.spline(h.node).expect("ausgewählte Spline");
    let min = if s.is_closed() { 3 } else { 2 };
    if s.points.len() <= min {
        return Err(SceneError::Invalid(t!("A spline needs at least {min} points")));
    }
    let len = s.points.len() - 1;
    let index = h.index.min(len - 1);
    let kind = if cv_is_ep(s.kind, s.is_closed(), len, index) { PointKind::Edit } else { h.kind };
    if h.kind == PointKind::Control {
        let mut points = s.points.clone();
        points.remove(h.index);
        map.set_spline_points(h.node, points)?;
    } else if map.road(h.node).is_some() {
        map.remove_road_point(h.node, h.index)?;
    } else {
        let mut points = Curve::of(s, |p| p).edit_points();
        points.remove(h.index);
        write_eps(map, h.node, points)?;
    }
    Ok(PointHandle { index, kind, ..h })
}

impl SplineViewState {
    /// Vor dem allgemeinen Entf-Befehl. Auch bei Mindestlänge und Tastenwiederholung
    /// bleibt Entf beim Punkt, damit es niemals auf das Objekt durchfällt.
    pub fn edit_keys(
        &mut self, ctx: &egui::Context, map: &mut MapDocument, keys: &Keybinds,
        roads: &mut RoadViewState, view: &View, hovered: bool,
    ) -> Option<ModalTransform> {
        let node = map.selection.primary()?;
        let s = map.spline(node)?;
        let can_extend = s.points.len() >= 2 && self.points.pickable(PointKind::Edit);
        let mut action = None;
        ctx.input_mut(|input| input.events.retain(|e| {
            let egui::Event::Key { pressed: true, repeat, .. } = e else { return true };
            let cmd = if self.selected.is_some() && (keys.matches(e, Command::Delete) || keys.matches(e, Command::SplineDeleteAlternate)) {
                Command::Delete
            } else if can_extend && keys.matches(e, Command::SplineExtend) {
                Command::SplineExtend
            } else if can_extend && hovered && keys.matches(e, Command::SplineExtrude) {
                Command::SplineExtrude
            } else {
                return true;
            };
            if !repeat {
                action.get_or_insert(cmd);
            }
            false
        }));
        let cmd = action?;
        if map.in_transaction() || ctx.input(|i| i.pointer.any_down()) {
            return None;
        }
        if cmd == Command::SplineExtrude {
            let mouse = ctx.input(|i| i.pointer.latest_pos())?;
            map.begin_transaction(cmd.label());
            let previous = self.selected;
            let result = extend(map, node, previous, true);
            let transform = match result {
                Ok(h) => (|| {
                    let frame = GizmoFrame::new(&h.pivot(map)?, GizmoSpace::Local, view)?;
                    let mut point = PointMove::new(map, h)?;
                    point.extrusion = Some(Extrusion { previous });
                    self.selected = Some(h);
                    Some(ModalTransform::new(GizmoMode::Translate, frame, Vec2::new(mouse.x, mouse.y), Targets::Point(point)))
                })(),
                Err(e) => {
                    tracing::warn!("{e}");
                    None
                }
            };
            if transform.is_none() {
                map.cancel_transaction();
            }
            return transform;
        }
        let label = if cmd == Command::Delete { t!("Delete spline point") } else { cmd.label() };
        let result = map.with_transaction(label, |map| {
            let h = if cmd == Command::Delete {
                remove(map, self.selected.expect("Entf nur mit Punktauswahl"))?
            } else {
                extend(map, node, self.selected, false)?
            };
            roads.point_step(map, h, PointStep::Moved);
            roads.point_step(map, h, PointStep::Released);
            Ok::<_, SceneError>(h)
        });
        match result {
            Ok(h) => self.selected = Some(h),
            Err(e) => tracing::warn!("{e}"),
        }
        ctx.request_repaint();
        None
    }
}
