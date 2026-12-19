//! Trigger eines Placeables für die Anzeige im Viewport.
//!
//! Quellen: alle Verweise der XML in Trigger-Attributen (`triggerNode`, `exactFillRootNode`, `playerTrigger`, …),
//! die Trigger-Shapes der i3d (`trigger="true"`), die die XML nicht nennt, und die FS25-Trigger-Marker
//! (`<triggerMarkers><triggerMarker node filename="…/markerIconMilk.i3d"/>`, das schwebende Symbol über dem
//! Trigger). Die Art ergibt sich aus dem Element bzw. seinen Vorfahren.

use i3dxml::{Document, NodeId as XmlId};

use super::PlaceableXml;
use crate::{MapDocument, NodeId, NodeKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TriggerKind {
    /// Tür/Tor (`animatedObject/controls`).
    Door,
    /// Befüllen (`loadTrigger`).
    Load,
    /// Abladen (`unloadTrigger`, `palletTrigger`, `baleTrigger`, `woodTrigger`).
    Unload,
    /// Spieler-Aktionen (`infoTrigger`, Kleiderschrank, Bett, Verkauf, …).
    Player,
    /// Lichtschalter (`lights/group`).
    Light,
    /// Tiere ein-/ausladen (`animals/loadingTrigger`).
    Animals,
    /// Andere XML-Verweise.
    Other,
    /// Trigger-Shape der i3d ohne Verweis in der XML.
    Unreferenced,
    /// FS25-Trigger-Symbol (`triggerMarker`).
    Marker,
}

impl TriggerKind {
    pub const ALL: [TriggerKind; 9] = [
        TriggerKind::Door,
        TriggerKind::Load,
        TriggerKind::Unload,
        TriggerKind::Player,
        TriggerKind::Light,
        TriggerKind::Animals,
        TriggerKind::Other,
        TriggerKind::Unreferenced,
        TriggerKind::Marker,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TriggerKind::Door => "Tür-/Tor-Trigger",
            TriggerKind::Load => "Befüll-Trigger",
            TriggerKind::Unload => "Ablade-Trigger",
            TriggerKind::Player => "Spieler-Trigger",
            TriggerKind::Light => "Licht-Trigger",
            TriggerKind::Animals => "Tier-Trigger",
            TriggerKind::Other => "Sonstige Trigger",
            TriggerKind::Unreferenced => "Trigger ohne XML-Eintrag",
            TriggerKind::Marker => "Trigger-Symbole (Marker)",
        }
    }

    pub fn color(self) -> [u8; 3] {
        match self {
            TriggerKind::Door => [255, 220, 60],
            TriggerKind::Load => [60, 200, 255],
            TriggerKind::Unload => [255, 120, 40],
            TriggerKind::Player => [120, 255, 120],
            TriggerKind::Light => [255, 255, 180],
            TriggerKind::Animals => [230, 120, 255],
            TriggerKind::Other => [200, 200, 200],
            TriggerKind::Unreferenced => [255, 70, 70],
            TriggerKind::Marker => [255, 255, 255],
        }
    }
}

/// Attribute, die auf einen Trigger zeigen.
pub const TRIGGER_ATTRS: &[&str] =
    &["triggerNode", "exactFillRootNode", "playerTrigger", "playerTriggerNode", "playerActionTrigger", "activationTriggerNode", "sellTriggerNode"];

#[derive(Clone, Debug, PartialEq)]
pub struct Trigger {
    pub kind: TriggerKind,
    pub node: NodeId,
    /// Verweis in der XML (Mapping-ID), `None` bei Trigger-Shapes ohne Eintrag.
    pub reference: Option<String>,
    /// Kurzbeschreibung (Element, Attribut, Fülltypen/saveId bzw. Marker-Symbol).
    pub label: String,
}

fn has_ancestor(doc: &Document, el: XmlId, tag: &str) -> Option<XmlId> {
    let mut cur = doc.parent(el);
    while let Some(p) = cur {
        if doc.tag(p) == tag {
            return Some(p);
        }
        cur = doc.parent(p);
    }
    None
}

fn kind_of(doc: &Document, el: XmlId, attr: &str) -> TriggerKind {
    if has_ancestor(doc, el, "animatedObject").is_some() {
        return TriggerKind::Door;
    }
    match doc.tag(el) {
        "loadTrigger" => TriggerKind::Load,
        "unloadTrigger" | "palletTrigger" | "baleTrigger" | "woodTrigger" => TriggerKind::Unload,
        "loadingTrigger" => TriggerKind::Animals,
        "infoTrigger" | "wardrobe" | "sleeping" | "sellingPoint" | "railroadCaller" | "weighingStation" | "palletBuyingStation" => TriggerKind::Player,
        _ if attr == "playerActionTrigger" => TriggerKind::Load,
        _ if has_ancestor(doc, el, "lights").is_some() => TriggerKind::Light,
        _ => TriggerKind::Other,
    }
}

fn describe(doc: &Document, el: XmlId, attr: &str) -> String {
    let mut s = doc.tag(el).to_string();
    if attr != "triggerNode" && attr != "node" {
        s.push_str(&format!(" · {attr}"));
    }
    if let Some(ao) = has_ancestor(doc, el, "animatedObject") {
        if let Some(id) = doc.get(ao, "saveId") {
            s = format!("{id} · {s}");
        }
    }
    if let Some(f) = doc.get(el, "fillTypes").or_else(|| doc.get(el, "fillTypeCategories")) {
        s.push_str(&format!(" · {f}"));
    }
    s
}

/// Alle Trigger (aufgelöst; nicht auflösbare XML-Verweise fehlen). Ein Node erscheint höchstens einmal je Art.
pub fn triggers(map: &MapDocument, x: &PlaceableXml) -> Vec<Trigger> {
    let doc = x.doc();
    let mut out: Vec<Trigger> = Vec::new();
    let mut push = |t: Trigger, out: &mut Vec<Trigger>| {
        if !out.iter().any(|o| o.node == t.node && o.kind == t.kind) {
            out.push(t);
        }
    };
    for el in doc.descendants(doc.root()) {
        let tag = doc.tag(el);
        if tag == "triggerMarker" {
            if let Some(r) = doc.get(el, "node") {
                if let Some(n) = x.node(map, &r) {
                    let icon = doc
                        .get(el, "filename")
                        .map(|f| {
                            let stem = f.rsplit(['/', '\\']).next().unwrap_or(&f).trim_end_matches(".i3d").to_string();
                            stem.strip_prefix("markerIcon").unwrap_or(&stem).to_string()
                        })
                        .unwrap_or_default();
                    push(Trigger { kind: TriggerKind::Marker, node: n, reference: Some(r.into_owned()), label: icon }, &mut out);
                }
            }
            continue;
        }
        let attrs: Vec<&str> = if tag == "loadingTrigger" { vec!["node"] } else { TRIGGER_ATTRS.to_vec() };
        for attr in attrs {
            let Some(r) = doc.get(el, attr) else { continue };
            let Some(n) = x.node(map, &r) else { continue };
            push(Trigger { kind: kind_of(doc, el, attr), node: n, reference: Some(r.into_owned()), label: describe(doc, el, attr) }, &mut out);
        }
    }
    for &n in map.nodes() {
        if map.kind(n) == NodeKind::Shape && map.attr(n, "trigger").as_deref() == Some("true") && !out.iter().any(|t| t.node == n) {
            push(Trigger { kind: TriggerKind::Unreferenced, node: n, reference: None, label: map.name(n) }, &mut out);
        }
    }
    out.sort_by_key(|t| t.kind);
    out
}

/// Lokale Bounding-Box (min, max) des Meshes eines Shape-Nodes.
pub fn local_box(map: &MapDocument, node: NodeId) -> Option<(glam::Vec3, glam::Vec3)> {
    let id: u32 = map.attr(node, "shapeId")?.trim().parse().ok()?;
    let shapes::Entity::Mesh(m) = map.shape_entity(id)? else { return None };
    let mut it = m.positions.iter().map(|&p| glam::Vec3::from(p));
    let first = it.next()?;
    Some(it.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
}
