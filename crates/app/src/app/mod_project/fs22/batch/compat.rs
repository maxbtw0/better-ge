use super::*;

// Color-mask materials in LS22 can use an all-black RGB payload solely as an
// opacity mask. LS25 multiplies this by colorScale. Write a separate white
// BC3 DDS using the original alpha at every mip, never change the source.
fn neutral_mask(path: &Path) -> Result<Option<Vec<u8>>> {
    let tex = assets::load_texture(path, &assets::LoadOptions { max_size: 8192 })?;
    if !tex.more_layers.is_empty() || tex.width.max(tex.height) > 4096 {
        return Ok(None);
    }
    let pixels = tex.decode_level(0)?;
    let mut transparent = false;
    let mut opaque = false;
    for p in pixels.chunks_exact(4) {
        if p[..3].iter().any(|&v| v > 2) {
            return Ok(None);
        }
        transparent |= p[3] < 16;
        opaque |= p[3] > 239;
    }
    if !opaque || !transparent {
        return Ok(None);
    }
    // DDS_HEADER with linear size, mip count, DX10 pixel format. Single 2D array slice.
    let mut header = [0u32; 37];
    header[0] = u32::from_le_bytes(*b"DDS ");
    header[1] = 124;
    header[2] = 0xa1007;
    header[3] = tex.height;
    header[4] = tex.width;
    header[5] = tex.width.div_ceil(4) * tex.height.div_ceil(4) * 16;
    header[7] = tex.mips.len() as u32;
    header[19] = 32;
    header[20] = 4;
    header[21] = u32::from_le_bytes(*b"DX10");
    header[27] = if tex.mips.len() > 1 { 0x401008 } else { 0x1000 };
    header[32] = 77;
    header[33] = 3;
    header[35] = 1;
    let mut bytes = header
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    for level in 0..tex.mips.len() {
        let pixels = tex.decode_level(level)?;
        let w = (tex.width >> level).max(1) as usize;
        let h = (tex.height >> level).max(1) as usize;
        for y in (0..h).step_by(4) {
            for x in (0..w).step_by(4) {
                let alpha: [u8; 16] = std::array::from_fn(|i| {
                    let col = (x + i % 4).min(w - 1);
                    let row = (y + i / 4).min(h - 1);
                    pixels[4 * (row * w + col) + 3]
                });
                let hi = *alpha.iter().max().unwrap();
                let lo = *alpha.iter().min().unwrap();
                let mut block = u64::from(hi) | (u64::from(lo) << 8);
                if hi != lo {
                    let span = u32::from(hi - lo);
                    for (i, a) in alpha.into_iter().enumerate() {
                        let step = (u32::from(hi - a) * 7 + span / 2) / span;
                        let code = match step {
                            0 => 0,
                            7 => 1,
                            n => n + 1,
                        };
                        block |= u64::from(code) << (16 + i * 3);
                    }
                }
                bytes.extend(block.to_le_bytes());
                // White RGB565 endpoint, all texels select endpoint zero.
                bytes.extend([255, 255, 0, 0, 0, 0, 0, 0]);
            }
        }
    }
    Ok(Some(bytes))
}

pub(super) fn alpha_masks(
    doc: &mut Document,
    root: &Path,
    scene: &Path,
    changes: &mut BTreeMap<PathBuf, Vec<u8>>,
    log: &mut Vec<String>,
) -> Result<()> {
    let Some(files) = doc.find(doc.root(), "Files") else {
        return Ok(());
    };
    let mut next = doc
        .iter_tag("File")
        .filter_map(|n| doc.get_raw(n, "fileId")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    let base = scene.parent().unwrap();
    let mut cache = BTreeMap::new();
    for m in doc.iter_tag("Material").collect::<Vec<_>>() {
        if !doc
            .get_raw(m, "customShaderVariation")
            .is_some_and(|v| v.contains("colorMask"))
            || !doc.children(m).any(|n| {
                doc.get_raw(n, "name")
                    .is_some_and(|v| v.starts_with("colorMat"))
            })
        {
            continue;
        }
        let Some(texture) = doc.find(m, "Texture") else {
            continue;
        };
        let Some(id) = doc.get_raw(texture, "fileId").map(str::to_owned) else {
            continue;
        };
        if let Some(target) = cache.get(&id) {
            if let Some(file) = target {
                doc.set(texture, "fileId", &format!("{file}"));
            }
            continue;
        }
        let Some(file) = doc
            .iter_tag("File")
            .find(|&n| doc.get_raw(n, "fileId") == Some(&id))
        else {
            continue;
        };
        let Some(name) = doc.get(file, "filename").filter(|s| !s.starts_with('$')) else {
            continue;
        };
        let Some(path) = assets::resolve_texture_path(&root.join(base).join(name.as_ref())) else {
            continue;
        };
        if !path.canonicalize()?.starts_with(root) {
            continue;
        }
        let mask = match neutral_mask(&path) {
            Ok(Some(v)) => v,
            Ok(None) => {
                cache.insert(id, None);
                continue;
            }
            Err(e) => {
                log.push(t!("Check alpha mask {name} – {e}"));
                continue;
            }
        };
        next = next.checked_add(1).ok_or(t!("No free texture ID"))?;
        let filename = format!(
            "{}_mask_{next}.dds",
            scene.file_stem().unwrap().to_string_lossy()
        );
        let target = base.join(&filename);
        if root.join(&target).exists() || changes.contains_key(&target) {
            return Err(t!("Target of the alpha mask is taken").into());
        }
        changes.insert(target, mask);
        let f = doc.create_element_with(
            "File",
            &[("fileId", &next.to_string()), ("filename", &filename)],
        );
        doc.append_child(files, f)?;
        doc.set(texture, "fileId", &next.to_string());
        cache.insert(id, Some(next));
        log.push(t!("Alpha mask {filename} created with neutral base color"
        ));
    }
    Ok(())
}

// Replace invalid link targets in a substitute sound set locally. Keep all
// existing bindings that actually resolve on this vehicle.
pub(super) fn sounds(
    config: &mut Document,
    entry: &Path,
    scene: &Document,
    paths: &PathConfig,
    root: &Path,
    changes: &mut BTreeMap<PathBuf, Vec<u8>>,
    log: &mut Vec<String>,
) -> Result<()> {
    let mut map = None;
    for n in config.iter_tag("sounds").collect::<Vec<_>>() {
        let Some(rel) = config
            .get_raw(n, "filename")
            .and_then(|v| v.strip_prefix("$data/"))
        else {
            continue;
        };
        if !rel.ends_with(".xml") {
            continue;
        }
        let Ok(file) = local(&paths.data_dir, rel) else {
            continue;
        };
        let mut sound = read(&file)?;
        let mut count = 0;
        for node in sound.iter().collect::<Vec<_>>() {
            let Some(link) = sound.get_raw(node, "linkNode") else {
                continue;
            };
            let map = map.get_or_insert_with(|| {
                scene::MapDocument::from_document(scene.clone(), None, paths.clone())
            });
            if placeable::resolve(config, map, link).is_err() {
                sound.set(node, "linkNode", "0>");
                count += 1;
            }
        }
        if count > 0 {
            let path = Path::new("convertedSounds")
                .join(entry)
                .with_extension(format!("{}.xml", changes.len()));
            if root.join(&path).exists() {
                return Err(t!("Target of the sound XML is taken").into());
            }
            config.set(n, "filename", &path.to_string_lossy().replace('\\', "/"));
            changes.insert(path, sound.to_bytes()?);
            log.push(t!("{count} missing sound nodes linked to the main component"
            ));
        }
    }
    Ok(())
}

pub(super) fn resolves(doc: &Document, path: &str) -> bool {
    let Some(mut id) = doc.find(doc.root(), "Scene") else {
        return false;
    };
    for part in path.split(['|', '>']).filter(|v| !v.is_empty()) {
        let Some(next) = part
            .parse::<usize>()
            .ok()
            .and_then(|i| doc.children(id).nth(i))
        else {
            return false;
        };
        id = next;
    }
    true
}

#[derive(Default)]
pub(super) struct Shared {
    pub scenes: BTreeMap<PathBuf, PathBuf>,
    pub replacements: BTreeMap<String, String>,
    inspected: BTreeSet<String>,
}

impl Shared {
    pub(super) fn include(
        &mut self,
        root: &Path,
        old: &Path,
        rel: &str,
        nodes: &[&str],
    ) -> Result<Option<String>> {
        // Keep the source directory depth for relative extraTextures links.
        let (prefix, tail) = if let Some(tail) = rel.strip_prefix("shared/") {
            ("extraShared", tail)
        } else if rel.starts_with("maps/textures/shared/props/") {
            ("extraMaps", &rel["maps/".len()..])
        } else if let Some(tail) = rel.strip_prefix("placeables/") {
            ("extraPlaceables", tail)
        } else {
            return Ok(None);
        };
        if !super::super::is_plain_path(tail) {
            return Ok(None);
        }
        let Ok(file) = local(old, rel) else {
            return Ok(None);
        };
        let scene = Document::load(&file)?;
        if nodes.is_empty() || !nodes.iter().all(|path| resolves(&scene, path)) {
            return Ok(None);
        }
        let dest = format!("{prefix}/{tail}");
        if root.join(&dest).exists() {
            return Err(t!("Target file is taken: {dest}").into());
        }
        self.scenes.insert(PathBuf::from(&dest), PathBuf::from(rel));
        Ok(Some(dest))
    }

    pub fn building_props(
        &mut self, root: &Path, old: &Path, data: &Path,
        props: BTreeMap<String, BTreeSet<String>>,
    ) -> Result<()> {
        for (name, nodes) in props {
            let Some(source) = name.strip_prefix("$data/").filter(|s| s.ends_with(".i3d")) else {continue};
            if source.strip_prefix("maps/textures/shared/props/").is_some_and(|rel| rel.contains(['/', '\\', ':'])) {continue}
            if super::super::verified::asset(source).is_some_and(|p| data.join(p).is_file()) {continue}
            if data.join(source).is_file() || nodes.contains("") {continue}
            let paths = nodes.iter().map(String::as_str).collect::<Vec<_>>();
            if let Some(dest) = self.include(root, old, source, &paths)? {
                self.replacements.insert(name, dest);
            }
        }
        Ok(())
    }

    pub fn inspect(
        &mut self,
        config: &Document,
        root: &Path,
        data: &Path,
        old: &Path,
        changes: &mut BTreeMap<PathBuf, Vec<u8>>,
    ) -> Result<()> {
        for n in config.iter() {
            let Some(name) = config.get_raw(n, "filename") else {
                continue;
            };
            let Some(rel) = name.strip_prefix("$data/shared/") else {
                continue;
            };
            let source = format!("shared/{rel}");
            if !matches!(
                config.tag(n),
                "wheel" | "dynamicallyLoadedWheel" | "dynamicallyLoadedPart"
            ) {
                continue;
            }
            if config.tag(n) == "dynamicallyLoadedPart" {
                let Some(node) = config.get_raw(n, "node") else {
                    continue;
                };
                if !rel.ends_with(".i3d") || !self.inspected.insert(format!("{name}#{node}")) {
                    continue;
                }
                if let Ok(file) = local(data, &source) {
                    if resolves(&Document::load(&file)?, node) {
                        continue;
                    }
                }
                let nodes = config
                    .iter_tag("dynamicallyLoadedPart")
                    .filter(|&p| config.get_raw(p, "filename") == Some(name))
                    .filter_map(|p| config.get_raw(p, "node"))
                    .collect::<Vec<_>>();
                if let Some(dest) = self.include(root, old, &source, &nodes)? {
                    self.replacements.insert(name.into(), dest);
                }
                continue;
            }
            if !rel.ends_with(".xml") || !self.inspected.insert(name.to_owned()) {
                continue;
            }
            let Ok(file) = local(data, &source) else {
                continue;
            };
            let mut wheel = read(&file)?;
            let mut changed = false;
            for k in wheel.iter().collect::<Vec<_>>() {
                let Some(model) = wheel
                    .get_raw(k, "filename")
                    .and_then(|v| v.strip_prefix("$data/"))
                else {
                    continue;
                };
                if !model.ends_with(".i3d") || data.join(model).is_file() {
                    continue;
                }
                let view = &wheel;
                let nodes = view
                    .iter_tag(view.tag(k))
                    .filter(|&id| view.get_raw(id, "filename") == view.get_raw(k, "filename"))
                    .flat_map(|id| {
                        ["node", "nodeLeft", "nodeRight"]
                            .into_iter()
                            .filter_map(move |key| view.get_raw(id, key))
                    })
                    .collect::<Vec<_>>();
                if let Some(dest) = self.include(root, old, model, &nodes)? {
                    wheel.set(k, "filename", &dest);
                    changed = true;
                }
            }
            if changed {
                let safe = file.strip_prefix(data.canonicalize()?)?;
                let dest = Path::new("convertedWheels").join(safe);
                if root.join(&dest).exists() {
                    return Err(t!("Target of the wheel XML is taken").into());
                }
                self.replacements
                    .insert(name.into(), dest.to_string_lossy().replace('\\', "/"));
                changes.insert(dest, wheel.to_bytes()?);
            }
        }
        Ok(())
    }
    pub fn apply(&self, config: &mut Document) {
        for n in config.iter().collect::<Vec<_>>() {
            if let Some(target) = config
                .get_raw(n, "filename")
                .and_then(|s| self.replacements.get(s))
            {
                config.set(n, "filename", target);
            }
        }
    }
}

pub(super) fn colors(
    old: &Path,
    data: &Path,
    meta: &Document,
    catalog: Option<&catalog::Catalog>,
) -> Result<BTreeMap<String, String>> {
    let mut colors = BTreeMap::new();
    let brands = old.join("shared/brandColors.xml");
    let templates = data.join("shared/brandMaterialTemplates.xml");
    if !templates.is_file() {
        return Ok(colors);
    }
    let fallback;
    let names = if let Some(index) = catalog.filter(|c| !c.brands.is_empty()) {
        &index.brands
    } else {
        let library = read(&templates)?;
        fallback = library
            .iter_tag("template")
            .filter_map(|n| library.get_raw(n, "name").map(str::to_owned))
            .collect::<BTreeSet<_>>();
        &fallback
    };
    let old_doc = if brands.is_file() {
        Some(read(&brands)?)
    } else {
        None
    };
    for doc in old_doc.iter().chain(std::iter::once(meta)) {
        for n in doc.iter_tag("color") {
            if let (Some(key), Some(value)) = (doc.get_raw(n, "name"), doc.get_raw(n, "value")) {
                if names.contains(key) {
                    continue;
                }
                let rgb = value.split_whitespace().take(3).collect::<Vec<_>>();
                if rgb.len() == 3
                    && rgb
                        .iter()
                        .all(|v| v.parse::<f32>().is_ok_and(f32::is_finite))
                {
                    colors.insert(key.to_owned(), rgb.join(" "));
                }
            }
        }
    }
    Ok(colors)
}

pub(super) fn color_values(config: &mut Document, colors: &BTreeMap<String, String>) {
    for n in config.iter().collect::<Vec<_>>() {
        if config.tag(n) == "dashboard" {
            for key in ["baseColor", "emitColor"] {
                if let Some(value) = config.get_raw(n, key).and_then(|k| colors.get(k)) {
                    config.set(n, key, value);
                }
            }
        }
        if config.tag(n).ends_with("Configuration") {
            if let Some(rgb) = config
                .get_raw(n, "materialTemplateName")
                .and_then(|k| colors.get(k))
            {
                if config.get_raw(n, "color").is_none() {
                    config.set(n, "color", rgb);
                }
                config.set(n, "materialTemplateName", "calibratedPaint");
            }
        }
    }
}

// Only replace a simple legacy lamp if the corresponding LS25 model no
// longer contains its static-light node. Keep custom lights and animations.
fn model(doc: &Document) -> Option<&str> {
    let id = doc.find(doc.root(), "filename")?;
    doc.child_nodes(id)
        .iter()
        .find_map(|&n| doc.text(n))
        .map(str::trim)
}

/// Lamps whose model FS25 dropped: the FS25 lamp of the same name and colour,
/// otherwise the FS22 model itself.
pub(super) fn missing_lamp(
    xml: &mut Document,
    paths: &PathConfig,
    root: &Path,
    old: &Path,
    shared: &mut Shared,
    log: &mut Vec<String>,
) -> Result<()> {
    let Some(name) = model(xml).and_then(|s| s.strip_prefix("$data/")).map(str::to_owned) else {
        return Ok(());
    };
    if !super::super::is_plain_path(&name) || paths.data_dir.join(&name).is_file() {
        return Ok(());
    }
    let current = paths.data_dir.join(&name).with_extension("xml");
    if current.is_file() {
        let doc = read(&current)?;
        if doc.tag(doc.root()) == "light" {
            *xml = doc;
            log.push(t!("Light {name} switched to FS25 definition"));
            return Ok(());
        }
    }
    let nodes = xml
        .iter()
        .filter_map(|n| xml.get_raw(n, "node").map(str::to_owned))
        .collect::<Vec<_>>();
    let nodes = nodes.iter().map(String::as_str).collect::<Vec<_>>();
    if let Some(dest) = shared.include(root, old, &name, &nodes)? {
        let id = xml.find(xml.root(), "filename").ok_or(t!("Light model missing"))?;
        let text = xml
            .child_nodes(id)
            .iter()
            .copied()
            .find(|&n| xml.text(n).is_some())
            .ok_or(t!("Light model missing"))?;
        xml.set_text(text, &dest);
        log.push(t!("Error – $data/{name} is missing in FS25, FS22 original copied → {dest}"));
    }
    Ok(())
}

const LIGHTS: [&str; 5] = [
    "defaultLight",
    "brakeLight",
    "turnLightLeft",
    "turnLightRight",
    "reverseLight",
];

pub(super) fn light(xml: &mut Document, path: &Path, data: &Path, log: &mut Vec<String>) -> Result<()> {
    let Some(name) = model(xml).and_then(|s| s.strip_prefix("$data/")) else {
        return Ok(());
    };
    if xml
        .children(xml.root())
        .any(|n| !matches!(xml.tag(n), "filename" | "rootNode" | "rotationNode") && !LIGHTS.contains(&xml.tag(n)))
        || xml
            .iter_tag("defaultLight")
            .map(|n| xml.get_raw(n, "lightTypes"))
            .collect::<BTreeSet<_>>()
            .len() != 1
        || LIGHTS[1..].iter().any(|t| xml.iter_tag(t).count() > 1)
        || xml.iter().any(|n| {
            LIGHTS.contains(&xml.tag(n))
                && (xml.children(n).next().is_some() || xml.get_raw(n, "shaderNode").is_some())
        })
    {
        return Ok(());
    }
    let Ok(file) = local(data, name) else {
        return Ok(());
    };
    // Lamps with two sides have one definition per side next to the model.
    let Some(sibling) = path
        .file_name()
        .map(|n| file.with_file_name(n))
        .into_iter()
        .chain([file.with_extension("xml")])
        .find(|p| p.is_file())
    else {
        return Ok(());
    };
    let scene = Document::load(&file)?;
    let invalid = LIGHTS
        .iter()
        .flat_map(|t| xml.iter_tag(t))
        .filter_map(|n| xml.get_raw(n, "node"))
        .any(|v| dependencies::is_node_index(v) && !resolves(&scene, v));
    if !invalid {
        return Ok(());
    }
    let current = read(&sibling)?;
    let root = |d: &Document| {
        d.find(d.root(), "rootNode")
            .and_then(|n| d.get_raw(n, "node"))
            .map(str::to_owned)
    };
    if current.tag(current.root()) == "light"
        && model(&current) == model(xml)
        && root(xml) == root(&current)
        && current.iter_tag("staticLightCompound").next().is_some()
        && current
            .iter_tag("node")
            .filter_map(|id| current.get_raw(id, "node"))
            .all(|v| resolves(&scene, v))
    {
        log.push(t!("Light definition for {name} adapted to the FS25 model"
        ));
        *xml = current;
    }
    Ok(())
}

pub(super) fn links(
    config: &mut Document,
    scene: &mut Document,
    paths: &PathConfig,
    log: &mut Vec<String>,
) -> Result<()> {
    let mut map = None;
    for n in config.iter().collect::<Vec<_>>() {
        if config.is_removed(n) {
            continue;
        }
        let tag = config.tag(n);
        if !matches!(tag, "sharedLight" | "dynamicallyLoadedPart" | "dashboard") {
            continue;
        }
        let view = map.get_or_insert_with(|| {
            scene::MapDocument::from_document(scene.clone(), None, paths.clone())
        });
        let target = |key| {
            config
                .get_raw(n, key)
                .and_then(|v| placeable::resolve(config, view, v).ok())
        };
        if tag == "dashboard" {
            if config.get_raw(n, "displayType") != Some("EMITTER") {
                continue;
            }
            let Some(link) = config
                .get_raw(n, "node")
                .filter(|s| s.len() >= 4 && !s.contains(['>', '|']))
            else {
                continue;
            };
            let Some(current) = target("node") else {
                continue;
            };
            let Some(group) = scene.parent(current) else {
                continue;
            };
            let Some(id) = scene.get_raw(current, "materialIds") else {
                continue;
            };
            let Some(mat) = scene
                .iter_tag("Material")
                .find(|&m| scene.get_raw(m, "materialId") == Some(id))
            else {
                continue;
            };
            let Some(shader) = scene.get_raw(mat, "customShaderId") else {
                continue;
            };
            if !scene.iter_tag("File").any(|f| {
                scene.get_raw(f, "fileId") == Some(shader)
                    && scene.get_raw(f, "filename") == Some(crate::presets::VEHICLE_SHADER)
            }) {
                continue;
            }
            let mut candidates = scene.descendants(group).filter(|&k| {
                let Some(name) = scene.get_raw(k, "name") else {
                    return false;
                };
                if name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_') != link {
                    return false;
                }
                let Some(id) = scene.get_raw(k, "materialIds") else {
                    return false;
                };
                scene.iter_tag("Material").any(|m| {
                    scene.get_raw(m, "materialId") == Some(id)
                        && scene.children(m).any(|p| {
                            matches!(scene.get_raw(p, "name"), Some("lightControl" | "lightIds0"))
                        })
                })
            });
            if let (Some(k), None) = (candidates.next(), candidates.next()) {
                if let Some(path) = view.index_path(k) {
                    log.push(t!("Dashboard lighting {link} linked to {path}"));
                    config.set(n, "node", &path);
                }
            }
            continue;
        }
        let Some(id) = target("linkNode") else {
            continue;
        };
        let Some(rel) = config
            .get_raw(n, "filename")
            .and_then(|v| v.strip_prefix("$data/"))
        else {
            continue;
        };
        let Ok(file) = local(&paths.data_dir, rel) else {
            continue;
        };
        if scene.get_raw(id, "referenceRuntimeLoaded") == Some("false") {
            continue;
        }
        if scene.get_raw(id, "referenceId").is_some() {
            // The XML selects the actual model and, for multi-root lights,
            // the correct side. Retain the editor preview and all indices.
            scene.set(id, "referenceRuntimeLoaded", "false");
            log.push(t!("Duplicate runtime reference disabled – {rel}"));
        } else if tag == "sharedLight"
            && rel.contains("/reflectors/")
            && config.iter_tag("objectChange").any(|k| {
                config.get_raw(k, "node") == config.get_raw(n, "linkNode")
                    && (config.get_raw(k, "visibilityActive").is_some()
                        || config.get_raw(k, "visibilityInactive").is_some())
            })
            && scene.tag(id) == "TransformGroup"
            && config.attrs(n).count() == 2
        {
            let light = read(&file)?;
            let Some(name) = model(&light) else { continue };
            if light
                .children(light.root())
                .any(|k| !matches!(light.tag(k), "filename" | "rootNode"))
                || light
                    .find(light.root(), "rootNode")
                    .and_then(|k| light.get_raw(k, "node"))
                    != Some("0")
                || !name
                    .strip_prefix("$data/")
                    .is_some_and(|p| local(&paths.data_dir, p).is_ok())
            {
                continue;
            }
            let Some(files) = scene.find(scene.root(), "Files") else {
                continue;
            };
            let existing = scene
                .iter_tag("File")
                .find(|&k| scene.get_raw(k, "filename") == Some(name))
                .and_then(|k| scene.get_raw(k, "fileId"))
                .map(str::to_owned);
            // Other vehicle configurations may already have migrated this
            // reflector in the shared scene. Reuse an exact match only.
            if scene.children(id).next().is_some() {
                if let Some(fid) = existing.as_deref() {
                    if scene.children(id).any(|k| {
                        scene.tag(k) == "ReferenceNode"
                            && scene.get_raw(k, "referenceId") == Some(fid)
                            && scene.get_raw(k, "name") == Some("reflector")
                            && scene.get_raw(k, "referenceRuntimeLoaded") != Some("false")
                    }) {
                        config.remove(n)?;
                    }
                }
                continue;
            }
            let fresh = |key| {
                scene
                    .iter()
                    .filter_map(|k| scene.get_raw(k, key)?.parse::<u32>().ok())
                    .max()
                    .unwrap_or(0)
                    .checked_add(1)
                    .map(|v| v.to_string())
                    .ok_or(t!("No free ID"))
            };
            let node = fresh("nodeId")?;
            let fid = if let Some(v) = existing {
                v
            } else {
                let v = fresh("fileId")?;
                let f = scene.create_element_with("File", &[("fileId", &v), ("filename", name)]);
                scene.append_child(files, f)?;
                v
            };
            let child = scene.create_element_with(
                "ReferenceNode",
                &[
                    ("nodeId", &node),
                    ("referenceId", &fid),
                    ("name", "reflector"),
                ],
            );
            scene.append_child(id, child)?;
            config.remove(n)?;
        }
    }
    Ok(())
}

/// FS25 does not load a shared light at all while its link node is hidden, e.g.
/// by the selected configuration. A child node stays visible itself and still
/// follows the switched parent.
pub(super) fn visible_links(
    config: &mut Document,
    scene: &mut Document,
    paths: &PathConfig,
    log: &mut Vec<String>,
) -> Result<()> {
    let view = scene::MapDocument::from_document(scene.clone(), None, paths.clone());
    let find = |key: &str, n| {
        config
            .get(n, key)
            .and_then(|v| placeable::resolve(config, &view, &v).ok())
    };
    let switched = config
        .iter_tag("objectChange")
        .filter(|&n| {
            config.get_raw(n, "visibilityActive").is_some()
                || config.get_raw(n, "visibilityInactive").is_some()
        })
        .filter_map(|n| find("node", n))
        .collect::<BTreeSet<_>>();
    let lights = config
        .iter_tag("sharedLight")
        .filter_map(|n| Some((n, find("linkNode", n)?)))
        .filter(|&(_, id)| switched.contains(&id) || scene.get_raw(id, "visibility") == Some("false"))
        .filter(|&(_, id)| scene.tag(id) != "ReferenceNode")
        .collect::<Vec<_>>();
    if lights.is_empty() {
        return Ok(());
    }
    let mut next = scene
        .iter()
        .filter_map(|n| scene.get_raw(n, "nodeId")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    let mut links = vec![];
    for (n, id) in lights {
        // The engine drops the children of references. The node keeps its own mesh.
        scene.remove_attr(id, "referenceId");
        scene.remove_attr(id, "referenceRuntimeLoaded");
        let name = format!("{}_light", scene.get_raw(id, "name").unwrap_or("link"));
        let existing = scene
            .children(id)
            .find(|&k| scene.tag(k) == "TransformGroup" && scene.get_raw(k, "name") == Some(&name));
        let child = if let Some(k) = existing {
            k
        } else {
            next = next.checked_add(1).ok_or(t!("No free ID"))?;
            let k = scene.create_element("TransformGroup");
            scene.set(k, "name", &i3dxml::unescape(&name));
            scene.set(k, "nodeId", &next.to_string());
            scene.append_child(id, k)?;
            k
        };
        links.push((n, child));
    }
    let view = scene::MapDocument::from_document(scene.clone(), None, paths.clone());
    let count = links.len();
    for (n, child) in links {
        let path = view.index_path(child).ok_or(t!("Light node without path"))?;
        config.set(n, "linkNode", &path);
    }
    log.push(t!("{count} lights on hideable nodes linked through visible child nodes"));
    Ok(())
}

pub(super) fn fixed_colors(
    mut configs: Vec<&mut Document>,
    scene: &mut Document,
    colors: &BTreeMap<String, String>,
) -> Result<()> {
    // A shared scene may only inherit a fixed color common to every variant.
    if configs.is_empty()
        || configs
            .iter()
            .any(|c| c.iter_tag("designConfiguration").count() != 1)
    {
        return Ok(());
    }
    let mut common = BTreeMap::new();
    for (i, c) in configs.iter().enumerate() {
        let mut current = BTreeMap::new();
        for n in c.iter_tag("material") {
            if c.get_raw(n, "materialTemplateUseColorOnly") != Some("true")
                || !c
                    .parent(n)
                    .is_some_and(|p| c.tag(p) == "designConfiguration")
                || c.attrs(n).count() != 3
                || c.children(n).next().is_some()
            {
                continue;
            }
            let Some(rgb) = c
                .get_raw(n, "materialTemplateName")
                .and_then(|k| colors.get(k))
            else {
                continue;
            };
            let Some(slot) = c.get_raw(n, "materialSlotName") else {
                continue;
            };
            current.insert((slot.to_owned(), rgb), n);
        }
        if i == 0 {
            for (key, n) in current {
                common.insert(key, vec![n]);
            }
        } else {
            common.retain(|key, ids| {
                if let Some(&id) = current.get(key) {
                    ids.push(id);
                    true
                } else {
                    false
                }
            });
        }
    }
    for ((slot, rgb), ids) in common {
        let Some(mat) = scene
            .iter_tag("Material")
            .find(|&k| scene.get_raw(k, "name") == Some(&slot))
        else {
            continue;
        };
        let param = scene
            .children(mat)
            .find(|&k| scene.get_raw(k, "name") == Some("colorScale"));
        if let Some(p) = param {
            scene.set(p, "value", rgb);
            for (config, id) in configs.iter_mut().zip(ids) {
                config.remove(id)?;
            }
        }
    }
    Ok(())
}

// A material name in the I3D alone does not register a slot. Resolve the
// final meshes after shader splitting, before adding any fuel trigger.
pub(super) fn material_refs(
    config: &mut Document,
    scene: &Document,
    paths: &PathConfig,
    binary: &Path,
    current: Option<&[u8]>,
    log: &mut Vec<String>,
) -> Result<Option<Vec<u8>>> {
    let refs = config
        .iter_tag("material")
        .filter(|&n| config.get_raw(n, "refNode").is_some())
        .collect::<Vec<_>>();
    if refs.is_empty() {
        return Ok(None);
    }
    let original;
    let bytes = if let Some(b) = current {
        b
    } else {
        original = fs::read(binary)?;
        &original
    };
    let mut shapes = shapes::ShapesFile::from_bytes(bytes)?;
    if shapes.to_bytes()? != bytes {
        return Err(t!("Shapes roundtrip is not byte-identical").into());
    }
    let map = scene::MapDocument::from_document(scene.clone(), None, paths.clone());
    let mut changed = false;
    for n in refs {
        let slot = |key| -> Option<(u32, String)> {
            let node = placeable::resolve(config, &map, config.get_raw(n, key)?).ok()?;
            let shape = scene.get_raw(node, "shapeId")?;
            let id = shape.parse().ok()?;
            let mesh = shapes.mesh(id)?;
            if mesh.subsets.len() != 1 {
                return None;
            }
            if let Some(name) = mesh
                .material_slots
                .as_ref()
                .and_then(|v| v.first())
                .filter(|v| !v.is_empty())
            {
                return Some((id, name.clone()));
            }
            let material = scene.get_raw(node, "materialIds")?;
            if scene.iter_tag("Shape").any(|s| {
                scene.get_raw(s, "shapeId") == Some(shape)
                    && scene.get_raw(s, "materialIds") != Some(material)
            }) {
                return None;
            }
            let m = scene
                .iter_tag("Material")
                .find(|&m| scene.get_raw(m, "materialId") == Some(material))?;
            let name = scene.get_raw(m, "name")?;
            if name.is_empty()
                || shapes
                    .meshes()
                    .any(|m| m.material_slots.iter().flatten().any(|s| s == name))
            {
                return Some((id, format!("material_{material}_shape_{id}")));
            }
            Some((id, name.to_owned()))
        };
        let (Some(a), Some(b)) = (slot("node"), slot("refNode")) else {
            log.push(t!("Check material change with ambiguous mesh subsets").into());
            continue;
        };
        if a.0 == b.0 || a.1 == b.1 {
            continue;
        }
        for (id, name) in [&a, &b] {
            let Some(shapes::Entity::Mesh(mesh)) = shapes.get_mut(*id) else {
                return Err(t!("Mesh missing").into());
            };
            if mesh.material_slots.as_ref().and_then(|v| v.first()) != Some(name) {
                mesh.material_slots = Some(vec![name.clone()]);
                changed = true;
            }
        }
        config.set(n, "materialSlotName", &a.1);
        config.set(n, "sourceMaterialSlotName", &b.1);
        config.remove_attr(n, "node");
        config.remove_attr(n, "refNode");
        log.push(t!("Material change via mesh slots {} and {}",
            a.1, b.1
        ));
    }
    if !changed {
        return Ok(None);
    }
    shapes.version = 10;
    let bytes = shapes.to_bytes()?;
    let check = shapes::ShapesFile::from_bytes(&bytes)?;
    for m in check.meshes() {
        m.validate()?;
    }
    if check.to_bytes()? != bytes {
        return Err(t!("Material slots cannot be read byte-identically").into());
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The work light of the Rottne has two shapes and a joint in FS22.
    #[test]
    fn lamps_with_several_parts_take_the_fs25_definition() -> Result<()> {
        let data = crate::references::tests::temp_dir("lamp_parts");
        fs::write(
            data.join("lamp.i3d"),
            r#"<i3D><Scene><TransformGroup nodeId="1"><TransformGroup nodeId="2"><Shape nodeId="3"/></TransformGroup></TransformGroup></Scene></i3D>"#,
        )?;
        let model = "<filename>$data/lamp.i3d</filename><rootNode node=\"0\"/>";
        fs::write(
            data.join("lamp.xml"),
            format!(r#"<light>{model}<staticLightCompound><node node="0|0"/><function name="WORK_LIGHT_BACK"/></staticLightCompound><rotationNode name="r" node="0|0"/></light>"#),
        )?;
        let mut xml = Document::parse(format!(
            r#"<light>{model}<defaultLight node="0|0|0" lightTypes="1"/><defaultLight node="0|0|1" lightTypes="1"/><rotationNode name="r" node="0|0"/></light>"#
        ))?;
        light(&mut xml, Path::new("own/lamp.xml"), &data, &mut vec![])?;
        assert!(xml.write().contains("staticLightCompound"), "{}", xml.write());
        Ok(())
    }
}
