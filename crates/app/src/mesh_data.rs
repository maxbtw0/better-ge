//! Daten und Auswahl-Logik des Mesh-Viewers, ohne Oberfläche: aufbereitetes Mesh, Kameras der beiden Ansichten,
//! Treffer unter der Maus und die gemeinsame Auswahl. Oberfläche: [`crate::panels::mesh_viewer`].

use std::ops::Range;
use std::sync::Arc;

use render::glam::{Mat4, Vec2, Vec3};
use render::mesh_view::unique_edges;
use scene::mesh_info::{self, Element, MeshContext, MeshInfo};

/// Fangradius für Vertices (Punkte).
const SNAP: f32 = 9.0;
const FOV: f32 = 0.8;

/// Einmal je Mesh berechnet (große Meshes im Hintergrund).
pub struct MeshData {
    pub mesh: Arc<shapes::Mesh>,
    pub cx: MeshContext,
    pub info: MeshInfo,
    /// Im Shape-Raum, bei Merge Groups zusammengesetzt.
    pub positions: Vec<[f32; 3]>,
    /// Nullen, wenn das Mesh keine Normalen hat.
    pub normals: Vec<[f32; 3]>,
    /// Absolut; kann bei defekten Meshes über die Vertices hinausreichen.
    pub indices: Vec<u32>,
    /// Kantenpaare, nach Subset geordnet.
    pub edges: Vec<u32>,
    pub edge_ranges: Vec<Range<u32>>,
}

impl MeshData {
    pub fn new(mesh: Arc<shapes::Mesh>, cx: MeshContext) -> Self {
        let positions = mesh_info::assembled_positions(&mesh, &cx.palette);
        let indices = mesh.absolute_indices().into_owned();
        let info = mesh_info::analyze(&mesh, &positions, &indices, &cx);
        let normals = match &mesh.normals {
            Some(n) => mesh_info::assembled_directions(&mesh, &cx.palette, n),
            None => vec![[0.0; 3]; positions.len()],
        };
        let mut data = Self { positions, normals, info, edges: Vec::new(), edge_ranges: Vec::new(), indices, mesh, cx };
        for s in 0..data.subsets() {
            let r = data.index_range(Some(s));
            let first = data.edges.len() as u32;
            let edges = unique_edges(&data.indices[r.start as usize..r.end as usize], data.positions.len());
            data.edges.extend(edges);
            data.edge_ranges.push(first..data.edges.len() as u32);
        }
        data
    }

    pub fn subsets(&self) -> usize {
        self.mesh.subsets.len()
    }

    /// Indexbereich eines Subsets, auf vorhandene ganze Dreiecke begrenzt; `None` = alles.
    pub fn index_range(&self, subset: Option<usize>) -> Range<u32> {
        let n = (self.indices.len() / 3 * 3) as u32;
        let Some(s) = subset.and_then(|s| self.mesh.subsets.get(s)) else { return 0..n };
        let start = s.first_index.min(n);
        start..s.first_index.saturating_add(s.num_indices).clamp(start, n)
    }

    pub fn triangle_range(&self, subset: Option<usize>) -> Range<u32> {
        let r = self.index_range(subset);
        r.start / 3..r.end / 3
    }

    pub fn vertex_range(&self, subset: Option<usize>) -> Range<u32> {
        let n = self.positions.len() as u32;
        let Some(s) = subset.and_then(|s| self.mesh.subsets.get(s)) else { return 0..n };
        let start = s.first_vertex.min(n);
        start..s.first_vertex.saturating_add(s.num_vertices).clamp(start, n)
    }

    pub fn range(&self, element: Element, subset: Option<usize>) -> Range<u32> {
        match element {
            Element::Vertex => self.vertex_range(subset),
            Element::Triangle => self.triangle_range(subset),
        }
    }

    pub fn subset_of_triangle(&self, t: u32) -> Option<usize> {
        self.mesh.subsets.iter().position(|s| (s.first_index..s.first_index.saturating_add(s.num_indices)).contains(&(t * 3)))
    }

    pub fn corners(&self, t: u32) -> [u32; 3] {
        let i = t as usize * 3;
        [self.indices[i], self.indices[i + 1], self.indices[i + 2]]
    }

    /// Ecken eines Dreiecks aus einer Vertex-Liste, `None` bei ungültigem Index.
    pub fn triangle<T: Copy>(&self, t: u32, values: &[T]) -> Option<[T; 3]> {
        let [a, b, c] = self.corners(t).map(|i| values.get(i as usize).copied());
        Some([a?, b?, c?])
    }

    pub fn is_degenerate(&self, t: u32) -> bool {
        self.triangle(t, &self.positions).is_some_and(|p| mesh_info::is_degenerate(p.map(Vec3::from)))
    }

    /// Fläche eines Dreiecks im Shape-Raum.
    pub fn area(&self, t: u32) -> Option<f32> {
        let [a, b, c] = self.triangle(t, &self.positions)?.map(Vec3::from);
        Some((b - a).cross(c - a).length() * 0.5)
    }

    /// Indizes für die GPU: Dreiecke mit ungültigem Index werden zu einem Punkt.
    pub fn drawable_indices(&self) -> Vec<u32> {
        let n = self.positions.len() as u32;
        let tri = |t: &[u32]| if t.iter().all(|&i| i < n) { [t[0], t[1], t[2]] } else { [0; 3] };
        self.indices.chunks_exact(3).flat_map(tri).collect()
    }

    /// Länge der Normalen- und Tangentenstriche: etwa eine Kante, damit dichte Meshes nicht darunter verschwinden.
    pub fn stroke_length(&self) -> f32 {
        let size = (Vec3::from(self.info.bounds_max) - Vec3::from(self.info.bounds_min)).length();
        // höchstens rund 1000 Kanten, gleichmäßig verteilt
        let step = (self.edges.len() / 2 / 1000).max(1);
        let edge = |e: &[u32]| Vec3::from(self.positions[e[0] as usize]).distance(Vec3::from(self.positions[e[1] as usize]));
        let mut lengths: Vec<f32> = self.edges.chunks_exact(2).step_by(step).map(edge).filter(|l| l.is_finite()).collect();
        lengths.sort_by(f32::total_cmp);
        let median = lengths.get(lengths.len() / 2).copied().unwrap_or(size);
        median.clamp(size * 0.0005, size * 0.03)
    }

    pub fn uvs(&self, set: usize) -> Option<&[[f32; 2]]> {
        self.mesh.uvs.get(set)?.as_deref()
    }

    /// Umriss der ausgewählten Elemente (nur endliche Werte).
    pub fn bounds_of(&self, element: Element, items: &[u32]) -> Option<(Vec3, Vec3)> {
        let vertices = self.vertices_of(element, items);
        scene::math::bounds3(vertices.filter_map(|v| self.positions.get(v as usize)).map(|p| Vec3::from(*p)).filter(|p| p.is_finite()))
    }

    pub fn uv_bounds_of(&self, set: usize, element: Element, items: &[u32]) -> Option<(Vec2, Vec2)> {
        let uv = self.uvs(set)?;
        let points = self.vertices_of(element, items).filter_map(|v| uv.get(v as usize)).map(|v| Vec2::from(*v)).filter(|v| v.is_finite());
        points.map(|p| (p, p)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    fn vertices_of<'a>(&'a self, element: Element, items: &'a [u32]) -> Box<dyn Iterator<Item = u32> + 'a> {
        match element {
            Element::Vertex => Box::new(items.iter().copied()),
            Element::Triangle => Box::new(items.iter().flat_map(|&t| self.corners(t))),
        }
    }

    /// Nächstes Dreieck auf einem Strahl: (Nummer, Entfernung). `dir` normiert.
    pub fn pick_triangle(&self, subset: Option<usize>, origin: Vec3, dir: Vec3) -> Option<(u32, f32)> {
        let mut best: Option<(u32, f32)> = None;
        for t in self.triangle_range(subset) {
            let Some(p) = self.triangle(t, &self.positions) else { continue };
            if let Some(d) = ray_triangle(origin, dir, p.map(Vec3::from)).filter(|&d| best.is_none_or(|b| d < b.1)) {
                best = Some((t, d));
            }
        }
        best
    }

    /// Vertex unter der Maus: im Fangradius der nächste nicht verdeckte, sonst die nächste Ecke des getroffenen
    /// Dreiecks, ganz ohne Treffer auch ein loser Vertex. `size` und `mouse` in Punkten.
    pub fn pick_vertex(&self, subset: Option<usize>, camera: &Orbit, size: Vec2, mouse: Vec2) -> Option<u32> {
        let (eye, dir) = (camera.eye(), camera.ray(size, mouse));
        let hit = self.pick_triangle(subset, eye, dir);
        let view_proj = camera.view_proj(size);
        let distance = |v: u32| project(view_proj, size, Vec3::from(self.positions[v as usize])).map(|p| p.distance(mouse));
        let depth = |v: u32| (Vec3::from(self.positions[v as usize]) - eye).length();
        let closest = |a: &(u32, f32), b: &(u32, f32)| a.1.total_cmp(&b.1);
        let near = self.vertex_range(subset).filter_map(|v| Some((v, distance(v)?))).filter(|v| v.1 <= SNAP);
        let near = near.filter(|&(v, _)| hit.is_none_or(|(_, t)| depth(v) <= t + camera.distance * 0.02));
        near.min_by(closest).map(|v| v.0).or_else(|| {
            let corners = self.corners(hit?.0);
            corners.into_iter().filter_map(|v| Some((v, distance(v)?))).min_by(closest).map(|v| v.0)
        })
    }

    /// Treffer in der UV-Ansicht. Liegen mehrere übereinander, liefert jeder weitere Klick den nächsten nach
    /// `current`.
    pub fn pick_uv(&self, set: usize, subset: Option<usize>, element: Element, view: &UvView, size: Vec2, mouse: Vec2, current: Option<u32>) -> Option<u32> {
        let uv = self.uvs(set)?;
        let hits: Vec<u32> = match element {
            Element::Triangle => {
                let p = view.to_uv(size, mouse);
                let inside = |t: &u32| self.triangle(*t, uv).is_some_and(|c| in_triangle(p, c.map(Vec2::from)));
                self.triangle_range(subset).filter(inside).collect()
            }
            Element::Vertex => {
                let distance = |v: u32| view.to_screen(size, Vec2::from(uv[v as usize])).distance(mouse);
                let near: Vec<(u32, f32)> = self.vertex_range(subset).map(|v| (v, distance(v))).filter(|v| v.1 <= SNAP).collect();
                let best = near.iter().map(|v| v.1).min_by(f32::total_cmp)?;
                near.into_iter().filter(|v| v.1 <= best + 0.01).map(|v| v.0).collect()
            }
        };
        let next = current.and_then(|c| hits.iter().position(|&h| h == c)).map_or(0, |i| (i + 1) % hits.len());
        hits.get(next).copied()
    }
}

fn ray_triangle(origin: Vec3, dir: Vec3, [a, b, c]: [Vec3; 3]) -> Option<f32> {
    let (e, f) = (b - a, c - a);
    let h = dir.cross(f);
    let det = e.dot(h);
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let s = origin - a;
    let u = s.dot(h) / det;
    let q = s.cross(e);
    let v = dir.dot(q) / det;
    let t = f.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 0.0).then_some(t)
}

fn in_triangle(p: Vec2, [a, b, c]: [Vec2; 3]) -> bool {
    let area = (b - a).perp_dot(c - a);
    let side = |a: Vec2, b: Vec2| (b - a).perp_dot(p - a) / area;
    area != 0.0 && side(a, b) >= 0.0 && side(b, c) >= 0.0 && side(c, a) >= 0.0
}

/// Bildposition (Punkte, oben links = 0), `None` hinter der Kamera.
fn project(view_proj: Mat4, size: Vec2, p: Vec3) -> Option<Vec2> {
    let c = view_proj * p.extend(1.0);
    (c.w > 0.0).then(|| Vec2::new(c.x / c.w + 1.0, 1.0 - c.y / c.w) * 0.5 * size)
}

/// Kamera, die um einen Punkt kreist.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Default for Orbit {
    fn default() -> Self {
        Self { target: Vec3::ZERO, yaw: 0.6, pitch: 0.4, distance: 3.0 }
    }
}

impl Orbit {
    /// Richtung vom Ziel zur Kamera.
    fn back(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(sy * cp, sp, cy * cp)
    }

    fn axes(&self) -> (Vec3, Vec3) {
        let right = Vec3::new(self.yaw.cos(), 0.0, -self.yaw.sin());
        (right, self.back().cross(right))
    }

    pub fn eye(&self) -> Vec3 {
        self.target + self.back() * self.distance
    }

    pub fn view_proj(&self, size: Vec2) -> Mat4 {
        let proj = render::perspective_reverse_z(FOV, size.x / size.y.max(1.0), (self.distance * 0.005).max(1e-5));
        proj * Mat4::look_at_rh(self.eye(), self.target, self.axes().1)
    }

    /// Normierte Blickrichtung durch einen Bildpunkt.
    pub fn ray(&self, size: Vec2, mouse: Vec2) -> Vec3 {
        let half = (FOV * 0.5).tan();
        let ndc = Vec2::new(mouse.x / size.x * 2.0 - 1.0, 1.0 - mouse.y / size.y * 2.0);
        let (right, up) = self.axes();
        (right * ndc.x * half * size.x / size.y + up * ndc.y * half - self.back()).normalize()
    }

    pub fn rotate(&mut self, delta: Vec2) {
        self.yaw -= delta.x * 0.008;
        self.pitch = (self.pitch + delta.y * 0.008).clamp(-1.57, 1.57);
    }

    /// Verschieben, sodass der Zielpunkt der Maus folgt.
    pub fn pan(&mut self, delta: Vec2, size: Vec2) {
        let per_point = 2.0 * (FOV * 0.5).tan() * self.distance / size.y.max(1.0);
        let (right, up) = self.axes();
        self.target += (up * delta.y - right * delta.x) * per_point;
    }

    pub fn zoom(&mut self, scroll: f32) {
        self.distance = (self.distance * (-scroll * 0.002).exp()).clamp(1e-4, 1e6);
    }

    /// Umriss ins Bild holen, Blickrichtung bleibt.
    pub fn fit(&mut self, (lo, hi): (Vec3, Vec3), size: Vec2) {
        let radius = ((hi - lo).length() * 0.5).max(1e-3);
        let narrow = (size.x / size.y.max(1.0)).clamp(0.05, 1.0);
        self.target = (lo + hi) * 0.5;
        self.distance = radius / ((FOV * 0.5).tan() * narrow).atan().sin() * 1.05;
    }
}

/// Ausschnitt der UV-Ansicht, V zeigt nach oben (wie in der Datei).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UvView {
    pub center: Vec2,
    /// Punkte je UV-Einheit.
    pub scale: f32,
}

impl Default for UvView {
    fn default() -> Self {
        Self { center: Vec2::splat(0.5), scale: 300.0 }
    }
}

impl UvView {
    pub fn to_screen(&self, size: Vec2, uv: Vec2) -> Vec2 {
        size * 0.5 + (uv - self.center) * Vec2::new(self.scale, -self.scale)
    }

    pub fn to_uv(&self, size: Vec2, p: Vec2) -> Vec2 {
        self.center + (p - size * 0.5) / Vec2::new(self.scale, -self.scale)
    }

    pub fn view_proj(&self, size: Vec2) -> Mat4 {
        let s = Vec2::splat(2.0 * self.scale) / size;
        Mat4::from_translation(Vec3::new(-self.center.x * s.x, -self.center.y * s.y, 0.5)) * Mat4::from_scale(Vec3::new(s.x, s.y, 0.0))
    }

    pub fn pan(&mut self, delta: Vec2) {
        self.center -= delta / Vec2::new(self.scale, -self.scale);
    }

    /// Zoom, der Punkt unter der Maus bleibt stehen.
    pub fn zoom(&mut self, scroll: f32, size: Vec2, mouse: Vec2) {
        let fixed = self.to_uv(size, mouse);
        self.scale = (self.scale * (scroll * 0.002).exp()).clamp(0.01, 1e6);
        self.center += fixed - self.to_uv(size, mouse);
    }

    pub fn fit(&mut self, (lo, hi): (Vec2, Vec2), size: Vec2) {
        let extent = (hi - lo).max(Vec2::splat(1e-4));
        self.center = (lo + hi) * 0.5;
        self.scale = (size / extent).min_element().max(0.01) * 0.9;
    }
}

/// Gemeinsame Auswahl von Tabelle, 3D- und UV-Ansicht.
#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub element: Element,
    /// Aufsteigend, ohne doppelte.
    items: Vec<u32>,
    /// Zuletzt angeklickt (Anfang eines Bereichs mit Umschalt).
    anchor: Option<u32>,
}

impl Default for Selection {
    fn default() -> Self {
        Self { element: Element::Vertex, items: Vec::new(), anchor: None }
    }
}

impl Selection {
    pub fn items(&self) -> &[u32] {
        &self.items
    }

    pub fn contains(&self, i: u32) -> bool {
        self.items.binary_search(&i).is_ok()
    }

    pub fn single(&self) -> Option<u32> {
        if let [i] = self.items[..] { Some(i) } else { None }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.anchor = None;
    }

    /// `items` aufsteigend.
    pub fn set(&mut self, element: Element, items: Vec<u32>) {
        debug_assert!(items.windows(2).all(|w| w[0] < w[1]));
        *self = Self { element, anchor: items.first().copied(), items };
    }

    /// Klick auf ein Element; `toggle` = Strg, `extend` = Umschalt (Bereich ab dem letzten Klick).
    pub fn click(&mut self, i: u32, toggle: bool, extend: bool) {
        match self.anchor {
            Some(a) if extend => {
                let range = a.min(i)..=a.max(i);
                if toggle {
                    self.items.extend(range);
                    self.items.sort_unstable();
                    self.items.dedup();
                } else {
                    self.items = range.collect();
                }
                return;
            }
            _ if toggle => match self.items.binary_search(&i) {
                Ok(at) => drop(self.items.remove(at)),
                Err(at) => self.items.insert(at, i),
            },
            _ => self.items = vec![i],
        }
        self.anchor = Some(i);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use shapes::{Indices, Subset};

    /// Gitter in der XZ-Ebene mit `n`×`n` Vertices im Abstand 1, je Subset eine Hälfte der Dreiecke.
    pub fn grid(n: u32) -> shapes::Mesh {
        let at = |i: u32| (i % n, i / n);
        let count = n * n;
        let mut indices = Vec::new();
        for z in 0..n - 1 {
            for x in 0..n - 1 {
                let i = z * n + x;
                indices.extend([i, i + n, i + 1, i + 1, i + n, i + n + 1]);
            }
        }
        let half = indices.len() as u32 / 6 * 3;
        let total = indices.len() as u32;
        let subset = |first_index, num_indices| Subset { first_vertex: 0, num_vertices: count, first_index, num_indices, uv_densities: vec![1.0] };
        let mut m = shapes::Mesh {
            kind: shapes::MeshKind::Shape,
            name: "grid".into(),
            id: 1,
            bounding_sphere: Some([0.0, 0.0, 0.0, 1.0]),
            options: 0,
            vtx_compression: Some(0.0),
            subsets: vec![subset(0, half), subset(half, total - half)],
            material_slots: Some(vec![String::new(); 2]),
            indices: Indices::for_vertex_count(indices, count as usize).unwrap(),
            positions: (0..count).map(|i| [at(i).0 as f32, 0.0, at(i).1 as f32]).collect(),
            normals: Some(vec![[0.0, 1.0, 0.0]; count as usize]),
            tangents: Some(vec![[1.0, 0.0, 0.0, 1.0]; count as usize]),
            uvs: [Some((0..count).map(|i| [at(i).0 as f32 / (n - 1) as f32, at(i).1 as f32 / (n - 1) as f32]).collect()), None, None, None],
            colors: None,
            skin: None,
            generic: None,
            trailer: shapes::MeshTrailer::None,
            tail: Vec::new(),
        };
        m.sync_options();
        m
    }

    fn data(m: shapes::Mesh) -> MeshData {
        MeshData::new(Arc::new(m), MeshContext::default())
    }

    #[test]
    fn subsets_split_triangles_and_edges() {
        let d = data(grid(3));
        assert_eq!((d.triangle_range(None), d.triangle_range(Some(1))), (0..8, 4..8));
        assert_eq!((d.subset_of_triangle(3), d.subset_of_triangle(4), d.subset_of_triangle(8)), (Some(0), Some(1), None));
        assert_eq!(d.edge_ranges.len(), 2);
        // 2 Quadrate je Hälfte: 7 Außen-/Innenkanten + 2 Diagonalen
        assert!(d.edge_ranges.iter().all(|r| r.len() == 18), "{:?}", d.edge_ranges);
        assert_eq!(d.area(0), Some(0.5));
        assert!((d.stroke_length() - 8f32.sqrt() * 0.03).abs() < 1e-5, "begrenzt");
        assert!((data(grid(100)).stroke_length() - 1.0).abs() < 1e-5, "eine Kante");
        let mut broken = grid(3);
        broken.indices = Indices::U16(vec![0, 3, 1, 1, 3, 99]);
        let d = data(broken);
        assert_eq!((d.triangle_range(Some(0)), d.triangle_range(Some(1))), (0..2, 2..2));
        assert_eq!(d.drawable_indices(), [0, 3, 1, 0, 0, 0]);
        assert_eq!(d.area(1), None);
    }

    #[test]
    fn the_mouse_finds_triangles_and_vertices_in_3d() {
        let d = data(grid(3));
        let size = Vec2::new(400.0, 300.0);
        let mut camera = Orbit { yaw: 0.3, pitch: 0.9, ..Default::default() };
        camera.fit(d.bounds_of(Element::Vertex, &(0..9).collect::<Vec<_>>()).unwrap(), size);
        let view_proj = camera.view_proj(size);
        for t in 0..8 {
            let p = d.triangle(t, &d.positions).unwrap().map(Vec3::from);
            let at = project(view_proj, size, (p[0] + p[1] + p[2]) / 3.0).unwrap();
            assert!(at.cmpge(Vec2::ZERO).all() && at.cmple(size).all(), "eingepasst: {at}");
            assert_eq!(d.pick_triangle(None, camera.eye(), camera.ray(size, at)).map(|h| h.0), Some(t));
        }
        for v in 0..9 {
            let at = project(view_proj, size, Vec3::from(d.positions[v as usize])).unwrap();
            assert_eq!(d.pick_vertex(None, &camera, size, at + Vec2::new(2.0, -1.0)), Some(v));
        }
        assert_eq!(d.pick_vertex(None, &camera, size, Vec2::ONE), None);
        assert!(d.pick_triangle(Some(1), camera.eye(), camera.ray(size, project(view_proj, size, Vec3::new(0.2, 0.0, 0.2)).unwrap())).is_none(), "nur Subset 1");
    }

    #[test]
    fn repeated_uv_clicks_walk_through_overlapping_triangles() {
        let mut m = grid(3);
        // alles auf dasselbe Dreieck gelegt
        m.indices = Indices::U16([0, 3, 1].repeat(8));
        let d = data(m);
        let (size, view) = (Vec2::splat(200.0), UvView { center: Vec2::splat(0.5), scale: 180.0 });
        let at = view.to_screen(size, Vec2::new(0.1, 0.1));
        assert!((view.to_uv(size, at) - Vec2::new(0.1, 0.1)).length() < 1e-5);
        let pick = |current| d.pick_uv(0, None, Element::Triangle, &view, size, at, current);
        assert_eq!((pick(None), pick(Some(0)), pick(Some(7))), (Some(0), Some(1), Some(0)));
        let corner = view.to_screen(size, Vec2::new(0.5, 0.0));
        assert_eq!(d.pick_uv(0, None, Element::Vertex, &view, size, corner, None), Some(1));
        assert_eq!(d.pick_uv(1, None, Element::Vertex, &view, size, corner, None), None, "kein UV2");
        // die GPU sieht denselben Ausschnitt
        let clip = view.view_proj(size) * Vec3::new(0.1, 0.1, 0.0).extend(1.0);
        assert!((Vec2::new(clip.x + 1.0, 1.0 - clip.y) * 0.5 * size - at).length() < 1e-3);
    }

    #[test]
    fn zoom_keeps_the_uv_under_the_mouse() {
        let mut view = UvView::default();
        let (size, mouse) = (Vec2::new(400.0, 200.0), Vec2::new(30.0, 170.0));
        let before = view.to_uv(size, mouse);
        view.zoom(240.0, size, mouse);
        assert!(view.scale > 400.0 && view.to_uv(size, mouse).distance(before) < 1e-4);
        view.pan(Vec2::new(10.0, 5.0));
        assert!(view.to_uv(size, mouse + Vec2::new(10.0, 5.0)).distance(before) < 1e-4);
    }

    #[test]
    fn selection_supports_toggle_and_ranges() {
        let mut s = Selection::default();
        s.click(5, false, false);
        s.click(2, true, false);
        assert_eq!((s.items(), s.single()), (&[2, 5][..], None));
        s.click(4, false, true);
        assert_eq!(s.items(), [2, 3, 4], "Bereich ab dem letzten Klick");
        s.click(3, true, false);
        assert_eq!(s.items(), [2, 4]);
        s.set(Element::Triangle, vec![1, 9]);
        s.click(3, true, true);
        assert_eq!(s.items(), [1, 2, 3, 9]);
        s.clear();
        s.click(7, false, true);
        assert_eq!(s.single(), Some(7), "Umschalt ohne vorherigen Klick");
    }

    /// Aufbereiten und Treffersuche bei großen Meshes: Zeiten für die Entscheidung Hintergrund/Vordergrund.
    #[test]
    #[ignore = "Zeitmessung"]
    fn large_mesh_timing() {
        let t = std::time::Instant::now();
        let d = data(grid(600));
        println!("{} Vertices, {} Dreiecke: aufbereitet in {:?}", d.info.vertices, d.info.triangles, t.elapsed());
        let (size, mut camera) = (Vec2::splat(800.0), Orbit::default());
        camera.fit((Vec3::from(d.info.bounds_min), Vec3::from(d.info.bounds_max)), size);
        let t = std::time::Instant::now();
        assert!(d.pick_vertex(None, &camera, size, size * 0.5).is_some());
        println!("Klick: {:?}", t.elapsed());
    }
}
