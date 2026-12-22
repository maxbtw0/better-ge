//! Materialien durch vorhandene ersetzen (gleiche materialId), Übersicht über ihre Benutzung und Vorschläge
//! über den Namen (Materialliste, „Ersetzen durch…“, „Mehrere Materialien ersetzen“).

use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

use i3dxml::NodeId;

use crate::command::Command;
use crate::document::MapDocument;
use crate::tables::Material;
use crate::SceneError;

type Result<T> = std::result::Result<T, SceneError>;

/// Wie ein vorhandenes Material zum Namen eines anderen passt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameMatch {
    /// Gleicher Name (Groß-/Kleinschreibung egal).
    Same,
    /// Gleicher Name ohne Blender-Zähler (`.001`) bzw. `_mat`.
    SameStem,
    /// Ein Name steckt im anderen (`roof` in `roofMetal`): nur ein Vorschlag, nicht automatisch übernehmen.
    Similar,
}

/// Vorhandene Materialien, die zum Namen passen (alle mit derselben Güte).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub kind: NameMatch,
    pub materials: Vec<u32>,
}

impl Suggestion {
    /// Eindeutig genug, um ohne Nachfrage vorausgewählt zu werden.
    pub fn certain(&self) -> Option<u32> {
        match (self.kind, self.materials.as_slice()) {
            (NameMatch::Same | NameMatch::SameStem, [one]) => Some(*one),
            _ => None,
        }
    }
}

/// `Concrete_mat.001` → `concrete`.
pub fn material_stem(name: &str) -> String {
    let mut s = name.trim().to_lowercase();
    if let Some((base, digits)) = s.rsplit_once('.') {
        if !base.is_empty() && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            s = base.to_string();
        }
    }
    s.strip_suffix("_mat").filter(|b| !b.is_empty()).unwrap_or(&s).to_string()
}

fn name_match(a: &str, b: &str) -> Option<NameMatch> {
    if a.trim().to_lowercase() == b.trim().to_lowercase() {
        return Some(NameMatch::Same);
    }
    let (a, b) = (material_stem(a), material_stem(b));
    if a == b {
        return Some(NameMatch::SameStem);
    }
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let (a, b) = (plain(&a), plain(&b));
    let (short, long) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
    (short.chars().count() >= 4 && long.contains(short.as_str())).then_some(NameMatch::Similar)
}

/// Material ohne Texturen, Shader und Parameter (z. B. frisch aus Blender).
pub fn is_bare(m: &Material) -> bool {
    m.textures.is_empty() && m.custom_shader_file.is_none() && m.custom_parameters.is_empty()
}

fn ids(list: &str) -> impl Iterator<Item = Option<u32>> + '_ {
    list.split(',').map(|t| t.trim().parse::<u32>().ok())
}

impl MapDocument {
    /// Elemente je Material (wie [`MapDocument::material_users`], ein Durchlauf für alle; jedes Element einmal).
    pub fn material_usage(&self) -> HashMap<u32, Vec<NodeId>> {
        let doc = self.document();
        let mut out: HashMap<u32, Vec<NodeId>> = HashMap::new();
        // Elements in document order, in blocks: every scene node with its data children, and the other sections.
        let is_data = |&c: &NodeId| !self.is_node(c);
        let scene = self.nodes();
        let sections: Vec<NodeId> = doc.children(doc.root()).filter(|&c| doc.tag(c) != "Scene").collect();
        let users: Vec<(u32, NodeId)> = scene
            .par_iter()
            .with_min_len(4096)
            .flat_map_iter(|&n| std::iter::once(n).chain(doc.children(n).filter(is_data).flat_map(|c| doc.descendants(c))))
            .chain(sections.par_iter().flat_map_iter(|&s| doc.descendants(s)))
            .flat_map_iter(|e| {
                let (mut list, mut single) = ("", None);
                for (k, v) in doc.attrs(e) {
                    match k {
                        "materialIds" => list = v,
                        "materialId" if doc.tag(e) != "Material" => single = v.trim().parse().ok(),
                        _ => {}
                    }
                }
                ids(list).flatten().chain(single).map(move |id| (id, e))
            })
            .collect();
        for (id, e) in users {
            let v = out.entry(id).or_default();
            if v.last() != Some(&e) {
                v.push(e);
            }
        }
        out
    }

    /// Materialien mit denselben Eigenschaften wie ein anderes: Material → erstes gleiches in Dokumentreihenfolge.
    pub fn duplicate_materials(&self) -> HashMap<u32, u32> {
        let mut first: HashMap<String, u32> = HashMap::new();
        let mut out = HashMap::new();
        for m in self.materials() {
            let Some(sig) = self.material_signature(m.material_id) else { continue };
            match first.get(&sig) {
                Some(&f) if f != m.material_id => {
                    out.insert(m.material_id, f);
                }
                Some(_) => {}
                None => {
                    first.insert(sig, m.material_id);
                }
            }
        }
        out
    }

    /// Passende fertige Materialien über den Namen; `exclude` sind keine Ziele (z. B. selbst zu ersetzende).
    pub fn suggest_replacement(&self, material_id: u32, exclude: &HashSet<u32>) -> Option<Suggestion> {
        let name = &self.material(material_id)?.name;
        let mut best: Option<Suggestion> = None;
        for m in self.materials() {
            if m.material_id == material_id || exclude.contains(&m.material_id) || is_bare(m) {
                continue;
            }
            let Some(kind) = name_match(name, &m.name) else { continue };
            match &mut best {
                Some(b) if (b.kind as u8) < kind as u8 => {}
                Some(b) if b.kind == kind => b.materials.push(m.material_id),
                _ => best = Some(Suggestion { kind, materials: vec![m.material_id] }),
            }
        }
        best
    }

    /// Häufigster nicht leerer Material-Slot-Name der Subsets mit diesem Material.
    pub fn slot_name_of_material(&self, material_id: u32) -> Option<String> {
        let mut count: HashMap<&str, usize> = HashMap::new();
        for (shape, i) in self.subsets_with_material(material_id) {
            if let Some(s) = self.material_slot_name(shape, i).filter(|s| !s.is_empty()) {
                *count.entry(s).or_default() += 1;
            }
        }
        count.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0))).map(|(s, _)| s.to_string())
    }

    /// (shapeId, Subset) aller Verweise auf das Material.
    fn subsets_with_material(&self, material_id: u32) -> Vec<(u32, usize)> {
        let mut out = Vec::new();
        for u in self.material_users(material_id) {
            let (Some(shape), Some(list)) = (self.attr(u, "shapeId").and_then(|s| s.trim().parse().ok()), self.attr(u, "materialIds")) else { continue };
            for (i, id) in ids(&list).enumerate() {
                if id == Some(material_id) && !out.contains(&(shape, i)) {
                    out.push((shape, i));
                }
            }
        }
        out
    }

    fn step<T>(&mut self, label: &str, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let own = self.transaction_len().is_none();
        if own {
            self.begin_transaction(label);
        }
        let r = f(self);
        if own {
            match &r {
                Ok(_) => self.commit_transaction(),
                Err(_) => self.cancel_transaction(),
            }
        }
        r
    }

    fn take_slot_name(&mut self, subsets: &[(u32, usize)], slot: Option<&str>) -> Result<()> {
        let Some(slot) = slot else { return Ok(()) };
        for &(shape, i) in subsets {
            if self.material_slot_name(shape, i).is_some_and(|s| s != slot) {
                self.set_material_slot_name(shape, i, slot)?;
            }
        }
        Ok(())
    }

    /// Gibt einem Subset (Index in `materialIds`) eines Objekts ein anderes Material; das bisherige bleibt bestehen.
    /// `take_slot`: Slot-Namen des neuen Materials übernehmen, wenn es einen hat.
    pub fn replace_subset_material(&mut self, owner: NodeId, index: usize, into: u32, take_slot: bool) -> Result<()> {
        if self.material(into).is_none() {
            return Err(SceneError::Invalid(format!("materialId {into} fehlt")));
        }
        let list = self.attr(owner, "materialIds").ok_or_else(|| SceneError::Invalid(format!("{} hat keine Materialien", self.name(owner))))?;
        let mut parts: Vec<String> = list.split(',').map(|t| t.trim().to_string()).collect();
        let Some(p) = parts.get_mut(index) else {
            return Err(SceneError::Invalid(format!("{} hat kein Material {index}", self.name(owner))));
        };
        if p.parse() == Ok(into) {
            return Ok(());
        }
        *p = into.to_string();
        let slot = if take_slot { self.slot_name_of_material(into) } else { None };
        let shape = self.attr(owner, "shapeId").and_then(|s| s.trim().parse().ok());
        self.step("Material ersetzen", |m| {
            m.execute(Command::SetAttribute { node: owner, name: "materialIds".into(), value: Some(parts.join(",")) })?;
            match shape {
                Some(shape) => m.take_slot_name(&[(shape, index)], slot.as_deref()),
                None => Ok(()),
            }
        })
    }

    /// Ersetzt Materialien überall durch vorhandene (`(alt, neu)`) und löscht die alten; ein Undo-Schritt. Ketten
    /// (a → b, b → c) werden aufgelöst. Liefert die Anzahl umgestellter Elemente.
    pub fn replace_materials(&mut self, pairs: &[(u32, u32)], take_slots: bool) -> Result<usize> {
        let map: HashMap<u32, u32> = pairs.iter().copied().filter(|(a, b)| a != b).collect();
        let mut resolved = Vec::new();
        for &(from, _) in pairs {
            let mut to = from;
            for _ in 0..=map.len() {
                match map.get(&to) {
                    Some(&n) => to = n,
                    None => break,
                }
            }
            if map.contains_key(&to) {
                return Err(SceneError::Invalid("Materialien ersetzen sich gegenseitig".into()));
            }
            if from != to && !resolved.contains(&(from, to)) {
                resolved.push((from, to));
            }
        }
        if resolved.is_empty() {
            return Ok(0);
        }
        self.step(if resolved.len() == 1 { "Material ersetzen" } else { "Materialien ersetzen" }, |m| {
            let mut n = 0;
            for (from, to) in resolved {
                let (slot, subsets) = if take_slots { (m.slot_name_of_material(to), m.subsets_with_material(from)) } else { (None, Vec::new()) };
                n += m.merge_material(from, to)?;
                m.take_slot_name(&subsets, slot.as_deref())?;
            }
            Ok(n)
        })
    }

    /// Löscht unbenutzte Materialien (ein Undo-Schritt); Fehler, wenn eines benutzt wird.
    pub fn delete_unused_materials(&mut self, material_ids: &[u32]) -> Result<()> {
        let usage = self.material_usage();
        let mut nodes = Vec::new();
        for id in material_ids {
            let m = self.material(*id).ok_or_else(|| SceneError::Invalid(format!("materialId {id} fehlt")))?;
            if usage.contains_key(id) {
                return Err(SceneError::Invalid(format!("Material „{}“ wird noch benutzt", m.name)));
            }
            nodes.push(m.node);
        }
        let label = if nodes.len() == 1 { "Material löschen" } else { "Materialien löschen" };
        self.step(label, |m| {
            for node in nodes {
                m.execute(Command::DeleteNode { node })?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems_drop_blender_counter_and_mat_suffix() {
        assert_eq!(material_stem("concrete.001"), "concrete");
        assert_eq!(material_stem("Wood_mat.012"), "wood");
        assert_eq!(material_stem("fence06_mat2"), "fence06_mat2", "Maya-Zähler sind eigene Materialien");
        assert_eq!(material_stem("v1.2b"), "v1.2b");
        assert_eq!(material_stem("_mat"), "_mat");
    }

    #[test]
    fn name_matching() {
        assert_eq!(name_match("wood", "Wood"), Some(NameMatch::Same));
        assert_eq!(name_match("concrete.001", "Concrete_mat"), Some(NameMatch::SameStem));
        assert_eq!(name_match("roof", "RoofMetal"), Some(NameMatch::Similar));
        assert_eq!(name_match("red", "redCopy"), None, "kurze Namen treffen zu viel");
        assert_eq!(name_match("lamp", "Glass"), None);
    }
}
