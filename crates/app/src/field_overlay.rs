//! Field Toolkit im Viewport: Overlay (Feld-Polygone, 3-m-Sicherheitsrand, Namen, Farmlands) und der
//! Zeichenmodus (Punkte per Klick aufs Terrain, Doppelklick/Enter schließt, Node automatisch in die Mitte).
//! Gezeichnet wird ohne Tiefentest über das Bild (wie das GE-Debug-Rendering).

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Shape, Stroke};
use render::glam::{Vec2, Vec3};
use render::terrain::TerrainData;
use scene::fields::geom;
use scene::fields::paint::{sample, TerrainFrame, FARMLAND_LAYER};

use crate::gizmo::View;
use crate::panels::OpenMap;
use crate::picking::Ray;

/// Darstellungs- und Werkzeugzustand (Teil des Viewport-Zustands).
#[derive(Default)]
pub struct FieldViewState {
    /// Field Toolkit ist offen (sonst kein Overlay, wie das GE-Debug-Rendering).
    pub toolkit_open: bool,
    pub show_fields: bool,
    pub show_safety_frame: bool,
    pub show_farmlands: bool,
    /// Zeichenmodus aktiv.
    pub draw: Option<DrawMode>,
    /// Zuletzt erzeugtes Feld (für die Meldung im Toolkit-Fenster).
    pub created: Option<scene::NodeId>,
    /// Vorschau umgewandelter FS19/FS22-Felder.
    pub convert: crate::panels::field_convert::ConvertState,
    cache: Option<Cache>,
}

#[derive(Default)]
pub struct DrawMode {
    /// Gesetzte Punkte (Welt, auf dem Terrain).
    pub points: Vec<Vec3>,
    /// Terrainpunkt unter dem Mauszeiger.
    pub hover: Option<Vec3>,
}

struct FieldShape {
    node: scene::NodeId,
    point_nodes: Vec<scene::NodeId>,
    name: String,
    selected: bool,
    ha: f32,
    label: Option<Vec3>,
    /// Kanten-Polylinie auf dem Terrain (geschlossen, unterteilt).
    outline: Vec<Vec3>,
    points: Vec<Vec3>,
    triangles: Vec<[Vec3; 3]>,
    frame: Vec<[Vec3; 4]>,
    color: Color32,
}

struct Cache {
    revision: (u64, u64),
    selection: Vec<scene::NodeId>,
    fields: Vec<FieldShape>,
    frame: Option<TerrainFrame>,
}

/// Fangradius für Polygonpunkte (Bildschirmpunkte).
const POINT_PICK_PX: f32 = 8.0;
/// Halbe Größe der klickbaren Fläche um das Feld-Label (zwei Textzeilen).
const LABEL_PICK_HALF: Vec2 = Vec2::new(40.0, 17.0);

/// Höhe auf dem Terrain (+ Versatz) mit Fallback.
fn h(t: Option<&TerrainData>, x: f32, z: f32, fallback: f32) -> f32 {
    t.and_then(|t| t.height_at_world(x, z)).unwrap_or(fallback)
}

/// Deterministische Farbe je Feldindex (GE: zufällig).
fn field_color(i: usize) -> Color32 {
    let hue = (i as f32 * 0.618_034).fract();
    let c = egui::ecolor::Hsva::new(hue, 0.65, 0.95, 1.0);
    Color32::from(c)
}

/// GE-Farbe eines Farmlands (`0,25 + (id·137 mod 256)/255·0,75`, 149, 163).
pub fn farmland_color(id: u32) -> Color32 {
    let c = |k: u32| (255.0 * (0.25 + ((id * k) % 256) as f32 / 255.0 * 0.75)) as u8;
    Color32::from_rgb(c(137), c(149), c(163))
}

/// Schnittpunkt eines Strahls mit dem Terrain (Ray Marching + Bisektion).
pub fn ray_terrain(t: &TerrainData, ray: &Ray) -> Option<Vec3> {
    let above = |p: Vec3| t.height_at_world(p.x, p.z).map(|hh| p.y - hh);
    let mut prev_t = 0.0f32;
    let mut prev = above(ray.origin);
    let mut s = 0.0f32;
    while s < 20_000.0 {
        let step = (s * 0.01).clamp(0.25, 25.0);
        s += step;
        let p = ray.origin + ray.dir * s;
        let cur = above(p);
        if let (Some(a), Some(b)) = (prev, cur) {
            if a > 0.0 && b <= 0.0 {
                let (mut lo, mut hi) = (prev_t, s);
                for _ in 0..30 {
                    let mid = 0.5 * (lo + hi);
                    if above(ray.origin + ray.dir * mid).is_some_and(|d| d > 0.0) {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let q = ray.origin + ray.dir * hi;
                return Some(Vec3::new(q.x, h(Some(t), q.x, q.z, q.y), q.z));
            }
        }
        prev = cur;
        prev_t = s;
    }
    None
}

/// Polylinie a→b auf dem Terrain, alle ~`step` m ein Punkt (+ `lift` m).
pub fn drape(t: Option<&TerrainData>, a: Vec3, b: Vec3, step: f32, lift: f32, out: &mut Vec<Vec3>) {
    let len = Vec2::new(b.x - a.x, b.z - a.z).length();
    let n = ((len / step).ceil() as usize).clamp(1, 400);
    for i in 0..n {
        let p = a.lerp(b, i as f32 / n as f32);
        out.push(Vec3::new(p.x, h(t, p.x, p.z, p.y) + lift, p.z));
    }
}

/// Ändert sich, wenn Felder bearbeitet oder bewegt wurden. Das Verschieben anderer Objekte zählt nicht.
pub fn fields_revision(map: &scene::MapDocument) -> (u64, u64) {
    (map.node_revision(), map.fields_root().map_or(0, |n| map.subtree_revision(n)))
}

impl FieldViewState {
    /// Standard: Felder mit Sicherheitsrand sichtbar.
    pub fn new() -> Self {
        Self { show_fields: true, show_safety_frame: true, ..Default::default() }
    }

    pub fn invalidate(&mut self) {
        self.cache = None;
    }

    /// Die Feldpolygone bleiben beim Formen unverändert. Nur betroffene
    /// Stützpunkte der bereits triangulierten Anzeige neu auflegen.
    pub fn refresh_heights(&mut self, t: &TerrainData, [x, z, w, h]: [usize; 4]) {
        let Some(cache) = &mut self.cache else { return };
        let inv = t.model.inverse();
        let refresh = |p: &mut Vec3, lift: f32| {
            let local = inv.transform_point3(Vec3::new(p.x, 0.0, p.z));
            let u = local.x / t.units_per_pixel + (t.width - 1) as f32 * 0.5;
            let v = local.z / t.units_per_pixel + (t.height - 1) as f32 * 0.5;
            if u + 1.0 > x as f32 && u < (x + w) as f32 && v + 1.0 > z as f32 && v < (z + h) as f32 {
                if let Some(y) = t.height_at_local(local.x, local.z) {
                    p.y = t.model.transform_point3(Vec3::new(local.x, y, local.z)).y + lift;
                }
            }
        };
        for f in &mut cache.fields {
            for p in &mut f.outline { refresh(p, 0.15); }
            for p in f.label.iter_mut().chain(f.triangles.iter_mut().flatten()).chain(f.frame.iter_mut().flatten()) {
                refresh(p, 0.1);
            }
        }
    }

    fn rebuild(&mut self, o: &OpenMap) {
        let rev = fields_revision(&o.map);
        let sel = o.map.selection.nodes().to_vec();
        if self.cache.as_ref().is_some_and(|c| c.revision == rev && c.selection == sel) {
            return;
        }
        let t = o.terrain.as_deref();
        let set = o.map.field_set();
        let selected_fields: Vec<scene::NodeId> = o.map.fields_of(&sel);
        let fields = set
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let pts: Vec<Vec3> = f.points.iter().map(|p| p.world).collect();
                let xz = f.polygon_xz();
                let mut outline = Vec::new();
                for k in 0..pts.len() {
                    drape(t, pts[k], pts[(k + 1) % pts.len()], 4.0, 0.15, &mut outline);
                }
                let at = |q: Vec2| Vec3::new(q.x, h(t, q.x, q.y, f.world.y) + 0.1, q.y);
                let triangles = geom::triangulate(&xz).into_iter().map(|[a, b, c]| [at(xz[a]), at(xz[b]), at(xz[c])]).collect();
                let frame = geom::inner_frame(&xz, 3.0).into_iter().map(|q| q.map(at)).collect();
                FieldShape {
                    node: f.node,
                    point_nodes: f.points.iter().map(|p| p.node).collect(),
                    name: f.name.clone(),
                    selected: selected_fields.contains(&f.node),
                    ha: f.area_ha(),
                    label: f.label().map(at),
                    outline,
                    points: pts,
                    triangles,
                    frame,
                    color: field_color(i),
                }
            })
            .collect();
        let frame = self.cache.as_ref().and_then(|c| c.frame).or_else(|| o.map.terrain_frame());
        self.cache = Some(Cache { revision: rev, selection: sel, fields, frame });
    }

    /// Feld-Overlay sichtbar (Toolkit offen und „Felder anzeigen“ an).
    pub fn fields_visible(&self) -> bool {
        self.toolkit_open && self.show_fields
    }

    /// Klick im Viewport: Polygonpunkt (bis 8 px) vor Feld-Label (Name/ha). `None` = nichts getroffen.
    pub fn hit_test(&mut self, o: &OpenMap, view: &View, pos: Vec2) -> Option<scene::NodeId> {
        if !self.fields_visible() {
            return None;
        }
        self.rebuild(o);
        let cache = self.cache.as_ref()?;
        let mut best: Option<(f32, scene::NodeId)> = None;
        for f in &cache.fields {
            for (p, &n) in f.points.iter().zip(&f.point_nodes) {
                if let Some(q) = view.project(*p) {
                    let d = q.distance(pos);
                    if d <= POINT_PICK_PX && best.is_none_or(|b| d < b.0) {
                        best = Some((d, n));
                    }
                }
            }
        }
        if let Some((_, n)) = best {
            return Some(n);
        }
        cache.fields.iter().find_map(|f| {
            let q = view.project(f.label?)?;
            let d = (pos - q).abs();
            (d.x <= LABEL_PICK_HALF.x && d.y <= LABEL_PICK_HALF.y).then_some(f.node)
        })
    }

    /// Zeichnet alle Overlays.
    pub fn paint(&mut self, painter: &egui::Painter, o: &OpenMap, view: &View) {
        if self.toolkit_open {
            self.convert.paint(painter, o, view);
        }
        let active = self.draw.is_some() || (self.toolkit_open && (self.show_fields || self.show_farmlands));
        if !active {
            return;
        }
        self.rebuild(o);
        let cache = self.cache.as_ref().expect("gebaut");
        let proj = |p: Vec3| view.project(p).map(|q| Pos2::new(q.x, q.y));
        if self.show_farmlands && self.toolkit_open {
            paint_farmlands(painter, o, view, cache.frame);
        }
        if self.show_fields && (self.toolkit_open || self.draw.is_some()) {
            for f in &cache.fields {
                // Fläche
                let mut mesh = egui::Mesh::default();
                let fill = f.color.gamma_multiply(if f.selected { 0.30 } else { 0.16 });
                for tri in &f.triangles {
                    let (Some(a), Some(b), Some(c)) = (proj(tri[0]), proj(tri[1]), proj(tri[2])) else { continue };
                    let base = mesh.vertices.len() as u32;
                    for p in [a, b, c] {
                        mesh.colored_vertex(p, fill);
                    }
                    mesh.add_triangle(base, base + 1, base + 2);
                }
                painter.add(Shape::mesh(mesh));
                if self.show_safety_frame {
                    let red = Color32::from_rgba_unmultiplied(220, 40, 40, 60);
                    for q in &f.frame {
                        let pts: Option<Vec<Pos2>> = q.iter().map(|&p| proj(p)).collect();
                        if let Some(pts) = pts {
                            painter.add(Shape::convex_polygon(pts, red, Stroke::NONE));
                        }
                    }
                }
                // Umriss
                let stroke = Stroke::new(if f.selected { 2.5 } else { 1.5 }, if f.selected { Color32::WHITE } else { f.color });
                let n = f.outline.len();
                for k in 0..n {
                    if let (Some(a), Some(b)) = (proj(f.outline[k]), proj(f.outline[(k + 1) % n])) {
                        painter.line_segment([a, b], stroke);
                    }
                }
                for p in &f.points {
                    if let Some(q) = proj(*p) {
                        painter.circle_filled(q, if f.selected { 4.0 } else { 3.0 }, Color32::BLACK);
                        painter.circle_stroke(q, if f.selected { 4.0 } else { 3.0 }, Stroke::new(1.0, f.color));
                    }
                }
                if let Some(q) = f.label.and_then(proj) {
                    let text = format!("{}\n{:.2} ha", f.name, f.ha);
                    painter.text(q + egui::vec2(1.0, 1.0), Align2::CENTER_CENTER, &text, FontId::proportional(13.0), Color32::BLACK);
                    painter.text(q, Align2::CENTER_CENTER, &text, FontId::proportional(13.0), Color32::WHITE);
                }
            }
        }
        if let Some(d) = &self.draw {
            paint_draw(painter, d, o.terrain.as_deref(), view);
        }
    }
}

fn paint_draw(painter: &egui::Painter, d: &DrawMode, t: Option<&TerrainData>, view: &View) {
    let proj = |p: Vec3| view.project(p).map(|q| Pos2::new(q.x, q.y));
    let yellow = Color32::from_rgb(255, 210, 60);
    let mut chain = d.points.clone();
    if let Some(hv) = d.hover {
        chain.push(hv);
    }
    let mut line = Vec::new();
    for w in chain.windows(2) {
        drape(t, w[0], w[1], 2.0, 0.15, &mut line);
    }
    if let Some(&last) = chain.last() {
        line.push(last + Vec3::Y * 0.15);
    }
    for w in line.windows(2) {
        if let (Some(a), Some(b)) = (proj(w[0]), proj(w[1])) {
            painter.line_segment([a, b], Stroke::new(2.0, yellow));
        }
    }
    // Schlusskante gestrichelt andeuten
    if chain.len() >= 3 {
        if let (Some(a), Some(b)) = (proj(chain[chain.len() - 1]), proj(chain[0])) {
            painter.extend(Shape::dashed_line(&[a, b], Stroke::new(1.5, yellow.gamma_multiply(0.7)), 6.0, 5.0));
        }
    }
    for (i, p) in d.points.iter().enumerate() {
        if let Some(q) = proj(*p) {
            painter.circle_filled(q, 4.5, if i == 0 { Color32::WHITE } else { yellow });
            painter.circle_stroke(q, 4.5, Stroke::new(1.0, Color32::BLACK));
        }
    }
    if d.points.len() >= 3 {
        let xz: Vec<Vec2> = d.points.iter().map(|p| Vec2::new(p.x, p.z)).collect();
        let ha = geom::area_ha(&xz);
        if let Some(q) = geom::polylabel(&xz, 1.0).and_then(|l| proj(Vec3::new(l.x, h(t, l.x, l.y, 0.0), l.y))) {
            painter.text(q, Align2::CENTER_CENTER, format!("{ha:.2} ha"), FontId::proportional(14.0), Color32::WHITE);
        }
    }
}

/// Farmland-IDs als farbige Zellen (4 m) im Umkreis von 120 m um die Kamera (GE: 2 m / 100 m).
fn paint_farmlands(painter: &egui::Painter, o: &OpenMap, view: &View, frame: Option<TerrainFrame>) {
    let (Some(frame), Some(def)) = (frame, o.map.plane_def_by_name(FARMLAND_LAYER)) else { return };
    let Some(img) = o.map.plane(def.file_id) else { return };
    let t = o.terrain.as_deref();
    paint_terrain_cells(painter, view, view.eye, 4.0, 30, |x, z| h(t, x, z, 0.0) + 0.15, |p| {
        sample(img, frame, p.x, p.y).filter(|&id| id > 0).map(|id| farmland_color(id).gamma_multiply(0.30))
    });
}

/// Färbt Zellen der Kantenlänge `cell` (m) im Umkreis von `radius` Zellen um `center` ein. `color`: Farbe am
/// Mittelpunkt (x, z) der Zelle, `None` = frei.
pub fn paint_terrain_cells(
    painter: &egui::Painter, view: &View, center: Vec3, cell: f32, radius: i32,
    height: impl Fn(f32, f32) -> f32, color: impl Fn(Vec2) -> Option<Color32>,
) {
    let (cx, cz) = ((center.x / cell).floor() as i32, (center.z / cell).floor() as i32);
    let mut mesh = egui::Mesh::default();
    let mut corners = std::collections::HashMap::new();
    let mut corner = |i: i32, j: i32| -> Option<Pos2> {
        *corners.entry((i, j)).or_insert_with(|| {
            let (x, z) = (i as f32 * cell, j as f32 * cell);
            view.project(Vec3::new(x, height(x, z), z)).map(|q| Pos2::new(q.x, q.y))
        })
    };
    for j in cz - radius..cz + radius {
        for i in cx - radius..cx + radius {
            if (i - cx) * (i - cx) + (j - cz) * (j - cz) > radius * radius {
                continue;
            }
            let Some(color) = color(Vec2::new((i as f32 + 0.5) * cell, (j as f32 + 0.5) * cell)) else { continue };
            let (Some(a), Some(b), Some(c), Some(d)) = (corner(i, j), corner(i + 1, j), corner(i + 1, j + 1), corner(i, j + 1)) else { continue };
            let base = mesh.vertices.len() as u32;
            for p in [a, b, c, d] {
                mesh.colored_vertex(p, color);
            }
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// Eingaben im Zeichenmodus. `true` = Klick gehört dem Werkzeug (kein Picking/Gizmo).
pub fn draw_input(
    ui: &egui::Ui, st: &mut FieldViewState, o: &mut OpenMap, view: &View, resp: &egui::Response,
    keys: Option<&crate::keybinds::Keybinds>,
) -> bool {
    use crate::keybinds::Command;
    let Some(d) = &mut st.draw else { return false };
    let terrain = o.terrain.clone();
    d.hover = match (resp.hover_pos(), terrain.as_deref()) {
        (Some(p), Some(t)) => ray_terrain(t, &view.ray(Vec2::new(p.x, p.y))),
        _ => None,
    };
    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    let pressed = |command| keys.is_some_and(|keys| ui.input(|i| keys.pressed(i, command)));
    if pressed(Command::FieldCancel) {
        st.draw = None;
        tracing::info!("Feld zeichnen abgebrochen");
        return true;
    }
    if pressed(Command::FieldRemovePoint) {
        d.points.pop();
    }
    let mut finish = pressed(Command::FieldFinish);
    if resp.double_clicked() {
        finish = true;
    } else if resp.clicked() {
        if let Some(p) = d.hover {
            // Doppelklick erzeugt vorher einen einfachen Klick auf dieselbe Stelle → nicht doppelt setzen
            if d.points.last().is_none_or(|l| l.distance(p) > 0.05) {
                d.points.push(p);
            }
        } else if terrain.is_none() {
            tracing::warn!("Feld zeichnen: kein Terrain geladen");
        }
    }
    if finish {
        let mut pts = std::mem::take(&mut d.points);
        pts.dedup_by(|a, b| a.distance(*b) < 0.05);
        if pts.len() >= 3 && pts.first().unwrap().distance(*pts.last().unwrap()) < 0.05 {
            pts.pop();
        }
        st.draw = None;
        if pts.len() < 3 {
            tracing::warn!("Feld zeichnen: mindestens 3 Punkte nötig");
            return true;
        }
        match create_drawn_field(o, &pts) {
            Ok(node) => {
                st.created = Some(node);
                tracing::info!(success = true, "Feld \"{}\" erstellt ({} Punkte)", o.map.name(node), pts.len());
            }
            Err(e) => tracing::error!("Feld erstellen: {e}"),
        }
    }
    true
}

/// Feld aus gezeichneten Punkten; Node in der Polygon-Mitte (Polylabel) auf dem Terrain.
pub fn create_drawn_field(o: &mut OpenMap, pts: &[Vec3]) -> Result<scene::NodeId, scene::SceneError> {
    let xz: Vec<Vec2> = pts.iter().map(|p| Vec2::new(p.x, p.z)).collect();
    let l = geom::polylabel(&xz, 0.5).unwrap_or(xz[0]);
    let y = h(o.terrain.as_deref(), l.x, l.y, pts[0].y);
    o.map.create_field(pts, Vec3::new(l.x, y, l.y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use render::glam::Mat4;

    #[test]
    fn ray_hits_sloped_terrain() {
        // 257² Texel, Höhe steigt in x (0,4 m je m)
        let n = 257u32;
        let heights = (0..n * n).map(|i| ((i % n) as f32 * 0.4 / 255.0 * 65535.0) as u16).collect();
        let t = TerrainData::new(n, n, heights, 255.0, 1.0, Mat4::IDENTITY);
        let ray = Ray { origin: Vec3::new(0.0, 200.0, 0.0), dir: Vec3::new(0.3, -1.0, 0.2).normalize() };
        let p = ray_terrain(&t, &ray).unwrap();
        let hh = t.height_at_world(p.x, p.z).unwrap();
        assert!((p.y - hh).abs() < 1e-3);
        let on_ray = ray.origin + ray.dir * (p - ray.origin).length();
        assert!(on_ray.distance(p) < 0.05, "{p:?} {on_ray:?}");
        assert!(ray_terrain(&t, &Ray { origin: Vec3::new(0.0, 500.0, 0.0), dir: Vec3::Y }).is_none());
    }

    #[test]
    fn farmland_colors_follow_ge_formula() {
        let c = farmland_color(1);
        assert_eq!(c, Color32::from_rgb((255.0 * (0.25 + 137.0 / 255.0 * 0.75)) as u8, (255.0 * (0.25 + 149.0 / 255.0 * 0.75)) as u8, (255.0 * (0.25 + 163.0 / 255.0 * 0.75)) as u8));
    }
}
