//! Functions FS25 vehicles have by default and FS22 mods could not define, plus
//! settings that moved to another place. Rules follow the FS25 SDK and schemas.
use super::*;
use i3dxml::NodeId;
use scene::glam::Vec3;
type Ask<'a> = Option<&'a Asker>;

/// In the SDK list `vehicleTypes.xml` every road vehicle with the first
/// specialization also has the others. Missing tireTracks stop the game loop.
const COMPANIONS: [(&str, &[&str]); 3] = [
    ("wheels", &["tireTracks"]),
    ("aiDrivable", &["aiAutomaticSteering", "aiModeSelection"]),
    ("woodHarvester", &["automaticArmControlHarvester"]),
];

pub(super) fn vehicle_types(meta: &mut Document, log: &mut Vec<String>) {
    let types = meta
        .iter_tag("type")
        .filter(|&t| meta.parent(t).is_some_and(|p| meta.tag(p) == "vehicleTypes"))
        .collect::<Vec<_>>();
    let own = |meta: &Document, t| {
        meta.children(t)
            .filter(|&n| meta.tag(n) == "specialization")
            .filter_map(|n| Some((meta.get_raw(n, "name")?.to_owned(), n)))
            .collect::<Vec<_>>()
    };
    for &ty in &types {
        // Specializations of the mod's own parent types count as present.
        let mut known = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut current = Some(ty);
        while let Some(t) = current.filter(|&t| seen.insert(t)) {
            known.extend(own(meta, t).into_iter().map(|(name, _)| name));
            let parent = meta.get_raw(t, "parent");
            current = types.iter().copied().find(|&t| parent.is_some() && meta.get_raw(t, "name") == parent);
        }
        for (key, partners) in COMPANIONS {
            let Some((_, mut last)) = own(meta, ty).into_iter().find(|(name, _)| name == key) else {
                continue;
            };
            for &name in partners.iter().filter(|p| !known.contains(**p)) {
                let node = meta.create_element_with("specialization", &[("name", name)]);
                let pos = meta.children(ty).position(|n| n == last).map_or(0, |i| i + 1);
                if meta.insert_child(ty, pos, node).is_ok() {
                    last = node;
                    log.push(format!(
                        "Fahrzeugtyp {} · {name} ergänzt",
                        meta.get_raw(ty, "name").unwrap_or("?")
                    ));
                }
            }
        }
    }
}

/// The FS22 platinum feature is part of the base game in FS25.
pub(super) fn tree_arm(config: &mut Document, log: &mut Vec<String>) -> Result<()> {
    if config.iter_tag("automaticArmControlHarvester").next().is_some() {
        return Ok(());
    }
    for n in config.iter_tag("treeAutomaticArmControl").collect::<Vec<_>>() {
        let direct = config.get_raw(n, "requiresEasyArmControl") == Some("false");
        let arm = vehicle::rename(config, n, "automaticArmControlHarvester")?;
        // Cranes without the easy control aim with the joint above the head
        // (John Deere 1270G). Without it FS25 stops beside the tree.
        let align = config.find(arm, "xAlignment").filter(|&a| {
            direct && config.get_raw(a, "referenceNode").is_none() && config.get_raw(a, "offset").is_none()
        });
        let joint = config
            .iter_tag("cutNode")
            .find_map(|c| config.get_raw(c, "releasedComponentJoint2Index")?.parse::<usize>().ok())
            .and_then(|i| config.iter_tag("joint").nth(i.checked_sub(1)?))
            .and_then(|j| config.get_raw(j, "node").map(str::to_owned));
        if let (Some(align), Some(joint)) = (align, joint) {
            config.set(align, "referenceNode", &joint);
            log.push(format!("Baumausrichtung zielt mit dem Kopfgelenk {joint}"));
        }
        log.push("Automatische Baumausrichtung übernommen".into());
    }
    Ok(())
}

/// FS25 no longer reads objectChange below connectionHoseConfiguration.
pub(super) fn hoses(
    config: &mut Document,
    scene: &mut Document,
    paths: &PathConfig,
    log: &mut Vec<String>,
) -> Result<()> {
    let view = scene::MapDocument::from_document(scene.clone(), None, paths.clone());
    let pipes = config
        .iter_tag("toolConnectorHose")
        .filter_map(|n| config.get(n, "mountingNode"))
        .filter_map(|v| placeable::resolve(config, &view, &v).ok())
        .collect::<BTreeSet<_>>();
    let mut hidden = BTreeSet::new();
    let mut moved = 0;
    for group in config.iter_tag("connectionHoseConfigurations").collect::<Vec<_>>() {
        let options = config
            .children(group)
            .filter(|&n| config.tag(n) == "connectionHoseConfiguration")
            .collect::<Vec<_>>();
        for (i, option) in options.into_iter().enumerate() {
            let id = (i + 1).to_string();
            let users = config
                .iter()
                .filter(|&n| config.get_raw(n, "connectionHoseConfigId") == Some(id.as_str()))
                .collect::<Vec<_>>();
            let changes = config
                .children(option)
                .filter(|&n| config.tag(n) == "objectChange")
                .collect::<Vec<_>>();
            for change in changes {
                let node = config
                    .get(change, "node")
                    .and_then(|v| placeable::resolve(config, &view, &v).ok());
                // The game shows a pipe itself once tools need it at both ends.
                if let Some(node) = node.filter(|n| {
                    pipes.contains(n) && config.get_raw(change, "visibilityActive") == Some("false")
                }) {
                    scene.set(node, "visibility", "false");
                    hidden.insert(node);
                    config.remove(change)?;
                } else if users.is_empty() {
                    log.push(format!(
                        "Prüfen – Umschaltung von {} in Schlauch-Konfiguration {id} wirkt in FS25 nicht",
                        config.get_raw(change, "node").unwrap_or("?")
                    ));
                } else {
                    let source = config.clone();
                    for &user in &users {
                        let copy = config.copy_subtree(&source, change)?;
                        config.append_child(user, copy)?;
                    }
                    config.remove(change)?;
                    moved += 1;
                }
            }
        }
    }
    if !hidden.is_empty() {
        log.push(format!("{} Schlauchführungen erscheinen nur noch bei Bedarf", hidden.len()));
    }
    if moved > 0 {
        log.push(format!("{moved} Umschaltungen aus Schlauch- in Anbau-Konfigurationen verschoben"));
    }
    Ok(())
}

/// FS22 lets a lamp flash through its UVs alone. FS25 sets the light type of a
/// beacon from `multiBlink` and shows it steady without that. The result maps
/// the lamp scene to its pulse for [`pulse`].
pub(super) fn strobes(
    xml: &mut Document,
    root: &Path,
    pulses: &mut BTreeMap<PathBuf, String>,
    log: &mut Vec<String>,
) -> Result<()> {
    let Some(name) = xml
        .find(xml.root(), "filename")
        .and_then(|n| xml.element_text(n))
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.starts_with('$'))
    else {
        return Ok(());
    };
    let Ok(file) = local(root, &name) else {
        return Ok(());
    };
    let scene = Document::load(&file)?;
    let Some(binary) = scene
        .iter_tag("Shapes")
        .next()
        .and_then(|n| scene.get(n, "externalShapesFile"))
        .map(|v| file.with_file_name(v.as_ref()))
        .filter(|p| p.is_file())
    else {
        return Ok(());
    };
    let shapes = shapes::ShapesFile::from_bytes(&fs::read(binary)?)?;
    let view = scene::MapDocument::from_document(scene.clone(), None, Default::default());
    for n in xml.iter_tag("staticLight").collect::<Vec<_>>() {
        if xml.get_raw(n, "multiBlink") == Some("true") {
            continue;
        }
        let Some(node) = xml.get(n, "node").and_then(|v| placeable::resolve(xml, &view, &v).ok()) else {
            continue;
        };
        let mesh = view.shape_id(node).and_then(|id| shapes.mesh(id));
        let Some(params) = mesh.and_then(|m| vehicle::flash(&scene, node, m)) else {
            continue;
        };
        xml.set(n, "multiBlink", "true");
        xml.set(n, "multiBlinkParameters", &params);
        log.push(format!("Blitzleuchte {name} · Takt {params}"));
        blink_variation(xml, n)?;
        pulses.insert(file.strip_prefix(root.canonicalize()?).unwrap_or(&file).to_owned(), params);
    }
    Ok(())
}

/// Flashing lamps of the game and of working mods are `BLINK` variations.
fn blink_variation(xml: &mut Document, lamp: NodeId) -> Result<()> {
    let root = xml.root();
    let parent = xml.parent(lamp).unwrap_or(root);
    let variation = if xml.tag(parent) == "variation" {
        parent
    } else {
        let group = xml.create_element("variations");
        xml.append_child(root, group)?;
        let variation = xml.create_element("variation");
        xml.append_child(group, variation)?;
        for n in xml.children(root).collect::<Vec<_>>() {
            if matches!(xml.tag(n), "staticLight" | "realLight" | "device") {
                xml.detach(n)?;
                xml.append_child(variation, n)?;
            }
        }
        variation
    };
    xml.set(variation, "name", "BLINK");
    // The lamp hangs outside the rotating part.
    xml.remove_attr(variation, "rootNode");
    for n in xml.children(variation).collect::<Vec<_>>() {
        match xml.tag(n) {
            "rotator" => xml.remove(n)?,
            "device" => {
                xml.set(n, "mode", "DOUBLE_BLINK_TRIPLE_WAIT");
                xml.set(n, "rpm", "100");
            }
            _ => {}
        }
    }
    Ok(())
}

/// Gives the FS22 material of a flashing lamp the same pulse as its XML.
pub(super) fn pulse(scene: &mut Document, params: &str) -> Result<()> {
    for m in scene.iter_tag("Material").collect::<Vec<_>>() {
        if scene.get_raw(m, "customShaderVariation") != Some("staticLight") {
            continue;
        }
        let offset = scene.children(m).find(|&n| scene.get_raw(n, "name") == Some("blinkOffset"));
        let Some(n) = offset else { continue };
        scene.set(n, "value", params);
        scene.set(m, "customShaderVariation", "staticLight_multiBlink");
    }
    Ok(())
}

/// Bodies of a plough follow each other diagonally. Subsoilers, spaders and
/// mulchers that use the plough function work a plain rectangle.
fn staggered([start, width, height]: [Vec3; 3]) -> bool {
    let (w, h) = (width - start, height - start);
    w.z.abs() > 0.2 * w.length() && h.truncate().length() > 0.2 * h.length()
}

/// FS25 ploughs leave an open furrow behind the last body (`plowShare` area).
pub(super) fn plow_share(
    config: &mut Document,
    scene: &mut Document,
    paths: &PathConfig,
    ask: Ask,
    log: &mut Vec<String>,
) -> Result<()> {
    let function = |c: &Document, n| c.get_raw(n, "functionName").map(str::to_owned);
    if config.find(config.root(), "plow").is_none()
        || config
            .iter_tag("workArea")
            .any(|n| function(config, n).as_deref() == Some("processPlowShareArea"))
    {
        return Ok(());
    }
    let view = scene::MapDocument::from_document(scene.clone(), None, paths.clone());
    // Only the last body of each configuration leaves the furrow open.
    let mut last = BTreeMap::new();
    for n in config.iter_tag("workArea") {
        if function(config, n).as_deref() != Some("processPlowArea") {
            continue;
        }
        let Some(area) = config.find(n, "area") else { continue };
        let node = |key| {
            let v = config.get(area, key)?;
            placeable::resolve(config, &view, &v).ok()
        };
        let (Some(s), Some(w), Some(h)) = (node("startNode"), node("widthNode"), node("heightNode")) else {
            continue;
        };
        let point = |n| view.world_matrix(n).map(|m| m.w_axis.truncate());
        let (Some(a), Some(b), Some(c)) = (point(s), point(w), point(h)) else { continue };
        let rear = last.entry(config.parent(n)).or_insert((n, h, [a, b, c]));
        if c.z < rear.2[2].z {
            *rear = (n, h, [a, b, c]);
        }
    }
    if last.is_empty() {
        return Ok(());
    }
    let turns = config
        .iter_tag("rotationPart")
        .any(|n| config.attrs(n).next().is_some());
    if !(turns && last.values().all(|(_, _, p)| staggered(*p))) {
        let yes = decisions::select(
            ask,
            "Pflugfurche ergänzen?".into(),
            "Das Gerät nutzt die Pflugfunktion, sieht aber nicht eindeutig wie ein Pflug aus \
             (z. B. Tiefenlockerer). FS25-Pflüge hinterlassen hinter dem letzten Körper eine offene Furche."
                .into(),
            vec![Answer::new("Furche ergänzen", "Richtig für Pflüge. Die Furche liegt hinter dem letzten Körper.")],
            Answer::new("Keine Furche", "Richtig für Tiefenlockerer und ähnliche Geräte."),
            None,
        )?;
        if yes.is_none() {
            log.push("Prüfen – Gerät nutzt die Pflugfunktion, Pflugfurche nicht ergänzt (Bauform nicht eindeutig)".into());
            return Ok(());
        }
    }
    let mut next = scene
        .iter()
        .filter_map(|n| scene.get_raw(n, "nodeId")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    // Configurations often share the nodes of one area.
    let mut created = BTreeMap::new();
    let mut areas = vec![];
    for (area, end, [start, width, height]) in last.into_values() {
        let side = width - start;
        let key = (end, [start, width].map(|p| p.to_array().map(f32::to_bits)));
        if let std::collections::btree_map::Entry::Vacant(slot) = created.entry(key) {
            // Versions with more bodies move this node, the furrow follows it.
            let inverse = view.world_matrix(end).unwrap_or_default().inverse();
            // Base-game ploughs open 0.54 to 0.9 m across and 0.7 to 0.8 m along the
            // driving direction. Narrower areas miss the ground raster.
            let flat = side * Vec3::new(1.0, 1.0, 0.0);
            let across = flat.length().clamp(0.54, 0.8);
            let edge = flat.normalize_or(Vec3::X) * across + Vec3::Z * side.z.clamp(-0.9 * across, 0.9 * across);
            let points = [
                ("plowShareStart", height),
                ("plowShareWidth", height + edge),
                ("plowShareHeight", height - Vec3::Z * 0.8),
            ];
            let mut nodes = vec![];
            for (name, world) in points {
                next = next.checked_add(1).ok_or("Keine freie ID")?;
                let p = inverse.transform_point3(world);
                let node = scene.create_element("TransformGroup");
                scene.set(node, "name", name);
                scene.set(node, "translation", &format!("{:.4} {:.4} {:.4}", p.x, p.y, p.z));
                scene.set(node, "nodeId", &next.to_string());
                scene.append_child(end, node)?;
                nodes.push(node);
            }
            slot.insert(nodes);
        }
        areas.push((area, key));
    }
    let view = scene::MapDocument::from_document(scene.clone(), None, paths.clone());
    let source = config.clone();
    for (area, key) in &areas {
        let copy = config.copy_subtree(&source, *area)?;
        config.set(copy, "type", "plowShare");
        config.set(copy, "functionName", "processPlowShareArea");
        let nodes = config.find(copy, "area").ok_or("Arbeitsfläche fehlt")?;
        for (attr, &node) in ["startNode", "widthNode", "heightNode"].into_iter().zip(&created[key]) {
            config.set(nodes, attr, &view.index_path(node).ok_or("Furchenknoten ohne Pfad")?);
        }
        let parent = config.parent(*area).ok_or("Arbeitsfläche ohne Gruppe")?;
        let pos = config.children(parent).position(|n| n == *area).map_or(0, |i| i + 1);
        config.insert_child(parent, pos, copy)?;
    }
    log.push(format!(
        "Pflugfurche für {} Arbeitsflächen ergänzt. Lage bei Bedarf an den Knoten plowShareStart/Width/Height anpassen",
        areas.len()
    ));
    Ok(())
}

/// FS25 fits lower links to the width of the tool with one node per side. FS22
/// models move both links as one mesh, so they keep their width.
pub(super) fn lower_links(config: &Document, log: &mut Vec<String>) {
    let fixed = config
        .iter_tag("bottomArm")
        .filter(|&n| config.parent(n).is_some_and(|p| config.find(p, "topArm").is_some()))
        .filter(|&n| config.find(n, "armLeft").is_none())
        .count();
    if fixed > 0 {
        log.push(format!(
            "{fixed} Unterlenker behalten ihre Breite, links und rechts sind im Modell nicht getrennt hinterlegt"
        ));
    }
}

/// Colour names FS25 no longer has are written as values. One element stays
/// one element, the rest of the material comes from the I3D.
pub(super) fn color_scales(config: &mut Document, colors: &BTreeMap<String, String>) -> Result<()> {
    for n in config.iter_tag("material").collect::<Vec<_>>() {
        if config.get_raw(n, "materialTemplateUseColorOnly") != Some("true") {
            continue;
        }
        let Some(rgb) = config.get_raw(n, "materialTemplateName").and_then(|k| colors.get(k)) else {
            continue;
        };
        config.remove_attr(n, "materialTemplateName");
        config.remove_attr(n, "materialTemplateUseColorOnly");
        let scale = config.create_element_with("colorScale", &[("value", rgb)]);
        config.append_child(n, scale)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::references::tests::temp_dir;

    /// The document without the line breaks of inserted elements.
    fn flat(xml: &Document) -> String {
        xml.write().lines().map(str::trim).collect()
    }

    fn parse(xml: &str) -> Document {
        Document::parse(xml).unwrap()
    }

    /// Without tireTracks the wheels of a mod's own type break the game loop.
    #[test]
    fn own_vehicle_types_get_their_fs25_companions() {
        let mut meta = parse(
            r#"<modDesc><vehicleTypes>
            <type name="a" parent="base"><specialization name="wheels"/><specialization name="aiDrivable"/><specialization name="woodHarvester"/></type>
            <type name="b" parent="a"><specialization name="wheels"/></type>
            <type name="c" parent="base"><specialization name="wheels"/><specialization name="tireTracks"/></type>
            <type name="d" parent="woodHarvester"/></vehicleTypes></modDesc>"#,
        );
        vehicle_types(&mut meta, &mut vec![]);
        let types = meta
            .iter_tag("type")
            .map(|t| meta.children(t).map(|n| meta.get_raw(n, "name").unwrap()).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        assert_eq!(types[0], [
            "wheels", "tireTracks", "aiDrivable", "aiAutomaticSteering", "aiModeSelection",
            "woodHarvester", "automaticArmControlHarvester",
        ]);
        assert_eq!(types[1], ["wheels"]);
        assert_eq!(types[2], ["wheels", "tireTracks"]);
        assert!(types[3].is_empty());
    }

    #[test]
    fn tree_control_uses_the_fs25_name() -> Result<()> {
        let mut xml = parse(
            r#"<vehicle><treeAutomaticArmControl foldMinLimit="0"><xAlignment movingToolNode="a"/></treeAutomaticArmControl></vehicle>"#,
        );
        tree_arm(&mut xml, &mut vec![])?;
        assert_eq!(
            flat(&xml),
            r#"<vehicle><automaticArmControlHarvester foldMinLimit="0"><xAlignment movingToolNode="a"/></automaticArmControlHarvester></vehicle>"#
        );
        Ok(())
    }

    /// FS25 ignores objectChange in connectionHoseConfiguration.
    #[test]
    fn hose_pipes_stay_hidden() -> Result<()> {
        let mut xml = parse(
            r#"<vehicle><attacherJoints><attacherJointConfigurations><attacherJointConfiguration connectionHoseConfigId="1"/><attacherJointConfiguration connectionHoseConfigId="2"/></attacherJointConfigurations></attacherJoints>
            <connectionHoses><connectionHoseConfigurations>
            <connectionHoseConfiguration><toolConnectorHose mountingNode="pipe"/></connectionHoseConfiguration>
            <connectionHoseConfiguration><objectChange node="pipe" visibilityActive="false"/><objectChange node="cap" visibilityActive="true"/></connectionHoseConfiguration>
            </connectionHoseConfigurations></connectionHoses>
            <i3dMappings><i3dMapping id="pipe" node="0>0"/><i3dMapping id="cap" node="0>1"/></i3dMappings></vehicle>"#,
        );
        let mut scene = parse(
            r#"<i3D><Scene><Shape name="body" nodeId="1"><Shape name="pipe" nodeId="2"/><Shape name="cap" nodeId="3"/></Shape></Scene></i3D>"#,
        );
        hoses(&mut xml, &mut scene, &PathConfig::default(), &mut vec![])?;
        let hidden = scene.iter_tag("Shape").map(|n| scene.get_raw(n, "visibility")).collect::<Vec<_>>();
        assert_eq!(hidden, [None, Some("false"), None]);
        let changes = xml.iter_tag("objectChange").collect::<Vec<_>>();
        assert_eq!(changes.len(), 1);
        let parent = xml.parent(changes[0]).unwrap();
        assert_eq!(xml.get_raw(changes[0], "node"), Some("cap"));
        assert_eq!(xml.get_raw(parent, "connectionHoseConfigId"), Some("2"));
        Ok(())
    }

    /// FS22 blinks where V lies below -1, FS25 only when the lamp asks for it.
    #[test]
    fn strobes_flash_again() -> Result<()> {
        let dir = temp_dir("strobes");
        for (name, v, speed) in [("flash", -1.5, 5), ("steady", -0.5, 5), ("flash", -1.5, 3)] {
            let mut mesh = scene::Primitive::Cube.geometry().to_mesh("lamp", 1, 7);
            mesh.uvs[0] = Some(vec![[1.5, v]; mesh.positions.len()]);
            let file = shapes::ShapesFile { version: 7, seed: 1, entities: vec![shapes::Entity::Mesh(mesh)] };
            fs::write(dir.join(format!("{name}.i3d.shapes")), file.to_bytes()?)?;
            fs::write(
                dir.join(format!("{name}.i3d")),
                format!(r#"<i3D><Materials><Material name="m" materialId="1" customShaderVariation="staticLight"><CustomParameter name="blinkOffset" value="0 0 {speed} 0"/></Material></Materials><Shapes externalShapesFile="{name}.i3d.shapes"/><Scene><TransformGroup nodeId="1"><Shape shapeId="1" nodeId="2" materialIds="1"/></TransformGroup></Scene></i3D>"#),
            )?;
            let mut xml = parse(&format!(
                r#"<beaconLight><filename>{name}.i3d</filename><rootNode node="0>"/><variations><variation name="ROTATE" rootNode="0>0|0"><staticLight node="0>0" intensity="200"/><rotator node="0>0|0"/></variation></variations></beaconLight>"#
            ));
            let mut pulses = BTreeMap::new();
            strobes(&mut xml, &dir, &mut pulses, &mut vec![])?;
            assert_eq!(pulses.len(), usize::from(name == "flash"));
            if let Some(params) = pulses.get(Path::new("flash.i3d")) {
                let mut scene = Document::load(dir.join("flash.i3d"))?;
                pulse(&mut scene, params)?;
                let m = scene.iter_tag("Material").next().unwrap();
                assert_eq!(scene.get_raw(m, "customShaderVariation"), Some("staticLight_multiBlink"));
                assert!(scene.write().contains(r#"name="blinkOffset" value="2 5 50 0""#));
            }
            let n = xml.iter_tag("staticLight").next().unwrap();
            assert_eq!(xml.get_raw(n, "multiBlink"), (name == "flash").then_some("true"));
            // Two short pulses and a long pause like the lamps of the game. The
            // FS22 pulse is lit for more than half of the time. Lamps with another
            // FS22 speed keep in step, on the MAN two of them share one place.
            assert_eq!(
                xml.get_raw(n, "multiBlinkParameters"),
                (name == "flash").then_some("2 5 50 0")
            );
            let variation = xml.parent(n).unwrap();
            assert_eq!(xml.get_raw(variation, "name"), Some(if name == "flash" { "BLINK" } else { "ROTATE" }));
            assert_eq!(xml.iter_tag("rotator").count(), usize::from(name == "steady"));
        }
        Ok(())
    }

    /// The Rottne grabbed beside the tree, the John Deere 1270G with the same
    /// crane names the joint above the head.
    #[test]
    fn tree_control_aims_with_the_head() -> Result<()> {
        let convert = |arm: &str, align: &str| -> Result<Option<String>> {
            let mut xml = parse(&format!(
                r#"<vehicle><base><components><joint node="a"/><joint node="hang"/></components></base><woodHarvester><cutNode node="c" releasedComponentJointIndex="1" releasedComponentJoint2Index="2"/></woodHarvester><treeAutomaticArmControl{arm}><xAlignment movingToolNode="y"{align}/></treeAutomaticArmControl></vehicle>"#
            ));
            tree_arm(&mut xml, &mut vec![])?;
            let n = xml.iter_tag("xAlignment").next().unwrap();
            Ok(xml.get_raw(n, "referenceNode").map(str::to_owned))
        };
        let direct = r#" requiresEasyArmControl="false""#;
        assert_eq!(convert(direct, "")?.as_deref(), Some("hang"));
        assert_eq!(convert(direct, r#" offset="0.1""#)?, None);
        assert_eq!(convert("", "")?, None);
        Ok(())
    }

    fn plow(area: [[f32; 3]; 3], extra: &str) -> (Document, Document) {
        let [a, b, c] = area.map(|p| format!("{} {} {}", p[0], p[1], p[2]));
        (
            parse(&format!(
                r#"<vehicle type="plow"><storeData><category>plows</category></storeData><workAreas><workArea type="plow" functionName="processPlowArea"><area startNode="0>0|0" widthNode="0>0|1" heightNode="0>0|2"/><groundReferenceNode index="1"/></workArea></workAreas>{extra}</vehicle>"#
            )),
            parse(&format!(
                r#"<i3D><Scene><TransformGroup name="p" nodeId="1"><TransformGroup name="turn" translation="0 0 1" rotation="0 0 90" nodeId="2"><TransformGroup name="s" translation="{a}" nodeId="3"/><TransformGroup name="w" translation="{b}" nodeId="4"/><TransformGroup name="h" translation="{c}" nodeId="5"/></TransformGroup></TransformGroup></Scene></i3D>"#
            )),
        )
    }

    /// The furrow starts where the last body ends, like on the FS25 ploughs.
    #[test]
    fn ploughs_leave_a_furrow() -> Result<()> {
        let staggered = [[-0.36, 0.84, 1.18], [-0.9, 0.84, -0.11], [1.02, 0.84, -0.82]];
        let turn = r#"<plow><rotationPart turnAnimationName="rotatePlow"/></plow>"#;
        let (mut xml, mut scene) = plow(staggered, turn);
        plow_share(&mut xml, &mut scene, &PathConfig::default(), None, &mut vec![])?;
        let areas = xml.iter_tag("workArea").collect::<Vec<_>>();
        assert_eq!(areas.len(), 2);
        assert_eq!(xml.get_raw(areas[1], "type"), Some("plowShare"));
        assert_eq!(xml.get_raw(areas[1], "functionName"), Some("processPlowShareArea"));
        assert!(xml.find(areas[1], "groundReferenceNode").is_some());
        let view = scene::MapDocument::from_document(scene.clone(), None, PathConfig::default());
        let point = |k: &str| {
            let area = xml.find(areas[1], "area").unwrap();
            let n = view.node_by_index_path(&xml.get(area, k).unwrap()).unwrap();
            view.world_matrix(n).unwrap().w_axis.truncate()
        };
        let (start, width, height) = (point("startNode"), point("widthNode"), point("heightNode"));
        // World position of the height node: turned by 90 degrees and moved by 1.
        assert!((start - scene::glam::Vec3::new(-0.84, 1.02, 0.18)).length() < 1e-3, "{start}");
        assert!((width - start).length() > 0.5 && (width - start).z < 0.0, "{width}");
        assert!((height - start - scene::glam::Vec3::new(0.0, 0.0, -0.8)).length() < 1e-3, "{height}");
        // The game's ploughs open 0.54 to 0.72 m across the driving direction.
        let across = (width - start) * Vec3::new(1.0, 1.0, 0.0);
        assert!((0.5..0.75).contains(&across.length()), "{across}");
        // The four-furrow version of the Servo 25 moves the last node of the area.
        let area = xml.find(areas[0], "area").unwrap();
        let mut moved = scene.clone();
        let end = view.node_by_index_path(&xml.get(area, "heightNode").unwrap()).unwrap();
        moved.set(end, "translation", "1.3 0.84 -1.9");
        let after = scene::MapDocument::from_document(moved, None, PathConfig::default());
        let share = xml.find(areas[1], "area").unwrap();
        for (key, old) in [("startNode", start), ("widthNode", width), ("heightNode", height)] {
            let n = after.node_by_index_path(&xml.get(share, key).unwrap()).unwrap();
            let way = after.world_matrix(n).unwrap().w_axis.truncate() - old;
            assert!((way - Vec3::new(0.0, 0.28, -1.08)).length() < 1e-3, "{key} {way}");
        }
        // A second run finds the furrow of the first.
        plow_share(&mut xml, &mut scene, &PathConfig::default(), None, &mut vec![])?;
        assert_eq!(xml.iter_tag("workArea").count(), 2);

        // Subsoilers and mulchers work a plain rectangle, they are only reported.
        let block = [[1.5, 0.0, 0.5], [-1.5, 0.0, 0.5], [1.5, 0.0, 0.0]];
        let (mut xml, mut scene) = plow(block, "<plow/>");
        let mut log = vec![];
        plow_share(&mut xml, &mut scene, &PathConfig::default(), None, &mut log)?;
        assert_eq!(xml.iter_tag("workArea").count(), 1);
        assert!(log.iter().any(|l| l.starts_with("Prüfen – ")), "{log:?}");
        Ok(())
    }

    #[test]
    fn fixed_lower_links_are_reported() {
        let xml = parse(
            "<vehicle><attacherJoint><bottomArm/><topArm/></attacherJoint><attacherJoint><bottomArm/></attacherJoint><attacherJoint><bottomArm><armLeft/></bottomArm><topArm/></attacherJoint></vehicle>",
        );
        let mut log = vec![];
        lower_links(&xml, &mut log);
        assert!(log.len() == 1 && log[0].starts_with("1 Unterlenker"), "{log:?}");
    }

    #[test]
    fn colors_missing_in_fs25_become_values() -> Result<()> {
        let mut xml = parse(
            r#"<vehicle><designConfiguration><material materialSlotName="s" materialTemplateName="OLD" materialTemplateUseColorOnly="true"/><material materialSlotName="t" materialTemplateName="NEW" materialTemplateUseColorOnly="true"/></designConfiguration></vehicle>"#,
        );
        color_scales(&mut xml, &BTreeMap::from([("OLD".to_owned(), "0.1 0.2 0.3".to_owned())]))?;
        assert_eq!(
            flat(&xml),
            r#"<vehicle><designConfiguration><material materialSlotName="s"><colorScale value="0.1 0.2 0.3"/></material><material materialSlotName="t" materialTemplateName="NEW" materialTemplateUseColorOnly="true"/></designConfiguration></vehicle>"#
        );
        Ok(())
    }
}
