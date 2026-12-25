//! Vorschau-Posen (Animated Objects und Clips abspielen, Füllstände): überschreiben nur die lokalen Matrizen und die
//! Sichtbarkeit im abgeleiteten Scenegraph, nie die i3d. Speichern, Kopieren, Undo und das Attribut-Fenster
//! sehen deshalb immer den gespeicherten Zustand. Jede Bearbeitung eines Nodes liest ihn neu aus der i3d und
//! beendet damit seine Vorschau; [`MapDocument::clear_preview`] stellt alle wieder her.
//!
//! Fenster benutzen [`MapDocument::drive_preview`]: Es gibt höchstens eine Vorschau, die zuletzt gestartete.

use super::*;

/// Fenster, dem die laufende Vorschau gehört.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewOwner {
    Placeable,
    Animation,
    /// Config-Preview: Fahrzeugkonfiguration am offenen Modell.
    Vehicle,
}

impl MapDocument {
    /// Vorschau-Pose setzen: (Node, lokale Transformation, eigene Sichtbarkeit).
    pub fn set_preview_pose(&mut self, poses: &[(NodeId, Transform, bool)]) {
        for &(n, t, vis) in poses {
            let Some(pos) = self.graph.pos(n) else { continue };
            self.previewed.insert(n, t);
            if let Some(r) = self.graph.set_local(pos, t.matrix(), vis) {
                self.changes.transforms_changed.extend_from_slice(&self.graph.order[r]);
            }
        }
    }

    /// Je Bild vom Fenster `owner` aufgerufen: zeigt genau `poses` (leer: keine Vorschau). `start`: Das Fenster zeigt
    /// erst seit diesem Bild etwas und löst damit die Vorschau eines anderen ab. `false`: Ein anderes Fenster hat
    /// übernommen, `owner` soll seine Vorschau beenden.
    pub fn drive_preview(&mut self, owner: PreviewOwner, start: bool, poses: &[(NodeId, Transform, bool)]) -> bool {
        let mine = self.preview_owner == Some(owner);
        if poses.is_empty() {
            if mine {
                self.clear_preview();
            }
            return true;
        }
        if !mine {
            if !start && self.preview_owner.is_some() {
                return false;
            }
            self.clear_preview();
            self.preview_owner = Some(owner);
        }
        let shown: HashSet<NodeId> = poses.iter().map(|p| p.0).collect();
        let stale: Vec<NodeId> = self.previewed.keys().copied().filter(|n| !shown.contains(n)).collect();
        self.clear_preview_of(&stale);
        self.set_preview_pose(poses);
        true
    }

    /// Die gerade gesetzten Posen gehören `owner` (auch, wenn es keine gibt). Vorher [`Self::clear_preview`] aufrufen.
    pub fn own_preview(&mut self, owner: PreviewOwner) {
        self.preview_owner = Some(owner);
    }

    pub fn preview_owner(&self) -> Option<PreviewOwner> {
        self.preview_owner
    }

    /// Lokale Transformation, wie der Viewport sie zeigt: Vorschau-Pose oder Wert der i3d.
    pub fn shown_transform(&self, n: NodeId) -> Transform {
        self.previewed.get(&n).copied().unwrap_or_else(|| self.local_transform(n))
    }

    /// Vorschau einzelner Nodes beenden (Zustand aus der i3d).
    pub fn clear_preview_of(&mut self, nodes: &[NodeId]) {
        for n in nodes {
            if self.previewed.remove(n).is_some() {
                if let Some(r) = self.graph.refresh_local(&self.doc, *n) {
                    self.changes.transforms_changed.extend_from_slice(&self.graph.order[r]);
                }
            }
        }
    }

    /// Alle Vorschau-Posen beenden.
    pub fn clear_preview(&mut self) {
        let nodes = self.preview_nodes();
        self.clear_preview_of(&nodes);
        self.preview_owner = None;
        self.preview_keying = false;
    }

    /// Nodes mit Vorschau-Pose.
    pub fn preview_nodes(&self) -> Vec<NodeId> {
        self.previewed.keys().copied().collect()
    }

    pub fn has_preview(&self) -> bool {
        !self.previewed.is_empty()
    }
}
