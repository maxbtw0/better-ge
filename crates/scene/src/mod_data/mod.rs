//! Mod-Daten (`modDesc.xml`) samt den Shop-XMLs des Mods, zu dem die offene i3d gehört.
//!
//! Die XMLs hängen wie die Placeable-XML an der [`MapDocument`]: Änderungen liegen im gemeinsamen Undo-Verlauf
//! und werden mit der Map gespeichert ([`MapDocument::save_mod_data`]). Ist eine Shop-XML zugleich die Placeable-XML
//! des Placeable Toolkit, gibt es nur diesen einen Stand: Bearbeitungen gehen dann dorthin.
//!
//! Geschrieben werden nur geänderte Dateien. Was der Editor nicht kennt (Elemente, Kommentare, CDATA, Einrückung,
//! Zeilenenden, Kodierung), bleibt byte-genau stehen.

pub mod check;
mod fields;
pub mod pack;
pub mod report;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use i3dxml::Document;

use crate::history::ModDelta;
use crate::paths::{key, lexical, mod_root, same_file};
use crate::{MapDocument, SceneError};

pub use fields::{
    attribute, child_text, localized, set_attribute, set_child_text, set_localized, set_multiplayer, L10n, ModMap, StoreData, StoreItem, LANGUAGES, MAP_FILES,
};

type Result<T> = std::result::Result<T, SceneError>;

/// XML-Dokument, wie es die Bearbeitungsfunktionen bekommen.
pub type Xml = Document;

/// Eine XML des Mods.
#[derive(Clone)]
struct ModXml {
    path: PathBuf,
    doc: Document,
    /// Inhalt der Datei beim letzten Lesen oder Schreiben. Weicht die Datei davon ab, hat sie ein anderes Programm geändert.
    disk: Vec<u8>,
    dirty: bool,
}

fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| SceneError::Io { path: path.to_path_buf(), source: e })
}

fn bytes_of(doc: &Document, path: &Path) -> Result<Vec<u8>> {
    doc.to_bytes().map_err(|e| SceneError::Invalid(format!("{}: {e}", path.display())))
}

impl ModXml {
    fn load(path: &Path) -> Result<ModXml> {
        let disk = read_bytes(path)?;
        let mut doc = Document::from_xml_bytes(&disk).map_err(|e| SceneError::Invalid(format!("{}: {e}", path.display())))?;
        let unit = doc.detect_indent_unit().unwrap_or_else(|| "    ".into());
        doc.set_indent_unit(&unit);
        Ok(ModXml { path: path.to_path_buf(), doc, disk, dirty: false })
    }

    fn set_doc(&mut self, doc: Document) {
        self.dirty = doc.to_bytes().map_or(true, |b| b != self.disk);
        self.doc = doc;
    }

    fn changed_on_disk(&self) -> bool {
        std::fs::read(&self.path).map_or(true, |b| b != self.disk)
    }
}

/// Der offene Mod: `modDesc.xml` und die XMLs seiner Shop-Einträge.
pub struct ModData {
    root: PathBuf,
    files: BTreeMap<String, ModXml>,
}

fn file_key(path: &Path) -> String {
    key(&lexical(&std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())))
}

impl ModData {
    /// Mod-Ordner (enthält die `modDesc.xml`).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Ordnername = Name, unter dem das Spiel den Mod kennt.
    pub fn name(&self) -> String {
        self.root.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    pub fn desc_path(&self) -> PathBuf {
        self.root.join("modDesc.xml")
    }

    /// Verweis aus einer Mod-XML als Datei. `None` bei `$data/…` und anderen Platzhaltern.
    pub fn file(&self, reference: &str) -> Option<PathBuf> {
        let r = reference.trim();
        (!r.is_empty() && !r.starts_with('$')).then(|| lexical(&self.root.join(r.replace('\\', "/"))))
    }

    /// Verweis für eine Datei im Mod-Ordner (mit `/`), `None` außerhalb.
    pub fn reference(&self, file: &Path) -> Option<String> {
        crate::paths::relative_within(&self.root, &self.root, file).filter(|r| !r.is_empty())
    }
}

/// Vom Editor geladene, noch nicht gespeicherte Fassung einer Datei (für Prüfungen ohne Speichern).
pub type Unsaved = Vec<(PathBuf, Document)>;

impl MapDocument {
    pub fn mod_data(&self) -> Option<&ModData> {
        self.mod_data.as_ref()
    }

    /// `modDesc.xml` zur offenen i3d (aufwärts suchen) und alle Shop-XMLs laden. `Ok(false)` ohne Mod. Meldungen
    /// nennen unlesbare Shop-XMLs. Ungespeicherte Änderungen des bisherigen Standes gehen verloren.
    pub fn open_mod_data(&mut self) -> Result<(bool, Vec<String>)> {
        self.drop_mod_history(None);
        self.mod_data = None;
        self.revision += 1;
        let Some(root) = self.path().and_then(mod_root) else { return Ok((false, Vec::new())) };
        let desc = root.join("modDesc.xml");
        let x = ModXml::load(&desc)?;
        if x.doc.tag(x.doc.root()) != "modDesc" {
            return Err(SceneError::Invalid(format!("{}: keine modDesc.xml (Wurzel <{}>)", desc.display(), x.doc.tag(x.doc.root()))));
        }
        self.mod_data = Some(ModData { root, files: BTreeMap::from([(file_key(&desc), x)]) });
        Ok((true, self.load_store_xmls()))
    }

    /// Noch nicht geladene Shop-XMLs lesen (nach dem Öffnen, neuen Einträgen und Undo). Gibt Fehler beim Lesen zurück.
    pub fn load_store_xmls(&mut self) -> Vec<String> {
        let Some(m) = &self.mod_data else { return Vec::new() };
        let mut errors = Vec::new();
        let missing: Vec<PathBuf> = self
            .store_items()
            .into_iter()
            .filter_map(|i| i.path)
            .filter(|p| self.mod_xml(p).is_none() && p.is_file() && !m.files.contains_key(&file_key(p)))
            .collect();
        for p in missing {
            match ModXml::load(&p) {
                Ok(x) => {
                    self.mod_data.as_mut().expect("geprüft").files.insert(file_key(&p), x);
                }
                Err(e) => errors.push(e.to_string()),
            }
        }
        errors
    }

    fn is_placeable_file(&self, path: &Path) -> bool {
        self.placeable.as_ref().is_some_and(|p| file_key(&p.path) == file_key(path))
    }

    /// Aktueller Stand der `modDesc.xml`.
    pub fn mod_desc(&self) -> Option<&Document> {
        let m = self.mod_data.as_ref()?;
        self.mod_xml(&m.desc_path())
    }

    /// Aktueller Stand einer geladenen XML des Mods.
    pub fn mod_xml(&self, path: &Path) -> Option<&Document> {
        let m = self.mod_data.as_ref()?;
        if self.is_placeable_file(path) {
            return self.placeable.as_ref().map(|p| p.doc());
        }
        m.files.get(&file_key(path)).map(|x| &x.doc)
    }

    /// XML des Mods bearbeiten (ein Undo-Schritt bzw. Teil der offenen Transaktion). Bei einem Fehler bleibt sie
    /// unverändert. Aufeinanderfolgende Bearbeitungen mit demselben `merge` (Tippen in einem Feld) sind ein Schritt.
    pub fn edit_mod_xml<T>(&mut self, path: &Path, label: &str, merge: Option<u64>, f: impl FnOnce(&mut Document) -> Result<T>) -> Result<T> {
        let unknown = || SceneError::Invalid(format!("{} gehört nicht zum offenen Mod", path.display()));
        let key = file_key(path);
        let before = self.mod_xml(path).ok_or_else(unknown)?.clone();
        let mut after = before.clone();
        let out = f(&mut after)?;
        if after.write() == before.write() {
            return Ok(out);
        }
        self.put_mod_doc(&key, after.clone());
        self.record_mod_edit(label, merge, ModDelta { file: key, before: Box::new(before), after: Box::new(after) });
        Ok(out)
    }

    pub fn edit_mod_desc<T>(&mut self, label: &str, merge: Option<u64>, f: impl FnOnce(&mut Document) -> Result<T>) -> Result<T> {
        let path = self.mod_data.as_ref().ok_or_else(|| SceneError::Invalid("Die I3D gehört zu keinem Mod".into()))?.desc_path();
        self.edit_mod_xml(&path, label, merge, f)
    }

    pub(crate) fn put_mod_doc(&mut self, key: &str, doc: Document) {
        if let Some(p) = self.placeable.as_mut().filter(|p| file_key(&p.path) == key) {
            p.doc = doc;
            p.dirty = true;
        } else if let Some(x) = self.mod_data.as_mut().and_then(|m| m.files.get_mut(key)) {
            x.set_doc(doc);
        }
    }

    /// Ungespeicherte Änderungen an `modDesc.xml` oder Shop-XMLs.
    pub fn mod_data_dirty(&self) -> bool {
        self.mod_data.as_ref().is_some_and(|m| m.files.values().any(|x| x.dirty))
    }

    /// Ungespeicherte Fassungen, dazu die der Placeable-XML.
    pub fn unsaved_mod_xmls(&self) -> Unsaved {
        let files = self.mod_data.iter().flat_map(|m| m.files.values()).filter(|x| x.dirty).map(|x| (x.path.clone(), x.doc.clone()));
        let placeable = self.placeable.iter().filter(|p| p.is_dirty()).map(|p| (p.path.clone(), p.doc().clone()));
        files.chain(placeable).collect()
    }

    /// Geänderte XMLs schreiben. Hat ein anderes Programm eine davon inzwischen verändert, wird nichts geschrieben.
    pub fn save_mod_data(&mut self) -> Result<Vec<PathBuf>> {
        let Some(m) = &self.mod_data else { return Ok(Vec::new()) };
        if let Some(x) = m.files.values().find(|x| x.dirty && x.changed_on_disk()) {
            return Err(SceneError::Invalid(format!(
                "{} wurde außerhalb von Better GE geändert. Im Fenster „Mod-Daten“ entscheiden, welcher Stand gilt.",
                x.path.display()
            )));
        }
        let mut saved = Vec::new();
        let paths = self.path_config().clone();
        for x in self.mod_data.as_mut().expect("geprüft").files.values_mut().filter(|x| x.dirty) {
            crate::document::save_xml(&x.doc, &x.path, &paths)?;
            x.disk = bytes_of(&x.doc, &x.path)?;
            x.dirty = false;
            saved.push(x.path.clone());
        }
        Ok(saved)
    }

    /// Dateien, die ein anderes Programm geändert hat, neu lesen. Zurück kommen die, zu denen es hier ungespeicherte
    /// Änderungen gibt: sie bleiben unangetastet, der Nutzer entscheidet ([`resolve_mod_conflict`](Self::resolve_mod_conflict)).
    pub fn refresh_mod_data(&mut self) -> Vec<PathBuf> {
        let Some(m) = &self.mod_data else { return Vec::new() };
        let changed: Vec<(PathBuf, bool)> =
            m.files.values().filter(|x| !self.is_placeable_file(&x.path) && x.path.is_file() && x.changed_on_disk()).map(|x| (x.path.clone(), x.dirty)).collect();
        let mut conflicts = Vec::new();
        for (p, dirty) in changed {
            // unlesbar, z. B. während das andere Programm schreibt: beim nächsten Mal
            if dirty || self.resolve_mod_conflict(&p, true).is_err() {
                conflicts.push(p);
            }
        }
        conflicts
    }

    /// Stand der Datei übernehmen (`from_disk`, verwirft eigene Änderungen und deren Undo-Schritte) oder den eigenen
    /// Stand behalten, der beim nächsten Speichern die Datei ersetzt.
    pub fn resolve_mod_conflict(&mut self, path: &Path, from_disk: bool) -> Result<()> {
        let key = file_key(path);
        let Some(x) = self.mod_data.as_mut().and_then(|m| m.files.get_mut(&key)) else { return Ok(()) };
        if from_disk {
            *x = ModXml::load(&x.path)?;
            self.drop_mod_history(Some(&key));
            self.revision += 1;
        } else {
            x.disk = read_bytes(&x.path)?;
            x.set_doc(x.doc.clone());
        }
        Ok(())
    }

    /// Ist die Datei zugleich Shop-XML des Mods, übernimmt die neue Placeable-XML deren ungespeicherten Stand.
    pub(crate) fn placeable_takes_mod_xml(&mut self, x: &mut crate::PlaceableXml) {
        let key = file_key(&x.path);
        let Some(m) = &mut self.mod_data else { return };
        if let Some(own) = m.files.remove(&key).filter(|o| o.dirty) {
            x.doc = own.doc;
            x.dirty = true;
        }
    }

    /// Gegenrichtung: Eine abgelöste Placeable-XML mit Änderungen bleibt als Shop-XML des Mods offen.
    pub(crate) fn mod_keeps_placeable(&mut self, x: &crate::PlaceableXml) {
        let used = self.store_items().iter().any(|i| i.path.as_deref().is_some_and(|p| same_file(p, &x.path)));
        let Some(m) = self.mod_data.as_mut().filter(|_| used && x.is_dirty()) else { return };
        if let Ok(mut own) = ModXml::load(&x.path) {
            own.set_doc(x.doc().clone());
            m.files.insert(file_key(&x.path), own);
        }
    }
}

#[cfg(test)]
mod tests;
