use super::{data_file, placeable, Document, Path, PathBuf, PathConfig, Result};
use i3dxml::NodeId;
use scene::MapDocument;
use std::collections::BTreeMap;
mod configurations;

pub(super) fn missing_fuel_nodes(xml: &Document) -> Vec<i3dxml::NodeId> {
    xml.iter_tag("fillUnit")
        .filter(|&n| {
            xml.get_raw(n, "fillTypes")
                .is_some_and(|s| s.eq_ignore_ascii_case("diesel"))
                && xml.find(n, "exactFillRootNode").is_none()
        })
        .collect()
}

// Keep parameters for unknown base-game strings and for any translation with placeholders.
pub(super) fn configuration_params(xml: &mut Document, meta: &Document) {
    for n in xml
        .iter()
        .filter(|&n| {
            (xml.tag(n).ends_with("Configuration") || xml.tag(n) == "configurationSet")
                && xml.get_raw(n, "params").is_some()
        })
        .collect::<Vec<_>>()
    {
        let Some(name) = xml.get_raw(n, "name") else {
            continue;
        };
        let fixed = match name.strip_prefix("$l10n_") {
            Some("configuration_valueDefault") => true,
            Some(key) => meta
                .iter_tag("text")
                .find(|&t| meta.get_raw(t, "name") == Some(key))
                .is_some_and(|text| {
                    let mut values = meta
                        .children(text)
                        .flat_map(|lang| meta.child_nodes(lang))
                        .filter_map(|&id| meta.text(id))
                        .peekable();
                    values.peek().is_some() && values.all(|v| !v.contains('%'))
                }),
            None => !name.contains('%') && !name.starts_with('$'),
        };
        if fixed {
            xml.remove_attr(n, "params");
        }
    }
}

/// Transport locks name the exact header they hold. Entries for base-game
/// headers that FS25 no longer has can never match.
pub(super) fn locks(
    xml: &mut Document,
    root: &Path,
    paths: &PathConfig,
    log: &mut Vec<String>,
) -> Result<()> {
    for n in xml.iter_tag("lockPosition").collect::<Vec<_>>() {
        let Some(name) = xml.get(n, "xmlFilename").map(|s| s.into_owned()) else {
            continue;
        };
        let rel = name.strip_prefix("$data/").unwrap_or(&name);
        if rel.starts_with("vehicles/")
            && rel.ends_with(".xml")
            && !paths.data_dir.join(rel).is_file()
            && !root.join(rel).is_file()
        {
            log.push(t!("Transport lock removed – {name} does not exist in FS25"
            ));
            xml.remove(n)?;
        }
    }
    Ok(())
}

type Modifiers = std::collections::BTreeSet<(String, String)>;
type Templates = std::sync::Arc<BTreeMap<String, Modifiers>>;

/// Volume, pitch and filter curves of one sound as (attribute, modifier type).
fn modifiers(doc: &Document, sound: i3dxml::NodeId) -> impl Iterator<Item = (i3dxml::NodeId, (String, String))> + '_ {
    doc.children(sound).flat_map(move |attribute| {
        doc.children(attribute)
            .filter(|&n| doc.tag(n) == "modifier")
            .filter_map(move |n| {
                let kind = doc.get_raw(n, "type")?.to_owned();
                Some((n, (doc.tag(attribute).to_owned(), kind)))
            })
    })
}

/// Names and curves in one game's sound template list. The files do not change while the
/// converter runs, so every path is read once.
fn sound_templates(data: &Path) -> Templates {
    static CACHE: std::sync::Mutex<BTreeMap<PathBuf, Templates>> =
        std::sync::Mutex::new(BTreeMap::new());
    let file = data.join("sounds/soundTemplates.xml");
    let mut cache = CACHE.lock().unwrap();
    cache
        .entry(file.clone())
        .or_insert_with(|| {
            let doc = std::fs::read_to_string(&file)
                .ok()
                .and_then(|s| Document::parse(s.trim_start_matches('\u{feff}')).ok());
            std::sync::Arc::new(
                doc.iter()
                    .flat_map(|d| {
                        d.iter_tag("template").filter_map(|n| {
                            let name = d.get_raw(n, "name")?.to_owned();
                            Some((name, modifiers(d, n).map(|(_, m)| m).collect()))
                        })
                    })
                    .collect(),
            )
        })
        .clone()
}

/// Writes a dropped template out in full. A sound file that only FS22 has comes along.
fn inline_sound(xml: &mut Document, n: NodeId, name: &str, data: &Path, old: &Path, extras: &mut BTreeMap<PathBuf, PathBuf>) -> bool {
    let list = std::fs::read_to_string(old.join("sounds/soundTemplates.xml"))
        .ok()
        .and_then(|s| Document::parse(s.trim_start_matches('\u{feff}')).ok());
    let Some(list) = list else { return false };
    let exists = |t| {
        list.get(t, "file").is_some_and(|f| {
            f.strip_prefix("$data/").is_some_and(|f| {
                let file = data.join(f);
                file.is_file() || file.with_extension("ogg").is_file()
            })
        })
    };
    let template = list.iter_tag("template").find(|&t| list.get_raw(t, "name") == Some(name));
    let Some(template) = template else { return false };
    let mut own = None;
    if !exists(template) {
        let rel = list.get(template, "file").and_then(|f| f.strip_prefix("$data/").map(|f| Path::new(f).with_extension("ogg")));
        let Some(rel) = rel.filter(|r| super::is_plain_path(&r.to_string_lossy().replace('\\', "/")) && old.join(r).is_file()) else { return false };
        let dest = Path::new("extraSounds").join(&rel);
        own = Some(dest.to_string_lossy().replace('\\', "/"));
        extras.insert(dest, old.join(rel));
    }
    for part in list.children(template) {
        let known = xml.children(n).any(|c| xml.tag(c) == list.tag(part));
        if known || list.tag(part) == "sourceRandomization" && !exists(part) {
            continue;
        }
        let Ok(copy) = xml.copy_subtree(&list, part) else { return false };
        if xml.append_child(n, copy).is_err() {
            return false;
        }
    }
    for (key, value) in list.attrs(template) {
        if key != "name" && xml.get_raw(n, key).is_none() {
            xml.set(n, key, value);
        }
    }
    if let Some(file) = own {
        xml.set(n, "file", &file);
    }
    xml.remove_attr(n, "template");
    true
}

/// FS25 spells most FS22 sound templates differently (SLURRY_01 → slurry01).
/// Only names known to FS22 and unknown to FS25 are touched, in any element.
pub(super) fn renamed_sounds(xml: &mut Document, data: &Path, old: &Path, extras: &mut BTreeMap<PathBuf, PathBuf>, log: &mut Vec<String>) {
    let (before, after) = (sound_templates(old), sound_templates(data));
    let plain = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    let mut renamed = BTreeMap::new();
    for n in xml.iter().collect::<Vec<_>>() {
        let Some(name) = xml.get_raw(n, "template").map(str::to_owned) else {
            continue;
        };
        if xml.tag(n) == "material" || after.contains_key(&name) || !before.contains_key(&name) {
            continue;
        }
        if let Some((base, volume, pitch)) = super::verified::small_sound(&name)
            .filter(|(base, ..)| after.contains_key(*base))
        {
            xml.set(n, "template", base);
            for (key, factor) in [("volumeScale", volume), ("pitchScale", pitch)] {
                let own = xml.get_raw(n, key).map_or(Some(1.0), |v| v.trim().parse::<f32>().ok());
                if let Some(own) = own.filter(|_| factor != 1.0) {
                    xml.set(n, key, &(own * factor).to_string());
                }
            }
            renamed.insert(name, base.to_owned());
            continue;
        }
        let target = super::verified::sound(&name)
            .filter(|v| after.contains_key(*v))
            .map(str::to_owned)
            .or_else(|| {
                let key = plain(&name);
                let mut hits = after.keys().filter(|v| plain(v) == key);
                hits.next().filter(|_| hits.next().is_none()).cloned()
            });
        if let Some(target) = target {
            xml.set(n, "template", &target);
            renamed.insert(name, target);
        } else if xml.get_raw(n, "file").is_none() && inline_sound(xml, n, &name, data, old, extras) {
            renamed.insert(name, t!("own sound file").into());
        }
    }
    for (from, to) in renamed {
        log.push(t!("Sound template {from} → {to}"));
    }
}

/// FS25 adds own curve points to those of the template and rejects them when
/// the template already defines the same curve.
fn repeated_modifiers(xml: &mut Document, data: &Path, log: &mut Vec<String>) -> Result<()> {
    let templates = sound_templates(data);
    let mut removed = 0;
    for n in xml.iter().collect::<Vec<_>>() {
        if xml.is_removed(n) {
            continue;
        }
        let Some(known) = xml.get_raw(n, "template").and_then(|t| templates.get(t)) else {
            continue;
        };
        let double = modifiers(xml, n)
            .filter(|(_, m)| known.contains(m))
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        removed += double.len();
        for id in double {
            xml.remove(id)?;
        }
    }
    if removed > 0 {
        log.push(t!("{removed} curve points removed, the FS25 sound template already contains them"));
    }
    Ok(())
}

/// FS25 applies configurations before it knows the moving parts. Switching one
/// that early stops loading the vehicle, the flag moves the changes behind it.
fn late_object_changes(xml: &mut Document, log: &mut Vec<String>) {
    for group in xml
        .iter()
        .filter(|&n| xml.tag(n).ends_with("Configurations"))
        .collect::<Vec<_>>()
    {
        let moving = xml.descendants(group).any(|n| {
            xml.tag(n) == "objectChange"
                && xml.attrs(n).any(|(key, _)| key.starts_with("movingPartUpdate"))
        });
        if moving && xml.get_raw(group, "postLoadObjectChange").is_none() {
            xml.set(group, "postLoadObjectChange", "true");
            log.push(t!("{} are applied only after the movable parts are loaded", xml.tag(group)));
        }
    }
}

/// Every configuration needs its own save ID, otherwise FS25 restores the wrong one.
fn unique_save_ids(xml: &mut Document, log: &mut Vec<String>) {
    let groups = xml
        .iter()
        .filter(|&n| xml.tag(n).ends_with("Configurations"))
        .collect::<Vec<_>>();
    for group in groups {
        let entries = xml
            .children(group)
            .filter_map(|n| Some((n, xml.get_raw(n, "saveId")?.to_owned())))
            .collect::<Vec<_>>();
        let mut used = entries.iter().map(|(_, id)| id.clone()).collect::<std::collections::BTreeSet<_>>();
        let mut seen = std::collections::BTreeSet::new();
        for (n, id) in entries {
            if seen.insert(id.clone()) {
                continue;
            }
            let fresh = (2..).map(|i| format!("{id}_{i}")).find(|v| !used.contains(v)).unwrap();
            log.push(t!("Duplicate saveId {id} → {fresh}"));
            xml.set(n, "saveId", &fresh);
            used.insert(fresh);
        }
    }
}

/// FS25 splits number lists at every space and rejects the empty last entry.
pub(super) fn trim_numbers(xml: &mut Document) {
    for n in xml.iter().collect::<Vec<_>>() {
        let fixed = xml
            .attrs(n)
            .filter(|(_, v)| v.contains(char::is_whitespace))
            .filter_map(|(k, v)| {
                let parts = v.split_whitespace().collect::<Vec<_>>();
                let clean = parts.join(" ");
                (clean != v && !parts.is_empty() && parts.iter().all(|p| p.parse::<f64>().is_ok()))
                    .then(|| (k.to_owned(), clean))
            })
            .collect::<Vec<_>>();
        for (k, v) in fixed {
            xml.set(n, &k, &v);
        }
    }
}

pub(super) fn prepare(
    xml: &mut Document,
    scene: &Document,
    paths: &PathConfig,
    old: &Path,
    extras: &mut BTreeMap<PathBuf, PathBuf>,
    log: &mut Vec<String>,
) -> Result<()> {
    configurations::convert(xml, scene, log)?;
    if let Some(category) = xml
        .find(xml.root(), "storeData")
        .and_then(|s| xml.find(s, "category"))
    {
        let round = xml
            .iter_tag("baleType")
            .filter_map(|n| xml.get_raw(n, "isRoundBale"))
            .collect::<std::collections::BTreeSet<_>>();
        let shape = if round.len() == 1 {
            round.first().copied().map(str::to_owned)
        } else {
            None
        };
        for id in xml.child_nodes(category).to_vec() {
            let target = match (xml.text(id).map(str::trim), shape.as_deref()) {
                (Some("balers"), Some("false")) => "balersSquare",
                (Some("balers"), Some("true")) => "balersRound",
                (Some("sprayerVehicles"), _) => "sprayers",
                (Some("potatoVehicles"), _) => "potatoHarvesting",
                (Some("mowerVehicles"), _) => "mowers",
                (Some("miscVehicles"), _) => "miscDrivables",
                (Some("wood" | "woodHarvesting"), _) => {
                    let has = |tag| xml.find(xml.root(), tag).is_some();
                    match () {
                        _ if has("woodHarvester") && has("motorized") => "forestryHarvesters",
                        _ if has("woodHarvester") => "forestryExcavatorTools",
                        _ if has("woodCrusher") => "woodChippers",
                        _ if has("winch") => "forestryWinches",
                        _ if has("treePlanter") => "forestryPlanters",
                        _ if has("stumpCutter") => "forestryStumpCutters",
                        _ if has("motorized") => "forestryForwarders",
                        _ => "forestryMisc",
                    }
                }
                (Some("animals" | "animalsVehicles"), _) => match xml.get_raw(xml.root(), "type") {
                    Some("mixerWagon" | "drivableMixerWagon") => "forageMixers",
                    Some("strawBlower") => "strawBlowers",
                    _ if xml.find(xml.root(), "strawBlower").is_some() => "strawBlowers",
                    _ => continue,
                },
                _ => continue,
            };
            xml.set_text(id, target);
        }
    }
    trim_numbers(xml);
    renamed_sounds(xml, &paths.data_dir, old, extras, log);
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
    repeated_modifiers(xml, &paths.data_dir, log)?;
    unique_save_ids(xml, log);
    late_object_changes(xml, log);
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
            "airBlower"
            | "alarmSound"
            | "compacting"
            | "rolling"
            | "fill"
            | "grab"
            | "knotCleaning"
            | "reverseDrive"
            | "unload"
            | "wrap"
            | "start"
            | "stop"
            | "gearbox"
            | "sound"
            | "actionSound"
            | "work"
            | "attachSound"
            | "attach"
            | "hydraulic"
            | "dischargeStateSound"
            | "waterSplash"
            | "toggleLights"
            | "switchLight"
            | "turn" | "honk" | "turnLight" => {
                let Some(new) = xml.get_raw(n, "template").and_then(super::verified::sound) else {
                    continue;
                };
                xml.set(n, "template", new);
                sounds += 1;
            }
            "randomlyMovingPart" if xml.get_raw(n, "rotMean").is_some() => {
                let angles = xml
                    .get_raw(n, "rotMean")
                    .unwrap()
                    .split_whitespace()
                    .map(str::parse::<f32>)
                    .collect::<std::result::Result<Vec<_>, _>>();
                if let Ok(v) = angles {
                    if let [a, b] = v.as_slice() {
                        let long_pause = xml.get_raw(n, "pauseMean").is_some_and(|s| {
                            s.split_whitespace()
                                .filter_map(|v| v.parse::<f32>().ok())
                                .any(|t| t >= 1.0)
                        });
                        let sprung = long_pause
                            && xml.find(xml.root(), "cultivator").is_some()
                            && xml.get_raw(n, "isSpeedDependent") == Some("true")
                            && xml.get_raw(n, "preset").is_none();
                        let mut angle = (b - a).abs();
                        if sprung {
                            // Use the slower LS25 cultivator profile for isolated deflections.
                            angle = angle.min(5.0);
                            xml.set(n, "preset", "CULTIVATOR");
                            if xml.get_raw(n, "speedScale").is_none() {
                                xml.set(n, "speedScale", "0.4");
                            }
                        }
                        if xml.get_raw(n, "rotMax").is_none() {
                            xml.set(n, "rotMax", &angle.to_string());
                        }
                        for key in [
                            "rotMean",
                            "rotVariance",
                            "rotTimeMean",
                            "rotTimeVariance",
                            "pauseMean",
                            "pauseVariance",
                        ] {
                            xml.remove_attr(n, key);
                        }
                        log.push(if sprung {t!("Spring movement approximated to the FS25 cultivator, check deflection and speed")}else{t!("Random movement switched to an angle range, check FS25 default times")}.into());
                    }
                }
            }
            "tire" if xml.parent(n).is_some_and(|p| xml.tag(p) == "wheel") => {
                care_wheel(xml, n);
            }
            "fruitExtraObject" => {
                if let Some(v) = xml.get_raw(n, "anim").map(str::to_owned) {
                    if xml.get_raw(n, "animationName").is_none() {
                        xml.set(n, "animationName", &v);
                    }
                    xml.remove_attr(n, "anim");
                }
                if xml.get_raw(n, "isDefault") == Some("true") {
                    for key in ["fruitType", "fillType"] {
                        xml.remove_attr(n, key);
                    }
                }
            }
            "mountCollisionMask"
                if xml
                    .parent(n)
                    .is_some_and(|p| xml.tag(p) == "dynamicMountAttacher") =>
            {
                let fork = super::vehicle::rename(xml, n, "fork")?;
                xml.remove_attr(fork, "collisionMask");
            }
            "bottomArm" => {
                if default_category(xml, n, "2") {
                    log.push(t!("Lower links without width – check category II").into());
                }
            }
            "levelerNode" => {
                for key in ["minDropHeight", "maxDropHeight"] {
                    xml.remove_attr(n, key);
                }
            }
            "hose" | "local"
                if xml.get_raw(n, "color").is_some()
                    && xml.parent(n).is_some_and(|p| {
                        matches!(
                            xml.tag(p),
                            "powerTakeOffs" | "connectionHoses" | "localHose"
                        )
                    }) =>
            {
                let color = xml.get_raw(n, "color").unwrap().to_owned();
                if xml.get_raw(n, "type") == Some("CABLE_BOUNDLE") {
                    xml.set(n, "type", "CABLE_BUNDLE");
                }
                if xml.get_raw(n, "materialTemplateName").is_none() {
                    let value = color
                        .split_whitespace()
                        .take(3)
                        .collect::<Vec<_>>()
                        .join(" ");
                    xml.set(n, "materialTemplateName", &value);
                    xml.remove_attr(n, "color");
                }
            }
            // The wheel node itself is already the default drive node.
            "physics"
                if xml.get_raw(n, "driveNode").is_some()
                    && xml.get_raw(n, "driveNode") == xml.get_raw(n, "repr") =>
            {
                xml.remove_attr(n, "driveNode");
            }
            "objectChange" => {
                for key in ["centerOfMassActive", "centerOfMassInactive"] {
                    let Some(value) = xml.get_raw(n, key).map(str::to_owned) else {
                        continue;
                    };
                    if value.split_whitespace().any(|p| p.parse::<f32>().is_err()) {
                        // The game ignores such a vector, too. The missing number is unknown.
                        xml.remove_attr(n, key);
                        log.push(t!("Check – invalid center of mass \"{value}\" removed"));
                    }
                }
            }
            "joint" if xml.get_raw(n, "rotDriveRotation") == Some("- - 0") => {
                xml.set(n, "rotDriveRotation", "0 0 0");
            }
            "topArm" => {
                if let Some(old) = xml
                    .get_raw(n, "filename")
                    .and_then(|v| v.strip_prefix("$data/shared/assets/upperLinks/"))
                    .and_then(|v| v.strip_suffix(".i3d"))
                    .filter(|v| !v.contains(['/', '\\']))
                {
                    let path = format!("shared/assets/upperLinks/{old}.xml");
                    if paths.data_dir.join(&path).is_file()
                        && paths
                            .data_dir
                            .join(format!("shared/assets/upperLinks/{old}.i3d"))
                            .is_file()
                    {
                        xml.set(n, "filename", &format!("$data/{path}"));
                    }
                }
                for (key, target) in [
                    ("color", "materialTemplateName"),
                    ("color2", "materialTemplateName2"),
                    ("decalColor", "decalMaterialTemplateName"),
                ] {
                    if let Some(color) = xml.get_raw(n, key).map(str::to_owned) {
                        // FS25 takes a template name or exactly three color values.
                        let value = color.split_whitespace().take(3).collect::<Vec<_>>().join(" ");
                        if xml.get_raw(n, target).is_none() {
                            xml.set(n, target, &value);
                        }
                        xml.remove_attr(n, key);
                    }
                }
            }
            "cutter"
                if xml
                    .get_raw(n, "fruitTypeCategories")
                    .is_some_and(|v| v.eq_ignore_ascii_case("pickup"))
                    && xml.get_raw(n, "useWindrowed") == Some("true")
                    && xml.get_raw(n, "fillTypeConverter").is_none()
                    && xml.iter_tag("workArea").any(|a| {
                        xml.get_raw(a, "functionName") == Some("processPickupCutterArea")
                    }) =>
            {
                for key in ["fruitTypeCategories", "fruitTypeConverter", "useWindrowed"] {
                    xml.remove_attr(n, key);
                }
                xml.set(n, "fillTypeConverter", "PICKUPHEADER_GRASS");
                log.push(t!("Windrow pickup switched to PICKUPHEADER_GRASS").into());
            }
            "pipeNode" => {
                for key in ["minRotationLimits", "maxRotationLimits"] {
                    if let Some(value) = xml.get_raw(n, key) {
                        let parts: Vec<_> = value.split_whitespace().collect();
                        if parts.len() == 3 && parts.contains(&"-") {
                            let fixed = parts
                                .into_iter()
                                .map(|p| if p == "-" { "0" } else { p })
                                .collect::<Vec<_>>()
                                .join(" ");
                            xml.set(n, key, &fixed);
                        }
                    }
                }
            }
            "hose" | "target" if xml.get_raw(n, "type") == Some("CABLE_BOUNDLE") => {
                xml.set(n, "type", "CABLE_BUNDLE");
            }
            "animationNode"
                if xml.get_raw(n, "shaderParameterName") == Some("scrollPosition")
                    && matches!(xml.get_raw(n, "class"), None | Some("ScrollingAnimation")) =>
            {
                xml.set(n, "shaderParameterName", "scrollPos");
                log.push(t!("Chain animation switched to scrollPos").into());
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
                        log.push(t!("PTO – {key} switched to {target}"));
                    }
                }
            }
            "reverseLight" if xml.parent(n).is_some_and(|p| xml.tag(p) == "reverseLights") => {
                let group = xml.parent(n).unwrap();
                let Some(high) = xml.parent(group)
                    .and_then(|lights| xml.find(lights, "realLights"))
                    .and_then(|real| xml.find(real, "high"))
                else {
                    continue;
                };
                let Some(link) = xml.get_raw(n, "node") else {
                    continue;
                };
                let view = map.get_or_insert_with(|| {
                    MapDocument::from_document(scene.clone(), None, paths.clone())
                });
                if placeable::resolve(xml, view, link).is_ok_and(|id| scene.tag(id) == "Light") {
                    xml.remove_attr(n, "intensity");
                    let index = xml.children(high).count();
                    xml.move_node(n, high, index)?;
                    if xml.children(group).next().is_none() {
                        xml.remove(group)?;
                    }
                    log.push(t!("Reverse light converted to a real light source").into());
                }
            }
            "defaultLight" if xml.get_raw(n, "shaderNode").is_some() => {
                let view = map.get_or_insert_with(|| {
                    MapDocument::from_document(scene.clone(), None, paths.clone())
                });
                let Ok(group) =
                    placeable::resolve(xml, view, xml.get_raw(n, "shaderNode").unwrap())
                else {
                    continue;
                };
                if scene.tag(group) != "TransformGroup" || xml.children(n).next().is_some() {
                    continue;
                }
                let targets = scene
                    .descendants(group)
                    .filter(|&id| scene.tag(id) == "Shape")
                    .filter(|&id| {
                        scene.get_raw(id, "materialIds").is_some_and(|ids| {
                            i3dxml::id_list(ids).flatten().any(|mid| {
                                scene.iter_tag("Material").any(|mat| {
                                    scene.get_raw(mat, "materialId").is_some_and(|id| id.parse() == Ok(mid))
                                        && matches!(
                                            scene.get_raw(mat, "customShaderVariation"),
                                            Some("staticLight" | "staticLight_vertex")
                                        )
                                })
                            })
                        })
                    })
                    .filter_map(|id| view.index_path(id))
                    .collect::<Vec<_>>();
                if let Some(first) = targets.first() {
                    let parent = xml.parent(n).unwrap();
                    xml.set(n, "shaderNode", first);
                    for path in targets.iter().skip(1) {
                        let child = xml.create_element("defaultLight");
                        let attrs = xml
                            .attrs(n)
                            .map(|(k, v)| (k.to_owned(), i3dxml::unescape(v).into_owned()))
                            .collect::<Vec<_>>();
                        for (k, v) in attrs {
                            xml.set(child, &k, &v);
                        }
                        xml.set(child, "shaderNode", path);
                        xml.append_child(parent, child)?;
                    }
                    log.push(t!("Light group split into {} static light shapes",
                        targets.len()
                    ));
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
                    log.push(t!("Hidden light skipped – {link}"));
                    xml.remove(n)?;
                }
            }
            _ => {}
        }
    }
    if sounds > 0 {
        log.push(t!("{sounds} sound templates switched to FS25"));
    }
    Ok(())
}

/// FS25 reads `isCareWheel` from the wheel or its configuration, no longer from the tire.
pub(super) fn care_wheel(xml: &mut Document, tire: NodeId) {
    let (Some(value), Some(parent)) = (xml.get_raw(tire, "isCareWheel").map(str::to_owned), xml.parent(tire)) else {
        return;
    };
    if xml.get_raw(parent, "isCareWheel").is_none() {
        xml.set(parent, "isCareWheel", &value);
    }
    xml.remove_attr(tire, "isCareWheel");
}

/// Sets the category of a lower link without category or width. `true` if it was missing.
pub(super) fn default_category(xml: &mut Document, bottom_arm: NodeId, category: &str) -> bool {
    let missing = ["categoryRange", "widthRange"].iter().all(|k| xml.get_raw(bottom_arm, k).is_none());
    if missing {
        xml.set(bottom_arm, "categoryRange", category);
    }
    missing
}
