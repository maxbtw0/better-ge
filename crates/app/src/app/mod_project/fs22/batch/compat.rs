use super::*;

// Color-mask materials in LS22 can use an all-black RGB payload solely as an
// opacity mask. LS25 multiplies this by colorScale. Write a separate white
// RGBA8 DDS with the original alpha at every mip, never change the source.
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
    // DDS_HEADER with pitch, mip count, DX10 pixel format. Single 2D array slice.
    let mut header = [0u32; 37];
    header[0] = u32::from_le_bytes(*b"DDS ");
    header[1] = 124;
    header[2] = 0x2100f;
    header[3] = tex.height;
    header[4] = tex.width;
    header[5] = tex.width * 4;
    header[7] = tex.mips.len() as u32;
    header[19] = 32;
    header[20] = 4;
    header[21] = u32::from_le_bytes(*b"DX10");
    header[27] = if tex.mips.len() > 1 { 0x401008 } else { 0x1000 };
    header[32] = 28;
    header[33] = 3;
    header[35] = 1;
    let mut bytes = header
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    for level in 0..tex.mips.len() {
        for p in tex.decode_level(level)?.chunks_exact(4) {
            bytes.extend([255, 255, 255, p[3]]);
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
                log.push(format!("Alphamaske {name} prüfen – {e}"));
                continue;
            }
        };
        next = next.checked_add(1).ok_or("Keine freie Textur-ID")?;
        let filename = format!(
            "{}_mask_{next}.dds",
            scene.file_stem().unwrap().to_string_lossy()
        );
        let target = base.join(&filename);
        if root.join(&target).exists() || changes.contains_key(&target) {
            return Err("Ziel der Alphamaske belegt".into());
        }
        changes.insert(target, mask);
        let f = doc.create_element_with(
            "File",
            &[("fileId", &next.to_string()), ("filename", &filename)],
        );
        doc.append_child(files, f)?;
        doc.set(texture, "fileId", &next.to_string());
        cache.insert(id, Some(next));
        log.push(format!(
            "Alphamaske {filename} mit neutraler Grundfarbe erzeugt"
        ));
    }
    Ok(())
}

// Only substitute missing base-game samples for an exact sound event match.
pub(super) fn sound_templates(
    xml: &mut Document,
    data: &Path,
    log: &mut Vec<String>,
) -> Result<()> {
    let library = data.join("sounds/soundTemplates.xml");
    if !library.is_file() {
        return Ok(());
    }
    let mut templates = None;
    for n in xml.iter().collect::<Vec<_>>() {
        let Some(rel) = xml
            .get_raw(n, "file")
            .and_then(|v| v.strip_prefix("$data/sounds/"))
        else {
            continue;
        };
        if xml.get_raw(n, "template").is_some() || !rel.ends_with(".wav") {
            continue;
        }
        let file = data.join("sounds").join(rel);
        if file.is_file() || file.with_extension("ogg").is_file() {
            continue;
        }
        if templates.is_none() {
            templates = Some(read(&library)?);
        }
        let doc = templates.as_ref().unwrap();
        let event = xml.tag(n).to_owned();
        if doc
            .iter_tag("template")
            .any(|id| doc.get_raw(id, "name") == Some(&event))
        {
            log.push(format!(
                "Fehlenden Sound {rel} durch Vorlage {event} ersetzt"
            ));
            xml.remove_attr(n, "file");
            xml.set(n, "template", &event);
        }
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
                return Err("Ziel der Sound-XML belegt".into());
            }
            config.set(n, "filename", &path.to_string_lossy().replace('\\', "/"));
            changes.insert(path, sound.to_bytes()?);
            log.push(format!(
                "{count} fehlende Soundknoten an Hauptkomponente gebunden"
            ));
        }
    }
    Ok(())
}

fn resolves(doc: &Document, path: &str) -> bool {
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
    fn include(
        &mut self,
        root: &Path,
        old: &Path,
        rel: &str,
        nodes: &[&str],
    ) -> Result<Option<String>> {
        let Some(tail) = rel.strip_prefix("shared/") else {
            return Ok(None);
        };
        if tail.contains([':', '\\'])
            || !Path::new(tail)
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return Ok(None);
        }
        let Ok(file) = local(old, rel) else {
            return Ok(None);
        };
        let scene = Document::load(&file)?;
        if nodes.is_empty() || !nodes.iter().all(|path| resolves(&scene, path)) {
            return Ok(None);
        }
        let dest = format!("extraShared/{tail}");
        if root.join(&dest).exists() {
            return Err(format!("Zieldatei belegt: {dest}").into());
        }
        self.scenes.insert(PathBuf::from(&dest), PathBuf::from(rel));
        Ok(Some(dest))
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
                    return Err("Ziel der Rad-XML belegt".into());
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

pub(super) fn colors(old: &Path, data: &Path, meta: &Document) -> Result<BTreeMap<String, String>> {
    let mut colors = BTreeMap::new();
    let brands = old.join("shared/brandColors.xml");
    let templates = data.join("shared/brandMaterialTemplates.xml");
    if !templates.is_file() {
        return Ok(colors);
    }
    let library = read(&templates)?;
    let names = library
        .iter_tag("template")
        .filter_map(|n| library.get_raw(n, "name"))
        .collect::<BTreeSet<_>>();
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
