//! XML-Dateien neben der i3d: `modDesc.xml` und Shop-XMLs ([`crate::mod_data`]), `placeables.xml` und Map-XML
//! ([`crate::map_placeables`]), Gebäude-XML ([`crate::placeable`]). Jede Datei hat im Dokument genau einen Stand, egal
//! welches Fenster sie bearbeitet. Undo-Schritte, Speichern und Konflikte mit anderen Programmen laufen über ihren Pfad.

use std::path::{Path, PathBuf};

use i3dxml::Document;

use crate::history::XmlDelta;
use crate::paths::{key, lexical};
use crate::{MapDocument, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Eine geladene XML-Datei, verlustfrei.
#[derive(Clone)]
pub struct XmlFile {
    pub path: PathBuf,
    pub(crate) doc: Document,
    /// Inhalt der Datei beim letzten Lesen oder Schreiben, `None` = noch nicht angelegt. Weicht die Datei davon ab, hat
    /// sie ein anderes Programm geändert.
    pub(crate) disk: Option<Vec<u8>>,
    pub dirty: bool,
    /// Außerhalb geändert, während es hier ungespeicherte Änderungen gibt.
    conflict: bool,
}

/// Schlüssel einer Datei, unabhängig von der Schreibweise des Pfads.
pub(crate) fn file_key(path: &Path) -> String {
    key(&lexical(&std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())))
}

fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| SceneError::Io { path: path.to_path_buf(), source: e })
}

impl XmlFile {
    pub(crate) fn load(path: &Path) -> Result<XmlFile> {
        let disk = read_bytes(path)?;
        let doc = Document::from_xml_bytes(&disk).map_err(|e| SceneError::Invalid(format!("{}: {e}", path.display())))?;
        let mut file = XmlFile::new(path, doc);
        (file.disk, file.dirty) = (Some(disk), false);
        Ok(file)
    }

    /// Noch nicht geschriebene Datei.
    pub(crate) fn new(path: &Path, mut doc: Document) -> XmlFile {
        let unit = doc.detect_indent_unit().unwrap_or_else(|| "    ".into());
        doc.set_indent_unit(&unit);
        XmlFile { path: path.to_path_buf(), doc, disk: None, dirty: true, conflict: false }
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    pub(crate) fn set_doc(&mut self, doc: Document) {
        self.dirty = doc.to_bytes().map_or(true, |b| self.disk.as_ref() != Some(&b));
        self.doc = doc;
    }

    pub(crate) fn changed_on_disk(&self) -> bool {
        match &self.disk {
            Some(disk) => std::fs::read(&self.path).map_or(true, |b| b != *disk),
            None => self.path.exists(),
        }
    }
}

impl MapDocument {
    fn xml_files(&self) -> impl Iterator<Item = &XmlFile> {
        self.map_files.iter().chain(self.mod_data.iter().flat_map(|m| m.files.values()))
    }

    fn xml_files_mut(&mut self) -> impl Iterator<Item = &mut XmlFile> {
        self.map_files.iter_mut().chain(self.mod_data.iter_mut().flat_map(|m| m.files.values_mut()))
    }

    pub(crate) fn is_placeable_file(&self, key: &str) -> bool {
        self.placeable.as_ref().is_some_and(|p| file_key(&p.path) == key)
    }

    /// Aktueller Stand einer geladenen XML.
    pub(crate) fn xml_doc(&self, key: &str) -> Option<&Document> {
        if self.is_placeable_file(key) {
            return self.placeable.as_ref().map(|p| p.doc());
        }
        self.xml_files().find(|f| file_key(&f.path) == key).map(|f| &f.doc)
    }

    /// XML bearbeiten (ein Undo-Schritt bzw. Teil der offenen Transaktion). Bei einem Fehler bleibt sie unverändert.
    /// Aufeinanderfolgende Bearbeitungen mit demselben `merge` (Tippen in einem Feld) sind ein Schritt.
    pub(crate) fn edit_xml_file<T>(&mut self, path: &Path, label: &str, merge: Option<u64>, f: impl FnOnce(&mut Document) -> Result<T>) -> Result<T> {
        let key = file_key(path);
        let unknown = || SceneError::Invalid(format!("{} ist nicht geöffnet", path.display()));
        let before = self.xml_doc(&key).ok_or_else(unknown)?.clone();
        let mut after = before.clone();
        let out = f(&mut after)?;
        if after.write() == before.write() {
            return Ok(out);
        }
        if self.path_config().is_protected(path) {
            return Err(SceneError::ProtectedPath(path.to_path_buf()));
        }
        self.put_xml_doc(&key, after.clone());
        self.record_xml_edit(label, merge, XmlDelta { file: key, before: Box::new(before), after: Box::new(after) });
        Ok(out)
    }

    pub(crate) fn put_xml_doc(&mut self, key: &str, doc: Document) {
        if let Some(p) = self.placeable.as_mut().filter(|p| file_key(&p.path) == key) {
            p.doc = doc;
            p.dirty = true;
        } else if let Some(x) = self.xml_files_mut().find(|f| file_key(&f.path) == key) {
            x.set_doc(doc);
        }
    }

    /// Ungespeicherte Änderungen an `modDesc.xml`, Shop-XMLs, `placeables.xml` oder Map-XML.
    pub fn xml_files_dirty(&self) -> bool {
        self.xml_files().any(|x| x.dirty)
    }

    /// Ungespeicherte Fassungen, dazu die der Placeable-XML.
    pub fn unsaved_xml_files(&self) -> crate::mod_data::Unsaved {
        let files = self.xml_files().filter(|x| x.dirty).map(|x| (x.path.clone(), x.doc.clone()));
        let placeable = self.placeable.iter().filter(|p| p.is_dirty()).map(|p| (p.path.clone(), p.doc().clone()));
        files.chain(placeable).collect()
    }

    /// Geänderte XMLs schreiben. Hat ein anderes Programm eine davon inzwischen verändert, wird nichts geschrieben. Was
    /// nicht geschrieben werden konnte, bleibt als ungespeichert vermerkt.
    pub fn save_xml_files(&mut self) -> Result<Vec<PathBuf>> {
        if let Some(x) = self.xml_files().find(|x| x.dirty && x.changed_on_disk()) {
            return Err(SceneError::Invalid(format!(
                "{} wurde außerhalb von Better GE geändert. Im Fenster „Mod-Daten“ oder „Placeables der Map“ entscheiden, welcher Stand gilt.",
                x.path.display()
            )));
        }
        let mut saved = Vec::new();
        let paths = self.path_config().clone();
        for x in self.xml_files_mut().filter(|x| x.dirty) {
            crate::document::save_xml(&x.doc, &x.path, &paths)?;
            x.disk = Some(x.doc.to_bytes().map_err(|e| SceneError::Invalid(format!("{}: {e}", x.path.display())))?);
            (x.dirty, x.conflict) = (false, false);
            saved.push(x.path.clone());
        }
        Ok(saved)
    }

    /// Dateien, die ein anderes Programm geändert hat, neu lesen. Zurück kommen die, zu denen es hier ungespeicherte
    /// Änderungen gibt: sie bleiben unangetastet, der Nutzer entscheidet ([`resolve_xml_conflict`](Self::resolve_xml_conflict)).
    pub fn refresh_xml_files(&mut self) -> Vec<PathBuf> {
        let changed: Vec<(PathBuf, bool)> = self
            .xml_files()
            .filter(|x| !self.is_placeable_file(&file_key(&x.path)) && x.path.is_file() && x.changed_on_disk())
            .map(|x| (x.path.clone(), x.dirty))
            .collect();
        for (p, dirty) in changed {
            // unlesbar, z. B. während das andere Programm schreibt: beim nächsten Mal
            if dirty || self.resolve_xml_conflict(&p, true).is_err() {
                self.xml_files_mut().filter(|f| f.path == p).for_each(|f| f.conflict = true);
            }
        }
        self.xml_conflicts()
    }

    /// Offene Konflikte seit dem letzten [`refresh_xml_files`](Self::refresh_xml_files).
    pub fn xml_conflicts(&self) -> Vec<PathBuf> {
        self.xml_files().filter(|f| f.conflict).map(|f| f.path.clone()).collect()
    }

    /// Stand der Datei übernehmen (`from_disk`, verwirft eigene Änderungen und deren Undo-Schritte) oder den eigenen
    /// Stand behalten, der beim nächsten Speichern die Datei ersetzt.
    pub fn resolve_xml_conflict(&mut self, path: &Path, from_disk: bool) -> Result<()> {
        let key = file_key(path);
        let Some(x) = self.xml_files_mut().find(|f| file_key(&f.path) == key) else { return Ok(()) };
        if from_disk {
            *x = XmlFile::load(&x.path)?;
            self.drop_xml_history(&key);
            self.revision += 1;
        } else {
            x.disk = Some(read_bytes(&x.path)?);
            x.conflict = false;
            x.set_doc(x.doc.clone());
        }
        Ok(())
    }
}
