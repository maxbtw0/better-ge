//! Navigationsmeshes im Viewport: Polygonkanten als Linien. Das ausgewählte ist immer zu sehen, die übrigen mit
//! Ansicht → Anzeigen → Navigation Meshes.

use render::glam::Vec3;
use scene::{MapDocument, NodeId, NodeKind};

use crate::spline_overlay::LineSegment;

/// Außenkanten, hier endet die begehbare Fläche.
pub const BORDER: [f32; 4] = [0.1, 0.95, 0.95, 1.0];
/// Kanten zwischen zwei Polygonen.
pub const INNER: [f32; 4] = [0.1, 0.5, 0.75, 1.0];
/// Über dem Boden (m), damit die Linien nicht darin verschwinden.
const LIFT: f32 = 0.02;

#[derive(Default)]
pub struct NavMeshView {
    /// Stand der gebauten Linien: Szenenrevision und gezeigte Nodes.
    shown: Option<(u64, Vec<NodeId>)>,
}

impl NavMeshView {
    /// Nach dem Öffnen einer anderen Map.
    pub fn reset(&mut self) {
        self.shown = self.shown.take().map(|_| (u64::MAX, Vec::new()));
    }

    /// Linien neu bauen, wenn sich Map, Auswahl oder Einstellung geändert haben (`None` = unverändert).
    pub fn lines_if_changed(&mut self, map: &MapDocument, all: bool) -> Option<Vec<LineSegment>> {
        let nodes: Vec<NodeId> =
            map.nodes_of_kind(NodeKind::NavigationMesh).filter(|&n| (all && map.is_visible(n)) || map.selection.contains(n)).collect();
        let revision = map.scene_revision();
        match &self.shown {
            None if nodes.is_empty() => return None,
            Some((r, shown)) if *shown == nodes && (*r == revision || nodes.is_empty() && *r != u64::MAX) => return None,
            _ => {}
        }
        let mut out = Vec::new();
        for &n in &nodes {
            let (Some(mesh), Some(world)) = (map.navmesh(n), map.world_matrix(n)) else { continue };
            let at = |i: u16| mesh.vertices.get(i as usize).map(|&v| (world.transform_point3(Vec3::from(v)) + Vec3::Y * LIFT).to_array());
            for (k, p) in mesh.polys.iter().enumerate() {
                for (i, &other) in p.neighbours.iter().enumerate() {
                    // Gemeinsame Kanten nur einmal
                    if other != u16::MAX && (other as usize) < k {
                        continue;
                    }
                    let (Some(a), Some(b)) = (at(p.vertices[i]), at(p.vertices[(i + 1) % p.vertices.len()])) else { continue };
                    out.push((a, b, if other == u16::MAX { BORDER } else { INNER }));
                }
            }
        }
        self.shown = Some((revision, nodes));
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_selected_or_all() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../scene/tests/navmesh/objects.i3d");
        let mut map = MapDocument::open(path).unwrap();
        let mut v = NavMeshView::default();
        assert!(v.lines_if_changed(&map, false).is_none(), "nichts zu zeigen");
        let n = map.find_by_name("m1").unwrap();
        map.selection.set([n]);
        let one = v.lines_if_changed(&map, false).unwrap();
        let mesh = map.navmesh(n).unwrap();
        let edges = |border: bool| mesh.polys.iter().flat_map(|p| &p.neighbours).filter(|&&o| (o == u16::MAX) == border).count();
        assert_eq!(one.iter().filter(|l| l.2 == BORDER).count(), edges(true));
        assert_eq!(one.iter().filter(|l| l.2 == INNER).count(), edges(false) / 2);
        assert!(v.lines_if_changed(&map, false).is_none(), "unverändert");
        assert!(v.lines_if_changed(&map, true).unwrap().len() > one.len());
        map.selection.set([]);
        assert_eq!(v.lines_if_changed(&map, false), Some(Vec::new()), "abschalten leert die Linien");
        assert!(v.lines_if_changed(&map, false).is_none());
    }
}
