//! Fluss aus einer Spline: Wasserfläche als Band entlang der Kurve, wie im Basegame doppelt angelegt.
//!
//! - `waterSimulation`: die sichtbare Fläche mit Wassersimulation und Kollision
//! - `waterInMirror`: dieselben Meshes mit einfachem Material, nur in Rückspiegeln zu sehen (`objectMask 0x8000`)
//!
//! Vorlage sind die Seen und Bäche von mapUS und mapEU, siehe `docs/format/water.md`. Die Einstellungen stehen als
//! JSON an der Spline, der erzeugte Fluss trägt deren Id: Erneutes Erzeugen ersetzt ihn an Ort und Stelle.

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use shapes::Entity;

use crate::command::Command;
use crate::document::MapDocument;
use crate::graph::NodeKind;
use crate::ground_probe::TerrainHeight;
use crate::insert::{Builder, PrimitiveMesh};
use crate::roads::{from_json, pairs, to_json, triple};
use crate::spline::Curve;
use crate::{NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Einstellungen an der Spline (JSON).
pub const RIVER_ATTRIBUTE: &str = "river";
/// Id des Flusses an der erzeugten Gruppe.
pub const SOURCE_ATTRIBUTE: &str = "riverSource";

const SHADER: &str = "$data/shaders/oceanShader.xml";
const NORMAL_MAP: &str = "$data/maps/textures/shared/water_normal.png";
/// Strömung (1, 1) an jeder Stelle. Die UVs liegen dafür um 45° gedreht, siehe [`section_mesh`].
const FLOW_MAP: &str = "$data/shared/white_diffuse.png";
/// `uvScaleSpeedDistort.w`: Verschiebung je Durchgang in Kacheln der Normal Map.
const DISTORT: f32 = 0.35;
/// Länge eines Teilstücks (m), damit die Sichtweite greift und die Koordinaten klein bleiben.
const SECTION: f32 = 100.0;
const PARTS: [&str; 2] = ["waterSimulation", "waterInMirror"];

/// Aussehen des Wassers, Werte aus dem Basegame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Water {
    /// Trüb und tief wie die Seen von mapUS.
    #[default]
    River,
    /// Flach wie die Teiche von mapUS.
    Pond,
    /// Klar wie die Bäche von mapUS.
    Creek,
}

impl Water {
    pub const ALL: [Water; 3] = [Water::River, Water::Pond, Water::Creek];

    /// `underwaterFogDepth` und `depthScale`.
    fn depth(self) -> (&'static str, &'static str) {
        match self {
            Water::River => ("2.4 2.5 1.3 1", "0.4"),
            Water::Pond => ("0.5 0.9 0.2 1", "0.2"),
            Water::Creek => ("0.5 5 5 1", "0.01"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct River {
    /// Eindeutig in der Map, 0 = noch nicht vergeben.
    pub id: u32,
    pub width: f32,
    /// Abstand der Querschnitte (m).
    pub step: f32,
    /// Höhe aus dem Terrain unter der Spline statt von der Spline selbst.
    pub on_terrain: bool,
    /// Wasserspiegel über Terrain bzw. Spline (m).
    pub offset: f32,
    /// Über so viele Meter wird die Terrainhöhe gemittelt.
    pub smoothing: f32,
    pub water: Water,
    /// Strömung in Laufrichtung; ohne sie nur Wellen wie auf einem See.
    pub flow: bool,
    /// m/s.
    pub speed: f32,
    /// Strömung gegen die Laufrichtung der Spline.
    pub reverse: bool,
    /// Größe einer Kachel der Wellentextur (m), nur mit Strömung.
    pub waves: f32,
}

impl Default for River {
    fn default() -> Self {
        Self { id: 0, width: 10.0, step: 2.0, on_terrain: false, offset: 0.0, smoothing: 30.0, water: Water::River, flow: true, speed: 0.5, reverse: false, waves: 4.0 }
    }
}

impl River {
    fn check(&self) -> Result<()> {
        let ok = [(self.width, 0.1, 1000.0), (self.step, 0.25, 100.0), (self.offset, -1000.0, 1000.0), (self.smoothing, 0.0, 1000.0), (self.speed, 0.0, 20.0), (self.waves, 0.1, 100.0)];
        match ok.iter().all(|(v, lo, hi)| (*lo..=*hi).contains(v)) {
            true => Ok(()),
            false => Err(SceneError::Invalid("Einstellungen des Flusses liegen außerhalb des erlaubten Bereichs".into())),
        }
    }

    /// Alles, wovon die Materialien abhängen.
    fn look(&self) -> (Water, bool, f32, f32) {
        (self.water, self.flow, self.speed, self.waves)
    }

    /// `uvScaleSpeedDistort`: Kacheln je 0,1 UV, Durchgänge je Sekunde, Verschiebung je Durchgang. Die Strömung (1, 1)
    /// ist √2 lang, also legt das Wasser je Durchgang √2 · DISTORT Kacheln zurück.
    fn flow_parameter(&self) -> String {
        let scale = 1.0 / self.waves;
        let speed = self.speed / (std::f32::consts::SQRT_2 * DISTORT * self.waves);
        let n = |v: f32| ((v * 1e4).round() / 1e4).to_string();
        format!("{} {} {} {}", n(scale), n(scale), n(speed), n(DISTORT))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RiverReport {
    pub node: NodeId,
    pub sections: usize,
    pub length: f32,
}

/// Querschnitt: linkes und rechtes Ufer, Weg ab dem Anfang.
#[derive(Clone, Copy, Debug)]
struct Row {
    edges: [Vec3; 2],
    normal: Vec3,
    s: f32,
}

/// Gleitender Mittelwert über ±`window`/2, an den Enden mit kleinerem Fenster: Anfang und Ende bleiben.
fn smooth(h: &[f32], step: f32, window: f32, closed: bool) -> Vec<f32> {
    let n = h.len();
    let reach = (window / 2.0 / step).round() as usize;
    (0..n).map(|i| {
        if closed && n > 2 {
            // erster und letzter Querschnitt sind derselbe
            let (m, r) = (n - 1, reach.min((n - 2) / 2));
            return (0..=2 * r).map(|k| h[(i + m * 2 + k - r) % m]).sum::<f32>() / (2 * r + 1) as f32;
        }
        let r = reach.min(i).min(n - 1 - i);
        h[i - r..=i + r].iter().sum::<f32>() / (2 * r + 1) as f32
    }).collect()
}

fn rows(curve: &Curve, r: &River, terrain: TerrainHeight) -> Vec<Row> {
    let length = curve.length();
    let n = (length / r.step).ceil().max(1.0) as usize;
    let step = length / n as f32;
    let at: Vec<f32> = (0..=n).map(|i| i as f32 * step).collect();
    // Das Ende einer geschlossenen Spline ist wieder ihr Anfang
    let samples = curve.sample(&at);
    let mut heights: Vec<f32> = samples.iter().map(|(p, _)| p.y).collect();
    if let Some(ground) = terrain.filter(|_| r.on_terrain) {
        heights = samples.iter().map(|(p, _)| ground(p.x, p.z).unwrap_or(p.y)).collect();
        heights = smooth(&heights, step, r.smoothing, curve.is_closed());
    }
    let mut last = Vec3::X;
    let mut out: Vec<Row> = Vec::with_capacity(n + 1);
    for (i, ((p, d), h)) in samples.iter().zip(&heights).enumerate() {
        let dir = Vec3::new(d.x, 0.0, d.z).try_normalize().unwrap_or(last);
        last = dir;
        let side = Vec3::new(-dir.z, 0.0, dir.x);
        let centre = Vec3::new(p.x, h + r.offset, p.z);
        let mut edges = [centre - side * (r.width * 0.5), centre + side * (r.width * 0.5)];
        // Innen in einer zu engen Kurve liefe das Ufer rückwärts und die Fläche läge doppelt
        if let Some(prev) = out.last() {
            for (e, old) in edges.iter_mut().zip(prev.edges) {
                if (*e - old).dot(dir) < 0.0 {
                    *e = Vec3::new(old.x, e.y, old.z);
                }
            }
        }
        let (a, b) = (i.saturating_sub(1), (i + 1).min(n));
        let slope = (heights[b] - heights[a]) / ((b - a) as f32 * step).max(1e-6);
        out.push(Row { edges, normal: (Vec3::Y - dir * slope).normalize(), s: at[i] });
    }
    out
}

/// Ein Teilstück um `origin`. Die Flow Map ist überall weiß, die Strömung läuft also entlang (1, 1) im UV-Raum: Diese
/// Richtung zeigt hier flussabwärts. 0,1 UV = 1 m, weil der Shader mit 10 malnimmt.
fn section_mesh(rows: &[Row], r: &River, origin: Vec3, to_local: impl Fn(Vec3) -> Vec3, turn: impl Fn(Vec3) -> Vec3) -> PrimitiveMesh {
    let columns = (r.width / r.step).ceil().clamp(1.0, 8.0) as usize;
    let mut b = Builder::default();
    let sign = if r.reverse { -1.0 } else { 1.0 };
    let mut previous: Vec<u32> = Vec::new();
    for row in rows {
        let line: Vec<u32> = (0..=columns).map(|c| {
            let k = c as f32 / columns as f32;
            let (s, t) = (sign * row.s, sign * (k - 0.5) * r.width);
            let uv = Vec2::new(s + t, s - t) * (0.1 * std::f32::consts::FRAC_1_SQRT_2);
            b.vertex(to_local(row.edges[0].lerp(row.edges[1], k)) - origin, turn(row.normal), uv)
        }).collect();
        for (p, q) in previous.windows(2).zip(line.windows(2)) {
            b.tri(p[0], p[1], q[1]);
            b.tri(p[0], q[1], q[0]);
        }
        previous = line;
    }
    b.geometry()
}

impl MapDocument {
    /// Einstellungen des Flusses an einer Spline; `None`, wenn es (noch oder wieder) keinen gibt.
    pub fn river(&self, spline: NodeId) -> Option<River> {
        let r = self.river_settings(spline)?;
        self.river_group(r.id).map(|_| r)
    }

    fn river_settings(&self, spline: NodeId) -> Option<River> {
        self.spline(spline)?;
        let r: River = from_json(&self.string_attribute(spline, RIVER_ATTRIBUTE)?)?;
        // Eine kopierte Spline trägt die Id ihres Originals, der Fluss gehört aber der ersten
        let owner = self.river_ids().into_iter().find(|(_, id)| *id == r.id)?.0;
        (r.id != 0 && owner == spline).then_some(r)
    }

    /// Splines mit Flusseinstellungen und deren Id, in Szenenreihenfolge.
    fn river_ids(&self) -> Vec<(NodeId, u32)> {
        let index = self.user_attribute_index();
        let nodes = self.nodes_of_kind(NodeKind::Shape).filter(|&n| self.node_id_attr(n).is_some_and(|id| index.contains_key(&id)));
        nodes.filter_map(|n| {
            let text = self.user_attributes_in(&index, n).into_iter().find(|a| a.name == RIVER_ATTRIBUTE)?.value;
            Some((n, from_json::<River>(&text)?.id))
        }).collect()
    }

    fn rivers_root(&self) -> Option<NodeId> {
        self.roots().into_iter().find(|&n| self.tag(n) == "TransformGroup" && self.name(n) == "rivers")
    }

    fn river_group(&self, id: u32) -> Option<NodeId> {
        self.generated(self.rivers_root()?, SOURCE_ATTRIBUTE).into_iter().find(|(_, v)| v.parse() == Ok(id)).map(|(n, _)| n)
    }

    /// Erzeugt den Fluss entlang `spline` oder ersetzt ihn. Ein Undo-Schritt.
    pub fn set_river(&mut self, spline: NodeId, settings: &River, terrain: TerrainHeight) -> Result<RiverReport> {
        settings.check()?;
        let s = self.spline(spline).ok_or_else(|| SceneError::Invalid("Kein Spline gewählt".into()))?;
        let world = self.world_matrix(spline).unwrap_or_default();
        let curve = Curve::of(s, |p| world.transform_point3(p));
        let length = curve.length();
        if !length.is_finite() || length < 0.1 {
            return Err(SceneError::Invalid(format!("{} ist zu kurz für einen Fluss", self.name(spline))));
        }
        let rows = rows(&curve, settings, terrain);
        self.with_transaction("Fluss aus Spline", |m| {
            let old = m.river_settings(spline);
            let ids = m.river_ids();
            let id = match &old {
                Some(o) => o.id,
                None => ids.iter().map(|(_, i)| *i).max().unwrap_or(0) + 1,
            };
            let r = River { id, ..*settings };

            let root = match m.rivers_root() {
                Some(n) => n,
                None => m.create_group("rivers", None)?,
            };
            let group = match m.river_group(id) {
                Some(g) => g,
                None => {
                    let taken: Vec<String> = m.children(root).into_iter().map(|n| m.name(n)).collect();
                    let name = (id..).map(|i| format!("river{i:02}")).find(|n| !taken.contains(n)).expect("endlos");
                    let g = m.create_group(&name, Some(root))?;
                    m.set_user_attribute(g, SOURCE_ATTRIBUTE, "integer", &id.to_string())?;
                    g
                }
            };
            let materials = m.river_materials(&r, old.is_none_or(|o| o.look() != r.look()))?;
            let sections = m.river_sections(group, &rows, &r, materials)?;
            let text = to_json(&r);
            if m.string_attribute(spline, RIVER_ATTRIBUTE).as_ref() != Some(&text) {
                m.set_user_attribute(spline, RIVER_ATTRIBUTE, "string", &text)?;
            }
            Ok(RiverReport { node: group, sections, length })
        })
    }

    /// Entfernt den Fluss samt Meshes und Einstellungen; die Spline bleibt.
    pub fn delete_river(&mut self, spline: NodeId) -> Result<()> {
        let Some(r) = self.river_settings(spline) else { return Ok(()) };
        self.with_transaction("Fluss löschen", |m| {
            if let (Some(root), Some(group)) = (m.rivers_root(), m.river_group(r.id)) {
                m.delete_generated(group)?;
                if m.children(root).is_empty() {
                    m.execute(Command::DeleteNode { node: root })?;
                }
            }
            for part in ["water", "mirror"] {
                let name = material_name(r.id, part);
                if let Some((node, id)) = m.materials().iter().find(|x| x.name == name).map(|x| (x.node, x.material_id)) {
                    if m.material_users(id).is_empty() {
                        m.execute(Command::DeleteNode { node })?;
                    }
                }
            }
            m.remove_user_attribute(spline, RIVER_ATTRIBUTE)
        })
    }

    /// Wasser- und Spiegelmaterial. Vorhandene ändern sich nur mit `write`, sonst bliebe nichts von Anpassungen im
    /// Material-Fenster.
    fn river_materials(&mut self, r: &River, write: bool) -> Result<[u32; 2]> {
        let mut out = [0; 2];
        for (part, id) in ["water", "mirror"].into_iter().zip(&mut out) {
            let name = material_name(r.id, part);
            let old = self.materials().iter().find(|m| m.name == name).map(|m| (m.node, m.material_id));
            let node = match old {
                Some((_, known)) if !write => {
                    *id = known;
                    continue;
                }
                Some((node, known)) => {
                    *id = known;
                    node
                }
                None => {
                    let doc = self.document();
                    let section = doc.find(doc.root(), "Materials").ok_or_else(|| SceneError::Invalid("i3d ohne <Materials>".into()))?;
                    *id = self.next_material_id();
                    let attrs = pairs(&[("name", &name), ("materialId", &id.to_string()), ("diffuseColor", "1 1 1 1"), ("specularColor", "1 1 1")]);
                    let out = self.execute(Command::CreateNode { parent: Some(section), index: None, tag: "Material".into(), attrs })?;
                    out.created.ok_or_else(|| SceneError::Invalid("Material wurde nicht erstellt".into()))?
                }
            };
            let flow = r.flow && part == "water";
            let variation = if flow { Some("flowMap") } else if part == "mirror" { Some("simple") } else { None };
            self.execute(Command::SetCustomShader { material: node, filename: Some(SHADER.into()) })?;
            self.execute(Command::SetAttribute { node, name: "customShaderVariation".into(), value: variation.map(Into::into) })?;
            self.execute(Command::SetMaterialTexture { material: node, slot: "Normalmap".into(), filename: Some(NORMAL_MAP.into()) })?;
            if part == "water" && self.document().find(node, "Refractionmap").is_none() {
                let attrs = pairs(&[("coeff", "1"), ("bumpScale", "0.01"), ("withSSRData", "true")]);
                self.execute(Command::CreateNode { parent: Some(node), index: None, tag: "Refractionmap".into(), attrs })?;
            }
            if flow || self.document().find(node, "Custommap").is_some() {
                self.execute(Command::SetCustomMap { material: node, name: "flowMap".into(), filename: flow.then(|| FLOW_MAP.into()) })?;
            }
            let (fog, scale) = r.water.depth();
            let parameters = [
                ("underwaterFogColor", Some("0.09 0.14 0.11 1".to_string())),
                ("underwaterFogDepth", Some(fog.into())),
                ("depthScale", Some(scale.into())),
                ("uvScaleSpeedDistort", flow.then(|| r.flow_parameter())),
            ];
            for (name, value) in parameters {
                let known = self.materials().iter().any(|m| m.node == node && m.custom_parameters.iter().any(|(n, _)| n == name));
                if value.is_none() && !known {
                    continue;
                }
                self.execute(Command::SetCustomParameter { material: node, name: name.into(), value })?;
            }
        }
        Ok(out)
    }

    fn river_sections(&mut self, group: NodeId, rows: &[Row], r: &River, materials: [u32; 2]) -> Result<usize> {
        // Ein verschobener Fluss kehrt an seine Spline zurück
        for name in ["translation", "rotation", "scale"] {
            if self.attr(group, name).is_some() {
                self.execute(Command::SetAttribute { node: group, name: name.into(), value: None })?;
            }
        }
        let mut parts = [group; 2];
        for (name, node) in PARTS.iter().zip(&mut parts) {
            *node = match self.child_named(group, name) {
                Some(n) => n,
                None => self.create_group(name, Some(group))?,
            };
        }
        let river = self.name(group);
        let world = self.world_matrix(group).unwrap_or_default();
        if world.determinant().abs() < 1e-12 {
            return Err(SceneError::Invalid(format!("{river} ist auf 0 skaliert")));
        }
        let inverse = world.inverse();
        let version = self.shapes_version();
        let intervals = rows.len() - 1;
        let length = rows[intervals].s;
        let count = (length / SECTION).round().clamp(1.0, intervals as f32) as usize;
        let users = self.shape_users();
        let old: [Vec<NodeId>; 2] = parts.map(|p| self.children(p));
        for i in 0..count {
            let part = &rows[i * intervals / count..=(i + 1) * intervals / count];
            let mid = part.iter().flat_map(|x| x.edges).sum::<Vec3>() / (part.len() * 2) as f32;
            let origin = inverse.transform_point3(mid).round();
            let mesh = section_mesh(part, r, origin, |p| inverse.transform_point3(p), |n| inverse.transform_vector3(n).normalize_or(Vec3::Y));
            if mesh.indices.is_empty() {
                return Err(SceneError::Invalid("Die Spline ergibt keine Fläche".into()));
            }
            let name = format!("{river}_{:02}", i + 1);
            let kept = old[0].get(i).and_then(|&n| self.shape_id(n)).filter(|id| users.get(id).copied().unwrap_or(1) <= 2);
            let entity = |id| Entity::Mesh(mesh.to_mesh(&name, id, version));
            let id = match kept {
                Some(id) => {
                    self.set_shape_entity(id, Some(entity(id)))?;
                    id
                }
                None => self.add_shape_entity(entity),
            };
            for (k, parent) in parts.into_iter().enumerate() {
                let own = [("shapeId", id.to_string()), ("materialIds", materials[k].to_string()), ("translation", triple(origin))];
                match old[k].get(i) {
                    // Übrige Attribute gehören dem Nutzer
                    Some(&node) => {
                        for (name, value) in own {
                            if self.attr(node, name).as_deref() != Some(&value) {
                                self.execute(Command::SetAttribute { node, name: name.into(), value: Some(value) })?;
                            }
                        }
                    }
                    None => {
                        let mut attrs = pairs(&[("name", &name), ("castsShadows", "false"), ("receiveShadows", "true"), ("clipDistance", "1500")]);
                        attrs.extend(own.map(|(k, v)| (k.to_string(), v)));
                        attrs.extend(match k {
                            0 => pairs(&[("static", "true"), ("collisionFilterGroup", "0x80000000"), ("collisionFilterMask", "0x1")]),
                            _ => pairs(&[("objectMask", "0x8000")]),
                        });
                        let out = self.execute(Command::CreateNode { parent: Some(parent), index: None, tag: "Shape".into(), attrs })?;
                        let node = out.created.ok_or_else(|| SceneError::Invalid("Wasserfläche wurde nicht erstellt".into()))?;
                        if k == 0 {
                            self.set_user_attribute(node, "onCreate", "scriptCallback", "Environment.onCreateWater")?;
                        }
                    }
                }
            }
        }
        for n in old.iter().flat_map(|o| o.iter().skip(count)) {
            self.delete_generated(*n)?;
        }
        Ok(count)
    }
}

fn material_name(id: u32, part: &str) -> String {
    format!("river{id:02}_{part}_mat")
}
