use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub(super) enum Choice {
    Keep,
    Copy,
    Substitute,
}

type DecisionKey = (String, Option<String>, Option<String>);
pub(super) fn preferences() -> Option<PathBuf> {
    crate::config::config_dir().map(|d| d.join("converter/decisions.json"))
}

pub(super) fn reset_choices() -> Result<()> {
    if let Some(path) = preferences().filter(|p| p.exists()) {
        catalog::save_json(&path, &Vec::<(DecisionKey, Choice)>::new())?;
    }
    Ok(())
}

/// One way to answer a question, in plain words and with the exact consequence below.
#[derive(Clone)]
pub(super) struct Answer {
    pub label: String,
    pub detail: String,
}

impl Answer {
    pub fn new(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self { label: label.into(), detail: detail.into() }
    }
}

pub(super) struct Question {
    pub title: String,
    pub detail: String,
    pub answers: Vec<Answer>,
    /// Preselected, and what the automatic mode takes.
    pub recommended: usize,
    /// The answer can be stored for other mods.
    pub storable: bool,
    /// Chosen answer and whether to store it.
    pub reply: std::sync::mpsc::Sender<(usize, bool)>,
}

/// Puts questions to the user, or answers them with the recommendation.
pub(super) struct Asker {
    tx: std::sync::mpsc::Sender<Question>,
    /// Can be switched on while questions are still open.
    pub auto: std::sync::Arc<std::sync::atomic::AtomicBool>,
    decided: std::sync::Mutex<Vec<String>>,
    /// Shows the translation of a map. Without it the suggestion is taken.
    pub reviews: Option<std::sync::mpsc::Sender<maps::Review>>,
    /// Conversion without a window. Answers everything itself.
    pub unattended: Option<unattended::Run>,
}

impl Asker {
    pub fn new(tx: std::sync::mpsc::Sender<Question>, auto: bool) -> Self {
        Self { tx, auto: std::sync::Arc::new(auto.into()), decided: Default::default(), reviews: None, unattended: None }
    }

    pub fn ask(
        &self,
        title: String,
        detail: String,
        answers: Vec<Answer>,
        recommended: usize,
        storable: bool,
    ) -> Result<(usize, bool)> {
        if let Some(run) = &self.unattended {
            let (i, chosen) = run.answer(&title, &detail, &answers, recommended)?;
            if chosen {
                self.decided.lock().unwrap().push(t!("Chosen – {title} → {} · {}", answers[i].label, detail.replace('\n', " · ")));
                return Ok((i, false));
            }
        }
        if self.auto.load(std::sync::atomic::Ordering::Relaxed) {
            // Replaced files have their own lines in the log.
            if !storable {
                self.decided.lock().unwrap().push(t!("Decided automatically – {title} → {} · {}",
                    answers[recommended].label,
                    detail.replace('\n', " · ")
                ));
            }
            return Ok((recommended, false));
        }
        let (reply, rx) = std::sync::mpsc::channel();
        self.tx
            .send(Question { title, detail, answers, recommended, storable, reply })
            .map_err(|_| i18n::tr(CANCELLED))?;
        Ok(rx.recv().map_err(|_| i18n::tr(CANCELLED))?)
    }

    pub fn decisions(&self) -> Vec<String> {
        std::mem::take(&mut self.decided.lock().unwrap())
    }
}

pub(super) const CANCELLED: &str = i18n::tn!("Conversion cancelled, nothing was written.");

/// What is missing, by file type.
fn missing_title(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "gls" | "ogg" | "wav" => t!("A sound is missing in FS25"),
        "dds" | "png" | "jpg" | "tga" => t!("A texture is missing in FS25"),
        "i3d" => t!("A model is missing in FS25"),
        _ => t!("A file is missing in FS25"),
    }
}

pub(super) struct Resolver<'a> {
    pub catalog: Option<&'a catalog::Catalog>,
    pub paths: &'a PathConfig,
    pub old: &'a Path,
    pub root: &'a Path,
    ask: Option<&'a Asker>,
    default: Choice,
    decided: BTreeMap<DecisionKey, Choice>,
    saved: BTreeMap<DecisionKey, Choice>,
    preferences: Option<PathBuf>,
    pub copies: BTreeMap<PathBuf, Vec<u8>>,
    templates: Option<BTreeSet<String>>,
}

impl<'a> Resolver<'a> {
    pub fn new(
        paths: &'a PathConfig,
        old: &'a Path,
        root: &'a Path,
        ask: Option<&'a Asker>,
        default: Choice,
    ) -> Self {
        Self {
            catalog: None,
            paths,
            old,
            root,
            ask,
            default,
            decided: Default::default(),
            saved: Default::default(),
            preferences: None,
            copies: Default::default(),
            templates: None,
        }
    }

    pub fn load_preferences(&mut self, file: Option<PathBuf>) {
        self.saved = file
            .as_ref()
            .and_then(|p| fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<Vec<(DecisionKey, Choice)>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .collect();
        self.preferences = file;
    }

    pub fn choose(
        &mut self,
        path: &str,
        original: Option<String>,
        alternative: Option<String>,
        reason: Option<String>,
        log: &mut Vec<String>,
    ) -> Result<Choice> {
        let key = (path.to_owned(), original.clone(), alternative.clone());
        if let Some(&answer) = self.decided.get(&key) {
            return Ok(answer);
        }
        let choice = if original.is_none() && alternative.is_none() {
            Choice::Keep
        } else if let Some(&answer) = self.saved.get(&key) {
            log.push(t!("Saved choice used for {path}"));
            answer
        } else if let Some(asker) = self.ask {
            // The original looks and sounds like in FS22, so it comes first.
            let mut answers = vec![];
            let mut choices = vec![];
            if let Some(file) = &original {
                answers.push(Answer::new(t!("Copy original from FS22"), t!("As in the FS22 mod. Copy in the mod: {file}")));
                choices.push(Choice::Copy);
            }
            if let Some(file) = &alternative {
                answers.push(Answer::new(t!("Use replacement from FS25"), file.clone()));
                choices.push(Choice::Substitute);
            }
            answers.push(Answer::new(t!("Change nothing"), t!("The file stays missing, FS25 may report an error.")));
            choices.push(Choice::Keep);
            let detail = std::iter::once(path).chain(reason.as_deref()).collect::<Vec<_>>().join("\n");
            let (i, remember) = asker.ask(missing_title(path).into(), detail, answers, 0, true)?;
            let answer = choices[i];
            if remember {
                self.saved.insert(key.clone(), answer);
                let save = || -> Result<()> {
                    catalog::save_json(
                        self.preferences
                            .as_deref()
                            .ok_or(t!("Configuration folder missing"))?,
                        &self.saved.iter().collect::<Vec<_>>(),
                    )
                };
                if let Err(e) = save() {
                    log.push(t!("Choice not saved – {e}"));
                }
            }
            answer
        } else {
            self.default
        };
        let (choice, action) = match choice {
            Choice::Copy if original.is_some() => (
                Choice::Copy,
                t!("FS22 original copied → {}", original.unwrap()),
            ),
            Choice::Substitute if alternative.is_some() => (
                Choice::Substitute,
                t!("{} is used", alternative.unwrap()),
            ),
            Choice::Substitute if original.is_some() => (
                Choice::Copy,
                t!("FS22 original copied → {}", original.unwrap()),
            ),
            _ if original.is_none() && alternative.is_none() => (
                Choice::Keep,
                t!("no replacement found, original path is kept").into(),
            ),
            _ => (Choice::Keep, t!("original path kept on request").into()),
        };
        let detail = reason.map(|r| format!(" ({r})")).unwrap_or_default();
        log.push(t!("Error – {path} is missing in FS25, {action}{detail}."));
        self.decided.insert(key, choice);
        Ok(choice)
    }

    fn templates(&mut self) -> &BTreeSet<String> {
        if let Some(index) = self.catalog.filter(|c| !c.sounds.is_empty()) {
            return &index.sounds;
        }
        self.templates.get_or_insert_with(|| {
            let mut names = BTreeSet::new();
            if let Ok(doc) = read(&self.paths.data_dir.join("sounds/soundTemplates.xml")) {
                for n in doc.iter_tag("template") {
                    if let Some(name) = doc.get_raw(n, "name") {
                        names.insert(name.to_owned());
                    }
                }
            }
            names
        })
    }

    pub fn apply(&mut self, xml: &mut Document, log: &mut Vec<String>) -> Result<()> {
        for n in xml.iter().collect::<Vec<_>>() {
            let refs = xml
                .attrs(n)
                .filter_map(|(k, v)| {
                    let v = i3dxml::unescape(v).replace('\\', "/");
                    v.strip_prefix("$data/")
                        .map(|p| (k.to_owned(), p.to_owned()))
                })
                .collect::<Vec<_>>();
            for (key, rel) in refs {
                let name = format!("$data/{rel}");
                if self.decided.iter().any(|((p, copy, _), choice)| {
                    p == &name && copy.is_some() && *choice == Choice::Keep
                }) {
                    continue;
                }
                let ext = rel.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
                if !matches!(
                    ext,
                    "xml" | "i3d" | "gls" | "ogg" | "wav" | "dds" | "png" | "jpg" | "tga"
                ) || !safe(&rel)
                {
                    continue;
                }
                let data = &self.paths.data_dir;
                let file = data.join(&rel);
                let image = matches!(ext, "dds" | "png" | "jpg" | "tga");
                if file.is_file()
                    || (image && texture(&file).is_some())
                    || (ext == "wav" && file.with_extension("ogg").is_file())
                {
                    continue;
                }
                // These slots have dedicated importers for the original asset.
                if (image && key == "textureFilename" && texture(&self.old.join(&rel)).is_some())
                    || (xml.tag(xml.root()) == "wheel"
                        && xml.tag(n) == "tire"
                        && rel.starts_with("shared/wheels/tires/"))
                {
                    continue;
                }
                let sound = matches!(ext, "gls" | "ogg" | "wav")
                    || (xml.tag(n) == "sounds" && ext == "xml");
                let mut package = BTreeMap::new();
                let mut reason = None;
                let original = if sound || image {
                    match self.package(&rel, &mut package) {
                        Ok(dest) => Some(dest),
                        Err(e) => {
                            reason = Some(e.to_string());
                            None
                        }
                    }
                } else {
                    None
                };
                let mut target = verified::asset(&rel)
                    .filter(|p| data.join(p).is_file())
                    .map(str::to_owned);
                if target.is_none() {
                    if let Some(rel) = self
                        .catalog
                        .and_then(|c| c.proposed_file(xml, n, &key, &name))
                        .filter(|p| data.join(p).is_file())
                    {
                        target = Some(rel.to_owned());
                    }
                }
                // Lamps that no longer need separate sides.
                if target.is_none() && rel.starts_with("shared/assets/lights/") && ext == "xml" {
                    let stem = rel.trim_end_matches(".xml");
                    target = ["_left", "_right"]
                        .iter()
                        .find_map(|side| stem.strip_suffix(side))
                        .map(|base| format!("{base}.xml"))
                        .filter(|p| data.join(p).is_file());
                }
                let mut template = None;
                if target.is_none() && key == "file" && sound {
                    if rel == "sounds/vehicles/hydraulic/hydraulic_loop_01.ogg"
                        && xml.tag(n) == "actionSound"
                    {
                        template = Some(
                            xml.get_raw(n, "template")
                                .unwrap_or("hydraulicOpen01")
                                .to_owned(),
                        );
                    } else if xml.get_raw(n, "template").is_none()
                        && self.templates().contains(xml.tag(n))
                    {
                        template = Some(xml.tag(n).to_owned());
                    }
                }
                if target.is_none() && template.is_none() && xml.tag(n) != "topArm" {
                    target = similar(data, &rel, self.catalog);
                    if target.is_some() {
                        reason = Some(t!("{}Similar file name, check the function",
                            reason.map(|s| format!("{s}. ")).unwrap_or_default()
                        ));
                    }
                }
                let proposal = target
                    .as_ref()
                    .map(|p| format!("$data/{p}"))
                    .or_else(|| template.as_ref().map(|t| t!("Template {t}")));
                match self.choose(&name, original.clone(), proposal, reason, log)? {
                    Choice::Keep => continue,
                    Choice::Copy => {
                        self.copies.extend(package);
                        xml.set(n, &key, &original.unwrap());
                    }
                    Choice::Substitute => {
                        if let Some(t) = template {
                            xml.remove_attr(n, &key);
                            xml.set(n, "template", &t);
                        } else {
                            xml.set(n, &key, &format!("$data/{}", target.unwrap()));
                            if matches!(
                                rel.as_str(),
                                "shared/assets/upperLinks/walterscheid01.i3d"
                                    | "shared/assets/upperLinks/walterscheid02.i3d"
                            ) {
                                if let Some(bottom) =
                                    xml.parent(n).and_then(|p| xml.find(p, "bottomArm"))
                                {
                                    if super::super::vehicle_xml::default_category(xml, bottom, "2") {
                                        log.push(
                                            t!("Check – lower links preset to category II")
                                                .into(),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn package(&mut self, rel: &str, files: &mut BTreeMap<PathBuf, Vec<u8>>) -> Result<String> {
        if !self.old.is_dir() {
            return Err(t!("FS22 data path missing").into());
        }
        let mut source = PathBuf::from(rel);
        if !self.old.join(rel).is_file() {
            match source.extension().and_then(|e| e.to_str()) {
                Some("wav") => {
                    source.set_extension("ogg");
                }
                Some("png" | "jpg" | "tga") => {
                    source.set_extension("dds");
                }
                _ => {}
            }
        }
        let rel = source.to_str().ok_or(t!("Invalid FS22 path"))?;
        if !safe(rel) {
            return Err(t!("Invalid FS22 path").into());
        }
        let src = local(self.old, rel).map_err(|_| t!("FS22 file missing – {rel}"))?;
        let sound = matches!(
            source.extension().and_then(|s| s.to_str()),
            Some("gls" | "ogg" | "wav" | "xml")
        );
        let dest = Path::new(if sound {
            "extraSounds"
        } else {
            "extraTextures"
        })
        .join(rel);
        if self.root.join(&dest).exists() {
            return Err(t!("Target file is taken – {}", dest.display()).into());
        }
        let path = dest.to_string_lossy().replace('\\', "/");
        if files.contains_key(&dest) || self.copies.contains_key(&dest) {
            return Ok(path);
        }
        let bytes = if rel.ends_with(".xml") {
            let mut doc = read(&src)?;
            if doc.tag(doc.root()) != "sounds" {
                return Err(t!("Not a sound XML").into());
            }
            for n in doc.iter().collect::<Vec<_>>() {
                for key in ["file", "filename"] {
                    let Some(raw) = doc.get(n, key).map(|p| p.replace('\\', "/")) else {
                        continue;
                    };
                    if !matches!(raw.rsplit('.').next(), Some("gls" | "ogg" | "wav")) {
                        return Err(t!("Unsupported sound dependency – {raw}").into());
                    }
                    let dep = if let Some(p) = raw.strip_prefix("$data/") {
                        p.to_owned()
                    } else {
                        if !safe(&raw) || raw.starts_with('$') {
                            return Err(t!("Unclear audio path – {raw}").into());
                        }
                        source
                            .parent()
                            .unwrap()
                            .join(raw)
                            .to_string_lossy()
                            .replace('\\', "/")
                    };
                    let local = self.package(&dep, files)?;
                    doc.set(n, key, &local);
                }
            }
            let scene = Document::parse("<i3D><Scene/></i3D>")?;
            vehicle_xml::prepare(
                &mut doc,
                &scene,
                self.paths,
                self.old,
                &mut BTreeMap::new(),
                &mut vec![],
            )?;
            for n in doc.iter() {
                if let Some(t) = doc.get_raw(n, "template") {
                    if !self.templates().contains(t) {
                        return Err(t!("FS25 sound template missing – {t}").into());
                    }
                }
            }
            doc.to_bytes()?
        } else {
            let raw = fs::read(src)?;
            if rel.ends_with(".gls") {
                loops::import(&raw)?
            } else {
                raw
            }
        };
        files.insert(dest, bytes);
        Ok(path)
    }
}

fn safe(rel: &str) -> bool {
    !rel.contains([':', '\\']) && rel.split('/').all(|c| !matches!(c, "" | "." | ".."))
}

// Limit fuzzy matches to the same asset family, extension and side.
// Never choose arbitrarily between equally close files.
fn similar(data: &Path, rel: &str, catalog: Option<&catalog::Catalog>) -> Option<String> {
    let path = Path::new(rel);
    let folder = path.parent()?;
    if folder.as_os_str().is_empty() || rel.starts_with("shared/wheels/") {
        return None;
    }
    let stem = path.file_stem()?.to_str()?.to_ascii_lowercase();
    if !(5..=100).contains(&stem.len()) || !stem.is_ascii() {
        return None;
    }
    let mut scores = Vec::new();
    let candidates: Box<dyn Iterator<Item = PathBuf> + '_> = match catalog {
        Some(index) => Box::new(index.siblings(folder).map(|p| data.join(p))),
        None => Box::new(
            fs::read_dir(data.join(folder))
                .ok()?
                .flatten()
                .map(|e| e.path()),
        ),
    };
    for file in candidates {
        if file.extension() != path.extension() || !file.is_file() {
            continue;
        }
        let Some(other) = file
            .file_stem()
            .and_then(|v| v.to_str())
            .map(str::to_ascii_lowercase)
        else {
            continue;
        };
        if !other.starts_with(&stem[..3])
            || [
                "left", "right", "front", "back", "rear", "normal", "diffuse", "mask",
            ]
            .iter()
            .any(|&part| stem.contains(part) != other.contains(part))
        {
            continue;
        }
        let mut row: Vec<_> = (0..=stem.len()).collect();
        for (i, b) in other.bytes().enumerate() {
            let mut diag = row[0];
            row[0] = i + 1;
            for (j, a) in stem.bytes().enumerate() {
                let v = (diag + usize::from(a != b))
                    .min(row[j] + 1)
                    .min(row[j + 1] + 1);
                diag = row[j + 1];
                row[j + 1] = v;
            }
        }
        let distance = row[stem.len()];
        if distance * 4 <= stem.len() {
            scores.push((
                distance,
                folder
                    .join(file.file_name()?)
                    .to_string_lossy()
                    .replace('\\', "/"),
            ));
        }
    }
    scores.sort();
    let (best, path) = scores.first()?;
    if scores.get(1).is_some_and(|(score, _)| score == best) {
        return None;
    }
    Some(path.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_decisions_require_identical_options() -> Result<()> {
        let dir = crate::references::tests::temp_dir("choice_roundtrip");
        let file = dir.join("choices.json");
        let paths = PathConfig::default();
        let (tx, rx) = std::sync::mpsc::channel::<Question>();
        let response = std::thread::spawn(move || {
            let q = rx.recv().unwrap();
            assert_eq!(q.answers[0].label, "Use replacement from FS25");
            q.reply.send((0, true)).unwrap()
        });
        let asker = Asker::new(tx, false);
        let mut r = Resolver::new(&paths, &dir, &dir, Some(&asker), Choice::Keep);
        r.load_preferences(Some(file.clone()));
        r.choose(
            "$data/example.xml",
            None,
            Some("a.xml".into()),
            None,
            &mut vec![],
        )?;
        response.join().unwrap();
        let mut restored = Resolver::new(&paths, &dir, &dir, None, Choice::Keep);
        restored.load_preferences(Some(file));
        assert_eq!(
            restored.choose(
                "$data/example.xml",
                None,
                Some("a.xml".into()),
                None,
                &mut vec![]
            )?,
            Choice::Substitute
        );
        assert_eq!(
            restored.choose(
                "$data/example.xml",
                None,
                Some("b.xml".into()),
                None,
                &mut vec![]
            )?,
            Choice::Keep
        );
        Ok(())
    }
}
