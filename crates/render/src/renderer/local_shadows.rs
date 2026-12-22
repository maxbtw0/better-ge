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
        // Die sechs Würfelseiten eines Punktlichts teilen sich Ort und Reichweite.
        let mut lights: Vec<_> = faces.iter().map(|f| (f.camera.position, f.range)).collect();
        lights.dedup();
        let lights = &lights[..];
        let candidates = |m: usize| {
            let (mesh, runs) = (&meshes[m], &self.mesh_runs[m]);
            let positions = runs.iter().cloned().flatten().filter(|_| mesh.index_count > 0);
            positions.filter_map(move |p| {
                let c = &self.cull[p];
                if !c.casts || !c.visible || c.hide_mesh {
                    return None;
                }
                let center = c.sphere.truncate();
                let near = |&(eye, range): &(Vec3, f32)| center.distance_squared(eye) <= (range + c.sphere.w).powi(2);
                if !lights.iter().any(near) {
                    return None;
                }
                let material = c.material as usize;
                let kind = shadow_kind(passes.get(material).copied().unwrap_or_default())?;
                let clip = if use_clip { c.clip_distance } else { f32::INFINITY };
                if !within_view_distance(c.sphere, clip, c.lod.as_ref(), eye) {
                    return None;
                }
                let slot = if kind == 2 { 0 } else { slots.get(material).copied().unwrap_or(0) };
                Some((m, kind, slot, p as u32))
            })
        };
        let candidates: Vec<(usize, usize, usize, u32)> = self
            .mesh_parts(meshes.len())
            .into_par_iter()
            .flat_map_iter(|part| part.flat_map(candidates))
            .collect();

        let mut lists = vec![Vec::new(); faces.len()];
        out.resize_with(faces.len(), Vec::new);
        for casters in candidates.chunk_by(|a, b| a.0 == b.0) {
            let mesh = &meshes[casters[0].0];
            for &(_, kind, slot, p) in casters {
                let sphere = self.cull[p as usize].sphere;
                let center = sphere.truncate();
                for (i, f) in faces.iter().enumerate() {
                    if center.distance_squared(f.camera.position) <= (f.range + sphere.w).powi(2)
                        && frusta[i].intersects_sphere(center, sphere.w)
                    {
                        lists[i].push((kind, slot, p));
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
