//! CPU-seitige Mesh-Daten und einfache Testprimitive.

/// Geliehene Mesh-Daten zum Hochladen (entspricht dem, was der i3d.shapes-Parser liefert).
#[derive(Clone, Copy, Debug)]
pub struct MeshData<'a> {
    pub positions: &'a [[f32; 3]],
    pub normals: &'a [[f32; 3]],
    pub uvs: Option<&'a [[f32; 2]]>,
    pub indices: &'a [u32],
}

/// Fehler beim Validieren von Mesh-Daten.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeshError {
    Empty,
    NormalCountMismatch { positions: usize, normals: usize },
    UvCountMismatch { positions: usize, uvs: usize },
    IndexCountNotMultipleOf3(usize),
    IndexOutOfRange { index: u32, vertex_count: usize },
}

impl std::fmt::Display for MeshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "{}", t!("Mesh without vertices or indices")),
            Self::NormalCountMismatch { positions, normals } => {
                write!(f, "{}", t!("{normals} normals for {positions} positions"))
            }
            Self::UvCountMismatch { positions, uvs } => write!(f, "{}", t!("{uvs} UVs for {positions} positions")),
            Self::IndexCountNotMultipleOf3(n) => write!(f, "{}", t!("Index count {n} is not a multiple of 3")),
            Self::IndexOutOfRange { index, vertex_count } => {
                write!(f, "{}", t!("Index {index} outside of {vertex_count} vertices"))
            }
        }
    }
}

impl std::error::Error for MeshError {}

impl MeshData<'_> {
    pub fn validate(&self) -> Result<(), MeshError> {
        let n = self.positions.len();
        if n == 0 || self.indices.is_empty() {
            return Err(MeshError::Empty);
        }
        if self.normals.len() != n {
            return Err(MeshError::NormalCountMismatch { positions: n, normals: self.normals.len() });
        }
        if let Some(uvs) = self.uvs {
            if uvs.len() != n {
                return Err(MeshError::UvCountMismatch { positions: n, uvs: uvs.len() });
            }
        }
        if !self.indices.len().is_multiple_of(3) {
            return Err(MeshError::IndexCountNotMultipleOf3(self.indices.len()));
        }
        if let Some(&index) = self.indices.iter().find(|&&i| i as usize >= n) {
            return Err(MeshError::IndexOutOfRange { index, vertex_count: n });
        }
        Ok(())
    }
}

/// Besitzende Mesh-Daten (für Primitive und Tests).
#[derive(Clone, Debug, Default)]
pub struct OwnedMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

impl OwnedMesh {
    pub fn as_data(&self) -> MeshData<'_> {
        MeshData {
            positions: &self.positions,
            normals: &self.normals,
            uvs: (!self.uvs.is_empty()).then_some(self.uvs.as_slice()),
            indices: &self.indices,
        }
    }

    /// Einheitswürfel (Kantenlänge 1, zentriert), 24 Vertices mit harten Normalen.
    pub fn cube() -> Self {
        let mut m = Self::default();
        // (Normale, Tangente u, Tangente v) je Seite, CCW von außen gesehen.
        let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
            ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
            ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
            ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ];
        for (n, u, v) in faces {
            let base = m.positions.len() as u32;
            for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let p = [0, 1, 2].map(|k| 0.5 * (n[k] + su * u[k] + sv * v[k]));
                m.positions.push(p);
                m.normals.push(n);
                m.uvs.push([(su + 1.0) * 0.5, (1.0 - sv) * 0.5]);
            }
            m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        m
    }

    /// UV-Kugel mit Radius 0.5.
    pub fn uv_sphere(segments: u32, rings: u32) -> Self {
        let segments = segments.max(3);
        let rings = rings.max(2);
        let mut m = Self::default();
        for r in 0..=rings {
            let v = r as f32 / rings as f32;
            let theta = v * std::f32::consts::PI;
            for s in 0..=segments {
                let u = s as f32 / segments as f32;
                let phi = u * std::f32::consts::TAU;
                let n = [theta.sin() * phi.cos(), theta.cos(), -theta.sin() * phi.sin()];
                m.positions.push(n.map(|c| c * 0.5));
                m.normals.push(n);
                m.uvs.push([u, v]);
            }
        }
        let stride = segments + 1;
        for r in 0..rings {
            for s in 0..segments {
                let a = r * stride + s;
                let b = a + stride;
                m.indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_winding_outward(m: &OwnedMesh) {
        // Für konvexe, zentrierte Körper muss die Dreiecksnormale nach außen zeigen (CCW = Vorderseite).
        for t in m.indices.chunks(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| glam::Vec3::from(m.positions[i as usize]));
            let n = (b - a).cross(c - a);
            if n.length() < 1e-6 {
                continue; // degenerierte Pol-Dreiecke der Kugel
            }
            let centroid = (a + b + c) / 3.0;
            assert!(n.dot(centroid) > 0.0, "Dreieck {t:?} zeigt nach innen");
        }
    }

    #[test]
    fn cube_is_valid() {
        let c = OwnedMesh::cube();
        assert_eq!(c.positions.len(), 24);
        assert_eq!(c.indices.len(), 36);
        c.as_data().validate().unwrap();
        check_winding_outward(&c);
    }

    #[test]
    fn sphere_is_valid() {
        let s = OwnedMesh::uv_sphere(16, 8);
        s.as_data().validate().unwrap();
        for n in &s.normals {
            assert!((glam::Vec3::from(*n).length() - 1.0).abs() < 1e-5);
        }
        check_winding_outward(&s);
    }

    #[test]
    fn validate_rejects_bad_data() {
        let p = [[0.0; 3]; 3];
        let n = [[0.0, 1.0, 0.0]; 3];
        let ok = MeshData { positions: &p, normals: &n, uvs: None, indices: &[0, 1, 2] };
        assert!(ok.validate().is_ok());
        let bad = MeshData { indices: &[0, 1, 3], ..ok };
        assert_eq!(bad.validate(), Err(MeshError::IndexOutOfRange { index: 3, vertex_count: 3 }));
        let bad = MeshData { indices: &[0, 1], ..ok };
        assert_eq!(bad.validate(), Err(MeshError::IndexCountNotMultipleOf3(2)));
        let bad = MeshData { normals: &n[..2], ..ok };
        assert!(matches!(bad.validate(), Err(MeshError::NormalCountMismatch { .. })));
    }
}
