//! Selection: ordered set of node ids with a primary (active) node.

use std::collections::HashSet;

use i3dxml::NodeId;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    nodes: Vec<NodeId>,
    set: HashSet<NodeId>,
    primary: Option<NodeId>,
}

impl Selection {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the selection; the last node becomes primary.
    pub fn set(&mut self, nodes: impl IntoIterator<Item = NodeId>) {
        self.clear();
        for n in nodes {
            self.add(n);
        }
    }

    /// Add a node and make it primary.
    pub fn add(&mut self, node: NodeId) {
        if self.set.insert(node) {
            self.nodes.push(node);
        }
        self.primary = Some(node);
    }

    pub fn remove(&mut self, node: NodeId) {
        if self.set.remove(&node) {
            self.nodes.retain(|&n| n != node);
            if self.primary == Some(node) {
                self.primary = self.nodes.last().copied();
            }
        }
    }

    /// Add if absent, remove if present.
    pub fn toggle(&mut self, node: NodeId) {
        if self.contains(node) {
            self.remove(node)
        } else {
            self.add(node)
        }
    }

    /// Make an already selected node primary (no-op otherwise).
    pub fn set_primary(&mut self, node: NodeId) {
        if self.contains(node) {
            self.primary = Some(node);
        }
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
        self.set.clear();
        self.primary = None;
    }

    pub fn contains(&self, node: NodeId) -> bool {
        self.set.contains(&node)
    }

    pub fn primary(&self) -> Option<NodeId> {
        self.primary
    }

    /// Selected nodes in selection order.
    pub fn nodes(&self) -> &[NodeId] {
        &self.nodes
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Keep only nodes for which `keep` returns true (used to drop deleted nodes).
    pub fn retain(&mut self, mut keep: impl FnMut(NodeId) -> bool) {
        let before = self.nodes.len();
        self.nodes.retain(|&n| keep(n));
        if self.nodes.len() != before {
            self.set = self.nodes.iter().copied().collect();
            if self.primary.is_some_and(|p| !self.set.contains(&p)) {
                self.primary = self.nodes.last().copied();
            }
        }
    }
}
