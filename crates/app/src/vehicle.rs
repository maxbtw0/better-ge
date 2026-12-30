//! Gemeinsamer Aufbau der konfigurierten Szene für Config-Preview ([`live`]) und Icon-Export.
pub mod colors;
mod config;
pub mod live;
pub mod menu;
mod paint;
mod pose;
mod texts;
mod wheels;
use crate::presets;
use crate::references::Paints;
pub use config::Config;
pub use wheels::Catalog;
use i3dxml::Document;
use render::glam::{Mat4, Vec3};
use scene::{Command, MapDocument, NodeId, Transform};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

fn read(path: &Path) -> Result<Document, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Document::from_xml_bytes(&bytes).map_err(|e| e.to_string())
}

/// Ein Bauteil, das die Konfiguration an einen Node des Fahrzeugs hängt.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub link: NodeId,
    /// Lage relativ zu `link`.
    pub local: Mat4,
    pub file: PathBuf,
    /// Indexpfad in `file`, `None` = ganze Datei.
    pub node: Option<String>,
    /// Lage des Bauteils in seiner Datei verwerfen (Laufwerke).
    pub origin: bool,
    /// Lack je Material-Slot, die fahrzeugweiten eingeschlossen.
    pub paints: Paints,
    /// Siehe [`RefPart::look`](crate::references::RefPart).
    pub look: String,
}

/// Was die gewählte Konfiguration am Fahrzeug ändert, ohne es schon zu tun.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub visibility: HashMap<NodeId, bool>,
    /// Effekte (Auswurf, Staub) sind im Stand nie zu sehen.
    pub effects: Vec<NodeId>,
    /// Lack der Materialien des Fahrzeugs.
    pub paints: Paints,
    /// Shader-Werte einzelner Materialien aus `objectChange` (Material, Name, Wert), z. B. `offsetUV` der Typenschilder.
    pub params: Vec<(u32, String, String)>,
    pub parts: Vec<Part>,
}

impl Plan {
    pub fn new(map: &MapDocument, path: &Path, config: &Config) -> Result<Plan, String> {
        let mut plan = Plan::default();
        let xml = config.xml.as_ref();
        let paths = map.path_config();
        let mappings: HashMap<_, _> = xml.iter_tag("i3dMapping").filter_map(|n| Some((xml.get_raw(n, "id")?, xml.get_raw(n, "node")?))).collect();
        let lookup = |s: &str| map.node_by_index_path(mappings.get(s).copied().unwrap_or(s));
        // Erst inaktive Varianten ausschalten, dann die aktive anwenden.
        for enabled in [false, true] {
            for n in xml.iter_tag("objectChange").filter(|&n| config.applied(n) == enabled) {
                let Some(node) = xml.get_raw(n, "node").and_then(lookup) else { continue };
                if let Some(name) = xml.get_raw(n, "shaderParameter") {
                    if let Some(value) = xml.get_raw(n, if enabled { "shaderParameterActive" } else { "shaderParameterInactive" }) {
                        let materials = map.attr(node, "materialIds").unwrap_or_default();
                        plan.params.extend(i3dxml::id_list(&materials).flatten().map(|m| (m, name.to_owned(), value.to_owned())));
                    }
                }
                let Some(value) = xml.get_raw(n, if enabled { "visibilityActive" } else { "visibilityInactive" }) else { continue };
                plan.visibility.insert(node, matches!(value, "true" | "1"));
            }
        }
        // Leitungen und Rohre für Kombinationen aus Front- und Heckgerät. Das Spiel blendet sie erst beim Anhängen ein.
        for n in xml.iter_tag("toolConnectorHose").filter(|&n| config.active(n)) {
            if let Some(node) = xml.get_raw(n, "mountingNode").and_then(lookup) {
                plan.visibility.insert(node, false);
            }
        }
        // Effekte sind oft gewöhnliche Shapes mit einem auch für Bauteile benutzten Material.
        plan.effects.extend(xml.iter_tag("effectNode").filter_map(|el| xml.get_raw(el, "effectNode").or_else(|| xml.get_raw(el, "node")).and_then(lookup)));
        let painter = paint::Painter::new(config, paths, path);
        plan.parts = wheels::parts(config, &painter, path, lookup)?;
        for n in xml.iter_tag("crawler").filter(|&n| config.active(n)) {
            let Some(name) = xml.get_raw(n, "filename") else { continue };
            let Some(links) = xml.get_raw(n, "linkWheelNodes") else { continue };
            // Der Ursprung des Laufwerks sitzt auf dem ersten verknüpften Rad.
            let Some(link) = links.split_whitespace().next().and_then(lookup) else { continue };
            let crawler = painter.file(path, name);
            let doc = read(&crawler)?;
            let Some(file) = doc.find(doc.root(), "file") else { continue };
            let Some(source) = doc.get_raw(file, "name") else { continue };
            let side = if xml.get_raw(n, "isLeft") == Some("false") { "rightNode" } else { "leftNode" };
            let Some(part) = doc.get_raw(file, side) else { continue };
            plan.parts.push(Part { link, local: Mat4::IDENTITY, file: painter.file(&crawler, source), node: Some(part.to_owned()), origin: true, paints: Vec::new(), look: String::new() });
        }
        for tag in ["hub", "sharedLight", "sharedPart", "beaconLight"] {
            for n in xml.iter_tag(tag).filter(|&n| config.active(n)) {
                let Some(link) = xml.get_raw(n, "linkNode").and_then(lookup) else { continue };
                let mut local = Mat4::IDENTITY;
                let Some(s) = xml.get_raw(n, "filename") else { continue };
                let path = painter.file(path, s);
                if let Some(scale) = xml.get_raw(n, "scale") {
                    let dims: Vec<f32> = scale.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                    if dims.len() == 3 {
                        local *= Mat4::from_scale(Vec3::from_slice(&dims));
                    }
                }
                let mut paints = Vec::new();
                if tag == "hub" {
                    let offset = xml.get_raw(n, "offset").and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0);
                    let side = if xml.get_raw(n, "isLeft") == Some("true") { 1.0 } else { -1.0 };
                    local = Mat4::from_translation(Vec3::X * offset * side) * local;
                    paints = painter.hub(n);
                }
                let mut add = |file, node: Option<&str>| plan.parts.push(Part { link, local, file, node: node.map(str::to_owned), origin: false, paints: std::mem::take(&mut paints), look: String::new() });
                if path.extension().is_some_and(|s| s.eq_ignore_ascii_case("i3d")) {
                    add(path, xml.get_raw(n, "node"));
                } else {
                    let doc = read(&path)?;
                    let Some(name) = doc.find(doc.root(), "filename").and_then(|el| doc.element_text(el)) else { continue };
                    let side = if xml.get_raw(n, "isLeft") == Some("false") { "right" } else { "left" };
                    let part = doc
                        .find(doc.root(), "nodes")
                        .and_then(|el| doc.get_raw(el, side))
                        .or_else(|| doc.find(doc.root(), "rootNode").and_then(|el| doc.get_raw(el, "node")));
                    add(painter.file(&path, name.trim()), part);
                }
            }
        }
        // Reihenfolge wie im Spiel: Felgen und Naben, dann der eigene Lack der Bauteile, zuletzt die Konfigurationen.
        let (wheels, configured) = (painter.wheels(), painter.configured());
        for part in &mut plan.parts {
            part.paints.splice(0..0, wheels.iter().cloned());
            part.paints.extend(configured.iter().cloned());
        }
        plan.paints = [wheels, configured].concat();
        Ok(plan)
    }
}

pub fn assemble(map: &mut MapDocument, path: &Path, config: &Config) -> Result<HashSet<NodeId>, String> {
    let plan = Plan::new(map, path, config)?;
    let mut hidden = HashSet::new();
    for (&node, &visible) in &plan.visibility {
        if map.kind(node) != scene::NodeKind::ReferenceNode {
            map.execute(Command::SetVisibility { node, visible }).map_err(|e| e.to_string())?;
        } else if !visible {
            // Referenzen sind schreibgeschützt. Erst ihre gezeichneten Instanzen ausblenden.
            hidden.insert(node);
        }
    }
    for &node in &plan.effects {
        hidden.extend(map.subtree(node).iter().copied());
    }
    presets::paint(map, &plan.paints, 0).map_err(|e| e.to_string())?;
    for (id, name, value) in &plan.params {
        let Some(material) = map.material(*id).map(|m| m.node) else { continue };
        map.execute(Command::SetCustomParameter { material, name: name.clone(), value: Some(value.clone()) }).map_err(|e| e.to_string())?;
    }
    for part in &plan.parts {
        let Some(world) = map.world_matrix(part.link).map(|w| w * part.local) else { continue };
        let start = map.materials().len();
        let nodes = map.import_icon_part(&part.file, part.node.as_deref()).map_err(|e| format!("{}: {e}", part.file.display()))?;
        for node in nodes {
            let own = if part.origin { Mat4::IDENTITY } else { map.local_transform(node).matrix() };
            map.execute(Command::SetTransform { node, transform: Transform::from_matrix(&(world * own)) }).map_err(|e| e.to_string())?;
        }
        presets::paint(map, &part.paints, start).map_err(|e| e.to_string())?;
    }
    Ok(hidden)
}

#[cfg(test)]
mod tests;
