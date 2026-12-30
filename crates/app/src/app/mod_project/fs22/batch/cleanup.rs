//! Small differences FS25 reports in its log, found with the converted ModHub mods.
use super::*;
use std::sync::{Arc, Mutex};

/// Names the installed game uses itself.
#[derive(Default)]
pub(super) struct Known {
    pub texts: BTreeSet<String>,
    /// Texts of these the game uses with values to fill in.
    pub filled: BTreeSet<String>,
    pub brands: BTreeSet<String>,
    /// Shop categories in capitals.
    pub categories: BTreeSet<String>,
    /// Specializations of each built-in vehicle and building type, with those of its parents.
    pub types: BTreeMap<String, BTreeSet<String>>,
}

impl Known {
    /// Read once per game folder. The lists of types and brands are part of
    /// the SDK, texts count as known if any item of the game uses them.
    pub(super) fn load(data: &Path) -> Arc<Self> {
        static CACHE: Mutex<BTreeMap<PathBuf, Arc<Known>>> = Mutex::new(BTreeMap::new());
        let mut cache = CACHE.lock().unwrap();
        cache.entry(data.to_owned()).or_insert_with(|| Arc::new(Self::read(data))).clone()
    }

    fn read(data: &Path) -> Self {
        let mut known = Self::default();
        for dir in ["objects", "vehicles", "placeables", "handTools"] {
            for file in super::super::super::files(&data.join(dir), "xml").unwrap_or_default() {
                let text = fs::read_to_string(file).unwrap_or_default();
                for tag in text.split('<') {
                    for s in tag.split("$l10n_").skip(1) {
                        let end = s.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(s.len());
                        known.texts.insert(s[..end].to_owned());
                    }
                    known.filled.extend(filled_text(tag).map(str::to_owned));
                }
            }
        }
        let sdk = data.with_file_name("sdk").join("xmlDoku");
        if let Ok(doc) = super::read(&sdk.join("brands.xml")) {
            known.brands = doc.iter_tag("brand").filter_map(|n| doc.get_raw(n, "name")).map(str::to_owned).collect();
        }
        if let Ok(doc) = super::read(&sdk.join("storeCategories.xml")) {
            known.categories = doc.iter_tag("category").filter_map(|n| doc.get_raw(n, "name")).map(str::to_ascii_uppercase).collect();
        }
        for file in ["vehicleTypes.xml", "placeableTypes.xml"] {
            let Ok(doc) = super::read(&sdk.join(file)) else { continue };
            // Parents come first in these files.
            for ty in doc.iter_tag("type") {
                let Some(name) = doc.get_raw(ty, "name") else { continue };
                let mut own = doc
                    .get_raw(ty, "parent")
                    .and_then(|p| known.types.get(p))
                    .cloned()
                    .unwrap_or_default();
                own.extend(specializations(&doc, ty).into_iter().map(|(s, _)| s));
                known.types.insert(name.to_owned(), own);
            }
        }
        known
    }
}

/// Text of an element that gets values filled in. Texts can also be such a value.
fn filled_text(tag: &str) -> Option<&str> {
    let s = tag.split(" name=\"$l10n_").nth(1).filter(|_| tag.contains("params=\""))?;
    s.split('"').next()
}

fn specializations(doc: &Document, ty: i3dxml::NodeId) -> Vec<(String, i3dxml::NodeId)> {
    doc.children(ty)
        .filter(|&n| doc.tag(n) == "specialization")
        .filter_map(|n| Some((doc.get_raw(n, "name")?.to_owned(), n)))
        .collect()
}

/// Everything the parents of a mod type bring along.
fn parents(meta: &Document, known: &Known, ty: i3dxml::NodeId) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    let mut seen = BTreeSet::from([ty]);
    let mut current = ty;
    while let Some(parent) = meta.get_raw(current, "parent") {
        let group = meta.parent(ty);
        let next = meta
            .iter_tag("type")
            .find(|&t| meta.parent(t) == group && meta.get_raw(t, "name") == Some(parent));
        let Some(next) = next.filter(|&n| seen.insert(n)) else {
            all.extend(known.types.get(parent).into_iter().flatten().cloned());
            break;
        };
        all.extend(specializations(meta, next).into_iter().map(|(s, _)| s));
        current = next;
    }
    all
}

/// Specializations of one type that register the same function; the game then refuses the whole type.
/// The first is dropped when the base type brings the second.
const CLASHES: [(&str, &str); 1] = [("windTurbine", "solarPanels")];

/// FS25 types already contain some specializations that mods added in FS22.
pub(super) fn inherited(meta: &mut Document, known: &Known, log: &mut Vec<String>) -> Result<()> {
    let mut doubled = vec![];
    let mut clashing = vec![];
    for ty in meta.iter_tag("type") {
        let above = parents(meta, known, ty);
        for (name, n) in specializations(meta, ty) {
            if above.contains(&name) {
                doubled.push((meta.get_raw(ty, "name").unwrap_or("?").to_owned(), name, n));
            } else if let Some((_, base)) = CLASHES.iter().find(|(own, base)| *own == name && above.contains(*base)) {
                clashing.push((meta.get_raw(ty, "name").unwrap_or("?").to_owned(), name, *base, n));
            }
        }
    }
    for (ty, name, n) in doubled {
        meta.remove(n)?;
        log.push(t!("Type {ty} · {name} removed, already part of the base type in FS25"));
    }
    for (ty, name, base, n) in clashing {
        meta.remove(n)?;
        log.push(t!("Check – type {ty} · {name} removed, FS25 cannot combine it with {base} of the base type"));
    }
    Ok(())
}

/// Takes the goods of removed crops out of every file of the mod, FS25 reports each unknown name.
pub(super) fn removed_goods(
    gone: &BTreeSet<String>,
    root: &Path,
    desc: &Path,
    skip: &BTreeSet<PathBuf>,
    changes: &mut BTreeMap<PathBuf, Vec<u8>>,
    log: &mut Vec<String>,
) -> Result<()> {
    if gone.is_empty() {
        return Ok(());
    }
    let mut files = Vec::new();
    collect(root, &mut files)?;
    let mut list = changes.keys().cloned().collect::<BTreeSet<_>>();
    for f in files.iter().filter(|f| !skip.contains(*f) && *f != desc) {
        list.insert(f.strip_prefix(root)?.to_owned());
    }
    let mut count = 0;
    for rel in list.into_iter().filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml"))) {
        let bytes = match changes.get(&rel) {
            Some(b) => b.clone(),
            None => fs::read(root.join(&rel))?,
        };
        let text = String::from_utf8_lossy(&bytes).to_ascii_uppercase();
        if !gone.iter().any(|g| text.contains(g.as_str())) {
            continue;
        }
        let Ok(mut xml) = Document::from_xml_bytes(&bytes).or_else(|_| read(&root.join(&rel))) else { continue };
        let productions = |xml: &Document| xml.iter_tag("production").count();
        let before = productions(&xml);
        if without_goods(&mut xml, gone)? {
            count += 1;
            let lost = before - productions(&xml);
            if lost > 0 {
                log.push(t!("Check – {}: {lost} production(s) removed, they need a removed crop", rel.display()));
            }
            changes.insert(rel, xml.to_bytes()?);
        }
    }
    log.push(t!("Goods of removed crops taken out of {count} file(s): {}", gone.iter().cloned().collect::<Vec<_>>().join(", ")));
    Ok(())
}

/// Lists lose the names in `gone`. Entries about nothing else disappear, productions as a whole.
fn without_goods(xml: &mut Document, gone: &BTreeSet<String>) -> Result<bool> {
    let is_gone = |v: &str| gone.contains(&v.trim().to_ascii_uppercase());
    let mut remove = Vec::new();
    let mut changed = false;
    for n in xml.iter().collect::<Vec<_>>() {
        let entry = matches!(xml.tag(n), "fillType" | "fruitType");
        let attrs = xml.attrs(n).map(|(k, v)| (k.to_owned(), v.to_owned())).collect::<Vec<_>>();
        for (key, value) in attrs {
            let lower = key.to_ascii_lowercase();
            if ["filltypes", "fruittypes"].iter().any(|k| lower.ends_with(k)) {
                let left = value.split_whitespace().filter(|v| !is_gone(v)).collect::<Vec<_>>();
                if left.len() == value.split_whitespace().count() {
                    continue;
                }
                changed = true;
                if left.is_empty() {
                    remove.push(n);
                } else {
                    xml.set(n, &key, &left.join(" "));
                }
            } else if is_gone(&value) && (["filltype", "fruittype", "filltypename", "fruittypename"].iter().any(|k| lower.ends_with(k)) || entry && key == "name") {
                changed = true;
                let mut production = Some(n);
                while let Some(p) = production.filter(|&p| xml.tag(p) != "production") {
                    production = xml.parent(p);
                }
                if let Some(p) = production {
                    remove.push(p);
                } else if entry || xml.children(n).next().is_none() {
                    remove.push(n);
                } else {
                    xml.remove_attr(n, &key);
                }
            }
        }
    }
    // An entry inside another removed one is gone already.
    let inside = |n| std::iter::successors(xml.parent(n), |&p| xml.parent(p)).any(|p| remove.contains(&p));
    let mut top = remove.iter().copied().filter(|&n| n != xml.root() && !inside(n)).collect::<Vec<_>>();
    let mut seen = Vec::new();
    top.retain(|n| !seen.contains(n) && { seen.push(*n); true });
    xml.remove_elements(&top)?;
    Ok(changed)
}

/// Barns with a fence the player places need the meadow of FS25.
pub(super) fn meadow_types(meta: &mut Document, known: &Known, types: &BTreeSet<String>) -> Result<()> {
    const NAME: &str = "husbandryMeadow";
    for ty in meta.iter_tag("type").collect::<Vec<_>>() {
        let barn = meta.parent(ty).is_some_and(|p| meta.tag(p) == "placeableTypes")
            && meta.get_raw(ty, "name").is_some_and(|n| types.contains(n));
        if barn
            && !parents(meta, known, ty).contains(NAME)
            && !specializations(meta, ty).iter().any(|(s, _)| s == NAME)
        {
            let n = meta.create_element_with("specialization", &[("name", NAME)]);
            meta.append_child(ty, n)?;
        }
    }
    Ok(())
}

/// Building type for pastures whose cows are milked.
pub(super) fn milk_pasture(meta: &mut Document) -> Result<()> {
    let list = match meta.find(meta.root(), "placeableTypes") {
        Some(n) => n,
        None => {
            let n = meta.create_element("placeableTypes");
            meta.append_child(meta.root(), n)?;
            n
        }
    };
    let known = meta.children(list).any(|t| meta.get_raw(t, "name") == Some(placeable::MILK_PASTURE));
    if !known {
        let ty = meta.create_element_with("type", &[
            ("name", placeable::MILK_PASTURE),
            ("parent", "cowHusbandryPasture"),
            ("className", "Placeable"),
            ("filename", "$dataS/scripts/placeables/Placeable.lua"),
        ]);
        let milk = meta.create_element_with("specialization", &[("name", "husbandryMilk")]);
        meta.append_child(ty, milk)?;
        meta.append_child(list, ty)?;
    }
    Ok(())
}

/// FS25 drops texts of a mod whose name it uses itself. Maps old to new names.
pub(super) fn texts(meta: &mut Document, known: &Known, log: &mut Vec<String>) -> BTreeMap<String, String> {
    let mut renamed = BTreeMap::new();
    for n in meta.iter_tag("text").collect::<Vec<_>>() {
        let Some(key) = meta.get_raw(n, "name").filter(|k| known.texts.contains(*k)).map(str::to_owned) else {
            continue;
        };
        let new = format!("{key}_mod");
        meta.set(n, "name", &new);
        log.push(t!("Text {key} also exists in FS25, renamed to {new} in the mod"));
        renamed.insert(key, new);
    }
    renamed
}

pub(super) fn config(
    xml: &mut Document,
    meta: &Document,
    known: &Known,
    renamed: &BTreeMap<String, String>,
    log: &mut Vec<String>,
) {
    let new_name = |v: &str| Some(format!("$l10n_{}", renamed.get(v.trim().strip_prefix("$l10n_")?)?));
    let shader = |v: &str| (v == "lightControl").then(|| "lightIds0".to_owned());
    // Only shader values may leave a component open with "-".
    let filled = |k: &str, v: &str| {
        let parts = v.split_whitespace().collect::<Vec<_>>();
        (matches!(k, "startRot" | "endRot" | "startTrans" | "endTrans") && parts.contains(&"-"))
            .then(|| parts.iter().map(|p| if *p == "-" { "0" } else { p }).collect::<Vec<_>>().join(" "))
    };
    for n in xml.iter().collect::<Vec<_>>() {
        let fixed = xml
            .attrs(n)
            .filter_map(|(k, v)| {
                let new = new_name(v).or_else(|| filled(k, v)).or_else(|| {
                    (k == "shaderParameter").then(|| shader(v)).flatten()
                })?;
                Some((k.to_owned(), new))
            })
            .collect::<Vec<_>>();
        for (k, v) in fixed {
            xml.set(n, &k, &v);
        }
        for id in xml.child_nodes(n).to_vec() {
            if let Some(v) = xml.text(id).and_then(new_name) {
                xml.set_text(id, &v);
            }
        }
    }
    vehicle_xml::trim_numbers(xml);
    for n in xml.iter().filter(|&n| xml.get_raw(n, "params").is_some()).collect::<Vec<_>>() {
        // The game itself never fills in values here, so its text has no place for them.
        let plain = xml
            .get_raw(n, "name")
            .and_then(|v| v.strip_prefix("$l10n_"))
            .is_some_and(|k| known.texts.contains(k) && !known.filled.contains(k));
        if plain {
            xml.remove_attr(n, "params");
        }
    }
    let sheep = xml.iter_tag("animals").any(|n| xml.get_raw(n, "type") == Some("SHEEP"));
    for n in xml.iter_tag("palletSpawner").filter(|_| sheep).collect::<Vec<_>>() {
        let types = xml.get_raw(n, "fillTypes").unwrap_or("").to_owned();
        let has = |t| types.split_whitespace().any(|v| v == t);
        if has("WOOL") && !has("GOATMILK") {
            xml.set(n, "fillTypes", &format!("{types} GOATMILK"));
            log.push(t!("Sheep barn · pallets for goat milk added, FS25 also keeps goats there").into());
        }
    }
    let Some(store) = xml.find(xml.root(), "storeData") else { return };
    let value = |xml: &Document, tag: &str| {
        let n = xml.find(store, tag)?;
        xml.child_nodes(n).iter().find_map(|&id| Some((id, xml.text(id)?.trim().to_owned())))
    };
    if let Some((id, _)) = value(xml, "lifetime").filter(|(_, v)| v.parse::<f64>().is_ok_and(|v| v <= 0.0)) {
        // The value the game falls back to.
        xml.set_text(id, "600");
    }
    if let Some((id, brand)) = value(xml, "brand").filter(|(_, v)| !v.is_empty() && !known.brands.is_empty() && !known.brands.contains(&v.to_ascii_uppercase())) {
        if !meta.iter_tag("brand").any(|b| meta.get_raw(b, "name").is_some_and(|b| b.eq_ignore_ascii_case(&brand))) {
            log.push(t!("Brand {brand} is known neither in the mod nor in FS25, LIZARD used instead"));
            xml.set_text(id, "LIZARD");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(v: &[&str]) -> BTreeSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn known() -> Known {
        Known {
            texts: set(&["configuration_weeder", "configuration_extension", "configuration_lengthX"]),
            filled: set(&["configuration_lengthX"]),
            brands: set(&["LIZARD", "FENDT", "NONE"]),
            categories: set(&["TRACTORSM"]),
            types: BTreeMap::from([
                ("woodHarvester".to_owned(), set(&["woodHarvester", "cylinderedFoldable"])),
                ("cowHusbandryBarnMilk".to_owned(), set(&["solarPanels", "husbandryMilk"])),
            ]),
        }
    }

    #[test]
    fn specializations_of_the_parent_are_not_repeated() -> Result<()> {
        let mut meta = Document::parse(
            r#"<modDesc><vehicleTypes><type name="p" parent="woodHarvester"><specialization name="cylinderedFoldable"/><specialization name="own"/></type><type name="q" parent="p"><specialization name="own"/></type></vehicleTypes>
            <placeableTypes><type name="s" parent="cowHusbandryBarnMilk"><specialization name="solarPanels"/></type><type name="t" parent="simplePlaceable"><specialization name="solarPanels"/></type></placeableTypes></modDesc>"#,
        )?;
        inherited(&mut meta, &known(), &mut vec![])?;
        let left = meta
            .iter_tag("specialization")
            .map(|n| (meta.get_raw(meta.parent(n).unwrap(), "name").unwrap(), meta.get_raw(n, "name").unwrap()))
            .collect::<Vec<_>>();
        assert_eq!(left, [("p", "own"), ("t", "solarPanels")]);
        Ok(())
    }

    /// Barns of FS25 have solar panels, which define the same function as the wind turbine. The type would not load.
    #[test]
    fn specializations_that_clash_with_the_parent_are_removed() -> Result<()> {
        let mut meta = Document::parse(
            r#"<modDesc><placeableTypes><type name="barn" parent="cowHusbandryBarnMilk"><specialization name="windTurbine"/><specialization name="own"/></type><type name="mill" parent="simplePlaceable"><specialization name="windTurbine"/></type></placeableTypes></modDesc>"#,
        )?;
        inherited(&mut meta, &known(), &mut vec![])?;
        let left = meta.iter_tag("specialization").map(|n| meta.get_raw(n, "name").unwrap()).collect::<Vec<_>>();
        assert_eq!(left, ["own", "windTurbine"]);
        Ok(())
    }

    /// FS25 ignores texts whose name it uses itself and shows its own text.
    #[test]
    fn texts_with_a_name_of_the_game_are_renamed() -> Result<()> {
        let mut meta = Document::parse(
            r#"<modDesc><l10n><text name="configuration_weeder"><de>Ohne Mulchegge</de></text><text name="own"><de>x</de></text></l10n></modDesc>"#,
        )?;
        let renamed = texts(&mut meta, &known(), &mut vec![]);
        assert_eq!(renamed.len(), 1);
        let mut xml = Document::parse(r#"<vehicle><designConfiguration name="$l10n_configuration_weeder"/><a name="$l10n_own"/><b>$l10n_configuration_weeder</b></vehicle>"#)?;
        config(&mut xml, &meta, &known(), &renamed, &mut vec![]);
        let key = &renamed["configuration_weeder"];
        assert_ne!(key, "configuration_weeder");
        assert!(meta.write().contains(&format!(r#"<text name="{key}">"#)));
        assert_eq!(xml.write().matches(&format!("$l10n_{key}")).count(), 2);
        assert!(xml.write().contains("$l10n_own"));
        Ok(())
    }

    #[test]
    fn values_filled_into_texts_are_told_apart() {
        assert_eq!(filled_text(r#"configurationSet name="$l10n_lengthX" params="3">"#), Some("lengthX"));
        assert_eq!(filled_text(r#"configurationSet name="%s %s" params="4|$l10n_extension">"#), None);
        assert_eq!(filled_text(r#"configurationSet name="$l10n_extension">"#), None);
    }

    #[test]
    fn values_the_game_rejects_are_replaced() -> Result<()> {
        let meta = Document::parse(r#"<modDesc><brands><brand name="MINE"/></brands></modDesc>"#)?;
        let convert = |s: &str| -> Result<String> {
            let mut xml = Document::parse(s)?;
            config(&mut xml, &meta, &known(), &BTreeMap::new(), &mut vec![]);
            Ok(xml.write())
        };
        let store = |b: &str, l: &str| format!("<placeable><storeData><lifetime>{l}</lifetime><brand>{b}</brand></storeData></placeable>");
        assert!(convert(&store("PROVITA", "0"))?.contains(&"<lifetime>600</lifetime><brand>LIZARD</brand>"));
        assert!(convert(&store("MINE", "900"))?.contains(&"<lifetime>900</lifetime><brand>MINE</brand>"));
        assert!(convert(r#"<placeable><colorConfiguration color="0.07 0.73 1 "/></placeable>"#)?.contains(r#""0.07 0.73 1""#));
        assert!(convert(&store("None", "900"))?.contains("<brand>None</brand>"));
        // Sheep barns of FS25 also keep goats.
        let barn = |animal: &str| format!(r#"<placeable><husbandry><animals type="{animal}"/><pallets><palletSpawner fillTypes="WOOL"/></pallets></husbandry></placeable>"#);
        assert!(convert(&barn("SHEEP"))?.contains(r#"fillTypes="WOOL GOATMILK""#));
        assert!(convert(&barn("RABBIT"))?.contains(r#"fillTypes="WOOL""#));
        let sets = convert(r#"<vehicle><configurationSet name="$l10n_configuration_extension" params="1000"/><configurationSet name="$l10n_configuration_lengthX" params="3"/><configurationSet name="$l10n_unknown" params="4"/></vehicle>"#)?;
        assert_eq!(sets.matches("params=").count(), 2, "{sets}");
        let part = convert(r#"<vehicle><part node="a" startRot="0 - 0" endRot="0 90 0"/><part node="b" shaderParameter="lightControl" shaderEndValues="0.4 - 0 0"/></vehicle>"#)?;
        assert!(part.contains(r#"startRot="0 0 0""#), "{part}");
        assert!(part.contains(r#"shaderParameter="lightIds0" shaderEndValues="0.4 - 0 0""#), "{part}");
        Ok(())
    }

    #[test]
    fn milked_pastures_get_a_type() -> Result<()> {
        let mut meta = Document::parse("<modDesc><maps/></modDesc>")?;
        milk_pasture(&mut meta)?;
        milk_pasture(&mut meta)?;
        let text = meta.write();
        assert_eq!(text.matches(r#"<type name="cowHusbandryPastureMilk" parent="cowHusbandryPasture""#).count(), 1, "{text}");
        // The game looks for the script of the parent in the folder of the mod.
        assert!(text.contains(r#"filename="$dataS/scripts/placeables/Placeable.lua""#) && text.contains(r#"className="Placeable""#), "{text}");
        assert_eq!(text.matches(r#"<specialization name="husbandryMilk"/>"#).count(), 1, "{text}");
        Ok(())
    }

    #[test]
    fn buildings_forget_the_goods_of_removed_crops() -> Result<()> {
        let gone = ["TRITICALE".to_owned(), "LINSEED".to_owned()].into();
        let mut xml = Document::parse(
            r#"<placeable><storage fillTypes="WHEAT triticale OAT"><capacity fillType="TRITICALE" capacity="5"/></storage>
<unloadTrigger fillTypes="LINSEED"><baleTrigger node="0"/></unloadTrigger><fillType name="triticale" priceScale="1"/><fillType name="WHEAT"/>
<production id="oil"><inputs><input fillType="LINSEED"/><input fillType="WATER"/></inputs></production><production id="flour"><input fillType="WHEAT"/></production>
<fillUnit startFillType="LINSEED"><node name="LINSEED"/></fillUnit></placeable>"#,
        )?;
        assert!(without_goods(&mut xml, &gone)?);
        let text = xml.write();
        for part in [r#"<storage fillTypes="WHEAT OAT""#, r#"<fillType name="WHEAT"/>"#, r#"id="flour""#, r#"<fillUnit><node name="LINSEED"/>"#] {
            assert!(text.contains(part), "{part}\n{text}");
        }
        for part in ["capacity", "unloadTrigger", "riticale", r#"id="oil""#] {
            assert!(!text.contains(part), "{part}\n{text}");
        }
        assert!(!without_goods(&mut xml, &gone)?);
        Ok(())
    }
}
