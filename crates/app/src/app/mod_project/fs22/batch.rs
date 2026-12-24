use super::*;

mod catalog;
mod compat;
mod dependencies;
mod decisions;
mod loops;
mod replacements;
mod upgrade;
mod cleanup;
mod rebuild;
use replacements::{Choice, Question, Resolver};
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Building,
    Vehicle,
    Map,
}
impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Building => "Gebäude",
            Self::Vehicle => "Fahrzeug",
            Self::Map => "Karte",
        }
    }
}

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    kind: Kind,
    class: String,
}
pub(super) struct Plan {
    desc: PathBuf,
    jobs: BTreeMap<PathBuf, Vec<Entry>>,
    wheels: BTreeSet<PathBuf>,
    external: BTreeMap<PathBuf, PathBuf>,
    /// Shop entries for several pallets at once, on an FS22 base-game scene.
    purchases: Vec<PathBuf>,
    notes: Vec<String>,
    /// Lua files, reported as errors without stopping the conversion.
    scripts: Vec<String>,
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
        local(root, rel.to_str().ok_or("Ungültiger Pfad")?)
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
        let meta = read(&desc)?;
        let mut plan = Self {
            desc: desc.clone(),
            jobs: BTreeMap::new(),
            wheels: BTreeSet::new(),
            external: BTreeMap::new(),
            purchases: vec![],
            notes: vec![],
            scripts: vec![],
            errors: vec![],
        };
        for file in super::super::files(root, "lua")? {
            let rel = file.strip_prefix(root)?.display().to_string();
            plan.scripts.push(format!(
                "Lua-Skript gefunden, wird nicht konvertiert – {rel} · FS22-Code unverändert kopiert, kann in FS25 abstürzen oder das Laden blockieren"
            ));
        }
        let mut wanted = BTreeSet::new();
        for n in meta.iter() {
            let key = match meta.tag(n) {
                "storeItem" => "xmlFilename",
                "map" => "configFilename",
                _ => continue,
            };
            let Some(name) = meta.get(n, key) else {
                plan.errors.push(format!("{} ohne {key}", meta.tag(n)));
                continue;
            };
            if name.starts_with('$') {
                plan.notes.push(format!("Externe Referenz – {name}"));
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
                        return Err(format!("Unbekannter XML-Typ {}", xml.tag(r)).into())
                    }
                    _ => return Ok(()),
                };
                if kind == Kind::Building {
                    if let Err(e) = validate_building(&xml, &meta) {
                        plan.notes.push(format!(
                            "Unverändert – {} ({}) · {e}",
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
                        // Local store XML with an FS22 base-game vehicle scene. Its node
                        // paths and materials describe the FS22 scene, even if FS25 has one
                        // with the same name. Both the scene and its binary are read from
                        // LS22, never written there.
                        if kind == Kind::Vehicle && parent == file {
                            if let Some(rel) = name.strip_prefix("$data/vehicles/") {
                                let src = Path::new("vehicles").join(rel);
                                if !super::is_plain_path(rel)
                                {
                                    return Err("Ungültiger externer Fahrzeugpfad".into());
                                }
                                let target = Path::new("extraVehicles").join(rel);
                                if root.join(&target).exists() {
                                    return Err("Ziel der externen Szene bereits belegt".into());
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
                                .push(format!("{} – externe Szene {name}", rel.display()));
                            return Ok(());
                        }
                        break reference(root, &parent, &name)?;
                    }
                    let name = source
                        .find(r, "parentFile")
                        .and_then(|n| source.get(n, "xmlFilename"))
                        .ok_or("Keine I3D in base/filename")?;
                    if name.starts_with('$') {
                        plan.notes
                            .push(format!("{} – externe Vorlage {name}", rel.display()));
                        return Ok(());
                    }
                    parent = reference(root, &parent, &name)?;
                    if !visited.insert(parent.clone()) {
                        return Err("Zyklische parentFile-Verweise".into());
                    }
                    source = read(&parent)?;
                    if kind == Kind::Building {
                        validate_building(&source, &meta)?;
                        if source.get_raw(source.root(), "type") != xml.get_raw(xml.root(), "type")
                        {
                            return Err("Abweichender Gebäudetyp in parentFile".into());
                        }
                    }
                };
                if !scene
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("i3d"))
                {
                    return Err("Keine I3D".into());
                }
                let class = xml.get_raw(r, "type").unwrap_or(kind.label()).to_owned();
                let entries = plan
                    .jobs
                    .entry(scene.strip_prefix(root)?.to_owned())
                    .or_default();
                if entries.first().is_some_and(|e| e.kind != kind) {
                    return Err("Widersprüchliche Szenentypen".into());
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
                .push("Keine konvertierbare lokale Szene gefunden.".into())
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
        format!(
            "{} XML-Einträge · {} I3D-Szenen · {} Hinweise · {} Fehler",
            count,
            self.jobs.len(),
            self.notes.len(),
            self.errors.len() + conversion_errors
        )
    }

    fn preview(&self) -> String {
        let mut lines = vec![self.overview(self.scripts.len())];
        lines.extend(self.scripts.iter().map(|s| format!("Fehler – {s}")));
        lines.join("\n")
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
            lines.push(format!("Hinweis – {n}"))
        }
        for e in &self.errors {
            lines.push(format!("Fehler – {e}"))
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
        ask: Option<&std::sync::mpsc::Sender<Question>>,
        default: Choice,
        catalog: Option<&catalog::Catalog>,
    ) -> Result<String> {
        if !self.errors.is_empty() {
            return Err(self.errors.join("\n").into());
        }
        let root = self.desc.parent().unwrap();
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
                "Bitte neuen Ordner außerhalb von Quellmod und Spielverzeichnissen wählen.".into(),
            );
        }
        let header = |errors| format!(
            "Better GE · FS22 → FS25\nQuelle {}\nZiel {}\n{}",
            root.display(),
            dest.display(),
            self.overview(errors)
        );
        let mut log = vec![header(0)];
        log.extend(self.scripts.iter().map(|s| format!("Fehler – {s}")));
        let mut meta = read(&self.desc)?;
        log.push(format!(
            "\nmodDesc.xml – descVersion {} → 100",
            meta.get_raw(meta.root(), "descVersion").unwrap_or("?")
        ));
        meta.set(meta.root(), "descVersion", "100");
        super::placeable_types(&mut meta, &mut log);
        upgrade::vehicle_types(&mut meta, &mut log);
        let known = cleanup::Known::load(&paths.data_dir);
        cleanup::inherited(&mut meta, &known, &mut log)?;
        let renamed = cleanup::texts(&mut meta, &known, &mut log);
        let mut pastures = BTreeSet::new();
        if let Some(group) = meta.find(meta.root(), "l10n") {
            let mut keys = BTreeSet::new();
            for n in meta.children(group).collect::<Vec<_>>() {
                if let Some(key) = meta.get_raw(n, "name").map(str::to_ascii_lowercase) {
                    if matches!(
                        key.as_str(),
                        "configuration_mirrors" | "configuration_tines"
                    ) || !keys.insert(key.clone())
                    {
                        log.push(format!("Doppelter Spracheintrag ausgelassen – {key}"));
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
                    log.push(format!(
                        "Prüfen – {} · FS22-Szene fehlt, XML unverändert mit FS25-Szene {}",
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
                if let Some(name) = config.get_raw(n, "filename").filter(|s| s.starts_with("$data/maps/textures/shared/props/")) {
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
                log.push(format!(
                    "XML angepasst – {}",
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
            log.push(format!("XML angepasst – {}", path.display()));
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
                log.push("Prüfen – Auftragsfahrzeuge entfernt, FS22-Auftragstypen gibt es in FS25 nicht".into());
                skip.insert(file);
            }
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
                log.push(format!(
                    "Externe LS22-Szene lokal übernommen – {}",
                    relative.display()
                ));
                local(old, relative.to_str().ok_or("Ungültige LS22-Szene")?)
                    .map_err(|_| format!("Externe Szene fehlt in LS22: {}", relative.display()))?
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
                    if building_parts.contains(scene) {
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
                        let name = config.find(base, "filename").ok_or("Fahrzeugdatei fehlt")?;
                        let text = config.child_nodes(name)[0];
                        config.set_text(text, &scene.to_string_lossy().replace('\\', "/"));
                    }
                    match kind {
                        Kind::Building => {
                            shared.apply(&mut config);
                            placeable::markers(&mut config, paths)?;
                            placeable::simplify_fences(&mut config, &mut log)?;
                            resolver.apply(&mut config,&mut log)?;
                            dependencies::building(&mut config,&meta,&mut l10n,old)?;
                            l10n.shop_name(&mut config, &paths.data_dir, &mut log);
                            vehicle_xml::renamed_sounds(&mut config,&paths.data_dir,old,&mut log);
                            let nav = external_navigation(&config, root, paths)?;
                            if let Some(n) = &nav {
                                remaining.remove(n);
                                log.push(format!("NavMesh extern – {}", n.file_name().unwrap().to_string_lossy()));
                            }
                            for (id, role) in placeable::prepare(&mut config, &xml, paths, nav.is_some())? {
                                if roles.insert(id, role).is_some_and(|old| old != role) {
                                    return Err("Konflikt bei gemeinsamer Trigger-Belegung".into());
                                }
                            }
                            if config.write().contains("BUFFALOMILK") && !before.contains("BUFFALOMILK") {
                                log.push("Büffelmilch in Milchlagern und Triggern ergänzt".into());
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
                            log.push("Prüfen – Fahrzeugfunktionen, Räder und Animationen im Spiel testen.".into());
                        }
                        Kind::Map => log.push("Prüfen – Kartenkonfiguration, Terrain und Skripte bleiben unverändert.".into()),
                    }
                    if kind != Kind::Map {
                        if let Some(c) = catalog {
                            c.apply_rules(&mut config, &mut log);
                        }
                        cleanup::config(&mut config, &meta, &known, &renamed, &mut log);
                    }
                    configs.push((entry, config, before));
                }
                let count = xml
                    .iter()
                    .filter(|&n| xml.get_raw(n, "collisionMask").is_some())
                    .count();
                if kind == Kind::Building {
                    log.extend(collisions(&mut xml, &roles)?);
                } else {
                    let mixer = !entries.is_empty() && entries.iter().all(|e|
                        matches!(e.class.as_str(), "mixerWagon" | "drivableMixerWagon"));
                    vehicle::filters(&mut xml, kind == Kind::Vehicle, mixer, &mut log)?;
                }
                log.push(format!(
                    "{count} alte Kollisionsmasken · {} Kollisionsrollen aus XML",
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
                        if let Some(name) = name.filter(|v| !v.starts_with('$') && super::is_plain_path(v)) {
                            xml.set(n, "filename", &format!("$data/{folder}/{name}"));
                        }
                    }
                }
                if external.is_some()
                    && xml.iter_tag("File").any(|n| {
                        xml.get_raw(n, "filename")
                            .is_some_and(|v| !v.starts_with("$data/"))
                    })
                {
                    return Err("Externe LS22-Szene mit relativen Dateien".into());
                }
                let plan = resources(
                    &mut xml,
                    path.parent().unwrap(),
                    &source_root,
                    &paths.data_dir,
                    old,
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
                            .ok_or("Shapes-Pfad ungültig")?,
                    )?;
                    let target = if external.is_some() {
                        if Path::new(&name).components().count() != 1
                            || root.join(scene.parent().unwrap().join(&name)).exists()
                        {
                            return Err("Ungültiger externer Shapes-Pfad".into());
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
                                    "Gemeinsam genutzte Shapes-Datei mit mehreren Änderungen"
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
                    } else if xml.iter_tag("Material").any(|n| {
                        xml.get_raw(n, "customShaderVariation")
                            .is_some_and(|s| s.contains("colorMask"))
                    }) {
                        log.push("Prüfen – ColorMat-Materialien unverändert.".into());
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
                            log.push(format!("Blitzleuchte {} nutzt den FS25-Lichtaufbau", scene.display()));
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
                                        return Err("Gemeinsam genutzte Shapes-Datei mit mehreren Änderungen".into());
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
                                        "Gemeinsam genutzte Shapes-Datei mit mehreren Änderungen"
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
                    if config.write() != before {
                        log.push(format!("XML angepasst – {}", entry.path.display()));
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
                return Err(
                    format!("{}\nFehler bei {} – {e}", log.join("\n"), scene.display()).into(),
                );
            }
        }
        for path in remaining {
            log.push(format!(
                "Zusätzliche I3D unverändert – {}",
                path.strip_prefix(root)?.display()
            ))
        }
        for rel in extras.keys() {
            if let Ok(path) = rel.strip_prefix("extraTextures") {
                log.push(format!(
                    "Fehler – Textur $data/{} fehlt in FS25, FS22-Original übernommen → {}",
                    path.display(),
                    rel.display()
                ));
            } else {
                log.push(format!("FS22-Datei übernommen – {}", rel.display()));
            }
        }
        for (path, bytes) in resolver.copies {
            if extras.contains_key(&path) && path.starts_with("extraTextures") {
                continue;
            }
            if changes.insert(path.clone(), bytes).is_some() || extras.contains_key(&path) {
                return Err(format!("Doppeltes Ausgabeziel – {}", path.display()).into());
            }
        }
        cleanup::meadow_types(&mut meta, &known, &pastures)?;
        l10n.finish(&mut meta, &mut changes, &mut log)?;
        changes.insert(
            self.desc.strip_prefix(root)?.to_owned(),
            meta.to_bytes()?,
        );
        let mut files = Vec::new();
        collect(root, &mut files)?;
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
            return Err(format!("Zielordner nicht angelegt – {e}").into());
        }
        log.push(format!(
            "\n{} Szenen geschrieben. Ingame-Test offen.",
            jobs.len()
        ));
        let errors = log.iter().filter(|line| line.starts_with("Fehler – ")).count();
        if errors > 0 {
            log[0] = header(errors);
        }
        let mut report = log.join("\n");
        let sidecar = dest.with_extension("conversion.log");
        match fs::File::create_new(&sidecar).and_then(|mut f| f.write_all(report.as_bytes())) {
            Ok(()) => report.push_str(&format!("\nProtokoll – {}", sidecar.display())),
            Err(e) => report.push_str(&format!(
                "\nProtokoll konnte nicht gespeichert werden – {e}"
            )),
        }
        Ok(report)
    }
}

fn copy(src: &Path, target: &Path) -> std::io::Result<()> {
    fs::create_dir_all(target.parent().unwrap())?;
    std::io::copy(
        &mut fs::File::open(src)?,
        &mut fs::File::create_new(target)?,
    )?;
    Ok(())
}

pub(crate) struct Dialog {
    catalog: catalog::Panel,
    old_data: Option<PathBuf>,
    source: PathBuf,
    plan: std::sync::Arc<Plan>,
    materials: bool,
    log: Option<String>,
    dest: Option<PathBuf>,
    selected: PathBuf,
    questions: Option<std::sync::mpsc::Receiver<Question>>,
    question: Option<Question>,
    remember: bool,
    preference_status: String,
    worker: Option<std::thread::JoinHandle<std::result::Result<String, String>>>,
}

impl Dialog {
    pub(crate) fn new(input: &Path, desc: &Path) -> Result<Self> {
        let source = if input == desc {
            desc.parent().unwrap()
        } else {
            input
        };
        let plan = Plan::scan(desc)?;
        let selected = plan.first().unwrap_or_default();
        Ok(Self {
            catalog: Default::default(),
            old_data: None,
            source: source.into(),
            plan: plan.into(),
            materials: true,
            log: None,
            dest: None,
            selected,
            questions: None,
            question: None,
            remember: false,
            preference_status: String::new(),
            worker: None,
        })
    }

    pub(crate) fn show(
        &mut self,
        ctx: &egui::Context,
        paths: &PathConfig,
        fs22_dir: &Path,
    ) -> (bool, Option<PathBuf>) {
        let mut close = false;
        let mut open = None;
        if self.worker.as_ref().is_some_and(|w| w.is_finished()) {
            let result = self
                .worker
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err("Konvertierung abgebrochen.".into()));
            self.log = Some(match result {
                Ok(report) => report,
                Err(e) => {
                    self.dest = None;
                    format!("Fehler – {e}")
                }
            });
        }
        if self.question.is_none() {
            self.question = self.questions.as_ref().and_then(|rx| rx.try_recv().ok());
        }
        let busy = self.worker.is_some();
        let done = self.dest.is_some() && !busy;
        let modal = egui::Modal::new(egui::Id::new("fs22-pack")).show(ctx, |ui| {
            let old = self
                .old_data
                .get_or_insert_with(|| {
                    if fs22_dir.as_os_str().is_empty() {
                        crate::config::detect_fs22(
                            paths.data_dir.parent().unwrap_or(&paths.data_dir),
                        )
                    } else {
                        fs22_dir.to_owned()
                    }
                    .join("data")
                })
                .clone();
            self.body(ui, paths, &old, busy, done, &mut close, &mut open)
        });
        (
            close || (!busy && self.worker.is_none() && modal.should_close()),
            open,
        )
    }

    fn body(
        &mut self,
        ui: &mut egui::Ui,
        paths: &PathConfig,
        old: &Path,
        busy: bool,
        done: bool,
        close: &mut bool,
        open: &mut Option<PathBuf>,
    ) {
        ui.set_width(690.0f32.min(ui.ctx().content_rect().width() * 0.9));
        if let Some(Question::Select { title, detail, options, answer }) = &self.question {
            ui.heading(title);
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                ui.label(detail);
            });
            let mut selected = None;
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                for (i, label) in options.iter().enumerate() {
                    if ui.button(label).clicked() {
                        selected = Some(i);
                    }
                }
            });
            ui.label("Die Auswahl gilt nur für diese Konvertierung.");
            ui.separator();
            if selected.is_some() || ui.button("Offenlassen").clicked() {
                let _ = answer.send(selected);
                self.question = None;
                ui.ctx().request_repaint();
            }
            return;
        }
        if let Some(Question::File(q)) = &self.question {
            ui.heading("Datei fehlt in FS25");
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                ui.strong("Originalpfad");
                ui.monospace(&q.path);
                if let Some(reason) = &q.reason {
                    ui.label(reason);
                }
            });
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                if let Some(original) = &q.original {
                    ui.strong("FS22-Original in den Mod kopieren");
                    ui.monospace(original);
                }
                if let Some(alt) = &q.alternative {
                    ui.strong("FS25-Ersatz");
                    ui.monospace(alt);
                }
            });
            ui.label("Die Entscheidung gilt für alle gleichen Verweise in diesem Mod. Beim Beibehalten kann FS25 einen Ladefehler melden.");
            ui.separator();
            ui.checkbox(
                &mut self.remember,
                "Auch in künftigen Mods bei denselben Auswahlmöglichkeiten verwenden",
            );
            let mut answer = None;
            ui.horizontal(|ui| {
                if ui.button("Originalpfad behalten").clicked() {
                    answer = Some(Choice::Keep);
                }
                if q.alternative.is_some()
                    && ui
                        .add(egui::Button::new("FS25-Ersatz verwenden").fill(
                            if q.original.is_none() {
                                ui.visuals().selection.bg_fill
                            } else {
                                ui.visuals().widgets.inactive.bg_fill
                            },
                        ))
                        .clicked()
                {
                    answer = Some(Choice::Substitute);
                }
                if q.original.is_some()
                    && ui
                        .add(
                            egui::Button::new("FS22-Original kopieren")
                                .fill(ui.visuals().selection.bg_fill),
                        )
                        .clicked()
                {
                    answer = Some(Choice::Copy);
                }
            });
            if let Some(value) = answer {
                let _ = q.answer.send((value, self.remember));
                self.remember = false;
                self.question = None;
                ui.ctx().request_repaint();
            }
            return;
        }
        ui.heading(if self.log.is_some() {
            "Konvertierungsprotokoll"
        } else {
            "FS22 → FS25 · Mod konvertieren"
        });
        ui.label(self.source.display().to_string());
        ui.separator();
        if self.log.is_none() {
            ui.label(self.plan.summary(self.plan.scripts.len()));
            if !busy {
                self.catalog.ui(ui, &paths.data_dir, old);
                ui.horizontal(|ui| {
                    if ui
                        .small_button("Gespeicherte Dateiauswahl zurücksetzen")
                        .clicked()
                    {
                        self.preference_status = match replacements::reset_choices() {
                            Ok(()) => "Auswahl zurückgesetzt".into(),
                            Err(e) => e.to_string(),
                        };
                    }
                    ui.small(&self.preference_status);
                });
            }
        }
        egui::ScrollArea::vertical()
            .max_height(ui.ctx().content_rect().height() * 0.48)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if let Some(log) = &self.log {
                    // Errors stand out from the rest of the long log.
                    let mut job = egui::text::LayoutJob::default();
                    let font = egui::TextStyle::Monospace.resolve(ui.style());
                    for line in log.split_inclusive('\n') {
                        let color = if line.starts_with("Fehler – ") {
                            ui.visuals().error_fg_color
                        } else {
                            ui.visuals().text_color()
                        };
                        job.append(line, 0.0, egui::TextFormat::simple(font.clone(), color));
                    }
                    ui.label(job);
                } else {
                    for error in self.plan.errors.iter().chain(&self.plan.scripts) {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    for note in &self.plan.notes {
                        ui.colored_label(ui.visuals().warn_fg_color, note);
                    }
                    for (scene, entries) in &self.plan.jobs {
                        ui.separator();
                        ui.strong(format!("{} · {}", entries[0].kind.label(), scene.display()));
                        for item in entries {
                            ui.label(format!("{}   ({})", item.path.display(), item.class));
                        }
                    }
                }
            });
        ui.separator();
        if busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Konvertierung läuft …");
            });
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(150));
            return;
        }
        if self.log.is_none() {
            ui.checkbox(
                &mut self.materials,
                "Vehicle-Shader und ColorMat-Bereiche umwandeln (experimentell)",
            );
            ui.label("Alle Szenen werden in eine neue Kopie übernommen. Karten und Fahrzeuge benötigen weitere Prüfung. Terrain bleibt unverändert. Lua-Skripte werden nicht konvertiert.");
        }
        if done {
            egui::ComboBox::from_label("Danach öffnen")
                .selected_text(self.selected.display().to_string())
                .show_ui(ui, |ui| {
                    for path in self.plan.jobs.keys() {
                        ui.selectable_value(
                            &mut self.selected,
                            path.clone(),
                            path.display().to_string(),
                        );
                    }
                });
        }
        ui.horizontal_wrapped(|ui|{
                if done {
                    if ui.button("Szene öffnen").clicked(){*open=Some(self.dest.as_ref().unwrap().join(&self.selected));*close=true;}
                }else if self.log.is_some(){
                    if ui.button("Zurück").clicked(){self.log=None;}
                }else if ui.add_enabled(!self.catalog.busy() && self.plan.errors.is_empty(),egui::Button::new("Alle konvertieren …")).clicked(){
                    let name=suggested_name(&self.source.file_stem().unwrap_or_default().to_string_lossy());
                    let dialog=crate::file_dialog::FileDialog::new().set_title("FS25 – neuen Mod-Ordner wählen").set_file_name(name);
                    if let Some(dest)=crate::file_dialog::with_dir(dialog,self.source.parent().unwrap()).save_file(){
                        self.dest=Some(dest.clone());
                        let plan=self.plan.clone();
                        let paths=paths.clone();
                        let materials=self.materials;
                        let catalog=self.catalog.index();
                        ui.ctx().request_repaint();
                        let old=old.to_owned();
                        let (tx,rx)=std::sync::mpsc::channel();
                        self.questions=Some(rx);
                        self.worker=Some(std::thread::spawn(move||{
                            plan.convert_to(&dest,&paths,&old,materials,Some(&tx),Choice::Keep,catalog.as_deref()).map_err(|e|e.to_string())
                        }));
                    }
                }
                if ui.button("Kopieren").clicked(){ui.ctx().copy_text(self.log.clone().unwrap_or_else(||self.plan.preview()));}
                if ui.button("Protokoll speichern …").clicked(){
                    if let Some(p)=crate::file_dialog::FileDialog::new().set_file_name("Konvertierung.log").save_file(){
                        let report=self.log.clone().unwrap_or_else(||self.plan.preview());
                        let protected=paths.is_protected(&p)||PathConfig::with_data_dir(old).is_protected(&p);
                        if protected || fs::File::create_new(&p).and_then(|mut f|f.write_all(report.as_bytes())).is_err(){
                            self.log=Some(format!("{report}\nBitte einen neuen Dateinamen außerhalb der Spielordner wählen."));
                        }
                    }
                }
                if ui.button(if done{"Schließen"}else{"Abbrechen"}).clicked(){*close=true;}
            });
    }
}
