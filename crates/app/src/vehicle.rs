//! Gemeinsamer Aufbau der konfigurierten Szene für Config-Preview ([`live`]) und Icon-Export.
mod config;
pub mod live;
mod pose;
use crate::presets;
pub use config::Config;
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
    /// Materialvorlage bzw. Brand Color für alle Materialien.
    pub paint: Option<String>,
}

/// Was die gewählte Konfiguration am Fahrzeug ändert, ohne es schon zu tun.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub visibility: HashMap<NodeId, bool>,
    /// Effekte (Auswurf, Staub) sind im Stand nie zu sehen.
    pub effects: Vec<NodeId>,
    /// (Material-Slot, Vorlage)
    pub paints: Vec<(String, String)>,
    pub parts: Vec<Part>,
}

fn paint(map: &mut MapDocument, library: &presets::Library, name: &str, ids: Vec<u32>) -> Result<(), String> {
    let brand = library.brand(name);
    let source = library.template(name);
    if brand.is_none() && source.is_none() {
        return Ok(());
    }
    for id in ids {
        let Some(m) = map.material(id) else { continue };
        let src = source.map(presets::Source::Template).unwrap_or(presets::Source::ColorOnly);
        let patch = presets::Patch::new(map, m, src, brand, presets::Parts { color: true, surface: false, detail: false, replace_base: false });
        patch.apply(map, id).map_err(|e| e.to_string())?;
    }
    Ok(())
}

impl Plan {
    pub fn new(map: &MapDocument, path: &Path, config: &Config) -> Result<Plan, String> {
        let mut plan = Plan::default();
        let xml = config.xml.as_ref();
        let paths = map.path_config();
        let resolve = |path: &Path, s: &str| paths.resolve(path.parent().unwrap_or(Path::new("")), s);
        let mappings: HashMap<_, _> = xml.iter_tag("i3dMapping").filter_map(|n| Some((xml.get_raw(n, "id")?, xml.get_raw(n, "node")?))).collect();
        let lookup = |s: &str| map.node_by_index_path(mappings.get(s).copied().unwrap_or(s));
        // Erst inaktive Varianten ausschalten, dann die aktive anwenden.
        for enabled in [false, true] {
            for n in xml.iter_tag("objectChange").filter(|&n| config.active(n) == enabled) {
                let Some(node) = xml.get_raw(n, "node").and_then(lookup) else { continue };
                let Some(value) = xml.get_raw(n, if enabled { "visibilityActive" } else { "visibilityInactive" }) else { continue };
                plan.visibility.insert(node, matches!(value, "true" | "1"));
            }
        }
        // Effekte sind oft gewöhnliche Shapes mit einem auch für Bauteile benutzten Material.
        plan.effects.extend(xml.iter_tag("effectNode").filter_map(|el| xml.get_raw(el, "effectNode").or_else(|| xml.get_raw(el, "node")).and_then(lookup)));
        for n in xml.iter_tag("material").filter(|&n| config.active(n)) {
            if let (Some(slot), Some(name)) = (xml.get_raw(n, "materialSlotName"), xml.get_raw(n, "materialTemplateName")) {
                plan.paints.push((slot.to_owned(), name.to_owned()));
            }
        }
        let rims = xml.iter_tag("rimColorConfiguration").find(|&n| config.active(n)).and_then(|n| xml.get_raw(n, "materialTemplateName"));
        let catalog =
            xml.iter_tag("wheel").any(|n| xml.get_raw(n, "dimensions").is_some()).then(|| read(&paths.data_dir.join("shared/wheels/wheels.xml"))).transpose()?;
        for chain in config.wheels()? {
            let attr = |key| chain.iter().find_map(|&n| xml.get_raw(n, key));
            let Some(physics) = chain.iter().find_map(|&n| xml.find(n, "physics")) else { continue };
            let Some(link) =
                ["driveNode", "repr"].into_iter().find_map(|k| xml.get_raw(physics, k).and_then(lookup))
            else {
                continue;
            };
            let left = attr("isLeft") != Some("false");
            // Reine Physikräder haben keine eigene Geometrie, z. B. die Aufhängung eines Raupenlaufwerks.
            if attr("filename").is_none() && attr("dimensions").is_none() {
                continue;
            }
            let Some(filename) = attr("filename").or_else(|| {
                let dim = attr("dimensions")?;
                let cat = catalog.as_ref()?;
                cat.iter_tag("wheel").filter_map(|w| cat.get_raw(w, "filename")).find(|s| Path::new(s).file_stem().is_some_and(|v| v == dim))
            }) else {
                return Err("Reifendimension im Radkatalog nicht gefunden".into());
            };
            let path = resolve(path, filename);
            let wheel = read(&path)?;
            let Some(default) = wheel.find(wheel.root(), "default") else { continue };
            for tag in ["tire", "outerRim", "innerRim"] {
                let variant = attr("configId").and_then(|id| wheel.iter_tag("configuration").find(|&x| wheel.get_raw(x, "id") == Some(id)));
                let base = wheel.find(default, tag);
                let custom = variant.and_then(|x| wheel.find(x, tag));
                let part_attr = |key| custom.and_then(|x| wheel.get_raw(x, key)).or_else(|| base.and_then(|x| wheel.get_raw(x, key)));
                let Some(s) = part_attr("filename").filter(|s| *s != "-") else { continue };
                let node = part_attr(if left { "nodeLeft" } else { "nodeRight" }).or_else(|| part_attr("node"));
                let mut pose = Mat4::IDENTITY;
                if let Some(size) = part_attr("widthAndDiam") {
                    let mut dims = size.split_whitespace().filter_map(|s| s.parse::<f32>().ok());
                    if let (Some(w), Some(d)) = (dims.next(), dims.next()) {
                        pose *= Mat4::from_scale(Vec3::new(w, d, d) * 0.0254);
                    }
                }
                if !left && tag == "tire" && part_attr("nodeLeft") == node {
                    pose *= Mat4::from_rotation_y(std::f32::consts::PI);
                }
                plan.parts.push(Part {
                    link,
                    local: pose,
                    file: resolve(&path, s),
                    node: node.map(str::to_owned),
                    origin: false,
                    paint: rims.filter(|_| tag != "tire").map(str::to_owned),
                });
            }
        }
        for n in xml.iter_tag("crawler").filter(|&n| config.active(n)) {
            let Some(name) = xml.get_raw(n, "filename") else { continue };
            let Some(links) = xml.get_raw(n, "linkWheelNodes") else { continue };
            // Der Ursprung des Laufwerks sitzt auf dem ersten verknüpften Rad.
            let Some(link) = links.split_whitespace().next().and_then(lookup) else { continue };
            let crawler = resolve(path, name);
            let doc = read(&crawler)?;
            let Some(file) = doc.find(doc.root(), "file") else { continue };
            let Some(source) = doc.get_raw(file, "name") else { continue };
            let side = if xml.get_raw(n, "isLeft") == Some("false") { "rightNode" } else { "leftNode" };
            let Some(part) = doc.get_raw(file, side) else { continue };
            plan.parts.push(Part { link, local: Mat4::IDENTITY, file: resolve(&crawler, source), node: Some(part.to_owned()), origin: true, paint: None });
        }
        for tag in ["hub", "sharedLight", "sharedPart", "beaconLight"] {
            for n in xml.iter_tag(tag).filter(|&n| config.active(n)) {
                let Some(link) = xml.get_raw(n, "linkNode").and_then(lookup) else { continue };
                let mut local = Mat4::IDENTITY;
                let Some(s) = xml.get_raw(n, "filename") else { continue };
                let path = resolve(path, s);
                if let Some(scale) = xml.get_raw(n, "scale") {
                    let dims: Vec<f32> = scale.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                    if dims.len() == 3 {
                        local *= Mat4::from_scale(Vec3::from_slice(&dims));
                    }
                }
                let mut add = |file, node: Option<&str>| plan.parts.push(Part { link, local, file, node: node.map(str::to_owned), origin: false, paint: None });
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
                    add(resolve(&path, name.trim()), part);
                }
            }
        }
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
    let library = presets::Library::load(&map.path_config().data_dir);
    for (slot, name) in &plan.paints {
        let ids = map.materials().iter().filter(|m| m.name == *slot).map(|m| m.material_id).collect();
        paint(map, &library, name, ids)?;
    }
    for part in &plan.parts {
        let Some(world) = map.world_matrix(part.link).map(|w| w * part.local) else { continue };
        let start = map.materials().len();
        let nodes = map.import_icon_part(&part.file, part.node.as_deref()).map_err(|e| format!("{}: {e}", part.file.display()))?;
        for node in nodes {
            let own = if part.origin { Mat4::IDENTITY } else { map.local_transform(node).matrix() };
            map.execute(Command::SetTransform { node, transform: Transform::from_matrix(&(world * own)) }).map_err(|e| e.to_string())?;
        }
        if let Some(name) = &part.paint {
            let ids = map.materials()[start..].iter().map(|m| m.material_id).collect();
            paint(map, &library, name, ids)?;
        }
    }
    Ok(hidden)
}
