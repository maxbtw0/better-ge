//! Material-Bearbeitung wie im GIANTS Editor: Ohne geteilten Editor gehört das Material dem ausgewählten Objekt
//! (bei Bedarf eigene Kopie, [`MapDocument::isolate_material`]); Materialien mit gleichen Eigenschaften werden
//! zusammengefasst ([`MapDocument::identical_material`], [`MapDocument::merge_material`]). Der Name zählt dabei nicht.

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
        if v.split(',').any(|t| t.trim().parse::<u32>().ok() == Some(id)) {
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
    list.split(',')
        .map(|t| if t.trim().parse::<u32>().ok() == Some(from) { to.to_string() } else { t.trim().to_string() })
        .collect::<Vec<_>>()
        .join(",")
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
        let new_id = self.materials().iter().map(|m| m.material_id).max().unwrap_or(0) + 1;
        let own = self.transaction_len().is_none();
        if own {
            self.begin_transaction("Material für Objekt kopieren");
        }
        let r = self.copy_material(m, new_id).and_then(|_| {
            let (attr, value) = refs_in(self, owner, material_id).expect("owner benutzt das Material");
            self.execute(Command::SetAttribute { node: owner, name: attr.into(), value: Some(replace_id(&value, material_id, new_id)) })
        });
        if own {
            match &r {
                Ok(_) => self.commit_transaction(),
                Err(_) => self.cancel_transaction(),
            }
        }
        r.map(|_| new_id)
    }

    fn copy_material(&mut self, m: NodeId, new_id: u32) -> Result<NodeId> {
        let doc = self.document();
        let section = doc.parent(m).ok_or_else(|| SceneError::Invalid("Material ohne <Materials>".into()))?;
        let index = doc.children(section).position(|c| c == m).map(|i| i + 1);
        let attrs: Vec<(String, String)> =
            self.attrs(m).into_iter().map(|(k, v)| if k == "materialId" { (k, new_id.to_string()) } else { (k, v) }).collect();
        let out = self.execute(Command::CreateNode { parent: Some(section), index, tag: "Material".into(), attrs })?;
        let copy = out.created.ok_or_else(|| SceneError::Invalid("Material nicht angelegt".into()))?;
        self.copy_children(m, copy)?;
        Ok(copy)
    }

    fn copy_children(&mut self, from: NodeId, to: NodeId) -> Result<()> {
        let kids: Vec<NodeId> = self.document().children(from).collect();
        for c in kids {
            let tag = self.document().tag(c).to_string();
            let out = self.execute(Command::CreateNode { parent: Some(to), index: None, tag, attrs: self.attrs(c) })?;
            let n = out.created.ok_or_else(|| SceneError::Invalid("Element nicht angelegt".into()))?;
            self.copy_children(c, n)?;
        }
        Ok(())
    }

    /// Stellt alle Verweise von `from` auf `into` um und löscht `from`. Liefert die Anzahl umgestellter Elemente.
    /// Teil der offenen Transaktion bzw. eigener Schritt „Materialien zusammenfassen“.
    pub fn merge_material(&mut self, from: u32, into: u32) -> Result<usize> {
        if from == into {
            return Ok(0);
        }
        let node = self.material(from).ok_or_else(|| SceneError::Invalid(format!("materialId {from} fehlt")))?.node;
        if self.material(into).is_none() {
            return Err(SceneError::Invalid(format!("materialId {into} fehlt")));
        }
        let users = self.material_users(from);
        let own = self.transaction_len().is_none();
        if own {
            self.begin_transaction("Materialien zusammenfassen");
        }
        let r = (|| {
            for &u in &users {
                let (attr, value) = refs_in(self, u, from).expect("Verweis");
                self.execute(Command::SetAttribute { node: u, name: attr.into(), value: Some(replace_id(&value, from, into)) })?;
            }
            self.execute(Command::DeleteNode { node })?;
            Ok(users.len())
        })();
        if own {
            match &r {
                Ok(_) => self.commit_transaction(),
                Err(_) => self.cancel_transaction(),
            }
        }
        r
    }

    /// Setzt den Material-Slot-Namen aller Subsets (aller Shapes der Map), die `material_id` benutzen
    /// (geteilter Editor). Liefert die Anzahl geänderter Subsets.
    pub fn set_material_slot_name_for_material(&mut self, material_id: u32, name: &str) -> Result<usize> {
        let mut targets: Vec<(u32, usize)> = Vec::new();
        for u in self.material_users(material_id) {
            let Some(shape) = self.attr(u, "shapeId").and_then(|s| s.trim().parse::<u32>().ok()) else { continue };
            let Some(ids) = self.attr(u, "materialIds") else { continue };
            for (i, t) in ids.split(',').enumerate() {
                if t.trim().parse::<u32>().ok() == Some(material_id) && !targets.contains(&(shape, i)) {
                    targets.push((shape, i));
                }
            }
        }
        let own = self.transaction_len().is_none();
        if own {
            self.begin_transaction("Slot-Name ändern");
        }
        let mut n = 0;
        let mut res = Ok(());
        for (shape, i) in targets {
            if self.material_slot_name(shape, i).is_some_and(|s| s == name) {
                continue;
            }
            if let Err(e) = self.set_material_slot_name(shape, i, name) {
                res = Err(e);
                break;
            }
            n += 1;
        }
        if own {
            match &res {
                Ok(_) => self.commit_transaction(),
                Err(_) => self.cancel_transaction(),
            }
        }
        res.map(|_| n)
    }
}
