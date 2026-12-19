//! Vorschau-Posen (Animated Objects abspielen, Füllstände): überschreiben nur die lokalen Matrizen und die
//! Sichtbarkeit im abgeleiteten Scenegraph, nie die i3d. Speichern, Kopieren, Undo und das Attribut-Fenster
//! sehen deshalb immer den gespeicherten Zustand. Jede Bearbeitung eines Nodes liest ihn neu aus der i3d und
//! beendet damit seine Vorschau; [`MapDocument::clear_preview`] stellt alle wieder her.

use super::*;

impl MapDocument {
    /// Vorschau-Pose setzen: (Node, lokale Transformation, eigene Sichtbarkeit).
    pub fn set_preview_pose(&mut self, poses: &[(NodeId, Transform, bool)]) {
        for &(n, t, vis) in poses {
            let Some(pos) = self.graph.pos(n) else { continue };
            self.previewed.insert(n);
            let m = t.matrix();
            if self.graph.local[pos] == m && self.graph.own_visible[pos] == vis {
                continue;
            }
            self.graph.local[pos] = m;
            self.graph.own_visible[pos] = vis;
            let end = self.graph.end[pos] as usize;
            self.graph.update_range(pos, end);
            self.changes.transforms_changed.extend_from_slice(&self.graph.order[pos..end]);
        }
    }

    /// Vorschau einzelner Nodes beenden (Zustand aus der i3d).
    pub fn clear_preview_of(&mut self, nodes: &[NodeId]) {
        for n in nodes {
            if self.previewed.remove(n) {
                if let Some(r) = self.graph.refresh_local(&self.doc, *n) {
                    self.changes.transforms_changed.extend_from_slice(&self.graph.order[r]);
                }
            }
        }
    }

    /// Alle Vorschau-Posen beenden.
    pub fn clear_preview(&mut self) {
        let nodes: Vec<NodeId> = self.previewed.iter().copied().collect();
        self.clear_preview_of(&nodes);
    }

    /// Nodes mit Vorschau-Pose.
    pub fn preview_nodes(&self) -> Vec<NodeId> {
        self.previewed.iter().copied().collect()
    }

    pub fn has_preview(&self) -> bool {
        !self.previewed.is_empty()
    }
}
