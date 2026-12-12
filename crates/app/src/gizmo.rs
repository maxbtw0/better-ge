//! Transform-Gizmo wie im GIANTS Editor: Verschieben (Pfeile, Ebenen), Drehen (Ringe, Blickachsen-Ring),
//! Skalieren (Achsen-Würfel, Mittelpunkt = gleichmäßig). Vier Modi: Alles, Verschieben, Drehen, Skalieren.
//!
//! UI-frei testbar: [`View`] (Projektion), [`GizmoFrame`] (Lage/Größe), [`hit_test`], [`DragState`] (Zieh-Mathematik)
//! und [`apply_op`] (neue lokale Transforms). [`draw`] zeichnet mit dem egui-Painter über das Viewport-Bild.
//!
//! Konventionen: Transforms wie in der i3d (`T · Rz·Ry·Rx · S`, Grad, siehe `scene::math`). Verschieben/Drehen
//! wirken in Weltkoordinaten um den Pivot (Primärauswahl) und werden über die Parent-Weltmatrix in lokale Werte
//! zurückgerechnet. Skalieren ändert immer die lokale `scale` jedes Nodes (Achse i = lokale Komponente i).

use eframe::egui::{self, Color32, Pos2, Stroke};
use render::glam::{Mat3, Mat4, Quat, Vec2, Vec3};
use scene::{NodeId, Transform};
use serde::{Deserialize, Serialize};

use crate::camera::EditorCamera;
use crate::picking::Ray;

mod modal;
pub use modal::{ModalTransform, modal_mode};

/// Gizmo-Radius auf dem Bildschirm (Punkte).
pub const RADIUS_PX: f32 = 90.0;
/// Fangradius für Linien/Ringe (Punkte).
const PICK_PX: f32 = 8.0;

const ARROW_START: f32 = 0.18;
const CONE_BASE: f32 = 0.82;
const CONE_RADIUS: f32 = 0.055;
const SCALE_CUBE_AT: f32 = 1.08;
const SCALE_CUBE_HALF: f32 = 0.035;
const CENTER_HALF: f32 = 0.045;
const PLANE_AT: f32 = 0.38;
const PLANE_HALF: f32 = 0.075;
const VIEW_RING: f32 = 1.12;
const RING_SEGMENTS: usize = 96;
const AXES: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GizmoMode {
    /// Verschieben + Drehen + Skalieren.
    #[default]
    All,
    Translate,
    Rotate,
    Scale,
}

impl GizmoMode {
    pub const ALL: [GizmoMode; 4] = [GizmoMode::All, GizmoMode::Translate, GizmoMode::Rotate, GizmoMode::Scale];

    pub fn label(self) -> &'static str {
        match self {
            GizmoMode::All => "Alles",
            GizmoMode::Translate => "Verschieben",
            GizmoMode::Rotate => "Drehen",
            GizmoMode::Scale => "Skalieren",
        }
    }

    fn shows(self, h: Handle) -> bool {
        match self {
            GizmoMode::All => true,
            GizmoMode::Translate => matches!(h, Handle::Move(_) | Handle::Plane(_)),
            GizmoMode::Rotate => matches!(h, Handle::Rotate(_) | Handle::RotateView),
            GizmoMode::Scale => matches!(h, Handle::Scale(_) | Handle::ScaleUniform),
        }
    }
}

/// Ausrichtung der Gizmo-Achsen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GizmoSpace {
    /// Achsen des (Primär-)Objekts.
    #[default]
    Local,
    World,
}

impl GizmoSpace {
    pub fn label(self) -> &'static str {
        match self {
            GizmoSpace::Local => "Objekt",
            GizmoSpace::World => "Welt",
        }
    }
}

/// Raster beim Ziehen. Die Rastertaste kehrt `enabled` vorübergehend um.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SnapSettings {
    pub enabled: bool,
    /// Meter.
    pub translate: f32,
    /// Grad.
    pub rotate_deg: f32,
    /// Skalierfaktor-Schritt.
    pub scale: f32,
}

impl Default for SnapSettings {
    fn default() -> Self {
        Self { enabled: false, translate: 0.5, rotate_deg: 15.0, scale: 0.1 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GizmoSettings {
    pub mode: GizmoMode,
    pub space: GizmoSpace,
    pub snap: SnapSettings,
}

/// Greifbarer Teil des Gizmos. Achsindex 0 = X, 1 = Y, 2 = Z.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// Verschieben entlang einer Achse.
    Move(usize),
    /// Verschieben in der Ebene senkrecht zur Achse.
    Plane(usize),
    /// Drehen um eine Achse.
    Rotate(usize),
    /// Drehen um die Blickachse (weißer Außenring).
    RotateView,
    /// Skalieren entlang einer Achse.
    Scale(usize),
    /// Gleichmäßig skalieren (Mittelpunkt).
    ScaleUniform,
}

impl Handle {
    /// Reihenfolge bei gleichem Abstand (kleiner = bevorzugt).
    fn priority(self) -> f32 {
        match self {
            Handle::ScaleUniform => 0.0,
            Handle::Scale(_) => 1.0,
            Handle::Move(_) => 2.0,
            Handle::Plane(_) => 3.0,
            Handle::Rotate(_) => 4.0,
            Handle::RotateView => 5.0,
        }
    }
}

// ------------------------------------------------------------------ Projektion

/// Kamera + Viewport-Rechteck (egui-Punkte).
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub view_proj: Mat4,
    pub eye: Vec3,
    pub forward: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub tan_half_fov: f32,
    pub ortho_height: Option<f32>,
    pub rect_min: Vec2,
    pub size: Vec2,
    pub near: f32,
}

impl View {
    pub fn new(cam: &EditorCamera, rect_min: Vec2, size: Vec2) -> View {
        let aspect = size.x / size.y.max(1.0);
        View {
            view_proj: cam.proj(aspect) * cam.view(),
            eye: cam.position,
            forward: cam.forward(),
            right: cam.right(),
            up: cam.up(),
            tan_half_fov: (cam.fov_y * 0.5).tan(),
            ortho_height: cam.orthographic.then_some(cam.ortho_height),
            rect_min,
            size,
            near: cam.near,
        }
    }

    /// Bildschirmposition (Punkte) oder `None` hinter der Kamera.
    pub fn project(&self, p: Vec3) -> Option<Vec2> {
        if (p - self.eye).dot(self.forward) < self.near {
            return None;
        }
        let c = self.view_proj * p.extend(1.0);
        let n = c.truncate() / c.w;
        Some(Vec2::new(self.rect_min.x + (n.x * 0.5 + 0.5) * self.size.x, self.rect_min.y + (0.5 - n.y * 0.5) * self.size.y))
    }

    /// Strahl durch eine Bildschirmposition.
    pub fn ray(&self, pos: Vec2) -> Ray {
        let ndc = Vec2::new((pos.x - self.rect_min.x) / self.size.x * 2.0 - 1.0, 1.0 - (pos.y - self.rect_min.y) / self.size.y * 2.0);
        let aspect = self.size.x / self.size.y.max(1.0);
        if let Some(h) = self.ortho_height {
            let offset = (self.right * ndc.x * aspect + self.up * ndc.y) * (h * 0.5);
            return Ray { origin: self.eye + offset, dir: self.forward };
        }
        let dir = self.forward + self.right * (ndc.x * self.tan_half_fov * aspect) + self.up * (ndc.y * self.tan_half_fov);
        Ray { origin: self.eye, dir: dir.normalize() }
    }

    /// Weltmeter pro Bildschirmpunkt in der Tiefe von `p`.
    pub fn world_per_px(&self, p: Vec3) -> f32 {
        let depth = (p - self.eye).dot(self.forward);
        self.ortho_height.unwrap_or(depth * 2.0 * self.tan_half_fov) / self.size.y.max(1.0)
    }
}

// ------------------------------------------------------------------ Lage

/// Lage des Gizmos: Ursprung (Pivot), orthonormale Achsen (Spalten), Radius in Weltmetern.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GizmoFrame {
    pub origin: Vec3,
    pub axes: Mat3,
    pub radius: f32,
}

impl GizmoFrame {
    /// Aus der Weltmatrix des Pivot-Nodes. `None`, wenn der Pivot hinter/zu nah an der Kamera liegt.
    pub fn new(pivot_world: &Mat4, space: GizmoSpace, view: &View) -> Option<GizmoFrame> {
        let origin = pivot_world.w_axis.truncate();
        let axes = match space {
            GizmoSpace::World => Mat3::IDENTITY,
            GizmoSpace::Local => orthonormal_axes(&Mat3::from_mat4(*pivot_world)),
        };
        let wpp = view.world_per_px(origin);
        if !(wpp > 0.0) || (origin - view.eye).dot(view.forward) < view.near * 2.0 {
            return None;
        }
        Some(GizmoFrame { origin, axes, radius: RADIUS_PX * wpp })
    }

    pub fn axis(&self, i: usize) -> Vec3 {
        self.axes.col(i)
    }

    fn point(&self, local: Vec3) -> Vec3 {
        self.origin + self.axes * (local * self.radius)
    }

    /// Normale der Drehebene eines Rings.
    fn ring_normal(&self, h: Handle, view: &View) -> Vec3 {
        match h {
            Handle::Rotate(i) => self.axis(i),
            _ => (self.origin - view.eye).normalize_or(view.forward),
        }
    }

    /// Zwei Achsen, die den Ring zu `normal` aufspannen.
    fn ring_basis(normal: Vec3) -> (Vec3, Vec3) {
        let u = normal.any_orthonormal_vector();
        (u, normal.cross(u))
    }

    /// Ringpunkte (Welt) mit Sichtbarkeit (vordere Hälfte der Gizmo-Kugel).
    fn ring_points(&self, h: Handle, view: &View) -> Vec<(Vec3, bool)> {
        let n = self.ring_normal(h, view);
        let (u, v) = Self::ring_basis(n);
        let r = if h == Handle::RotateView { VIEW_RING } else { 1.0 } * self.radius;
        let to_eye = view.eye - self.origin;
        let dist = to_eye.length().max(1e-6);
        // Silhouette der Kugel in Perspektive: sichtbar, wo n̂·ê ≥ r/d.
        let limit = (self.radius / dist).min(1.0);
        (0..=RING_SEGMENTS)
            .map(|k| {
                let a = k as f32 / RING_SEGMENTS as f32 * std::f32::consts::TAU;
                let dir = u * a.cos() + v * a.sin();
                let visible = h == Handle::RotateView || dir.dot(to_eye / dist) >= limit - 1e-3;
                (self.origin + dir * r, visible)
            })
            .collect()
    }

    fn plane_corners(&self, normal_axis: usize) -> [Vec3; 4] {
        let (a, b) = other_axes(normal_axis);
        let e = |i: usize| AXES[i];
        let c = (e(a) + e(b)) * PLANE_AT;
        [
            self.point(c + (-e(a) - e(b)) * PLANE_HALF),
            self.point(c + (e(a) - e(b)) * PLANE_HALF),
            self.point(c + (e(a) + e(b)) * PLANE_HALF),
            self.point(c + (-e(a) + e(b)) * PLANE_HALF),
        ]
    }

    fn cube_corners(&self, center: Vec3, half: f32) -> Vec<Vec3> {
        let mut out = Vec::with_capacity(8);
        for x in [-1.0, 1.0] {
            for y in [-1.0, 1.0] {
                for z in [-1.0, 1.0] {
                    out.push(self.point(center + Vec3::new(x, y, z) * half));
                }
            }
        }
        out
    }

    /// Achse steht fast in Blickrichtung → ausblenden.
    fn axis_visible(&self, i: usize, view: &View) -> bool {
        let to = (self.origin - view.eye).normalize_or(view.forward);
        self.axis(i).dot(to).abs() < 0.985
    }

    /// Ebene steht fast seitlich → ausblenden.
    fn plane_visible(&self, i: usize, view: &View) -> bool {
        let to = (self.origin - view.eye).normalize_or(view.forward);
        self.axis(i).dot(to).abs() > 0.2
    }
}

fn other_axes(i: usize) -> (usize, usize) {
    match i {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    }
}

/// Orthonormalisierte Spalten (Gram-Schmidt, Händigkeit wie die Eingabe; entartete Achsen → Welt).
pub fn orthonormal_axes(m: &Mat3) -> Mat3 {
    let x = m.x_axis.try_normalize().unwrap_or(Vec3::X);
    let y0 = m.y_axis - x * m.y_axis.dot(x);
    let y = y0.try_normalize().unwrap_or_else(|| x.any_orthonormal_vector());
    let mut z = x.cross(y);
    if m.z_axis.dot(z) < 0.0 {
        z = -z;
    }
    Mat3::from_cols(x, y, z)
}

// ------------------------------------------------------------------ Trefferprüfung

fn dist_point_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let t = if ab.length_squared() > 1e-9 { ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(a + ab * t)
}

fn dist_polyline(p: Vec2, pts: &[Vec2]) -> f32 {
    pts.windows(2).map(|w| dist_point_segment(p, w[0], w[1])).fold(f32::INFINITY, f32::min)
}

/// Punkt in konvexem Polygon (beliebiger Umlaufsinn).
fn inside_convex(p: Vec2, poly: &[Vec2]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut sign = 0.0f32;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        let c = (b - a).perp_dot(p - a);
        if c.abs() < 1e-9 {
            continue;
        }
        if sign == 0.0 {
            sign = c.signum();
        } else if c.signum() != sign {
            return false;
        }
    }
    true
}

/// 2D-Konvexhülle (Andrew's monotone chain), gegen den Uhrzeigersinn.
fn convex_hull(mut pts: Vec<Vec2>) -> Vec<Vec2> {
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    pts.dedup_by(|a, b| a.distance_squared(*b) < 1e-6);
    if pts.len() < 3 {
        return pts;
    }
    let mut hull: Vec<Vec2> = Vec::with_capacity(pts.len() * 2);
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &Vec2>> = if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in iter {
            while hull.len() >= start + 2 && (hull[hull.len() - 1] - hull[hull.len() - 2]).perp_dot(p - hull[hull.len() - 2]) <= 0.0 {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    hull
}

fn project_all(view: &View, pts: &[Vec3]) -> Option<Vec<Vec2>> {
    pts.iter().map(|&p| view.project(p)).collect()
}

/// Sichtbare Ringstücke (zusammenhängende Läufe) in Bildschirmkoordinaten.
fn ring_runs(frame: &GizmoFrame, h: Handle, view: &View) -> Vec<Vec<Vec2>> {
    let mut runs = Vec::new();
    let mut cur: Vec<Vec2> = Vec::new();
    for (p, vis) in frame.ring_points(h, view) {
        match (vis, view.project(p)) {
            (true, Some(s)) => cur.push(s),
            _ => {
                if cur.len() >= 2 {
                    runs.push(std::mem::take(&mut cur));
                }
                cur.clear();
            }
        }
    }
    if cur.len() >= 2 {
        runs.push(cur);
    }
    runs
}

/// Griff unter dem Mauszeiger (Punkte).
pub fn hit_test(frame: &GizmoFrame, view: &View, mode: GizmoMode, mouse: Vec2) -> Option<Handle> {
    let mut best: Option<(f32, Handle)> = None;
    let mut offer = |d: f32, h: Handle| {
        if d <= PICK_PX && mode.shows(h) {
            let score = d + h.priority() * 0.01;
            if best.is_none_or(|(s, _)| score < s) {
                best = Some((score, h));
            }
        }
    };
    let o = frame.origin;
    for i in 0..3 {
        let a = frame.axis(i);
        if frame.axis_visible(i, view) {
            if mode.shows(Handle::Move(i)) {
                if let (Some(p0), Some(p1)) = (view.project(o + a * frame.radius * ARROW_START), view.project(o + a * frame.radius)) {
                    offer(dist_point_segment(mouse, p0, p1), Handle::Move(i));
                }
            }
            let cube_at = if mode == GizmoMode::Scale { 1.0 } else { SCALE_CUBE_AT };
            if let Some(c) = view.project(o + a * frame.radius * cube_at) {
                let r_px = SCALE_CUBE_HALF * RADIUS_PX * 1.5;
                offer((mouse.distance(c) - r_px).max(0.0), Handle::Scale(i));
                if mode == GizmoMode::Scale {
                    if let Some(p0) = view.project(o + a * frame.radius * ARROW_START) {
                        offer(dist_point_segment(mouse, p0, c), Handle::Scale(i));
                    }
                }
            }
        }
        if frame.plane_visible(i, view) {
            if let Some(poly) = project_all(view, &frame.plane_corners(i)) {
                if inside_convex(mouse, &poly) {
                    offer(0.0, Handle::Plane(i));
                }
            }
        }
        for run in ring_runs(frame, Handle::Rotate(i), view) {
            offer(dist_polyline(mouse, &run), Handle::Rotate(i));
        }
    }
    for run in ring_runs(frame, Handle::RotateView, view) {
        offer(dist_polyline(mouse, &run), Handle::RotateView);
    }
    if let Some(c) = view.project(o) {
        offer((mouse.distance(c) - CENTER_HALF * RADIUS_PX * 1.5).max(0.0), Handle::ScaleUniform);
    }
    best.map(|(_, h)| h)
}

// ------------------------------------------------------------------ Ziehen

/// Ergebnis eines Zieh-Schritts in Weltkoordinaten bzw. lokalen Skalierfaktoren.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Translate(Vec3),
    /// Drehung um `axis` (normalisiert) durch den Pivot, Winkel in Grad.
    Rotate { axis: Vec3, angle_deg: f32 },
    /// Faktoren auf die lokale `scale`.
    Scale(Vec3),
}

/// Startzustand eines Nodes beim Ziehen.
#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub node: NodeId,
    pub start: Transform,
    pub parent_world: Mat4,
}

/// Laufender Zieh-Vorgang.
#[derive(Clone, Debug)]
pub struct DragState {
    pub handle: Handle,
    /// Gizmo-Lage beim Start (bleibt während des Ziehens fest).
    pub frame: GizmoFrame,
    pub targets: Vec<Target>,
    start_mouse: Vec2,
    /// Achsparameter (Move/Scale) bzw. Ebenen-Treffpunkt (Plane) beim Start.
    start_param: f32,
    start_hit: Vec3,
    /// Drehen: Startrichtung in der Ringebene, Ringnormale, Bildschirm-Tangente (Fallback bei streifender Ebene).
    ring_normal: Vec3,
    ring_start_dir: Vec3,
    screen_tangent: Option<Vec2>,
    angle_prev: f32,
    angle_acc: f32,
    /// Zuletzt angewandte Operation (Anzeige).
    pub last_op: Option<Op>,
    /// Mit Rechtsklick/Esc abgebrochen: bis zum Loslassen nichts mehr tun.
    pub cancelled: bool,
}

/// Parameter `s` des Punkts auf der Linie `origin + s·dir`, der dem Strahl am nächsten liegt.
fn closest_on_line(origin: Vec3, dir: Vec3, ray: &Ray) -> Option<f32> {
    let w0 = origin - ray.origin;
    let b = dir.dot(ray.dir);
    let denom = 1.0 - b * b;
    if denom < 1e-5 {
        return None;
    }
    let s = (b * ray.dir.dot(w0) - dir.dot(w0)) / denom;
    Some(s)
}

fn ray_plane(ray: &Ray, origin: Vec3, normal: Vec3) -> Option<Vec3> {
    let d = ray.dir.dot(normal);
    if d.abs() < 1e-6 {
        return None;
    }
    let t = (origin - ray.origin).dot(normal) / d;
    (t > 0.0).then(|| ray.origin + ray.dir * t)
}

fn snap(v: f32, step: f32, on: bool) -> f32 {
    if on && step > 0.0 {
        (v / step).round() * step
    } else {
        v
    }
}

fn wrap_pi(a: f32) -> f32 {
    let t = std::f32::consts::TAU;
    a - t * ((a + std::f32::consts::PI) / t).floor()
}

impl DragState {
    pub fn new(handle: Handle, frame: GizmoFrame, targets: Vec<Target>, view: &View, mouse: Vec2) -> DragState {
        let ray = view.ray(mouse);
        let mut d = DragState {
            handle,
            frame,
            targets,
            start_mouse: mouse,
            start_param: 0.0,
            start_hit: frame.origin,
            ring_normal: Vec3::Z,
            ring_start_dir: Vec3::X,
            screen_tangent: None,
            angle_prev: 0.0,
            angle_acc: 0.0,
            last_op: None,
            cancelled: false,
        };
        match handle {
            Handle::Move(i) | Handle::Scale(i) => {
                d.start_param = closest_on_line(frame.origin, frame.axis(i), &ray).unwrap_or(0.0);
            }
            Handle::Plane(i) => {
                d.start_hit = ray_plane(&ray, frame.origin, frame.axis(i)).unwrap_or(frame.origin);
            }
            Handle::Rotate(_) | Handle::RotateView => {
                let n = frame.ring_normal(handle, view);
                d.ring_normal = n;
                // Griffpunkt: nächster Ringpunkt am Mauszeiger
                let grab = frame
                    .ring_points(handle, view)
                    .into_iter()
                    .filter_map(|(p, _)| Some((p, view.project(p)?)))
                    .min_by(|a, b| a.1.distance(mouse).total_cmp(&b.1.distance(mouse)))
                    .map(|(p, _)| p)
                    .unwrap_or(frame.origin + n.any_orthonormal_vector() * frame.radius);
                let edge_on = ray.dir.dot(n).abs() < 0.2;
                let hit = if edge_on { None } else { ray_plane(&ray, frame.origin, n) };
                match hit.and_then(|h| (h - frame.origin).try_normalize()) {
                    Some(dir) => d.ring_start_dir = dir,
                    None => {
                        d.ring_start_dir = (grab - frame.origin).normalize_or(n.any_orthonormal_vector());
                        let tangent = n.cross(grab - frame.origin).normalize_or_zero() * frame.radius * 0.1;
                        let (g, o) = (view.project(grab), view.project(frame.origin));
                        // Tangente am Griffpunkt; zeigt sie zur Kamera (Ringende von der Seite), senkrecht zur
                        // Bildschirmlinie Mittelpunkt → Griffpunkt ziehen.
                        let along = match (g, view.project(grab + tangent)) {
                            (Some(a), Some(b)) if a.distance(b) > 2.0 => (b - a).try_normalize(),
                            _ => None,
                        };
                        let perp = match (o, g) {
                            (Some(o), Some(g)) => (g - o).perp().try_normalize(),
                            _ => None,
                        };
                        d.screen_tangent = along.or(perp).or(Some(Vec2::X));
                    }
                }
            }
            Handle::ScaleUniform => {}
        }
        d
    }

    /// Operation für die aktuelle Mausposition (relativ zum Start, nicht kumulativ auf den letzten Schritt).
    pub fn update(&mut self, view: &View, mouse: Vec2, snap_settings: &SnapSettings, snap_on: bool) -> Option<Op> {
        let ray = view.ray(mouse);
        let f = &self.frame;
        let op = match self.handle {
            Handle::Move(i) => {
                let s = closest_on_line(f.origin, f.axis(i), &ray)?;
                Op::Translate(f.axis(i) * snap(s - self.start_param, snap_settings.translate, snap_on))
            }
            Handle::Plane(i) => {
                let hit = ray_plane(&ray, f.origin, f.axis(i))?;
                let mut local = f.axes.transpose() * (hit - self.start_hit);
                local[i] = 0.0;
                let local = Vec3::new(
                    snap(local.x, snap_settings.translate, snap_on),
                    snap(local.y, snap_settings.translate, snap_on),
                    snap(local.z, snap_settings.translate, snap_on),
                );
                Op::Translate(f.axes * local)
            }
            Handle::Rotate(_) | Handle::RotateView => {
                let raw = match self.screen_tangent {
                    Some(t) => (mouse - self.start_mouse).dot(t) / RADIUS_PX,
                    None => {
                        let hit = ray_plane(&ray, f.origin, self.ring_normal)?;
                        let v = hit - f.origin;
                        let v0 = self.ring_start_dir;
                        v0.cross(v).dot(self.ring_normal).atan2(v0.dot(v))
                    }
                };
                if self.screen_tangent.is_some() {
                    self.angle_acc = raw;
                } else {
                    self.angle_acc += wrap_pi(raw - self.angle_prev);
                    self.angle_prev = raw;
                }
                Op::Rotate { axis: self.ring_normal, angle_deg: snap(self.angle_acc.to_degrees(), snap_settings.rotate_deg, snap_on) }
            }
            Handle::Scale(i) => {
                let s = closest_on_line(f.origin, f.axis(i), &ray)?;
                let k = snap(1.0 + (s - self.start_param) / f.radius, snap_settings.scale, snap_on).max(0.001);
                let mut v = Vec3::ONE;
                v[i] = k;
                Op::Scale(v)
            }
            Handle::ScaleUniform => {
                let d = mouse - self.start_mouse;
                let k = snap(1.0 + (d.x - d.y) / RADIUS_PX, snap_settings.scale, snap_on).max(0.001);
                Op::Scale(Vec3::splat(k))
            }
        };
        self.last_op = Some(op);
        Some(op)
    }

    /// Aktueller Drehwinkel des Rings (Grad) für die Anzeige.
    fn shown_angle_rad(&self) -> f32 {
        match self.last_op {
            Some(Op::Rotate { angle_deg, .. }) => angle_deg.to_radians(),
            _ => 0.0,
        }
    }
}

/// Euler-Winkel (Grad) von `r`, unter den gleichwertigen Lösungen die zu `reference` nächste (inkl. ±360°).
pub fn euler_near(r: &Mat3, reference: Vec3) -> Vec3 {
    let a = scene::math::euler_xyz_deg(r);
    let b = Vec3::new(a.x + 180.0, 180.0 - a.y, a.z + 180.0);
    let unwrap = |v: Vec3| {
        Vec3::new(
            v.x + ((reference.x - v.x) / 360.0).round() * 360.0,
            v.y + ((reference.y - v.y) / 360.0).round() * 360.0,
            v.z + ((reference.z - v.z) / 360.0).round() * 360.0,
        )
    };
    let (a, b) = (unwrap(a), unwrap(b));
    let cost = |v: Vec3| (v - reference).abs().element_sum();
    if cost(b) < cost(a) - 1e-3 {
        b
    } else {
        a
    }
}

/// Werte, die sich nur durch Rundungsrauschen geändert haben, behalten ihren Startwert (bleibt in der i3d
/// unverändert stehen).
fn keep_unchanged(new: Vec3, start: Vec3, eps: f32) -> Vec3 {
    let k = |n: f32, s: f32| if (n - s).abs() <= eps * (1.0 + s.abs()) { s } else { n };
    Vec3::new(k(new.x, start.x), k(new.y, start.y), k(new.z, start.z))
}

/// Neue lokale Transforms aller Ziele für `op`.
pub fn apply_op(op: Op, frame: &GizmoFrame, targets: &[Target]) -> Vec<(NodeId, Transform)> {
    targets
        .iter()
        .map(|t| {
            let parent_inv = t.parent_world.inverse();
            let mut out = t.start;
            match op {
                Op::Translate(w) => {
                    out.translation = keep_unchanged(t.start.translation + parent_inv.transform_vector3(w), t.start.translation, 1e-6);
                }
                Op::Rotate { axis, angle_deg } => {
                    let q = Quat::from_axis_angle(axis, angle_deg.to_radians());
                    let d = Mat4::from_translation(frame.origin) * Mat4::from_quat(q) * Mat4::from_translation(-frame.origin);
                    let new_local = parent_inv * d * t.parent_world * t.start.matrix();
                    // Drehanteil: (P⁻¹·D·P)·R0, orthonormalisiert (nicht-uniform skalierte Parents erzeugen Scherung)
                    let p3 = Mat3::from_mat4(t.parent_world);
                    let q3 = p3.inverse() * Mat3::from_quat(q) * p3;
                    let r = orthonormal_axes(&(q3 * scene::math::rotation_matrix(t.start.rotation_deg)));
                    let r = if r.determinant() < 0.0 { Mat3::from_cols(r.x_axis, r.y_axis, -r.z_axis) } else { r };
                    let euler = euler_near(&r, t.start.rotation_deg);
                    out.rotation_deg = keep_unchanged(euler, t.start.rotation_deg, 1e-5);
                    out.translation = keep_unchanged(new_local.w_axis.truncate(), t.start.translation, 1e-5);
                }
                Op::Scale(k) => {
                    out.scale = t.start.scale * k;
                }
            }
            (t.node, out)
        })
        .collect()
}

/// Zahl mit deutschem Dezimalkomma, ohne überflüssige Nullen.
pub fn fmt_num(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.replace('.', ",")
}

/// Anzeige-Text der laufenden Operation („X +1,250 m“, „37,5°“, „× 1,20“).
pub fn op_label(handle: Handle, op: Op, frame: &GizmoFrame) -> String {
    let num = |v: f32, prec: usize| format!("{v:+.prec$}").replace('.', ",");
    const AX: [&str; 3] = ["X", "Y", "Z"];
    match (handle, op) {
        (Handle::Move(i), Op::Translate(w)) => format!("{} {} m", AX[i], num(w.dot(frame.axis(i)), 3)),
        (_, Op::Translate(w)) => format!("Δ {} m", num(w.length(), 3).trim_start_matches('+')),
        (_, Op::Rotate { angle_deg, .. }) => format!("{}°", num(angle_deg, 1)),
        (Handle::Scale(i), Op::Scale(k)) => format!("{} × {}", AX[i], format!("{:.3}", k[i]).replace('.', ",")),
        (_, Op::Scale(k)) => format!("× {}", format!("{:.3}", k.x).replace('.', ",")),
    }
}

// ------------------------------------------------------------------ Auswahl

/// Weltmatrix des Pivots (Primärauswahl, sonst der letzte ausgewählte Scene-Node).
pub fn pivot_world(map: &scene::MapDocument) -> Option<Mat4> {
    let sel = &map.selection;
    sel.primary()
        .and_then(|n| map.world_matrix(n))
        .or_else(|| sel.nodes().iter().rev().find_map(|&n| map.world_matrix(n)))
}

/// Ziele eines Zieh-Vorgangs: ausgewählte Scene-Nodes ohne ausgewählten Vorfahren (sonst doppelt bewegt).
pub fn targets(map: &scene::MapDocument) -> Vec<Target> {
    let sel = &map.selection;
    sel.nodes()
        .iter()
        .copied()
        .filter(|&n| map.world_matrix(n).is_some())
        .filter(|&n| {
            let mut p = map.parent(n);
            while let Some(a) = p {
                if sel.contains(a) {
                    return false;
                }
                p = map.parent(a);
            }
            true
        })
        .map(|n| Target {
            node: n,
            start: map.local_transform(n),
            parent_world: map.parent(n).and_then(|p| map.world_matrix(p)).unwrap_or(Mat4::IDENTITY),
        })
        .collect()
}

// ------------------------------------------------------------------ Zeichnen

const COL_AXIS: [Color32; 3] = [Color32::from_rgb(232, 84, 84), Color32::from_rgb(110, 214, 96), Color32::from_rgb(96, 120, 246)];
const COL_ACTIVE: Color32 = Color32::from_rgb(255, 226, 60);
const COL_VIEW_RING: Color32 = Color32::from_rgb(232, 232, 232);
const COL_CENTER: Color32 = Color32::from_rgb(124, 222, 232);

enum Prim {
    Line(Vec<Pos2>, Stroke),
    Fill(Vec<Pos2>, Color32),
}

fn pos(v: Vec2) -> Pos2 {
    Pos2::new(v.x, v.y)
}

/// Zeichnet das Gizmo. `active` = gezogener Griff (sonst `hovered`) wird gelb.
pub fn draw(painter: &egui::Painter, frame: &GizmoFrame, view: &View, mode: GizmoMode, hovered: Option<Handle>, drag: Option<&DragState>) {
    let highlight = drag.map(|d| d.handle).or(hovered);
    let color = |h: Handle, base: Color32| if highlight == Some(h) { COL_ACTIVE } else { base };
    let depth = |p: Vec3| (p - view.eye).dot(view.forward);
    let o = frame.origin;
    let od = depth(o);
    let mut prims: Vec<(f32, Prim)> = Vec::new();
    let line_w = 1.6;

    // Ringe zuerst (liegen „hinten“)
    if mode.shows(Handle::RotateView) {
        for run in ring_runs(frame, Handle::RotateView, view) {
            let c = color(Handle::RotateView, COL_VIEW_RING);
            prims.push((od + frame.radius * 2.0, Prim::Line(run.into_iter().map(pos).collect(), Stroke::new(line_w, c))));
        }
    }
    for i in 0..3 {
        let h = Handle::Rotate(i);
        if !mode.shows(h) {
            continue;
        }
        for run in ring_runs(frame, h, view) {
            prims.push((od + frame.radius * 1.5, Prim::Line(run.into_iter().map(pos).collect(), Stroke::new(line_w, color(h, COL_AXIS[i])))));
        }
    }

    for i in 0..3 {
        let a = frame.axis(i);
        // Ebenen
        if mode.shows(Handle::Plane(i)) && frame.plane_visible(i, view) {
            let corners = frame.plane_corners(i);
            if let Some(poly) = project_all(view, &corners) {
                let c = color(Handle::Plane(i), COL_AXIS[i]);
                let c = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), if highlight == Some(Handle::Plane(i)) { 230 } else { 170 });
                let center = corners.iter().copied().sum::<Vec3>() / 4.0;
                prims.push((depth(center), Prim::Fill(poly.into_iter().map(pos).collect(), c)));
            }
        }
        if !frame.axis_visible(i, view) {
            continue;
        }
        // Pfeile
        if mode.shows(Handle::Move(i)) {
            let c = color(Handle::Move(i), COL_AXIS[i]);
            let p0 = o + a * frame.radius * ARROW_START.min(0.05);
            let p1 = o + a * frame.radius * CONE_BASE;
            if let (Some(s0), Some(s1)) = (view.project(p0), view.project(p1)) {
                prims.push((depth((p0 + p1) * 0.5), Prim::Line(vec![pos(s0), pos(s1)], Stroke::new(line_w, c))));
            }
            let (u, v) = GizmoFrame::ring_basis(a);
            let mut cone: Vec<Vec3> = (0..12)
                .map(|k| {
                    let t = k as f32 / 12.0 * std::f32::consts::TAU;
                    p1 + (u * t.cos() + v * t.sin()) * frame.radius * CONE_RADIUS
                })
                .collect();
            let tip = o + a * frame.radius;
            cone.push(tip);
            if let Some(s) = project_all(view, &cone) {
                prims.push((depth((p1 + tip) * 0.5), Prim::Fill(convex_hull(s).into_iter().map(pos).collect(), c)));
            }
        }
        // Skalier-Würfel
        if mode.shows(Handle::Scale(i)) {
            let c = color(Handle::Scale(i), COL_AXIS[i]);
            let at = if mode == GizmoMode::Scale { 1.0 } else { SCALE_CUBE_AT };
            if mode == GizmoMode::Scale {
                if let (Some(s0), Some(s1)) = (view.project(o), view.project(o + a * frame.radius * at)) {
                    prims.push((depth(o + a * frame.radius * 0.5), Prim::Line(vec![pos(s0), pos(s1)], Stroke::new(line_w, c))));
                }
            }
            let center = AXES[i] * at;
            if let Some(s) = project_all(view, &frame.cube_corners(center, SCALE_CUBE_HALF)) {
                prims.push((depth(frame.point(center)), Prim::Fill(convex_hull(s).into_iter().map(pos).collect(), c)));
            }
        }
    }
    // Mittelpunkt
    if mode.shows(Handle::ScaleUniform) {
        if let Some(s) = project_all(view, &frame.cube_corners(Vec3::ZERO, CENTER_HALF)) {
            prims.push((od - frame.radius, Prim::Fill(convex_hull(s).into_iter().map(pos).collect(), color(Handle::ScaleUniform, COL_CENTER))));
        }
    }
    // Drehsektor: Linien vom Mittelpunkt zum Start- und aktuellen Winkel
    if let Some(d) = drag.filter(|d| matches!(d.handle, Handle::Rotate(_) | Handle::RotateView) && !d.cancelled) {
        let r = if d.handle == Handle::RotateView { VIEW_RING } else { 1.0 } * frame.radius;
        let start = d.ring_start_dir;
        let cur = Quat::from_axis_angle(d.ring_normal, d.shown_angle_rad()) * start;
        for dir in [start, cur] {
            if let (Some(s0), Some(s1)) = (view.project(o), view.project(o + dir * r)) {
                prims.push((od - frame.radius * 2.0, Prim::Line(vec![pos(s0), pos(s1)], Stroke::new(1.2, COL_ACTIVE))));
            }
        }
    }

    prims.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, p) in prims {
        match p {
            Prim::Line(pts, stroke) => {
                painter.add(egui::Shape::line(pts, stroke));
            }
            Prim::Fill(pts, fill) => {
                if pts.len() >= 3 {
                    painter.add(egui::Shape::convex_polygon(pts, fill, Stroke::NONE));
                }
            }
        }
    }
}

// ------------------------------------------------------------------ Tests

#[cfg(test)]
mod tests {
    use super::*;
    use scene::math::rotation_matrix;

    fn view_looking_at(eye: Vec3, target: Vec3) -> View {
        let mut cam = EditorCamera::default();
        cam.look_at(eye, target);
        View::new(&cam, Vec2::ZERO, Vec2::new(1000.0, 800.0))
    }

    fn frame_at(view: &View, world: Mat4, space: GizmoSpace) -> GizmoFrame {
        GizmoFrame::new(&world, space, view).expect("gizmo in front of camera")
    }

    fn target(node: u32, start: Transform, parent_world: Mat4) -> Target {
        Target { node: NodeId::from_index(node as usize), start, parent_world }
    }

    fn approx(a: Vec3, b: Vec3, eps: f32) -> bool {
        (a - b).abs().max_element() <= eps
    }

    fn drag(handle: Handle, frame: GizmoFrame, view: &View, from: Vec2, to: Vec2) -> Op {
        let mut d = DragState::new(handle, frame, Vec::new(), view, from);
        // Zwischenschritte, damit die Winkel-Akkumulation wie beim echten Ziehen läuft
        let mut op = None;
        for k in 1..=10 {
            let p = from + (to - from) * (k as f32 / 10.0);
            op = d.update(view, p, &SnapSettings::default(), false).or(op);
        }
        op.expect("op")
    }

    #[test]
    fn projection_and_ray_are_inverse() {
        let view = view_looking_at(Vec3::new(10.0, 5.0, 20.0), Vec3::ZERO);
        let p = Vec3::new(1.0, 2.0, -3.0);
        let s = view.project(p).unwrap();
        let ray = view.ray(s);
        let closest = ray.origin + ray.dir * (p - ray.origin).dot(ray.dir);
        assert!(closest.distance(p) < 1e-3, "{closest} vs {p}");
    }

    #[test]
    fn gizmo_has_constant_screen_size() {
        let view = view_looking_at(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO);
        let f = frame_at(&view, Mat4::IDENTITY, GizmoSpace::World);
        let c = view.project(f.origin).unwrap();
        let tip = view.project(f.origin + Vec3::X * f.radius).unwrap();
        assert!((tip.distance(c) - RADIUS_PX).abs() < 0.5, "{}", tip.distance(c));
        // doppelte Entfernung → doppelter Weltradius
        let far = view_looking_at(Vec3::new(0.0, 0.0, 20.0), Vec3::ZERO);
        let f2 = frame_at(&far, Mat4::IDENTITY, GizmoSpace::World);
        assert!((f2.radius / f.radius - 2.0).abs() < 1e-3);
    }

    #[test]
    fn local_space_follows_object_rotation() {
        let view = view_looking_at(Vec3::new(10.0, 10.0, 10.0), Vec3::ZERO);
        let w = Transform { rotation_deg: Vec3::new(0.0, 90.0, 0.0), scale: Vec3::new(2.0, 3.0, 4.0), ..Default::default() }.matrix();
        let f = frame_at(&view, w, GizmoSpace::Local);
        assert!(approx(f.axis(0), Vec3::new(0.0, 0.0, -1.0), 1e-5), "{}", f.axis(0));
        assert!(approx(f.axis(1), Vec3::Y, 1e-5));
        let fw = frame_at(&view, w, GizmoSpace::World);
        assert_eq!(fw.axes, Mat3::IDENTITY);
    }

    #[test]
    fn hit_test_finds_each_handle() {
        let view = view_looking_at(Vec3::new(6.0, 5.0, 8.0), Vec3::ZERO);
        let f = frame_at(&view, Mat4::IDENTITY, GizmoSpace::World);
        let at = |p: Vec3| view.project(p).unwrap();
        let mode = GizmoMode::All;
        assert_eq!(hit_test(&f, &view, mode, at(f.origin)), Some(Handle::ScaleUniform));
        assert_eq!(hit_test(&f, &view, mode, at(Vec3::Y * f.radius * 0.6)), Some(Handle::Move(1)));
        assert_eq!(hit_test(&f, &view, mode, at(Vec3::X * f.radius * SCALE_CUBE_AT)), Some(Handle::Scale(0)));
        assert_eq!(hit_test(&f, &view, mode, at((Vec3::X + Vec3::Z) * f.radius * PLANE_AT)), Some(Handle::Plane(1)));
        // Ring um Y an einer sichtbaren Stelle (zur Kamera hin), 45° zwischen X und Z
        let ring_y = (Vec3::X + Vec3::Z).normalize() * f.radius;
        assert_eq!(hit_test(&f, &view, mode, at(ring_y)), Some(Handle::Rotate(1)));
        // weit weg: nichts
        assert_eq!(hit_test(&f, &view, mode, Vec2::new(5.0, 5.0)), None);
        // Modus filtert: im Drehmodus kein Pfeil
        assert_ne!(hit_test(&f, &view, GizmoMode::Rotate, at(Vec3::Y * f.radius * 0.6)), Some(Handle::Move(1)));
        assert_eq!(hit_test(&f, &view, GizmoMode::Translate, at(f.origin)), None);
    }

    #[test]
    fn ring_back_half_is_not_hittable() {
        let view = view_looking_at(Vec3::new(0.0, 10.0, 0.001), Vec3::ZERO);
        let f = frame_at(&view, Mat4::IDENTITY, GizmoSpace::World);
        // Von oben: Ring um X liegt in der YZ-Ebene; der Punkt bei −Y (unter der Kugel) ist verdeckt
        let pts = f.ring_points(Handle::Rotate(0), &view);
        let below = pts.iter().find(|(p, _)| p.y < -0.99 * f.radius).unwrap();
        assert!(!below.1);
        let above = pts.iter().find(|(p, _)| p.y > 0.99 * f.radius).unwrap();
        assert!(above.1);
    }

    #[test]
    fn move_axis_follows_mouse_exactly() {
        let view = view_looking_at(Vec3::new(5.0, 4.0, 12.0), Vec3::ZERO);
        let f = frame_at(&view, Mat4::IDENTITY, GizmoSpace::World);
        let from = view.project(Vec3::X * f.radius * 0.5).unwrap();
        let to = view.project(Vec3::new(f.radius * 0.5 + 2.0, 0.0, 0.0)).unwrap();
        let op = drag(Handle::Move(0), f, &view, from, to);
        match op {
            Op::Translate(w) => assert!(approx(w, Vec3::new(2.0, 0.0, 0.0), 1e-3), "{w}"),
            _ => panic!("{op:?}"),
        }
    }

    #[test]
    fn move_plane_stays_in_plane_and_snaps() {
        let view = view_looking_at(Vec3::new(3.0, 10.0, 6.0), Vec3::ZERO);
        let f = frame_at(&view, Mat4::IDENTITY, GizmoSpace::World);
        let start = Vec3::new(0.5, 0.0, 0.5) * f.radius;
        let from = view.project(start).unwrap();
        let to = view.project(start + Vec3::new(1.26, 0.0, -0.74)).unwrap();
        let mut d = DragState::new(Handle::Plane(1), f, Vec::new(), &view, from);
        let op = d.update(&view, to, &SnapSettings::default(), false).unwrap();
        let Op::Translate(w) = op else { panic!() };
        assert!(approx(w, Vec3::new(1.26, 0.0, -0.74), 1e-3), "{w}");
        let op = d.update(&view, to, &SnapSettings::default(), true).unwrap();
        assert_eq!(op, Op::Translate(Vec3::new(1.5, 0.0, -0.5)));
    }

    #[test]
    fn rotate_ring_accumulates_past_180_degrees() {
        let view = view_looking_at(Vec3::new(0.0, 10.0, 0.001), Vec3::ZERO);
        let f = frame_at(&view, Mat4::IDENTITY, GizmoSpace::World);
        let ring = |deg: f32| {
            let a = deg.to_radians();
            view.project(Vec3::new(a.cos(), 0.0, -a.sin()) * f.radius).unwrap()
        };
        let mut d = DragState::new(Handle::Rotate(1), f, Vec::new(), &view, ring(0.0));
        let mut op = None;
        for k in 1..=27 {
            op = d.update(&view, ring(k as f32 * 10.0), &SnapSettings::default(), false);
        }
        // Rotation um +Y: X dreht Richtung −Z → +270°
        let Some(Op::Rotate { axis, angle_deg }) = op else { panic!("{op:?}") };
        assert!(approx(axis, Vec3::Y, 1e-5));
        assert!((angle_deg - 270.0).abs() < 0.5, "{angle_deg}");
        let snapped = d.update(&view, ring(272.0), &SnapSettings::default(), true);
        assert_eq!(snapped, Some(Op::Rotate { axis: Vec3::Y, angle_deg: 270.0 }));
    }

    #[test]
    fn rotate_edge_on_ring_uses_screen_tangent() {
        // Blick genau entlang der Ringebene von Y: Ring ist eine Linie
        let view = view_looking_at(Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO);
        let f = frame_at(&view, Mat4::IDENTITY, GizmoSpace::World);
        let grab = view.project(Vec3::new(0.0, 0.0, f.radius)).unwrap();
        let mut d = DragState::new(Handle::Rotate(1), f, Vec::new(), &view, grab);
        assert!(d.screen_tangent.is_some());
        let op = d.update(&view, grab + Vec2::new(0.0, RADIUS_PX * 0.5), &SnapSettings::default(), false);
        let Some(Op::Rotate { angle_deg, .. }) = op else { panic!() };
        assert!(angle_deg.abs() > 10.0, "{angle_deg}");
    }

    #[test]
    fn scale_axis_and_uniform() {
        let view = view_looking_at(Vec3::new(5.0, 4.0, 12.0), Vec3::ZERO);
        let f = frame_at(&view, Mat4::IDENTITY, GizmoSpace::World);
        let from = view.project(Vec3::X * f.radius).unwrap();
        let to = view.project(Vec3::X * f.radius * 1.5).unwrap();
        let Op::Scale(k) = drag(Handle::Scale(0), f, &view, from, to) else { panic!() };
        assert!(approx(k, Vec3::new(1.5, 1.0, 1.0), 1e-3), "{k}");
        let c = view.project(Vec3::ZERO).unwrap();
        let Op::Scale(k) = drag(Handle::ScaleUniform, f, &view, c, c + Vec2::new(RADIUS_PX, 0.0)) else { panic!() };
        assert!(approx(k, Vec3::splat(2.0), 1e-4), "{k}");
    }

    #[test]
    fn euler_near_keeps_continuity() {
        for start in [Vec3::new(10.0, 20.0, 30.0), Vec3::new(170.0, 80.0, -170.0), Vec3::new(0.0, 180.0, 0.0), Vec3::new(400.0, 0.0, 0.0)] {
            let r = rotation_matrix(start);
            let e = euler_near(&r, start);
            assert!(approx(e, start, 1e-3), "{start} → {e}");
        }
        // gleichwertige Lösung: (x+180, 180−y, z+180)
        let a = Vec3::new(30.0, 40.0, 50.0);
        let b = Vec3::new(210.0, 140.0, 230.0);
        assert!((rotation_matrix(a) - rotation_matrix(b)).abs().to_cols_array().iter().all(|v| *v < 1e-5));
        assert!(approx(euler_near(&rotation_matrix(a), b), b, 1e-3));
    }

    #[test]
    fn translate_in_rotated_scaled_parent() {
        let parent = Transform { translation: Vec3::new(100.0, 0.0, 0.0), rotation_deg: Vec3::new(0.0, 90.0, 0.0), scale: Vec3::splat(2.0) }.matrix();
        let start = Transform { translation: Vec3::new(1.0, 2.0, 3.0), rotation_deg: Vec3::new(12.345678, 0.0, 0.0), scale: Vec3::ONE };
        let view = view_looking_at(Vec3::new(120.0, 20.0, 20.0), Vec3::new(100.0, 0.0, 0.0));
        let f = frame_at(&view, parent * start.matrix(), GizmoSpace::World);
        let out = apply_op(Op::Translate(Vec3::new(4.0, 0.0, 0.0)), &f, &[target(1, start, parent)]);
        let (_, t) = out[0];
        let world_before = (parent * start.matrix()).w_axis.truncate();
        let world_after = (parent * t.matrix()).w_axis.truncate();
        assert!(approx(world_after - world_before, Vec3::new(4.0, 0.0, 0.0), 1e-4));
        assert_eq!(t.rotation_deg, start.rotation_deg, "rotation untouched (exact)");
        assert_eq!(t.translation.y, start.translation.y, "unchanged component kept exactly");
    }

    #[test]
    fn rotate_about_local_axis_changes_only_that_euler_angle() {
        let start = Transform { translation: Vec3::new(5.0, 1.0, -2.0), rotation_deg: Vec3::new(10.0, 25.0, -40.0), scale: Vec3::new(1.0, 2.0, 1.0) };
        let parent = Mat4::IDENTITY;
        let view = view_looking_at(Vec3::new(15.0, 10.0, 10.0), start.translation);
        let f = frame_at(&view, start.matrix(), GizmoSpace::Local);
        // R = Rz·Ry·Rx: Drehen um die lokale X-Achse addiert genau auf rotX
        let out = apply_op(Op::Rotate { axis: f.axis(0), angle_deg: 30.0 }, &f, &[target(1, start, parent)]);
        let (_, t) = out[0];
        assert!(approx(t.rotation_deg, Vec3::new(40.0, 25.0, -40.0), 1e-3), "{}", t.rotation_deg);
        assert_eq!(t.rotation_deg.y, 25.0);
        assert_eq!(t.rotation_deg.z, -40.0);
        assert_eq!(t.translation, start.translation, "pivot = own origin → translation unchanged");
        assert_eq!(t.scale, start.scale);
    }

    #[test]
    fn rotate_multi_selection_orbits_around_pivot() {
        let pivot = Transform { translation: Vec3::ZERO, ..Default::default() };
        let other = Transform { translation: Vec3::new(2.0, 0.0, 0.0), ..Default::default() };
        let view = view_looking_at(Vec3::new(5.0, 10.0, 5.0), Vec3::ZERO);
        let f = frame_at(&view, pivot.matrix(), GizmoSpace::World);
        let out = apply_op(Op::Rotate { axis: Vec3::Y, angle_deg: 90.0 }, &f, &[target(1, pivot, Mat4::IDENTITY), target(2, other, Mat4::IDENTITY)]);
        assert_eq!(out[0].1.translation, Vec3::ZERO);
        assert!(approx(out[1].1.translation, Vec3::new(0.0, 0.0, -2.0), 1e-5), "{}", out[1].1.translation);
        assert!(approx(out[1].1.rotation_deg, Vec3::new(0.0, 90.0, 0.0), 1e-3), "{}", out[1].1.rotation_deg);
    }

    #[test]
    fn scale_multiplies_local_scale() {
        let start = Transform { scale: Vec3::new(2.0, 1.0, 0.5), ..Default::default() };
        let view = view_looking_at(Vec3::new(5.0, 5.0, 5.0), Vec3::ZERO);
        let f = frame_at(&view, start.matrix(), GizmoSpace::Local);
        let out = apply_op(Op::Scale(Vec3::new(1.5, 1.0, 1.0)), &f, &[target(1, start, Mat4::IDENTITY)]);
        assert_eq!(out[0].1.scale, Vec3::new(3.0, 1.0, 0.5));
    }

    #[test]
    fn convex_hull_and_inside() {
        let h = convex_hull(vec![Vec2::ZERO, Vec2::new(2.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(2.0, 2.0), Vec2::new(0.0, 2.0)]);
        assert_eq!(h.len(), 4);
        assert!(inside_convex(Vec2::new(1.0, 1.5), &h));
        assert!(!inside_convex(Vec2::new(3.0, 1.0), &h));
    }

    #[test]
    fn labels_use_german_decimals() {
        let view = view_looking_at(Vec3::new(5.0, 5.0, 5.0), Vec3::ZERO);
        let f = frame_at(&view, Mat4::IDENTITY, GizmoSpace::World);
        assert_eq!(op_label(Handle::Move(0), Op::Translate(Vec3::new(1.25, 0.0, 0.0)), &f), "X +1,250 m");
        assert_eq!(op_label(Handle::Rotate(1), Op::Rotate { axis: Vec3::Y, angle_deg: -37.5 }, &f), "-37,5°");
        assert_eq!(op_label(Handle::ScaleUniform, Op::Scale(Vec3::splat(1.2)), &f), "× 1,200");
    }
}
