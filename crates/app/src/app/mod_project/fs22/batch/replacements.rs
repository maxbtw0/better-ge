use super::*;

fn known(old: &str) -> Option<&'static str> {
    Some(match old {
        "vehicles/johnDeere/series7810/sounds/series7810.xml" => {
            "vehicles/johnDeere/series7R/sounds/series7R.xml"
        }
        "vehicles/claas/lexion8000/sounds/lexion8000.xml" => {
            "vehicles/claas/lexion8900/sounds/lexion8000.xml"
        }
        "shared/assets/lights/lizard/rearLight54_left1.xml" => {
            "shared/assets/lights/lizard/rearLight54_left01.xml"
        }
        "shared/assets/lights/lizard/rearLight54_right1.xml" => {
            "shared/assets/lights/lizard/rearLight54_right01.xml"
        }
        "shared/assets/lights/lizard/workingLight12_reverse.xml" => {
            "shared/assets/lights/lizard/workingLight12.xml"
        }
        "shared/assets/lights/hella/hellaWorkingLightRound_01_back.xml" => {
            "shared/assets/lights/hella/hellaWorkingLight02.xml"
        }
        "shared/crawlers/johnDeere/t560Crawler/t560Crawler.xml" => {
            "shared/crawlers/johnDeere/seriesS7Crawler/seriesS7Crawler.xml"
        }
        "shared/crawlers/johnDeere/x9_1100Crawler/x9_1100Crawler_eu.xml" => {
            "shared/crawlers/johnDeere/seriesX9Crawler/seriesX9Crawler_eu.xml"
        }
        "shared/assets/starfire.i3d" => "vehicles/johnDeere/shared/starFire6000/starFire6000.i3d",
        "vehicles/johnDeere/t560/sounds/t560.xml" => {
            "vehicles/johnDeere/seriesS7/sounds/seriesS7.xml"
        }
        "vehicles/valtra/aSeries/sounds/aSeries_loop.gls" => {
            "vehicles/valtra/tSeries/sounds/tSeries_loop.gls"
        }
        "vehicles/valtra/aSeries/sounds/Cabin_loop.gls" => {
            "vehicles/valtra/tSeries/sounds/Cabin_loop.gls"
        }
        "vehicles/fendt/favorit500/sounds/favorit500_loop.gls" => {
            "vehicles/fendt/vario300/sounds/vario300_loop.gls"
        }
        "vehicles/manitou/mlt737/sounds/mlt737_loop.gls" => {
            "vehicles/manitou/mlt841/sounds/mlt841_loop.gls"
        }
        "sounds/vehicles/switch/blinker_holmerTerraVariant435.ogg" => {
            "sounds/vehicles/switch/vehBlinkerHolmerTerraVariant435TurnOn_01.ogg"
        }
        "sounds/vehicles/transmission/transmissionLoop.wav" => {
            "sounds/vehicles/transmission/vehTransmissionLoop_01.ogg"
        }
        "sounds/vehicles/transmission/hydrostaticTransmission.wav" => {
            "sounds/vehicles/transmission/vehHydrostaticTransmission_01.ogg"
        }
        "vehicles/nardi/n60_30/n60_30.xml" => "vehicles/nardi/n70_30/n70_30.xml",
        "vehicles/nardi/n60_40/n60_40.xml" => "vehicles/nardi/n70_40/n70_40.xml",
        "vehicles/nardi/n40b/n40b.xml" => "vehicles/nardi/n40bx/n40bx.xml",
        "vehicles/claas/orbis750/orbis750.xml" => "vehicles/kemper/plus375/plus375.xml",
        "vehicles/claas/lexion8000/lexion8000.xml" => "vehicles/claas/lexion8900/lexion8900.xml",
        "vehicles/claas/trion750/trion750.xml" => "vehicles/claas/lexion6900/lexion6900.xml",

        "shared/assets/upperLinks/walterscheid01.i3d" => {
            "shared/assets/upperLinks/walterscheidSO_65_460.xml"
        }
        "shared/assets/upperLinks/walterscheid02.i3d" => {
            "shared/assets/upperLinks/walterscheidSO_65_660.xml"
        }
        "shared/assets/upperLinks/walterscheid03.i3d" => {
            "shared/assets/upperLinks/walterscheidHO_90_600.xml"
        }
        "shared/assets/lights/hella/hellaWorkingLightOval_01_front.xml" => {
            "shared/assets/lights/hella/hellaWorkingLight01.xml"
        }
        "shared/assets/lights/hella/hellaWorkingLightRound_01_front.xml" => {
            "shared/assets/lights/hella/hellaWorkingLight02.xml"
        }
        "shared/assets/lights/hella/hellaWorkingLightSquare_01_back.xml" => {
            "shared/assets/lights/hella/hellaWorkingLight05.xml"
        }
        "shared/assets/lights/hella/hellaWorkingLightSquare_02_back.xml" => {
            "shared/assets/lights/hella/hellaWorkingLight06.xml"
        }
        "objects/pallets/bonsilage/bonsilagePallet.xml" => {
            "objects/pallets/silageAdditive/multiPurchasePallet_silageAdditivePallet.xml"
        }
        "sounds/tools/cotton_transporter/cotton_load_loop.ogg" => {
            "sounds/tools/cotton_transporter/attCottonLoadLoop_01.ogg"
        }
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Choice {
    Keep,
    Copy,
    Substitute,
}

pub(super) struct Question {
    pub path: String,
    pub original: Option<String>,
    pub alternative: Option<String>,
    pub reason: Option<String>,
    pub answer: std::sync::mpsc::Sender<Choice>,
}

pub(super) struct Resolver<'a> {
    pub catalog: Option<&'a catalog::Catalog>,
    pub paths: &'a PathConfig,
    pub old: &'a Path,
    pub root: &'a Path,
    ask: Option<&'a std::sync::mpsc::Sender<Question>>,
    default: Choice,
    decided: BTreeMap<(String, Option<String>, Option<String>), Choice>,
    pub copies: BTreeMap<PathBuf, Vec<u8>>,
    templates: Option<BTreeSet<String>>,
}

impl<'a> Resolver<'a> {
    pub fn new(
        paths: &'a PathConfig,
        old: &'a Path,
        root: &'a Path,
        ask: Option<&'a std::sync::mpsc::Sender<Question>>,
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
            copies: Default::default(),
            templates: None,
        }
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
        } else if let Some(tx) = self.ask {
            let (answer, rx) = std::sync::mpsc::channel();
            tx.send(Question {
                path: path.into(),
                original: original.clone(),
                alternative: alternative.clone(),
                reason: reason.clone(),
                answer,
            })
            .map_err(|_| "Dialog geschlossen")?;
            rx.recv().map_err(|_| "Konvertierung abgebrochen")?
        } else {
            self.default
        };
        let (choice, action) = match choice {
            Choice::Copy if original.is_some() => (
                Choice::Copy,
                format!("FS22-Original übernommen → {}", original.unwrap()),
            ),
            Choice::Substitute if alternative.is_some() => (
                Choice::Substitute,
                format!("verwendet wird {}", alternative.unwrap()),
            ),
            Choice::Substitute if original.is_some() => (
                Choice::Copy,
                format!("FS22-Original übernommen → {}", original.unwrap()),
            ),
            _ if original.is_none() && alternative.is_none() => (
                Choice::Keep,
                "kein Ersatz gefunden, Originalpfad bleibt erhalten".into(),
            ),
            _ => (Choice::Keep, "Originalpfad auf Wunsch beibehalten".into()),
        };
        let detail = reason.map(|r| format!(" ({r})")).unwrap_or_default();
        log.push(format!("Fehler – {path} fehlt in FS25, {action}{detail}."));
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
                let mut target = known(&rel)
                    .filter(|p| data.join(p).is_file())
                    .map(str::to_owned);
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
                        reason = Some(format!(
                            "{}Ähnlicher Dateiname, Funktion prüfen",
                            reason.map(|s| format!("{s}. ")).unwrap_or_default()
                        ));
                    }
                }
                let proposal = target
                    .as_ref()
                    .map(|p| format!("$data/{p}"))
                    .or_else(|| template.as_ref().map(|t| format!("Vorlage {t}")));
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
                                    if xml.get_raw(bottom, "categoryRange").is_none()
                                        && xml.get_raw(bottom, "widthRange").is_none()
                                    {
                                        xml.set(bottom, "categoryRange", "2");
                                        log.push(
                                            "Prüfen – Unterlenker auf Kategorie II voreingestellt"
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
            return Err("FS22-Datenpfad fehlt".into());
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
        let rel = source.to_str().ok_or("Ungültiger FS22-Pfad")?;
        if !safe(rel) {
            return Err("Ungültiger FS22-Pfad".into());
        }
        let src = local(self.old, rel).map_err(|_| format!("FS22-Datei fehlt – {rel}"))?;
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
            return Err(format!("Zieldatei belegt – {}", dest.display()).into());
        }
        let path = dest.to_string_lossy().replace('\\', "/");
        if files.contains_key(&dest) || self.copies.contains_key(&dest) {
            return Ok(path);
        }
        let bytes = if rel.ends_with(".xml") {
            let mut doc = read(&src)?;
            if doc.tag(doc.root()) != "sounds" {
                return Err("Keine Sound-XML".into());
            }
            for n in doc.iter().collect::<Vec<_>>() {
                for key in ["file", "filename"] {
                    let Some(raw) = doc.get(n, key).map(|p| p.replace('\\', "/")) else {
                        continue;
                    };
                    if !matches!(raw.rsplit('.').next(), Some("gls" | "ogg" | "wav")) {
                        return Err(format!("Nicht unterstützte Soundabhängigkeit – {raw}").into());
                    }
                    let dep = if let Some(p) = raw.strip_prefix("$data/") {
                        p.to_owned()
                    } else {
                        if !safe(&raw) || raw.starts_with('$') {
                            return Err(format!("Unklarer Audiopfad – {raw}").into());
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
                        return Err(format!("FS25-Soundvorlage fehlt – {t}").into());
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
