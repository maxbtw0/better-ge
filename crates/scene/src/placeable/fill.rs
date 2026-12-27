//! Füllstands-Ebenen einer Placeable-XML (Vorschau im Editor).
//!
//! Einfache Ebenen bewegen ihren Node zwischen `minY` und `maxY` (lokale Y-Translation) – `fillPlane`
//! (Silos, Güllebehälter), `foodPlane`, `strawPlane`, `waterPlane` (Ställe). `changeVisibility="true"`
//! blendet die Ebene bei leerem Lager aus. `simpleFillplane` (Verkaufsstellen) wird nur ein-/ausgeblendet.
//! `dynamicFillPlane`/`fillVolume` (Haufen) haben keine Pose, ihr Beispielhaufen entsteht in [`super::heap`].
//! Hypothese (Spieltest offen): Y = minY + (maxY − minY) · Füllgrad, X/Z bleiben wie in der i3d.

use i3dxml::{Document, NodeId};

use crate::math::Transform;
use crate::MapDocument;

use super::PlaceableXml;

/// Tags mit `minY`/`maxY`.
pub const MOVING_TAGS: &[&str] = &["fillPlane", "foodPlane", "strawPlane", "waterPlane"];
/// Nur Sichtbarkeit.
pub const TOGGLE_TAGS: &[&str] = &["simpleFillplane"];
/// Haufen, siehe [`super::heap`].
pub const HEAP_TAGS: &[&str] = &["dynamicFillPlane", "dynamicFoodPlane", "fillVolume"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillKind {
    Moving,
    Toggle,
    Heap,
}

#[derive(Clone, Debug)]
pub struct FillPlane {
    pub el: NodeId,
    pub tag: String,
    pub kind: FillKind,
    pub node: String,
    pub min_y: f32,
    pub max_y: f32,
    pub change_visibility: bool,
    /// fillType / fillTypes / defaultFillType.
    pub fill_types: Option<String>,
    /// Pfad der übergeordneten Abschnitte (z. B. `husbandry/straw`).
    pub context: String,
}

/// Alle Füllstands-Ebenen (in Dokumentreihenfolge).
pub fn fill_planes(doc: &Document) -> Vec<FillPlane> {
    let mut out = Vec::new();
    for el in doc.descendants(doc.root()) {
        let tag = doc.tag(el);
        let kind = if MOVING_TAGS.contains(&tag) {
            FillKind::Moving
        } else if TOGGLE_TAGS.contains(&tag) {
            FillKind::Toggle
        } else if HEAP_TAGS.contains(&tag) {
            FillKind::Heap
        } else {
            continue;
        };
        let Some(node) = doc.get(el, "node") else { continue };
        let f = |n: &str| doc.get(el, n).and_then(|v| v.trim().parse::<f32>().ok());
        let mut ctx = Vec::new();
        let mut cur = doc.parent(el);
        while let Some(p) = cur.filter(|&p| p != doc.root()) {
            ctx.push(doc.tag(p).to_string());
            cur = doc.parent(p);
        }
        ctx.reverse();
        out.push(FillPlane {
            el,
            tag: tag.to_string(),
            kind,
            node: node.into_owned(),
            min_y: f("minY").unwrap_or(0.0),
            max_y: f("maxY").unwrap_or(0.0),
            change_visibility: doc.get(el, "changeVisibility").is_some_and(|v| v.trim() == "true"),
            fill_types: ["fillType", "fillTypes", "defaultFillType"].iter().find_map(|n| doc.get(el, n).map(|s| s.into_owned())),
            context: ctx.join("/"),
        });
    }
    out
}

/// Vorschau-Pose einer Ebene beim Füllgrad `level` (0..1); `None` für Haufen oder unauflösbare Nodes.
pub fn pose(map: &MapDocument, x: &PlaceableXml, plane: &FillPlane, level: f32) -> Option<(NodeId, Transform, bool)> {
    let n = x.node(map, &plane.node)?;
    let mut t = map.local_transform(n);
    let level = level.clamp(0.0, 1.0);
    let base_vis = map.own_visibility(n);
    match plane.kind {
        FillKind::Moving => {
            t.translation.y = plane.min_y + (plane.max_y - plane.min_y) * level;
            let vis = if plane.change_visibility { level > 0.0 } else { base_vis };
            Some((n, t, vis))
        }
        FillKind::Toggle => Some((n, t, level > 0.0)),
        FillKind::Heap => None,
    }
}
