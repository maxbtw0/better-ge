//! Placeable Toolkit im Viewport: Areas der Gebäude-XML als farbige Flächen/Quader und Trigger als Boxen
//! bzw. Marker-Symbole (ohne Tiefentest, wie das GE-Debug-Rendering). Nur bei offenem Toolkit.

use std::collections::{HashMap, HashSet};

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Shape, Stroke};
use render::glam::Vec3;
use scene::placeable::areas::{self, AreaKind, AreaShape};
use scene::placeable::triggers::{self, Trigger, TriggerKind};
use scene::NodeId;

use crate::gizmo::View;
use crate::panels::OpenMap;

pub struct PlaceableViewState {
    /// Placeable Toolkit ist offen.
    pub toolkit_open: bool,
    /// „Placeables der Map“ ist offen: Baugrenze zeigen.
    pub map_window_open: bool,
    pub show_areas: bool,
    /// Ausgeblendete Flächentypen.
    pub hidden: HashSet<AreaKind>,
    pub show_triggers: bool,
    /// Ausgeblendete Trigger-Arten.
    pub hidden_triggers: HashSet<TriggerKind>,
    /// FS25-Trigger-Marker als Symbol rendern.
    pub show_marker_icons: bool,
    /// Geladene Marker-Symbole.
    pub icons: crate::marker_icons::MarkerIcons,
    /// Lampen der XML.
    pub lights: crate::panels::placeable_lights::LightsState,
    /// Beispielhaufen der dynamischen Füllebenen.
    pub heaps: crate::heap_preview::HeapPreview,
    /// Trigger der XML (Revision der Map, Liste) und lokale Mesh-Boxen je Node.
    cache: Option<(u64, Vec<Trigger>)>,
    boxes: HashMap<NodeId, Option<(Vec3, Vec3)>>,
}

impl Default for PlaceableViewState {
    fn default() -> Self {
        Self {
            toolkit_open: false,
            map_window_open: false,
            show_areas: true,
            hidden: HashSet::new(),
            show_triggers: true,
            hidden_triggers: HashSet::new(),
            show_marker_icons: true,
            icons: Default::default(),
            lights: Default::default(),
            heaps: Default::default(),
            cache: None,
            boxes: HashMap::new(),
        }
    }
}

fn color(kind: AreaKind, alpha: u8) -> Color32 {
    let [r, g, b] = kind.color();
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

impl PlaceableViewState {
    /// Trigger der zugeordneten XML (zwischengespeichert bis zur nächsten Änderung).
    pub fn triggers(&mut self, o: &OpenMap) -> &[Trigger] {
        let rev = o.map.content_revision();
        if self.cache.as_ref().is_none_or(|(r, _)| *r != rev) {
            let list = o.map.placeable().map(|x| triggers::triggers(&o.map, x)).unwrap_or_default();
            self.cache = Some((rev, list));
            self.boxes.clear();
        }
        &self.cache.as_ref().expect("gesetzt").1
    }

    pub fn paint(&mut self, painter: &egui::Painter, o: &OpenMap, view: &View) {
        if self.map_window_open {
            crate::panels::map_placeables::paint_boundary(painter, o, view);
        }
        if !self.toolkit_open {
            return;
        }
        self.lights.paint(painter, o, view);
        if self.show_marker_icons {
            self.paint_marker_icons(painter, o, view);
        }
        if self.show_triggers {
            self.paint_triggers(painter, o, view);
        }
        if self.show_areas {
            self.paint_areas(painter, o, view);
        }
    }

    fn paint_triggers(&mut self, painter: &egui::Painter, o: &OpenMap, view: &View) {
        let hidden = self.hidden_triggers.clone();
        let list: Vec<Trigger> = self.triggers(o).iter().filter(|t| !hidden.contains(&t.kind)).cloned().collect();
        let proj = |p: Vec3| view.project(p).map(|v| Pos2::new(v.x, v.y));
        let font = FontId::proportional(11.0);
        for t in &list {
            let Some(m) = o.map.world_matrix(t.node) else { continue };
            let [r, g, b] = t.kind.color();
            let selected = o.map.selection.contains(t.node);
            let col = Color32::from_rgba_unmultiplied(r, g, b, if selected { 255 } else { 210 });
            let stroke = Stroke::new(if selected { 2.5 } else { 1.2 }, col);
            let name = o.map.name(t.node);
            if t.kind == TriggerKind::Marker {
                // Position des Marker-Nodes (das Symbol selbst zeichnet paint_marker_icons)
                if let Some(p) = proj(m.w_axis.truncate()) {
                    painter.circle_stroke(p, 4.0, Stroke::new(1.5, col));
                    painter.text(p + egui::vec2(7.0, 0.0), Align2::LEFT_CENTER, &t.label, font.clone(), col);
                }
                continue;
            }
            let bbox = *self.boxes.entry(t.node).or_insert_with(|| triggers::local_box(&o.map, t.node));
            match bbox {
                Some((lo, hi)) => {
                    let corners = scene::math::box_corners(lo, hi).map(|p| m.transform_point3(p));
                    for [a, b] in scene::math::box_edges(&corners) {
                        if let (Some(p), Some(q)) = (proj(a), proj(b)) {
                            painter.line_segment([p, q], stroke);
                        }
                    }
                    let top = m.transform_point3(Vec3::new((lo.x + hi.x) * 0.5, hi.y, (lo.z + hi.z) * 0.5));
                    if let Some(p) = proj(top) {
                        painter.text(p, Align2::CENTER_BOTTOM, &name, font.clone(), col);
                    }
                }
                None => {
                    if let Some(p) = proj(m.w_axis.truncate()) {
                        painter.line_segment([p - egui::vec2(5.0, 5.0), p + egui::vec2(5.0, 5.0)], stroke);
                        painter.line_segment([p - egui::vec2(5.0, -5.0), p + egui::vec2(5.0, -5.0)], stroke);
                        painter.text(p + egui::vec2(7.0, -7.0), Align2::LEFT_BOTTOM, &name, font.clone(), col);
                    }
                }
            }
        }
    }

    /// Marker-Symbole als Billboard über ihrem Node (Größe und Höhe aus der Marker-i3d).
    fn paint_marker_icons(&mut self, painter: &egui::Painter, o: &OpenMap, view: &View) {
        let Some(x) = o.map.placeable() else { return };
        let ctx = painter.ctx().clone();
        for mk in scene::placeable::markers::markers(x.doc()) {
            let Some(n) = x.node(&o.map, &mk.node) else { continue };
            let Some(m) = o.map.world_matrix(n) else { continue };
            let Some(icon) = self.icons.get(&ctx, &o.map, &mk.filename) else { continue };
            let center = m.transform_point3(icon.offset);
            let (Some(c), Some(e)) = (view.project(center), view.project(center + view.right * icon.size * 0.5)) else { continue };
            let half = (e - c).length().max(4.0);
            let rect = egui::Rect::from_center_size(Pos2::new(c.x, c.y), egui::vec2(half * 2.0, half * 2.0));
            painter.image(icon.texture.id(), rect, icon.uv, Color32::WHITE);
            if o.map.selection.contains(n) {
                painter.rect_stroke(rect.expand(2.0), 3.0, Stroke::new(1.5, Color32::WHITE), egui::StrokeKind::Outside);
            }
        }
    }

    fn paint_areas(&self, painter: &egui::Painter, o: &OpenMap, view: &View) {
        let Some(x) = o.map.placeable() else { return };
        let proj = |p: Vec3| view.project(p).map(|v| Pos2::new(v.x, v.y));
        for kind in AreaKind::ALL {
            if self.hidden.contains(&kind) {
                continue;
            }
            for a in areas::areas(x.doc(), kind) {
                let resolve = |r: &Option<String>| r.as_deref().and_then(|r| x.node(&o.map, r));
                let (Some(s), Some(e)) = (resolve(&a.start), resolve(&a.a)) else { continue };
                let h = resolve(&a.b);
                let Some(shape) = AreaShape::of(&o.map, kind, (s, e, h)) else { continue };
                let selected = [Some(s), Some(e), h].into_iter().flatten().any(|n| o.map.selection.contains(n));
                let width = if selected { 2.5 } else { 1.5 };
                let stroke = Stroke::new(width, color(kind, 230));
                if let Some(poly) = shape.footprint().iter().map(|&p| proj(p)).collect::<Option<Vec<Pos2>>>() {
                    painter.add(Shape::convex_polygon(poly, color(kind, if selected { 60 } else { 32 }), Stroke::NONE));
                }
                for [p, q] in shape.edges() {
                    if let (Some(p), Some(q)) = (proj(p), proj(q)) {
                        painter.line_segment([p, q], stroke);
                    }
                }
                let corner = shape.footprint()[0];
                if let Some(p) = proj(corner) {
                    painter.circle_filled(p, 3.5, color(kind, 255));
                    painter.text(p + egui::vec2(6.0, -6.0), Align2::LEFT_BOTTOM, kind.tag(), FontId::proportional(11.0), color(kind, 255));
                }
            }
        }
    }
}
