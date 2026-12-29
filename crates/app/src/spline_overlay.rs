//! Splines im Viewport: alle sichtbaren Splines als GPU-Linien, die ausgewählte Spline als Overlay mit
//! Start (S) / Ende (E), Abständen an den Edit Points, Laufrichtung und ziehbaren Punkten:
//! **rot** = Edit Point (liegt auf der Kurve), **blau** = Control Vertex (Eckpunkt des Kontrollpolygons).
//!
//! Ziehen bewegt den Punkt in der Waagerechten durch seine Startposition, mit Shift nur in der Höhe (Y).
//! Der angeklickte Punkt bleibt für G und das Verschiebe-Gizmo ausgewählt.
//! Ein Ziehvorgang ist ein Undo-Schritt; Esc oder Rechtsklick bricht ab.

use std::collections::{HashMap, HashSet};

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Shape, Stroke};
use render::glam::{Mat4, Vec2, Vec3};
use scene::spline::{move_edit_point, Curve};
use scene::{MapDocument, NodeId};
use shapes::SplineKind;

use crate::gizmo::View;
use crate::keybinds::{Command, Keybinds};
use crate::panels::OpenMap;
use crate::picking::Ray;
use crate::road_overlay::{PointStep, RoadViewState};

mod edit;

/// Fangradius der Punkte in Bildschirmpunkten.
pub const PICK_PX: f32 = 8.0;
/// Unterteilung eines kubischen Segments für die Darstellung.
const PER_SEGMENT: usize = 8;

pub const EP_COLOR: Color32 = Color32::from_rgb(235, 45, 45);
pub const CV_COLOR: Color32 = Color32::from_rgb(70, 90, 255);
/// Farbe nicht ausgewählter Splines (GPU-Linien).
const LINE_COLOR: [f32; 4] = [0.92, 0.92, 0.92, 1.0];
const SELECTED_LINE_COLOR: [f32; 4] = [1.0, 0.85, 0.2, 1.0];

/// Liniensegment für den Renderer: Start, Ende, sRGB-Farbe.
pub type LineSegment = ([f32; 3], [f32; 3], [f32; 4]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointKind {
    /// Punkt auf der Kurve (rot).
    Edit,
    /// Kontrollpunkt (blau).
    Control,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointHandle {
    pub node: NodeId,
    pub index: usize,
    pub kind: PointKind,
}

impl PointHandle {
    fn local_position(self, s: &shapes::Spline) -> Option<Vec3> {
        let cv = Vec3::from(*s.points.get(self.index)?);
        match self.kind {
            PointKind::Control => Some(cv),
            PointKind::Edit => Some(Curve::of(s, |p| p).knot_point(self.index)),
        }
    }

    /// Die lokalen Achsen der Spline behalten, den Ursprung auf den Punkt legen.
    pub fn pivot(self, map: &MapDocument) -> Option<Mat4> {
        let mut world = map.world_matrix(self.node)?;
        world.w_axis = world.transform_point3(self.local_position(map.spline(self.node)?)?).extend(1.0);
        Some(world)
    }
}

/// G und Gizmo liefern absolute Welt-Deltas. Jede Vorschau beginnt bei denselben CVs,
/// damit auch nach vielen Achsenwechseln keine Rundungsfehler auflaufen.
#[derive(Clone, Debug)]
pub struct PointMove {
    pub handle: PointHandle,
    pub extrusion: Option<Extrusion>,
    start: Vec3,
    world_inv: Mat4,
    cvs: Vec<Vec3>,
}

#[derive(Clone, Debug)]
pub struct Extrusion {
    pub previous: Option<PointHandle>,
}

impl PointMove {
    pub fn new(map: &MapDocument, handle: PointHandle) -> Option<Self> {
        let s = map.spline(handle.node)?;
        let world_inv = map.world_matrix(handle.node)?.inverse();
        if !world_inv.is_finite() {
            return None;
        }
        Some(Self {
            handle,
            extrusion: None,
            start: handle.local_position(s)?,
            world_inv,
            cvs: s.points.iter().copied().map(Vec3::from).collect(),
        })
    }

    pub fn update(&self, map: &mut MapDocument, roads: &mut RoadViewState, delta: Vec3) -> Result<(), scene::SceneError> {
        if delta == Vec3::ZERO && self.extrusion.is_none() {
            // Ein G ohne Bewegung oder die Rückkehr zum Ursprung erzeugt keinen Undo-Schritt.
            if map.spline(self.handle.node).is_some_and(|s| s.points.iter().copied().map(Vec3::from).ne(self.cvs.iter().copied())) {
                map.cancel_transaction();
                map.begin_transaction(t!("Move spline point"));
            }
            return Ok(());
        }
        let target = self.start + self.world_inv.transform_vector3(delta);
        set_point(map, self.handle, &self.cvs, target)?;
        roads.point_step(map, self.handle, PointStep::Moved);
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct PointDrag {
    pub handle: PointHandle,
    /// Startposition (Welt) des gezogenen Punkts.
    start: Vec3,
    /// Versatz Punkt − Treffpunkt beim Greifen.
    grab: Vec3,
    vertical: bool,
    pub(crate) world_inv: Mat4,
    pub cancelled: bool,
}

/// Ansicht → Anzeigen/Auswählbar für Spline-Punkte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointOptions {
    pub show_cvs: bool,
    pub show_eps: bool,
    pub pick_cvs: bool,
    pub pick_eps: bool,
}

impl Default for PointOptions {
    fn default() -> Self {
        Self { show_cvs: true, show_eps: true, pick_cvs: true, pick_eps: true }
    }
}

impl PointOptions {
    fn pickable(self, kind: PointKind) -> bool {
        match kind {
            PointKind::Edit => self.show_eps && self.pick_eps,
            PointKind::Control => self.show_cvs && self.pick_cvs,
        }
    }
}

/// Viewport-Zustand für Splines.
#[derive(Default)]
pub struct SplineViewState {
    pub hover: Option<PointHandle>,
    pub selected: Option<PointHandle>,
    /// Sichtbarkeit und Auswählbarkeit der Punkte (vom Ansicht-Menü gesetzt).
    pub points: PointOptions,
    pub drag: Option<PointDrag>,
    /// Lokale Polylinien je shapeId (für die GPU-Linien).
    polylines: HashMap<u32, Vec<Vec3>>,
    /// Ausgewählte Splines beim letzten Hochladen der Linien (`None` = noch nichts hochgeladen).
    uploaded: Option<Vec<NodeId>>,
    /// Alle Spline-Shape-Nodes in Szenenreihenfolge (neu bei Struktur-/Attributänderungen).
    nodes: Option<Vec<NodeId>>,
}

fn spline_nodes(map: &MapDocument) -> Vec<NodeId> {
    map.find_nodes(|n| map.spline(n).is_some())
}

/// Ausgewertete, ausgewählte Spline (Weltkoordinaten).
pub struct SplineView {
    pub node: NodeId,
    pub kind: SplineKind,
    pub closed: bool,
    pub world: Mat4,
    pub cvs: Vec<Vec3>,
    pub eps: Vec<Vec3>,
    pub distances: Vec<f32>,
    pub polyline: Vec<Vec3>,
    /// Polylinien-Index jedes EP.
    pub ep_index: Vec<usize>,
}

impl SplineView {
    pub fn new(map: &MapDocument, node: NodeId) -> Option<SplineView> {
        let s = map.spline(node)?;
        let world = map.world_matrix(node)?;
        let cvs: Vec<Vec3> = s.points.iter().map(|&p| world.transform_point3(Vec3::from(p))).collect();
        let curve = Curve::new(s.kind, s.is_closed(), &cvs);
        let per = if s.kind == SplineKind::Linear { 1 } else { PER_SEGMENT };
        Some(SplineView {
            ep_index: curve.ep_knots().iter().map(|&k| k * per).collect(),
            node,
            kind: s.kind,
            closed: s.is_closed(),
            world,
            eps: curve.edit_points(),
            distances: curve.ep_distances(),
            polyline: curve.polyline(PER_SEGMENT),
            cvs,
        })
    }

    /// CV `i` fällt mit seinem EP zusammen (offene Enden, lineare Splines) → nur der rote Punkt.
    pub fn cv_is_ep(&self, i: usize) -> bool {
        cv_is_ep(self.kind, self.closed, self.cvs.len(), i)
    }

    pub fn point(&self, h: PointHandle) -> Vec3 {
        match h.kind {
            PointKind::Edit => self.eps[h.index],
            PointKind::Control => self.cvs[h.index],
        }
    }
}

fn cv_is_ep(kind: SplineKind, closed: bool, len: usize, i: usize) -> bool {
    kind == SplineKind::Linear || len < 3 || (!closed && (i == 0 || i + 1 == len))
}

/// Ausgewählte Spline-Nodes (Primärauswahl zuletzt).
pub fn selected_splines(map: &MapDocument) -> Vec<NodeId> {
    map.selection.nodes().iter().copied().filter(|&n| map.spline(n).is_some()).collect()
}

/// Nächster Punkt unter der Maus (EPs vor CVs bei Gleichstand).
pub fn hit_test(views: &[SplineView], view: &View, mouse: Vec2, opts: PointOptions) -> Option<PointHandle> {
    let mut best: Option<(f32, PointHandle)> = None;
    for sv in views {
        let candidates = (0..sv.eps.len())
            .map(|i| (PointKind::Edit, i, sv.eps[i]))
            .chain((0..sv.cvs.len()).filter(|&i| !sv.cv_is_ep(i)).map(|i| (PointKind::Control, i, sv.cvs[i])));
        for (kind, index, p) in candidates.filter(|c| opts.pickable(c.0)) {
            let Some(q) = view.project(p) else { continue };
            let d = q.distance(mouse) - if kind == PointKind::Edit { 0.5 } else { 0.0 };
            if d <= PICK_PX && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, PointHandle { node: sv.node, index, kind }));
            }
        }
    }
    best.map(|b| b.1)
}

/// Punkt auf der senkrechten Geraden durch `p`, der dem Strahl am nächsten liegt.
fn closest_on_vertical(p: Vec3, ray: &Ray) -> Option<Vec3> {
    ray.closest_on_line(p, Vec3::Y).map(|s| p + Vec3::Y * s)
}

/// Ebene, in der ein Punkt gezogen wird: waagerecht, bei streifendem Blick die Bildebene.
fn drag_plane(view: &View, ray: &Ray) -> Vec3 {
    if ray.dir.y.abs() > 0.08 { Vec3::Y } else { -view.forward }
}

impl PointDrag {
    /// Greift den Punkt `start` (Welt) an der Mausposition `mouse`.
    pub(crate) fn begin(handle: PointHandle, start: Vec3, vertical: bool, view: &View, mouse: Vec2, world: Mat4) -> PointDrag {
        let ray = view.ray(mouse);
        let grab = if vertical {
            closest_on_vertical(start, &ray).map_or(Vec3::ZERO, |q| Vec3::new(0.0, start.y - q.y, 0.0))
        } else {
            ray.plane(start, drag_plane(view, &ray)).map_or(Vec3::ZERO, |q| start - q)
        };
        PointDrag { handle, start, grab, vertical, world_inv: world.inverse(), cancelled: false }
    }

    pub(crate) fn target(&self, view: &View, mouse: Vec2) -> Option<Vec3> {
        let ray = view.ray(mouse);
        if self.vertical {
            return closest_on_vertical(self.start, &ray).map(|p| Vec3::new(self.start.x, p.y + self.grab.y, self.start.z));
        }
        let normal = drag_plane(view, &ray);
        ray.plane(self.start, normal).map(|p| {
            let q = p + self.grab;
            if normal == Vec3::Y { Vec3::new(q.x, self.start.y, q.z) } else { q }
        })
    }
}

impl SplineViewState {
    pub fn validate_selection(&mut self, map: &MapDocument) {
        self.selected = self.selected.filter(|h| {
            map.selection.primary() == Some(h.node) && self.points.pickable(h.kind)
                && map.spline(h.node).is_some_and(|s| {
                    h.index < s.points.len() && (h.kind == PointKind::Edit || !cv_is_ep(s.kind, s.is_closed(), s.points.len(), h.index))
                })
        });
    }

    /// Eingabe: Hover, Ziehen starten/aktualisieren/beenden. `true`, wenn die Maus einem Punkt gehört
    /// (kein Picking, kein Gizmo).
    pub fn input(&mut self, ui: &egui::Ui, o: &mut OpenMap, view: &View, resp: &egui::Response, keys: Option<&Keybinds>, roads: &mut RoadViewState) -> bool {
        let (pointer, pressed, down, cancel, shift) = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                keys.is_some_and(|k| k.pressed(i, Command::GizmoCancel)) || i.pointer.button_pressed(egui::PointerButton::Secondary),
                i.modifiers.shift,
            )
        });
        let pointer = pointer.map(|p| Vec2::new(p.x, p.y));

        if let Some(d) = &mut self.drag {
            if !d.cancelled && (cancel || !o.map.in_transaction()) {
                if cancel {
                    o.map.cancel_transaction();
                }
                d.cancelled = true;
            }
            if down && !d.cancelled {
                if let Some(mut target) = pointer.and_then(|p| d.target(view, p)) {
                    if !d.vertical {
                        roads.point_step(&mut o.map, d.handle, PointStep::Target(&mut target));
                    }
                    match apply_drag(&mut o.map, d, target) {
                        Ok(()) => roads.point_step(&mut o.map, d.handle, PointStep::Moved),
                        Err(e) => tracing::error!("{}", t!("Move spline point: {e}")),
                    }
                }
            }
            if !down {
                if !d.cancelled {
                    roads.point_step(&mut o.map, d.handle, PointStep::Released);
                    o.map.commit_transaction();
                }
                self.drag = None;
            }
            ui.ctx().request_repaint();
            return true;
        }

        self.hover = None;
        let Some(p) = pointer else { return false };
        if !resp.hovered() {
            return false;
        }
        let views: Vec<SplineView> = self.shown(&o.map).into_iter().filter_map(|n| SplineView::new(&o.map, n)).collect();
        self.hover = hit_test(&views, view, p, self.points);
        let Some(h) = self.hover else { return false };
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        if pressed {
            let sv = views.iter().find(|v| v.node == h.node).expect("aus views");
            o.map.selection.set_primary(h.node);
            self.selected = Some(h);
            if !down {
                return true;
            }
            o.map.begin_transaction(t!("Move spline point"));
            self.drag = Some(PointDrag::begin(h, sv.point(h), shift, view, p, sv.world));
        }
        true
    }

    /// Ausgewählte Splines mit Punkten und Beschriftung; bei sehr vielen zeigen die übrigen nur ihre Linie.
    fn shown(&self, map: &MapDocument) -> Vec<NodeId> {
        const MAX_SPLINES: usize = 50;
        match &self.uploaded {
            Some(selected) if selected.len() > MAX_SPLINES => {
                let primary = map.selection.primary().filter(|n| selected.contains(n));
                selected.iter().copied().filter(|&n| Some(n) != primary).take(MAX_SPLINES - 1).chain(primary).collect()
            }
            _ => selected_splines(map),
        }
    }

    /// GPU-Linien neu bauen, wenn sich Map oder Auswahl geändert haben (`None` = unverändert).
    pub fn lines_if_changed(&mut self, map: &MapDocument, changes: &scene::ChangeSet) -> Option<Vec<LineSegment>> {
        for id in &changes.splines_changed {
            self.polylines.remove(id);
        }
        if let Some(nodes) = &self.nodes {
            // Nur neu suchen, wenn eine Spline dazugekommen oder weggefallen ist.
            let known: HashSet<NodeId> = nodes.iter().copied().collect();
            let differs = |&n: &NodeId| (map.is_node(n) && map.spline(n).is_some()) != known.contains(&n);
            if [&changes.added, &changes.removed, &changes.attributes_changed].into_iter().flatten().any(differs) {
                self.nodes = None;
            }
        }
        let mut changed = self.nodes.is_none() || !changes.splines_changed.is_empty();
        let nodes = self.nodes.get_or_insert_with(|| spline_nodes(map));
        // `transforms_changed` ist sortiert; meist gibt es viel weniger Splines als bewegte Nodes.
        changed |= nodes.iter().any(|n| changes.transforms_changed.binary_search(n).is_ok());
        let selected: Vec<NodeId> = nodes.iter().copied().filter(|&n| map.selection.contains(n)).collect();
        if !changed && self.uploaded.as_ref() == Some(&selected) {
            return None;
        }
        self.uploaded = Some(selected);
        Some(self.build_lines(map))
    }

    /// Nach dem Öffnen einer anderen Map.
    pub fn reset(&mut self) {
        let points = self.points;
        *self = SplineViewState { points, ..SplineViewState::default() };
    }

    /// Sichtbare Spline, deren Kurve am Bildschirm höchstens `PICK_PX` von `mouse` entfernt ist
    /// (Ansicht → Auswählbar → Splines). Bei mehreren gewinnt die der Kamera nächste.
    pub fn pick_line(&mut self, map: &MapDocument, view: &View, mouse: Vec2) -> Option<(NodeId, f32)> {
        let nodes = self.nodes.get_or_insert_with(|| spline_nodes(map));
        let mut best: Option<(f32, NodeId, f32)> = None;
        for &n in nodes.iter() {
            if !map.is_node(n) || !map.is_visible(n) {
                continue;
            }
            let Some(s) = map.spline(n) else { continue };
            let Some(world) = map.world_matrix(n) else { continue };
            let local = self.polylines.entry(s.id).or_insert_with(|| {
                let cvs: Vec<Vec3> = s.points.iter().map(|&p| Vec3::from(p)).collect();
                Curve::new(s.kind, s.is_closed(), &cvs).polyline(PER_SEGMENT)
            });
            for w in local.windows(2) {
                let (a, b) = (world.transform_point3(w[0]), world.transform_point3(w[1]));
                let (Some(pa), Some(pb)) = (view.project(a), view.project(b)) else { continue };
                let ab = pb - pa;
                let t = if ab.length_squared() > 1e-6 { ((mouse - pa).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
                let d = (pa + ab * t).distance(mouse);
                if d > PICK_PX {
                    continue;
                }
                let depth = (a + (b - a) * t).distance(view.eye);
                if best.is_none_or(|(bd, _, bdepth)| d < bd - 1.0 || (d <= bd + 1.0 && depth < bdepth)) {
                    best = Some((d, n, depth));
                }
            }
        }
        best.map(|(_, n, depth)| (n, depth))
    }

    fn build_lines(&mut self, map: &MapDocument) -> Vec<LineSegment> {
        let mut out = Vec::new();
        let nodes = self.nodes.get_or_insert_with(|| spline_nodes(map));
        for &n in nodes.iter() {
            if !map.is_node(n) {
                continue;
            }
            let selected = map.selection.contains(n);
            if !selected && !map.is_visible(n) {
                continue;
            }
            let Some(s) = map.spline(n) else { continue };
            let Some(world) = map.world_matrix(n) else { continue };
            let local = self.polylines.entry(s.id).or_insert_with(|| {
                let cvs: Vec<Vec3> = s.points.iter().map(|&p| Vec3::from(p)).collect();
                Curve::new(s.kind, s.is_closed(), &cvs).polyline(PER_SEGMENT)
            });
            let color = if selected { SELECTED_LINE_COLOR } else { LINE_COLOR };
            for w in local.windows(2) {
                out.push((world.transform_point3(w[0]).to_array(), world.transform_point3(w[1]).to_array(), color));
            }
        }
        out
    }

    /// Overlay der ausgewählten Splines.
    pub fn paint(&self, painter: &egui::Painter, map: &MapDocument, view: &View) {
        for n in self.shown(map) {
            let Some(sv) = SplineView::new(map, n) else { continue };
            paint_spline(painter, &sv, view, self.points, self.hover, self.selected);
        }
    }
}

fn apply_drag(map: &mut MapDocument, d: &PointDrag, target_world: Vec3) -> Result<(), scene::SceneError> {
    let Some(s) = map.spline(d.handle.node) else { return Ok(()) };
    let target = d.world_inv.transform_point3(target_world);
    let cvs: Vec<Vec3> = s.points.iter().map(|&p| Vec3::from(p)).collect();
    set_point(map, d.handle, &cvs, target)
}

fn set_point(map: &mut MapDocument, h: PointHandle, cvs: &[Vec3], target: Vec3) -> Result<(), scene::SceneError> {
    let Some(s) = map.spline(h.node) else { return Ok(()) };
    if h.index >= cvs.len() || s.points.len() != cvs.len() {
        return Ok(());
    }
    let new = match h.kind {
        PointKind::Edit => move_edit_point(s.kind, s.is_closed(), cvs, h.index, target),
        PointKind::Control => {
            let mut c = cvs.to_vec();
            c[h.index] = target;
            c
        }
    };
    map.set_spline_points(h.node, new.iter().map(|v| v.to_array()).collect())
}

pub(crate) fn pos(v: Vec2) -> Pos2 {
    Pos2::new(v.x, v.y)
}

pub(crate) fn outlined_text(painter: &egui::Painter, at: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
    let font = FontId::proportional(size);
    for o in [egui::vec2(1.0, 1.0), egui::vec2(-1.0, 1.0), egui::vec2(1.0, -1.0), egui::vec2(-1.0, -1.0)] {
        painter.text(at + o, align, text, font.clone(), Color32::from_black_alpha(170));
    }
    painter.text(at, align, text, font, color);
}

fn paint_spline(painter: &egui::Painter, sv: &SplineView, view: &View, opts: PointOptions, hover: Option<PointHandle>, active: Option<PointHandle>) {
    let proj = |p: Vec3| view.project(p).map(pos);
    // Kurve (immer obenauf)
    let stroke = Stroke::new(2.0, Color32::WHITE);
    let mut run: Vec<Pos2> = Vec::new();
    for &p in &sv.polyline {
        match proj(p) {
            Some(q) => run.push(q),
            None => {
                if run.len() > 1 {
                    painter.add(Shape::line(std::mem::take(&mut run), stroke));
                }
                run.clear();
            }
        }
    }
    if run.len() > 1 {
        painter.add(Shape::line(run, stroke));
    }
    // Kontrollpolygon (blau, dünn)
    let cv_line = Stroke::new(1.0, CV_COLOR.gamma_multiply(0.55));
    if sv.kind == SplineKind::Cubic && sv.cvs.len() >= 3 {
        let n = sv.cvs.len();
        let edges = if sv.closed { n } else { n - 1 };
        for k in 0..edges {
            if let (Some(a), Some(b)) = (proj(sv.cvs[k]), proj(sv.cvs[(k + 1) % n])) {
                painter.add(Shape::dashed_line(&[a, b], cv_line, 5.0, 4.0));
            }
        }
    }
    // Richtungspfeile in der Mitte jeder EP-Strecke (bei vielen Punkten nur jede vierte)
    let last = sv.polyline.len().saturating_sub(1);
    let mut spans: Vec<(usize, usize)> = sv.ep_index.windows(2).map(|w| (w[0], w[1])).collect();
    if sv.closed {
        if let Some(&s) = sv.ep_index.last() {
            spans.push((s, last));
        }
    }
    let step = if spans.len() > 40 { 4 } else { 1 };
    for &(s, e) in spans.iter().step_by(step) {
        if e <= s || e > last {
            continue;
        }
        let k = ((s + e) / 2).min(last - 1);
        let (Some(a), Some(b)) = (proj(sv.polyline[k]), proj(sv.polyline[k + 1])) else { continue };
        let dir = b - a;
        if dir.length() < 0.5 {
            continue;
        }
        let d = dir.normalized();
        let side = egui::vec2(-d.y, d.x);
        let tip = if e - s == 1 { a + dir * 0.5 + d * 5.0 } else { a + d * 5.0 };
        let back = tip - d * 9.0;
        painter.add(Shape::convex_polygon(vec![tip, back + side * 4.5, back - side * 4.5], Color32::from_rgb(255, 215, 60), Stroke::NONE));
    }
    // CVs (blau, Quadrat)
    for i in 0..sv.cvs.len() {
        if sv.cv_is_ep(i) || !opts.show_cvs {
            continue;
        }
        let Some(q) = proj(sv.cvs[i]) else { continue };
        let h = PointHandle { node: sv.node, index: i, kind: PointKind::Control };
        let r = if hover == Some(h) || active == Some(h) { 5.5 } else { 4.0 };
        painter.rect_filled(egui::Rect::from_center_size(q, egui::vec2(2.0 * r, 2.0 * r)), 0.0, CV_COLOR);
        if hover == Some(h) || active == Some(h) {
            let color = if active == Some(h) { Color32::GOLD } else { Color32::WHITE };
            painter.rect_stroke(egui::Rect::from_center_size(q, egui::vec2(2.0 * r + 3.0, 2.0 * r + 3.0)), 0.0, Stroke::new(1.5, color), egui::StrokeKind::Middle);
        }
    }
    // EPs (rot) mit Abständen, S/E
    let n = if opts.show_eps { sv.eps.len() } else { 0 };
    for i in 0..n {
        let Some(q) = proj(sv.eps[i]) else { continue };
        let h = PointHandle { node: sv.node, index: i, kind: PointKind::Edit };
        let hot = hover == Some(h) || active == Some(h);
        painter.circle_filled(q, if hot { 5.5 } else { 4.0 }, EP_COLOR);
        if hot {
            painter.circle_stroke(q, 7.5, Stroke::new(1.5, if active == Some(h) { Color32::GOLD } else { Color32::WHITE }));
        }
        if n <= 200 || i % (n / 100).max(1) == 0 || i + 1 == n {
            outlined_text(painter, q + egui::vec2(0.0, 8.0), Align2::CENTER_TOP, &format!("{:.2}", sv.distances[i]), 11.0, Color32::WHITE);
        }
    }
    // S/E wie im GE am ersten/letzten CV (bei offenen Splines = erster/letzter EP)
    for (label, p) in [("S", sv.cvs.first()), ("E", sv.cvs.last())] {
        if let Some(q) = p.and_then(|&p| proj(p)) {
            outlined_text(painter, q + egui::vec2(6.0, -6.0), Align2::LEFT_BOTTOM, label, 16.0, Color32::WHITE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closest_on_vertical_finds_the_height_under_the_ray() {
        let ray = Ray { origin: Vec3::new(10.0, 3.0, 0.0), dir: Vec3::NEG_X };
        let p = closest_on_vertical(Vec3::new(0.0, 0.0, 0.0), &ray).unwrap();
        assert!((p - Vec3::new(0.0, 3.0, 0.0)).length() < 1e-5, "{p}");
    }

    /// mapUS: alle Splines als Linien – Anzahl und Bauzeit (Cache kalt/warm).
    #[test]
    fn map_us_spline_lines() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let map = MapDocument::open(&p).unwrap();
        let splines = map.nodes().iter().filter(|&&n| map.spline(n).is_some()).count();
        let mut st = SplineViewState::default();
        let t = std::time::Instant::now();
        let none = scene::ChangeSet::default();
        let lines = st.lines_if_changed(&map, &none).unwrap();
        let cold = t.elapsed().as_secs_f64() * 1e3;
        st.uploaded = None;
        let t = std::time::Instant::now();
        let again = st.lines_if_changed(&map, &none).unwrap();
        let warm = t.elapsed().as_secs_f64() * 1e3;
        let visible = map.nodes().iter().filter(|&&n| map.spline(n).is_some() && map.is_visible(n)).count();
        let cvs: usize = map.nodes().iter().filter_map(|&n| map.spline(n)).map(|s| s.points.len()).sum();
        eprintln!("{visible} sichtbar, {cvs} CVs gesamt");
        eprintln!("{splines} Splines, {} Liniensegmente, kalt {cold:.1} ms, warm {warm:.1} ms", lines.len());
        assert!(splines > 1000);
        assert_eq!(lines.len(), again.len());
    }
}
