//! Maps: terrain, plants and configuration come from `scene::map_upgrade`, this module asks the user and sets
//! the collisions of the scene.
use super::*;
use scene::map_upgrade::{Proposal, Source};

/// Suggested translation of the terrain, waiting for the approval of the user.
pub(super) struct Review {
    /// Scene of the map.
    pub scene: PathBuf,
    pub proposal: Proposal,
    pub reply: std::sync::mpsc::Sender<Proposal>,
}

/// Looks at the terrain and lets the user check the result, even in automatic mode: what grows on the map and how the
/// ground looks is a matter of taste. `None` for maps without terrain.
pub(super) fn propose(scene: &Path, entries: &[Entry], root: &Path, paths: &PathConfig, old: &Path, ask: Option<&Asker>) -> Result<Option<Proposal>> {
    let doc = Document::load(root.join(scene))?;
    let source = Source {
        root: root.to_owned(),
        scene: scene.to_owned(),
        configs: entries.iter().map(|e| e.path.clone()).collect(),
        paths: paths.clone(),
        old: old.to_owned(),
    };
    let Some(mut proposal) = Proposal::new(source, &doc)? else { return Ok(None) };
    if let Some(run) = ask.and_then(|a| a.unattended.as_ref()) {
        run.review(scene, &mut proposal)?;
        return Ok(Some(proposal));
    }
    let Some(tx) = ask.and_then(|a| a.reviews.as_ref()) else { return Ok(Some(proposal)) };
    let (reply, rx) = std::sync::mpsc::channel();
    tx.send(Review { scene: scene.to_owned(), proposal, reply }).map_err(|_| i18n::tr(replacements::CANCELLED))?;
    Ok(Some(rx.recv().map_err(|_| i18n::tr(replacements::CANCELLED))?))
}

/// Things beside a road that carry its name.
const NOT_A_ROAD: [&str; 14] =
    ["sign", "schild", "lamp", "light", "lantern", "fence", "zaun", "post", "pole", "barrier", "wall", "rail", "tree", "cone"];

fn is_road(name: &str) -> bool {
    let name = name.to_lowercase();
    ["road", "strasse", "straße", "asphalt", "street", "highway"].iter().any(|w| name.contains(w)) && !NOT_A_ROAD.iter().any(|w| name.contains(w))
}

/// FS25 preset for an FS22 body of a map. The second value is `false` for a guess.
fn preset(mask: Option<u32>, trigger: bool, dynamic: bool, tree: bool, name: &str) -> (&'static str, bool) {
    // Without a mask the body collided with everything (0xff).
    let value = mask.unwrap_or(0xff);
    let bit = |n: u32| value & (1 << n) != 0;
    if trigger {
        return trigger_role(value).map_or(("PLAYER_VEHICLE_TRIGGER", false), |r| (r, true));
    }
    match value {
        _ if bit(31) => ("WATER", true),
        _ if tree => ("TREE", true),
        0x80000 => ("TIP_BLOCKING_COL", true),
        0x20000 => ("ANIMAL_POSITIONING_COL", true),
        0x100 => ("SELECTION_COL", true),
        _ if bit(30) => ("EXACT_FILL_ROOT_NODE", true),
        _ if name.starts_with("floorCollision") => ("PALLET_FLOOR", true),
        _ if dynamic => ("DYNAMIC_OBJECT", true),
        _ if is_road(name) => ("ROAD", true),
        // All solid layers, or players and vehicles
        _ => ("STATIC_OBJECT", value & 0xff == 0xff || bit(1) || bit(13)),
    }
}

/// Replaces the old masks of the whole scene. Bodies without a mask get a filter as well, the default of FS25 is not
/// solid for everything.
pub(super) fn collisions(xml: &mut Document, log: &mut Vec<String>) -> Result<()> {
    let flags = CollisionFlags::builtin();
    let scene = xml.find(xml.root(), "Scene").ok_or(t!("Scene missing"))?;
    let mut counts = BTreeMap::<&str, usize>::new();
    let mut guesses = BTreeSet::new();
    for id in xml.descendants(scene).collect::<Vec<_>>() {
        if let Some(value) = xml.get_raw(id, "buildNavMeshMask").and_then(|v| v.parse::<u32>().ok()) {
            xml.set(id, "buildNavMeshMask", &format!("{value:#x}"));
        }
        let yes = |n, key| matches!(xml.get_raw(n, key), Some("true" | "1"));
        let old = xml.get_raw(id, "collisionMask");
        let body = ["static", "kinematic", "dynamic", "trigger", "compoundChild"].iter().any(|k| yes(id, k));
        let filtered = xml.get_raw(id, "collisionFilterGroup").is_some() || xml.get_raw(id, "collisionFilterMask").is_some();
        if (old.is_none() && (!body || filtered)) || xml.tag(id) == "TerrainTransformGroup" {
            continue;
        }
        let mask = match old {
            Some(v) => Some(match v.strip_prefix("0x") {
                Some(hex) => u32::from_str_radix(hex, 16)?,
                // Some exporters write the highest bit as a sign.
                None => v.trim().parse::<i64>()? as u32,
            }),
            None => None,
        };
        // Parts of a compound move with its main body.
        let mut main = id;
        while !yes(main, "compound") && yes(id, "compoundChild") {
            match xml.parent(main).filter(|&p| p != scene) {
                Some(p) => main = p,
                None => break,
            }
        }
        let name = xml.get(id, "name").unwrap_or_default().into_owned();
        // Trees that can be cut carry the type of their wood.
        let tree = xml.get_raw(id, "splitType").is_some_and(|v| v != "0") || mask == Some(0x100_3822);
        let (preset, sure) = preset(mask, yes(id, "trigger"), yes(id, "dynamic") || yes(main, "dynamic"), tree, &name);
        if !sure {
            guesses.insert(t!("Check – collision {name} (mask {}) converted as {preset}", mask.unwrap_or(255)));
        }
        *counts.entry(preset).or_default() += 1;
        if let Some((group, mask)) = combined_filter(preset) {
            xml.remove_attr(id, "collisionMask");
            xml.set(id, "collisionFilterGroup", group);
            xml.set(id, "collisionFilterMask", mask);
        } else {
            set_filter(xml, id, &flags, preset)?;
        }
    }
    let list = counts.iter().map(|(name, n)| format!("{name} {n}")).collect::<Vec<_>>().join(", ");
    log.push(t!("Collisions of the map – {list}"));
    log.extend(guesses);
    Ok(())
}

/// A model that no configuration of the converter covers.
pub(super) fn other_scene(path: &Path, root: &Path, paths: &PathConfig, old: &Path) -> Result<(Vec<u8>, Resources)> {
    let mut xml = Document::load(path)?;
    collisions(&mut xml, &mut vec![])?;
    let plan = resources(&mut xml, path.parent().unwrap_or(root), root, &paths.data_dir, old)?;
    Ok((xml.to_bytes()?, plan))
}

/// File name without its last ending, as textures change theirs (`.png`, `.dds`).
fn stem(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    name.rsplit_once('.').map_or(name, |(s, _)| s).to_lowercase()
}

/// Files a text file mentions.
fn mentions(bytes: &[u8]) -> BTreeSet<String> {
    let text = String::from_utf8_lossy(bytes);
    let part = |p: &&str| p.rsplit_once('.').is_some_and(|(_, e)| (2..=6).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()));
    let local = |p: &&str| !p.starts_with("$data");
    text.split(['"', '\'', '<', '>']).map(str::trim).filter(local).filter(part).map(stem).collect()
}

/// `replaced` and everything only they refer to. Whatever another file of the mod mentions stays.
pub(super) fn unused(
    replaced: BTreeSet<PathBuf>,
    root: &Path,
    files: &[PathBuf],
    changes: &BTreeMap<PathBuf, Vec<u8>>,
    skip: &BTreeSet<PathBuf>,
) -> Result<BTreeSet<PathBuf>> {
    let mut texts = BTreeMap::new();
    let mut by_stem = BTreeMap::<String, Vec<&PathBuf>>::new();
    for file in files.iter().filter(|f| !skip.contains(*f)) {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        by_stem.entry(stem(&name)).or_default().push(file);
        if file.extension().is_some_and(|e| ["xml", "i3d", "lua"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
            let found = match changes.get(file.strip_prefix(root)?) {
                Some(new) => mentions(new),
                None => mentions(&fs::read(file)?),
            };
            texts.insert(file, found);
        }
    }
    let mut left = BTreeSet::new();
    let mut open = replaced.iter().map(|f| root.join(f)).collect::<Vec<_>>();
    while let Some(file) = open.pop() {
        if file.is_file() && !changes.contains_key(file.strip_prefix(root)?) && left.insert(file.clone()) {
            let next = texts.get(&file).into_iter().flatten().filter_map(|s| by_stem.get(s)).flatten();
            open.extend(next.map(|f| (*f).clone()));
        }
    }
    let mut used = texts.iter().filter(|(f, _)| !left.contains(**f)).flat_map(|(_, m)| m.iter()).collect::<BTreeSet<_>>();
    loop {
        let back = left.iter().filter(|f| used.contains(&stem(&f.file_name().unwrap_or_default().to_string_lossy()))).cloned().collect::<Vec<_>>();
        if back.is_empty() {
            return Ok(left);
        }
        for f in back {
            left.remove(&f);
            used.extend(texts.get(&f).into_iter().flatten());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaced_files_go_only_if_nothing_else_uses_them() -> Result<()> {
        let dir = crate::references::tests::temp_dir("fs22_unused").canonicalize()?;
        for (name, text) in [
            ("map.xml", r#"<map a="keep.xml" b="$data/foliage/a.i3d"/>"#),
            ("keep.xml", r#"<x a="textures/shared.png" b="b.i3d"/>"#),
            ("old.xml", r#"<x a="a.i3d" b="b.i3d"/>"#),
            ("a.i3d", r#"<x externalShapesFile="a.i3d.shapes" f="shared.dds" g="own.png"/>"#),
            ("a.i3d.shapes", ""),
            ("b.i3d", ""),
            ("shared.dds", ""),
            ("own.dds", ""),
        ] {
            fs::write(dir.join(name), text)?;
        }
        let mut files = vec![];
        collect(&dir, &mut files)?;
        let left = unused(["old.xml".into()].into(), &dir, &files, &BTreeMap::new(), &BTreeSet::new())?;
        let names = left.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(names, ["a.i3d", "a.i3d.shapes", "old.xml", "own.dds"]);
        Ok(())
    }

    #[test]
    fn bodies_of_a_map_get_fs25_filters() -> Result<()> {
        let mut xml = Document::parse(
            r#"<i3D><Scene>
  <TerrainTransformGroup name="terrain" static="true" collisionFilterGroup="0x100" collisionFilterMask="0xfffff9c3" nodeId="1"/>
  <Shape name="LOD0" static="true" splitType="4" collisionMask="16791586" nodeId="2"/>
  <Shape name="waterPlane" static="true" collisionMask="2147483648" nodeId="3"/>
  <Shape name="wall" static="true" nodeId="4"/>
  <Shape name="shopTrigger" static="true" trigger="true" collisionMask="3145728" nodeId="5"/>
  <Shape name="mainRoad03" static="true" nodeId="6"/>
  <Shape name="alpsRoadFence" static="true" nodeId="7"/>
  <Shape name="pallet" dynamic="true" compound="true" collisionMask="2109442" nodeId="8"><Shape name="part" compoundChild="true" nodeId="9"/></Shape>
  <TransformGroup name="group" nodeId="10"/>
</Scene></i3D>"#,
        )?;
        let mut log = vec![];
        collisions(&mut xml, &mut log)?;
        let found = xml.iter().filter_map(|n| Some(format!("{} {}", xml.get_raw(n, "name")?, xml.get_raw(n, "collisionFilterGroup").unwrap_or("-")))).collect::<Vec<_>>();
        let expected = [
            "terrain 0x100", "LOD0 0x830", "waterPlane 0x80000000", "wall 0x3e", "shopTrigger 0x20000000", "mainRoad03 0x601c", "alpsRoadFence 0x3e",
            "pallet 0x4003c", "part 0x4003c", "group -",
        ];
        assert_eq!(found, expected);
        assert!(!xml.write().contains("collisionMask=") && log.len() == 1, "{log:?}");
        Ok(())
    }
}
