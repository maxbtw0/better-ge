use super::*;

pub(super) fn building(
    xml: &mut Document,
    meta: &mut Document,
    data: &Path,
    old: &Path,
    log: &mut Vec<String>,
) -> Result<()> {
    if let Some(old) = xml.find(xml.root(), "placeableType") {
        xml.remove(old)?;
    }
    // FS25 storeData.name is a single string. Keep both language variants.
    if let Some(store) = xml.find(xml.root(), "storeData") {
        if let Some(name) = xml
            .find(store, "name")
            .filter(|&n| xml.find(n, "en").is_some())
        {
            let group = if let Some(n) = meta.find(meta.root(), "l10n") {
                n
            } else {
                let n = meta.create_element("l10n");
                meta.append_child(meta.root(), n)?;
                n
            };
            let key = (1..)
                .map(|i| format!("shopItem_convertedBuilding{i}"))
                .find(|key| {
                    !meta
                        .children(group)
                        .any(|n| meta.get_raw(n, "name") == Some(key.as_str()))
                })
                .unwrap();
            let text = meta.create_element_with("text", &[("name", &key)]);
            for lang in xml.children(name) {
                let copy = meta.copy_subtree(xml, lang)?;
                meta.append_child(text, copy)?;
            }
            meta.append_child(group, text)?;
            let source = Document::parse(format!("<name>$l10n_{key}</name>"))?;
            let new = xml.copy_subtree(&source, source.root())?;
            let index = xml.children(store).position(|n| n == name).unwrap();
            xml.remove(name)?;
            xml.insert_child(store, index, new)?;
        }
    }
    let mut colors = BTreeMap::new();
    if xml.find(xml.root(), "colorable").is_some() {
        let brands = old.join("shared/brandColors.xml");
        if brands.is_file() {
            let lib = read(&brands)?;
            for n in lib.iter_tag("color") {
                if let (Some(k), Some(v)) = (lib.get_raw(n, "name"), lib.get_raw(n, "value")) {
                    colors.insert(k.to_owned(), v.to_owned());
                }
            }
        }
        if let Some(group) = meta.find(meta.root(), "brandColors") {
            for n in meta.children(group) {
                if let (Some(k), Some(v)) = (meta.get_raw(n, "name"), meta.get_raw(n, "value")) {
                    colors.insert(k.to_owned(), v.to_owned());
                }
            }
        }
        for n in xml.iter_tag("color").collect::<Vec<_>>() {
            if let Some(rgb) = xml.get_raw(n, "value").and_then(|k| colors.get(k)) {
                xml.set(
                    n,
                    "value",
                    &rgb.split_whitespace().take(3).collect::<Vec<_>>().join(" "),
                );
            }
        }
    }
    for n in xml.iter_tag("moving").collect::<Vec<_>>() {
        if xml.get_raw(n, "file").is_some() || xml.get_raw(n, "template").is_some() {
            for (legacy, current) in [("volume", "volumeScale"), ("radius", "outerRadius")] {
                if let Some(value) = xml.get_raw(n, legacy).map(str::to_owned) {
                    if xml.get_raw(n, current).is_none() {
                        xml.set(n, current, &value);
                    }
                    xml.remove_attr(n, legacy);
                }
            }
        }
        if xml.get_raw(n, "file")
            == Some("$data/sounds/tools/cotton_transporter/cotton_load_loop.ogg")
        {
            let file = "sounds/tools/cotton_transporter/attCottonLoadLoop_01.ogg";
            if data.join(file).is_file() {
                xml.set(n, "file", &format!("$data/{file}"));
                log.push("Torantrieb auf LS25-Sound attCottonLoadLoop_01 umgestellt".into());
            }
        }
    }
    Ok(())
}

pub(super) fn beacon(xml: &mut Document, log: &mut Vec<String>) -> Result<()> {
    let root = xml.root();
    if xml.find(root, "variations").is_some() {
        return Ok(());
    }
    let Some(rotator) = xml.find(root, "rotator") else {
        return Ok(());
    };
    let Some(light) = xml.find(root, "light") else {
        return Ok(());
    };
    let normalize = |s: &str| s.replacen('|', ">", 1);
    let Some(node) = xml.get_raw(rotator, "node").map(normalize) else {
        return Ok(());
    };
    let Some(shader) = xml.get_raw(light, "shaderNode").map(normalize) else {
        return Ok(());
    };
    let variations = xml.create_element("variations");
    xml.append_child(root, variations)?;
    let variant = xml.create_element_with("variation", &[("name", "ROTATE"), ("rootNode", &node)]);
    xml.append_child(variations, variant)?;
    let intensity = xml.get_raw(light, "intensity").unwrap_or("100").to_owned();
    let lamp = xml.create_element_with(
        "staticLight",
        &[("node", &shader), ("intensity", &intensity)],
    );
    xml.append_child(variant, lamp)?;
    xml.remove(light)?;
    for tag in ["rotator", "realLight", "device"] {
        if let Some(n) = xml.find(root, tag) {
            if let Some(index) = xml.get_raw(n, "node").map(normalize) {
                xml.set(n, "node", &index);
            }
            xml.detach(n)?;
            xml.append_child(variant, n)?;
        }
    }
    log.push("Rundumleuchte mit ROTATE-Variante und I3D-Pfaden konvertiert".into());
    Ok(())
}

pub(super) fn arms(
    xml: &mut Document,
    root: &Path,
    changes: &mut BTreeMap<PathBuf, Vec<u8>>,
    log: &mut Vec<String>,
) -> Result<()> {
    for n in xml.iter_tag("topArm").collect::<Vec<_>>() {
        let Some(name) = xml.get(n, "filename").map(|s| s.into_owned()) else {
            continue;
        };
        if name.starts_with('$') || !name.ends_with(".i3d") {
            continue;
        }
        let src = local(root, &name)?;
        let target = src.strip_prefix(root)?.with_extension("xml");
        if !root.join(&target).exists() && !changes.contains_key(&target) {
            let scene = Document::load(&src)?;
            let map = scene::MapDocument::from_document(scene, None, Default::default());
            let mut arm = Document::parse(format!(
                "<topArm><filename>{}</filename><rootNode node=\"0>\"/></topArm>",
                i3dxml::escape(&name)
            ))?;
            let mut valid = true;
            for (tag, part, reference) in [
                ("translation", "upperLinkHead", Some("referencePoint")),
                ("scale", "scalePart", Some("scalePartRef")),
                ("brandDecal", "brandDecal", None),
                ("mountArm", "mountArm", None),
            ] {
                let find = |prefix: &str| {
                    let mut nodes = map.document().iter().filter(|&id| {
                        map.document().get_raw(id, "name").is_some_and(|s| {
                            s == prefix
                                || s == format!("{prefix}Hydraulic")
                                || (prefix == "upperLinkHead" && s == "upperLinkHydraulicHead")
                        })
                    });
                    let id = nodes.next()?;
                    if nodes.next().is_some() {
                        return None;
                    }
                    map.index_path(id)
                };
                let Some(path) = find(part) else {
                    valid &= reference.is_none();
                    continue;
                };
                let node = arm.create_element_with(tag, &[("node", &path)]);
                if let Some(key) = reference {
                    let Some(path) = find(key) else {
                        valid = false;
                        break;
                    };
                    arm.set(node, "referenceNode", &path);
                }
                arm.append_child(arm.root(), node)?;
            }
            if !valid {
                log.push(format!("Prüfen – Oberlenker {name} nicht eindeutig"));
                continue;
            }
            log.push(format!("Oberlenker {} angelegt", target.display()));
            changes.insert(target.clone(), arm.write().into_bytes());
        }
        xml.set(n, "filename", &target.to_string_lossy().replace('\\', "/"));
        if let Some(color) = xml.get_raw(n, "color").map(str::to_owned) {
            let rgb = color
                .split_whitespace()
                .take(3)
                .collect::<Vec<_>>()
                .join(" ");
            xml.set(n, "materialTemplateName", &rgb);
            xml.remove_attr(n, "color");
        }
        if let Some(bottom) = xml.parent(n).and_then(|p| xml.find(p, "bottomArm")) {
            if xml.get_raw(bottom, "categoryRange").is_none()
                && xml.get_raw(bottom, "widthRange").is_none()
            {
                xml.set(
                    bottom,
                    "categoryRange",
                    if xml.get_raw(n, "zScale") == Some("-1") {
                        "2 3"
                    } else {
                        "2"
                    },
                );
                log.push(
                    "Prüfen – Unterlenker-Kategorie anhand der Einbaurichtung voreingestellt"
                        .into(),
                );
            }
        }
    }
    Ok(())
}

pub(super) type Bindings = BTreeMap<PathBuf, BTreeMap<String, &'static str>>;
pub(super) fn scenes(xml: &Document, root: &Path, bindings: &mut Bindings) -> Result<Vec<PathBuf>> {
    let mut files = BTreeMap::new();
    let mut add = |name: &str| -> Result<Option<PathBuf>> {
        if name.starts_with('$') || !name.to_ascii_lowercase().ends_with(".i3d") {
            return Ok(None);
        }
        if !files.contains_key(name) {
            files.insert(
                name.to_owned(),
                local(root, name)?.strip_prefix(root)?.to_owned(),
            );
        }
        Ok(files.get(name).cloned())
    };
    for n in xml.iter() {
        match xml.tag(n) {
            "tire"
            | "innerRim"
            | "outerRim"
            | "topArm"
            | "dynamicallyLoadedPart"
            | "additional" => {
                if let Some(name) = xml.get(n, "filename") {
                    if let Some(file) = add(&name)? {
                        let nodes = bindings.entry(file).or_default();
                        match xml.tag(n) {
                            "innerRim" | "outerRim" => {
                                for key in ["node", "nodeLeft", "nodeRight"] {
                                    if let Some(p) = xml.get_raw(n, key) {
                                        nodes.insert(
                                            p.into(),
                                            if xml.tag(n) == "innerRim" {
                                                "rim_inner_mat"
                                            } else {
                                                "rim_outer_mat"
                                            },
                                        );
                                    }
                                }
                            }
                            "topArm" => {
                                nodes.insert("0".into(), "upperLink_main_mat");
                            }
                            _ => {}
                        }
                    }
                }
            }
            "filename" if matches!(xml.tag(xml.root()), "light" | "beaconLight" | "hub") => {
                for &id in xml.child_nodes(n) {
                    if let Some(name) = xml.text(id) {
                        if let Some(file) = add(&i3dxml::unescape(name.trim()))? {
                            if let Some(pair) = xml
                                .find(xml.root(), "nodes")
                                .filter(|_| xml.tag(xml.root()) == "hub")
                            {
                                for key in ["left", "right"] {
                                    if let Some(p) = xml.get_raw(pair, key) {
                                        bindings
                                            .entry(file.clone())
                                            .or_default()
                                            .insert(p.into(), "hub_main_mat");
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(files.into_values().collect())
}

// FS22 shared a single scene between sizes. FS25 ships one wheel XML and
// scene per dimension. Use its node paths, but keep the mod's custom rim.
pub(super) fn wheel(
    xml: &mut Document,
    path: &Path,
    paths: &PathConfig,
    log: &mut Vec<String>,
) -> Result<()> {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    for n in xml.iter_tag("tire").collect::<Vec<_>>() {
        if let Some(value) = xml.get_raw(n, "isCareWheel").map(str::to_owned) {
            if let Some(parent) = xml
                .parent(n)
                .filter(|&p| matches!(xml.tag(p), "default" | "configuration"))
            {
                if xml.get_raw(parent, "isCareWheel").is_none() {
                    xml.set(parent, "isCareWheel", &value);
                }
                xml.remove_attr(n, "isCareWheel");
            }
        }
        let Some(name) = xml
            .get_raw(n, "filename")
            .and_then(|v| v.strip_prefix("$data/shared/wheels/tires/"))
        else {
            continue;
        };
        let folder = Path::new("shared/wheels/tires").join(name);
        if paths.data_dir.join(&folder).is_file() {
            continue;
        }
        // Imperial sizes (16_9R24, 18_4__38, 18x8_50R8) also use the size as XML basename.
        let Some(size) = stem.split('_').enumerate().find_map(|(i, _)| {
            let size = stem.split('_').skip(i).collect::<Vec<_>>().join("_");
            (size.starts_with(|c: char| c.is_ascii_digit())
                && paths
                    .data_dir
                    .join(folder.with_file_name(format!("{size}.xml")))
                    .is_file())
            .then_some(size)
        }) else {
            log.push(format!("Prüfen – Reifengröße fehlt für {name}"));
            continue;
        };
        let reference = folder.with_file_name(format!("{size}.xml"));
        let source = local(
            &paths.data_dir,
            reference.to_str().ok_or("Ungültiger Reifenpfad")?,
        )?;
        let spec = read(&source)?;
        if xml.find(xml.root(), "metadata").is_none() {
            if let Some(meta) = spec.find(spec.root(), "metadata") {
                let copy = xml.copy_subtree(&spec, meta)?;
                for tag in ["brand", "name"] {
                    if let Some(n) = xml.find(xml.root(), tag) {
                        xml.remove(n)?;
                    }
                }
                xml.insert_child(xml.root(), 0, copy)?;
            }
        }
        let base = spec
            .find(spec.root(), "default")
            .ok_or("Radstandard fehlt")?;
        let tire = spec.find(base, "tire").ok_or("Reifeneintrag fehlt")?;
        let filename = spec.get_raw(tire, "filename").ok_or("Reifenmodell fehlt")?;
        local(
            &paths.data_dir,
            filename
                .strip_prefix("$data/")
                .ok_or("Externer Reifenpfad")?,
        )?;
        log.push(format!(
            "Reifen {stem} → {filename} · Mod-Felgen beibehalten"
        ));
        for key in [
            "filename",
            "node",
            "nodeLeft",
            "nodeRight",
            "maxDeformation",
            "tireTrackAtlasIndex",
            "hasMudMesh",
            "sideDeformOffset",
        ] {
            if let Some(value) = spec.get_raw(tire, key) {
                xml.set(n, key, value);
            } else {
                xml.remove_attr(n, key);
            }
        }
        if let (Some(a), Some(b)) = (
            xml.find(xml.parent(n).unwrap(), "physics"),
            spec.find(base, "physics"),
        ) {
            for key in ["radius", "width", "visualOffset"] {
                if let Some(value) = spec.get_raw(b, key) {
                    xml.set(a, key, value);
                }
            }
        }
    }
    Ok(())
}

// LS22 indexes from the file wrapper. LS25 indexes from the first component
// unless a component is made explicit. Resolve against the source before writing.
pub(super) fn pto(
    xml: &mut Document,
    root: &Path,
    bindings: &mut Bindings,
    jobs: &mut BTreeMap<PathBuf, Vec<Entry>>,
    log: &mut Vec<String>,
) -> Result<()> {
    let r = xml.root();
    let Some(name) = xml.get(r, "filename") else {
        return Ok(());
    };
    if name.starts_with('$') {
        return Ok(());
    }
    let path = local(root, &name)?;
    let scene = Document::load(&path)?;
    let file = path.strip_prefix(root)?.to_owned();
    jobs.entry(file.clone()).or_default();
    let nodes = bindings.entry(file).or_default();
    let base = scene
        .find(scene.root(), "Scene")
        .ok_or("Gelenkwelle ohne Scene")?;
    let mut count = 0;
    for n in xml.iter().collect::<Vec<_>>() {
        if xml.tag(n) == "i3dMapping" {
            continue;
        }
        for attr in ["node", "referenceNode"] {
            let Some(v) = xml.get_raw(n, attr) else {
                continue;
            };
            if !v.split('|').all(|i| i.parse::<usize>().is_ok()) {
                continue;
            }
            let mut id = base;
            for part in v.split('|') {
                id = scene
                    .children(id)
                    .nth(part.parse()?)
                    .ok_or_else(|| format!("Gelenkwelle {} – Knoten {v} fehlt", path.display()))?;
            }
            let (component, tail) = v.split_once('|').unwrap_or((v, ""));
            let mapped = format!("{component}>{tail}");
            if scene.tag(id) == "Shape" {
                nodes.insert(
                    mapped.clone(),
                    if xml.tag(n) == "decal" {
                        "powerTakeOff_decal_mat"
                    } else {
                        "powerTakeOff_main_mat"
                    },
                );
            }
            xml.set(n, attr, &mapped);
            count += 1;
        }
    }
    for (old, new, slot) in [
        (
            "colorShaderParameter",
            "colorMaterialName",
            "powerTakeOff_main_mat",
        ),
        (
            "decalColorShaderParameter",
            "decalColorMaterialName",
            "powerTakeOff_decal_mat",
        ),
    ] {
        if xml.get_raw(r, old).is_some() && nodes.values().any(|&v| v == slot) {
            xml.set(r, new, slot);
            xml.remove_attr(r, old);
        }
    }
    log.push(format!(
        "Gelenkwelle – {count} Pfade an der I3D geprüft und umgestellt"
    ));
    Ok(())
}
