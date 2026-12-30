//! Viewport-Tab: Eingaben → Kamera, Paint-Callback → wgpu-Renderer, Overlay.

use eframe::egui::{self, Align2, FontId, PointerButton, RichText, Sense};
use eframe::egui_wgpu;
use egui_phosphor::regular as icons;
use render::glam::{Vec2, Vec3};
use render::{RenderSettings, RenderStats};

use crate::camera::{apply_navigation, EditorCamera, NavInput, NavOutcome, NavScheme, NavSettings};
use crate::gizmo::{self, DragState, GizmoMode, GizmoSettings, Handle, ModalTransform, Targets};
use crate::keybinds::{Command, Gesture, Keybinds};
use crate::panels::OpenMap;
use crate::theme::Theme;
use crate::viewport_render::ViewportCallback;

pub struct ViewportState {
    pub camera: EditorCamera,
    pub nav: NavSettings,
    pub render_settings: RenderSettings,
    /// Auswahl ohne Markierung zeigen (Vorschau des Preseters).
    pub hide_selection: bool,
    /// Bedingungen der Umgebungsvorschau, nach denen `scene_lights` gefiltert ist.
    pub light_conditions: Option<u32>,
    /// Punkt-/Spotlichter der Szene (aus `apply_lights`).
    pub scene_lights: std::sync::Arc<Vec<render::LocalLight>>,
    /// Lichter und ihre Vorfahren: Änderungen an diesen Knoten berechnen die Beleuchtung neu.
    pub light_nodes: std::collections::HashSet<scene::NodeId>,
    pub has_wgpu: bool,
    pub stats: RenderStats,
    /// Letztes Navigationsergebnis (für die Repaint-Entscheidung).
    pub last_outcome: NavOutcome,
    /// Navigation läuft gerade (Maustaste gehalten).
    pub navigating: bool,
    /// Statistik oben links.
    pub show_polycount: bool,
    pub stats_overlay: crate::stats_overlay::StatsConfig,
    pub stats_cache: crate::stats_overlay::StatsCache,
    pub supports_wireframe: bool,
    pub gpu_features: render::wgpu::Features,
    /// Text, solange eine Map lädt.
    pub loading: Option<String>,
    /// Letzte Picking-Dauer in ms (Overlay).
    pub last_pick_ms: Option<f32>,
    /// Gizmo: Modus, Ausrichtung, Raster (persistent).
    pub gizmo: GizmoSettings,
    /// Laufender Gizmo-Zieh-Vorgang.
    pub gizmo_drag: Option<DragState>,
    pub blender_transforms: bool,
    pub blender_z_up_keys: bool,
    pub transform_guides: bool,
    pub modal_transform: Option<ModalTransform>,
    /// Übernehmen/Abbrechen gehört bis zum Loslassen dem Modus.
    pub modal_click: Option<PointerButton>,
    /// Der Viewport hat den laufenden Modus in diesem Frame verarbeitet.
    pub modal_seen: bool,
    /// Griff unter dem Mauszeiger.
    pub gizmo_hover: Option<Handle>,
    /// Gizmo-Einstellungen wurden in der Symbolleiste geändert → Config speichern.
    pub settings_changed: bool,
    /// Field Toolkit: Overlay und Zeichenmodus.
    pub fields: crate::field_overlay::FieldViewState,
    /// Hochgeladene Einfärbung des Terrains (Masken, Info-Layer, Farmlands).
    pub plane_overlay: crate::plane_overlay::Uploaded,
    pub roads: crate::road_overlay::RoadViewState,
    pub height_preview: crate::height_preview::HeightPreview,
    pub physics: crate::physics_view::PhysicsView,
    pub navmeshes: crate::navmesh_view::NavMeshView,
    pub manipulators: crate::height_manipulator::ManipulatorView,
    /// Zuletzt hochgeladene Linien: Kollisionen, Navigationsmeshes, Höhenmanipulatoren.
    pub overlay_lines: [Vec<crate::spline_overlay::LineSegment>; 3],
    /// Placeable Toolkit: Areas im Viewport.
    pub placeables: crate::placeable_overlay::PlaceableViewState,
    /// Terrain-Pinsel (Fenster „Terrain Brushes“): Einstellungen, Malmodus, Strich.
    pub brush: crate::terrain_brush::BrushState,
    /// Splines: GPU-Linien, Overlay und Punkt-Ziehen.
    pub splines: crate::spline_overlay::SplineViewState,
    /// Spline-Oberflächen: Kontrollnetz und CV-Bearbeitung.
    pub surfaces: crate::surface_overlay::SurfaceViewState,
    /// Strg+B: der nächste Linksklick setzt die Auswahl an die getroffene Stelle.
    pub placing: bool,
    /// Asset, das aus dem Asset Browser hierher gezogen wird.
    pub asset_drop: super::asset_browser::AssetDrop,
    /// Ansicht-Menü: Anzeigen/Auswählbar, Framed Rotate, Egoperspektive, Lupe.
    pub view: crate::view_options::ViewOptions,
    /// Nodes mit Symbol/Lichtform (Ansicht → Anzeigen).
    pub icons: crate::view_overlay::IconCache,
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

/// Pick-Strahl durch eine Bildschirmposition, ab der Near-Plane; dazu cos(Strahl, Blickrichtung) für den Far-Test.
fn click_ray(camera: &EditorCamera, rect: egui::Rect, pos: egui::Pos2) -> (crate::picking::Ray, f32) {
    let ndc = Vec2::new((pos.x - rect.left()) / rect.width() * 2.0 - 1.0, 1.0 - (pos.y - rect.top()) / rect.height() * 2.0);
    let mut ray = camera.ray(ndc, rect.width() / rect.height());
    let cos = ray.dir.dot(camera.forward()).max(1e-8);
    ray.origin += ray.dir * (camera.near / cos);
    (ray, cos)
}

/// Platzier-Modus (Strg+B): Linksklick setzt die Auswahl auf die Oberfläche unter dem Mauszeiger, Esc bricht ab.
/// Navigation (RMB/MMB) bleibt möglich. Gibt `true` zurück, solange der Modus die Eingabe besitzt.
fn place_input(ui: &egui::Ui, st: &mut ViewportState, o: &mut OpenMap, rect: egui::Rect, resp: &egui::Response, keys: Option<&Keybinds>) -> bool {
    if o.map.selection.is_empty() || keys.is_some_and(|k| k.take(ui.ctx(), Command::GizmoCancel)) {
        st.placing = false;
        return true;
    }
    if resp.hovered() && !st.navigating {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let (ray, cos) = click_ray(&st.camera, rect, pos);
            let skip = crate::placement::moved_nodes(&o.map);
            let max_dist = (st.camera.far - st.camera.near) / cos;
            match crate::placement::surface_point(o, &ray, st.camera.position, st.render_settings.use_view_distance, max_dist, &skip) {
                Some(p) => {
                    crate::placement::move_selection_to(&mut o.map, p);
                    st.placing = false;
                }
                None => tracing::info!("{}", t!("No surface under the mouse pointer")),
            }
        }
    }
    true
}

/// Gibt `true` zurück, wenn der Datei-Dialog geöffnet werden soll.
pub fn ui(ui: &mut egui::Ui, st: &mut ViewportState, theme: &Theme, open: Option<&mut OpenMap>, keys: &Keybinds, shortcuts_enabled: bool) -> bool {
    let mut open = open;
    let has_map = open.is_some();
    let rect = ui.available_rect_before_wrap();
    crate::mcp::remember_viewport(ui, rect);
    let resp = ui.allocate_rect(rect, Sense::click_and_drag());
    let make_view = |cam: &EditorCamera| gizmo::View::new(cam, Vec2::new(rect.left(), rect.top()), Vec2::new(rect.width(), rect.height()));
    let mut view = make_view(&st.camera);
    st.splines.points = crate::spline_overlay::PointOptions {
        show_cvs: st.view.show.spline_cvs,
        show_eps: st.view.show.spline_eps,
        pick_cvs: st.view.pick.spline_cvs,
        pick_eps: st.view.pick.spline_eps,
    };
    st.splines.hover = None;
    st.gizmo_hover = None;
    if let Some(o) = open.as_deref_mut() {
        st.splines.validate_selection(&o.map);
        if shortcuts_enabled && st.loading.is_none() && st.modal_transform.is_none() && st.modal_click.is_none()
            && st.fields.draw.is_none() && st.roads.draw.is_none() && !st.placing && !st.navigating
            && !ui.ctx().text_edit_focused() && ui.input(|i| i.focused && !i.pointer.secondary_down())
        {
            st.modal_transform = st.splines.edit_keys(ui.ctx(), &mut o.map, keys, &mut st.roads, &view, resp.hovered());
        }
    }
    let modal_consumed = open.as_deref_mut().is_some_and(|o| {
        modal_input(ui, st, o, &view, &resp, keys, shortcuts_enabled)
    });

    // ---- Eingabe
    let pressed_on = shortcuts_enabled && !modal_consumed && resp.is_pointer_button_down_on();
    let hovered = resp.hovered();
    // Terrain-Pinsel: Strg+Mausrad = Größe; Maustasten mit Operation gehören nicht der Kamera (Alt = doch)
    if shortcuts_enabled && !modal_consumed && st.loading.is_none() {
        st.brush.pre_input(ui, hovered);
    }
    let brush_buttons = st.brush.buttons(ui.input(|i| i.modifiers.alt), has_map && st.loading.is_none());
    let input = ui.input(|i| {
        let rmb = pressed_on && i.pointer.button_down(PointerButton::Secondary) && !brush_buttons[2];
        let mmb = pressed_on && i.pointer.button_down(PointerButton::Middle) && !brush_buttons[1];
        let key = |command| f32::from(i.key_down(keys.key(command).logical_key));
        let fly_keys_active = rmb && st.nav.scheme == NavScheme::Giants;
        let move_axes = if fly_keys_active {
            Vec3::new(
                key(Command::FlyRight) - key(Command::FlyLeft),
                key(Command::FlyUp) - key(Command::FlyDown),
                key(Command::FlyForward) - key(Command::FlyBackward),
            )
        } else {
            Vec3::ZERO
        };
        let delta = i.pointer.motion().unwrap_or(i.pointer.delta());
        NavInput {
            mouse_delta: if rmb || mmb { Vec2::new(delta.x, delta.y) } else { Vec2::ZERO },
            rmb_down: rmb,
            mmb_down: mmb,
            shift: keys.held(match st.nav.scheme { NavScheme::Giants => Gesture::Boost, NavScheme::Blender => Gesture::Pan }, i.modifiers),
            wheel_notches: if hovered && shortcuts_enabled && !modal_consumed { wheel_notches(&i.events) } else { 0.0 },
            move_axes,
            dt: i.stable_dt,
            viewport_height_px: rect.height(),
        }
    });
    st.navigating = input.rmb_down || input.mmb_down;
    st.nav.framed_rotate = st.view.framed_rotate;
    let mut outcome = apply_navigation(&mut st.camera, &st.nav, &input);
    // Egoperspektive: Augenhöhe über dem Terrain halten
    if st.view.first_person {
        if let Some(h) = open.as_deref().and_then(|o| o.terrain.as_deref()).and_then(|t| t.height_at_world(st.camera.position.x, st.camera.position.z)) {
            let y = h + crate::view_options::EYE_HEIGHT;
            if (st.camera.position.y - y).abs() > 1e-3 {
                st.camera.position.y = y;
                outcome.moved = true;
            }
        }
    }
    st.last_outcome = outcome;
    if outcome.moved {
        view = make_view(&st.camera);
    }
    if outcome.moved || outcome.continuous {
        ui.ctx().request_repaint();
    }
    if st.navigating {
        ui.ctx().set_cursor_icon(match st.nav.scheme {
            NavScheme::Giants => egui::CursorIcon::Crosshair,
            NavScheme::Blender if input.shift => egui::CursorIcon::Move,
            NavScheme::Blender => egui::CursorIcon::AllScroll,
        });
    }

    // ---- Gizmo (vor dem Picking: Klicks auf Griffe ändern die Auswahl nicht)
    if let Some(o) = open.as_deref_mut() {
        o.last_view_ray = Some(view.ray(Vec2::new(rect.center().x, rect.center().y)));
    }
    if let Some(o) = open.as_deref_mut() {
        let enabled = shortcuts_enabled && !modal_consumed && st.loading.is_none();
        super::asset_browser::viewport_drop(ui, &mut st.asset_drop, o, &view, rect, st.camera.far, st.render_settings.use_view_distance, enabled);
    }
    // Field-Toolkit-Zeichenmodus hat Vorrang vor Gizmo und Picking
    let tool_keys = (shortcuts_enabled && !ui.ctx().text_edit_focused()).then_some(keys);
    let brush_consumed = match open.as_deref_mut() {
        Some(o) if !modal_consumed && shortcuts_enabled && st.loading.is_none() => st.brush.input(ui, o, &view, &resp, tool_keys),
        Some(o) => {
            st.brush.finish(o);
            false
        }
        None => false,
    };
    let tool_consumed = brush_consumed
        || match open.as_deref_mut() {
            Some(o) if !modal_consumed && shortcuts_enabled && st.loading.is_none() && st.fields.draw.is_some() => {
                crate::field_overlay::draw_input(ui, &mut st.fields, o, &view, &resp, tool_keys)
            }
            _ => false,
        };
    // Road Toolkit: Zeichnen, Abschnitte ziehen, Kreuzung wählen
    let tool_consumed = tool_consumed
        || match open.as_deref_mut() {
            Some(o) if !modal_consumed && shortcuts_enabled && st.loading.is_none() => {
                let blocked = st.navigating || st.placing || st.gizmo_drag.is_some() || st.splines.drag.is_some();
                st.roads.input(ui, o, &view, &resp, tool_keys, blocked)
            }
            _ => false,
        };
    let drawing = st.fields.draw.is_some() || st.roads.draw.is_some();
    // ---- Strg+B: Auswahl an die angeklickte Stelle setzen (vor Gizmo und Picking)
    if let (Some(k), Some(o)) = (tool_keys, open.as_deref()) {
        if !modal_consumed && st.loading.is_none() && k.take(ui.ctx(), Command::PlaceAtClick) {
            st.placing = !o.map.selection.is_empty();
        }
    }
    if drawing || modal_consumed {
        st.placing = false;
    }
    let tool_consumed = tool_consumed
        || (st.placing
            && match open.as_deref_mut() {
                Some(o) if shortcuts_enabled && st.loading.is_none() => place_input(ui, st, o, rect, &resp, tool_keys),
                _ => false,
            });
    if tool_consumed {
        ui.ctx().request_repaint();
    }
    // ---- CVs der Spline-Oberflächen vor dem Gizmo: Der erste liegt genau auf dessen Mittelpunkt
    let surface_consumed = (st.surfaces.dragging() || (!modal_consumed && !tool_consumed && st.gizmo_drag.is_none() && !st.navigating))
        && match open.as_deref_mut() {
            Some(o) if shortcuts_enabled && st.loading.is_none() => st.surfaces.input(ui, &mut o.map, &view, &resp, tool_keys),
            _ => false,
        };
    let tool_consumed = tool_consumed || surface_consumed;
    // Punkte vor dem Gizmo: Der Startpunkt liegt oft genau im Skaliergriff des Objekts.
    if !modal_consumed && !tool_consumed && st.gizmo_drag.is_none() && st.splines.drag.is_none()
        && st.splines.selected.is_some() && resp.hovered() && tool_keys.is_some_and(|k| k.take(ui.ctx(), Command::GizmoCancel))
    {
        st.splines.selected = None;
    }
    let spline_consumed = !modal_consumed && !tool_consumed
        && (st.splines.drag.is_some() || (st.gizmo_drag.is_none() && !st.navigating))
        && match open.as_deref_mut() {
            Some(o) if shortcuts_enabled && st.loading.is_none() => st.splines.input(ui, o, &view, &resp, tool_keys, &mut st.roads),
            _ => false,
        };
    let gizmo_consumed = modal_consumed || tool_consumed || spline_consumed
        || match open.as_deref_mut() {
            Some(o) if shortcuts_enabled && st.loading.is_none() => gizmo_input(ui, st, o, &view, &resp, rect, keys, tool_keys.is_some()),
            _ => false,
        };
    if resp.clicked() && !gizmo_consumed {
        st.splines.selected = None;
    }

    // ---- Feld-Overlay: Klick auf Polygonpunkt oder Feld-Label wählt diesen Node (vor dem normalen Picking)
    let mut overlay_consumed = false;
    if let (Some(o), Some(pos), false) = (open.as_deref_mut(), resp.hover_pos(), st.navigating || gizmo_consumed || st.gizmo_hover.is_some()) {
        if st.fields.fields_visible() && st.fields.hit_test(o, &view, Vec2::new(pos.x, pos.y)).is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
    if let Some(o) = open.as_deref_mut() {
        if resp.clicked() && !gizmo_consumed {
            if let Some(pos) = resp.interact_pointer_pos() {
                if let Some(node) = st.fields.hit_test(o, &view, Vec2::new(pos.x, pos.y)) {
                    if ui.input(|i| keys.held(Gesture::ToggleSelection, i.modifiers)) {
                        o.map.selection.toggle(node);
                    } else {
                        o.map.selection.set([node]);
                    }
                    crate::app::transfer::note_pick(ui.ctx(), node);
                    overlay_consumed = true;
                }
            }
        }
    }

    // ---- Picking (Linksklick, Strg = umschalten)
    if let Some(o) = open.as_deref_mut() {
        if resp.clicked() && !gizmo_consumed && !overlay_consumed {
            if let Some(pos) = resp.interact_pointer_pos() {
                let (ray, cos) = click_ray(&st.camera, rect, pos);
                let t = std::time::Instant::now();
                let mouse = Vec2::new(pos.x, pos.y);
                let (show, pick) = (st.view.show, st.view.pick);
                // Symbole (Lichter, Kameras, …) und Spline-Kurven vor den Meshes
                let hit = crate::view_overlay::hit(&mut st.icons, &o.map, &view, show, pick, mouse)
                    .map(|n| (n, 0.0))
                    .or_else(|| pick.splines.then(|| st.splines.pick_line(&o.map, &view, mouse)).flatten())
                    .or_else(|| {
                        crate::view_overlay::pick_filtered(o, &ray, st.camera.position, st.render_settings.use_view_distance, pick)
                            .filter(|&(_, distance)| distance * cos <= st.camera.far - st.camera.near)
                    });
                st.last_pick_ms = Some(t.elapsed().as_secs_f32() * 1e3);
                // Höhenmanipulatoren haben kein Mesh; der vordere Treffer gewinnt
                let hit = match (hit, pick.meshes.then(|| crate::height_manipulator::pick(&o.map, &ray)).flatten()) {
                    (Some(h), Some(m)) if h.1 <= m.1 => Some(h),
                    (h, m) => m.or(h),
                };
                let toggle = ui.input(|i| keys.held(Gesture::ToggleSelection, i.modifiers));
                if let Some((node, _)) = hit {
                    crate::app::transfer::note_pick(ui.ctx(), node);
                }
                match hit {
                    Some((node, _)) if toggle => o.map.selection.toggle(node),
                    Some((node, _)) => o.map.selection.set([node]),
                    None if !toggle => o.map.selection.clear(),
                    None => {}
                }
            }
        }
    }
    if !modal_consumed {
        resp.context_menu(|ui| {
            let s = &mut st.render_settings;
            ui.add_enabled_ui(st.supports_wireframe, |ui| {
                if ui.radio(s.wireframe, t!("Wireframe")).on_disabled_hover_text(t!("GPU does not support wireframe")).clicked() {
                    s.wireframe = true;
                    ui.close();
                }
            });
            if ui.radio(!s.wireframe, t!("Shaded")).clicked() {
                s.wireframe = false;
                ui.close();
            }
            ui.separator();
            ui.checkbox(&mut s.show_grid, t!("Grid"));
            ui.checkbox(&mut st.show_polycount, t!("Statistics"));
            ui.checkbox(&mut s.show_terrain, t!("Terrain"));
            ui.checkbox(&mut s.use_view_distance, t!("Respect view distance (clipDistance)"));
        });
    }

    // ---- Rendering
    let painter = ui.painter_at(rect);
    let magnifier = st.view.magnifier.then(|| resp.hover_pos()).flatten().filter(|_| !st.navigating);
    if magnifier.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::None);
    }
    if st.has_wgpu && rect.width() >= 1.0 && rect.height() >= 1.0 {
        let ppp = ui.ctx().pixels_per_point();
        let size_px = [(rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32];
        let aspect = rect.width() / rect.height();
        let time = ui.input(|i| i.time) as f32;
        // Auch bei ruhender Kamera braucht sichtbares Wasser laufend neue Shader-Zeit.
        if st.stats.water_draws > 0 || st.stats.animated_shader || st.stats.adapting || st.stats.shadows_outdated {
            ui.ctx().request_repaint();
        }
        painter.add(egui_wgpu::Callback::new_paint_callback(
            rect,
            ViewportCallback {
                size_px,
                camera: st.camera.params(aspect),
                settings: RenderSettings {
                    background: if has_map { st.render_settings.background } else { render::Background::Dark },
                    show_selection: st.view.show.selected && !st.hide_selection,
                    show_decals: st.view.show.terrain_decals,
                    terrain_wireframe: st.view.show.terrain_wireframe && st.supports_wireframe,
                    magnifier: magnifier.map(|c| render::Magnifier {
                        center: [(c.x - rect.left()) * ppp, (c.y - rect.top()) * ppp],
                        radius: crate::view_options::MAGNIFIER_RADIUS * ppp,
                        zoom: crate::view_options::MAGNIFIER_ZOOM,
                    }),
                    ..st.render_settings
                },
                lights: st.scene_lights.clone(),
                time,
            },
        ));
    } else if !st.has_wgpu {
        painter.rect_filled(rect, 0.0, theme.bg_input.c());
        painter.text(rect.center(), Align2::CENTER_CENTER, t!("wgpu not available"), FontId::proportional(16.0), theme.error.c());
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
    if st.placing && has_map && st.loading.is_none() {
        badge(inset.center_top(), Align2::CENTER_TOP, t!("Click: place selection here · {} cancels", keys.text(Command::GizmoCancel)));
    }
    if let (Some(o), true) = (open.as_deref(), st.roads.toolkit_open && !st.placing && st.loading.is_none()) {
        if let Some(text) = st.roads.pending_text(&o.map) {
            badge(inset.center_bottom(), Align2::CENTER_BOTTOM, t!("{}  {text} · “Generate” in the Road Toolkit applies it", icons::WARNING));
        }
    }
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
                ui.label(RichText::new(t!("No I3D loaded")).strong().size(theme.font_size + 3.0));
                ui.add_space(4.0);
                ui.button(t!("{}  Open map…", icons::FOLDER_OPEN)).on_hover_text(keys.text(Command::Open)).clicked()
            })
            .inner;
    }

    if let Some(o) = open.as_deref_mut() {
        if st.brush.prepare(o) {
            ui.ctx().request_repaint();
        }
        st.fields.paint(&painter, o, &view);
        st.roads.paint(&painter, o, &view, theme.accent.c());
        st.placeables.paint(&painter, o, &view);
        st.brush.paint(&painter, o, &view, theme.accent.c());
        st.splines.paint(&painter, &o.map, &view);
        st.surfaces.paint(&painter, &o.map, &view);
        crate::view_overlay::paint(&painter, &mut st.icons, &o.map, &view, st.view.show, theme.accent_text());
        if st.view.show.bounding_volumes {
            crate::view_overlay::paint_bounding_volumes(&painter, o, &view);
        }
        super::asset_browser::paint_drop(ui, &st.asset_drop, &view, theme);
        if let Some(transform) = &st.modal_transform {
            transform.draw_group_crosses(&painter, &view, &o.map);
            if st.transform_guides {
                transform.draw_guides(&painter, &view);
            }
            badge(inset.left_bottom(), Align2::LEFT_BOTTOM, t!("{} · {} apply · {} cancel", transform.label(), keys.text(Command::ApplyTransform), keys.text(Command::GizmoCancel)));
        } else if !drawing {
            draw_gizmo(&painter, st, o, &view, theme);
        }
    }
    if st.modal_transform.is_none() {
        let projection = if st.camera.orthographic { t!("Orthographic") } else { t!("Perspective") };
        badge(inset.left_bottom(), Align2::LEFT_BOTTOM, projection.into());
    }
    if let (Some(o), true) = (open.as_deref(), st.show_polycount) {
        crate::stats_overlay::paint(&painter, inset, theme.font_size, &st.stats_overlay, &mut st.stats_cache, &o.map, &o.refs, &st.camera, &st.stats);
    }
    false
}

fn transform_pivot(st: &ViewportState, map: &scene::MapDocument) -> Option<render::glam::Mat4> {
    match st.splines.selected {
        Some(h) => h.pivot(map),
        None => gizmo::pivot_world(map),
    }
}

fn gizmo_mode(st: &ViewportState) -> GizmoMode {
    if st.splines.selected.is_some() { GizmoMode::Translate } else { st.gizmo.mode }
}

fn transform_targets(st: &ViewportState, map: &scene::MapDocument) -> Option<Targets> {
    if let Some(h) = st.splines.selected {
        return crate::spline_overlay::PointMove::new(map, h).map(Targets::Point);
    }
    let nodes = gizmo::drag_targets(map);
    (!nodes.is_empty() && nodes.iter().all(|t| t.parent_world.inverse().is_finite())).then_some(Targets::Nodes(nodes))
}

fn preview_transform(
    map: &mut scene::MapDocument, roads: &mut crate::road_overlay::RoadViewState,
    targets: &Targets, op: gizmo::Op,
    node_transforms: impl FnOnce() -> Vec<(scene::NodeId, scene::Transform)>,
) -> Result<(), scene::SceneError> {
    if let Targets::Point(point) = targets {
        let gizmo::Op::Translate(delta) = op else { unreachable!("Punkte lassen sich nur verschieben") };
        return point.update(map, roads, delta);
    }
    let nodes = node_transforms();
    if nodes.is_empty() {
        if map.transaction_len().is_some_and(|len| len > 0) {
            map.cancel_transaction();
            map.begin_transaction(targets.label());
        }
    } else {
        map.execute(scene::Command::SetTransforms { nodes })?;
    }
    Ok(())
}

fn finish_transform(o: &mut OpenMap, roads: &mut crate::road_overlay::RoadViewState, targets: &Targets) {
    if let Targets::Point(point) = targets {
        roads.point_step(&mut o.map, point.handle, crate::road_overlay::PointStep::Released);
    }
    o.map.commit_transaction();
}

impl ViewportState {
    pub fn cancel_modal(&mut self, map: &mut scene::MapDocument) -> bool {
        let Some(transform) = self.modal_transform.take() else { return false };
        if let Some(extrusion) = transform.extrusion() {
            self.splines.selected = extrusion.previous;
        }
        map.cancel_transaction();
        true
    }
}

fn modal_input(
    ui: &egui::Ui, st: &mut ViewportState, o: &mut OpenMap, view: &gizmo::View,
    resp: &egui::Response, keys: &Keybinds, shortcuts_enabled: bool,
) -> bool {
    if let Some(button) = st.modal_click {
        if !ui.input(|i| i.pointer.button_down(button)) {
            st.modal_click = None;
        }
        return true;
    }
    let extruding = st.modal_transform.as_ref().is_some_and(|t| t.extrusion().is_some());
    let allowed = shortcuts_enabled && (st.blender_transforms || extruding) && st.loading.is_none() && st.fields.draw.is_none() && st.roads.draw.is_none() && ui.input(|i| i.focused);
    if !allowed {
        return st.cancel_modal(&mut o.map);
    }
    if st.modal_transform.is_none() {
        if !resp.hovered() || st.gizmo_drag.is_some() || o.map.in_transaction()
            || ui.ctx().text_edit_focused() || ui.input(|i| i.pointer.any_down())
        {
            return false;
        }
        let start_mode = |event: &egui::Event| match event {
            egui::Event::Key { pressed: true, repeat, .. } => {
                [(Command::StartMove, gizmo::GizmoMode::Translate),
                 (Command::StartRotate, gizmo::GizmoMode::Rotate),
                 (Command::StartScale, gizmo::GizmoMode::Scale)].into_iter()
                    .find(|(cmd, _)| keys.matches(event, *cmd)).map(|(_, mode)| (mode, *repeat))
            }
            _ => None,
        };
        let Some((mode, repeat)) = ui.input(|i| i.events.iter().find_map(start_mode)) else {
            return false;
        };
        if st.splines.selected.is_some() && mode != GizmoMode::Translate {
            return false;
        }
        let Some((pointer, pivot)) = ui.input(|i| i.pointer.latest_pos()).zip(transform_pivot(st, &o.map)) else {
            return false;
        };
        let Some(frame) = gizmo::GizmoFrame::new(&pivot, gizmo::GizmoSpace::Local, view) else {
            return false;
        };
        let Some(targets) = transform_targets(st, &o.map) else { return false };
        ui.input_mut(|i| i.events.retain(|event| start_mode(event).is_none()));
        if repeat {
            return false;
        }
        o.map.begin_transaction(targets.label());
        st.modal_transform = Some(ModalTransform::new(mode, frame, Vec2::new(pointer.x, pointer.y), targets));
        st.gizmo_hover = None;
    }

    let transform = st.modal_transform.as_mut().unwrap();
    st.modal_seen = true;
    let (pointer, left, right, invert_snap) = ui.input(|i| {
        (i.pointer.latest_pos(), i.pointer.primary_pressed(), i.pointer.secondary_pressed(), keys.held(Gesture::InvertSnap, i.modifiers))
    });
    let mut confirm = left && resp.contains_pointer();
    let mut cancel = right || left && !confirm || !o.map.in_transaction();
    ui.input_mut(|i| i.events.retain(|event| {
        let egui::Event::Key { key, pressed: true, repeat, modifiers, .. } = event else { return true };
        if keys.matches(event, Command::GizmoCancel) {
            cancel = true;
        } else if keys.matches(event, Command::ApplyTransform) {
            confirm = true;
        } else if let Some((axis, plane)) = keys.transform_axis(*key, *modifiers) {
            if !repeat {
                transform.constrain(axis, plane, st.blender_z_up_keys);
            }
        } else if !modifiers.is_none() || !transform.type_number(*key) {
            return true;
        }
        false
    }));
    if !cancel {
        if let Some(p) = pointer {
            if let Some(op) = transform.update(view, Vec2::new(p.x, p.y), &st.gizmo.snap, st.gizmo.snap.enabled != invert_snap) {
                let result = preview_transform(&mut o.map, &mut st.roads, &transform.targets, op, || transform.node_transforms(op));
                if let Err(e) = result {
                    tracing::error!("{}", t!("Transform: {e}"));
                    cancel = true;
                }
            }
        }
    }
    if cancel || confirm {
        // Keine deckungsgleichen Endpunkte hinterlassen, wenn E ohne Bewegung bestätigt wird.
        let empty = extruding && !transform.has_translation() && st.splines.selected
            .and_then(|h| o.map.spline(h.node)).is_some_and(|s| !s.is_closed());
        if cancel || empty {
            st.cancel_modal(&mut o.map);
        } else {
            finish_transform(o, &mut st.roads, &transform.targets);
            st.modal_transform = None;
        }
        st.modal_click = if right { Some(PointerButton::Secondary) } else if left && resp.contains_pointer() {
            Some(PointerButton::Primary)
        } else {
            None
        };
    }
    true
}

/// Hover, Start, Ziehen, Abbruch und Ende des Gizmo-Ziehens. Gibt `true` zurück, wenn der
/// Klick dem Gizmo gehört (kein Picking).
fn gizmo_input(
    ui: &egui::Ui, st: &mut ViewportState, o: &mut OpenMap, view: &gizmo::View, resp: &egui::Response,
    rect: egui::Rect, keys: &Keybinds, keyboard: bool,
) -> bool {
    let (pointer, pressed, down, cancel, invert_snap) = ui.input(|i| {
        (
            i.pointer.latest_pos(),
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            (keyboard && keys.pressed(i, Command::GizmoCancel)) || i.pointer.button_pressed(PointerButton::Secondary),
            keys.held(Gesture::InvertSnap, i.modifiers),
        )
    });
    let pointer = pointer.map(|p| Vec2::new(p.x, p.y));
    let snap_on = st.gizmo.snap.enabled != invert_snap;

    if let Some(d) = &mut st.gizmo_drag {
        if !d.cancelled && cancel {
            o.map.cancel_transaction();
            d.cancelled = true;
            tracing::info!("{}", t!("Transformation cancelled"));
        }
        if !d.cancelled && !o.map.in_transaction() {
            // Transaktion von außen geschlossen (z. B. Strg+Z während des Ziehens): nicht ohne weiterziehen,
            // sonst entstünde pro Frame ein eigener Undo-Schritt.
            d.cancelled = true;
        }
        if down && !d.cancelled {
            if let Some(p) = pointer {
                let before = d.last_op;
                if let Some(op) = d.update(view, p, &st.gizmo.snap, snap_on) {
                    if Some(op) != before {
                        let result = preview_transform(&mut o.map, &mut st.roads, &d.targets, op,
                            || gizmo::apply_op(op, &d.frame, d.targets.nodes()));
                        if let Err(e) = result {
                            tracing::error!("{}", t!("Transform: {e}"));
                            o.map.cancel_transaction();
                            d.cancelled = true;
                        }
                    }
                }
            }
        }
        if !down {
            if !d.cancelled {
                finish_transform(o, &mut st.roads, &d.targets);
            }
            st.gizmo_drag = None;
        }
        return true;
    }

    st.gizmo_hover = None;
    let Some(p) = pointer else { return false };
    if !resp.hovered() || st.navigating || !rect.contains(egui::pos2(p.x, p.y)) {
        return false;
    }
    let Some(frame) = transform_pivot(st, &o.map).and_then(|w| gizmo::GizmoFrame::new(&w, st.gizmo.space, view)) else {
        return false;
    };
    st.gizmo_hover = gizmo::hit_test(&frame, view, gizmo_mode(st), p);
    if let (true, Some(handle)) = (pressed, st.gizmo_hover) {
        if let Some(targets) = transform_targets(st, &o.map) {
            o.map.begin_transaction(targets.label());
            st.gizmo_drag = Some(DragState::new(handle, frame, targets, view, p));
            return true;
        }
    }
    false
}

/// Gizmo am aktuellen Pivot und Wertanzeige beim Ziehen.
fn draw_gizmo(painter: &egui::Painter, st: &ViewportState, o: &OpenMap, view: &gizmo::View, theme: &Theme) {
    let Some(frame) = transform_pivot(st, &o.map).and_then(|w| gizmo::GizmoFrame::new(&w, st.gizmo.space, view)) else {
        return;
    };
    let drag = st.gizmo_drag.as_ref().filter(|d| !d.cancelled);
    gizmo::draw(painter, &frame, view, gizmo_mode(st), st.gizmo_hover, drag);
    if let (Some(d), Some(p)) = (drag, painter.ctx().pointer_latest_pos()) {
        if let Some(op) = d.last_op {
            let text = gizmo::op_label(d.handle, op, &d.frame);
            let galley = painter.layout_no_wrap(text, FontId::proportional(theme.font_size - 1.0), theme.text.c());
            let at = p + egui::vec2(18.0, 14.0);
            let bounds = egui::Rect::from_min_size(at, galley.size() + egui::vec2(12.0, 6.0));
            painter.rect_filled(bounds, theme.compact_radius(), theme.bg_input.c().gamma_multiply(0.92));
            painter.galley(at + egui::vec2(6.0, 3.0), galley, theme.text.c());
        }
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

    #[test]
    fn empty_viewport_open_button_receives_the_click() {
        let ctx = egui::Context::default();
        let theme = Theme::default();
        theme.apply(&ctx);
        let mut st = ViewportState {
            camera: EditorCamera::default(),
            nav: NavSettings::default(),
            render_settings: RenderSettings::default(),
            hide_selection: false,
            scene_lights: Default::default(),
            light_conditions: None,
            light_nodes: Default::default(),
            has_wgpu: true,
            stats: RenderStats::default(),
            last_outcome: NavOutcome::default(),
            navigating: false,
            show_polycount: true,
            stats_overlay: Default::default(),
            stats_cache: Default::default(),
            supports_wireframe: false,
            gpu_features: Default::default(),
            loading: None,
            last_pick_ms: None,
            gizmo: GizmoSettings::default(),
            gizmo_drag: None,
            blender_transforms: true,
            blender_z_up_keys: false,
            transform_guides: true,
            modal_transform: None,
            modal_click: None,
            modal_seen: false,
            gizmo_hover: None,
            settings_changed: false,
            fields: Default::default(),
            plane_overlay: Default::default(),
            roads: Default::default(),
            height_preview: Default::default(),
            physics: Default::default(),
            navmeshes: Default::default(),
            manipulators: Default::default(),
            surfaces: Default::default(),
            overlay_lines: Default::default(),
            placeables: Default::default(),
            brush: Default::default(),
            splines: Default::default(),
            placing: false,
            asset_drop: Default::default(),
            view: Default::default(),
            icons: Default::default(),
        };
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(440.0, 300.0)));
        let mut requested = false;
        let mut run = |events| {
            ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |root| {
                requested |= ui(root, &mut st, &theme, None, &Keybinds::default(), true);
            })
        };
        let initial = run(Vec::new());
        let pos = initial.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text().contains("Open map") => Some(text.visual_bounding_rect().center()),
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

    // ---------------------------------------------------------------- Gizmo im Viewport

    const GIZMO_MAP: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Asset>
    <Export program="GIANTS Editor 64bit" version="10.0.14"/>
  </Asset>
  <Files>
  </Files>
  <Materials>
  </Materials>
  <Shapes>
  </Shapes>
  <Scene>
    <TransformGroup name="a" nodeId="1">
      <TransformGroup name="b" translation="1 0 0" nodeId="2"/>
    </TransformGroup>
    <TransformGroup name="c" translation="0 0 5" nodeId="3"/>
  </Scene>
</i3D>
"#;

    fn test_state() -> ViewportState {
        let mut camera = EditorCamera::default();
        camera.look_at(Vec3::new(6.0, 5.0, 8.0), Vec3::ZERO);
        ViewportState {
            camera,
            nav: NavSettings::default(),
            render_settings: RenderSettings::default(),
            hide_selection: false,
            scene_lights: Default::default(),
            light_conditions: None,
            light_nodes: Default::default(),
            has_wgpu: true,
            stats: RenderStats::default(),
            last_outcome: NavOutcome::default(),
            navigating: false,
            show_polycount: false,
            stats_overlay: Default::default(),
            stats_cache: Default::default(),
            supports_wireframe: false,
            gpu_features: Default::default(),
            loading: None,
            last_pick_ms: None,
            gizmo: GizmoSettings::default(),
            gizmo_drag: None,
            blender_transforms: true,
            blender_z_up_keys: false,
            transform_guides: true,
            modal_transform: None,
            modal_click: None,
            modal_seen: false,
            gizmo_hover: None,
            settings_changed: false,
            fields: Default::default(),
            plane_overlay: Default::default(),
            roads: Default::default(),
            height_preview: Default::default(),
            physics: Default::default(),
            navmeshes: Default::default(),
            manipulators: Default::default(),
            surfaces: Default::default(),
            overlay_lines: Default::default(),
            placeables: Default::default(),
            brush: Default::default(),
            splines: Default::default(),
            placing: false,
            asset_drop: Default::default(),
            view: Default::default(),
            icons: Default::default(),
        }
    }

    fn test_map() -> OpenMap {
        let doc = i3dxml::Document::parse(GIZMO_MAP).unwrap();
        let map = scene::MapDocument::from_document(doc, Some("D:/maps/t/t.i3d".into()), scene::PathConfig::with_game_dir("G:/game"));
        let table = crate::render_sync::MeshTable::default();
        let sync = crate::render_sync::RenderSync::extract(&map, &table);
        let refs = crate::references::RefLibrary::new(map.path_config().clone(), 1, std::sync::Arc::new(|| {}));
        let terrain_tex = crate::terrain_tex::TerrainTexState::start(&map, || {});
        let foliage = crate::foliage::FoliageState::start(&map, || {});
        OpenMap { map, table, sync, refs, terrain_tex, foliage, terrain: None, fields_config: Default::default(), placeable_searched: false, last_view_ray: None, skin: Default::default() }
    }

    fn node(o: &OpenMap, name: &str) -> scene::NodeId {
        o.map.nodes().iter().copied().find(|&n| o.map.name(n) == name).unwrap()
    }

    #[test]
    fn visible_water_keeps_idle_viewport_animating() {
        let mut h = Harness::new();
        let repaint = |h: &mut Harness| {
            h.run(Vec::new()).viewport_output[&egui::ViewportId::ROOT].repaint_delay.is_zero()
        };
        for _ in 0..5 {
            repaint(&mut h);
        }
        assert!(!repaint(&mut h));
        h.st.stats.water_draws = 1;
        for _ in 0..60 {
            assert!(repaint(&mut h), "visible water needs another frame without input");
        }
        h.st.stats.water_draws = 0;
        h.st.stats.animated_shader = true;
        assert!(repaint(&mut h));
        h.st.stats.animated_shader = false;
        for _ in 0..5 {
            repaint(&mut h);
        }
        assert!(!repaint(&mut h));
    }

    struct Harness {
        ctx: egui::Context,
        theme: Theme,
        keys: Keybinds,
        st: ViewportState,
        o: OpenMap,
        rect: egui::Rect,
        mods: egui::Modifiers,
    }

    impl Harness {
        fn new() -> Harness {
            let ctx = egui::Context::default();
            let theme = Theme::default();
            theme.apply(&ctx);
            let mut h = Harness { ctx, theme, keys: Keybinds::default(), st: test_state(), o: test_map(), rect: egui::Rect::NOTHING, mods: egui::Modifiers::NONE };
            h.run(Vec::new());
            h
        }

        fn run(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0)));
            let (st, o, theme, rect) = (&mut self.st, &mut self.o, &self.theme, &mut self.rect);
            let keys = &self.keys;
            let modifiers = self.mods;
            self.ctx.run_ui(egui::RawInput { screen_rect, events, modifiers, ..Default::default() }, |root| {
                *rect = root.available_rect_before_wrap();
                ui(root, st, theme, Some(o), keys, true);
            })
        }

        fn guide_count(&mut self) -> usize {
            let width = self.rect.width();
            self.run(Vec::new()).shapes.iter().filter(|s| {
                matches!(&s.shape, egui::Shape::LineSegment { points, .. } if points[0].distance(points[1]) > width)
            }).count()
        }

        fn view(&self) -> gizmo::View {
            gizmo::View::new(&self.st.camera, Vec2::new(self.rect.left(), self.rect.top()), Vec2::new(self.rect.width(), self.rect.height()))
        }

        /// Bildschirmposition eines Weltpunkts.
        fn screen(&self, p: Vec3) -> egui::Pos2 {
            let s = self.view().project(p).unwrap();
            egui::pos2(s.x, s.y)
        }

        fn frame(&self) -> gizmo::GizmoFrame {
            let w = gizmo::pivot_world(&self.o.map).unwrap();
            gizmo::GizmoFrame::new(&w, self.st.gizmo.space, &self.view()).unwrap()
        }

        fn button(&mut self, pos: egui::Pos2, button: PointerButton, pressed: bool) {
            self.run(vec![egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE }]);
        }

        fn key(&mut self, key: egui::Key) {
            self.key_with(key, egui::Modifiers::NONE);
        }

        fn key_with(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
            self.run([true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }).to_vec());
        }

        /// Drücken bei `from`, in Schritten nach `to` ziehen (ohne Loslassen).
        fn press_and_move(&mut self, from: egui::Pos2, to: egui::Pos2) {
            self.run(vec![egui::Event::PointerMoved(from)]);
            self.button(from, PointerButton::Primary, true);
            for k in 1..=8 {
                self.run(vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 8.0))]);
            }
        }
    }

    #[test]
    fn drawing_a_field_centers_the_node_and_respects_the_configured_finish_key() {
        let mut h = Harness::new();
        h.keys.set_key(Command::FieldFinish, egui::KeyboardShortcut::new(egui::Modifiers::NONE, egui::Key::F8)).unwrap();
        // flaches Terrain 256 m, Höhe 1000/65535·255 ≈ 3,89 m
        let n = 257u32;
        let t = render::terrain::TerrainData::new(n, n, vec![1000; (n * n) as usize], 255.0, 1.0, render::glam::Mat4::IDENTITY);
        let y = t.height_at_world(0.0, 0.0).unwrap();
        h.o.terrain = Some(std::sync::Arc::new(t));
        h.st.camera.look_at(Vec3::new(0.0, 150.0, 60.0), Vec3::ZERO);
        h.st.fields.draw = Some(Default::default());
        h.run(Vec::new());
        let corners = [(-20.0, -20.0), (20.0, -20.0), (20.0, 20.0), (-20.0, 20.0)];
        for &(x, z) in &corners {
            let p = h.screen(Vec3::new(x, y, z));
            h.run(vec![egui::Event::PointerMoved(p)]);
            h.button(p, PointerButton::Primary, true);
            h.button(p, PointerButton::Primary, false);
        }
        assert_eq!(h.st.fields.draw.as_ref().unwrap().points.len(), 4);
        assert!(h.o.map.selection.is_empty(), "Klicks im Zeichenmodus picken nicht");
        h.key(egui::Key::Enter);
        assert!(h.st.fields.draw.is_some());
        h.key(egui::Key::F8);
        assert!(h.st.fields.draw.is_none());
        let set = h.o.map.field_set();
        assert_eq!(set.fields.len(), 1);
        let f = &set.fields[0];
        assert!((f.world - Vec3::new(0.0, y, 0.0)).length() < 0.6, "Node in der Mitte: {:?}", f.world);
        for (p, &(x, z)) in f.points.iter().zip(&corners) {
            assert!((p.world - Vec3::new(x, y, z)).length() < 0.3, "{:?}", p.world);
        }
        assert!((f.area_ha() - 0.16).abs() < 0.01);
        assert_eq!(h.o.map.selection.nodes(), [f.node]);
        assert!(h.o.map.undo());
        assert!(h.o.map.field_set().root.is_none(), "ein Undo-Schritt entfernt Feld und Wurzel");
    }

    /// Road Toolkit: 512 m ebenes Terrain, Werkzeug offen.
    fn road_harness() -> Harness {
        let mut h = Harness::new();
        let xml = r#"<i3D name="t" version="1.6"><Files><File fileId="1" filename="data/dem.png"/></Files><Materials></Materials><Shapes></Shapes>
<Scene><TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="2"/></Scene></i3D>"#;
        let mut map = scene::MapDocument::from_document(i3dxml::Document::parse(xml).unwrap(), Some("D:/maps/t/t.i3d".into()), scene::PathConfig::with_game_dir("G:/game"));
        map.attach_heightmap(terrain::Grid::new(257, 257));
        h.o.terrain = Some(std::sync::Arc::new(render::terrain::TerrainData::new(257, 257, vec![0; 257 * 257], 255.0, 2.0, render::glam::Mat4::IDENTITY)));
        h.o.map = map;
        h.st.camera.look_at(Vec3::new(0.0, 160.0, 60.0), Vec3::ZERO);
        h.st.roads = crate::road_overlay::RoadViewState::new();
        h.st.roads.toolkit_open = true;
        h.run(Vec::new());
        h
    }

    fn draw_road(h: &mut Harness, points: &[(f32, f32)]) {
        h.st.roads.draw = Some(Default::default());
        for &(x, z) in points {
            let p = h.screen(Vec3::new(x, 0.0, z));
            h.run(vec![egui::Event::PointerMoved(p)]);
            h.button(p, PointerButton::Primary, true);
            h.button(p, PointerButton::Primary, false);
        }
        h.key(egui::Key::Enter);
        assert!(h.st.roads.draw.is_none());
    }

    #[test]
    fn drawn_roads_snap_to_each_other_and_undo_in_one_step() {
        let mut h = road_harness();
        draw_road(&mut h, &[(-60.0, 0.0), (0.0, 0.0), (60.0, 0.0)]);
        assert_eq!(h.o.map.roads().len(), 1);
        // 5 m neben der Achse geklickt: rastet auf der Achse ein und bildet eine T-Kreuzung
        draw_road(&mut h, &[(20.0, -5.0), (20.0, -40.0)]);
        let j = h.o.map.road_junctions();
        assert_eq!((j.len(), j[0].label()), (1, "T junction"));
        assert!(j[0].pos.distance(Vec2::new(20.0, 0.0)) < 1.0, "{}", j[0].pos);
        let root = h.o.map.roads_root().unwrap();
        assert_eq!(h.o.map.children(root).len(), 4, "Splines, zwei erzeugte Straßen und ihre Kreuzung (Live-Vorschau)");
        // Klick auf den Kreuzungspunkt wählt sie, die Auswahl der Straße bleibt
        let selected = h.o.map.selection.nodes().to_vec();
        let p = h.screen(Vec3::new(j[0].pos.x, 0.0, j[0].pos.y));
        h.run(vec![egui::Event::PointerMoved(p)]);
        h.button(p, PointerButton::Primary, true);
        h.button(p, PointerButton::Primary, false);
        assert!(h.st.roads.junction.is_some_and(|q| q.distance(j[0].pos) < 0.1));
        assert_eq!(h.o.map.selection.nodes(), selected);
        assert!(h.o.map.undo());
        assert_eq!((h.o.map.roads().len(), h.o.map.road_junctions().len()), (1, 0));
        assert!(h.o.map.undo());
        assert!(h.o.map.roads_root().is_none());
    }

    /// Bugreport: „Zeichnen“ bei gewählter Straße soll sofort eine neue Straße mit deren Einstellungen anlegen.
    #[test]
    fn drawing_starts_a_new_road_like_the_selected_one() {
        let mut h = road_harness();
        draw_road(&mut h, &[(-60.0, 0.0), (0.0, 0.0), (60.0, 0.0)]);
        let first = h.o.map.roads()[0].clone();
        assert_eq!(h.o.map.selection.nodes(), [first.node]);
        let road = scene::roads::Road { width: 5.25, ..first.road.clone() };
        h.o.map.set_road(first.node, &road).unwrap();
        h.st.roads.start_draw(&mut h.o.map);
        assert!(h.o.map.selection.is_empty());
        for (x, z) in [(-40.0, -40.0), (40.0, -40.0)] {
            let p = h.screen(Vec3::new(x, 0.0, z));
            h.run(vec![egui::Event::PointerMoved(p)]);
            h.button(p, PointerButton::Primary, true);
            h.button(p, PointerButton::Primary, false);
        }
        h.key(egui::Key::Enter);
        let roads = h.o.map.roads();
        assert_eq!((roads.len(), roads[1].road.width), (2, 5.25));
        assert_eq!(h.o.map.selection.nodes(), [roads[1].node]);
        assert_eq!(roads[0].road, road);
    }

    /// Das Gelände folgt in der Vorschau, in der Map ändert es sich erst mit „Generieren“.
    #[test]
    fn ground_is_only_previewed_until_generated() {
        let mut h = road_harness();
        let ctx = egui::Context::default();
        h.o.map.edit_heights("Hang", [0, 0, 257, 257], |g, _| {
            for (i, v) in g.data.iter_mut().enumerate() {
                *v = (i / 257) as u16 * 30;
            }
        }).unwrap();
        let node = h.o.map.create_road(&[Vec3::new(-60.0, 0.0, 0.0), Vec3::new(60.0, 0.0, 0.0)], &Default::default()).unwrap();
        let before = h.o.map.heightmap().unwrap().data.clone();
        let preview = h.st.roads.preview_heights(&h.o.map, &ctx);
        assert!(preview.len() > 100);
        assert!(h.st.roads.pending_text(&h.o.map).unwrap().contains("preview"));
        assert!(h.o.map.heightmap().unwrap().data == before);
        // Ohne Live-Vorschau bleibt der Hinweis, das Gelände wird normal gezeigt
        h.st.roads.live = false;
        assert!(h.st.roads.preview_heights(&h.o.map, &ctx).is_empty() && h.st.roads.pending_text(&h.o.map).is_some());
        h.st.roads.live = true;
        h.o.map.generate_roads(Some(&[node]), true).unwrap();
        assert!(h.st.roads.preview_heights(&h.o.map, &ctx).is_empty());
        assert_eq!(h.st.roads.pending_text(&h.o.map), None);
        let g = h.o.map.heightmap().unwrap();
        assert!(preview.iter().all(|(&i, &v)| g.data[i].abs_diff(v) <= 3));
    }

    #[test]
    fn road_sections_are_dragged_by_their_ends_and_as_a_whole() {
        use scene::roads::{Section, SectionKind, Side};
        let mut h = road_harness();
        draw_road(&mut h, &[(-60.0, 0.0), (0.0, 0.0), (60.0, 0.0)]);
        let node = h.o.map.roads()[0].node;
        let path = h.o.map.road_path(node).unwrap();
        let mut road = h.o.map.road(node).unwrap();
        road.sections.push(Section { kind: SectionKind::sidewalk(), side: Side::Right, from: path.t_at(20.0), to: path.t_at(50.0) });
        h.o.map.set_road(node, &road).unwrap();
        let range = |h: &Harness| {
            let x = &h.o.map.road(node).unwrap().sections[0];
            [path.s_at(x.from), path.s_at(x.to)]
        };
        let drag = |h: &mut Harness, from: f32, to: f32| {
            // Streifen 1 m neben dem Fahrbahnrand, rechts der Spline = +z
            let at = |h: &Harness, s: f32| h.screen(Vec3::new(s - 60.0, 0.15, 4.75));
            let (a, b) = (at(h, from), at(h, to));
            h.press_and_move(a, b);
            h.button(b, PointerButton::Primary, false);
        };
        let near = |r: [f32; 2], want: [f32; 2]| assert!((r[0] - want[0]).abs() < 1.0 && (r[1] - want[1]).abs() < 1.0, "{r:?} statt {want:?}");
        drag(&mut h, 50.0, 90.0);
        near(range(&h), [20.0, 90.0]);
        assert_eq!(h.st.roads.section, Some(0));
        let sidewalk = |h: &Harness| h.o.map.nodes().iter().any(|&n| h.o.map.name(n) == "sidewalk01");
        assert!(sidewalk(&h), "Vorschau beim Loslassen");
        drag(&mut h, 20.0, 40.0);
        near(range(&h), [40.0, 90.0]);
        drag(&mut h, 60.0, 45.0);
        near(range(&h), [25.0, 75.0]);
        // Anfang nicht hinter das Ende
        drag(&mut h, 25.0, 110.0);
        near(range(&h), [73.0, 75.0]);
        for want in [[25.0, 75.0], [40.0, 90.0], [20.0, 90.0], [20.0, 50.0]] {
            assert!(h.o.map.undo());
            near(range(&h), want);
        }
        assert!(!sidewalk(&h));
    }

    /// Terrain-Pinsel: Harness mit 64-m-Terrain (Heightmap im Dokument und als CPU-Kopie), Höhen-Reiter aktiv.
    fn brush_harness() -> Harness {
        let mut h = Harness::new();
        let xml = r#"<i3D name="t" version="1.6"><Files><File fileId="1" filename="data/dem.png"/></Files>
<Scene><TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1"/>
<TransformGroup name="c" translation="0 0 5" nodeId="2"/></Scene></i3D>"#;
        let mut map = scene::MapDocument::from_document(i3dxml::Document::parse(xml).unwrap(), Some("D:/maps/t/t.i3d".into()), scene::PathConfig::with_game_dir("G:/game"));
        map.attach_heightmap(terrain::Grid::new(65, 65));
        let n = 65u32;
        h.o.terrain = Some(std::sync::Arc::new(render::terrain::TerrainData::new(n, n, vec![0; (n * n) as usize], 255.0, 1.0, render::glam::Mat4::IDENTITY)));
        h.o.map = map;
        h.st.camera.look_at(Vec3::new(0.0, 40.0, 30.0), Vec3::ZERO);
        let b = &mut h.st.brush;
        b.window_open = true;
        b.active = true;
        b.cfg.tab = crate::terrain_brush::BrushTab::Height;
        b.cfg.pen.size = 6.0;
        b.cfg.height.opacity = [1.0; 3];
        h.run(Vec::new());
        h
    }

    #[test]
    fn brush_stroke_raises_terrain_in_one_undo_step_and_alt_keeps_the_camera() {
        let mut h = brush_harness();
        let p = h.screen(Vec3::ZERO);
        h.run(vec![egui::Event::PointerMoved(p)]);
        assert!(h.st.brush.hover.is_some_and(|q| q.length() < 0.5), "Pinsel auf dem Terrain: {:?}", h.st.brush.hover);
        h.button(p, PointerButton::Primary, true);
        let q = h.screen(Vec3::new(3.0, 0.0, 0.0));
        h.run(vec![egui::Event::PointerMoved(q)]);
        assert!(h.o.map.in_stroke());
        h.button(q, PointerButton::Primary, false);
        assert!(!h.o.map.in_stroke());
        let raised = h.o.map.terrain_height_at(0.0, 0.0).unwrap();
        assert!(raised > 0.05, "angehoben: {raised}");
        assert_eq!(h.o.map.undo_label(), Some("Shape terrain"));
        assert!(h.o.map.selection.is_empty(), "Klicks im Malmodus picken nicht");
        assert!(h.o.map.undo());
        assert_eq!(h.o.map.terrain_height_at(0.0, 0.0), Some(0.0), "ein Strich = ein Undo-Schritt");
        // Alt gedrückt: Taste gehört der Kamera, kein Strich
        h.mods = egui::Modifiers::ALT;
        h.run(vec![egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::ALT }]);
        h.run(vec![egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::ALT }]);
        assert!(!h.o.map.can_undo(), "mit Alt wird nicht gemalt");
        // Pinsel aus: Tasten wieder bei Kamera/Auswahl
        h.mods = egui::Modifiers::NONE;
        h.st.brush.active = false;
        h.run(Vec::new());
        assert_eq!(h.st.brush.buttons(false, true), [false; 3]);
    }

    /// Review: Undo während des Malens bzw. Alt im laufenden Strich beenden den Strich, statt weiterzumalen.
    #[test]
    fn undo_or_alt_during_a_stroke_stops_painting() {
        let mut h = brush_harness();
        let p = h.screen(Vec3::ZERO);
        let q = h.screen(Vec3::new(3.0, 0.0, 0.0));
        h.run(vec![egui::Event::PointerMoved(p)]);
        h.button(p, PointerButton::Primary, true);
        assert!(h.o.map.undo(), "Strg+Z mitten im Strich");
        let after_undo = h.o.map.heightmap().unwrap().data.clone();
        h.run(vec![egui::Event::PointerMoved(q)]);
        h.run(vec![egui::Event::PointerMoved(p)]);
        assert!(!h.st.brush.in_stroke() && !h.o.map.in_stroke());
        assert_eq!(h.o.map.heightmap().unwrap().data, after_undo, "nach Undo wird nicht weitergemalt");
        assert!(h.o.map.can_redo(), "Redo bleibt erhalten");
        h.button(p, PointerButton::Primary, false);
        // Alt mitten im Strich
        h.button(p, PointerButton::Primary, true);
        assert!(h.st.brush.in_stroke());
        h.mods = egui::Modifiers::ALT;
        h.run(vec![egui::Event::PointerMoved(q)]);
        assert!(!h.st.brush.in_stroke(), "Alt beendet den Strich");
        let snapshot = h.o.map.heightmap().unwrap().data.clone();
        h.run(vec![egui::Event::PointerMoved(p)]);
        assert_eq!(h.o.map.heightmap().unwrap().data, snapshot);
    }

    #[test]
    fn ctrl_r_picks_the_height_and_ctrl_wheel_resizes_the_brush() {
        let mut h = brush_harness();
        h.o.map.edit_heights("t", [0, 0, 65, 65], |g, _| g.data.fill(65535 / 5)).unwrap();
        // CPU-Kopie bleibt flach (die App gleicht sie in sync_render ab) → Pinsel trifft bei y = 0, Wert aus dem Dokument
        let p = h.screen(Vec3::ZERO);
        h.run(vec![egui::Event::PointerMoved(p)]);
        h.key_with(egui::Key::R, egui::Modifiers::COMMAND);
        assert!((h.st.brush.cfg.height_opts.replace_height - 51.0).abs() < 0.05, "{} {:?} {:?} {}", h.st.brush.cfg.height_opts.replace_height, h.st.brush.hover, h.st.brush.message, h.st.modal_transform.is_some());
        assert!(h.st.brush.changed);
        let cam = h.st.camera.position;
        h.run(vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, 1.0), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::COMMAND }]);
        assert!((h.st.brush.cfg.pen.size - 6.0 * 1.12).abs() < 1e-3, "{}", h.st.brush.cfg.pen.size);
        assert_eq!(h.st.camera.position, cam, "Strg+Mausrad bewegt die Kamera nicht");
    }

    /// Nutzer-Bug: Info → farmlands gewählt, aber das Overlay erschien erst nach dem ersten Malen (Plane nicht
    /// geladen). Es muss sofort da sein, auch wenn der Mauszeiger noch im Pinsel-Fenster steht (kein Hover).
    #[test]
    fn info_layer_is_shown_as_soon_as_it_is_selected() {
        let dir = std::env::temp_dir().join("bettereditor_info_overlay");
        std::fs::create_dir_all(&dir).unwrap();
        let mut g = terrain::Grle::new(512, 512);
        for y in 0..512 {
            for x in 0..512 {
                g.set(x, y, 3);
            }
        }
        std::fs::write(dir.join("farm.grle"), g.encode().unwrap()).unwrap();
        let mut h = brush_harness();
        let xml = r#"<i3D name="t" version="1.6"><Files><File fileId="1" filename="dem.png"/><File fileId="2" filename="farm.png"/></Files>
<Scene><TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1"><Layers>
<InfoLayer name="farmlands" fileId="2" numChannels="8"><Group name="Lands" firstChannel="0" numChannels="8"><Option value="3" name="Farmland 3"/></Group></InfoLayer>
</Layers></TerrainTransformGroup></Scene></i3D>"#;
        let mut map = scene::MapDocument::from_document(i3dxml::Document::parse(xml).unwrap(), Some(dir.join("t.i3d")), scene::PathConfig::with_game_dir("G:/game"));
        let n = 513u32;
        map.attach_heightmap(terrain::Grid::new(n as usize, n as usize));
        h.o.map = map;
        h.o.terrain = Some(std::sync::Arc::new(render::terrain::TerrainData::new(n, n, vec![0; (n * n) as usize], 255.0, 1.0, render::glam::Mat4::IDENTITY)));
        // Blick schräg nach vorn: der Boden unter der Kamera liegt weit außerhalb des Bildes
        h.st.camera.look_at(Vec3::new(0.0, 60.0, 200.0), Vec3::new(0.0, 0.0, 0.0));
        h.st.brush.cfg.tab = crate::terrain_brush::BrushTab::Info;
        h.st.brush.cfg.info_opts.layer = "farmlands".into();
        let shown = |h: &mut Harness| {
            h.run(Vec::new());
            h.st.brush.overlay(&h.o.map).filter(|w| h.o.map.plane(w.file_id).is_some())
        };
        let farmlands = shown(&mut h).expect("Info-Layer sichtbar");
        assert!(farmlands.palette[3][3] > 0 && farmlands.palette[0][3] == 0);
        assert!(!h.o.map.can_undo() && h.o.map.dirty_planes().is_empty(), "Anzeigen ändert nichts");
        h.st.brush.cfg.info_opts.show = false;
        assert!(shown(&mut h).is_none());

        // Die Maske der prozeduralen Platzierung gibt es nur, solange der Pinsel an ist
        h.o.map.add_placement_mask("Wald").unwrap();
        h.st.brush.cfg.tab = crate::terrain_brush::BrushTab::Placement;
        h.st.brush.cfg.procedural.mode = crate::procedural::Mode::Masks;
        h.st.brush.active = true;
        assert!(shown(&mut h).is_some());
        h.st.brush.active = false;
        assert!(shown(&mut h).is_none());
    }

    /// „Entfernen“ im Foliage-Reiter: alles im MultiLayer (Standard), nur der Typ oder nur Typ + Zustand.
    #[test]
    fn foliage_remove_clears_the_multi_layer_the_type_or_the_state() {
        use crate::terrain_brush::{BrushTab, FoliageRemove};
        let dir = std::env::temp_dir().join("bettereditor_foliage_remove");
        std::fs::create_dir_all(&dir).unwrap();
        // links wheat (Typ 1) Zustand 2, Mitte wheat Zustand 3, rechts barley (Typ 2) Zustand 2
        let (wheat2, wheat3, barley2) = (1 | 2 << 2, 1 | 3 << 2, 2 | 2 << 2);
        let value = |x: usize| if x < 30 { wheat2 } else if x < 34 { wheat3 } else { barley2 };
        let mut g = terrain::Gdm::new(terrain::gdm::GdmHeader::new_fs25(64, 6, vec![], 2).unwrap());
        for y in 0..64 {
            for x in 0..64 {
                g.set(x, y, value(x));
            }
        }
        std::fs::write(dir.join("fruits.gdm"), g.encode()).unwrap();
        let xml = r#"<i3D name="t" version="1.6"><Files><File fileId="1" filename="dem.png"/><File fileId="2" filename="fruits.png"/></Files>
<Scene><TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1"><Layers><FoliageSystem cellSize="8">
<FoliageMultiLayer densityMapId="2" numChannels="6" numTypeIndexChannels="2"><FoliageType name="wheat"/><FoliageType name="barley"/></FoliageMultiLayer>
</FoliageSystem></Layers></TerrainTransformGroup></Scene></i3D>"#;
        let mut h = brush_harness();
        let mut map = scene::MapDocument::from_document(i3dxml::Document::parse(xml).unwrap(), Some(dir.join("t.i3d")), scene::PathConfig::with_game_dir("G:/game"));
        map.attach_heightmap(terrain::Grid::new(65, 65));
        h.o.map = map;
        let cfg = &mut h.st.brush.cfg;
        cfg.tab = BrushTab::Foliage;
        cfg.pen.hardness = 1.0;
        cfg.foliage_opts.foliage = "wheat".into();
        cfg.foliage_opts.state = 2;
        assert_eq!(cfg.foliage_opts.remove, FoliageRemove::MultiLayer, "Standard: alles entfernen");
        let p = h.screen(Vec3::ZERO);
        for (mode, left) in [
            (FoliageRemove::MultiLayer, [0, 0, 0]),
            (FoliageRemove::Type, [0, 0, barley2]),
            (FoliageRemove::TypeAndState, [0, wheat3, barley2]),
        ] {
            h.st.brush.cfg.foliage_opts.remove = mode;
            h.run(vec![egui::Event::PointerMoved(p)]);
            h.button(p, PointerButton::Secondary, true);
            h.button(p, PointerButton::Secondary, false);
            let img = h.o.map.plane(2).unwrap();
            assert_eq!([28, 32, 35].map(|x| img.get(x, 32)), left, "{mode:?}");
            assert_eq!(img.get(2, 2), wheat2, "außerhalb des Pinsels bleibt alles");
            assert!(h.o.map.undo());
        }
    }

    /// Boden im Foliage-Reiter: Malen ändert nur die gewählte Gruppe, „Entfernen“ alles, die Gruppe oder den Wert.
    #[test]
    fn foliage_tab_paints_the_ground_groups() {
        use crate::terrain_brush::{BrushTab, FoliageRemove};
        let dir = std::env::temp_dir().join("bettereditor_ground_brush");
        std::fs::create_dir_all(&dir).unwrap();
        // links Bodentyp 4, rechts 1; überall Richtung 3 (Kanal 4–6)
        let value = |x: usize| if x < 32 { 4 | 3 << 4 } else { 1 | 3 << 4 };
        let mut g = terrain::Gdm::new(terrain::gdm::GdmHeader::new_fs25(64, 7, vec![], 0).unwrap());
        for y in 0..64 {
            for x in 0..64 {
                g.set(x, y, value(x));
            }
        }
        std::fs::write(dir.join("ground.gdm"), g.encode()).unwrap();
        let xml = r#"<i3D name="t" version="1.6"><Files><File fileId="1" filename="dem.png"/><File fileId="2" filename="ground.png"/></Files>
<Scene><TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1"><Layers>
<DetailLayer name="terrainDetail" densityMapId="2" numDensityMapChannels="7"><Group name="GroundType" firstChannel="0" numChannels="4"><Option value="2" name="Cultivated"/></Group>
<Group name="GroundAngle" firstChannel="4" numChannels="3"><Option value="1" name="-22.5 Degrees"/></Group></DetailLayer>
</Layers></TerrainTransformGroup></Scene></i3D>"#;
        let mut h = brush_harness();
        let mut map = scene::MapDocument::from_document(i3dxml::Document::parse(xml).unwrap(), Some(dir.join("t.i3d")), scene::PathConfig::with_game_dir("G:/game"));
        map.attach_heightmap(terrain::Grid::new(65, 65));
        h.o.map = map;
        let cfg = &mut h.st.brush.cfg;
        cfg.tab = BrushTab::Foliage;
        cfg.pen.hardness = 1.0;
        cfg.foliage_opts.foliage = "terrainDetail".into();
        let p = h.screen(Vec3::ZERO);
        let mut stroke = |remove: FoliageRemove, group: &str, value: u32, button: PointerButton| {
            let f = &mut h.st.brush.cfg.foliage_opts;
            (f.remove, f.ground_group, f.ground_value) = (remove, group.into(), value);
            h.run(vec![egui::Event::PointerMoved(p)]);
            h.button(p, button, true);
            h.button(p, button, false);
            let img = h.o.map.plane(2).unwrap();
            let got = [28, 35].map(|x| img.get(x, 32));
            assert_eq!(img.get(2, 2), value_at_edge(), "außerhalb des Pinsels bleibt alles");
            assert!(h.o.map.undo());
            got
        };
        fn value_at_edge() -> u32 {
            4 | 3 << 4
        }
        let (add, remove) = (PointerButton::Primary, PointerButton::Secondary);
        assert_eq!(stroke(FoliageRemove::MultiLayer, "", 2, add), [2 | 3 << 4; 2], "ohne Gruppe: GroundType");
        assert_eq!(stroke(FoliageRemove::MultiLayer, "GroundAngle", 1, add), [4 | 1 << 4, 1 | 1 << 4]);
        assert_eq!(stroke(FoliageRemove::MultiLayer, "GroundType", 2, remove), [0, 0]);
        assert_eq!(stroke(FoliageRemove::Type, "GroundType", 2, remove), [3 << 4; 2]);
        assert_eq!(stroke(FoliageRemove::TypeAndState, "GroundType", 4, remove), [3 << 4, 1 | 3 << 4]);
    }

    /// Feld-Overlay an: Klick auf einen Polygonpunkt wählt den Punkt, Klick auf das Label (Name/ha) das Feld.
    #[test]
    fn clicking_field_overlay_selects_point_or_field() {
        let mut h = Harness::new();
        let n = 257u32;
        let t = render::terrain::TerrainData::new(n, n, vec![0; (n * n) as usize], 255.0, 1.0, render::glam::Mat4::IDENTITY);
        h.o.terrain = Some(std::sync::Arc::new(t));
        let pts = [Vec3::new(-20.0, 0.0, -20.0), Vec3::new(20.0, 0.0, -20.0), Vec3::new(20.0, 0.0, 20.0), Vec3::new(-20.0, 0.0, 20.0)];
        let field = crate::field_overlay::create_drawn_field(&mut h.o, &pts).unwrap();
        h.o.map.selection.clear();
        h.st.camera.look_at(Vec3::new(0.0, 120.0, 50.0), Vec3::ZERO);
        h.st.fields = crate::field_overlay::FieldViewState::new();
        h.st.fields.toolkit_open = true;
        h.run(Vec::new());
        let click = |h: &mut Harness, p: egui::Pos2| {
            h.run(vec![egui::Event::PointerMoved(p)]);
            h.button(p, PointerButton::Primary, true);
            h.button(p, PointerButton::Primary, false);
        };
        // Punkt 3 (20, 0, 20), knapp daneben geklickt
        let p3 = h.screen(Vec3::new(20.0, 0.0, 20.0)) + egui::vec2(3.0, -2.0);
        click(&mut h, p3);
        let point = h.o.map.field_set().fields[0].points[2].node;
        assert_eq!(h.o.map.selection.nodes(), [point], "Polygonpunkt ausgewählt");
        // Label in der Polygon-Mitte
        let label = h.screen(Vec3::new(0.0, 0.1, 0.0));
        click(&mut h, label);
        assert_eq!(h.o.map.selection.nodes(), [field], "Feld ausgewählt");
        // Overlay aus → normales Picking (nichts getroffen → Auswahl leer)
        h.st.fields.show_fields = false;
        click(&mut h, p3);
        assert!(h.o.map.selection.is_empty());
    }

    #[test]
    fn blender_move_switches_from_axis_to_plane_and_confirms_with_one_click() {
        let mut h = Harness::new();
        let a = node(&h.o, "a");
        h.o.map.selection.set([a]);
        let anchor = Vec3::new(0.7, 0.3, 0.0);
        let from = h.screen(anchor);
        let to = h.screen(anchor + Vec3::new(1.0, 0.8, 0.4));
        h.run(vec![egui::Event::PointerMoved(from)]);
        h.key(egui::Key::G);
        assert_eq!(h.guide_count(), 0);
        h.key(egui::Key::X);
        assert_eq!(h.guide_count(), 1);
        h.run(vec![egui::Event::PointerMoved(to)]);
        let first = h.o.map.local_transform(a).translation;
        assert!(first.x.abs() > 0.1);
        assert_eq!((first.y, first.z), (0.0, 0.0));
        h.key_with(egui::Key::X, egui::Modifiers::SHIFT);
        assert_eq!(h.guide_count(), 2);
        let second = h.o.map.local_transform(a).translation;
        assert_eq!(second.x, 0.0);
        assert!(second.length() > 0.1);
        h.st.transform_guides = false;
        assert_eq!(h.guide_count(), 0);
        h.button(to, PointerButton::Primary, true);
        h.button(to, PointerButton::Primary, false);
        assert_eq!(h.o.map.selection.nodes(), [a]);
        assert_eq!(h.o.map.local_transform(a).translation, second);
        assert!(h.o.map.undo());
        assert!(!h.o.map.can_undo());
        assert_eq!(h.o.map.local_transform(a).translation, Vec3::ZERO);
    }

    #[test]
    fn blender_rotation_cancels_and_plane_scale_accepts_with_enter() {
        let mut h = Harness::new();
        let a = node(&h.o, "a");
        h.o.map.selection.set([a]);
        let original = h.o.map.document().write();
        let center = h.screen(Vec3::ZERO);
        let from = center + egui::vec2(80.0, 0.0);
        let rotated = center + egui::vec2(0.0, 80.0);
        h.run(vec![egui::Event::PointerMoved(from)]);
        h.key(egui::Key::R);
        h.key(egui::Key::Y);
        h.run(vec![egui::Event::PointerMoved(rotated)]);
        assert!(h.o.map.local_transform(a).rotation_deg.y.abs() > 1.0);
        h.key(egui::Key::Escape);
        assert_eq!(h.o.map.document().write(), original);
        assert!(!h.o.map.can_undo());

        h.run(vec![egui::Event::PointerMoved(from)]);
        h.key(egui::Key::S);
        h.key_with(egui::Key::Y, egui::Modifiers::SHIFT);
        h.run(vec![egui::Event::PointerMoved(center + egui::vec2(160.0, 0.0))]);
        h.key(egui::Key::Enter);
        let scale = h.o.map.local_transform(a).scale;
        assert!((scale - Vec3::new(2.0, 1.0, 2.0)).abs().max_element() < 1e-4);
        assert!(h.o.map.can_undo());
    }

    #[test]
    fn remapped_transform_and_axis_accept_numbers() {
        use egui::Key::*;
        let mut h = Harness::new();
        let a = node(&h.o, "a");
        h.o.map.selection.set([a]);
        for (cmd, key) in [(Command::StartMove, M), (Command::AxisX, J), (Command::ApplyTransform, K)] {
            h.keys.set_key(cmd, egui::KeyboardShortcut::new(egui::Modifiers::NONE, key)).unwrap();
        }
        h.run(vec![egui::Event::PointerMoved(h.screen(Vec3::ZERO))]);
        for key in [M, J, Num3, K] { h.key(key); }
        assert!(h.st.modal_transform.is_none());
        assert_eq!(h.o.map.local_transform(a).translation, Vec3::X * 3.0);
    }

    #[test]
    fn numeric_transforms_use_initial_values_and_ignore_mouse() {
        use egui::Key::*;
        let mut h = Harness::new();
        let a = node(&h.o, "a");
        h.o.map.selection.set([a]);
        h.run(vec![egui::Event::PointerMoved(h.screen(Vec3::ZERO))]);
        for key in [R, X, Num9, Num0, Enter] { h.key(key); }
        assert!((h.o.map.local_transform(a).rotation_deg.x - 90.0).abs() < 0.001);
        for key in [S, Num2, Enter] { h.key(key); }
        assert_eq!(h.o.map.local_transform(a).scale, Vec3::splat(2.0));
        for key in [G, X, Minus, Num2, Comma, Num4, Backspace, Num5] { h.key(key); }
        h.run(vec![egui::Event::PointerMoved(h.screen(Vec3::Y))]);
        assert_eq!(h.o.map.local_transform(a).translation, Vec3::X * -2.5);
        h.key(Escape);
        assert_eq!(h.o.map.local_transform(a).translation, Vec3::ZERO);
        assert!(h.o.map.undo());
        assert_eq!(h.o.map.local_transform(a).scale, Vec3::ONE);
    }

    #[test]
    fn blender_z_up_swaps_axis_shortcuts_and_plane_lock() {
        for (z_up_keys, z_axis, y_axis, z_label) in [
            (false, Vec3::Z, Vec3::Y, "Z (World)"),
            (true, Vec3::Y, Vec3::Z, "Y (World)"),
        ] {
            let mut h = Harness::new();
            let a = node(&h.o, "a");
            h.o.map.selection.set([a]);
            h.st.blender_z_up_keys = z_up_keys;
            h.run(vec![egui::Event::PointerMoved(h.screen(Vec3::ZERO))]);
            h.key(egui::Key::G);
            h.key(egui::Key::Z);
            h.run(vec![egui::Event::PointerMoved(h.screen(z_axis))]);
            assert!((h.o.map.local_transform(a).translation - z_axis).length() < 1e-4);
            assert!(h.st.modal_transform.as_ref().unwrap().label().contains(z_label));

            h.key(egui::Key::Y);
            h.run(vec![egui::Event::PointerMoved(h.screen(y_axis))]);
            assert!((h.o.map.local_transform(a).translation - y_axis).length() < 1e-4);

            h.key_with(egui::Key::Z, egui::Modifiers::SHIFT);
            let in_plane = Vec3::X + y_axis;
            h.run(vec![egui::Event::PointerMoved(h.screen(in_plane))]);
            h.key(egui::Key::Enter);
            assert!((h.o.map.local_transform(a).translation - in_plane).length() < 1e-4);
        }
    }

    #[test]
    fn disabling_blender_transforms_leaves_r_available_for_the_gizmo() {
        let mut h = Harness::new();
        let a = node(&h.o, "a");
        h.o.map.selection.set([a]);
        h.st.blender_transforms = false;
        h.run(vec![egui::Event::PointerMoved(h.screen(Vec3::ZERO))]);
        h.key(egui::Key::R);
        assert!(h.st.modal_transform.is_none());
        assert!(h.keys.take(&h.ctx, Command::GizmoScale));
    }

    /// Kachel im Asset Browser nehmen, über den Viewport ziehen und loslassen.
    #[test]
    fn dragging_a_tile_places_the_asset_under_the_mouse() {
        use crate::panels::asset_browser::{self, AssetBrowserState, AssetSettings};
        let dir = crate::references::tests::temp_dir("asset-drag");
        let file = dir.join("maps/prefabs/tor.i3d");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"<i3D name="tor" version="1.6"><Scene><TransformGroup name="tor" nodeId="1"/></Scene></i3D>"#).unwrap();
        let mut h = Harness::new();
        let doc = i3dxml::Document::parse(GIZMO_MAP).unwrap();
        h.o.map = scene::MapDocument::from_document(doc, Some(dir.join("maps/t.i3d")), scene::PathConfig::with_game_dir("G:/game"));
        h.st.camera.look_at(Vec3::new(40.0, 30.0, 40.0), Vec3::new(40.0, 0.0, 0.0));
        let mut browser = AssetBrowserState::with_settings(AssetSettings { folder: dir.join("maps/prefabs"), reference: true });
        browser.show_folder();
        let mut frame = |h: &mut Harness, events: Vec<egui::Event>| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 700.0)));
            let (st, o, theme, keys, rect) = (&mut h.st, &mut h.o, &h.theme, &h.keys, &mut h.rect);
            let _ = h.ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |root| {
                egui::Panel::left("browser").exact_size(600.0).show(root, |ui| asset_browser::ui(ui, &mut browser, &mut st.asset_drop, Some(o), theme));
                *rect = root.available_rect_before_wrap();
                ui(root, st, theme, Some(o), keys, true);
                st.asset_drop.end_frame();
            });
            browser.first_tile()
        };
        let start = std::time::Instant::now();
        let tile = loop {
            if let Some(rect) = frame(&mut h, Vec::new()) {
                break rect.center();
            }
            assert!(start.elapsed().as_secs() < 10, "Kachel erscheint nicht");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let mut drag = |h: &mut Harness, to: egui::Pos2, cancel: bool| {
            frame(h, vec![egui::Event::PointerMoved(tile)]);
            frame(h, vec![button(tile, true)]);
            for k in 1..=5 {
                frame(h, vec![egui::Event::PointerMoved(tile + (to - tile) * (k as f32 / 5.0))]);
            }
            assert!(h.st.asset_drop.drag.is_some());
            if cancel {
                let event = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
                frame(h, vec![event(true), event(false)]);
            }
            frame(h, vec![button(to, false)]);
            for _ in 0..3 {
                frame(h, Vec::new());
            }
            assert!(h.st.asset_drop.drag.is_none());
        };
        let point = Vec3::new(45.0, 0.0, 5.0);
        let to = h.screen(point);
        assert!(h.rect.contains(to));

        drag(&mut h, to, true);
        drag(&mut h, tile + egui::vec2(0.0, 150.0), false);
        assert!(!h.o.map.can_undo(), "Esc und Loslassen im Browser fügen nichts ein");

        drag(&mut h, to, false);
        let n = h.o.map.selection.nodes()[0];
        assert_eq!((h.o.map.tag(n), h.o.map.name(n).as_str()), ("ReferenceNode", "tor"));
        let at = h.o.map.world_matrix(n).unwrap().w_axis.truncate();
        assert!((at - point).length() < 0.2, "{at}");
        assert!(h.o.map.undo() && !h.o.map.can_undo(), "ein Undo-Schritt");

        // Aus einem eigenen Fenster: liegt es über dem Viewport, landet nichts darunter.
        h.run(Vec::new());
        let to = h.screen(point);
        for (covered, placed) in [(true, false), (false, true)] {
            h.st.asset_drop.release_from_other_window(&file, to, covered);
            (0..3).for_each(|_| {
                h.run(Vec::new());
                h.st.asset_drop.end_frame();
            });
            assert!(h.st.asset_drop.drag.is_none());
            assert_eq!(h.o.map.can_undo(), placed);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dragging_the_x_arrow_moves_the_selection_in_one_undo_step() {
        let mut h = Harness::new();
        let a = node(&h.o, "a");
        h.o.map.selection.set([a]);
        h.run(Vec::new());
        let r = h.frame().radius;
        let from = h.screen(Vec3::X * r * 0.6);
        let to = h.screen(Vec3::X * (r * 0.6 + 3.0));
        h.press_and_move(from, to);
        assert!(h.st.gizmo_drag.is_some(), "Drag auf dem X-Pfeil gestartet");
        h.button(to, PointerButton::Primary, false);
        assert!(h.st.gizmo_drag.is_none());
        let t = h.o.map.local_transform(a);
        assert!((t.translation - Vec3::new(3.0, 0.0, 0.0)).abs().max_element() < 1e-2, "{}", t.translation);
        assert_eq!(h.o.map.selection.nodes(), [a], "Klick aufs Gizmo ändert die Auswahl nicht");
        assert_eq!(h.o.map.undo_label(), Some("Transform"));
        assert!(h.o.map.undo());
        assert!(!h.o.map.can_undo(), "genau ein Undo-Schritt");
        assert_eq!(h.o.map.local_transform(a).translation, Vec3::ZERO);
    }

    #[test]
    fn escape_cancels_the_drag_and_restores_the_document() {
        let mut h = Harness::new();
        let a = node(&h.o, "a");
        h.o.map.selection.set([a]);
        h.run(Vec::new());
        let original = h.o.map.document().write();
        let r = h.frame().radius;
        let from = h.screen(Vec3::Y * r * 0.6);
        let to = h.screen(Vec3::Y * (r * 0.6 + 2.0));
        h.press_and_move(from, to);
        assert_ne!(h.o.map.document().write(), original, "während des Ziehens bewegt");
        h.key(egui::Key::Escape);
        assert_eq!(h.o.map.document().write(), original, "Abbruch stellt byte-identisch wieder her");
        // weiteres Ziehen nach dem Abbruch tut nichts
        h.run(vec![egui::Event::PointerMoved(from)]);
        h.button(from, PointerButton::Primary, false);
        assert_eq!(h.o.map.document().write(), original);
        assert!(!h.o.map.can_undo());
    }

    #[test]
    fn multi_selection_skips_children_of_selected_parents() {
        let mut h = Harness::new();
        let (a, b, c) = (node(&h.o, "a"), node(&h.o, "b"), node(&h.o, "c"));
        h.o.map.selection.set([b, c, a]); // a = Primär (Pivot)
        h.run(Vec::new());
        let r = h.frame().radius;
        let from = h.screen(Vec3::Z * r * 0.6);
        let to = h.screen(Vec3::Z * (r * 0.6 + 1.0));
        h.press_and_move(from, to);
        h.button(to, PointerButton::Primary, false);
        let ta = h.o.map.local_transform(a).translation;
        assert!((ta - Vec3::new(0.0, 0.0, 1.0)).abs().max_element() < 1e-2, "{ta}");
        assert_eq!(h.o.map.local_transform(b).translation, Vec3::new(1.0, 0.0, 0.0), "Kind folgt nur über den Parent");
        let tc = h.o.map.local_transform(c).translation;
        assert!((tc - Vec3::new(0.0, 0.0, 6.0)).abs().max_element() < 1e-2, "{tc}");
        assert!(h.o.map.undo());
        assert!(!h.o.map.can_undo());
    }

    #[test]
    fn clicking_beside_the_gizmo_still_picks() {
        let mut h = Harness::new();
        let a = node(&h.o, "a");
        h.o.map.selection.set([a]);
        h.run(Vec::new());
        let far = egui::pos2(h.rect.left() + 20.0, h.rect.bottom() - 60.0);
        h.run(vec![egui::Event::PointerMoved(far)]);
        h.button(far, PointerButton::Primary, true);
        h.button(far, PointerButton::Primary, false);
        assert!(h.o.map.selection.is_empty(), "Klick ins Leere hebt die Auswahl auf");
    }

    // ---------------------------------------------------------------- Strg+B

    fn click(h: &mut Harness, world: Vec3) {
        let p = h.screen(world);
        h.run(vec![egui::Event::PointerMoved(p)]);
        h.button(p, PointerButton::Primary, true);
        h.button(p, PointerButton::Primary, false);
    }

    /// Strg+B, dann Klick: Auswahl landet auf der Bodenebene (ohne Terrain), Esc bricht ab, ein Undo-Schritt.
    #[test]
    fn ctrl_b_places_selection_at_clicked_point() {
        let mut h = Harness::new();
        let (a, b, c) = (node(&h.o, "a"), node(&h.o, "b"), node(&h.o, "c"));
        h.o.map.selection.set([c]);
        h.key_with(egui::Key::B, egui::Modifiers::COMMAND);
        assert!(h.st.placing);
        h.key(egui::Key::Escape);
        assert!(!h.st.placing, "Esc bricht ab");
        assert_eq!(h.o.map.selection.nodes(), [c], "Esc lässt die Auswahl stehen");

        h.key_with(egui::Key::B, egui::Modifiers::COMMAND);
        let target = Vec3::new(2.0, 0.0, -1.5);
        click(&mut h, target);
        assert!(!h.st.placing);
        let w = h.o.map.world_matrix(c).unwrap().w_axis.truncate();
        assert!(w.abs_diff_eq(target, 1e-3), "{w}");
        assert_eq!(h.o.map.selection.nodes(), [c], "Klick wählt nichts anderes");
        assert!(h.o.map.undo());
        assert!(h.o.map.world_matrix(c).unwrap().w_axis.truncate().abs_diff_eq(Vec3::new(0.0, 0.0, 5.0), 1e-6));

        // Mehrfachauswahl: Pivot (Primärauswahl) landet am Punkt, Kind b wird nicht doppelt bewegt
        h.o.map.selection.set([a, b, c]);
        h.o.map.selection.set_primary(c);
        h.key_with(egui::Key::B, egui::Modifiers::COMMAND);
        click(&mut h, target);
        let wc = h.o.map.world_matrix(c).unwrap().w_axis.truncate();
        let wa = h.o.map.world_matrix(a).unwrap().w_axis.truncate();
        let wb = h.o.map.world_matrix(b).unwrap().w_axis.truncate();
        assert!(wc.abs_diff_eq(target, 1e-3), "{wc}");
        assert!(wa.abs_diff_eq(target - Vec3::new(0.0, 0.0, 5.0), 1e-3), "Abstand bleibt: {wa}");
        assert!((wb - wa).abs_diff_eq(Vec3::X, 1e-5), "Kind relativ unverändert");
    }

    /// Strg+B setzt auf die Mesh-Oberfläche; das verschobene Objekt selbst ist kein Ziel.
    #[test]
    fn ctrl_b_places_on_mesh_surface_but_not_on_itself() {
        let mut h = Harness::new();
        let cube = h.o.map.insert_object(scene::InsertKind::Primitive(scene::Primitive::Cube)).unwrap();
        let (_, table) = crate::render_sync::build_geometry(&h.o.map);
        h.o.table = table;
        h.o.sync = crate::render_sync::RenderSync::extract(&h.o.map, &h.o.table);
        let id: u32 = h.o.map.attr(cube, "shapeId").unwrap().parse().unwrap();
        let top = h.o.map.shape_entity(id).unwrap().as_mesh().unwrap().positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        assert!(top > 0.1);
        let c = node(&h.o, "c");
        h.o.map.selection.set([c]);
        h.key_with(egui::Key::B, egui::Modifiers::COMMAND);
        click(&mut h, Vec3::new(0.1, top, 0.1));
        let w = h.o.map.world_matrix(c).unwrap().w_axis.truncate();
        assert!(w.abs_diff_eq(Vec3::new(0.1, top, 0.1), 1e-3), "auf dem Würfel: {w}");

        // Würfel selbst platzieren: der Strahl geht durch ihn hindurch auf den Boden
        h.o.map.selection.set([cube]);
        h.key_with(egui::Key::B, egui::Modifiers::COMMAND);
        click(&mut h, Vec3::new(0.1, top, 0.1));
        let w = h.o.map.world_matrix(cube).unwrap().w_axis.truncate();
        assert!(w.y.abs() < 1e-3, "nicht auf sich selbst: {w}");
    }

    // ---------------------------------------------------------------- Splines

    fn spline_harness() -> (Harness, scene::NodeId) {
        let mut h = Harness::new();
        let n = h.o.map.insert_object(scene::InsertKind::Spline).unwrap();
        h.o.map.set_spline_points(n, vec![[0.0, 0.0, 0.0], [5.0, 0.0, 5.0], [10.0, 0.0, 0.0]]).unwrap();
        h.o.map.clear_history();
        h.o.map.take_changes();
        h.st.camera.look_at(Vec3::new(5.0, 18.0, 9.0), Vec3::new(5.0, 0.0, 2.0));
        h.run(Vec::new());
        (h, n)
    }

    fn eps(h: &Harness, n: scene::NodeId) -> Vec<Vec3> {
        let s = h.o.map.spline(n).unwrap();
        let cvs: Vec<Vec3> = s.points.iter().map(|&p| Vec3::from(p)).collect();
        scene::spline::edit_points(s.kind, s.is_closed(), &cvs)
    }

    fn select_point(h: &mut Harness, p: Vec3) {
        let pos = h.screen(p);
        h.run(vec![egui::Event::PointerMoved(pos)]);
        h.button(pos, PointerButton::Primary, true);
        h.button(pos, PointerButton::Primary, false);
        assert!(!h.o.map.in_transaction());
        assert!(!h.o.map.can_undo(), "Punktauswahl ist keine Änderung");
    }

    #[test]
    fn spline_insert_continues_the_nearer_end_and_keeps_old_edit_points() {
        let (mut h, n) = spline_harness();
        let before = eps(&h, n);
        h.run(vec![egui::Event::PointerMoved(h.screen(before[1]))]);
        h.key(egui::Key::Insert);
        let after = eps(&h, n);
        assert_eq!(after.len(), 4);
        assert!(after[3].distance(2.0 * before[2] - before[1]) < 1e-4);
        assert!(after.iter().zip(&before).all(|(a, b)| a.distance(*b) < 1e-4));
        assert!(h.o.map.undo());
        assert_eq!(eps(&h, n), before);
        select_point(&mut h, before[0]);
        h.key(egui::Key::Insert);
        h.key(egui::Key::Insert);
        let after = eps(&h, n);
        assert_eq!(after.len(), 5);
        assert!(after[0].distance(3.0 * before[0] - 2.0 * before[1]) < 1e-4);
        assert_eq!(h.st.splines.selected.unwrap().index, 0);
    }

    #[test]
    fn spline_extrude_places_from_endpoint_in_one_step_or_cancels() {
        use egui::Key::*;
        let (mut h, n) = spline_harness();
        let before = eps(&h, n);
        select_point(&mut h, before[1]);
        let old_selection = h.st.splines.selected;
        for key in [E, X, Num3, Escape] { h.key(key); }
        assert_eq!(eps(&h, n), before);
        assert_eq!(h.st.splines.selected, old_selection);
        assert!(!h.o.map.can_undo());
        for key in [E, X, Num2, Backspace, Num4, Enter] { h.key(key); }
        let after = eps(&h, n);
        assert_eq!(after.len(), 4);
        assert!(after[3].distance(before[2] + Vec3::X * 4.0) < 1e-4);
        assert_eq!(h.st.splines.selected.unwrap().index, 3);
        assert!(h.o.map.undo());
        assert_eq!(eps(&h, n), before);
        assert!(!h.o.map.can_undo());
    }

    #[test]
    fn spline_delete_and_backspace_remove_only_the_point_and_protect_minimum() {
        for key in [egui::Key::Delete, egui::Key::Backspace] {
            let (mut h, n) = spline_harness();
            let before = eps(&h, n);
            select_point(&mut h, before[1]);
            h.key(key);
            assert_eq!(eps(&h, n), [before[0], before[2]]);
            h.key(egui::Key::Delete);
            assert!(!h.ctx.input(|i| h.keys.pressed(i, Command::Delete)), "kein Entf für das ganze Objekt");
            assert_eq!(eps(&h, n).len(), 2);
            assert_eq!(h.o.map.selection.primary(), Some(n));
            assert!(h.o.map.undo());
            assert_eq!(eps(&h, n), before);
            assert!(!h.o.map.can_undo());
        }
    }

    #[test]
    fn spline_delete_blue_point_leaves_other_cvs_unchanged() {
        let (mut h, n) = spline_harness();
        let mut points = vec![[0.0, 0.0, 0.0], [3.0, 0.0, 5.0], [6.0, 0.0, 2.0], [10.0, 0.0, 0.0]];
        h.o.map.set_spline_points(n, points.clone()).unwrap();
        h.o.map.clear_history();
        select_point(&mut h, Vec3::from(points.remove(1)));
        h.key(egui::Key::Delete);
        assert_eq!(h.o.map.spline(n).unwrap().points, points);
    }

    #[test]
    fn spline_point_at_origin_takes_priority_and_moves_with_g() {
        use egui::Key::*;
        let (mut h, n) = spline_harness();
        let before = eps(&h, n);
        select_point(&mut h, before[0]);
        h.run(vec![egui::Event::PointerMoved(h.screen(before[1]))]);
        for key in [G, X, Num2, Enter] { h.key(key); }
        let after = eps(&h, n);
        assert!((after[0] - before[0] - Vec3::X * 2.0).length() < 1e-4);
        assert!((after[1] - before[1]).length() < 1e-4 && after[2] == before[2]);
        assert_eq!(h.o.map.local_transform(n).translation, Vec3::ZERO);
        assert_eq!(h.o.map.undo_label(), Some("Move spline point"));
        assert!(h.o.map.undo());
        assert_eq!(eps(&h, n), before);
        assert!(!h.o.map.can_undo());
    }

    #[test]
    fn spline_point_cancel_keeps_selection_and_second_escape_returns_to_object() {
        use egui::Key::*;
        let (mut h, n) = spline_harness();
        let before = eps(&h, n);
        select_point(&mut h, before[1]);
        h.key(G);
        h.run(vec![egui::Event::PointerMoved(h.screen(before[1] + Vec3::X))]);
        assert!(eps(&h, n)[1].distance(before[1]) > 0.5);
        h.key(Escape);
        assert_eq!(eps(&h, n), before);
        assert!(!h.o.map.can_undo());
        assert!(h.st.splines.selected.is_some());
        h.key(Escape);
        assert!(h.st.splines.selected.is_none());
        for key in [G, X, Num3, Enter] { h.key(key); }
        assert_eq!(h.o.map.local_transform(n).translation, Vec3::X * 3.0);
        assert_eq!(eps(&h, n), before);
    }

    #[test]
    fn spline_point_world_delta_respects_rotated_scaled_spline_and_pick_filter() {
        use egui::Key::*;
        let (mut h, n) = spline_harness();
        let mut tr = h.o.map.local_transform(n);
        tr.rotation_deg.y = 90.0;
        tr.scale = Vec3::new(1.0, 1.0, 2.0);
        tr.translation = Vec3::new(5.0, 0.0, 2.0);
        h.o.map.execute(scene::Command::SetTransforms { nodes: vec![(n, tr)] }).unwrap();
        h.o.map.clear_history();
        select_point(&mut h, tr.translation);
        for key in [G, X, Num4, Enter] { h.key(key); }
        let world = h.o.map.world_matrix(n).unwrap();
        assert!(world.transform_point3(eps(&h, n)[0]).distance(tr.translation + Vec3::X * 4.0) < 1e-4);
        assert_eq!(h.o.map.local_transform(n), tr);
        h.st.view.pick.spline_eps = false;
        h.run(Vec::new());
        assert!(h.st.splines.selected.is_none());
    }

    #[test]
    fn spline_point_gizmo_moves_only_the_selected_cv() {
        let (mut h, n) = spline_harness();
        let before = h.o.map.spline(n).unwrap().points.clone();
        let cv = Vec3::from(before[1]);
        select_point(&mut h, cv);
        let radius = h.view().world_per_px(cv) * gizmo::RADIUS_PX;
        let grab = cv + Vec3::X * radius * 0.75;
        let to = h.screen(grab + Vec3::X * 1.5);
        h.press_and_move(h.screen(grab), to);
        h.button(to, PointerButton::Primary, false);
        let after = &h.o.map.spline(n).unwrap().points;
        assert!((Vec3::from(after[1]) - cv - Vec3::X * 1.5).length() < 0.01);
        assert_eq!((after[0], after[2]), (before[0], before[2]));
        assert_eq!(h.o.map.local_transform(n).translation, Vec3::ZERO);
        assert!(h.o.map.undo());
        assert_eq!(h.o.map.spline(n).unwrap().points, before);
        assert!(!h.o.map.can_undo());
    }

    #[test]
    fn dragging_the_red_edit_point_moves_it_on_the_curve_in_one_undo_step() {
        let (mut h, n) = spline_harness();
        let before = eps(&h, n);
        let from = h.screen(before[1]);
        let to = h.screen(before[1] + Vec3::new(2.0, 0.0, 1.0));
        h.press_and_move(from, to);
        assert!(h.st.splines.drag.is_some(), "Drag auf dem roten Punkt gestartet");
        h.button(to, PointerButton::Primary, false);
        let after = eps(&h, n);
        assert!((after[1] - (before[1] + Vec3::new(2.0, 0.0, 1.0))).length() < 0.05, "{} → {}", before[1], after[1]);
        assert!((after[0] - before[0]).length() < 1e-4 && (after[2] - before[2]).length() < 1e-4, "S und E bleiben");
        assert_eq!(h.o.map.selection.nodes(), [n], "Klick auf den Punkt ändert die Auswahl nicht");
        assert_eq!(h.o.map.undo_label(), Some("Move spline point"));
        assert!(h.o.map.undo());
        assert_eq!(eps(&h, n), before);
    }

    #[test]
    fn dragging_the_blue_control_vertex_moves_the_cv_and_escape_cancels() {
        let (mut h, n) = spline_harness();
        let cv = Vec3::from(h.o.map.spline(n).unwrap().points[1]);
        let from = h.screen(cv);
        let to = h.screen(cv + Vec3::new(-1.0, 0.0, 2.0));
        h.press_and_move(from, to);
        assert_eq!(h.st.splines.drag.as_ref().map(|d| d.handle.kind), Some(crate::spline_overlay::PointKind::Control));
        let moved = Vec3::from(h.o.map.spline(n).unwrap().points[1]);
        assert!((moved - (cv + Vec3::new(-1.0, 0.0, 2.0))).length() < 0.05, "{moved}");
        h.key(egui::Key::Escape);
        assert_eq!(Vec3::from(h.o.map.spline(n).unwrap().points[1]), cv, "Esc stellt wieder her");
        h.button(to, PointerButton::Primary, false);
        assert_ne!(h.o.map.undo_label(), Some("Move spline point"), "kein Undo-Schritt nach Abbruch");
    }

    /// Wie GE: bei geschlossenen Splines stehen S und E am ersten bzw. letzten CV, keine Gesamtlänge.
    #[test]
    fn closed_spline_labels_s_and_e_at_the_first_and_last_cv() {
        let (mut h, n) = spline_harness();
        let pts = vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 0.0, 6.0], [0.0, 0.0, 6.0]];
        let id = h.o.map.spline(n).unwrap().id;
        let Some(shapes::Entity::Spline(s)) = h.o.map.shapes_mut().unwrap().entities.iter_mut().find(|e| e.id() == Some(id)) else { panic!() };
        s.flags1 = 1;
        h.o.map.set_spline_points(n, pts.clone()).unwrap();
        let out = h.run(Vec::new());
        let texts: Vec<(String, egui::Pos2)> = out.shapes.iter().filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.visual_bounding_rect().center())),
            _ => None,
        }).collect();
        let near = |label: &str, p: [f32; 3]| {
            let q = h.screen(Vec3::from(p));
            texts.iter().any(|(t, c)| t == label && c.distance(q) < 25.0)
        };
        assert!(near("S", pts[0]), "S am CV0: {texts:?}");
        assert!(near("E", pts[3]), "E am letzten CV: {texts:?}");
        assert!(!texts.iter().any(|(t, _)| t == "S/E"));
    }

    #[test]
    fn shift_drag_changes_only_the_height() {
        let (mut h, n) = spline_harness();
        h.st.camera.look_at(Vec3::new(5.0, 4.0, 20.0), Vec3::new(5.0, 0.0, 0.0));
        h.run(Vec::new());
        let end = eps(&h, n)[2];
        let from = h.screen(end);
        let to = h.screen(end + Vec3::new(0.0, 3.0, 0.0));
        h.mods = egui::Modifiers::SHIFT;
        h.press_and_move(from, to);
        h.mods = egui::Modifiers::NONE;
        h.button(to, PointerButton::Primary, false);
        let moved = eps(&h, n)[2];
        assert!((moved - (end + Vec3::new(0.0, 3.0, 0.0))).length() < 0.05, "{end} → {moved}");
    }

    #[test]
    fn spline_lines_rebuild_on_edits_and_selection() {
        let (mut h, n) = spline_harness();
        let none = scene::ChangeSet::default();
        let lines = h.st.splines.lines_if_changed(&h.o.map, &none).expect("erste Linien");
        assert_eq!(lines.len(), 2 * 8, "2 Segmente à 8 Abschnitte");
        assert!(h.st.splines.lines_if_changed(&h.o.map, &none).is_none(), "unverändert");
        let mut p = h.o.map.spline(n).unwrap().points.clone();
        p[1][1] = 4.0;
        h.o.map.set_spline_points(n, p).unwrap();
        let changed = h.o.map.take_changes();
        let lines = h.st.splines.lines_if_changed(&h.o.map, &changed).unwrap();
        assert!(lines.iter().any(|l| l.0[1] > 0.5), "neue Form");
        h.o.map.selection.clear();
        assert!(h.st.splines.lines_if_changed(&h.o.map, &none).is_some(), "Auswahl geändert");
        // neue Spline (Struktur) erscheint
        h.o.map.insert_object(scene::InsertKind::Spline).unwrap();
        let changed = h.o.map.take_changes();
        assert_eq!(h.st.splines.lines_if_changed(&h.o.map, &changed).unwrap().len(), 2 * 2 * 8);
    }
}
