//! Tabs über Fenstergrenzen ziehen: aus dem Hauptfenster heraus (→ eigenes OS-Fenster), aus einem OS-Fenster
//! ins Hauptfenster oder in ein anderes OS-Fenster. Innerhalb eines Fensters kümmert sich egui_dock selbst
//! (Andock-Kreuz); fällt der Tab dort neben die Kreuz-Felder, entsteht ein schwebendes egui_dock-Fenster, das
//! [`WorkspaceLayout::detach_window_surfaces`] sofort zu einem eigenen OS-Fenster macht.
//!
//! egui_dock kennt nur seinen eigenen Dock-Bereich. Steht die Maus außerhalb seines Fensters (oder über keinem
//! Bereich, z. B. Menüleiste), wird hier anhand der Mausposition in Bildschirmkoordinaten (Windows hält die Maus beim
//! Ziehen im Ursprungsfenster gefangen, die Position kommt also weiter an) das Ziel bestimmt und im Zielfenster
//! dasselbe Andock-Kreuz gezeichnet. Kosten außerhalb eines Ziehens: ein Vergleich von `dragged_id` je Fenster und Bild.

use std::collections::HashMap;

use eframe::egui;
use egui_dock::{DockState, NodePath, Split};

use super::BetterGeApp as App;
use crate::workspace::{DropTarget, Tab, TabLocation, WorkspaceLayout};

/// Abstand der Kreuz-Felder (auch für egui_dock, siehe `Theme::dock_style`).
pub const BUTTON_SPACING: f32 = 6.0;
/// Größte Kantenlänge eines Kreuz-Feldes.
pub const MAX_BUTTON_SIZE: f32 = 100.0;
/// So weit reicht die Trefferfläche eines Kreuz-Feldes über das gezeichnete Feld hinaus.
pub const HIT_EXPANSION: f32 = 30.0;

/// Ein Tab, der gerade außerhalb seines Fensters (bzw. über keinem Bereich) gezogen oder losgelassen wird.
#[derive(Clone, Copy, Debug)]
pub(super) struct TabDragEvent {
    pub tab: Tab,
    pub source: TabLocation,
    /// Mausposition in Bildschirmkoordinaten.
    pub pos: egui::Pos2,
    /// Größe des Bereichs, aus dem der Tab kommt (Größe eines neuen Fensters).
    pub size: egui::Vec2,
    pub released: bool,
}

/// Ziehen, das gerade über einem anderen Fenster steht (dort wird das Andock-Kreuz gezeichnet).
#[derive(Clone, Copy, Debug)]
pub(super) struct CrossDrag {
    pub window: TabLocation,
    /// Mausposition in Koordinaten dieses Fensters.
    pub local: egui::Pos2,
}

/// Die egui-ID, unter der egui_dock den Tab an `path` zieht (siehe `egui_dock::DockArea::tabs`).
fn tab_drag_id(dock_id: egui::Id, path: egui_dock::TabPath) -> egui::Id {
    dock_id.with((path.surface, "surface")).with((path.node, "node")).with((path.tab.0, "tab"))
}

/// Mausposition dieses Fensters in Bildschirmkoordinaten.
pub(super) fn screen_pointer(ctx: &egui::Context) -> Option<egui::Pos2> {
    let (inner, local) = ctx.input(|i| (i.viewport().inner_rect, i.pointer.interact_pos().or(i.pointer.latest_pos())));
    Some(inner?.min + local?.to_vec2())
}

/// Nach dem Zeichnen eines Dock-Bereichs (im Kontext seines Fensters): wird einer seiner Tabs außerhalb des
/// Fensters oder über keinem seiner Bereiche gezogen oder losgelassen?
pub(super) fn track(ctx: &egui::Context, dock_id: egui::Id, dock: &DockState<Tab>, here: TabLocation) -> Option<TabDragEvent> {
    let (dragged, stopped) = (ctx.dragged_id(), ctx.drag_stopped_id());
    let id = dragged.or(stopped)?;
    let (path, tab) = dock.iter_all_tabs().find(|(p, _)| tab_drag_id(dock_id, *p) == id)?;
    let released = dragged.is_none();
    let inner = ctx.input(|i| i.viewport().inner_rect)?;
    let pos = screen_pointer(ctx)?;
    let over_leaf = inner.contains(pos) && leaf_at(dock, pos - inner.min.to_vec2()).is_some();
    if over_leaf || (!released && !ctx.input(|i| i.pointer.is_decidedly_dragging())) {
        return None;
    }
    let size = dock.leaf(path.node_path()).map_or(egui::vec2(480.0, 520.0), |l| l.rect.size());
    Some(TabDragEvent { tab: *tab, source: here, pos, size, released })
}

/// Bereich eines Dock-Bereichs unter `local` (Fensterkoordinaten).
fn leaf_at(dock: &DockState<Tab>, local: egui::Pos2) -> Option<NodePath> {
    dock.iter_all_nodes()
        .filter(|(p, _)| p.surface.is_main())
        .find(|(_, n)| n.get_leaf().is_some_and(|l| l.rect.contains(local)))
        .map(|(p, _)| p)
}

/// Die fünf Felder des Andock-Kreuzes über einem Bereich: Mitte (`None` = als Tab dazu), unten, rechts, oben, links.
/// Gleiche Anordnung wie egui_dock, damit das Kreuz in jedem Fenster gleich aussieht.
fn overlay_buttons(leaf: egui::Rect) -> [(egui::Rect, Option<Split>); 5] {
    let rect = leaf.shrink(BUTTON_SPACING);
    let side = ((rect.width() - 2.0 * BUTTON_SPACING) / 3.0).min((rect.height() - 2.0 * BUTTON_SPACING) / 3.0).min(MAX_BUTTON_SIZE).max(8.0);
    let (c, off) = (rect.center(), side + BUTTON_SPACING);
    let at = |dx: f32, dy: f32| egui::Rect::from_center_size(c + egui::vec2(dx, dy), egui::Vec2::splat(side));
    [
        (at(0.0, 0.0), None),
        (at(0.0, off), Some(Split::Below)),
        (at(off, 0.0), Some(Split::Right)),
        (at(0.0, -off), Some(Split::Above)),
        (at(-off, 0.0), Some(Split::Left)),
    ]
}

/// Getroffenes Kreuz-Feld (`Some(None)` = Mitte). Die Mitte hat Vorrang, wo sich Trefferflächen überlappen.
fn overlay_hit(leaf: egui::Rect, pos: egui::Pos2) -> Option<Option<Split>> {
    overlay_buttons(leaf).into_iter().find(|(r, _)| r.shrink(r.width() * 0.1).expand(HIT_EXPANSION).contains(pos)).map(|(_, s)| s)
}

/// Fläche, die ein mit `split` abgelegter Tab im Bereich `leaf` einnähme.
fn preview_rect(leaf: egui::Rect, split: Option<Split>) -> egui::Rect {
    let (min, max, c) = (leaf.min, leaf.max, leaf.center());
    match split {
        None => leaf,
        Some(Split::Left) => egui::Rect::from_min_max(min, egui::pos2(c.x, max.y)),
        Some(Split::Right) => egui::Rect::from_min_max(egui::pos2(c.x, min.y), max),
        Some(Split::Above) => egui::Rect::from_min_max(min, egui::pos2(max.x, c.y)),
        Some(Split::Below) => egui::Rect::from_min_max(egui::pos2(min.x, c.y), max),
    }
}

/// Zeichnet in einem Fenster das Andock-Kreuz für einen von woanders gezogenen Tab.
pub(super) fn paint_drop_hint(ctx: &egui::Context, drag: Option<CrossDrag>, dock: &DockState<Tab>, here: TabLocation) {
    let Some(CrossDrag { window, local }) = drag else {
        return;
    };
    if window != here {
        return;
    }
    let visuals = ctx.global_style().visuals.clone();
    let sel = visuals.selection.bg_fill;
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("cross-window-drop")));
    let Some(leaf) = leaf_at(dock, local).and_then(|p| dock.leaf(p).ok()).map(|l| l.rect) else {
        if dock.main_surface().is_empty() {
            painter.rect(ctx.content_rect().shrink(2.0), 4.0, sel.gamma_multiply(0.25), egui::Stroke::new(2.0, sel), egui::StrokeKind::Inside);
        }
        return;
    };
    let hit = overlay_hit(leaf, local);
    if let Some(split) = hit {
        painter.rect_filled(preview_rect(leaf, split), 0.0, sel.gamma_multiply(0.25));
    }
    let fg = visuals.widgets.noninteractive.fg_stroke.color;
    for (rect, split) in overlay_buttons(leaf) {
        let hovered = hit == Some(split);
        painter.rect(rect, 2.0, visuals.window_fill.gamma_multiply(0.9), visuals.widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
        let inner = rect.shrink(rect.width() * 0.1);
        let color = if hovered { sel } else { fg };
        painter.rect_stroke(inner, 0.0, egui::Stroke::new(1.0, color), egui::StrokeKind::Inside);
        painter.rect_filled(preview_rect(inner, split), 0.0, color.gamma_multiply(if hovered { 0.8 } else { 0.35 }));
    }
}

/// Anderes Fenster unter der Maus (OS-Fenster vor dem Hauptfenster, sie liegen meist darüber) samt Mausposition darin.
fn hovered_window(layout: &WorkspaceLayout, rects: &HashMap<TabLocation, egui::Rect>, ev: &TabDragEvent) -> Option<CrossDrag> {
    let windows = layout.os_windows.iter().map(|w| TabLocation::OsWindow(w.id));
    windows
        .chain(std::iter::once(TabLocation::Main))
        .filter(|loc| *loc != ev.source)
        .find_map(|loc| rects.get(&loc).filter(|r| r.contains(ev.pos)).map(|r| CrossDrag { window: loc, local: ev.pos - r.min.to_vec2() }))
}

/// Wo ein an `ev.pos` (Bildschirm) losgelassener Tab landet: im getroffenen Feld des Andock-Kreuzes eines anderen
/// Fensters, sonst („ins Nichts“) in einem neuen OS-Fenster.
fn drop_target(layout: &WorkspaceLayout, rects: &HashMap<TabLocation, egui::Rect>, ev: &TabDragEvent) -> DropTarget {
    if let Some(CrossDrag { window, local }) = hovered_window(layout, rects, ev) {
        if let Some(dock) = layout.dock_of(window) {
            if dock.main_surface().is_empty() {
                return DropTarget::Dock { window, leaf: None, split: None };
            }
            if let Some(path) = leaf_at(dock, local) {
                if let Some(split) = dock.leaf(path).ok().and_then(|l| overlay_hit(l.rect, local)) {
                    return DropTarget::Dock { window, leaf: Some(path), split };
                }
            }
        }
    }
    let size = ev.tab.floating_size().unwrap_or([ev.size.x.max(320.0), ev.size.y.max(240.0)]);
    DropTarget::NewWindow { pos: [ev.pos.x - 40.0, ev.pos.y - 20.0], size }
}

impl App {
    fn viewport_of(&self, loc: TabLocation) -> egui::ViewportId {
        match loc {
            TabLocation::Main => egui::ViewportId::ROOT,
            TabLocation::OsWindow(id) => {
                self.layout.os_windows.iter().find(|w| w.id == id).map_or(egui::ViewportId::ROOT, |w| w.viewport_id())
            }
        }
    }

    /// Wertet die Zieh-Ereignisse aller Fenster dieses Bildes aus.
    pub(super) fn handle_tab_drags(&mut self, ctx: &egui::Context, events: Vec<TabDragEvent>) {
        let before = self.cross_drag.take();
        let Some(ev) = events.into_iter().next() else {
            if let Some(d) = before {
                ctx.request_repaint_of(self.viewport_of(d.window));
            }
            return;
        };
        let hovered = hovered_window(&self.layout, &self.window_rects, &ev);
        // Kreuz im alten und im neuen Zielfenster aktualisieren.
        for d in [before, hovered].into_iter().flatten() {
            ctx.request_repaint_of(self.viewport_of(d.window));
        }
        if !ev.released {
            self.cross_drag = hovered;
            return;
        }
        let target = drop_target(&self.layout, &self.window_rects, &ev);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
        // Einziger Tab eines OS-Fensters ins Leere gezogen: das Fenster selbst verschieben, statt es neu zu erzeugen.
        if let (DropTarget::NewWindow { pos, .. }, TabLocation::OsWindow(id)) = (target, ev.source) {
            if let Some(w) = self.layout.os_windows.iter_mut().find(|w| w.id == id && w.dock.iter_all_tabs().count() == 1) {
                w.pos = Some(pos);
                ctx.send_viewport_cmd_to(w.viewport_id(), egui::ViewportCommand::OuterPosition(pos.into()));
                return;
            }
        }
        let new_window = self.layout.move_tab(ev.tab, target);
        self.forget_closed_windows();
        match (target, new_window) {
            (_, Some(id)) => tracing::info!("{}", t!("\"{}\" detached into OS window {id}", ev.tab.title())),
            (DropTarget::Dock { window: TabLocation::Main, .. }, _) => tracing::info!("{}", t!("\"{}\" docked into the main window", ev.tab.title())),
            _ => tracing::info!("{}", t!("\"{}\" moved to another window", ev.tab.title())),
        }
        self.persist();
    }

    /// Ohne Tabs verschwundene OS-Fenster vergessen.
    pub(super) fn forget_closed_windows(&mut self) {
        let alive: Vec<u64> = self.layout.os_windows.iter().map(|w| w.id).collect();
        self.os_spawn.retain(|id, _| alive.contains(id));
        self.window_rects.retain(|loc, _| match loc {
            TabLocation::OsWindow(id) => alive.contains(id),
            TabLocation::Main => true,
        });
    }

    /// Schwebende egui_dock-Fenster (Tab neben das Andock-Kreuz fallen gelassen) werden eigene OS-Fenster an der Maus.
    pub(super) fn detach_floating(&mut self, detached: Vec<(TabLocation, Option<egui::Pos2>)>) {
        for (loc, pointer) in detached {
            let pos = pointer.map(|p| [p.x - 40.0, p.y - 20.0]);
            for id in self.layout.detach_window_surfaces(loc, pos) {
                tracing::info!("{}", t!("Detached into OS window {id}"));
            }
            self.persist();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Viewer;
    impl egui_dock::TabViewer for Viewer {
        type Tab = Tab;
        fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
            tab.title().into()
        }
        fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
            ui.label(tab.title());
        }
        fn allowed_in_windows(&self, _tab: &mut Tab) -> bool {
            false
        }
    }

    /// Ein Tab wird aus dem Fenster (Innenfläche bei (100, 100) auf dem Bildschirm) nach links oben herausgezogen
    /// und dort losgelassen. Die Erkennung muss die Drag-ID von egui_dock treffen und die Bildschirmposition liefern.
    #[test]
    fn dragging_a_tab_out_of_its_window_is_detected() {
        let ctx = egui::Context::default();
        let mut dock = DockState::new(vec![Tab::Console, Tab::Scenegraph]);
        let id = egui::Id::new("main-dock");
        let inner = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));
        let mut frame = |events: Vec<egui::Event>| {
            let mut input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, inner.size())), events, ..Default::default() };
            input.viewports.entry(egui::ViewportId::ROOT).or_default().inner_rect = Some(inner);
            let mut ev = None;
            let _ = ctx.run_ui(input, |ui| {
                egui::CentralPanel::no_frame().show(ui, |ui| {
                    egui_dock::DockArea::new(&mut dock).id(id).show_inside(ui, &mut Viewer);
                });
                ev = track(ui.ctx(), id, &dock, TabLocation::Main);
            });
            ev
        };
        let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for _ in 0..3 {
            assert!(frame(vec![]).is_none());
        }
        let start = egui::pos2(50.0, 12.0);
        assert!(frame(vec![egui::Event::PointerMoved(start)]).is_none());
        assert!(frame(vec![press(start, true)]).is_none());
        for p in [egui::pos2(40.0, 30.0), egui::pos2(200.0, 200.0)] {
            assert!(frame(vec![egui::Event::PointerMoved(p)]).is_none(), "noch im eigenen Fenster");
        }
        let outside = egui::pos2(-50.0, -30.0);
        let ev = frame(vec![egui::Event::PointerMoved(outside)]).expect("außerhalb gezogen");
        assert_eq!((ev.tab, ev.released, ev.pos), (Tab::Console, false, egui::pos2(50.0, 70.0)));
        let ev = frame(vec![press(outside, false)]).expect("außerhalb losgelassen");
        assert_eq!((ev.tab, ev.released), (Tab::Console, true));
        assert!(frame(vec![]).is_none(), "danach ist das Ziehen vorbei");
    }

    #[test]
    fn drop_target_prefers_os_windows_and_falls_back_to_a_new_window() {
        let mut l = crate::workspace::Preset::Map.layout();
        let id = l.open_floating(Tab::GroundTextures, [400.0, 300.0], Some([500.0, 400.0])).unwrap();
        let os = TabLocation::OsWindow(id);
        let mut rects = HashMap::new();
        rects.insert(TabLocation::Main, egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 900.0)));
        rects.insert(os, egui::Rect::from_min_size(egui::pos2(500.0, 400.0), egui::vec2(400.0, 300.0)));
        let ev = |source, x, y| TabDragEvent { tab: Tab::Console, source, pos: egui::pos2(x, y), size: egui::vec2(100.0, 100.0), released: true };
        // Bereiche haben erst nach dem Zeichnen ein Rechteck: ein Bereich je Fenster, das ganze Fenster.
        for path in l.os_windows[0].dock.iter_all_tabs().map(|(p, _)| p).collect::<Vec<_>>() {
            l.os_windows[0].dock.leaf_mut(path.node_path()).unwrap().rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        }
        let vp = l.dock.find_tab(&Tab::Viewport).unwrap().node_path();
        l.dock.leaf_mut(vp).unwrap().rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0));
        // Mitte des Kreuzes im OS-Fenster, das über dem Hauptfenster liegt → als Tab dazu
        assert!(matches!(drop_target(&l, &rects, &ev(TabLocation::Main, 700.0, 550.0)), DropTarget::Dock { window, split: None, .. } if window == os));
        // linkes Feld im Hauptfenster (aus dem OS-Fenster) → links daneben
        let c = egui::pos2(800.0, 450.0);
        assert_eq!(
            drop_target(&l, &rects, &ev(os, c.x - 106.0, c.y)),
            DropTarget::Dock { window: TabLocation::Main, leaf: Some(vp), split: Some(Split::Left) }
        );
        // im Hauptfenster neben das Kreuz → eigenes Fenster
        assert!(matches!(drop_target(&l, &rects, &ev(os, 100.0, 100.0)), DropTarget::NewWindow { .. }));
        // ins Leere: neues Fenster an der Maus, Mindestgröße
        assert_eq!(drop_target(&l, &rects, &ev(TabLocation::Main, 2000.0, 100.0)), DropTarget::NewWindow { pos: [1960.0, 80.0], size: [320.0, 240.0] });
    }
}
