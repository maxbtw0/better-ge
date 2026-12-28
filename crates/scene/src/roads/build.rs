//! Straßen im Dokument: Einstellungen lesen und schreiben, Meshes, Materialien und Verkehr anlegen.

use std::collections::{HashMap, HashSet};

use glam::{Mat4, Vec2, Vec3};
use rayon::prelude::*;
use shapes::{Entity, Indices, Mesh, MeshKind, MeshTrailer, Spline, SplineKind, Subset};

use super::ground::GroundPreview;
use super::layout::{natural_heights, JunctionInfo, Layout, RoadInput};
use super::crossing::{build_crossing, outlines};
use super::mesh::{build_road, build_roundabout, Instances, Mat, Part, PartKind, RoadMesh};
use super::path::Path;
use super::profile::{plan_key, probe, Profile};
use super::traffic::{Lane, Traffic};
use super::{Network, Road, Surface, JUNCTION_MATCH};
use crate::command::Command;
use crate::document::{MapDocument, NewNode, NewParent};
use crate::graph::NodeKind;
use crate::spline::cvs_from_edit_points;
use crate::{NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Netz-Einstellungen am `roads`-Node (JSON).
pub const ROADS_ATTRIBUTE: &str = "roadToolkit";
/// Straßen-Einstellungen an der Generierungs-Spline (JSON).
pub const ROAD_ATTRIBUTE: &str = "road";
/// Straßen-ID an der erzeugten Straße.
pub const SOURCE_ATTRIBUTE: &str = "roadSource";
/// Ursprüngliches Gelände unter der Straße und der zuletzt angewendete Stand, siehe [`super::profile`].
pub const GROUND_ATTRIBUTE: &str = "roadGround";
const JUNCTION_ATTRIBUTE: &str = "roadJunction";
const SPLINES_GROUP: &str = "splines";
const TRAFFIC_ONCREATE: &str = "TrafficSystem.onCreate";
/// Wie `MapToolkitAI.DEFAULT_TRAFFIC_XML_FILE` sinngemäß: Verkehr der Basegame-Map.
const TRAFFIC_XML: &str = "$data/maps/mapUS/config/trafficSystem.xml";
/// Liegen Anfang und Ende einer neuen Straße näher beieinander, ist sie ein Rundkurs (m).
pub const LOOP_GAP: f32 = 1.0;
/// So viel Platz braucht der Anfang eines Rundkurses zur nächsten Kreuzung (m): Abbiegestreifen samt Verziehung.
const LOOP_ROOM: f32 = 90.0;
/// Stellplätze parkender Autos unter dem TrafficSystem-Node.
const PARKED_CARS: &str = "parkedCars";
/// Namensanfang erzeugter Verkehrs-Splines und -Gruppen.
const TRAFFIC_PREFIX: &str = "roadToolkit_";

/// Eine Straße der Map.
#[derive(Clone, Debug)]
pub struct RoadRef {
    /// Generierungs-Spline.
    pub node: NodeId,
    pub name: String,
    pub road: Road,
}

/// Straße mit abgetasteter Achse; `axis`: Achse und Abstand zu linkem/rechtem Fahrbahnrand je Achspunkt.
#[derive(Clone, Debug)]
pub struct RoadShape {
    pub road: RoadRef,
    pub axis: Option<(Path, Vec<[f32; 2]>)>,
    /// Je Achspunkt, ob linker/rechter Rand in der Fahrbahn einer durchgehenden Straße oder eines Kreisels liegt.
    pub inside: Vec<[bool; 2]>,
}

#[derive(Clone, Debug, Default)]
pub struct RoadOverview {
    pub roads: Vec<RoadShape>,
    pub junctions: Vec<JunctionInfo>,
    /// Straßen, für die erst „Generieren“ das Gelände anpasst.
    pub pending: Vec<NodeId>,
}

/// Maße eines Leitplanken-Modells für [`super::SectionKind::Guardrail`]: Länge, Drehung und Versatz längs.
pub fn guardrail_model(path: &std::path::Path, paths: &crate::PathConfig) -> Result<(f32, f32, f32)> {
    let map = MapDocument::open_with(path, crate::OpenOptions { paths: paths.clone(), load_shapes: true })?;
    let points = map.nodes().iter().flat_map(|&n| {
        let world = map.world_matrix(n).unwrap_or_default();
        let mesh = map.shape_id(n).and_then(|id| map.shape_entity(id)).and_then(|e| e.as_mesh());
        mesh.into_iter().flat_map(move |m| m.positions.iter().map(move |&p| world.transform_point3(Vec3::from(p))))
    });
    let (lo, hi) = crate::math::bounds3(points).ok_or_else(|| SceneError::Invalid(t!("{}: not a mesh", path.display())))?;
    let (size, mid) = (hi - lo, (lo + hi) * 0.5);
    // Längsachse des Modells auf die Fahrtrichtung: +Z ohne Drehung, +X mit −90°
    Ok(if size.z >= size.x { (size.z, 0.0, mid.z) } else { (size.x, -90.0, mid.x) })
}

/// Ergebnis von [`MapDocument::generate_roads`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GenerateReport {
    pub roads: usize,
    pub junctions: usize,
    pub traffic: usize,
    pub heights: usize,
    pub foliage: usize,
    pub texture: usize,
    pub notes: Vec<String>,
}

/// JSON für ein User Attribute: nur ASCII (die i3d ist ISO-8859-1) und ohne `"`, `&`, `<`, `>`, weil der GE Attributwerte
/// unmaskiert speichert und die i3d sonst kein gültiges XML mehr ist. Zeichenketten stehen deshalb in `'…'`.
pub(crate) fn to_json<T: serde::Serialize>(v: &T) -> String {
    let text = serde_json::to_string(v).expect("reine Daten");
    let mut out = String::with_capacity(text.len());
    let mut units = [0u16; 2];
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => out.push('\''),
            '\\' => match chars.next() {
                Some('"') => out.push_str("\\u0022"),
                next => out.extend(['\\'].into_iter().chain(next)),
            },
            c if c.is_ascii() && !['\'', '&', '<', '>'].contains(&c) => out.push(c),
            c => c.encode_utf16(&mut units).iter().for_each(|u| out.push_str(&format!("\\u{u:04x}"))),
        }
    }
    out
}

/// Gegenstück zu [`to_json`]; liest auch die erste Fassung mit `"`.
pub(crate) fn from_json<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    if text.contains('"') { serde_json::from_str(text) } else { serde_json::from_str(&text.replace('\'', "\"")) }.ok()
}

fn number(v: f32) -> String {
    let v = (f64::from(v) * 1e4).round() / 1e4;
    if v == 0.0 { "0".into() } else { v.to_string() }
}

pub(crate) fn triple(v: Vec3) -> String {
    format!("{} {} {}", number(v.x), number(v.y), number(v.z))
}

pub(crate) fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn to_entity(part: &Part, id: u32, version: u8, name: &str, inverse: Mat4, origin: Vec3) -> Mesh {
    let coloured = part.subsets.iter().any(|(m, _)| matches!(m, Mat::Surface(_) | Mat::Yellow));
    let (mut positions, mut normals, mut tangents, mut uvs, mut colors, mut indices, mut subsets) = (vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    for (_, buf) in &part.subsets {
        let g = buf.b.geometry();
        let (first_vertex, first_index) = (positions.len() as u32, indices.len() as u32);
        subsets.push(Subset {
            first_vertex,
            num_vertices: g.positions.len() as u32,
            first_index,
            num_indices: g.indices.len() as u32,
            uv_densities: vec![g.uv_density()],
        });
        positions.extend(g.positions.iter().map(|&p| (inverse.transform_point3(Vec3::from(p)) - origin).to_array()));
        normals.extend(g.normals.iter().map(|&n| inverse.transform_vector3(Vec3::from(n)).normalize_or(Vec3::Y).to_array()));
        tangents.extend(g.tangents.iter().map(|&[x, y, z, w]| {
            let t = inverse.transform_vector3(Vec3::new(x, y, z)).normalize_or(Vec3::X);
            [t.x, t.y, t.z, w]
        }));
        uvs.extend_from_slice(&g.uvs);
        colors.extend_from_slice(&buf.colors);
        indices.extend(g.indices.iter().map(|i| i + first_vertex));
    }
    let centre = positions.iter().fold(Vec3::ZERO, |a, &p| a + Vec3::from(p)) / positions.len().max(1) as f32;
    let radius = positions.iter().map(|&p| Vec3::from(p).distance(centre)).fold(0.0f32, f32::max);
    let n = subsets.len();
    let mut mesh = Mesh {
        kind: MeshKind::Shape,
        name: name.into(),
        id,
        bounding_sphere: Some([centre.x, centre.y, centre.z, radius]),
        options: 0,
        vtx_compression: (version >= 9).then_some(0.0),
        subsets,
        material_slots: (version >= 9).then(|| vec![String::new(); n]),
        indices: Indices::for_vertex_count(indices, positions.len()).expect("Indizes im Bereich"),
        positions,
        normals: Some(normals),
        tangents: Some(tangents),
        uvs: [Some(uvs), None, None, None],
        colors: coloured.then_some(colors),
        skin: None,
        generic: None,
        trailer: MeshTrailer::Attachments(Vec::new()),
        tail: Vec::new(),
    };
    mesh.sync_options();
    mesh
}

/// Anhebung eines Teils (m). Der GE und das Spiel zeichnen bei terrainDecals, was höher liegt, unabhängig von `decalLayer`
/// [V, GE 10.0.14]. Zu sehen ist nur die Projektion auf dem Gelände, eine Kollision haben diese Teile nicht.
fn lift(kind: PartKind) -> f32 {
    const LINES: f32 = 0.5 + CROSSING_SPACE + 0.9;
    match kind {
        PartKind::Crossing(_) => 0.5,
        PartKind::Patches { over: false } => LINES - 0.8,
        PartKind::Seams { over: false } => LINES - 0.65,
        PartKind::Lines => LINES,
        PartKind::Patches { over: true } => LINES + 0.15,
        PartKind::Seams { over: true } => LINES + 0.3,
        PartKind::Dirt(_) => LINES + 1.0,
        _ => 0.0,
    }
}

/// Platz für die Lagen einer Kreuzung unter den Linien (m).
pub(super) const CROSSING_SPACE: f32 = 4.0;

/// Reihenfolge der Projektionen in Better GE, höhere liegen oben. Jede Lage einer Kreuzung hat ihre eigene Ebene, weil die Reihenfolge
/// innerhalb einer Ebene nicht feststeht. Loser Belag kommt zuletzt: Er liegt auch auf den Linien.
fn decal_layer(kind: PartKind) -> Option<u8> {
    Some(match kind {
        PartKind::Surface => 1,
        PartKind::Crossing(n) => 1 + n.min(8),
        PartKind::Patches { over: false } => 10,
        PartKind::Seams { over: false } => 11,
        PartKind::Lines => 12,
        PartKind::Patches { over: true } => 13,
        PartKind::Seams { over: true } => 14,
        PartKind::Dirt(n) => 14 + n.min(7),
        _ => return None,
    })
}

fn part_attributes(kind: PartKind) -> Vec<(String, String)> {
    let base: &[(&str, &str)] = match kind {
        // Aufs Terrain projiziert, Linien eine Ebene darüber. Ohne nonRenderable zeigt der GE das Mesh zusätzlich
        PartKind::Surface | PartKind::Crossing(_) | PartKind::Dirt(_) => &[("clipDistance", "1200"), ("castsShadows", "false"), ("receiveShadows", "true"), ("nonRenderable", "true"), ("terrainDecal", "true")],
        PartKind::Lines | PartKind::Patches { .. } | PartKind::Seams { .. } => &[("clipDistance", "600"), ("castsShadows", "false"), ("receiveShadows", "true"), ("nonRenderable", "true"), ("terrainDecal", "true")],
        PartKind::Solid => &[("static", "true"), ("collisionFilterGroup", "0x601c"), ("collisionFilterMask", "0xfffffbff"), ("clipDistance", "600"), ("castsShadows", "true"), ("receiveShadows", "true")],
        PartKind::Rail => &[("clipDistance", "500"), ("castsShadows", "true"), ("receiveShadows", "true")],
        PartKind::RailCollision => &[("static", "true"), ("collisionFilterGroup", "0x601c"), ("collisionFilterMask", "0xfffffbff"), ("castsShadows", "false"), ("receiveShadows", "false"), ("nonRenderable", "true")],
    };
    pairs(base)
}

/// Von uns vergebener Name eines Straßenteils (nur solche werden wieder entfernt).
fn is_part_name(name: &str) -> bool {
    ["surface", "markings", "islands", "island", "patches", "seams"].contains(&name) || ["surface", "dirt", "sidewalk", "guardrail", "posts"].iter().any(|p| name.strip_prefix(p).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())))
}

impl MapDocument {
    pub(crate) fn child_named(&self, parent: NodeId, name: &str) -> Option<NodeId> {
        self.children_iter(parent).find(|&c| self.name(c).eq_ignore_ascii_case(name))
    }

    pub(crate) fn string_attribute(&self, node: NodeId, name: &str) -> Option<String> {
        self.user_attributes(node).into_iter().find(|a| a.name == name).map(|a| a.value)
    }

    pub(crate) fn create_group(&mut self, name: &str, parent: Option<NodeId>) -> Result<NodeId> {
        let out = self.execute(Command::CreateNode { parent, index: None, tag: "TransformGroup".into(), attrs: pairs(&[("name", name)]) })?;
        out.created.ok_or_else(|| SceneError::Invalid(t!("{name} was not created")))
    }

    /// `roads` unter `map` (Groß-/Kleinschreibung egal).
    pub fn roads_root(&self) -> Option<NodeId> {
        let map = self.roots().into_iter().find(|&r| self.kind(r) == NodeKind::TransformGroup && self.name(r).eq_ignore_ascii_case("map"))?;
        self.child_named(map, "roads")
    }

    fn ensure_roads_root(&mut self) -> Result<NodeId> {
        if let Some(r) = self.roads_root() {
            return Ok(r);
        }
        let map = self.roots().into_iter().find(|&r| self.kind(r) == NodeKind::TransformGroup && self.name(r).eq_ignore_ascii_case("map"));
        let map = match map {
            Some(m) => m,
            None => self.create_group("map", None)?,
        };
        self.create_group("roads", Some(map))
    }

    /// Alle Straßen in Szenenreihenfolge.
    pub fn roads(&self) -> Vec<RoadRef> {
        let Some(root) = self.roads_root() else { return Vec::new() };
        let splines: Vec<NodeId> = self.subtree(root).iter().copied().filter(|&n| self.spline(n).is_some()).collect();
        let attributes = self.user_attributes_of(&splines);
        splines
            .into_iter()
            .zip(attributes)
            .filter_map(|(node, a)| {
                let text = a.into_iter().find(|a| a.name == ROAD_ATTRIBUTE)?.value;
                let road = from_json(&text)?;
                Some(RoadRef { node, name: self.name(node), road })
            })
            .collect()
    }

    pub fn road(&self, node: NodeId) -> Option<Road> {
        self.spline(node)?;
        from_json(&self.string_attribute(node, ROAD_ATTRIBUTE)?)
    }

    pub fn set_road(&mut self, node: NodeId, road: &Road) -> Result<()> {
        if self.road(node).as_ref() == Some(road) {
            return Ok(());
        }
        self.with_transaction(t!("Adjust road"), |m| m.set_user_attribute(node, ROAD_ATTRIBUTE, "string", &to_json(road)))
    }

    pub fn road_network(&self) -> Network {
        let text = self.roads_root().and_then(|r| self.string_attribute(r, ROADS_ATTRIBUTE));
        text.and_then(|t| from_json(&t)).unwrap_or_default()
    }

    pub fn set_road_network(&mut self, net: &Network) -> Result<()> {
        if self.roads_root().is_some() && &self.road_network() == net {
            return Ok(());
        }
        self.with_transaction(t!("Adjust road network"), |m| {
            let root = m.ensure_roads_root()?;
            m.set_user_attribute(root, ROADS_ATTRIBUTE, "string", &to_json(net))
        })
    }

    /// Neue Generierungs-Spline durch `points` (Welt). Ein Undo-Schritt; wählt sie aus. Endet sie an ihrem Anfang, wird sie
    /// geschlossen (Rundkurs).
    pub fn create_road(&mut self, points: &[Vec3], road: &Road) -> Result<NodeId> {
        if points.len() < 2 || points.iter().any(|p| !p.is_finite()) {
            return Err(SceneError::Invalid(t!("A road needs at least two points").into()));
        }
        let closed = points.len() > 3 && points[0].distance(points[points.len() - 1]) < LOOP_GAP;
        let points = if closed { &points[..points.len() - 1] } else { points };
        let node = self.with_transaction(t!("Create road"), |m| {
            let root = m.ensure_roads_root()?;
            let group = match m.child_named(root, SPLINES_GROUP) {
                Some(g) => g,
                None => m.create_group(SPLINES_GROUP, Some(root))?,
            };
            let all = m.roads();
            let id = all.iter().map(|r| r.road.id).max().unwrap_or(0) + 1;
            let taken: HashSet<String> = m.subtree(root).iter().map(|&n| m.name(n)).collect();
            let name = (1..).map(|i| format!("road{i:02}")).find(|n| !taken.contains(n)).expect("endlos");
            let inverse = m.world_matrix(group).unwrap_or_default().inverse();
            let local: Vec<Vec3> = points.iter().map(|&p| inverse.transform_point3(p)).collect();
            let cvs = cvs_from_edit_points(closed, &local);
            let shape = m.add_spline(&format!("{name}Shape"), &cvs, closed);
            let node = m.create_spline_node(&name, group, shape, true)?;
            m.set_road(node, &Road { id, ..road.clone() })?;
            m.move_loop_starts()?;
            Ok::<_, SceneError>(node)
        })?;
        self.selection.set([node]);
        Ok(node)
    }

    /// Rundkurse: Liegt der Anfang der Spline an einer Kreuzung, wandert er auf den Punkt, der von allen am weitesten weg ist.
    /// Alle Längen zählen ab dort, eine Kreuzung darf ihn nicht überdecken. Form und Abschnitte der Straße bleiben.
    fn move_loop_starts(&mut self) -> Result<()> {
        let roads = self.roads();
        let paths: Vec<Option<Path>> = roads.iter().map(|r| self.road_path(r.node).filter(|p| p.closed)).collect();
        if paths.iter().all(Option::is_none) {
            return Ok(());
        }
        let junctions = self.road_junctions();
        for (r, path) in roads.iter().zip(&paths) {
            let (Some(path), Some(s)) = (path, self.spline(r.node).cloned()) else { continue };
            // Nur hier gehört zu jedem Edit Point genau ein Kontrollpunkt
            let n = s.points.len();
            if n < 3 || !matches!(s.kind, SplineKind::Cubic | SplineKind::Linear) {
                continue;
            }
            let at: Vec<f32> = junctions.iter().flat_map(|j| &j.arms).filter(|a| a.road_id == r.road.id).map(|a| a.s).collect();
            let room = |k: usize| {
                let x = path.s_at(k as f32);
                at.iter().map(|a| (a - x).abs()).map(|d| d.min(path.len() - d)).fold(f32::MAX, f32::min)
            };
            let best = (0..n).max_by(|&a, &b| room(a).total_cmp(&room(b))).unwrap_or(0);
            if room(0) > LOOP_ROOM || room(best) < room(0) + 1.0 {
                continue;
            }
            let mut points = s.points.clone();
            points.rotate_left(best);
            let mut road = r.road.clone();
            let (n, k) = (n as f32, best as f32);
            road.sections = road.sections.into_iter().flat_map(|x| {
                if x.to - x.from >= n - 0.01 {
                    return vec![x];
                }
                let (from, to) = ((x.from - k).rem_euclid(n), (x.to - k).rem_euclid(n));
                let to = if to < 0.001 { n } else { to };
                if from <= to { vec![super::Section { from, to, ..x }] } else { vec![super::Section { from, to: n, ..x.clone() }, super::Section { from: 0.0, to, ..x }] }
            }).collect();
            self.set_spline_points(r.node, points)?;
            self.set_road(r.node, &road)?;
        }
        Ok(())
    }

    fn add_spline(&mut self, name: &str, cvs: &[Vec3], closed: bool) -> u32 {
        let version = self.shapes_version();
        self.add_shape_entity(|id| {
            Entity::Spline(Spline {
                kind: SplineKind::Cubic,
                name: name.into(),
                id,
                flags1: closed as u32,
                points: cvs.iter().map(|p| p.to_array()).collect(),
                flags2: (version >= 10).then_some(0),
                tail: Vec::new(),
            })
        })
    }

    fn create_spline_node(&mut self, name: &str, parent: NodeId, shape: u32, visible: bool) -> Result<NodeId> {
        let id = shape.to_string();
        let mut attrs = pairs(&[("name", name), ("shapeId", &id), ("castsShadows", "false"), ("receiveShadows", "false"), ("distanceBlending", "false")]);
        if !visible {
            attrs.push(("visibility".into(), "false".into()));
        }
        let out = self.execute(Command::CreateNode { parent: Some(parent), index: None, tag: "Shape".into(), attrs })?;
        out.created.ok_or_else(|| SceneError::Invalid(t!("{name} was not created")))
    }

    /// Abgetastete Achse einer Spline (Welt).
    pub fn road_path(&self, node: NodeId) -> Option<Path> {
        let s = self.spline(node)?;
        let world = self.world_matrix(node)?;
        let cvs: Vec<Vec3> = s.points.iter().map(|&p| world.transform_point3(Vec3::from(p))).collect();
        Path::new(s.kind, s.is_closed(), &cvs)
    }

    /// Ändert die Edit Points einer Straße. Die Abschnitte bleiben an ihrem Ort: `hint` sagt, wo ein Parameter ungefähr
    /// landet, die genaue Stelle ist die nächstgelegene auf der neuen Achse.
    fn edit_road_points(&mut self, node: NodeId, label: &str, f: impl FnOnce(&mut Vec<Vec3>), hint: impl Fn(f32) -> f32) -> Result<()> {
        let (Some(s), Some(mut road), Some(before)) = (self.spline(node).cloned(), self.road(node), self.road_path(node)) else {
            return Err(SceneError::Invalid(t!("no road selected").into()));
        };
        let cvs: Vec<Vec3> = s.points.iter().map(|&p| Vec3::from(p)).collect();
        let mut eps = crate::spline::edit_points(s.kind, s.is_closed(), &cvs);
        f(&mut eps);
        if eps.len() < 2 {
            return Err(SceneError::Invalid(t!("A road needs at least two points").into()));
        }
        let cvs = if s.kind == SplineKind::Linear { eps } else { cvs_from_edit_points(s.is_closed(), &eps) };
        self.with_transaction(label, |m| {
            m.set_spline_points(node, cvs.iter().map(|p| p.to_array()).collect())?;
            if let Some(after) = m.road_path(node) {
                let place = |t: f32| {
                    let (q, near) = (before.at(before.s_at(t)).0, hint(t));
                    let best = (0..after.p.len()).filter(|&i| (after.t[i] - near).abs() < 1.5).min_by(|&a, &b| after.p[a].distance(q).total_cmp(&after.p[b].distance(q)));
                    best.map_or(near.clamp(0.0, *after.t.last().unwrap()), |i| after.t[i])
                };
                for x in &mut road.sections {
                    (x.from, x.to) = (place(x.from), place(x.to));
                }
            }
            m.set_road(node, &road)
        })
    }

    /// Fügt bei Spline-Parameter `t` einen Punkt ein, ohne die Abschnitte zu verschieben.
    pub fn insert_road_point(&mut self, node: NodeId, t: f32) -> Result<()> {
        let path = self.road_path(node).ok_or_else(|| SceneError::Invalid(t!("no road selected").into()))?;
        let s = path.s_at(t);
        let world = Vec3::new(path.at(s).0.x, path.height(s), path.at(s).0.y);
        let local = self.world_matrix(node).unwrap_or_default().inverse().transform_point3(world);
        self.edit_road_points(node, t!("Insert road point"), |eps| eps.insert((t.max(0.0) as usize + 1).min(eps.len()), local), |x| if x > t { x + 1.0 } else { x })
    }

    pub fn remove_road_point(&mut self, node: NodeId, index: usize) -> Result<()> {
        let i = index as f32;
        self.edit_road_points(node, t!("Delete road point"), |eps| {
            if index < eps.len() {
                eps.remove(index);
            }
        }, |x| if x > i { (x - 1.0).max(0.0) } else { x })
    }

    /// Verlängert die Straße am Anfang oder Ende um einen Punkt (Welt).
    pub fn extend_road(&mut self, node: NodeId, point: Vec3, at_start: bool) -> Result<()> {
        let local = self.world_matrix(node).unwrap_or_default().inverse().transform_point3(point);
        self.edit_road_points(node, t!("Extend road"), |eps| if at_start { eps.insert(0, local) } else { eps.push(local) }, |x| if at_start { x + 1.0 } else { x })
    }

    /// Netz berechnen. `fresh`: gerade aufgenommene Stände statt der gespeicherten (Schlüssel = Index in `roads`).
    fn road_layout(&self, roads: &[RoadRef], net: &Network, fresh: &HashMap<usize, Profile>) -> (Layout, Vec<usize>) {
        let islands = net.islands();
        let free: Vec<(Vec2, f32)> = net.junctions.iter().filter_map(super::Junction::free_island).collect();
        // Straßen ohne brauchbare Achse fallen heraus; `used` ordnet zurück
        let mut used = Vec::new();
        let mut inputs = Vec::new();
        let terrain = self.terrain_heights();
        let height = |p: Vec2| terrain.as_ref().and_then(|t| t.height(p));
        let saved = self.ground_profiles(roads);
        for (i, r) in roads.iter().enumerate() {
            if let Some(path) = self.road_path(r.node) {
                let natural = match (fresh.get(&i), &saved[i]) {
                    (Some(f), _) => f.fresh(&path, &r.road),
                    (None, Some(p)) if r.road.ground.level => p.naturals(&path, &r.road, &islands, &height),
                    _ => Vec::new(),
                };
                let ends = fresh.get(&i).or(saved[i].as_ref()).filter(|_| r.road.ground.level).map(|p| p.ends(r.road.width, &free, &height)).unwrap_or_default();
                used.push(i);
                inputs.push(RoadInput { road: r.road.clone(), path, natural, ends });
            }
        }
        (Layout::new(inputs, net, &height), used)
    }

    fn ground_profiles(&self, roads: &[RoadRef]) -> Vec<Option<Profile>> {
        let nodes: Vec<NodeId> = roads.iter().map(|r| r.node).collect();
        let attributes = self.user_attributes_of(&nodes);
        attributes.into_iter().map(|a| Profile::parse(&a.into_iter().find(|a| a.name == GROUND_ATTRIBUTE)?.value)).collect()
    }

    /// Je Plan: Steht Generieren aus?
    fn pending_plans(&self, roads: &[RoadRef], layout: &Layout, used: &[usize]) -> Vec<bool> {
        let saved = self.ground_profiles(roads);
        let has_terrain = self.terrain_node().is_some();
        layout.plans.iter().zip(used).map(|(p, &i)| {
            let key = plan_key(p);
            has_terrain && !key.is_empty() && saved[i].as_ref().is_none_or(|s| s.key != key)
        }).collect()
    }

    /// Was „Generieren“ am Gelände ändern würde.
    pub fn road_ground_preview(&self) -> GroundPreview {
        let refs = self.roads();
        let (layout, used) = self.road_layout(&refs, &self.road_network(), &HashMap::new());
        let pending = self.pending_plans(&refs, &layout, &used);
        let nodes = used.iter().zip(&pending).filter(|(_, p)| **p).map(|(&i, _)| refs[i].node).collect();
        let mut heights = if pending.contains(&true) { self.road_heights(&layout, &pending) } else { HashMap::new() };
        if let Some(g) = self.heightmap() {
            heights.retain(|&i, v| g.data[i] != *v);
        }
        GroundPreview { pending: nodes, heights }
    }

    /// Straßen mit Achse und Fahrbahnrändern samt erkannten Kreuzungen (für Fenster und Viewport).
    pub fn road_overview(&self) -> RoadOverview {
        let refs = self.roads();
        let (layout, used) = self.road_layout(&refs, &self.road_network(), &HashMap::new());
        let waiting = self.pending_plans(&refs, &layout, &used);
        let pending = used.iter().zip(waiting).filter(|(_, p)| *p).map(|(&i, _)| refs[i].node).collect();
        let rims: Vec<_> = layout.junctions.iter().map(|j| if j.is_joint() || j.is_roundabout() { Vec::new() } else { outlines(&layout, j) }).collect();
        let mut junctions = layout.junctions;
        junctions.iter_mut().zip(rims).for_each(|(j, r)| j.rims = r);
        junctions.iter_mut().flat_map(|j| &mut j.arms).for_each(|a| a.road = used[a.road]);
        let mut shapes: HashMap<usize, (Path, Vec<[f32; 2]>)> = HashMap::new();
        for (p, i) in layout.plans.into_iter().zip(used) {
            let edges = p.path.s.iter().map(|&s| [p.edge(s, 0), p.edge(s, 1)]).collect();
            shapes.insert(i, (p.path, edges));
        }
        let roads: Vec<RoadShape> = refs.into_iter().enumerate().map(|(i, r)| {
            let axis = shapes.remove(&i);
            let mouths: Vec<_> = junctions.iter().flat_map(|j| j.arms.iter().filter(|a| a.road == i).map(|a| (a, a.mouth.as_ref().filter(|_| j.is_roundabout()), j.pos))).collect();
            let inside = axis.iter().flat_map(|(path, edges)| {
                (0..path.p.len()).map(|k| {
                    [(0, -1.0), (1, 1.0)].map(|(side, sign)| {
                        let q = path.p[k] + super::path::right(path.dir[k]) * (sign * edges[k][side]);
                        mouths.iter().any(|(a, m, pos)| {
                            let d = (path.s[k] - a.s) * a.out;
                            d > -0.5 && m.map_or(d < a.limit, |m| d < 2.0 * a.cut + 20.0 && m.distance(q - *pos) < 0.0)
                        })
                    })
                })
            }).collect();
            RoadShape { road: r, axis, inside }
        }).collect();
        RoadOverview { roads, junctions, pending }
    }

    /// Kreuzungen des Netzes; `road` der Zufahrten = Index in [`Self::roads`].
    pub fn road_junctions(&self) -> Vec<JunctionInfo> {
        self.road_overview().junctions
    }

    /// Straße, zu der `node` gehört: ihre Generierungs-Spline oder ein Teil der erzeugten Straße.
    pub fn road_of(&self, node: NodeId) -> Option<NodeId> {
        let mut n = Some(node);
        while let Some(x) = n.filter(|&x| self.is_node(x)) {
            if self.road(x).is_some() {
                return Some(x);
            }
            if let Some(id) = self.string_attribute(x, SOURCE_ATTRIBUTE).and_then(|v| v.parse().ok()) {
                let id: u32 = id;
                return self.roads().into_iter().find(|r| r.road.id == id).map(|r| r.node);
            }
            n = self.parent(x);
        }
        None
    }

    /// Löscht Spline und erzeugte Straße. Kreuzungen der Nachbarn entstehen beim nächsten Generieren neu.
    pub fn delete_road(&mut self, node: NodeId) -> Result<()> {
        let road = self.road(node).ok_or_else(|| SceneError::Invalid(t!("no road selected").into()))?;
        self.with_transaction(t!("Delete road"), |m| {
            if let Some(root) = m.roads_root() {
                for (n, v) in m.generated(root, SOURCE_ATTRIBUTE) {
                    if v == road.id.to_string() {
                        m.delete_generated(n)?;
                    }
                }
            }
            m.delete_generated(node)
        })
    }

    /// Erzeugt die Straßen zu `targets` (Generierungs-Splines, `None` = alle) samt direkt angeschlossener Nachbarn
    /// neu. `ground`: Gelände, Foliage und Boden anpassen. Ein Undo-Schritt.
    pub fn generate_roads(&mut self, targets: Option<&[NodeId]>, ground: bool) -> Result<GenerateReport> {
        self.with_transaction(t!("Generate roads"), |m| m.generate_roads_inner(targets, ground))
    }

    fn generate_roads_inner(&mut self, targets: Option<&[NodeId]>, ground: bool) -> Result<GenerateReport> {
        let Some(root) = self.roads_root() else { return Ok(GenerateReport::default()) };
        // Kopierte Splines tragen die ID ihres Originals
        let mut seen = HashSet::new();
        let mut roads = self.roads();
        let mut next = roads.iter().map(|r| r.road.id).max().unwrap_or(0) + 1;
        for r in &mut roads {
            if r.road.id == 0 || !seen.insert(r.road.id) {
                r.road.id = next;
                seen.insert(next);
                next += 1;
                self.set_road(r.node, &r.road)?;
            }
        }
        if ground {
            self.move_loop_starts()?;
            for r in &mut roads {
                r.road = self.road(r.node).unwrap_or_default();
            }
        }
        let mut net = self.road_network();
        // Erste Fassung der Attribute (mit `"`) ersetzen: Der GE macht daraus beim Speichern ungültiges XML
        for (node, name, text) in roads.iter().map(|r| (r.node, ROAD_ATTRIBUTE, to_json(&r.road))).chain([(root, ROADS_ATTRIBUTE, to_json(&net))]) {
            if self.string_attribute(node, name).is_some_and(|t| t.contains('"')) {
                self.set_user_attribute(node, name, "string", &text)?;
            }
        }
        let mut report = GenerateReport::default();
        if ground {
            let g = self.apply_ground(&roads, &net, targets)?;
            (report.heights, report.foliage, report.texture, report.notes) = (g.heights, g.foliage, g.texture, g.notes);
        }
        let (layout, used) = self.road_layout(&roads, &net, &HashMap::new());
        // Nachbarn an gemeinsamen Kreuzungen ziehen mit
        let chosen: Vec<bool> = used.iter().map(|&i| targets.is_none_or(|t| t.contains(&roads[i].node))).collect();
        let mut near = chosen.clone();
        for j in layout.junctions.iter().filter(|j| j.arms.iter().any(|a| chosen[a.road])) {
            j.arms.iter().for_each(|a| near[a.road] = true);
        }
        let active: Vec<usize> = (0..layout.plans.len()).filter(|&i| near[i]).collect();
        (report.roads, report.junctions) = (active.len(), layout.junctions.iter().filter(|j| !j.is_joint()).count());

        // ---- Straßen
        let meshes: Vec<(usize, RoadMesh)> = active.par_iter().map(|&i| (i, build_road(&layout, i, &net))).collect();
        let sources: HashMap<NodeId, u32> = self.generated(root, SOURCE_ATTRIBUTE).into_iter().filter_map(|(n, v)| Some((n, v.parse().ok()?))).collect();
        let users = self.shape_users();
        for (i, mesh) in &meshes {
            let r = &roads[used[*i]];
            let group = self.children(root).into_iter().find(|n| sources.get(n) == Some(&r.road.id));
            self.write_group(root, group, &r.name, (SOURCE_ATTRIBUTE, &r.road.id.to_string()), mesh, &net, &users)?;
        }
        let alive: HashSet<u32> = roads.iter().map(|r| r.road.id).collect();
        for (n, _) in sources.iter().filter(|(_, id)| !alive.contains(id)) {
            self.delete_generated(*n)?;
        }

        // ---- Kreuzungen und Kreisverkehre
        let old: Vec<(NodeId, Vec2)> = self.generated(root, JUNCTION_ATTRIBUTE).into_iter().map(|(n, v)| {
            let mut c = v.split_whitespace().filter_map(|x| x.parse().ok());
            (n, Vec2::new(c.next().unwrap_or(f32::MAX), c.next().unwrap_or(f32::MAX)))
        }).collect();
        let mut kept = HashSet::new();
        let real: Vec<(usize, &JunctionInfo)> = layout.junctions.iter().enumerate().filter(|(_, j)| !j.is_joint()).collect();
        let meshes: Vec<Option<RoadMesh>> = real.par_iter().map(|(_, j)| {
            j.arms.iter().any(|a| near[a.road]).then(|| if j.is_roundabout() { build_roundabout(&layout, j, &net) } else { build_crossing(&layout, j, &net) })
        }).collect();
        for ((n, j), mesh) in real.into_iter().zip(meshes) {
            // Nur dieselbe Bauart weiterverwenden. Eine freie Mittelinsel hat kein Mesh, dann zählt der Name
            let same = |g: NodeId| (self.child_named(g, "island").is_some() || self.name(g).starts_with("roundabout")) == j.is_roundabout();
            let group = old.iter().filter(|(g, p)| !kept.contains(g) && p.distance(j.pos) < JUNCTION_MATCH && same(*g)).min_by(|a, b| a.1.distance(j.pos).total_cmp(&b.1.distance(j.pos))).map(|o| o.0);
            kept.extend(group);
            if let Some(mesh) = mesh {
                let key = format!("{} {}", number(j.pos.x), number(j.pos.y));
                let name = format!("{}{:02}", if j.is_roundabout() { "roundabout" } else { "crossing" }, n + 1);
                kept.insert(self.write_group(root, group, &name, (JUNCTION_ATTRIBUTE, &key), &mesh, &net, &users)?);
            }
        }
        for (n, _) in old.iter().filter(|(n, _)| !kept.contains(n)) {
            self.delete_generated(*n)?;
        }

        // ---- Verkehr
        let names: Vec<String> = used.iter().map(|&i| roads[i].name.clone()).collect();
        let traffic = Traffic::new(&layout, net.left_hand_traffic, &|i| names[i].clone());
        report.traffic = self.write_traffic(&traffic)?;

        // Kreuzungseinstellungen folgen ihrer Kreuzung
        let mut settings: Vec<super::Junction> = Vec::new();
        for s in &net.junctions {
            let near = layout.junctions.iter().filter(|j| !j.is_joint()).min_by(|a, b| a.pos.distance(s.pos.into()).total_cmp(&b.pos.distance(s.pos.into())));
            let mut s = s.clone();
            if let Some(j) = near.filter(|j| j.pos.distance(s.pos.into()) <= JUNCTION_MATCH) {
                s.pos = j.pos.into();
            }
            settings.push(s);
        }
        if settings != net.junctions {
            net.junctions = settings;
            self.set_road_network(&net)?;
        }
        Ok(report)
    }

    /// Gelände, Foliage und Boden an `targets` anpassen und den Stand an den Splines festhalten.
    fn apply_ground(&mut self, roads: &[RoadRef], net: &Network, targets: Option<&[NodeId]>) -> Result<super::ground::GroundReport> {
        if self.terrain_node().is_some() && roads.iter().any(|r| r.road.ground.level) {
            self.load_heightmap()?;
        }
        let none = HashMap::new();
        let (layout, used) = self.road_layout(roads, net, &none);
        let pending = self.pending_plans(roads, &layout, &used);
        let mut active: Vec<bool> = used.iter().map(|&i| targets.is_none_or(|t| t.contains(&roads[i].node))).collect();
        // Nachbarn, die sich durch die gemeinsame Kreuzung mit geändert haben
        loop {
            let more: Vec<usize> = layout.junctions.iter().filter(|j| j.arms.iter().any(|a| active[a.road])).flat_map(|j| &j.arms).map(|a| a.road).filter(|&r| pending[r] && !active[r]).collect();
            if more.is_empty() {
                break;
            }
            more.into_iter().for_each(|r| active[r] = true);
        }
        // Fertige Straßen formen das Gelände nicht noch einmal, außer jemand hat es inzwischen verändert
        let disturbed = self.disturbed_roads(&layout);
        let flat: Vec<bool> = (0..active.len()).map(|i| active[i] && (pending[i] || disturbed[i])).collect();

        // Ursprüngliches Gelände aufnehmen, bevor es sich ändert
        let mut profiles: HashMap<usize, Profile> = HashMap::new();
        {
            let terrain = self.terrain_heights();
            let height = |p: Vec2| terrain.as_ref().and_then(|t| t.height(p));
            let saved = self.ground_profiles(roads);
            let islands = net.islands();
            for (k, &i) in used.iter().enumerate() {
                let p = &layout.plans[k];
                if !flat[k] || !p.road.ground.level {
                    continue;
                }
                let known = saved[i].as_ref().map(|s| s.naturals(&p.path, &p.road, &islands, &height)).unwrap_or_default();
                let natural = natural_heights(&p.road, &p.path, &known, &height);
                profiles.insert(i, Profile { key: String::new(), stations: Profile::along(&p.path, &natural) });
            }
            // Unberührte Stände: Eine Nachbarstraße darf ihr Gelände leicht ändern, ohne dass sie als bearbeitet gelten
            for (&i, k) in used.iter().zip(0..).filter(|(_, k): &(&usize, usize)| !flat[*k]) {
                if let Some(s) = saved[i].as_ref().filter(|_| flat.contains(&true)) {
                    let width = layout.plans[k].road.width;
                    if s.stations.iter().all(|s| s.intact(width, &islands, &height)) {
                        profiles.insert(i, s.clone());
                    }
                }
            }
        }
        let (layout, _) = self.road_layout(roads, net, &profiles);
        let report = self.shape_ground(&layout, &flat, &active)?;

        // Stand festhalten: erst die Höhen danach, dann die Prüfsumme des Netzes, das sich daraus ergibt
        let mut keys: HashMap<usize, String> = HashMap::new();
        {
            let terrain = self.terrain_heights();
            let height = |p: Vec2| terrain.as_ref().and_then(|t| t.height(p));
            for (i, p) in &mut profiles {
                for s in &mut p.stations {
                    s.after = probe(&height, s.p, roads[*i].road.width).unwrap_or(s.natural);
                }
            }
            let (layout, _) = self.road_layout(roads, net, &profiles);
            for (k, &i) in used.iter().enumerate().filter(|(k, _)| active[*k]) {
                keys.insert(i, plan_key(&layout.plans[k]));
            }
        }
        let saved = self.ground_profiles(roads);
        for &i in &used {
            let Some(mut next) = profiles.remove(&i).or_else(|| saved[i].clone()).or_else(|| keys.contains_key(&i).then(Profile::default)) else { continue };
            if let Some(k) = keys.remove(&i) {
                next.key = k;
            }
            let text = next.to_text();
            if self.string_attribute(roads[i].node, GROUND_ATTRIBUTE).is_none_or(|t| t != text) {
                self.set_user_attribute(roads[i].node, GROUND_ATTRIBUTE, "string", &text)?;
            }
        }
        Ok(report)
    }

    /// Direkte Kinder von `root` mit Benutzerattribut `name`.
    pub(crate) fn generated(&self, root: NodeId, name: &str) -> Vec<(NodeId, String)> {
        let children = self.children(root);
        let attributes = self.user_attributes_of(&children);
        children.into_iter().zip(attributes).filter_map(|(n, a)| Some((n, a.into_iter().find(|a| a.name == name)?.value))).collect()
    }

    /// Wie viele Nodes jede shapeId benutzen.
    pub(crate) fn shape_users(&self) -> HashMap<u32, usize> {
        let mut out = HashMap::new();
        for &n in self.nodes() {
            if let Some(id) = self.shape_id(n) {
                *out.entry(id).or_default() += 1;
            }
        }
        out
    }

    /// Löscht einen erzeugten Teilbaum samt Meshes, die sonst niemand benutzt.
    pub(crate) fn delete_generated(&mut self, node: NodeId) -> Result<()> {
        let users = self.shape_users();
        let mut own: HashMap<u32, usize> = HashMap::new();
        for id in self.subtree(node).iter().filter_map(|&n| self.shape_id(n)) {
            *own.entry(id).or_default() += 1;
        }
        self.execute(Command::DeleteNode { node })?;
        for (id, n) in own {
            if users.get(&id) == Some(&n) {
                self.set_shape_entity(id, None)?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn write_group(&mut self, root: NodeId, group: Option<NodeId>, name: &str, marker: (&str, &str), mesh: &RoadMesh, net: &Network, users: &HashMap<u32, usize>) -> Result<NodeId> {
        let group = match group {
            Some(g) => {
                // Verschobene Straße kehrt an die Spline zurück
                for attr in ["translation", "rotation", "scale"] {
                    if self.attr(g, attr).is_some() {
                        self.execute(Command::SetAttribute { node: g, name: attr.into(), value: None })?;
                    }
                }
                g
            }
            None => self.create_group(name, Some(root))?,
        };
        if self.string_attribute(group, marker.0).as_deref() != Some(marker.1) {
            self.set_user_attribute(group, marker.0, if marker.0 == SOURCE_ATTRIBUTE { "integer" } else { "string" }, marker.1)?;
        }
        let inverse = self.world_matrix(root).unwrap_or_default().inverse();
        let version = self.shapes_version();
        for part in &mesh.parts {
            let mut ids = Vec::new();
            for (mat, _) in &part.subsets {
                ids.push(self.road_material(mat, net)?.to_string());
            }
            // Ursprung in der Mitte: kleine Zahlen in der Datei und richtige Sichtweiten
            let (lo, hi) = part.subsets.iter().flat_map(|s| &s.1.b.pos).fold((Vec3::MAX, Vec3::MIN), |(lo, hi), &p| (lo.min(p), hi.max(p)));
            let origin = inverse.transform_point3((lo + hi) * 0.5).round();
            let old = self.child_named(group, &part.name).filter(|&n| self.tag(n) == "Shape");
            let shape = old.and_then(|n| self.shape_id(n)).filter(|id| users.get(id).copied().unwrap_or(1) <= 1);
            let entity_name = format!("{name}_{}", part.name);
            let id = match shape {
                Some(id) => {
                    self.set_shape_entity(id, Some(Entity::Mesh(to_entity(part, id, version, &entity_name, inverse, origin))))?;
                    id
                }
                None => self.add_shape_entity(|id| Entity::Mesh(to_entity(part, id, version, &entity_name, inverse, origin))),
            };
            let mut attrs = vec![("shapeId".to_string(), id.to_string()), ("materialIds".into(), ids.join(",")), ("translation".into(), triple(origin + inverse.transform_vector3(Vec3::Y * lift(part.kind))))];
            attrs.extend(decal_layer(part.kind).map(|n| ("decalLayer".to_string(), n.to_string())));
            match old {
                Some(node) => {
                    // Übrige Attribute gehören dem Nutzer, aber ein sichtbares Decal-Mesh läge doppelt auf der Projektion
                    if decal_layer(part.kind).is_some() {
                        attrs.push(("nonRenderable".into(), "true".into()));
                    }
                    for (k, v) in attrs {
                        if self.attr(node, &k).as_deref() != Some(&v) {
                            self.execute(Command::SetAttribute { node, name: k, value: Some(v) })?;
                        }
                    }
                    for k in ["rotation", "scale"] {
                        if self.attr(node, k).is_some() {
                            self.execute(Command::SetAttribute { node, name: k.into(), value: None })?;
                        }
                    }
                }
                None => {
                    attrs.push(("name".into(), part.name.clone()));
                    attrs.extend(part_attributes(part.kind));
                    self.execute(Command::CreateNode { parent: Some(group), index: None, tag: "Shape".into(), attrs })?;
                }
            }
        }
        for i in &mesh.instances {
            self.write_instances(group, i, inverse)?;
        }
        // Teile, die es nicht mehr gibt
        let wanted: HashSet<&str> = mesh.parts.iter().map(|p| p.name.as_str()).chain(mesh.instances.iter().map(|i| i.name.as_str())).collect();
        for c in self.children(group) {
            let own = self.name(c);
            if is_part_name(&own) && !wanted.contains(own.as_str()) {
                self.delete_generated(c)?;
            }
        }
        Ok(group)
    }

    fn write_instances(&mut self, group: NodeId, i: &Instances, inverse: Mat4) -> Result<()> {
        let old = self.child_named(group, &i.name);
        if let Some(n) = old.filter(|&n| self.tag(n) == "TransformGroup") {
            let file = self.children(n).first().and_then(|&c| self.reference_file(c)).map(|f| f.filename.clone());
            let places: Vec<(Option<String>, Option<String>)> = self.children(n).into_iter().map(|c| (self.attr(c, "translation"), self.attr(c, "rotation"))).collect();
            let want: Vec<(Option<String>, Option<String>)> = i.places.iter().map(|p| place(p, inverse)).map(|(a, b)| (Some(a), Some(b))).collect();
            if file.as_deref() == Some(i.model.as_str()) && places == want {
                return Ok(());
            }
        }
        if let Some(n) = old {
            self.delete_generated(n)?;
        }
        let parent = self.create_group(&i.name, Some(group))?;
        // Der erste Node legt den <File>-Eintrag an, die übrigen übernehmen seine fileId
        let node = |p: &(Vec3, f32), k: usize, id: Option<&str>| {
            let (translation, rotation) = place(p, inverse);
            let mut attrs = vec![("name".to_string(), format!("{}_{:03}", i.name, k + 1)), ("translation".into(), translation), ("rotation".into(), rotation)];
            attrs.extend(id.map(|id| ("referenceId".to_string(), id.to_string())));
            attrs
        };
        let first = self.execute(Command::CreateNode { parent: Some(parent), index: None, tag: "ReferenceNode".into(), attrs: node(&i.places[0], 0, None) })?;
        let first = first.created.ok_or_else(|| SceneError::Invalid(t!("ReferenceNode was not created").into()))?;
        self.execute(Command::SetFileRef { node: first, attr: "referenceId".into(), filename: Some(i.model.clone()) })?;
        let id = self.attr(first, "referenceId").unwrap_or_default();
        let rest: Vec<NewNode> = i.places.iter().enumerate().skip(1).map(|(k, p)| NewNode { parent: NewParent::Node(Some(parent)), tag: "ReferenceNode".into(), attrs: node(p, k, Some(&id)) }).collect();
        self.create_nodes(t!("Place models"), &rest)?;
        Ok(())
    }

    // ------------------------------------------------------------------ Materialien

    fn road_material(&mut self, mat: &Mat, net: &Network) -> Result<u32> {
        let (name, decal, files) = match mat {
            Mat::Surface(s) => {
                let s = net.surface(s);
                (surface_material(&s.name), true, [s.diffuse, s.normal, s.specular])
            }
            // Wie im Basegame ohne vertexPaintShader. Neuer Name, damit Maps mit dem alten Material wechseln
            Mat::White => ("road_lines_white_mat".into(), false, texture_set("mapEU/textures/buildings/infrastructure/roadsSigns")),
            Mat::Yellow => ("road_markings_yellow_mat".into(), true, texture_set("mapUS/textures/buildings/infrastructure/roadSigns")),
            Mat::Paving(name) => {
                let own = net.pavings.iter().any(|p| &p.name == name);
                let s = net.paving(name);
                (if own { paving_material(name) } else { "road_paving_mat".into() }, false, [s.diffuse, s.normal, s.specular])
            }
            Mat::Seam => ("road_seams_mat".into(), false, texture_set("mapEU/textures/buildings/infrastructure/damageRoadDecal")),
            Mat::Cracks => ("road_cracks_mat".into(), false, texture_set("mapAS/textures/buildings/infrastructure/roadDecals")),
            Mat::Rail => ("road_guardrail_mat".into(), false, texture_set("mapEU/textures/buildings/infrastructure/trafficGuardrail")),
        };
        // Vorhandenes Material behalten: Anpassungen im Material-Fenster sollen das Generieren überstehen
        if let Some(m) = self.materials().iter().find(|m| m.name == name) {
            return Ok(m.material_id);
        }
        let doc = self.document();
        let section = doc.find(doc.root(), "Materials").ok_or_else(|| SceneError::Invalid(t!("i3d without <Materials>").into()))?;
        let id = self.next_material_id();
        let mut attrs = vec![("name".to_string(), name), ("materialId".into(), id.to_string())];
        if decal {
            attrs.push(("customShaderVariation".into(), "alphaNoise_terrainFormat".into()));
        }
        let out = self.execute(Command::CreateNode { parent: Some(section), index: None, tag: "Material".into(), attrs })?;
        let material = out.created.ok_or_else(|| SceneError::Invalid(t!("Material was not created").into()))?;
        if decal {
            self.execute(Command::SetCustomShader { material, filename: Some("$data/shaders/vertexPaintShader.xml".into()) })?;
            self.execute(Command::SetCustomParameter { material, name: "alphaShift".into(), value: Some("0.1".into()) })?;
        }
        self.set_material_files(material, &files)?;
        Ok(id)
    }

    fn set_material_files(&mut self, material: NodeId, files: &[String; 3]) -> Result<()> {
        for (slot, file) in ["Texture", "Normalmap", "Glossmap"].into_iter().zip(files) {
            let filename = Some(file.clone()).filter(|f| !f.is_empty());
            if filename.is_some() || self.document().find(material, slot).is_some() {
                self.execute(Command::SetMaterialTexture { material, slot: slot.into(), filename })?;
            }
        }
        Ok(())
    }

    /// Speichert einen eigenen Straßenbelag im Netz und zieht ein schon vorhandenes Material nach.
    pub fn set_road_surface(&mut self, surface: &Surface) -> Result<()> {
        self.store_surface(t!("Change road surface"), surface, |n| &mut n.surfaces, surface_material(&surface.name))
    }

    /// Wie [`Self::set_road_surface`] für ein Pflaster (Gehwege, Inseln).
    pub fn set_road_paving(&mut self, paving: &Surface) -> Result<()> {
        self.store_surface(t!("Change paving"), paving, |n| &mut n.pavings, paving_material(&paving.name))
    }

    fn store_surface(&mut self, label: &str, surface: &Surface, list: fn(&mut Network) -> &mut Vec<Surface>, material: String) -> Result<()> {
        self.with_transaction(label, |m| {
            let mut net = m.road_network();
            let all = list(&mut net);
            match all.iter_mut().find(|s| s.name == surface.name) {
                Some(s) => *s = surface.clone(),
                None => all.push(surface.clone()),
            }
            m.set_road_network(&net)?;
            let node = m.materials().iter().find(|x| x.name == material).map(|x| x.node);
            match node {
                Some(node) => m.set_material_files(node, &[surface.diffuse.clone(), surface.normal.clone(), surface.specular.clone()]),
                None => Ok(()),
            }
        })
    }

    // ------------------------------------------------------------------ Verkehr

    /// Node, unter dem das Spiel Verkehrs-Splines sucht.
    pub fn traffic_system(&self) -> Option<NodeId> {
        let index = self.user_attribute_index();
        self.nodes_of_kind(NodeKind::TransformGroup).find(|&n| self.user_attributes_in(&index, n).iter().any(|a| a.name == "onCreate" && a.value == TRAFFIC_ONCREATE))
    }

    fn write_traffic(&mut self, t: &Traffic) -> Result<usize> {
        let system = self.traffic_system();
        let empty = t.lanes.is_empty() && t.crossroads.is_empty();
        let system = match system {
            Some(s) => s,
            None if empty => return Ok(0),
            None => {
                let parent = self.roots().into_iter().find(|&r| self.name(r) == "gameplay");
                let s = self.create_group("trafficSystem", parent)?;
                self.set_user_attribute(s, "onCreate", "scriptCallback", TRAFFIC_ONCREATE)?;
                self.set_user_attribute(s, "xmlFile", "string", TRAFFIC_XML)?;
                s
            }
        };
        let inverse = self.world_matrix(system).unwrap_or_default().inverse();
        self.sync_lanes(system, &t.lanes, inverse)?;
        let wanted: HashSet<String> = t.crossroads.iter().map(|c| format!("{TRAFFIC_PREFIX}{}", c.0)).collect();
        for c in self.children(system) {
            let name = self.name(c);
            if self.tag(c) == "TransformGroup" && name.starts_with(TRAFFIC_PREFIX) && !wanted.contains(&name) {
                self.delete_generated(c)?;
            }
        }
        for (name, lanes) in &t.crossroads {
            let name = format!("{TRAFFIC_PREFIX}{name}");
            let group = match self.child_named(system, &name) {
                Some(g) => g,
                None => self.create_group(&name, Some(system))?,
            };
            self.sync_lanes(group, lanes, inverse)?;
        }
        // [V GE 10.0.14, T30] Die letzte Gruppe hält das Spiel für die Parkplätze, unabhängig vom Namen. Stünde dort eine
        // Kreuzung, fehlten ihre Spuren im Netz.
        let parked = match self.child_named(system, PARKED_CARS) {
            Some(g) => g,
            None => self.create_group(PARKED_CARS, Some(system))?,
        };
        if self.children(system).last() != Some(&parked) {
            self.execute(Command::MoveNode { node: parked, new_parent: Some(system), index: None, keep_world: true })?;
        }
        Ok(t.lanes.len() + t.crossroads.iter().map(|c| c.1.len()).sum::<usize>())
    }

    /// Splines unter `parent` nach Namen abgleichen.
    fn sync_lanes(&mut self, parent: NodeId, lanes: &[Lane], inverse: Mat4) -> Result<()> {
        let mut old: HashMap<String, NodeId> = self.children(parent).into_iter().filter(|&c| self.tag(c) == "Shape").map(|c| (self.name(c), c)).filter(|(n, _)| n.starts_with(TRAFFIC_PREFIX)).collect();
        let mut edits = Vec::new();
        for l in lanes {
            let name = format!("{TRAFFIC_PREFIX}{}", l.name);
            let points: Vec<Vec3> = l.points.iter().map(|&p| inverse.transform_point3(p)).collect();
            let node = match old.remove(&name) {
                Some(n) if self.spline(n).is_some() => {
                    self.set_spline_points(n, points.iter().map(|p| p.to_array()).collect())?;
                    n
                }
                _ => {
                    let shape = self.add_spline(&format!("{name}Shape"), &points, false);
                    self.create_spline_node(&name, parent, shape, false)?
                }
            };
            let speed = number(l.speed);
            let have = self.user_attributes(node);
            for (k, v) in [("maxSpeedScale", "1"), ("speedLimit", speed.as_str())] {
                if have.iter().find(|a| a.name == k).map(|a| a.value.as_str()) != Some(v) {
                    edits.push(crate::attributes::UserAttrEdit { node, name: k.into(), value: Some(("float".into(), v.into())) });
                }
            }
        }
        if !edits.is_empty() {
            self.edit_user_attributes(t!("Traffic"), &edits)?;
        }
        for n in old.into_values() {
            self.delete_generated(n)?;
        }
        Ok(())
    }
}

fn place((p, yaw): &(Vec3, f32), inverse: Mat4) -> (String, String) {
    (triple(inverse.transform_point3(*p)), format!("0 {} 0", number(*yaw)))
}

fn surface_material(name: &str) -> String {
    format!("road_{}_mat", crate::ground_textures::sanitize_name(name))
}

fn paving_material(name: &str) -> String {
    format!("road_paving_{}_mat", crate::ground_textures::sanitize_name(name))
}

fn texture_set(base: &str) -> [String; 3] {
    ["diffuse", "normal", "specular"].map(|k| format!("$data/maps/{base}_{k}.png"))
}
