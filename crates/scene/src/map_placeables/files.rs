//! Die XML-Dateien der Map, die zu den Placeables gehören: suchen, laden, bearbeiten (gemeinsamer Undo-Verlauf), speichern.

use std::path::{Path, PathBuf};

use i3dxml::Document;

use super::err;
use crate::document::MapDocument;
use crate::paths::{contains, mod_root, same_file};
use crate::xml_files::{file_key, XmlFile};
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
    fn root_tag(self) -> &'static str {
        match self {
            MapFile::Placeables => "placeables",
            MapFile::Map => "map",
            MapFile::ModDesc => "modDesc",
        }
    }
}

#[derive(Default)]
pub(crate) struct MapFiles {
    placeables: Option<XmlFile>,
    map: Option<XmlFile>,
    /// i3d, zu der gesucht wurde.
    searched: Option<PathBuf>,
    /// Gefundene, aber nicht lesbare Dateien.
    pub errors: Vec<String>,
}

impl MapFiles {
    /// Ohne die `modDesc.xml`: die gehört zu [`crate::mod_data`].
    pub fn iter(&self) -> impl Iterator<Item = &XmlFile> {
        self.placeables.iter().chain(&self.map)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut XmlFile> {
        self.placeables.iter_mut().chain(&mut self.map)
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
        match kind {
            MapFile::Placeables => self.map_files.placeables.as_ref(),
            MapFile::Map => self.map_files.map.as_ref(),
            MapFile::ModDesc => self.mod_data().map(|m| m.desc()),
        }
    }

    /// Liegt die Datei im Spielordner? Dort wird nie geschrieben.
    pub fn is_read_only(&self, file: &XmlFile) -> bool {
        self.path_config().is_protected(&file.path)
    }

    /// Ordner, ab dem relative Pfade in den XMLs gelten.
    pub(super) fn mod_dir(&self) -> PathBuf {
        self.path().and_then(crate::asset_catalog::project_dir).unwrap_or_default()
    }

    /// Sucht und lädt Map-XML, `modDesc.xml` und `placeables.xml` der Map. Erneut erst, wenn die i3d in einem anderen
    /// Ordner liegt und nichts ungespeichert ist.
    pub fn load_map_files(&mut self) {
        let Some(i3d) = self.path().map(Path::to_path_buf) else { return };
        let moved = self.map_files.searched.as_ref().is_none_or(|old| old.parent() != i3d.parent());
        if !moved || self.map_files.iter().any(|f| f.dirty) {
            return;
        }
        for file in [self.map_files.placeables.take(), self.map_files.map.take()].into_iter().flatten() {
            self.drop_xml_history(&file_key(&file.path));
        }
        self.map_files = MapFiles { searched: Some(i3d.clone()), ..Default::default() };
        let paths = self.path_config().clone();
        // Dieselbe modDesc.xml wie im Fenster „Mod-Daten“; dessen ungespeicherter Stand bleibt
        if self.mod_data().is_none_or(|m| Some(m.root()) != mod_root(&i3d).as_deref()) && !self.xml_files_dirty() {
            if let Err(e) = self.open_mod_data() {
                self.map_files.errors.push(e.to_string());
            }
        }
        let map_xml = find_map_xml(&i3d, &paths);
        if let Some(path) = &map_xml {
            self.try_open(MapFile::Map, path);
        }
        let beside = map_xml.iter().map(PathBuf::as_path).chain([i3d.as_path()]).filter_map(Path::parent);
        let candidates = beside.flat_map(|d| [d.join("config/placeables.xml"), d.join("placeables.xml")]);
        let named = self.registered_placeables().filter(|p| p.is_file());
        if let Some(path) = named.or_else(|| candidates.into_iter().find(|p| p.is_file())) {
            self.try_open(MapFile::Placeables, &path);
        }
    }

    fn try_open(&mut self, kind: MapFile, path: &Path) {
        if let Err(e) = self.open_map_file(kind, path) {
            self.map_files.errors.push(e.to_string());
        }
    }

    /// `placeables.xml` oder Map-XML laden und zuordnen. Undo-Schritte für die vorherige Datei verfallen.
    pub fn open_map_file(&mut self, kind: MapFile, path: &Path) -> Result<()> {
        // Erst suchen, sonst ersetzte die spätere Suche die hier gewählte Datei
        self.load_map_files();
        let file = XmlFile::load(path)?;
        let tag = file.doc.tag(file.doc.root());
        if tag != kind.root_tag() {
            return Err(SceneError::Invalid(format!("{}: <{}> erwartet, <{tag}> gefunden", path.display(), kind.root_tag())));
        }
        self.set_map_file(kind, file)
    }

    fn set_map_file(&mut self, kind: MapFile, file: XmlFile) -> Result<()> {
        let slot = match kind {
            MapFile::Placeables => &mut self.map_files.placeables,
            MapFile::Map => &mut self.map_files.map,
            MapFile::ModDesc => return Err(err("Die modDesc.xml gehört zum Mod der i3d")),
        };
        if let Some(old) = slot.as_ref().filter(|f| f.dirty) {
            return Err(err(format!("{} hat ungespeicherte Änderungen. Bitte zuerst die Map speichern", old.path.display())));
        }
        if let Some(old) = slot.replace(file) {
            self.drop_xml_history(&file_key(&old.path));
        }
        self.revision += 1;
        Ok(())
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
        if old.is_some_and(|f| !self.is_read_only(f)) {
            return Err(err("Die Map hat schon eine placeables.xml"));
        }
        let beside = self.map_file(MapFile::Map).filter(|f| !self.is_read_only(f)).map_or(i3d, |f| &f.path);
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
        self.set_map_file(MapFile::Placeables, XmlFile::new(&path, doc))?;
        if self.placeables_registered() == Some(false) {
            self.register_placeables()?;
        }
        Ok(path)
    }

    /// Datei bearbeiten (ein Undo-Schritt bzw. Teil der offenen Transaktion). Bei einem Fehler bleibt sie unverändert.
    pub(super) fn edit_map_file<T>(&mut self, label: &str, kind: MapFile, f: impl FnOnce(&mut Document) -> Result<T>) -> Result<T> {
        let path = self.map_file(kind).map(|f| f.path.clone()).ok_or_else(|| match kind {
            MapFile::Placeables => err("Die Map hat noch keine placeables.xml"),
            MapFile::Map => err("Keine Map-XML gefunden, deren <filename> auf diese i3d zeigt"),
            MapFile::ModDesc => err("Keine modDesc.xml gefunden"),
        })?;
        self.edit_xml_file(&path, label, None, f)
    }

    /// Pfad für die XML: `$data/…` oder relativ zum Mod-Ordner, andere Dateien findet das Spiel nicht.
    pub(super) fn game_filename(&self, file: &Path) -> Option<String> {
        let root = self.mod_dir();
        let inside = |dir: &Path| !dir.as_os_str().is_empty() && contains(dir, file);
        (inside(&self.path_config().data_dir) || inside(&root)).then(|| self.path_config().to_i3d_filename(&root, file))
    }
}
