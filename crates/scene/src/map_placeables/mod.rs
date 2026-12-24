//! Gesetzte Gebäude der Map: die Nodes in der i3d und ihre Einträge in der `placeables.xml`. Format:
//! `docs/format/placeables-xml.md`.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::path::Path;

use glam::{Mat4, Quat, Vec2, Vec3};
use i3dxml::Document;

use crate::attributes::UserAttrEdit;
use crate::document::{MapDocument, PlacedCopies};
use crate::fields::paint::Severity;
use crate::{Command, NodeId, SceneError};

mod boundary;
mod files;

pub use files::{MapFile, XmlFile};
pub(crate) use files::MapFiles;

type Result<T> = std::result::Result<T, SceneError>;

pub const PLACEABLE_ONCREATE: &str = "Placeable.onCreate";

fn err(text: impl Into<String>) -> SceneError {
    SceneError::Invalid(text.into())
}

/// Ein in der i3d gesetztes Gebäude (`onCreate = Placeable.onCreate`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedNode {
    pub node: NodeId,
    pub name: String,
    pub unique_id: Option<String>,
    pub xml_filename: Option<String>,
    pub ai_splines: Option<String>,
}

/// `<placeable>` in der `placeables.xml`.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceableEntry {
    /// Element in der XML.
    pub element: NodeId,
    pub unique_id: Option<String>,
    /// Gehört zu einem Node der i3d. Sonst lädt das Spiel das Gebäude aus `filename` an `position`.
    pub preplaced: bool,
    pub filename: Option<String>,
    pub position: Option<Vec3>,
}

/// Womit sich ein Befund beheben lässt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repair {
    /// [`MapDocument::complete_placeables`]
    Complete,
    /// [`MapDocument::remove_orphaned_entries`]
    RemoveEntry,
    /// [`MapDocument::register_placeables`]
    Register,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub severity: Severity,
    pub text: String,
    pub node: Option<NodeId>,
    pub repair: Option<Repair>,
}

/// Ergebnis von [`MapDocument::complete_placeables`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Completed {
    pub ids: usize,
    pub entries: usize,
}

/// 32 Hexziffern wie in den IDs des Basegames.
fn random_hex() -> String {
    let part = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", part(), part())
}

fn new_id(name: &str) -> String {
    let name = name.strip_prefix("preplaced_").unwrap_or(name);
    let name: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    format!("preplaced_{name}_{}", random_hex())
}

fn text_attr(d: &Document, n: NodeId, name: &str) -> Option<String> {
    d.get(n, name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn elements(d: &Document) -> Vec<NodeId> {
    d.children(d.root()).filter(|&n| d.tag(n) == "placeable").collect()
}

/// Fügt ein Element direkt unter der Wurzel ein, ohne die Leerzeile, mit der i3ds ihre Abschnitte trennen.
fn insert_top(d: &mut Document, index: usize, el: NodeId) -> Result<()> {
    let root = d.root();
    d.insert_child(root, index, el)?;
    let nodes = d.child_nodes(root);
    let before = nodes.iter().position(|&n| n == el).and_then(|i| i.checked_sub(1)).map(|i| nodes[i]);
    if let Some((n, text)) = before.and_then(|n| Some((n, d.text(n)?.to_string()))) {
        if text.trim().is_empty() {
            let eol = if text.contains('\r') { "\r\n" } else { "\n" };
            d.set_text(n, &format!("{eol}{}", text.rsplit('\n').next().unwrap_or_default()));
        }
    }
    Ok(())
}

fn add_entry(d: &mut Document, id: &str) -> Result<()> {
    let el = d.create_element_with("placeable", &[("isPreplaced", "true"), ("uniqueId", id)]);
    insert_top(d, d.children(d.root()).count(), el)
}

impl MapDocument {
    /// Gesetzte Gebäude in Szenenreihenfolge.
    pub fn placed_nodes(&self) -> Vec<PlacedNode> {
        let d = self.document();
        let mut list: Vec<PlacedNode> = self
            .user_attribute_index()
            .into_iter()
            .filter_map(|(id, el)| {
                let get = |name: &str| {
                    let a = d.children(el).find(|&c| d.tag(c) == "Attribute" && d.get(c, "name").as_deref() == Some(name))?;
                    text_attr(d, a, "value")
                };
                (get("onCreate").as_deref() == Some(PLACEABLE_ONCREATE)).then_some(())?;
                let node = self.find_by_node_id(id)?;
                Some(PlacedNode { node, name: self.name(node), unique_id: get("uniqueId"), xml_filename: get("xmlFilename"), ai_splines: get("aiSplines") })
            })
            .collect();
        list.sort_by_key(|p| self.scene_position(p.node));
        list
    }

    /// Einträge der geladenen `placeables.xml`.
    pub fn placeable_entries(&self) -> Vec<PlaceableEntry> {
        let Some(file) = self.map_file(MapFile::Placeables) else { return Vec::new() };
        let d = &file.doc;
        let entry = |n| PlaceableEntry {
            element: n,
            unique_id: text_attr(d, n, "uniqueId"),
            preplaced: d.get_raw(n, "isPreplaced").is_some_and(|v| v.trim() == "true"),
            filename: text_attr(d, n, "filename"),
            position: text_attr(d, n, "position").and_then(|v| {
                let v: Vec<f32> = v.split_whitespace().map(|v| v.parse().ok()).collect::<Option<_>>()?;
                <[f32; 3]>::try_from(v).ok().map(Vec3::from)
            }),
        };
        elements(d).into_iter().map(entry).collect()
    }

    /// Prüft Nodes, Einträge, Dateien und Baugrenze.
    pub fn check_placeables(&mut self) -> Vec<Issue> {
        self.load_map_files();
        let (nodes, entries) = (self.placed_nodes(), self.placeable_entries());
        let has_file = self.map_file(MapFile::Placeables).is_some();
        let root = self.mod_dir();
        let missing = |name: &str| !files::resolve(self.path_config(), &root, name).is_file();
        let mut out = Vec::new();
        let mut add = |severity, node: Option<NodeId>, repair, text: String| out.push(Issue { severity, text, node, repair });
        use Severity::{Error, Warning};
        for e in &self.map_files.errors {
            add(Error, None, None, e.clone());
        }

        let mut entry_ids: HashMap<&str, usize> = HashMap::new();
        for id in entries.iter().filter_map(|e| e.unique_id.as_deref()) {
            *entry_ids.entry(id).or_default() += 1;
        }
        let preplaced: HashSet<&str> = entries.iter().filter(|e| e.preplaced).filter_map(|e| e.unique_id.as_deref()).collect();
        let placed: HashSet<NodeId> = nodes.iter().map(|p| p.node).collect();
        let mut seen = HashSet::new();
        for p in &nodes {
            let (n, name) = (Some(p.node), &p.name);
            match p.unique_id.as_deref() {
                None => add(Error, n, Some(Repair::Complete), format!("„{name}“: keine uniqueId")),
                Some(id) if !seen.insert(id) => add(Error, n, Some(Repair::Complete), format!("„{name}“: uniqueId doppelt vergeben")),
                Some(id) if has_file && !preplaced.contains(id) => {
                    add(Error, n, Some(Repair::Complete), format!("„{name}“: kein Eintrag in der placeables.xml"))
                }
                _ => {}
            }
            match p.xml_filename.as_deref() {
                None => add(Error, n, None, format!("„{name}“: keine Gebäude-XML (xmlFilename)")),
                Some(x) if missing(x) => add(Error, n, None, format!("„{name}“: {x} fehlt")),
                _ => {}
            }
            if std::iter::successors(self.parent(p.node), |&p| self.parent(p)).any(|a| placed.contains(&a)) {
                add(Error, n, None, format!("„{name}“ liegt in einem anderen Gebäude"));
            }
            if let Some(path) = &p.ai_splines {
                if self.node_by_relative_path(p.node, path).is_none_or(|t| self.name(t) != "aiSplines") {
                    add(Warning, n, None, format!("„{name}“: aiSplines „{path}“ zeigt nicht auf die Gruppe „aiSplines“"));
                }
            }
            let scale = self.world_matrix(p.node).map_or(Vec3::ONE, |m| m.to_scale_rotation_translation().0);
            if (scale - Vec3::ONE).abs().max_element() > 0.001 {
                add(Warning, n, None, format!("„{name}“ ist skaliert"));
            }
        }
        for (id, _) in entry_ids.iter().filter(|(_, n)| **n > 1) {
            add(Error, None, None, format!("placeables.xml: uniqueId {id} kommt mehrfach vor"));
        }
        for (i, e) in entries.iter().enumerate() {
            let what = e.unique_id.clone().unwrap_or_else(|| format!("Eintrag {}", i + 1));
            if e.preplaced {
                if e.unique_id.as_deref().is_none_or(|id| !seen.contains(id)) {
                    add(Error, None, Some(Repair::RemoveEntry), format!("placeables.xml: Zu {what} gibt es kein Gebäude in der Map"));
                }
                continue;
            }
            match e.filename.as_deref() {
                None => add(Error, None, None, format!("placeables.xml: {what} hat weder isPreplaced noch filename")),
                Some(f) if missing(f) => add(Error, None, None, format!("placeables.xml: {f} fehlt")),
                Some(f) if e.position.is_none() => add(Warning, None, None, format!("placeables.xml: {f} hat keine gültige Position")),
                _ => {}
            }
        }
        if !has_file && !nodes.is_empty() && self.map_files.errors.is_empty() {
            add(Error, None, None, "Die Map hat Gebäude, aber keine placeables.xml".into());
        }
        if self.placeables_registered() == Some(false) {
            add(Error, None, Some(Repair::Register), "Die modDesc.xml nennt diese placeables.xml nicht (defaultPlaceablesXMLFilename)".into());
        }
        if self.boundary().is_some_and(|b| b.len() < 3) {
            add(Error, None, None, "Die Baugrenze hat weniger als drei Punkte".into());
        }
        out.sort_by_key(|i| i.severity != Error);
        out
    }

    /// Ergänzt fehlende und doppelte `uniqueId` sowie fehlende Einträge (ein Undo-Schritt).
    pub fn complete_placeables(&mut self) -> Result<Completed> {
        self.ensure_placeables_file()?;
        let entries: HashSet<String> = self.placeable_entries().into_iter().filter(|e| e.preplaced).filter_map(|e| e.unique_id).collect();
        let mut seen = HashSet::new();
        let (mut edits, mut new) = (Vec::new(), Vec::new());
        for p in self.placed_nodes() {
            let id = p.unique_id.filter(|id| !seen.contains(id)).unwrap_or_else(|| {
                let id = new_id(&p.name);
                edits.push(UserAttrEdit { node: p.node, name: "uniqueId".into(), value: Some(("string".into(), id.clone())) });
                id
            });
            if !entries.contains(&id) {
                new.push(id.clone());
            }
            seen.insert(id);
        }
        let done = Completed { ids: edits.len(), entries: new.len() };
        const LABEL: &str = "Placeables ergänzen";
        self.with_transaction(LABEL, |m| {
            if !edits.is_empty() {
                m.edit_user_attributes(LABEL, &edits)?;
            }
            if !new.is_empty() {
                m.edit_map_file(LABEL, MapFile::Placeables, |d| new.iter().try_for_each(|id| add_entry(d, id)))?;
            }
            Ok(done)
        })
    }

    /// Löscht `isPreplaced`-Einträge, zu denen es kein Gebäude in der Map mehr gibt.
    pub fn remove_orphaned_entries(&mut self) -> Result<usize> {
        let ids: HashSet<String> = self.placed_nodes().into_iter().filter_map(|p| p.unique_id).collect();
        let gone: Vec<NodeId> = self
            .placeable_entries()
            .into_iter()
            .filter(|e| e.preplaced && e.unique_id.as_ref().is_none_or(|id| !ids.contains(id)))
            .map(|e| e.element)
            .collect();
        if gone.is_empty() {
            return Ok(0);
        }
        self.edit_map_file("Verwaiste Einträge löschen", MapFile::Placeables, |d| Ok(d.remove_elements(&gone)?))?;
        Ok(gone.len())
    }

    fn ensure_placeables_file(&mut self) -> Result<()> {
        self.load_map_files();
        match self.map_file(MapFile::Placeables) {
            Some(f) if f.read_only => Err(SceneError::ProtectedPath(f.path.clone())),
            Some(_) => Ok(()),
            None => self.create_placeables_file().map(|_| ()),
        }
    }

    /// Setzt das Gebäude der XML `xml` an die Weltposition `position` (Drehung um Y in Grad), als Referenz oder mit
    /// eigenen Objekten (`reference = false`), samt Attributen und Eintrag. Ein Undo-Schritt, das Gebäude ist ausgewählt.
    pub fn place_placeable(&mut self, xml: &Path, position: Vec3, yaw: f32, reference: bool) -> Result<NodeId> {
        let xml = crate::paths::lexical(xml);
        let i3d = crate::asset_catalog::placeable_i3d(&xml, self.path_config()).ok_or_else(|| err(format!("{} ist keine Gebäude-XML mit i3d", xml.display())))?;
        if !i3d.is_file() {
            return Err(err(format!("{} fehlt", i3d.display())));
        }
        let filename = self.game_filename(&xml).ok_or_else(|| err("Das Gebäude liegt weder im Spiel noch im Mod der Map. Bitte zuerst in den Mod kopieren"))?;
        self.ensure_placeables_file()?;
        let name = format!("preplaced_{}", i3d.file_stem().unwrap_or_default().to_string_lossy());
        let id = new_id(&name);
        const LABEL: &str = "Gebäude setzen";
        self.with_transaction(LABEL, |m| {
            let content = m.insert_asset(&i3d, None, reference, position)?;
            let group = |m: &mut MapDocument, parent, name: &str, extra: Vec<(String, String)>| {
                let attrs = [("name".to_string(), name.to_string())].into_iter().chain(extra).collect();
                let out = m.execute(Command::CreateNode { parent, index: None, tag: "TransformGroup".into(), attrs })?;
                out.created.ok_or_else(|| err("Gruppe wurde nicht erstellt"))
            };
            let root = group(m, None, &name, vec![("translation".into(), crate::math::fmt_vec3(position))])?;
            let inner = group(m, Some(root), "placeable", Vec::new())?;
            group(m, Some(root), "props", Vec::new())?;
            group(m, Some(root), "aiSplines", Vec::new())?;
            for node in content {
                m.execute(Command::MoveNode { node, new_parent: Some(inner), index: None, keep_world: true })?;
            }
            if yaw != 0.0 {
                let pose = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw.to_radians()), position);
                m.set_world_matrices([(root, pose)])?;
            }
            let attrs = [("onCreate", "scriptCallback", PLACEABLE_ONCREATE), ("xmlFilename", "string", &filename), ("uniqueId", "string", &id), ("aiSplines", "string", "2")];
            let edits = attrs.map(|(name, kind, value)| UserAttrEdit { node: root, name: name.into(), value: Some((kind.into(), value.into())) });
            m.edit_user_attributes(LABEL, &edits)?;
            m.edit_map_file(LABEL, MapFile::Placeables, |d| add_entry(d, &id))?;
            m.selection.set([root]);
            Ok(root)
        })
    }

    /// Dupliziert ein gesetztes Gebäude an Ort und Stelle, mit neuer `uniqueId` und einer Kopie seines Eintrags samt
    /// Einstellungen. Ein Undo-Schritt, die Kopie ist ausgewählt.
    pub fn duplicate_placeable(&mut self, node: NodeId) -> Result<NodeId> {
        let source = self.placed_nodes().into_iter().find(|p| p.node == node).ok_or_else(|| err("Kein gesetztes Gebäude ausgewählt"))?;
        self.ensure_placeables_file()?;
        let entry = self.placeable_entries().into_iter().find(|e| e.preplaced && e.unique_id.is_some() && e.unique_id == source.unique_id);
        let matrix = self.world_matrix(node).unwrap_or(Mat4::IDENTITY);
        let id = new_id(&source.name);
        const LABEL: &str = "Gebäude duplizieren";
        self.with_transaction(LABEL, |m| {
            let copies = PlacedCopies { source: node, parent: m.parent(node), after: Some(node), matrices: vec![matrix] };
            let copy = m.insert_placed(LABEL, &[copies])?.concat().first().copied().ok_or_else(|| err("Kopie wurde nicht erstellt"))?;
            m.set_user_attribute(copy, "uniqueId", "string", &id)?;
            m.edit_map_file(LABEL, MapFile::Placeables, |d| {
                let Some(entry) = &entry else { return add_entry(d, &id) };
                let from = d.clone();
                let el = d.copy_subtree(&from, entry.element)?;
                d.set(el, "uniqueId", &id);
                let at = d.children(d.root()).position(|n| n == entry.element).map_or(0, |i| i + 1);
                insert_top(d, at, el)
            })?;
            m.selection.set([copy]);
            Ok(copy)
        })
    }

    /// Gebäude, in dem `node` liegt (oder das er selbst ist).
    pub fn placed_node_of(&self, node: NodeId) -> Option<NodeId> {
        let placed: HashSet<NodeId> = self.placed_nodes().into_iter().map(|p| p.node).collect();
        std::iter::successors(Some(node), |&n| self.parent(n)).find(|n| placed.contains(n))
    }
}
