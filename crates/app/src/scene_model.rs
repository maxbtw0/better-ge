//! Darstellung der Node-Typen aus `crates/scene` (Icons). Die Panels arbeiten direkt mit
//! [`scene::MapDocument`]; Änderungen laufen ausschließlich über [`scene::Command`]s.

use std::collections::{HashMap, HashSet};

use egui_phosphor::regular as icons;
use scene::{MapDocument, NodeId, NodeKind};

pub fn kind_icon(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::TransformGroup => icons::DOT_OUTLINE,
        NodeKind::Shape => icons::CUBE,
        NodeKind::Light => icons::LIGHTBULB,
        NodeKind::Camera => icons::VIDEO_CAMERA,
        NodeKind::ReferenceNode => icons::LINK,
        NodeKind::TerrainTransformGroup => icons::MOUNTAINS,
        NodeKind::NavigationMesh => icons::PATH,
        NodeKind::Dummy => icons::CIRCLE_DASHED,
        NodeKind::Note => icons::NOTE,
        NodeKind::AudioSource => icons::SPEAKER_HIGH,
        NodeKind::Other => icons::QUESTION,
    }
}

/// Symbol eines Nodes; Bones (Gelenke eines Skins) bekommen ein eigenes.
pub fn node_icon(kind: NodeKind, bone: bool) -> &'static str {
    if bone { icons::BONE } else { kind_icon(kind) }
}

/// Bones der Skins (gewichtet oder Single Blend im Shape-Raum): Nodes aus `skinBindNodeIds` außer dem Shape selbst.
/// Teile von Merged Meshes sind sichtbare Objekte und zählen nicht dazu.
pub fn skin_bones(map: &MapDocument) -> HashSet<NodeId> {
    let mut ids: Option<HashMap<u32, NodeId>> = None;
    let mut out = HashSet::new();
    for &n in map.nodes() {
        if map.kind(n) != NodeKind::Shape {
            continue;
        }
        let Some(list) = map.document().get_raw(n, "skinBindNodeIds") else { continue };
        let merged = map
            .document()
            .get_raw(n, "shapeId")
            .and_then(|v| v.trim().parse::<u32>().ok())
            .and_then(|id| map.shape_entity(id)?.as_mesh())
            .is_some_and(crate::render_sync::is_merged_mesh);
        if merged {
            continue;
        }
        let ids = ids.get_or_insert_with(|| map.nodes().iter().filter_map(|&b| Some((map.node_id_attr(b)?, b))).collect());
        out.extend(list.split_ascii_whitespace().filter_map(|v| ids.get(&v.parse::<u32>().ok()?).copied()).filter(|&b| b != n));
    }
    out
}

/// [`skin_bones`], neu berechnet bei jeder inhaltlichen Änderung der Map (Verschieben zählt nicht).
#[derive(Default)]
pub struct BoneCache {
    revision: Option<u64>,
    bones: HashSet<NodeId>,
}

impl BoneCache {
    pub fn get(&mut self, map: &MapDocument) -> &HashSet<NodeId> {
        if self.revision != Some(map.content_revision()) {
            self.revision = Some(map.content_revision());
            self.bones = skin_bones(map);
        }
        &self.bones
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skin_bones_skip_merged_parts_and_the_shape() {
        let map = crate::render_sync::tests::merged_doc();
        assert!(skin_bones(&map).is_empty(), "Merged-Mesh-Teile sind keine Bones");
        let xml = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6"><Scene>
  <TransformGroup name="joint" nodeId="3"/>
  <Shape name="hose" shapeId="7" skinBindNodeIds="2 3" nodeId="2"/>
</Scene></i3D>"#;
        let map = crate::render_sync::tests::doc(xml);
        let bones = skin_bones(&map);
        assert_eq!(bones.len(), 1);
        assert!(bones.contains(&map.find_by_name("joint").unwrap()));
    }
}
