//! Straßen im Dokument: Einstellungen lesen und schreiben, Meshes, Materialien und Verkehr anlegen.

use std::collections::{HashMap, HashSet};

use glam::{Mat4, Vec2, Vec3};
use rayon::prelude::*;
use shapes::{Entity, Indices, Mesh, MeshKind, MeshTrailer, Spline, SplineKind, Subset};

use super::ground::Ranges;
use super::layout::{JunctionInfo, Layout, RoadInput};
use super::mesh::{build_road, build_roundabout, Instances, Mat, Part, PartKind, RoadMesh};
use super::path::Path;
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
const JUNCTION_ATTRIBUTE: &str = "roadJunction";
const SPLINES_GROUP: &str = "splines";
const TRAFFIC_ONCREATE: &str = "TrafficSystem.onCreate";
/// Wie `MapToolkitAI.DEFAULT_TRAFFIC_XML_FILE` sinngemäß: Verkehr der Basegame-Map.
const TRAFFIC_XML: &str = "$data/maps/mapUS/config/trafficSystem.xml";
/// Namensanfang erzeugter Verkehrs-Splines und -Gruppen.
const TRAFFIC_PREFIX: &str = "roadToolkit_";
/// So weit ab der gemeinsamen Kreuzung wird das Gelände einer mitgezogenen Nachbarstraße angepasst (m).
const NEIGHBOUR_RANGE: f32 = 40.0;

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
}

/// Maße eines Leitplanken-Modells für [`super::SectionKind::Guardrail`]: Länge, Drehung und Versatz längs.
pub fn guardrail_model(path: &std::path::Path, paths: &crate::PathConfig) -> Result<(f32, f32, f32)> {
    let map = MapDocument::open_with(path, crate::OpenOptions { paths: paths.clone(), load_shapes: true })?;
    let points = map.nodes().iter().flat_map(|&n| {
        let world = map.world_matrix(n).unwrap_or_default();
        let mesh = map.shape_id(n).and_then(|id| map.shape_entity(id)).and_then(|e| e.as_mesh());
        mesh.into_iter().flat_map(move |m| m.positions.iter().map(move |&p| world.transform_point3(Vec3::from(p))))
    });
    let (lo, hi) = crate::math::bounds3(points).ok_or_else(|| SceneError::Invalid(format!("{}: kein Mesh", path.display())))?;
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
fn to_json<T: serde::Serialize>(v: &T) -> String {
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
fn from_json<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    if text.contains('"') { serde_json::from_str(text) } else { serde_json::from_str(&text.replace('\'', "\"")) }.ok()
}

fn number(v: f32) -> String {
    let v = (f64::from(v) * 1e4).round() / 1e4;
    if v == 0.0 { "0".into() } else { v.to_string() }
}

fn triple(v: Vec3) -> String {
    format!("{} {} {}", number(v.x), number(v.y), number(v.z))
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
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

fn part_attributes(kind: PartKind) -> Vec<(String, String)> {
    let base: &[(&str, &str)] = match kind {
        // Aufs Terrain projiziert, Linien eine Ebene darüber. Ohne nonRenderable zeigt der GE das Mesh zusätzlich
        PartKind::Surface => &[("clipDistance", "1200"), ("castsShadows", "false"), ("receiveShadows", "true"), ("nonRenderable", "true"), ("terrainDecal", "true"), ("decalLayer", "1")],
        PartKind::Lines => &[("clipDistance", "600"), ("castsShadows", "false"), ("receiveShadows", "true"), ("nonRenderable", "true"), ("terrainDecal", "true"), ("decalLayer", "2")],
        PartKind::Solid => &[("static", "true"), ("collisionFilterGroup", "0x601c"), ("collisionFilterMask", "0xfffffbff"), ("clipDistance", "600"), ("castsShadows", "true"), ("receiveShadows", "true")],
        PartKind::Rail => &[("clipDistance", "500"), ("castsShadows", "true"), ("receiveShadows", "true")],
        PartKind::RailCollision => &[("static", "true"), ("collisionFilterGroup", "0x601c"), ("collisionFilterMask", "0xfffffbff"), ("castsShadows", "false"), ("receiveShadows", "false"), ("nonRenderable", "true")],
    };
    pairs(base)
}

/// Von uns vergebener Name eines Straßenteils (nur solche werden wieder entfernt).
fn is_part_name(name: &str) -> bool {
    ["surface", "markings", "islands", "island"].contains(&name) || ["sidewalk", "guardrail", "posts"].iter().any(|p| name.strip_prefix(p).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())))
}

impl MapDocument {
    fn child_named(&self, parent: NodeId, name: &str) -> Option<NodeId> {
        self.children_iter(parent).find(|&c| self.name(c).eq_ignore_ascii_case(name))
    }

    fn string_attribute(&self, node: NodeId, name: &str) -> Option<String> {
        self.user_attributes(node).into_iter().find(|a| a.name == name).map(|a| a.value)
    }

    fn create_group(&mut self, name: &str, parent: Option<NodeId>) -> Result<NodeId> {
        let out = self.execute(Command::CreateNode { parent, index: None, tag: "TransformGroup".into(), attrs: pairs(&[("name", name)]) })?;
        out.created.ok_or_else(|| SceneError::Invalid(format!("{name} wurde nicht erstellt")))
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
        self.with_transaction("Straße einstellen", |m| m.set_user_attribute(node, ROAD_ATTRIBUTE, "string", &to_json(road)))
    }

    pub fn road_network(&self) -> Network {
        let text = self.roads_root().and_then(|r| self.string_attribute(r, ROADS_ATTRIBUTE));
        text.and_then(|t| from_json(&t)).unwrap_or_default()
    }

    pub fn set_road_network(&mut self, net: &Network) -> Result<()> {
        if self.roads_root().is_some() && &self.road_network() == net {
            return Ok(());
        }
        self.with_transaction("Straßennetz einstellen", |m| {
            let root = m.ensure_roads_root()?;
            m.set_user_attribute(root, ROADS_ATTRIBUTE, "string", &to_json(net))
        })
    }

    /// Neue Generierungs-Spline durch `points` (Welt). Ein Undo-Schritt; wählt sie aus.
    pub fn create_road(&mut self, points: &[Vec3], road: &Road) -> Result<NodeId> {
        if points.len() < 2 || points.iter().any(|p| !p.is_finite()) {
            return Err(SceneError::Invalid("Eine Straße braucht mindestens zwei Punkte".into()));
        }
        let node = self.with_transaction("Straße anlegen", |m| {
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
            let cvs = cvs_from_edit_points(false, &local);
            let shape = m.add_spline(&format!("{name}Shape"), &cvs);
            let node = m.create_spline_node(&name, group, shape, true)?;
            m.set_road(node, &Road { id, ..road.clone() })?;
            Ok::<_, SceneError>(node)
        })?;
        self.selection.set([node]);
        Ok(node)
    }

    fn add_spline(&mut self, name: &str, cvs: &[Vec3]) -> u32 {
        let version = self.shapes_version();
        self.add_shape_entity(|id| {
            Entity::Spline(Spline {
                kind: SplineKind::Cubic,
                name: name.into(),
                id,
                flags1: 0,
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
        out.created.ok_or_else(|| SceneError::Invalid(format!("{name} wurde nicht erstellt")))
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
            return Err(SceneError::Invalid("keine Straße ausgewählt".into()));
        };
        let cvs: Vec<Vec3> = s.points.iter().map(|&p| Vec3::from(p)).collect();
        let mut eps = crate::spline::edit_points(s.kind, s.is_closed(), &cvs);
        f(&mut eps);
        if eps.len() < 2 {
            return Err(SceneError::Invalid("Eine Straße braucht mindestens zwei Punkte".into()));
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
        let path = self.road_path(node).ok_or_else(|| SceneError::Invalid("keine Straße ausgewählt".into()))?;
        let s = path.s_at(t);
        let world = Vec3::new(path.at(s).0.x, path.height(s), path.at(s).0.y);
        let local = self.world_matrix(node).unwrap_or_default().inverse().transform_point3(world);
        self.edit_road_points(node, "Straßenpunkt einfügen", |eps| eps.insert((t.max(0.0) as usize + 1).min(eps.len()), local), |x| if x > t { x + 1.0 } else { x })
    }

    pub fn remove_road_point(&mut self, node: NodeId, index: usize) -> Result<()> {
        let i = index as f32;
        self.edit_road_points(node, "Straßenpunkt löschen", |eps| {
            if index < eps.len() {
                eps.remove(index);
            }
        }, |x| if x > i { (x - 1.0).max(0.0) } else { x })
    }

    /// Verlängert die Straße am Anfang oder Ende um einen Punkt (Welt).
    pub fn extend_road(&mut self, node: NodeId, point: Vec3, at_start: bool) -> Result<()> {
        let local = self.world_matrix(node).unwrap_or_default().inverse().transform_point3(point);
        self.edit_road_points(node, "Straße verlängern", |eps| if at_start { eps.insert(0, local) } else { eps.push(local) }, |x| if at_start { x + 1.0 } else { x })
    }

    fn road_layout(&self, roads: &[RoadRef], net: &Network) -> (Layout, Vec<usize>) {
        // Straßen ohne brauchbare Achse fallen heraus; `used` ordnet zurück
        let mut used = Vec::new();
        let mut inputs = Vec::new();
        for (i, r) in roads.iter().enumerate() {
            if let Some(path) = self.road_path(r.node) {
                used.push(i);
                inputs.push(RoadInput { road: r.road.clone(), path });
            }
        }
        let terrain = self.terrain_heights();
        let height = |p: Vec2| terrain.as_ref().and_then(|t| t.height(p));
        (Layout::new(inputs, net, &height), used)
    }

    /// Straßen mit Achse und Fahrbahnrändern samt erkannten Kreuzungen (für Fenster und Viewport).
    pub fn road_overview(&self) -> RoadOverview {
        let refs = self.roads();
        let (layout, used) = self.road_layout(&refs, &self.road_network());
        let mut junctions = layout.junctions;
        junctions.iter_mut().flat_map(|j| &mut j.arms).for_each(|a| a.road = used[a.road]);
        let mut shapes: HashMap<usize, (Path, Vec<[f32; 2]>)> = HashMap::new();
        for (p, i) in layout.plans.into_iter().zip(used) {
            let edges = p.path.s.iter().map(|&s| [p.edge(s, 0), p.edge(s, 1)]).collect();
            shapes.insert(i, (p.path, edges));
        }
        let roads: Vec<RoadShape> = refs.into_iter().enumerate().map(|(i, r)| {
            let axis = shapes.remove(&i);
            let mouths: Vec<_> = junctions.iter().flat_map(|j| j.arms.iter().filter(|a| a.road == i).filter_map(|a| Some((a, a.mouth?, j.pos)))).collect();
            let inside = axis.iter().flat_map(|(path, edges)| {
                (0..path.p.len()).map(|k| {
                    [(0, -1.0), (1, 1.0)].map(|(side, sign)| {
                        let q = path.p[k] + super::path::right(path.dir[k]) * (sign * edges[k][side]);
                        mouths.iter().any(|(a, m, pos)| {
                            let d = (path.s[k] - a.s) * a.out;
                            d > -0.5 && d < 2.0 * a.cut + 20.0 && m.distance(q - *pos) < 0.0
                        })
                    })
                })
            }).collect();
            RoadShape { road: r, axis, inside }
        }).collect();
        RoadOverview { roads, junctions }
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
        let road = self.road(node).ok_or_else(|| SceneError::Invalid("keine Straße ausgewählt".into()))?;
        self.with_transaction("Straße löschen", |m| {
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
        self.with_transaction("Straßen generieren", |m| m.generate_roads_inner(targets, ground))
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
        let mut net = self.road_network();
        // Erste Fassung der Attribute (mit `"`) ersetzen: Der GE macht daraus beim Speichern ungültiges XML
        for (node, name, text) in roads.iter().map(|r| (r.node, ROAD_ATTRIBUTE, to_json(&r.road))).chain([(root, ROADS_ATTRIBUTE, to_json(&net))]) {
            if self.string_attribute(node, name).is_some_and(|t| t.contains('"')) {
                self.set_user_attribute(node, name, "string", &text)?;
            }
        }
        let (layout, used) = self.road_layout(&roads, &net);
        let chosen: Vec<bool> = used.iter().map(|&i| targets.is_none_or(|t| t.contains(&roads[i].node))).collect();
        let mut ranges: Ranges = layout.plans.iter().zip(&chosen).map(|(p, &c)| if c { vec![(0.0, p.path.len())] } else { vec![] }).collect();
        for j in &layout.junctions {
            if j.arms.iter().any(|a| chosen[a.road]) {
                for a in j.arms.iter().filter(|a| !chosen[a.road]) {
                    ranges[a.road].push((a.s - NEIGHBOUR_RANGE, a.s + NEIGHBOUR_RANGE));
                }
            }
        }
        let active: Vec<usize> = (0..layout.plans.len()).filter(|&i| !ranges[i].is_empty()).collect();
        let mut report = GenerateReport { roads: active.len(), junctions: layout.junctions.iter().filter(|j| !j.is_joint()).count(), ..Default::default() };
        if ground {
            let g = self.shape_ground(&layout, &ranges)?;
            (report.heights, report.foliage, report.texture, report.notes) = (g.heights, g.foliage, g.texture, g.notes);
        }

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

        // ---- Kreisverkehre
        let old: Vec<(NodeId, Vec2)> = self.generated(root, JUNCTION_ATTRIBUTE).into_iter().map(|(n, v)| {
            let mut c = v.split_whitespace().filter_map(|x| x.parse().ok());
            (n, Vec2::new(c.next().unwrap_or(f32::MAX), c.next().unwrap_or(f32::MAX)))
        }).collect();
        let mut kept = HashSet::new();
        for (n, j) in layout.junctions.iter().enumerate().filter(|(_, j)| j.is_roundabout()) {
            let group = old.iter().filter(|(g, p)| !kept.contains(g) && p.distance(j.pos) < JUNCTION_MATCH).min_by(|a, b| a.1.distance(j.pos).total_cmp(&b.1.distance(j.pos))).map(|o| o.0);
            kept.extend(group);
            if j.arms.iter().any(|a| !ranges[a.road].is_empty()) {
                let mesh = build_roundabout(&layout, j, &net);
                let key = format!("{} {}", number(j.pos.x), number(j.pos.y));
                kept.insert(self.write_group(root, group, &format!("roundabout{:02}", n + 1), (JUNCTION_ATTRIBUTE, &key), &mesh, &net, &users)?);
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

    /// Direkte Kinder von `root` mit Benutzerattribut `name`.
    fn generated(&self, root: NodeId, name: &str) -> Vec<(NodeId, String)> {
        let children = self.children(root);
        let attributes = self.user_attributes_of(&children);
        children.into_iter().zip(attributes).filter_map(|(n, a)| Some((n, a.into_iter().find(|a| a.name == name)?.value))).collect()
    }

    /// Wie viele Nodes jede shapeId benutzen.
    fn shape_users(&self) -> HashMap<u32, usize> {
        let mut out = HashMap::new();
        for &n in self.nodes() {
            if let Some(id) = self.shape_id(n) {
                *out.entry(id).or_default() += 1;
            }
        }
        out
    }

    /// Löscht einen erzeugten Teilbaum samt Meshes, die sonst niemand benutzt.
    fn delete_generated(&mut self, node: NodeId) -> Result<()> {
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
            let mut attrs = vec![("shapeId".to_string(), id.to_string()), ("materialIds".into(), ids.join(",")), ("translation".into(), triple(origin))];
            match old {
                Some(node) => {
                    // Übrige Attribute gehören dem Nutzer, aber ein sichtbares Decal-Mesh läge doppelt auf der Projektion
                    if matches!(part.kind, PartKind::Surface | PartKind::Lines) {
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
        let first = first.created.ok_or_else(|| SceneError::Invalid("ReferenceNode wurde nicht erstellt".into()))?;
        self.execute(Command::SetFileRef { node: first, attr: "referenceId".into(), filename: Some(i.model.clone()) })?;
        let id = self.attr(first, "referenceId").unwrap_or_default();
        let rest: Vec<NewNode> = i.places.iter().enumerate().skip(1).map(|(k, p)| NewNode { parent: NewParent::Node(Some(parent)), tag: "ReferenceNode".into(), attrs: node(p, k, Some(&id)) }).collect();
        self.create_nodes("Modelle setzen", &rest)?;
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
            Mat::Paving => ("road_paving_mat".into(), false, texture_set("mapEU/textures/buildings/infrastructure/roads")),
            Mat::Rail => ("road_guardrail_mat".into(), false, texture_set("mapEU/textures/buildings/infrastructure/trafficGuardrail")),
        };
        // Vorhandenes Material behalten: Anpassungen im Material-Fenster sollen das Generieren überstehen
        if let Some(m) = self.materials().iter().find(|m| m.name == name) {
            return Ok(m.material_id);
        }
        let doc = self.document();
        let section = doc.find(doc.root(), "Materials").ok_or_else(|| SceneError::Invalid("i3d ohne <Materials>".into()))?;
        let id = self.next_material_id();
        let mut attrs = vec![("name".to_string(), name), ("materialId".into(), id.to_string())];
        if decal {
            attrs.push(("customShaderVariation".into(), "alphaNoise_terrainFormat".into()));
        }
        let out = self.execute(Command::CreateNode { parent: Some(section), index: None, tag: "Material".into(), attrs })?;
        let material = out.created.ok_or_else(|| SceneError::Invalid("Material wurde nicht erstellt".into()))?;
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

    /// Speichert einen eigenen Belag im Netz und zieht ein schon vorhandenes Material nach.
    pub fn set_road_surface(&mut self, surface: &Surface) -> Result<()> {
        self.with_transaction("Straßenbelag ändern", |m| {
            let mut net = m.road_network();
            match net.surfaces.iter_mut().find(|s| s.name == surface.name) {
                Some(s) => *s = surface.clone(),
                None => net.surfaces.push(surface.clone()),
            }
            m.set_road_network(&net)?;
            let name = surface_material(&surface.name);
            let material = m.materials().iter().find(|x| x.name == name).map(|x| x.node);
            match material {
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
                    let shape = self.add_spline(&format!("{name}Shape"), &points);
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
            self.edit_user_attributes("Verkehr", &edits)?;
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

fn texture_set(base: &str) -> [String; 3] {
    ["diffuse", "normal", "specular"].map(|k| format!("$data/maps/{base}_{k}.png"))
}
