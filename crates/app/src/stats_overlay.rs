//! Statistik oben links im Viewport: durchsichtiger Text ohne Hintergrund. Standard ist die Anzeige des GIANTS Editors
//! (Distanz, Dreiecke und Eckpunkte für Node und Teilbaum), dazu die Summe der ganzen Szene.

use std::collections::HashMap;
use std::ops::AddAssign;

use eframe::egui::{self, Color32, FontId};
use render::RenderStats;
use scene::{MapDocument, NodeId, NodeKind};
use serde::{Deserialize, Serialize};

use crate::camera::EditorCamera;
use crate::references::RefLibrary;
use crate::theme::Rgb;

pub const DEFAULT_COLOR: Rgb = Rgb(255, 255, 255);
pub const OPACITY: std::ops::RangeInclusive<f32> = 0.2..=1.0;
pub const SCALE: std::ops::RangeInclusive<f32> = 0.75..=2.0;

/// Inhalt und Aussehen der Anzeige (Einstellungen → Viewport → Statistik).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatsConfig {
    pub name: bool,
    pub distance: bool,
    pub objects: bool,
    pub triangles: bool,
    pub vertices: bool,
    /// Spalte mit der Summe der ganzen Szene.
    pub scene: bool,
    pub camera: bool,
    pub rendering: bool,
    pub foliage: bool,
    pub color: Rgb,
    pub opacity: f32,
    /// Faktor auf die Schriftgröße der Oberfläche.
    pub scale: f32,
}

impl Default for StatsConfig {
    fn default() -> Self {
        StatsConfig {
            name: false,
            distance: true,
            objects: false,
            triangles: true,
            vertices: true,
            scene: true,
            camera: false,
            rendering: false,
            foliage: false,
            color: DEFAULT_COLOR,
            opacity: 0.8,
            scale: 1.0,
        }
    }
}

impl StatsConfig {
    /// Werte aus der Konfigurationsdatei auf den wählbaren Bereich begrenzen.
    pub fn checked(mut self) -> Self {
        self.opacity = self.opacity.clamp(*OPACITY.start(), *OPACITY.end());
        self.scale = self.scale.clamp(*SCALE.start(), *SCALE.end());
        self
    }

    fn table(&self) -> bool {
        self.objects || self.triangles || self.vertices
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    objects: u64,
    triangles: u64,
    vertices: u64,
}

impl AddAssign for Counts {
    fn add_assign(&mut self, o: Counts) {
        self.objects += o.objects;
        self.triangles += o.triangles;
        self.vertices += o.vertices;
    }
}

/// Zählt Shapes der Map und die Inhalte geladener Referenzdateien. Terrain und Foliage zählen nicht.
struct Counter<'a> {
    map: &'a MapDocument,
    refs: &'a RefLibrary,
    files: HashMap<usize, Counts>,
}

impl Counter<'_> {
    fn node(&self, n: NodeId) -> Counts {
        self.map.mesh(n).map_or_else(Counts::default, |m| Counts { objects: 1, triangles: m.num_triangles() as u64, vertices: m.num_vertices() as u64 })
    }

    fn file(&mut self, file: usize) -> Counts {
        if let Some(&c) = self.files.get(&file) {
            return c;
        }
        let mut sum = Counts::default();
        let mut last = None;
        for f in self.refs.flat(file).iter() {
            // Ein Shape hat eine Instanz pro Subset, Merged Meshes eine pro Teil
            let first = match f.tris {
                Some((start, _)) => start == 0,
                None => last != Some((f.file, f.shape_id, f.model)),
            };
            last = Some((f.file, f.shape_id, f.model));
            if let Some(mesh) = self.refs.pick_mesh(f.file, f.shape_id).filter(|_| first) {
                sum += Counts { objects: 1, triangles: mesh.indices.len() as u64 / 3, vertices: mesh.positions.len() as u64 };
            }
        }
        self.files.insert(file, sum);
        sum
    }

    /// Summe über Nodes samt dem Inhalt ihrer Referenzdateien.
    fn with_references(&mut self, nodes: &[NodeId]) -> Counts {
        let mut sum = Counts::default();
        for &n in nodes {
            match self.map.kind(n) {
                NodeKind::Shape => sum += self.node(n),
                NodeKind::ReferenceNode => {
                    if let Some(file) = self.refs.node_file(self.map, n) {
                        sum += self.file(file);
                    }
                }
                _ => {}
            }
        }
        sum
    }
}

/// Zählung der letzten Auswahl; Verschieben ändert sie nicht.
#[derive(Default)]
pub struct StatsCache {
    /// Stand von Nodes und Referenzdateien.
    key: Option<[u64; 2]>,
    scene: Counts,
    selected: Vec<NodeId>,
    /// (ausgewählte Nodes, mit Teilbaum)
    selection: (Counts, Counts),
}

impl StatsCache {
    /// Nach dem Öffnen einer anderen Map: deren Zähler beginnen wieder von vorn.
    pub fn clear(&mut self) {
        *self = StatsCache::default();
    }

    fn update(&mut self, map: &MapDocument, refs: &RefLibrary) {
        let key = Some([map.node_revision(), refs.tree_revision]);
        let changed = self.key != key;
        if !changed && self.selected == map.selection.nodes() {
            return;
        }
        let mut counter = Counter { map, refs, files: HashMap::new() };
        if changed {
            self.key = key;
            self.scene = counter.with_references(map.nodes());
        }
        self.selected = map.selection.nodes().to_vec();
        self.selection = Default::default();
        for &n in &self.selected {
            self.selection.0 += counter.node(n);
        }
        for n in map.top_level(&self.selected) {
            self.selection.1 += counter.with_references(map.subtree(n));
        }
    }
}

#[derive(Debug, PartialEq)]
enum Line {
    Text(String),
    /// Beschriftung und eine Zelle je Spalte.
    Row(&'static str, Vec<String>),
}

/// Tausender mit geschütztem Leerzeichen getrennt.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('\u{a0}');
        }
        out.push(c);
    }
    out
}

fn lines(cfg: &StatsConfig, cache: &mut StatsCache, map: &MapDocument, refs: &RefLibrary, camera: &EditorCamera, s: &RenderStats) -> Vec<Line> {
    let mut out = Vec::new();
    let primary = map.selection.primary();
    if let Some(n) = primary {
        if cfg.name {
            let more = map.selection.len().saturating_sub(1);
            let name = map.name(n);
            out.push(Line::Text(if more > 0 { format!("{name} (+{more})") } else { name }));
        }
        if let Some(m) = map.world_matrix(n).filter(|_| cfg.distance) {
            out.push(Line::Text(t!("Distance {:.2} m", m.w_axis.truncate().distance(camera.position))));
        }
    }
    if cfg.table() && (primary.is_some() || cfg.scene) {
        cache.update(map, refs);
        let mut columns = Vec::new();
        if primary.is_some() {
            columns.push((t!("Node"), cache.selection.0));
            columns.push((t!("Subtree"), cache.selection.1));
        }
        if cfg.scene {
            columns.push((t!("Scene"), cache.scene));
        }
        out.push(Line::Row("", columns.iter().map(|c| c.0.to_string()).collect()));
        let mut row = |on: bool, label, value: fn(&Counts) -> u64| {
            if on {
                out.push(Line::Row(label, columns.iter().map(|c| grouped(value(&c.1))).collect()));
            }
        };
        row(cfg.objects, t!("Objects"), |c| c.objects);
        row(cfg.triangles, t!("Triangles"), |c| c.triangles);
        row(cfg.vertices, t!("Vertices"), |c| c.vertices);
    }
    if cfg.camera {
        let p = camera.position;
        out.push(Line::Text(t!("Camera {:.1} / {:.1} / {:.1}", p.x, p.y, p.z)));
    }
    if cfg.rendering {
        out.push(Line::Text(t!("{} / {} instances · {} draws · {:.2} M triangles · {} terrain chunks · culling {:.2} ms",
            s.visible_instances,
            s.instances,
            s.draw_calls,
            s.triangles as f64 / 1e6,
            s.terrain_chunks,
            s.cull_ms,
        )));
    }
    if cfg.foliage {
        out.push(Line::Text(t!("Foliage {} / {} instances · {} cells{} · {:.2} ms",
            s.foliage.visible,
            s.foliage.generated,
            s.foliage.cells,
            if s.foliage.pending > 0 { t!(" (+{} pending)", s.foliage.pending) } else { String::new() },
            s.foliage.cpu_ms,
        )));
    }
    out
}

/// Zeichnet die Anzeige ab der linken oberen Ecke von `area`.
#[allow(clippy::too_many_arguments)]
pub fn paint(painter: &egui::Painter, area: egui::Rect, font_size: f32, cfg: &StatsConfig, cache: &mut StatsCache, map: &MapDocument, refs: &RefLibrary, camera: &EditorCamera, stats: &RenderStats) {
    let cfg = cfg.checked();
    let font = FontId::proportional(font_size * cfg.scale);
    let gap = font.size * 1.2;
    let layout = |text: String| painter.layout(text, font.clone(), Color32::PLACEHOLDER, area.width().max(0.0));
    let lines = lines(&cfg, cache, map, refs, camera, stats);
    let mut label_width = 0.0f32;
    let mut widths: Vec<f32> = Vec::new();
    let laid: Vec<_> = lines.into_iter().map(|line| match line {
        Line::Text(text) => (layout(text), Vec::new()),
        Line::Row(label, cells) => {
            let label = layout(label.to_owned());
            label_width = label_width.max(label.size().x);
            let cells: Vec<_> = cells.into_iter().map(layout).collect();
            widths.resize(widths.len().max(cells.len()), 0.0);
            widths.iter_mut().zip(&cells).for_each(|(w, c)| *w = w.max(c.size().x));
            (label, cells)
        }
    }).collect();

    // Ohne Hintergrund bleibt die Schrift nur mit einem Rand in Gegenfarbe überall lesbar (Schnee, Himmel, Nacht).
    let outline = if cfg.color.luma() > 0.35 { Color32::BLACK } else { Color32::WHITE };
    let draw = |pos: egui::Pos2, galley: std::sync::Arc<egui::Galley>| {
        let shadow = outline.gamma_multiply(0.55 * cfg.opacity);
        for offset in [egui::vec2(1.0, 1.0), egui::vec2(-0.5, 0.5)] {
            painter.galley_with_override_text_color(pos + offset, galley.clone(), shadow);
        }
        painter.galley_with_override_text_color(pos, galley, cfg.color.c().gamma_multiply(cfg.opacity));
    };
    let mut y = area.top();
    for (label, cells) in laid {
        let height = cells.iter().map(|c| c.size().y).fold(label.size().y, f32::max);
        draw(egui::pos2(area.left(), y), label);
        let mut right = area.left() + label_width;
        for (cell, width) in cells.into_iter().zip(&widths) {
            right += gap + width;
            draw(egui::pos2(right - cell.size().x, y), cell);
        }
        y += height + 1.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use render::glam::Vec3;

    const MAP: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Asset><Export program="GIANTS Editor 64bit" version="10.0.14"/></Asset>
  <Scene>
    <Shape name="house" shapeId="1" translation="0 0 3" nodeId="1">
      <Shape name="door" shapeId="2" nodeId="2"/>
    </Shape>
    <Shape name="tree" shapeId="1" nodeId="3"/>
  </Scene>
</i3D>
"#;

    fn mesh(id: u32, triangles: u16) -> shapes::Entity {
        shapes::Entity::Mesh(shapes::Mesh {
            positions: vec![[0.0; 3]; triangles as usize + 2],
            indices: shapes::Indices::U16((0..triangles).flat_map(|t| [t, t + 1, t + 2]).collect()),
            ..crate::references::tests::tri_mesh(id, "m")
        })
    }

    fn map() -> (MapDocument, RefLibrary) {
        let mut file = shapes::ShapesFile::new(10, 1);
        file.entities = vec![mesh(1, 1200), mesh(2, 5)];
        let paths = scene::PathConfig::with_game_dir("G:/game");
        let map = MapDocument::from_document_with_shapes(i3dxml::Document::parse(MAP).unwrap(), Some("D:/t/t.i3d".into()), paths.clone(), Some(file));
        (map, RefLibrary::new(paths, 1, std::sync::Arc::new(|| {})))
    }

    fn select(map: &mut MapDocument, names: &[&str]) {
        let nodes: Vec<_> = names.iter().map(|n| map.find_by_name(n).unwrap()).collect();
        map.selection.set(nodes);
    }

    fn show(cfg: &StatsConfig, map: &MapDocument, refs: &RefLibrary) -> Vec<String> {
        let camera = EditorCamera { position: Vec3::ZERO, ..Default::default() };
        lines(cfg, &mut StatsCache::default(), map, refs, &camera, &RenderStats::default()).into_iter().map(|l| match l {
            Line::Text(t) => t,
            Line::Row(label, cells) => format!("{label}|{}", cells.join("|")).replace('\u{a0}', " "),
        }).collect()
    }

    #[test]
    fn default_shows_distance_and_polygons_of_node_subtree_and_scene() {
        let (mut map, refs) = map();
        select(&mut map, &["house"]);
        assert_eq!(show(&StatsConfig::default(), &map, &refs), [
            "Distance 3.00 m",
            "|Node|Subtree|Scene",
            "Triangles|1 200|1 205|2 405",
            "Vertices|1 202|1 209|2 411",
        ]);
    }

    #[test]
    fn without_selection_only_the_scene_is_counted() {
        let (map, refs) = map();
        let cfg = StatsConfig { name: true, ..Default::default() };
        assert_eq!(show(&cfg, &map, &refs), ["|Scene", "Triangles|2 405", "Vertices|2 411"]);
        assert!(show(&StatsConfig { scene: false, ..cfg }, &map, &refs).is_empty());
    }

    #[test]
    fn a_selected_child_is_not_counted_twice() {
        let (mut map, refs) = map();
        select(&mut map, &["house", "door"]);
        let cfg = StatsConfig { name: true, objects: true, vertices: false, scene: false, distance: false, ..Default::default() };
        assert_eq!(show(&cfg, &map, &refs), ["door (+1)", "|Node|Subtree", "Objects|2|2", "Triangles|1 205|1 205"]);
    }

    #[test]
    fn counts_follow_selection_and_deletion() {
        let (mut map, refs) = map();
        let mut cache = StatsCache::default();
        select(&mut map, &["house"]);
        cache.update(&map, &refs);
        assert_eq!((cache.selection.1.objects, cache.scene.objects), (2, 3));
        select(&mut map, &["door"]);
        cache.update(&map, &refs);
        assert_eq!((cache.selection.1.objects, cache.scene.objects), (1, 3));
        let door = map.find_by_name("door").unwrap();
        map.execute(scene::Command::DeleteNodes { nodes: vec![door] }).unwrap();
        cache.update(&map, &refs);
        assert_eq!((cache.selection.1.objects, cache.scene.objects), (0, 2));
    }

    #[test]
    fn loaded_references_count_for_subtree_and_scene() {
        use crate::references::tests::{temp_dir, tri_mesh, write_i3d};
        let dir = temp_dir("stats");
        let shapes = r#"<Shape name="a" shapeId="7" nodeId="1"/><Shape name="b" shapeId="7" translation="1 0 0" nodeId="2"/>"#;
        write_i3d(&dir, "part", "", "", shapes, vec![tri_mesh(7, "m")]);
        let scene = r#"<TransformGroup name="g" nodeId="1"><ReferenceNode name="r" referenceId="1" nodeId="2"/><ReferenceNode name="s" referenceId="1" nodeId="3"/></TransformGroup>"#;
        let file = write_i3d(&dir, "map", r#"<File fileId="1" filename="part.i3d"/>"#, "", scene, vec![]);
        let mut map = MapDocument::open(file).unwrap();
        let mut refs = RefLibrary::new(map.path_config().clone(), 1, std::sync::Arc::new(|| {}));
        refs.request_map(&map);
        let mut cache = StatsCache::default();
        select(&mut map, &["r"]);
        cache.update(&map, &refs);
        assert_eq!(cache.scene, Counts::default(), "noch nicht geladen");
        refs.load_blocking(&mut |_| Ok(0));
        cache.update(&map, &refs);
        assert_eq!(cache.selection, (Counts::default(), Counts { objects: 2, triangles: 2, vertices: 6 }));
        assert_eq!(cache.scene, Counts { objects: 4, triangles: 4, vertices: 12 });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn thousands_are_grouped() {
        assert_eq!([0, 999, 1000, 1234567].map(grouped), ["0", "999", "1\u{a0}000", "1\u{a0}234\u{a0}567"]);
    }
}
