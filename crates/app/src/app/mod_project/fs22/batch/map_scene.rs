//! Parts of a map scene that no configuration describes: trigger symbols and water.
use super::*;
use i3dxml::NodeId;
use scene::{glam::Vec3, MapDocument};

const ICONS: &str = "shared/assets/marker";
const WATER_NORMAL: &str = "$data/maps/textures/shared/water_normal.png";

/// `fileId`s of all entries whose name fits.
fn file_ids(xml: &Document, fits: impl Fn(&str) -> bool) -> BTreeSet<String> {
    xml.iter_tag("File")
        .filter(|&f| xml.get(f, "filename").is_some_and(|n| fits(&n.replace('\\', "/").to_ascii_lowercase())))
        .filter_map(|f| xml.get_raw(f, "fileId").map(str::to_owned))
        .collect()
}

/// `fileId` of a file, new if necessary.
pub(super) fn file(xml: &mut Document, name: &str) -> Result<String> {
    if let Some(id) = xml.iter_tag("File").find(|&f| xml.get_raw(f, "filename") == Some(name)).and_then(|f| xml.get_raw(f, "fileId")) {
        return Ok(id.to_owned());
    }
    let id = xml.iter_tag("File").filter_map(|f| xml.get_raw(f, "fileId")?.parse::<u32>().ok()).max().map_or(1, |m| m + 1).to_string();
    let files = xml.find(xml.root(), "Files").ok_or(t!("Files missing"))?;
    let node = xml.create_element_with("File", &[("fileId", &id), ("filename", name)]);
    xml.append_child(files, node)?;
    Ok(id)
}

fn material_ids(xml: &Document, shape: NodeId) -> Vec<String> {
    i3dxml::id_list(xml.get_raw(shape, "materialIds").unwrap_or("")).flatten().map(|id| id.to_string()).collect()
}

/// Symbols over shop, animal dealer etc. FS22 maps contain them as a blue mesh, FS25 has a model for each.
pub(super) fn icons(xml: &mut Document, data: &Path, log: &mut Vec<String>) -> Result<()> {
    let atlas = file_ids(xml, |n| n.contains("/marker/markericons_diffuse."));
    let materials = xml
        .iter_tag("Material")
        .filter(|&m| xml.children(m).any(|c| xml.get_raw(c, "fileId").is_some_and(|id| atlas.contains(id))))
        .filter_map(|m| Some((xml.get_raw(m, "materialId")?.to_owned(), m)))
        .collect::<BTreeMap<_, _>>();
    if materials.is_empty() {
        return Ok(());
    }
    let mut models = fs::read_dir(data.join(ICONS))?
        .flatten()
        .filter_map(|e| Some(e.file_name().to_str()?.strip_prefix("markerIcon")?.strip_suffix(".i3d")?.to_owned()))
        .collect::<Vec<_>>();
    // "Unload" before "Load"
    models.sort_by_key(|m| std::cmp::Reverse(m.len()));
    let shapes = xml
        .iter_tag("Shape")
        .filter(|&n| {
            let ids = material_ids(xml, n);
            !ids.is_empty() && ids.iter().all(|id| materials.contains_key(id))
        })
        .collect::<Vec<_>>();
    let mut counts = BTreeMap::<String, usize>::new();
    for shape in shapes {
        let Some(parent) = xml.parent(shape) else { continue };
        let name = |n| xml.get(n, "name").unwrap_or_default().to_lowercase();
        let names = [name(shape), name(parent)];
        let Some(model) = names.iter().find_map(|n| models.iter().find(|m| n.contains(&m.to_lowercase()))) else {
            log.push(t!("Check – trigger symbol {} has no counterpart in FS25 and stays", names[0]));
            continue;
        };
        // The model brings symbol and light along, 1 m above the ground.
        let whole = xml.tag(parent) == "TransformGroup"
            && xml.children(parent).all(|c| c == shape || xml.tag(c) == "Light")
            && xml.get_raw(shape, "translation") == Some("0 1 0");
        let old = if whole { parent } else { shape };
        if !whole && xml.children(shape).next().is_some() {
            log.push(t!("Check – trigger symbol {} has no counterpart in FS25 and stays", names[0]));
            continue;
        }
        let id = file(xml, &format!("$data/{ICONS}/markerIcon{model}.i3d"))?;
        let mut attrs = ["name", "translation", "rotation", "scale", "visibility", "nodeId"]
            .into_iter()
            .filter_map(|a| Some((a, xml.get(old, a)?.into_owned())))
            .collect::<Vec<_>>();
        if !whole {
            let mut at = xml.get_raw(shape, "translation").unwrap_or("0 0 0").split_whitespace().map(str::parse::<f32>).collect::<std::result::Result<Vec<_>, _>>()?;
            if at.len() == 3 {
                at[1] -= 1.0;
                attrs.retain(|a| a.0 != "translation");
                attrs.push(("translation", format!("{} {} {}", at[0], at[1], at[2])));
            }
        }
        attrs.push(("referenceId", id));
        let node = xml.create_element_with("ReferenceNode", &attrs.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>());
        let above = xml.parent(old).ok_or(t!("Scene missing"))?;
        let at = xml.children(above).position(|c| c == old).unwrap_or(0);
        let gone = xml.descendants(old).filter(|&n| n != old).filter_map(|n| xml.get_raw(n, "nodeId").map(str::to_owned)).collect::<BTreeSet<_>>();
        let attributes = xml.iter_tag("UserAttribute").filter(|&n| xml.get_raw(n, "nodeId").is_some_and(|id| gone.contains(id))).collect::<Vec<_>>();
        xml.remove_elements(&attributes)?;
        xml.remove(old)?;
        xml.insert_child(above, at, node)?;
        *counts.entry(model.clone()).or_default() += 1;
    }
    let used = xml.iter_tag("Shape").flat_map(|n| material_ids(xml, n)).collect::<BTreeSet<_>>();
    let unused = materials.into_iter().filter(|(id, _)| !used.contains(id)).map(|(_, m)| m).collect::<Vec<_>>();
    xml.remove_elements(&unused)?;
    if !counts.is_empty() {
        let list = counts.iter().map(|(name, n)| format!("{name} {n}")).collect::<Vec<_>>().join(", ");
        log.push(t!("Trigger symbols of FS25 inserted – {list}"));
    }
    Ok(())
}

fn set_child(xml: &mut Document, material: NodeId, tag: &str, attrs: &[(&str, &str)]) -> Result<()> {
    let node = match xml.find(material, tag) {
        Some(n) => n,
        None => {
            let n = xml.create_element(tag);
            // Textures come before the parameters.
            let at = xml.children(material).take_while(|&c| xml.tag(c) != "CustomParameter").count();
            xml.insert_child(material, at, n)?;
            n
        }
    };
    for (name, value) in attrs {
        xml.set(node, name, value);
    }
    Ok(())
}

/// Water as in the maps of FS25 (`docs/format/water.md`): its shader reflects the picture on the screen instead of
/// rendering a mirrored scene, and scatters light by depth. With the old settings the surface stays black.
pub(super) fn water(xml: &mut Document, data: &Path, log: &mut Vec<String>) -> Result<()> {
    let shader = file_ids(xml, |n| n.ends_with("/oceanshader.xml"));
    let materials = xml.iter_tag("Material").filter(|&m| xml.get_raw(m, "customShaderId").is_some_and(|id| shader.contains(id))).collect::<Vec<_>>();
    if materials.is_empty() {
        return Ok(());
    }
    let normal = match assets::resolve_texture_path(&data.join(WATER_NORMAL.trim_start_matches("$data/"))) {
        Some(_) => Some(file(xml, WATER_NORMAL)?),
        None => None,
    };
    let (mut surfaces, mut mirrors) = (BTreeSet::new(), BTreeSet::new());
    for &m in &materials {
        let mirror = xml.get_raw(m, "customShaderVariation") == Some("simple");
        if let Some(id) = xml.get_raw(m, "materialId") {
            if mirror { &mut mirrors } else { &mut surfaces }.insert(id.to_owned());
        }
        // Speed and height of the waves are other scales now, the defaults of the shader fit.
        let old = xml
            .children(m)
            .filter(|&c| {
                xml.tag(c) == "Reflectionmap"
                    || (xml.tag(c) == "CustomParameter"
                        && matches!(xml.get_raw(c, "name"), Some("bumpSpeedScale" | "windScale" | "depthScale" | "underwaterFogColor" | "underwaterFogDepth")))
            })
            .collect::<Vec<_>>();
        xml.remove_elements(&old)?;
        if let Some(id) = &normal {
            set_child(xml, m, "Normalmap", &[("fileId", id)])?;
        }
        let mut parameters = vec![("underwaterFogColor", "0.12 0.14 0.11 1")];
        if !mirror {
            set_child(xml, m, "Refractionmap", &[("coeff", "1"), ("bumpScale", "0.01"), ("withSSRData", "true")])?;
            parameters.push(("underwaterFogDepth", "1.4 1.2 1 1"));
        }
        for (name, value) in parameters {
            let node = xml.create_element_with("CustomParameter", &[("name", name), ("value", value)]);
            xml.append_child(m, node)?;
        }
    }
    let mut count = 0;
    for shape in xml.iter_tag("Shape").collect::<Vec<_>>() {
        let ids = material_ids(xml, shape);
        let surface = ids.iter().any(|id| surfaces.contains(id));
        if !surface && !ids.iter().any(|id| mirrors.contains(id)) {
            continue;
        }
        xml.set(shape, "castsShadows", "false");
        xml.set(shape, "receiveShadows", "true");
        if !surface {
            xml.set(shape, "objectMask", "0x8000");
            continue;
        }
        count += 1;
        let Some(id) = xml.get_raw(shape, "nodeId").map(str::to_owned) else { continue };
        let list = match xml.find(xml.root(), "UserAttributes") {
            Some(n) => n,
            None => {
                let n = xml.create_element("UserAttributes");
                xml.append_child(xml.root(), n)?;
                n
            }
        };
        let entry = xml.children(list).find(|&n| xml.get_raw(n, "nodeId") == Some(id.as_str()));
        let entry = match entry {
            Some(n) => n,
            None => {
                let n = xml.create_element_with("UserAttribute", &[("nodeId", &id)]);
                xml.append_child(list, n)?;
                n
            }
        };
        let attributes = xml.children(entry).collect::<Vec<_>>();
        if !attributes.iter().any(|&a| xml.get_raw(a, "name") == Some("onCreate")) {
            let a = xml.create_element_with("Attribute", &[("name", "onCreate"), ("type", "scriptCallback"), ("value", "Environment.onCreateWater")]);
            xml.append_child(entry, a)?;
        }
        // Only FS22 knew a main water.
        let main = attributes.into_iter().filter(|&a| xml.get_raw(a, "name") == Some("isMainWater")).collect::<Vec<_>>();
        xml.remove_elements(&main)?;
    }
    log.push(t!("Water set up for FS25 – {} materials, {count} surfaces", materials.len()));
    Ok(())
}

const MISSION: &str = "$dataS/scripts/mission00.lua";

/// FS25 refuses a map without these lists and keeps the script of the mission in another folder.
pub(super) fn start_lists(meta: &mut Document, root: &Path, changes: &mut BTreeMap<PathBuf, Vec<u8>>, log: &mut Vec<String>) -> Result<()> {
    let lists = [("defaultHandToolsXMLFilename", "handTools"), ("defaultItemsXMLFilename", "items")];
    let maps = meta.iter_tag("maps").flat_map(|n| meta.children(n).collect::<Vec<_>>()).filter(|&n| meta.tag(n) == "map").collect::<Vec<_>>();
    for map in maps {
        if meta.get(map, "filename").is_some_and(|f| f.replace('\\', "/").eq_ignore_ascii_case("$dataS/scripts/missions/mission00.lua")) {
            meta.set(map, "filename", MISSION);
            log.push(t!("modDesc – mission script of the map set to {MISSION}"));
        }
        let folder = meta.get(map, "configFilename").filter(|c| !c.starts_with('$')).and_then(|c| Some(Path::new(c.as_ref()).parent()?.to_owned())).unwrap_or_default();
        for (attr, tag) in lists {
            if meta.get_raw(map, attr).is_some_and(|v| !v.trim().is_empty()) {
                continue;
            }
            // A file of that name can mean something else in FS22.
            let rel = [tag.to_owned(), format!("{tag}FS25")]
                .iter()
                .map(|n| folder.join(format!("{n}.xml")))
                .find(|r| changes.contains_key(r) || !root.join(r).exists())
                .ok_or(t!("Duplicate output target – {}", tag))?;
            let name = rel.to_string_lossy().replace('\\', "/");
            changes.entry(rel).or_insert_with(|| format!("<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"no\"?>\n<{tag}>\n</{tag}>\n").into_bytes());
            meta.set(map, attr, &name);
            log.push(t!("modDesc – {attr} added, FS25 does not load the map without it"));
        }
    }
    Ok(())
}

/// Barns in the start list count as saved buildings, for which the game does not build the fence of the model. Without
/// fence there is no walking area and no animals, so the list names every piece like in the maps of FS25.
pub(super) fn barn_fences(meta: &Document, root: &Path, paths: &PathConfig, changes: &mut BTreeMap<PathBuf, Vec<u8>>, log: &mut Vec<String>) -> Result<()> {
    let load = |changes: &BTreeMap<PathBuf, Vec<u8>>, rel: &Path| -> Option<Document> {
        let bytes = changes.get(rel).cloned().or_else(|| fs::read(root.join(rel)).ok())?;
        Document::parse(std::str::from_utf8(&bytes).ok()?.trim_start_matches('\u{feff}')).ok()
    };
    let lists = meta.iter_tag("map").filter_map(|n| meta.get(n, "defaultPlaceablesXMLFilename")).filter(|f| !f.starts_with('$')).map(|f| PathBuf::from(f.replace('\\', "/"))).collect::<BTreeSet<_>>();
    for file in lists {
        let key = changes.keys().find(|k| k.to_string_lossy().replace('\\', "/").eq_ignore_ascii_case(&file.to_string_lossy())).cloned().unwrap_or(file);
        let Some(mut list) = load(changes, &key) else { continue };
        let mut count = 0;
        for place in list.iter_tag("placeable").collect::<Vec<_>>() {
            if list.find(place, "husbandryFence").is_some() {
                continue;
            }
            let Some(name) = list.get(place, "filename").and_then(|f| f.strip_prefix("$mapdir$/").map(PathBuf::from)) else { continue };
            // Paths of the changes use the separator of the system.
            let native = |p: PathBuf| p.components().collect::<PathBuf>();
            let Some(config) = load(changes, &native(name)) else { continue };
            let sections = config.iter_tag("section").filter(|&s| config.parent(s).is_some_and(|p| config.tag(p) == "sections")).collect::<Vec<_>>();
            let scene = config.find(config.root(), "base").and_then(|b| config.find(b, "filename")).and_then(|n| config.element_text(n));
            let Some(scene) = scene.filter(|s| !sections.is_empty() && !s.starts_with('$')).and_then(|s| load(changes, &native(PathBuf::from(s.trim())))) else { continue };
            let view = MapDocument::from_document(scene, None, paths.clone());
            let vector = |key: &str| {
                let v = list.get_raw(place, key).unwrap_or("0 0 0").split_whitespace().filter_map(|v| v.parse::<f32>().ok()).collect::<Vec<_>>();
                (v.len() == 3).then(|| Vec3::new(v[0], v[1], v[2]))
            };
            let (Some(translation), Some(rotation_deg)) = (vector("position"), vector("rotation")) else { continue };
            let at = scene::Transform { translation, rotation_deg, scale: Vec3::ONE }.matrix();
            let mut pieces = vec![];
            for &s in &sections {
                let posts = config
                    .children(s)
                    .filter_map(|n| config.get(n, "node"))
                    .map(|v| super::super::placeable::resolve(&config, &view, &v).ok().and_then(|n| view.world_matrix(n)).map(|m| at.transform_point3(m.w_axis.truncate())))
                    .collect::<Option<Vec<_>>>()
                    .unwrap_or_default();
                let id = config.get_raw(s, "segmentId").unwrap_or("SEGMENT").to_owned();
                pieces.extend(posts.windows(2).map(|p| (p[0], p[1], id.clone())));
            }
            if pieces.is_empty() {
                continue;
            }
            let outer = list.create_element("husbandryFence");
            let fence = list.create_element("fence");
            for (a, b, id) in pieces {
                let text = |p: Vec3| format!("{:.3} {:.3} {:.3}", p.x, p.y, p.z);
                let piece = list.create_element_with("segment", &[("start", &text(a)), ("end", &text(b)), ("id", &id)]);
                list.append_child(fence, piece)?;
            }
            list.append_child(outer, fence)?;
            list.append_child(place, outer)?;
            count += 1;
        }
        if count > 0 {
            changes.insert(key, list.to_bytes()?);
            log.push(t!("Fences of {count} barn(s) entered in the start list, FS25 builds the walking area of the animals from them"));
        }
    }
    Ok(())
}

/// `SEASONAL` tints one picture in FS22. FS25 expects a picture with four seasons and a mask with the outline of the
/// leaves, without which the plants lose their shape. They keep their look without the variation.
pub(super) fn foliage(xml: &mut Document, log: &mut Vec<String>) {
    let mut count = 0;
    for m in xml.iter_tag("Material").collect::<Vec<_>>() {
        let new = match xml.get_raw(m, "customShaderVariation") {
            Some("SEASONAL") => None,
            Some("BILLBOARD_SEASONAL") => Some("BILLBOARD"),
            _ => continue,
        };
        let shader = xml.get_raw(m, "customShaderId").and_then(|id| {
            let file = xml.iter_tag("File").find(|&f| xml.get_raw(f, "fileId") == Some(id))?;
            xml.get(file, "filename")
        });
        let masked = xml.children(m).any(|c| xml.get_raw(c, "name") == Some("mMaskMap"));
        if masked || !shader.is_some_and(|s| s.ends_with("fruitGrowthFoliageShader.xml")) {
            continue;
        }
        match new {
            Some(v) => {
                xml.set(m, "customShaderVariation", v);
            }
            None => {
                xml.remove_attr(m, "customShaderVariation");
            }
        }
        count += 1;
    }
    if count > 0 {
        log.push(t!("{count} plant material(s) of FS22 no longer change color with the seasons, FS25 needs other textures for it"));
    }
}

/// Paths in user attributes with backslashes do not work on consoles, the game warns about them.
pub(super) fn separators(xml: &mut Document) {
    for n in xml.iter_tag("Attribute").collect::<Vec<_>>() {
        let new = xml.get(n, "value").filter(|v| v.contains('\\') && Path::new(v.as_ref()).extension().is_some_and(|e| e.len() <= 4)).map(|v| v.replace('\\', "/"));
        if let Some(v) = new {
            xml.set(n, "value", &v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without the pieces the game reports "Navigation mesh node not defined".
    #[test]
    fn start_list_names_the_fence_of_a_barn() -> Result<()> {
        let meta = Document::parse(r#"<modDesc><maps><map defaultPlaceablesXMLFilename="maps/placeables.xml"/></maps></modDesc>"#)?;
        let list = r#"<placeables><placeable filename="$mapdir$/barn.xml" position="100 5 200" rotation="0 90 0"/><placeable filename="$mapdir$/shed.xml"/></placeables>"#;
        let barn = r#"<placeable><base><filename>barn.i3d</filename></base><husbandry><fence><sections><section segmentId="SEGMENT"><node node="0>0"/><node node="0>1"/><node node="0>2"/></section></sections></fence></husbandry></placeable>"#;
        let scene = r#"<i3D><Scene><TransformGroup nodeId="1"><TransformGroup nodeId="2"/><TransformGroup nodeId="3" translation="10 0 0"/><TransformGroup nodeId="4" translation="10 0 4"/></TransformGroup></Scene></i3D>"#;
        let mut changes = [("maps/placeables.xml", list), ("barn.xml", barn), ("barn.i3d", scene), ("shed.xml", "<placeable/>")]
            .map(|(k, v)| (k.split('/').collect::<PathBuf>(), v.as_bytes().to_vec()))
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        let mut log = vec![];
        for _ in 0..2 {
            barn_fences(&meta, Path::new("none"), &PathConfig::default(), &mut changes, &mut log)?;
        }
        let out = Document::parse(std::str::from_utf8(&changes[&["maps", "placeables.xml"].iter().collect::<PathBuf>()])?)?;
        let pieces = out.iter_tag("segment").map(|n| [out.get_raw(n, "start").unwrap(), out.get_raw(n, "end").unwrap()]).collect::<Vec<_>>();
        assert_eq!(pieces, [["100.000 5.000 200.000", "100.000 5.000 190.000"], ["100.000 5.000 190.000", "104.000 5.000 190.000"]]);
        assert_eq!((log.len(), out.iter_tag("husbandryFence").count()), (1, 1));
        Ok(())
    }

    #[test]
    fn plants_without_a_mask_leave_the_seasonal_shader() -> Result<()> {
        let mut xml = Document::parse(
            r#"<i3D><Files><File fileId="4" filename="$data/shaders/fruitGrowthFoliageShader.xml"/><File fileId="5" filename="$data/shaders/treeBranchShader.xml"/></Files><Materials>
<Material name="a" customShaderId="4" customShaderVariation="SEASONAL"><Custommap name="alphaMap" fileId="1"/></Material>
<Material name="b" customShaderId="4" customShaderVariation="BILLBOARD_SEASONAL"/>
<Material name="c" customShaderId="4" customShaderVariation="SEASONAL"><Custommap name="mMaskMap" fileId="1"/></Material>
<Material name="d" customShaderId="5" customShaderVariation="SEASONAL"/></Materials></i3D>"#,
        )?;
        let mut log = vec![];
        foliage(&mut xml, &mut log);
        let left = xml.iter_tag("Material").map(|m| xml.get_raw(m, "customShaderVariation")).collect::<Vec<_>>();
        assert_eq!(left, [None, Some("BILLBOARD"), Some("SEASONAL"), Some("SEASONAL")]);
        assert_eq!(log.len(), 1);
        Ok(())
    }

    #[test]
    fn paths_in_attributes_use_slashes() -> Result<()> {
        let mut xml = Document::parse(r#"<i3D><UserAttributes><Attribute name="xmlFilename" type="string" value="maps\xml\a.xml"/><Attribute name="text" type="string" value="a\b"/></UserAttributes></i3D>"#)?;
        separators(&mut xml);
        assert_eq!(xml.iter_tag("Attribute").map(|n| xml.get_raw(n, "value").unwrap()).collect::<Vec<_>>(), ["maps/xml/a.xml", r"a\b"]);
        Ok(())
    }

    fn data(name: &str) -> Result<PathBuf> {
        let dir = crate::references::tests::temp_dir(name);
        for file in ["shared/assets/marker/markerIconShopping.i3d", "shared/assets/marker/markerIconLoad.i3d", "shared/assets/marker/markerIconUnload.i3d", "maps/textures/shared/water_normal.dds"] {
            fs::create_dir_all(dir.join(file).parent().unwrap())?;
            fs::write(dir.join(file), "")?;
        }
        Ok(dir)
    }

    #[test]
    fn blue_symbols_become_fs25_models() -> Result<()> {
        let mut xml = Document::parse(
            r#"<i3D><Files><File fileId="7" filename="$data/shared/assets/marker/markerIcons_diffuse.png"/></Files>
<Materials><Material name="markerIcons_mat" materialId="4"><Emissivemap fileId="7"/></Material><Material name="other" materialId="5"/></Materials>
<Scene><Shape name="trigger" nodeId="1" materialIds="5"><TransformGroup name="markerIconShopping" translation="1 2 3" nodeId="2">
<Shape name="iconShopping" translation="0 1 0" nodeId="3" materialIds="4"/><Light name="light" nodeId="8"/></TransformGroup><TransformGroup name="spawn" nodeId="9"/></Shape>
<TransformGroup name="ramp" nodeId="10"><Shape name="iconUnload" translation="5 3 5" nodeId="11" materialIds="4"/><TransformGroup name="x" nodeId="12"/></TransformGroup></Scene>
<UserAttributes><UserAttribute nodeId="3"/><UserAttribute nodeId="1"/></UserAttributes></i3D>"#,
        )?;
        let mut log = vec![];
        icons(&mut xml, &data("fs22_icons")?, &mut log)?;
        let text = xml.write();
        let nodes = xml.iter_tag("ReferenceNode").map(|n| ["name", "translation", "nodeId"].map(|a| xml.get_raw(n, a).unwrap_or("").to_owned()).join("|")).collect::<Vec<_>>();
        assert_eq!(nodes, ["markerIconShopping|1 2 3|2", "iconUnload|5 2 5|11"], "{text}");
        assert!(text.contains("markerIconShopping.i3d") && text.contains("markerIconUnload.i3d") && !text.contains("markerIconLoad.i3d"));
        assert!(!text.contains("markerIcons_mat") && !text.contains(r#"UserAttribute nodeId="3""#) && text.contains(r#"UserAttribute nodeId="1""#), "{text}");
        // The order of the siblings is part of index paths.
        let trigger = xml.iter_tag("Shape").next().unwrap();
        assert_eq!(xml.children(trigger).map(|c| xml.tag(c).to_owned()).collect::<Vec<_>>(), ["ReferenceNode", "TransformGroup"]);
        Ok(())
    }

    #[test]
    fn water_reflects_the_screen() -> Result<()> {
        let mut xml = Document::parse(
            r#"<i3D><Files><File fileId="1" filename="$data/shaders/oceanShader.xml"/><File fileId="2" filename="$data/maps/mapFR/textures/water_normal.png"/></Files>
<Materials><Material name="water" materialId="1" customShaderId="1"><Normalmap fileId="2"/><Reflectionmap type="planar"/><Refractionmap coeff="1" bumpScale="0.1"/>
<CustomParameter name="underwaterFogColor" value="0.05 0.1 0.06 1.5"/><CustomParameter name="windScale" value="0.5 0 0 0"/></Material>
<Material name="mirror" materialId="2" customShaderId="1" customShaderVariation="simple"><Normalmap fileId="2"/></Material></Materials>
<Scene><Shape name="lake" nodeId="1" materialIds="1" castsShadows="true"/><Shape name="lakeMirror" nodeId="2" materialIds="2" objectMask="32768"/><Shape name="main" nodeId="3" materialIds="1"/></Scene>
<UserAttributes><UserAttribute nodeId="3"><Attribute name="isMainWater" type="boolean" value="true"/></UserAttribute></UserAttributes></i3D>"#,
        )?;
        water(&mut xml, &data("fs22_water")?, &mut vec![])?;
        let text = xml.write();
        for gone in ["Reflectionmap", "windScale", "0.05 0.1", "isMainWater", r#"castsShadows="true""#] {
            assert!(!text.contains(gone), "{gone}\n{text}");
        }
        assert_eq!(text.matches("withSSRData").count(), 1);
        assert_eq!(text.matches("underwaterFogDepth").count(), 1);
        assert_eq!(text.matches("Environment.onCreateWater").count(), 2, "{text}");
        let normal = xml.iter_tag("File").find(|&f| xml.get_raw(f, "filename") == Some(WATER_NORMAL)).and_then(|f| xml.get_raw(f, "fileId")).unwrap();
        assert!(xml.iter_tag("Normalmap").all(|n| xml.get_raw(n, "fileId") == Some(normal)));
        Ok(())
    }

    /// "Can't load resource 'dataS/scripts/missions/mission00.lua'" at every start of a converted map.
    #[test]
    fn maps_name_the_mission_script_of_fs25() -> Result<()> {
        let lists = r#"defaultHandToolsXMLFilename="h.xml" defaultItemsXMLFilename="i.xml""#;
        let mut meta = Document::parse(&format!(
            r#"<modDesc><maps><map id="a" filename="$dataS/scripts/missions/mission00.lua" {lists}/><map id="b" filename="$dataS\scripts\missions\Mission00.lua" {lists}/><map id="c" filename="scripts/missions/mission00.lua" {lists}/></maps></modDesc>"#
        ))?;
        start_lists(&mut meta, &crate::references::tests::temp_dir("fs22_mission"), &mut BTreeMap::new(), &mut vec![])?;
        let files = meta.iter_tag("map").map(|n| meta.get_raw(n, "filename").unwrap()).collect::<Vec<_>>();
        assert_eq!(files, ["$dataS/scripts/mission00.lua", "$dataS/scripts/mission00.lua", "scripts/missions/mission00.lua"]);
        Ok(())
    }

    #[test]
    fn maps_get_a_list_of_hand_tools() -> Result<()> {
        let mut meta = Document::parse(
            r#"<modDesc><maps><map id="a" configFilename="maps/map.xml" defaultItemsXMLFilename="maps/items.xml"/><map id="b" configFilename="maps/map2.xml" defaultItemsXMLFilename="maps/items.xml"/></maps></modDesc>"#,
        )?;
        let mut changes = BTreeMap::new();
        start_lists(&mut meta, &crate::references::tests::temp_dir("fs22_lists"), &mut changes, &mut vec![])?;
        assert_eq!(meta.write().matches(r#"defaultHandToolsXMLFilename="maps/handTools.xml""#).count(), 2);
        assert_eq!(changes.keys().collect::<Vec<_>>(), [Path::new("maps/handTools.xml")]);
        assert_eq!(Document::parse(std::str::from_utf8(&changes[Path::new("maps/handTools.xml")])?)?.write().matches("handTools").count(), 2);
        Ok(())
    }
}
