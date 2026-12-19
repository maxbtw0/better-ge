//! Placeable-XML (Gebäude-XML) zur offenen i3d: finden, verlustfrei laden/speichern, `i3dMappings` pflegen.
//!
//! Die XML hängt an der [`MapDocument`] ([`MapDocument::placeable`]), damit ihre Änderungen im gemeinsamen
//! Undo-Verlauf liegen (z. B. „Clear Area hinzufügen“ legt TGs in der i3d an *und* trägt sie in die XML ein –
//! ein Undo-Schritt). Bearbeitet wird über [`MapDocument::edit_placeable`].
//!
//! Node-Verweise in der XML (`node="door01"`) sind i3dMapping-IDs oder direkte Indexpfade (`"0>5|1"`).
//! Beim Laden wird jede Mapping-ID einmal auf ihren Scene-Node aufgelöst und dieser Node gemerkt (NodeIds
//! bleiben über Bearbeitungen und Undo stabil). Beim Speichern werden die Indexpfade aller Mappings aus den
//! gemerkten Nodes neu berechnet – Umsortieren im Scenegraph bricht die XML so nicht.
//!
//! Plan und Formatnotizen: `docs/plans/placeable-toolkit.md`.

pub mod animated;
pub mod areas;
pub mod fill;
mod find;
pub mod markers;
pub mod triggers;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use i3dxml::{Document, NodeId};

use crate::{MapDocument, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

pub use find::{find_placeable_xml, i3d_reference, XmlSource};

/// Geladene Placeable-XML.
#[derive(Clone)]
pub struct PlaceableXml {
    pub path: PathBuf,
    /// Woher die Zuordnung zur i3d stammt.
    pub source: XmlSource,
    pub(crate) doc: Document,
    /// Mapping-ID → Scene-Node (beim Laden aufgelöst, beim Anlegen ergänzt).
    pub(crate) ids: HashMap<String, NodeId>,
    pub(crate) dirty: bool,
}

/// Leere Placeable-XML für „Neu anlegen“ (`{I3D}` = i3d-Pfad relativ zum Mod-Ordner).
const TEMPLATE: &str = "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"no\" ?>\n<placeable type=\"simplePlaceable\">\n    <base>\n        <filename>{I3D}</filename>\n    </base>\n\n    <i3dMappings>\n    </i3dMappings>\n</placeable>\n";

impl PlaceableXml {
    pub fn load(path: &Path, source: XmlSource) -> Result<PlaceableXml> {
        let bytes = std::fs::read(path).map_err(|e| SceneError::Io { path: path.to_path_buf(), source: e })?;
        let doc = Document::from_bytes(&bytes).map_err(|e| SceneError::Invalid(format!("{}: {e}", path.display())))?;
        Self::from_document(doc, path, source)
    }

    /// Neue XML (wird erst beim Speichern geschrieben); `i3d_ref` steht in `<base><filename>`.
    pub fn new_empty(path: &Path, i3d_ref: &str) -> PlaceableXml {
        let text = TEMPLATE.replace("{I3D}", &i3dxml::escape(i3d_ref));
        let doc = Document::parse(text).expect("gültige Vorlage");
        let mut p = Self::from_document(doc, path, XmlSource::Created).expect("placeable");
        p.dirty = true;
        p
    }

    fn from_document(mut doc: Document, path: &Path, source: XmlSource) -> Result<PlaceableXml> {
        if doc.tag(doc.root()) != "placeable" {
            return Err(SceneError::Invalid(format!("{}: keine Placeable-XML (Wurzel <{}>)", path.display(), doc.tag(doc.root()))));
        }
        let unit = doc.detect_indent_unit().unwrap_or_else(|| "    ".into());
        doc.set_indent_unit(&unit);
        Ok(PlaceableXml { path: path.to_path_buf(), source, doc, ids: HashMap::new(), dirty: false })
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// `<base><filename>` (i3d des Gebäudes).
    pub fn i3d_filename(&self) -> Option<String> {
        let base = self.doc.find(self.doc.root(), "base")?;
        let f = self.doc.find(base, "filename")?;
        element_text(&self.doc, f)
    }

    /// `type`-Attribut der Wurzel (z. B. `simplePlaceable`, `silo`, `husbandryAnimals`).
    pub fn placeable_type(&self) -> Option<String> {
        self.doc.get(self.doc.root(), "type").map(|s| s.into_owned())
    }

    /// Alle `<i3dMapping>`-Elemente als (Element, id, node).
    pub fn mappings(&self) -> Vec<(NodeId, String, String)> {
        let Some(m) = self.doc.find(self.doc.root(), "i3dMappings") else { return Vec::new() };
        self.doc
            .children(m)
            .filter(|&c| self.doc.tag(c) == "i3dMapping")
            .filter_map(|c| Some((c, self.doc.get(c, "id")?.into_owned(), self.doc.get(c, "node")?.into_owned())))
            .collect()
    }

    /// Scene-Node zu einem XML-Verweis (Mapping-ID oder Indexpfad).
    pub fn node(&self, map: &MapDocument, reference: &str) -> Option<NodeId> {
        let r = reference.trim();
        if r.is_empty() {
            return None;
        }
        if let Some(&n) = self.ids.get(r) {
            return map.is_node(n).then_some(n);
        }
        if let Some((_, _, path)) = self.mappings().into_iter().find(|(_, id, _)| id == r) {
            return map.node_by_index_path(&path);
        }
        map.node_by_index_path(r)
    }

    /// Mapping-ID für einen Scene-Node: vorhandene wiederverwenden, sonst `<i3dMapping id="<Name>">` anlegen
    /// (Name eindeutig gemacht).
    pub fn ensure_mapping(&mut self, map: &MapDocument, node: NodeId) -> Result<String> {
        if !map.is_node(node) {
            return Err(SceneError::NotASceneNode(node));
        }
        let known: Vec<String> = self.mappings().into_iter().map(|(_, id, _)| id).collect();
        let mut mine: Vec<&String> = self.ids.iter().filter(|(id, &n)| n == node && known.contains(id)).map(|(id, _)| id).collect();
        mine.sort();
        if let Some(id) = mine.first() {
            return Ok((*id).clone());
        }
        let path = map.index_path(node).ok_or(SceneError::NotASceneNode(node))?;
        let existing = self.mappings();
        if let Some((_, id, _)) = existing.iter().find(|(_, _, p)| *p == path) {
            self.ids.insert(id.clone(), node);
            return Ok(id.clone());
        }
        let base = sanitize_id(&map.name(node));
        let mut id = base.clone();
        let mut i = 2;
        while existing.iter().any(|(_, m, _)| *m == id) {
            id = format!("{base}_{i}");
            i += 1;
        }
        let section = self.section(&["i3dMappings"])?;
        let el = self.doc.create_element_with("i3dMapping", &[("id", &id), ("node", &path)]);
        self.doc.append_child(section, el)?;
        self.ids.insert(id.clone(), node);
        Ok(id)
    }

    /// Verschachtelten Abschnitt unter der Wurzel holen oder anlegen (z. B. `["placement", "testAreas"]`).
    /// Neue Abschnitte der obersten Ebene kommen vor `<i3dMappings>`.
    pub fn section(&mut self, path: &[&str]) -> Result<NodeId> {
        let mut cur = self.doc.root();
        for (depth, tag) in path.iter().enumerate() {
            cur = match self.doc.find(cur, tag) {
                Some(c) => c,
                None => {
                    let el = self.doc.create_element(tag);
                    let count = self.doc.children(cur).count();
                    let index = if depth == 0 && *tag != "i3dMappings" {
                        self.doc.children(cur).position(|c| self.doc.tag(c) == "i3dMappings").unwrap_or(count)
                    } else {
                        count
                    };
                    self.doc.insert_child(cur, index, el)?;
                    el
                }
            };
        }
        Ok(cur)
    }

    /// Element mit Inhalt entfernen.
    pub fn remove(&mut self, el: NodeId) -> Result<()> {
        self.check(el)?;
        self.doc.remove(el)?;
        Ok(())
    }

    /// Attribut setzen oder entfernen.
    pub fn set_attr(&mut self, el: NodeId, name: &str, value: Option<&str>) -> Result<()> {
        self.check(el)?;
        match value {
            Some(v) => self.doc.set(el, name, v),
            None => {
                self.doc.remove_attr(el, name);
            }
        }
        Ok(())
    }

    fn check(&self, el: NodeId) -> Result<()> {
        if el.index() >= self.doc.slot_count() || self.doc.is_removed(el) || !self.doc.is_element(el) || el == self.doc.root() {
            return Err(SceneError::Invalid("XML-Element existiert nicht mehr".into()));
        }
        Ok(())
    }

    /// Mapping-IDs beim Laden auflösen.
    pub(crate) fn resolve_ids(&mut self, map: &MapDocument) {
        self.ids.clear();
        for (_, id, path) in self.mappings() {
            if let Some(n) = map.node_by_index_path(&path) {
                self.ids.insert(id, n);
            }
        }
    }

    /// Indexpfade der Mappings aus den gemerkten Nodes neu berechnen (vor dem Speichern). Gibt die Zahl der
    /// geänderten Einträge und die IDs zurück, deren Node nicht mehr existiert.
    pub(crate) fn sync_mappings(&mut self, map: &MapDocument) -> (usize, Vec<String>) {
        let mut changed = 0;
        let mut lost = Vec::new();
        for (el, id, path) in self.mappings() {
            match self.ids.get(&id) {
                Some(&n) if map.is_node(n) => {
                    if let Some(p) = map.index_path(n) {
                        if p != path {
                            self.doc.set(el, "node", &p);
                            changed += 1;
                        }
                    }
                }
                Some(_) => lost.push(id),
                None => {}
            }
        }
        if changed > 0 {
            self.dirty = true;
        }
        (changed, lost)
    }

    pub(crate) fn write(&mut self, paths: &crate::PathConfig) -> Result<()> {
        if paths.is_protected(&self.path) {
            return Err(SceneError::ProtectedPath(self.path.clone()));
        }
        let bytes = self.doc.to_bytes().map_err(|e| SceneError::Invalid(format!("{}: {e}", self.path.display())))?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| SceneError::Io { path: dir.to_path_buf(), source: e })?;
        }
        crate::document::write_atomic(&self.path, &bytes)?;
        self.dirty = false;
        Ok(())
    }
}

/// Textinhalt eines Elements (`<filename>x.i3d</filename>`), getrimmt.
pub(crate) fn element_text(doc: &Document, el: NodeId) -> Option<String> {
    let s: String = doc.child_nodes(el).iter().filter_map(|&c| doc.text(c)).collect();
    let s = i3dxml::unescape(s.trim()).into_owned();
    (!s.is_empty()).then_some(s)
}

/// Mapping-ID aus einem Node-Namen (Leerzeichen und XML-kritische Zeichen ersetzt).
fn sanitize_id(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() || c == '_' || c == '-' || c == '.' { c } else { '_' }).collect();
    if s.is_empty() { "node".into() } else { s }
}

/// Zahl für Keyframe-/Flächenwerte: auf 1e-4 gerundet, ohne `-0`.
pub(crate) fn fmt_num(v: f32) -> String {
    let r = (v as f64 * 10_000.0).round() / 10_000.0;
    let s = crate::math::fmt_g(r as f32);
    if s == "-0" { "0".into() } else { s }
}

pub(crate) fn fmt_vec(v: glam::Vec3) -> String {
    format!("{} {} {}", fmt_num(v.x), fmt_num(v.y), fmt_num(v.z))
}

// ---------------------------------------------------------------------------------------------- MapDocument

impl MapDocument {
    /// Geladene Placeable-XML.
    pub fn placeable(&self) -> Option<&PlaceableXml> {
        self.placeable.as_ref()
    }

    /// Placeable-XML zuordnen (ersetzt eine vorherige; deren Undo-Schritte für die XML verfallen).
    pub fn set_placeable(&mut self, xml: Option<PlaceableXml>) {
        self.drop_xml_history();
        self.placeable = xml.map(|mut x| {
            x.resolve_ids(self);
            x
        });
        self.revision += 1;
    }

    /// Placeable-XML laden und zuordnen.
    pub fn open_placeable(&mut self, path: &Path, source: XmlSource) -> Result<()> {
        let x = PlaceableXml::load(path, source)?;
        self.set_placeable(Some(x));
        Ok(())
    }

    /// XML bearbeiten (ein Undo-Schritt bzw. Teil der offenen Transaktion). Bei einem Fehler bleibt die XML
    /// unverändert.
    pub fn edit_placeable<T>(&mut self, label: &str, f: impl FnOnce(&mut PlaceableXml, &MapDocument) -> Result<T>) -> Result<T> {
        let mut x = self.placeable.take().ok_or_else(|| SceneError::Invalid("Keine Placeable-XML zugeordnet".into()))?;
        let before = x.doc.clone();
        let r = f(&mut x, self);
        let changed = r.is_ok() && x.doc.write() != before.write();
        if r.is_err() {
            x.doc = before.clone();
        }
        if changed {
            x.dirty = true;
        }
        let after = changed.then(|| x.doc.clone());
        self.placeable = Some(x);
        if let Some(after) = after {
            self.record_xml_edit(label, crate::history::XmlDelta { before: Box::new(before), after: Box::new(after) });
        }
        r
    }

    /// Mapping-Pfade aktualisieren und die XML schreiben, falls geändert. `Ok(None)` ohne XML oder ohne
    /// Änderungen; Warnungen (verwaiste Mappings) im zweiten Feld.
    pub fn save_placeable(&mut self) -> Result<(Option<PathBuf>, Vec<String>)> {
        let Some(mut x) = self.placeable.take() else { return Ok((None, Vec::new())) };
        let (_, lost) = x.sync_mappings(self);
        let r = if x.dirty { x.write(self.path_config()).map(|_| Some(x.path.clone())) } else { Ok(None) };
        self.placeable = Some(x);
        let warnings = lost.into_iter().map(|id| format!("i3dMapping „{id}“: Node existiert nicht mehr")).collect();
        r.map(|p| (p, warnings))
    }
}

#[cfg(test)]
mod tests;
