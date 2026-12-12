use crate::camera::EditorCamera;
use scene::glam::{Mat3, Mat4};
use scene::{MapDocument, NodeId, NodeKind};

#[derive(Default)]
pub struct ActiveCamera {
    node: Option<NodeId>,
    world: Option<Mat4>,
    last_view: Option<EditorCamera>,
    last_move: Option<std::time::Instant>,
}

// Scale affects the camera position, but not its orientation.
fn parent_rotation(map: &MapDocument, node: NodeId) -> Mat3 {
    std::iter::successors(map.parent(node), |&n| map.parent(n)).fold(Mat3::IDENTITY, |r, n| {
        scene::math::rotation_matrix(map.local_transform(n).rotation_deg) * r
    })
}

impl ActiveCamera {
    pub fn node(&self) -> Option<NodeId> {
        self.node
    }

    pub fn sync(&mut self, map: &mut MapDocument, view: &mut EditorCamera) -> bool {
        let camera = |&n: &NodeId| map.is_node(n) && map.kind(n) == NodeKind::Camera;
        let next = map
            .selection
            .primary()
            .filter(camera)
            .or_else(|| self.node.filter(camera))
            .or_else(|| map.persp_camera())
            .or_else(|| map.nodes().iter().copied().find(camera));
        let node = match next {
            Some(n) => n,
            None => {
                *view = EditorCamera::default();
                let (pos, rot) = view.to_persp();
                match map.set_persp_camera(pos, rot) {
                    Ok(n) => n,
                    Err(e) => {
                        tracing::warn!("Editor-Kamera konnte nicht angelegt werden: {e}");
                        return false;
                    }
                }
            }
        };
        let Some(world) = map.world_matrix(node) else {
            return false;
        };
        let projection_changed = view.read_projection(map, node);
        if self.node != Some(node) || self.world != Some(world) {
            // Selection, attribute edits, parent transforms and undo take priority.
            let local = map.local_transform(node);
            if map.parent(node).is_none() {
                view.set_from_persp(local.translation, local.rotation_deg);
            } else {
                let rotation = parent_rotation(map, node) * scene::math::rotation_matrix(local.rotation_deg);
                view.position = world.w_axis.truncate();
                (view.yaw, view.pitch, view.roll) = rotation.to_euler(scene::glam::EulerRot::YXZ);
            }
            self.node = Some(node);
            self.last_move = None;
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
                let continuous = self
                    .last_move
                    .is_some_and(|t| t.elapsed().as_millis() < 350);
                map.navigate_camera(node, local, continuous)
            };
            if let Err(e) = result {
                tracing::warn!("Kamera konnte nicht bewegt werden: {e}");
                *view = old;
                return true;
            }
            self.last_move = Some(std::time::Instant::now());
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
    fn selected_child_camera_tracks_in_local_space_and_undo_updates_view() {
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
        map.selection.set([map.find_by_name("root").unwrap()]);
        for x in [13.0, 14.0] {
            view.position.x = x;
            active.sync(&mut map, &mut view);
        }
        assert!(map
            .local_transform(cam)
            .translation
            .abs_diff_eq(Vec3::Z * 4.0, 0.001));
        assert_eq!(
            map.local_transform(map.persp_camera().unwrap()).translation,
            Vec3::ZERO
        );
        assert!(map.undo());
        active.sync(&mut map, &mut view);
        assert!(view.position.abs_diff_eq(Vec3::X * 12.0, 0.001));
        assert!(map.redo());
        active.sync(&mut map, &mut view);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("active-camera-{}.i3d", std::process::id()));
        crate::app::save_map(&mut map, &path, view.to_persp()).unwrap();
        let back = doc(&std::fs::read_to_string(&path).unwrap());
        std::fs::remove_file(path).unwrap();
        assert_eq!(
            back.local_transform(back.persp_camera().unwrap())
                .translation,
            Vec3::ZERO
        );
        assert!(back
            .world_matrix(back.find_by_name("custom").unwrap())
            .unwrap()
            .w_axis
            .truncate()
            .abs_diff_eq(Vec3::X * 14.0, 0.001));
        map.selection.set([map.persp_camera().unwrap()]);
        active.sync(&mut map, &mut view);
        assert_eq!(view.position, Vec3::ZERO);
    }
}
