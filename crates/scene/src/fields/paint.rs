//! Malende Field-Toolkit-Aktionen auf den Data Planes (Boden, Foliage, Farmlands) + Sortieren + Validierung.
//! Jede öffentliche Aktion ist ein Undo-Schritt (Szene und Planes gemeinsam).

use std::collections::HashMap;

use glam::Vec2;

use super::{geom, Field, SIMPLIFY_THRESHOLD};
use crate::document::MapDocument;
use crate::planes::{PlaneDef, PlaneKind};
use crate::{NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Lage der Data Planes: Kantenlänge (m) und Weltposition des Terrain-Ursprungs (x/z).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainFrame {
    pub size: f32,
    pub origin: Vec2,
}

/// Ergebnis je Plane.
#[derive(Clone, Debug, PartialEq)]
pub struct PaintReport {
    pub plane: String,
    pub pixels: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// Prüfergebnis zu einem Feld.
#[derive(Clone, Debug, PartialEq)]
pub enum IssueKind {
    TooFewPoints,
    DuplicatePoint { point: NodeId },
    TooDense { points: usize },
    NodeOutsidePolygon,
    NoFarmland,
    SharedFarmland { farmland: u32, other: NodeId },
    TouchesFarmland { farmland: u32, pixels: usize },
    NameMismatch { expected: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldIssue {
    pub field: NodeId,
    pub severity: Severity,
    pub kind: IssueKind,
    pub text: String,
}

/// Gruppe „GroundType“ von terrainDetail (Fallback: Kanäle 0–3 wie das GE-Skript).
pub const GROUND_LAYER: &str = "terrainDetail";
pub const FARMLAND_LAYER: &str = "farmlands";

impl MapDocument {
    /// Kantenlänge des Terrains aus der Heightmap (`(Breite − 1) · unitsPerPixel`) und Weltlage.
    pub fn terrain_frame(&self) -> Option<TerrainFrame> {
        let t = self.terrain_node()?;
        let doc = self.document();
        let (upp, _) = self.terrain_scale(t);
        let (w, h) = match self.heightmap() {
            Some(g) => (g.width, g.height),
            None => {
                let hm = doc.get(t, "heightMapId").and_then(|v| v.trim().parse::<u32>().ok()).and_then(|id| self.file(id))?;
                let (w, h) = terrain::png_io::image_size(&hm.path).ok()?;
                (w as usize, h as usize)
            }
        };
        let origin = self.world_matrix(t).map_or(glam::Vec3::ZERO, |m| m.w_axis.truncate());
        Some(TerrainFrame { size: (w.max(h).saturating_sub(1)) as f32 * upp, origin: Vec2::new(origin.x, origin.z) })
    }

    fn require_frame(&self) -> Result<TerrainFrame> {
        self.terrain_frame().ok_or_else(|| SceneError::Invalid(t!("no terrain or heightmap not readable").into()))
    }

    fn fields_for(&self, nodes: &[NodeId]) -> Result<Vec<Field>> {
        let set = self.field_set();
        if set.root.is_none() {
            return Err(SceneError::Invalid(t!("no field root (UserAttribute onCreate = FieldUtil.onCreate)").into()));
        }
        let mut out: Vec<Field> = Vec::new();
        for &n in nodes {
            let f = self.field_of(n).and_then(|f| set.by_node(f)).ok_or_else(|| SceneError::Invalid(t!("{} is not a field", self.name(n))))?;
            if !out.iter().any(|x| x.node == f.node) {
                out.push(f.clone());
            }
        }
        Ok(out)
    }

    /// Texel des Felds in einer Plane – GE-Regel je Layer-Art ([V] T8, siehe `terrain::raster`).
    fn field_raster(f: &Field, frame: TerrainFrame, n: usize, kind: PlaneKind) -> terrain::raster::Raster {
        let pts: Vec<(f32, f32)> = f.polygon_xz().iter().map(|p| (p.x - frame.origin.x, p.y - frame.origin.y)).collect();
        let grow = if kind == PlaneKind::Info { terrain::raster::GROW_INFO_LAYER } else { terrain::raster::GROW_DENSITY_MAP };
        terrain::raster::polygon_ge(&pts, frame.size, n, grow)
    }

    /// Setzt im Polygon jedes Felds die Bits `first..first+num` von `def` auf `value(feld)`.
    fn paint_fields(&mut self, label: &str, fields: &[Field], def: &PlaneDef, first: u32, num: u32, value: &dyn Fn(&Field) -> u32) -> Result<usize> {
        let frame = self.require_frame()?;
        self.load_plane(def.file_id)?;
        let n = self.plane(def.file_id).map_or(0, |p| p.width());
        let mut total = 0;
        for f in fields {
            if f.points.len() < 3 {
                continue;
            }
            let r = Self::field_raster(f, frame, n, def.kind);
            if r.is_empty() {
                continue;
            }
            let v = value(f);
            total += self.edit_plane(def.file_id, label, [r.x0, r.y0, r.w, r.h], |img, _| {
                for (x, y) in r.texels() {
                    img.set_bits(x, y, first, num, v);
                }
            })?;
        }
        Ok(total)
    }

    fn plane_or_err(&self, name: &str) -> Result<PlaneDef> {
        self.plane_def_by_name(name).ok_or_else(|| SceneError::Invalid(t!("Layer {name:?} not found")))
    }

    /// GE „Felder neu malen“: GroundType im Polygon = `value` (GE: 2 = Cultivated; 0 = „Felder löschen“).
    pub fn paint_field_ground(&mut self, fields: &[NodeId], value: u32) -> Result<PaintReport> {
        self.paint_field_ground_with_angle(fields, value, None)
    }

    /// Wie [`Self::paint_field_ground`], dazu optional die Bearbeitungsrichtung (Gruppe „GroundAngle“, Fallback
    /// Kanäle 4–6; Wert · 180° / 2^Kanäle, siehe docs/format/terrain.md „Feldboden“). Ein Undo-Schritt.
    pub fn paint_field_ground_with_angle(&mut self, fields: &[NodeId], value: u32, angle: Option<u32>) -> Result<PaintReport> {
        let fs = self.fields_for(fields)?;
        let def = self.plane_or_err(GROUND_LAYER)?;
        let (first, num) = def.group("GroundType").map_or((0, 4), |g| (g.first_channel, g.num_channels));
        let label = if value == 0 { t!("Clear field ground") } else { t!("Repaint fields") };
        let pixels = self.with_transaction(label, |m| {
            let mut n = m.paint_fields(label, &fs, &def, first, num, &|_| value)?;
            if let Some(a) = angle {
                let (af, an) = def.group("GroundAngle").map_or((4, 3), |g| (g.first_channel, g.num_channels));
                let a = a.min(terrain::grid::bit_mask(an));
                n = n.max(m.paint_fields(label, &fs, &def, af, an, &|_| a)?);
            }
            Ok::<_, SceneError>(n)
        })?;
        Ok(PaintReport { plane: def.name, pixels })
    }

    /// „Clear Foliage“: **alle** FoliageMultiLayer (Früchte, Büsche, Unkraut, Steine, …) im Polygon auf 0 –
    /// Typindex und Zustand. Boden und Info-Layer bleiben.
    pub fn clear_field_foliage(&mut self, fields: &[NodeId]) -> Result<Vec<PaintReport>> {
        let fs = self.fields_for(fields)?;
        let defs: Vec<PlaneDef> = self.plane_defs().into_iter().filter(|d| d.kind == PlaneKind::Foliage).collect();
        if defs.is_empty() {
            return Err(SceneError::Invalid(t!("no FoliageMultiLayer").into()));
        }
        self.with_transaction(t!("Remove foliage"), |m| {
            let mut out = Vec::new();
            for d in &defs {
                let bits = d.num_channels.max(1);
                let pixels = m.paint_fields(t!("Remove foliage"), &fs, d, 0, bits, &|_| 0)?;
                out.push(PaintReport { plane: d.name.clone(), pixels });
            }
            Ok(out)
        })
    }

    /// GE „Felder in Ackerland verwandeln“: farmlands im Polygon = Index unter der Feld-Wurzel + 1.
    pub fn paint_field_farmlands(&mut self, fields: &[NodeId]) -> Result<PaintReport> {
        let fs = self.fields_for(fields)?;
        let def = self.plane_or_err(FARMLAND_LAYER)?;
        let num = def.num_channels.max(1);
        let pixels = self.with_transaction(t!("Paint farmland##undo"), |m| m.paint_fields(t!("Paint farmland##undo"), &fs, &def, 0, num, &|f| f.index as u32 + 1))?;
        Ok(PaintReport { plane: def.name, pixels })
    }

    /// Farmland-ID an Welt-x/z (lädt die Plane).
    pub fn farmland_at(&mut self, x: f32, z: f32) -> Result<u32> {
        let frame = self.require_frame()?;
        let def = self.plane_or_err(FARMLAND_LAYER)?;
        self.load_plane(def.file_id)?;
        let img = self.plane(def.file_id).expect("geladen");
        Ok(sample(img, frame, x, z).unwrap_or(0))
    }

    /// GE „Felder sortieren“: Leserichtung (Zeilen nach z, darin nach x), Namen `field01…`, Reihenfolge unter der
    /// Wurzel und Farmland-IDs (alte ID am Label-Punkt → neuer Index) umnummerieren. Ein Undo-Schritt.
    pub fn sort_fields(&mut self, highest_z_first: bool) -> Result<usize> {
        let set = self.field_set();
        let frame = self.require_frame()?;
        let def = self.plane_or_err(FARMLAND_LAYER)?;
        self.load_plane(def.file_id)?;
        let fields: Vec<&Field> = set.fields.iter().filter(|f| f.points.len() >= 3).collect();
        let entries: Vec<geom::OrderEntry> = fields
            .iter()
            .map(|f| {
                let (lo, hi) = geom::bounds(&f.polygon_xz()).expect("≥ 3 Punkte");
                geom::OrderEntry { center_x: (lo.x + hi.x) * 0.5, min_z: lo.y, max_z: hi.y }
            })
            .collect();
        let order = geom::reading_order(&entries, highest_z_first);
        let img = self.plane(def.file_id).expect("geladen");
        let mut mapping: HashMap<u32, u32> = HashMap::new();
        for (new_index, &i) in order.iter().enumerate() {
            let f = fields[i];
            let old = f.label().and_then(|l| sample(img, frame, l.x, l.y)).unwrap_or(0);
            if old > 0 {
                mapping.insert(old, new_index as u32 + 1);
            }
        }
        let nodes: Vec<NodeId> = order.iter().map(|&i| fields[i].node).collect();
        let num = def.num_channels.max(1);
        self.with_transaction(t!("Sort fields"), |m| {
            m.reorder_fields(&nodes)?;
            for (k, &n) in nodes.iter().enumerate() {
                m.rename_field(n, &format!("field{:02}", k + 1))?;
            }
            if mapping.iter().any(|(a, b)| a != b) {
                let w = m.plane(def.file_id).map_or(0, |p| p.width());
                let h = m.plane(def.file_id).map_or(0, |p| p.height());
                m.edit_plane(def.file_id, t!("Sort fields"), [0, 0, w, h], |img, _| {
                    for y in 0..h {
                        for x in 0..w {
                            let v = img.get_bits(x, y, 0, num);
                            if let Some(&nv) = mapping.get(&v) {
                                img.set_bits(x, y, 0, num, nv);
                            }
                        }
                    }
                })?;
            }
            Ok(nodes.len())
        })
    }

    /// GE „Felder umbenennen“: Name = `fieldNN` der Farmland-ID am Label-Punkt; bei allen Feldern danach
    /// natürliche Sortierung unter der Wurzel. Felder ohne Farmland bleiben. Rückgabe: umbenannte Felder.
    pub fn rename_fields_by_farmland(&mut self, fields: &[NodeId]) -> Result<usize> {
        let fs = self.fields_for(fields)?;
        let all = fs.len() == self.field_set().fields.len();
        let mut renames = Vec::new();
        for f in &fs {
            let Some(l) = f.label() else { continue };
            let id = self.farmland_at(l.x, l.y)?;
            if id > 0 {
                renames.push((f.node, format!("field{id:02}")));
            }
        }
        self.with_transaction(t!("Rename fields"), |m| {
            let mut n = 0;
            for (node, name) in &renames {
                if m.name(*node) != *name {
                    n += 1;
                }
                m.rename_field(*node, name)?;
            }
            if all {
                let mut order: Vec<(String, NodeId)> = m.field_set().fields.iter().map(|f| (f.name.clone(), f.node)).collect();
                order.sort_by(|a, b| natural_cmp(&a.0, &b.0));
                m.reorder_fields(&order.iter().map(|x| x.1).collect::<Vec<_>>())?;
            }
            Ok(n)
        })
    }

    /// GE „Validieren“ (+ Namens- und Dichte-Prüfung). Lädt die farmlands-Plane.
    pub fn validate_fields(&mut self, fields: Option<&[NodeId]>) -> Result<Vec<FieldIssue>> {
        let set = self.field_set();
        let frame = self.terrain_frame();
        let farm = self.plane_def_by_name(FARMLAND_LAYER);
        if let Some(d) = &farm {
            self.load_plane(d.file_id)?;
        }
        let img = farm.as_ref().and_then(|d| self.plane(d.file_id));
        let num = farm.as_ref().map_or(8, |d| d.num_channels.max(1));
        let mut issues = Vec::new();
        let mut owner: HashMap<u32, NodeId> = HashMap::new();
        for f in &set.fields {
            let selected = fields.is_none_or(|s| s.contains(&f.node));
            let mut push = |severity, kind, text: String| {
                if selected {
                    issues.push(FieldIssue { field: f.node, severity, kind, text: format!("{}: {text}", f.name) });
                }
            };
            let poly = f.polygon_xz();
            if poly.len() < 3 {
                push(Severity::Error, IssueKind::TooFewPoints, t!("fewer than 3 polygon points").into());
                continue;
            }
            for i in geom::duplicate_points(&poly, 1e-4) {
                push(Severity::Error, IssueKind::DuplicatePoint { point: f.points[i].node }, t!("duplicate polygon point {}", self.name(f.points[i].node)));
            }
            if geom::is_reducible(&poly, SIMPLIFY_THRESHOLD) {
                push(Severity::Warning, IssueKind::TooDense { points: poly.len() }, t!("Polygon points too close together ({} points)", poly.len()));
            }
            if !geom::contains(&poly, Vec2::new(f.world.x, f.world.z)) {
                push(Severity::Info, IssueKind::NodeOutsidePolygon, t!("Field node is outside of the polygon").into());
            }
            let (Some(img), Some(frame)) = (img, frame) else { continue };
            let label = f.label().expect("≥ 3 Punkte");
            let id = sample(img, frame, label.x, label.y).unwrap_or(0);
            if id == 0 {
                push(Severity::Error, IssueKind::NoFarmland, t!("is not on any farmland").into());
            } else if let Some(&other) = owner.get(&id) {
                push(Severity::Error, IssueKind::SharedFarmland { farmland: id, other }, t!("Farmland {id} already belongs to {}", self.name(other)));
            } else {
                owner.insert(id, f.node);
            }
            let expected = format!("field{id:02}");
            if id > 0 && f.name != expected && f.name != format!("field{id}") {
                push(Severity::Info, IssueKind::NameMismatch { expected: expected.clone() }, t!("Name does not match farmland {id} (expected {expected})"));
            }
            let r = Self::field_raster(f, frame, img.width(), PlaneKind::Info);
            let mut counts: HashMap<u32, usize> = HashMap::new();
            for (x, y) in r.texels() {
                let v = img.get_bits(x, y, 0, num);
                if v != id {
                    *counts.entry(v).or_default() += 1;
                }
            }
            let mut counts: Vec<(u32, usize)> = counts.into_iter().collect();
            counts.sort_unstable();
            for (v, n) in counts {
                push(Severity::Error, IssueKind::TouchesFarmland { farmland: v, pixels: n }, t!("touches farmland {v} with {n} pixels"));
            }
        }
        Ok(issues)
    }
}

/// Natürliche Sortierung („field2“ < „field10“).
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let split = |s: &str| {
        let d = s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (head, num) = s.split_at(s.len() - d);
        (head.to_lowercase(), num.parse::<u64>().unwrap_or(0), s.to_string())
    };
    split(a).cmp(&split(b))
}

/// Wert einer Plane an Welt-x/z (GE `worldPosToLocalInfoLayerPos`).
pub fn sample(img: &crate::planes::PlaneImage, frame: TerrainFrame, x: f32, z: f32) -> Option<u32> {
    let n = img.width() as f32;
    let px = ((x - frame.origin.x + frame.size * 0.5) / frame.size * n).floor();
    let pz = ((z - frame.origin.y + frame.size * 0.5) / frame.size * img.height() as f32).floor();
    if px < 0.0 || pz < 0.0 || px >= n || pz >= img.height() as f32 {
        return None;
    }
    Some(img.get(px as usize, pz as usize))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// mapUS: Feld-Polygone gegen die echte farmlands-GRLE. Ergebnis in `docs/plans/field-toolkit.md`.
    #[test]
    fn map_us_validation_summary() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let mut map = MapDocument::open_with(&p, crate::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let frame = map.terrain_frame().unwrap();
        assert_eq!(frame.size, 2048.0);
        let t = std::time::Instant::now();
        let issues = map.validate_fields(None).unwrap();
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let mut by_kind: std::collections::BTreeMap<String, usize> = Default::default();
        for i in &issues {
            let k = format!("{:?}", i.kind);
            *by_kind.entry(k.split([' ', '{']).next().unwrap().to_string()).or_default() += 1;
        }
        eprintln!("mapUS Validierung {ms:.0} ms: {by_kind:?}");
        for i in issues.iter().filter(|i| i.severity >= Severity::Warning).take(8) {
            eprintln!("  {}", i.text);
        }
        // [V] Kein mapUS-Feld überdeckt Pixel eines fremden Farmlands (Rasterregel „Texelmitte“ passt dazu).
        assert!(!issues.iter().any(|i| matches!(i.kind, IssueKind::SharedFarmland { .. } | IssueKind::TouchesFarmland { .. } | IssueKind::NoFarmland)));
    }
}

#[cfg(test)]
mod map_us_paint {
    use super::*;
    use std::path::Path;

    /// Nutzerbericht 2026-12-10: auf mapUS „Cultivated malen“ / „Farmland malen“ ohne sichtbare Wirkung.
    #[test]
    fn map_us_ground_and_farmland_paint_change_pixels() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let mut map = MapDocument::open_with(&p, crate::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let c = glam::Vec3::new(-576.0, 0.0, 448.0);
        let pts: Vec<glam::Vec3> = [(-20.0, -20.0), (20.0, -20.0), (20.0, 20.0), (-20.0, 20.0)].iter().map(|&(x, z)| c + glam::Vec3::new(x, 0.0, z)).collect();
        let f = map.create_field(&pts, c).unwrap();
        let g = map.paint_field_ground(&[f], 2).unwrap();
        eprintln!("Boden: {g:?}");
        assert!(g.pixels > 6000, "{g:?}");
        let fl = map.paint_field_farmlands(&[f]).unwrap();
        eprintln!("Farmland: {fl:?}");
        assert!(fl.pixels > 300, "{fl:?}");
        assert_eq!(map.farmland_at(c.x, c.z).unwrap(), map.field_set().by_node(f).unwrap().index as u32 + 1);
    }
}
