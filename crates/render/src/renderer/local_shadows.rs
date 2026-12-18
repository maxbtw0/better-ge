use super::*;

// Keep all relevant instances of a mesh together, even across cube faces.
impl InstanceSet {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn local_casters(
        &self,
        meshes: &[MeshRange],
        passes: &[MaterialPass],
        faces: &[crate::lights::Face],
        eye: Vec3,
        use_clip: bool,
        slots: &[usize],
        visible: &mut Vec<u32>,
        out: &mut Vec<Vec<(usize, usize, DrawCommand)>>,
    ) {
        let frusta: Vec<_> = faces
            .iter()
            .map(|f| Frustum::from_view_proj(f.camera.view_proj()))
            .collect();
        let mut lists = vec![Vec::new(); faces.len()];
        out.resize_with(faces.len(), Vec::new);
        for (mesh, runs) in meshes.iter().zip(&self.mesh_runs) {
            if mesh.index_count == 0 {
                continue;
            }
            for p in runs.iter().cloned().flatten() {
                let c = &self.cull[p];
                if !c.casts || !c.visible || c.hide_mesh {
                    continue;
                }
                let m = c.material as usize;
                let Some(kind) = shadow_kind(passes.get(m).copied().unwrap_or_default()) else {
                    continue;
                };
                let clip = if use_clip {
                    c.clip_distance
                } else {
                    f32::INFINITY
                };
                if !within_view_distance(c.sphere, clip, c.lod.as_ref(), eye) {
                    continue;
                }
                let slot = if kind == 2 {
                    0
                } else {
                    slots.get(m).copied().unwrap_or(0)
                };
                let center = c.sphere.truncate();
                for (i, f) in faces.iter().enumerate() {
                    if center.distance_squared(f.camera.position) <= (f.range + c.sphere.w).powi(2)
                        && frusta[i].intersects_sphere(center, c.sphere.w)
                    {
                        lists[i].push((kind, slot, p as u32));
                    }
                }
            }
            for (list, draws) in lists.iter_mut().zip(out.iter_mut()) {
                list.sort_unstable();
                for group in list.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
                    draws.push((
                        group[0].0,
                        group[0].1,
                        DrawCommand {
                            index_count: mesh.index_count,
                            instance_count: group.len() as u32,
                            first_index: mesh.first_index,
                            base_vertex: mesh.base_vertex,
                            first_instance: visible.len() as u32,
                        },
                    ));
                    visible.extend(group.iter().map(|v| v.2));
                }
                list.clear();
            }
        }
        for draws in out {
            draws.sort_unstable_by_key(|v| (v.0, v.1));
        }
    }
}
