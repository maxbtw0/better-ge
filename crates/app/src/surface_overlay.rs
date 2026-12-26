//! Spline-Oberflächen im Viewport: Kontrollnetz (gelb), Control Vertices mit „u v“ und das Bearbeiten wie im GE.
//!
//! Klick wählt einen CV, Ziehen verschiebt ihn waagerecht, mit Shift nur in der Höhe. Ein Ziehvorgang ist ein
//! Undo-Schritt; Esc oder Rechtsklick bricht ab. Entf löscht die Spalte (U) des gewählten CV, Shift+Entf die
//! Zeile (V); Einfg und Shift+Einfg fügen eine ein.

use eframe::egui::{self, Align2, Color32, Rect, Stroke, StrokeKind};
use render::glam::{Mat4, Vec2, Vec3};
use scene::spline_surface::{Axis, SplineSurface};
use scene::{MapDocument, NodeId};

use crate::gizmo::View;
use crate::keybinds::{Command, Keybinds};
use crate::spline_overlay::{outlined_text, pos, PointDrag, PointHandle, PointKind, PICK_PX};

const CAGE: Color32 = Color32::from_rgb(255, 215, 60);
const SELECTED: Color32 = Color32::from_rgb(255, 140, 30);
/// Ab dieser Zahl von CVs entfallen die Beschriftungen, sonst verdecken sie die Fläche.
const MAX_LABELS: usize = 200;

/// Control Vertex einer Oberfläche.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cv {
    pub node: NodeId,
    pub u: usize,
    pub v: usize,
}

#[derive(Default)]
pub struct SurfaceViewState {
    pub hover: Option<Cv>,
    pub selected: Option<Cv>,
    drag: Option<PointDrag>,
    /// Mausposition beim Greifen; erst ab ein paar Pixeln wird verschoben.
    press: Vec2,
    moved: bool,
}

/// Ausgewählte Oberflächen mit Weltmatrix.
fn selected_surfaces(map: &MapDocument) -> impl Iterator<Item = (NodeId, &SplineSurface, Mat4)> {
    map.selection.nodes().iter().filter_map(|&n| Some((n, map.spline_surface(n)?, map.world_matrix(n)?)))
}

/// CV `cv`, sofern es ihn (noch) gibt und seine Oberfläche ausgewählt ist.
pub fn valid(map: &MapDocument, cv: Option<Cv>) -> Option<Cv> {
    let cv = cv?;
    let s = map.spline_surface(cv.node).filter(|_| map.selection.contains(cv.node))?;
    Some(Cv { u: cv.u.min(s.num_u - 1), v: cv.v.min(s.num_v - 1), ..cv })
}

/// Fügt am CV eine Spalte (`U`) bzw. Zeile (`V`) ein oder löscht sie.
pub fn edit_line(map: &mut MapDocument, cv: Cv, axis: Axis, insert: bool) {
    let Some(mut s) = map.spline_surface(cv.node).cloned() else { return };
    let at = if axis == Axis::U { cv.u } else { cv.v };
    if insert {
        s.insert_line(axis, at);
    } else if !s.remove_line(axis, at) {
        tracing::warn!("{}", t!("A spline surface needs at least three points per direction"));
        return;
    }
    if let Err(e) = map.set_spline_surface(cv.node, &s) {
        tracing::error!("{}", t!("Spline surface: {e}"));
    }
}

/// Tasten für den gewählten CV. Windows meldet Shift+Entf als Ausschneiden und Shift+Einfg als Einfügen.
fn take_line_edits(ctx: &egui::Context, keys: &Keybinds) -> Vec<(Axis, bool)> {
    let mut edits = Vec::new();
    ctx.input_mut(|i| {
        let shift = i.modifiers.shift && !i.modifiers.command && !i.modifiers.alt;
        i.events.retain(|e| {
            let edit = match e {
                egui::Event::Key { key: egui::Key::Insert, pressed: true, modifiers, .. } if !modifiers.command && !modifiers.alt => {
                    (if modifiers.shift { Axis::V } else { Axis::U }, true)
                }
                egui::Event::Key { key: egui::Key::Delete, pressed: true, modifiers, .. } if modifiers.shift_only() => (Axis::V, false),
                egui::Event::Paste(_) if shift => (Axis::V, true),
                egui::Event::Cut if shift => (Axis::V, false),
                e if keys.matches(e, Command::Delete) => (Axis::U, false),
                _ => return true,
            };
            edits.push(edit);
            false
        });
    });
    edits
}

impl SurfaceViewState {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Spalten und Zeilen per Taste. Vor den allgemeinen Tastenkürzeln aufrufen, sonst löscht Entf das Objekt.
    pub fn shortcuts(&self, ctx: &egui::Context, map: &mut MapDocument, keys: &Keybinds) {
        if map.in_transaction() || valid(map, self.selected).is_none() {
            return;
        }
        for (axis, insert) in take_line_edits(ctx, keys) {
            if let Some(cv) = valid(map, self.selected) {
                edit_line(map, cv, axis, insert);
            }
        }
    }

    fn hit(map: &MapDocument, view: &View, mouse: Vec2) -> Option<(Cv, Vec3, Mat4)> {
        let mut best: Option<(f32, (Cv, Vec3, Mat4))> = None;
        for (node, s, world) in selected_surfaces(map) {
            for (i, &p) in s.points.iter().enumerate() {
                let p = world.transform_point3(p);
                let Some(d) = view.project(p).map(|q| q.distance(mouse)) else { continue };
                if d <= PICK_PX && best.is_none_or(|b| d < b.0) {
                    best = Some((d, (Cv { node, u: i % s.num_u, v: i / s.num_u }, p, world)));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Hover, Auswahl und Ziehen der CVs. `true`, wenn die Maus einem CV gehört (kein Picking, kein Gizmo).
    pub fn input(&mut self, ui: &egui::Ui, map: &mut MapDocument, view: &View, resp: &egui::Response, keys: Option<&Keybinds>) -> bool {
        self.selected = valid(map, self.selected);
        let (pointer, pressed, down, cancel, shift) = ui.input(|i| {
            (
                i.pointer.latest_pos().map(|p| Vec2::new(p.x, p.y)),
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                keys.is_some_and(|k| k.pressed(i, Command::GizmoCancel)) || i.pointer.button_pressed(egui::PointerButton::Secondary),
                i.modifiers.shift,
            )
        });
        if let Some(d) = &mut self.drag {
            if !d.cancelled && (cancel || !map.in_transaction()) {
                if cancel {
                    map.cancel_transaction();
                }
                d.cancelled = true;
            }
            if let Some(p) = pointer.filter(|_| down && !d.cancelled) {
                self.moved |= p.distance(self.press) > 3.0;
                if let Some(target) = d.target(view, p).filter(|_| self.moved) {
                    if let Some(mut s) = map.spline_surface(d.handle.node).cloned() {
                        s.points[d.handle.index] = d.world_inv.transform_point3(target);
                        if let Err(e) = map.set_spline_surface(d.handle.node, &s) {
                            tracing::error!("{}", t!("Spline surface: {e}"));
                        }
                    }
                }
            }
            if !down {
                if !d.cancelled {
                    map.commit_transaction();
                }
                self.drag = None;
            }
            ui.ctx().request_repaint();
            return true;
        }
        self.hover = None;
        let Some(p) = pointer.filter(|_| resp.hovered()) else { return false };
        let hit = Self::hit(map, view, p);
        if pressed {
            self.selected = hit.map(|h| h.0);
        }
        let Some((cv, start, world)) = hit else { return false };
        self.hover = Some(cv);
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        // Auf 0 skalierte Oberflächen lassen sich nicht zurückrechnen
        if pressed && world.determinant().abs() > 1e-12 {
            let num_u = map.spline_surface(cv.node).map_or(0, |s| s.num_u);
            let handle = PointHandle { node: cv.node, index: cv.v * num_u + cv.u, kind: PointKind::Control };
            map.begin_transaction(t!("Move point of the spline surface"));
            self.drag = Some(PointDrag::begin(handle, start, shift, view, p, world));
            (self.press, self.moved) = (p, false);
        }
        true
    }

    pub fn paint(&self, painter: &egui::Painter, map: &MapDocument, view: &View) {
        for (node, s, world) in selected_surfaces(map) {
            let at: Vec<_> = s.points.iter().map(|&p| view.project(world.transform_point3(p)).map(pos)).collect();
            let stroke = Stroke::new(1.0, CAGE);
            for (i, &a) in at.iter().enumerate() {
                let (u, v) = (i % s.num_u, i / s.num_u);
                let right = (u + 1 < s.num_u).then(|| at[i + 1]).flatten();
                let below = (v + 1 < s.num_v).then(|| at[i + s.num_u]).flatten();
                for b in [right, below].into_iter().flatten() {
                    if let Some(a) = a {
                        painter.line_segment([a, b], stroke);
                    }
                }
            }
            for (i, q) in at.iter().enumerate() {
                let Some(q) = *q else { continue };
                let cv = Some(Cv { node, u: i % s.num_u, v: i / s.num_u });
                let (selected, hot) = (self.selected == cv, self.hover == cv);
                let size = if selected || hot { 10.0 } else { 7.0 };
                painter.rect_filled(Rect::from_center_size(q, egui::Vec2::splat(size)), 0.0, if selected { SELECTED } else { CAGE });
                if selected || hot {
                    painter.rect_stroke(Rect::from_center_size(q, egui::Vec2::splat(size + 3.0)), 0.0, Stroke::new(1.5, Color32::WHITE), StrokeKind::Middle);
                }
                if at.len() <= MAX_LABELS || selected || hot {
                    outlined_text(painter, q + egui::vec2(7.0, -5.0), Align2::LEFT_BOTTOM, &format!("{} {}", i % s.num_u, i / s.num_u), 12.0, Color32::WHITE);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::EditorCamera;
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2};

    fn map() -> (MapDocument, NodeId) {
        let mut m = MapDocument::from_document(i3dxml::Document::parse(r#"<i3D name="t" version="1.6"><Files/><Materials/><Shapes/><Scene/></i3D>"#).unwrap(), None, scene::PathConfig::default());
        let n = m.insert_object(scene::InsertKind::SplineSurface).unwrap();
        (m, n)
    }

    /// Bilder mit je einem Satz Ereignisse; liefert, ob die Maus zuletzt einem CV gehörte.
    fn frames(st: &mut SurfaceViewState, m: &mut MapDocument, view: &View, frames: Vec<(Modifiers, Vec<Event>)>) -> bool {
        let ctx = egui::Context::default();
        let mut consumed = false;
        for (modifiers, events) in std::iter::once((Modifiers::NONE, Vec::new())).chain(frames) {
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0)));
            let _ = ctx.run_ui(egui::RawInput { screen_rect, events, modifiers, ..Default::default() }, |ui| {
                st.shortcuts(ui.ctx(), m, &Keybinds::default());
                let resp = ui.allocate_rect(screen_rect.unwrap(), egui::Sense::click_and_drag());
                consumed = st.input(ui, m, view, &resp, Some(&Keybinds::default()));
            });
        }
        consumed
    }

    fn button(p: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }

    #[test]
    fn points_are_selected_dragged_and_lines_edited_with_the_keyboard() {
        let (mut m, n) = map();
        let mut cam = EditorCamera::default();
        cam.focus(Vec3::new(1.0, 0.0, 1.0), 2.0);
        let view = View::new(&cam, Vec2::ZERO, Vec2::new(800.0, 600.0));
        let screen = |p: Vec3| view.project(p).map(pos).unwrap();
        let before = m.spline_surface(n).unwrap().clone();
        let (a, b) = (screen(Vec3::new(1.0, 0.0, 1.0)), screen(Vec3::new(1.5, 0.0, 1.25)));
        let mut st = SurfaceViewState::default();
        let none = Modifiers::NONE;

        // Klick wählt nur
        assert!(frames(&mut st, &mut m, &view, vec![(none, vec![Event::PointerMoved(a)]), (none, vec![button(a, true)]), (none, vec![button(a, false)])]));
        assert_eq!(st.selected, Some(Cv { node: n, u: 1, v: 1 }));
        assert_eq!(m.undo_label(), Some("Insert Spline surface"), "ein Klick ändert nichts");

        // Ziehen bleibt in der Waagerechten
        let drag = vec![(none, vec![Event::PointerMoved(a)]), (none, vec![button(a, true)]), (none, vec![Event::PointerMoved(b)]), (none, vec![button(b, false)])];
        frames(&mut st, &mut m, &view, drag);
        let p = m.spline_surface(n).unwrap().point(1, 1);
        assert!((p - Vec3::new(1.5, 0.0, 1.25)).length() < 0.02, "{p}");
        assert!(m.undo());
        assert_eq!(*m.spline_surface(n).unwrap(), before, "ein Undo-Schritt");

        let key = |key, modifiers| (modifiers, vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
        let size = |m: &MapDocument| m.spline_surface(n).map(|s| (s.num_u, s.num_v));
        frames(&mut st, &mut m, &view, vec![key(egui::Key::Insert, none)]);
        assert_eq!(size(&m), Some((4, 3)));
        frames(&mut st, &mut m, &view, vec![(Modifiers::SHIFT, vec![Event::Paste("x".into())])]);
        assert_eq!(size(&m), Some((4, 4)));
        frames(&mut st, &mut m, &view, vec![(Modifiers::SHIFT, vec![Event::Cut])]);
        assert_eq!(size(&m), Some((4, 3)));
        frames(&mut st, &mut m, &view, vec![key(egui::Key::Delete, none)]);
        assert_eq!(size(&m), Some((3, 3)));
        frames(&mut st, &mut m, &view, vec![key(egui::Key::Delete, none)]);
        assert_eq!(size(&m), Some((3, 3)), "drei müssen bleiben, das Objekt auch");

        // Ohne gewählten CV gehören die Tasten wieder dem Objekt
        m.selection.clear();
        frames(&mut st, &mut m, &view, vec![(none, vec![])]);
        assert_eq!(st.selected, None);
    }
}
