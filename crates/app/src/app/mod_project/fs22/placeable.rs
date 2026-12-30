use super::{Document, PathConfig, Result};
use i3dxml::NodeId;
use scene::MapDocument;
use std::collections::HashMap;

pub(super) type Roles = HashMap<NodeId, &'static str>;

pub(super) fn resolve(xml: &Document, map: &MapDocument, reference: &str) -> Result<NodeId> {
    let path = xml
        .iter_tag("i3dMapping")
        .find(|&n| xml.get_raw(n, "id") == Some(reference))
        .and_then(|n| xml.get(n, "node"))
        .unwrap_or(reference.into());
    let path = if path.contains('>') {
        path.into_owned()
    } else {
        format!("0>{path}")
    };
    map.node_by_index_path(&path)
        .ok_or_else(|| t!("I3D reference cannot be resolved: {reference} ({path})").into())
}

/// FS22 ignored a node name without entry in the mappings. The scene often has exactly one node of that name.
fn missing_mappings(xml: &mut Document, scene: &Document) -> Result<()> {
    let Some(mappings) = xml.find(xml.root(), "i3dMappings") else { return Ok(()) };
    let known = xml.iter_tag("i3dMapping").filter_map(|n| xml.get_raw(n, "id").map(str::to_owned)).collect::<std::collections::BTreeSet<_>>();
    let wanted = xml
        .iter()
        .flat_map(|n| xml.attrs(n))
        .filter(|(k, v)| (*k == "node" || k.ends_with("Node")) && v.starts_with(|c: char| c.is_ascii_alphabetic()) && !known.contains(*v))
        .map(|(_, v)| v.to_owned())
        .collect::<std::collections::BTreeSet<_>>();
    if wanted.is_empty() {
        return Ok(());
    }
    let map = MapDocument::from_document(scene.clone(), None, PathConfig::default());
    for name in wanted {
        let mut nodes = scene.iter().filter(|&n| scene.get_raw(n, "nodeId").is_some() && scene.get_raw(n, "name") == Some(name.as_str()));
        if let (Some(node), None) = (nodes.next(), nodes.next()) {
            if let Some(path) = map.index_path(node) {
                add(xml, mappings, "i3dMapping", &[("id", &name), ("node", &path)])?;
            }
        }
    }
    Ok(())
}

/// The pallet shop of FS25 stops with an error at goods without a pallet.
pub(super) fn pallet_shop(xml: &mut Document, paths: &PathConfig, log: &mut Vec<String>) -> Result<()> {
    let Some(shop) = xml.find(xml.root(), "palletBuyingStation") else { return Ok(()) };
    let Ok(text) = std::fs::read_to_string(paths.data_dir.join("maps/maps_fillTypes.xml")) else { return Ok(()) };
    let goods = Document::parse(text.trim_start_matches('\u{feff}'))?;
    let bare = goods.iter_tag("fillType").filter(|&n| goods.find(n, "pallet").is_none()).filter_map(|n| goods.get_raw(n, "name")).collect::<std::collections::BTreeSet<_>>();
    let mut gone = vec![];
    for n in xml.children(shop).filter(|&n| xml.tag(n) == "fillType").collect::<Vec<_>>() {
        let name = xml.get_raw(n, "name").unwrap_or_default().to_ascii_uppercase();
        if bare.contains(name.as_str()) {
            xml.remove(n)?;
            gone.push(name);
        }
    }
    if !gone.is_empty() {
        log.push(t!("Check – pallet shop no longer sells {}, FS25 has no pallets for it", gone.join(", ")));
    }
    Ok(())
}

/// References to assets that FS25 split up or moved.
pub(super) fn markers(xml: &mut Document, paths: &PathConfig) -> Result<()> {
    // In-world trigger markers. Store images are independent.
    for marker in xml.iter_tag("triggerMarker").collect::<Vec<_>>() {
        if xml.get_raw(marker, "filename") != Some("$data/shared/assets/marker/markerIcons.xml") {
            continue;
        }
        let icon = match (xml.get_raw(marker, "node"), xml.get_raw(marker, "id")) {
            (Some("markerFood"), Some("UNLOAD")) => "Food",
            (Some("markerLiquidManure"), Some("LOAD")) => "Slurry",
            (Some("markerMilk"), Some("LOAD")) => "Milk",
            (_, Some("LOAD")) => "Load",
            (_, Some("UNLOAD")) => "Unload",
            (_, Some("ANIMALS")) => "Animals",
            (_, Some("WRENCH")) => "Wrench",
            (_, Some("WATER")) => "Water",
            (_, Some("BASKET")) => "Shopping",
            (_, Some("QUESTION_MARK")) => "QuestionMark",
            (_, Some("EXCLAMATION_MARK")) => "ExclamationMark",
            (_, id) => return Err(t!("Unknown trigger symbol: {id:?}").into()),
        };
        let path = format!("shared/assets/marker/markerIcon{icon}.i3d");
        if !paths.data_dir.join(&path).is_file() {
            return Err(t!("FS25 trigger symbol missing: {path}").into());
        }
        xml.set(marker, "filename", &format!("$data/{path}"));
        xml.remove_attr(marker, "id");
    }
    for plant in xml.iter_tag("plant").collect::<Vec<_>>() {
        let target = xml
            .get_raw(plant, "xmlFilename")
            .and_then(|v| v.strip_prefix("$data/placeables/lizard/greenhouses/"))
            .map(|v| format!("placeables/brandless/greenhouses/vegetables/{v}"));
        if let Some(target) = target.filter(|t| paths.data_dir.join(t).is_file()) {
            xml.set(plant, "xmlFilename", &format!("$data/{target}"));
        }
    }
    Ok(())
}

/// Pastures of FS25 give no milk. This type of the mod does, see `cleanup::milk_pasture`.
pub(super) const MILK_PASTURE: &str = "cowHusbandryPastureMilk";

/// FS25 barns have one fence type and gates only as part of a section.
pub(super) fn simplify_fences(xml: &mut Document, log: &mut Vec<String>) -> Result<()> {
    let Some(fences) = xml.find(xml.root(), "husbandry").and_then(|h| xml.find(h, "fences")) else {
        return Ok(());
    };
    let mut first: Option<String> = None;
    for n in xml.children(fences).collect::<Vec<_>>() {
        // Builders of maps turn a fence off by removing its posts.
        if xml.tag(n) == "fence" && xml.children(n).next().is_none() {
            xml.remove(n)?;
            continue;
        }
        if xml.tag(n) == "gate" {
            xml.remove(n)?;
            log.push(t!("Error – single fence gate at the barn is dropped, FS25 needs start and end nodes for it.").into());
            continue;
        }
        let Some(name) = xml.get_raw(n, "filename").map(str::to_owned) else {
            continue;
        };
        match &first {
            Some(kind) if *kind != name => {
                log.push(t!("Check – barn fence {name} unified to {kind}"));
                let kind = kind.clone();
                xml.set(n, "filename", &kind);
            }
            Some(_) => {}
            None => first = Some(name),
        }
    }
    if xml.children(fences).next().is_none() {
        xml.remove(fences)?;
    }
    Ok(())
}

fn barn_fence(xml: &mut Document, h: NodeId, paths: &PathConfig) -> Result<()> {
    if let Some(fences) = xml.find(h, "fences") {
        let mut sections = None;
        let mut previous = None;
        for old in xml.children(fences).collect::<Vec<_>>() {
            if xml.tag(old) != "fence" {
                return Err(t!("Separate fence gate in the barn. FS25 needs start and end nodes for the gate segment. Please assign them manually.").into());
            }
            let name = xml.get_raw(old, "filename").unwrap_or("");
            let target = match name.rsplit('/').next().unwrap_or("") {
                "cowFenceSingleton.xml" => "cowFence/cowFence.xml",
                "chickenNetFenceSingleton.xml" => "chickenNetFence/chickenNetFence.xml",
                "sheepNetFenceSingleton.xml" => "sheepNetFence/sheepNetFence.xml",
                "fencesFarmLevel01Singleton.xml" => "level01/fencesFarmLevel01.xml",
                "fencesFarmLevel02Singleton.xml" => "level02/fencesFarmLevel02.xml",
                "fencesFarmLevel03Singleton.xml" => "level03/fencesFarmLevel03.xml",
                "fencesFarmLevel04Singleton.xml" => "level04/fencesFarmLevel04.xml",
                "fencesFarmLevel05Singleton.xml" => "level05/fencesFarmLevel05.xml",
                _ => return Err(t!("Unknown barn fence: {name}").into()),
            };
            let rel = format!("placeables/brandless/fences/husbandries/{target}");
            if !paths.data_dir.join(&rel).is_file() || previous.is_some_and(|p| p != target) {
                return Err(t!("Missing or mixed barn fence. Please check manually.").into());
            }
            previous = Some(target);
            let parent = match sections {
                Some(id) => id,
                None => {
                    let fence = add(xml, h, "fence", &[("xmlFilename", &format!("$data/{rel}"))])?;
                    let id = add(xml, fence, "sections", &[])?;
                    sections = Some(id);
                    id
                }
            };
            let section = add(xml, parent, "section", &[("segmentId", "SEGMENT")])?;
            let nodes = xml.children(old).collect::<Vec<_>>();
            for node in nodes {
                xml.detach(node)?;
                xml.append_child(section, node)?;
            }
        }
        // The game lets the player place one section, the last one. Short pieces
        // between walls and gates stay fixed.
        if let Some(parent) = sections {
            let long = xml
                .children(parent)
                .map(|n| (xml.children(n).count(), n))
                .filter(|(count, _)| *count > 2)
                .max_by_key(|(count, _)| *count);
            if let Some((_, section)) = long {
                xml.detach(section)?;
                xml.append_child(parent, section)?;
                xml.set(section, "customizable", "true");
            }
        }
        xml.remove(fences)?;
    }
    Ok(())
}

pub(super) fn prepare(
    xml: &mut Document,
    scene: &Document,
    paths: &PathConfig,
    external_nav: bool,
) -> Result<Roles> {
    let map = MapDocument::from_document(scene.clone(), None, paths.clone());
    // Building shaders still target nodes, whereas vehicle paints use material slots.
    let root = xml.root();
    missing_mappings(xml, scene)?;
    if xml.get_raw(root, "type").is_some_and(|t| t.starts_with("pdlc_")) && xml.find(root, "palletBuyingStation").is_some() {
        xml.set(root, "type", "palletBuyingStation");
    }
    // FS25 colors have no alpha value.
    for n in xml.iter_tag("display").collect::<Vec<_>>() {
        for key in ["color", "hiddenColor"] {
            let new = xml.get_raw(n, key).map(|v| v.split_whitespace().collect::<Vec<_>>()).filter(|v| v.len() == 4).map(|v| v[..3].join(" "));
            if let Some(v) = new {
                xml.set(n, key, &v);
            }
        }
    }
    if xml
        .get_raw(root, "xsi:noNamespaceSchemaLocation")
        .is_some_and(|p| p.ends_with("/placeable.xsd"))
    {
        xml.set(
            root,
            "xsi:noNamespaceSchemaLocation",
            "https://validation.gdn.giants-software.com/xml/fs25/placeable.xsd",
        );
    }
    if let Some(species) = xml
        .find(root, "storeData")
        .and_then(|store| xml.find(store, "species"))
    {
        for id in xml.child_nodes(species).to_vec() {
            if xml
                .text(id)
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("placeable"))
            {
                xml.set_text(id, "PLACEABLE");
            }
        }
    }
    for frame in xml.iter_tag("keyFrame").collect::<Vec<_>>() {
        if let Some(rot) = xml.get_raw(frame, "trotation").map(str::to_owned) {
            if xml.get_raw(frame, "rotation").is_none() {
                if rot.split_whitespace().count() == 2 {
                    xml.set(frame, "rotation", &format!("{} 0", rot.trim()));
                } else {
                    xml.set(frame, "rotation", &rot);
                }
            }
            xml.remove_attr(frame, "trotation");
        }
    }
    // Both FS25 heap variants are extensions. Only the barn requirement differs.
    if xml.get_raw(root, "type") == Some("manureHeap") {
        if let Some(heap) = xml.find(root, "manureHeap") {
            if xml.get_raw(heap, "needsBarn").is_none() {
                let needs = xml
                    .get_raw(heap, "isExtension")
                    .unwrap_or("false")
                    .to_owned();
                xml.set(heap, "needsBarn", &needs);
                xml.set(heap, "isExtension", "true");
            }
        }
        for n in xml.iter_tag("set").collect::<Vec<_>>() {
            if xml.get_raw(n, "path") == Some("placeable.manureHeap#isExtension") {
                xml.set(n, "path", "placeable.manureHeap#needsBarn");
            }
        }
    }
    // Containers and pallets with wood have their own trigger type in FS25.
    for wood in xml.iter_tag("woodTrigger").collect::<Vec<_>>() {
        if xml.get_raw(wood, "class") == Some("PalletUnloadTrigger") {
            let pallet = super::vehicle::rename(xml, wood, "palletTrigger")?;
            xml.remove_attr(pallet, "class");
        }
    }
    // FS25 registers bale, wood and pallet triggers on the station, alongside unloadTrigger.
    let own_trigger = |tag: &str| matches!(tag, "baleTrigger" | "woodTrigger" | "palletTrigger");
    for trigger in xml.iter_tag("unloadTrigger").collect::<Vec<_>>() {
        let Some(station) = xml
            .parent(trigger)
            .filter(|&p| matches!(xml.tag(p), "unloadingStation" | "sellingStation"))
        else {
            continue;
        };
        // Some LS22 stations use an unloadTrigger solely to group bale triggers.
        let wrapper = xml.children(trigger).any(|n| own_trigger(xml.tag(n)))
            && xml.children(trigger).all(|n| own_trigger(xml.tag(n)))
            && xml
                .attrs(trigger)
                .all(|(key, _)| matches!(key, "fillTypes" | "fillTypeCategories"));
        for bale in xml
            .children(trigger)
            .filter(|&n| own_trigger(xml.tag(n)))
            .collect::<Vec<_>>()
        {
            for key in ["fillTypes", "fillTypeCategories"] {
                if xml.get_raw(bale, key).is_none() {
                    if let Some(v) = xml.get_raw(trigger, key).map(str::to_owned) {
                        xml.set(bale, key, &v);
                    }
                }
            }
            xml.detach(bale)?;
            xml.append_child(station, bale)?;
        }
        if wrapper {
            xml.remove(trigger)?;
        }
    }
    if let Some(old) = xml.find(root, "colorable") {
        if let (Some(nodes), Some(colors), None) = (
            xml.find(old, "nodes"),
            xml.find(old, "colors"),
            xml.find(root, "colorConfigurations"),
        ) {
            let values = xml
                .children(colors)
                .filter_map(|n| xml.get(n, "value").map(|v| v.into_owned()))
                .collect::<Vec<_>>();
            if !values.is_empty() && values.len() == xml.children(colors).count() {
                let position = xml.children(root).position(|n| n == old).unwrap();
                let new = xml.create_element("colorConfigurations");
                xml.insert_child(root, position, new)?;
                for value in values {
                    let value = if value.split_whitespace().count() == 4
                        && value.split_whitespace().all(|v| v.parse::<f32>().is_ok())
                    {
                        value
                            .split_whitespace()
                            .take(3)
                            .collect::<Vec<_>>()
                            .join(" ")
                    } else {
                        value
                    };
                    add(xml, new, "colorConfiguration", &[("color", &value)])?;
                }
                for node in xml.children(nodes).collect::<Vec<_>>() {
                    xml.detach(node)?;
                    xml.append_child(new, node)?;
                }
                xml.remove(old)?;
            }
        }
    }
    markers(xml, paths)?;
    if let Some(h) = xml.find(xml.root(), "husbandry") {
        xml.set_indent_unit(&xml.detect_indent_unit().unwrap_or_else(|| "    ".into()));
        husbandry(xml, &map, h, paths, external_nav)?;
    }
    let mut roles = Roles::new();
    for n in xml.iter() {
        let tag = xml.tag(n);
        for (attr, reference) in xml.attrs(n) {
            let role = match (tag, attr) {
                ("wallLeft" | "wallRight", "collision")
                    if xml.parent(n).is_some_and(|p| xml.tag(p) == "bunkerSilo") =>
                {
                    "BUNKER_WALL"
                }
                ("controls" | "group" | "light" | "lightGroup", "triggerNode")
                | ("sleeping" | "wardrobe", "triggerNode")
                | ("silo", "playerActionTrigger")
                | ("playerInteractionTrigger", "node")
                | ("woodTrigger", "activationTriggerNode") => "PLAYER_TRIGGER",
                ("trigger", "node")
                    if std::iter::successors(xml.parent(n), |&id| xml.parent(id))
                        .any(|id| matches!(xml.tag(id), "lights" | "animatedObjects")) =>
                {
                    "PLAYER_TRIGGER"
                }
                ("woodTrigger", "triggerNode")
                    if xml.get_raw(n, "class") == Some("PalletUnloadTrigger") =>
                {
                    "VEHICLE_TRIGGER"
                }
                ("woodTrigger", "triggerNode") => "WOOD_TRIGGER",
                ("loadTrigger" | "fillTrigger", "triggerNode" | "node") => "FILL_TRIGGER",
                ("workshop", "triggerNode") => "PLAYER_VEHICLE_TRIGGER",
                ("area", "activationTriggerNode")
                    if xml.parent(n).is_some_and(|p| xml.tag(p) == "manureHeap") =>
                {
                    "PLAYER_VEHICLE_TRIGGER"
                }
                ("unloadTrigger" | "feedingTrough", "exactFillRootNode") => "EXACT_FILL_ROOT_NODE",
                ("objectTrigger", "node") => "OBJECT_TRIGGER",
                ("baleTrigger", "triggerNode") => "DYN_OBJECT_TRIGGER",
                ("palletTrigger", "node" | "triggerNode") | ("sellingPoint", "sellTriggerNode") => {
                    "VEHICLE_TRIGGER"
                }
                ("palletBuyingStation", "triggerNode") => "PLAYER_TRIGGER",
                ("weighingStation", "triggerNode") => "VEHICLE_TRIGGER",
                ("loadingTrigger" | "interactionTrigger", "node") => "PLAYER_VEHICLE_TRIGGER",
                ("sellingPoint", "playerTriggerNode")
                | ("playerTrigger", "node")
                | ("infoTrigger", "triggerNode") => {
                    let id = resolve(xml, &map, reference)?;
                    if matches!(
                        scene.get_raw(id, "collisionMask"),
                        Some("3145728" | "0x300000")
                    ) || (tag == "sellingPoint" && scene.get_raw(id, "collisionMask").is_none())
                    {
                        "PLAYER_VEHICLE_TRIGGER"
                    } else {
                        "PLAYER_TRIGGER"
                    }
                }
                _ => continue,
            };
            let id = resolve(xml, &map, reference)?;
            if map.tag(id) != "Shape" {
                return Err(t!("{}.{attr} ({reference}) does not point to a shape.",
                    tag
                )
                .into());
            }
            if let Some(old) = roles.insert(id, role) {
                if old != role {
                    if [old, role].iter().all(|r| {
                        matches!(
                            *r,
                            "PLAYER_TRIGGER" | "VEHICLE_TRIGGER" | "PLAYER_VEHICLE_TRIGGER"
                        )
                    }) {
                        roles.insert(id, "PLAYER_VEHICLE_TRIGGER");
                    } else if [old, role].contains(&"EXACT_FILL_ROOT_NODE")
                        && [old, role].contains(&"WOOD_TRIGGER")
                    {
                        roles.insert(id, "WOOD_FILL_TRIGGER");
                    } else if [old, role].contains(&"EXACT_FILL_ROOT_NODE")
                        && [old, role].contains(&"DYN_OBJECT_TRIGGER")
                    {
                        roles.insert(id, "BALE_FILL_TRIGGER");
                    } else if matches!(old, "WOOD_FILL_TRIGGER" | "BALE_FILL_TRIGGER")
                        && matches!(role, "EXACT_FILL_ROOT_NODE" | "WOOD_TRIGGER" | "DYN_OBJECT_TRIGGER")
                        && (old == "WOOD_FILL_TRIGGER") != (role == "DYN_OBJECT_TRIGGER")
                    {
                        roles.insert(id, old);
                    } else {
                        return Err(t!("Ambiguous trigger assignment: {reference} ({old}, {role})"
                        )
                        .into());
                    }
                }
            }
        }
    }
    Ok(roles)
}

fn add(xml: &mut Document, parent: NodeId, tag: &str, attrs: &[(&str, &str)]) -> Result<NodeId> {
    let child = xml.create_element_with(tag, attrs);
    xml.append_child(parent, child)?;
    Ok(child)
}

fn buffalo_milk(xml: &mut Document, husbandry: NodeId) -> Result<()> {
    for node in xml.descendants(husbandry).collect::<Vec<_>>() {
        if !matches!(
            xml.tag(node),
            "storage" | "loadingStation" | "unloadingStation" | "loadTrigger" | "unloadTrigger"
        ) {
            continue;
        }
        let types = xml.get_raw(node, "fillTypes").unwrap_or("");
        let has = |name| types.split_whitespace().any(|t| t == name);
        if has("MILK") && !has("BUFFALOMILK") {
            xml.set(node, "fillTypes", &format!("{types} BUFFALOMILK"));
        }
        if xml.tag(node) == "storage" {
            let capacity = |kind| {
                xml.children(node)
                    .find(|&n| xml.tag(n) == "capacity" && xml.get_raw(n, "fillType") == Some(kind))
            };
            if capacity("BUFFALOMILK").is_none() {
                if let Some(value) = capacity("MILK")
                    .and_then(|n| xml.get_raw(n, "capacity"))
                    .map(str::to_owned)
                {
                    add(
                        xml,
                        node,
                        "capacity",
                        &[("fillType", "BUFFALOMILK"), ("capacity", &value)],
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn husbandry(
    xml: &mut Document,
    map: &MapDocument,
    h: NodeId,
    paths: &PathConfig,
    external_nav: bool,
) -> Result<()> {
    let animals = xml.find(h, "animals").ok_or(t!("Barn without animals"))?;
    let nav = xml
        .find(animals, "navigation")
        .ok_or(t!("Barn without navigation"))?;
    if external_nav {
        resolve(
            xml,
            map,
            xml.get_raw(nav, "rootNode")
                .ok_or(t!("navigation.rootNode missing"))?,
        )?;
    } else if let Some(reference) = xml.get_raw(nav, "shape") {
        if map.tag(resolve(xml, map, reference)?) != "Shape" {
            return Err(t!("Invalid navmesh shape.").into());
        }
    } else {
        let root = resolve(
            xml,
            map,
            xml.get_raw(nav, "rootNode")
                .ok_or(t!("navigation.rootNode missing"))?,
        )?;
        let shapes = map
            .children(root)
            .into_iter()
            .filter(|&n| {
                let name = map.attr(n, "name").unwrap_or_default().to_ascii_lowercase();
                map.tag(n) == "Shape"
                    && (name.contains("navmesh")
                        || name.contains("navigationmesh")
                        || map.attr(n, "buildNavMeshMask").is_some())
            })
            .collect::<Vec<_>>();
        let [shape] = shapes.as_slice() else {
            return Err(t!("No unique navmesh shape under navigation.rootNode. Please check external navigation manually.").into());
        };
        let path = map.index_path(*shape).ok_or(t!("Navmesh path missing"))?;
        let reference = if let Some(mappings) = xml.find(xml.root(), "i3dMappings") {
            let id = "navigationMeshShape";
            let existing = xml
                .iter_tag("i3dMapping")
                .find(|&n| xml.get_raw(n, "id") == Some(id));
            if let Some(n) = existing {
                if xml.get_raw(n, "node") != Some(&path) {
                    return Err(t!("navigationMeshShape is already assigned differently.").into());
                }
            } else {
                add(xml, mappings, "i3dMapping", &[("id", id), ("node", &path)])?;
            }
            id.to_owned()
        } else {
            path
        };
        xml.set(nav, "shape", &reference);
        xml.remove_attr(nav, "rootNode");
        xml.remove_attr(nav, "filename");
    }
    if xml.get_raw(animals, "baseMaxNumAnimals").is_none() {
        if let Some(max) = xml.get_raw(animals, "maxNumAnimals").map(str::to_owned) {
            xml.set(animals, "baseMaxNumAnimals", &max);
        }
    }
    let root = xml.root();
    match xml.get_raw(root, "type") {
        Some("cowHusbandry") => {
            xml.set(root, "type", "cowHusbandryBarnMilk");
            buffalo_milk(xml, h)?;
        }
        Some("cowHusbandryPasture") if xml.find(h, "milk").is_some() => {
            xml.set(root, "type", MILK_PASTURE);
            buffalo_milk(xml, h)?;
        }
        // Mods name their own types freely, the animals tell what the barn is for.
        Some(kind) if kind.starts_with("cowHusbandry") || xml.get_raw(animals, "type").is_some_and(|t| t.eq_ignore_ascii_case("COW")) => buffalo_milk(xml, h)?,
        Some("chickenHusbandry") if xml.find(h, "fences").is_some() => {
            xml.set(root, "type", "chickenHusbandryPasture")
        }
        _ => {}
    }
    if let Some(food) = xml.find(h, "food") {
        for trough in xml
            .children(food)
            .filter(|&n| xml.tag(n) == "feedingTrough")
            .collect::<Vec<_>>()
        {
            let trigger = add(xml, food, "unloadTrigger", &[])?;
            for (k, v) in xml
                .attrs(trough)
                .map(|(k, v)| (k.to_owned(), i3dxml::unescape(v).into_owned()))
                .collect::<Vec<_>>()
            {
                xml.set(trigger, &k, &v);
            }
            for child in xml.children(trough).collect::<Vec<_>>() {
                xml.detach(child)?;
                xml.append_child(food, child)?;
            }
            xml.remove(trough)?;
        }
    }
    if let Some(pallets) = xml.find(h, "pallets") {
        if let Some(fill) = xml.get_raw(pallets, "fillType").map(str::to_owned) {
            let children = xml.children(pallets).collect::<Vec<_>>();
            let spawner = add(xml, pallets, "palletSpawner", &[("fillTypes", &fill)])?;
            xml.remove_attr(pallets, "fillType");
            xml.remove_attr(pallets, "unitText");
            if let Some(max) = xml.get_raw(pallets, "maxNumPallets").map(str::to_owned) {
                xml.set(spawner, "maxNumPallets", &max);
                xml.remove_attr(pallets, "maxNumPallets");
            }
            for child in children {
                xml.detach(child)?;
                xml.append_child(spawner, child)?;
            }
        }
    }
    barn_fence(xml, h, paths)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::collisions;
    use super::*;

    #[test]
    fn pallet_shop_only_sells_goods_with_pallets() -> Result<()> {
        let dir = crate::references::tests::temp_dir("fs22_pallets");
        std::fs::create_dir_all(dir.join("maps"))?;
        std::fs::write(dir.join("maps/maps_fillTypes.xml"), "\u{feff}<map><fillTypes><fillType name=\"SEEDS\"/><fillType name=\"FLOUR\"><pallet filename=\"a.xml\"/></fillType></fillTypes></map>")?;
        let paths = PathConfig { data_dir: dir, ..Default::default() };
        let mut xml = Document::parse(r#"<placeable><palletBuyingStation><fillType name="SEEDS"/><fillType name="FLOUR"/><fillType name="OWN"/><palletSpawner/></palletBuyingStation></placeable>"#)?;
        let mut log = vec![];
        pallet_shop(&mut xml, &paths, &mut log)?;
        assert_eq!(xml.iter_tag("fillType").filter_map(|n| xml.get_raw(n, "name")).collect::<Vec<_>>(), ["FLOUR", "OWN"]);
        assert_eq!((log.len(), xml.iter_tag("palletSpawner").count()), (1, 1));
        Ok(())
    }

    #[test]
    fn second_game_test_messages_of_buildings() -> Result<()> {
        let paths = PathConfig::default();
        let scene = Document::parse(r#"<i3D><Scene><TransformGroup nodeId="1" name="root"><Shape nodeId="2" name="infoTrigger"/><Shape nodeId="3" name="two"/><Shape nodeId="4" name="two"/></TransformGroup></Scene></i3D>"#)?;
        let mut shop = Document::parse(
            r#"<placeable type="pdlc_forestryPack.newSawmill"><palletBuyingStation triggerNode="infoTrigger"/><weighingStation><display node="two" color="0.6 0 0 1" hiddenColor="0.1 0.1 0.1"/></weighingStation><i3dMappings/></placeable>"#,
        )?;
        let meta = Document::parse("<modDesc/>")?;
        assert!(super::super::validate_building(&shop, &meta).is_ok());
        let roles = prepare(&mut shop, &scene, &paths, false)?;
        assert_eq!(roles.values().copied().collect::<Vec<_>>(), ["PLAYER_TRIGGER"]);
        let text = shop.write();
        assert!(text.contains(r#"type="palletBuyingStation""#) && text.contains(r#"color="0.6 0 0" hiddenColor="0.1 0.1 0.1""#), "{text}");
        assert!(text.contains(r#"<i3dMapping id="infoTrigger" node="0>0"/>"#) && !text.contains(r#"id="two""#), "{text}");
        let meta = Document::parse(r#"<modDesc><placeableTypes><type name="mapCow" parent="cowHusbandry"><specialization name="incomePerHour"/><specialization name="windTurbine"/></type></placeableTypes></modDesc>"#)?;
        assert!(super::super::validate_building(&Document::parse(r#"<placeable type="mapCow"><husbandry/></placeable>"#)?, &meta).is_ok());
        Ok(())
    }

    #[test]
    fn roles_from_xml_disambiguate_masks() -> Result<()> {
        let mut scene = Document::parse(
            r#"<i3D><Scene><TransformGroup nodeId="1">
          <Shape nodeId="2" static="true" trigger="true" collisionMask="1073741824"/>
          <Shape nodeId="3" static="true" trigger="true" collisionMask="1073741824"/>
          <Shape nodeId="4" static="true" trigger="true" collisionMask="1090521088"/>
          <Shape nodeId="5" static="true" trigger="true" collisionMask="3145728"/>
          <Shape nodeId="6" static="true" trigger="true" collisionMask="3145728"/>
          <Shape nodeId="7" static="true" trigger="true" collisionMask="2097152"/>
        </TransformGroup></Scene></i3D>"#,
        )?;
        let mut x = Document::parse(
            r#"<placeable>
          <loadTrigger triggerNode="0>0"/><unloadTrigger exactFillRootNode="0>1"/>
          <woodTrigger triggerNode="0>2"/><lights><group triggerNode="0>3"/></lights>
          <workshop><sellingPoint playerTriggerNode="0>4" sellTriggerNode="0>5"/></workshop></placeable>"#,
        )?;
        let roles = prepare(&mut x, &scene, &Default::default(), false)?;
        collisions(&mut scene, &roles)?;
        let pairs = scene
            .iter_tag("Shape")
            .map(|n| {
                (
                    scene.get_raw(n, "collisionFilterGroup").unwrap(),
                    scene.get_raw(n, "collisionFilterMask").unwrap(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            pairs,
            [
                ("0x20000000", "0x40000000"),
                ("0x40000000", "0x20000000"),
                ("0x20000000", "0x800"),
                ("0x20000000", "0x100000"),
                ("0x20000000", "0x110000"),
                ("0x20000000", "0x10000")
            ]
        );
        Ok(())
    }

    const MARKED: &str = r#"<i3D><Scene><TransformGroup nodeId="1">
        <Shape nodeId="2" name="a" static="true" trigger="true" collisionMask="1090521088"/>
        <Shape nodeId="3" name="b" kinematic="true" trigger="true" collisionMask="16781567"/>
        <Shape nodeId="4" name="c" static="true" trigger="true" collisionMask="3149824"/>
        <Shape nodeId="5" name="car" static="true" collisionMask="28704"/>
        <Shape nodeId="6" name="collisionSale" static="true" collisionMask="256"/>
        <Shape nodeId="7" name="bags" compoundChild="true" collisionMask="2109442"/>
        <Shape nodeId="8" name="mount" kinematic="true" trigger="true" collisionMask="134217728"/>
        <Shape nodeId="9" name="odd" static="true" trigger="true" collisionMask="1052672"/>
        <Shape nodeId="10" name="baleTrigger" static="true" trigger="true" collisionMask="18874368"/>
    </TransformGroup></Scene></i3D>"#;

    #[test]
    fn shared_triggers_and_decoration_masks_follow_fs25_scenes() -> Result<()> {
        let mut scene = Document::parse(MARKED)?;
        let mut x = Document::parse(
            r#"<placeable type="sellingStation"><sellingStation>
            <unloadTrigger exactFillRootNode="0>0"><woodTrigger triggerNode="0>0"/></unloadTrigger>
            <unloadTrigger exactFillRootNode="0>1"><baleTrigger triggerNode="0>1"/></unloadTrigger></sellingStation>
            <objectStorage><objectTrigger node="0>2"/></objectStorage></placeable>"#,
        )?;
        let roles = prepare(&mut x, &scene, &Default::default(), false)?;
        collisions(&mut scene, &roles)?;
        let pairs = scene
            .iter_tag("Shape")
            .map(|n| {
                assert!(scene.get_raw(n, "collisionMask").is_none());
                (
                    scene.get_raw(n, "collisionFilterGroup").unwrap(),
                    scene.get_raw(n, "collisionFilterMask").unwrap(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            pairs,
            [
                ("0x60000000", "0x20000800"),
                ("0x60000000", "0x20040000"),
                ("0x20000000", "0x50000"),
                ("0x1034", "0xfffffbff"),
                ("0x2", "0x1"),
                ("0x1034", "0xfffffbff"),
                ("0x20000000", "0x20000"),
                ("0x20000000", "0x100000"),
                ("0x20000000", "0x50000"),
            ]
        );
        Ok(())
    }

    #[test]
    fn wood_and_container_triggers_move_to_the_station() -> Result<()> {
        let scene = Document::parse(MARKED)?;
        let mut x = Document::parse(
            r#"<placeable type="sellingStation"><sellingStation>
            <unloadTrigger exactFillRootNode="0>0" fillTypes="WOOD"><woodTrigger triggerNode="0>0"/></unloadTrigger>
            <unloadTrigger fillTypes="WOOD"><woodTrigger class="PalletUnloadTrigger" triggerNode="0>1"/></unloadTrigger>
            </sellingStation></placeable>"#,
        )?;
        prepare(&mut x, &scene, &Default::default(), false)?;
        let station = x.iter_tag("sellingStation").next().unwrap();
        let tags = x.children(station).map(|n| x.tag(n)).collect::<Vec<_>>();
        assert_eq!(tags.len(), 3, "{tags:?}");
        for tag in ["unloadTrigger", "woodTrigger", "palletTrigger"] {
            assert!(tags.contains(&tag), "{tags:?}");
        }
        assert_eq!(x.write().matches(r#"fillTypes="WOOD""#).count(), 3);
        assert!(!x.write().contains("PalletUnloadTrigger"));
        Ok(())
    }

    #[test]
    fn mixed_barn_fences_and_gates_do_not_stop_the_mod() -> Result<()> {
        let mut x = Document::parse(
            r#"<placeable type="sheepHusbandry"><husbandry><fences><fence filename="a.xml"><node node="0"/></fence><fence filename="b.xml"><node node="1"/></fence><gate node="0" filename="b.xml"/></fences></husbandry></placeable>"#,
        )?;
        let mut log = vec![];
        simplify_fences(&mut x, &mut log)?;
        assert_eq!(x.write().matches(r#"<fence filename="a.xml">"#).count(), 2);
        assert!(!x.write().contains("<gate"));
        assert_eq!(log.len(), 2);
        Ok(())
    }

    /// FS25 lets the player place the long part of a pasture fence.
    #[test]
    fn pasture_fences_are_customizable() -> Result<()> {
        let dir = crate::references::tests::temp_dir("pasture_fence");
        let fence = dir.join("placeables/brandless/fences/husbandries/cowFence");
        std::fs::create_dir_all(&fence)?;
        std::fs::write(fence.join("cowFence.xml"), "")?;
        let paths = PathConfig { data_dir: dir, ..Default::default() };
        let file = "$data/placeables/fences/cowFenceSingleton.xml";
        let mut x = Document::parse(&format!(
            r#"<placeable type="cowHusbandry"><husbandry><fences><fence filename="{file}"><node node="a"/><node node="b"/><node node="c"/></fence><fence filename="{file}"><node node="d"/><node node="e"/></fence><fence filename="{file}"><node node="f"/><node node="g"/><node node="h"/><node node="i"/></fence></fences></husbandry></placeable>"#
        ))?;
        let h = x.find(x.root(), "husbandry").unwrap();
        barn_fence(&mut x, h, &paths)?;
        let custom = x
            .iter_tag("section")
            .map(|n| (x.children(n).count(), x.get_raw(n, "customizable")))
            .collect::<Vec<_>>();
        // The game accepts one such section and only as the last one.
        assert_eq!(custom, [(3, None), (2, None), (4, Some("true"))]);
        let mut x = Document::parse(&format!(
            r#"<placeable type="cowHusbandry"><husbandry><fences><fence filename="{file}"><node node="a"/><node node="b"/><node node="c"/></fence><fence filename="{file}"><node node="d"/><node node="e"/></fence></fences></husbandry></placeable>"#
        ))?;
        let h = x.find(x.root(), "husbandry").unwrap();
        barn_fence(&mut x, h, &paths)?;
        let custom = x
            .iter_tag("section")
            .map(|n| (x.children(n).count(), x.get_raw(n, "customizable")))
            .collect::<Vec<_>>();
        assert_eq!(custom, [(2, None), (3, Some("true"))]);
        Ok(())
    }

    #[test]
    fn storage_greenhouse_and_composed_barn_types_are_supported() -> Result<()> {
        let meta = Document::parse(
            r#"<modDesc><placeableTypes>
            <type name="cowSolar" parent="cowHusbandry" filename="$dataS/scripts/placeables/Placeable.lua"><specialization name="solarPanels"/></type>
            <type name="pigManure" parent="baseHusbandry" filename="$dataS/scripts/vehicles/Vehicle.lua"><specialization name="husbandryStraw"/><specialization name="manureHeap"/></type>
            <type name="scripted" parent="baseHusbandry" filename="$dataS/scripts/placeables/Placeable.lua"><specialization name="myScript"/></type>
            </placeableTypes></modDesc>"#,
        )?;
        let ok = |s: &str| super::super::validate_building(&Document::parse(s).unwrap(), &meta).is_ok();
        assert!(ok(r#"<placeable type="greenhouse"><greenhouse/><productionPoint/></placeable>"#));
        assert!(ok(r#"<placeable type="objectStorage"><objectStorage/></placeable>"#));
        assert!(ok(r#"<placeable type="siloExtension"><siloExtension/></placeable>"#));
        assert!(ok(r#"<placeable type="sellingStation"><sellingStation/></placeable>"#));
        assert!(ok(r#"<placeable type="cowSolar"><husbandry/></placeable>"#));
        assert!(ok(r#"<placeable type="pigManure"><husbandry/><manureHeap/></placeable>"#));
        assert!(!ok(r#"<placeable type="scripted"><husbandry/></placeable>"#));
        assert!(!ok(r#"<placeable type="unknown"><husbandry/></placeable>"#));
        assert!(!ok(r#"<placeable type="greenhouse"><productionPoint/></placeable>"#));
        Ok(())
    }

    /// The modDesc says what a type is made of, however many steps it takes.
    #[test]
    fn types_of_the_mod_are_followed_to_the_game() -> Result<()> {
        let mut meta = Document::parse(
            r#"<modDesc><placeableTypes>
            <type name="meadowCows" parent="cowHusbandryPasture"><specialization name="solarPanels"/></type>
            <type name="bigMeadow" parent="meadowCows"><specialization name="husbandryStraw"/></type>
            <type name="horses" parent="horseHusbandry"/>
            <type name="scripted" parent="cowHusbandryPasture"><specialization name="myScript"/></type>
            <type name="onScripted" parent="scripted"/>
            <type name="a" parent="b"/><type name="b" parent="a"/>
            <type name="lost" parent="unknown"/>
            </placeableTypes></modDesc>"#,
        )?;
        for (kind, expected) in [
            ("meadowCows", true), ("bigMeadow", true), ("horses", true),
            ("scripted", false), ("onScripted", false), ("a", false), ("lost", false),
        ] {
            let xml = Document::parse(&format!(r#"<placeable type="{kind}"><husbandry/></placeable>"#))?;
            assert_eq!(super::super::validate_building(&xml, &meta).is_ok(), expected, "{kind}");
        }
        // Pastures of FS22 gave milk, those of FS25 do not.
        super::super::placeable_types(&mut meta, &mut vec![]);
        let milk = |name: &str| {
            let ty = meta.iter_tag("type").find(|&t| meta.get_raw(t, "name") == Some(name)).unwrap();
            meta.children(ty).filter(|&s| meta.get_raw(s, "name") == Some("husbandryMilk")).count()
        };
        assert_eq!([milk("meadowCows"), milk("bigMeadow"), milk("horses")], [1, 0, 0]);
        Ok(())
    }

    #[test]
    fn cow_barns_with_an_own_type_store_buffalo_milk() -> Result<()> {
        let scene = Document::parse(r#"<i3D><Scene><TransformGroup nodeId="1"/></Scene></i3D>"#)?;
        for (animal, expected) in [("COW", true), ("SHEEP", false)] {
            let mut xml = Document::parse(&format!(
                r#"<placeable type="mapBarn"><husbandry><storage fillTypes="MILK"><capacity fillType="MILK" capacity="50"/></storage>
                <loadingStation><loadTrigger fillTypes="MILK"/></loadingStation><animals type="{animal}"><navigation rootNode="0>"/></animals></husbandry></placeable>"#
            ))?;
            prepare(&mut xml, &scene, &PathConfig::default(), true)?;
            let text = xml.write();
            assert_eq!(text.matches(r#"fillTypes="MILK BUFFALOMILK""#).count(), if expected { 2 } else { 0 }, "{text}");
            assert_eq!(text.contains(r#"fillType="BUFFALOMILK" capacity="50""#), expected);
        }
        Ok(())
    }

    #[test]
    fn buffalo_capacity_and_unrelated_triggers_are_preserved() -> Result<()> {
        let mut xml = Document::parse(
            r#"<husbandry>
            <storage fillTypes="MILK BUFFALOMILK"><capacity fillType="MILK" capacity="50"/><capacity fillType="BUFFALOMILK" capacity="20"/></storage>
            <loadingStation fillTypes="MILK"><loadTrigger fillTypes="LIQUIDMANURE"/></loadingStation>
            <unloadingStation><unloadTrigger fillTypes="MILK STRAW"/></unloadingStation>
        </husbandry>"#,
        )?;
        let h = xml.root();
        buffalo_milk(&mut xml, h)?;
        let once = xml.write();
        buffalo_milk(&mut xml, h)?;
        assert_eq!(xml.write(), once);
        assert_eq!(xml.iter_tag("capacity").count(), 2);
        assert!(once.contains(r#"fillType="BUFFALOMILK" capacity="20""#));
        assert!(once.contains(r#"loadTrigger fillTypes="LIQUIDMANURE""#));
        assert!(once.contains(r#"loadingStation fillTypes="MILK BUFFALOMILK""#));
        assert!(once.contains(r#"unloadTrigger fillTypes="MILK STRAW BUFFALOMILK""#));
        Ok(())
    }

    #[test]
    fn barn_uses_existing_navigation_shape_and_food_nodes() -> Result<()> {
        let scene = Document::parse(
            r#"<i3D><Scene><TransformGroup nodeId="1">
            <Shape nodeId="2" name="navMesh"/><Shape nodeId="3"/><Shape nodeId="4"/>
        </TransformGroup></Scene></i3D>"#,
        )?;
        let mut x = Document::parse(
            r#"<placeable type="cowHusbandry"><husbandry>
        <animals maxNumAnimals="20"><navigation rootNode="root" filename="navigationMesh.i3d"/></animals>
        <food><feedingTrough exactFillRootNode="0>1"><baleTrigger triggerNode="0>2"/></feedingTrough></food>
        </husbandry><i3dMappings><i3dMapping id="root" node="0>"/></i3dMappings></placeable>"#,
        )?;
        let roles = prepare(&mut x, &scene, &Default::default(), false)?;
        assert_eq!(roles.len(), 2);
        let x = Document::parse(x.write())?;
        let food = x.iter_tag("food").next().unwrap();
        assert_eq!(
            x.children(food).map(|id| x.tag(id)).collect::<Vec<_>>(),
            ["unloadTrigger", "baleTrigger"]
        );
        assert_eq!(
            x.get_raw(x.iter_tag("navigation").next().unwrap(), "shape"),
            Some("navigationMeshShape")
        );
        assert!(!x.write().contains("navigationMesh.i3d"));
        assert_eq!(
            x.get_raw(x.iter_tag("i3dMapping").last().unwrap(), "node"),
            Some("0>0")
        );
        Ok(())
    }

    #[test]
    #[ignore = "Installierte FS22- und FS25-Basisspiele"]
    fn installed_buildings() -> Result<()> {
        let data = super::super::old_data(&PathConfig::default());
        for name in [
            "groha/variko",
            "lizard/workshop",
            "lizard/productionPoints/carpenterEU",
            "lizard/productionPoints/carpenterUS",
            "rudolfHormann/garageBigService",
            "rudolfHormann/garageBigStorageService",
            "rudolfHormann/cowBarnMedium",
            "rudolfHormann/cowBarnBig",
            "rudolfHormann/sheepBarnMedium",
            "rudolfHormann/sheepBarnBig",
            "rudolfHormann/pigBarnMedium",
            "rudolfHormann/pigBarnBig",
            "rudolfHormann/horseBarnMedium",
            "rudolfHormann/horseBarnBig",
            "rudolfHormann/chickenBarnBig",
        ] {
            let folder = data.join("placeables").join(name);
            let mut x = Document::parse(std::fs::read_to_string(
                folder
                    .join(folder.file_name().unwrap())
                    .with_extension("xml"),
            )?)?;
            let base = x.find(x.root(), "base").unwrap();
            let file = x.find(base, "filename").unwrap();
            let path = x
                .text(x.child_nodes(file)[0])
                .unwrap()
                .trim()
                .strip_prefix("$data/")
                .unwrap();
            let mut scene = Document::load(data.join(path))?;
            if name.contains("horseBarn") {
                let error = prepare(&mut x, &scene, &Default::default(), false).unwrap_err();
                assert!(error.to_string().contains("fence gate"));
                continue;
            }
            let roles = prepare(&mut x, &scene, &Default::default(), false)
                .map_err(|e| format!("{name}: {e}"))?;
            collisions(&mut scene, &roles).map_err(|e| format!("{name}: {e}"))?;
            assert!(!scene.write().contains("collisionMask="), "{name}");
            let output = Document::parse(x.write())?;
            assert!(!output.write().contains("markerIcons.xml"));
            assert!(output.iter_tag("feedingTrough").next().is_none());
            if let Some(nav) = output.iter_tag("navigation").next() {
                let map = MapDocument::from_document(scene, None, Default::default());
                assert_eq!(
                    map.tag(resolve(
                        &output,
                        &map,
                        output.get_raw(nav, "shape").unwrap()
                    )?),
                    "Shape"
                );
            };
        }
        Ok(())
    }

    #[test]
    fn pastures_of_the_base_game_are_supported() {
        let meta = Document::parse("<modDesc/>").unwrap();
        for animal in ["cow", "pig", "horse", "chicken"] {
            let xml = Document::parse(&format!(
                r#"<placeable type="{animal}HusbandryPasture"><base><filename>a.i3d</filename></base><husbandry/></placeable>"#
            ))
            .unwrap();
            assert!(super::super::validate_building(&xml, &meta).is_ok(), "{animal}");
        }
    }

    #[test]
    fn fences_without_posts_are_dropped() {
        let mut xml = Document::parse(
            r#"<placeable><husbandry><fences><fence filename="a/fencesFarmLevel03Singleton.xml"><!-- <node node="1"/> --></fence></fences></husbandry></placeable>"#,
        )
        .unwrap();
        simplify_fences(&mut xml, &mut vec![]).unwrap();
        assert!(!xml.write().contains("fence"), "{}", xml.write());
    }
}
