//! FS22 → FS25 für Mods und Packs. Erst prüfen, dann eine neue Kopie anlegen.
mod batch;
mod placeable;
mod vehicle;
mod vehicle_xml;
mod verified;
use super::{fs, Path, PathBuf, Result};
pub(crate) use batch::{unattended, Dialog};
use i3dxml::Document;
use scene::{collision::CollisionFlags, PathConfig};
use std::io::Write;

fn suggested_name(stem: &str) -> String {
    let name = stem
        .get(..5)
        .filter(|s| s.eq_ignore_ascii_case("FS22_"))
        .map_or(stem, |_| &stem[5..]);
    format!("FS25_{name}")
}

#[cfg(test)]
fn old_data(paths: &PathConfig) -> PathBuf {
    crate::config::detect_fs22(paths.data_dir.parent().unwrap()).join("data")
}

fn local(root: &Path, name: &str) -> Result<PathBuf> {
    let path = root.join(name);
    if name.contains(':')
        || Path::new(name).is_absolute()
        || !path.is_file()
        || !path.canonicalize()?.starts_with(root.canonicalize()?)
    {
        return Err(t!("File is missing or outside the mod: {name}").into());
    }
    Ok(path.canonicalize()?)
}

/// Built-in FS25 specializations that mods combine into their own building types.
const SPECIALIZATIONS: &[&str] = &[
    "farmhouse", "greenhouse", "husbandry", "husbandryAnimals", "husbandryFence", "husbandryFood",
    "husbandryLiquidManure", "husbandryMeadow", "husbandryMilk", "husbandryPallets", "husbandryStraw",
    "husbandryWater", "incomePerHour", "infoTrigger", "manureHeap", "objectStorage", "productionPoint",
    "sellingStation", "silo", "solarPanels", "wardrobe", "windTurbine", "workshop",
];

/// Types of the game that own types of a barn or a plain building can build on.
const BASES: &[&str] = &[
    "simplePlaceable", "baseHusbandry", "cowHusbandry", "cowHusbandryPasture", "pigHusbandry", "pigHusbandryPasture",
    "horseHusbandry", "horseHusbandryPasture", "sheepHusbandry", "chickenHusbandry", "chickenHusbandryPasture",
];

/// A mod type that only combines built-in specializations of a barn or a plain building, directly or through other
/// types of the mod.
fn composed_husbandry(meta: &Document, kind: &str) -> bool {
    let Some(types) = meta.find(meta.root(), "placeableTypes") else { return false };
    let mut seen = Vec::new();
    let mut current = kind;
    loop {
        // The first step has to be a type of the mod.
        let Some(ty) = meta.children(types).find(|&t| meta.get_raw(t, "name") == Some(current)) else {
            return !seen.is_empty() && BASES.contains(&current);
        };
        let plain = meta.get_raw(ty, "className").is_none_or(|c| c == "Placeable")
            && meta.children(ty).all(|s| {
                meta.tag(s) == "specialization" && meta.get_raw(s, "name").is_some_and(|n| SPECIALIZATIONS.contains(&n))
            });
        if !plain || seen.contains(&ty) {
            return false;
        }
        seen.push(ty);
        match meta.get_raw(ty, "parent") {
            Some(parent) => current = parent,
            None => return false,
        }
    }
}

/// Adapts the building types of the modDesc to the FS25 type names.
fn placeable_types(meta: &mut Document, log: &mut Vec<String>) {
    for ty in meta.iter_tag("type").collect::<Vec<_>>() {
        if !meta.parent(ty).is_some_and(|p| meta.tag(p) == "placeableTypes") {
            continue;
        }
        let name = meta.get_raw(ty, "name").unwrap_or("?").to_owned();
        if meta.get_raw(ty, "parent") == Some("cowHusbandry") {
            meta.set(ty, "parent", "cowHusbandryBarnMilk");
            log.push(t!("Building type {name} · cowHusbandry → cowHusbandryBarnMilk"));
        }
        let milk = |n| meta.get_raw(n, "name") == Some("husbandryMilk");
        if meta.get_raw(ty, "parent") == Some("cowHusbandryPasture") && !meta.children(ty).any(milk) {
            let milk = meta.create_element_with("specialization", &[("name", "husbandryMilk")]);
            if meta.append_child(ty, milk).is_ok() {
                log.push(t!("Building type {name} · milk added, pastures of FS25 give none"));
            }
        }
        if meta.get_raw(ty, "filename") == Some("$dataS/scripts/vehicles/Vehicle.lua") {
            meta.set(ty, "filename", "$dataS/scripts/placeables/Placeable.lua");
        }
    }
}

fn validate_building(xml: &Document, meta: &Document) -> Result<()> {
    let r = xml.root();
    let kind = xml.get_raw(r, "type").unwrap_or("");
    let inherited = xml.find(r, "parentFile").is_some();
    // Custom placeables compose built-in specializations in modDesc.
    let custom = meta.find(meta.root(), "placeableTypes").and_then(|types| {
        meta.children(types).find(|&n| {
            meta.get_raw(n, "name") == Some(kind)
                && meta.get_raw(n, "className") == Some("Placeable")
                && meta.get_raw(n, "parent") == Some("simplePlaceable")
        })
    });
    let has = |name: &str| {
        xml.find(r, name).is_some()
            && custom.is_some_and(|ty| {
                meta.children(ty).any(|n| {
                    meta.tag(n) == "specialization" && meta.get_raw(n, "name") == Some(name)
                })
            })
    };
    let production = xml
        .find(r, "productionPoint")
        .is_some_and(|p| xml.find(p, "productions").is_some() && xml.find(p, "storage").is_some());
    let silo_house = xml.find(r, "silo").is_some()
        && xml.find(r, "farmhouse").is_some()
        && meta.find(meta.root(), "placeableTypes").is_some_and(|types| {
            meta.children(types).any(|ty| {
                meta.get_raw(ty, "name") == Some(kind)
                    && meta.get_raw(ty, "parent") == Some("silo")
                    && meta.get_raw(ty, "filename") == Some("$dataS/scripts/placeables/Placeable.lua")
                    && meta.children(ty).any(|s| meta.tag(s) == "specialization"
                        && meta.get_raw(s, "name") == Some("farmhouse"))
            })
        });
    let composed = xml.find(r, "husbandry").is_some() && composed_husbandry(meta, kind);
    let supported = match kind {
        "objectStorage" | "siloExtension" | "sellingStation" | "weighingStation" => xml.find(r, kind).is_some(),
        "greenhouse" => xml.find(r, kind).is_some() && xml.find(r, "productionPoint").is_some(),
        "silo" | "bunkerSilo" | "farmhouse" | "manureHeap" | "buyingStation" => {
            inherited || xml.find(r, kind).is_some()
        }
        "simplePlaceable" | "workshop" | "garageWorkshop" | "garageSolarPanels" => true,
        "productionPoint" if production => true,
        "productionPoint" => xml.iter_tag("woodTrigger").next().is_some(),
        "cowHusbandry" | "pigHusbandry" | "horseHusbandry" | "sheepHusbandry"
        | "chickenHusbandry" | "cowHusbandryPasture" | "pigHusbandryPasture" | "horseHusbandryPasture"
        | "chickenHusbandryPasture" => xml.find(r, "husbandry").is_some(),
        // The building came with a DLC of FS22 and is part of FS25.
        _ if kind.starts_with("pdlc_") && xml.find(r, "palletBuyingStation").is_some() => true,
        _ => silo_house || composed || (production && has("productionPoint")) || (has("silo") && has("husbandry")),
    };
    if xml.tag(r) != "placeable"
        || !supported
        || (kind != "silo" && !silo_house && !composed && !has("silo") && xml.find(r, "silo").is_some())
        || xml.find(r, "storages").is_some()
        || (inherited
            && !matches!(
                kind,
                "silo" | "bunkerSilo" | "farmhouse" | "manureHeap" | "buyingStation"
            ))
    {
        return Err(t!("Building type or XML structure is not supported yet.").into());
    }
    Ok(())
}

/// Replaces the FS22 collision mask of a node by an FS25 filter preset.
fn set_filter(xml: &mut Document, node: i3dxml::NodeId, flags: &CollisionFlags, preset: &str) -> Result<()> {
    let p = flags
        .presets
        .iter()
        .find(|p| p.name == preset)
        .ok_or(t!("Collision preset missing"))?;
    xml.remove_attr(node, "collisionMask");
    xml.set(node, "collisionFilterGroup", &format!("{:#x}", p.group));
    xml.set(node, "collisionFilterMask", &format!("{:#x}", p.mask));
    Ok(())
}

/// Group and mask of combinations without a GE preset. Values of the same nodes in FS25 scenes.
fn combined_filter(role: &str) -> Option<(&'static str, &'static str)> {
    Some(match role {
        // Fill node and trigger in one shape, like baleTriggerBunker.
        "WOOD_FILL_TRIGGER" => ("0x60000000", "0x20000800"),
        "BALE_FILL_TRIGGER" => ("0x60000000", "0x20040000"),
        "OBJECT_TRIGGER" => ("0x20000000", "0x50000"),
        "MOUNT_TRIGGER" => ("0x20000000", "0x20000"),
        // Only a target for the cursor when selling, never solid.
        "SELECTION_COL" => ("0x2", "0x1"),
        _ => return None,
    })
}

/// Trigger role of an FS22 mask by its object bits.
fn trigger_role(mask: u32) -> Option<&'static str> {
    let bit = |n: u32| mask & (1 << n) != 0;
    Some(match () {
        _ if bit(30) => "FILL_TRIGGER",
        _ if bit(27) => "MOUNT_TRIGGER",
        _ if bit(20) && bit(21) => "PLAYER_VEHICLE_TRIGGER",
        _ if bit(20) => "PLAYER_TRIGGER",
        _ if bit(21) && bit(24) => "OBJECT_TRIGGER",
        _ if bit(21) => "VEHICLE_TRIGGER",
        _ if bit(24) => "DYN_OBJECT_TRIGGER",
        _ => return None,
    })
}

fn collisions(xml: &mut Document, roles: &placeable::Roles) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    let flags = CollisionFlags::builtin();
    let scene = xml.find(xml.root(), "Scene").ok_or(t!("Scene missing"))?;
    for id in xml.descendants(scene).collect::<Vec<_>>() {
        if let Some(value) = xml
            .get_raw(id, "buildNavMeshMask")
            .and_then(|v| v.parse::<u32>().ok())
        {
            xml.set(id, "buildNavMeshMask", &format!("{value:#x}"));
        }
        let yes = |key| matches!(xml.get_raw(id, key), Some("true" | "1"));
        let legacy = xml.get_raw(id, "collisionMask");
        let filtered = xml.get_raw(id, "collisionFilterGroup").is_some()
            || xml.get_raw(id, "collisionFilterMask").is_some();
        let role = roles.get(&id).copied();
        if role.is_none() && legacy.is_none() && filtered {
            if !(yes("static") || yes("kinematic"))
                || yes("trigger")
                || !["collisionFilterGroup", "collisionFilterMask"]
                    .iter()
                    .all(|k| {
                        matches!(xml.get_raw(id, k), None | Some("255"))
                            || xml
                                .get_raw(id, k)
                                .is_some_and(|s| s.eq_ignore_ascii_case("0xff"))
                    })
            {
                continue;
            }
        } else if role.is_none()
            && legacy.is_none()
            && !yes("static")
            && !yes("kinematic")
            && !yes("dynamic")
            && !yes("trigger")
        {
            continue;
        }
        let raw = legacy.unwrap_or("255");
        let mask: u32 = match raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
            Some(hex) => u32::from_str_radix(hex, 16)?,
            None => raw.parse()?,
        };
        let preset = if let Some(role) = role {
            if role == "BUNKER_WALL" {
                // All three FS25 bunker sizes allow adjacent walls during placement.
                xml.remove_attr(id, "collisionMask");
                xml.remove_attr(id, "trigger");
                xml.set(id, "collisionFilterGroup", "0x1024");
                xml.set(id, "collisionFilterMask", "0xfffffbff");
                continue;
            }
            if let Some((group, mask)) = combined_filter(role) {
                xml.remove_attr(id, "collisionMask");
                xml.set(id, "trigger", "true");
                xml.set(id, "collisionFilterGroup", group);
                xml.set(id, "collisionFilterMask", mask);
                continue;
            }
            if role != "EXACT_FILL_ROOT_NODE" {
                if !yes("static") && !yes("kinematic") && !yes("dynamic") {
                    xml.set(id, "static", "true");
                }
                xml.set(id, "trigger", "true");
            }
            role
        } else {
            match (yes("trigger"), mask) {
                (false, 255) if yes("dynamic") => "DYNAMIC_OBJECT",
                // All eight solid layers, with any additional blocking flag.
                (false, mask)
                    if (mask == 8194 || mask & 0xff == 0xff)
                        && (yes("static") || yes("kinematic")) =>
                {
                    "PLACEABLE_BUILDING"
                }
                (false, 524288) => "TIP_BLOCKING_COL",
                (false, 131072) => "ANIMAL_POSITIONING_COL",
                (true, 1048576) => "PLAYER_TRIGGER",
                (true, 2097152) => "VEHICLE_TRIGGER",
                (true, 3145728 | 15736832) => "PLAYER_VEHICLE_TRIGGER",
                (true, 16779264) => "WOOD_TRIGGER",
                (true, 16777216) => "DYN_OBJECT_TRIGGER",
                (false, 1073741824) => "EXACT_FILL_ROOT_NODE",
                (true, 1073741824 | 1075838976) => "FILL_TRIGGER",
                (false, 256) => "SELECTION_COL",
                (trigger, _) => {
                    let name = xml.get_raw(id, "name").unwrap_or("?");
                    let guess = if trigger {
                        trigger_role(mask).ok_or_else(|| {
                            t!("Unknown FS22 collision on {name} (mask {raw})")
                        })?
                    } else if yes("dynamic") {
                        "DYNAMIC_OBJECT"
                    } else {
                        "PLACEABLE_BUILDING"
                    };
                    notes.push(t!("Check – collision {name} (mask {raw}) converted as {guess}"));
                    guess
                }
            }
        };
        if let Some((group, mask)) = combined_filter(preset) {
            xml.remove_attr(id, "collisionMask");
            xml.set(id, "collisionFilterGroup", group);
            xml.set(id, "collisionFilterMask", mask);
        } else {
            set_filter(xml, id, &flags, preset)?;
        }
    }
    notes.sort();
    notes.dedup();
    Ok(notes)
}

fn texture(path: &Path) -> Option<PathBuf> {
    [path.to_owned(), path.with_extension("dds")]
        .into_iter()
        .find(|p| p.is_file())
}

#[derive(Default)]
struct Resources {
    textures: Vec<(PathBuf, PathBuf)>,
    replaced_shaders: Vec<PathBuf>,
    notes: Vec<String>,
}

/// Relative path with `/` that stays below its folder: no drive, no `..`, not absolute.
fn is_plain_path(rel: &str) -> bool {
    !rel.contains([':', '\\'])
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// Whether both games have this texture, but FS25 arranges it differently. All
/// changed crop textures have a new atlas, others show it by their proportions.
fn new_layout(rel: &str, new: &Path, old: &Path) -> bool {
    let (Ok(a), Ok(b)) = (fs::read(old), fs::read(new)) else {
        return false;
    };
    let size = |b: &[u8]| {
        let int = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as u64);
        (b.get(..4)? == b"DDS ").then_some(())?;
        Some((int(16)?, int(12)?))
    };
    a != b
        && (rel.starts_with("foliage/")
            || matches!((size(&a), size(&b)), (Some((w, h)), Some((x, y))) if w * y != x * h))
}

fn data_file(
    rel: &str,
    data: &Path,
    old: &Path,
    is_texture: bool,
) -> Result<Option<(PathBuf, PathBuf)>> {
    if !is_plain_path(rel) {
        return Err(t!("Invalid $data path").into());
    }
    let target = data.join(rel);
    let current = if is_texture { texture(&target) } else { Some(target).filter(|p| p.is_file()) };
    let changed = |new: &Path| is_texture && texture(&old.join(rel)).is_some_and(|p| new_layout(rel, new, &p));
    if current.is_some_and(|p| !changed(&p)) {
        return Ok(None);
    }
    if !is_texture {
        return Err(t!("$data/{rel} is missing in FS25").into());
    }
    let src = texture(&old.join(rel))
        .ok_or_else(|| t!("Texture $data/{rel} is also missing in {}", old.display()))?;
    if !src.canonicalize()?.starts_with(old.canonicalize()?) {
        return Err(t!("Invalid texture source").into());
    }
    let extra = Path::new("extraTextures").join(src.strip_prefix(old)?);
    Ok(Some((src, extra)))
}

fn resources(
    xml: &mut Document,
    base: &Path,
    root: &Path,
    data: &Path,
    old: &Path,
) -> Result<Resources> {
    resources_with(xml, base, root, data, old, &|_| false)
}

/// `written` knows the files that only the converted mod has.
fn resources_with(
    xml: &mut Document,
    base: &Path,
    root: &Path,
    data: &Path,
    old: &Path,
    written: &dyn Fn(&Path) -> bool,
) -> Result<Resources> {
    let shaders = xml
        .iter_tag("Material")
        .filter_map(|m| xml.get_raw(m, "customShaderId").map(str::to_owned))
        .collect::<Vec<_>>();
    let mut plan = Resources::default();
    // Some exporters separate the material list with commas.
    for n in xml.iter_tag("Shape").collect::<Vec<_>>() {
        if let Some(ids) = xml.get_raw(n, "materialIds").filter(|v| v.contains(',')) {
            let ids = ids.replace(',', " ");
            xml.set(n, "materialIds", &ids);
        }
    }
    for id in xml.iter_tag("File").collect::<Vec<_>>() {
        let mut name = xml
            .get(id, "filename")
            .ok_or(t!("File path missing"))?
            .replace('\\', "/");
        // FS22 only warned about typos like ".ddds".
        if let Some(rel) = name.strip_prefix("$data/").filter(|r| r.to_ascii_lowercase().ends_with(".ddds")) {
            let fixed = Path::new(rel).with_extension("dds");
            if is_plain_path(rel) && [data, old].iter().any(|d| !d.join(rel).is_file() && d.join(&fixed).is_file()) {
                name = format!("$data/{}", fixed.to_string_lossy().replace('\\', "/"));
                xml.set(id, "filename", &name);
            }
        }
        let path = Path::new(&name);
        let file = path.file_name().ok_or(t!("File name missing"))?;
        if shaders
            .iter()
            .any(|s| Some(s.as_str()) == xml.get_raw(id, "fileId"))
            || name.to_ascii_lowercase().ends_with("shader.xml")
        {
            let shader = Path::new("shaders").join(file);
            if local(data, shader.to_str().ok_or(t!("Invalid shader name"))?).is_err() {
                // A mod shader without an FS25 counterpart stays, one that only
                // FS22 shipped is dropped together with its parameters.
                let own = !name.starts_with('$')
                    && base
                        .join(path)
                        .canonicalize()
                        .is_ok_and(|p| p.is_file() && p.starts_with(root));
                // Such code only compiles against the FS22 shader functions.
                let outdated = own
                    && fs::read_to_string(base.join(path)).is_ok_and(|code| {
                        code.contains("tex2D(") || code.contains("getDefaultTexCoords(In, object)")
                    });
                if own && !outdated {
                    plan.notes.push(t!("Check – custom FS22 shader {name} kept unchanged"
                    ));
                    continue;
                }
                plan.notes.push(t!("Check – shader {name} {}, materials converted without shader",
                    if outdated { t!("does not work in FS25") } else { t!("is missing in FS25") }
                ));
                let shader_id = xml.get_raw(id, "fileId").map(str::to_owned);
                for m in xml.iter_tag("Material").collect::<Vec<_>>() {
                    if xml.get_raw(m, "customShaderId") != shader_id.as_deref() {
                        continue;
                    }
                    xml.remove_attr(m, "customShaderId");
                    xml.remove_attr(m, "customShaderVariation");
                    for n in xml.children(m).collect::<Vec<_>>() {
                        if matches!(xml.tag(n), "CustomParameter" | "Custommap") {
                            xml.remove(n)?;
                        }
                    }
                }
                xml.remove(id)?;
                continue;
            }
            if !name.starts_with("$data/") && path.is_relative() {
                if let Ok(source) = base.join(path).canonicalize() {
                    if source.starts_with(root)
                        && source
                            .extension()
                            .is_some_and(|s| s.eq_ignore_ascii_case("xml"))
                    {
                        plan.replaced_shaders.push(source);
                    }
                }
            }
            xml.set(
                id,
                "filename",
                &format!("$data/shaders/{}", file.to_string_lossy()),
            );
            continue;
        }
        let is_texture = matches!(
            path.extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase()
                .as_str(),
            "png" | "dds" | "jpg" | "tga"
        );
        let Some(rel) = name.strip_prefix("$data/") else {
            let src = base.join(path);
            if base.strip_prefix(root).is_ok_and(|dir| written(&dir.join(path))) {
                continue;
            }
            let found = if is_texture {
                texture(&src)
            } else if !src.exists()
                && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("d"))
                && xml.get_raw(id, "fileId").is_some_and(|file_id| {
                    xml.iter().any(|n| matches!(xml.tag(n), "Normalmap" | "Glossmap" | "Texture" | "Custommap")
                        && xml.get_raw(n, "fileId") == Some(file_id))
                })
                && src.with_extension("dds").is_file()
            {
                let dds = path.with_extension("dds");
                xml.set(id, "filename", &dds.to_string_lossy().replace('\\', "/"));
                Some(base.join(dds))
            } else if !src.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
            {
                let ogg = path.with_extension("ogg");
                xml.set(id, "filename", &ogg.to_string_lossy().replace('\\', "/"));
                Some(base.join(ogg))
            } else {
                Some(src)
            };
            if !found
                .is_some_and(|p| p.is_file() && p.canonicalize().is_ok_and(|p| p.starts_with(root)))
            {
                if !is_texture {
                    return Err(t!("Local file is missing or external: {name}").into());
                }
                // The original mod already lacks this texture.
                plan.notes.push(t!("Error – texture {name} is already missing in the original"));
            }
            continue;
        };
        // Some LS25 shared lights combine multiple lens colors in one I3D.
        if rel.starts_with("shared/assets/lights/")
            && rel.ends_with(".i3d")
            && !data.join(rel).is_file()
        {
            let config = Path::new(rel).with_extension("xml");
            if let Ok(file) = local(data, config.to_str().ok_or(t!("Invalid light path"))?) {
                let light = Document::load(&file)?;
                if let Some(target) = light
                    .find(light.root(), "filename")
                    .and_then(|n| light.child_nodes(n).iter().find_map(|&id| light.text(id)))
                    .map(str::trim)
                    .and_then(|v| v.strip_prefix("$data/"))
                {
                    local(data, target)?;
                    xml.set(id, "filename", &format!("$data/{target}"));
                    continue;
                }
            }
        }
        // The game's own FS22 scenes contain a few references to models that
        // neither game ships. Nothing was visible there before either.
        // A lamp that only FS22 has goes missing alone instead of stopping the mod.
        let lamp = rel.starts_with("shared/assets/lights/");
        if rel.ends_with(".i3d")
            && !data.join(rel).is_file()
            && (lamp || !old.join(rel).is_file())
        {
            plan.notes.push(if old.join(rel).is_file() {
                t!("Check – light {name} is missing in FS25 without replacement, reference removed")
            } else {
                t!("Reference to {name} removed, already missing in FS22")
            });
            let file_id = xml.get_raw(id, "fileId").map(str::to_owned);
            for n in xml.iter().collect::<Vec<_>>() {
                if xml.get_raw(n, "referenceId").is_some()
                    && xml.get_raw(n, "referenceId") == file_id.as_deref()
                {
                    xml.remove_attr(n, "referenceId");
                }
            }
            xml.remove(id)?;
            continue;
        }
        if is_texture
            && is_plain_path(rel)
            && old.is_dir()
            && [data, old].iter().all(|d| texture(&d.join(rel)).is_none())
        {
            plan.notes.push(t!("Error – texture {name} is missing in both games"));
            continue;
        }
        let is_sound = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ogg") || e.eq_ignore_ascii_case("wav"));
        if is_sound && is_plain_path(rel) && !data.join(rel).is_file() {
            // A missing sound must not stop the conversion of a whole map.
            let Ok(src) = local(old, rel) else {
                plan.notes.push(t!("Error – sound {name} is missing in both games"));
                continue;
            };
            let extra = Path::new("extraSounds").join(rel);
            let prefix = "../".repeat(base.strip_prefix(root)?.components().count());
            xml.set(id, "filename", &format!("{prefix}{}", extra.to_string_lossy().replace('\\', "/")));
            plan.textures.push((src, extra));
            continue;
        }
        let Some((src, extra)) = data_file(rel, data, old, is_texture)? else {
            continue;
        };
        if !plan.textures.iter().any(|(s, _)| s == &src) {
            plan.textures.push((src, extra.clone()));
        }
        let prefix = "../".repeat(base.strip_prefix(root)?.components().count());
        xml.set(
            id,
            "filename",
            &format!("{prefix}{}", extra.to_string_lossy().replace('\\', "/")),
        );
    }
    Ok(plan)
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect(&entry.path(), out)?
        } else if kind.is_file() {
            out.push(entry.path())
        } else {
            return Err(t!("Links inside the mod are not supported").into());
        }
    }
    Ok(())
}

/// Only preserve an external reference if its scene and navigation data are
/// actually available to FS25. Never follow paths outside the mod or game data.
fn external_navigation(xml: &Document, root: &Path, paths: &PathConfig) -> Result<Option<PathBuf>> {
    let Some(name) = xml
        .find(xml.root(), "husbandry")
        .and_then(|h| xml.find(h, "animals"))
        .and_then(|a| xml.find(a, "navigation"))
        .and_then(|n| xml.get(n, "filename"))
    else {
        return Ok(None);
    };
    let (base, relative) = match name.strip_prefix("$data/") {
        Some(path) => (paths.data_dir.as_path(), path),
        None => (root, name.as_ref()),
    };
    // FS22 base-game references may have disappeared in FS25. In that case
    // the existing shape-based conversion can still provide navigation.
    if !base.join(relative).exists() {
        return Ok(None);
    }
    let file = local(base, relative)?;
    let nav = Document::load(&file)?;
    let scene = nav
        .find(nav.root(), "Scene")
        .ok_or(t!("External navmesh I3D without scene"))?;
    let node = nav
        .descendants(scene)
        .find(|&n| nav.tag(n) == "NavigationMesh")
        .ok_or(t!("External navmesh I3D without NavigationMesh"))?;
    let id = nav
        .get_raw(node, "shapeId")
        .ok_or(t!("Navmesh without shapeId"))?
        .parse::<u32>()?;
    let shapes = nav
        .find(nav.root(), "Shapes")
        .and_then(|n| nav.get(n, "externalShapesFile"))
        .ok_or(t!("External navmesh I3D without shapes file"))?;
    let rel = file
        .parent()
        .unwrap()
        .strip_prefix(base.canonicalize()?)?
        .join(shapes.as_ref());
    let binary = local(base, rel.to_str().ok_or(t!("Invalid navmesh path"))?)?;
    if !matches!(
        shapes::ShapesFile::load(binary)?.get(id),
        Some(shapes::Entity::NavMesh(_))
    ) {
        return Err(t!("No navmesh for shapeId {id} in {name}").into());
    }
    Ok(Some(file))
}

#[cfg(test)]
fn convert(desc: &Path, dest: &Path, paths: &PathConfig, old: &Path) -> Result<PathBuf> {
    let plan = batch::Plan::scan(desc)?;
    let scene = plan.first()?;
    plan.write(dest, paths, old, false)?;
    Ok(dest.join(scene))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::references::tests::temp_dir;

    #[test]
    fn door_controls_override_combined_mask() -> Result<()> {
        let dir = temp_dir("fs22_door");
        let root = dir.join("FS22_Door");
        fs::create_dir(&root)?;
        let desc = root.join("modDesc.xml");
        fs::write(
            &desc,
            r#"<modDesc descVersion="79"><storeItems><storeItem xmlFilename="shed.xml"/></storeItems></modDesc>"#,
        )?;
        fs::write(
            root.join("shed.xml"),
            r#"<placeable type="simplePlaceable"><base><filename>shed.i3d</filename></base>
            <animatedObjects><animatedObject><controls triggerNode="door"/></animatedObject></animatedObjects>
            <i3dMappings><i3dMapping id="door" node="0>0"/></i3dMappings></placeable>"#,
        )?;
        fs::write(
            root.join("shed.i3d"),
            r#"<i3D><Scene><TransformGroup nodeId="1"><Shape nodeId="2" static="true" trigger="true" collisionMask="3145728"/></TransformGroup></Scene></i3D>"#,
        )?;
        let output = convert(
            &desc,
            &dir.join("FS25_Door"),
            &PathConfig::default(),
            &dir.join("old/data"),
        )?;
        assert!(fs::read_to_string(output)?.contains(r#"collisionFilterMask="0x100000""#));
        Ok(())
    }

    #[test]
    fn converts_copy_and_rejects_other_types() -> Result<()> {
        let dir = temp_dir("fs22_copy");
        let root = dir.join("FS22_Hall");
        let data = dir.join("FS25/data");
        let old = dir.join("FS22/data");
        let dest = dir.join("FS25_Hall");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&old)?;
        fs::create_dir_all(data.join("shaders"))?;
        fs::write(data.join("shaders/buildingShader.xml"), "25")?;
        fs::write(old.join("logo.dds"), "22")?;
        fs::write(root.join("buildingShader.xml"), "22")?;
        let desc = root.join("modDesc.xml");
        fs::write(
            &desc,
            r#"<modDesc descVersion="89"><storeItems><storeItem xmlFilename="shed.xml"/></storeItems></modDesc>"#,
        )?;
        fs::write(
            root.join("shed.i3d"),
            r#"<i3D><Files><File filename="$data/logo.png"/><File filename="buildingShader.xml"/></Files><Scene><Shape static="true"/></Scene></i3D>"#,
        )?;
        let paths = PathConfig::with_data_dir(data);
        for kind in ["silo", "animalHusbandry", "simplePlaceable"] {
            fs::write(
                root.join("shed.xml"),
                format!(
                    r#"<placeable type="{kind}"><base><filename>shed.i3d</filename></base></placeable>"#
                ),
            )?;
            if kind != "simplePlaceable" {
                assert!(convert(&desc, &dest, &paths, &old).is_err());
                assert!(!dest.exists());
            }
        }
        let scene = convert(&desc, &dest, &paths, &old)?;
        assert!(fs::read_to_string(scene)?.contains("extraTextures/logo.dds"));
        assert_eq!(fs::read(dest.join("extraTextures/logo.dds"))?, b"22");
        assert!(!dest.join("buildingShader.xml").exists());
        assert!(root.join("buildingShader.xml").exists());
        Ok(())
    }

    #[test]
    fn separates_building_tip_and_trigger() {
        let mut xml = Document::parse(
            r#"<i3D><Scene>
            <Shape static="true"/><Shape static="true" collisionMask="0xff"/>
            <Shape static="true" collisionMask="8194"/>
            <Shape static="true" collisionMask="524288"/>
            <Shape static="true" trigger="true" collisionMask="3145728"/>
            <Shape static="true" collisionFilterGroup="0xff" collisionFilterMask="0xff"/>
            <Shape/>
        </Scene></i3D>"#,
        )
        .unwrap();
        collisions(&mut xml, &Default::default()).unwrap();
        let pairs = xml
            .iter_tag("Shape")
            .map(|n| {
                (
                    xml.get_raw(n, "collisionFilterGroup"),
                    xml.get_raw(n, "collisionFilterMask"),
                )
            })
            .collect::<Vec<_>>();
        let wall = (Some("0x1034"), Some("0xfffffbff"));
        assert_eq!(
            pairs,
            [
                wall,
                wall,
                wall,
                (Some("0x8"), Some("0x1")),
                (Some("0x20000000"), Some("0x110000")),
                wall,
                (None, None)
            ]
        );
        assert!(!xml.write().contains("collisionMask="));
    }

    #[test]
    fn uses_new_shader_and_recovers_only_missing_textures() {
        let dir = temp_dir("fs22_resources").canonicalize().unwrap();
        let old = dir.join("old");
        let data = dir.join("data");
        let base = dir.join("models");
        fs::create_dir_all(data.join("shaders")).unwrap();
        fs::create_dir_all(&old).unwrap();
        fs::write(data.join("shaders/buildingShader.xml"), "25").unwrap();
        fs::write(data.join("snow.dds"), "25").unwrap();
        fs::write(old.join("logo.dds"), "22").unwrap();
        let mut xml = Document::parse(
            r#"<i3D><Files>
            <File filename="old/buildingShader.xml" fileId="1"/>
            <File filename="$data/snow.png"/>
            <File filename="$data/logo.png"/>
        </Files><Materials><Material customShaderId="1"/></Materials></i3D>"#,
        )
        .unwrap();
        let copies = resources(&mut xml, &base, &dir, &data, &old).unwrap();
        assert_eq!(
            copies.textures,
            vec![(
                old.join("logo.dds"),
                PathBuf::from("extraTextures/logo.dds")
            )]
        );
        assert!(xml.write().contains("../extraTextures/logo.dds"));
        assert!(xml.write().contains("$data/shaders/buildingShader.xml"));
        // Without the shader in FS25 the material stays, but without its parameters.
        let mut xml = Document::parse(
            r#"<i3D><Files><File fileId="1" filename="$data/shaders/buildingShader.xml"/></Files><Materials><Material materialId="1" customShaderId="1"><CustomParameter name="x" value="1"/></Material></Materials></i3D>"#,
        )
        .unwrap();
        let copies = resources(&mut xml, &base, &dir, &old, &old).unwrap();
        assert_eq!(copies.notes.len(), 1);
        assert!(!xml.write().contains("buildingShader") && !xml.write().contains("customShaderId"));
    }

    /// FS25 ships crop textures with the same names but another layout. FS22
    /// models then show opaque rectangles.
    #[test]
    fn textures_with_a_new_layout_come_from_fs22() -> Result<()> {
        let dir = temp_dir("fs22_layout").canonicalize()?;
        let (old, data) = (dir.join("old"), dir.join("data"));
        let dds = |w: u32, h: u32, fill: u8| {
            let mut b = vec![0; 148];
            b[..4].copy_from_slice(b"DDS ");
            b[12..16].copy_from_slice(&h.to_le_bytes());
            b[16..20].copy_from_slice(&w.to_le_bytes());
            b[147] = fill;
            b
        };
        for (name, before, now) in [
            ("foliage/maize/maize_alpha", dds(8, 8, 1), dds(8, 8, 2)),
            ("foliage/maize/same", dds(8, 8, 1), dds(8, 8, 1)),
            ("shared/hub", dds(8, 8, 1), dds(16, 16, 2)),
            ("maps/board", dds(8, 2, 1), dds(4, 16, 2)),
        ] {
            for (root, bytes) in [(&old, before), (&data, now)] {
                let file = root.join(name).with_extension("dds");
                fs::create_dir_all(file.parent().unwrap())?;
                fs::write(file, bytes)?;
            }
        }
        let mut xml = Document::parse(
            r#"<i3D><Files><File filename="$data/foliage/maize/maize_alpha.png"/><File filename="$data/foliage/maize/same.png"/><File filename="$data/shared/hub.png"/><File filename="$data/maps/board.png"/></Files></i3D>"#,
        )?;
        resources(&mut xml, &dir, &dir, &data, &old)?;
        let names = xml.iter_tag("File").map(|n| xml.get_raw(n, "filename").unwrap()).collect::<Vec<_>>();
        assert_eq!(names, [
            "extraTextures/foliage/maize/maize_alpha.dds",
            "$data/foliage/maize/same.png",
            "$data/shared/hub.png",
            "extraTextures/maps/board.dds",
        ]);
        Ok(())
    }

    #[test]
    #[ignore = "Lokaler Kuhstall und FS22-/FS25-Installation"]
    fn external_cowshed() -> Result<()> {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = temp_dir("external_cowshed");
        let archive = dir.join("FS22_largeCowshed3_3.zip");
        fs::copy(repo.join("samples/FS22_largeCowshed3_3.zip"), &archive)?;
        let paths = PathConfig::default();
        let desc = super::super::extract(&archive, &paths)?;
        let dest = std::env::var_os("BETTERGE_COWSHED_OUTPUT")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir.join("FS25_largeCowshed3_3"));
        let old = &old_data(&paths);
        let main = convert(&desc, &dest, &paths, old)?;
        let xml = Document::load(dest.join("husbandryCowLarge4.xml"))?;
        for tag in ["storage", "loadTrigger", "unloadTrigger"] {
            let types = xml
                .iter_tag(tag)
                .filter_map(|n| xml.get_raw(n, "fillTypes"))
                .find(|s| s.split_whitespace().any(|t| t == "MILK"))
                .unwrap();
            assert_eq!(
                types
                    .split_whitespace()
                    .filter(|&t| t == "BUFFALOMILK")
                    .count(),
                1,
                "{tag}"
            );
        }
        assert!(xml
            .iter_tag("capacity")
            .any(|n| xml.get_raw(n, "fillType") == Some("BUFFALOMILK")
                && xml.get_raw(n, "capacity") == Some("33750")));
        let nav = xml.iter_tag("navigation").next().unwrap();
        assert_eq!(xml.get_raw(nav, "filename"), Some("navmehs.i3d"));
        assert_eq!(xml.get_raw(nav, "rootNode"), Some("doorsfront"));
        assert_eq!(xml.get_raw(nav, "shape"), None);
        for name in ["navmehs.i3d", "navmehs.i3d.shapes", "main.i3d.shapes"] {
            assert_eq!(
                fs::read(dest.join(name))?,
                fs::read(desc.with_file_name(name))?
            );
        }
        scene::MapDocument::open(main)?;
        scene::MapDocument::open(dest.join("navmehs.i3d"))?;
        Ok(())
    }

    #[test]
    fn missing_external_shapes() -> Result<()> {
        let dir = temp_dir("missing_nav_shapes");
        let xml = Document::parse(
            r#"<placeable><husbandry><animals><navigation filename="nav.i3d" rootNode="0>"/></animals></husbandry></placeable>"#,
        )?;
        fs::write(
            dir.join("nav.i3d"),
            r#"<i3D><Shapes externalShapesFile="missing.shapes"/><Scene><NavigationMesh shapeId="1"/></Scene></i3D>"#,
        )?;
        let err = external_navigation(&xml, &dir, &Default::default()).unwrap_err();
        assert!(err.to_string().contains("missing.shapes"));
        Ok(())
    }

    #[test]
    #[ignore = "Lokale Dutch Shed und FS25-Installation"]
    fn dutch_shed() -> Result<()> {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = temp_dir("dutch_shed");
        let archive = dir.join("FS22_Dutch_Shed.zip");
        fs::copy(repo.join("samples/FS22_Dutch_Shed.zip"), &archive)?;
        let paths = PathConfig::default();
        let desc = super::super::extract(&archive, &paths)?;
        let original = fs::read(&desc)?;
        let name = suggested_name("FS22_Dutch_Shed");
        assert_eq!(name, "FS25_Dutch_Shed");
        let dest = std::env::var_os("BETTERGE_TEST_OUTPUT")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir.join(name));
        let scene = convert(&desc, &dest, &paths, &dir.join("old/data"))?;
        assert_eq!(fs::read(&desc)?, original);
        assert!(fs::read_to_string(dest.join("modDesc.xml"))?.contains("descVersion=\"100\""));
        assert!(fs::read_to_string(&scene)?.contains("collisionFilterMask=\"0xfffffbff\""));
        assert_eq!(
            fs::read(dest.join("Shed.i3d.shapes"))?,
            fs::read(desc.with_file_name("Shed.i3d.shapes"))?
        );
        assert_eq!(
            super::super::choose(&dest.join("modDesc.xml"), &paths)?,
            Some(scene.clone())
        );
        scene::MapDocument::open(scene)?;
        assert!(convert(&desc, &dest, &paths, &dir.join("old/data")).is_err());
        Ok(())
    }
}
