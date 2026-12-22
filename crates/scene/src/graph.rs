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
            _ => NodeKind::Other,
        }
    }
}

/// `true` if element `id` (whose parent is `<Scene>` or a scene node) is a scene node.
pub fn is_scene_node(doc: &Document, id: NodeId) -> bool {
    NODE_TAGS.contains(&doc.tag(id)) || doc.get_raw(id, "nodeId").is_some()
}

/// Local transform + own visibility read from the element's attributes.
pub fn read_local(doc: &Document, id: NodeId) -> (Transform, bool) {
    let mut t = Transform::IDENTITY;
    let mut vis = true;
    for (k, v) in doc.attrs(id) {
        match k {
            "translation" => t.translation = parse_vec3(v, Vec3::ZERO),
            "rotation" => t.rotation_deg = parse_vec3(v, Vec3::ZERO),
            "scale" => t.scale = parse_vec3(v, Vec3::ONE),
            "visibility" => vis = v != "false",
            _ => {}
        }
    }
    (t, vis)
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
    pub visible: Vec<bool>,
    /// arena index -> position in `order` (NONE if not a scene node)
    pub pos_of: Vec<u32>,
    /// `tick` of the last change of the world matrix or visibility, per position
    changed: Vec<u64>,
    tick: u64,
}

impl SceneGraph {
    pub fn build(doc: &Document) -> SceneGraph {
        Self::build_reusing(doc, None, &HashSet::new())
    }

    /// Like [`build`](Self::build), but takes local matrices/visibility of nodes that exist in `old` and are
    /// not in `changed` from `old` instead of re-parsing their attributes.
    pub fn build_reusing(doc: &Document, old: Option<&SceneGraph>, changed: &HashSet<NodeId>) -> SceneGraph {
        let mut g = SceneGraph { scene: doc.find(doc.root(), "Scene"), ..Default::default() };
        g.pos_of = vec![NONE; doc.slot_count()];
        let Some(scene) = g.scene else { return g };
        // explicit stack: (element, parent pos); children pushed in reverse to keep document order
        let mut stack: Vec<(NodeId, u32)> = Vec::new();
        let push_children = |doc: &Document, stack: &mut Vec<(NodeId, u32)>, el: NodeId, ppos: u32| {
            let kids = doc.child_nodes(el);
            for &c in kids.iter().rev() {
                if doc.is_element(c) && is_scene_node(doc, c) {
                    stack.push((c, ppos));
                }
            }
        };
        push_children(doc, &mut stack, scene, NONE);
        // ends are filled when a subtree is closed: track open ancestors
        let mut open: Vec<u32> = Vec::new();
        while let Some((id, ppos)) = stack.pop() {
            let pos = g.order.len() as u32;
            // close finished subtrees: everything on `open` that is not an ancestor-or-self of ppos
            while let Some(&top) = open.last() {
                if top == ppos {
                    break;
                }
                g.end[top as usize] = pos;
                open.pop();
            }
            g.order.push(id);
            g.parent.push(ppos);
            g.end.push(NONE);
            match old.and_then(|o| o.pos(id).map(|p| (o, p))).filter(|_| !changed.contains(&id)) {
                Some((o, p)) => {
                    g.kind.push(o.kind[p]);
                    g.local.push(o.local[p]);
                    g.own_visible.push(o.own_visible[p]);
                }
                None => {
                    g.kind.push(NodeKind::from_tag(doc.tag(id)));
                    let (t, vis) = read_local(doc, id);
                    g.local.push(t.matrix());
                    g.own_visible.push(vis);
                }
            }
            g.pos_of[id.index()] = pos;
            open.push(pos);
            push_children(doc, &mut stack, id, pos);
        }
        let n = g.order.len() as u32;
        for p in open {
            g.end[p as usize] = n;
        }
        g.world = vec![Mat4::IDENTITY; g.order.len()];
        g.visible = vec![true; g.order.len()];
        g.changed = vec![0; g.order.len()];
        g.tick = old.map_or(0, |o| o.tick);
        g.update_range(0, g.order.len());
        g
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

    /// Recompute world matrices of all nodes.
    pub fn update_all(&mut self) {
        self.update_range(0, self.order.len());
    }

    pub fn pos(&self, id: NodeId) -> Option<usize> {
        match self.pos_of.get(id.index()) {
            Some(&p) if p != NONE => Some(p as usize),
            _ => None,
        }
    }

    /// Re-read the local transform of one node and update its subtree. Returns the subtree range, or
    /// `None` if the node is unknown or its local matrix and visibility did not change.
    pub fn refresh_local(&mut self, doc: &Document, id: NodeId) -> Option<std::ops::Range<usize>> {
        let pos = self.pos(id)?;
        let (t, vis) = read_local(doc, id);
        self.set_local(pos, t.matrix(), vis)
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
    pub fn children_of(&self, pos: Option<usize>) -> Vec<usize> {
        let (mut i, end) = match pos {
            Some(p) => (p + 1, self.end[p] as usize),
            None => (0, self.order.len()),
        };
        let mut out = Vec::new();
        while i < end {
            out.push(i);
            i = self.end[i] as usize;
        }
        out
    }
}
