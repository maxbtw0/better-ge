//! Exact undo/redo via arena slot snapshots.
//!
//! Every document edit records the raw state of all arena slots it touches before and after the edit
//! ([`i3dxml::RawNode`]), plus the range of slots it appended. Undo writes the "before" states back and frees
//! the appended slots, redo writes the "after" states. This restores the document byte-exactly (also for
//! non-canonical formatting) and keeps node ids stable across undo/redo.

use std::collections::{hash_map::Entry, HashMap, HashSet};
use std::ops::Range;

use i3dxml::{Document, NodeId, RawNode};

#[derive(Clone, Debug)]
pub(crate) struct Delta {
    /// pre-existing slots: (id, before, after)
    touched: Vec<(NodeId, RawNode, RawNode)>,
    /// slots appended by the edit with their state after the edit
    appended_start: usize,
    appended: Vec<RawNode>,
    /// tree structure changed (insert/remove/move)
    pub structural: bool,
    pub scene_move: Option<SceneMove>,
    /// elements whose attributes may have changed
    pub attr_nodes: Vec<NodeId>,
    /// Only transform/visibility attributes of scene nodes changed.
    pub pose: bool,
    /// Strings interned by the (last merged) edit, as range of the document's string buffer.
    text: Range<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct SceneMove {
    pub nodes: Vec<NodeId>,
    pub parents: Vec<NodeId>,
}

/// [`Delta::text`] of an edit whose strings are not one contiguous range.
const NO_TEXT: Range<usize> = usize::MAX..usize::MAX;

impl Delta {
    pub fn undo(&self, doc: &mut Document) {
        for (id, before, _) in self.touched.iter().rev() {
            doc.restore_raw_node(*id, before.clone());
        }
        for i in self.appended_range() {
            doc.restore_raw_node(NodeId::from_index(i), RawNode::default());
        }
    }

    pub fn redo(&self, doc: &mut Document) {
        for (i, raw) in self.appended_range().zip(&self.appended) {
            doc.restore_raw_node(NodeId::from_index(i), raw.clone());
        }
        for (id, _, after) in &self.touched {
            doc.restore_raw_node(*id, after.clone());
        }
    }

    fn appended_range(&self) -> Range<usize> {
        self.appended_start..self.appended_start + self.appended.len()
    }

    /// Slots touched (pre-existing ones and appended ones).
    pub fn slots(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.touched.iter().map(|t| t.0).chain(self.appended_range().map(NodeId::from_index))
    }

    /// Merge a later attribute-only delta on the same slots into this one (keeps our "before").
    pub fn try_merge(&mut self, later: &Delta) -> bool {
        if self.structural
            || later.structural
            || !self.appended.is_empty()
            || !later.appended.is_empty()
            || self.touched.len() != later.touched.len()
            || self.touched.iter().zip(&later.touched).any(|(a, b)| a.0 != b.0)
        {
            return false;
        }
        for (a, b) in self.touched.iter_mut().zip(&later.touched) {
            a.2 = b.2.clone();
        }
        self.pose &= later.pose;
        self.text = later.text.clone();
        true
    }

    /// Combine consecutive attribute-only edits into one, whatever nodes they touch. `Err` returns them unchanged.
    pub fn squash(deltas: Vec<Delta>) -> Result<Delta, Vec<Delta>> {
        if deltas.is_empty() || deltas.iter().any(|d| d.structural || !d.appended.is_empty()) {
            return Err(deltas);
        }
        let mut deltas = deltas.into_iter();
        let mut all = deltas.next().expect("not empty");
        let mut index: HashMap<NodeId, usize> = all.touched.iter().enumerate().map(|(i, t)| (t.0, i)).collect();
        let mut attr_nodes: HashSet<NodeId> = all.attr_nodes.iter().copied().collect();
        for d in deltas {
            for (id, before, after) in d.touched {
                match index.entry(id) {
                    Entry::Occupied(e) => all.touched[*e.get()].2 = after,
                    Entry::Vacant(e) => {
                        e.insert(all.touched.len());
                        all.touched.push((id, before, after));
                    }
                }
            }
            all.attr_nodes.extend(d.attr_nodes.into_iter().filter(|n| attr_nodes.insert(*n)));
            all.pose &= d.pose;
            // strings of several edits are mixed: never cut them off
            all.text = NO_TEXT;
        }
        Ok(all)
    }

    /// Take back this attribute-only edit of exactly `nodes` in the document, so that [`finish_repeat`](Self::finish_repeat)
    /// can replace its result. Cheaper than recording and merging a new edit, and the strings of the previous result
    /// are dropped instead of piling up. `false` (nothing done) if the edit was a different one.
    pub fn begin_repeat(&self, doc: &mut Document, nodes: impl ExactSizeIterator<Item = NodeId>) -> bool {
        if self.structural
            || !self.appended.is_empty()
            || self.text == NO_TEXT
            || self.text.end != doc.text_len()
            || self.touched.len() != nodes.len()
            || !self.touched.iter().map(|t| t.0).eq(nodes)
        {
            return false;
        }
        for (id, before, _) in &self.touched {
            doc.restore_attrs(*id, before);
        }
        doc.truncate_text(self.text.start);
        true
    }

    pub fn finish_repeat(&mut self, doc: &Document) {
        for (id, _, after) in &mut self.touched {
            doc.store_attrs(*id, after);
        }
        self.text.end = doc.text_len();
    }
}

/// Record an edit: snapshot `slots` (deduplicated), run `f`, snapshot again. On error the document is
/// rolled back and no delta is produced.
pub(crate) fn record<T, E>(
    doc: &mut Document,
    slots: impl IntoIterator<Item = NodeId>,
    structural: bool,
    attr_nodes: Vec<NodeId>,
    f: impl FnOnce(&mut Document) -> Result<T, E>,
) -> Result<(T, Delta), E> {
    let mut seen = HashSet::new();
    let ids: Vec<NodeId> = slots.into_iter().filter(|id| seen.insert(*id)).collect();
    let before: Vec<RawNode> = ids.iter().map(|&i| doc.raw_node(i)).collect();
    let start = doc.slot_count();
    let text = doc.text_len();
    match f(doc) {
        Ok(v) => {
            let touched = ids.iter().zip(before).map(|(&i, b)| (i, b, doc.raw_node(i))).collect();
            let appended = (start..doc.slot_count()).map(|i| doc.raw_node(NodeId::from_index(i))).collect();
            Ok((v, Delta { touched, appended_start: start, appended, structural, scene_move: None, attr_nodes, pose: false, text: text..doc.text_len() }))
        }
        Err(e) => {
            for (&i, b) in ids.iter().zip(before).rev() {
                doc.restore_raw_node(i, b);
            }
            for i in start..doc.slot_count() {
                doc.restore_raw_node(NodeId::from_index(i), RawNode::default());
            }
            Err(e)
        }
    }
}

/// Slots a structural edit of `id` can touch: its parent element, the parent's text children (whitespace
/// that gets created/freed) and the whole subtree of `id` (re-indented or freed).
pub(crate) fn structural_slots(doc: &Document, id: NodeId, out: &mut Vec<NodeId>) {
    if let Some(p) = doc.parent(id) {
        parent_slots(doc, p, out);
    }
    subtree_slots(doc, id, out);
}

/// A parent element and its text children.
pub(crate) fn parent_slots(doc: &Document, parent: NodeId, out: &mut Vec<NodeId>) {
    out.push(parent);
    out.extend(doc.child_nodes(parent).iter().copied().filter(|&c| !doc.is_element(c)));
}

/// `id` and all descendants including text nodes.
pub(crate) fn subtree_slots(doc: &Document, id: NodeId, out: &mut Vec<NodeId>) {
    let mut stack = vec![id];
    while let Some(n) = stack.pop() {
        out.push(n);
        if doc.is_element(n) {
            stack.extend_from_slice(doc.child_nodes(n));
        }
    }
}

impl Step {
    pub fn is_empty(&self) -> bool {
        self.deltas.is_empty() && self.splines.is_empty() && self.meshes.is_empty() && self.raster.is_empty() && self.xml.is_empty() && self.mod_xml.is_empty() && self.animation.is_none()
    }
}

/// One undo step (a single command or a transaction).
#[derive(Clone, Debug)]
pub(crate) struct Step {
    pub id: u64,
    pub label: String,
    pub deltas: Vec<Delta>,
    /// Geänderte Spline-CVs (`.i3d.shapes`).
    pub splines: Vec<SplineDelta>,
    /// Ersetzte, angelegte oder entfernte Shapes-Entities (Meshes aus Blender, Einfügen).
    pub meshes: Vec<MeshDelta>,
    /// Änderungen an Heightmap, Weights und Data Planes in ihrer Reihenfolge (Malen und Umbauten gemischt).
    pub raster: Vec<crate::terrain_edit::RasterDelta>,
    /// Änderungen an der Placeable-XML (höchstens ein Eintrag: erster Vorher-, letzter Nachher-Stand).
    pub xml: Vec<XmlDelta>,
    /// Änderungen an `modDesc.xml` und Shop-XMLs, höchstens ein Eintrag je Datei.
    pub mod_xml: Vec<ModDelta>,
    /// Kennung des Eingabefelds: weitere Änderungen darin gehören zum selben Schritt.
    pub merge: Option<u64>,
    /// Animation auf der jeweils anderen Seite des Schritts (außen `None` = unverändert). Undo und Redo tauschen sie mit
    /// der aktuellen.
    pub animation: Option<Option<std::sync::Arc<anim::Animation>>>,
}

/// Eine XML des Mods vor und nach einer Bearbeitung.
#[derive(Clone)]
pub(crate) struct ModDelta {
    pub file: String,
    pub before: Box<Document>,
    pub after: Box<Document>,
}

impl std::fmt::Debug for ModDelta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ModDelta({})", self.file)
    }
}

/// Placeable-XML vor und nach einer Bearbeitung (ganze Dokumente, die Dateien sind klein).
#[derive(Clone)]
pub(crate) struct XmlDelta {
    pub before: Box<Document>,
    pub after: Box<Document>,
}

impl std::fmt::Debug for XmlDelta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("XmlDelta")
    }
}

/// Eine Entity der `.i3d.shapes` vor und nach einer Bearbeitung (`None` = nicht vorhanden).
#[derive(Clone, Debug)]
pub(crate) struct MeshDelta {
    pub shape_id: u32,
    /// Position in `ShapesFile::entities` (vorher bzw. beim Anlegen), damit Undo die Reihenfolge wiederherstellt.
    pub index: usize,
    pub before: Option<Box<shapes::Entity>>,
    pub after: Option<Box<shapes::Entity>>,
}

/// CVs einer Spline-Entity vor und nach einer Bearbeitung.
#[derive(Clone, Debug)]
pub(crate) struct SplineDelta {
    pub shape_id: u32,
    pub before: Vec<[f32; 3]>,
    pub after: Vec<[f32; 3]>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct History {
    pub undo: Vec<Step>,
    pub redo: Vec<Step>,
    next_id: u64,
    limit: Option<usize>,
    // Zustand unmittelbar vor dem ältesten noch erreichbaren Schritt.
    base_id: u64,
    /// id of the top undo entry at the last save (0 = empty history)
    pub saved_id: u64,
    /// open transaction
    pub open: Option<Step>,
    /// Running calls of `with_transaction`.
    pub nested: usize,
}

impl History {
    pub fn new_entry(&mut self, label: impl Into<String>) -> Step {
        self.next_id += 1;
        Step {
            id: self.next_id,
            label: label.into(),
            deltas: Vec::new(),
            splines: Vec::new(),
            meshes: Vec::new(),
            raster: Vec::new(),
            xml: Vec::new(),
            mod_xml: Vec::new(),
            merge: None,
            animation: None,
        }
    }

    pub fn top_id(&self) -> u64 {
        self.undo.last().map_or(self.base_id, |e| e.id)
    }

    pub fn push(&mut self, entry: Step) {
        if entry.is_empty() {
            return;
        }
        self.redo.clear();
        self.undo.push(entry);
        self.trim();
    }

    pub fn set_limit(&mut self, steps: usize) {
        self.limit = Some(steps.clamp(1, 256));
        self.trim();
    }

    fn trim(&mut self) {
        let limit = self.limit.unwrap_or(32);
        if self.undo.len() > limit {
            let count = self.undo.len() - limit;
            self.base_id = self.undo[count - 1].id;
            self.undo.drain(..count);
        }
        // Redo läuft rückwärts. Die dem aktuellen Zustand nächsten Schritte behalten.
        let excess = (self.undo.len() + self.redo.len()).saturating_sub(limit);
        self.redo.drain(..excess);
    }
}
