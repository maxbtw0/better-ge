//! Defects FS22 tolerates but FS25 reports or renders wrong.
use super::*;
use std::collections::BTreeSet;

/// Sets the CPU flag on camera shadow boxes and binds vertices with a missing
/// bone to their own shape. FS22 ignored both; FS25 rejects the box and draws
/// the unbound vertices with an undefined matrix.
pub(in super::super) fn meshes(
    xml: &mut Document,
    configs: &[&Document],
    paths: &super::super::PathConfig,
    binary: &Path,
    current: Option<&[u8]>,
    log: &mut Vec<String>,
) -> Result<Option<Vec<u8>>> {
    let map = scene::MapDocument::from_document(xml.clone(), None, paths.clone());
    let mut boxes = BTreeSet::<u32>::new();
    for config in configs {
        for n in config.iter() {
            let Some(link) = config.get_raw(n, "shadowFocusBox") else {
                continue;
            };
            if let Ok(node) = super::super::placeable::resolve(config, &map, link) {
                boxes.extend(xml.get_raw(node, "shapeId").and_then(|v| v.parse::<u32>().ok()));
            }
        }
    }
    let mut skins = BTreeMap::<u32, Vec<NodeId>>::new();
    for n in xml.iter_tag("Shape") {
        if xml.get_raw(n, "skinBindNodeIds").is_some() {
            if let Some(id) = xml.get_raw(n, "shapeId").and_then(|v| v.parse().ok()) {
                skins.entry(id).or_default().push(n);
            }
        }
    }
    if boxes.is_empty() && skins.is_empty() {
        return Ok(None);
    }
    let original;
    let bytes = if let Some(raw) = current {
        raw
    } else {
        original = fs::read(binary)?;
        &original
    };
    let mut shapes = ShapesFile::from_bytes(bytes)?;
    let mut changed = false;
    for id in boxes {
        if let Some(Entity::Mesh(mesh)) = shapes.get_mut(id) {
            if mesh.options & shapes::opt::CPU_MESH == 0 {
                mesh.options |= shapes::opt::CPU_MESH;
                changed = true;
                log.push(format!("Schattenbox {} als CPU-Mesh markiert", mesh.name));
            }
        }
    }
    for (id, nodes) in skins {
        let Some(Entity::Mesh(mesh)) = shapes.get_mut(id) else {
            continue;
        };
        let Some(Skin::Weighted { weights, bone_indices }) = &mut mesh.skin else {
            continue;
        };
        let bindings = |n| {
            xml.get_raw(n, "skinBindNodeIds")
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
        };
        let count = bindings(nodes[0]).len();
        let missing = weights
            .iter()
            .zip(bone_indices.iter())
            .filter(|(w, b)| w.iter().zip(*b).any(|(&w, &b)| w > 0.0 && b as usize >= count))
            .count();
        if missing == 0 {
            continue;
        }
        if count > 255 || nodes.iter().any(|&n| bindings(n).len() != count) {
            log.push(format!(
                "Prüfen – {} · {missing} Vertices ohne gültigen Knochen",
                mesh.name
            ));
            continue;
        }
        for (w, b) in weights.iter().zip(bone_indices.iter_mut()) {
            for (w, b) in w.iter().zip(b) {
                if *b as usize >= count {
                    *b = if *w > 0.0 { count as u8 } else { 0 };
                }
            }
        }
        for n in nodes {
            let own = xml.get_raw(n, "nodeId").ok_or("nodeId fehlt")?.to_owned();
            let mut list = xml.get_raw(n, "skinBindNodeIds").unwrap_or("").trim().to_owned();
            list.push(' ');
            list.push_str(&own);
            xml.set(n, "skinBindNodeIds", &list);
        }
        changed = true;
        log.push(format!(
            "{} · {missing} Vertices ohne gültigen Knochen am eigenen Shape befestigt",
            mesh.name
        ));
    }
    Ok(if changed { Some(shapes.to_bytes()?) } else { None })
}

/// Static lights need a shader with a light control. Entries for plain shapes
/// or light sources had no effect in FS22 either, FS25 reports each of them.
pub(in super::super) fn inert_lights(
    config: &mut Document,
    xml: &Document,
    paths: &super::super::PathConfig,
    log: &mut Vec<String>,
) -> Result<()> {
    let Some(lights) = config.find(config.root(), "lights") else {
        return Ok(());
    };
    let map = scene::MapDocument::from_document(xml.clone(), None, paths.clone());
    let controllable = |id: &str| {
        let Some(m) = xml
            .iter_tag("Material")
            .find(|&m| xml.get_raw(m, "materialId") == Some(id))
        else {
            return true;
        };
        let Some(shader) = xml.get_raw(m, "customShaderId") else {
            return false;
        };
        let vehicle = xml.iter_tag("File").any(|f| {
            xml.get_raw(f, "fileId") == Some(shader)
                && xml
                    .get_raw(f, "filename")
                    .is_some_and(|v| v.to_ascii_lowercase().ends_with("/vehicleshader.xml"))
        });
        !vehicle
            || xml
                .get_raw(m, "customShaderVariation")
                .is_some_and(|v| v.starts_with("staticLight"))
    };
    let mut removed = vec![];
    for group in config.children(lights).collect::<Vec<_>>() {
        if !matches!(
            config.tag(group),
            "defaultLights" | "brakeLights" | "reverseLights" | "turnLights" | "topLights" | "bottomLights" | "dayTimeLights"
        ) {
            continue;
        }
        for n in config.children(group).collect::<Vec<_>>() {
            if config.children(n).next().is_some() {
                continue;
            }
            let Some(link) = config.get_raw(n, "shaderNode").or(config.get_raw(n, "node")) else {
                continue;
            };
            let Ok(node) = super::super::placeable::resolve(config, &map, link) else {
                continue;
            };
            let inert = xml.tag(node) == "Light"
                || xml.tag(node) == "Shape"
                    && xml
                        .get_raw(node, "materialIds")
                        .is_some_and(|ids| !i3dxml::id_list(ids).flatten().any(|id| controllable(&id.to_string())));
            if inert {
                removed.push(link.to_owned());
                config.remove(n)?;
            }
        }
    }
    if !removed.is_empty() {
        log.push(format!(
            "{} wirkungslose Lichteinträge entfernt – {}",
            removed.len(),
            removed.join(", ")
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unbound_vertices_stay_with_their_shape() -> Result<()> {
        let mut mesh = scene::Primitive::Cube.geometry().to_mesh("cushion", 1, 7);
        let count = mesh.positions.len();
        mesh.skin = Some(Skin::Weighted {
            weights: vec![[0.5, 0.5, 0.0, 0.0]; count],
            bone_indices: (0..count)
                .map(|i| if i == 0 { [2, 3, 9, 0] } else { [0, 1, 0, 0] })
                .collect(),
        });
        mesh.sync_options();
        let bytes = ShapesFile { version: 7, seed: 1, entities: vec![Entity::Mesh(mesh)] }.to_bytes()?;
        let mut xml = Document::parse(
            r#"<i3D><Scene><TransformGroup name="a" nodeId="5"/><TransformGroup name="b" nodeId="6"/><Shape name="s" shapeId="1" nodeId="7" skinBindNodeIds="5 6"/></Scene></i3D>"#,
        )?;
        let config = Document::parse(
            r#"<vehicle><camera shadowFocusBox="2>"/></vehicle>"#,
        )?;
        let mut log = vec![];
        let run = |xml: &mut Document, bytes: &[u8], log: &mut Vec<String>| {
            meshes(xml, &[&config], &Default::default(), Path::new(""), Some(bytes), log)
        };
        let fixed = run(&mut xml, &bytes, &mut log)?.unwrap();
        assert!(xml.write().contains(r#"skinBindNodeIds="5 6 7""#));
        let shapes = ShapesFile::from_bytes(&fixed)?;
        let mesh = shapes.mesh(1).unwrap();
        assert!(mesh.options & shapes::opt::CPU_MESH != 0);
        let Some(Skin::Weighted { bone_indices, .. }) = &mesh.skin else {
            panic!()
        };
        assert_eq!(bone_indices[0], [2, 2, 0, 0]);
        assert_eq!(bone_indices[1], [0, 1, 0, 0]);
        // A repaired file needs no second pass.
        assert!(run(&mut xml, &fixed, &mut log)?.is_none());
        Ok(())
    }
}
