use super::*;

/// Mods the modDesc asks for.
pub(super) fn required(meta: &Document) -> BTreeMap<String, usize> {
    meta.iter_tag("dependency").filter_map(|n| meta.element_text(n)).map(|v| (v.trim().to_owned(), 0)).filter(|(v, _)| !v.is_empty()).collect()
}

/// Other mods whose files an XML uses (`$moddir$FS22_name/…`). Paths to the own old mod name do not count.
pub(super) fn foreign(xml: &Document, root: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (_, value) in xml.iter().flat_map(|n| xml.attrs(n)) {
        let Some((name, rel)) = value.strip_prefix("$moddir$").and_then(|v| v.split_once('/')) else { continue };
        if !name.is_empty() && !root.join(rel).exists() {
            out.insert(name.to_owned());
        }
    }
    out
}

/// Shop names of converted buildings. FS loads either the inline modDesc
/// texts or, with l10n#filenamePrefix, only the per-language files.
pub(super) struct L10n {
    prefix: Option<String>,
    files: BTreeMap<String, (PathBuf, Document)>,
    keys: BTreeSet<String>,
    entries: Vec<(String, Vec<(String, String)>)>,
}

impl L10n {
    pub(super) fn load(meta: &Document, root: &Path) -> Result<Self> {
        let mut l10n = Self {
            prefix: None,
            files: BTreeMap::new(),
            keys: meta
                .iter_tag("text")
                .filter_map(|n| meta.get_raw(n, "name"))
                .map(str::to_owned)
                .collect(),
            entries: vec![],
        };
        let Some(prefix) = meta
            .find(meta.root(), "l10n")
            .and_then(|n| meta.get(n, "filenamePrefix"))
            .map(|p| p.trim().replace('\\', "/"))
        else {
            return Ok(l10n);
        };
        let path = Path::new(&prefix);
        let stem = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|_| {
                super::super::is_plain_path(&prefix)
            })
            .ok_or_else(|| t!("Invalid l10n prefix {prefix}"))?
            .to_owned();
        let dir = root.join(path.parent().unwrap_or(Path::new("")));
        if dir.is_dir() {
            for entry in fs::read_dir(&dir)? {
                let file = entry?.path();
                let Some(lang) = file
                    .file_name()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.strip_prefix(&format!("{stem}_")))
                    .and_then(|s| s.strip_suffix(".xml"))
                    .map(str::to_owned)
                else {
                    continue;
                };
                let rel = local(root, &format!("{prefix}_{lang}.xml"))?
                    .strip_prefix(root)?
                    .to_owned();
                let doc = read(&file)?;
                for n in doc.iter() {
                    if let Some(key) = doc
                        .get_raw(n, "name")
                        .filter(|_| doc.tag(n) == "text")
                        .or_else(|| doc.get_raw(n, "k").filter(|_| doc.tag(n) == "e"))
                    {
                        l10n.keys.insert(key.to_owned());
                    }
                }
                l10n.files.insert(lang, (rel, doc));
            }
        }
        l10n.prefix = Some(prefix);
        Ok(l10n)
    }

    /// Shop names FS22 supplied itself show up as "missing storeItem" in FS25.
    /// The texts of the game are packed. A name counts as known if any FS25 item uses it.
    pub(super) fn shop_name(&self, xml: &mut Document, data: &Path, log: &mut Vec<String>) {
        let Some(name) = xml.find(xml.root(), "storeData").and_then(|s| xml.find(s, "name")) else {
            return;
        };
        let Some((id, key)) = xml.child_nodes(name).iter().find_map(|&id| {
            let key = xml.text(id)?.trim().strip_prefix("$l10n_")?;
            key.starts_with("storeItem_").then(|| (id, key.to_owned()))
        }) else {
            return;
        };
        if self.keys.contains(&key) || shop_keys(data).contains(&key) {
            return;
        }
        let mut text = String::new();
        for c in key["storeItem_".len()..].chars() {
            if text.is_empty() {
                text.extend(c.to_uppercase());
            } else if c == '_' {
                text.push(' ');
            } else {
                if c.is_uppercase() && !text.ends_with(' ') {
                    text.push(' ');
                }
                text.push(c);
            }
        }
        log.push(t!("Shop name {key} is missing in FS25, “{text}” inserted"));
        xml.set_text(id, &text);
    }

    fn add(&mut self, texts: Vec<(String, String)>) -> String {
        let key = (1..)
            .map(|i| format!("shopItem_convertedBuilding{i}"))
            .find(|k| !self.keys.contains(k))
            .unwrap();
        self.keys.insert(key.clone());
        self.entries.push((key.clone(), texts));
        key
    }

    pub(super) fn finish(
        mut self,
        meta: &mut Document,
        changes: &mut BTreeMap<PathBuf, Vec<u8>>,
        log: &mut Vec<String>,
    ) -> Result<()> {
        if self.entries.is_empty() {
            return Ok(());
        }
        let Some(prefix) = self.prefix.take() else {
            let group = if let Some(n) = meta.find(meta.root(), "l10n") {
                n
            } else {
                let n = meta.create_element("l10n");
                meta.append_child(meta.root(), n)?;
                n
            };
            for (key, texts) in self.entries {
                let text = meta.create_element_with("text", &[("name", &key)]);
                for (lang, value) in texts {
                    let source = Document::parse(format!("<{lang}>{}</{lang}>", i3dxml::escape(&value)))?;
                    let copy = meta.copy_subtree(&source, source.root())?;
                    meta.append_child(text, copy)?;
                }
                meta.append_child(group, text)?;
            }
            return Ok(());
        };
        // Every language the name provides gets a file, so FS finds it there.
        for (lang, _) in self.entries.iter().flat_map(|(_, t)| t) {
            if !self.files.contains_key(lang) {
                let rel = PathBuf::from(format!("{prefix}_{lang}.xml"));
                let doc = Document::from_xml_bytes(
                    "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"no\"?>\n<l10n>\n    <texts>\n    </texts>\n</l10n>\n".as_bytes(),
                )?;
                log.push(t!("Translation file created – {}", rel.display()));
                self.files.insert(lang.clone(), (rel, doc));
            }
        }
        for (lang, (rel, mut doc)) in self.files {
            let r = doc.root();
            let elements = doc.find(r, "elements").filter(|_| doc.find(r, "texts").is_none());
            let group = match elements.or_else(|| doc.find(r, "texts")) {
                Some(n) => n,
                None => {
                    let n = doc.create_element("texts");
                    doc.append_child(r, n)?;
                    n
                }
            };
            for (key, texts) in &self.entries {
                let pick = |l: &str| texts.iter().find(|(k, _)| k == l).map(|(_, v)| v);
                let value = pick(&lang).or_else(|| pick("en")).unwrap_or(&texts[0].1);
                let n = if elements.is_some() {
                    doc.create_element_with("e", &[("k", key), ("v", value)])
                } else {
                    doc.create_element_with("text", &[("name", key), ("text", value)])
                };
                doc.append_child(group, n)?;
            }
            changes.insert(rel, doc.to_bytes()?);
        }
        log.push(t!("{} shop name(s) added to translation files {prefix}_*.xml",
            self.entries.len()
        ));
        Ok(())
    }
}

/// Shop name keys of the installed FS25 items, read once and only when needed.
fn shop_keys(data: &Path) -> std::sync::Arc<BTreeSet<String>> {
    static CACHE: std::sync::Mutex<BTreeMap<PathBuf, std::sync::Arc<BTreeSet<String>>>> =
        std::sync::Mutex::new(BTreeMap::new());
    let mut cache = CACHE.lock().unwrap();
    cache
        .entry(data.to_owned())
        .or_insert_with(|| {
            let mut keys = BTreeSet::new();
            for dir in ["objects", "vehicles", "placeables"] {
                for file in super::super::super::files(&data.join(dir), "xml").unwrap_or_default() {
                    let text = fs::read_to_string(file).unwrap_or_default();
                    keys.extend(text.split("$l10n_").skip(1).filter_map(|s| {
                        let end = s.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(s.len());
                        s.starts_with("storeItem_").then(|| s[..end].to_owned())
                    }));
                }
            }
            std::sync::Arc::new(keys)
        })
        .clone()
}

pub(super) fn building(
    xml: &mut Document,
    meta: &Document,
    l10n: &mut L10n,
    old: &Path,
) -> Result<()> {
    if let Some(old) = xml.find(xml.root(), "placeableType") {
        xml.remove(old)?;
    }
    // FS25 storeData.name is a single string. Keep all language variants.
    if let Some(store) = xml.find(xml.root(), "storeData") {
        if let Some(name) = xml
            .find(store, "name")
            .filter(|&n| xml.find(n, "en").is_some())
        {
            let texts = xml
                .children(name)
                .map(|lang| {
                    let value = xml
                        .child_nodes(lang)
                        .iter()
                        .find_map(|&id| xml.text(id))
                        .map(|s| i3dxml::unescape(s.trim()).into_owned())
                        .unwrap_or_default();
                    (xml.tag(lang).to_owned(), value)
                })
                .collect();
            let key = l10n.add(texts);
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
    }
    Ok(())
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum HubColor {
    Rgb(String),
    Template(String),
}

// FS22 hub XMLs carry color1 either as RGB or as a brand color name. FS25
// colors hubs per vehicle through wheels/hubMaterial instead.
fn hub_color(value: &str, legacy: &BTreeMap<String, String>) -> HubColor {
    let parts = value.split_whitespace().collect::<Vec<_>>();
    if parts.len() >= 3
        && parts[..3]
            .iter()
            .all(|v| v.parse::<f32>().is_ok_and(f32::is_finite))
    {
        HubColor::Rgb(parts[..3].join(" "))
    } else if let Some(rgb) = legacy.get(value) {
        HubColor::Rgb(rgb.clone())
    } else {
        HubColor::Template(value.to_owned())
    }
}

pub(super) fn hub_material(
    config: &mut Document,
    dir: &Path,
    hubs: &BTreeMap<PathBuf, String>,
    legacy: &BTreeMap<String, String>,
    log: &mut Vec<String>,
) -> Result<()> {
    let colors = config
        .iter_tag("hub")
        .filter_map(|n| config.get_raw(n, "filename"))
        .filter_map(|name| local(dir, name).ok())
        .filter_map(|p| hubs.get(&p))
        .filter(|v| !v.is_empty())
        .map(|v| hub_color(v, legacy))
        .collect::<BTreeSet<_>>();
    let Some(color) = colors.first().cloned() else {
        return Ok(());
    };
    let Some(wheels) = config.find(config.root(), "wheels") else {
        log.push(t!("Check – hub color without wheels entry not converted.").into());
        return Ok(());
    };
    if config.find(wheels, "hubMaterial").is_some() {
        return Ok(());
    }
    if colors.len() > 1 {
        log.push(t!("Check – different hub colors, I3D base colors kept.").into());
        return Ok(());
    }
    let hub = match color {
        HubColor::Rgb(rgb) => {
            let hub = config.create_element_with("hubMaterial", &[("materialTemplateName", "metalPainted")]);
            let scale = config.create_element_with("colorScale", &[("value", &rgb)]);
            config.append_child(hub, scale)?;
            hub
        }
        HubColor::Template(name) => {
            log.push(t!("Hub color {name} converted to an FS25 material template"));
            config.create_element_with("hubMaterial", &[("materialTemplateName", &name)])
        }
    };
    config.append_child(wheels, hub)?;
    Ok(())
}

/// FS22 node index such as `0|2|1`, not the name of a mapping.
pub(super) fn is_node_index(value: &str) -> bool {
    value.split('|').all(|p| p.parse::<usize>().is_ok())
}

/// FS22 counted node indices from the scene root. FS25 reads a path without
/// ">" below the first component, so the scene index needs its own part.
fn scene_index(value: &str) -> Option<String> {
    let value = value.trim();
    if !is_node_index(value) {
        return None;
    }
    Some(match value.split_once('|') {
        Some((root, rest)) => format!("{root}>{rest}"),
        None => format!("{value}>"),
    })
}

/// Growth stages of a greenhouse plant use node paths below the first component.
pub(super) fn plant(xml: &mut Document) {
    for n in xml.iter().collect::<Vec<_>>() {
        if let Some(path) = xml.get_raw(n, "node").and_then(scene_index) {
            xml.set(n, "node", &path);
        }
    }
}

pub(super) fn beacon(xml: &mut Document, data: &Path, log: &mut Vec<String>) -> Result<()> {
    let root = xml.root();
    if xml.find(root, "variations").is_some() {
        return Ok(());
    }
    let light = xml.find(root, "light");
    let rotator = xml.find(root, "rotator");
    // The FS25 base-game lamps have other nodes, take over their definition.
    let model = xml
        .find(root, "filename")
        .and_then(|n| xml.element_text(n))
        .and_then(|v| v.strip_prefix("$data/").map(|v| v.replace('\\', "/")));
    if let Some(model) = model {
        let file = data.join(&model).with_extension("xml");
        if !model.contains("..") && file.is_file() {
            let mut current = read(&file)?;
            let blinks = light.is_some_and(|n| xml.get_raw(n, "multiBlink") == Some("true"));
            if let (true, Some(group)) = (blinks, current.find(current.root(), "variations")) {
                // The first variation is the default.
                for n in current.children(group).collect::<Vec<_>>() {
                    if current.get_raw(n, "name") == Some("ROTATE") {
                        current.detach(n)?;
                        current.append_child(group, n)?;
                    }
                }
            }
            *xml = current;
            log.push(t!("Beacon light {model} switched to FS25 definition"));
            return Ok(());
        }
    }
    for n in xml.iter().collect::<Vec<_>>() {
        for key in ["node", "shaderNode"] {
            if let Some(path) = xml.get_raw(n, key).and_then(scene_index) {
                xml.set(n, key, &path);
            }
        }
    }
    if let Some(light) = light {
        if let Some(shader) = xml.get(light, "shaderNode").map(|v| v.into_owned()) {
            let lamp = vehicle::rename(xml, light, "staticLight")?;
            xml.remove_attr(lamp, "shaderNode");
            xml.set(lamp, "node", &shader);
            if let Some(node) = rotator.and_then(|n| xml.get(n, "node")).map(|v| v.into_owned()) {
                let variations = xml.create_element("variations");
                xml.append_child(root, variations)?;
                let variant =
                    xml.create_element_with("variation", &[("name", "ROTATE"), ("rootNode", &node)]);
                xml.append_child(variations, variant)?;
                for tag in ["staticLight", "rotator", "realLight", "device"] {
                    if let Some(n) = xml.find(root, tag) {
                        xml.detach(n)?;
                        xml.append_child(variant, n)?;
                    }
                }
            }
        }
    }
    log.push(t!("Beacon light switched to FS25 light and I3D paths").into());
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
                // Some mods put a brand into the name. The head carries the reference point.
                let head = || {
                    let doc = map.document();
                    let mut points = doc.iter().filter(|&id| doc.get_raw(id, "name") == Some("referencePoint"));
                    let id = points.next().filter(|_| points.next().is_none())?;
                    let parent = doc.parent(id)?;
                    doc.get_raw(parent, "name").filter(|s| s.ends_with("Head"))?;
                    map.index_path(parent)
                };
                let path = find(part).or_else(|| (part == "upperLinkHead").then(head).flatten());
                let Some(path) = path else {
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
                log.push(t!("Check – top link {name} is ambiguous"));
                continue;
            }
            log.push(t!("Top link {} created", target.display()));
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
            let category = if xml.get_raw(n, "zScale") == Some("-1") { "2 3" } else { "2" };
            if super::super::vehicle_xml::default_category(xml, bottom, category) {
                log.push(
                    t!("Check – lower link category preset based on mounting direction")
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
            // Mods also ship unused definitions whose model is missing. The
            // final check lists the file, the other parts still convert.
            let Ok(path) = local(root, name) else {
                return Ok(None);
            };
            files.insert(name.to_owned(), path.strip_prefix(root)?.to_owned());
        }
        Ok(files.get(name).cloned())
    };
    for n in xml.iter() {
        match xml.tag(n) {
            "file" if xml.tag(xml.root()) == "crawler" => {
                if let Some(name) = xml.get(n, "name") {
                    add(&name)?;
                }
            }
            "tire"
            | "innerRim"
            | "outerRim"
            | "topArm"
            | "dynamicallyLoadedPart"
            | "wheelChock"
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
    resolver: &mut Resolver,
    shared: &mut compat::Shared,
    log: &mut Vec<String>,
) -> Result<()> {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    for n in xml.iter_tag("tire").collect::<Vec<_>>() {
        if xml.parent(n).is_some_and(|p| matches!(xml.tag(p), "default" | "configuration")) {
            super::super::vehicle_xml::care_wheel(xml, n);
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
            let source = format!("shared/wheels/tires/{name}");
            let nodes = ["node", "nodeLeft", "nodeRight"]
                .into_iter()
                .filter_map(|key| xml.get_raw(n, key))
                .collect::<Vec<_>>();
            let original = shared.include(resolver.root, resolver.old, &source, &nodes)?;
            let choice = resolver.choose(
                &format!("$data/{source}"),
                original.clone(),
                None,
                Some(t!("Tire size missing").into()),
                log,
            )?;
            if let Some(dest) = original {
                if choice == Choice::Keep {
                    shared.scenes.remove(Path::new(&dest));
                } else {
                    xml.set(n, "filename", &dest);
                }
            }
            continue;
        };
        let reference = folder.with_file_name(format!("{size}.xml"));
        let source = local(
            &paths.data_dir,
            reference.to_str().ok_or(t!("Invalid tire path"))?,
        )?;
        let spec = read(&source)?;
        let base = spec
            .find(spec.root(), "default")
            .ok_or(t!("Wheel default missing"))?;
        let tire = spec.find(base, "tire").ok_or(t!("Tire entry missing"))?;
        let filename = spec.get_raw(tire, "filename").ok_or(t!("Tire model missing"))?;
        local(
            &paths.data_dir,
            filename
                .strip_prefix("$data/")
                .ok_or(t!("External tire path"))?,
        )?;
        if resolver.choose(
            &format!("$data/shared/wheels/tires/{name}"),
            None,
            Some(filename.to_owned()),
            None,
            log,
        )? == Choice::Keep
        {
            continue;
        }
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
        log.push(t!("Tire {stem} → {filename} · mod rims kept"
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
        .ok_or(t!("PTO shaft without scene"))?;
    let mut count = 0;
    for n in xml.iter().collect::<Vec<_>>() {
        if xml.tag(n) == "i3dMapping" {
            continue;
        }
        for attr in ["node", "referenceNode"] {
            let Some(v) = xml.get_raw(n, attr) else {
                continue;
            };
            let Some(mapped) = scene_index(v) else { continue };
            let mut id = base;
            for part in v.split('|') {
                id = scene
                    .children(id)
                    .nth(part.parse()?)
                    .ok_or_else(|| t!("PTO shaft {} – node {v} missing", path.display()))?;
            }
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
    log.push(t!("PTO shaft – {count} paths checked against the I3D and converted"
    ));
    Ok(())
}
