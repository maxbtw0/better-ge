use std::collections::{HashMap, HashSet};

use i3dxml::{Document, NodeId};

use crate::graph::SceneGraph;
use crate::SceneError;

/// Independent snapshot of selected subtrees and their user attributes.
/// File, material and shape IDs refer to resources in the source map.
pub struct SceneClipboard {
    pub(crate) xml: Document,
    pub(crate) roots: Vec<NodeId>,
    nodes: Vec<NodeId>,
    user_attributes: Vec<(NodeId, u32)>,
}

impl SceneClipboard {
    pub(crate) fn capture(doc: &Document, roots: &[NodeId]) -> Result<Self, SceneError> {
        let mut xml = Document::parse("<i3D><Scene/><UserAttributes/></i3D>").expect("valid clipboard template");
        let scene = xml.find(xml.root(), "Scene").expect("clipboard scene");
        let mut copies = Vec::with_capacity(roots.len());
        for &root in roots {
            let copy = xml.copy_subtree(doc, root)?;
            xml.append_child(scene, copy)?;
            copies.push(copy);
        }
        let nodes = SceneGraph::build(&xml).order;
        let node_ids: HashSet<u32> = nodes.iter().filter_map(|&node| id_attr(&xml, node)).collect();
        let user_container = xml.find(xml.root(), "UserAttributes").expect("clipboard user attributes");
        let mut user_attributes = Vec::new();
        if let Some(container) = doc.find(doc.root(), "UserAttributes") {
            for entry in doc.children(container).filter(|&n| doc.tag(n) == "UserAttribute") {
                if let Some(id) = id_attr(doc, entry).filter(|n| node_ids.contains(n)) {
                    let copy = xml.copy_subtree(doc, entry)?;
                    xml.append_child(user_container, copy)?;
                    user_attributes.push((copy, id));
                }
            }
        }
        Ok(Self { xml, roots: copies, nodes, user_attributes })
    }

    pub fn len(&self) -> usize {
        self.roots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    pub(crate) fn omit_root_attributes(&mut self) {
        if let Some(root) = id_attr(&self.xml, self.roots[0]) {
            self.user_attributes.retain(|&(_, id)| id != root);
        }
    }

    pub(crate) fn has_user_attributes(&self) -> bool {
        !self.user_attributes.is_empty()
    }

    pub(crate) fn insert(&self, doc: &mut Document, destinations: &[(NodeId, Option<NodeId>)], max_id: u32) -> Result<(Vec<NodeId>, u32), SceneError> {
        self.insert_with_id(doc, destinations, max_id, None).map(|(nodes, next, _)| (nodes, next))
    }

    /// Replacement keeps the destination ID so external references to the root survive.
    pub(crate) fn insert_with_id(
        &self, doc: &mut Document, destinations: &[(NodeId, Option<NodeId>)],
        max_id: u32, root_id: Option<u32>,
    ) -> Result<(Vec<NodeId>, u32, HashMap<u32, u32>), SceneError> {
        let mut next = max_id;
        let mut new_ids = HashMap::with_capacity(self.nodes.len());
        let mut remapped = HashMap::new();
        for &node in &self.nodes {
            let id = if let Some(id) = root_id.filter(|_| node == self.roots[0]) {
                id
            } else {
                next = next.checked_add(1).ok_or_else(|| SceneError::Invalid("Keine freie nodeId verfügbar".into()))?;
                next
            };
            new_ids.insert(node, id);
            if let Some(old) = id_attr(&self.xml, node) {
                remapped.insert(old, id);
            }
        }

        let mut created = Vec::with_capacity(self.roots.len());
        for (&root, &(parent, after)) in self.roots.iter().zip(destinations) {
            let copy = doc.copy_subtree(&self.xml, root)?;
            let clones: Vec<_> = doc.descendants(copy).collect();
            for (original, cloned) in self.xml.descendants(root).zip(clones) {
                if let Some(id) = new_ids.get(&original) {
                    doc.set(cloned, "nodeId", &id.to_string());
                }
                if let Some(bones) = self.xml.get_raw(original, "skinBindNodeIds") {
                    let mut changed = false;
                    let rewritten = bones
                        .split_ascii_whitespace()
                        .map(|part| {
                            if let Some(new_id) = part.parse::<u32>().ok().and_then(|id| remapped.get(&id)) {
                                changed = true;
                                new_id.to_string()
                            } else {
                                part.to_string()
                            }
                        })
                        .collect::<Vec<_>>();
                    if changed {
                        doc.set(cloned, "skinBindNodeIds", &rewritten.join(" "));
                    }
                }
            }
            let index = if let Some(sibling) = after {
                doc.children(parent).position(|n| n == sibling).expect("valid paste sibling") + 1
            } else {
                doc.children(parent).count()
            };
            doc.insert_child(parent, index, copy)?;
            created.push(copy);
        }
        if self.has_user_attributes() {
            let root = doc.root();
            let container = if let Some(container) = doc.find(root, "UserAttributes") {
                container
            } else {
                let container = doc.create_element("UserAttributes");
                doc.append_child(root, container)?;
                container
            };
            let mut entries: Vec<_> = self.user_attributes.iter().map(|&(entry, id)| (remapped[&id], entry)).collect();
            entries.sort_unstable_by_key(|&(id, _)| id);
            for (id, entry) in entries {
                let copy = doc.copy_subtree(&self.xml, entry)?;
                doc.set(copy, "nodeId", &id.to_string());
                doc.append_child(container, copy)?;
            }
        }
        Ok((created, next, remapped))
    }
}

fn id_attr(doc: &Document, node: NodeId) -> Option<u32> {
    doc.get_raw(node, "nodeId")?.parse().ok()
}
