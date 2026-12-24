//! Mod-Daten (`modDesc.xml`) samt den Shop-XMLs des Mods, zu dem die offene i3d gehört.
//!
//! Die XMLs hängen wie die Placeable-XML an der [`MapDocument`]: Änderungen liegen im gemeinsamen Undo-Verlauf
//! und werden mit der Map gespeichert ([`MapDocument::save_xml_files`]). Ist eine Shop-XML zugleich die Placeable-XML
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

use crate::paths::{lexical, mod_root, same_file};
use crate::xml_files::{file_key, XmlFile};
use crate::{MapDocument, SceneError};

pub use fields::{
    attribute, child_text, localized, set_attribute, set_child_text, set_localized, set_multiplayer, L10n, ModMap, StoreData, StoreItem, LANGUAGES, MAP_FILES,
};

type Result<T> = std::result::Result<T, SceneError>;

/// XML-Dokument, wie es die Bearbeitungsfunktionen bekommen.
pub type Xml = Document;

/// Der offene Mod: `modDesc.xml` und die XMLs seiner Shop-Einträge.
pub struct ModData {
    root: PathBuf,
    pub(crate) files: BTreeMap<String, XmlFile>,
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

    /// Die geladene `modDesc.xml`.
    pub fn desc(&self) -> &XmlFile {
        &self.files[&file_key(&self.desc_path())]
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
        for key in self.mod_data.take().into_iter().flat_map(|m| m.files.into_keys()) {
            self.drop_xml_history(&key);
        }
        self.revision += 1;
        let Some(root) = self.path().and_then(mod_root) else { return Ok((false, Vec::new())) };
        let desc = root.join("modDesc.xml");
        let x = XmlFile::load(&desc)?;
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
            match XmlFile::load(&p) {
                Ok(x) => {
                    self.mod_data.as_mut().expect("geprüft").files.insert(file_key(&p), x);
                }
                Err(e) => errors.push(e.to_string()),
            }
        }
        errors
    }

    /// Aktueller Stand der `modDesc.xml`.
    pub fn mod_desc(&self) -> Option<&Document> {
        let m = self.mod_data.as_ref()?;
        self.mod_xml(&m.desc_path())
    }

    /// Aktueller Stand einer geladenen XML des Mods.
    pub fn mod_xml(&self, path: &Path) -> Option<&Document> {
        self.mod_data.as_ref().and_then(|_| self.xml_doc(&file_key(path)))
    }

    /// XML des Mods bearbeiten, siehe [`edit_xml_file`](Self::edit_xml_file).
    pub fn edit_mod_xml<T>(&mut self, path: &Path, label: &str, merge: Option<u64>, f: impl FnOnce(&mut Document) -> Result<T>) -> Result<T> {
        if self.mod_xml(path).is_none() {
            return Err(SceneError::Invalid(format!("{} gehört nicht zum offenen Mod", path.display())));
        }
        self.edit_xml_file(path, label, merge, f)
    }

    pub fn edit_mod_desc<T>(&mut self, label: &str, merge: Option<u64>, f: impl FnOnce(&mut Document) -> Result<T>) -> Result<T> {
        let path = self.mod_data.as_ref().ok_or_else(|| SceneError::Invalid("Die I3D gehört zu keinem Mod".into()))?.desc_path();
        self.edit_mod_xml(&path, label, merge, f)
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

    /// Gegenrichtung: Eine abgelöste Placeable-XML mit Änderungen bleibt als Shop-XML des Mods offen. `false`: Sie ist
    /// geschlossen, ihre Undo-Schritte gelten nicht mehr.
    pub(crate) fn mod_keeps_placeable(&mut self, x: &crate::PlaceableXml) -> bool {
        let used = self.store_items().iter().any(|i| i.path.as_deref().is_some_and(|p| same_file(p, &x.path)));
        let Some(m) = self.mod_data.as_mut().filter(|_| used && x.is_dirty()) else { return false };
        let Ok(mut own) = XmlFile::load(&x.path) else { return false };
        own.set_doc(x.doc().clone());
        m.files.insert(file_key(&x.path), own);
        true
    }
}

#[cfg(test)]
mod tests;
