//! Editor-Aktionen der UI (Scenegraph, Menüs, Tastenkürzel) als Funktionen auf [`MapDocument`] –
//! alles über Commands, also undo-fähig. GPU-/egui-frei und damit testbar.

use std::collections::HashSet;

use scene::{Command, MapDocument, NodeId, SceneError};

/// Nur die obersten ausgewählten Nodes (Nodes, deren Vorfahr ebenfalls ausgewählt ist, entfallen).
pub fn top_level(map: &MapDocument, nodes: &[NodeId]) -> Vec<NodeId> {
    let set: HashSet<NodeId> = nodes.iter().copied().collect();
    nodes
        .iter()
        .copied()
        .filter(|&n| map.is_node(n))
        .filter(|&n| {
            let mut p = map.parent(n);
            while let Some(q) = p {
                if set.contains(&q) {
                    return false;
                }
                p = map.parent(q);
            }
            true
        })
        .collect()
}

/// Löscht die Auswahl (ein Undo-Schritt). Gibt die Anzahl gelöschter Teilbäume zurück.
pub fn delete_selection(map: &mut MapDocument) -> Result<usize, SceneError> {
    let nodes = top_level(map, map.selection.nodes());
    if nodes.is_empty() {
        return Ok(0);
    }
    let n = nodes.len();
    map.execute_all("Löschen", nodes.into_iter().map(|node| Command::DeleteNode { node }))?;
    map.selection.clear();
    Ok(n)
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
}

/// `true`, wenn `node` im Teilbaum von `root` liegt (inkl. `root`).
pub fn in_subtree(map: &MapDocument, root: NodeId, node: NodeId) -> bool {
    let mut p = Some(node);
    while let Some(q) = p {
        if q == root {
            return true;
        }
        p = map.parent(q);
    }
    false
}

/// Verschiebt Nodes (Weltlage bleibt erhalten). Ungültige Ziele (in den eigenen Teilbaum) werden
/// abgelehnt. Ein Undo-Schritt.
pub fn move_nodes(map: &mut MapDocument, nodes: &[NodeId], target: DropTarget) -> Result<usize, SceneError> {
    let nodes = top_level(map, nodes);
    let (parent, before) = match target {
        DropTarget::Into(p) => (p, None),
        DropTarget::Before(s) => (map.parent(s), Some(s)),
    };
    let nodes: Vec<NodeId> = nodes
        .into_iter()
        .filter(|&n| parent.is_none_or(|p| !in_subtree(map, n, p)) && Some(n) != before)
        .collect();
    if nodes.is_empty() {
        return Ok(0);
    }
    let count = nodes.len();
    map.begin_transaction("Verschieben");
    for n in nodes {
        // Index jedes Mal neu bestimmen (vorherige Verschiebungen ändern die Geschwisterliste)
        let index = before.and_then(|b| {
            let sibs = match parent {
                Some(p) => map.children(p),
                None => map.roots(),
            };
            sibs.into_iter().filter(|&s| s != n).position(|s| s == b)
        });
        if let Err(e) = map.execute(Command::MoveNode { node: n, new_parent: parent, index, keep_world: true }) {
            map.cancel_transaction();
            return Err(e);
        }
    }
    map.commit_transaction();
    Ok(count)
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
    fn delete_rename_visibility_are_undoable_steps() {
        let mut map = doc(XML);
        let lod = map.find_by_name("lod").unwrap();
        let l0 = map.find_by_name("LOD0").unwrap();
        let before = map.document().to_bytes().unwrap();
        map.selection.set([lod, l0]);
        assert_eq!(top_level(&map, map.selection.nodes()), vec![lod]);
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
