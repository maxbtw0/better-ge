//! Placeable Toolkit im Viewport: Areas der Gebäude-XML als farbige Flächen/Quader (ohne Tiefentest, wie das
//! GE-Debug-Rendering). Nur bei offenem Toolkit.

use std::collections::HashSet;

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Shape, Stroke};
use render::glam::Vec3;
use scene::placeable::areas::{self, AreaKind, AreaShape};

use crate::gizmo::View;
use crate::panels::OpenMap;

pub struct PlaceableViewState {
    /// Placeable Toolkit ist offen.
    pub toolkit_open: bool,
    pub show_areas: bool,
    /// Ausgeblendete Flächentypen.
    pub hidden: HashSet<AreaKind>,
}

impl Default for PlaceableViewState {
    fn default() -> Self {
        Self { toolkit_open: false, show_areas: true, hidden: HashSet::new() }
    }
}

fn color(kind: AreaKind, alpha: u8) -> Color32 {
    let [r, g, b] = kind.color();
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

impl PlaceableViewState {
    pub fn paint(&self, painter: &egui::Painter, o: &OpenMap, view: &View) {
        if !self.toolkit_open || !self.show_areas {
            return;
        }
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
