//! Material-Bearbeitung wie im GIANTS Editor: Ohne geteilten Editor gehört das Material dem ausgewählten Objekt
//! (bei Bedarf eigene Kopie, [`MapDocument::isolate_material`]); Materialien mit gleichen Eigenschaften werden
//! zusammengefasst ([`MapDocument::identical_material`], [`MapDocument::merge_material`]). Der Name zählt dabei nicht.

use std::collections::HashMap;

use i3dxml::NodeId;

use crate::command::Command;
use crate::document::MapDocument;
use crate::SceneError;

type Result<T> = std::result::Result<T, SceneError>;

/// Attribute, die auf Materialien verweisen: Listen (`materialIds` der Shapes) und Einzelwerte
/// (`materialId` an Terrain, DetailLayer, …; nicht am `<Material>` selbst).
fn refs_in(map: &MapDocument, el: NodeId, id: u32) -> Option<(&'static str, String)> {
    let doc = map.document();
    if let Some(v) = doc.get(el, "materialIds") {
        if i3dxml::id_list(&v).any(|v| v == Some(id)) {
            return Some(("materialIds", v.into_owned()));
        }
    }
    if doc.tag(el) != "Material" {
        if let Some(v) = doc.get(el, "materialId") {
            if v.trim().parse::<u32>().ok() == Some(id) {
                return Some(("materialId", v.into_owned()));
            }
        }
    }
    None
}

fn replace_id(list: &str, from: u32, to: u32) -> String {
    i3dxml::map_id_list(list, |_, id| if id == Some(from) { Some(to) } else { id })
}

/// Zahlenlisten normalisiert (`0.50` = `0.5`), sonst der Text.
fn norm_value(v: &str) -> String {
    let parts: Vec<&str> = v.split_whitespace().collect();
    let nums: Option<Vec<f64>> = parts.iter().map(|p| p.parse::<f64>().ok()).collect();
    match nums {
        Some(n) if !n.is_empty() => n.iter().map(|x| format!("{x}")).collect::<Vec<_>>().join(" "),
        _ => v.to_string(),
    }
}

impl MapDocument {
    /// Elemente, die auf `material_id` verweisen (Shapes über `materialIds`, sonstige über `materialId`).
    pub fn material_users(&self, material_id: u32) -> Vec<NodeId> {
        let doc = self.document();
        doc.iter().filter(|&e| refs_in(self, e, material_id).is_some()).collect()
    }

    fn file_key(&self, v: &str) -> String {
        match v.trim().parse::<u32>().ok().and_then(|id| self.file(id)) {
            Some(f) => format!("file:{}", f.filename.replace('\\', "/").to_ascii_lowercase()),
            None => format!("file#{v}"),
        }
    }

    fn element_signature(&self, el: NodeId, top: bool) -> String {
        let doc = self.document();
        let mut attrs: Vec<String> = doc
            .attrs(el)
            .filter(|(k, _)| !(top && matches!(*k, "name" | "materialId")))
            .map(|(k, v)| {
                let v = i3dxml::unescape(v);
                let v = if matches!(k, "fileId" | "customShaderId") { self.file_key(&v) } else { norm_value(&v) };
                format!("{k}={v}")
            })
            .collect();
        attrs.sort();
        let mut kids: Vec<String> = doc.children(el).map(|c| self.element_signature(c, false)).collect();
        kids.sort();
        format!("<{} {}>[{}]", doc.tag(el), attrs.join(" "), kids.join(","))
    }

    /// Eigenschaften eines Materials ohne Name und materialId (Dateien über ihren Pfad verglichen).
    pub fn material_signature(&self, material_id: u32) -> Option<String> {
        self.material(material_id).map(|m| self.element_signature(m.node, true))
    }

    /// Ein anderes Material mit denselben Eigenschaften (Name egal), das erste in Dokumentreihenfolge.
    pub fn identical_material(&self, material_id: u32) -> Option<u32> {
        let sig = self.material_signature(material_id)?;
        self.materials()
            .iter()
            .filter(|m| m.material_id != material_id)
            .find(|m| self.element_signature(m.node, true) == sig)
            .map(|m| m.material_id)
    }

    /// Sorgt dafür, dass `material_id` nur noch von `owner` benutzt wird: verweisen auch andere Elemente darauf,
    /// bekommt `owner` eine Kopie (gleicher Name, neue materialId direkt hinter dem Original) und alle seine
    /// Verweise darauf. Liefert die zu bearbeitende materialId. Teil der offenen Transaktion bzw. eigener Schritt.
    pub fn isolate_material(&mut self, owner: NodeId, material_id: u32) -> Result<u32> {
        let m = self.material(material_id).ok_or_else(|| SceneError::Invalid(format!("materialId {material_id} fehlt")))?.node;
        let users = self.material_users(material_id);
        if !users.contains(&owner) {
            return Err(SceneError::Invalid(format!("{} benutzt materialId {material_id} nicht", self.name(owner))));
        }
        if users.iter().all(|&u| u == owner) {
            return Ok(material_id);
        }
        let new_id = self.next_material_id();
        self.with_transaction("Material für Objekt kopieren", |doc| {
            doc.copy_material(m, new_id)?;
            let (attr, value) = refs_in(doc, owner, material_id).expect("owner benutzt das Material");
            doc.execute(Command::SetAttribute { node: owner, name: attr.into(), value: Some(replace_id(&value, material_id, new_id)) })?;
            Ok(new_id)
        })
    }

    /// Kopie eines Materials unter neuem Namen, direkt hinter dem Original. Liefert die neue materialId.
    pub fn duplicate_material(&mut self, material_id: u32, name: &str) -> Result<u32> {
        let m = self.material(material_id).ok_or_else(|| SceneError::Invalid(format!("materialId {material_id} fehlt")))?.node;
        let new_id = self.next_material_id();
        self.with_transaction("Material kopieren", |doc| {
            let node = doc.copy_material(m, new_id)?;
            doc.execute(Command::Rename { node, name: name.into() })?;
            Ok(new_id)
        })
    }

    fn copy_material(&mut self, m: NodeId, new_id: u32) -> Result<NodeId> {
        fn copy(d: &mut i3dxml::Document, from: NodeId, parent: NodeId, index: usize) -> Result<NodeId> {
            let tag = d.tag(from).to_string();
            let attrs: Vec<(String, String)> = d.attrs(from).map(|(k, _)| (k.to_string(), d.get(from, k).unwrap_or_default().into_owned())).collect();
            let new = d.create_element(&tag);
            for (k, v) in &attrs {
                d.set(new, k, v);
            }
            d.insert_child(parent, index, new)?;
            let children: Vec<NodeId> = d.children(from).collect();
            for (i, c) in children.into_iter().enumerate() {
                copy(d, c, new, i)?;
            }
            Ok(new)
        }
        let doc = self.document();
        let section = doc.parent(m).ok_or_else(|| SceneError::Invalid("Material ohne <Materials>".into()))?;
        let index = doc.children(section).position(|c| c == m).map_or(0, |i| i + 1);
        let mut slots = Vec::new();
        crate::history::parent_slots(doc, section, &mut slots);
        self.edit_structure("Material kopieren", slots, |d| {
            let new = copy(d, m, section, index)?;
            d.set(new, "materialId", &new_id.to_string());
            Ok(new)
        })
    }

    /// Stellt alle Verweise von `from` auf `into` um und löscht `from`. Liefert die Anzahl umgestellter Elemente.
    /// Teil der offenen Transaktion bzw. eigener Schritt „Materialien zusammenfassen“.
    pub fn merge_material(&mut self, from: u32, into: u32) -> Result<usize> {
        if from == into {
            return Ok(0);
        }
        self.redirect_materials("Materialien zusammenfassen", &HashMap::from([(from, into)]))
    }

    /// Stellt alle Verweise auf die Schlüssel von `map` auf deren Werte um und löscht die Schlüssel-Materialien.
    /// Liefert die Anzahl umgestellter Elemente.
    pub(crate) fn redirect_materials(&mut self, label: &str, map: &HashMap<u32, u32>) -> Result<usize> {
        let node = |id: &u32| self.material(*id).map(|m| m.node).ok_or_else(|| SceneError::Invalid(format!("materialId {id} fehlt")));
        map.values().try_for_each(|id| node(id).map(|_| ()))?;
        let mut nodes = map.keys().map(node).collect::<Result<Vec<_>>>()?;
        nodes.sort_unstable();
        let usage = self.material_usage();
        let mut users: Vec<NodeId> = map.keys().flat_map(|&id| usage.users(id)).copied().collect();
        users.sort_unstable();
        users.dedup();
        let doc = self.document();
        let mut cmds = Vec::with_capacity(users.len() + 1);
        for &u in &users {
            for name in ["materialIds", "materialId"] {
                let Some(old) = doc.get(u, name).filter(|_| name == "materialIds" || doc.tag(u) != "Material") else { continue };
                let new = i3dxml::map_id_list(&old, |_, id| id.map(|id| map.get(&id).copied().unwrap_or(id)));
                if new != *old {
                    cmds.push(Command::SetAttribute { node: u, name: name.into(), value: Some(new) });
                }
            }
        }
        cmds.push(Command::DeleteNodes { nodes });
        self.execute_all(label, cmds)?;
        Ok(users.len())
    }

    /// Setzt den Material-Slot-Namen aller Subsets (aller Shapes der Map), die `material_id` benutzen
    /// (geteilter Editor). Liefert die Anzahl geänderter Subsets.
    pub fn set_material_slot_name_for_material(&mut self, material_id: u32, name: &str) -> Result<usize> {
        let targets = self.subsets_with_material(material_id);
        self.with_transaction("Slot-Name ändern", |doc| {
            let mut n = 0;
            for (shape, i) in targets {
                if doc.material_slot_name(shape, i).is_none_or(|s| s != name) {
                    doc.set_material_slot_name(shape, i, name)?;
                    n += 1;
                }
            }
            Ok(n)
        })
    }
}
