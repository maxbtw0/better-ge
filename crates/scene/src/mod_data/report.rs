//! XML-Bericht des GIANTS TestRunner lesen.
//!
//! Aufbau an echten Berichten der Version 0.9.25 abgelesen (mit und ohne GIANTS Editor):
//! `testResult/results` enthält `dataCollectorResults/datacollectorinfo[@datacollector, @successful]` und
//! `moduleResults/testGroup[@name, @passed]`. In einer nicht bestandenen Gruppe steht je Problem ein Element, dessen Name
//! die Art nennt, teils in einer Liste (`invalidFileReferences/invalidFileReference`). Die Arten sind nicht vollständig
//! bekannt. Unbekannte erscheinen deshalb mit ihrem Elementnamen, und eine Gruppe ohne lesbares Problem wird trotzdem gemeldet.

use std::path::{Path, PathBuf};

use i3dxml::{Document, NodeId};

use super::check::Severity;
use super::Result;
use crate::SceneError;

#[derive(Clone, Debug, PartialEq)]
pub struct ReportEntry {
    /// Prüfmodul, z. B. `I3DCheck`.
    pub module: String,
    pub severity: Severity,
    pub text: String,
    /// Im Problem genannte Datei, wenn es sie im Mod gibt.
    pub file: Option<PathBuf>,
}

/// Beiwerk ohne eigene Meldung: Umgebung, Mengenangaben, lange Aufstellungen.
const EXTRA: [&str; 4] = ["infos", "details", "editorPath", "list"];

fn attr(doc: &Document, n: NodeId, name: &str) -> Option<String> {
    doc.attrs(n).find(|(k, _)| *k == name).map(|(_, v)| i3dxml::unescape(v).into_owned())
}

/// Eigener Text ohne Kommentare, eine Zeile.
fn own_text(doc: &Document, n: NodeId) -> String {
    let texts = doc.child_nodes(n).iter().filter_map(|&c| doc.text(c)).filter(|t| !t.starts_with("<!--"));
    let plain = texts.map(|t| match t.strip_prefix("<![CDATA[").and_then(|t| t.strip_suffix("]]>")) {
        Some(t) => t.to_string(),
        None => i3dxml::unescape(t).into_owned(),
    });
    plain.collect::<Vec<_>>().join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `invalidFileReference` → `invalid file reference`
fn words(tag: &str) -> String {
    let mut out = String::new();
    let mut lower = false;
    for c in tag.chars() {
        if c.is_uppercase() && lower {
            out.push(' ');
        }
        lower = c.is_lowercase();
        out.extend(c.to_lowercase());
    }
    out
}

fn problems(doc: &Document, n: NodeId) -> Vec<NodeId> {
    doc.children(n).filter(|&c| !EXTRA.contains(&doc.tag(c))).collect()
}

/// Attribute und Texte eines Problems samt Unterelementen, ohne Beiwerk und Prüfsummen.
fn values(doc: &Document, n: NodeId, out: &mut Vec<String>) {
    let attrs = doc.attrs(n).filter(|(k, _)| *k != "hash").map(|(_, v)| i3dxml::unescape(v).trim().to_string());
    let found: Vec<String> = attrs.chain([own_text(doc, n)]).collect();
    for v in found {
        if !v.is_empty() && !out.contains(&v) {
            out.push(v);
        }
    }
    for c in problems(doc, n) {
        values(doc, c, out);
    }
}

struct Reader<'a> {
    doc: &'a Document,
    root: &'a Path,
    out: Vec<ReportEntry>,
}

impl Reader<'_> {
    /// Erste genannte Datei, die es im Mod gibt. Pfade beginnen mit dem Mod-Ordner, sind relativ dazu oder absolut.
    fn file(&self, n: NodeId) -> Option<PathBuf> {
        let name = self.root.file_name().unwrap_or_default().to_string_lossy().to_string();
        let named = self.doc.descendants(n).flat_map(|e| {
            let attrs = self.doc.attrs(e).map(|(_, v)| i3dxml::unescape(v).into_owned());
            let text = own_text(self.doc, e);
            // in Meldungen steht der Pfad in Hochkommas oder am Anfang
            let parts: Vec<String> = text.split('\'').chain(text.split(" has ").take(1)).map(str::to_string).collect();
            attrs.chain(parts).collect::<Vec<_>>()
        });
        named.map(|v| v.trim().replace('\\', "/")).filter(|v| v.contains('.')).find_map(|v| {
            let inner = v.strip_prefix(&format!("{name}/")).unwrap_or(&v);
            let path = self.root.join(inner);
            (path.is_file() && crate::paths::contains(self.root, &path)).then_some(path)
        })
    }

    fn push(&mut self, module: &str, severity: Severity, text: String, file: Option<PathBuf>) {
        let entry = ReportEntry { module: module.to_string(), severity, text, file };
        // der Editor meldet dieselbe Datei mehrfach
        if !self.out.contains(&entry) {
            self.out.push(entry);
        }
    }

    fn problem(&mut self, n: NodeId, module: &str, severity: Severity) {
        let doc = self.doc;
        let tag = doc.tag(n);
        let kids = problems(doc, n);
        if !kids.is_empty() && kids.iter().all(|&k| tag.strip_suffix('s') == Some(doc.tag(k))) {
            for k in kids {
                self.problem(k, module, severity);
            }
            return;
        }
        let file = self.file(n);
        let messages: Vec<NodeId> = kids.iter().copied().filter(|&k| doc.tag(k) == "editorError").collect();
        if !messages.is_empty() {
            for m in messages {
                let text = own_text(doc, m);
                let warning = text.starts_with("Warning");
                self.push(module, if warning { Severity::Warning } else { severity }, text, file.clone());
            }
            return;
        }
        let (errors, rest): (Vec<NodeId>, Vec<NodeId>) = kids.into_iter().partition(|&k| doc.tag(k) == "error");
        let mut parts: Vec<String> = errors.iter().map(|&e| own_text(doc, e)).filter(|t| !t.is_empty()).collect();
        if parts.is_empty() {
            values(doc, n, &mut parts);
            let kind = words(tag);
            parts = vec![if parts.is_empty() { kind } else { format!("{kind}: {}", parts.join(" · ")) }];
        } else {
            for r in rest {
                let mut v = Vec::new();
                values(doc, r, &mut v);
                parts.push(format!("{}: {}", words(doc.tag(r)), v.join(" · ")));
            }
        }
        self.push(module, severity, parts.join(" · "), file);
    }

    fn group(&mut self, n: NodeId, module: &str) {
        // laut Bericht nur für Konsolen von Belang
        let severity = if module == "ShaderCheckEditor" { Severity::Warning } else { Severity::Error };
        let before = self.out.len();
        for p in problems(self.doc, n) {
            self.problem(p, module, severity);
        }
        if self.out.len() == before {
            self.push(module, severity, "Nicht bestanden, Einzelheiten stehen im Bericht".into(), None);
        }
    }
}

/// Meldungen eines Berichts in Berichtsreihenfolge, je Modul Fehler zuerst. `root` = Mod-Ordner.
pub fn read_report(path: &Path, root: &Path) -> Result<Vec<ReportEntry>> {
    let doc = crate::document::load_xml(path)?;
    let mut r = Reader { doc: &doc, root, out: Vec::new() };
    let mut groups = 0;
    for n in doc.descendants(doc.root()) {
        let (name, passed) = match doc.tag(n) {
            "testGroup" => ("name", "passed"),
            "datacollectorinfo" => ("datacollector", "successful"),
            _ => continue,
        };
        groups += 1;
        if attr(&doc, n, passed).as_deref() != Some("True") {
            r.group(n, &attr(&doc, n, name).unwrap_or_default());
        }
    }
    if groups == 0 {
        return Err(SceneError::Invalid("unbekannter Aufbau des Berichts".into()));
    }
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
    use Severity::{Error, Warning};

    /// Selbst geschrieben, aufgebaut wie ein Bericht der Version 0.9.25.
    const SAMPLE: &str = include_str!("test_report.xml");

    fn read(name: &str, xml: &str) -> Result<Vec<(String, Severity, String, Option<String>)>> {
        let base = std::env::temp_dir().join(format!("bge-report-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("FS25_x");
        std::fs::create_dir_all(root.join("a b")).unwrap();
        for f in ["modDesc.xml", "a b/c.i3d", "shop.xml", "store.dds", "icon.dds"] {
            std::fs::write(root.join(f), "x").unwrap();
        }
        let file = base.join("testResult_FS25_x_FAIL.xml");
        std::fs::write(&file, xml).unwrap();
        std::fs::write(base.join("other.xml"), "<x/>").unwrap();
        assert_eq!(find_reports(&base).unwrap(), (Some(file.clone()), None));
        let rel = |p: PathBuf| p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        let out = read_report(&file, &root).map(|l| l.into_iter().map(|e| (e.module, e.severity, e.text, e.file.map(rel))).collect());
        std::fs::remove_dir_all(&base).unwrap();
        out
    }

    #[test]
    fn problems_of_failed_groups_are_listed() {
        let got = read("sample", SAMPLE).unwrap();
        let got: Vec<_> = got.iter().map(|(m, s, t, f)| (m.as_str(), *s, t.as_str(), f.as_deref())).collect();
        assert_eq!(
            got,
            [
                ("StoreItemCollector", Error, "storeiconmipmaps: FS25_x/shop.xml · FS25_x/store.dds has 10 mips but only up to 3 are required", Some("shop.xml")),
                ("I3DCheck", Error, "invalid file reference: FS25_x/a b/c.i3d · textures/weg.dds", Some("a b/c.i3d")),
                ("ModDescCheck", Error, "descVersion '100' outside allowed range · min: 117 · max: 117", None),
                ("ModDescCheck", Error, "mod icon 'icon.dds' has 9 mips but 0 are required", Some("icon.dds")),
                ("VehicleCheck", Error, "missing expected element: base/size/@height · FS25_x/shop.xml", Some("shop.xml")),
                ("EditorCheck", Error, "Error: Missing dds file 'FS25_x/textures/weg.dds'", Some("a b/c.i3d")),
                ("EditorCheck", Warning, "Warning: Irgendwas", None),
                ("ShaderCheckEditor", Warning, "uncached material configuration: C:/Spiel/data/shaders/vehicleShader.xml · none · GLOSSMAP", Some("a b/c.i3d")),
            ]
        );
    }

    #[test]
    fn a_failed_group_is_never_dropped_and_an_unknown_layout_is_an_error() {
        let got = read("bare", "<testResult><results><moduleResults><testGroup name=\"MapCheck\" passed=\"False\"><!--nichts--></testGroup><testGroup name=\"SlotCheck\" passed=\"True\"/></moduleResults></results></testResult>").unwrap();
        assert_eq!(got, [("MapCheck".to_string(), Error, "Nicht bestanden, Einzelheiten stehen im Bericht".to_string(), None)]);
        assert!(read("other", "<r><error>kaputt</error></r>").is_err());
    }

    /// `BGE_REPORT=<xml> BGE_MOD=<Ordner> cargo test -p scene --lib real_report -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_report() {
        let var = |n: &str| PathBuf::from(std::env::var(n).unwrap());
        for e in read_report(&var("BGE_REPORT"), &var("BGE_MOD")).unwrap() {
            println!("{:?}", e);
        }
    }
}
