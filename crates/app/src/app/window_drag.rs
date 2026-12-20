//! Tabs über Fenstergrenzen ziehen: aus dem Hauptfenster heraus (→ eigenes OS-Fenster), aus einem OS-Fenster
//! ins Hauptfenster oder in ein anderes OS-Fenster. Innerhalb eines Fensters kümmert sich egui_dock selbst.
//!
//! egui_dock kennt nur seinen eigenen Dock-Bereich. Fällt ein Tab außerhalb seines Fensters, passiert dort nichts;
//! hier wird dann anhand der Mausposition in Bildschirmkoordinaten (Windows hält die Maus beim Ziehen im
//! Ursprungsfenster gefangen, die Position kommt also weiter an) das Ziel bestimmt. Kosten außerhalb eines Ziehens:
//! ein Vergleich von `dragged_id` je Fenster und Bild.

use std::collections::HashMap;

use eframe::egui;
use egui_dock::{DockState, NodePath};

use super::BetterGeApp as App;
use crate::workspace::{DropTarget, Tab, TabLocation, WorkspaceLayout};

/// Ein Tab, der gerade außerhalb seines Fensters gezogen oder dort losgelassen wird.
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

/// Ziehen, das gerade über einem anderen Fenster steht (für die Ablage-Markierung dort).
#[derive(Clone, Copy, Debug)]
pub(super) struct CrossDrag {
    pub target: DropTarget,
}

/// Die egui-ID, unter der egui_dock den Tab an `path` zieht (siehe `egui_dock::DockArea::tabs`).
fn tab_drag_id(dock_id: egui::Id, path: egui_dock::TabPath) -> egui::Id {
    dock_id.with((path.surface, "surface")).with((path.node, "node")).with((path.tab.0, "tab"))
}

/// Nach dem Zeichnen eines Dock-Bereichs (im Kontext seines Fensters): wird einer seiner Tabs außerhalb des
/// Fensters gezogen oder losgelassen?
pub(super) fn track(ctx: &egui::Context, dock_id: egui::Id, dock: &DockState<Tab>, here: TabLocation) -> Option<TabDragEvent> {
    let (dragged, stopped) = (ctx.dragged_id(), ctx.drag_stopped_id());
    let id = dragged.or(stopped)?;
    let (path, tab) = dock.iter_all_tabs().find(|(p, _)| tab_drag_id(dock_id, *p) == id)?;
    let released = dragged.is_none();
    let (inner, local) = ctx.input(|i| (i.viewport().inner_rect, i.pointer.interact_pos().or(i.pointer.latest_pos())));
    let (inner, local) = (inner?, local?);
    let pos = inner.min + local.to_vec2();
    if inner.contains(pos) || (!released && !ctx.input(|i| i.pointer.is_decidedly_dragging())) {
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

/// Markiert in einem Fenster den Bereich, in dem ein von woanders gezogener Tab landen würde.
pub(super) fn paint_drop_hint(ctx: &egui::Context, drag: Option<CrossDrag>, dock: &DockState<Tab>, here: TabLocation) {
    let Some(CrossDrag { target: DropTarget::Dock { window, leaf } }) = drag else {
        return;
    };
    if window != here {
        return;
    }
    let rect = leaf.and_then(|p| dock.leaf(p).ok()).map_or_else(|| ctx.content_rect(), |l| l.rect);
    let sel = ctx.global_style().visuals.selection.bg_fill;
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("cross-window-drop")));
    painter.rect(rect.shrink(2.0), 4.0, sel.gamma_multiply(0.25), egui::Stroke::new(2.0, sel), egui::StrokeKind::Inside);
}

/// Wo ein an `ev.pos` (Bildschirm) losgelassener Tab landet: ein anderes Fenster unter der Maus (OS-Fenster vor dem
/// Hauptfenster, sie liegen meist darüber), sonst ein neues OS-Fenster.
fn drop_target(layout: &WorkspaceLayout, rects: &HashMap<TabLocation, egui::Rect>, ev: &TabDragEvent) -> DropTarget {
    let windows = layout.os_windows.iter().map(|w| (TabLocation::OsWindow(w.id), &w.dock));
    for (loc, dock) in windows.chain(std::iter::once((TabLocation::Main, &layout.dock))) {
        if loc == ev.source {
            continue;
        }
        if let Some(rect) = rects.get(&loc).filter(|r| r.contains(ev.pos)) {
            return DropTarget::Dock { window: loc, leaf: leaf_at(dock, ev.pos - rect.min.to_vec2()) };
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
        let before = self.cross_drag.take().map(|d| d.target);
        let Some(ev) = events.into_iter().next() else {
            if let Some(DropTarget::Dock { window, .. }) = before {
                ctx.request_repaint_of(self.viewport_of(window));
            }
            return;
        };
        let target = drop_target(&self.layout, &self.window_rects, &ev);
        // Markierung im alten und im neuen Zielfenster aktualisieren.
        for t in [before, Some(target)].into_iter().flatten() {
            if let DropTarget::Dock { window, .. } = t {
                ctx.request_repaint_of(self.viewport_of(window));
            }
        }
        if !ev.released {
            self.cross_drag = Some(CrossDrag { target });
            return;
        }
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
        // Ohne Tabs verschwundene OS-Fenster vergessen.
        let alive: Vec<u64> = self.layout.os_windows.iter().map(|w| w.id).collect();
        self.os_spawn.retain(|id, _| alive.contains(id));
        self.window_rects.retain(|loc, _| matches!(loc, TabLocation::OsWindow(id) if alive.contains(id)) || *loc == TabLocation::Main);
        match (target, new_window) {
            (_, Some(id)) => tracing::info!("\"{}\" in OS-Fenster {id} gelöst", ev.tab.title()),
            (DropTarget::Dock { window: TabLocation::Main, .. }, _) => tracing::info!("\"{}\" ins Hauptfenster angedockt", ev.tab.title()),
            _ => tracing::info!("\"{}\" in anderes Fenster verschoben", ev.tab.title()),
        }
        self.persist();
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
        // über dem OS-Fenster, das über dem Hauptfenster liegt
        assert!(matches!(drop_target(&l, &rects, &ev(TabLocation::Main, 600.0, 500.0)), DropTarget::Dock { window, .. } if window == os));
        // aus dem OS-Fenster aufs Hauptfenster
        assert!(matches!(drop_target(&l, &rects, &ev(os, 100.0, 100.0)), DropTarget::Dock { window: TabLocation::Main, .. }));
        // ins Leere: neues Fenster an der Maus, Mindestgröße
        assert_eq!(drop_target(&l, &rects, &ev(TabLocation::Main, 2000.0, 100.0)), DropTarget::NewWindow { pos: [1960.0, 80.0], size: [320.0, 240.0] });
    }
}
