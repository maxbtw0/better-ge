use crate::camera::EditorCamera;
use scene::glam::{Mat3, Mat4};
use scene::{MapDocument, NodeId, NodeKind};

#[derive(Default)]
pub struct ActiveCamera {
    node: Option<NodeId>,
    world: Option<Mat4>,
    last_view: Option<EditorCamera>,
    detached: bool,
    free_view: Option<EditorCamera>,
}

// Scale affects the camera position, but not its orientation.
fn parent_rotation(map: &MapDocument, node: NodeId) -> Mat3 {
    std::iter::successors(map.parent(node), |&n| map.parent(n)).fold(Mat3::IDENTITY, |r, n| {
        scene::math::rotation_matrix(map.local_transform(n).rotation_deg) * r
    })
}

impl ActiveCamera {
    pub fn detached(&self) -> bool {
        self.detached
    }

    pub fn node(&self) -> Option<NodeId> {
        self.node
    }

    /// Nummernblock-Ansichten bleiben lokal, auch bei einer aktiven Map-Kamera.
    pub fn switch_view(&mut self, view: &mut EditorCamera, command: crate::keybinds::Command) {
        use crate::keybinds::Command::*;
        use std::f32::consts::{FRAC_PI_2, PI};
        if command == ViewCamera {
            if self.detached {
                self.free_view = Some(*view);
                *view = self.last_view.unwrap_or(*view);
            } else if let Some(saved) = self.free_view {
                *view = saved;
            }
            self.detached = !self.detached;
            return;
        }
        self.detached = true;
        let pivot = view.pivot();
        let step = 15_f32.to_radians();
        let mut align = |yaw, pitch| {
            view.yaw = yaw;
            view.pitch = pitch;
            view.roll = 0.0;
            if !view.orthographic {
                view.ortho_height = 2.0 * view.orbit_distance * (view.fov_y * 0.5).tan();
                view.orthographic = true;
            }
        };
        match command {
            ViewFront => align(0.0, 0.0),
            ViewBack => align(PI, 0.0),
            ViewLeft => align(-FRAC_PI_2, 0.0),
            ViewRight => align(FRAC_PI_2, 0.0),
            ViewTop => align(0.0, -FRAC_PI_2),
            ViewBottom => align(0.0, FRAC_PI_2),
            ViewReverse => {
                if view.pitch.abs() < FRAC_PI_2 {
                    view.yaw += PI;
                }
                view.pitch = -view.pitch;
            }
            ViewOrbitLeft => view.yaw -= step,
            ViewOrbitRight => view.yaw += step,
            ViewOrbitUp | ViewOrbitDown => {
                view.pitch += if command == ViewOrbitUp { -step } else { step };
                if view.pitch.abs() > FRAC_PI_2 {
                    view.pitch = PI.copysign(view.pitch) - view.pitch;
                    view.yaw += PI;
                }
            }
            ViewProjection => {
                let ratio = 2.0 * (view.fov_y * 0.5).tan();
                if view.orthographic {
                    view.orbit_distance = (view.ortho_height / ratio).clamp(0.05, 20000.0);
                } else {
                    view.ortho_height = view.orbit_distance * ratio;
                }
                view.orthographic = !view.orthographic;
            }
            _ => unreachable!(),
        }
        view.position = pivot - view.forward() * view.orbit_distance;
    }

    pub fn sync(&mut self, map: &mut MapDocument, view: &mut EditorCamera) -> bool {
        let camera = |&n: &NodeId| map.is_node(n) && map.kind(n) == NodeKind::Camera;
        let next = map
            .selection
            .primary()
            .filter(camera)
            .or_else(|| self.node.filter(camera))
            .or_else(|| map.persp_camera())
            .or_else(|| map.nodes_of_kind(NodeKind::Camera).next());
        let node = match next {
            Some(n) => n,
            None => {
                *view = EditorCamera::default();
                let (pos, rot) = view.to_persp();
                match map.set_persp_camera(pos, rot) {
                    Ok(n) => n,
                    Err(e) => {
                        tracing::warn!("{}", t!("Could not create editor camera: {e}"));
                        return false;
                    }
                }
            }
        };
        let Some(world) = map.world_matrix(node) else {
            return false;
        };
        if self.node != Some(node) || self.world != Some(world) {
            self.detached = false;
            self.free_view = None;
        } else if self.detached {
            return false;
        }
        let projection_changed = view.read_projection(map, node);
        if self.node != Some(node) || self.world != Some(world) {
            // Selection, attribute edits, parent transforms and undo take priority.
            let local = map.local_transform(node);
            if map.parent(node).is_none() {
                view.set_from_persp(local.translation, local.rotation_deg);
            } else {
                let rotation =
                    parent_rotation(map, node) * scene::math::rotation_matrix(local.rotation_deg);
                view.position = world.w_axis.truncate();
                (view.yaw, view.pitch, view.roll) = rotation.to_euler(scene::glam::EulerRot::YXZ);
            }
            self.node = Some(node);
        } else {
            let old = self.last_view.unwrap();
            let moved = old.position != view.position;
            let rotated = (old.yaw, old.pitch, old.roll) != (view.yaw, view.pitch, view.roll);
            if !moved && !rotated {
                return projection_changed;
            }
            let mut local = map.local_transform(node);
            if moved {
                let parent = map
                    .parent(node)
                    .and_then(|n| map.world_matrix(n))
                    .unwrap_or(Mat4::IDENTITY);
                local.translation = parent.inverse().transform_point3(view.position);
                if !local.translation.is_finite() {
                    *view = old;
                    return true;
                }
            }
            if rotated {
                let r =
                    Mat3::from_euler(scene::glam::EulerRot::YXZ, view.yaw, view.pitch, view.roll);
                local.rotation_deg =
                    scene::math::euler_xyz_deg(&(parent_rotation(map, node).transpose() * r));
            }
            let result = if map.persp_camera() == next {
                map.set_persp_camera(local.translation, local.rotation_deg)
                    .map(|_| ())
            } else {
                map.navigate_camera(node, local)
            };
            if let Err(e) = result {
                tracing::warn!("{}", t!("Could not move camera: {e}"));
                *view = old;
                return true;
            }
        }
        // Keep both snapshots: XML rounding must never feed back into navigation.
        self.world = map.world_matrix(node);
        self.last_view = Some(*view);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_sync::tests::doc;
    use scene::glam::Vec3;

    #[test]
    fn views_preserve_pivot_and_leave_camera_unchanged() {
        use crate::keybinds::Command::*;
        let mut map = crate::loader::new_map(scene::PathConfig::default()).map;
        let mut view = EditorCamera::default();
        let mut active = crate::app::install_camera(&mut map, &mut view);
        let original = view;
        let xml = map.document().write();
        for (command, dir) in [
            (ViewTop, -Vec3::Y),
            (ViewBottom, Vec3::Y),
            (ViewFront, -Vec3::Z),
            (ViewBack, Vec3::Z),
            (ViewRight, -Vec3::X),
            (ViewLeft, Vec3::X),
        ] {
            active.switch_view(&mut view, command);
            active.sync(&mut map, &mut view);
            assert!(view.orthographic && view.forward().abs_diff_eq(dir, 1e-5));
            assert!(view.pivot().abs_diff_eq(original.pivot(), 1e-4));
        }
        active.switch_view(&mut view, ViewProjection);
        assert!(!view.orthographic);
        let free = view;
        active.switch_view(&mut view, ViewCamera);
        assert_eq!(view, original);
        active.switch_view(&mut view, ViewCamera);
        assert_eq!(view, free);
        assert_eq!(xml, map.document().write());
    }

    #[test]
    fn missing_camera_starts_at_twenty_and_looks_at_origin_even_after_deletion() {
        let mut map = crate::loader::new_map(scene::PathConfig::default()).map;
        let mut view = EditorCamera::default();
        view.position = Vec3::splat(-123.0);
        view.orthographic = true;
        let mut active = crate::app::install_camera(&mut map, &mut view);
        assert!(!map.is_modified());
        for pass in 0..2 {
            if pass == 1 {
                view.position = Vec3::X;
                active.sync(&mut map, &mut view);
                map.selection.set([active.node().unwrap()]);
                crate::actions::delete_selection(&mut map).unwrap();
                active.sync(&mut map, &mut view);
            }
            let cam = map.persp_camera().unwrap();
            assert_eq!(active.node(), Some(cam));
            assert_eq!(map.roots(), [cam]);
            assert_eq!(map.local_transform(cam).translation, Vec3::splat(20.0));
            assert!(view.pivot().abs_diff_eq(Vec3::ZERO, 0.0001));
            assert!(!view.orthographic);
        }
        assert!(map.undo());
        active.sync(&mut map, &mut view);
        assert_eq!(map.roots().len(), 1);
        assert_eq!(view.position, Vec3::X);
    }

    #[test]
    fn navigation_and_attributes_update_each_other() {
        let mut map = doc(r#"<i3D><Scene><Camera name="persp" nodeId="1"/></Scene></i3D>"#);
        let cam = map.persp_camera().unwrap();
        let mut view = EditorCamera::default();
        let mut active = ActiveCamera::default();
        active.sync(&mut map, &mut view);
        view.position = Vec3::new(1.0, 3.0, 5.0);
        view.yaw = 0.6;
        active.sync(&mut map, &mut view);
        let mut transform = map.local_transform(cam);
        assert_eq!(transform.translation, view.position);
        assert!(transform.rotation_deg.abs_diff_eq(view.to_persp().1, 0.001));
        assert!(!map.is_modified());
        map.selection.set([cam]);
        transform.translation = Vec3::Y;
        transform.rotation_deg = Vec3::new(10.0, 20.0, 30.0);
        map.execute(scene::Command::SetTransform {
            node: cam,
            transform,
        })
        .unwrap();
        active.sync(&mut map, &mut view);
        assert_eq!(view.position, Vec3::Y);
        assert!(view.to_persp().1.abs_diff_eq(transform.rotation_deg, 0.001));
        assert!(!active.sync(&mut map, &mut view));
    }

    #[test]
    fn flying_through_a_child_camera_moves_it_without_undo_steps() {
        let mut map = doc(
            r#"<i3D><Scene><TransformGroup name="root" translation="10 0 0" rotation="0 90 0" nodeId="1"><Camera name="custom" translation="0 0 2" nodeId="2"/></TransformGroup><Camera name="persp" nodeId="3"/></Scene></i3D>"#,
        );
        let cam = map.find_by_name("custom").unwrap();
        let mut view = EditorCamera::default();
        let mut active = ActiveCamera::default();
        active.sync(&mut map, &mut view);
        map.selection.set([cam]);
        active.sync(&mut map, &mut view);
        assert!(view.position.abs_diff_eq(Vec3::X * 12.0, 0.001));
        let root = map.find_by_name("root").unwrap();
        map.selection.set([root]);
        map.execute(scene::Command::Rename { node: root, name: "renamed".into() }).unwrap();
        assert!(map.undo() && !map.is_modified());
        for x in [13.0, 14.0] {
            view.position.x = x;
            active.sync(&mut map, &mut view);
        }
        assert!(
            map.local_transform(cam)
                .translation
                .abs_diff_eq(Vec3::Z * 4.0, 0.001)
        );
        assert_eq!(
            map.local_transform(map.persp_camera().unwrap()).translation,
            Vec3::ZERO
        );
        assert!(!map.can_undo(), "[Nutzer] Fliegen ist kein Undo-Schritt");
        assert!(map.is_modified(), "die Kamera der Map wurde trotzdem verändert");
        // Redo bleibt erhalten; Undo und Redo anderer Änderungen lassen die Ansicht stehen.
        assert!(map.redo());
        active.sync(&mut map, &mut view);
        assert!(view.position.abs_diff_eq(Vec3::X * 14.0, 0.001));
        assert!(map.undo());
        active.sync(&mut map, &mut view);
        assert!(view.position.abs_diff_eq(Vec3::X * 14.0, 0.001));
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("active-camera-{}.i3d", std::process::id()));
        crate::app::save_map(&mut map, &path, view.to_persp()).unwrap();
        assert!(!map.is_modified());
        let back = doc(&std::fs::read_to_string(&path).unwrap());
        std::fs::remove_file(path).unwrap();
        assert_eq!(
            back.local_transform(back.persp_camera().unwrap())
                .translation,
            Vec3::ZERO
        );
        assert!(
            back.world_matrix(back.find_by_name("custom").unwrap())
                .unwrap()
                .w_axis
                .truncate()
                .abs_diff_eq(Vec3::X * 14.0, 0.001)
        );
        map.selection.set([map.persp_camera().unwrap()]);
        active.sync(&mut map, &mut view);
        assert_eq!(view.position, Vec3::ZERO);
    }
}
