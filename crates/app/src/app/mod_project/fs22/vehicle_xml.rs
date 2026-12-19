use super::{data_file, placeable, Document, Path, PathBuf, PathConfig, Result};
use scene::MapDocument;
use std::collections::BTreeMap;
mod configurations;

pub(super) fn prepare(
    xml: &mut Document,
    scene: &Document,
    paths: &PathConfig,
    old: &Path,
    extras: &mut BTreeMap<PathBuf, PathBuf>,
    log: &mut Vec<String>,
) -> Result<()> {
    configurations::convert(xml, scene, log)?;
    // XML paths start at the mod root, including for vehicles in subdirectories.
    let mut fallback = |name: &str| -> Result<Option<String>> {
        let name = name.trim().replace('\\', "/");
        let Some(rel) = name.strip_prefix("$data/") else {
            return Ok(None);
        };
        if !matches!(
            rel.rsplit('.')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "dds" | "png" | "jpg" | "tga"
        ) {
            return Ok(None);
        }
        let Some((source, target)) = data_file(rel, &paths.data_dir, old, true)? else {
            return Ok(None);
        };
        let path = target.to_string_lossy().replace('\\', "/");
        extras.insert(target, source);
        Ok(Some(path))
    };
    if let Some(store) = xml.find(xml.root(), "storeData") {
        for image in xml
            .children(store)
            .filter(|&n| xml.tag(n) == "image")
            .collect::<Vec<_>>()
        {
            for id in xml.child_nodes(image).to_vec() {
                if let Some(raw) = xml.text(id) {
                    if let Some(path) = fallback(&i3dxml::unescape(raw))? {
                        xml.set_text(id, &path);
                    }
                }
            }
        }
    }
    let mut map = None;
    let mut sounds = 0;
    for n in xml.iter().collect::<Vec<_>>() {
        if xml.is_removed(n) {
            continue;
        }
        if let Some(name) = xml.get(n, "textureFilename") {
            if let Some(path) = fallback(&name)? {
                xml.set(n, "textureFilename", &path);
            }
        }
        match xml.tag(n) {
            "sound"
            | "actionSound"
            | "work"
            | "attachSound"
            | "attach"
            | "hydraulic"
            | "dischargeStateSound"
            | "waterSplash"
            | "toggleLights"
            | "turnLight" => {
                let new = match xml.get_raw(n, "template") {
                    Some("defaultHydraulicSound") => "hydraulicOpen02",
                    Some("hydraulicLayerTone") => "hydraulicClose01",
                    Some("FORAGE_WAGON_01") => "tractorPTO",
                    Some("ATTACH_01") => "attach01",
                    Some("WATER_SPLASH_01") => "waterSplash01",
                    Some("SWITCH_01") => "switch01",
                    Some("SWITCH_TURNLIGHT_JD") => "switchTurnlightJD",
                    _ => continue,
                };
                xml.set(n, "template", new);
                sounds += 1;
            }
            "joint" if xml.get_raw(n, "rotDriveRotation") == Some("- - 0") => {
                xml.set(n, "rotDriveRotation", "0 0 0");
            }
            "topArm" => {
                let new = match xml.get_raw(n, "filename") {
                    Some("$data/shared/assets/upperLinks/walterscheid02.i3d") => {
                        Some("walterscheidSO_65_660")
                    }
                    Some("$data/shared/assets/upperLinks/walterscheid01.i3d") => {
                        Some("walterscheidSO_65_460")
                    }
                    _ => None,
                };
                if let Some(model) = new {
                    let path = format!("shared/assets/upperLinks/{model}.xml");
                    if paths.data_dir.join(&path).is_file() {
                        xml.set(n, "filename", &format!("$data/{path}"));
                        if let Some(parent) = xml.parent(n) {
                            if let Some(bottom) = xml.find(parent, "bottomArm") {
                                if xml.get_raw(bottom, "categoryRange").is_none()
                                    && xml.get_raw(bottom, "widthRange").is_none()
                                {
                                    xml.set(bottom, "categoryRange", "2");
                                    log.push(
                                        "Prüfen – Unterlenker auf Kategorie II voreingestellt"
                                            .into(),
                                    );
                                }
                            }
                        }
                    }
                }
                if let Some(color) = xml.get_raw(n, "color").map(str::to_owned) {
                    if !color.contains(' ') && xml.get_raw(n, "materialTemplateName").is_none() {
                        xml.set(n, "materialTemplateName", &color);
                        xml.remove_attr(n, "color");
                    }
                }
            }
            "fillUnit"
                if xml
                    .get_raw(n, "fillTypes")
                    .is_some_and(|s| s.eq_ignore_ascii_case("diesel"))
                    && xml.find(n, "exactFillRootNode").is_none() =>
            {
                log.push("Prüfen – Tankstutzen für Diesel fehlt (exactFillRootNode). Position am Modell festlegen.".into());
            }
            "animationNode"
                if xml.get_raw(n, "class") == Some("ScrollingAnimation")
                    && xml.get_raw(n, "shaderParameterName") == Some("scrollPosition") =>
            {
                xml.set(n, "shaderParameterName", "scrollPos");
                log.push("Kettenanimation auf scrollPos umgestellt".into());
            }
            "input" | "output" if xml.parent(n).is_some_and(|p| xml.tag(p) == "powerTakeOffs") => {
                for (key, target) in [
                    ("color", "materialTemplateName"),
                    ("decalColor", "decalMaterialTemplateName"),
                ] {
                    if let Some(value) = xml.get(n, key).map(|v| v.into_owned()) {
                        if xml.get_raw(n, target).is_none() {
                            xml.set(n, target, &value);
                        }
                        xml.remove_attr(n, key);
                        log.push(format!("Zapfwelle – {key} auf {target} umgestellt"));
                    }
                }
            }
            "sharedLight" => {
                let Some(link) = xml.get_raw(n, "linkNode") else {
                    continue;
                };
                let map = map.get_or_insert_with(|| {
                    MapDocument::from_document(scene.clone(), None, paths.clone())
                });
                let Ok(id) = placeable::resolve(xml, map, link) else {
                    continue;
                };
                // Keep the transform (and its index) intact. Configurable lights may be enabled later.
                if map.document().get_raw(id, "visibility") == Some("false")
                    && !xml.iter().any(|e| xml.get_raw(e, "node") == Some(link))
                {
                    log.push(format!("Ausgeblendete Leuchte ausgelassen – {link}"));
                    xml.remove(n)?;
                }
            }
            _ => {}
        }
    }
    if sounds > 0 {
        log.push(format!("{sounds} Soundvorlagen auf FS25 umgestellt"));
    }
    Ok(())
}
