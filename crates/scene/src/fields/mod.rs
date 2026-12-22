//! Felder einer Map (GE „Field Toolkit“ / `MapToolkitField.lua`), siehe `docs/plans/field-toolkit.md`.
//!
//! ```text
//! fields                       UserAttribute onCreate = "FieldUtil.onCreate"
//!   field01                    UserAttributes polygonIndex "0", nameIndicatorIndex "1", teleportIndicatorIndex "2", …
//!     polygonPoints / point1…n
//!     nameIndicator / Note     text "field01&#xA;2.49 ha"
//!     teleportIndicator
//! ```

pub mod config;
pub mod edit;
pub mod geom;
pub mod paint;

use std::collections::{HashMap, HashSet};

use glam::{Vec2, Vec3};

use crate::document::MapDocument;
use crate::NodeId;

/// UserAttribute-Wert, an dem GE die Feld-Wurzel erkennt.
pub const FIELDS_ROOT_CALLBACK: &str = "FieldUtil.onCreate";
/// Flächenschwelle (m²) für „Polygonpunkte vereinfachen“ (GE `POLYGON_SIMPLIFY_AREA_THRESHOLD`).
pub const SIMPLIFY_THRESHOLD: f32 = 5.0;
/// Zeilenumbruch im Notiz-Text, wie GE ihn speichert (in der Datei `&amp;#xA;`) [V mapUS].
pub const NOTE_NEWLINE: &str = "&#xA;";

#[derive(Clone, Debug, PartialEq)]
pub struct FieldPoint {
    pub node: NodeId,
    /// Weltposition.
    pub world: Vec3,
}

/// Ein Feld (Node mit UserAttribute `polygonIndex`).
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub node: NodeId,
    pub name: String,
    /// Index unter der Feld-Wurzel (GE: Farmland-ID beim „Felder in Ackerland verwandeln“ = Index + 1).
    pub index: usize,
    pub world: Vec3,
    pub polygon: Option<NodeId>,
    pub points: Vec<FieldPoint>,
    pub name_indicator: Option<NodeId>,
    pub teleport_indicator: Option<NodeId>,
    /// Einzige `<Note>` unter dem nameIndicator (wie GE: nur bei genau einem Kind).
    pub note: Option<NodeId>,
    /// Alle UserAttributes (Name → Wert).
    pub attributes: Vec<(String, String)>,
}

impl Field {
    /// Polygon in Welt-x/z.
    pub fn polygon_xz(&self) -> Vec<Vec2> {
        self.points.iter().map(|p| Vec2::new(p.world.x, p.world.z)).collect()
    }

    pub fn area_ha(&self) -> f32 {
        geom::area_ha(&self.polygon_xz())
    }

    pub fn label(&self) -> Option<Vec2> {
        let p = self.polygon_xz();
        if p.len() < 3 {
            return None;
        }
        geom::polylabel(&p, 1.0)
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// Notiz-Text, den GE schreibt: `"<name>&#xA;<ha> ha"`.
    pub fn note_text(&self) -> String {
        note_text(&self.name, self.area_ha())
    }
}

pub fn note_text(name: &str, ha: f32) -> String {
    format!("{name}{NOTE_NEWLINE}{ha:.2} ha")
}

/// Alle Felder unter der Feld-Wurzel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FieldSet {
    pub root: Option<NodeId>,
    pub fields: Vec<Field>,
    /// Kinder der Wurzel, die keine Felder sind (GE-Warnung).
    pub others: Vec<NodeId>,
}

impl FieldSet {
    pub fn by_node(&self, node: NodeId) -> Option<&Field> {
        self.fields.iter().find(|f| f.node == node)
    }

    pub fn total_ha(&self) -> f32 {
        self.fields.iter().map(Field::area_ha).sum()
    }
}

impl MapDocument {
    /// `nodeId` → `<UserAttribute>`-Element (einmal aufbauen statt je Node suchen).
    fn user_attribute_index(&self) -> HashMap<u32, NodeId> {
        let d = self.document();
        let Some(ua) = d.find(d.root(), "UserAttributes") else { return HashMap::new() };
        d.children(ua)
            .filter(|&c| d.tag(c) == "UserAttribute")
            .filter_map(|c| Some((d.get_raw(c, "nodeId")?.trim().parse().ok()?, c)))
            .collect()
    }

    fn user_attrs_of(&self, index: &HashMap<u32, NodeId>, node: NodeId) -> Vec<(String, String)> {
        let Some(&el) = self.node_id_attr(node).and_then(|id| index.get(&id)) else { return Vec::new() };
        let d = self.document();
        d.children(el)
            .filter(|&c| d.tag(c) == "Attribute")
            .map(|c| (self.attr(c, "name").unwrap_or_default(), self.attr(c, "value").unwrap_or_default()))
            .collect()
    }

    /// Feld-Wurzel: erster Scene-Node (Pre-Order) mit UserAttribute `onCreate = "FieldUtil.onCreate"`.
    pub fn fields_root(&self) -> Option<NodeId> {
        let d = self.document();
        let is_callback = |c: &NodeId| d.get(*c, "name").as_deref() == Some("onCreate") && d.get(*c, "value").as_deref() == Some(FIELDS_ROOT_CALLBACK);
        let marked = self.user_attribute_index().into_iter().filter(|(_, el)| d.children(*el).any(|c| d.tag(c) == "Attribute" && is_callback(&c)));
        marked.filter_map(|(id, _)| self.find_by_node_id(id)).min_by_key(|&n| self.scene_position(n))
    }

    /// Relativer GIANTS-Indexpfad (`"0"`, `"1|2"`) ab `base`.
    pub fn node_by_relative_path(&self, base: NodeId, path: &str) -> Option<NodeId> {
        let mut n = base;
        for p in path.split('|').map(str::trim).filter(|p| !p.is_empty()) {
            n = self.children_iter(n).nth(p.parse().ok()?)?;
        }
        Some(n)
    }

    /// Relativer Indexpfad von `base` zu `node` (Nachfahre).
    pub fn relative_path(&self, base: NodeId, node: NodeId) -> Option<String> {
        let mut parts = Vec::new();
        let mut n = node;
        while n != base {
            let p = self.parent(n)?;
            parts.push(self.children(p).iter().position(|&c| c == n)?.to_string());
            n = p;
        }
        parts.reverse();
        Some(parts.join("|"))
    }

    /// Alle Felder (leer ohne Feld-Wurzel).
    pub fn field_set(&self) -> FieldSet {
        let index = self.user_attribute_index();
        let Some(root) = self.fields_root() else { return FieldSet::default() };
        let mut set = FieldSet { root: Some(root), ..Default::default() };
        for (i, node) in self.children(root).into_iter().enumerate() {
            let attributes = self.user_attrs_of(&index, node);
            let get = |k: &str| attributes.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
            let Some(poly_path) = get("polygonIndex") else {
                set.others.push(node);
                continue;
            };
            let polygon = self.node_by_relative_path(node, &poly_path);
            let points = polygon
                .map(|p| {
                    self.children(p)
                        .into_iter()
                        .map(|c| FieldPoint { node: c, world: self.world_matrix(c).map_or(Vec3::ZERO, |m| m.w_axis.truncate()) })
                        .collect()
                })
                .unwrap_or_default();
            let name_indicator = get("nameIndicatorIndex").and_then(|p| self.node_by_relative_path(node, &p));
            let teleport_indicator = get("teleportIndicatorIndex").and_then(|p| self.node_by_relative_path(node, &p));
            let note = name_indicator.and_then(|n| {
                let c = self.children(n);
                (c.len() == 1 && self.tag(c[0]) == "Note").then(|| c[0])
            });
            set.fields.push(Field {
                node,
                name: self.name(node),
                index: i,
                world: self.world_matrix(node).map_or(Vec3::ZERO, |m| m.w_axis.truncate()),
                polygon,
                points,
                name_indicator,
                teleport_indicator,
                note,
                attributes,
            });
        }
        set
    }

    /// Feld, zu dem `node` gehört (der Node selbst oder ein Vorfahre mit `polygonIndex`).
    pub fn field_of(&self, node: NodeId) -> Option<NodeId> {
        self.fields_of(&[node]).pop()
    }

    /// Felder, zu denen `nodes` gehören, jedes einmal.
    pub fn fields_of(&self, nodes: &[NodeId]) -> Vec<NodeId> {
        let d = self.document();
        let has_polygon = |(_, el): &(u32, NodeId)| d.children(*el).any(|c| d.tag(c) == "Attribute" && d.get_raw(c, "name") == Some("polygonIndex"));
        let fields: HashSet<u32> = self.user_attribute_index().into_iter().filter(has_polygon).map(|(id, _)| id).collect();
        let is_field = |n: &NodeId| self.node_id_attr(*n).is_some_and(|id| fields.contains(&id));
        let mut seen = HashSet::new();
        let field = |&n: &NodeId| std::iter::successors(Some(n), |&n| self.parent(n)).find(is_field);
        nodes.iter().filter_map(field).filter(|&f| seen.insert(f)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn map_us_fields_match_ge_notes() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let map = MapDocument::open_with(&p, crate::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let t = std::time::Instant::now();
        let set = map.field_set();
        eprintln!("mapUS field_set: {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
        assert_eq!(map.name(set.root.unwrap()), "fields");
        assert_eq!(set.fields.len(), 77);
        assert!(set.others.is_empty());
        let mut matched = 0;
        for f in &set.fields {
            assert!(f.points.len() >= 4, "{}", f.name);
            let note = map.attr(f.note.expect("Note"), "text").unwrap();
            assert_eq!(note, f.note_text(), "{}", f.name);
            matched += 1;
            let l = f.label().unwrap();
            assert!(geom::contains(&f.polygon_xz(), l), "{} Label im Polygon", f.name);
        }
        assert_eq!(matched, 77);
        let f1 = &set.fields[0];
        assert_eq!(f1.name, "field1");
        assert_eq!(map.field_of(f1.points[3].node), Some(f1.node));
        assert_eq!(map.relative_path(f1.node, f1.points[2].node).as_deref(), Some("0|2"));
        assert_eq!(f1.teleport_indicator, f1.name_indicator, "mapUS: teleportIndicatorIndex = 1");
    }
}
