//! Viewport-Einblendungen aus Ansicht → Anzeigen und Picking nach Ansicht → Auswählbar.
//!
//! - Lichter: Lichtform als Drahtgitter wie im GIANTS Editor – Punktlicht = Kugel mit Radius `range`
//!   (drei Großkreise), Spotlicht = Kegel nach `coneAngle` bis `range` mit Achse, Richtungslicht = parallele
//!   Pfeile in Lichtrichtung. Licht leuchtet entlang der lokalen −Z-Achse.
//! - Audioquellen, Kameras, Notizen: Symbol am Node (Notizen mit Text), Audioquellen zusätzlich mit Reichweite.
//! - Form BVs: Bounding-Kugeln der ausgewählten Shapes.

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Stroke};
use egui_phosphor::regular as icons;
use render::glam::{Mat4, Vec2, Vec3};
use scene::{MapDocument, NodeId, NodeKind};

use crate::gizmo::View;
use crate::panels::OpenMap;
use crate::picking::Ray;
use crate::view_options::{PickFlags, ShowFlags};

/// Fangradius der Symbole (Punkte).
pub const ICON_PICK_PX: f32 = 11.0;
/// Bis zu dieser Entfernung werden Lichter/Audioquellen gezeichnet (m).
const ICON_DISTANCE: f32 = 600.0;

/// Bones (oft viele pro Fahrzeug) nur aus der Nähe.
const BONE_DISTANCE: f32 = 60.0;
pub const BONE_COLOR: Color32 = Color32::from_rgb(235, 225, 200);

pub const LIGHT_COLOR: Color32 = Color32::from_rgb(255, 240, 60);
pub const LIGHT_DIR_COLOR: Color32 = Color32::from_rgb(255, 40, 255);

/// Nodes mit Symbolen, neu bei jeder inhaltlichen Änderung der Map (Verschieben zählt nicht).
#[derive(Default)]
pub struct IconCache {
    revision: Option<u64>,
    /// Bones erscheinen hier als `TransformGroup` (andere TransformGroups haben kein Symbol).
    nodes: Vec<(NodeId, NodeKind)>,
}

impl IconCache {
    fn refresh(&mut self, map: &MapDocument) -> &[(NodeId, NodeKind)] {
        if self.revision != Some(map.node_revision()) {
            self.revision = Some(map.node_revision());
            let kinds = [NodeKind::Light, NodeKind::Camera, NodeKind::AudioSource, NodeKind::Note];
            self.nodes = kinds.into_iter().flat_map(|k| map.nodes_of_kind(k).map(move |n| (n, k))).collect();
            self.nodes.extend(crate::scene_model::skin_bones(map).into_iter().map(|b| (b, NodeKind::TransformGroup)));
        }
        &self.nodes
    }
}

fn shown(kind: NodeKind, show: &ShowFlags) -> bool {
    match kind {
        NodeKind::Light => show.lights,
        NodeKind::Camera => show.cameras,
        NodeKind::AudioSource => show.audio,
        NodeKind::Note => show.notes,
        NodeKind::TransformGroup => show.bones,
        _ => false,
    }
}

fn pickable(kind: NodeKind, pick: &PickFlags) -> bool {
    match kind {
        NodeKind::Light => pick.lights,
        NodeKind::Camera => pick.cameras,
        NodeKind::AudioSource => pick.audio,
        NodeKind::Note => pick.notes,
        NodeKind::TransformGroup => pick.bones,
        _ => false,
    }
}

fn icon(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Light => icons::LIGHTBULB,
        NodeKind::Camera => icons::VIDEO_CAMERA,
        NodeKind::AudioSource => icons::SPEAKER_HIGH,
        NodeKind::TransformGroup => icons::BONE,
        _ => icons::NOTE,
    }
}

fn attr_f32(map: &MapDocument, n: NodeId, name: &str) -> Option<f32> {
    map.attr(n, name).and_then(|v| v.trim().parse().ok())
}

/// Sichtbare Nodes mit Symbol samt Weltmatrix; die aktive Kamera (≈ Augpunkt) wird übersprungen.
fn visible_nodes<'a>(cache: &'a mut IconCache, map: &'a MapDocument, view: &'a View, show: ShowFlags) -> impl Iterator<Item = (NodeId, NodeKind, Mat4)> + 'a {
    cache.refresh(map).iter().copied().filter_map(move |(n, kind)| {
        if !shown(kind, &show) || !(map.is_visible(n) || map.selection.contains(n)) {
            return None;
        }
        let world = map.world_matrix(n)?;
        let p = world.w_axis.truncate();
        let far = match kind {
            NodeKind::Light | NodeKind::AudioSource => p.distance(view.eye) > ICON_DISTANCE,
            NodeKind::TransformGroup => p.distance(view.eye) > BONE_DISTANCE,
            _ => false,
        };
        let is_view = kind == NodeKind::Camera && p.distance(view.eye) < 0.5;
        (!far && !is_view).then_some((n, kind, world))
    })
}

/// Linie im Raum (Abschnitte hinter der Kamera entfallen).
fn line3(painter: &egui::Painter, view: &View, a: Vec3, b: Vec3, stroke: Stroke) {
    if let (Some(pa), Some(pb)) = (view.project(a), view.project(b)) {
        painter.line_segment([pos(pa), pos(pb)], stroke);
    }
}

fn pos(p: Vec2) -> Pos2 {
    Pos2::new(p.x, p.y)
}

/// Kreis im Raum um `c` in der Ebene (u, v).
fn circle3(painter: &egui::Painter, view: &View, c: Vec3, u: Vec3, v: Vec3, r: f32, stroke: Stroke) {
    const N: usize = 48;
    let pt = |i: usize| {
        let a = i as f32 / N as f32 * std::f32::consts::TAU;
        c + (u * a.cos() + v * a.sin()) * r
    };
    for i in 0..N {
        line3(painter, view, pt(i), pt(i + 1), stroke);
    }
}

fn arrow3(painter: &egui::Painter, view: &View, a: Vec3, b: Vec3, side: Vec3, stroke: Stroke) {
    line3(painter, view, a, b, stroke);
    let d = (b - a).normalize_or_zero();
    let len = a.distance(b) * 0.12;
    line3(painter, view, b, b - d * len + side * len * 0.5, stroke);
    line3(painter, view, b, b - d * len - side * len * 0.5, stroke);
}

/// Lichtform: Punkt = Kugel (`range`), Spot = Kegel (`coneAngle`, `range`), Richtung = Pfeile.
pub fn paint_light(painter: &egui::Painter, view: &View, map: &MapDocument, n: NodeId, world: &Mat4, selected: bool) {
    let p = world.w_axis.truncate();
    let x = world.x_axis.truncate().normalize_or(Vec3::X);
    let y = world.y_axis.truncate().normalize_or(Vec3::Y);
    let dir = -world.z_axis.truncate().normalize_or(Vec3::Z);
    let width = if selected { 2.0 } else { 1.0 };
    let shape = Stroke::new(width, LIGHT_COLOR);
    let axis = Stroke::new(width, LIGHT_DIR_COLOR);
    let range = attr_f32(map, n, "range").unwrap_or(scene::attributes::LIGHT_RANGE).max(0.0);
    match map.attr(n, "type").as_deref().unwrap_or("point") {
        "directional" => {
            // Pfeile mit fester Bildschirmgröße (Länge ~ Abstand zur Kamera)
            let len = (p.distance(view.eye) * 0.15).max(0.5);
            for (dx, dy) in [(0.0, 0.0), (0.25, 0.0), (-0.25, 0.0), (0.0, 0.25), (0.0, -0.25)] {
                let o = p + (x * dx + y * dy) * len;
                arrow3(painter, view, o, o + dir * len, x, axis);
            }
        }
        "spot" => {
            let half = (attr_f32(map, n, "coneAngle").unwrap_or(scene::attributes::LIGHT_CONE_ANGLE) * 0.5).clamp(0.5, 89.5).to_radians();
            let base = p + dir * range * half.cos();
            let r = range * half.sin();
            circle3(painter, view, base, x, y, r, shape);
            for (u, v) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                line3(painter, view, p, base + (x * u + y * v) * r, shape);
            }
            line3(painter, view, p, p + dir * range, axis);
        }
        _ => {
            circle3(painter, view, p, x, y, range, shape);
            circle3(painter, view, p, x, dir, range, shape);
            circle3(painter, view, p, y, dir, range, shape);
        }
    }
}

/// Zeichnet Lichtformen, Symbole und Notiztexte.
pub fn paint(painter: &egui::Painter, cache: &mut IconCache, map: &MapDocument, view: &View, show: ShowFlags, accent: Color32) {
    let list: Vec<_> = visible_nodes(cache, map, view, show).collect();
    // Bones: Linie zum Eltern-Bone (Skelett)
    let bones: std::collections::HashSet<NodeId> = list.iter().filter(|(_, k, _)| *k == NodeKind::TransformGroup).map(|(n, _, _)| *n).collect();
    for (n, _, world) in list.iter().filter(|(_, k, _)| *k == NodeKind::TransformGroup) {
        let Some(parent) = map.parent(*n).filter(|p| bones.contains(p)) else { continue };
        let Some(pw) = map.world_matrix(parent) else { continue };
        let selected = map.selection.contains(*n);
        let c = if selected { accent } else { BONE_COLOR.gamma_multiply(0.8) };
        line3(painter, view, pw.w_axis.truncate(), world.w_axis.truncate(), Stroke::new(if selected { 2.0 } else { 1.0 }, c));
    }
    for (n, kind, world) in &list {
        let selected = map.selection.contains(*n);
        if *kind == NodeKind::Light {
            paint_light(painter, view, map, *n, world, selected);
        }
        if *kind == NodeKind::AudioSource {
            if let Some(r) = attr_f32(map, *n, "range").filter(|r| *r > 0.0) {
                let p = world.w_axis.truncate();
                let s = Stroke::new(1.0, Color32::from_rgb(80, 200, 255));
                circle3(painter, view, p, Vec3::X, Vec3::Z, r, s);
            }
        }
        let Some(q) = view.project(world.w_axis.truncate()) else { continue };
        let q = pos(q);
        let fg = if selected { accent } else if *kind == NodeKind::TransformGroup { BONE_COLOR } else { Color32::WHITE };
        let (r, size) = if *kind == NodeKind::TransformGroup { (7.5, 11.0) } else { (9.0, 13.0) };
        painter.circle_filled(q, r, Color32::from_black_alpha(150));
        if selected {
            painter.circle_stroke(q, r, Stroke::new(1.5, accent));
        }
        painter.text(q, Align2::CENTER_CENTER, icon(*kind), FontId::proportional(size), fg);
        if *kind == NodeKind::Note {
            if let Some(text) = map.attr(*n, "text").filter(|t| !t.is_empty()) {
                painter.text(q + egui::vec2(12.0, 0.0), Align2::LEFT_CENTER, text, FontId::proportional(12.0), fg);
            }
        }
    }
}

/// Symbol unter dem Mauszeiger (nur angezeigte und auswählbare Arten).
pub fn hit(cache: &mut IconCache, map: &MapDocument, view: &View, show: ShowFlags, pick: PickFlags, mouse: Vec2) -> Option<NodeId> {
    visible_nodes(cache, map, view, show)
        .filter(|(_, k, _)| pickable(*k, &pick))
        .filter_map(|(n, _, w)| view.project(w.w_axis.truncate()).map(|q| (q.distance(mouse), n)))
        .filter(|(d, _)| *d <= ICON_PICK_PX)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, n)| n)
}

/// Form BVs: Bounding-Kugel jedes ausgewählten Shapes.
pub fn paint_bounding_volumes(painter: &egui::Painter, o: &OpenMap, view: &View) {
    if o.map.selection.is_empty() {
        return;
    }
    let stroke = Stroke::new(1.0, Color32::from_rgb(120, 255, 160));
    // Mehr Kreise wären ohnehin nicht mehr zu unterscheiden.
    const MAX_CIRCLES: usize = 2000;
    let slots = o.map.selection.nodes().iter().filter_map(|n| o.sync.node_slots.get(n)).flat_map(|&(start, count)| start as usize..(start + count) as usize);
    for i in slots.filter(|&i| !o.sync.is_dead(i)).take(MAX_CIRCLES) {
        let s = o.sync.spheres[i];
        circle3(painter, view, s.truncate(), view.right, view.up, s.w, stroke);
    }
}

/// Darf ein Klick diesen Render-Slot auswählen? (Decal → Terrain-Decals, nonRenderable → Nicht darstellbar, sonst Meshes)
pub fn slot_pickable(sync: &crate::render_sync::RenderSync, i: usize, pick: PickFlags) -> bool {
    if sync.slot_decal[i].is_some() {
        pick.terrain_decals
    } else if sync.selection_only(i) {
        pick.non_renderable
    } else {
        pick.meshes
    }
}

/// Picking nach Ansicht → Auswählbar: Meshes, nonRenderable-Shapes, Terrain-Decals und Terrain.
pub fn pick_filtered(o: &OpenMap, ray: &Ray, cam: Vec3, use_view_distance: bool, pick: PickFlags) -> Option<(NodeId, f32)> {
    let sync = &o.sync;
    let allow = |i: usize| slot_pickable(sync, i, pick);
    let mesh = crate::picking::pick_with(&o.map, sync, Some(&o.refs), ray, cam, use_view_distance, &allow);
    let terrain = pick
        .terrains
        .then(|| {
            let t = o.terrain.as_deref()?;
            let p = crate::field_overlay::ray_terrain(t, ray)?;
            let node = o.map.terrain_node()?;
            Some((node, p.distance(ray.origin)))
        })
        .flatten();
    match (mesh, terrain) {
        (Some(m), Some(t)) => Some(if t.1 < m.1 { t } else { m }),
        (m, t) => m.or(t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::EditorCamera;
    use crate::render_sync::tests::{doc, table, XML};
    use crate::render_sync::RenderSync;

    #[test]
    fn pick_flags_filter_meshes_and_non_renderable_shapes() {
        let map = doc(XML);
        let rs = RenderSync::extract(&map, &table());
        let slot = |name: &str| rs.node_slots[&map.find_by_name(name).unwrap()].0 as usize;
        let (mesh, col) = (slot("a"), slot("col"));
        let standard = PickFlags::default();
        assert!(slot_pickable(&rs, mesh, standard) && !slot_pickable(&rs, col, standard), "nonRenderable ist nicht anklickbar");
        let all = PickFlags { non_renderable: true, ..standard };
        assert!(slot_pickable(&rs, mesh, all) && slot_pickable(&rs, col, all));
        let no_meshes = PickFlags { meshes: false, ..all };
        assert!(!slot_pickable(&rs, mesh, no_meshes) && slot_pickable(&rs, col, no_meshes));
    }

    const LIGHTS: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Scene>
    <Light name="point" type="point" range="5" nodeId="1"/>
    <Light name="spot" type="spot" range="8" coneAngle="60" translation="20 0 0" nodeId="2"/>
    <Light name="sun" type="directional" translation="-20 0 0" nodeId="3"/>
  </Scene>
</i3D>"#;

    fn light_lines(name: &str) -> (usize, usize) {
        let map = doc(LIGHTS);
        let n = map.find_by_name(name).unwrap();
        let mut cam = EditorCamera::default();
        let p = map.world_matrix(n).unwrap().w_axis.truncate();
        cam.look_at(p + Vec3::new(0.0, 15.0, 30.0), p);
        let view = View::new(&cam, Vec2::ZERO, Vec2::new(800.0, 600.0));
        let ctx = egui::Context::default();
        let out = ctx.run_ui(Default::default(), |ui| {
            let painter = ui.painter().clone();
            paint_light(&painter, &view, &map, n, &map.world_matrix(n).unwrap(), false);
        });
        let count = |c: Color32| {
            out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::LineSegment { stroke, .. } if stroke.color == c)).count()
        };
        (count(LIGHT_COLOR), count(LIGHT_DIR_COLOR))
    }

    #[test]
    fn lights_show_their_shape_like_the_giants_editor() {
        let (point, point_dir) = light_lines("point");
        assert!(point >= 3 * 40 && point_dir == 0, "Punktlicht = drei gelbe Kreise: {point}/{point_dir}");
        let (spot, spot_dir) = light_lines("spot");
        assert!(spot >= 40 + 4 && spot_dir == 1, "Spot = Kegel + Achse: {spot}/{spot_dir}");
        let (sun, sun_dir) = light_lines("sun");
        assert!(sun == 0 && sun_dir == 5 * 3, "Richtungslicht = fünf Pfeile: {sun}/{sun_dir}");
    }
}
