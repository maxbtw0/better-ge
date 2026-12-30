//! Validate the files that will actually ship, independently of migration logs.
use super::*;

#[derive(Default)]
pub(in super::super) struct Findings {
    errors: BTreeSet<String>,
    warnings: BTreeSet<String>,
    files: usize,
}
impl Findings {
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![t!("\nFS25 check · {} XML and I3D files · {} errors · {} notes",
            self.files,
            self.errors.len(),
            self.warnings.len()
        )];
        lines.extend(self.errors.iter().map(|s| t!("Error – {s}")));
        lines.extend(self.warnings.iter().map(|s| t!("Check – {s}")));
        lines
    }
}

fn file_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase()
}
fn relative(parent: &Path, name: &str) -> Option<PathBuf> {
    let mut path = parent.to_owned();
    for part in Path::new(name).components() {
        match part {
            std::path::Component::Normal(p) => path.push(p),
            std::path::Component::CurDir => (),
            std::path::Component::ParentDir if path.pop() => (),
            _ => return None,
        }
    }
    Some(path)
}
fn aliases(path: &Path) -> Vec<PathBuf> {
    let mut names = vec![path.to_owned()];
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        // The game reads density maps and info layers in its own formats, the files name the exchange format.
        "png" => names.extend(["dds", "gdm", "grle"].map(|e| path.with_extension(e))),
        "tga" | "jpg" => names.push(path.with_extension("dds")),
        "wav" => names.push(path.with_extension("ogg")),
        _ => (),
    }
    names
}

struct Check<'a> {
    root: &'a Path,
    data: &'a Path,
    local: BTreeSet<String>,
    index: Option<&'a Catalog>,
    materials: BTreeSet<String>,
    /// Own shop categories of the mod in capitals.
    categories: BTreeSet<String>,
    out: Findings,
}
impl Check<'_> {
    fn reference(&mut self, source: &Path, raw: &str) {
        let name = raw.trim().replace('\\', "/");
        if name.starts_with('$') && !name.starts_with("$data/") {
            return;
        }
        if !matches!(
            name.rsplit('.')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "i3d"
                | "shapes"
                | "xml"
                | "dds"
                | "png"
                | "tga"
                | "jpg"
                | "ogg"
                | "wav"
                | "gls"
                | "lua"
                | "grle"
                | "gdm"
                | "i3dshapes"
                | "cache"
        ) {
            return;
        }
        let found = if let Some(rel) = name.strip_prefix("$data/") {
            relative(Path::new(""), rel)
                .is_some_and(|p| aliases(&p).iter().any(|a| self.data.join(a).is_file()))
        } else if name.strip_prefix("data/vehicles/").or(name.strip_prefix("data/placeables/")).is_some() && self.data.join(&name[5..]).is_file() {
            // Savegame files name the base game without "$".
            true
        } else {
            let parent = source.parent().unwrap_or(Path::new(""));
            [parent, Path::new("")].into_iter().any(|p| {
                relative(p, &name).is_some_and(|v| {
                    aliases(&v)
                        .iter()
                        .any(|f| self.local.contains(&file_key(f)))
                })
            })
        };
        if !found {
            self.out
                .errors
                .insert(t!("{} · file missing · {name}", source.display()));
        }
    }

    fn document(&mut self, path: &Path, doc: &Document) {
        let root = doc.tag(doc.root());
        let file = path.display();
        let is_scene = root == "i3D";
        let shaders = doc
            .iter_tag("File")
            .filter_map(|n| Some((doc.get_raw(n, "fileId")?, doc.get_raw(n, "filename")?)))
            .collect::<BTreeMap<_, _>>();
        let ids = doc
            .iter_tag("Material")
            .filter_map(|n| doc.get_raw(n, "materialId"))
            .collect::<BTreeSet<_>>();
        let mut slots = BTreeSet::new();
        let mut links = BTreeMap::new();
        let mut targets = BTreeMap::<_, BTreeSet<_>>::new();
        let mut scene = None;
        if matches!(root, "vehicle" | "placeable") {
            scene = models::scene(self.root, path.to_str().unwrap_or(""), doc)
                .filter(|p| p.starts_with(self.root))
                .and_then(|p| Document::load(p).ok());
            if let Some(map) = &scene {
                for n in map.iter_tag("Material") {
                    if let Some(name) = map.get_raw(n, "name") {
                        slots.insert(name.to_owned());
                    }
                }
            }
            for n in doc.iter_tag("i3dMapping") {
                if let (Some(key), Some(node)) = (doc.get_raw(n, "id"), doc.get_raw(n, "node")) {
                    links.insert(key, node);
                    targets.entry(key).or_default().insert(node);
                }
            }
        }
        let map = scene.map(|s| {
            scene::MapDocument::from_document(s, None, PathConfig::with_data_dir(self.data))
        });
        for (key, nodes) in targets {
            if nodes.len() > 1 {
                let (detail, _) = super::super::decisions::describe(doc, key, &nodes, map.as_ref());
                self.out.errors.insert(t!("{file} · contradictory mapping · {key} · {detail}"));
            }
        }
        if root == "light" {
            let model = doc
                .find(doc.root(), "filename")
                .and_then(|n| value(doc, n))
                .and_then(|name| match name.strip_prefix("$data/") {
                    Some(rel) => local(self.data, rel).ok(),
                    None => [Some(Path::new("")), path.parent()]
                        .into_iter()
                        .flatten()
                        .find_map(|p| local(&self.root.join(p), &name).ok()),
                })
                .and_then(|p| Document::load(p).ok());
            for n in doc.iter().filter(|_| model.is_some()) {
                let Some(node) = doc.get_raw(n, "shaderNode").or(doc.get_raw(n, "node")) else {
                    continue;
                };
                if node.split(['|', '>']).all(|p| p.is_empty() || p.parse::<usize>().is_ok())
                    && !super::super::compat::resolves(model.as_ref().unwrap(), node)
                {
                    self.out.errors.insert(t!("{file} · node path missing in light model · {} {node}",
                        doc.tag(n)
                    ));
                }
            }
        }
        let mut shader_issues = BTreeMap::<String, BTreeSet<String>>::new();
        for n in doc.iter() {
            let tag = doc.tag(n);
            if matches!(tag, "filename" | "image" | "iconFilename" | "category") {
                if let Some(v) = value(doc, n) {
                    if tag == "category" {
                        if doc.parent(n).is_some_and(|p| doc.tag(p) == "storeData")
                            && self.index.is_some_and(|c| {
                                c.groups.get("Shop categories").is_some_and(|g| {
                                    !g.contains(&v)
                                        && !v.split_whitespace().all(|w| {
                                            g.contains(w) || self.categories.contains(&w.to_ascii_uppercase())
                                        })
                                })
                            })
                        {
                            self.out
                                .warnings
                                .insert(t!("{file} · shop category not in catalog · {v}"));
                        }
                    } else {
                        self.reference(path, &v);
                    }
                }
            }
            for (key, v) in doc.attrs(n) {
                if key.to_ascii_lowercase().ends_with("filename")
                    || matches!(key, "file" | "image" | "filename" | "externalShapesFile")
                    || v.starts_with("$data/")
                {
                    // Nardi trailers also use unprefixed game vehicle keys.
                    // Keep the normal mod-local lookup for all other references.
                    let name = i3dxml::unescape(v);
                    let game_lock = tag == "lockPosition"
                        && key == "xmlFilename"
                        && name.starts_with("vehicles/")
                        && name.ends_with(".xml")
                        && local(self.data, &name).is_ok();
                    if !game_lock {
                        self.reference(path, &name);
                    }
                }
                if key == "template"
                    && (root == "sounds"
                        || tag.ends_with("Sound")
                        || doc.parent(n).is_some_and(|p| doc.tag(p) == "sounds"))
                {
                    if self
                        .index
                        .is_some_and(|c| !c.sounds.is_empty() && !c.sounds.contains(v))
                    {
                        self.out.warnings.insert(t!("{file} · sound template not in catalog · {tag} · {v}"
                        ));
                    }
                }
                if matches!(key, "materialTemplateName" | "materialTemplateName2")
                    && !self.materials.is_empty()
                    && !self.materials.contains(v)
                    && !v.contains(' ')
                    && !v.starts_with('$')
                {
                    self.out
                        .warnings
                        .insert(t!("{file} · material template not in catalog · {v}"));
                }
                if key == "materialSlotName" && !slots.is_empty() && !slots.contains(v) {
                    self.out
                        .warnings
                        .insert(t!("{file} · material slot not in main scene · {v}"));
                }
                if let Some(map) = &map {
                    if matches!(
                        key,
                        "node"
                            | "linkNode"
                            | "baseNode"
                            | "rotationNode"
                            | "translationNode"
                            | "referenceNode"
                            | "shaderNode"
                    ) && (v.contains('>') || links.contains_key(v) || tag == "i3dMapping")
                    {
                        let node = links.get(v).copied().unwrap_or(v);
                        if node.contains('>')
                            && node
                                .chars()
                                .all(|c| c.is_ascii_digit() || matches!(c, '>' | '|'))
                            && map.node_by_index_path(node).is_none()
                        {
                            self.out
                                .warnings
                                .insert(t!("{file} · node path not in main scene · {node}"));
                        }
                    }
                }
                if is_scene && key == "materialIds" {
                    for id in i3dxml::id_list(v) {
                        let id = id.map_or_else(|| v.to_owned(), |id| id.to_string());
                        if !ids.contains(id.as_str()) {
                            self.out
                                .errors
                                .insert(t!("{file} · material ID missing · {id}"));
                        }
                    }
                }
                if (tag == "topArm" && matches!(key, "color" | "color2"))
                    || (tag == "configuration"
                        && key == "name"
                        && matches!(v, "baseMaterial" | "designMaterial"))
                    || (is_scene && key == "collisionMask")
                {
                    self.out
                        .warnings
                        .insert(t!("{file} · outdated XML entry · {tag}#{key}={v}"));
                }
            }
            if is_scene && tag == "Material" {
                let Some(id) = doc.get_raw(n, "customShaderId") else {
                    continue;
                };
                let Some(shader) = shaders.get(id) else {
                    self.out
                        .errors
                        .insert(t!("{file} · shader file ID missing · {id}"));
                    continue;
                };
                if let (Some(index), Some(p)) = (self.index, shader.strip_prefix("$data/shaders/"))
                {
                    let shader = format!("shaders/{p}");
                    let mut check = |group: &str, key: &str, v: &str| {
                        if index
                            .groups
                            .get(group)
                            .is_some_and(|g| !g.contains(&format!("{v}  {shader}")))
                        {
                            let id = doc.get_raw(n, "materialId").unwrap_or("?");
                            let name = doc.get_raw(n, "name").unwrap_or("?");
                            let mut uses = BTreeSet::new();
                            for shape in doc.iter_tag("Shape") {
                                let ids = doc.get_raw(shape, "materialIds").unwrap_or("");
                                for (slot, material) in i3dxml::id_list(ids).enumerate() {
                                    if material.is_some_and(|m| id.parse() == Ok(m)) {
                                        let shape_name = doc.get_raw(shape, "name").unwrap_or("?");
                                        let node = doc.get_raw(shape, "nodeId").unwrap_or("?");
                                        uses.insert(format!("{shape_name} (Node {node}, Slot {slot})"));
                                    }
                                }
                            }
                            let usage = if uses.is_empty() {
                                t!("no direct shape assignment").to_owned()
                            } else {
                                uses.into_iter().collect::<Vec<_>>().join(", ")
                            };
                            shader_issues.entry(t!("{file} · {key} not in catalog · {p} · {v}"))
                                .or_default().insert(format!("{name} (ID {id}) → {usage}"));
                        }
                    };
                    if let Some(v) = doc
                        .get_raw(n, "customShaderVariation")
                        .filter(|v| *v != "default")
                    {
                        check("Shader variations", t!("Shader variation"), v);
                    }
                    for child in doc.children(n).filter(|&c| doc.tag(c) == "CustomParameter") {
                        if let Some(v) = doc.get_raw(child, "name") {
                            check("Shader parameters", t!("Shader parameter"), v);
                        }
                    }
                }
            }
        }
        for (msg, materials) in shader_issues {
            self.out.warnings.insert(format!("{msg} · {}", materials.into_iter().collect::<Vec<_>>().join(" / ")));
        }
    }
}

pub(in super::super) fn run(root: &Path, data: &Path, index: Option<&Catalog>) -> Result<Findings> {
    let root = root.canonicalize()?;
    let mut files = vec![];
    collect(&root, &mut files)?;
    let relative = files
        .iter()
        .map(|f| f.strip_prefix(&root))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut check = Check {
        root: &root,
        data,
        index,
        local: relative.iter().map(|p| file_key(p)).collect(),
        materials: index
            .and_then(|c| c.groups.get("Material templates"))
            .into_iter()
            .flatten()
            .filter_map(|s| s.split_whitespace().next().map(str::to_owned))
            .collect(),
        categories: read(&root.join("modDesc.xml"))
            .map(|m| m.iter_tag("storeCategory").filter_map(|n| m.get_raw(n, "name")).map(str::to_ascii_uppercase).collect())
            .unwrap_or_default(),
        out: Default::default(),
    };
    for path in relative {
        if !path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("xml") || v.eq_ignore_ascii_case("i3d"))
        {
            continue;
        }
        check.out.files += 1;
        match read(&root.join(path)) {
            Ok(doc) => check.document(path, &doc),
            Err(e) => {
                check
                    .out
                    .errors
                    .insert(t!("{} · not readable · {e}", path.display()));
            }
        }
    }
    Ok(check.out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lock_positions_also_resolve_game_vehicle_keys() -> Result<()> {
        let dir = crate::references::tests::temp_dir("header_locks");
        let root = dir.join("mod");
        let data = dir.join("data");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(data.join("vehicles"))?;
        fs::write(data.join("vehicles/header.xml"), "<vehicle/>")?;
        fs::write(root.join("trailer.xml"), r#"<vehicle>
            <lockPosition xmlFilename="vehicles/header.xml"/>
            <lockPosition xmlFilename="vehicles/missing.xml"/>
            <lockPosition xmlFilename="local.xml"/>
        </vehicle>"#)?;
        fs::write(root.join("local.xml"), "<vehicle/>")?;
        fs::write(root.join("other.xml"), r#"<vehicle><part xmlFilename="vehicles/header.xml"/></vehicle>"#)?;
        let result = run(&root, &data, None)?;
        assert_eq!(result.errors.len(), 2, "{:?}", result.errors);
        assert!(result.errors.iter().any(|e| e.contains("other.xml")));
        assert!(result.errors.iter().any(|e| e.contains("missing.xml")));
        Ok(())
    }

    #[test]
    fn light_nodes_and_event_sounds_are_checked() -> Result<()> {
        let dir = crate::references::tests::temp_dir("light_nodes");
        let (root, data) = (dir.join("mod"), dir.join("data"));
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&data)?;
        fs::write(data.join("lamp.i3d"), "<i3D><Scene><Shape><Shape/></Shape></Scene></i3D>")?;
        fs::write(root.join("lamp.xml"), r#"<light><filename>$data/lamp.i3d</filename><rootNode node="0"/><defaultLight node="0|0"/><brakeLight node="0|4"/></light>"#)?;
        fs::write(root.join("tank.xml"), r#"<vehicle><dischargeNode><dischargeSound template="SLURRY_01"/></dischargeNode></vehicle>"#)?;
        let mut index = Catalog::default();
        index.sounds.insert("slurry01".into());
        let report = run(&root, &data, Some(&index))?.lines().join("\n");
        assert!(report.contains("brakeLight 0|4") && !report.contains("defaultLight"), "{report}");
        assert!(report.contains("dischargeSound · SLURRY_01"), "{report}");
        Ok(())
    }

    #[test]
    fn shader_findings_group_materials_and_show_zero_based_slots() -> Result<()> {
        let root = crate::references::tests::temp_dir("shader_slots");
        fs::write(root.join("test.i3d"), r#"<i3D><Files><File fileId="1" filename="$data/shaders/test.xml"/></Files>
        <Materials><Material name="a" materialId="4" customShaderId="1" customShaderVariation="obsolete"/>
        <Material name="b" materialId="5" customShaderId="1" customShaderVariation="obsolete"/></Materials>
        <Scene><Shape name="body" nodeId="6" materialIds="5 4"/></Scene></i3D>"#)?;
        let mut index = Catalog::default();
        index.groups.entry("Shader variations".into()).or_default();
        let report = run(&root, &root, Some(&index))?.lines().join("\n");
        assert_eq!(report.matches("obsolete").count(), 1);
        assert!(report.contains("a (ID 4) → body (Node 6, Slot 1)"), "{report}");
        assert!(report.contains("b (ID 5) → body (Node 6, Slot 0)"), "{report}");
        Ok(())
    }

    #[test]
    fn checks_staged_scene_references_and_templates() -> Result<()> {
        let dir = crate::references::tests::temp_dir("staged_validator");
        let data = dir.join("data");
        let root = dir.join("mod");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&data)?;
        fs::write(root.join("logo.dds"), "image")?;
        fs::write(
            root.join("test.xml"),
            r#"<vehicle><base><filename>test.i3d</filename></base><storeData><image>logo.png</image></storeData><sounds><work template="UNKNOWN"/></sounds><i3dMappings><i3dMapping id="bad" node="0>5"/></i3dMappings><material materialSlotName="missing"/></vehicle>"#,
        )?;
        fs::write(
            root.join("test.i3d"),
            r#"<i3D><Files><File filename="$data/absent.dds" fileId="1"/></Files><Materials><Material name="body" materialId="4"/></Materials><Scene><Shape name="foo" nodeId="1" materialIds="5"/></Scene></i3D>"#,
        )?;
        let mut index = Catalog::default();
        index.sounds.insert("valid".into());
        let report = run(&root, &data, Some(&index))?.lines().join("\n");
        for msg in [
            "material ID missing",
            "absent.dds",
            "0>5",
            "material slot",
            "UNKNOWN",
        ] {
            assert!(report.contains(msg), "{report}");
        }
        assert!(!report.contains("logo.png"));
        Ok(())
    }
}
