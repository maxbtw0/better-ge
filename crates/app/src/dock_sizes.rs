//! Angedockte Fenster behalten ihre Größe, wenn sich daneben etwas ändert.
//!
//! egui_dock speichert nur Anteile: Zieht man an einer Trennlinie, wachsen auf beiden Seiten alle Fenster mit. Hier gleicht
//! vor jedem Zeichnen der Viewport den Unterschied aus. Fehlt er in einer Gruppe, tut es das Fenster an der bewegten Kante.
use crate::workspace::Tab;
use eframe::egui::{pos2, Rect};
use egui_dock::{DockState, Node, NodeIndex, Tree};

/// Mindestgröße eines Fensters (Punkte), wie `SeparatorStyle::extra`: egui_dock begrenzt die Anteile in jedem Bild darauf.
const MIN: f32 = 175.0;

/// Welche Kante eines Bereichs sich bewegt hat, je Achse.
#[derive(Clone, Copy, PartialEq)]
enum Edge {
    Start,
    End,
}

/// `area`: Fläche, die `DockArea` gleich bekommt.
pub fn keep(dock: &mut DockState<Tab>, area: Rect, pixels_per_point: f32, separator: f32) {
    let tree = dock.main_surface_mut();
    if !tree.is_empty() && usable(area) {
        Sizes { ppp: pixels_per_point, separator }.visit(tree, NodeIndex::root(), area, [Edge::End; 2]);
    }
}

fn usable(r: Rect) -> bool {
    r.is_finite() && r.width() > 0.0 && r.height() > 0.0
}

fn has_viewport(tree: &Tree<Tab>, node: NodeIndex) -> bool {
    if node.0 >= tree.len() {
        return false;
    }
    match &tree[node] {
        Node::Leaf(leaf) => leaf.tabs().contains(&Tab::Viewport),
        Node::Empty => false,
        _ => has_viewport(tree, node.left()) || has_viewport(tree, node.right()),
    }
}

struct Sizes {
    ppp: f32,
    separator: f32,
}

impl Sizes {
    fn pixel(&self, v: f32, round: fn(f32) -> f32) -> f32 {
        round(v * self.ppp) / self.ppp
    }

    fn visit(&self, tree: &mut Tree<Tab>, node: NodeIndex, rect: Rect, edges: [Edge; 2]) {
        let (axis, old, fraction) = match &tree[node] {
            Node::Horizontal(s) => (0, s.rect, s.fraction),
            Node::Vertical(s) => (1, s.rect, s.fraction),
            _ => return,
        };
        // Flächen genau wie `DockArea::compute_rect_sizes`, sonst sammeln sich Rundungsfehler an.
        let rect = Rect::from_min_max(
            pos2(self.pixel(rect.min.x, f32::floor), self.pixel(rect.min.y, f32::floor)),
            pos2(self.pixel(rect.max.x, f32::ceil), self.pixel(rect.max.y, f32::ceil)),
        );
        let (start, size) = (rect.min[axis], rect.size()[axis]);
        let expanded = self.pixel(old.max[axis], f32::ceil) - self.pixel(old.min[axis], f32::floor);
        let resized = usable(old) && (expanded - size).abs() > 0.05;
        let keep_left = match (has_viewport(tree, node.left()), has_viewport(tree, node.right())) {
            (true, _) => false,
            (_, true) => true,
            _ => edges[axis] == Edge::End,
        };
        let mut fraction = fraction;
        if resized {
            // Aus dem ungerundeten Anteil: Die Rechtecke sind auf Pixel gerundet, ihre Breite würde beim Ziehen wandern.
            let border = expanded * if keep_left { fraction } else { 1.0 - fraction };
            let min = MIN.min(size * 0.5);
            fraction = if keep_left { border } else { size - border }.clamp(min, size - min) / size;
            if let Node::Horizontal(s) | Node::Vertical(s) = &mut tree[node] {
                s.fraction = fraction;
            }
        }
        let middle = start + size * fraction;
        let (mut left, mut right) = (rect, rect);
        left.max[axis] = self.pixel(middle - self.separator * 0.5, f32::round).clamp(start, rect.max[axis]);
        right.min[axis] = self.pixel(middle + self.separator * 0.5, f32::round).clamp(start, rect.max[axis]);
        let (mut before, mut after) = (edges, edges);
        before[axis] = if resized && !keep_left { edges[axis] } else { Edge::End };
        after[axis] = if resized && keep_left { edges[axis] } else { Edge::Start };
        self.visit(tree, node.left(), left, before);
        self.visit(tree, node.right(), right, after);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Preset;
    use eframe::egui;

    struct Viewer;
    impl egui_dock::TabViewer for Viewer {
        type Tab = Tab;
        fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
            tab.title().into()
        }
        fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
            ui.label(tab.title());
        }
    }

    struct Harness {
        ctx: egui::Context,
        dock: DockState<Tab>,
        size: egui::Vec2,
    }

    impl Harness {
        fn new(dock: DockState<Tab>) -> Harness {
            Self::sized(dock, 1600.0)
        }

        fn sized(dock: DockState<Tab>, width: f32) -> Harness {
            let ctx = egui::Context::default();
            let mut h = Harness { ctx, dock, size: egui::vec2(width, 900.0) };
            (0..3).for_each(|_| h.frame(vec![]));
            assert_eq!(h.ctx.pixels_per_point(), 1.25);
            assert!(h.rect(Tab::Viewport).width() > 800.0, "{:?}", h.rect(Tab::Viewport));
            h
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, self.size)), events, ..Default::default() };
            input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(1.25);
            let dock = &mut self.dock;
            let _ = self.ctx.run_ui(input, |ui| {
                egui::CentralPanel::no_frame().show(ui, |ui| {
                    let mut style = egui_dock::Style::from_egui(ui.style());
                    style.main_surface_border_stroke = egui::Stroke::NONE;
                    assert_eq!(style.separator.extra, MIN);
                    style.separator.width = 4.0;
                    keep(dock, ui.available_rect_before_wrap(), ui.ctx().pixels_per_point(), style.separator.width);
                    egui_dock::DockArea::new(dock).style(style).show_inside(ui, &mut Viewer);
                });
            });
        }

        fn rect(&self, tab: Tab) -> Rect {
            let path = self.dock.find_tab(&tab).unwrap();
            self.dock[path.node_path()].rect().unwrap()
        }

        /// Punktweise ziehen, wie es eine langsame Maus tut.
        fn drag(&mut self, from: egui::Pos2, by: egui::Vec2) {
            let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            self.frame(vec![egui::Event::PointerMoved(from)]);
            self.frame(vec![press(from, true)]);
            for i in 1..=100 {
                self.frame(vec![egui::Event::PointerMoved(from + by * (i as f32 / 100.0))]);
            }
            self.frame(vec![press(from + by, false)]);
            (0..3).for_each(|_| self.frame(vec![]));
        }
    }

    /// Bis auf zwei gerundete Pixel.
    fn same(a: f32, b: f32) -> bool {
        (a - b).abs() < 1.7
    }

    #[test]
    fn resizing_the_attributes_leaves_the_scenegraph_alone() {
        let mut h = Harness::new(Preset::Map.layout().dock);
        let (left, right, log) = (h.rect(Tab::Scenegraph).width(), h.rect(Tab::Attributes), h.rect(Tab::Console).height());
        h.drag(egui::pos2(right.min.x - 2.0, 300.0), egui::vec2(-150.0, 0.0));
        assert!((h.rect(Tab::Attributes).width() - right.width() - 150.0).abs() < 8.0, "{:?}", h.rect(Tab::Attributes));
        assert!(same(h.rect(Tab::Scenegraph).width(), left), "{} statt {left}", h.rect(Tab::Scenegraph).width());
        // Umgekehrt ebenso
        let right = h.rect(Tab::Attributes).width();
        h.drag(egui::pos2(h.rect(Tab::Scenegraph).max.x + 2.0, 300.0), egui::vec2(90.0, 0.0));
        assert!((h.rect(Tab::Scenegraph).width() - left - 90.0).abs() < 8.0);
        assert!(same(h.rect(Tab::Attributes).width(), right));
        assert!(same(h.rect(Tab::Console).height(), log));
    }

    #[test]
    fn window_size_and_closed_neighbours_only_change_the_viewport() {
        let mut h = Harness::new(Preset::Map.layout().dock);
        let (left, right, log) = (h.rect(Tab::Scenegraph).width(), h.rect(Tab::Attributes).width(), h.rect(Tab::Console).height());
        for size in [(1601.0, 900.0), (1250.0, 700.0), (1900.0, 1000.0)] {
            h.size = egui::vec2(size.0, size.1);
            (0..3).for_each(|_| h.frame(vec![]));
            assert!(same(h.rect(Tab::Scenegraph).width(), left) && same(h.rect(Tab::Attributes).width(), right) && same(h.rect(Tab::Console).height(), log), "{size:?}: {} {} {} statt {left} {right} {log}", h.rect(Tab::Scenegraph).width(), h.rect(Tab::Attributes).width(), h.rect(Tab::Console).height());
        }
        for tab in [Tab::Attributes, Tab::Material] {
            let path = h.dock.find_tab(&tab).unwrap();
            h.dock.remove_tab(path);
        }
        (0..3).for_each(|_| h.frame(vec![]));
        assert!(same(h.rect(Tab::Scenegraph).width(), left));
        assert!(h.rect(Tab::Viewport).max.x > 1890.0, "der Viewport füllt die Lücke");
    }

    #[test]
    fn side_by_side_windows_give_way_at_the_moved_edge() {
        let mut dock = Preset::Map.layout().dock;
        let path = dock.find_tab(&Tab::Attributes).unwrap().node_path();
        dock.split(path, egui_dock::Split::Right, 0.5, Node::leaf_with(vec![Tab::VehicleToolkit]));
        let mut h = Harness::sized(dock, 2400.0);
        let (near, far) = (h.rect(Tab::Attributes), h.rect(Tab::VehicleToolkit).width());
        h.drag(egui::pos2(near.min.x - 2.0, 300.0), egui::vec2(-100.0, 0.0));
        let now = (h.rect(Tab::Attributes).width(), h.rect(Tab::VehicleToolkit).width());
        assert!(same(now.1, far) && now.0 > near.width() + 90.0, "{now:?} statt {} {far}", near.width());
    }
}
