//! Strg+B: Auswahl an die angeklickte Stelle setzen (Mesh-Oberfläche, Terrain, ohne Terrain die Ebene y = 0).

use std::collections::HashSet;

use render::glam::Vec3;
use scene::{MapDocument, NodeId};

use crate::panels::OpenMap;
use crate::picking::Ray;

/// Ausgewählte Nodes samt Unterbäumen – die verschobenen Objekte sind kein Ziel für sich selbst.
pub fn moved_nodes(map: &MapDocument) -> HashSet<NodeId> {
    crate::gizmo::targets(map).iter().flat_map(|t| map.subtree(t.node).iter().copied()).collect()
}

/// Weltpunkt unter dem Strahl: nächstes sichtbares Mesh (ohne `skip`) oder Terrain; ohne Terrain die Bodenebene
/// y = 0. Treffer weiter als `max_dist` (Far-Plane) zählen nicht.
pub fn surface_point(o: &OpenMap, ray: &Ray, cam: Vec3, use_view_distance: bool, max_dist: f32, skip: &HashSet<NodeId>) -> Option<Vec3> {
    let mesh = crate::picking::pick_excluding(&o.map, &o.sync, Some(&o.refs), ray, cam, use_view_distance, &|n| skip.contains(&n))
        .map(|(_, t)| t);
    let terrain = match o.terrain.as_deref() {
        Some(t) => crate::field_overlay::ray_terrain(t, ray).map(|p| (p - ray.origin).length()),
        None => (ray.dir.y.abs() > 1e-6).then(|| -ray.origin.y / ray.dir.y).filter(|&t| t > 0.0),
    };
    let t = match (mesh, terrain) {
        (Some(a), Some(b)) => a.min(b),
        (a, b) => a.or(b)?,
    };
    (t <= max_dist).then(|| ray.origin + ray.dir * t)
}

/// Verschiebt die Auswahl so, dass der Pivot (Primärauswahl) auf `point` liegt; mehrere Objekte behalten ihren
/// Abstand zueinander. Ein Undo-Schritt. `false`, wenn nichts ausgewählt ist.
pub fn move_selection_to(map: &mut MapDocument, point: Vec3) -> bool {
    let Some(pivot) = crate::gizmo::pivot_world(map) else { return false };
    let targets = crate::gizmo::targets(map);
    if targets.is_empty() {
        return false;
    }
    let delta = point - pivot.w_axis.truncate();
    let nodes = targets
        .iter()
        .map(|t| {
            let mut tr = t.start;
            tr.translation += t.parent_world.inverse().transform_vector3(delta);
            (t.node, tr)
        })
        .collect();
    map.begin_transaction("An Klickposition setzen");
    let r = map.execute(scene::Command::SetTransforms { nodes });
    map.commit_transaction();
    match r {
        Ok(_) => true,
        Err(e) => {
            tracing::error!("An Klickposition setzen: {e}");
            false
        }
    }
}
