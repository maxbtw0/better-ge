//! Prüfung eines Mods ohne GIANTS-Werkzeuge: Name, Pflichtangaben und alle Dateiverweise ab der `modDesc.xml`.
//! Läuft ohne [`MapDocument`](crate::MapDocument), damit sie in einem Hintergrund-Thread Platz hat.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use i3dxml::Document;

use super::{child_text, file_key, localized, Result, Unsaved};
use crate::new_mod::check_name;
use crate::paths::lexical;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub severity: Severity,
    pub text: String,
    /// Datei, in der das Problem steckt.
    pub file: Option<PathBuf>,
}

/// Größere XMLs sind keine Konfiguration.
const MAX_XML: u64 = 32 << 20;

struct Checker<'a> {
    root: &'a Path,
    unsaved: HashMap<String, &'a Document>,
    /// Klein geschriebener Pfad → tatsächliche Schreibweise, Dateien des Mods.
    files: HashMap<String, String>,
    seen: HashSet<String>,
    queue: Vec<PathBuf>,
    found: Vec<Finding>,
}

/// Endungen, unter denen das Spiel eine Datei auch sucht (verwiesen wird z. B. auf `.png`, geliefert wird `.dds`).
fn alternatives(ext: &str) -> &'static [&'static str] {
    match ext {
        "png" => &["dds", "gdm", "grle"],
        "dds" => &["png"],
        "wav" | "ogg" | "gls" => &["gls", "ogg", "wav"],
        _ => &[],
    }
}

enum Lookup {
    Found(String),
    /// Vorhanden, aber anders geschrieben.
    Case(String),
    Missing,
}

impl Checker<'_> {
    fn add(&mut self, severity: Severity, text: impl Into<String>, file: Option<&Path>) {
        let f = Finding { severity, text: text.into(), file: file.map(Path::to_path_buf) };
        if !self.found.contains(&f) {
            self.found.push(f);
        }
    }

    fn lookup(&self, rel: &str) -> Lookup {
        let (stem, ext) = rel.rsplit_once('.').unwrap_or((rel, ""));
        let low = ext.to_lowercase();
        let others = alternatives(&low).iter().filter(|a| **a != low).map(|a| format!("{stem}.{a}"));
        for name in std::iter::once(rel.to_string()).chain(others) {
            if let Some(real) = self.files.get(&name.to_lowercase()) {
                return if *real == name { Lookup::Found(name) } else { Lookup::Case(real.clone()) };
            }
        }
        Lookup::Missing
    }

    /// Verweis aus `source` prüfen; `dirs` = Ordner im Mod (relativ, mit `/` am Ende oder leer), ab denen er gelten darf.
    fn reference(&mut self, source: &Path, value: &str, dirs: &[String]) {
        let v = value.trim().replace('\\', "/");
        let candidates: Vec<String> = dirs.iter().filter_map(|d| normal(&format!("{d}{v}"))).collect();
        let mut best = Lookup::Missing;
        for c in &candidates {
            match self.lookup(c) {
                Lookup::Found(real) => {
                    best = Lookup::Found(real);
                    break;
                }
                Lookup::Case(real) if matches!(best, Lookup::Missing) => best = Lookup::Case(real),
                _ => {}
            }
        }
        match best {
            Lookup::Found(real) => self.follow(&real),
            Lookup::Case(real) => {
                self.add(Severity::Warning, format!("Groß-/Kleinschreibung: „{v}“ heißt im Ordner „{real}“"), Some(source));
                self.follow(&real);
            }
            Lookup::Missing => self.add(Severity::Error, format!("Datei fehlt: {v}"), Some(source)),
        }
    }

    fn follow(&mut self, rel: &str) {
        let ext = rel.rsplit_once('.').map(|e| e.1.to_lowercase()).unwrap_or_default();
        if matches!(ext.as_str(), "xml" | "i3d") && self.seen.insert(rel.to_lowercase()) {
            self.queue.push(self.root.join(rel));
        }
    }

    fn xml(&mut self, path: &Path) {
        let own;
        let doc = match self.unsaved.get(&file_key(path)) {
            Some(d) => *d,
            None => {
                if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_XML) {
                    return;
                }
                let parsed = std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| Document::from_xml_bytes(&b).map_err(|e| e.to_string()));
                match parsed {
                    Ok(d) => {
                        own = d;
                        &own
                    }
                    Err(e) => return self.add(Severity::Error, format!("XML nicht lesbar: {e}"), Some(path)),
                }
            }
        };
        let own_dir = self.rel(path).and_then(|r| r.rsplit_once('/').map(|p| format!("{}/", p.0)));
        let dirs: Vec<String> = std::iter::once(String::new()).chain(own_dir).collect();
        let mut refs = Vec::new();
        // Vorschläge für passende Geräte (`<combination>`) nennen auch Dateien anderer Mods und des Basisspiels
        for n in doc.iter().filter(|&n| doc.tag(n) != "combination") {
            refs.extend(doc.attrs(n).filter(|(k, _)| k.to_lowercase().ends_with("filename") || *k == "file").map(|(_, v)| i3dxml::unescape(v).into_owned()));
            let tag = doc.tag(n).to_lowercase();
            if tag.ends_with("filename") || tag == "image" {
                refs.extend(doc.content(n));
            }
        }
        for r in refs.into_iter().filter(|r| is_file_reference(r)) {
            self.reference(path, &r, &dirs);
        }
    }

    fn i3d(&mut self, path: &Path) {
        let dir = self.rel(path).and_then(|r| r.rsplit_once('/').map(|p| format!("{}/", p.0))).unwrap_or_default();
        match i3d_files(path) {
            Ok(list) => {
                for f in list.into_iter().filter(|r| is_file_reference(r)) {
                    self.reference(path, &f, std::slice::from_ref(&dir));
                }
            }
            Err(e) => self.add(Severity::Error, format!("I3D nicht lesbar: {e}"), Some(path)),
        }
    }

    fn rel(&self, path: &Path) -> Option<String> {
        crate::paths::relative_within(self.root, self.root, path)
    }
}

/// `a/../b` → `b`; `None`, wenn der Pfad aus dem Mod herausführt.
fn normal(rel: &str) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    for p in rel.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            p => out.push(p),
        }
    }
    Some(out.join("/"))
}

/// Verweis auf eine Datei im Mod: hat eine Endung und keinen Platzhalter (`$data`, `$l10n`, `%s` …).
fn is_file_reference(v: &str) -> bool {
    let v = v.trim();
    let ext = v.rsplit(['/', '\\']).next().and_then(|n| n.rsplit_once('.')).map_or("", |e| e.1);
    !v.is_empty() && !v.contains(['$', '%', '\n', ':']) && !v.starts_with("data/") && (2..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric())
}

/// `filename` aller `<File>` einer i3d. Liest nur bis `</Files>`, Maps sind sonst sehr groß.
fn i3d_files(path: &Path) -> std::io::Result<Vec<String>> {
    use std::io::BufRead;
    let mut reader = std::io::BufReader::new(std::fs::File::open(path)?);
    let (mut out, mut line) = (Vec::new(), Vec::new());
    loop {
        line.clear();
        if reader.read_until(b'>', &mut line)? == 0 {
            return Ok(out);
        }
        let text = i3dxml::latin1::decode(&line);
        let tag = text.trim_start();
        if tag.starts_with("</Files") || tag.starts_with("<Scene") {
            return Ok(out);
        }
        if tag.starts_with("<File ") {
            let value = tag.split_once("filename=\"").and_then(|(_, r)| r.split_once('"'));
            out.extend(value.map(|(v, _)| i3dxml::unescape(v).into_owned()));
        }
    }
}

/// Ganzen Mod prüfen. `unsaved` ersetzt den Stand auf der Platte. Fehler zuerst, sonst in Fundreihenfolge.
pub fn check(root: &Path, unsaved: &Unsaved) -> Result<Vec<Finding>> {
    let root = lexical(root);
    let (files, _) = super::pack::mod_files(&root)?;
    let mut c = Checker {
        root: &root,
        unsaved: unsaved.iter().map(|(p, d)| (file_key(p), d)).collect(),
        files: files.iter().map(|(rel, _)| (rel.to_lowercase(), rel.clone())).collect(),
        seen: HashSet::new(),
        queue: Vec::new(),
        found: Vec::new(),
    };
    let desc = root.join("modDesc.xml");
    let name = root.file_name().unwrap_or_default().to_string_lossy().into_owned();
    match check_name(&name) {
        Err(e) => c.add(Severity::Error, format!("Mod-Name „{name}“: {e}"), None),
        Ok(()) if !name.starts_with("FS25_") => c.add(Severity::Warning, format!("Mod-Name „{name}“ beginnt nicht mit FS25_ (Vorgabe im ModHub)"), None),
        Ok(()) => {}
    }
    match c.files.get("moddesc.xml").cloned() {
        Some(real) if real != "modDesc.xml" => c.add(Severity::Error, format!("Die Datei muss genau „modDesc.xml“ heißen, nicht „{real}“"), Some(&desc)),
        _ => {}
    }
    let own;
    let doc = match c.unsaved.get(&file_key(&desc)) {
        Some(d) => *d,
        None => {
            own = crate::document::load_xml(&desc)?;
            &own
        }
    };
    required(&mut c, doc, &desc);
    for (rel, _) in files.iter().filter(|(rel, _)| !rel.is_ascii()) {
        c.add(Severity::Warning, format!("Umlaute oder Sonderzeichen im Dateinamen: {rel}"), None);
    }
    c.follow("modDesc.xml");
    while let Some(p) = c.queue.pop() {
        if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("i3d")) {
            c.i3d(&p);
        } else {
            c.xml(&p);
        }
    }
    let mut found = c.found;
    found.sort_by_key(|f| f.severity);
    Ok(found)
}

fn required(c: &mut Checker<'_>, doc: &Document, desc: &Path) {
    let root = doc.root();
    if doc.tag(root) != "modDesc" {
        return c.add(Severity::Error, format!("Wurzel ist <{}> statt <modDesc>", doc.tag(root)), Some(desc));
    }
    if doc.get(root, "descVersion").is_none_or(|v| v.trim().parse::<u32>().is_err()) {
        c.add(Severity::Error, "descVersion fehlt oder ist keine Zahl", Some(desc));
    }
    for (tag, label) in [("author", "Autor"), ("version", "Version"), ("iconFilename", "Icon (iconFilename)")] {
        if child_text(doc, root, tag).is_empty() {
            c.add(Severity::Error, format!("{label} fehlt"), Some(desc));
        }
    }
    let version = child_text(doc, root, "version");
    if !version.is_empty() && !(version.split('.').count() == 4 && version.split('.').all(|p| p.parse::<u32>().is_ok())) {
        c.add(Severity::Warning, format!("Version „{version}“ hat nicht die Form 1.0.0.0"), Some(desc));
    }
    for (tag, label) in [("title", "Titel"), ("description", "Beschreibung")] {
        let texts = localized(doc, root, tag);
        if !texts.iter().any(|(l, t)| (l == "en" || l.is_empty()) && !t.trim().is_empty()) {
            c.add(Severity::Error, format!("{label} auf Englisch fehlt"), Some(desc));
        }
    }
    let mut seen = HashSet::new();
    let items = doc.find(root, "storeItems").into_iter().flat_map(|l| doc.children(l)).filter(|&n| doc.tag(n) == "storeItem");
    for n in items {
        let xml = super::attribute(doc, n, "xmlFilename");
        if xml.is_empty() {
            c.add(Severity::Error, "Shop-Eintrag ohne xmlFilename", Some(desc));
        } else if !seen.insert(xml.to_lowercase()) {
            c.add(Severity::Warning, format!("Shop-Eintrag doppelt: {xml}"), Some(desc));
        }
    }
}
