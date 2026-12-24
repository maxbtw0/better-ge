//! Höhe der obersten Kollision unter (oder knapp über) vielen Punkten, wie ein Strahl senkrecht nach unten im GE.
//!
//! Gezählt werden Terrain und Dreiecksnetze statischer und kinematischer Körper, deren Kollisionsgruppe die Maske
//! trifft, auch die aus Referenzdateien. Trigger und dynamische Körper zählen nicht. Alle Punkte laufen in einem
//! Durchgang: So wird jedes Mesh höchstens einmal gelesen.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use glam::{Mat4, Vec3};
use rayon::prelude::*;

use crate::attributes::{parse_hex, RigidBody};
use crate::collision::DEFAULT_FILTER;
use crate::document::{MapDocument, OpenOptions};
use crate::graph::NodeKind;
use crate::PathConfig;

/// Bit `TERRAIN` der Kollisionsgruppen: zählt für die Heightmap.
pub const TERRAIN: u32 = 1 << 8;
/// Referenzen in Referenzen höchstens so tief.
const DEPTH: usize = 4;

/// Höhenabfrage des Terrains (Welt-x/z).
pub type TerrainHeight<'a> = Option<&'a dyn Fn(f32, f32) -> Option<f32>>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
    /// Bits, von denen die Kollisionsgruppe mindestens eines haben muss.
    pub mask: u32,
    /// Suchbereich über und unter dem Punkt (m).
    pub up: f32,
    pub down: f32,
}

/// Kollisionskörper einer Referenzdatei, relativ zu deren Wurzel.
struct Body {
    group: u32,
    positions: Vec<Vec3>,
    indices: Vec<u32>,
}

type Files = Mutex<HashMap<PathBuf, (Option<SystemTime>, Arc<Vec<Body>>)>>;

/// Punkte nach x sortiert, damit ein Dreieck nur seine Nachbarn prüft.
struct Points {
    sorted: Vec<(Vec3, usize)>,
    probe: Probe,
}

impl Points {
    fn range(&self, lo: f32, hi: f32) -> &[(Vec3, usize)] {
        let a = self.sorted.partition_point(|p| p.0.x < lo);
        let b = self.sorted.partition_point(|p| p.0.x <= hi);
        &self.sorted[a..b.max(a)]
    }

    /// Liegt ein Punkt im Bereich der Kugel?
    fn near(&self, c: Vec3, r: f32) -> bool {
        self.range(c.x - r, c.x + r).iter().any(|(p, _)| (p.z - c.z).abs() <= r && c.y - r <= p.y + self.probe.up && c.y + r >= p.y - self.probe.down)
    }

    fn mesh(&self, world: &Mat4, positions: impl Iterator<Item = Vec3>, indices: &[u32]) -> Vec<(usize, f32)> {
        let v: Vec<Vec3> = positions.map(|p| world.transform_point3(p)).collect();
        let mut out = Vec::new();
        for t in indices.chunks_exact(3) {
            let [Some(&a), Some(&b), Some(&c)] = [t[0], t[1], t[2]].map(|i| v.get(i as usize)) else { continue };
            for (p, i) in self.range(a.x.min(b.x).min(c.x), a.x.max(b.x).max(c.x)) {
                if let Some(y) = height_on(*p, a, b, c).filter(|y| self.in_reach(*p, *y)) {
                    out.push((*i, y));
                }
            }
        }
        out
    }

    fn in_reach(&self, p: Vec3, y: f32) -> bool {
        y <= p.y + self.probe.up && y >= p.y - self.probe.down
    }
}

/// Höhe des Dreiecks über x/z von `p`; senkrechte Dreiecke haben keine.
fn height_on(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let d = (b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z);
    if d.abs() < 1e-9 {
        return None;
    }
    let u = ((p.x - a.x) * (c.z - a.z) - (c.x - a.x) * (p.z - a.z)) / d;
    let v = ((b.x - a.x) * (p.z - a.z) - (p.x - a.x) * (b.z - a.z)) / d;
    // Punkte genau auf einer gemeinsamen Kante dürfen nicht durchfallen
    (u >= -1e-5 && v >= -1e-5 && u + v <= 1.0 + 1e-5).then(|| a.y + (b.y - a.y) * u + (c.y - a.y) * v)
}

fn sphere(points: &[Vec3]) -> (Vec3, f32) {
    let Some((lo, hi)) = crate::math::bounds3(points.iter().copied()) else { return (Vec3::ZERO, 0.0) };
    ((lo + hi) * 0.5, lo.distance(hi) * 0.5)
}

fn max_scale(m: &Mat4) -> f32 {
    m.x_axis.truncate().length().max(m.y_axis.truncate().length()).max(m.z_axis.truncate().length())
}

/// Shapes, gegen die ein Strahl mit `mask` stößt: (Node, Kollisionsgruppe).
fn solid(map: &MapDocument) -> impl Iterator<Item = (crate::NodeId, u32)> + '_ {
    map.collision_nodes().into_iter().filter(|c| !c.trigger && matches!(c.body, RigidBody::Static | RigidBody::Kinematic)).filter_map(|c| {
        if map.attr(c.node, "collision").as_deref() == Some("false") {
            return None;
        }
        let group = map.attr(c.node, "collisionFilterGroup").and_then(|v| parse_hex(&v)).unwrap_or(DEFAULT_FILTER);
        Some((c.node, group))
    })
}

fn file_bodies(path: &Path, paths: &PathConfig, depth: usize) -> Arc<Vec<Body>> {
    static FILES: std::sync::OnceLock<Files> = std::sync::OnceLock::new();
    let files = FILES.get_or_init(Default::default);
    let time = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Some((t, bodies)) = files.lock().unwrap_or_else(|e| e.into_inner()).get(path) {
        if *t == time {
            return bodies.clone();
        }
    }
    let mut out = Vec::new();
    // Eine unlesbare Referenz hat keine Kollision; beim Laden der Map wurde sie schon gemeldet
    if let Ok(map) = MapDocument::open_with(path, OpenOptions { paths: paths.clone(), load_shapes: true }) {
        for (n, group) in solid(&map) {
            let (Some(world), Some(mesh)) = (map.world_matrix(n), map.mesh(n)) else { continue };
            out.push(Body { group, positions: mesh.positions.iter().map(|&p| world.transform_point3(p.into())).collect(), indices: mesh.absolute_indices().into_owned() });
        }
        for n in map.nodes_of_kind(NodeKind::ReferenceNode).filter(|_| depth > 0) {
            let (Some(world), Some(file)) = (map.world_matrix(n), map.reference_file(n)) else { continue };
            for b in file_bodies(&file.path, paths, depth - 1).iter() {
                out.push(Body { group: b.group, positions: b.positions.iter().map(|&p| world.transform_point3(p)).collect(), indices: b.indices.clone() });
            }
        }
    }
    let out = Arc::new(out);
    files.lock().unwrap_or_else(|e| e.into_inner()).insert(path.to_path_buf(), (time, out.clone()));
    out
}

impl MapDocument {
    /// Welthöhe der obersten Kollision je Punkt im Suchbereich, `None` ohne Treffer.
    pub fn collision_heights(&self, points: &[Vec3], probe: &Probe, terrain: TerrainHeight) -> Vec<Option<f32>> {
        let mut sorted: Vec<(Vec3, usize)> = points.iter().copied().zip(0..).filter(|(p, _)| p.is_finite()).collect();
        sorted.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        let q = Points { sorted, probe: *probe };
        let mut out: Vec<Option<f32>> = vec![None; points.len()];
        if q.sorted.is_empty() {
            return out;
        }
        let bodies: Vec<(crate::NodeId, u32)> = solid(self).filter(|(_, group)| group & probe.mask != 0).collect();
        let own = bodies.par_iter().flat_map_iter(|&(n, _)| {
            let hits = self.world_matrix(n).zip(self.mesh(n)).map(|(world, mesh)| {
                let near = mesh.bounding_sphere.is_none_or(|[x, y, z, r]| q.near(world.transform_point3(Vec3::new(x, y, z)), r * max_scale(&world)));
                if near { q.mesh(&world, mesh.positions.iter().map(|&p| p.into()), &mesh.absolute_indices()) } else { Vec::new() }
            });
            hits.unwrap_or_default()
        });
        let mut hits: Vec<(usize, f32)> = own.collect();

        // Jede Datei nur einmal lesen
        let mut places: HashMap<PathBuf, Vec<Mat4>> = HashMap::new();
        for n in self.nodes_of_kind(NodeKind::ReferenceNode) {
            if let (Some(world), Some(file)) = (self.world_matrix(n), self.reference_file(n)) {
                places.entry(file.path.clone()).or_default().push(world);
            }
        }
        let places: Vec<(PathBuf, Vec<Mat4>)> = places.into_iter().collect();
        hits.par_extend(places.par_iter().flat_map_iter(|(path, worlds)| {
            let bodies = file_bodies(path, self.path_config(), DEPTH);
            let mut hits = Vec::new();
            for b in bodies.iter().filter(|b| b.group & probe.mask != 0) {
                let (c, r) = sphere(&b.positions);
                for world in worlds.iter().filter(|w| q.near(w.transform_point3(c), r * max_scale(w))) {
                    hits.extend(q.mesh(world, b.positions.iter().copied(), &b.indices));
                }
            }
            hits
        }));
        if let Some(height) = terrain.filter(|_| probe.mask & TERRAIN != 0) {
            hits.extend(q.sorted.iter().filter_map(|(p, i)| height(p.x, p.z).filter(|y| q.in_reach(*p, *y)).map(|y| (*i, y))));
        }
        for (i, y) in hits {
            out[i] = Some(out[i].map_or(y, |old| old.max(y)));
        }
        out
    }
}
