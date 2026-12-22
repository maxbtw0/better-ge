use super::*;

/// Merkt sich zwischen den Bildern, welche Instanzen im Bereich der Lampen liegen.
#[derive(Default)]
pub(crate) struct LocalCasters {
    /// Sortierte Positionen in Reichweite einer Lampe, nach Mesh geordnet; `None` = neu suchen.
    near: Option<Vec<u32>>,
    /// Zuletzt gezeichnete Werfer: (Mesh, Art, Slot, Position).
    drawn: Vec<(usize, usize, usize, u32)>,
}

impl LocalCasters {
    /// Lampen, Materialien oder der Instanzbestand haben sich geändert.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

// Keep all relevant instances of a mesh together, even across cube faces.
impl InstanceSet {
    /// Schattenwerfer der Lampenseiten `faces`. `moved`: seit dem letzten Aufruf geänderte sortierte Positionen
    /// (aufsteigend). `false`, wenn sich am Schatten nichts geändert hat.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn local_casters(
        &self,
        meshes: &[MeshRange],
        passes: &[MaterialPass],
        faces: &[crate::lights::Face],
        eye: Vec3,
        use_clip: bool,
        slots: &[usize],
        cache: &mut LocalCasters,
        moved: &[u32],
        visible: &mut Vec<u32>,
        out: &mut Vec<Vec<(usize, usize, DrawCommand)>>,
    ) -> bool {
        let frusta: Vec<_> = faces
            .iter()
            .map(|f| Frustum::from_view_proj(f.camera.view_proj()))
            .collect();
        // Die sechs Würfelseiten eines Punktlichts teilen sich Ort und Reichweite.
        let mut lights: Vec<_> = faces.iter().map(|f| (f.camera.position, f.range)).collect();
        lights.dedup();
        let mesh_of = |p: u32| self.slot_mesh[self.sorted[p as usize] as usize].0 as usize;
        let is_near = |&p: &u32| {
            let c = &self.cull[p as usize];
            c.casts && c.visible && !c.hide_mesh
                && lights.iter().any(|&(eye, range)| c.sphere.truncate().distance_squared(eye) <= (range + c.sphere.w).powi(2))
                && meshes.get(mesh_of(p)).is_some_and(|m| m.index_count > 0)
        };
        let near = match &mut cache.near {
            Some(near) => {
                if !moved.is_empty() {
                    near.retain(|p| moved.binary_search(p).is_err());
                    near.par_extend(moved.par_iter().copied().with_min_len(4096).filter(is_near));
                    near.sort_unstable_by_key(|&p| (mesh_of(p), p));
                }
                near
            }
            none => {
                let mut near: Vec<u32> = (0..self.cull.len() as u32).into_par_iter().with_min_len(16 * 1024).filter(is_near).collect();
                near.sort_unstable_by_key(|&p| (mesh_of(p), p));
                none.insert(near)
            }
        };
        let candidates: Vec<(usize, usize, usize, u32)> = near
            .iter()
            .filter_map(|&p| {
                let c = &self.cull[p as usize];
                let material = c.material as usize;
                let kind = shadow_kind(passes.get(material).copied().unwrap_or_default())?;
                let clip = if use_clip { c.clip_distance } else { f32::INFINITY };
                if !within_view_distance(c.sphere, clip, c.lod.as_ref(), eye) {
                    return None;
                }
                let slot = if kind == 2 { 0 } else { slots.get(material).copied().unwrap_or(0) };
                Some((mesh_of(p), kind, slot, p))
            })
            .collect();
        let changed = candidates != cache.drawn || candidates.iter().any(|c| moved.binary_search(&c.3).is_ok());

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
        cache.drawn = candidates;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Der Zwischenspeicher liefert nach jeder Änderung dasselbe wie eine neue Suche und meldet nur echte Änderungen.
    #[test]
    fn cached_casters_match_a_fresh_search() {
        let spheres = [Vec4::new(0.0, 0.0, 0.0, 1.0); 3];
        let meshes = spheres.map(|sphere| MeshRange { base_vertex: 0, first_index: 0, index_count: 3, sphere, bounds: [Vec3::NEG_ONE, Vec3::ONE], uv_density: 0.0 });
        let at = |i: u32, x: f32| SceneInstance {
            casts_shadows: true,
            ..SceneInstance::new(MeshId(i % 3), Mat4::from_translation(Vec3::new(x, 0.0, -5.0)))
        };
        let mut instances: Vec<_> = (0..60).map(|i| at(i, i as f32)).collect();
        let mut set = InstanceSet::default();
        set.set(&instances, &spheres);
        set.dirty_all = false; // wie nach dem Hochladen
        let camera = crate::CameraParams {
            view: Mat4::IDENTITY,
            proj: Mat4::perspective_infinite_reverse_rh(1.5, 1.0, 0.1),
            position: Vec3::ZERO,
        };
        let faces = [crate::lights::Face { camera, range: 12.0 }];
        let run = |set: &InstanceSet, cache: &mut LocalCasters, moved: &[u32]| {
            let (mut visible, mut out) = (Vec::new(), Vec::new());
            let changed = set.local_casters(&meshes, &[MaterialPass::Opaque], &faces, Vec3::ZERO, true, &[0], cache, moved, &mut visible, &mut out);
            (changed, visible, out)
        };
        let mut cache = LocalCasters::default();
        let first = run(&set, &mut cache, &[]);
        assert!(first.0 && !first.1.is_empty());
        assert!(!run(&set, &mut cache, &[]).0, "nichts bewegt");
        // hinein, heraus, innerhalb, außerhalb
        for (i, x, expected) in [(50, 2.0, true), (3, 90.0, true), (4, 4.5, true), (40, 41.0, false)] {
            instances[i] = at(i as u32, x);
            assert!(set.update(&[i as u32], &instances, &spheres, &Default::default()));
            let moved = std::mem::take(&mut set.dirty);
            let cached = run(&set, &mut cache, &moved);
            let fresh = run(&set, &mut LocalCasters::default(), &[]);
            assert_eq!((&cached.1, &cached.2), (&fresh.1, &fresh.2), "Instanz {i}");
            assert_eq!(cached.0, expected, "Instanz {i}");
        }
    }
}
