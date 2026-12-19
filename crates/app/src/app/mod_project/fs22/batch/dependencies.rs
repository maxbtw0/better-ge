use super::*;

pub(super) fn scenes(xml: &Document, root: &Path) -> Result<Vec<PathBuf>> {
    let mut files = vec![];
    let mut add = |name: &str| -> Result<()> {
        if !name.starts_with('$') && name.to_ascii_lowercase().ends_with(".i3d") {
            files.push(local(root, name)?.strip_prefix(root)?.to_owned());
        }
        Ok(())
    };
    for n in xml.iter() {
        match xml.tag(n) {
            "tire" | "innerRim" | "outerRim" => {
                if let Some(name) = xml.get(n, "filename") {
                    add(&name)?
                }
            }
            "filename" if xml.tag(xml.root()) == "light" => {
                for &id in xml.child_nodes(n) {
                    if let Some(name) = xml.text(id) {
                        add(&i3dxml::unescape(name.trim()))?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(files)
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
        let Some(size) = stem.split('_').enumerate().find_map(|(i, part)| {
            let size = stem.split('_').skip(i).collect::<Vec<_>>().join("_");
            (part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit()) && size.contains('R'))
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
