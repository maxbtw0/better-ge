//! Ansicht → Anzeigen → Physik: Kollisionsformen als Linien. Gezeigt wird, womit das Spiel rechnet: das Dreiecksnetz
//! statischer Körper bzw. die konvexe Hülle bei dynamischen und kinematischen Körpern und Triggern (`scene::cooking`).
//! Inhalte von Referenzdateien fehlen, Kontaktpunkte und Räder gibt es erst in der laufenden Simulation.

use std::collections::HashMap;

use render::glam::{Mat4, Vec3};
use scene::cooking::{collision_wire, CollisionNode, CollisionWire};
use scene::{MapDocument, RigidBody};

use crate::view_options::{PhysicsFlags, ShowFlags};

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
    wires: HashMap<(u32, bool), CollisionWire>,
    /// Stand der hochgeladenen Linien: Revision, Auswahl, Kameraposition.
    shown: Option<(u64, PhysicsFlags, Vec3)>,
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
        *self = Self { shown: self.shown.take().map(|(_, p, eye)| (u64::MAX, p, eye)), ..Self::default() };
    }

    /// Linien neu bauen, wenn sich Map, Auswahl oder Kamera geändert haben (`None` = unverändert).
    pub fn lines_if_changed(&mut self, map: &MapDocument, eye: Vec3, show: ShowFlags) -> Option<Vec<Line>> {
        if !show.physics {
            return self.shown.take().map(|_| Vec::new());
        }
        // Der Tiefentest ändert die Linien nicht.
        let parts = PhysicsFlags { on_top: false, ..show.physics_parts };
        let revision = map.scene_revision();
        if self.shown.is_some_and(|(r, p, e)| r == revision && p == parts && e.distance(eye) < STEP) {
            return None;
        }
        self.shown = Some((revision, parts, eye));
        if self.listed != Some(map.node_revision()) {
            self.listed = Some(map.node_revision());
            self.nodes = map.collision_nodes();
            // Meshes könnten ersetzt worden sein.
            self.wires.clear();
        }
        Some(self.build(map, eye, &parts))
    }

    fn build(&mut self, map: &MapDocument, eye: Vec3, parts: &PhysicsFlags) -> Vec<Line> {
        let mut near: Vec<(f32, CollisionNode, Mat4, [f32; 4])> = self.nodes.iter().filter_map(|c| {
            let color = enabled(c, parts)?;
            let world = map.world_matrix(c.node)?;
            let b = map.mesh(c.node)?.bounding_sphere.unwrap_or([0.0; 4]);
            let radius = b[3] * world.x_axis.truncate().length().max(world.y_axis.truncate().length()).max(world.z_axis.truncate().length());
            let d = world.transform_point3(Vec3::new(b[0], b[1], b[2])).distance(eye) - radius;
            (d < RADIUS).then_some((d, *c, world, color))
        }).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out: Vec<Line> = Vec::new();
        for (_, c, world, color) in near {
            let key = (c.shape_id, c.convex());
            if !self.wires.contains_key(&key) {
                let Some(mesh) = map.mesh(c.node) else { continue };
                self.wires.insert(key, collision_wire(mesh, key.1));
            }
            let wire = &self.wires[&key];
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
        let mut v = PhysicsView::default();
        let off = ShowFlags::default();
        assert!(v.lines_if_changed(&map, Vec3::ZERO, off).is_none(), "aus: nichts zu tun");
        let none = PhysicsFlags { statics: false, dynamics: false, kinematics: false, ..Default::default() };
        let mut lines = |parts| v.lines_if_changed(&map, Vec3::ZERO, ShowFlags { physics: true, physics_parts: parts, ..off });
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
        assert!(v.lines_if_changed(&map, Vec3::X * 1000.0, ShowFlags { physics: true, ..off }).unwrap().is_empty(), "außer Reichweite");
        assert_eq!(v.lines_if_changed(&map, Vec3::ZERO, off), Some(Vec::new()), "abschalten leert die Linien");
    }
}
