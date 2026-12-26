//! PP-Höhenmanipulatoren im Viewport: die Höhen-Map als Gitter an der Stelle, an der sie wirkt.
//!
//! **[V] GE 10.0.14** (T27): 1 Pixel = 1 m, Pixel `i` liegt bei `i − (Breite − 1) / 2` (ganzzahlig), die Höhe ist der
//! 16-Bit-Wert / 256 in Metern, Pixel mit Wert 0 sind Löcher.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

use render::glam::Vec3;
use scene::{MapDocument, NodeId, NodeKind};

use crate::picking::{ray_triangle, Ray};
use crate::spline_overlay::LineSegment;

const COLOR: [f32; 4] = [0.55, 0.6, 0.65, 1.0];
const SELECTED: [f32; 4] = [0.25, 0.95, 0.35, 1.0];
/// Gitterlinien je Richtung; größere Bilder werden ausgedünnt.
const MAX_LINES: usize = 96;

/// Höhen-Map, für die Darstellung ausgedünnt.
#[derive(Debug, Default)]
pub struct HeightMap {
    /// Bildgröße in Pixeln (= Meter bei Skalierung 1).
    pub size: [u32; 2],
    /// Größte Höhe (m) bei Skalierung 1.
    pub max: f32,
    /// Lädt der GE die Datei (16-Bit-Graustufen)?
    pub valid: bool,
    xs: Vec<f32>,
    zs: Vec<f32>,
    /// Höhe je Gitterpunkt, 0 = Loch.
    heights: Vec<f32>,
}

/// Positionen der Gitterlinien, der letzte Pixel ist immer dabei.
fn samples(n: usize) -> Vec<usize> {
    let step = n.div_ceil(MAX_LINES).max(1);
    let mut out: Vec<usize> = (0..n).step_by(step).collect();
    if n > 0 && out.last() != Some(&(n - 1)) {
        out.push(n - 1);
    }
    out
}

impl HeightMap {
    fn new(w: u32, h: u32, value: impl Fn(usize) -> u8) -> HeightMap {
        let (cols, rows) = (samples(w as usize), samples(h as usize));
        let offset = |n: u32| (n.max(1) - 1) / 2;
        let at = |i: &usize, n: u32| *i as f32 - offset(n) as f32;
        HeightMap {
            size: [w, h],
            valid: true,
            max: f32::from((0..w as usize * h as usize).map(&value).max().unwrap_or(0)),
            heights: rows.iter().flat_map(|z| cols.iter().map(move |x| z * w as usize + x)).map(|i| f32::from(value(i))).collect(),
            xs: cols.iter().map(|i| at(i, w)).collect(),
            zs: rows.iter().map(|i| at(i, h)).collect(),
        }
    }

    fn point(&self, x: usize, z: usize) -> Option<Vec3> {
        let h = *self.heights.get(z * self.xs.len() + x)?;
        (h > 0.0 && x < self.xs.len()).then(|| Vec3::new(self.xs[x], h, self.zs[z]))
    }

    fn cells(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        (0..self.zs.len()).flat_map(|z| (0..self.xs.len()).map(move |x| (x, z)))
    }
}

type Cached = (Option<SystemTime>, Option<Arc<HeightMap>>);

/// Höhen-Map einer Datei; wird nur neu gelesen, wenn sich die Datei geändert hat.
pub fn load(path: &Path) -> Option<Arc<HeightMap>> {
    static CACHE: LazyLock<Mutex<HashMap<PathBuf, Cached>>> = LazyLock::new(Default::default);
    let file = assets::resolve_texture_path(path)?;
    let modified = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
    let mut cache = CACHE.lock().unwrap();
    if let Some((time, map)) = cache.get(&file) {
        if *time == modified {
            return map.clone();
        }
    }
    let map = match assets::load_rgba(&file, u32::MAX) {
        Ok((w, h, px)) => Some(Arc::new(HeightMap { valid: scene::insert::is_height_map(&file), ..HeightMap::new(w, h, |i| px[i * 4]) })),
        Err(e) => {
            tracing::warn!("{}", t!("Height map {}: {e}", file.display()));
            None
        }
    };
    cache.insert(file, (modified, map.clone()));
    map
}

/// Pfad der Höhen-Map eines Manipulators.
pub fn file(map: &MapDocument, node: NodeId) -> Option<&scene::FileEntry> {
    map.file(map.document().get_raw(node, "fileId")?.trim().parse().ok()?)
}

pub fn height_map(map: &MapDocument, node: NodeId) -> Option<Arc<HeightMap>> {
    load(&file(map, node)?.path)
}

#[derive(Default)]
pub struct ManipulatorView {
    /// Stand der gebauten Linien: Szenenrevision, gezeigte und davon ausgewählte Nodes.
    shown: Option<(u64, Vec<(NodeId, bool)>)>,
}

impl ManipulatorView {
    /// Nach dem Öffnen einer anderen Map.
    pub fn reset(&mut self) {
        self.shown = self.shown.take().map(|_| (u64::MAX, Vec::new()));
    }

    fn nodes(map: &MapDocument) -> Vec<(NodeId, bool)> {
        map.nodes_of_kind(NodeKind::HeightManipulator).map(|n| (n, map.selection.contains(n))).filter(|&(n, s)| s || map.is_visible(n)).collect()
    }

    /// Linien neu bauen, wenn sich Map oder Auswahl geändert haben (`None` = unverändert).
    pub fn lines_if_changed(&mut self, map: &MapDocument) -> Option<Vec<LineSegment>> {
        let nodes = Self::nodes(map);
        let revision = map.scene_revision();
        match &self.shown {
            None if nodes.is_empty() => return None,
            Some((r, shown)) if *shown == nodes && (*r == revision || nodes.is_empty() && *r != u64::MAX) => return None,
            _ => {}
        }
        let mut out = Vec::new();
        for &(n, selected) in &nodes {
            let (Some(heights), Some(world)) = (height_map(map, n), map.world_matrix(n)) else { continue };
            let color = if selected { SELECTED } else { COLOR };
            for (x, z) in heights.cells() {
                let Some(a) = heights.point(x, z) else { continue };
                let right = if x + 1 < heights.xs.len() { heights.point(x + 1, z) } else { None };
                for b in [right, heights.point(x, z + 1)].into_iter().flatten() {
                    out.push((world.transform_point3(a).to_array(), world.transform_point3(b).to_array(), color));
                }
            }
        }
        self.shown = Some((revision, nodes));
        Some(out)
    }
}

/// Vorderster sichtbarer Manipulator unter dem Strahl mit Abstand.
pub fn pick(map: &MapDocument, ray: &Ray) -> Option<(NodeId, f32)> {
    let mut best: Option<(NodeId, f32)> = None;
    for n in map.nodes_of_kind(NodeKind::HeightManipulator).filter(|&n| map.is_visible(n)) {
        let (Some(heights), Some(world)) = (height_map(map, n), map.world_matrix(n)) else { continue };
        for (x, z) in heights.cells().filter(|c| c.0 + 1 < heights.xs.len()) {
            let corners = [(x, z), (x + 1, z), (x + 1, z + 1), (x, z + 1)].map(|(x, z)| heights.point(x, z).map(|p| world.transform_point3(p)));
            for [a, b, c] in [[0, 1, 2], [0, 2, 3]].map(|t| t.map(|i| corners[i])) {
                let (Some(a), Some(b), Some(c)) = (a, b, c) else { continue };
                if let Some(t) = ray_triangle(ray.origin, ray.dir, a, b, c).filter(|&t| t > 0.0 && best.is_none_or(|b| t < b.1)) {
                    best = Some((n, t));
                }
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lage der Pixel wie im GE gemessen (8 → −3…4, 9 → −4…4, 33 → −16…16).
    #[test]
    fn pixels_lie_where_the_ge_puts_them() {
        for (n, first, last) in [(8, -3.0, 4.0), (9, -4.0, 4.0), (33, -16.0, 16.0)] {
            let m = HeightMap::new(n, n, |_| 1);
            assert_eq!((m.xs[0], *m.xs.last().unwrap()), (first, last));
        }
        let big = HeightMap::new(1024, 1000, |i| (i == 5) as u8 * 200);
        assert!(big.xs.len() <= MAX_LINES + 1 && *big.xs.last().unwrap() == 512.0);
        assert_eq!((big.size, big.max), ([1024, 1000], 200.0));
    }

    #[test]
    fn grid_is_shown_with_holes_and_can_be_picked() {
        let dir = std::env::temp_dir().join(format!("betterge_heightmanip_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("h.png");
        // 4 × 4, eine Ecke ist ein Loch
        let px: Vec<u8> = (0..16).flat_map(|i| if i == 0 { [0, 255] } else { [10, 0] }).collect();
        let mut encoder = png::Encoder::new(std::fs::File::create(&path).unwrap(), 4, 4);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Sixteen);
        encoder.write_header().unwrap().write_image_data(&px).unwrap();
        let mut map = MapDocument::from_document(i3dxml::Document::parse(r#"<i3D name="t" version="1.6"><Files/><Materials/><Shapes/><Scene/></i3D>"#).unwrap(), None, scene::PathConfig::default());
        let mut v = ManipulatorView::default();
        assert!(v.lines_if_changed(&map).is_none());
        let n = map.insert_height_manipulator(&path).unwrap();
        let lines = v.lines_if_changed(&map).unwrap();
        assert_eq!(lines.len(), 24 - 2, "zwei Kanten fehlen am Loch");
        assert!(lines.iter().all(|l| l.0[1] == 10.0 && l.2 == SELECTED));
        assert!(v.lines_if_changed(&map).is_none(), "unverändert");
        let down = |x: f32, z: f32| Ray { origin: Vec3::new(x, 50.0, z), dir: Vec3::NEG_Y };
        assert_eq!(pick(&map, &down(1.3, 1.2)), Some((n, 40.0)));
        assert_eq!(pick(&map, &down(-0.9, -0.95)), None, "Loch");
        map.selection.clear();
        assert_eq!(v.lines_if_changed(&map).unwrap()[0].2, COLOR);
        assert!(map.undo());
        assert_eq!(v.lines_if_changed(&map), Some(Vec::new()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
