//! Editor-Aktionen der UI (Scenegraph, Menüs, Tastenkürzel) als Funktionen auf [`MapDocument`] –
//! alles über Commands, also undo-fähig. GPU-/egui-frei und damit testbar.

use std::collections::HashSet;

use scene::{Command, MapDocument, NodeId, SceneClipboard, SceneError};

/// Löscht die Auswahl (ein Undo-Schritt). Gibt die Anzahl gelöschter Teilbäume zurück.
pub fn delete_selection(map: &mut MapDocument) -> Result<usize, SceneError> {
    let nodes = map.top_level(map.selection.nodes());
    if nodes.is_empty() {
        return Ok(0);
    }
    let n = nodes.len();
    map.execute_all("Löschen", nodes.into_iter().map(|node| Command::DeleteNode { node }))?;
    map.selection.clear();
    Ok(n)
}

pub fn copy_selection(map: &MapDocument) -> Result<SceneClipboard, SceneError> {
    map.copy_subtrees(&map.top_level(map.selection.nodes()))
}

pub fn duplicate_selection(map: &mut MapDocument) -> Result<(), SceneError> {
    let roots = map.top_level(map.selection.nodes());
    let clipboard = map.copy_subtrees(&roots)?;
    let targets: Vec<_> = roots.iter().map(|&n| (map.parent(n), Some(n))).collect();
    let created = map.insert_copies("Duplizieren", &clipboard, &targets)?;
    if !created.is_empty() {
        map.selection.set(created);
    }
    Ok(())
}

pub fn paste_nodes(map: &mut MapDocument, clipboard: &SceneClipboard) -> Result<(), SceneError> {
    let sibling = map.selection.primary().filter(|&n| map.is_node(n));
    let parent = sibling.and_then(|n| map.parent(n));
    // Beim Einfügen den Block in der Zwischenablagen-Reihenfolge platzieren.
    let targets = vec![(parent, None); clipboard.len()];
    let created = map.insert_copies("Einfügen", clipboard, &targets)?;
    if !created.is_empty() {
        map.selection.set(created);
    }
    Ok(())
}

pub fn hide_selection(map: &mut MapDocument) -> Result<(), SceneError> {
    let nodes = map.top_level(map.selection.nodes());
    let visible: Vec<_> = nodes.into_iter().filter(|&node| map.is_visible(node)).collect();
    if !visible.is_empty() {
        map.execute_all("Ausblenden", visible.into_iter().map(|node| Command::SetVisibility { node, visible: false }))?;
    }
    // Ausgewählte unsichtbare Objekte würden weiterhin hervorgehoben.
    map.selection.clear();
    Ok(())
}

/// Blendet die ausgewählten Objekte ein (ein Undo-Schritt), ohne ihre Kinder anzufassen.
pub fn show_selection(map: &mut MapDocument) -> Result<(), SceneError> {
    let hidden: Vec<NodeId> = map.selection.nodes().iter().copied().filter(|&n| map.is_node(n) && !map.own_visibility(n)).collect();
    if !hidden.is_empty() {
        map.execute_all("Einblenden", hidden.into_iter().map(|node| Command::SetVisibility { node, visible: true }))?;
    }
    Ok(())
}

/// Blendet die Nodes samt allen Kindern ein. Gibt die Zahl der bisher ausgeblendeten zurück.
pub fn show_with_children(map: &mut MapDocument, nodes: &[NodeId]) -> Result<usize, SceneError> {
    let hidden: Vec<NodeId> = map.top_level(nodes).into_iter().flat_map(|n| map.subtree(n)).copied().filter(|&n| !map.own_visibility(n)).collect();
    if !hidden.is_empty() {
        map.execute_all("Mit Kindern einblenden", hidden.iter().map(|&node| Command::SetVisibility { node, visible: true }))?;
    }
    Ok(hidden.len())
}

/// Sichtbarkeit eines Nodes umschalten.
pub fn toggle_visibility(map: &mut MapDocument, node: NodeId) -> Result<(), SceneError> {
    let visible = !map.own_visibility(node);
    map.execute(Command::SetVisibility { node, visible }).map(|_| ())
}

/// Umbenennen (kein Schritt, wenn der Name gleich bleibt).
pub fn rename(map: &mut MapDocument, node: NodeId, name: &str) -> Result<bool, SceneError> {
    if map.name(node) == name {
        return Ok(false);
    }
    map.execute(Command::Rename { node, name: name.to_string() })?;
    Ok(true)
}

/// Ziel eines Drag&Drop im Scenegraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropTarget {
    /// Als letztes Kind von `parent` (`None` = oberste Ebene).
    Into(Option<NodeId>),
    /// Vor `sibling` (gleicher Elternknoten).
    Before(NodeId),
    /// Nach `sibling` (gleicher Elternknoten).
    After(NodeId),
}

/// Verschiebt Nodes (Weltlage bleibt erhalten). Ungültige Ziele (in den eigenen Teilbaum) werden
/// abgelehnt. Ein Undo-Schritt.
pub fn move_nodes(map: &mut MapDocument, nodes: &[NodeId], target: DropTarget) -> Result<usize, SceneError> {
    if !can_drop(map, nodes, target) {
        return Ok(0);
    }
    match target {
        DropTarget::Into(parent) => map.move_scene_nodes(nodes, parent, None),
        DropTarget::Before(sibling) | DropTarget::After(sibling) => {
            let parent = map.parent(sibling);
            let siblings = parent.map_or_else(|| map.roots(), |p| map.children(p));
            let moving: HashSet<_> = nodes.iter().copied().collect();
            let at = siblings.iter().position(|&n| n == sibling).expect("gültiges Drop-Ziel");
            let boundary = at + usize::from(matches!(target, DropTarget::After(_)));
            let index = siblings[..boundary].iter().filter(|&&n| !moving.contains(&n)).count();
            map.move_scene_nodes(nodes, parent, Some(index))
        }
    }
}

pub fn can_drop(map: &MapDocument, nodes: &[NodeId], target: DropTarget) -> bool {
    if let Some(cam) = map.persp_camera() {
        if nodes.contains(&cam) || matches!(target, DropTarget::After(n) | DropTarget::Into(Some(n)) if n == cam) {
            return false;
        }
    }
    let parent = match target {
        DropTarget::Into(parent) => parent,
        DropTarget::Before(s) | DropTarget::After(s) if map.is_node(s) => map.parent(s),
        _ => return false,
    };
    let above: HashSet<NodeId> = std::iter::successors(parent, |&p| map.parent(p)).collect();
    parent.is_none_or(|p| map.is_node(p) && map.kind(p) != scene::NodeKind::ReferenceNode)
        && !nodes.is_empty()
        && nodes.iter().all(|n| map.is_node(*n) && !above.contains(n))
}

/// Auswahl per Klick: ohne Modifier ersetzen, Strg = umschalten, Shift = Bereich ab `anchor` in `rows`.
pub fn click_select(map: &mut MapDocument, rows: &[NodeId], node: NodeId, ctrl: bool, shift: bool, anchor: Option<NodeId>) {
    if shift {
        if let (Some(a), Some(b)) = (anchor.and_then(|a| rows.iter().position(|&r| r == a)), rows.iter().position(|&r| r == node)) {
            let (lo, hi) = (a.min(b), a.max(b));
            if !ctrl {
                map.selection.clear();
            }
            for &r in &rows[lo..=hi] {
                map.selection.add(r);
            }
            map.selection.add(node);
            return;
        }
    }
    if ctrl {
        map.selection.toggle(node);
    } else {
        map.selection.set([node]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_sync::tests::{doc, XML};

    fn names(map: &MapDocument, ids: &[NodeId]) -> Vec<String> {
        ids.iter().map(|&n| map.name(n)).collect()
    }

    #[test]
    fn show_selection_reveals_only_the_selected_objects() {
        let mut map = doc(XML);
        let nodes = ["lod", "LOD0", "a"].map(|name| map.find_by_name(name).unwrap());
        map.selection.set(nodes);
        hide_selection(&mut map).unwrap();
        map.selection.set([nodes[0]]);
        show_selection(&mut map).unwrap();
        assert!(map.own_visibility(nodes[0]));
        assert!(!map.own_visibility(nodes[2]), "nicht ausgewählt");
        assert!(map.undo());
        assert!(!map.own_visibility(nodes[0]));
    }

    #[test]
    fn hide_selection_is_one_undo_step() {
        let mut map = doc(XML);
        let nodes = ["lod", "LOD0", "a"].map(|name| map.find_by_name(name).unwrap());
        map.selection.set(nodes);
        hide_selection(&mut map).unwrap();
        assert!(map.selection.is_empty());
        assert!(nodes.iter().all(|&n| !map.is_visible(n)));
        assert!(map.own_visibility(nodes[1]));
        assert!(map.undo());
        assert!(nodes.iter().all(|&n| map.is_visible(n)));
    }

    #[test]
    fn showing_includes_all_children() {
        let mut map = doc(XML);
        let [root, lod, l0] = ["root", "lod", "LOD0"].map(|name| map.find_by_name(name).unwrap());
        let shown = show_with_children(&mut map, &[root]).unwrap();
        map.clear_history();
        for node in [root, l0] {
            map.execute(Command::SetVisibility { node, visible: false }).unwrap();
        }
        map.clear_history();
        // Kind und Elternteil dürfen beide ausgewählt sein
        assert_eq!(show_with_children(&mut map, &[lod, root]).unwrap(), 2, "{shown}");
        assert!(map.is_visible(root) && map.is_visible(l0));
        assert!(map.undo() && !map.can_undo());
        assert!(!map.own_visibility(root) && !map.own_visibility(l0));
    }

    #[test]
    fn delete_rename_visibility_are_undoable_steps() {
        let mut map = doc(XML);
        let lod = map.find_by_name("lod").unwrap();
        let l0 = map.find_by_name("LOD0").unwrap();
        let before = map.document().to_bytes().unwrap();
        map.selection.set([lod, l0]);
        assert_eq!(map.top_level(map.selection.nodes()), vec![lod]);
        assert_eq!(delete_selection(&mut map).unwrap(), 1);
        assert!(!map.is_node(l0) && map.selection.is_empty());
        assert_eq!(map.undo_label(), Some("Löschen"));
        let a = map.find_by_name("a").unwrap();
        assert!(rename(&mut map, a, "b").unwrap());
        assert!(!rename(&mut map, a, "b").unwrap(), "gleicher Name = kein Schritt");
        let root = map.find_by_name("root").unwrap();
        toggle_visibility(&mut map, root).unwrap();
        assert!(!map.is_visible(map.find_by_name("b").unwrap()));
        assert!(map.undo() && map.undo() && map.undo());
        assert!(!map.undo(), "genau drei Schritte");
        assert_eq!(map.document().to_bytes().unwrap(), before, "byte-identisch zurück");
        assert!(map.redo());
        assert!(map.find_by_name("lod").is_none(), "Redo löscht wieder");
    }

    #[test]
    fn grouping_keeps_order_place_and_world() {
        let mut map = doc(XML);
        let [root, lod, l0, a] = ["root", "lod", "LOD0", "a"].map(|name| map.find_by_name(name).unwrap());
        let before = map.document().to_bytes().unwrap();
        let world: Vec<_> = [lod, l0, a].map(|n| map.world_matrix(n).unwrap()).into();
        // verschiedene Elternteile: unter dem gemeinsamen, an der Stelle des ersten
        let group = map.group_nodes(&[a, l0], "Group").unwrap();
        assert_eq!(names(&map, &map.children(root)), ["Group", "lod", "col", "unknownMesh"]);
        assert_eq!(map.children(group), [a, l0]);
        for (n, w) in [lod, l0, a].into_iter().zip(&world) {
            assert!(map.world_matrix(n).unwrap().abs_diff_eq(*w, 1e-5));
        }
        assert_eq!(map.selection.nodes(), [group]);
        assert!(map.undo() && !map.can_undo());
        assert_eq!(map.document().to_bytes().unwrap(), before);
        let outer = map.group_nodes(&[root, a], "Group").unwrap();
        assert_eq!((map.children(outer), map.parent(outer)), (vec![root], None));
        assert!(map.group_nodes(&[], "Group").is_err());
    }

    #[test]
    fn move_keeps_world_and_rejects_cycles() {
        let mut map = doc(XML);
        let root = map.find_by_name("root").unwrap();
        let lod = map.find_by_name("lod").unwrap();
        let a = map.find_by_name("a").unwrap();
        let world = map.world_matrix(a).unwrap();
        assert_eq!(move_nodes(&mut map, &[a], DropTarget::Into(Some(lod))).unwrap(), 1);
        assert_eq!(map.parent(a), Some(lod));
        assert!(map.world_matrix(a).unwrap().abs_diff_eq(world, 1e-5));
        // in den eigenen Teilbaum: abgelehnt
        assert_eq!(move_nodes(&mut map, &[root], DropTarget::Into(Some(lod))).unwrap(), 0);
        // vor ein Geschwister
        let l0 = map.find_by_name("LOD0").unwrap();
        move_nodes(&mut map, &[a], DropTarget::Before(l0)).unwrap();
        assert_eq!(names(&map, &map.children(lod)), ["a", "LOD0", "LOD1"]);
        // auf oberste Ebene
        move_nodes(&mut map, &[a], DropTarget::Into(None)).unwrap();
        assert_eq!(map.parent(a), None);
        assert!(map.world_matrix(a).unwrap().abs_diff_eq(world, 1e-5));
        assert!(map.undo() && map.undo() && map.undo());
        assert_eq!(map.parent(a), Some(root));
    }

    #[test]
    fn move_selection_from_different_depths_makes_all_nodes_children() {
        let mut map = doc(XML);
        let root = map.find_by_name("root").unwrap();
        let lod = map.find_by_name("lod").unwrap();
        let l0 = map.find_by_name("LOD0").unwrap();
        let a = map.find_by_name("a").unwrap();
        let world: Vec<_> = [lod, l0].map(|n| map.world_matrix(n).unwrap()).into();
        assert_eq!(move_nodes(&mut map, &[lod, l0], DropTarget::Into(Some(a))).unwrap(), 2);
        assert_eq!(map.children(a), [lod, l0]);
        for (node, matrix) in [lod, l0].into_iter().zip(world) {
            assert!(map.world_matrix(node).unwrap().abs_diff_eq(matrix, 1e-5));
        }
        assert!(map.undo());
        assert_eq!(map.parent(lod), Some(root));
        assert_eq!(map.parent(l0), Some(lod));
        assert!(!map.can_undo());
    }

    #[test]
    fn move_block_between_siblings_preserves_metadata_and_round_trips_history() {
        let mut map = doc(concat!(
            "<i3D>\r\n  <Scene>\r\n    <TransformGroup name=\"Gruppe\">\r\n",
            "      <Shape name=\"a\"/>\r\n      <!-- behalten -->\r\n      <Metadata/>\r\n",
            "      <Shape name=\"b\"/>\r\n      <Shape name=\"c\"/>\r\n",
            "    </TransformGroup>\r\n  </Scene>\r\n</i3D>"
        ));
        let group = map.find_by_name("Gruppe").unwrap();
        let a = map.find_by_name("a").unwrap();
        let b = map.find_by_name("b").unwrap();
        let c = map.find_by_name("c").unwrap();
        let before = map.document().write();
        assert_eq!(move_nodes(&mut map, &[a, b], DropTarget::Before(c)).unwrap(), 0);
        assert!(!map.can_undo());
        assert_eq!(move_nodes(&mut map, &[b, a], DropTarget::After(c)).unwrap(), 2);
        assert_eq!(map.children(group), [c, b, a]);
        let after = map.document().write();
        assert!(after.contains("<!-- behalten -->"));
        assert!(after.contains("<Metadata/>"));
        assert!(map.undo());
        assert_eq!(map.document().write(), before);
        assert!(map.redo());
        assert_eq!(map.document().write(), after);
    }

    #[test]
    #[ignore = "Zeitmessung separat und ohne konkurrierende Tests ausführen"]
    fn move_large_selection_performance() {
        use std::{
            fmt::Write as _,
            time::{Duration, Instant},
        };

        let mut xml = String::from("<i3D><Scene><TransformGroup name=\"Ziel\"/>");
        for i in 0..64 {
            write!(xml, "<TransformGroup name=\"Gruppe {i}\">").unwrap();
            for _ in 0..512 {
                xml.push_str("<Shape shapeId=\"1\"/>");
            }
            xml.push_str("</TransformGroup>");
        }
        xml.push_str("</Scene></i3D>");
        let mut map = doc(&xml);
        let roots = map.roots();
        let (target, nodes) = roots.split_first().unwrap();
        let drop = DropTarget::Into(Some(*target));
        let before = map.document().write();

        let start = Instant::now();
        assert_eq!(move_nodes(&mut map, &nodes[..1], drop).unwrap(), 1);
        let single = start.elapsed();
        assert!(map.undo());
        map.clear_history();

        let start = Instant::now();
        assert_eq!(move_nodes(&mut map, nodes, drop).unwrap(), nodes.len());
        let batch = start.elapsed();
        eprintln!("{} Knoten: einzelne Gruppe {single:.1?}, alle {} Gruppen {batch:.1?}", map.node_count(), nodes.len());
        assert_eq!(map.children(*target), nodes);
        assert!(map.undo());
        assert!(!map.can_undo());
        assert_eq!(map.document().write(), before);
        assert!(batch < single.max(Duration::from_millis(5)) * 20, "Verschieben skaliert wie einzelne Voll-Neuaufbauten");
    }

    #[test]
    fn duplicate_and_paste_copy_subtrees_attributes_and_skin_bindings() {
        let mut map = doc(r#"<i3D><Scene>
            <TransformGroup name="gruppe" nodeId="1" translation="1 2 3">
                <TransformGroup name="bone" nodeId="2"/>
                <Shape name="mesh" nodeId="3" shapeId="8" materialIds="5" skinBindNodeIds="2 4">
                    <Metadata><![CDATA[metadaten]]></Metadata>
                </Shape>
            </TransformGroup>
            <TransformGroup name="external" nodeId="4"/>
        </Scene><UserAttributes><UserAttribute nodeId="3"><Attribute name="key" type="string" value="a&amp;b"/></UserAttribute></UserAttributes></i3D>"#);
        let group = map.find_by_name("gruppe").unwrap();
        let mesh = map.find_by_name("mesh").unwrap();
        let before = map.document().write();
        map.selection.set([group, mesh]);
        let clipboard = copy_selection(&map).unwrap();
        duplicate_selection(&mut map).unwrap();
        let copy = map.selection.primary().unwrap();
        assert_eq!(map.roots()[1], copy);
        assert_eq!(map.local_transform(copy), map.local_transform(group));
        let children = map.children(copy);
        assert_eq!(children.len(), 2);
        let [bone, mesh_copy] = [children[0], children[1]];
        let bone_id = map.node_id_attr(bone).unwrap();
        assert_ne!(bone_id, 2);
        assert_eq!(map.attr(mesh_copy, "skinBindNodeIds"), Some(format!("{bone_id} 4")));
        assert_eq!(map.attr(mesh_copy, "shapeId").as_deref(), Some("8"));
        assert_eq!(map.attr(mesh_copy, "materialIds").as_deref(), Some("5"));
        assert_eq!(map.user_attributes(mesh_copy)[0].value, "a&b");
        assert_eq!(map.document().write().matches("<![CDATA[metadaten]]>").count(), 2);
        assert!(map.undo());
        assert_eq!(map.document().write(), before);
        assert!(map.redo());
        assert_eq!(map.children(copy), [bone, mesh_copy]);

        map.selection.set([group]);
        delete_selection(&mut map).unwrap();
        map.selection.set([mesh_copy]);
        paste_nodes(&mut map, &clipboard).unwrap();
        let pasted = map.selection.primary().unwrap();
        assert_eq!(map.parent(pasted), Some(copy));
        assert_eq!(map.name(pasted), "gruppe");
        assert_eq!(map.user_attributes(map.children(pasted)[1])[0].value, "a&b");
        assert_eq!(map.undo_label(), Some("Einfügen"));
        assert!(map.undo());
        assert!(!map.is_node(pasted));
    }

    #[test]
    fn click_selection_modes() {
        let mut map = doc(XML);
        let rows: Vec<NodeId> = map.nodes().to_vec();
        click_select(&mut map, &rows, rows[1], false, false, None);
        assert_eq!(map.selection.nodes(), &[rows[1]]);
        click_select(&mut map, &rows, rows[3], true, false, Some(rows[1]));
        assert_eq!(map.selection.nodes(), &[rows[1], rows[3]]);
        click_select(&mut map, &rows, rows[1], true, false, Some(rows[3]));
        assert_eq!(map.selection.nodes(), &[rows[3]]);
        click_select(&mut map, &rows, rows[5], false, true, Some(rows[2]));
        assert_eq!(map.selection.len(), 4);
        assert_eq!(map.selection.primary(), Some(rows[5]));
    }
}
