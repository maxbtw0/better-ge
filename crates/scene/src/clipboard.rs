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
            copies.push(xml.copy_subtree(doc, root)?);
        }
        xml.insert_children(scene, 0, &copies)?;
        let nodes = SceneGraph::build(&xml).order;
        let node_ids: HashSet<u32> = nodes.iter().filter_map(|&node| id_attr(&xml, node)).collect();
        let user_container = xml.find(xml.root(), "UserAttributes").expect("clipboard user attributes");
        let mut user_attributes = Vec::new();
        if let Some(container) = doc.find(doc.root(), "UserAttributes") {
            for entry in doc.children(container).filter(|&n| doc.tag(n) == "UserAttribute") {
                if let Some(id) = id_attr(doc, entry).filter(|n| node_ids.contains(n)) {
                    let copy = xml.copy_subtree(doc, entry)?;
                    user_attributes.push((copy, id));
                }
            }
        }
        let entries: Vec<_> = user_attributes.iter().map(|e| e.0).collect();
        xml.insert_children(user_container, 0, &entries)?;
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

    /// Replacement keeps the destination ID so external references to the root survive.
    pub(crate) fn insert_with_id(
        &self, doc: &mut Document, destinations: &[(NodeId, Option<NodeId>)],
        max_id: u32, root_id: Option<u32>,
    ) -> Result<(Vec<NodeId>, u32, HashMap<u32, u32>), SceneError> {
        let mut copies = Copies::default();
        let (created, next, remapped) = self.copy_into(doc, destinations, max_id, root_id, &mut copies)?;
        copies.place(doc)?;
        Ok((created, next, remapped))
    }

    /// Detached copies, collected in `copies` until [`Copies::place`].
    pub(crate) fn copy_into(
        &self, doc: &mut Document, destinations: &[(NodeId, Option<NodeId>)],
        max_id: u32, root_id: Option<u32>, copies: &mut Copies,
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
                    if let Some(bones) = i3dxml::replace_ids(bones, |id| remapped.get(&id).copied()) {
                        doc.set(cloned, "skinBindNodeIds", &bones);
                    }
                }
            }
            created.push(copy);
            copies.nodes.push((parent, after, copy));
        }
        for &(entry, id) in &self.user_attributes {
            let copy = doc.copy_subtree(&self.xml, entry)?;
            doc.set(copy, "nodeId", &remapped[&id].to_string());
            copies.user_attributes.push((remapped[&id], copy));
        }
        Ok((created, next, remapped))
    }
}

/// Copies that still have to be attached, so that each parent is rewritten only once.
#[derive(Default)]
pub(crate) struct Copies {
    /// Parent, sibling to insert after (`None` = at the end), copy.
    nodes: Vec<(NodeId, Option<NodeId>, NodeId)>,
    /// `<UserAttribute>` elements with their new node ids.
    user_attributes: Vec<(u32, NodeId)>,
}

impl Copies {
    pub fn place(mut self, doc: &mut Document) -> Result<(), SceneError> {
        let mut parents: HashMap<NodeId, Vec<(Option<NodeId>, NodeId)>> = HashMap::new();
        for (parent, after, copy) in self.nodes {
            parents.entry(parent).or_default().push((after, copy));
        }
        for (parent, copies) in parents {
            let index: HashMap<_, _> = doc.children(parent).enumerate().map(|(i, n)| (n, i + 1)).collect();
            let mut block: Vec<_> = copies.into_iter().map(|(after, copy)| (after.map_or(usize::MAX, |n| index[&n]), copy)).collect();
            block.sort_by_key(|b| b.0);
            for b in &mut block {
                b.0 = b.0.min(index.len());
            }
            doc.insert_children_at(parent, &block)?;
        }
        if !self.user_attributes.is_empty() {
            let root = doc.root();
            let container = if let Some(container) = doc.find(root, "UserAttributes") {
                container
            } else {
                let container = doc.create_element("UserAttributes");
                doc.append_child(root, container)?;
                container
            };
            self.user_attributes.sort_by_key(|&(id, _)| id);
            let entries: Vec<_> = self.user_attributes.into_iter().map(|e| e.1).collect();
            let end = doc.children(container).count();
            doc.insert_children(container, end, &entries)?;
        }
        Ok(())
    }
}

fn id_attr(doc: &Document, node: NodeId) -> Option<u32> {
    doc.get_raw(node, "nodeId")?.parse().ok()
}
