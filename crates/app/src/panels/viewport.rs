//! Viewport-Tab: Eingaben → Kamera, Paint-Callback → wgpu-Renderer, Overlay.

use eframe::egui::{self, Align2, FontId, PointerButton, RichText, Sense};
use eframe::egui_wgpu;
use egui_phosphor::regular as icons;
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

/// Gibt `true` zurück, wenn der Datei-Dialog geöffnet werden soll.
pub fn ui(ui: &mut egui::Ui, st: &mut ViewportState, theme: &Theme, open: Option<&mut OpenMap>) -> bool {
    let has_map = open.is_some();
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
        let time = ui.input(|i| i.time) as f32;
        painter.add(egui_wgpu::Callback::new_paint_callback(
            rect,
            ViewportCallback {
                size_px,
                camera: st.camera.params(aspect),
                settings: RenderSettings { show_sky: has_map && st.render_settings.show_sky, ..st.render_settings },
                time,
            },
        ));
    } else if !st.has_wgpu {
        painter.rect_filled(rect, 0.0, theme.bg_input.c());
        painter.text(rect.center(), Align2::CENTER_CENTER, "wgpu nicht verfügbar", FontId::proportional(16.0), theme.error.c());
        return false;
    } else {
        return false;
    }

    let inset = rect.shrink(8.0);
    let color = theme.text.c();
    let font = FontId::proportional(theme.font_size - 1.0);
    let badge = |position, align: Align2, text: String| {
        let padding = egui::vec2(8.0, 5.0);
        let galley = painter.layout(text, font.clone(), color, (inset.width() - 2.0 * padding.x).max(0.0));
        let bounds = align.anchor_size(position, galley.size() + 2.0 * padding);
        painter.rect_filled(bounds, theme.compact_radius(), theme.bg_input.c());
        painter.galley(bounds.min + padding, galley, color);
    };
    if let Some(loading) = &st.loading {
        badge(rect.center(), Align2::CENTER_CENTER, loading.clone());
        return false;
    }
    if !has_map {
        const CARD_PADDING: u8 = 12;
        let size = egui::vec2(220.0, 86.0).min(inset.size().max(egui::Vec2::ZERO));
        let bounds = Align2::CENTER_CENTER.align_size_within_rect(size, rect);
        let mut overlay = ui.new_child(
            egui::UiBuilder::new().max_rect(bounds).layout(egui::Layout::top_down(egui::Align::Center)),
        );
        overlay.set_clip_rect(rect.intersect(ui.clip_rect()));
        return egui::Frame::new()
            .fill(theme.bg_panel.c())
            .stroke(egui::Stroke::new(1.0, theme.border.c()))
            .corner_radius(theme.control_radius() + CARD_PADDING)
            .inner_margin(egui::Margin::same(CARD_PADDING as i8))
            .show(&mut overlay, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Keine Map geladen").strong().size(theme.font_size + 3.0));
                ui.add_space(4.0);
                ui.button(format!("{}  Map öffnen…", icons::FOLDER_OPEN)).on_hover_text("Strg+O").clicked()
            })
            .inner;
    }

    badge(inset.left_bottom(), Align2::LEFT_BOTTOM, "Perspektive".into());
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
        badge(inset.left_top(), Align2::LEFT_TOP, info);
    }
    false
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

    #[test]
    fn empty_viewport_open_button_receives_the_click() {
        let ctx = egui::Context::default();
        let theme = Theme::default();
        theme.apply(&ctx);
        let mut st = ViewportState {
            camera: EditorCamera::default(),
            nav: NavSettings::default(),
            render_settings: RenderSettings::default(),
            has_wgpu: true,
            stats: RenderStats::default(),
            last_outcome: NavOutcome::default(),
            navigating: false,
            show_polycount: true,
            supports_wireframe: false,
            loading: None,
            last_pick_ms: None,
        };
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(440.0, 300.0)));
        let mut requested = false;
        let mut run = |events| {
            ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |root| {
                requested |= ui(root, &mut st, &theme, None);
            })
        };
        let initial = run(Vec::new());
        let pos = initial.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text().contains("Map öffnen") => Some(text.visual_bounding_rect().center()),
            _ => None,
        }).expect("Öffnen-Schaltfläche im leeren Viewport");
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(vec![egui::Event::PointerMoved(pos), click(true)]);
        run(vec![click(false)]);
        assert!(requested);
    }
}
