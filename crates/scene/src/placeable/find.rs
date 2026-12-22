//! Placeable-XML zur i3d finden.
//!
//! Reihenfolge: (1) XML im Ordner der i3d, deren `<base><filename>` auf diese i3d zeigt; (2) XML im Ordner mit
//! (fast) gleichem Namen wie die i3d; (3) `storeItem` der `modDesc.xml`, dessen XML auf die i3d zeigt.
//! Der Ordner der i3d gewinnt, weil der Nutzer dort die gerade bearbeitete Datei erwartet.

use std::path::{Path, PathBuf};

use i3dxml::Document;

/// Herkunft der Zuordnung.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XmlSource {
    /// Im Ordner der i3d, `<base><filename>` zeigt auf die i3d.
    Base,
    /// Im Ordner der i3d, ähnlicher Dateiname.
    SimilarName,
    /// Über `modDesc.xml` → `storeItem`.
    ModDesc,
    /// Vom Nutzer gewählt.
    User,
    /// Neu angelegt.
    Created,
}

impl XmlSource {
    pub fn label(self) -> &'static str {
        match self {
            XmlSource::Base => "automatisch (verweist auf die i3d)",
            XmlSource::SimilarName => "automatisch (ähnlicher Name)",
            XmlSource::ModDesc => "aus der modDesc.xml",
            XmlSource::User => "manuell gewählt",
            XmlSource::Created => "neu angelegt",
        }
    }
}

const MAX_XML: u64 = 8 << 20;

fn parse_placeable(path: &Path) -> Option<Document> {
    if std::fs::metadata(path).ok()?.len() > MAX_XML {
        return None;
    }
    let doc = Document::from_xml_bytes(&std::fs::read(path).ok()?).ok()?;
    (doc.tag(doc.root()) == "placeable").then_some(doc)
}

fn base_filename(doc: &Document) -> Option<String> {
    let base = doc.find(doc.root(), "base")?;
    super::element_text(doc, doc.find(base, "filename")?)
}

fn same(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Zeigt `<base><filename>` der XML auf `i3d`? Relative Pfade gelten ab dem Mod-Ordner, ersatzweise ab
/// dem Ordner der XML. `$data`-Pfade zeigen ins Basegame und passen nie zu einer lokalen i3d.
fn points_to(doc: &Document, xml: &Path, i3d: &Path, mod_root: Option<&Path>) -> bool {
    let Some(f) = base_filename(doc) else { return false };
    if f.starts_with('$') {
        return false;
    }
    let f = f.replace('\\', "/");
    mod_root.into_iter().chain(xml.parent()).any(|dir| same(&dir.join(&f), i3d))
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != cb)).min(row[j] + 1).min(row[j + 1] + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// Ähnlichkeit zweier Dateinamen (0..1, 1 = gleich nach Normalisierung). Enthält ein Name den anderen
/// (`shed` ↔ `shed01`, `garage` ↔ `garagePlaceable`, mindestens vier Zeichen), gilt er als sehr ähnlich.
pub(crate) fn similarity(a: &str, b: &str) -> f32 {
    let (a, b) = (norm(a), norm(b));
    let len = a.chars().count().max(b.chars().count());
    if len == 0 {
        return 0.0;
    }
    let lev = 1.0 - levenshtein(&a, &b) as f32 / len as f32;
    let short = a.chars().count().min(b.chars().count());
    if short >= 4 && (a.contains(&b) || b.contains(&a)) {
        lev.max(MIN_SIMILARITY + 0.05 * lev)
    } else {
        lev
    }
}

/// Ab dieser Ähnlichkeit gilt ein Name als „sehr ähnlich“ (z. B. `shed.i3d` ↔ `shed01.xml`).
const MIN_SIMILARITY: f32 = 0.75;

fn mod_root(i3d: &Path) -> Option<PathBuf> {
    i3d.ancestors().skip(1).find(|p| p.join("modDesc.xml").is_file()).map(Path::to_path_buf)
}

/// Placeable-XML zur i3d suchen.
pub fn find_placeable_xml(i3d: &Path) -> Option<(PathBuf, XmlSource)> {
    let dir = i3d.parent()?;
    let stem = i3d.file_stem()?.to_string_lossy().to_string();
    let root = mod_root(i3d);
    let mut xmls: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml")))
        .filter(|p| !p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("modDesc.xml")))
        .collect();
    xmls.sort();
    let parsed: Vec<(PathBuf, Document)> = xmls.into_iter().filter_map(|p| parse_placeable(&p).map(|d| (p, d))).collect();
    // (1) verweist auf die i3d (bei mehreren: ähnlichster Name)
    let best = |list: Vec<&(PathBuf, Document)>| {
        list.into_iter()
            .map(|(p, _)| (similarity(&stem, &p.file_stem().unwrap_or_default().to_string_lossy()), p))
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(s, p)| (s, p.clone()))
    };
    let pointing: Vec<_> = parsed.iter().filter(|(p, d)| points_to(d, p, i3d, root.as_deref())).collect();
    if let Some((_, p)) = best(pointing) {
        return Some((p, XmlSource::Base));
    }
    // (2) ähnlicher Name (nur XMLs ohne eigenen, auf eine andere i3d zeigenden Verweis)
    let free: Vec<_> = parsed
        .iter()
        .filter(|(_, d)| base_filename(d).is_none_or(|f| f.starts_with('$') || !dir.join(f.replace('\\', "/")).is_file()))
        .collect();
    if let Some((s, p)) = best(free) {
        if s >= MIN_SIMILARITY {
            return Some((p, XmlSource::SimilarName));
        }
    }
    // (3) modDesc → storeItems
    let root = root?;
    let desc = Document::from_xml_bytes(&std::fs::read(root.join("modDesc.xml")).ok()?).ok()?;
    let items = desc.find(desc.root(), "storeItems")?;
    for item in desc.children(items).filter(|&c| desc.tag(c) == "storeItem") {
        let Some(f) = desc.get(item, "xmlFilename") else { continue };
        let xml = root.join(f.replace('\\', "/"));
        if let Some(d) = parse_placeable(&xml) {
            if points_to(&d, &xml, i3d, Some(&root)) {
                return Some((xml, XmlSource::ModDesc));
            }
        }
    }
    None
}

/// Wert für `<base><filename>` einer neuen XML: Pfad der i3d relativ zum Mod-Ordner, sonst nur der Dateiname.
pub fn i3d_reference(i3d: &Path) -> String {
    let name = i3d.file_name().unwrap_or_default().to_string_lossy().to_string();
    match mod_root(i3d) {
        Some(root) => i3d.strip_prefix(&root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or(name),
        None => name,
    }
}
