//! „Freeze Transformations“ wie im GE: Verschiebung, Drehung oder Skalierung eines Nodes wird
//! neutral, der entfallene Teil wandert ins Mesh und in die Kinder. In der Welt ändert sich nichts.
//!
//! Lokal gilt vorher `L`, nachher `L'` (ohne die gewählten Teile). Vertices und Kinder bekommen `F = L'⁻¹ · L` davor.

use std::collections::{HashMap, HashSet};

use glam::{Mat3, Mat4, Vec3};
use shapes::{Entity, Indices, Mesh, MeshKind, MeshTrailer};

use crate::{Command, MapDocument, NodeId, NodeKind, SceneError, Transform};

type Result<T> = std::result::Result<T, SceneError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FreezeOptions {
    pub translation: bool,
    pub rotation: bool,
    pub scale: bool,
    /// Bearbeitete Nodes mit gemeinsamem Mesh und gleicher Transformation teilen sich danach wieder eines. Aus: jeder
    /// Node bekommt ein eigenes. Nicht bearbeitete Nodes behalten ihr Mesh in jedem Fall.
    pub keep_instances: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FreezeReport {
    pub frozen: usize,
    /// Nodes, die schon neutral waren.
    pub unchanged: usize,
    /// Unveränderte Nodes mit Grund.
    pub skipped: Vec<(NodeId, &'static str)>,
}

impl MapDocument {
    /// Setzt die gewählten Teile der Transformation zurück, ein Undo-Schritt.
    pub fn freeze_transforms(&mut self, nodes: &[NodeId], o: FreezeOptions) -> Result<FreezeReport> {
        let chosen: HashSet<NodeId> = nodes.iter().copied().collect();
        // Eltern vor Kindern: Ein Kind bekommt erst den Anteil des Elternteils und wird dann selbst zurückgesetzt.
        let nodes: Vec<NodeId> = self.nodes().iter().copied().filter(|n| chosen.contains(n)).collect();
        let bones: HashSet<NodeId> = self.skin_bones(self.nodes()).into_values().flatten().flatten().collect();
        // Fehlt die Animationsdatei, gibt es auch keine Keyframes, die nicht mehr passen könnten.
        let animation = self.open_animation().ok().flatten().cloned();
        let animated: HashSet<u32> = animation.iter().flat_map(|a| &a.sets).flat_map(|s| &s.clips).flat_map(|c| &c.tracks).map(|t| t.node_id).collect();
        let animated = |m: &Self, n: NodeId| !animated.is_empty() && m.node_id_attr(n).is_some_and(|id| animated.contains(&id));
        let mut users = self.shape_users();
        let mut shared: HashMap<(u32, [u32; 16]), u32> = HashMap::new();
        let mut report = FreezeReport::default();
        self.with_transaction(t!("Freeze Transformations"), |m| {
            for n in nodes {
                let old = m.local_transform(n);
                let mut new = old;
                if o.translation {
                    new.translation = Vec3::ZERO;
                }
                if o.rotation {
                    new.rotation_deg = Vec3::ZERO;
                }
                if o.scale {
                    new.scale = Vec3::ONE;
                }
                if new == old {
                    report.unchanged += 1;
                    continue;
                }
                let baked = new.matrix().inverse() * old.matrix();
                let children = m.children(n);
                let reason = if bones.contains(&n) {
                    Some(t!("moves a mesh as a bone"))
                } else if animated(m, n) || children.iter().any(|&c| animated(m, c)) {
                    Some(t!("is animated or has animated children"))
                } else {
                    m.freeze_obstacle(n, &old, &baked)
                };
                let moved: Option<Vec<_>> = children.into_iter().map(|c| Some((c, exact(&(baked * m.local_transform(c).matrix()))?))).collect();
                let (None, Some(moved)) = (reason, moved) else {
                    report.skipped.push((n, reason.unwrap_or(t!("rotated children would be distorted"))));
                    continue;
                };
                if let Some(id) = m.shape_id(n) {
                    let key = (id, baked.to_cols_array().map(|v| (v + 0.0).to_bits()));
                    let known = shared.get(&key).copied().filter(|_| o.keep_instances);
                    let left = users.get_mut(&id).expect("gezählt");
                    if known.is_none() && *left == 1 {
                        let entity = transformed(m.shape_entity(id).expect("geprüft"), &baked, id);
                        m.set_shape_entity(id, Some(entity))?;
                        shared.insert(key, id);
                    } else {
                        *left -= 1;
                        let unused = *left == 0;
                        let new_id = known.unwrap_or_else(|| {
                            let source = m.shape_entity(id).expect("geprüft").clone();
                            m.add_shape_entity(|new_id| transformed(&source, &baked, new_id))
                        });
                        shared.insert(key, new_id);
                        *users.entry(new_id).or_default() += 1;
                        m.execute(Command::SetAttribute { node: n, name: "shapeId".into(), value: Some(new_id.to_string()) })?;
                        if unused {
                            m.set_shape_entity(id, None)?;
                        }
                    }
                }
                let transforms = std::iter::once((n, new)).chain(moved).collect();
                m.execute(Command::SetTransforms { nodes: transforms })?;
                report.frozen += 1;
            }
            Ok(report)
        })
    }

    /// Warum sich `node` nicht zurücksetzen lässt.
    fn freeze_obstacle(&self, node: NodeId, old: &Transform, baked: &Mat4) -> Option<&'static str> {
        if old.scale.min_element().abs().min(old.scale.max_element().abs()) == 0.0 || !baked.is_finite() {
            return Some(t!("Scale 0"));
        }
        if self.attr(node, "joint").is_some_and(|v| v != "false") {
            return Some(t!("is a joint, its position matters"));
        }
        if self.spline_surface(node).is_some() {
            return Some(t!("Spline surface"));
        }
        match self.kind(node) {
            NodeKind::TransformGroup => None,
            NodeKind::Shape => match self.shape_id(node).and_then(|id| self.shape_entity(id)) {
                Some(Entity::Spline(_)) => None,
                Some(Entity::Mesh(m)) if m.skin.is_some() => Some(t!("Mesh with bones")),
                Some(Entity::Mesh(m)) if m.kind != MeshKind::Shape || matches!(m.trailer, MeshTrailer::Tree(_)) => Some(t!("Tree mesh")),
                Some(Entity::Mesh(_)) => None,
                _ => Some(t!("Geometry is not readable")),
            },
            _ => Some(t!("has neither a mesh nor children that could take over the transformation")),
        }
    }
}

/// Zerlegung ohne Verlust, `None` bei Scherung.
fn exact(m: &Mat4) -> Option<Transform> {
    let t = Transform::from_matrix(m);
    let size = Mat3::from_mat4(*m).to_cols_array().into_iter().fold(0.0f32, |a, v| a.max(v.abs()));
    let (a, b) = (Mat3::from_mat4(*m), Mat3::from_mat4(t.matrix()));
    a.abs_diff_eq(b, size.max(1e-12) * 1e-4).then_some(t)
}

fn transformed(entity: &Entity, m: &Mat4, id: u32) -> Entity {
    let mut entity = entity.clone();
    let point = |p: &mut [f32; 3]| *p = m.transform_point3(Vec3::from(*p)).to_array();
    match &mut entity {
        Entity::Mesh(mesh) => {
            mesh.positions.iter_mut().for_each(point);
            bake_directions(mesh, &Mat3::from_mat4(*m));
            mesh.id = id;
        }
        Entity::Spline(s) => {
            s.points.iter_mut().for_each(point);
            s.id = id;
        }
        _ => unreachable!("vorher geprüft"),
    }
    entity
}

/// Alles, was an den schon transformierten Positionen hängt.
fn bake_directions(mesh: &mut Mesh, linear: &Mat3) {
    let mirrored = linear.determinant() < 0.0;
    let normal = linear.inverse().transpose();
    for n in mesh.normals.iter_mut().flatten() {
        *n = (normal * Vec3::from(*n)).normalize_or_zero().to_array();
    }
    for t in mesh.tangents.iter_mut().flatten() {
        let v = (*linear * Vec3::new(t[0], t[1], t[2])).normalize_or_zero();
        *t = [v.x, v.y, v.z, if mirrored { -t[3] } else { t[3] }];
    }
    if mirrored {
        // Gespiegelte Dreiecke zeigten sonst mit der Rückseite nach außen
        match &mut mesh.indices {
            Indices::U16(v) => v.chunks_exact_mut(3).for_each(|t| t.swap(1, 2)),
            Indices::U32(v) => v.chunks_exact_mut(3).for_each(|t| t.swap(1, 2)),
        }
    }
    if let (Some(sphere), Some((lo, hi))) = (&mut mesh.bounding_sphere, crate::math::bounds3(mesh.positions.iter().map(|&p| p.into()))) {
        let center = (lo + hi) / 2.0;
        let radius = mesh.positions.iter().map(|&p| center.distance(p.into())).fold(0.0, f32::max);
        *sphere = center.extend(radius).to_array();
    }
    let rigid = (*linear * linear.transpose()).abs_diff_eq(Mat3::IDENTITY, 1e-4);
    if !rigid {
        let indices = mesh.absolute_indices().into_owned();
        for s in &mut mesh.subsets {
            let range = s.first_index as usize..(s.first_index + s.num_indices) as usize;
            for (density, uv) in s.uv_densities.iter_mut().zip(mesh.uvs.iter().flatten()) {
                *density = shapes::uv_density(&mesh.positions, uv, indices.get(range.clone()).unwrap_or(&[]));
            }
        }
    }
    // Gekochte Kollision gilt für die alten Positionen, beim Speichern entsteht sie neu
    if let MeshTrailer::Attachments(a) = &mut mesh.trailer {
        a.clear();
    }
}
