//! Viewport-Tab: Eingaben → Kamera, Paint-Callback → wgpu-Renderer, Overlay.

use eframe::egui::{self, Align2, Color32, FontId, PointerButton, Sense};
use eframe::egui_wgpu;
use render::glam::{Vec2, Vec3};
use render::{RenderSettings, RenderStats};

use crate::camera::{apply_navigation, EditorCamera, NavInput, NavOutcome, NavScheme, NavSettings};
use crate::panels::OpenMap;
use crate::theme::Theme;
use crate::viewport_render::ViewportCallback;

pub struct ViewportState {
    pub camera: EditorCamera,
    pub nav: NavSettings,
    pub render_settings: RenderSettings,
    pub has_wgpu: bool,
    pub stats: RenderStats,
    /// Letztes Navigationsergebnis (für die Repaint-Entscheidung).
    pub last_outcome: NavOutcome,
    /// Navigation läuft gerade (Maustaste gehalten).
    pub navigating: bool,
    /// Overlay mit Instanz-/Dreieckszahlen.
    pub show_polycount: bool,
    pub supports_wireframe: bool,
    /// Text, solange eine Map lädt.
    pub loading: Option<String>,
    /// Letzte Picking-Dauer in ms (Overlay).
    pub last_pick_ms: Option<f32>,
}

/// Mausrad-Ereignisse dieses Frames in "Rasten" (positiv = Rad vom Nutzer weg).
pub fn wheel_notches(events: &[egui::Event]) -> f32 {
    events
        .iter()
        .filter_map(|e| match e {
            egui::Event::MouseWheel { unit, delta, .. } => Some(match unit {
                egui::MouseWheelUnit::Line => delta.y,
                egui::MouseWheelUnit::Point => delta.y / 40.0,
                egui::MouseWheelUnit::Page => delta.y * 10.0,
            }),
            _ => None,
        })
        .sum()
}

pub fn ui(ui: &mut egui::Ui, st: &mut ViewportState, theme: &Theme, open: Option<&mut OpenMap>) {
    let rect = ui.available_rect_before_wrap();
    let resp = ui.allocate_rect(rect, Sense::click_and_drag());

    // ---- Eingabe
    let pressed_on = resp.is_pointer_button_down_on();
    let hovered = resp.hovered();
    let input = ui.input(|i| {
        let rmb = pressed_on && i.pointer.button_down(PointerButton::Secondary);
        let mmb = pressed_on && i.pointer.button_down(PointerButton::Middle);
        let key = |k| if i.key_down(k) { 1.0 } else { 0.0 };
        let fly_keys_active = rmb && st.nav.scheme == NavScheme::Giants;
        let move_axes = if fly_keys_active {
            Vec3::new(
                key(egui::Key::D) - key(egui::Key::A),
                key(egui::Key::E) - key(egui::Key::Q),
                key(egui::Key::W) - key(egui::Key::S),
            )
        } else {
            Vec3::ZERO
        };
        let delta = i.pointer.motion().unwrap_or(i.pointer.delta());
        NavInput {
            mouse_delta: if rmb || mmb { Vec2::new(delta.x, delta.y) } else { Vec2::ZERO },
            rmb_down: rmb,
            mmb_down: mmb,
            shift: i.modifiers.shift,
            wheel_notches: if hovered { wheel_notches(&i.events) } else { 0.0 },
            move_axes,
            dt: i.stable_dt,
            viewport_height_px: rect.height(),
        }
    });
    st.navigating = input.rmb_down || input.mmb_down;
    let outcome = apply_navigation(&mut st.camera, &st.nav, &input);
    st.last_outcome = outcome;
    if outcome.moved || outcome.continuous {
        // Nur während Bewegung kontinuierlich zeichnen; sonst reaktiv.
        ui.ctx().request_repaint();
    }
    if st.navigating {
        ui.ctx().set_cursor_icon(match st.nav.scheme {
            NavScheme::Giants => egui::CursorIcon::Crosshair,
            NavScheme::Blender if input.shift => egui::CursorIcon::Move,
            NavScheme::Blender => egui::CursorIcon::AllScroll,
        });
    }

    // ---- Picking (Linksklick, Strg = umschalten)
    if let Some(o) = open {
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let ndc = Vec2::new((pos.x - rect.left()) / rect.width() * 2.0 - 1.0, 1.0 - (pos.y - rect.top()) / rect.height() * 2.0);
                let ray = st.camera.ray(ndc, rect.width() / rect.height());
                let t = std::time::Instant::now();
                let hit = crate::picking::pick(&o.map, &o.sync, Some(&o.refs), &ray, st.camera.position, st.render_settings.use_view_distance);
                st.last_pick_ms = Some(t.elapsed().as_secs_f32() * 1e3);
                let ctrl = ui.input(|i| i.modifiers.command);
                match hit {
                    Some((node, _)) if ctrl => o.map.selection.toggle(node),
                    Some((node, _)) => o.map.selection.set([node]),
                    None if !ctrl => o.map.selection.clear(),
                    None => {}
                }
            }
        }
    }
    resp.context_menu(|ui| {
        let s = &mut st.render_settings;
        ui.add_enabled_ui(st.supports_wireframe, |ui| {
            if ui.radio(s.wireframe, "Wireframe").on_disabled_hover_text("GPU unterstützt kein Drahtgitter").clicked() {
                s.wireframe = true;
                ui.close();
            }
        });
        if ui.radio(!s.wireframe, "Schattiert").clicked() {
            s.wireframe = false;
            ui.close();
        }
        ui.separator();
        ui.checkbox(&mut s.show_grid, "Gitter");
        ui.checkbox(&mut st.show_polycount, "Polyanzahl");
        ui.checkbox(&mut s.show_terrain, "Terrain");
        ui.checkbox(&mut s.use_view_distance, "Sichtweite beachten (clipDistance)");
    });

    // ---- Rendering
    let painter = ui.painter_at(rect);
    if st.has_wgpu && rect.width() >= 1.0 && rect.height() >= 1.0 {
        let ppp = ui.ctx().pixels_per_point();
        let size_px = [(rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32];
        let aspect = rect.width() / rect.height();
        painter.add(egui_wgpu::Callback::new_paint_callback(
            rect,
            ViewportCallback { size_px, camera: st.camera.params(aspect), settings: st.render_settings },
        ));
    } else {
        painter.rect_filled(rect, 0.0, Color32::BLACK);
        painter.text(rect.center(), Align2::CENTER_CENTER, "wgpu nicht verfügbar", FontId::proportional(16.0), theme.error.c());
    }

    // ---- Overlay
    let weak = theme.text_weak.c();
    let font = FontId::proportional(theme.font_size - 1.0);
    painter.text(rect.left_bottom() + egui::vec2(8.0, -6.0), Align2::LEFT_BOTTOM, "persp", font.clone(), weak);
    if st.show_polycount {
        let p = st.camera.position;
        let s = &st.stats;
        let info = format!(
            "{} / {} Instanzen · {} Draws · {:.2} Mio. Dreiecke · {} Terrain-Chunks · Culling {:.2} ms\nFoliage {} / {} Instanzen · {} Zellen{} · {:.2} ms\nKamera {:.1} / {:.1} / {:.1}  ·  {}",
            s.visible_instances,
            s.instances,
            s.draw_calls,
            s.triangles as f64 / 1e6,
            s.terrain_chunks,
            s.cull_ms,
            s.foliage.visible,
            s.foliage.generated,
            s.foliage.cells,
            if s.foliage.pending > 0 { format!(" (+{} ausstehend)", s.foliage.pending) } else { String::new() },
            s.foliage.cpu_ms,
            p.x,
            p.y,
            p.z,
            st.nav.scheme.label(),
        );
        painter.text(rect.left_top() + egui::vec2(8.0, 6.0), Align2::LEFT_TOP, info, font.clone(), weak);
    }
    if let Some(l) = &st.loading {
        painter.text(rect.center(), Align2::CENTER_CENTER, l, FontId::proportional(theme.font_size + 4.0), theme.text.c());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_units_are_normalized_to_notches() {
        let ev = |unit, y| egui::Event::MouseWheel {
            unit,
            delta: egui::vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        };
        let events = vec![ev(egui::MouseWheelUnit::Line, 1.0), ev(egui::MouseWheelUnit::Point, -80.0), egui::Event::PointerGone];
        assert!((wheel_notches(&events) - (-1.0)).abs() < 1e-6);
    }
}
