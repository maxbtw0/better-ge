//! Tastaturgestartete Transformation im Viewport.

use super::*;
use egui::Key;

const AXIS_NAMES: [&str; 3] = ["X", "Y", "Z"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Constraint {
    Free,
    Axis(usize, GizmoSpace),
    Plane(usize, GizmoSpace),
}

impl Constraint {
    fn allows(self, axis: usize) -> bool {
        match self {
            Self::Free => true,
            Self::Axis(i, _) => axis == i,
            Self::Plane(i, _) => axis != i,
        }
    }

    fn space(self) -> GizmoSpace {
        match self {
            Self::Free => GizmoSpace::World,
            Self::Axis(_, space) | Self::Plane(_, space) => space,
        }
    }
}

pub struct ModalTransform {
    mode: GizmoMode,
    constraint: Constraint,
    local_frame: GizmoFrame,
    start_mouse: Vec2,
    pub targets: Targets,
    last_op: Option<Op>,
    angle: f32,
    previous_angle: f32,
    number: String,
}

impl ModalTransform {
    pub fn extrusion(&self) -> Option<&crate::spline_overlay::Extrusion> {
        match &self.targets {
            Targets::Point(point) => point.extrusion.as_ref(),
            Targets::Nodes(_) => None,
        }
    }

    pub fn has_translation(&self) -> bool {
        matches!(self.last_op, Some(Op::Translate(delta)) if delta != Vec3::ZERO)
    }

    pub fn new(
        mode: GizmoMode,
        local_frame: GizmoFrame,
        start_mouse: Vec2,
        targets: Targets,
    ) -> Self {
        Self {
            mode,
            constraint: Constraint::Free,
            local_frame,
            start_mouse,
            targets,
            last_op: None,
            angle: 0.0,
            previous_angle: 0.0,
            number: String::new(),
        }
    }

    pub fn type_number(&mut self, key: Key) -> bool {
        use Key::*;
        match key {
            Backspace => {
                self.number.pop();
            }
            Minus if self.number.starts_with('-') => {
                self.number.remove(0);
            }
            Minus => self.number.insert(0, '-'),
            Period | Comma => {
                if !self.number.contains('.') {
                    if matches!(self.number.as_str(), "" | "-") {
                        self.number.push('0');
                    }
                    self.number.push('.');
                }
            }
            Num0 | Num1 | Num2 | Num3 | Num4 | Num5 | Num6 | Num7 | Num8 | Num9 => {
                if self.number.len() < 16 {
                    self.number.push_str(key.name());
                }
            }
            _ => return false,
        }
        true
    }

    fn numeric_op(&self, frame: &GizmoFrame, view: &View) -> Op {
        let value = self
            .number
            .parse::<f32>()
            .unwrap_or(if self.mode == GizmoMode::Scale {
                1.0
            } else {
                0.0
            });
        let components = |other| {
            Vec3::from_array(std::array::from_fn(|i| {
                if self.constraint.allows(i) {
                    value
                } else {
                    other
                }
            }))
        };
        match self.mode {
            GizmoMode::Translate => Op::Translate(if self.constraint == Constraint::Free {
                Vec3::X * value
            } else {
                frame.axes * components(0.0)
            }),
            GizmoMode::Rotate => Op::Rotate {
                axis: match self.constraint {
                    Constraint::Axis(i, _) => frame.axis(i),
                    _ => view.forward,
                },
                angle_deg: value,
            },
            GizmoMode::Scale => Op::Scale(components(1.0)),
            GizmoMode::All => unreachable!(),
        }
    }

    pub fn constrain(&mut self, key: Key, shift: bool, z_up_keys: bool) {
        let axis = match (key, z_up_keys) {
            (Key::X, _) => 0,
            (Key::Y, false) | (Key::Z, true) => 1,
            (Key::Z, false) | (Key::Y, true) => 2,
            _ => return,
        };
        let constraint = if shift && self.mode != GizmoMode::Rotate {
            Constraint::Plane
        } else {
            Constraint::Axis
        };
        let world = constraint(axis, GizmoSpace::World);
        let local = constraint(axis, GizmoSpace::Local);
        self.constraint = if self.constraint == world {
            local
        } else if self.constraint == local {
            Constraint::Free
        } else {
            world
        };
        self.last_op = None;
    }

    fn frame(&self) -> GizmoFrame {
        if self.constraint.space() == GizmoSpace::Local {
            self.local_frame
        } else {
            GizmoFrame {
                axes: Mat3::IDENTITY,
                ..self.local_frame
            }
        }
    }

    /// Wie beim Gizmo ist die Operation relativ zum Startzustand.
    pub fn update(
        &mut self,
        view: &View,
        mouse: Vec2,
        settings: &SnapSettings,
        snap_on: bool,
    ) -> Option<Op> {
        let frame = self.frame();
        let op = if self.number.is_empty() {
            self.mouse_op(view, mouse, settings, snap_on, &frame)?
        } else {
            self.numeric_op(&frame, view)
        };
        if self.last_op == Some(op) {
            return None;
        }
        self.last_op = Some(op);
        Some(op)
    }

    /// Ein leeres Ergebnis setzt die Vorschau auf den Startzustand zurück.
    pub fn node_transforms(&self, op: Op) -> Vec<(NodeId, Transform)> {
        let frame = self.frame();
        let mut nodes = match op {
            Op::Translate(delta) if delta == Vec3::ZERO => Vec::new(),
            Op::Rotate { angle_deg: 0.0, .. } => Vec::new(),
            Op::Scale(factors) if factors == Vec3::ONE => Vec::new(),
            Op::Scale(factors) => self.scale(&frame, factors),
            _ => apply_op(op, &frame, self.targets.nodes()),
        };
        if nodes
            .iter()
            .zip(self.targets.nodes())
            .all(|((_, transform), target)| *transform == target.start)
        {
            nodes.clear();
        }
        nodes
    }

    fn mouse_op(
        &mut self,
        view: &View,
        mouse: Vec2,
        settings: &SnapSettings,
        snap_on: bool,
        frame: &GizmoFrame,
    ) -> Option<Op> {
        let origin = frame.origin;
        let center = view.project(origin)?;
        let from = self.start_mouse - center;
        let to = mouse - center;
        let delta = mouse - self.start_mouse;
        let op = match self.mode {
            GizmoMode::Translate if self.constraint == Constraint::Free => {
                let delta = delta * view.world_per_px(origin);
                let snap_axis = |value| snap(value, settings.translate, snap_on);
                Op::Translate(view.right * snap_axis(delta.x) - view.up * snap_axis(delta.y))
            }
            GizmoMode::Translate => {
                let start_ray = view.ray(self.start_mouse);
                let ray = view.ray(mouse);
                let in_plane = |normal: Vec3| {
                    if start_ray.dir.dot(normal).abs() < 0.15 || ray.dir.dot(normal).abs() < 0.15 {
                        return None;
                    }
                    Some(ray.plane(origin, normal)? - start_ray.plane(origin, normal)?)
                };
                let screen_move =
                    || (view.right * delta.x - view.up * delta.y) * view.world_per_px(origin);
                let movement = match self.constraint {
                    Constraint::Free => unreachable!(),
                    Constraint::Plane(i, _) => in_plane(frame.axis(i)).unwrap_or_else(screen_move),
                    Constraint::Axis(i, _) => {
                        let axis = frame.axis(i);
                        let distance = if axis.dot(view.forward).abs() < 0.98 {
                            start_ray.closest_on_line(origin, axis)
                                .zip(ray.closest_on_line(origin, axis))
                                .map(|(start, end)| end - start)
                        } else {
                            None
                        };
                        axis * distance.unwrap_or_else(|| {
                            let direction =
                                screen_axis(view, origin, axis).normalize_or(Vec2::NEG_Y);
                            delta.dot(direction) * view.world_per_px(origin)
                        })
                    }
                };
                let components = frame.axes.transpose() * movement;
                let allowed = Vec3::from_array(std::array::from_fn(|i| {
                    if self.constraint.allows(i) {
                        snap(components[i], settings.translate, snap_on)
                    } else {
                        0.0
                    }
                }));
                Op::Translate(frame.axes * allowed)
            }
            GizmoMode::Rotate => {
                let axis = match self.constraint {
                    Constraint::Axis(i, _) => frame.axis(i),
                    _ => view.forward,
                };
                if from.length() < 8.0 {
                    self.angle = delta.x / RADIUS_PX;
                } else if to.length() > 2.0 {
                    let angle = from.perp_dot(to).atan2(from.dot(to));
                    self.angle += wrap_pi(angle - self.previous_angle);
                    self.previous_angle = angle;
                }
                let angle_deg = self.angle.to_degrees()
                    * if axis.dot(view.forward) < 0.0 {
                        -1.0
                    } else {
                        1.0
                    };
                Op::Rotate {
                    axis,
                    angle_deg: snap(angle_deg, settings.rotate_deg, snap_on),
                }
            }
            GizmoMode::Scale => {
                let factor = if from.length() < 8.0 {
                    let direction = match self.constraint {
                        Constraint::Axis(i, _) => {
                            screen_axis(view, origin, frame.axis(i)).normalize_or(Vec2::X)
                        }
                        _ => Vec2::X,
                    };
                    1.0 + delta.dot(direction) / RADIUS_PX
                } else {
                    to.length() / from.length() * if from.dot(to) < 0.0 { -1.0 } else { 1.0 }
                };
                let factor = snap(factor - 1.0, settings.scale, snap_on) + 1.0;
                Op::Scale(Vec3::from_array(std::array::from_fn(|i| {
                    if self.constraint.allows(i) {
                        factor
                    } else {
                        1.0
                    }
                })))
            }
            GizmoMode::All => unreachable!("Kein Tastenkürzel für diesen Transformationsmodus"),
        };
        Some(op)
    }

    fn scale(&self, frame: &GizmoFrame, factors: Vec3) -> Vec<(NodeId, Transform)> {
        let stretch = frame.axes * Mat3::from_diagonal(factors) * frame.axes.transpose();
        self.targets.nodes()
            .iter()
            .map(|t| {
                let parent = Mat3::from_mat4(t.parent_world);
                let in_parent = parent.inverse() * stretch * parent;
                let translation = parent.inverse()
                    * (stretch - Mat3::IDENTITY)
                    * (t.parent_world.transform_point3(t.start.translation) - frame.origin);
                // TRS kann keine Scherung speichern. Bei Weltachsen bleiben deshalb die
                // lokalen Drehachsen erhalten und übernehmen jeweils ihre gestreckte Länge.
                let local_factors = if self.constraint.space() == GizmoSpace::Local
                    || factors.x == factors.y && factors.y == factors.z
                {
                    factors
                } else {
                    let rotation = scene::math::rotation_matrix(t.start.rotation_deg);
                    Vec3::from_array(std::array::from_fn(|i| {
                        let axis = rotation.col(i);
                        let scaled = in_parent * axis;
                        scaled.length().copysign(scaled.dot(axis))
                    }))
                };
                (
                    t.node,
                    Transform {
                        translation: keep_unchanged(
                            t.start.translation + translation,
                            t.start.translation,
                            1e-6,
                        ),
                        scale: keep_unchanged(t.start.scale * local_factors, t.start.scale, 1e-6),
                        ..t.start
                    },
                )
            })
            .collect()
    }

    pub fn label(&self) -> String {
        let axes = match self.constraint {
            Constraint::Free => String::new(),
            Constraint::Axis(i, space) => format!(" · {} ({})", AXIS_NAMES[i], space.label()),
            Constraint::Plane(i, space) => {
                let (a, b) = other_axes(i);
                format!(" · {}{} ({})", AXIS_NAMES[a], AXIS_NAMES[b], space.label())
            }
        };
        let unit = match self.mode {
            GizmoMode::Rotate => "°",
            GizmoMode::Translate => " m",
            _ => "×",
        };
        let value = if self.number.is_empty() {
            String::new()
        } else {
            format!(" · {}{unit}", self.number)
        };
        format!("{}{axes}{value}", self.mode.label())
    }

    /// Kleines Achsenkreuz an jeder verschobenen TransformGroup (sie hat sonst keine sichtbare Geometrie).
    pub fn draw_group_crosses(
        &self,
        painter: &egui::Painter,
        view: &View,
        map: &scene::MapDocument,
    ) {
        // Bei riesigen Auswahlen genügt ein Teil der Kreuze.
        const MAX_CROSSES: usize = 1000;
        let groups = self.targets.nodes().iter().filter(|t| map.kind(t.node) == scene::NodeKind::TransformGroup);
        let mut left = MAX_CROSSES;
        for t in groups {
            if left == 0 {
                break;
            }
            let Some(world) = map.world_matrix(t.node) else {
                continue;
            };
            let p = world.w_axis.truncate();
            let Some(c) = view.project(p).filter(|c| painter.clip_rect().expand(20.0).contains(pos(*c))) else { continue };
            left -= 1;
            // ~14 px Armlänge unabhängig vom Abstand
            let len = 14.0;
            for (i, color) in COL_AXIS.into_iter().enumerate() {
                let dir = screen_axis(view, p, world.col(i).truncate().normalize_or_zero());
                if dir.length_squared() < 1e-6 {
                    continue;
                }
                let d = dir.normalize() * len;
                painter.line_segment([pos(c - d), pos(c + d)], Stroke::new(2.0, color));
            }
            painter.circle_filled(pos(c), 2.5, egui::Color32::WHITE);
        }
    }

    pub fn draw_guides(&self, painter: &egui::Painter, view: &View) {
        if self.constraint == Constraint::Free {
            return;
        }
        let frame = self.frame();
        let Some(center) = view.project(frame.origin) else {
            return;
        };
        for (i, color) in COL_AXIS.into_iter().enumerate() {
            if self.constraint.allows(i) {
                let direction = screen_axis(view, frame.origin, frame.axis(i));
                if direction.length_squared() > 0.0001 {
                    let extent = direction.normalize() * view.size.length();
                    painter.line_segment(
                        [pos(center - extent), pos(center + extent)],
                        Stroke::new(1.5, color),
                    );
                } else {
                    painter.circle_filled(pos(center), 3.0, color);
                }
            }
        }
    }
}

/// Richtung einer 3D-Geraden im Bild, unabhängig davon, ob ein Ende hinter der Kamera liegt.
fn screen_axis(view: &View, origin: Vec3, axis: Vec3) -> Vec2 {
    let c = view.view_proj * origin.extend(1.0);
    let a = view.view_proj * axis.extend(0.0);
    Vec2::new(a.x - a.w * c.x / c.w, a.w * c.y / c.w - a.y) * view.size
}
