use super::*;

#[derive(Default, Clone, Copy)]
pub struct ReplaceKeep {
    pub user: bool,
    pub physics: bool,
    pub clip: bool,
    pub name: bool,
    pub locked: bool,
}

impl MapDocument {
    /// Replace disjoint subtrees in one history entry, preserving each root's local placement.
    pub fn replace_nodes(
        &mut self,
        targets: &[NodeId],
        source: NodeId,
        keep: ReplaceKeep,
    ) -> Result<Vec<NodeId>> {
        self.check_node(source)?;
        if targets.is_empty() {
            return Ok(Vec::new());
        }
        let mut removed = HashSet::new();
        let mut parents = HashSet::new();
        let mut slots = Vec::new();
        let mut destinations = Vec::new();
        let mut retained = HashSet::new();
        let source_ids: HashSet<_> = self
            .subtree(source)
            .iter()
            .filter_map(|&n| self.node_id_attr(n))
            .collect();
        let mut seen = HashSet::new();
        for &target in targets {
            self.check_node(target)?;
            for &n in self.subtree(target) {
                if !seen.insert(n) || n == source {
                    return Err(SceneError::Invalid(
                        "Ziele überschneiden sich oder enthalten die Vorlage".into(),
                    ));
                }
                if let Some(id) = self.node_id_attr(n) {
                    removed.insert(id);
                }
            }
            let parent = self.scene_parent_el(self.parent(target))?;
            parents.insert(parent);
            history::subtree_slots(&self.doc, target, &mut slots);
            let id = self.node_id_attr(target);
            if keep.user {
                retained.extend(id);
            }
            destinations.push((target, parent, id));
        }
        if self.subtree(source).iter().any(|n| seen.contains(n)) {
            return Err(SceneError::Invalid("Die Vorlage enthält ein Ziel".into()));
        }
        if seen
            .iter()
            .chain(self.subtree(source))
            .any(|&n| self.kind(n) == NodeKind::TerrainTransformGroup)
        {
            return Err(SceneError::Invalid(
                "Terrain kann nicht ausgetauscht werden".into(),
            ));
        }
        let mut template = self.copy_subtrees(&[source])?;
        if keep.user {
            template.omit_root_attributes();
        }
        let mut delete = Vec::new();
        let mut parameters = Vec::new();
        for section in ["UserAttributes", "PerInstanceMaterialParameters"] {
            let Some(container) = self.doc.find(self.doc.root(), section) else {
                if section == "UserAttributes" && template.has_user_attributes() {
                    parents.insert(self.doc.root());
                }
                continue;
            };
            parents.insert(container);
            for entry in self.doc.children(container) {
                let Some(id) = self.node_id_attr(entry) else {
                    continue;
                };
                if removed.contains(&id) && !(section == "UserAttributes" && retained.contains(&id))
                {
                    history::subtree_slots(&self.doc, entry, &mut slots);
                    delete.push(entry);
                }
                if section == "PerInstanceMaterialParameters" && source_ids.contains(&id) {
                    parameters.push((container, template.xml.copy_subtree(&self.doc, entry)?, id));
                }
            }
        }
        for parent in parents {
            history::parent_slots(&self.doc, parent, &mut slots);
        }
        let mut attrs = vec!["translation", "rotation", "scale"];
        if keep.name {
            attrs.push("name");
        }
        if keep.locked {
            attrs.push("lockedgroup");
        }
        if keep.clip {
            attrs.extend(["clipDistance", "minClipDistance"]);
        }
        if keep.physics {
            attrs.extend(["static", "dynamic", "kinematic", "collisionMask"]);
            attrs.extend(
                crate::attributes::FIELDS
                    .iter()
                    .filter(|f| f.tab == crate::Tab::RigidBody)
                    .map(|f| f.name),
            );
        }
        let mut max = self
            .nodes()
            .iter()
            .filter_map(|&n| self.node_id_attr(n))
            .max()
            .unwrap_or(0)
            .max(self.max_node_id);
        let (created, delta) =
            history::record(&mut self.doc, slots, true, vec![], |doc| -> Result<_> {
                for entry in delete {
                    doc.remove(entry)?;
                }
                let mut created = Vec::new();
                for (target, parent, id) in destinations {
                    let (copies, next, remapped) =
                        template.insert_with_id(doc, &[(parent, Some(target))], max, id)?;
                    max = next;
                    let copy = copies[0];
                    for &attr in &attrs {
                        if let Some(value) = doc.get(target, attr).map(|s| s.into_owned()) {
                            doc.set(copy, attr, &value);
                        } else {
                            doc.remove_attr(copy, attr);
                        }
                    }
                    for &(container, entry, old) in &parameters {
                        let cloned = doc.copy_subtree(&template.xml, entry)?;
                        doc.set(cloned, "nodeId", &remapped[&old].to_string());
                        doc.append_child(container, cloned)?;
                    }
                    doc.remove(target)?;
                    created.push(copy);
                }
                Ok(created)
            })?;
        self.max_node_id = max;
        self.record_edit("Ersetzen", delta);
        Ok(created)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_preserves_placement_and_ids_and_undo() {
        let xml = r#"<i3D><Scene>
 <TransformGroup name="A" nodeId="1" translation="1 2 3" static="true" clipDistance="32" lockedgroup="true"><Shape nodeId="2"/></TransformGroup>
 <Shape name="A" nodeId="3"/>
 <TransformGroup name="B" nodeId="4" translation="5 6 7"><Shape nodeId="5" skinBindNodeIds="4"/></TransformGroup>
</Scene><UserAttributes><UserAttribute nodeId="1"/><UserAttribute nodeId="2"/><UserAttribute nodeId="4"/></UserAttributes>
<PerInstanceMaterialParameters><PerInstanceMaterialParameter nodeId="5"/></PerInstanceMaterialParameters></i3D>"#;
        let mut m =
            MapDocument::from_document(Document::parse(xml).unwrap(), None, Default::default());
        let roots = m.roots();
        let before = m.document().write();
        let keep = ReplaceKeep {
            user: true,
            name: true,
            physics: true,
            clip: true,
            locked: true,
        };
        assert!(m.replace_nodes(&roots, roots[2], keep).is_err());
        let r = m.replace_nodes(&roots[..2], roots[2], keep).unwrap();
        assert_eq!(m.roots(), [r[0], r[1], roots[2]]);
        assert_eq!(m.node_id_attr(r[0]), Some(1));
        assert_eq!(m.name(r[0]), "A");
        for (attr, v) in [
            ("translation", "1 2 3"),
            ("static", "true"),
            ("clipDistance", "32"),
            ("lockedgroup", "true"),
        ] {
            assert_eq!(m.attr(r[0], attr).as_deref(), Some(v));
        }
        assert_eq!(m.attr(r[1], "translation"), None);
        assert!(m.user_attribute_element(r[1]).is_none());
        assert_eq!(m.document().write().matches("<UserAttribute ").count(), 2);
        let child = m.children(r[1])[0];
        assert_eq!(m.attr(child, "skinBindNodeIds").as_deref(), Some("3"));
        assert!(m.instance_entry(m.node_id_attr(child).unwrap()).1.is_some());
        let after = m.document().write();
        assert!(m.undo());
        assert_eq!(m.document().write(), before);
        assert!(m.redo());
        assert_eq!(m.document().write(), after);
        let n = m
            .replace_nodes(&r[..1], roots[2], Default::default())
            .unwrap()[0];
        assert_eq!(m.name(n), "B");
        assert!(m.user_attribute_element(n).is_some());
        assert_eq!(m.attr(n, "static"), None);
    }
}
