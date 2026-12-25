//! Own Lua scripts and shop categories of a mod. The scripts are FS22 code that nobody
//! converts, but a mod should at least load and show its vehicles without them.
use super::*;
use i3dxml::NodeId;

/// A script and what it did in FS22.
#[derive(Clone)]
pub(super) struct Script {
    pub path: String,
    pub role: String,
    /// The game does the same without a script.
    pub replaced: bool,
}

fn key(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches("./").to_ascii_lowercase()
}

/// Script file inside the mod that an element names.
fn own_script(meta: &Document, n: NodeId) -> Option<String> {
    let file = key(&meta.get(n, "filename")?);
    (!file.starts_with('$') && file.ends_with(".lua")).then_some(file)
}

/// Types of vehicles and buildings that use one of the specializations.
fn users(meta: &Document, names: &BTreeSet<String>) -> Vec<NodeId> {
    meta.iter_tag("type")
        .filter(|&ty| {
            meta.children(ty).any(|s| {
                meta.tag(s) == "specialization" && meta.get_raw(s, "name").is_some_and(|n| names.contains(n))
            })
        })
        .collect()
}

pub(super) fn list(meta: &Document, root: &Path) -> Result<Vec<Script>> {
    let categories = meta.iter_tag("newStoreCategory").next().is_some();
    let mut out = vec![];
    for file in super::super::super::files(root, "lua")? {
        let path = file.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
        let named = meta
            .iter()
            .filter(|&n| own_script(meta, n).as_deref() == Some(key(&path).as_str()))
            .collect::<Vec<_>>();
        let names = named
            .iter()
            .filter(|&&n| meta.tag(n) == "specialization")
            .filter_map(|&n| meta.get_raw(n, "name").map(str::to_owned))
            .collect::<BTreeSet<_>>();
        let types = users(meta, &names).len();
        let replaced = categories && String::from_utf8_lossy(&fs::read(&file)?).contains("newStoreCategor");
        let role = if replaced {
            "eigene Shop-Kategorie, in FS25 ohne Skript möglich".to_owned()
        } else if types > 0 {
            let names = names.into_iter().collect::<Vec<_>>().join(", ");
            format!("Zusatzfunktion {names} für {types} Fahrzeug- oder Gebäudetyp(en)")
        } else if named.iter().any(|&n| meta.tag(n) == "type") {
            "eigene Fahrzeug- oder Gebäudeklasse".to_owned()
        } else if !named.is_empty() {
            "läuft beim Laden des Spiels mit".to_owned()
        } else {
            "in der modDesc nicht direkt eingetragen".to_owned()
        };
        out.push(Script { path, role, replaced });
    }
    Ok(out)
}

/// Takes the scripts out of the modDesc. Types keep everything that is built into the game,
/// so their vehicles and buildings still load. The files stay in the mod.
pub(super) fn disable(meta: &mut Document, drop: impl Fn(&str) -> bool, log: &mut Vec<String>) -> Result<()> {
    let mut names = BTreeSet::new();
    let mut groups = BTreeSet::new();
    for n in meta.iter().collect::<Vec<_>>() {
        let Some(file) = own_script(meta, n).filter(|f| drop(f)) else { continue };
        match meta.tag(n) {
            "sourceFile" => {}
            "specialization" => names.extend(meta.get_raw(n, "name").map(str::to_owned)),
            "type" => {
                let building = meta.parent(n).is_some_and(|p| meta.tag(p) == "placeableTypes");
                let (class, base) = if building {
                    ("Placeable", "$dataS/scripts/placeables/Placeable.lua")
                } else {
                    ("Vehicle", "$dataS/scripts/vehicles/Vehicle.lua")
                };
                meta.set(n, "className", class);
                meta.set(n, "filename", base);
                log.push(format!("Typ {} · eigene Klasse {file} durch {class} ersetzt", meta.get_raw(n, "name").unwrap_or("?")));
                continue;
            }
            _ => continue,
        }
        groups.extend(meta.parent(n));
        meta.remove(n)?;
        log.push(format!("Skript nicht mehr eingebunden – {file}"));
    }
    for ty in users(meta, &names) {
        let mut gone = vec![];
        for s in meta.children(ty).collect::<Vec<_>>() {
            let Some(name) = meta.get_raw(s, "name").filter(|n| names.contains(*n)).map(str::to_owned) else {
                continue;
            };
            meta.remove(s)?;
            gone.push(name);
        }
        log.push(format!("Prüfen – Typ {} lädt ohne {}", meta.get_raw(ty, "name").unwrap_or("?"), gone.join(", ")));
    }
    for group in groups {
        if meta.children(group).next().is_none() {
            meta.remove(group)?;
        }
    }
    Ok(())
}

/// FS25 reads own shop categories from `storeCategories`, FS22 mods needed a script for them.
/// Returns the names that changed, because FS25 does not accept every name.
pub(super) fn categories(
    meta: &mut Document,
    root: &Path,
    known: &cleanup::Known,
    renamed: &BTreeMap<String, String>,
    log: &mut Vec<String>,
) -> Result<BTreeMap<String, String>> {
    let mut names = BTreeMap::new();
    let old = meta.iter_tag("newStoreCategory").collect::<Vec<_>>();
    let native = meta
        .iter_tag("storeCategory")
        .filter(|&n| meta.parent(n).is_some_and(|p| meta.tag(p) == "storeCategories"))
        .collect::<Vec<_>>();
    if old.is_empty() && native.is_empty() {
        return Ok(names);
    }
    // Which categories contain something to drive.
    let mut drivable = BTreeSet::new();
    for file in meta.iter_tag("storeItem").filter_map(|n| meta.get(n, "xmlFilename")) {
        let Some(item) = local(root, &file).ok().and_then(|f| read(&f).ok()) else { continue };
        let Some(store) = item.find(item.root(), "storeData").filter(|_| item.find(item.root(), "motorized").is_some()) else {
            continue;
        };
        let text = item.find(store, "category").and_then(|n| catalog::value(&item, n)).unwrap_or_default();
        drivable.extend(text.split_whitespace().map(str::to_ascii_uppercase));
    }
    let group = match meta.find(meta.root(), "storeCategories") {
        Some(n) => n,
        None => {
            let n = meta.create_element_with("storeCategories", &[]);
            meta.append_child(meta.root(), n)?;
            n
        }
    };
    let mut seen = BTreeSet::new();
    for n in old.iter().chain(&native).copied() {
        let text = |key: &str| meta.get(n, key).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        let name = text("name");
        let title = text("title").or_else(|| name.clone());
        let image = text("image");
        let old_type = text("type").unwrap_or_else(|| "VEHICLE".into()).to_ascii_uppercase();
        let after = text("insertAfter");
        let parent = meta.parent(n);
        meta.remove(n)?;
        if let Some(p) = parent.filter(|&p| p != group && meta.children(p).next().is_none()) {
            meta.remove(p)?;
        }
        let Some(name) = name else {
            log.push("Shop-Kategorie ohne Namen entfernt".into());
            continue;
        };
        if known.categories.contains(&name.to_ascii_uppercase()) {
            log.push(format!("Shop-Kategorie {name} gibt es in FS25 schon, Eintrag entfernt"));
            continue;
        }
        // Only letters, digits and _ and no digit in front.
        let mut valid = name.replace(|c: char| !c.is_ascii_alphanumeric() && c != '_', "_");
        if !valid.starts_with(|c: char| c.is_ascii_alphabetic()) {
            valid.insert_str(0, "category_");
        }
        if !seen.insert(valid.to_ascii_uppercase()) {
            continue;
        }
        let kind = match old_type.as_str() {
            "VEHICLE" if drivable.contains(&name.to_ascii_uppercase()) => "DRIVABLES",
            "VEHICLE" | "TOOL" => "MISC",
            "OBJECT" => "OBJECTS",
            other => other,
        };
        let title = title.unwrap_or_default();
        let text = title.strip_prefix("$l10n_").unwrap_or(&title);
        let title = if let Some(new) = renamed.get(text) {
            format!("$l10n_{new}")
        } else if meta.iter_tag("text").any(|t| meta.get_raw(t, "name") == Some(text)) {
            format!("$l10n_{text}")
        } else {
            title
        };
        // Without a picture the game drops the whole category.
        let image = image
            .filter(|v| v.starts_with('$') || texture(&root.join(v)).is_some())
            .unwrap_or_else(|| "$data/store/store_empty.png".into());
        let mut attrs = vec![("type", kind), ("name", valid.as_str()), ("title", title.as_str()), ("image", image.as_str())];
        if let Some(after) = &after {
            attrs.push(("insertAfter", after));
        }
        let new = meta.create_element("storeCategory");
        for (k, v) in attrs {
            meta.set(new, k, v);
        }
        meta.append_child(group, new)?;
        log.push(format!("Shop-Kategorie {name} für FS25 übernommen · Bereich {kind}{}", if valid == name { String::new() } else { format!(" · neuer Name {valid}") }));
        if valid != name {
            names.insert(name.to_ascii_uppercase(), valid);
        }
    }
    if meta.children(group).next().is_none() {
        meta.remove(group)?;
    }
    Ok(names)
}

pub(super) fn rename_categories(config: &mut Document, names: &BTreeMap<String, String>) {
    let Some(n) = config.find(config.root(), "storeData").and_then(|s| config.find(s, "category")) else { return };
    for id in config.child_nodes(n).to_vec() {
        let Some(text) = config.text(id) else { continue };
        let words = text.split_whitespace().collect::<Vec<_>>();
        if words.iter().any(|w| names.contains_key(&w.to_ascii_uppercase())) {
            let new = words
                .iter()
                .map(|w| names.get(&w.to_ascii_uppercase()).map_or(*w, String::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            config.set_text(id, &new);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mod_with_scripts(dir: &Path) -> Result<PathBuf> {
        fs::create_dir_all(dir.join("scripts"))?;
        fs::write(dir.join("scripts/AddStoreCategory.lua"), "-- modDesc.storeItems.newStoreCategories")?;
        fs::write(dir.join("scripts/Extra.lua"), "print('x')")?;
        fs::write(dir.join("shop.dds"), "")?;
        fs::write(
            dir.join("tractor.xml"),
            r#"<vehicle type="own"><storeData><category>55x56 tractorsM</category></storeData><base><filename>tractor.i3d</filename></base><motorized/></vehicle>"#,
        )?;
        fs::write(dir.join("tractor.i3d"), "<i3D><Scene/></i3D>")?;
        fs::write(
            dir.join("modDesc.xml"),
            r#"<modDesc descVersion="61"><specializations><specialization name="AddStoreCategory" className="AddStoreCategory" filename="scripts/AddStoreCategory.lua"/><specialization name="extra" className="Extra" filename="scripts/Extra.lua"/></specializations>
            <extraSourceFiles><sourceFile filename="scripts\AddStoreCategory.lua"/></extraSourceFiles>
            <vehicleTypes><type name="own" className="Own" filename="scripts/Extra.lua"><specialization name="cover"/><specialization name="extra"/></type></vehicleTypes>
            <storeItems><newStoreCategories><newStoreCategory type="vehicle" name="55x56" title="55 56 Pack" image="shop.dds"/><newStoreCategory type="object" name="things" title="things"/></newStoreCategories><storeItem xmlFilename="tractor.xml"/></storeItems></modDesc>"#,
        )?;
        Ok(dir.join("modDesc.xml"))
    }

    #[test]
    fn own_shop_category_works_without_its_script() -> Result<()> {
        let dir = crate::references::tests::temp_dir("lua_categories");
        let desc = mod_with_scripts(&dir.join("FS22_Pack"))?;
        for keep in [false, true] {
            let dest = dir.join(format!("FS25_{keep}"));
            let mut plan = Plan::scan(&desc)?;
            plan.keep_scripts = keep;
            assert!(plan.scripts.iter().any(|s| s.replaced && s.role.contains("Shop-Kategorie")));
            assert!(plan.scripts.iter().any(|s| !s.replaced && s.role.contains("extra")));
            let report = plan.write(&dest, &PathConfig::default(), &dir.join("FS22/data"), false)?;
            let meta = read(&dest.join("modDesc.xml"))?;
            let shop = meta
                .iter_tag("storeCategory")
                .map(|n| ["type", "name", "title", "image"].map(|k| meta.get(n, k).unwrap().into_owned()))
                .collect::<Vec<_>>();
            assert_eq!(
                shop,
                [
                    ["DRIVABLES", "category_55x56", "55 56 Pack", "shop.dds"],
                    ["OBJECTS", "things", "things", "$data/store/store_empty.png"]
                ]
            );
            let text = meta.write();
            assert!(!text.contains("newStoreCategor") && !text.contains("AddStoreCategory"), "{text}");
            assert_eq!(text.contains("Extra.lua"), keep, "{text}");
            assert!(text.contains(r#"name="cover""#));
            assert_eq!(text.contains(r#"className="Vehicle""#), !keep);
            assert!(read(&dest.join("tractor.xml"))?.write().contains("<category>category_55x56 tractorsM</category>"), "{report}");
            assert!(dest.join("scripts/Extra.lua").is_file());
        }
        Ok(())
    }
}
