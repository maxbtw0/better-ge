//! Decals, die flach auf dem Boden liegen sollen.

use glam::Vec3;
use i3dxml::NodeId;

use crate::MapDocument;

/// Höchstzahl der geprüften Punkte je Decal.
const SAMPLES: usize = 48;
/// Ab dieser Aufwärts-Komponente der mittleren Flächennormale liegt ein Decal (sonst klebt es an einer Wand).
const LYING: f32 = 0.8;

/// Aufgelegte Fläche: Decal-Ebene gesetzt, auf das Terrain projiziert oder „decal“ im Namen von Node oder Material.
pub fn is_decal(map: &MapDocument, node: NodeId) -> bool {
    let d = map.document();
    let named = |s: &str| s.to_ascii_lowercase().contains("decal");
    d.get_raw(node, "decalLayer").is_some_and(|v| v != "0")
        || d.get_raw(node, "terrainDecal") == Some("true")
        || d.get_raw(node, "name").is_some_and(named)
        || d.get_raw(node, "materialIds").is_some_and(|ids| i3dxml::id_list(ids).flatten().any(|id| map.material(id).is_some_and(|m| named(&m.name))))
}

/// Eckpunkte in Weltkoordinaten, wenn der Node ein liegendes Decal ist, das die Engine nicht selbst auf das Terrain
/// projiziert.
pub fn lying_decal(map: &MapDocument, node: NodeId) -> Option<Vec<Vec3>> {
    if map.document().get_raw(node, "terrainDecal") == Some("true") || !is_decal(map, node) {
        return None;
    }
    let mesh = map.mesh(node)?;
    if mesh.is_bone_local() || mesh.positions.is_empty() {
        return None;
    }
    let world = map.world_matrix(node)?;
    let at = |i: u32| mesh.positions.get(i as usize).map(|&p| world.transform_point3(p.into()));
    let (mut up, mut area) = (0.0, 0.0);
    for t in mesh.absolute_indices().chunks_exact(3) {
        let (Some(a), Some(b), Some(c)) = (at(t[0]), at(t[1]), at(t[2])) else { continue };
        let n = (b - a).cross(c - a);
        up += n.y;
        area += n.length();
    }
    if area <= 0.0 || (up / area).abs() < LYING {
        return None;
    }
    let step = mesh.positions.len().div_ceil(SAMPLES);
    Some(mesh.positions.iter().step_by(step).map(|&p| world.transform_point3(p.into())).collect())
}
