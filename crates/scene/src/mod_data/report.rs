//! XML-Bericht des GIANTS TestRunner lesen.
//!
//! **Hypothese:** Vom Aufbau ist nur bekannt, was die Anleitung sagt: eine XML mit allen Fehlern je Modul und
//! weiteren Angaben. Ein echter Bericht lag beim Schreiben nicht vor. Deshalb gilt hier alles als Meldung, was sich
//! über Elementnamen oder Attribute als Fehler oder Warnung zu erkennen gibt. Wer die Liste zeigt, muss den Rohbericht mit
//! anbieten und darf „nichts erkannt“ nicht als „fehlerfrei“ ausgeben.

use std::path::{Path, PathBuf};

use i3dxml::{Document, NodeId};

use super::check::Severity;
use super::Result;
use crate::SceneError;

#[derive(Clone, Debug, PartialEq)]
pub struct ReportEntry {
    /// Prüfmodul, z. B. `I3DCheck` (leer = unbekannt).
    pub module: String,
    pub severity: Severity,
    pub text: String,
    /// Im Text oder in einem Attribut genannte Datei, wenn es sie im Mod gibt.
    pub file: Option<PathBuf>,
}

fn severity_word(word: &str) -> Option<Severity> {
    match word.trim().to_lowercase().as_str() {
        "error" | "errors" | "critical" | "fatal" => Some(Severity::Error),
        "warning" | "warnings" | "warn" => Some(Severity::Warning),
        _ => None,
    }
}

const LEVEL_ATTRS: [&str; 5] = ["type", "level", "severity", "category", "kind"];

fn attribute_severity(doc: &Document, n: NodeId) -> Option<Severity> {
    doc.attrs(n).filter(|(k, _)| LEVEL_ATTRS.contains(&k.to_lowercase().as_str())).find_map(|(_, v)| severity_word(v))
}

/// Modulname eines Elements: `<module name="X">`, `<X …Check>` oder ein `module`-Attribut.
fn module_name(doc: &Document, n: NodeId) -> Option<String> {
    let tag = doc.tag(n);
    let low = tag.to_lowercase();
    let attr = |names: &[&str]| doc.attrs(n).find(|(k, v)| names.contains(&k.to_lowercase().as_str()) && !v.is_empty()).map(|(_, v)| i3dxml::unescape(v).into_owned());
    if let Some(m) = attr(&["module", "modulename"]) {
        return Some(m);
    }
    if matches!(low.as_str(), "module" | "test" | "check" | "group" | "testmodule") {
        return attr(&["name", "title", "id"]);
    }
    let known = ["check", "builder", "files", "collector", "checkeditor"].iter().any(|s| low.ends_with(s) && low.len() > s.len());
    known.then(|| attr(&["name", "title"]).unwrap_or_else(|| tag.to_string()))
}

/// Eigener Text samt Unterelementen und sprechenden Attributen, eine Zeile.
fn full_text(doc: &Document, n: NodeId) -> String {
    let mut parts: Vec<String> = Vec::new();
    for e in doc.descendants(n) {
        for (k, v) in doc.attrs(e) {
            let k = k.to_lowercase();
            if !v.trim().is_empty() && !LEVEL_ATTRS.contains(&k.as_str()) && !matches!(k.as_str(), "module" | "id" | "count") {
                parts.push(i3dxml::unescape(v).trim().to_string());
            }
        }
        let own = doc.child_nodes(e).iter().filter_map(|&c| doc.text(c)).filter(|t| !t.starts_with("<!--"));
        for t in own {
            let t = t.strip_prefix("<![CDATA[").and_then(|t| t.strip_suffix("]]>")).map(str::to_string).unwrap_or_else(|| i3dxml::unescape(t).into_owned());
            if !t.trim().is_empty() {
                parts.push(t.trim().to_string());
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    for p in parts {
        let line = p.split_whitespace().collect::<Vec<_>>().join(" ");
        if !out.contains(&line) {
            out.push(line);
        }
    }
    out.join(" · ")
}

/// Erste im Text genannte Datei, die es im Mod gibt. Pfade dürfen Leerzeichen enthalten, wenn sie in Anführungszeichen stehen.
fn find_file(text: &str, root: &Path) -> Option<PathBuf> {
    let quoted = text.split(['"', '\'', '`', '„', '“', '·', '\n']);
    let words = text.split(|c: char| c.is_whitespace() || "\"'`(),;[]<>„“".contains(c));
    let name = root.file_name().unwrap_or_default().to_string_lossy().to_string();
    quoted.chain(words).map(|w| w.trim().trim_end_matches(['.', ':'])).filter(|w| w.len() > 3 && w.contains('.') && w.len() < 400).find_map(|w| {
        // `datei.xml:12` mit Zeilennummer
        let plain = w.rsplit_once(':').filter(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).map_or(w, |p| p.0);
        let rel = plain.replace('\\', "/");
        let inner = rel.strip_prefix(&format!("{name}/")).unwrap_or(&rel);
        [root.join(&rel), root.join(inner)].into_iter().find(|p| p.is_file() && crate::paths::contains(root, p))
    })
}

struct Reader<'a> {
    doc: &'a Document,
    root: &'a Path,
    out: Vec<ReportEntry>,
}

impl Reader<'_> {
    /// Eigene Einstufung des Elements und ob es nur eine Liste davon ist (`<errors>`).
    fn own_severity(&self, n: NodeId) -> (Option<Severity>, bool) {
        if let Some(s) = attribute_severity(self.doc, n) {
            return (Some(s), false);
        }
        let tag = self.doc.tag(n).to_lowercase();
        (severity_word(&tag), tag.ends_with('s'))
    }

    fn walk(&mut self, n: NodeId, module: &str, inherited: Option<Severity>) {
        let module = module_name(self.doc, n).unwrap_or_else(|| module.to_string());
        let (own, list) = self.own_severity(n);
        let kids: Vec<NodeId> = self.doc.children(n).collect();
        if list && !kids.is_empty() {
            for k in kids {
                self.walk(k, &module, own);
            }
            return;
        }
        let severity = own.or(inherited);
        let nested = self.doc.descendants(n).skip(1).any(|d| self.own_severity(d).0.is_some());
        if let Some(severity) = severity.filter(|_| !nested) {
            let text = full_text(self.doc, n);
            // `<error>0</error>` ist eine Anzahl
            if !text.is_empty() && text.parse::<f64>().is_err() {
                let entry = ReportEntry { file: find_file(&text, self.root), module, severity, text };
                if !self.out.contains(&entry) {
                    self.out.push(entry);
                }
            }
            return;
        }
        for k in kids {
            self.walk(k, &module, None);
        }
    }
}

/// Meldungen eines Berichts, nach Modul in Berichtsreihenfolge, darin Fehler zuerst. `root` = Mod-Ordner.
pub fn read_report(path: &Path, root: &Path) -> Result<Vec<ReportEntry>> {
    let doc = crate::document::load_xml(path)?;
    let mut r = Reader { doc: &doc, root, out: Vec::new() };
    r.walk(doc.root(), "", None);
    let mut modules: Vec<String> = Vec::new();
    for e in &r.out {
        if !modules.contains(&e.module) {
            modules.push(e.module.clone());
        }
    }
    r.out.sort_by_key(|e| (modules.iter().position(|m| *m == e.module), e.severity));
    Ok(r.out)
}

/// Berichte (XML, HTML) im Ausgabeordner, der jüngste je Art.
pub fn find_reports(dir: &Path) -> Result<(Option<PathBuf>, Option<PathBuf>)> {
    let entries = std::fs::read_dir(dir).map_err(|e| SceneError::Io { path: dir.to_path_buf(), source: e })?;
    let mut files: Vec<(std::time::SystemTime, PathBuf)> =
        entries.flatten().filter(|e| e.path().is_file()).filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    // „testResult…“ vor anderen Dateien, dann die jüngste
    files.sort_by_key(|(t, p)| (p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("result")), *t));
    let last = |ext: &str| files.iter().rev().find(|(_, p)| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))).map(|(_, p)| p.clone());
    Ok((last("xml"), last("html")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str, xml: &str) -> Vec<(String, Severity, String, Option<String>)> {
        let base = std::env::temp_dir().join(format!("bge-report-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("FS25_x");
        std::fs::create_dir_all(root.join("a b")).unwrap();
        std::fs::write(root.join("modDesc.xml"), "x").unwrap();
        std::fs::write(root.join("a b/c.i3d"), "x").unwrap();
        let file = base.join("testResult_FS25_x.xml");
        std::fs::write(&file, xml).unwrap();
        std::fs::write(base.join("other.xml"), "<x/>").unwrap();
        assert_eq!(find_reports(&base).unwrap(), (Some(file.clone()), None));
        let rel = |p: PathBuf| p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        let out = read_report(&file, &root).unwrap().into_iter().map(|e| (e.module, e.severity, e.text, e.file.map(rel))).collect();
        std::fs::remove_dir_all(&base).unwrap();
        out
    }

    use Severity::{Error, Warning};

    /// Beide Formen sind ausgedacht, nicht vom TestRunner.
    #[test]
    fn entries_are_found_by_element_names() {
        let got = read(
            "tags",
            "<testResult version=\"0.9.25\" errors=\"2\"><module name=\"I3DCheck\" result=\"failed\"><warnings><warning>klein</warning></warnings><errors><entry>Fehler in \"a b/c.i3d\"</entry><entry>zwei</entry></errors></module><module name=\"SlotCheck\"><info>5 Slots</info><errors/></module></testResult>",
        );
        assert_eq!(
            got,
            [
                ("I3DCheck".into(), Error, "Fehler in \"a b/c.i3d\"".into(), Some("a b/c.i3d".into())),
                ("I3DCheck".into(), Error, "zwei".into(), None),
                ("I3DCheck".to_string(), Warning, "klein".to_string(), None),
            ]
        );
    }

    #[test]
    fn entries_are_found_by_attributes() {
        let got = read(
            "attrs",
            "<r><ModDescCheck><message level=\"ERROR\" file=\"FS25_x\\modDesc.xml\"><text><![CDATA[Titel <fehlt>]]></text></message><message level=\"info\">egal</message></ModDescCheck><entry module=\"MipMapCheck\" type=\"warning\" message=\"modDesc.xml:12: ohne Mipmaps\"/></r>",
        );
        assert_eq!(
            got,
            [
                ("ModDescCheck".into(), Error, "FS25_x\\modDesc.xml · Titel <fehlt>".into(), Some("modDesc.xml".into())),
                ("MipMapCheck".to_string(), Warning, "modDesc.xml:12: ohne Mipmaps".to_string(), Some("modDesc.xml".to_string())),
            ]
        );
        assert_eq!(read("empty", "<r><summary errors=\"0\"/><error>0</error></r>"), []);
    }
}
