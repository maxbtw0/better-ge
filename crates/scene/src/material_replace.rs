//! Materialien durch vorhandene ersetzen (gleiche materialId), Übersicht über ihre Benutzung und Vorschläge
//! über den Namen (Materialliste, „Ersetzen durch…“, „Mehrere Materialien ersetzen“).

use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

use i3dxml::NodeId;

use crate::command::Command;
use crate::document::MapDocument;
use crate::graph::NodeKind;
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

/// Elemente je Material, siehe [`MapDocument::material_usage`].
#[derive(Default)]
pub struct MaterialUsage {
    elements: Vec<NodeId>,
    ranges: HashMap<u32, std::ops::Range<usize>>,
}

impl MaterialUsage {
    pub fn users(&self, material: u32) -> &[NodeId] {
        self.ranges.get(&material).map_or(&[], |r| &self.elements[r.clone()])
    }
}

impl MapDocument {
    /// Elemente je Material (wie [`MapDocument::material_users`], ein Durchlauf für alle; jedes Element einmal).
    pub fn material_usage(&self) -> MaterialUsage {
        let doc = self.document();
        // Elements in document order, in blocks: every scene node with its data children, and the other sections.
        let is_data = |&c: &NodeId| !self.is_node(c);
        let scene = self.nodes();
        let sections: Vec<NodeId> = doc.children(doc.root()).filter(|&c| doc.tag(c) != "Scene").collect();
        let mut users: Vec<(u32, u32, NodeId)> = scene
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
                i3dxml::id_list(list).flatten().chain(single).map(move |id| (id, 0, e))
            })
            .collect();
        // The place in the document keeps the order within a material.
        users.par_iter_mut().with_min_len(4096).enumerate().for_each(|(i, u)| u.1 = i as u32);
        users.par_sort_unstable();
        users.dedup_by_key(|u| (u.0, u.2));
        let mut ranges = HashMap::new();
        let mut start = 0;
        for run in users.chunk_by(|a, b| a.0 == b.0) {
            ranges.insert(run[0].0, start..start + run.len());
            start += run.len();
        }
        MaterialUsage { elements: users.into_iter().map(|u| u.2).collect(), ranges }
    }

    /// Materialien mit denselben Eigenschaften wie ein anderes: Material → erstes gleiches in Dokumentreihenfolge.
    pub fn duplicate_materials(&self) -> HashMap<u32, u32> {
        let mut first: HashMap<String, u32> = HashMap::new();
        let mut out = HashMap::new();
        let signatures: Vec<_> = self.materials().par_iter().map(|m| (m, self.material_signature(m.material_id))).collect();
        for (m, sig) in signatures {
            let Some(sig) = sig else { continue };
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
        self.most_used_slot_name(&self.subsets_with_material(material_id))
    }

    /// [`slot_name_of_material`](Self::slot_name_of_material) aller Materialien.
    pub fn material_slot_names(&self) -> HashMap<u32, String> {
        self.subsets_by_material().into_iter().filter_map(|(id, subsets)| Some((id, self.most_used_slot_name(&subsets)?))).collect()
    }

    /// Jedes Subset zählt einmal, egal wie oft das Shape in der Szene steht; bei Gleichstand der alphabetisch erste Name.
    fn most_used_slot_name(&self, subsets: &[(u32, usize)]) -> Option<String> {
        let mut count: HashMap<&str, usize> = HashMap::new();
        for &(shape, i) in subsets {
            if let Some(s) = self.material_slot_name(shape, i).filter(|s| !s.is_empty()) {
                *count.entry(s).or_default() += 1;
            }
        }
        count.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0))).map(|(s, _)| s.to_string())
    }

    /// (shapeId, Subset) aller Verweise auf das Material.
    pub(crate) fn subsets_with_material(&self, material_id: u32) -> Vec<(u32, usize)> {
        self.subsets_by_material().remove(&material_id).unwrap_or_default()
    }

    /// Material → (shapeId, Subset) aller Verweise, jedes Paar einmal.
    fn subsets_by_material(&self) -> HashMap<u32, Vec<(u32, usize)>> {
        let doc = self.document();
        let mut seen = HashSet::new();
        let mut out: HashMap<u32, Vec<(u32, usize)>> = HashMap::new();
        for n in self.nodes_of_kind(NodeKind::Shape) {
            let (Some(shape), Some(list)) = (self.shape_id(n), doc.get_raw(n, "materialIds")) else { continue };
            for (i, id) in i3dxml::id_list(list).enumerate() {
                if let Some(id) = id.filter(|&id| seen.insert((id, shape, i))) {
                    out.entry(id).or_default().push((shape, i));
                }
            }
        }
        out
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
        match i3dxml::id_list(&list).nth(index) {
            None => return Err(SceneError::Invalid(format!("{} hat kein Material {index}", self.name(owner)))),
            Some(id) if id == Some(into) => return Ok(()),
            Some(_) => {}
        }
        let ids = i3dxml::map_id_list(&list, |i, id| if i == index { Some(into) } else { id });
        let slot = if take_slot { self.slot_name_of_material(into) } else { None };
        let shape = self.shape_id(owner);
        self.with_transaction("Material ersetzen", |m| {
            m.execute(Command::SetAttribute { node: owner, name: "materialIds".into(), value: Some(ids) })?;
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
        self.with_transaction(if resolved.len() == 1 { "Material ersetzen" } else { "Materialien ersetzen" }, |m| {
            let subsets = if take_slots { m.subsets_by_material() } else { HashMap::new() };
            let mut names = Vec::new();
            for (from, to) in &resolved {
                if let (Some(old), Some(new)) = (subsets.get(from), subsets.get(to)) {
                    names.push((old, m.most_used_slot_name(new)));
                }
            }
            let n = m.redirect_materials("Materialien ersetzen", &resolved.iter().copied().collect())?;
            for (subsets, slot) in names {
                m.take_slot_name(subsets, slot.as_deref())?;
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
            if !usage.users(*id).is_empty() {
                return Err(SceneError::Invalid(format!("Material „{}“ wird noch benutzt", m.name)));
            }
            nodes.push(m.node);
        }
        let label = if nodes.len() == 1 { "Material löschen" } else { "Materialien löschen" };
        self.with_transaction(label, |m| {
            m.execute(Command::DeleteNodes { nodes })?;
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
