//! CPU-seitige Geometrie-Sammlung für einen einzigen Upload (Vertex-/Indexpuffer der Arena).
//! Wird im Hintergrund-Thread gebaut (kein GPU-Zugriff) und dann per
//! [`crate::SceneRenderer::set_geometry`] hochgeladen.

use glam::{Vec3, Vec4};

use crate::math::Vertex;
use crate::renderer::MeshId;

/// Ein zeichenbarer Indexbereich (entspricht einem Mesh-Subset) mit lokaler Bounding-Sphere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshRange {
    pub base_vertex: i32,
    pub first_index: u32,
    pub index_count: u32,
    /// Lokale Bounding-Sphere (`xyz` Zentrum, `w` Radius).
    pub sphere: Vec4,
}

/// Teilbereich eines Meshes für [`GeometryBatch::push_mesh`]: Indizes `first_index..first_index+count`,
/// Index-Werte relativ zu `base_vertex`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshPart {
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: u32,
}

#[derive(Clone, Debug, Default)]
pub struct GeometryBatch {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub meshes: Vec<MeshRange>,
}

impl GeometryBatch {
    /// Hängt ein Mesh an und legt pro Teil einen [`MeshRange`] an. Fehlende Normalen werden glatt aus den
    /// Dreiecken berechnet; ohne Tangenten bleibt `tangent.w = 0` (Shader nutzt Ableitungen).
    /// Teile mit ungültigen Indizes werden übersprungen (`None` an ihrer Stelle).
    pub fn push_mesh(
        &mut self,
        positions: &[[f32; 3]],
        normals: Option<&[[f32; 3]]>,
        uvs: Option<&[[f32; 2]]>,
        tangents: Option<&[[f32; 4]]>,
        indices: &[u32],
        parts: &[MeshPart],
    ) -> Vec<Option<MeshId>> {
        let n = positions.len();
        let base = self.vertices.len() as i32;
        let computed;
        let normals = match normals {
            Some(nm) if nm.len() == n => nm,
            _ => {
                computed = smooth_normals(positions, indices, parts);
                &computed[..]
            }
        };
        let uvs = uvs.filter(|u| u.len() == n);
        let tangents = tangents.filter(|t| t.len() == n);
        self.vertices.extend((0..n).map(|i| Vertex {
            position: positions[i],
            normal: normals[i],
            uv: uvs.map_or([0.0; 2], |u| u[i]),
            tangent: tangents.map_or([0.0; 4], |t| {
                let [x, y, z, w] = t[i];
                // w auf ±1 normieren (0 bliebe sonst „keine Tangente“)
                [x, y, z, if w < 0.0 { -1.0 } else { 1.0 }]
            }),
        }));
        let sphere = bounding_sphere(positions);
        let mut out = Vec::with_capacity(parts.len());
        for p in parts {
            let (a, b) = (p.first_index as usize, p.first_index as usize + p.index_count as usize);
            let Some(slice) = indices.get(a..b) else {
                out.push(None);
                continue;
            };
            if slice.is_empty() || slice.len() % 3 != 0 || slice.iter().any(|&i| (i + p.base_vertex) as usize >= n) {
                out.push(None);
                continue;
            }
            let first_index = self.indices.len() as u32;
            self.indices.extend_from_slice(slice);
            self.meshes.push(MeshRange {
                base_vertex: base + p.base_vertex as i32,
                first_index,
                index_count: slice.len() as u32,
                sphere,
            });
            out.push(Some(MeshId(self.meshes.len() as u32 - 1)));
        }
        out
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

/// Bounding-Sphere: Zentrum = AABB-Mitte, Radius = größter Abstand eines Vertex dazu.
pub fn bounding_sphere(positions: &[[f32; 3]]) -> Vec4 {
    if positions.is_empty() {
        return Vec4::ZERO;
    }
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for p in positions {
        let v = Vec3::from(*p);
        lo = lo.min(v);
        hi = hi.max(v);
    }
    let c = (lo + hi) * 0.5;
    let r = positions.iter().map(|p| Vec3::from(*p).distance_squared(c)).fold(0.0f32, f32::max).sqrt();
    c.extend(r)
}

fn smooth_normals(positions: &[[f32; 3]], indices: &[u32], parts: &[MeshPart]) -> Vec<[f32; 3]> {
    let mut acc = vec![Vec3::ZERO; positions.len()];
    for p in parts {
        let Some(slice) = indices.get(p.first_index as usize..(p.first_index + p.index_count) as usize) else { continue };
        for t in slice.chunks_exact(3) {
            let ids = [t[0], t[1], t[2]].map(|i| (i + p.base_vertex) as usize);
            if ids.iter().any(|&i| i >= positions.len()) {
                continue;
            }
            let [a, b, c] = ids.map(|i| Vec3::from(positions[i]));
            let n = (b - a).cross(c - a);
            for i in ids {
                acc[i] += n;
            }
        }
    }
    acc.into_iter().map(|n| n.normalize_or(Vec3::Y).to_array()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_mesh_creates_ranges_per_part() {
        let mut b = GeometryBatch::default();
        let pos = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, -1.0]];
        let idx = [0, 1, 2, 2, 1, 3];
        let parts = [
            MeshPart { first_index: 0, index_count: 3, base_vertex: 0 },
            MeshPart { first_index: 3, index_count: 3, base_vertex: 0 },
            MeshPart { first_index: 3, index_count: 3, base_vertex: 2 }, // Index 3 + 2 = 5 ungültig
        ];
        let ids = b.push_mesh(&pos, None, None, None, &idx, &parts);
        assert_eq!(ids, vec![Some(MeshId(0)), Some(MeshId(1)), None]);
        assert_eq!(b.meshes[1].first_index, 3);
        assert_eq!(b.vertices.len(), 4);
        // berechnete Normalen zeigen nach oben (CCW von oben)
        for v in &b.vertices {
            assert!(Vec3::from(v.normal).abs_diff_eq(Vec3::Y, 1e-5), "{:?}", v.normal);
        }
        let s = b.meshes[0].sphere;
        assert!((s.w - (0.5f32 * 0.5 * 2.0).sqrt()).abs() < 1e-5);
        // zweites Mesh: base_vertex verschoben
        let ids = b.push_mesh(&pos, None, None, Some(&[[1.0, 0.0, 0.0, -0.5]; 4]), &idx, &parts[..1]);
        assert_eq!(b.vertices[4].tangent, [1.0, 0.0, 0.0, -1.0]);
        assert_eq!(b.vertices[0].tangent[3], 0.0, "ohne Tangenten");
        assert_eq!(ids, vec![Some(MeshId(2))]);
        assert_eq!(b.meshes[2].base_vertex, 4);
    }
}
