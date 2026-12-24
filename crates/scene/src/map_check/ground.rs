//! Oberflächen unter einzelnen Punkten: Meshes der Map und referenzierter i3ds, geschnitten mit senkrechten Linien.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::{IVec2, Mat4, Vec2, Vec3};
use i3dxml::NodeId;

use super::decal::is_decal;
use crate::graph::NodeKind;
use crate::{MapDocument, OpenOptions, PathConfig};

/// Dreiecke eines Shapes im eigenen Raum.
struct LocalMesh {
    positions: Vec<Vec3>,
    indices: Vec<u32>,
}

/// Ein Mesh, auf dem etwas stehen kann.
#[derive(Clone)]
pub struct Surface {
    mesh: Arc<LocalMesh>,
    world: Mat4,
    center: Vec3,
    radius: f32,
}

impl Surface {
    fn placed(&self, m: &Mat4) -> Surface {
        let world = *m * self.world;
        Surface { mesh: self.mesh.clone(), world, center: m.transform_point3(self.center), radius: self.radius * max_scale(m) }
    }

    /// Alle Höhen auf der senkrechten Linie durch `p`.
    fn heights(&self, p: Vec3, mut hit: impl FnMut(f32)) {
        if Vec2::new(self.center.x - p.x, self.center.z - p.z).length() > self.radius * 1.001 + 1e-3 {
            return;
        }
        // Strahlparameter bleibt unter einer affinen Abbildung gleich: die Rechnung im Shape-Raum liefert Welt-Meter.
        let inverse = self.world.inverse();
        let (o, d) = (inverse.transform_point3(p), inverse.transform_vector3(Vec3::Y));
        for t in self.mesh.indices.chunks_exact(3) {
            let corner = |i: u32| self.mesh.positions.get(i as usize).copied();
            let (Some(a), Some(b), Some(c)) = (corner(t[0]), corner(t[1]), corner(t[2])) else { continue };
            let (e1, e2) = (b - a, c - a);
            let q = d.cross(e2);
            let det = e1.dot(q);
            if det == 0.0 {
                continue;
            }
            let s = o - a;
            let u = s.dot(q) / det;
            let r = s.cross(e1);
            let v = d.dot(r) / det;
            // Ein Hauch Rand, damit Kanten zwischen zwei Dreiecken nicht durchfallen
            if u >= -1e-4 && v >= -1e-4 && u + v <= 1.0002 {
                let y = p.y + e2.dot(r) / det;
                if y.is_finite() {
                    hit(y);
                }
            }
        }
    }
}

fn max_scale(m: &Mat4) -> f32 {
    m.x_axis.truncate().length().max(m.y_axis.truncate().length()).max(m.z_axis.truncate().length())
}

/// Punkt, dessen Höhe über dem Boden gefragt ist.
#[derive(Clone, Copy, Debug)]
pub struct Probe {
    pub at: Vec3,
    /// Höhe über der nächstgelegenen Oberfläche (negativ: darunter), `None` ohne Oberfläche in Reichweite.
    pub offset: Option<f32>,
}

impl Probe {
    /// Oberfläche in Höhe `y` berücksichtigen, wenn sie höchstens `reach` entfernt und näher als die bisherige ist.
    pub fn hit(&mut self, y: f32, reach: f32) {
        let offset = self.at.y - y;
        if offset.abs() <= reach && self.offset.is_none_or(|o| offset.abs() < o.abs()) {
            self.offset = Some(offset);
        }
    }
}

/// Punkte in Kacheln, um schnell die Meshes in ihrer Nähe zu finden.
pub struct Columns {
    cells: HashMap<IVec2, Vec<Vec3>>,
}

const CELL: f32 = 16.0;

fn cell(p: Vec2) -> IVec2 {
    (p / CELL).floor().as_ivec2()
}

impl Columns {
    pub fn new(points: impl Iterator<Item = Vec3>) -> Columns {
        let mut cells: HashMap<IVec2, Vec<Vec3>> = HashMap::new();
        for p in points {
            cells.entry(cell(Vec2::new(p.x, p.z))).or_default().push(p);
        }
        Columns { cells }
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Liegt einer der Punkte höchstens `radius` neben `center`?
    pub fn near(&self, center: Vec3, radius: f32) -> bool {
        // Ecken eines Rechtecks liegen genau auf seiner Kugel
        let radius = radius * 1.001 + 1e-3;
        let c = Vec2::new(center.x, center.z);
        let hit = |points: &Vec<Vec3>| points.iter().any(|p| Vec2::new(p.x, p.z).distance_squared(c) <= radius * radius);
        let (lo, hi) = (cell(c - radius), cell(c + radius));
        let size = (hi - lo).as_i64vec2() + 1;
        if size.x * size.y > self.cells.len() as i64 {
            return self.cells.values().any(hit);
        }
        (lo.y..=hi.y).any(|y| (lo.x..=hi.x).any(|x| self.cells.get(&IVec2::new(x, y)).is_some_and(hit)))
    }
}

/// Alle Oberflächen, für die `near` (Mittelpunkt, Radius) gilt: statische Kollisionen und sichtbare Meshes, ohne Decals
/// und ohne Bäume.
pub fn surfaces(map: &MapDocument, near: impl Fn(Vec3, f32) -> bool) -> Vec<Surface> {
    use crate::attributes::RigidBody;
    let collisions: HashSet<NodeId> = map.collision_nodes().into_iter().filter(|c| c.body == RigidBody::Static && !c.trigger).map(|c| c.node).collect();
    let mut trees = HashSet::new();
    for tree in tree_roots(map) {
        trees.extend(map.subtree(tree).iter().copied());
    }
    let mut meshes: HashMap<u32, Option<Arc<LocalMesh>>> = HashMap::new();
    let mut out = Vec::new();
    for n in map.nodes_of_kind(NodeKind::Shape) {
        let doc = map.document();
        let solid = collisions.contains(&n);
        if !solid && (!map.is_visible(n) || doc.get_raw(n, "nonRenderable") == Some("true") || doc.get_raw(n, "renderedInViewports") == Some("false")) {
            continue;
        }
        let (Some(id), Some(world)) = (map.shape_id(n), map.world_matrix(n)) else { continue };
        let Some(mesh) = map.shape_entity(id).and_then(shapes::Entity::as_mesh) else { continue };
        let bone_local = mesh.is_bone_local();
        // Bei Meshes aus Einzelteilen je Bone gilt die gespeicherte Kugel nicht für die Lage in der Welt.
        let sphere = mesh.bounding_sphere.filter(|_| !bone_local).map(|[x, y, z, r]| (world.transform_point3(Vec3::new(x, y, z)), r * max_scale(&world)));
        if sphere.is_some_and(|(c, r)| !near(c, r)) || trees.contains(&n) || (!solid && is_decal(map, n)) {
            continue;
        }
        let local = |positions: Vec<Vec3>| Arc::new(LocalMesh { positions, indices: mesh.absolute_indices().into_owned() });
        let surface = if bone_local {
            let palette = map.mesh_context(n).palette;
            let positions: Vec<Vec3> = crate::mesh_info::assembled_positions(mesh, &palette).into_iter().map(Vec3::from).collect();
            let Some((lo, hi)) = crate::math::bounds3(positions.iter().copied()) else { continue };
            let (center, radius) = (world.transform_point3((lo + hi) * 0.5), lo.distance(hi) * 0.5 * max_scale(&world));
            if !near(center, radius) {
                continue;
            }
            Surface { mesh: local(positions), world, center, radius }
        } else {
            let entry = meshes.entry(id).or_insert_with(|| (!mesh.positions.is_empty()).then(|| local(mesh.positions.iter().map(|&p| p.into()).collect())));
            let (Some(mesh), Some((center, radius))) = (entry, sphere) else { continue };
            Surface { mesh: mesh.clone(), world, center, radius }
        };
        out.push(surface);
    }
    out
}

/// Wurzeln der Bäume einer i3d: die Gruppe um einen fällbaren Stamm (`splitType`). Liegen mehrere Stämme lose in einer
/// Gruppe, ist jeder Stamm für sich ein Baum.
pub fn tree_roots(map: &MapDocument) -> Vec<NodeId> {
    let trunks = map.find_nodes(|n| map.document().get_raw(n, "splitType").is_some_and(|v| v != "0"));
    let group = |n: NodeId| map.parent(n).filter(|&p| map.kind(p) == NodeKind::TransformGroup);
    let mut count: HashMap<NodeId, usize> = HashMap::new();
    for g in trunks.iter().filter_map(|&n| group(n)) {
        *count.entry(g).or_default() += 1;
    }
    trunks.into_iter().map(|n| group(n).filter(|g| count[g] == 1).unwrap_or(n)).collect()
}

/// Ein Baum: Lage seiner Wurzel und wie tief der Stamm unter ihr endet.
#[derive(Clone, Copy, Debug)]
pub struct Tree {
    pub world: Mat4,
    /// Tiefster Punkt der Stämme über der Wurzel, in Weltmetern (meist negativ).
    pub bottom: f32,
}

impl Tree {
    pub fn of(map: &MapDocument, root: NodeId) -> Option<Tree> {
        let world = map.world_matrix(root)?;
        let trunks = map.subtree(root).iter().filter(|&&n| map.document().get_raw(n, "splitType").is_some());
        let lowest = |&n: &NodeId| {
            let (mesh, m) = (map.mesh(n)?, map.world_matrix(n)?);
            mesh.positions.iter().map(|&p| m.transform_point3(p.into()).y).min_by(f32::total_cmp)
        };
        let lowest = trunks.filter_map(lowest).min_by(f32::total_cmp);
        Some(Tree { world, bottom: lowest.map_or(0.0, |y| y - world.w_axis.y) })
    }
}

/// Was eine referenzierte i3d enthält.
#[derive(Default)]
pub struct RefFile {
    pub surfaces: Vec<Surface>,
}

/// Referenzierte Dateien, bei Bedarf und jede nur einmal gelesen.
pub struct RefFiles {
    paths: PathConfig,
    trees: HashMap<PathBuf, Arc<Vec<Tree>>>,
    files: HashMap<PathBuf, Arc<RefFile>>,
}

impl RefFiles {
    pub fn new(paths: PathConfig) -> RefFiles {
        RefFiles { paths, trees: HashMap::new(), files: HashMap::new() }
    }

    /// Bäume in einer Datei (leer: keine oder nicht lesbar).
    pub fn trees(&mut self, path: &Path) -> Arc<Vec<Tree>> {
        if let Some(t) = self.trees.get(path) {
            return t.clone();
        }
        let read = || {
            let bytes = std::fs::read(path).ok()?;
            if !contains(&bytes, b"splitType=") {
                return None;
            }
            let map = MapDocument::open_with(path, OpenOptions { paths: self.paths.clone(), load_shapes: true }).ok()?;
            Some(tree_roots(&map).into_iter().filter_map(|n| Tree::of(&map, n)).collect::<Vec<_>>())
        };
        let trees = Arc::new(read().unwrap_or_default());
        self.trees.insert(path.to_path_buf(), trees.clone());
        trees
    }

    /// Oberflächen einer Datei samt der darin referenzierten.
    pub fn file(&mut self, path: &Path) -> Arc<RefFile> {
        if let Some(f) = self.files.get(path) {
            return f.clone();
        }
        // Platzhalter: eine Datei, die sich selbst referenziert, endet hier
        self.files.insert(path.to_path_buf(), Default::default());
        let Ok(map) = MapDocument::open_with(path, OpenOptions { paths: self.paths.clone(), load_shapes: true }) else { return Default::default() };
        let mut surfaces = surfaces(&map, |_, _| true);
        for n in map.nodes_of_kind(NodeKind::ReferenceNode).filter(|&n| map.is_visible(n)) {
            let (Some(m), Some(f)) = (map.world_matrix(n), map.reference_file(n)) else { continue };
            surfaces.extend(self.file(&f.path).surfaces.iter().map(|s| s.placed(&m)));
        }
        let file = Arc::new(RefFile { surfaces });
        self.files.insert(path.to_path_buf(), file.clone());
        file
    }
}

fn contains(bytes: &[u8], pattern: &[u8]) -> bool {
    bytes.windows(pattern.len()).any(|w| w == pattern)
}

/// Höhen aller `surfaces` unter und über den Punkten eintragen.
pub fn probe(probes: &mut [Probe], surfaces: &[Surface], at: Option<&Mat4>, reach: f32) {
    for s in surfaces {
        let placed;
        let s = match at {
            Some(m) => {
                placed = s.placed(m);
                &placed
            }
            None => s,
        };
        for p in probes.iter_mut().filter(|p| (p.at.y - s.center.y).abs() <= s.radius + reach) {
            let at = p.at;
            s.heights(at, |y| p.hit(y, reach));
        }
    }
}
