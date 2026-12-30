use super::*;

mod arrays;
mod catalog;
mod compat;
mod dependencies;
mod decisions;
mod dialog;
pub(crate) use dialog::Dialog;
mod loops;
mod map_scene;
mod maps;
mod replacements;
mod upgrade;
mod cleanup;
mod rebuild;
mod scripts;
pub(crate) mod unattended;
use replacements::{Answer, Asker, Choice, Question, Resolver};
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

/// Line of the report about a missing file that already has a replacement.
fn already_replaced(line: &str) -> bool {
    line.starts_with(t!("Error – ")) && (line.contains(t!(", used instead: ")) || line.contains(t!("FS22 original copied")))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Building,
    Vehicle,
    Map,
}
impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Building => t!("Building"),
            Self::Vehicle => t!("Vehicle"),
            Self::Map => t!("Map"),
        }
    }
}

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    kind: Kind,
    class: String,
}
#[derive(Clone)]
pub(super) struct Plan {
    desc: PathBuf,
    jobs: BTreeMap<PathBuf, Vec<Entry>>,
    wheels: BTreeSet<PathBuf>,
    external: BTreeMap<PathBuf, PathBuf>,
    /// Shop entries for several pallets at once, on an FS22 base-game scene.
    purchases: Vec<PathBuf>,
    notes: Vec<String>,
    /// FS22 mods this one needs, with the number of files that use them. None of them exists in FS25.
    dependencies: BTreeMap<String, usize>,
    /// Own Lua files. They do not stop the conversion.
    scripts: Vec<scripts::Script>,
    /// Leave the FS22 code active instead of taking it out of the modDesc.
    keep_scripts: bool,
    errors: Vec<String>,
}

/// Virus scanners and the search index briefly hold freshly written files open.
/// Windows then refuses to rename the folder, so wait for them to finish.
fn publish(staging: &Path, dest: &Path) -> std::io::Result<()> {
    let mut attempts = 0;
    loop {
        match fs::rename(staging, dest) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && attempts < 40 => {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            result => return result,
        }
    }
}

// Some GIANTS XML files have whitespace before the closing '>' in end tags.
// Normalize only the copy in memory, the lossless editor document rejects it.
fn read(file: &Path) -> Result<Document> {
    let bytes = fs::read(file)?;
    match Document::from_xml_bytes(&bytes) {
        Ok(doc) => Ok(doc),
        Err(err) if err.msg.starts_with("unexpected </") => {
            let mut fixed = Vec::with_capacity(bytes.len());
            let mut tail = &bytes[..];
            while let Some(i) = tail.windows(2).position(|w| w == b"</") {
                let Some(end) = tail[i..].iter().position(|&b| b == b'>').map(|e| i + e) else {
                    break;
                };
                fixed.extend_from_slice(&tail[..i]);
                fixed.extend_from_slice(tail[i..end].trim_ascii_end());
                fixed.push(b'>');
                tail = &tail[end + 1..];
            }
            fixed.extend_from_slice(tail);
            Ok(Document::from_xml_bytes(&fixed)?)
        }
        Err(e) => Err(e.into()),
    }
}

fn reference(root: &Path, file: &Path, name: &str) -> Result<PathBuf> {
    local(root, name).or_else(|_| {
        let rel = file.parent().unwrap().strip_prefix(root)?.join(name);
        local(root, rel.to_str().ok_or(t!("Invalid path"))?)
    })
}

/// Invisible carrier of the multi-item purchase, renamed in FS25.
const PURCHASE_SCENE: (&str, &str) = (
    "$data/objects/buyableBales/buyableBale.i3d",
    "$data/objects/multiPurchaseItem/multiPurchaseItem.i3d",
);

impl Plan {
    pub(super) fn scan(desc: &Path) -> Result<Self> {
        let desc = desc.canonicalize()?;
        let root = desc.parent().unwrap();
        let mut meta = read(&desc)?;
        let mut plan = Self {
            desc: desc.clone(),
            jobs: BTreeMap::new(),
            wheels: BTreeSet::new(),
            external: BTreeMap::new(),
            purchases: vec![],
            notes: vec![],
            scripts: scripts::list(&meta, root)?,
            keep_scripts: false,
            dependencies: dependencies::required(&meta),
            errors: vec![],
        };
        // Buildings are judged by the types that remain without the scripts.
        scripts::disable(&mut meta, |_| true, &mut vec![])?;
        let mut wanted = BTreeSet::new();
        for n in meta.iter() {
            let key = match meta.tag(n) {
                "storeItem" => "xmlFilename",
                "map" => "configFilename",
                _ => continue,
            };
            let Some(name) = meta.get(n, key) else {
                plan.errors.push(t!("{} without {key}", meta.tag(n)));
                continue;
            };
            if name.starts_with('$') {
                plan.notes.push(t!("External reference – {name}"));
                continue;
            }
            match local(root, &name) {
                Ok(file) => {
                    wanted.insert(file);
                }
                Err(e) => plan.errors.push(e.to_string()),
            }
        }
        let mut candidates = wanted.clone();
        for path in super::super::files(root, "xml")? {
            if path != desc {
                candidates.insert(path.canonicalize()?);
            }
        }
        for file in candidates {
            let rel = file.strip_prefix(root)?.to_owned();
            let explicit = wanted.contains(&file);
            let result = (|| -> Result<()> {
                let xml = read(&file)?;
                for name in dependencies::foreign(&xml, root) {
                    *plan.dependencies.entry(name).or_default() += 1;
                }
                let r = xml.root();
                let kind = match xml.tag(r) {
                    "wheel" if !explicit => {
                        plan.wheels.insert(file.clone());
                        return Ok(());
                    }
                    "placeable" => Kind::Building,
                    "vehicle" => Kind::Vehicle,
                    "map" if explicit => Kind::Map,
                    _ if explicit => {
                        return Err(t!("Unknown XML type {}", xml.tag(r)).into())
                    }
                    _ => return Ok(()),
                };
                if kind == Kind::Building {
                    if let Err(e) = validate_building(&xml, &meta) {
                        plan.notes.push(t!("Unchanged – {} ({}) · {e}",
                            rel.display(),
                            xml.get_raw(r, "type").unwrap_or("?")
                        ));
                        return Ok(());
                    }
                }
                let mut source = xml.clone();
                let mut parent = file.clone();
                let mut visited = BTreeSet::new();
                let scene = loop {
                    let r = source.root();
                    let base = source.find(r, "base").unwrap_or(r);
                    if let Some(name) = source
                        .find(base, "filename")
                        .and_then(|n| source.child_nodes(n).first())
                        .and_then(|&n| source.text(n))
                    {
                        let name = i3dxml::unescape(name.trim());
                        // Local store XML with a scene of the FS22 base game. Its node
                        // paths and materials describe the FS22 scene, even if FS25 has one
                        // with the same name. Both the scene and its binary are read from
                        // LS22, never written there.
                        let folders = match kind {
                            Kind::Vehicle => Some(("vehicles", "extraVehicles")),
                            Kind::Building => Some(("placeables", "extraPlaceables")),
                            Kind::Map => None,
                        };
                        if let Some((from, to)) = folders.filter(|_| parent == file) {
                            if let Some(rel) = name.strip_prefix(&format!("$data/{from}/")) {
                                let src = Path::new(from).join(rel);
                                if !super::is_plain_path(rel)
                                {
                                    return Err(t!("Invalid path of the external scene").into());
                                }
                                let target = Path::new(to).join(rel);
                                if root.join(&target).exists() {
                                    return Err(t!("Target of the external scene is already taken").into());
                                }
                                plan.external.insert(target.clone(), src);
                                break root.join(target);
                            }
                        }
                        if kind == Kind::Vehicle && name == PURCHASE_SCENE.0 {
                            plan.purchases.push(rel.clone());
                            return Ok(());
                        }
                        if name.starts_with('$') {
                            plan.notes
                                .push(t!("{} – external scene {name}", rel.display()));
                            return Ok(());
                        }
                        break reference(root, &parent, &name)?;
                    }
                    let name = source
                        .find(r, "parentFile")
                        .and_then(|n| source.get(n, "xmlFilename"))
                        .ok_or(t!("No I3D in base/filename"))?;
                    if name.starts_with('$') {
                        plan.notes
                            .push(t!("{} – external template {name}", rel.display()));
                        return Ok(());
                    }
                    parent = reference(root, &parent, &name)?;
                    if !visited.insert(parent.clone()) {
                        return Err(t!("Cyclic parentFile references").into());
                    }
                    source = read(&parent)?;
                    if kind == Kind::Building {
                        validate_building(&source, &meta)?;
                        if source.get_raw(source.root(), "type") != xml.get_raw(xml.root(), "type")
                        {
                            return Err(t!("Different building type in parentFile").into());
                        }
                    }
                };
                if !scene
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("i3d"))
                {
                    return Err(t!("No I3D").into());
                }
                let class = xml.get_raw(r, "type").unwrap_or(kind.label()).to_owned();
                let entries = plan
                    .jobs
                    .entry(scene.strip_prefix(root)?.to_owned())
                    .or_default();
                if entries.first().is_some_and(|e| e.kind != kind) {
                    return Err(t!("Contradictory scene types").into());
                }
                entries.push(Entry {
                    path: rel.clone(),
                    kind,
                    class,
                });
                Ok(())
            })();
            if let Err(e) = result {
                let message = format!("{} – {e}", rel.display());
                if explicit {
                    plan.errors.push(message)
                } else {
                    plan.notes.push(message)
                }
            }
        }
        if plan.jobs.is_empty() {
            plan.errors
                .push(t!("No convertible local scene found.").into())
        }
        Ok(plan)
    }

    pub(super) fn first(&self) -> Result<PathBuf> {
        self.jobs
            .iter()
            .find(|(_, entries)| entries[0].kind == Kind::Map)
            .map(|(path, _)| path)
            .or_else(|| self.jobs.keys().next())
            .cloned()
            .ok_or_else(|| self.errors.join("\n").into())
    }

    fn summary(&self, conversion_errors: usize) -> String {
        let count: usize = self.jobs.values().map(Vec::len).sum();
        t!("{} XML entries · {} I3D scenes · {} notes · {} errors",
            count,
            self.jobs.len(),
            self.notes.len(),
            self.errors.len() + conversion_errors
        )
    }

    fn preview(&self) -> String {
        let mut lines = vec![self.overview(self.active_scripts().count())];
        lines.extend(self.script_lines());
        lines.join("\n")
    }

    fn active_scripts(&self) -> impl Iterator<Item = &scripts::Script> {
        self.scripts.iter().filter(|s| self.keep_scripts && !s.replaced)
    }

    fn script_lines(&self) -> Vec<String> {
        self.scripts
            .iter()
            .map(|s| {
                let (level, state) = if s.replaced {
                    (t!("Note"), t!("replaced by FS25 entry"))
                } else if self.keep_scripts {
                    (t!("Error"), t!("FS22 code stays active unchanged, can crash or block loading in FS25"))
                } else {
                    (t!("Check"), t!("not converted and disabled, the function is missing in the game"))
                };
                t!("{level} – Lua script {} · {} · {state}", s.path, s.role)
            })
            .collect()
    }

    fn dependency_lines(&self) -> Vec<String> {
        self.dependencies
            .iter()
            .map(|(name, files)| match files {
                0 => t!("Check – dependency {name} removed, FS22 mods do not run in FS25"),
                _ => t!("Check – dependency {name} removed, {files} file(s) of the mod use it"),
            })
            .collect()
    }

    fn overview(&self, conversion_errors: usize) -> String {
        let mut lines = vec![self.summary(conversion_errors)];
        for (scene, entries) in &self.jobs {
            lines.push(format!(
                "\n{}  {}",
                entries[0].kind.label(),
                scene.display()
            ));
            for e in entries {
                lines.push(format!("    {}  ({})", e.path.display(), e.class));
            }
        }
        for n in &self.notes {
            lines.push(t!("Note – {n}"))
        }
        for e in &self.errors {
            lines.push(t!("Error – {e}"))
        }
        lines.join("\n")
    }

    #[cfg(test)]
    pub(super) fn write(
        &self,
        dest: &Path,
        paths: &PathConfig,
        old: &Path,
        materials: bool,
    ) -> Result<String> {
        self.convert_to(dest, paths, old, materials, None, Choice::Substitute, None)
    }

    fn convert_to(
        &self,
        dest: &Path,
        paths: &PathConfig,
        old: &Path,
        materials: bool,
        ask: Option<&Asker>,
        default: Choice,
        catalog: Option<&catalog::Catalog>,
    ) -> Result<String> {
        if !self.errors.is_empty() {
            return Err(self.errors.join("\n").into());
        }
        let root = self.desc.parent().unwrap();
        let parent = dest.parent().ok_or(t!("Target folder missing"))?.canonicalize()?;
        let name = dest
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(t!("Mod name missing"))?;
        if !name.starts_with(|c: char| c.is_ascii_alphabetic())
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err(t!("Enter the mod folder without extension. Start with a letter and use only A–Z, a–z, digits and _.").into());
        }
        if dest.exists()
            || parent.starts_with(root)
            || paths.is_protected(dest)
            || PathConfig::with_data_dir(old).is_protected(dest)
        {
            return Err(
                t!("Please choose a new folder outside the source mod and the game directories.").into(),
            );
        }
        let header = |errors| t!("Better GE · FS22 → FS25\nSource {}\nTarget {}\n{}",
            root.display(),
            dest.display(),
            self.overview(errors)
        );
        let mut log = vec![header(0)];
        log.extend(self.script_lines());
        let mut meta = read(&self.desc)?;
        log.push(format!(
            "\nmodDesc.xml – descVersion {} → 100",
            meta.get_raw(meta.root(), "descVersion").unwrap_or("?")
        ));
        meta.set(meta.root(), "descVersion", "100");
        let replaced = self.scripts.iter().filter(|s| s.replaced).map(|s| s.path.to_ascii_lowercase()).collect::<Vec<_>>();
        scripts::disable(&mut meta, |f| !self.keep_scripts || replaced.iter().any(|r| r == f), &mut log)?;
        super::placeable_types(&mut meta, &mut log);
        upgrade::vehicle_types(&mut meta, &mut log);
        let known = cleanup::Known::load(&paths.data_dir);
        cleanup::inherited(&mut meta, &known, &mut log)?;
        let renamed = cleanup::texts(&mut meta, &known, &mut log);
        let categories = scripts::categories(&mut meta, root, &known, &renamed, &mut log)?;
        // The game refuses mods whose dependencies are not installed.
        for n in meta.iter_tag("dependencies").collect::<Vec<_>>() {
            meta.remove(n)?;
        }
        log.extend(self.dependency_lines());
        let mut pastures = BTreeSet::new();
        let mut milk_pasture = false;
        if let Some(group) = meta.find(meta.root(), "l10n") {
            let mut keys = BTreeSet::new();
            for n in meta.children(group).collect::<Vec<_>>() {
                if let Some(key) = meta.get_raw(n, "name").map(str::to_ascii_lowercase) {
                    if matches!(
                        key.as_str(),
                        "configuration_mirrors" | "configuration_tines"
                    ) || !keys.insert(key.clone())
                    {
                        log.push(t!("Duplicate language entry skipped – {key}"));
                        meta.remove(n)?;
                    }
                }
            }
        }
        let mut changes = BTreeMap::new();
        let mut pulses = BTreeMap::new();
        let mut extras = BTreeMap::new();
        let mut skip = BTreeSet::new();
        let mut remaining = super::super::files(root, "i3d")?
            .into_iter()
            .collect::<BTreeSet<_>>();
        let mut generated = vehicle::Details::default();
        let mut resolver = Resolver::new(paths, old, root, ask, default);
        resolver.catalog = catalog;
        if ask.is_some() && !cfg!(test) {
            resolver.load_preferences(replacements::preferences());
        }
        let mut shared = compat::Shared::default();
        let legacy_colors = compat::colors(old, &paths.data_dir, &meta, catalog)?;
        let mut jobs = self.jobs.clone();
        // Without FS22 the XML can only keep using the FS25 scene of the same name.
        for (target, src) in &self.external {
            if !old.join(src).is_file() && paths.data_dir.join(src).is_file() {
                for e in jobs.remove(target).into_iter().flatten() {
                    log.push(t!("Check – {} · FS22 scene missing, XML unchanged with FS25 scene {}",
                        e.path.display(),
                        src.display()
                    ));
                }
            }
        }
        let shop = decisions::shop_choices(self, paths, ask, &mut log)?;
        let mut l10n = dependencies::L10n::load(&meta, root)?;
        let mut building_parts = BTreeSet::new();
        let mut plants = BTreeSet::new();
        let mut props = BTreeMap::<String, BTreeSet<String>>::new();
        for entry in self
            .jobs
            .values()
            .flatten()
            .filter(|e| e.kind == Kind::Building)
        {
            let config = read(&root.join(&entry.path))?;
            for n in config.iter_tag("dynamicallyLoadedPart") {
                if let Some(name) = config.get_raw(n, "filename").filter(|s| s.starts_with("$data/maps/textures/shared/props/") || s.starts_with("$data/placeables/")) {
                    props.entry(name.to_owned()).or_default().insert(config.get_raw(n, "node").unwrap_or("").to_owned());
                }
                if let Some(name) = config
                    .get(n, "filename")
                    .filter(|v| !v.starts_with('$') && v.to_ascii_lowercase().ends_with(".i3d"))
                {
                    let file = local(root, &name)?.strip_prefix(root)?.to_owned();
                    if !self.jobs.contains_key(&file) {
                        building_parts.insert(file.clone());
                        jobs.entry(file).or_default();
                    }
                }
            }
            for name in config.iter_tag("husbandry").filter_map(|n| config.get(n, "cleaningAreasFilename")) {
                if let Ok(file) = local(root, &name) {
                    let file = file.strip_prefix(root)?.to_owned();
                    if !self.jobs.contains_key(&file) {
                        building_parts.insert(file.clone());
                        jobs.entry(file).or_default();
                    }
                }
            }
            // Own greenhouse plants: a definition XML that names its scene.
            for name in config.iter_tag("plant").filter_map(|n| config.get(n, "xmlFilename")) {
                let Ok(path) = local(root, &name) else {
                    continue;
                };
                let plant = read(&path)?;
                let scene = plant
                    .find(plant.root(), "i3dFilename")
                    .and_then(|n| plant.element_text(n))
                    .and_then(|v| local(root, v.trim()).ok());
                if let Some(file) = scene {
                    let file = file.strip_prefix(root)?.to_owned();
                    if !self.jobs.contains_key(&file) {
                        building_parts.insert(file.clone());
                        jobs.entry(file).or_default();
                    }
                }
                plants.insert(path);
            }
        }
        shared.building_props(root, old, &paths.data_dir, props)?;
        building_parts.extend(shared.scenes.keys().cloned());
        let mut dependencies = plants;
        let mut bindings = dependencies::Bindings::new();
        let mut hub_colors = BTreeMap::new();
        for entry in self
            .jobs
            .values()
            .flatten()
            .filter(|e| e.kind == Kind::Vehicle)
        {
            let config = read(&root.join(&entry.path))?;
            shared.inspect(&config, root, &paths.data_dir, old, &mut changes)?;
            for file in dependencies::scenes(&config, root, &mut bindings)? {
                jobs.entry(file).or_default();
            }
            for n in config.iter().filter(|&n| {
                matches!(
                    config.tag(n),
                    "wheel"
                        | "dynamicallyLoadedWheel"
                        | "crawler"
                        | "sharedLight"
                        | "sounds"
                        | "beaconLight"
                        | "hub"
                ) || config
                    .parent(n)
                    .is_some_and(|p| config.tag(p) == "powerTakeOffs")
            }) {
                if let Some(name) = config.get(n, "filename") {
                    if !name.starts_with('$') && name.to_ascii_lowercase().ends_with(".xml") {
                        if let Ok(path) = local(root, &name) {
                            dependencies.insert(path);
                        }
                    }
                }
            }
        }
        // Spare wheels can also live beside the vehicle XML.
        if self.jobs.values().flatten().any(|e| e.kind == Kind::Vehicle) {
            dependencies.extend(self.wheels.iter().cloned());
        }
        for (name, target) in shared.replacements.clone() {
            if let Some(rel) = name.strip_prefix("$data/") {
                if !paths.data_dir.join(rel).is_file()
                    && resolver.choose(&name, Some(target.clone()), None, None, &mut log)?
                        == Choice::Keep
                {
                    shared.replacements.remove(&name);
                    shared.scenes.remove(Path::new(&target));
                }
            }
        }
        // Hose materials and connectors are only named by the mod's hose list.
        for list in meta
            .iter_tag("connectionHose")
            .filter_map(|n| meta.get(n, "xmlFilename"))
            .filter_map(|name| local(root, &name).ok())
        {
            let hoses = read(&list)?;
            for n in hoses.iter() {
                let Some(name) = hoses.get(n, "filename") else {
                    continue;
                };
                if name.starts_with('$') || !name.to_ascii_lowercase().ends_with(".i3d") {
                    continue;
                }
                if let Ok(file) = local(root, &name) {
                    jobs.entry(file.strip_prefix(root)?.to_owned()).or_default();
                }
            }
        }
        for path in dependencies {
            let mut aux = read(&path)?;
            let before = aux.write();
            if aux.tag(aux.root()) == "sounds" {
                loops::convert(&aux, root, &mut changes, &mut log)?;
            }
            resolver.apply(&mut aux, &mut log)?;
            match aux.tag(aux.root()) {
                "crawler" => {
                    for n in aux.iter_tag("scrollerNode").collect::<Vec<_>>() {
                        if aux.get_raw(n, "shaderParameterName") == Some("scrollPosition") {
                            aux.set(n, "shaderParameterName", "scrollPos");
                        }
                    }
                }
                "light" => {
                    compat::missing_lamp(&mut aux, paths, root, old, &mut shared, &mut log)?;
                    compat::light(&mut aux, &path, &paths.data_dir, &mut log)?
                }
                "powerTakeOff" => {
                    dependencies::pto(&mut aux, root, &mut bindings, &mut jobs, &mut log)?
                }
                "wheel" => dependencies::wheel(&mut aux, &path, paths, &mut resolver, &mut shared, &mut log)?,
                "sounds" => {
                    vehicle_xml::prepare(&mut aux, &meta, paths, old, &mut extras, &mut log)?
                }
                "greenhousePlant" => dependencies::plant(&mut aux),
                "beaconLight" => {
                    dependencies::beacon(&mut aux, &paths.data_dir, &mut log)?;
                    upgrade::strobes(&mut aux, root, &mut pulses, &mut log)?
                }
                "hub" => {
                    if let Some(color) = aux.find(aux.root(), "color1") {
                        if let Some(value) =
                            aux.child_nodes(color).iter().find_map(|&id| aux.text(id))
                        {
                            hub_colors.insert(path.clone(), value.trim().to_owned());
                        }
                        aux.remove(color)?;
                    }
                }
                _ => {}
            }
            if let Some(c) = catalog {
                c.apply_rules(&mut aux, &mut log);
            }
            for file in dependencies::scenes(&aux, root, &mut bindings)? {
                jobs.entry(file).or_default();
            }
            if aux.write() != before {
                changes.insert(path.strip_prefix(root)?.to_owned(), aux.to_bytes()?);
                log.push(t!("XML adjusted – {}",
                    path.strip_prefix(root)?.display()
                ));
            }
        }
        for path in &self.purchases {
            let mut config = read(&root.join(path))?;
            resolver.apply(&mut config, &mut log)?;
            let base = config.find(config.root(), "base").unwrap_or(config.root());
            let text = config
                .find(base, "filename")
                .and_then(|n| config.child_nodes(n).first().copied());
            if let Some(text) = text.filter(|_| {
                paths.data_dir.join(PURCHASE_SCENE.1.trim_start_matches("$data/")).is_file()
            }) {
                config.set_text(text, PURCHASE_SCENE.1);
            }
            let scene = Document::parse("<i3D><Scene/></i3D>")?;
            vehicle_xml::prepare(&mut config, &scene, paths, old, &mut extras, &mut log)?;
            if let Some(c) = catalog {
                c.apply_rules(&mut config, &mut log);
            }
            changes.insert(path.clone(), config.to_bytes()?);
            log.push(t!("XML adjusted – {}", path.display()));
        }
        // Contract vehicles are grouped by FS22 mission types, FS25 names them "...Mission".
        for n in meta.iter_tag("missionVehicles").collect::<Vec<_>>() {
            let Some(file) = meta.get(n, "filename").and_then(|v| local(root, &v).ok()) else {
                continue;
            };
            let missions = read(&file)?;
            let outdated = missions.iter_tag("mission").any(|m| {
                missions.get_raw(m, "type").is_some_and(|t| !t.ends_with("Mission"))
            });
            if outdated {
                meta.remove(n)?;
                log.push(t!("Check – mission vehicles removed, the FS22 mission types do not exist in FS25").into());
                skip.insert(file);
            }
        }
        // Plants that stay FS22 models are parts of the map.
        let mut proposals = BTreeMap::new();
        let mut map_parts = BTreeSet::new();
        let mut unused = BTreeSet::new();
        for (scene, entries) in self.jobs.iter().filter(|(_, e)| e[0].kind == Kind::Map) {
            if let Some(p) = maps::propose(scene, entries, root, paths, old, ask)? {
                map_parts.extend(p.kept_scenes());
                proposals.insert(scene.clone(), p);
            }
        }
        for scene in &map_parts {
            jobs.entry(scene.clone()).or_default();
        }
        for scene in shared.scenes.keys() {
            jobs.entry(scene.clone()).or_default();
        }
        for (scene, entries) in &jobs {
            let external = self
                .external
                .get(scene)
                .or_else(|| shared.scenes.get(scene));
            let path = if let Some(relative) = external {
                log.push(t!("External FS22 scene copied locally – {}",
                    relative.display()
                ));
                local(old, relative.to_str().ok_or(t!("Invalid FS22 scene"))?)
                    .map_err(|_| t!("External scene missing in FS22: {}", relative.display()))?
            } else {
                root.join(scene)
            };
            remaining.remove(&path);
            let mut xml = Document::load(&path)?;
            if let Some(params) = pulses.get(scene) {
                upgrade::pulse(&mut xml, params)?;
            }
            let mut roles = placeable::Roles::new();
            let kind = entries.first().map_or_else(
                || {
                    if map_parts.contains(scene) {
                        Kind::Map
                    } else if building_parts.contains(scene) {
                        Kind::Building
                    } else {
                        Kind::Vehicle
                    }
                },
                |entry| entry.kind,
            );
            log.push(format!("\n{} · {}", kind.label(), scene.display()));
            let outcome = (|| -> Result<()> {
                let mut configs = Vec::new();
                for entry in entries {
                    let mut config = read(&root.join(&entry.path))?;
                    let before = config.write();
                    if kind != Kind::Map {
                        decisions::mappings(&mut config, &xml, &entry.path, paths, ask, &mut log)?;
                    }
                    if kind == Kind::Vehicle {
                        decisions::attachable(&mut config, &xml, &entry.path, paths, ask, &mut log)?;
                        decisions::apply_shop(&mut config, &shop)?;
                    }
                    if external.is_some() {
                        let base = config.find(config.root(), "base").unwrap_or(config.root());
                        let name = config.find(base, "filename").ok_or(t!("Vehicle file missing"))?;
                        let text = config.child_nodes(name)[0];
                        config.set_text(text, &scene.to_string_lossy().replace('\\', "/"));
                    }
                    match kind {
                        Kind::Building => {
                            shared.apply(&mut config);
                            placeable::markers(&mut config, paths)?;
                            placeable::simplify_fences(&mut config, &mut log)?;
                            placeable::pallet_shop(&mut config, paths, &mut log)?;
                            resolver.apply(&mut config,&mut log)?;
                            dependencies::building(&mut config,&meta,&mut l10n,old)?;
                            l10n.shop_name(&mut config, &paths.data_dir, &mut log);
                            vehicle_xml::renamed_sounds(&mut config,&paths.data_dir,old,&mut extras,&mut log);
                            let nav = external_navigation(&config, root, paths)?;
                            if let Some(n) = &nav {
                                remaining.remove(n);
                                log.push(t!("Navmesh external – {}", n.file_name().unwrap().to_string_lossy()));
                            }
                            for (id, role) in placeable::prepare(&mut config, &xml, paths, nav.is_some())? {
                                if roles.insert(id, role).is_some_and(|old| old != role) {
                                    return Err(t!("Conflict in shared trigger assignment").into());
                                }
                            }
                            if config.write().contains("BUFFALOMILK") && !before.contains("BUFFALOMILK") {
                                log.push(t!("Buffalo milk added to milk storages and triggers").into());
                            }
                        }
                        Kind::Vehicle => {
                            l10n.shop_name(&mut config, &paths.data_dir, &mut log);
                            dependencies::hub_material(&mut config, root, &hub_colors, &legacy_colors, &mut log)?;
                            shared.apply(&mut config);
                            resolver.apply(&mut config,&mut log)?;
                            vehicle_xml::configuration_params(&mut config, &meta);
                            dependencies::arms(&mut config,root,&mut changes,&mut log)?;
                            if materials {
                                vehicle::dashboards(&config,&mut xml,paths,&mut log)?;
                            }
                            vehicle_xml::prepare(&mut config, &xml, paths, old, &mut extras, &mut log)?;
                            vehicle_xml::locks(&mut config, root, paths, &mut log)?;
                            compat::links(&mut config,&mut xml,paths,&mut log)?;
                            compat::visible_links(&mut config,&mut xml,paths,&mut log)?;
                            upgrade::hoses(&mut config,&mut xml,paths,&mut log)?;
                            upgrade::plow_share(&mut config,&mut xml,paths,ask,&mut log)?;
                            upgrade::tree_arm(&mut config,&mut log)?;
                            rebuild::crane_axis(&mut config,&mut xml,paths,&mut log)?;
                            upgrade::lower_links(&config,&mut log);
                            compat::sounds(&mut config,&entry.path,&xml,paths,root,&mut changes,&mut log)?;
                            log.push(t!("Check – test vehicle functions, wheels and animations in the game.").into());
                        }
                        Kind::Map if proposals.contains_key(scene) => {}
                        Kind::Map => log.push(t!("Check – map without terrain layers, configuration stays unchanged.").into()),
                    }
                    if kind != Kind::Map {
                        if let Some(c) = catalog {
                            c.apply_rules(&mut config, &mut log);
                        }
                        cleanup::config(&mut config, &meta, &known, &renamed, &mut log);
                        scripts::rename_categories(&mut config, &categories);
                    }
                    configs.push((entry, config, before));
                }
                let count = xml
                    .iter()
                    .filter(|&n| xml.get_raw(n, "collisionMask").is_some())
                    .count();
                if let Some(p) = proposals.get(scene) {
                    let out = p.convert(&mut xml)?;
                    log.extend(out.log);
                    changes.extend(out.files);
                    skip.extend(out.skip.iter().map(|f| root.join(f)));
                    unused.extend(out.unused);
                }
                if kind == Kind::Building {
                    log.extend(collisions(&mut xml, &roles)?);
                } else if kind == Kind::Map {
                    map_scene::icons(&mut xml, &paths.data_dir, &mut log)?;
                    map_scene::water(&mut xml, &paths.data_dir, &mut log)?;
                    map_scene::foliage(&mut xml, &mut log);
                    map_scene::separators(&mut xml);
                    maps::collisions(&mut xml, &mut log)?;
                } else {
                    let mixer = !entries.is_empty() && entries.iter().all(|e|
                        matches!(e.class.as_str(), "mixerWagon" | "drivableMixerWagon"));
                    vehicle::filters(&mut xml, kind == Kind::Vehicle, mixer, &mut log)?;
                }
                log.push(t!("{count} old collision masks · {} collision roles from XML",
                    roles.len()
                ));
                let source_root = if external.is_some() {
                    old.canonicalize()?
                } else {
                    root.to_owned()
                };
                // Shared FS22 models name their textures relative to themselves.
                if let Some(folder) = external.and_then(|p| p.parent()) {
                    let folder = folder.to_string_lossy().replace('\\', "/");
                    for n in xml.iter_tag("File").collect::<Vec<_>>() {
                        let name = xml.get(n, "filename").map(|v| v.replace('\\', "/"));
                        if let Some(name) = name.filter(|v| !v.starts_with('$')).and_then(|v| below(&folder, &v)) {
                            xml.set(n, "filename", &format!("$data/{name}"));
                        }
                    }
                }
                if external.is_some()
                    && xml.iter_tag("File").any(|n| {
                        xml.get_raw(n, "filename")
                            .is_some_and(|v| !v.starts_with("$data/"))
                    })
                {
                    return Err(t!("External FS22 scene with relative files").into());
                }
                let plan = resources_with(
                    &mut xml,
                    path.parent().unwrap(),
                    &source_root,
                    &paths.data_dir,
                    old,
                    &|f| proposals.contains_key(scene) && changes.contains_key(f),
                )?;
                for (src, rel) in plan.textures {
                    extras.insert(rel, src);
                }
                skip.extend(plan.replaced_shaders);
                log.extend(plan.notes);
                let binary = xml
                    .iter_tag("Shapes")
                    .next()
                    .and_then(|n| xml.get(n, "externalShapesFile").map(|s| s.into_owned()));
                if let Some(name) = binary {
                    let binary = local(
                        &source_root,
                        path.parent()
                            .unwrap()
                            .strip_prefix(&source_root)?
                            .join(&name)
                            .to_str()
                            .ok_or(t!("Invalid shapes path"))?,
                    )?;
                    let target = if external.is_some() {
                        if Path::new(&name).components().count() != 1
                            || root.join(scene.parent().unwrap().join(&name)).exists()
                        {
                            return Err(t!("Invalid external shapes path").into());
                        }
                        scene.parent().unwrap().join(name)
                    } else {
                        binary.strip_prefix(root)?.to_owned()
                    };
                    let shared_binary = changes.contains_key(&target);
                    if materials && kind != Kind::Map {
                        compat::alpha_masks(&mut xml, root, scene, &mut changes, &mut log)?;
                        let mut slots = vehicle::Slots::default();
                        if let Some(nodes) = bindings.get(scene) {
                            slots.bind_parts(&xml, nodes)?;
                        }
                        if let Some(group) = meta.find(meta.root(), "brandColors") {
                            for c in meta.children(group) {
                                if let (Some(name), Some(value)) =
                                    (meta.get_raw(c, "name"), meta.get_raw(c, "value"))
                                {
                                    slots.brand_colors.insert(name.into(), value.into());
                                }
                            }
                        }
                        if let Some(bytes) = vehicle::materials(
                            &mut xml,
                            &binary,
                            &paths.data_dir,
                            &mut generated,
                            &mut slots,
                            configs.is_empty() && bindings.get(scene).is_none_or(BTreeMap::is_empty),
                            &mut log,
                        )? {
                            let rel = target.clone();
                            if changes.insert(rel, bytes).is_some() {
                                return Err(
                                    t!("Shared shapes file with several changes")
                                        .into(),
                                );
                            }
                            if kind == Kind::Vehicle {
                                for (_, config, _) in &mut configs {
                                    slots.colors(config, &mut xml, &mut log)?;
                                    compat::color_values(config, &legacy_colors);
                                }
                                compat::fixed_colors(
                                    configs.iter_mut().map(|(_, c, _)| c).collect(),
                                    &mut xml,
                                    &legacy_colors,
                                )?;
                                for (_, config, _) in &mut configs {
                                    upgrade::color_scales(config, &legacy_colors)?;
                                }
                            }
                        }
                    } else if materials && !shared_binary {
                        // Gates, signs and fences of a map often borrow the vehicle shader. Trouble with a single
                        // one must not cost the map.
                        let (mut scene_xml, mut lines, mut masks) = (xml.clone(), vec![], changes.clone());
                        let result = compat::alpha_masks(&mut scene_xml, root, scene, &mut masks, &mut lines).and_then(|()| {
                            vehicle::materials(&mut scene_xml, &binary, &paths.data_dir, &mut generated, &mut vehicle::Slots::default(), true, &mut lines)
                        });
                        match result {
                            Ok(bytes) => {
                                xml = scene_xml;
                                changes = masks;
                                log.extend(lines);
                                changes.extend(bytes.map(|b| (target.clone(), b)));
                            }
                            Err(e) => log.push(t!("Error – vehicle shader materials of the map stay as in FS22: {e}")),
                        }
                    } else if xml.iter_tag("Material").any(|n| {
                        xml.get_raw(n, "customShaderVariation")
                            .is_some_and(|s| s.contains("colorMask"))
                    }) {
                        log.push(t!("Check – ColorMat materials unchanged.").into());
                    }
                    if arrays::any(&xml) {
                        if shared_binary {
                            return Err(t!("Shared shapes file with several changes").into());
                        }
                        let current = changes.get(&target).cloned().map_or_else(|| fs::read(&binary), Ok)?;
                        let bytes = arrays::flatten(&mut xml, scene, &current, &source_root, path.parent().unwrap(), old, &mut changes, &mut log)?;
                        changes.insert(target.clone(), bytes);
                    }
                    if kind == Kind::Building && !shared_binary {
                        let current = changes.get(&target).cloned().map_or_else(|| fs::read(&binary), Ok)?;
                        let list = configs.iter_mut().map(|(_, c, _)| c).collect();
                        if let Some(bytes) = rebuild::pastures(list, &mut xml, paths, &current, &mut log)? {
                            changes.insert(target.clone(), bytes);
                        }
                        let current = changes.get(&target).cloned().map_or_else(|| fs::read(&binary), Ok)?;
                        let list = configs.iter().map(|(_, c, _)| c).collect::<Vec<_>>();
                        if let Some(bytes) = rebuild::walking_shapes(&list, &xml, paths, &current)? {
                            changes.insert(target.clone(), bytes);
                        }
                        for (_, config, _) in &mut configs {
                            if !config.iter_tag("section").any(|n| config.get_raw(n, "customizable").is_some()) {
                                continue;
                            }
                            if config.get_raw(config.root(), "type") == Some("chickenHusbandry") {
                                let root = config.root();
                                config.set(root, "type", "chickenHusbandryPasture");
                            }
                            pastures.extend(config.get_raw(config.root(), "type").map(str::to_owned));
                        }
                    }
                    if pulses.contains_key(scene) && !shared_binary {
                        let current = changes.get(&target).cloned().map_or_else(|| fs::read(&binary), Ok)?;
                        let name = format!("{}_lights.dds", scene.file_stem().unwrap_or_default().to_string_lossy());
                        if let Some((bytes, texture)) = rebuild::beacon_lights(&mut xml, &name, &current)? {
                            changes.insert(target.clone(), bytes);
                            changes.insert(scene.with_file_name(&name), texture);
                            log.push(t!("Strobe light {} uses the FS25 light setup", scene.display()));
                        }
                    }
                    if kind == Kind::Vehicle {
                        let rel = target.as_path();
                        if !shared_binary {
                            let list = configs.iter().map(|(_, c, _)| c).collect::<Vec<_>>();
                            if let Some(bytes) = vehicle::repair::meshes(
                                &mut xml,
                                &list,
                                paths,
                                &binary,
                                changes.get(rel).map(Vec::as_slice),
                                &mut log,
                            )? {
                                changes.insert(rel.to_owned(), bytes);
                            }
                        }
                        for (_, config, _) in &mut configs {
                            vehicle::repair::inert_lights(config, &xml, paths, &mut log)?;
                        }
                        let mut fuel_path = None;
                        for (_, config, _) in &mut configs {
                            if materials {
                                if let Some(bytes) = compat::material_refs(
                                    config,
                                    &xml,
                                    paths,
                                    &binary,
                                    changes.get(rel).map(Vec::as_slice),
                                    &mut log,
                                )? {
                                    if shared_binary {
                                        return Err(t!("Shared shapes file with several changes").into());
                                    }
                                    changes.insert(rel.to_owned(), bytes);
                                }
                            }
                            let units = vehicle_xml::missing_fuel_nodes(config);
                            if units.is_empty() {
                                continue;
                            }
                            if fuel_path.is_none() {
                                if shared_binary {
                                    return Err(
                                        t!("Shared shapes file with several changes")
                                            .into(),
                                    );
                                }
                                let (path, updated) = vehicle::fuel_node(
                                    &mut xml,
                                    paths,
                                    &binary,
                                    changes.get(rel).map(Vec::as_slice),
                                    &mut log,
                                )?;
                                if let Some(bytes) = updated {
                                    changes.insert(rel.to_owned(), bytes);
                                }
                                fuel_path = Some(path);
                            }
                            for unit in units {
                                let node = config.create_element_with(
                                    "exactFillRootNode",
                                    &[("node", fuel_path.as_deref().unwrap())],
                                );
                                config.append_child(unit, node)?;
                            }
                        }
                    }
                    if external.is_some() && !changes.contains_key(&target) {
                        changes.insert(target, fs::read(&binary)?);
                    }
                }
                for (entry, config, before) in configs {
                    milk_pasture |= config.get_raw(config.root(), "type") == Some(placeable::MILK_PASTURE);
                    if config.write() != before {
                        log.push(t!("XML adjusted – {}", entry.path.display()));
                        changes.insert(entry.path.clone(), config.to_bytes()?);
                    }
                }
                if materials && kind != Kind::Map {
                    if let Some(c) = catalog {
                        c.rules.scene(&mut xml, &mut log);
                    }
                }
                changes.insert(scene.clone(), xml.to_bytes()?);
                Ok(())
            })();
            if let Err(e) = outcome {
                // A map brings dozens of buildings. One that cannot be converted must not cost the whole map.
                if kind != Kind::Map && !proposals.is_empty() {
                    log.push(t!("Error – {} was not converted and stays as in FS22: {e}", scene.display()));
                    continue;
                }
                return Err(
                    t!("{}\nError in {} – {e}", log.join("\n"), scene.display()).into(),
                );
            }
        }
        for path in &remaining {
            log.push(t!("Additional I3D unchanged – {}",
                path.strip_prefix(root)?.display()
            ))
        }
        for rel in extras.keys() {
            if let Ok(path) = rel.strip_prefix("extraTextures") {
                log.push(t!("Error – texture $data/{} is missing in FS25, FS22 original copied → {}",
                    path.display(),
                    rel.display()
                ));
            } else {
                log.push(t!("FS22 file copied – {}", rel.display()));
            }
        }
        for (path, bytes) in resolver.copies {
            if extras.contains_key(&path) && (path.starts_with("extraTextures") || path.starts_with("extraSounds")) {
                continue;
            }
            if changes.insert(path.clone(), bytes).is_some() || extras.contains_key(&path) {
                return Err(t!("Duplicate output target – {}", path.display()).into());
            }
        }
        let decisions = ask.map(Asker::decisions).unwrap_or_default();
        if !decisions.is_empty() {
            log.push(String::new());
            log.extend(decisions);
        }
        // Goods of the crops the user did not want, unless another map of the mod still has them.
        let gone = proposals.values().map(|p| p.removed_goods()).reduce(|a, b| &a & &b).unwrap_or_default();
        cleanup::removed_goods(&gone, root, &self.desc, &skip, &mut changes, &mut log)?;
        map_scene::start_lists(&mut meta, root, &mut changes, &mut log)?;
        map_scene::barn_fences(&meta, root, paths, &mut changes, &mut log)?;
        cleanup::meadow_types(&mut meta, &known, &pastures)?;
        if milk_pasture {
            cleanup::milk_pasture(&mut meta)?;
        }
        l10n.finish(&mut meta, &mut changes, &mut log)?;
        changes.insert(
            self.desc.strip_prefix(root)?.to_owned(),
            meta.to_bytes()?,
        );
        let mut files = Vec::new();
        collect(root, &mut files)?;
        if !unused.is_empty() {
            let left = maps::unused(unused, root, &files, &changes, &skip)?;
            // Models of buildings and brushes the converter does not know: at least textures and collisions fit.
            for path in remaining.iter().filter(|p| !left.contains(*p)) {
                let rel = path.strip_prefix(root)?;
                match maps::other_scene(path, root, paths, old) {
                    Ok((bytes, plan)) => {
                        extras.extend(plan.textures.into_iter().map(|(src, rel)| (rel, src)));
                        log.extend(plan.notes);
                        changes.insert(rel.to_owned(), bytes);
                        log.push(t!("Textures and collisions of {} adjusted", rel.display()));
                    }
                    Err(e) => log.push(t!("Check – {} unchanged: {e}", rel.display())),
                }
            }
            let size = left.iter().filter_map(|f| fs::metadata(f).ok()).map(|m| m.len()).sum::<u64>() / 1_000_000;
            log.push(t!("{} replaced FS22 files left out ({size} MB), nothing uses them anymore", left.len()));
            log.retain(|l| !left.iter().filter_map(|f| f.strip_prefix(root).ok()).any(|f| *l == t!("Additional I3D unchanged – {}", f.display())));
            skip.extend(left);
        }
        if let Some(run) = ask.and_then(|a| a.unattended.as_ref()) {
            if run.finish()? {
                return Ok(log.join("\n"));
            }
        }
        // Build the mod beside the target and rename it only once complete,
        // so that a failure never leaves a half-written mod behind.
        let staging = parent.join(format!(
            ".{name}.betterGE-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        fs::create_dir(&staging)?;
        let written = (|| -> Result<()> {
            let write = |rel: &Path, result: std::io::Result<()>| {
                result.map_err(|e| format!("{} – {e}", rel.display()))
            };
            for src in files {
                let rel = src.strip_prefix(root)?;
                if changes.contains_key(rel) || skip.contains(&src) {
                    continue;
                }
                write(rel, copy(&src, &staging.join(rel)))?;
            }
            for (rel, src) in &extras {
                write(rel, copy(src, &staging.join(rel)))?;
            }
            for (rel, bytes) in &changes {
                let target = staging.join(rel);
                write(
                    rel,
                    fs::create_dir_all(target.parent().unwrap())
                        .and_then(|_| fs::File::create_new(&target)?.write_all(bytes)),
                )?;
            }
            let findings = catalog::validate::run(&staging, &paths.data_dir, catalog)?;
            log.extend(findings.lines());
            publish(&staging, dest)?;
            Ok(())
        })();
        if let Err(e) = written {
            let _ = fs::remove_dir_all(&staging);
            return Err(t!("Target folder not created – {e}").into());
        }
        log.push(t!("\n{} scenes written. In-game test pending.",
            jobs.len()
        ));
        let errors = log.iter().filter(|line| line.starts_with(t!("Error – "))).count();
        if errors > 0 {
            log[0] = header(errors);
        }
        let mut report = log.join("\n");
        let sidecar = dest.with_extension("conversion.log");
        match fs::File::create_new(&sidecar).and_then(|mut f| f.write_all(report.as_bytes())) {
            Ok(()) => report.push_str(&t!("\nReport – {}", sidecar.display())),
            Err(e) => report.push_str(&t!("\nReport could not be saved – {e}"
            )),
        }
        Ok(report)
    }
}

#[test]
fn paths_of_shared_models() {
    let folder = "placeables/lizard/productionPoints/bakeryEU";
    assert_eq!(below(folder, "../../../../maps/a.png").as_deref(), Some("maps/a.png"));
    assert_eq!(below(folder, "a.png").unwrap(), format!("{folder}/a.png"));
    assert_eq!(below("a", "../../b.png"), None);
}

/// `name` as seen from `folder`, `None` if it leaves the data folder.
fn below(folder: &str, name: &str) -> Option<String> {
    let mut parts = folder.split('/').filter(|p| !p.is_empty()).collect::<Vec<_>>();
    for part in name.split('/') {
        match part {
            "." | "" => {}
            ".." => drop(parts.pop()?),
            p => parts.push(p),
        }
    }
    let path = parts.join("/");
    super::is_plain_path(&path).then_some(path)
}

fn copy(src: &Path, target: &Path) -> std::io::Result<()> {
    fs::create_dir_all(target.parent().unwrap())?;
    std::io::copy(
        &mut fs::File::open(src)?,
        &mut fs::File::create_new(target)?,
    )?;
    Ok(())
}
