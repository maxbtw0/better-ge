//! Ansicht → Anzeigen → Physik: Kollisionsformen als Linien. Gezeigt wird, womit das Spiel rechnet: das Dreiecksnetz
//! statischer Körper bzw. die konvexe Hülle bei dynamischen und kinematischen Körpern und Triggern (`scene::cooking`).
//! Referenzdateien zählen mit, sobald sie geladen sind. Kontaktpunkte und Räder gibt es erst in der laufenden Simulation.

use std::collections::HashMap;

use render::glam::{Mat4, Vec3};
use scene::cooking::{collision_wire, CollisionNode, CollisionWire};
use scene::{MapDocument, NodeKind, RigidBody};

use crate::references::RefLibrary;
use crate::view_options::{PhysicsFlags, ShowFlags};

/// Datei (`None` = Map), shapeId, konvex.
type WireKey = (Option<usize>, u32, bool);
type Line = ([f32; 3], [f32; 3], [f32; 4]);

/// Umkreis um die Kamera (m).
pub const RADIUS: f32 = 200.0;
/// Erst nach so viel Kamerabewegung neu zusammenstellen (m).
const STEP: f32 = 25.0;
/// Obergrenze für den Linienpuffer (56 MB), die nächsten Körper zuerst.
const MAX_LINES: usize = 1_000_000;

pub const STATIC: [f32; 4] = [0.35, 0.9, 0.4, 1.0];
pub const DYNAMIC: [f32; 4] = [1.0, 0.6, 0.15, 1.0];
pub const KINEMATIC: [f32; 4] = [0.3, 0.65, 1.0, 1.0];
pub const TRIGGER: [f32; 4] = [0.95, 0.35, 0.95, 1.0];
const AABB: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const MASS: [f32; 4] = [1.0, 0.95, 0.2, 1.0];

#[derive(Default)]
pub struct PhysicsView {
    /// `node_revision` der Liste.
    listed: Option<u64>,
    nodes: Vec<CollisionNode>,
    /// (shapeId, konvex) → Kanten, erst bei Bedarf.
    wires: HashMap<WireKey, CollisionWire>,
    /// Kollisionen je Referenzdatei samt verschachtelter Dateien, gültig für `files_revision`.
    files: HashMap<usize, FileBodies>,
    files_revision: u64,
    /// Stand der hochgeladenen Linien: Revisionen von Map und Referenzen, Auswahl, Kameraposition.
    shown: Option<([u64; 2], PhysicsFlags, Vec3)>,
}

#[derive(Default)]
struct FileBodies {
    bodies: Vec<Body>,
    /// Größter Abstand eines Körpers von der Wurzel der Datei.
    reach: f32,
}

/// Ein Körper mit Matrix und Bounding-Kugel, bei Referenzdateien relativ zu deren Wurzel.
#[derive(Clone, Copy)]
struct Body {
    key: WireKey,
    node: CollisionNode,
    model: Mat4,
    center: Vec3,
    radius: f32,
}

fn max_scale(m: &Mat4) -> f32 {
    m.x_axis.truncate().length().max(m.y_axis.truncate().length()).max(m.z_axis.truncate().length())
}

fn enabled(c: &CollisionNode, p: &PhysicsFlags) -> Option<[f32; 4]> {
    let (on, color) = match c.body {
        _ if c.trigger => (p.triggers, TRIGGER),
        RigidBody::Static => (p.statics, STATIC),
        RigidBody::Dynamic => (p.dynamics, DYNAMIC),
        RigidBody::Kinematic => (p.kinematics, KINEMATIC),
        RigidBody::None => (false, STATIC),
    };
    on.then_some(color)
}

impl PhysicsView {
    /// Nach dem Öffnen einer anderen Map.
    pub fn reset(&mut self) {
        // `shown` bleibt gesetzt, damit die Linien der alten Map verschwinden.
        *self = Self { shown: self.shown.take().map(|(_, p, eye)| ([u64::MAX; 2], p, eye)), ..Self::default() };
    }

    /// Linien neu bauen, wenn sich Map, Auswahl oder Kamera geändert haben (`None` = unverändert).
    pub fn lines_if_changed(&mut self, map: &MapDocument, refs: &RefLibrary, eye: Vec3, show: ShowFlags) -> Option<Vec<Line>> {
        if !show.physics {
            return self.shown.take().map(|_| Vec::new());
        }
        // Der Tiefentest ändert die Linien nicht.
        let parts = PhysicsFlags { on_top: false, ..show.physics_parts };
        let revision = [map.scene_revision(), refs.tree_revision];
        if self.shown.is_some_and(|(r, p, e)| r == revision && p == parts && e.distance(eye) < STEP) {
            return None;
        }
        self.shown = Some((revision, parts, eye));
        if self.listed != Some(map.node_revision()) {
            self.listed = Some(map.node_revision());
            self.nodes = map.collision_nodes();
            // Meshes der Map könnten ersetzt worden sein.
            self.wires.retain(|k, _| k.0.is_some());
        }
        if self.files_revision != refs.tree_revision {
            self.files_revision = refs.tree_revision;
            self.files.clear();
        }
        Some(self.build(map, refs, eye, &parts))
    }

    fn build(&mut self, map: &MapDocument, refs: &RefLibrary, eye: Vec3, parts: &PhysicsFlags) -> Vec<Line> {
        let mut near: Vec<(f32, Body, Mat4, [f32; 4])> = Vec::new();
        let mut add = |b: &Body, world: Mat4| {
            let Some(color) = enabled(&b.node, parts) else { return };
            let d = world.transform_point3(b.center).distance(eye) - b.radius * max_scale(&world);
            if d < RADIUS {
                near.push((d, *b, world, color));
            }
        };
        for c in &self.nodes {
            let (Some(world), Some(mesh)) = (map.world_matrix(c.node), map.mesh(c.node)) else { continue };
            let s = mesh.bounding_sphere.unwrap_or([0.0; 4]);
            let key = (None, c.shape_id, c.convex());
            add(&Body { key, node: *c, model: world, center: Vec3::new(s[0], s[1], s[2]), radius: s[3] }, world);
        }
        for n in map.nodes_of_kind(NodeKind::ReferenceNode) {
            let (Some(world), Some(file)) = (map.world_matrix(n), refs.node_file(map, n)) else { continue };
            let bodies = self.files.entry(file).or_insert_with(|| file_bodies(refs, file));
            if world.w_axis.truncate().distance(eye) - bodies.reach * max_scale(&world) < RADIUS {
                bodies.bodies.iter().for_each(|b| add(b, world * b.model));
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out: Vec<Line> = Vec::new();
        for (_, body, world, color) in near {
            let c = body.node;
            let wire = self.wires.entry(body.key).or_insert_with(|| match body.key.0 {
                None => map.mesh(c.node).map(|m| collision_wire(&m.positions, &m.absolute_indices(), body.key.2)),
                Some(file) => refs.pick_mesh(file as u32, c.shape_id).map(|m| match &m.indices {
                    shapes::Indices::U16(v) => collision_wire(&m.positions, &v.iter().map(|&i| i as u32).collect::<Vec<_>>(), body.key.2),
                    shapes::Indices::U32(v) => collision_wire(&m.positions, v, body.key.2),
                }),
            }.unwrap_or_default());
            if out.len() + wire.edges.len() > MAX_LINES {
                break;
            }
            let at = |p: [f32; 3]| world.transform_point3(p.into());
            out.extend(wire.edges.iter().map(|&[a, b]| (at(a).to_array(), at(b).to_array(), color)));
            if parts.frames {
                let o = world.w_axis.truncate();
                for k in 0..3 {
                    let mut axis = [0.1, 0.1, 0.1, 1.0];
                    axis[k] = 1.0;
                    out.push((o.to_array(), (o + world.col(k).truncate().normalize_or_zero()).to_array(), axis));
                }
            }
            if parts.aabbs {
                aabb(&mut out, wire, &world);
            }
            if let Some(p) = wire.center_of_mass.filter(|_| parts.centers_of_mass && c.body == RigidBody::Dynamic) {
                let p = at(p);
                out.extend(Vec3::AXES.map(|a| ((p - a * 0.15).to_array(), (p + a * 0.15).to_array(), MASS)));
            }
        }
        out
    }
}

/// Kollisionen einer Referenzdatei samt verschachtelter Dateien, relativ zu ihrer Wurzel.
fn file_bodies(refs: &RefLibrary, file: usize) -> FileBodies {
    let mut out = FileBodies::default();
    // (Datei, Matrix, Dateien auf dem Weg hierher gegen Zyklen)
    let mut stack = vec![(file, Mat4::IDENTITY, vec![file])];
    while let Some((file, at, path)) = stack.pop() {
        let Some(loaded) = refs.loaded(file) else { continue };
        for c in &loaded.collisions {
            let Some(mesh) = loaded.pick.get(&c.node.shape_id) else { continue };
            let (lo, hi) = mesh.positions.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), &p| (lo.min(p.into()), hi.max(p.into())));
            if lo.x > hi.x {
                continue;
            }
            let model = at * c.model;
            let (center, radius) = ((lo + hi) * 0.5, (hi - lo).length() * 0.5);
            out.reach = out.reach.max(model.transform_point3(center).length() + radius * max_scale(&model));
            out.bodies.push(Body { key: (Some(file), c.node.shape_id, c.node.convex()), node: c.node, model, center, radius });
        }
        for &(m, nested) in &loaded.nested {
            if !path.contains(&nested) {
                stack.push((nested, at * m, path.iter().copied().chain([nested]).collect()));
            }
        }
    }
    out
}

/// Welt-Hüllquader aus dem gedrehten lokalen Quader (so rechnet auch Bullet).
fn aabb(out: &mut Vec<Line>, wire: &CollisionWire, world: &Mat4) {
    let corner = |i: usize| world.transform_point3(Vec3::from_array(std::array::from_fn(|k| if i >> k & 1 == 1 { wire.max[k] } else { wire.min[k] })));
    let (lo, hi) = (0..8).map(corner).fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| (lo.min(p), hi.max(p)));
    let p = |i: usize| -> [f32; 3] { std::array::from_fn(|k| if i >> k & 1 == 1 { hi[k] } else { lo[k] }) };
    for i in 0..8usize {
        for k in (0..3).filter(|k| i >> k & 1 == 0) {
            out.push((p(i), p(i | 1 << k), AABB));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_sync::tests::{doc, XML};

    fn boxes() -> MapDocument {
        let mut map = doc(XML);
        for (i, body) in ["static", "dynamic", "kinematic", "trigger"].into_iter().enumerate() {
            let n = map.insert_object(scene::InsertKind::Primitive(scene::Primitive::Cube)).unwrap();
            map.execute(scene::Command::SetAttribute { node: n, name: if body == "trigger" { "static" } else { body }.into(), value: Some("true".into()) }).unwrap();
            if body == "trigger" {
                map.execute(scene::Command::SetAttribute { node: n, name: "trigger".into(), value: Some("true".into()) }).unwrap();
            }
            map.execute(scene::Command::SetAttribute { node: n, name: "translation".into(), value: Some(format!("{} 0 0", i * 5)) }).unwrap();
        }
        map
    }

    #[test]
    fn collision_lines_follow_the_selected_parts() {
        let map = boxes();
        let refs = RefLibrary::new(Default::default(), 0, std::sync::Arc::new(|| {}));
        let mut v = PhysicsView::default();
        let off = ShowFlags::default();
        assert!(v.lines_if_changed(&map, &refs, Vec3::ZERO, off).is_none(), "aus: nichts zu tun");
        let none = PhysicsFlags { statics: false, dynamics: false, kinematics: false, ..Default::default() };
        let mut lines = |parts| v.lines_if_changed(&map, &refs, Vec3::ZERO, ShowFlags { physics: true, physics_parts: parts, ..off });
        // statisch: 12 Kanten + 6 Diagonalen des Dreiecksnetzes; konvex: nur die 12 Kanten der Hülle
        for (parts, color, count) in [
            (PhysicsFlags { statics: true, ..none }, STATIC, 18),
            (PhysicsFlags { dynamics: true, ..none }, DYNAMIC, 12),
            (PhysicsFlags { kinematics: true, ..none }, KINEMATIC, 12),
            (PhysicsFlags { triggers: true, ..none }, TRIGGER, 12),
        ] {
            let l = lines(parts).unwrap();
            assert_eq!(l.len(), count, "{parts:?}");
            assert!(l.iter().all(|l| l.2 == color));
            assert!(lines(parts).is_none(), "unverändert");
            assert!(lines(PhysicsFlags { on_top: true, ..parts }).is_none(), "Tiefentest baut nichts neu");
        }
        let extra = lines(PhysicsFlags { dynamics: true, aabbs: true, frames: true, centers_of_mass: true, ..none }).unwrap();
        assert_eq!(extra.len(), 12 + 12 + 3 + 3);
        assert!(v.lines_if_changed(&map, &refs, Vec3::X * 1000.0, ShowFlags { physics: true, ..off }).unwrap().is_empty(), "außer Reichweite");
        assert_eq!(v.lines_if_changed(&map, &refs, Vec3::ZERO, off), Some(Vec::new()), "abschalten leert die Linien");
    }
}
