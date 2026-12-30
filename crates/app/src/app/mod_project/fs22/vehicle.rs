//! Experimental translation of FS22 vehicleShader UV tiles to FS25 detail presets.
use super::{fs, CollisionFlags, Document, Path, Result};
use crate::presets::Library;
use i3dxml::NodeId;
use shapes::{Entity, Indices, Mesh, ShapesFile, Skin};
use std::collections::{BTreeMap, HashMap};

mod blink;
pub(super) use blink::flash;
pub(super) mod repair;

pub(super) fn filters(xml: &mut Document, vehicle: bool, mixer: bool, log: &mut Vec<String>) -> Result<()> {
    let flags = CollisionFlags::builtin();
    for n in xml.iter().collect::<Vec<_>>() {
        let Some(mask) = xml.get_raw(n, "collisionMask") else {
            continue;
        };
        let trigger = xml.get_raw(n, "trigger") == Some("true");
        if vehicle && trigger && matches!(mask, "134217728" | "18874368") {
            let filter = if mask == "134217728" {
                "0x20000"
            } else {
                "0x50000"
            };
            xml.remove_attr(n, "collisionMask");
            xml.set(n, "collisionFilterGroup", "0x20000000");
            xml.set(n, "collisionFilterMask", filter);
            continue;
        }
        let preset = match mask {
            // FS25 mixer bodies use VEHICLE for their solid compound children.
            "8450" | "8396802" | "25178370"
                if vehicle && mixer && !trigger && xml.get_raw(n, "compoundChild") == Some("true") =>
            {
                "VEHICLE"
            }
            // Log grabs also used the dynamic object bit, FS25 looks for trees.
            "16777216"
                if vehicle
                    && trigger
                    && xml.get_raw(n, "name").is_some_and(|s| s.starts_with("logGrab")) =>
            {
                "WOOD_TRIGGER"
            }
            "2048" if vehicle && trigger => "WOOD_TRIGGER",
            "16781314" | "16777216" if vehicle && trigger => "DYN_OBJECT_TRIGGER",
            "1082130432" | "1075838976" if vehicle && trigger => "FILL_TRIGGER",
            "134225922" | "134225920" if vehicle && !trigger => "FORK",
            "25178120" | "16789512" | "16781578" if vehicle && !trigger => "PALLET_FLOOR",
            "10494210" | "8397058" | "16781314" if vehicle && !trigger => "VEHICLE",
            // Support feet and other solid parts of the body.
            "8450" if vehicle && !trigger && xml.get_raw(n, "compoundChild") == Some("true") => "VEHICLE",
            "2109442" | "2105410" | "2105346" | "6303874" | "69218306" if vehicle => "VEHICLE",
            "4202626" | "8194" | "16777216" if vehicle && xml.get_raw(n, "compoundChild") == Some("true") => {
                "VEHICLE"
            }
            "1073741824" if vehicle && xml.get_raw(n, "trigger") == Some("true") => "FILL_TRIGGER",
            "1073741824" if vehicle => "EXACT_FILL_ROOT_NODE",
            "1048576" => "PLAYER_TRIGGER",
            "3145728" => "PLAYER_VEHICLE_TRIGGER",
            "2097152" => "VEHICLE_TRIGGER",
            "524288" => "TIP_BLOCKING_COL",
            _ if vehicle
                && !trigger
                && xml.get_raw(n, "dynamic") == Some("true")
                && xml.get_raw(n, "compound") == Some("true")
                && xml.parent(n).is_some_and(|p| xml.tag(p) == "Scene") =>
            {
                "VEHICLE"
            }
            _ => {
                log.push(t!("Check – {} with old mask {mask}",
                    xml.get_raw(n, "name").unwrap_or("?")
                ));
                continue;
            }
        };
        super::set_filter(xml, n, &flags, preset)?;
    }
    Ok(())
}

pub(super) fn fuel_node(
    xml: &mut Document,
    paths: &super::PathConfig,
    binary: &Path,
    current: Option<&[u8]>,
    log: &mut Vec<String>,
) -> Result<(String, Option<Vec<u8>>)> {
    let map = scene::MapDocument::from_document(xml.clone(), None, paths.clone());
    for n in xml.iter_tag("Shape") {
        if matches!(
            xml.get_raw(n, "name"),
            Some("exactFillRootNodeFuel" | "exactFillRootNodeDiesel")
        ) && xml.get_raw(n, "collisionFilterGroup") == Some("0x40000000")
        {
            if let Some(path) = map.index_path(n) {
                return Ok((path, None));
            }
        }
    }
    let root = *map.roots().first().ok_or(t!("Vehicle without main component"))?;
    // Append so that all existing component and child indices remain stable.
    let path = format!("0>{}", map.children(root).len());
    let original;
    let bytes = if let Some(raw) = current {
        raw
    } else {
        original = fs::read(binary)?;
        &original
    };
    let mut shapes = ShapesFile::from_bytes(bytes)?;
    if shapes.to_bytes()? != bytes {
        return Err(t!("Shapes roundtrip is not byte-identical").into());
    }
    let id = shapes
        .entities
        .iter()
        .filter_map(Entity::id)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(t!("No free shape ID"))?;
    let mut cube = scene::Primitive::Cube.geometry();
    for p in &mut cube.positions {
        for axis in p {
            *axis *= 0.2;
        }
    }
    let fuel_mesh = Entity::Mesh(cube.to_mesh("fuelFillShape", id, shapes.version));
    let node_id = xml
        .iter()
        .filter_map(|n| xml.get_raw(n, "nodeId")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(t!("No free node ID"))?;
    let mat = xml
        .iter_tag("Material")
        .find_map(|n| xml.get_raw(n, "materialId"))
        .ok_or(t!("No material"))?
        .to_owned();
    let node = xml.create_element_with(
        "Shape",
        &[
            ("name", "exactFillRootNodeFuel"),
            ("translation", "0 1 0"),
            ("shapeId", &id.to_string()),
            ("kinematic", "true"),
            ("compound", "true"),
            ("collisionFilterGroup", "0x40000000"),
            ("collisionFilterMask", "0x20000000"),
            ("nonRenderable", "true"),
            ("materialIds", &mat),
            ("nodeId", &node_id.to_string()),
        ],
    );
    xml.append_child(root, node)?;
    // Cook only the newly added shape. Preserve original collision data verbatim.
    let mut added = ShapesFile {
        version: shapes.version,
        seed: shapes.seed,
        entities: vec![fuel_mesh],
    };
    if scene::cooking::cook_missing(xml, Some(root), &mut added).convex_hulls != 1 {
        return Err(t!("Diesel fill point without collision hull").into());
    }
    shapes.entities.extend(added.entities);
    log.push(t!("Diesel fill point {path} added. Check position (0 1 0) on the model."
    ));
    Ok((path, Some(shapes.to_bytes()?)))
}

#[derive(Default)]
pub(super) struct Details {
    pub library: Option<Library>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tile {
    Color(u8),
    Detail(u32),
    Base,
}

/// FS22 lays out eight columns per row. The flag is false for UVs outside
/// them, which are assigned to the nearest edge column instead.
fn tile([u, v]: [f32; 2]) -> (Tile, bool) {
    let inside = (0.0..8.0).contains(&u);
    let column = (u.floor() as i32).clamp(0, 7);
    if v < 0. {
        (Tile::Color(column as u8), inside)
    } else {
        (Tile::Detail(column as u32 + 8 * v.floor() as u32), inside)
    }
}

// Closest library templates, not a one-to-one material catalogue.
fn preset(layer: u32, colored: bool) -> Option<&'static str> {
    Some(match layer {
        0 => "metalPainted",
        1 if colored => "plasticPainted",
        1 => "plasticPaintedBlack",
        2 => "chrome",
        3 => "copperScratched",
        4 => "metalGalvanized",
        5 if colored => "rubber",
        5 => "rubberBlack",
        6 => "metalPaintedOld",
        7 => "fabric1",
        8 => "silverScratched",
        9 => "silverCircularBrushed",
        10 | 11 => "fabric2",
        12 => "leather1Brown",
        13 => "leather2Brown",
        14 => "wood2Oak",
        15 => "dirt",
        16 if colored => "metalPainted",
        16 => "metalPaintedBlack",
        17 => "plasticPainted",
        18 => "silverRough",
        19 => "brassScratched",
        20 => "reflectorWhite",
        21 => "reflectorRed",
        22 => "reflectorOrange",
        23 => "reflectorOrangeDaylight",
        24 => "plasticGearShift",
        25 => "plasticLeatherGrainMedium",
        26 => "plasticGraniteGrainSmall",
        30 => "goldScratched",
        31 => "bronzeScratched",
        32 => "plasticPaintedShinyBlack",
        33 => "pianoBlack",
        34 => "metalPaintedRough",
        35 => "brassScratched",
        36 => "plasticPaintedGray",
        37 => "rubberBlack",
        38 => "fabric3",
        39 => "silverScratchedShiny",
        _ => return None,
    })
}

fn reorder<T: Copy>(values: &mut Vec<T>, order: &[usize]) {
    *values = order.iter().map(|&i| values[i]).collect();
}

/// A material boundary may require two copies of a vertex. Apply the same
/// permutation to every attribute, including the skin and secondary UV sets.
fn split(mesh: &mut Mesh, lights: bool, log: &mut Vec<String>) -> Result<Vec<(Tile, bool)>> {
    mesh.validate()?;
    let Some(uv) = mesh.uvs[0].as_ref() else {
        return Ok(vec![(Tile::Base, false)]);
    };
    let index = mesh.indices_u32();
    if mesh.subsets.len() != 1
        || mesh.subsets[0].num_indices as usize != index.len()
        || index.len() % 3 != 0
        || index.is_empty()
    {
        return Err(t!("{} – unexpected subsets", mesh.name).into());
    }
    let mut groups = BTreeMap::<(Tile, bool), Vec<u32>>::new();
    let mut mixed = 0;
    let mut outside = 0;
    let mut crossing = 0;
    for face in index.chunks_exact(3) {
        let [a, b, c] = [face[0], face[1], face[2]].map(|i| uv[i as usize]);
        let (key, inside) = if tile(a).0 == tile(b).0 && tile(a).0 == tile(c).0 {
            tile(a)
        } else {
            mixed += 1;
            tile([(a[0] + b[0] + c[0]) / 3., (a[1] + b[1] + c[1]) / 3.])
        };
        outside += usize::from(!inside);
        // FS22 gates emissive pixels by the original V coordinate. FS25 selects
        // the light type per material, so keep both parts of a tile separate.
        let blinking = lights && (a[1] + b[1] + c[1]) / 3.0 < -1.0;
        if lights && [a,b,c].iter().any(|p| p[1] < -1.0)
            && [a,b,c].iter().any(|p| p[1] > -1.0) {
            crossing += 1;
        }
        groups.entry((key, blinking)).or_default().extend(face);
    }
    if mixed > 0 {
        log.push(t!("Check – {}: {mixed} triangles at tile borders assigned by centroid.",
            mesh.name
        ));
    }
    if crossing > 0 {
        log.push(t!("Check – {}: {crossing} triangles at the blink border assigned by centroid.",
            mesh.name
        ));
    }
    if outside > 0 {
        log.push(t!("Check – {}: {outside} triangles outside the UV tiles (U 0–8) assigned to the nearest edge tile.",
            mesh.name
        ));
    }
    let tiles = groups.keys().copied().collect::<Vec<_>>();
    if tiles.len() == 1 {
        return Ok(tiles);
    }
    partition(mesh, groups.into_values().map(|g| (0, g)).collect())?;
    Ok(tiles)
}

/// One subset per group of indices, each with the subset it came from.
pub(super) fn partition(mesh: &mut Mesh, groups: Vec<(usize, Vec<u32>)>) -> Result<()> {
    if mesh.kind != shapes::MeshKind::Shape || !mesh.tail.is_empty() {
        return Err(t!("Special geometry {}", mesh.name).into());
    }
    let mut order = vec![];
    let mut indices = vec![];
    let mut subsets = vec![];
    for (origin, group) in &groups {
        let mut subset = mesh.subsets[*origin].clone();
        subset.first_vertex = order.len() as u32;
        subset.first_index = indices.len() as u32;
        let mut lookup = HashMap::new();
        for &idx in group {
            let new = lookup.entry(idx).or_insert_with(|| {
                order.push(idx as usize);
                (order.len() - 1) as u32
            });
            indices.push(*new);
        }
        subset.num_vertices = lookup.len() as u32;
        subset.num_indices = group.len() as u32;
        subsets.push(subset);
    }
    mesh.indices = Indices::for_vertex_count(indices, order.len())?;
    mesh.subsets = subsets;
    if let Some(slots) = &mut mesh.material_slots {
        *slots = groups.iter().map(|(origin, _)| slots.get(*origin).cloned().unwrap_or_default()).collect();
    }
    reorder(&mut mesh.positions, &order);
    if let Some(a) = &mut mesh.normals {
        reorder(a, &order)
    }
    if let Some(a) = &mut mesh.tangents {
        reorder(a, &order)
    }
    if let Some(a) = &mut mesh.colors {
        reorder(a, &order)
    }
    if let Some(a) = &mut mesh.generic {
        reorder(a, &order)
    }
    for set in mesh.uvs.iter_mut().flatten() {
        reorder(set, &order)
    }
    match &mut mesh.skin {
        Some(Skin::Weighted {
            weights,
            bone_indices,
        }) => {
            reorder(weights, &order);
            reorder(bone_indices, &order);
        }
        Some(Skin::SingleBlend(a)) => reorder(a, &order),
        None => {}
    }
    mesh.validate()?;
    Ok(())
}

pub(super) fn variation(old: &str) -> Option<&'static str> {
    Some(match old {
        "" | "colorMask" => "",
        "Decal_uvScroll" => "uvTransform_vmaskUV2",
        "Decal" | "Decal_colorMask" | "secondUV" | "secondUV_colorMask" => "vmaskUV2",
        "Decal_normalThirdUV" | "Decal_normalThirdUV_colorMask" => "vmaskUV2_normalUV3",
        "staticLight" | "staticLight_multiBlink" => "staticLight_vertex",
        "staticLight_slide" => "staticLight_vertex_slide",
        "vtxRotate" | "vtxRotate_colorMask" => "vtxRotate",
        "rim_colorMask" => "rim",
        "rim_numberOfStatics_colorMask" => "rim_numberOfStatics",
        "rimDual_colorMask" => "rimDual_numberOfStatics",
        "reflector_colorMask" => "reflector",
        "tirePressureDeformation" => "tirePressureDeformation",
        "tirePressureDeformation_secondUV" => "tirePressureDeformation_vmaskUV2",
        "motionPath_secondUV_colorMask" => "motionPath_vmaskUV2",
        "uvScale" | "uvScale_colorMask" => "uvTransform",
        "localCatmullRom" | "localCatmullRom_colorMask" | "localCatmullRom_colorMask_uvScale" => {
            "localCatmullRom_uvTransform"
        }
        "motionPathRubber_secondUV_colorMask" => "motionPathRubber_vmaskUV2",
        "uvScroll_colorMask" | "uvRotate_colorMask" | "uvRotate" | "uvScroll" => "uvTransform",
        "windBend_colorMask_vtxColor" => "windBend_vtxColor",
        "windBend_vtxColor_Decal" => "windBend_vtxColor_vmaskUV2",
        "windBend_colorMask" => "windBend",
        "backLight_colorMask" => "backLight",
        "meshScroll_colorMask" => "meshScroll",
        "shaking_colorMask" => "shaking",
        "shaking_colorMask_Decal" => "shaking_vmaskUV2",
        _ => return None,
    })
}

fn apply(
    xml: &mut Document,
    m: NodeId,
    tile: Tile,
    lib: &Library,
    log: &mut Vec<String>,
) -> Result<()> {
    let old = xml.get_raw(m, "customShaderVariation").unwrap_or("");
    let Some(new) = variation(old) else {
        return Ok(());
    };
    let mut rgb = None;
    let layer = match tile {
        Tile::Color(slot) => {
            let param = format!("colorMat{slot}");
            let value = xml
                .children(m)
                .find(|&n| xml.get_raw(n, "name") == Some(param.as_str()))
                .and_then(|n| xml.get_raw(n, "value"))
                .unwrap_or("0.5 0.5 0.5 1");
            let mut numbers = value
                .split_whitespace()
                .map(str::parse::<f32>)
                .collect::<std::result::Result<Vec<_>, _>>()?;
            if numbers.len() == 3 {
                // The shader default supplies the missing material layer.
                numbers.push(1.0);
                log.push(t!("Check – {param} without material, paint used"));
            }
            if numbers.len() != 4 && !(numbers.len() == 5 && numbers[4] == 1.0) {
                return Err(t!("Invalid value for {param}").into());
            }
            rgb = Some(format!("{} {} {}", numbers[0], numbers[1], numbers[2]));
            Some(numbers[3] as u32)
        }
        Tile::Detail(id) => Some(id),
        Tile::Base => None,
    };
    if new.is_empty() {
        xml.remove_attr(m, "customShaderVariation");
    } else {
        xml.set(m, "customShaderVariation", new);
    }
    for n in xml.children(m).collect::<Vec<_>>() {
        match xml.get_raw(n, "name").unwrap_or("") {
            "mTrackArray" => xml.set(n, "name", "trackArray"),
            "lightControl" if new.starts_with("staticLight_vertex") => xml.set(n, "name", "lightIds0"),
            // One angle for the whole mesh became a vector with four angles.
            "rotationAngle" | "prevRotationAngle" if new == "vtxRotate" => {
                let value = xml.get_raw(n, "value").unwrap_or("0").trim().to_owned();
                if !value.contains(' ') {
                    xml.set(n, "value", &format!("{value} 0 0 0"));
                }
            }
            "dirtColor" | "offsetUV" => {
                let value = xml
                    .get_raw(n, "value")
                    .unwrap_or("")
                    .split_whitespace()
                    .take(3)
                    .collect::<Vec<_>>()
                    .join(" ");
                xml.set(n, "value", &value);
            }
            name if name.starts_with("colorMat")
                || name == "RDT"
                || layer.is_some()
                    && matches!(
                        name,
                        "colorScale" | "detailDiffuse" | "detailNormal" | "detailSpecular"
                    ) =>
            {
                xml.remove(n)?
            }
            _ => {}
        }
    }
    let parameter = match new {
        "staticLight_vertex" | "staticLight_vertex_slide" => Some(("lightIds0", "0 0 0 0")),
        "rim" | "rim_numberOfStatics" | "rimDual_numberOfStatics" => {
            Some(("widthAndDiam", "40 40 1"))
        }
        _ => None,
    };
    if let Some((name, value)) = parameter {
        if !xml
            .children(m)
            .any(|n| xml.get_raw(n, "name") == Some(name))
        {
            let n = xml.create_element_with("CustomParameter", &[("name", name), ("value", value)]);
            xml.append_child(m, n)?;
        }
    }
    let template = if let Some(layer) = layer {
        xml.remove_attr(m, "diffuseColor");
        preset(layer, rgb.is_some()).unwrap_or_else(|| {
            log.push(t!("Check – detail {layer} unknown, metalPainted used."
            ));
            "metalPainted"
        })
    } else if new == "tirePressureDeformation" {
        "rubberBlack"
    } else if new.starts_with("staticLight_vertex") {
        "plasticPainted"
    } else {
        // A diffuse texture (including an alpha decal) still needs FS25 detail maps.
        "calibratedPaint"
    };
    let template = lib
        .template(template)
        .ok_or_else(|| t!("FS25 template missing: {template}"))?;
    let files = xml.find(xml.root(), "Files").ok_or(t!("Files missing"))?;
    for (name, path) in ["detailDiffuse", "detailNormal", "detailSpecular"]
        .into_iter()
        .zip(&template.detail)
    {
        if xml
            .children(m)
            .any(|n| xml.tag(n) == "Custommap" && xml.get_raw(n, "name") == Some(name))
        {
            continue;
        }
        let existing = xml
            .iter_tag("File")
            .find(|&n| xml.get_raw(n, "filename") == Some(path.as_str()));
        let id = if let Some(n) = existing {
            xml.get_raw(n, "fileId").ok_or(t!("fileId missing"))?.to_owned()
        } else {
            let id = next_id(xml, "File", "fileId")?.to_string();
            let f = xml.create_element_with("File", &[("fileId", &id), ("filename", path)]);
            xml.append_child(files, f)?;
            id
        };
        let n = xml.create_element_with("Custommap", &[("name", name), ("fileId", &id)]);
        xml.append_child(m, n)?;
    }
    let mut params = template.params.clone();
    if let Some(value) = rgb {
        params.retain(|(n, _)| n != "colorScale");
        params.push(("colorScale".into(), value));
    }
    for (name, value) in params {
        if xml.children(m).any(|n| {
            xml.tag(n) == "CustomParameter" && xml.get_raw(n, "name") == Some(name.as_str())
        }) {
            continue;
        }
        let n = xml.create_element_with("CustomParameter", &[("name", &name), ("value", &value)]);
        xml.append_child(m, n)?;
    }
    log.push(format!(
        "{} · {tile:?} → {}",
        xml.get_raw(m, "name").unwrap_or("?"),
        template.name
    ));
    Ok(())
}

fn next_id(xml: &Document, tag: &str, key: &str) -> Result<u32> {
    xml.iter_tag(tag)
        .filter_map(|n| xml.get_raw(n, key)?.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| t!("No free ID").into())
}

// An EMITTER needs a controllable shader. A shared plain material may also
// be used by unrelated decals, so assign a separate copy to the dashboard.
pub(super) fn dashboards(
    config: &Document,
    scene: &mut Document,
    paths: &scene::PathConfig,
    log: &mut Vec<String>,
) -> Result<()> {
    let emitters = config
        .iter_tag("dashboard")
        .filter(|&n| config.get_raw(n, "displayType") == Some("EMITTER"))
        .filter_map(|n| config.get_raw(n, "node"))
        .collect::<Vec<_>>();
    if emitters.is_empty() {
        return Ok(());
    }
    let map = scene::MapDocument::from_document(scene.clone(), None, paths.clone());
    for link in emitters {
        let Ok(node) = super::placeable::resolve(config, &map, link) else {
            continue;
        };
        let Some(id) = scene.get_raw(node, "materialIds") else {
            continue;
        };
        let Some(mat) = scene
            .iter_tag("Material")
            .find(|&m| scene.get_raw(m, "materialId") == Some(id))
        else {
            continue;
        };
        // Plain vehicleShader decals have no light control either.
        let plain = scene.get_raw(mat, "customShaderId").is_none_or(|id| {
            matches!(scene.get_raw(mat, "customShaderVariation").unwrap_or(""), "" | "Decal")
                && scene.iter_tag("File").any(|f| {
                    scene.get_raw(f, "fileId") == Some(id)
                        && scene.get_raw(f, "filename") == Some(crate::presets::VEHICLE_SHADER)
                })
        });
        if !plain || scene.find(mat, "Texture").is_none() {
            continue;
        }
        let existing = scene
            .iter_tag("File")
            .find(|&f| scene.get_raw(f, "filename") == Some("$data/shaders/glowShader.xml"));
        let shader = if let Some(f) = existing {
            scene.get_raw(f, "fileId").ok_or(t!("fileId missing"))?.to_owned()
        } else {
            let id = next_id(scene, "File", "fileId")?.to_string();
            let file = scene.create_element_with(
                "File",
                &[
                    ("fileId", &id),
                    ("filename", "$data/shaders/glowShader.xml"),
                ],
            );
            scene.append_child(
                scene.find(scene.root(), "Files").ok_or(t!("Files missing"))?,
                file,
            )?;
            id
        };
        let copy = scene.copy_subtree(map.document(), mat)?;
        let id = next_id(scene, "Material", "materialId")?.to_string();
        scene.set(copy, "name", &format!("{link}_emitter"));
        scene.set(copy, "materialId", &id);
        scene.set(copy, "customShaderId", &shader);
        scene.set(copy, "customShaderVariation", "staticLight");
        for n in scene.children(copy).collect::<Vec<_>>() {
            if matches!(scene.tag(n), "CustomParameter" | "Custommap") {
                scene.remove(n)?;
            }
        }
        let control = scene.create_element_with(
            "CustomParameter",
            &[("name", "lightControl"), ("value", "0")],
        );
        scene.append_child(copy, control)?;
        scene.append_child(
            scene
                .find(scene.root(), "Materials")
                .ok_or(t!("Materials missing"))?,
            copy,
        )?;
        scene.set(node, "materialIds", &id);
        log.push(t!("Dashboard lighting {link} → glowShader"));
    }
    Ok(())
}

// Move the entire UV set by one integer offset. Never use fract() per vertex:
// normal maps and vmasks must retain their interpolation across tile edges.
fn dry(uv: &mut [[f32; 2]]) -> f32 {
    let v = uv.iter().map(|p| p[1]).fold(0.0f32, f32::max);
    if v > 0. {
        let shift = v.ceil();
        for p in uv {
            p[1] -= shift;
        }
    }
    v.ceil()
}

/// FS22 turns all parts of a `vtxRotate` mesh with one angle. FS25 selects one
/// of four angles by the U column, but the converted XML only drives the first.
/// Whole-tile shifts keep the texture; U <= 0 also covers vertices on the edge.
fn single_angle(mesh: &mut Mesh) {
    let Some(uv) = mesh.uvs[0].as_mut() else {
        return;
    };
    for subset in &mesh.subsets {
        let first = subset.first_vertex as usize;
        let Some(part) = uv.get_mut(first..first + subset.num_vertices as usize) else {
            continue;
        };
        let max = part.iter().map(|p| p[0]).fold(f32::MIN, f32::max);
        if max >= 1.0 {
            for p in part {
                p[0] -= max.ceil();
            }
        }
    }
}

// Rotation and scale use absolute UV coordinates. A whole-tile translation
// preserves the sampled texture only if the pivot moves by the same amount.
fn shift_pivot(xml: &mut Document, mat: NodeId, scaled: bool, shift: f32) -> Result<()> {
    let (name, default, v) = if scaled {
        ("uvScale", "1 1 0 0", 3)
    } else {
        ("uvCenterSize", "0.5 0.5 1 1", 1)
    };
    let existing = xml
        .children(mat)
        .find(|&n| xml.get_raw(n, "name") == Some(name));
    let raw = existing
        .and_then(|n| xml.get_raw(n, "value"))
        .unwrap_or(default);
    let mut values = raw
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if values.len() != 4 {
        return Err(t!("Invalid value for {name}").into());
    }
    values[v] = (values[v].parse::<f32>()? - shift).to_string();
    let param = if let Some(n) = existing {
        n
    } else {
        let n = xml.create_element_with("CustomParameter", &[("name", name)]);
        xml.append_child(mat, n)?;
        n
    };
    xml.set(param, "value", &values.join(" "));
    Ok(())
}

#[derive(Default)]
pub(super) struct Slots {
    by_name: BTreeMap<(String, u8), Vec<String>>,
    by_shape: BTreeMap<(u32, u8), String>,
    pub(super) brand_colors: BTreeMap<String, String>,
    parts: BTreeMap<u32, &'static str>,
}

/// FS22 lifted decals off the body with a shader variation of its own. FS25
/// only draws them on top without flickering if the shape has a decal layer.
fn decal_layers(xml: &mut Document, log: &mut Vec<String>) {
    let named = |s: &str| {
        let s = s.to_ascii_lowercase();
        ["decal", "sticker", "aufkleber", "naklej", "adesiv", "logo"].iter().any(|k| s.contains(k))
    };
    let files = xml
        .iter_tag("File")
        .filter(|&n| xml.get_raw(n, "filename").is_some_and(|s| named(s.rsplit(['/', '\\']).next().unwrap_or(s))))
        .filter_map(|n| xml.get_raw(n, "fileId"))
        .collect::<std::collections::BTreeSet<_>>();
    // Whether the material is a decal for certain, or only if the shape says so.
    let decals = xml
        .iter_tag("Material")
        .filter(|&m| xml.get_raw(m, "customShaderVariation").is_some_and(|v| v.starts_with("Decal")))
        .filter_map(|m| {
            let texture = xml.find(m, "Texture").and_then(|t| xml.get_raw(t, "fileId"));
            let sure = xml.get_raw(m, "name").is_some_and(named) || texture.is_some_and(|t| files.contains(t));
            Some((xml.get_raw(m, "materialId")?.parse::<u32>().ok()?, sure))
        })
        .collect::<BTreeMap<_, _>>();
    let shapes = xml
        .iter_tag("Shape")
        .filter(|&n| xml.get_raw(n, "decalLayer").is_none() && xml.get_raw(n, "nonRenderable") != Some("true"))
        .filter(|&n| {
            let shape = xml.get_raw(n, "name").is_some_and(named);
            let ids = i3dxml::id_list(xml.get_raw(n, "materialIds").unwrap_or("")).collect::<Vec<_>>();
            !ids.is_empty()
                && ids.iter().all(|id| id.and_then(|id| decals.get(&id)).is_some_and(|&sure| sure || shape))
        })
        .collect::<Vec<_>>();
    for &n in &shapes {
        xml.set(n, "decalLayer", "1");
    }
    if !shapes.is_empty() {
        log.push(t!("{} decals without layer set to decalLayer 1", shapes.len()));
    }
}

pub(super) fn materials(
    xml: &mut Document,
    binary: &Path,
    data: &Path,
    details: &mut Details,
    slots: &mut Slots,
    standalone: bool,
    log: &mut Vec<String>,
) -> Result<Option<Vec<u8>>> {
    blink::glow(xml, log)?;
    decal_layers(xml, log);
    let source = xml.clone();
    let shader_ids = source
        .iter_tag("File")
        .filter(|&n| {
            source
                .get_raw(n, "filename")
                .is_some_and(|s| s.to_ascii_lowercase().ends_with("/vehicleshader.xml"))
        })
        .filter_map(|n| source.get_raw(n, "fileId"))
        .collect::<Vec<_>>();
    if shader_ids.is_empty() {
        return Ok(None);
    }
    let library = details.library.get_or_insert_with(|| Library::load(data));
    let mats = source
        .iter_tag("Material")
        .filter(|&m| {
            source
                .get_raw(m, "customShaderId")
                .is_some_and(|s| shader_ids.contains(&s))
        })
        .filter_map(|m| Some((source.get_raw(m, "materialId")?.parse::<u32>().ok()?, m)))
        .collect::<BTreeMap<_, _>>();
    let raw = fs::read(binary)?;
    let mut shapes = ShapesFile::from_bytes(&raw)?;
    if shapes.to_bytes()? != raw {
        return Err(t!("Shapes roundtrip is not byte-identical").into());
    }
    // Some exporters leave subsets behind that point past the end. The game copes, so they stay as they are.
    let broken = shapes.meshes().filter(|m| m.validate().is_err()).map(|m| m.id).collect::<std::collections::BTreeSet<_>>();
    let mut next = next_id(xml, "Material", "materialId")?;
    let parent = xml.find(xml.root(), "Materials").ok_or(t!("Materials missing"))?;
    let mut created = BTreeMap::new();
    let mut split_count = 0;
    let mut uses = BTreeMap::<u32, Vec<NodeId>>::new();
    for n in source.iter_tag("Shape") {
        if let Some(id) = source.get_raw(n, "shapeId").and_then(|s| s.parse().ok()) {
            uses.entry(id).or_default().push(n);
        }
    }
    let mut touched = 0;
    for (id, nodes) in uses {
        let material = |n| source.get_raw(n, "materialIds").unwrap_or("");
        let ids = i3dxml::id_list(material(nodes[0])).flatten().collect::<Vec<_>>();
        if !ids.iter().any(|k| mats.contains_key(k)) {
            continue;
        }
        if broken.contains(&id) {
            log.push(t!("Check – shape {id} is already damaged in the original and stays unchanged."));
            continue;
        }
        // The on/off versions of a light can share a mesh but use different
        // materials. Split the geometry once and bind each instance separately.
        let lights = nodes.iter().all(|&n| {
            material(n)
                .parse::<u32>()
                .ok()
                .and_then(|id| mats.get(&id))
                .is_some_and(|&m| matches!(source.get_raw(m, "customShaderVariation"), Some("staticLight" | "staticLight_multiBlink" | "staticLight_slide")))
        });
        // Plain materials and decals keep their geometry in one piece. Instances can
        // select different textures, e.g. clear and tinted windows or logos.
        let undivided = nodes.iter().all(|&n| {
            material(n)
                .parse::<u32>()
                .ok()
                .and_then(|id| mats.get(&id))
                .is_some_and(|&m| {
                    matches!(
                        source.get_raw(m, "customShaderVariation"),
                        None | Some("" | "Decal" | "Decal_normalThirdUV")
                    )
                })
        });
        // A standalone part may reuse a mesh for several fixed colours. The
        // UV partition is identical, but each instance needs its own materials.
        // Such a mesh on a configurable vehicle keeps the colours of its instances.
        let instanced = nodes.iter().any(|&n| material(n) != material(nodes[0]));
        let colorless = || {
            shapes
                .mesh(id)
                .and_then(|m| m.uvs[0].as_ref())
                .is_some_and(|uv| uv.iter().all(|p| p[1] >= 0.0))
        };
        let shared_colors = instanced && ids.len() == 1 && {
            let variation = source.get_raw(mats[&ids[0]], "customShaderVariation");
            matches!(variation, Some("colorMask" | "Decal_colorMask"))
                && nodes.iter().all(|&n| {
                    material(n).trim().parse::<u32>().ok()
                        .and_then(|id| mats.get(&id))
                        .is_some_and(|&m| source.get_raw(m, "customShaderVariation") == variation)
                })
        };
        if ids.len() != 1 || (instanced && !lights && !undivided && !shared_colors)
        {
            log.push(t!("Check – shape {id} with several material assignments skipped."
            ));
            continue;
        }
        if shared_colors && !standalone && !colorless() {
            log.push(t!("Check – shape {id} with several material assignments, colors from the I3D baked in."
            ));
        }
        let orig = ids[0];
        let m = mats[&orig];
        let old = source.get_raw(m, "customShaderVariation").unwrap_or("");
        let name = source.get_raw(m, "name").unwrap_or("material");
        if !old.is_empty() && variation(old).is_none() {
            log.push(t!("Check – shader variation {old} unchanged ({name})."
            ));
            continue;
        }
        let Some(Entity::Mesh(mesh)) = shapes.get_mut(id) else {
            continue;
        };
        if mesh.subsets.len() != 1 {
            log.push(t!("Check – shape {id} has several subsets."));
            continue;
        }
        let tiles = if old.contains("colorMask") || lights {
            split(mesh, lights, log)?
        } else {
            vec![(Tile::Base, false)]
        };
        if tiles.is_empty() {
            continue;
        }
        if variation(old) == Some("vtxRotate") {
            single_angle(mesh);
        }
        let shift = mesh.uvs[0].as_deref_mut().map(dry).unwrap_or_default();
        let scaled = old.contains("uvScale");
        let pivot_shift = if scaled || matches!(old, "uvRotate" | "uvRotate_colorMask") {
            shift
        } else {
            0.0
        };
        if tiles.len() > 1 {
            split_count += 1;
        }
        touched += 1;
        let mut instances = BTreeMap::<u32, Vec<NodeId>>::new();
        for n in nodes {
            instances
                .entry(material(n).trim().parse()?)
                .or_default()
                .push(n);
        }
        for (orig, nodes) in instances {
            let m = mats[&orig];
            let name = source.get_raw(m, "name").unwrap_or("material");
            let mut names = vec![];
            let mut new_ids = vec![];
            for &(tile, blinking) in &tiles {
                let suffix = match tile {
                    Tile::Color(i) => format!("color{i}"),
                    Tile::Detail(i) => format!("detail{i}"),
                    Tile::Base => "base".into(),
                };
                let slot = format!("{name}_{orig}_{suffix}{}", if blinking { "_blink" } else { "" });
                let key = (orig, tile, pivot_shift.to_bits(), blinking);
                let newid = if let Some(&v) = created.get(&key) {
                    v
                } else {
                    let (node, newid) = if !created.keys().any(|&(k, _, _, _)| k == orig) {
                        (m, orig)
                    } else {
                        let n = xml.copy_subtree(&source, m)?;
                        xml.append_child(parent, n)?;
                        let newid = next;
                        next = next.checked_add(1).ok_or(t!("No material ID free"))?;
                        xml.set(n, "materialId", &newid.to_string());
                        (n, newid)
                    };
                    if tile != Tile::Base {
                        xml.set(node, "name", &slot);
                    }
                    if lights {
                        blink::vehicle(xml, node, blinking, log)?;
                    }
                    apply(xml, node, tile, library, log)?;
                    if pivot_shift != 0.0 {
                        shift_pivot(xml, node, scaled, pivot_shift)?;
                    }
                    created.insert(key, newid);
                    newid
                };
                if let Tile::Color(i) = tile {
                    if !lights && !shared_colors {
                        slots.by_shape.insert((id, i), slot.clone());
                        let v = slots.by_name.entry((name.into(), i)).or_default();
                        if !v.contains(&slot) {
                            v.push(slot.clone());
                        }
                    }
                }
                let part = match (slots.parts.get(&id).copied(), tile) {
                    (Some("powerTakeOff_main_mat"), Tile::Color(0)) => {
                        Some("powerTakeOff_main_mat")
                    }
                    (Some("powerTakeOff_decal_mat"), Tile::Color(_)) if tiles.len() == 1 => {
                        Some("powerTakeOff_decal_mat")
                    }
                    (Some("hub_main_mat"), Tile::Detail(8)) => Some("hub_bolt_mat"),
                    (Some("hub_main_mat"), Tile::Color(1)) => Some("hub_main_mat"),
                    (Some("upperLink_main_mat"), Tile::Color(0)) => Some("upperLink_main_mat"),
                    (Some(key @ ("rim_inner_mat" | "rim_outer_mat")), Tile::Color(0)) => Some(key),
                    _ => None,
                };
                names.push(part.map(str::to_owned).unwrap_or(slot));
                new_ids.push(newid.to_string());
            }
            if shared_colors {
                names = (0..tiles.len()).map(|i| format!("part_{id}_{i}")).collect();
            } else if lights {
                names = tiles
                    .iter()
                    .map(|(t, blink)| format!("light_{id}_{t:?}{}", if *blink { "_blink" } else { "" }).replace(['(', ')'], ""))
                    .collect();
            }
            mesh.material_slots = Some(names);
            for n in nodes {
                xml.set(n, "materialIds", &new_ids.join(","));
            }
        }
    }
    if touched == 0 {
        return Ok(None);
    }
    for (&id, &n) in &mats {
        if !created.keys().any(|&(k, _, _, _)| k == id)
            && !xml.iter_tag("Shape").any(|s| {
                i3dxml::id_list(xml.get_raw(s, "materialIds").unwrap_or("")).any(|v| v == Some(id))
            })
        {
            xml.remove(n)?;
        }
    }
    shapes.version = 10;
    let bytes = shapes.to_bytes()?;
    let check = ShapesFile::from_bytes(&bytes)?;
    for m in check.meshes().filter(|m| !broken.contains(&m.id)) {
        m.validate()?;
    }
    if check.to_bytes()? != bytes {
        return Err(t!("FS25 shapes cannot be read byte-identically").into());
    }
    log.push(t!("Vehicle shader · {touched} meshes, {split_count} split, {} material assignments. UV-V shifted by integers, wetness off. Templates approximated.",created.len()));
    Ok(Some(bytes))
}

pub(super) fn rename(xml: &mut Document, n: NodeId, tag: &str) -> Result<NodeId> {
    let parent = xml.parent(n).ok_or(t!("XML parent node missing"))?;
    let pos = xml
        .children(parent)
        .position(|k| k == n)
        .ok_or(t!("XML node missing"))?;
    let replacement = xml.create_element(tag);
    let attrs = xml
        .attrs(n)
        .map(|(k, v)| (k.to_owned(), i3dxml::unescape(v).into_owned()))
        .collect::<Vec<_>>();
    for (k, v) in attrs {
        xml.set(replacement, &k, &v);
    }
    for child in xml.children(n).collect::<Vec<_>>() {
        xml.detach(child)?;
        xml.append_child(replacement, child)?;
    }
    xml.remove(n)?;
    xml.insert_child(parent, pos, replacement)?;
    Ok(replacement)
}

fn color_index(name: &str) -> Option<u8> {
    name.strip_prefix("colorMat")?.parse().ok()
}

impl Slots {
    pub(super) fn bind_parts(
        &mut self,
        xml: &Document,
        nodes: &BTreeMap<String, &'static str>,
    ) -> Result<()> {
        let scene = xml.find(xml.root(), "Scene").ok_or(t!("Scene missing"))?;
        for (path, &slot) in nodes {
            // Unused entries may hold a placeholder such as "-".
            if path.split(['|', '>']).any(|p| !p.is_empty() && p.parse::<usize>().is_err()) {
                continue;
            }
            let mut n = scene;
            for i in path.split(['|', '>']).filter(|p| !p.is_empty()) {
                n = xml
                    .children(n)
                    .nth(i.parse()?)
                    .ok_or_else(|| t!("Wheel/attacher node missing: {path}"))?;
            }
            if let Some(id) = xml.get_raw(n, "shapeId") {
                self.parts.insert(id.parse()?, slot);
            }
        }
        Ok(())
    }
    fn targets(
        &self,
        x: &Document,
        map: &scene::MapDocument,
        m: NodeId,
        index: u8,
        log: &mut Vec<String>,
    ) -> Vec<String> {
        let name = x.get_raw(m, "name").unwrap_or("");
        let named = self.by_name.get(&(name.into(), index));
        if let Some(base) = x.get_raw(m, "baseNode") {
            if let Ok(node) = super::placeable::resolve(x, map, base) {
                if let Some(shape) = map.shape_id(node) {
                    if let Some(actual) = self.by_shape.get(&(shape, index)) {
                        if !named.is_some_and(|v| v.contains(actual)) {
                            log.push(t!("Check – {base}: slot {actual} according to the shape instead of {name}."
                            ));
                        }
                        return vec![actual.clone()];
                    }
                }
            }
        }
        // A shop entry often carries only the old material name. A sibling
        // definition with baseNode can disambiguate renamed materials.
        if named.is_none() && !name.is_empty() && x.get_raw(m, "baseNode").is_none() {
            let mut candidates = std::collections::BTreeSet::new();
            for other in x.iter_tag("material").filter(|&n| {
                x.get_raw(n, "name") == Some(name) && x.get_raw(n, "baseNode").is_some()
            }) {
                if let Ok(node) =
                    super::placeable::resolve(x, map, x.get_raw(other, "baseNode").unwrap())
                {
                    if let Some(shape) = map.shape_id(node) {
                        if let Some(slot) = self.by_shape.get(&(shape, index)) {
                            candidates.insert(slot.clone());
                        }
                    }
                }
            }
            if candidates.len() == 1 {
                return candidates.into_iter().collect();
            }
        }
        named.cloned().unwrap_or_default()
    }

    pub(super) fn colors(
        &self,
        x: &mut Document,
        scene: &mut Document,
        log: &mut Vec<String>,
    ) -> Result<()> {
        if self.by_shape.is_empty() {
            return Ok(());
        }
        let map = scene::MapDocument::from_document(scene.clone(), None, Default::default());
        let root = x.root();
        if let Some(wheels) = x.find(root, "wheels") {
            if let Some(rim) = x.find(wheels, "rimColor") {
                if let Some(value) = x
                    .child_nodes(rim)
                    .iter()
                    .find_map(|&id| x.text(id))
                    .map(|s| s.trim().to_owned())
                {
                    if !value.contains(' ')
                        && !value.is_empty()
                        && x.find(wheels, "rimMaterial").is_none()
                    {
                        let n = rename(x, rim, "rimMaterial")?;
                        x.set(n, "materialTemplateName", &value);
                    }
                }
            }
            for w in x.iter_tag("additionalWheel").collect::<Vec<_>>() {
                x.remove_attr(w, "hasTireTracks");
                x.remove_attr(w, "hasParticles");
            }
        }
        let mut count = 0;
        for n in x.iter().collect::<Vec<_>>() {
            let tag = x.tag(n);
            if ((tag.starts_with("baseMaterial") || tag.starts_with("designMaterial"))
                && tag.contains("Configuration"))
                || (tag.starts_with("rimColorConfiguration") && x.get_raw(n, "color").is_some())
            {
                let tag = tag.replace("Material", "Color");
                let n = rename(x, n, &tag)?;
                if let Some(layer) = x.get_raw(n, "material").and_then(|v| v.parse().ok()) {
                    if let Some(template) =
                        preset(layer, true).or((layer == 27).then_some("calibratedPaint"))
                    {
                        x.set(n, "materialTemplateName", template);
                        x.remove_attr(n, "material");
                    }
                }
                if let Some(color) = x.get_raw(n, "color").map(str::to_owned) {
                    if matches!(color.split_whitespace().count(), 4 | 5) {
                        x.set(
                            n,
                            "color",
                            &color
                                .split_whitespace()
                                .take(3)
                                .collect::<Vec<_>>()
                                .join(" "),
                        );
                    } else if !color.contains(' ') {
                        x.set(n, "materialTemplateName", &color);
                        x.remove_attr(n, "color");
                    }
                }
            }
        }
        let fixed = x.find(root, "baseMaterial");
        let mut defaults = vec![];
        let mut configured = std::collections::BTreeSet::new();
        let materials = x.iter_tag("material").collect::<Vec<_>>();
        let mut aliases = BTreeMap::new();
        for &m in &materials {
            if let Some(i) = x.get_raw(m, "shaderParameter").and_then(color_index) {
                aliases.insert(m, self.targets(x, &map, m, i, log));
            }
        }
        for m in materials {
            let parent = x.parent(m).unwrap();
            if let Some(index) = x.get_raw(m, "shaderParameter").and_then(color_index) {
                let targets = aliases.remove(&m).unwrap_or_default();
                if targets.is_empty() {
                    log.push(t!("Check – no slot for {:?} colorMat{index}",
                        x.get_raw(m, "name")
                    ));
                    // No matching color tile exists in the converted geometry.
                    // Keep the option but omit its obsolete FS22 binding.
                    if x.children(m).next().is_none()
                        && x.tag(parent).contains("Color")
                        && x.tag(parent).ends_with("Configurations")
                    {
                        x.remove(m)?;
                    }
                    continue;
                }
                // The option names its own colour. Without one it takes the
                // colour of the configuration.
                let color = x.get_raw(m, "color").map(str::trim).filter(|c| !c.is_empty()).map(str::to_owned);
                for slot in targets {
                    configured.insert(slot.clone());
                    if let Some(color) = &color {
                        let raw = self.brand_colors.get(color).unwrap_or(color);
                        let rgb = raw.split_whitespace().take(3).collect::<Vec<_>>();
                        if rgb.len() == 3 && rgb.iter().all(|v| v.parse::<f32>().is_ok_and(f32::is_finite)) {
                            let node = x.create_element_with("material", &[("materialSlotName", &slot)]);
                            let scale = x.create_element_with("colorScale", &[("value", &rgb.join(" "))]);
                            x.append_child(node, scale)?;
                            x.append_child(parent, node)?;
                        } else {
                            set_color(x, parent, &slot, color)?;
                        }
                        count += 1;
                        continue;
                    }
                    let node = x.create_element_with(
                        "material",
                        &[
                            ("materialSlotName", &slot),
                            ("materialTemplateUseColorOnly", "true"),
                        ],
                    );
                    x.append_child(parent, node)?;
                    count += 1;
                }
                x.remove(m)?;
                continue;
            }
            for param in x.children(m).collect::<Vec<_>>() {
                if x.tag(param) != "shaderParameter" {
                    continue;
                }
                let Some(index) = x.get_raw(param, "name").and_then(color_index) else {
                    continue;
                };
                let value = x.get_raw(param, "value").unwrap_or("").to_owned();
                let targets = self.targets(x, &map, m, index, log);
                if Some(parent) == fixed {
                    // Mod-specific brand colors are not FS25 template names. Apply the
                    // default directly to the converted material, keeping shop overrides.
                    let raw = self.brand_colors.get(&value).unwrap_or(&value);
                    let rgb = raw.split_whitespace().take(3).collect::<Vec<_>>();
                    if rgb.len() == 3
                        && rgb
                            .iter()
                            .all(|v| v.parse::<f32>().is_ok_and(f32::is_finite))
                    {
                        for slot in &targets {
                            let Some(mat) = scene
                                .iter_tag("Material")
                                .find(|&n| scene.get_raw(n, "name") == Some(slot))
                            else {
                                continue;
                            };
                            let color = scene
                                .children(mat)
                                .find(|&n| scene.get_raw(n, "name") == Some("colorScale"));
                            if let Some(color) = color {
                                scene.set(color, "value", &rgb.join(" "));
                                log.push(t!("Base color {slot} – {value}"));
                                count += 1;
                            }
                        }
                        if targets.is_empty() {
                            log.push(t!("Check – unused base color {:?} colorMat{index} ({value})",
                                x.get_raw(m, "name")
                            ));
                        }
                        x.remove(param)?;
                        continue;
                    }
                }
                if targets.is_empty() || value.is_empty() || value.contains(' ') {
                    log.push(t!("Check – without template mapping: {:?} colorMat{index} {value}",
                        x.get_raw(m, "name")
                    ));
                    if targets.is_empty() && Some(parent) == fixed {
                        x.remove(param)?;
                    }
                    continue;
                }
                for slot in targets {
                    if Some(parent) == fixed {
                        defaults.push((slot, value.clone()));
                    } else {
                        set_color(x, parent, &slot, &value)?;
                    }
                    count += 1;
                }
                x.remove(param)?;
            }
            if x.children(m).next().is_none()
                && x.get_raw(m, "name").is_some()
                && x.get_raw(m, "materialSlotName").is_none()
                && Some(parent) == fixed
            {
                x.remove(m)?;
            }
        }
        if let Some(fixed) = fixed {
            if x.children(fixed).next().is_none() {
                x.remove(fixed)?;
            }
        }
        defaults.retain(|(slot, _)| !configured.contains(slot));
        if !defaults.is_empty() {
            // Fixed FS22 overrides belong to every design, not to the purchasable color menu.
            let mut options = x
                .find(root, "designConfigurations")
                .map(|group| {
                    x.children(group)
                        .filter(|&n| x.tag(n) == "designConfiguration")
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if options.is_empty() {
                let group = x.create_element("designConfigurations");
                x.append_child(root, group)?;
                let option = x.create_element_with(
                    "designConfiguration",
                    &[("name", "$l10n_configuration_valueDefault")],
                );
                x.append_child(group, option)?;
                options.push(option);
            }
            for option in options {
                for (slot, value) in &defaults {
                    if !x
                        .children(option)
                        .any(|n| x.get_raw(n, "materialSlotName") == Some(slot))
                    {
                        set_color(x, option, slot, value)?;
                    }
                }
            }
        }
        for n in x.iter_tag("configuration").collect::<Vec<_>>() {
            let Some(name) = x.get_raw(n, "name") else {
                continue;
            };
            if !name.starts_with("baseMaterial") && !name.starts_with("designMaterial") {
                continue;
            }
            let new = name.replace("Material", "Color");
            if x.find(root, &format!("{new}Configurations")).is_some() {
                x.set(n, "name", &new);
            }
        }
        if count > 0 {
            log.push(t!("{count} color assignments via materialSlotName"));
        }
        Ok(())
    }
}

fn set_color(x: &mut Document, parent: NodeId, slot: &str, value: &str) -> Result<()> {
    let n = x.create_element_with(
        "material",
        &[
            ("materialSlotName", slot),
            ("materialTemplateName", value),
            ("materialTemplateUseColorOnly", "true"),
        ],
    );
    x.append_child(parent, n)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dry_translation_preserves_islands() {
        let src = [[1.25, 2.25], [0.125, -1.25], [2.5, 0.0], [3.75, 3.0]];
        let mut uv = src;
        dry(&mut uv);
        for ([u, v], [x, y]) in src.into_iter().zip(uv) {
            assert_eq!(u, x);
            assert_eq!(v - y, 3.);
            assert!(y <= 0.);
            assert_eq!(v.rem_euclid(1.), y.rem_euclid(1.));
        }
    }
    #[test]
    fn rotating_tiles_share_the_first_angle() -> Result<()> {
        // FS25 picks rotationAngle[floor(u)]; FS22 turns every tile with one angle.
        for column in 0..8 {
            let u = column as f32;
            let mut mesh = scene::Primitive::Cube.geometry().to_mesh("disc", 1, 7);
            let count = mesh.positions.len();
            mesh.uvs[0] = Some(
                (0..count)
                    .map(|i| [u + [0.25, 0.5, 1.0][i % 3], 1.5])
                    .collect(),
            );
            let before = mesh.uvs[0].clone().unwrap();
            single_angle(&mut mesh);
            for (a, b) in before.iter().zip(mesh.uvs[0].as_ref().unwrap()) {
                assert_eq!(a[1], b[1]);
                assert_eq!((a[0] - b[0]).fract(), 0.0);
                assert!(b[0] < 1.0, "{b:?}");
            }
        }
        // Meshes that already use the first column stay untouched.
        let mut mesh = scene::Primitive::Cube.geometry().to_mesh("disc", 1, 7);
        let uv = vec![[0.5, 2.5]; mesh.positions.len()];
        mesh.uvs[0] = Some(uv.clone());
        single_angle(&mut mesh);
        assert_eq!(mesh.uvs[0], Some(uv));
        assert_eq!(variation("vtxRotate_colorMask"), Some("vtxRotate"));
        for (old, new) in [
            ("tirePressureDeformation_secondUV", "tirePressureDeformation_vmaskUV2"),
            ("motionPath_secondUV_colorMask", "motionPath_vmaskUV2"),
            ("uvScale_colorMask", "uvTransform"),
            ("localCatmullRom_colorMask_uvScale", "localCatmullRom_uvTransform"),
        ] {
            assert_eq!(variation(old), Some(new));
        }
        assert_eq!(variation("staticLight_slide"), Some("staticLight_vertex_slide"));
        Ok(())
    }
    #[test]
    fn uv_scale_pivot_follows_the_tile_shift() -> Result<()> {
        let mut xml = Document::parse(
            r#"<Material><CustomParameter name="uvScale" value="2.5 1.5 0 0.25"/></Material>"#,
        )?;
        let root = xml.root();
        shift_pivot(&mut xml, root, true, 3.0)?;
        assert!(xml.write().contains(r#"value="2.5 1.5 0 -2.75""#));
        Ok(())
    }
    #[test]
    fn tiles_outside_the_grid_are_flagged() {
        assert_eq!(tile([2.5, -0.5]), (Tile::Color(2), true));
        assert_eq!(tile([3.5, 1.5]), (Tile::Detail(11), true));
        // Off-grid UVs snap to the nearest edge column and are reported.
        assert_eq!(tile([8.3, -0.5]), (Tile::Color(7), false));
        assert_eq!(tile([-0.5, -0.5]), (Tile::Color(0), false));
        assert_eq!(tile([-0.5, 1.2]), (Tile::Detail(8), false));
        assert_eq!(tile([9.5, 0.5]), (Tile::Detail(7), false));
    }
    /// Brand switches of the wheel loaders name a colour per material.
    #[test]
    fn material_options_keep_their_color() -> Result<()> {
        let mut slots = Slots::default();
        slots.brand_colors.insert("MOD_YELLOW".into(), "0.799 0.337 0 1".into());
        slots.by_shape.insert((1, 0), "body_color0".into());
        slots.by_name.insert(("body".into(), 0), vec!["body_color0".into()]);
        let option = |color: &str| format!(
            r#"<designConfiguration><material name="body" shaderParameter="colorMat0" color="{color}" materialId="0"/></designConfiguration>"#
        );
        let mut x = Document::parse(&format!(
            "<vehicle><designConfigurations>{}{}{}</designConfigurations></vehicle>",
            option("CLAAS_GREEN1"), option("MOD_YELLOW"), option("0.1 0.2 0.3 0")
        ))?;
        slots.colors(&mut x, &mut Document::parse("<i3D><Scene/></i3D>")?, &mut vec![])?;
        let found = x
            .iter_tag("material")
            .map(|n| {
                let scale = x.find(n, "colorScale").and_then(|c| x.get_raw(c, "value"));
                (x.get_raw(n, "materialTemplateName"), scale)
            })
            .collect::<Vec<_>>();
        assert_eq!(found, [
            (Some("CLAAS_GREEN1"), None),
            (None, Some("0.799 0.337 0")),
            (None, Some("0.1 0.2 0.3")),
        ]);
        Ok(())
    }
    /// FS25 has no decal shader any more, the layer keeps them above the body.
    #[test]
    fn decals_get_a_layer() -> Result<()> {
        let mut x = Document::parse(
            r#"<i3D><Files><File fileId="1" filename="t/logo_decal_diffuse.dds"/></Files><Materials>
            <Material name="bodyDecals_mat" materialId="1" customShaderVariation="Decal"/>
            <Material name="glass" materialId="2" alphaBlending="true" customShaderVariation="Decal"/>
            <Material name="m3" materialId="3" customShaderVariation="Decal_colorMask"><Texture fileId="1"/></Material>
            <Material name="decalBody" materialId="4" customShaderVariation="colorMask"/></Materials>
            <Scene><Shape name="a" materialIds="1"/><Shape name="b" materialIds="2"/><Shape name="c" materialIds="3"/>
            <Shape name="d" materialIds="4"/><Shape name="e" materialIds="1" decalLayer="3"/><Shape name="f" materialIds="1,4"/></Scene></i3D>"#,
        )?;
        decal_layers(&mut x, &mut vec![]);
        let layers = x.iter_tag("Shape").map(|n| x.get_raw(n, "decalLayer")).collect::<Vec<_>>();
        assert_eq!(layers, [Some("1"), None, Some("1"), None, Some("3"), None]);
        Ok(())
    }
    #[test]
    fn material_options_use_slots() -> Result<()> {
        let mut slots = Slots::default();
        slots.by_shape.insert((1, 2), "body_red".into());
        slots
            .by_name
            .insert(("body".into(), 2), vec!["body_red".into()]);
        let mut x = Document::parse(
            r#"<vehicle><baseMaterialConfigurations price="50"><baseMaterialConfiguration color="POETTINGER_RED1"/><material name="body" shaderParameter="colorMat2"/></baseMaterialConfigurations></vehicle>"#,
        )?;
        slots.colors(
            &mut x,
            &mut Document::parse("<i3D><Scene/></i3D>")?,
            &mut vec![],
        )?;
        let text = x.write();
        assert!(
            text.contains("baseColorConfigurations")
                && text.contains("materialSlotName=\"body_red\"")
                && text.contains("materialTemplateName=\"POETTINGER_RED1\"")
        );
        assert!(!text.contains("colorMat"));
        Ok(())
    }
}
