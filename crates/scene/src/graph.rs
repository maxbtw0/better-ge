//! Derived scenegraph: flat pre-order arrays of all scene nodes under `<Scene>` with local/world matrices
//! and effective visibility. Rebuilt from the [`i3dxml::Document`] after structural edits; transform and
//! visibility edits update only the affected subtree (a contiguous range in pre-order).

use std::collections::HashSet;

use glam::{Mat4, Vec3};
use i3dxml::{Document, NodeId};

use crate::math::{parse_vec3, Transform};

const NONE: u32 = u32::MAX;

/// Tags that are always scene nodes (even without `nodeId`). Any other element under `<Scene>` is a scene
/// node if it has a `nodeId` attribute; everything else (terrain `Layers`, `FoliageSystem`, `OccluderLods`,
/// ...) is node data and skipped together with its subtree.
pub const NODE_TAGS: &[&str] = &[
    "TransformGroup",
    "Shape",
    "Light",
    "Camera",
    "ReferenceNode",
    "TerrainTransformGroup",
    "NavigationMesh",
    "Dummy",
    "Note",
    "PPHeightManipulator",
    "AudioSource",
    "Particle",
    "Spline",
];

/// Coarse node type (the exact tag is always available via [`crate::MapDocument::tag`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeKind {
    TransformGroup,
    Shape,
    Light,
    Camera,
    ReferenceNode,
    TerrainTransformGroup,
    NavigationMesh,
    Dummy,
    Note,
    AudioSource,
    HeightManipulator,
    Other,
}

impl NodeKind {
    pub fn from_tag(tag: &str) -> NodeKind {
        match tag {
            "TransformGroup" => NodeKind::TransformGroup,
            "Shape" => NodeKind::Shape,
            "Light" => NodeKind::Light,
            "Camera" => NodeKind::Camera,
            "ReferenceNode" => NodeKind::ReferenceNode,
            "TerrainTransformGroup" => NodeKind::TerrainTransformGroup,
            "NavigationMesh" => NodeKind::NavigationMesh,
            "Dummy" => NodeKind::Dummy,
            "Note" => NodeKind::Note,
            "AudioSource" => NodeKind::AudioSource,
            "PPHeightManipulator" => NodeKind::HeightManipulator,
            _ => NodeKind::Other,
        }
    }
}

/// `true` if element `id` (whose parent is `<Scene>` or a scene node) is a scene node.
pub fn is_scene_node(doc: &Document, id: NodeId) -> bool {
    NODE_TAGS.contains(&doc.tag(id)) || doc.get_raw(id, "nodeId").is_some()
}

/// Attributes the scenegraph keeps for every node, so that lookups over a whole map do not have to read the document.
#[derive(Clone, Copy, Debug)]
pub struct NodeAttrs {
    pub transform: Transform,
    /// Own visibility.
    pub visible: bool,
    pub node_id: Option<u32>,
    /// Has `skinBindNodeIds`.
    pub skin: bool,
}

pub fn read_attrs(doc: &Document, id: NodeId) -> NodeAttrs {
    let mut a = NodeAttrs { transform: Transform::IDENTITY, visible: true, node_id: None, skin: false };
    for (k, v) in doc.attrs(id) {
        match k {
            "translation" => a.transform.translation = parse_vec3(v, Vec3::ZERO),
            "rotation" => a.transform.rotation_deg = parse_vec3(v, Vec3::ZERO),
            "scale" => a.transform.scale = parse_vec3(v, Vec3::ONE),
            "visibility" => a.visible = v != "false",
            "nodeId" => a.node_id = v.parse().ok(),
            "skinBindNodeIds" => a.skin = true,
            _ => {}
        }
    }
    a
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SceneGraph {
    pub scene: Option<NodeId>,
    /// pre-order list of scene nodes
    pub order: Vec<NodeId>,
    pub parent: Vec<u32>,
    /// exclusive end of the subtree in `order`
    pub end: Vec<u32>,
    pub kind: Vec<NodeKind>,
    pub local: Vec<Mat4>,
    pub world: Vec<Mat4>,
    pub own_visible: Vec<bool>,
    pub node_id: Vec<Option<u32>>,
    pub skin: Vec<bool>,
    pub visible: Vec<bool>,
    /// arena index -> position in `order` (NONE if not a scene node)
    pub pos_of: Vec<u32>,
    /// `tick` of the last change of the world matrix or visibility, per position
    changed: Vec<u64>,
    tick: u64,
}

/// Freshly read subtrees that become `order[start..]`.
#[derive(Default)]
struct Part {
    order: Vec<NodeId>,
    parent: Vec<u32>,
    end: Vec<u32>,
    kind: Vec<NodeKind>,
    local: Vec<Mat4>,
    own_visible: Vec<bool>,
    node_id: Vec<Option<u32>>,
    skin: Vec<bool>,
}

impl Part {
    /// Attributes of nodes that `known` finds in a graph are taken from there.
    fn read<'a>(doc: &Document, roots: Vec<NodeId>, parent: u32, start: u32, known: impl Fn(NodeId) -> Option<(&'a SceneGraph, usize)>) -> Part {
        let mut g = Part::default();
        // explicit stack: (element, parent pos); children pushed in reverse to keep document order
        let mut stack: Vec<(NodeId, u32)> = roots.into_iter().rev().map(|n| (n, parent)).collect();
        // ends are filled when a subtree is closed: track open ancestors
        let mut open: Vec<u32> = Vec::new();
        while let Some((id, ppos)) = stack.pop() {
            let pos = start + g.order.len() as u32;
            // close finished subtrees: everything on `open` that is not an ancestor-or-self of ppos
            while let Some(&top) = open.last().filter(|&&top| top != ppos) {
                g.end[(top - start) as usize] = pos;
                open.pop();
            }
            g.order.push(id);
            g.parent.push(ppos);
            g.end.push(NONE);
            match known(id) {
                Some((o, p)) => {
                    g.kind.push(o.kind[p]);
                    g.local.push(o.local[p]);
                    g.own_visible.push(o.own_visible[p]);
                    g.node_id.push(o.node_id[p]);
                    g.skin.push(o.skin[p]);
                }
                None => {
                    g.kind.push(NodeKind::from_tag(doc.tag(id)));
                    let a = read_attrs(doc, id);
                    g.local.push(a.transform.matrix());
                    g.own_visible.push(a.visible);
                    g.node_id.push(a.node_id);
                    g.skin.push(a.skin);
                }
            }
            open.push(pos);
            for &c in doc.child_nodes(id).iter().rev() {
                if known(c).is_some() || (doc.is_element(c) && is_scene_node(doc, c)) {
                    stack.push((c, pos));
                }
            }
        }
        let n = start + g.order.len() as u32;
        for p in open {
            g.end[(p - start) as usize] = n;
        }
        g
    }
}

/// Range of old positions whose nodes are replaced by the subtrees `new`; its parent is kept.
struct Window {
    parent: Option<usize>,
    old: std::ops::Range<usize>,
    new: Vec<NodeId>,
}

/// Move the kept `segments` (old range, shift) in place.
fn shift_segments<T: Copy>(v: &mut Vec<T>, segments: &[(std::ops::Range<usize>, isize)], new_len: usize, fill: T) {
    if new_len > v.len() {
        v.resize(new_len, fill);
    }
    let mut shift = |(range, by): &(std::ops::Range<usize>, isize)| v.copy_within(range.clone(), (range.start as isize + by) as usize);
    // New positions keep the order, so nothing is overwritten before it was moved.
    segments.iter().filter(|s| s.1 < 0).for_each(&mut shift);
    segments.iter().rev().filter(|s| s.1 > 0).for_each(&mut shift);
    v.truncate(new_len);
}

/// Result of [`SceneGraph::update_structure`].
pub(crate) struct StructureEdit {
    pub read: Vec<ReadAgain>,
    pub removed: Vec<NodeId>,
}

/// The nodes from position `start` on were read again.
pub(crate) struct ReadAgain {
    pub start: usize,
    /// Previous state of each of them, `None` for new nodes.
    pub previous: Vec<Option<OldState>>,
}

pub(crate) struct OldState {
    pub parent: Option<NodeId>,
    pub world: Mat4,
    pub visible: bool,
}

impl SceneGraph {
    pub fn build(doc: &Document) -> SceneGraph {
        let mut g = SceneGraph { scene: doc.find(doc.root(), "Scene"), ..Default::default() };
        g.pos_of = vec![NONE; doc.slot_count()];
        let Some(scene) = g.scene else { return g };
        let roots: Vec<NodeId> = doc.children(scene).filter(|&c| is_scene_node(doc, c)).collect();
        let part = Part::read(doc, roots, NONE, 0, |_| None);
        for (i, id) in part.order.iter().enumerate() {
            g.pos_of[id.index()] = i as u32;
        }
        let n = part.order.len();
        (g.order, g.parent, g.end) = (part.order, part.parent, part.end);
        (g.kind, g.local, g.own_visible, g.node_id, g.skin) = (part.kind, part.local, part.own_visible, part.node_id, part.skin);
        g.world = vec![Mat4::IDENTITY; n];
        g.visible = vec![true; n];
        g.changed = vec![0; n];
        g.update_range(0, n);
        g
    }

    /// Follow a structural edit of the document. `touched` are all elements the edit may have changed, including the
    /// parents of inserted, removed and moved nodes; attributes of nodes in `changed` are read again. Only the subtrees
    /// at the changed places are replaced. `None` if no scene node is involved.
    pub fn update_structure(&mut self, doc: &Document, touched: &[NodeId], changed: &HashSet<NodeId>) -> Option<StructureEdit> {
        let scene = doc.find(doc.root(), "Scene");
        if self.pos_of.len() < doc.slot_count() {
            self.pos_of.resize(doc.slot_count(), NONE);
        }
        // Old positions of everything touched; `top` if the children of the scene itself may have changed.
        let mut top = scene != self.scene || touched.iter().any(|&n| Some(n) == scene);
        let mut dirty: Vec<usize> = changed.iter().filter_map(|&n| self.pos(n)).collect();
        for &n in touched {
            if let Some(p) = self.pos(n) {
                dirty.push(p);
            } else if doc.is_element(n) {
                // a new node, or data inside of a node
                match doc.parent(n) {
                    Some(p) if Some(p) == scene => top = true,
                    Some(p) => dirty.extend(self.pos(p)),
                    None => {}
                }
            }
        }
        if !top && dirty.is_empty() {
            return None;
        }
        dirty.sort_unstable();
        dirty.dedup();
        self.scene = scene;
        let mut windows = Vec::new();
        self.find_windows(doc, None, top, &dirty, changed, &mut windows);
        Some(self.replace_windows(doc, windows, changed))
    }

    /// Changed places below `parent` in document order. `compare`: its child list may have changed.
    fn find_windows(&self, doc: &Document, parent: Option<usize>, compare: bool, dirty: &[usize], changed: &HashSet<NodeId>, out: &mut Vec<Window>) {
        let old: Vec<usize> = self.children_of(parent).collect();
        let (mut before, mut after) = (old.len(), 0);
        let mut new = Vec::new();
        if compare {
            if let Some(element) = parent.map(|p| self.order[p]).or(self.scene) {
                new.extend(doc.children(element).filter(|&c| self.pos(c).is_some() || is_scene_node(doc, c)));
            }
            let same = |&(&o, &n): &(&usize, &NodeId)| self.order[o] == n;
            before = old.iter().zip(&new).take_while(same).count();
            after = old[before..].iter().rev().zip(new[before..].iter().rev()).take_while(same).count();
        }
        let kept = |from: usize, to: usize, out: &mut Vec<Window>| {
            for &c in &old[from..to] {
                let end = self.end[c] as usize;
                let inside = &dirty[dirty.partition_point(|&d| d < c)..];
                let inside = &inside[..inside.partition_point(|&d| d < end)];
                if inside.is_empty() {
                    continue;
                }
                if changed.contains(&self.order[c]) {
                    out.push(Window { parent, old: c..end, new: vec![self.order[c]] });
                } else {
                    self.find_windows(doc, Some(c), inside[0] == c, inside, changed, out);
                }
            }
        };
        kept(0, before, out);
        let (old_end, new_end) = (old.len() - after, if compare { new.len() - after } else { before });
        if before < old_end || before < new_end {
            let parent_end = parent.map_or(self.order.len(), |p| self.end[p] as usize);
            let at = |i: usize| old.get(i).copied().unwrap_or(parent_end);
            out.push(Window { parent, old: at(before)..at(old_end), new: new[before..new_end].to_vec() });
        }
        kept(old_end, old.len(), out);
    }

    fn replace_windows(&mut self, doc: &Document, windows: Vec<Window>, changed: &HashSet<NodeId>) -> StructureEdit {
        // Growth of the array by all windows before the i-th one.
        let mut growth = vec![0isize];
        // The parent of a window is kept: it moves by the windows before it.
        let shift_at = |growth: &[isize], pos: usize| growth[windows[..growth.len() - 1].partition_point(|w| w.old.end <= pos && w.old.start <= pos)];
        let mut parts = Vec::with_capacity(windows.len());
        for w in &windows {
            let ppos = w.parent.map_or(NONE, |p| (p as isize + shift_at(&growth, p)) as u32);
            let shift = *growth.last().unwrap();
            let start = (w.old.start as isize + shift) as usize;
            let part = Part::read(doc, w.new.clone(), ppos, start as u32, |id| {
                self.pos(id).filter(|_| !changed.contains(&id)).map(|p| (&*self, p))
            });
            growth.push(shift + part.order.len() as isize - w.old.len() as isize);
            parts.push((start, part));
        }
        let state = |p: usize| OldState { parent: self.parent_of(p).map(|p| self.order[p]), world: self.world[p], visible: self.visible[p] };
        let read: Vec<ReadAgain> = parts
            .iter()
            .map(|(start, part)| ReadAgain { start: *start, previous: part.order.iter().map(|&n| self.pos(n).map(state)).collect() })
            .collect();
        let gone: Vec<NodeId> = windows.iter().flat_map(|w| self.order[w.old.clone()].iter().copied()).collect();
        for n in &gone {
            self.pos_of[n.index()] = NONE;
        }
        for (start, part) in &parts {
            for (i, n) in part.order.iter().enumerate() {
                self.pos_of[n.index()] = (start + i) as u32;
            }
        }
        let removed = gone.into_iter().filter(|n| self.pos_of[n.index()] == NONE).collect();

        // Kept nodes between the windows: (old range, shift).
        let old_len = self.order.len();
        let segments: Vec<(std::ops::Range<usize>, isize)> = (0..=windows.len())
            .map(|i| {
                let from = if i == 0 { 0 } else { windows[i - 1].old.end };
                (from..windows.get(i).map_or(old_len, |w| w.old.start), growth[i])
            })
            .filter(|(r, _)| !r.is_empty())
            .collect();
        // A window at the end of a node belongs to that node and its ancestors, but not to what ends there as well.
        for (i, w) in windows.iter().enumerate() {
            let mut ancestor = w.parent;
            while let Some(p) = ancestor {
                self.end[p] = (self.end[p] as isize + growth[i + 1] - growth[i]) as u32;
                ancestor = self.parent_of(p);
            }
        }
        for (range, shift) in &segments {
            for i in range.clone() {
                self.end[i] = (self.end[i] as isize + shift) as u32;
                let p = self.parent[i];
                if p != NONE {
                    let by = if p as usize >= range.start { *shift } else { shift_at(&growth, p as usize) };
                    self.parent[i] = (p as isize + by) as u32;
                }
                if *shift != 0 {
                    self.pos_of[self.order[i].index()] = (i as isize + shift) as u32;
                }
            }
        }
        let new_len = (old_len as isize + growth.last().unwrap()) as usize;
        macro_rules! replace {
            ($($field:ident: $fill:expr, $part:expr;)*) => {$(
                shift_segments(&mut self.$field, &segments, new_len, $fill);
                for (start, part) in &parts {
                    let target = &mut self.$field[*start..start + part.order.len()];
                    #[allow(clippy::redundant_closure_call)]
                    ($part)(target, part);
                }
            )*};
        }
        replace! {
            order: self.scene.unwrap_or(doc.root()), |t: &mut [NodeId], p: &Part| t.copy_from_slice(&p.order);
            parent: NONE, |t: &mut [u32], p: &Part| t.copy_from_slice(&p.parent);
            end: NONE, |t: &mut [u32], p: &Part| t.copy_from_slice(&p.end);
            kind: NodeKind::Other, |t: &mut [NodeKind], p: &Part| t.copy_from_slice(&p.kind);
            local: Mat4::IDENTITY, |t: &mut [Mat4], p: &Part| t.copy_from_slice(&p.local);
            own_visible: true, |t: &mut [bool], p: &Part| t.copy_from_slice(&p.own_visible);
            node_id: None, |t: &mut [Option<u32>], p: &Part| t.copy_from_slice(&p.node_id);
            skin: false, |t: &mut [bool], p: &Part| t.copy_from_slice(&p.skin);
            world: Mat4::IDENTITY, |_: &mut [Mat4], _: &Part| ();
            visible: true, |_: &mut [bool], _: &Part| ();
            changed: 0, |_: &mut [u64], _: &Part| ();
        }
        for (w, (start, part)) in windows.iter().zip(&parts) {
            self.update_range(*start, start + part.order.len());
            let mut ancestor = w.parent.map(|p| (p as isize + shift_at(&growth, p)) as usize);
            while let Some(p) = ancestor {
                self.changed[p] = self.tick;
                ancestor = self.parent_of(p);
            }
        }
        StructureEdit { read, removed }
    }

    /// First difference to `other` apart from change counters (check of the partial update).
    #[cfg(debug_assertions)]
    pub fn difference(&self, other: &SceneGraph) -> Option<&'static str> {
        let used = |g: &SceneGraph| g.pos_of.iter().enumerate().filter(|(_, p)| **p != NONE).map(|(i, p)| (i, *p)).collect::<Vec<_>>();
        [
            ("scene", self.scene == other.scene),
            ("order", self.order == other.order),
            ("parent", self.parent == other.parent),
            ("end", self.end == other.end),
            ("kind", self.kind == other.kind),
            ("local", self.local == other.local),
            ("world", self.world == other.world),
            ("own_visible", self.own_visible == other.own_visible),
            ("node_id", self.node_id == other.node_id),
            ("skin", self.skin == other.skin),
            ("visible", self.visible == other.visible),
            ("pos_of", used(self) == used(other)),
        ]
        .into_iter()
        .find(|(_, same)| !same)
        .map(|(name, _)| name)
    }

    /// Recompute world matrices and effective visibility for `order[from..to]` (parents must be up to date).
    pub fn update_range(&mut self, from: usize, to: usize) {
        self.tick += 1;
        self.changed[from..to].fill(self.tick);
        for i in from..to {
            let p = self.parent[i];
            if p == NONE {
                self.world[i] = self.local[i];
                self.visible[i] = self.own_visible[i];
            } else {
                let p = p as usize;
                self.world[i] = self.world[p] * self.local[i];
                self.visible[i] = self.visible[p] && self.own_visible[i];
            }
        }
    }

    pub fn pos(&self, id: NodeId) -> Option<usize> {
        match self.pos_of.get(id.index()) {
            Some(&p) if p != NONE => Some(p as usize),
            _ => None,
        }
    }

    /// Re-read the attributes of one node and update its subtree. Returns the subtree range, or
    /// `None` if the node is unknown or its local matrix and visibility did not change.
    pub fn refresh_local(&mut self, doc: &Document, id: NodeId) -> Option<std::ops::Range<usize>> {
        let pos = self.pos(id)?;
        let a = read_attrs(doc, id);
        self.node_id[pos] = a.node_id;
        self.skin[pos] = a.skin;
        self.set_local(pos, a.transform.matrix(), a.visible)
    }

    /// Set the local matrix and visibility of one node and update its subtree, see [`refresh_local`](Self::refresh_local).
    pub fn set_local(&mut self, pos: usize, m: Mat4, vis: bool) -> Option<std::ops::Range<usize>> {
        if m == self.local[pos] && vis == self.own_visible[pos] {
            return None;
        }
        self.local[pos] = m;
        self.own_visible[pos] = vis;
        let end = self.end[pos] as usize;
        self.update_range(pos, end);
        Some(pos..end)
    }

    /// Highest change counter in the subtree at `pos`: differs after any movement or visibility change in it.
    pub fn subtree_tick(&self, pos: usize) -> u64 {
        self.changed[pos..self.end[pos] as usize].iter().copied().max().unwrap_or(0)
    }

    pub fn parent_of(&self, pos: usize) -> Option<usize> {
        let p = self.parent[pos];
        (p != NONE).then_some(p as usize)
    }

    /// Positions of the direct children of `pos` (or of the top level for `None`).
    pub fn children_of(&self, pos: Option<usize>) -> impl Iterator<Item = usize> + '_ {
        let (mut i, end) = match pos {
            Some(p) => (p + 1, self.end[p] as usize),
            None => (0, self.order.len()),
        };
        std::iter::from_fn(move || {
            let child = (i < end).then_some(i)?;
            i = self.end[i] as usize;
            Some(child)
        })
    }
}
