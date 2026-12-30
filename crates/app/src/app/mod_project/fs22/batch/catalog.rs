//! Only owned by the conversion dialog. No editor-global index or file watcher.
use super::*;
mod compare;
mod models;
mod rules;
pub(super) mod validate;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

const FORMAT: u32 = 4;
#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Stamp {
    format: u32,
    root: PathBuf,
    version: String,
    files: Vec<(u64, u128)>,
}
fn stamp(data: &Path) -> Result<Stamp> {
    let root = data.canonicalize()?;
    let version = fs::read_to_string(root.join("../VERSION"))
        .unwrap_or_default()
        .trim()
        .to_owned();
    let files = [
        ".",
        "../VERSION",
        "../FarmingSimulator2025.exe",
        "shared/brandMaterialTemplates.xml",
        "shared/detailLibrary/materialTemplates.xml",
        "sounds/soundTemplates.xml",
        "shaders",
        "vehicles",
        "placeables",
        "shared",
        "sounds",
    ]
    .iter()
    .map(|p| {
        fs::metadata(root.join(p))
            .map(|m| {
                (
                    m.len(),
                    m.modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0, |t| t.as_nanos()),
                )
            })
            .unwrap_or_default()
    })
    .collect();
    Ok(Stamp {
        format: FORMAT,
        root,
        version,
        files,
    })
}

#[derive(Default, Serialize, Deserialize, Clone)]
pub(super) struct Catalog {
    #[serde(skip)]
    pub rules: rules::Database,
    files: BTreeSet<String>,
    // English names, translated only for display.
    groups: BTreeMap<String, BTreeSet<String>>,
    pub sounds: BTreeSet<String>,
    pub brands: BTreeSet<String>,
    models: BTreeSet<String>,
    failures: Vec<String>,
}

#[derive(Default)]
pub(super) struct Progress {
    cancel: AtomicBool,
    count: AtomicUsize,
}
impl Progress {
    fn step(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(t!("Cancelled").into());
        }
        self.count.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

pub(super) fn value(doc: &Document, n: i3dxml::NodeId) -> Option<String> {
    doc.element_text(n)
}

impl Catalog {
    fn add(&mut self, group: &str, name: &str) {
        self.groups
            .entry(group.into())
            .or_default()
            .insert(name.into());
    }
    fn xml(&mut self, path: &str, doc: &Document) {
        let root = doc.tag(doc.root());
        let kind = doc.get_raw(doc.root(), "type").unwrap_or("");
        let group = match root {
            "vehicle" => Some(i18n::tn!("Vehicles")),
            "placeable" => Some(i18n::tn!("Building")),
            "wheel" => Some(i18n::tn!("Wheels")),
            "light" | "beaconLight" => Some(i18n::tn!("Lights##fs22")),
            "topArm" => Some(i18n::tn!("Top links")),
            "powerTakeOff" => Some(i18n::tn!("PTO shafts")),
            "CustomShader" => Some(i18n::tn!("Shaders")),
            "sounds" => Some(i18n::tn!("Sound sets")),
            _ => None,
        };
        if let Some(group) = group {
            self.add(group, &format!("{kind}  {path}"));
        }
        if matches!(root, "vehicle" | "placeable") {
            self.models.insert(path.into());
            if !kind.is_empty() {
                self.add(
                    if root == "vehicle" {
                        i18n::tn!("Vehicle types")
                    } else {
                        i18n::tn!("Building types")
                    },
                    kind,
                );
            }
            if let Some(store) = doc.find(doc.root(), "storeData") {
                for n in doc.children(store) {
                    if doc.tag(n) == "category" {
                        if let Some(v) = value(doc, n) {
                            self.add(i18n::tn!("Shop categories"), &v);
                        }
                    }
                }
            }
        }
        // Keep the observed context, not a global list of attribute names.
        for n in doc.iter() {
            let tag = doc.tag(n);
            if let Some(name) = doc.get_raw(n, "name") {
                match (root, tag) {
                    ("soundTemplates", "template") => {
                        self.sounds.insert(name.into());
                        self.add(i18n::tn!("Sound templates"), name);
                    }
                    ("templates", "template") if path.ends_with("aterialTemplates.xml") => {
                        self.add(i18n::tn!("Material templates"), &format!("{name}  {path}"));
                        if path == "shared/brandMaterialTemplates.xml" {
                            self.brands.insert(name.into());
                        }
                    }
                    ("CustomShader", "Variation") => {
                        self.add(i18n::tn!("Shader variations"), &format!("{name}  {path}"))
                    }
                    ("CustomShader", "Parameter") => {
                        self.add(i18n::tn!("Shader parameters"), &format!("{name}  {path}"));
                        if let Some(size) = doc
                            .get_raw(n, "arraySize")
                            .and_then(|v| v.parse::<usize>().ok())
                            .filter(|&v| v <= 4096)
                        {
                            for i in 0..size {
                                self.add(i18n::tn!("Shader parameters"), &format!("{name}{i}  {path}"));
                            }
                        }
                    }
                    _ => {}
                }
            }
            if matches!(
                root,
                "vehicle"
                    | "placeable"
                    | "wheel"
                    | "light"
                    | "sounds"
                    | "topArm"
                    | "powerTakeOff"
                    | "beaconLight"
                    | "crawler"
            ) {
                let parent = doc.parent(n).map(|p| doc.tag(p)).unwrap_or("");
                let key = if parent.is_empty() {
                    root.into()
                } else if parent == root {
                    format!("{root}.{tag}")
                } else {
                    format!("{root}…{parent}.{tag}")
                };
                self.add(i18n::tn!("XML elements"), &key);
                for (attr, _) in doc.attrs(n) {
                    self.add(i18n::tn!("XML attributes"), &format!("{key}#{attr}"));
                }
            }
        }
    }

    fn materials(&mut self, path: &str, file: &Path) -> Result<()> {
        // Only read the XML header, never geometry, shapes or texture data.
        let mut reader = BufReader::new(fs::File::open(file)?);
        let mut bytes = Vec::new();
        loop {
            let from = bytes.len();
            if reader.read_until(b'>', &mut bytes)? == 0 {
                return Ok(());
            }
            let part = &bytes[from..];
            if part.ends_with(b"</Materials>") {
                break;
            }
            if part.ends_with(b"<Scene>") || part.ends_with(b"<Shapes>") {
                return Ok(());
            }
            if bytes.len() > 16 * 1024 * 1024 {
                return Err(t!("I3D header too large").into());
            }
        }
        bytes.extend_from_slice(b"</i3D>");
        let doc = Document::from_bytes(&bytes)?;
        for n in doc.iter_tag("Material") {
            if let Some(name) = doc.get_raw(n, "name") {
                self.add(i18n::tn!("I3D materials"), &format!("{name}  {path}"));
            }
        }
        Ok(())
    }

    fn scan(&mut self, root: &Path, folder: &Path, progress: &Progress) -> Result<()> {
        for entry in fs::read_dir(folder)? {
            progress.step()?;
            let entry = entry?;
            let ty = entry.file_type()?;
            let file = entry.path();
            if ty.is_dir() {
                self.scan(root, &file, progress)?;
                continue;
            }
            if !ty.is_file() {
                continue;
            }
            let path = file
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            self.files.insert(path.clone());
            let lower = path.to_ascii_lowercase();
            for (prefix, group) in [
                ("shared/wheels/tires/", i18n::tn!("Tires")),
                ("shared/wheels/rims/", i18n::tn!("Rims")),
                ("shared/wheels/hubs/", i18n::tn!("Hubs")),
                ("shared/assets/upperlinks/", i18n::tn!("Top link files")),
                ("shared/assets/lights/", i18n::tn!("Light files")),
                ("shared/assets/powertakeoffs/", i18n::tn!("PTO shaft files")),
            ] {
                if lower.starts_with(prefix) {
                    self.add(group, &path);
                }
            }
            let result = match lower.rsplit('.').next().unwrap_or("") {
                "xml" => read(&file).map(|doc| self.xml(&path, &doc)),
                "i3d" => self.materials(&path, &file),
                "gls" | "ogg" | "wav" => {
                    self.add(i18n::tn!("Audio files"), &path);
                    Ok(())
                }
                _ => Ok(()),
            };
            if let Err(e) = result {
                self.failures.push(format!("{path} – {e}"));
            }
        }
        Ok(())
    }

    pub fn siblings<'a>(&'a self, folder: &'a Path) -> impl Iterator<Item = PathBuf> + 'a {
        let prefix = format!("{}/", folder.to_string_lossy().replace('\\', "/"));
        self.files
            .range(prefix.clone()..)
            .take_while(move |s| s.starts_with(&prefix))
            .filter(move |s| Path::new(s).parent() == Some(folder))
            .map(PathBuf::from)
    }
}

pub(super) fn save_json(path: &Path, value: &impl Serialize) -> Result<()> {
    fs::create_dir_all(path.parent().ok_or(t!("Cache path missing"))?)?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| -> Result<()> {
        file.write_all(&serde_json::to_vec(value)?)?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
fn load(
    data: &Path,
    cache: Option<&Path>,
    force: bool,
    progress: &Progress,
) -> Result<(Catalog, String)> {
    let id = stamp(data)?;
    let title = format!("FS25 {}", id.version);
    if !force {
        if let Some(bytes) = cache.and_then(|p| fs::read(p).ok()) {
            if let Ok((saved, index)) = serde_json::from_slice::<(Stamp, Catalog)>(&bytes) {
                if saved == id {
                    return Ok((index, t!("{title} · from cache")));
                }
            }
        }
    }
    let mut index = Catalog::default();
    index.scan(data, data, progress)?;
    progress.step()?;
    let mut status = t!("{title} · newly scanned");
    if let Some(path) = cache {
        if let Err(e) = save_json(path, &(&id, &index)) {
            status.push_str(&t!(" · cache not saved – {e}"));
        }
    }
    Ok((index, status))
}

/// Catalog from the user cache with the saved comparison rules. `force` scans anew and drops the rules.
pub(super) fn open(data: &Path, old: &Path, force: bool, progress: &Progress) -> Result<(Catalog, String)> {
    let cache = dirs::cache_dir().map(|d| d.join("bettereditor/converter/fs25.json"));
    let (mut index, status) = load(data, cache.as_deref(), force, progress)?;
    if !force {
        index.rules = rules::restore(data, old);
    } else if let Some(file) = rules::cache_path() {
        let _ = fs::remove_file(file);
    }
    Ok((index, status))
}

#[derive(Default)]
pub(super) struct Panel {
    index: Option<Arc<Catalog>>,
    status: String,
    work: Option<std::thread::JoinHandle<std::result::Result<(Arc<Catalog>, String), String>>>,
    progress: Arc<Progress>,
    comparing: Option<std::thread::JoinHandle<std::result::Result<compare::Report, String>>>,
    comparison: Option<std::result::Result<compare::Report, String>>,
    group: String,
    search: String,
    results: Vec<String>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }
}

impl Panel {
    pub fn index(&self) -> Option<Arc<Catalog>> {
        self.index.clone()
    }
    pub fn busy(&self) -> bool {
        self.work.is_some() || self.comparing.is_some()
    }
    fn start(&mut self, data: PathBuf, old: PathBuf, force: bool) {
        self.comparison = None;
        self.progress = Arc::new(Progress::default());
        let progress = self.progress.clone();
        self.work = Some(std::thread::spawn(move || {
            open(&data, &old, force, &progress).map(|(i, s)| (Arc::new(i), s)).map_err(|e| e.to_string())
        }));
    }

    /// What the panel is reading right now.
    pub fn progress(&self) -> Option<String> {
        self.busy().then(|| {
            t!("{} … {} entries checked",
                if self.comparing.is_some() { t!("Comparing FS22 and FS25") } else { t!("Loading FS25 catalog") },
                self.progress.count.load(Ordering::Relaxed)
            )
        })
    }

    /// Loads the catalog on the first call and collects finished work.
    pub fn poll(&mut self, data: &Path, old: &Path) {
        if self.work.is_none() && self.status.is_empty() {
            self.start(data.to_owned(), old.to_owned(), false);
        }
        if self
            .work
            .as_ref()
            .is_some_and(|handle| handle.is_finished())
        {
            match self
                .work
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(t!("Catalog build cancelled").into()))
            {
                Ok((index, status)) => {
                    self.index = Some(index);
                    self.status = status;
                    self.results.clear();
                    self.group.clear();
                }
                Err(e) => {
                    self.status = t!("Catalog not available – {e}");
                    self.index = None;
                }
            }
        }
        if self.comparing.as_ref().is_some_and(|w| w.is_finished()) {
            self.comparison = Some(
                self.comparing
                    .take()
                    .unwrap()
                    .join()
                    .unwrap_or_else(|_| Err(t!("Comparison cancelled").into())),
            );
            if let (Some(Ok(report)), Some(index)) = (&self.comparison, &mut self.index) {
                Arc::make_mut(index).rules = report.rules.clone();
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, data: &Path, old: &Path) {
        if let Some(text) = self.progress() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(text);
            });
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(&self.status);
            if let Some(index) = &self.index {
                ui.label(t!("· {} files · {} models",
                    index.files.len(),
                    index.models.len()
                ));
                if !index.failures.is_empty() {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        t!("{} read errors", index.failures.len()),
                    );
                }
            }
            if ui
                .button(t!("Scan again"))
                .on_hover_text(t!("Update the catalog and reset derived rules."))
                .clicked()
            {
                self.start(data.to_owned(), old.to_owned(), true);
            }
        });
        let Some(index) = &self.index else {
            return;
        };
        if !index.rules.entries.is_empty() {
            ui.label(index.rule_summary());
        }
        if !self.busy() && ui.button(t!("Compare with FS22")).on_hover_text(t!("Compares models, I3D scenes and sound sets, even if model paths have changed. Verified rules are saved for future conversions.")).clicked(){
            self.progress=Arc::new(Progress::default());
            let progress=self.progress.clone();
            let index=index.clone();
            let (old,data)=(old.to_owned(),data.to_owned());
            self.comparing=Some(std::thread::spawn(move||compare::run(&index,&old,&data,&progress).map(|mut report|{
                if !progress.cancel.load(Ordering::Relaxed) {
                    if let Err(e)=rules::persist(&data,&old,&report.rules){report.skipped.push(t!("Rule storage – {e}"));}
                }
                report
            }).map_err(|e|e.to_string())));
            ui.ctx().request_repaint();
        }
        if let Some(result) = &self.comparison {
            match result {
                Err(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                Ok(report) => {
                    ui.collapsing(report.summary(), |ui|{
                        ui.label(t!("Same change / comparable pairs. With five or more unanimous examples, verified sound and material templates and shop categories are used automatically."));
                        if ui.button(t!("Copy comparison")).clicked(){ui.ctx().copy_text(report.text());}
                        egui::ScrollArea::vertical().id_salt("comparison-results").max_height(140.0).show(ui,|ui|{
                            for line in report.rows.iter().chain(&report.skipped){ui.monospace(line);}
                        });
                    });
                }
            }
        }
        ui.collapsing(t!("Search catalog"), |ui| {
            let previous = self.group.clone();
            if self.group.is_empty() {
                self.group = "Files".into();
            }
            let mut changed = false;
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("catalog-group")
                    .selected_text(i18n::tr(&self.group))
                    .show_ui(ui, |ui| {
                        for key in [i18n::tn!("Files"), i18n::tn!("Read errors")]
                            .into_iter()
                            .chain(index.groups.keys().map(String::as_str))
                        {
                            ui.selectable_value(&mut self.group, key.to_owned(), i18n::tr(key));
                        }
                    });
                changed = ui
                    .add(egui::TextEdit::singleline(&mut self.search).hint_text(t!("Name or path")))
                    .changed();
            });
            let values = index.groups.get(&self.group).unwrap_or(&index.files);
            let errors = self.group == "Read errors";
            if changed || previous != self.group {
                let query = self.search.to_lowercase();
                let all: Box<dyn Iterator<Item = &String> + '_> = if errors {
                    Box::new(index.failures.iter())
                } else {
                    Box::new(values.iter())
                };
                self.results = all
                    .filter(|s| query.is_empty() || s.to_lowercase().contains(&query))
                    .take(200)
                    .cloned()
                    .collect();
            }
            ui.small(t!("{} entries · at most 200 matches",
                if errors {
                    index.failures.len()
                } else {
                    values.len()
                }
            ));
            egui::ScrollArea::vertical()
                .id_salt("catalog-results")
                .max_height(130.0)
                .show(ui, |ui| {
                    for value in &self.results {
                        ui.monospace(value);
                    }
                });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::references::tests::temp_dir;

    #[test]
    fn catalog_lifecycle() -> Result<()> {
        let dir = temp_dir("fs25_catalog");
        let data = dir.join("data");
        let cache = dir.join("cache/catalog.json");
        fs::create_dir_all(data.join("vehicles"))?;
        fs::create_dir_all(data.join("shaders"))?;
        fs::write(dir.join("VERSION"), "1")?;
        fs::write(
            data.join("vehicles/test.xml"),
            r#"<vehicle type="tractor"><storeData><category>tractors</category></storeData ><wheels><wheel filename="a"/></wheels></vehicle>"#,
        )?;
        fs::write(
            data.join("vehicles/test.i3d"),
            r#"<i3D><Materials><Material name="paint"/></Materials><Shapes>..."#,
        )?;
        fs::write(
            data.join("shaders/test.xml"),
            r#"<CustomShader><Variation name="v1"/><Parameter name="color"/></CustomShader>"#,
        )?;
        let panel = Panel::default();
        assert!(!panel.busy() && panel.index().is_none() && !cache.exists());
        let progress = Progress::default();
        let (first, _) = load(&data, Some(&cache), false, &progress)?;
        assert!(first.groups["Shop categories"].contains("tractors"));
        assert!(first.groups["Shader variations"].contains("v1  shaders/test.xml"));
        assert!(first.groups["I3D materials"].contains("paint  vehicles/test.i3d"));
        assert_eq!(first.siblings(Path::new("vehicles")).count(), 2);
        let hit = Progress::default();
        let (_, status) = load(&data, Some(&cache), false, &hit)?;
        assert!(status.contains("from cache"), "{status}");
        assert_eq!(hit.count.load(Ordering::Relaxed), 0);
        fs::write(dir.join("VERSION"), "2")?;
        assert!(load(&data, Some(&cache), false, &progress)?
            .1
            .contains("newly scanned"));
        fs::write(&cache, b"{broken")?;
        assert!(load(&data, Some(&cache), false, &progress)?
            .1
            .contains("newly scanned"));
        assert!(load(&data, Some(&cache), true, &progress)?
            .1
            .contains("newly scanned"));
        progress.cancel.store(true, Ordering::Relaxed);
        assert!(load(&data, None, true, &progress).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "Lokale FS25-Installation"]
    fn installed_catalog() -> Result<()> {
        let data = PathConfig::default().data_dir;
        let cache = temp_dir("installed_catalog").join("fs25.json");
        let start = std::time::Instant::now();
        let (index, status) = load(&data, Some(&cache), false, &Progress::default())?;
        println!(
            "{status}, {:?}, {} Dateien, {} Lesefehler, {:?}",
            start.elapsed(),
            index.files.len(),
            index.failures.len(),
            index.failures.iter().take(4).collect::<Vec<_>>()
        );
        for (k, v) in &index.groups {
            println!("{k}: {}", v.len());
        }
        assert!(
            index.sounds.contains("honkJohnDeere6250R")
                && index.brands.contains("JOHNDEERE_GREEN1")
        );
        assert!(index
            .models
            .contains("vehicles/johnDeere/series7R/series7R.xml"));
        let start = std::time::Instant::now();
        let (_, status) = load(&data, Some(&cache), false, &Progress::default())?;
        println!(
            "{status}, {:?}, {} Bytes",
            start.elapsed(),
            fs::metadata(cache)?.len()
        );
        assert!(status.contains("from cache"));
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn analyzed(data: &Path, old: &Path) -> Result<Catalog> {
    let p = Progress::default();
    let (mut index, _) = load(data, None, false, &p)?;
    let report = compare::run(&index, old, data, &p)?;
    index.rules = report.rules;
    println!("{}", index.rule_summary());
    Ok(index)
}
