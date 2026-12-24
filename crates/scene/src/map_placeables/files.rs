//! Die XML-Dateien der Map, die zu den Placeables gehören: suchen, laden, bearbeiten (gemeinsamer Undo-Verlauf), speichern.

use std::path::{Path, PathBuf};

use i3dxml::Document;

use super::err;
use crate::document::MapDocument;
use crate::history::{XmlDelta, XmlTarget};
use crate::paths::{contains, mod_root, same_file};
use crate::{PathConfig, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MapFile {
    /// `placeables.xml` mit den Platzierungen.
    Placeables,
    /// Map-XML (`<map>` mit `<filename>`), enthält die Baugrenze.
    Map,
    /// `modDesc.xml`, nennt Map-XML und `placeables.xml`.
    ModDesc,
}

impl MapFile {
    pub const ALL: [MapFile; 3] = [MapFile::Placeables, MapFile::Map, MapFile::ModDesc];

    fn root_tag(self) -> &'static str {
        match self {
            MapFile::Placeables => "placeables",
            MapFile::Map => "map",
            MapFile::ModDesc => "modDesc",
        }
    }
}

/// Eine geladene XML-Datei, verlustfrei.
pub struct XmlFile {
    pub path: PathBuf,
    pub(crate) doc: Document,
    pub dirty: bool,
    /// Liegt im Spielordner und wird nie beschrieben.
    pub read_only: bool,
}

impl XmlFile {
    pub fn doc(&self) -> &Document {
        &self.doc
    }
}

#[derive(Default)]
pub(crate) struct MapFiles {
    files: [Option<XmlFile>; 3],
    searched: bool,
    /// Gefundene, aber nicht lesbare Dateien.
    pub errors: Vec<String>,
}

impl MapFiles {
    pub fn get(&self, kind: MapFile) -> Option<&XmlFile> {
        self.files[kind as usize].as_ref()
    }

    pub fn get_mut(&mut self, kind: MapFile) -> Option<&mut XmlFile> {
        self.files[kind as usize].as_mut()
    }

    pub fn is_dirty(&self) -> bool {
        self.files.iter().flatten().any(|f| f.dirty)
    }
}

const EMPTY: &str = "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"no\"?>\n<placeables version=\"2\">\n</placeables>\n";

/// Datei zu einem Pfad aus einer XML des Mods `root`: `$data/…`, `$moddir$Mod/…`, absolut, sonst ab dem Mod-Ordner.
/// `data/…` ohne `$` meint im Basegame ebenfalls das Spiel.
pub(super) fn resolve(paths: &PathConfig, root: &Path, name: &str) -> PathBuf {
    if let Some(rest) = name.strip_prefix("$moddir$") {
        return root.parent().unwrap_or(root).join(rest);
    }
    let file = paths.resolve(root, name);
    match name.strip_prefix("data/") {
        Some(rest) if !file.exists() => paths.data_dir.join(rest),
        _ => file,
    }
}

fn read(path: &Path, tag: &str) -> Option<Document> {
    let small = std::fs::metadata(path).is_ok_and(|m| m.len() < 4_000_000);
    let doc = small.then(|| crate::document::load_xml(path).ok()).flatten()?;
    (doc.tag(doc.root()) == tag).then_some(doc)
}

/// Map-XML, deren `<filename>` auf die i3d zeigt: im Ordner der i3d oder bis zu zwei Ebenen darüber.
fn find_map_xml(i3d: &Path, paths: &PathConfig) -> Option<PathBuf> {
    i3d.ancestors().skip(1).take(3).find_map(|dir| {
        let mut list: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.filter_map(|e| Some(e.ok()?.path())).collect();
        list.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml")));
        list.sort();
        list.into_iter().find(|p| {
            let Some(doc) = read(p, "map") else { return false };
            let root = mod_root(p).unwrap_or_else(|| dir.to_path_buf());
            let name = doc.find(doc.root(), "filename").and_then(|n| doc.element_text(n));
            name.is_some_and(|n| same_file(&resolve(paths, &root, n.trim()), i3d))
        })
    })
}

impl MapDocument {
    /// Geladene Datei. Vorher [`load_map_files`](Self::load_map_files) aufrufen.
    pub fn map_file(&self, kind: MapFile) -> Option<&XmlFile> {
        self.map_files.get(kind)
    }

    /// Ordner, ab dem relative Pfade in den XMLs gelten.
    pub(super) fn mod_dir(&self) -> PathBuf {
        self.path().and_then(crate::asset_catalog::project_dir).unwrap_or_default()
    }

    /// Sucht und lädt Map-XML, `modDesc.xml` und `placeables.xml` der Map (nur beim ersten Aufruf).
    pub fn load_map_files(&mut self) {
        let Some(i3d) = self.path().map(Path::to_path_buf) else { return };
        if std::mem::replace(&mut self.map_files.searched, true) {
            return;
        }
        let paths = self.path_config().clone();
        let map_xml = find_map_xml(&i3d, &paths);
        let desc = mod_root(&i3d).map(|r| r.join("modDesc.xml"));
        for (kind, path) in [(MapFile::Map, map_xml.clone()), (MapFile::ModDesc, desc)] {
            if let Some(path) = path {
                if let Err(e) = self.open_map_file(kind, &path) {
                    self.map_files.errors.push(e.to_string());
                }
            }
        }
        let beside = map_xml.iter().map(PathBuf::as_path).chain([i3d.as_path()]).filter_map(Path::parent);
        let candidates = beside.flat_map(|d| [d.join("config/placeables.xml"), d.join("placeables.xml")]);
        let named = self.registered_placeables().filter(|p| p.is_file());
        if let Some(path) = named.or_else(|| candidates.into_iter().find(|p| p.is_file())) {
            if let Err(e) = self.open_map_file(MapFile::Placeables, &path) {
                self.map_files.errors.push(e.to_string());
            }
        }
    }

    /// Datei laden und zuordnen. Undo-Schritte für die vorherige Datei verfallen.
    pub fn open_map_file(&mut self, kind: MapFile, path: &Path) -> Result<()> {
        let doc = crate::document::load_xml(path)?;
        if doc.tag(doc.root()) != kind.root_tag() {
            return Err(SceneError::Invalid(format!("{}: <{}> erwartet, <{}> gefunden", path.display(), kind.root_tag(), doc.tag(doc.root()))));
        }
        self.set_map_file(kind, path, doc, false);
        Ok(())
    }

    fn set_map_file(&mut self, kind: MapFile, path: &Path, mut doc: Document, dirty: bool) {
        let unit = doc.detect_indent_unit().unwrap_or_else(|| "    ".into());
        doc.set_indent_unit(&unit);
        self.drop_xml_history(XmlTarget::Map(kind));
        let read_only = self.path_config().is_protected(path);
        self.map_files.files[kind as usize] = Some(XmlFile { path: path.to_path_buf(), doc, dirty, read_only });
        self.revision += 1;
    }

    /// `<map>` der modDesc zur geladenen Map-XML; nennt die modDesc nur eine Map, diese.
    fn mod_desc_map(&self) -> Option<crate::NodeId> {
        let d = &self.map_file(MapFile::ModDesc)?.doc;
        let maps: Vec<_> = d.children(d.find(d.root(), "maps")?).filter(|&n| d.tag(n) == "map").collect();
        let root = self.mod_dir();
        let own = self.map_file(MapFile::Map).map(|f| f.path.as_path());
        let config = |n| d.get(n, "configFilename").map(|c| resolve(self.path_config(), &root, &c));
        maps.iter().copied().find(|&n| own.is_some_and(|own| config(n).is_some_and(|c| same_file(&c, own)))).or_else(|| match maps[..] {
            [only] if own.is_none() => Some(only),
            _ => None,
        })
    }

    /// `placeables.xml` laut `modDesc.xml`.
    fn registered_placeables(&self) -> Option<PathBuf> {
        let name = self.map_file(MapFile::ModDesc)?.doc.get(self.mod_desc_map()?, "defaultPlaceablesXMLFilename")?.into_owned();
        (!name.trim().is_empty()).then(|| resolve(self.path_config(), &self.mod_dir(), &name))
    }

    /// Das Spiel findet die geladene `placeables.xml` nur über die `modDesc.xml`. `None`: nicht feststellbar.
    pub fn placeables_registered(&self) -> Option<bool> {
        self.mod_desc_map()?;
        let file = self.map_file(MapFile::Placeables)?;
        Some(self.registered_placeables().is_some_and(|p| same_file(&p, &file.path)))
    }

    /// Geladene `placeables.xml` in der `modDesc.xml` eintragen.
    pub fn register_placeables(&mut self) -> Result<()> {
        let path = self.map_file(MapFile::Placeables).map(|f| f.path.clone()).ok_or_else(|| err("Keine placeables.xml geladen"))?;
        let map = self.mod_desc_map().ok_or_else(|| err("Die modDesc.xml nennt diese Map nicht"))?;
        let name = self.path_config().to_i3d_filename(&self.mod_dir(), &path);
        self.edit_map_file("placeables.xml eintragen", MapFile::ModDesc, |d| {
            d.set(map, "defaultPlaceablesXMLFilename", &name);
            Ok(())
        })
    }

    /// Neue `placeables.xml` neben der Map-XML (geschrieben wird beim Speichern) samt Eintrag in der `modDesc.xml`. Eine
    /// geladene aus dem Spielordner wird mit ihrem Inhalt übernommen.
    pub fn create_placeables_file(&mut self) -> Result<PathBuf> {
        self.load_map_files();
        let i3d = self.path().ok_or_else(|| err("Bitte zuerst die Map speichern"))?;
        let old = self.map_file(MapFile::Placeables);
        if old.is_some_and(|f| !f.read_only) {
            return Err(err("Die Map hat schon eine placeables.xml"));
        }
        let beside = self.map_file(MapFile::Map).filter(|f| !f.read_only).map_or(i3d, |f| &f.path);
        let dir = beside.parent().unwrap_or(Path::new(""));
        let config = dir.join("config");
        let path = if config.is_dir() { config } else { dir.to_path_buf() }.join("placeables.xml");
        if self.path_config().is_protected(&path) {
            return Err(SceneError::ProtectedPath(path));
        }
        if path.exists() {
            return Err(err(format!("{} gibt es schon", path.display())));
        }
        let doc = old.map_or_else(|| Document::from_xml_bytes(EMPTY.as_bytes()).expect("gültig"), |f| f.doc.clone());
        self.set_map_file(MapFile::Placeables, &path, doc, true);
        if self.placeables_registered() == Some(false) {
            self.register_placeables()?;
        }
        Ok(path)
    }

    /// Datei bearbeiten (ein Undo-Schritt bzw. Teil der offenen Transaktion). Bei einem Fehler bleibt sie unverändert.
    pub(super) fn edit_map_file<T>(&mut self, label: &str, kind: MapFile, f: impl FnOnce(&mut Document) -> Result<T>) -> Result<T> {
        let file = self.map_files.get_mut(kind).ok_or_else(|| match kind {
            MapFile::Placeables => err("Die Map hat noch keine placeables.xml"),
            MapFile::Map => err("Keine Map-XML gefunden, deren <filename> auf diese i3d zeigt"),
            MapFile::ModDesc => err("Keine modDesc.xml gefunden"),
        })?;
        if file.read_only {
            return Err(SceneError::ProtectedPath(file.path.clone()));
        }
        let before = file.doc.clone();
        match f(&mut file.doc) {
            Ok(out) => {
                if file.doc.write() != before.write() {
                    file.dirty = true;
                    let after = Box::new(file.doc.clone());
                    self.record_xml_edit(label, XmlDelta { target: XmlTarget::Map(kind), before: Box::new(before), after });
                }
                Ok(out)
            }
            Err(e) => {
                file.doc = before;
                Err(e)
            }
        }
    }

    /// Geänderte Dateien schreiben, gibt ihre Pfade zurück.
    pub fn save_map_files(&mut self) -> Result<Vec<PathBuf>> {
        let paths = self.path_config().clone();
        let mut saved = Vec::new();
        for file in self.map_files.files.iter_mut().flatten().filter(|f| f.dirty) {
            crate::document::save_xml(&file.doc, &file.path, &paths)?;
            file.dirty = false;
            saved.push(file.path.clone());
        }
        Ok(saved)
    }

    /// Pfad für die XML: `$data/…` oder relativ zum Mod-Ordner, andere Dateien findet das Spiel nicht.
    pub(super) fn game_filename(&self, file: &Path) -> Option<String> {
        let root = self.mod_dir();
        let inside = |dir: &Path| !dir.as_os_str().is_empty() && contains(dir, file);
        (inside(&self.path_config().data_dir) || inside(&root)).then(|| self.path_config().to_i3d_filename(&root, file))
    }
}
