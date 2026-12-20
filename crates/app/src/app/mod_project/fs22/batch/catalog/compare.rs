//! Generate candidates. The catalog checks support and target validity before use.
use super::*;

#[derive(Default)]
pub(super) struct Report {
    pub rules: rules::Database,
    pub moved: Vec<String>,
    pub scenes: usize,
    pub pairs: usize,
    pub sounds: usize,
    pub rows: Vec<String>,
    pub skipped: Vec<String>,
}

impl Report {
    pub fn summary(&self) -> String {
        format!(
            "{} Modelle ({} verschoben) · {} I3D · {} Soundsets · {} wiederkehrende Änderungen · {} übersprungen",
            self.pairs,self.moved.len(),self.scenes,
            self.sounds,
            self.rows.len(),
            self.skipped.len()
        )
    }
    pub fn text(&self) -> String {
        format!("FS22 → FS25 · Beobachtungen aus dem Basegame\n{}\nGleicher XML-Pfad oder eindeutiger Modelltreffer. Verschobene Modelle und I3D-Merkmale dienen als Hinweise.\nZähler = gleiche Änderung / vergleichbare Paare, einschließlich unveränderter Werte. Wiederkehrende Änderungen ab zwei Belegen. Shaderzuordnungen aus übereinstimmenden Deklarationen sind separat ausgewiesen. Automatisch nur einstimmige, im Katalog geprüfte Vorlagen und Kategorien ab fünf Belegen.\n\n{}\n\nVerschobene Modelle\n{}\n\nÜbersprungen\n{}",self.summary(),self.rows.join("\n"),self.moved.join("\n"),self.skipped.join("\n"))
    }
}

type Fields = BTreeMap<String, BTreeSet<String>>;
fn fields(doc: &Document) -> Fields {
    let mut result = Fields::new();
    for n in doc.iter() {
        let mut tags = vec![doc.tag(n)];
        let mut p = doc.parent(n);
        while let Some(node) = p {
            tags.push(doc.tag(node));
            p = doc.parent(node);
        }
        tags.reverse();
        let path = tags.join(".");
        if let Some(text) = value(doc, n).filter(|_| matches!(doc.tag(n), "category" | "filename"))
        {
            result
                .entry(path.clone())
                .or_default()
                .insert(text.replace('\\', "/"));
        }
        for (attr, v) in doc.attrs(n) {
            if v.is_empty() || attr.starts_with("xmlns") || attr.starts_with("xsi:") {
                continue;
            }
            result
                .entry(format!("{path}#{attr}"))
                .or_default()
                .insert(v.replace('\\', "/"));
        }
    }
    result
}

fn unique(values: &BTreeSet<String>) -> Option<&str> {
    if values.len() == 1 {
        values.first().map(String::as_str)
    } else {
        None
    }
}

#[derive(Default)]
struct Evidence(BTreeMap<String, BTreeMap<String, BTreeSet<String>>>);
impl Evidence {
    fn record(&mut self, source: String, target: &str, file: &str) {
        self.0
            .entry(source)
            .or_default()
            .entry(target.into())
            .or_default()
            .insert(file.into());
    }
    fn observe(&mut self, file: &str, old: &Fields, new: &Fields) {
        for (key, values) in old {
            // Exclude repeated, ambiguous references, e.g. left and right lights.
            let Some(from) = unique(values) else { continue };
            let (path, attr) = key.split_once('#').unwrap_or((key, ""));
            if let Some(current) = new.get(key) {
                let Some(to) = unique(current) else { continue };
                if matches!(
                    attr,
                    "template"
                        | "shaderParameterName"
                        | "animationName"
                        | "animationClip"
                        | "class"
                ) || attr == "materialTemplateName"
                    || key.ends_with(".storeData.category")
                    || (attr == "type" && !path.contains('.'))
                    || (from.starts_with("$data/") && to.starts_with("$data/"))
                {
                    self.record(format!("{key} · {from}"), to, file);
                }
            }
            // Only infer a moved attribute if its literal value is distinctive
            // and unique on both sides. Count unchanged names as counterexamples.
            if attr.is_empty()
                || from.len() < 3
                || matches!(from, "true" | "false")
                || from.parse::<f64>().is_ok()
            {
                continue;
            }
            let prefix = format!("{path}#");
            let matches = |fields: &Fields| {
                let mut candidates = fields
                    .range(prefix.clone()..)
                    .take_while(|(k, _)| k.starts_with(&prefix))
                    .filter(|(_, v)| unique(v) == Some(from))
                    .map(|(k, _)| k.clone());
                let first = candidates.next()?;
                candidates.next().is_none().then_some(first)
            };
            if matches(old).is_none() {
                continue;
            }
            if let Some(dest) = matches(new) {
                if dest == *key || (!new.contains_key(key) && !old.contains_key(&dest)) {
                    self.record(format!("Attribut {key}"), &dest[path.len()..], file);
                }
            }
        }
    }
    fn rows(self) -> Vec<String> {
        let mut rows = Vec::new();
        for (source, targets) in self.0 {
            let total: usize = targets.values().map(BTreeSet::len).sum();
            let original = source
                .split_once(" · ")
                .map(|(_, v)| v)
                .or_else(|| source.find('#').map(|i| &source[i..]));
            for (dest, files) in &targets {
                if files.len() < 2 || Some(dest.as_str()) == original {
                    continue;
                }
                let examples = files.iter().take(2).cloned().collect::<Vec<_>>().join(", ");
                let note = if targets.len() > 1 {
                    " · uneinheitlich"
                } else {
                    ""
                };
                rows.push((
                    std::cmp::Reverse(files.len()),
                    format!(
                        "{}/{total}{note} · {source} → {dest}    ({examples})",
                        files.len()
                    ),
                ));
            }
        }
        rows.sort();
        rows.into_iter().map(|(_, row)| row).collect()
    }
}

fn brand(doc: &Document) -> Option<&str> {
    doc.find(doc.root(), "storeData")
        .and_then(|n| doc.find(n, "brand"))
        .and_then(|n| value(doc, n))
}

pub(super) fn run(
    catalog: &Catalog,
    old: &Path,
    data: &Path,
    progress: &Progress,
) -> Result<Report> {
    if !old.is_dir() {
        return Err("FS22-Spielordner in den Einstellungen angeben.".into());
    }
    if old.canonicalize()? == data.canonicalize()? {
        return Err("FS22 und FS25 verwenden denselben Ordner.".into());
    }
    let mut report = Report::default();
    let mut evidence = Evidence::default();
    let moved = models::moved(catalog, old, data, progress)?;
    let mut hints = Evidence::default();
    let mut scoped = Evidence::default();
    let mut seen = BTreeSet::new();
    let sounds = catalog
        .groups
        .get("Soundsets")
        .into_iter()
        .flatten()
        .map(|entry| entry.trim());
    for path in catalog.models.iter().map(String::as_str).chain(sounds) {
        progress.step()?;
        let source = moved.get(path).map(String::as_str).unwrap_or(path);
        if !old.join(source).is_file() {
            continue;
        }
        let mut pair = || -> Result<()> {
            let before = read_model(&local(old, source)?)?;
            let after = read_model(&local(data, path)?)?;
            let root = before.tag(before.root());
            if root != after.tag(after.root())
                || !matches!(root, "vehicle" | "placeable" | "sounds")
            {
                return Err("unterschiedliche Dokumenttypen".into());
            }
            if let (Some(a), Some(b)) = (brand(&before), brand(&after)) {
                if !a.eq_ignore_ascii_case(b) {
                    return Err("unterschiedliche Marken".into());
                }
            }
            let (a, b) = (fields(&before), fields(&after));
            if path != source {
                report.moved.push(format!("{source} → {path}"));
                hints.observe(path, &a, &b);
            } else {
                evidence.observe(path, &a, &b);
                if let Some(t) = before.get_raw(before.root(), "type") {
                    let mut local = Evidence::default();
                    local.observe(path, &a, &b);
                    for (source, targets) in local.0 {
                        if source.starts_with("Attribut ") {
                            continue;
                        }
                        for target in targets.keys() {
                            scoped.record(format!("[{t}] {source}"), target, path);
                        }
                    }
                }
            }
            if root != "sounds" {
                if let (Some(left), Some(right)) = (
                    models::scene(old, source, &before),
                    models::scene(data, path, &after),
                ) {
                    if seen.insert((left, right)) {
                        if let (Some(x), Some(y)) = (
                            models::features(old, source, &before),
                            models::features(data, path, &after),
                        ) {
                            report.scenes += 1;
                            for (name, values) in x {
                                if let Some(other) = y.get(&name).filter(|v| !v.is_empty()) {
                                    for (key, from) in values {
                                        if let Some(to) = other.get(&key) {
                                            hints.record(format!("{key} · {from}"), to, path);
                                        } else if key.starts_with("Materialparameter ") {
                                            hints.record(
                                                format!("{key} · {from}"),
                                                "entfallen",
                                                path,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if root == "sounds" {
                report.sounds += 1;
            } else {
                report.pairs += 1;
            }
            Ok(())
        };
        if let Err(e) = pair() {
            report.skipped.push(format!("{path} – {e}"));
        }
    }
    for (key, targets) in &evidence.0 {
        report.rules.derive(key, targets);
    }
    // Keep type-specific counterexamples as well, even when only one target changed.
    for (key, targets) in &scoped.0 {
        if let Some((_, global)) = key.split_once("] ") {
            if evidence.0.get(global).is_some_and(|t| t.len() > 1) {
                report.rules.derive(key, targets);
            }
        }
    }
    report.rows = evidence.rows();
    for file in catalog
        .files
        .iter()
        .filter(|s| s.starts_with("shaders/") && s.ends_with(".xml"))
    {
        progress.step()?;
        if let (Ok(before), Ok(after)) = (read_model(&old.join(file)), read_model(&data.join(file)))
        {
            report.rules.shader(file, &before, &after);
        }
    }
    for (shader, params) in &report.rules.parameters {
        for (old, new) in params {
            report
                .rows
                .push(format!("Shaderdeklaration · {shader} · {old} → {new}"));
        }
    }
    scoped.0.retain(|k, _| report.rules.entries.contains_key(k));
    report.rows.extend(scoped.rows());
    report
        .rows
        .extend(hints.rows().into_iter().map(|s| format!("Hinweis · {s}")));
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeatable_evidence() {
        let a=Document::parse(r#"<vehicle><arm color="GREEN"/><sound template="HORN"/><light template="A"/><light template="B"/></vehicle>"#).unwrap();
        let b=Document::parse(r#"<vehicle><arm materialTemplateName="GREEN"/><sound template="honk"/><light template="C"/></vehicle>"#).unwrap();
        let (a, b) = (fields(&a), fields(&b));
        let mut e = Evidence::default();
        for file in ["one", "one", "two"] {
            e.observe(file, &a, &b);
        }
        e.observe("three", &a, &a);
        let rows = e.rows();
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows
            .iter()
            .all(|s| s.contains("2/3") && s.contains("uneinheitlich")));
        assert!(rows
            .iter()
            .any(|s| s.contains("#color → #materialTemplateName")));
    }

    #[test]
    #[ignore = "Lokale FS22- und FS25-Installation"]
    fn installed_comparison() -> Result<()> {
        let paths = PathConfig::default();
        let data = &paths.data_dir;
        let progress = Progress::default();
        let (index, _) = load(data, None, false, &progress)?;
        let report = run(&index, &old_data(&paths), data, &progress)?;
        println!("{}", report.summary());
        assert!(report.pairs > 10 && !report.rows.is_empty());
        if let Some(path) = std::env::var_os("BETTERGE_COMPARISON_REPORT") {
            fs::File::create_new(path)?.write_all(report.text().as_bytes())?;
        }
        Ok(())
    }
}
