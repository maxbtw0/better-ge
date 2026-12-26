//! Navigationsmeshes aus der Szene erzeugen wie „Erstellen → Navigations Mesh…“ im GE.
//!
//! Quellen sind alle Mesh-Shapes, deren `buildNavMeshMask` die Maske trifft, dazu das Terrain. Wie im GE zählen auch
//! unsichtbare und nicht gerenderte Objekte, `doubleSided` spielt keine Rolle. Details: `docs/format/navmesh.md`.

use glam::{Mat4, Vec3};
pub use navmesh::NavMesh;
pub use navmesh::Params;
use shapes::{Entity, NavPoly};

use crate::attributes::parse_hex;
use crate::command::Command;
use crate::document::MapDocument;
use crate::graph::NodeKind;
use crate::{NodeId, PlaneKind, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Der GE wertet nur die unteren acht Bits aus.
const MASK_BITS: u32 = 0xFF;

/// Nur Terrain-Zellen, deren Info-Layer eines der Bits aus `channels` gesetzt hat.
#[derive(Debug, Clone, PartialEq)]
pub struct Cull {
    pub layer: String,
    pub channels: u32,
}

/// Terrain als Quelle.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainSource {
    /// Nur jeden n-ten Höhenpunkt nehmen (GE „Terrain Detail“: 100 % = 1, 50 % = 2, 25 % = 4, 12,5 % = 8).
    pub step: usize,
    /// `None` oder ein fehlender Layer: das ganze Terrain.
    pub cull: Option<Cull>,
}

/// Was in das Navigationsmesh eingeht.
#[derive(Debug, Clone, PartialEq)]
pub struct Sources {
    /// `buildNavMeshMask` der Shapes muss mindestens eines dieser Bits haben.
    pub mask: u32,
    pub terrain: Option<TerrainSource>,
    /// Nur diese Objekte samt Kindern (leer = ganze Szene).
    pub roots: Vec<NodeId>,
}

impl Default for Sources {
    /// Vorgaben des GE-Dialogs.
    fn default() -> Self {
        let cull = Some(Cull { layer: "infoLayer".into(), channels: 1 });
        Self { mask: MASK_BITS, terrain: Some(TerrainSource { step: 1, cull }), roots: Vec::new() }
    }
}

/// Gesammelte Dreiecke, unabhängig vom Dokument (für Hintergrund-Threads).
#[derive(Debug, Clone, Default)]
pub struct Geometry {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// Anzahl der beteiligten Shapes.
    pub shapes: usize,
    pub terrain_triangles: usize,
    /// Gewünschter Info-Layer fehlt, das Terrain ging deshalb vollständig ein.
    pub missing_layer: Option<String>,
}

impl Geometry {
    pub fn build(&self, params: &Params) -> Result<NavMesh> {
        if self.triangles.is_empty() {
            return Err(SceneError::Invalid(t!("no triangles found. The shapes need a “Build Nav Mesh Mask” that matches the mask").into()));
        }
        navmesh::build(&self.vertices, &self.triangles, params).map_err(|e| SceneError::Invalid(e.to_string()))
    }
}

/// Maske aller Navmesh-Shapes im Basegame. Die Bits haben im Spiel keine Namen, es zählt nur das UND.
pub const BASEGAME_MASK: u32 = 0xfe;

/// Agent-Werte einer Tierart, `navMeshAgent` aus der animals.xml des Spiels (`sdk/xmlDoku/character`, 1.26). Ohne die
/// Neigung: Die fertigen Navmeshes des Basegames sind mit mindestens 35° erzeugt, mit den 15 bis 35° von dort fielen Rampen weg.
pub struct Animal {
    /// `type` in der animals.xml.
    pub key: &'static str,
    pub label: &'static str,
    height: f32,
    radius: f32,
    max_climb: f32,
}

const fn animal(key: &'static str, label: &'static str, height: f32, radius: f32, max_climb: f32) -> Animal {
    Animal { key, label, height, radius, max_climb }
}

pub const ANIMALS: [Animal; 5] = [
    animal("COW", i18n::tn!("Cow"), 1.6, 0.9, 1.0),
    animal("PIG", i18n::tn!("Pig"), 1.0, 0.6, 0.8),
    animal("SHEEP", i18n::tn!("Sheep and goat"), 1.4, 0.75, 1.3),
    animal("HORSE", i18n::tn!("Horse"), 2.0, 1.0, 1.5),
    animal("CHICKEN", i18n::tn!("Chicken"), 0.6, 0.2, 2.0),
];

impl Animal {
    pub fn find(key: &str) -> Option<&'static Animal> {
        ANIMALS.iter().find(|a| a.key.eq_ignore_ascii_case(key))
    }

    /// `base` mit den Agent-Werten der Tierart, dazu Rasterung und Kantentreue der Basegame-Navmeshes.
    pub fn params(&self, base: Params) -> Params {
        Params {
            cell_size: 0.15,
            cell_height: 0.2,
            agent_height: self.height,
            agent_radius: self.radius,
            agent_max_climb: self.max_climb,
            agent_max_slope: 45.0,
            max_edge_error: 0.1,
            ..base
        }
    }
}

/// Begehbare Fläche in m², im lokalen Maß des Nodes.
pub fn area(mesh: &shapes::NavMesh) -> f32 {
    navmesh::area(&mesh.vertices, mesh.polys.iter().map(|p| p.vertices.as_slice()))
}

impl MapDocument {
    /// Navigationsmesh-Entity eines Nodes.
    pub fn navmesh(&self, node: NodeId) -> Option<&shapes::NavMesh> {
        if self.kind(node) != NodeKind::NavigationMesh {
            return None;
        }
        self.shape_entity(self.shape_id(node)?)?.as_navmesh()
    }

    /// Trägt der Shape eine passende `buildNavMeshMask`?
    pub fn in_navmesh_mask(&self, node: NodeId, mask: u32) -> bool {
        self.kind(node) == NodeKind::Shape
            && self.attr(node, "buildNavMeshMask").and_then(|m| parse_hex(&m)).is_some_and(|m| m & mask & MASK_BITS != 0)
    }

    /// Sammelt die Dreiecke in Szenenreihenfolge, im lokalen Raum von `target` (ohne `target` in Weltkoordinaten).
    /// Lädt bei Bedarf Heightmap und Info-Layer.
    pub fn navmesh_geometry(&mut self, sources: &Sources, target: Option<NodeId>) -> Result<Geometry> {
        let terrain = self.terrain_node();
        let nodes: Vec<NodeId> = if sources.roots.is_empty() {
            self.nodes().to_vec()
        } else {
            self.top_level(&sources.roots).into_iter().flat_map(|r| self.subtree(r).to_vec()).collect()
        };
        let inverse = match target {
            None => Mat4::IDENTITY,
            Some(t) => {
                let m = self.world_matrix(t).ok_or(SceneError::InvalidNode(t))?;
                if m.determinant().abs() < 1e-9 {
                    return Err(SceneError::Invalid(t!("The navigation mesh is scaled to 0").into()));
                }
                m.inverse()
            }
        };
        let mut out = Geometry::default();
        for n in nodes {
            if let (true, Some(source)) = (Some(n) == terrain, &sources.terrain) {
                self.terrain_triangles(source, &inverse, &mut out)?;
            }
            if !self.in_navmesh_mask(n, sources.mask) {
                continue;
            }
            let (Some(mesh), Some(world)) = (self.mesh(n), self.world_matrix(n)) else { continue };
            let m = if target.is_some() { inverse * world } else { world };
            let base = out.vertices.len() as u32;
            let count = mesh.positions.len() as u32;
            out.vertices.extend(mesh.positions.iter().map(|&p| m.transform_point3(Vec3::from(p)).to_array()));
            let indices = mesh.absolute_indices();
            let valid = indices.chunks_exact(3).filter(|t| t.iter().all(|&i| i < count));
            out.triangles.extend(valid.map(|t| [base + t[0], base + t[1], base + t[2]]));
            out.shapes += 1;
        }
        Ok(out)
    }

    fn terrain_triangles(&mut self, source: &TerrainSource, inverse: &Mat4, out: &mut Geometry) -> Result<()> {
        self.load_heightmap()?;
        let plane = match &source.cull {
            None => None,
            Some(c) => match self.plane_def_by_name(&c.layer).filter(|d| d.kind == PlaneKind::Info) {
                Some(d) => {
                    self.load_plane(d.file_id)?;
                    Some((d.file_id, c.channels))
                }
                None => {
                    out.missing_layer = Some(c.layer.clone());
                    None
                }
            },
        };
        let (Some(geo), Some(grid)) = (self.terrain_geo(), self.heightmap()) else {
            return Err(SceneError::Invalid(t!("Heightmap is not readable").into()));
        };
        let image = plane.and_then(|(id, channels)| Some((self.plane(id)?, channels)));
        let step = source.step.max(1);
        let (w, h) = (grid.width, grid.height);
        if w <= step || h <= step {
            return Ok(());
        }
        let (min_x, min_z) = (geo.origin.x - geo.size * 0.5, geo.origin.z - geo.size * 0.5);
        let (cols, rows) = ((w - 1) / step, (h - 1) / step);
        // Ecken erst bei Bedarf: Ausgelassene Zellen dürfen den Bereich nicht vergrößern
        let mut index = vec![u32::MAX; (cols + 1) * (rows + 1)];
        let start = out.triangles.len();
        for r in 0..rows {
            for c in 0..cols {
                if let Some((image, channels)) = image {
                    // Es zählt der Wert an der Ecke mit den kleinsten Koordinaten
                    let px = c * step * image.width() / (w - 1);
                    let pz = r * step * image.height() / (h - 1);
                    if image.get(px, pz) & channels == 0 {
                        continue;
                    }
                }
                let mut corner = |c: usize, r: usize| {
                    let slot = &mut index[r * (cols + 1) + c];
                    if *slot == u32::MAX {
                        *slot = out.vertices.len() as u32;
                        let (x, z) = (c * step, r * step);
                        let y = geo.origin.y + grid.get(x, z) as f32 / 65535.0 * geo.height_scale;
                        let p = Vec3::new(min_x + x as f32 * geo.units_per_pixel, y, min_z + z as f32 * geo.units_per_pixel);
                        out.vertices.push(inverse.transform_point3(p).to_array());
                    }
                    *slot
                };
                let (a, b, d, e) = (corner(c, r), corner(c, r + 1), corner(c + 1, r + 1), corner(c + 1, r));
                out.triangles.extend([[a, b, d], [a, d, e]]);
            }
        }
        out.terrain_triangles += out.triangles.len() - start;
        Ok(())
    }

    /// Legt das Ergebnis als `<NavigationMesh>` an (`target = None`: oberste Szenenebene, wie im GE) oder ersetzt das Mesh
    /// von `target`. Ein Undo-Schritt, der Node ist danach ausgewählt.
    pub fn set_navmesh(&mut self, target: Option<NodeId>, name: &str, params: &Params, result: &NavMesh) -> Result<NodeId> {
        if let Some(t) = target.filter(|&t| !self.is_node(t) || self.kind(t) != NodeKind::NavigationMesh) {
            return Err(SceneError::InvalidNode(t));
        }
        // Teilen sich mehrere Nodes das Mesh, bekommt dieser ein eigenes
        let own = target.and_then(|t| self.shape_id(t)).filter(|&id| {
            self.shape_entity(id).is_some_and(|e| e.as_navmesh().is_some()) && self.find_nodes(|n| self.shape_id(n) == Some(id)).len() == 1
        });
        let name = target.map_or_else(|| name.to_string(), |t| self.name(t));
        let entity = |id: u32| {
            Entity::NavMesh(shapes::NavMesh {
                name: name.clone(),
                id,
                cell_size: params.cell_size,
                cell_height: params.cell_height,
                bb_min: result.bb_min,
                bb_max: result.bb_max,
                vertices: result.vertices.clone(),
                polys: result.polys.iter().map(|p| NavPoly { vertices: p.vertices.clone(), neighbours: p.neighbours.clone() }).collect(),
                tail: Vec::new(),
            })
        };
        let label = if target.is_some() { t!("Refresh navigation mesh") } else { t!("Create navigation mesh##undo") };
        let node = self.with_transaction(label, |m| {
            let id = match own {
                Some(id) => {
                    m.set_shape_entity(id, Some(entity(id)))?;
                    id
                }
                None => m.add_shape_entity(entity),
            };
            let shape_id = Some(id.to_string());
            match target {
                Some(t) => {
                    if own.is_none() {
                        m.execute(Command::SetAttribute { node: t, name: "shapeId".into(), value: shape_id })?;
                    }
                    Ok(t)
                }
                None => {
                    let attrs = vec![("name".into(), name.clone()), ("shapeId".into(), id.to_string())];
                    let out = m.execute(Command::CreateNode { parent: None, index: None, tag: "NavigationMesh".into(), attrs })?;
                    out.created.ok_or_else(|| SceneError::Invalid(t!("NavigationMesh was not created").into()))
                }
            }
        })?;
        self.selection.set([node]);
        Ok(node)
    }
}
