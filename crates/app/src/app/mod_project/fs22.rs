//! FS22 → FS25 für einzelne Gebäude. Erst prüfen, dann eine neue Kopie anlegen.
mod placeable;
use super::{fs, Path, PathBuf, Result};
use i3dxml::Document;
use scene::{collision::CollisionFlags, PathConfig};
use std::io::Write;

fn suggested_name(stem: &str) -> String {
    let name = stem
        .get(..5)
        .filter(|s| s.eq_ignore_ascii_case("FS22_"))
        .map_or(stem, |_| &stem[5..]);
    format!("FS25_{name}")
}

pub(super) fn prompt(input: &Path, desc: &Path, paths: &PathConfig) -> Result<Option<PathBuf>> {
    let source = if input == desc {
        desc.parent().unwrap()
    } else {
        input
    };
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let dialog = rfd::FileDialog::new()
        .set_title("FS25 – Ort und Namen des neuen Mod-Ordners wählen")
        .set_file_name(suggested_name(&stem));
    let Some(dest) = crate::file_dialog::with_dir(dialog, source.parent().unwrap()).save_file()
    else {
        return Ok(None);
    };
    let mut old = PathBuf::from("S:/SteamLibrary/steamapps/common/Farming Simulator 22/data");
    if !old.is_dir() {
        old = paths
            .data_dir
            .parent()
            .and_then(Path::parent)
            .unwrap_or(Path::new(""))
            .join("Farming Simulator 22/data");
    }
    convert(desc, &dest, paths, &old).map(Some)
}

fn local(root: &Path, name: &str) -> Result<PathBuf> {
    let path = root.join(name);
    if name.contains(':')
        || Path::new(name).is_absolute()
        || !path.is_file()
        || !path.canonicalize()?.starts_with(root.canonicalize()?)
    {
        return Err(format!("Datei fehlt oder liegt außerhalb des Mods: {name}").into());
    }
    Ok(path.canonicalize()?)
}

fn building(root: &Path, desc: &Document) -> Result<(PathBuf, PathBuf, Document)> {
    let items = desc.iter_tag("storeItem").collect::<Vec<_>>();
    let [item] = items.as_slice() else {
        return Err("Nur Mods mit genau einem Shop-Eintrag werden unterstützt.".into());
    };
    let file = local(
        root,
        desc.get_raw(*item, "xmlFilename").ok_or("Shop-XML fehlt")?,
    )?;
    let xml = Document::parse(fs::read_to_string(&file)?)?;
    let r = xml.root();
    let supported = match xml.get_raw(r, "type").unwrap_or("") {
        "simplePlaceable" | "workshop" | "garageWorkshop" | "garageSolarPanels" => true,
        "sellingStation" | "productionPoint" => xml.iter_tag("woodTrigger").next().is_some(),
        "cowHusbandry" | "pigHusbandry" | "horseHusbandry" | "sheepHusbandry"
        | "chickenHusbandry" => xml.find(r, "husbandry").is_some(),
        _ => false,
    };
    if xml.tag(r) != "placeable"
        || !supported
        || ["silo", "storages", "parentFile"]
            .iter()
            .any(|tag| xml.find(r, tag).is_some())
        || desc.iter_tag("maps").next().is_some()
        || desc.iter_tag("extraSourceFiles").next().is_some()
    {
        return Err("Dieser Gebäudetyp oder Mod mit Skripten wird noch nicht unterstützt.".into());
    }
    let filename = xml
        .find(r, "base")
        .and_then(|b| xml.find(b, "filename"))
        .and_then(|n| xml.child_nodes(n).first())
        .and_then(|&n| xml.text(n))
        .ok_or("base/filename fehlt")?;
    let scene = local(root, filename.trim())?;
    if !scene
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("i3d"))
    {
        return Err("I3D erwartet".into());
    }
    Ok((scene, file, xml))
}

fn collisions(xml: &mut Document, roles: &placeable::Roles) -> Result<()> {
    let flags = CollisionFlags::builtin();
    let scene = xml.find(xml.root(), "Scene").ok_or("Scene fehlt")?;
    for id in xml.descendants(scene).collect::<Vec<_>>() {
        if let Some(value) = xml
            .get_raw(id, "buildNavMeshMask")
            .and_then(|v| v.parse::<u32>().ok())
        {
            xml.set(id, "buildNavMeshMask", &format!("{value:#x}"));
        }
        let yes = |key| matches!(xml.get_raw(id, key), Some("true" | "1"));
        let legacy = xml.get_raw(id, "collisionMask");
        let filtered = xml.get_raw(id, "collisionFilterGroup").is_some()
            || xml.get_raw(id, "collisionFilterMask").is_some();
        let role = roles.get(&id).copied();
        if role.is_none() && legacy.is_none() && filtered {
            if !(yes("static") || yes("kinematic"))
                || yes("trigger")
                || !["collisionFilterGroup", "collisionFilterMask"]
                    .iter()
                    .all(|k| {
                        matches!(xml.get_raw(id, k), None | Some("255"))
                            || xml
                                .get_raw(id, k)
                                .is_some_and(|s| s.eq_ignore_ascii_case("0xff"))
                    })
            {
                continue;
            }
        } else if role.is_none()
            && legacy.is_none()
            && !yes("static")
            && !yes("kinematic")
            && !yes("dynamic")
            && !yes("trigger")
        {
            continue;
        }
        let raw = legacy.unwrap_or("255");
        let mask: u32 = match raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
            Some(hex) => u32::from_str_radix(hex, 16)?,
            None => raw.parse()?,
        };
        let preset = if let Some(role) = role {
            if role != "EXACT_FILL_ROOT_NODE" {
                if !yes("static") && !yes("kinematic") && !yes("dynamic") {
                    xml.set(id, "static", "true");
                }
                xml.set(id, "trigger", "true");
            }
            role
        } else {
            match (yes("trigger"), mask) {
                (false, 255 | 8194 | 0xffffffff) if yes("static") || yes("kinematic") => {
                    "PLACEABLE_BUILDING"
                }
                (false, 524288) => "TIP_BLOCKING_COL",
                (false, 131072) => "ANIMAL_POSITIONING_COL",
                (true, 1048576) => "PLAYER_TRIGGER",
                (true, 2097152) => "VEHICLE_TRIGGER",
                (true, 3145728) => "PLAYER_VEHICLE_TRIGGER",
                (true, 16779264) => "WOOD_TRIGGER",
                (true, 16777216) => "DYN_OBJECT_TRIGGER",
                (false, 1073741824) => "EXACT_FILL_ROOT_NODE",
                (true, 1073741824 | 1075838976) => "FILL_TRIGGER",
                _ => {
                    return Err(format!(
                        "Unbekannte FS22-Kollision bei {} (Maske {raw})",
                        xml.get_raw(id, "name").unwrap_or("?")
                    )
                    .into())
                }
            }
        };
        let p = flags
            .presets
            .iter()
            .find(|p| p.name == preset)
            .ok_or("Kollisionspreset fehlt")?;
        xml.remove_attr(id, "collisionMask");
        xml.set(id, "collisionFilterGroup", &format!("{:#x}", p.group));
        xml.set(id, "collisionFilterMask", &format!("{:#x}", p.mask));
    }
    Ok(())
}

fn texture(path: &Path) -> Option<PathBuf> {
    [path.to_owned(), path.with_extension("dds")]
        .into_iter()
        .find(|p| p.is_file())
}

#[derive(Default)]
struct Resources {
    textures: Vec<(PathBuf, PathBuf)>,
    replaced_shaders: Vec<PathBuf>,
}

fn resources(
    xml: &mut Document,
    base: &Path,
    root: &Path,
    data: &Path,
    old: &Path,
) -> Result<Resources> {
    let shaders = xml
        .iter_tag("Material")
        .filter_map(|m| xml.get_raw(m, "customShaderId").map(str::to_owned))
        .collect::<Vec<_>>();
    let mut plan = Resources::default();
    for id in xml.iter_tag("File").collect::<Vec<_>>() {
        let name = xml
            .get(id, "filename")
            .ok_or("Dateipfad fehlt")?
            .replace('\\', "/");
        let path = Path::new(&name);
        let file = path.file_name().ok_or("Dateiname fehlt")?;
        if shaders
            .iter()
            .any(|s| Some(s.as_str()) == xml.get_raw(id, "fileId"))
            || name.to_ascii_lowercase().ends_with("shader.xml")
        {
            let shader = Path::new("shaders").join(file);
            local(data, shader.to_str().ok_or("Shadername ungültig")?)?;
            if !name.starts_with("$data/") && path.is_relative() {
                if let Ok(source) = base.join(path).canonicalize() {
                    if source.starts_with(root)
                        && source
                            .extension()
                            .is_some_and(|s| s.eq_ignore_ascii_case("xml"))
                    {
                        plan.replaced_shaders.push(source);
                    }
                }
            }
            xml.set(
                id,
                "filename",
                &format!("$data/shaders/{}", file.to_string_lossy()),
            );
            continue;
        }
        let is_texture = matches!(
            path.extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase()
                .as_str(),
            "png" | "dds" | "jpg" | "tga"
        );
        let Some(rel) = name.strip_prefix("$data/") else {
            let src = base.join(path);
            let found = if is_texture { texture(&src) } else { Some(src) };
            if !found
                .is_some_and(|p| p.is_file() && p.canonicalize().is_ok_and(|p| p.starts_with(root)))
            {
                return Err(format!("Lokale Datei fehlt oder ist extern: {name}").into());
            }
            continue;
        };
        if rel.contains(':')
            || Path::new(rel)
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err("Ungültiger $data-Pfad".into());
        }
        let target = data.join(rel);
        if target.is_file() || (is_texture && texture(&target).is_some()) {
            continue;
        }
        if !is_texture {
            return Err(format!("In FS25 fehlt {name}").into());
        }
        let src = texture(&old.join(rel))
            .ok_or_else(|| format!("Textur {name} fehlt auch in {}", old.display()))?;
        if !src.canonicalize()?.starts_with(old.canonicalize()?) {
            return Err("Ungültige Texturquelle".into());
        }
        let extra = Path::new("extraTextures").join(src.strip_prefix(old)?);
        if !plan.textures.iter().any(|(s, _)| s == &src) {
            plan.textures.push((src, extra.clone()));
        }
        let prefix = "../".repeat(base.strip_prefix(root)?.components().count());
        xml.set(
            id,
            "filename",
            &format!("{prefix}{}", extra.to_string_lossy().replace('\\', "/")),
        );
    }
    Ok(plan)
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect(&entry.path(), out)?
        } else if kind.is_file() {
            out.push(entry.path())
        } else {
            return Err("Verknüpfungen im Mod werden nicht unterstützt".into());
        }
    }
    Ok(())
}

/// Only preserve an external reference if its scene and navigation data are
/// actually available to FS25. Never follow paths outside the mod or game data.
fn external_navigation(xml: &Document, root: &Path, paths: &PathConfig) -> Result<Option<PathBuf>> {
    let Some(name) = xml
        .find(xml.root(), "husbandry")
        .and_then(|h| xml.find(h, "animals"))
        .and_then(|a| xml.find(a, "navigation"))
        .and_then(|n| xml.get(n, "filename"))
    else {
        return Ok(None);
    };
    let (base, relative) = match name.strip_prefix("$data/") {
        Some(path) => (paths.data_dir.as_path(), path),
        None => (root, name.as_ref()),
    };
    // FS22 base-game references may have disappeared in FS25. In that case
    // the existing shape-based conversion can still provide navigation.
    if !base.join(relative).exists() {
        return Ok(None);
    }
    let file = local(base, relative)?;
    let nav = Document::load(&file)?;
    let scene = nav
        .find(nav.root(), "Scene")
        .ok_or("Externe NavMesh-I3D ohne Scene")?;
    let node = nav
        .descendants(scene)
        .find(|&n| nav.tag(n) == "NavigationMesh")
        .ok_or("Externe NavMesh-I3D ohne NavigationMesh")?;
    let id = nav
        .get_raw(node, "shapeId")
        .ok_or("NavMesh ohne shapeId")?
        .parse::<u32>()?;
    let shapes = nav
        .find(nav.root(), "Shapes")
        .and_then(|n| nav.get(n, "externalShapesFile"))
        .ok_or("Externe NavMesh-I3D ohne Shapes-Datei")?;
    let rel = file
        .parent()
        .unwrap()
        .strip_prefix(base.canonicalize()?)?
        .join(shapes.as_ref());
    let binary = local(base, rel.to_str().ok_or("Ungültiger NavMesh-Pfad")?)?;
    if !matches!(
        shapes::ShapesFile::load(binary)?.get(id),
        Some(shapes::Entity::NavMesh(_))
    ) {
        return Err(format!("Kein NavMesh für shapeId {id} in {name}").into());
    }
    Ok(Some(file))
}

fn convert(desc: &Path, dest: &Path, paths: &PathConfig, old: &Path) -> Result<PathBuf> {
    let desc = desc.canonicalize()?;
    let root = desc.parent().unwrap();
    let parent = dest.parent().ok_or("Zielordner fehlt")?.canonicalize()?;
    let name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("Mod-Name fehlt")?;
    if !name.starts_with(|c: char| c.is_ascii_alphabetic())
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err("Mod-Ordner ohne Endung angeben. Mit einem Buchstaben beginnen und nur A–Z, a–z, Ziffern und _ verwenden.".into());
    }
    if dest.exists()
        || parent.starts_with(root)
        || paths.is_protected(dest)
        || PathConfig::with_data_dir(old).is_protected(dest)
    {
        return Err(
            "Bitte einen neuen Ordner außerhalb von Quellmod und Spielverzeichnissen wählen."
                .into(),
        );
    }
    let mut meta = Document::parse(fs::read_to_string(&desc)?)?;
    let (scene, file, mut building_xml) = building(root, &meta)?;
    let external = external_navigation(&building_xml, root, paths)?;
    let mut xml = Document::load(&scene)?;
    let roles = placeable::prepare(&mut building_xml, &xml, paths, external.is_some())?;
    collisions(&mut xml, &roles)?;
    let extras = resources(
        &mut xml,
        scene.parent().unwrap(),
        root,
        &paths.data_dir,
        old,
    )?;
    if let Some(name) = xml
        .iter_tag("Shapes")
        .next()
        .and_then(|n| xml.get_raw(n, "externalShapesFile"))
    {
        local(
            root,
            scene
                .parent()
                .unwrap()
                .strip_prefix(root)?
                .join(name)
                .to_str()
                .ok_or("Shapes-Pfad ungültig")?,
        )?;
    }
    meta.set(meta.root(), "descVersion", "100");
    let bytes = xml.to_bytes()?;
    let mut files = Vec::new();
    collect(root, &mut files)?;
    let navigation = building_xml
        .iter_tag("navigation")
        .any(|n| building_xml.get_raw(n, "shape").is_some());
    if files.iter().any(|p| {
        p != &scene
            && p.extension().is_some_and(|s| s.eq_ignore_ascii_case("i3d"))
            && external.as_ref() != Some(p)
            && !(navigation
                && p.file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("navigationMesh.i3d")))
    }) {
        return Err(
            "Zusätzliche I3D im Mod. Nur ein Gebäude mit optionaler NavMesh-I3D wird unterstützt."
                .into(),
        );
    }
    fs::create_dir(dest)?;
    for src in files {
        if extras.replaced_shaders.contains(&src) && src != desc {
            continue;
        }
        let target = dest.join(src.strip_prefix(root)?);
        fs::create_dir_all(target.parent().unwrap())?;
        let mut out = fs::File::create_new(target)?;
        if src == desc {
            out.write_all(meta.write().as_bytes())?
        } else if src == file {
            out.write_all(building_xml.write().as_bytes())?
        } else if src == scene {
            out.write_all(&bytes)?
        } else {
            std::io::copy(&mut fs::File::open(src)?, &mut out)?;
        }
    }
    for (src, rel) in extras.textures {
        let target = dest.join(rel);
        fs::create_dir_all(target.parent().unwrap())?;
        std::io::copy(
            &mut fs::File::open(src)?,
            &mut fs::File::create_new(target)?,
        )?;
    }
    Ok(dest.join(scene.strip_prefix(root)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::references::tests::temp_dir;

    #[test]
    fn door_controls_override_combined_mask() -> Result<()> {
        let dir = temp_dir("fs22_door");
        let root = dir.join("FS22_Door");
        fs::create_dir(&root)?;
        let desc = root.join("modDesc.xml");
        fs::write(
            &desc,
            r#"<modDesc descVersion="79"><storeItems><storeItem xmlFilename="shed.xml"/></storeItems></modDesc>"#,
        )?;
        fs::write(
            root.join("shed.xml"),
            r#"<placeable type="simplePlaceable"><base><filename>shed.i3d</filename></base>
            <animatedObjects><animatedObject><controls triggerNode="door"/></animatedObject></animatedObjects>
            <i3dMappings><i3dMapping id="door" node="0>0"/></i3dMappings></placeable>"#,
        )?;
        fs::write(
            root.join("shed.i3d"),
            r#"<i3D><Scene><TransformGroup nodeId="1"><Shape nodeId="2" static="true" trigger="true" collisionMask="3145728"/></TransformGroup></Scene></i3D>"#,
        )?;
        let output = convert(
            &desc,
            &dir.join("FS25_Door"),
            &PathConfig::default(),
            &dir.join("old/data"),
        )?;
        assert!(fs::read_to_string(output)?.contains(r#"collisionFilterMask="0x100000""#));
        Ok(())
    }

    #[test]
    fn converts_copy_and_rejects_other_types() -> Result<()> {
        let dir = temp_dir("fs22_copy");
        let root = dir.join("FS22_Hall");
        let data = dir.join("FS25/data");
        let old = dir.join("FS22/data");
        let dest = dir.join("FS25_Hall");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&old)?;
        fs::create_dir_all(data.join("shaders"))?;
        fs::write(data.join("shaders/buildingShader.xml"), "25")?;
        fs::write(old.join("logo.dds"), "22")?;
        fs::write(root.join("buildingShader.xml"), "22")?;
        let desc = root.join("modDesc.xml");
        fs::write(
            &desc,
            r#"<modDesc descVersion="89"><storeItems><storeItem xmlFilename="shed.xml"/></storeItems></modDesc>"#,
        )?;
        fs::write(
            root.join("shed.i3d"),
            r#"<i3D><Files><File filename="$data/logo.png"/><File filename="buildingShader.xml"/></Files><Scene><Shape static="true"/></Scene></i3D>"#,
        )?;
        let paths = PathConfig::with_data_dir(data);
        for kind in ["silo", "animalHusbandry", "simplePlaceable"] {
            fs::write(
                root.join("shed.xml"),
                format!(
                    r#"<placeable type="{kind}"><base><filename>shed.i3d</filename></base></placeable>"#
                ),
            )?;
            if kind != "simplePlaceable" {
                assert!(convert(&desc, &dest, &paths, &old).is_err());
                assert!(!dest.exists());
            }
        }
        let scene = convert(&desc, &dest, &paths, &old)?;
        assert!(fs::read_to_string(scene)?.contains("extraTextures/logo.dds"));
        assert_eq!(fs::read(dest.join("extraTextures/logo.dds"))?, b"22");
        assert!(!dest.join("buildingShader.xml").exists());
        assert!(root.join("buildingShader.xml").exists());
        Ok(())
    }

    #[test]
    fn separates_building_tip_and_trigger() {
        let mut xml = Document::parse(
            r#"<i3D><Scene>
            <Shape static="true"/><Shape static="true" collisionMask="0xff"/>
            <Shape static="true" collisionMask="8194"/>
            <Shape static="true" collisionMask="524288"/>
            <Shape static="true" trigger="true" collisionMask="3145728"/>
            <Shape static="true" collisionFilterGroup="0xff" collisionFilterMask="0xff"/>
            <Shape/>
        </Scene></i3D>"#,
        )
        .unwrap();
        collisions(&mut xml, &Default::default()).unwrap();
        let pairs = xml
            .iter_tag("Shape")
            .map(|n| {
                (
                    xml.get_raw(n, "collisionFilterGroup"),
                    xml.get_raw(n, "collisionFilterMask"),
                )
            })
            .collect::<Vec<_>>();
        let wall = (Some("0x1034"), Some("0xfffffbff"));
        assert_eq!(
            pairs,
            [
                wall,
                wall,
                wall,
                (Some("0x8"), Some("0x1")),
                (Some("0x20000000"), Some("0x110000")),
                wall,
                (None, None)
            ]
        );
        assert!(!xml.write().contains("collisionMask="));
    }

    #[test]
    fn uses_new_shader_and_recovers_only_missing_textures() {
        let dir = temp_dir("fs22_resources").canonicalize().unwrap();
        let old = dir.join("old");
        let data = dir.join("data");
        let base = dir.join("models");
        fs::create_dir_all(data.join("shaders")).unwrap();
        fs::create_dir_all(&old).unwrap();
        fs::write(data.join("shaders/buildingShader.xml"), "25").unwrap();
        fs::write(data.join("snow.dds"), "25").unwrap();
        fs::write(old.join("logo.dds"), "22").unwrap();
        let mut xml = Document::parse(
            r#"<i3D><Files>
            <File filename="old/buildingShader.xml" fileId="1"/>
            <File filename="$data/snow.png"/>
            <File filename="$data/logo.png"/>
        </Files><Materials><Material customShaderId="1"/></Materials></i3D>"#,
        )
        .unwrap();
        let copies = resources(&mut xml, &base, &dir, &data, &old).unwrap();
        assert_eq!(
            copies.textures,
            vec![(
                old.join("logo.dds"),
                PathBuf::from("extraTextures/logo.dds")
            )]
        );
        assert!(xml.write().contains("../extraTextures/logo.dds"));
        assert!(xml.write().contains("$data/shaders/buildingShader.xml"));
        assert!(resources(&mut xml, &base, &dir, &old, &old).is_err());
    }

    #[test]
    #[ignore = "Lokaler Kuhstall und FS22-/FS25-Installation"]
    fn external_cowshed() -> Result<()> {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = temp_dir("external_cowshed");
        let archive = dir.join("FS22_largeCowshed3_3.zip");
        fs::copy(repo.join("samples/FS22_largeCowshed3_3.zip"), &archive)?;
        let paths = PathConfig::default();
        let desc = super::super::extract(&archive, &paths)?;
        let dest = std::env::var_os("BETTERGE_COWSHED_OUTPUT")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir.join("FS25_largeCowshed3_3"));
        let old = Path::new("S:/SteamLibrary/steamapps/common/Farming Simulator 22/data");
        let main = convert(&desc, &dest, &paths, old)?;
        let xml = Document::load(dest.join("husbandryCowLarge4.xml"))?;
        for tag in ["storage", "loadTrigger", "unloadTrigger"] {
            let types = xml
                .iter_tag(tag)
                .filter_map(|n| xml.get_raw(n, "fillTypes"))
                .find(|s| s.split_whitespace().any(|t| t == "MILK"))
                .unwrap();
            assert_eq!(
                types
                    .split_whitespace()
                    .filter(|&t| t == "BUFFALOMILK")
                    .count(),
                1,
                "{tag}"
            );
        }
        assert!(xml
            .iter_tag("capacity")
            .any(|n| xml.get_raw(n, "fillType") == Some("BUFFALOMILK")
                && xml.get_raw(n, "capacity") == Some("33750")));
        let nav = xml.iter_tag("navigation").next().unwrap();
        assert_eq!(xml.get_raw(nav, "filename"), Some("navmehs.i3d"));
        assert_eq!(xml.get_raw(nav, "rootNode"), Some("doorsfront"));
        assert_eq!(xml.get_raw(nav, "shape"), None);
        for name in ["navmehs.i3d", "navmehs.i3d.shapes", "main.i3d.shapes"] {
            assert_eq!(
                fs::read(dest.join(name))?,
                fs::read(desc.with_file_name(name))?
            );
        }
        scene::MapDocument::open(main)?;
        scene::MapDocument::open(dest.join("navmehs.i3d"))?;
        Ok(())
    }

    #[test]
    fn missing_external_shapes() -> Result<()> {
        let dir = temp_dir("missing_nav_shapes");
        let xml = Document::parse(
            r#"<placeable><husbandry><animals><navigation filename="nav.i3d" rootNode="0>"/></animals></husbandry></placeable>"#,
        )?;
        fs::write(
            dir.join("nav.i3d"),
            r#"<i3D><Shapes externalShapesFile="missing.shapes"/><Scene><NavigationMesh shapeId="1"/></Scene></i3D>"#,
        )?;
        let err = external_navigation(&xml, &dir, &Default::default()).unwrap_err();
        assert!(err.to_string().contains("missing.shapes"));
        Ok(())
    }

    #[test]
    #[ignore = "Lokale Dutch Shed und FS25-Installation"]
    fn dutch_shed() -> Result<()> {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = temp_dir("dutch_shed");
        let archive = dir.join("FS22_Dutch_Shed.zip");
        fs::copy(repo.join("samples/FS22_Dutch_Shed.zip"), &archive)?;
        let paths = PathConfig::default();
        let desc = super::super::extract(&archive, &paths)?;
        let original = fs::read(&desc)?;
        let name = suggested_name("FS22_Dutch_Shed");
        assert_eq!(name, "FS25_Dutch_Shed");
        let dest = std::env::var_os("BETTERGE_TEST_OUTPUT")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir.join(name));
        let scene = convert(&desc, &dest, &paths, &dir.join("old/data"))?;
        assert_eq!(fs::read(&desc)?, original);
        assert!(fs::read_to_string(dest.join("modDesc.xml"))?.contains("descVersion=\"100\""));
        assert!(fs::read_to_string(&scene)?.contains("collisionFilterMask=\"0xfffffbff\""));
        assert_eq!(
            fs::read(dest.join("Shed.i3d.shapes"))?,
            fs::read(desc.with_file_name("Shed.i3d.shapes"))?
        );
        assert_eq!(
            super::super::choose(&dest.join("modDesc.xml"), &paths)?,
            Some(scene.clone())
        );
        scene::MapDocument::open(scene)?;
        assert!(convert(&desc, &dest, &paths, &dir.join("old/data")).is_err());
        Ok(())
    }
}
