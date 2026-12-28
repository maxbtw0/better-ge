//! Menü „Erstellen“ (GE „Create“): neue Objekte am Weltursprung, oberste Ebene der Szene. Jede Aktion ist **ein**
//! Undo-Schritt und wählt das neue Objekt aus.
//!
//! Geometrische Körper und Splines brauchen eine Entity in der `.i3d.shapes` (neue shapeId = größte + 1). Die
//! Entity gehört zum selben Undo-Schritt wie der Node. Maps ohne Shapes-Datei bekommen beim Speichern
//! `<i3d-Name>.shapes`.

use glam::{Vec2, Vec3};
use shapes::{Entity, Indices, Mesh, MeshKind, MeshTrailer, Spline, SplineKind, Subset};

use crate::command::Command;
use crate::document::MapDocument;
use crate::{NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Standardmaterial der Körper (Name wie bei Maya-Exporten, mittelgrau).
pub const DEFAULT_MATERIAL_NAME: &str = "lambert1";
/// `diffuseColor` des Standardmaterials.
pub const DEFAULT_DIFFUSE_COLOR: &str = "0.5 0.5 0.5 1";
const DEFAULT_MATERIAL_COLOR: [f32; 4] = [0.5, 0.5, 0.5, 1.0];
/// Version einer neu angelegten Shapes-Datei (FS25 / GE 10).
pub const DEFAULT_SHAPES_VERSION: u8 = 10;
/// Seed einer neu angelegten Shapes-Datei (GE liest Seed 1, Test T1b).
pub const DEFAULT_SHAPES_SEED: u8 = 1;

/// Geometrischer Körper (Kantenlänge/Durchmesser/Höhe 1 m, Mittelpunkt im Ursprung; Ebene in XZ nach +Y).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Primitive {
    Cube,
    Plane,
    Sphere,
    Cylinder,
    Cone,
    Pyramid,
}

impl Primitive {
    pub const ALL: [Primitive; 6] = [Self::Cube, Self::Plane, Self::Sphere, Self::Cylinder, Self::Cone, Self::Pyramid];

    /// Menütext.
    pub fn label(self) -> &'static str {
        match self {
            Self::Cube => t!("Cube"),
            Self::Plane => t!("Plane##primitive"),
            Self::Sphere => t!("Sphere"),
            Self::Cylinder => t!("Cylinder"),
            Self::Cone => t!("Cone"),
            Self::Pyramid => t!("Pyramid"),
        }
    }

    /// Node-Name (die Mesh-Entity heißt `<Name>Shape` wie bei GE-Exporten).
    pub fn node_name(self) -> &'static str {
        match self {
            Self::Cube => "cube",
            Self::Plane => "plane",
            Self::Sphere => "sphere",
            Self::Cylinder => "cylinder",
            Self::Cone => "cone",
            Self::Pyramid => "pyramid",
        }
    }

    /// Dreiecksnetz des Körpers (Normalen nach außen, Dreiecke CCW von außen gesehen).
    pub fn geometry(self) -> PrimitiveMesh {
        let mut b = Builder::default();
        match self {
            Self::Cube => cube(&mut b),
            Self::Plane => plane(&mut b),
            Self::Sphere => sphere(&mut b, 16, 32),
            Self::Cylinder => cylinder(&mut b, 32),
            Self::Cone => cone(&mut b, 32),
            Self::Pyramid => pyramid(&mut b),
        }
        b.finish()
    }
}

/// Was das Menü „Erstellen“ anlegen kann.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InsertKind {
    TransformGroup,
    /// Punktlicht.
    Light,
    SpotLight,
    DirectionalLight,
    Camera,
    AudioSource,
    Spline,
    SplineSurface,
    Note,
    Primitive(Primitive),
}

impl InsertKind {
    /// Menütext (GE-Bezeichnungen).
    pub fn label(self) -> &'static str {
        match self {
            Self::TransformGroup => t!("Transform Group"),
            Self::Light => t!("Point light"),
            Self::SpotLight => t!("Spot light"),
            Self::DirectionalLight => t!("Directional light"),
            Self::Camera => t!("Camera"),
            Self::AudioSource => t!("Audio source##insert"),
            Self::Spline => "Spline",
            Self::SplineSurface => t!("Spline surface##insert"),
            Self::Note => "Note",
            Self::Primitive(p) => p.label(),
        }
    }
}

/// Attribute eines neuen Lichts wie GE 10.0.14 „Erstellen → Licht“ (samples/lichter.i3d, Reihenfolge wie dort).
pub fn light_attrs(kind: &'static str) -> Vec<(&'static str, &'static str)> {
    let spot = kind == "spot";
    let mut a = vec![
        ("rotation", "-40 0 -30"),
        ("type", kind),
        ("color", "1 1 1"),
        ("emitDiffuse", "true"),
        ("emitSpecular", "true"),
        ("castShadowMap", "true"),
        ("depthMapBias", "0.0012"),
        ("depthMapSlopeScaleBias", "2"),
        ("depthMapSlopeClamp", "0.0005"),
        ("depthMapResolution", "1024"),
        ("shadowFarDistance", "1000"),
        ("shadowExtrusionDistance", "200"),
        ("softShadowsLightSize", if spot { "0.01" } else { "0.5" }),
        ("softShadowsLightDistance", "15"),
        ("softShadowsDepthBiasFactor", if spot { "5" } else { "1" }),
        ("softShadowsMaxPenumbraSize", "0.5"),
    ];
    if kind == "directional" {
        a.extend([("numShadowMapSplits", "5"), ("shadowMapSplitDistancesParameter", "0.9")]);
    }
    a.push(("range", "500"));
    if spot {
        a.extend([("coneAngle", "60"), ("dropOff", "5")]);
    }
    a
}

/// Attribute eines neuen `<PPHeightManipulator>` (GE 10.0.14, T27).
const HEIGHT_MANIPULATOR_ATTRS: &[(&str, &str)] = &[
    ("type", "0"),
    ("mode", "2"),
    ("noiseSeed", "1"),
    ("noiseFrequency", "0.25"),
    ("noisePersistence", "0.6"),
    ("noiseOctave", "8"),
    ("falloff", "0"),
    ("falloffEdge", "0"),
];

/// Erzeugtes Dreiecksnetz eines Körpers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrimitiveMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Tangente = dP/du, `w` so, dass `w · (N × T)` = dP/dv.
    pub tangents: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

impl PrimitiveMesh {
    /// Mesh-Entity (Typ 1, ein Subset, Normalen + Tangenten + UV1, ohne Physik-Attachments).
    pub fn to_mesh(&self, name: &str, id: u32, version: u8) -> Mesh {
        let center = self.positions.iter().fold(Vec3::ZERO, |a, &p| a + Vec3::from(p)) / self.positions.len().max(1) as f32;
        let radius = self.positions.iter().map(|&p| Vec3::from(p).distance(center)).fold(0.0f32, f32::max);
        let mut mesh = Mesh {
            kind: MeshKind::Shape,
            name: name.into(),
            id,
            bounding_sphere: Some([center.x, center.y, center.z, radius]),
            options: 0,
            vtx_compression: (version >= 9).then_some(0.0),
            subsets: vec![Subset {
                first_vertex: 0,
                num_vertices: self.positions.len() as u32,
                first_index: 0,
                num_indices: self.indices.len() as u32,
                uv_densities: vec![self.uv_density()],
            }],
            material_slots: (version >= 9).then(|| vec![String::new()]),
            indices: Indices::for_vertex_count(self.indices.clone(), self.positions.len()).expect("Indizes im Bereich"),
            positions: self.positions.clone(),
            normals: Some(self.normals.clone()),
            tangents: Some(self.tangents.clone()),
            uvs: [Some(self.uvs.clone()), None, None, None],
            colors: None,
            skin: None,
            generic: None,
            trailer: MeshTrailer::Attachments(Vec::new()),
            tail: Vec::new(),
        };
        mesh.sync_options();
        mesh
    }

    /// UV-Dichte des Subsets, siehe [`shapes::uv_density`].
    pub fn uv_density(&self) -> f32 {
        shapes::uv_density(&self.positions, &self.uvs, &self.indices)
    }
}

// ---------------------------------------------------------------------------------------------
// MapDocument
// ---------------------------------------------------------------------------------------------

/// PNG mit 16-Bit-Graustufen? Nur solche Höhen-Maps lädt der GE („Format must be 16bpc GRAY“), sonst verwirft er den
/// ganzen Höhenmanipulator (T27).
pub fn is_height_map(file: &std::path::Path) -> bool {
    use std::io::Read;
    let mut head = [0; 26];
    let read = std::fs::File::open(file).and_then(|mut f| f.read_exact(&mut head));
    read.is_ok() && head.starts_with(b"\x89PNG") && head[24] == 16 && head[25] == 0
}

impl MapDocument {
    /// Legt ein Objekt am Ursprung (oberste Szenenebene) an und wählt es aus. Ein Undo-Schritt.
    pub fn insert_object(&mut self, kind: InsertKind) -> Result<NodeId> {
        let label = t!("Insert {}", kind.label());
        let node = self.with_transaction(&label, |m| match kind {
            InsertKind::TransformGroup => m.create_top("TransformGroup", "transform", vec![]),
            InsertKind::Light => m.create_top("Light", "light", light_attrs("point")),
            InsertKind::SpotLight => m.create_top("Light", "light", light_attrs("spot")),
            InsertKind::DirectionalLight => m.create_top("Light", "light", light_attrs("directional")),
            InsertKind::Camera => m.create_top(
                "Camera",
                "camera",
                vec![("fov", "60"), ("nearClip", "0.01"), ("farClip", "1000"), ("orthographicHeight", "1")],
            ),
            InsertKind::AudioSource => m.create_top(
                "AudioSource",
                "audioSource",
                vec![("range", "20"), ("innerRange", "10"), ("volume", "1"), ("loops", "0")],
            ),
            InsertKind::Note => m.create_top("Note", "note", vec![("text", "Note"), ("color", "4278190080")]),
            InsertKind::Spline => {
                let version = m.shapes().map_or(DEFAULT_SHAPES_VERSION, |s| s.version);
                let id = m.add_shape_entity(|id| {
                    Entity::Spline(Spline {
                        kind: SplineKind::Cubic,
                        name: "splineGeometry".into(),
                        id,
                        flags1: 0,
                        // wie GE 10.0.14: S, Mitte, E – 2 m gerade von +X nach −X
                        points: vec![[1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [-1.0, 0.0, 0.0]],
                        flags2: (version >= 10).then_some(0),
                        tail: Vec::new(),
                    })
                });
                let id = id.to_string();
                m.create_top(
                    "Shape",
                    "spline",
                    vec![("shapeId", &id), ("castsShadows", "false"), ("receiveShadows", "false"), ("distanceBlending", "false")],
                )
            }
            InsertKind::SplineSurface => {
                let id = m.next_shape_id();
                m.create_surface(id, &crate::spline_surface::SplineSurface::new_default())?;
                let mat = m.plain_material("UnnamedMaterial", [1.0; 4])?.to_string();
                m.create_top(
                    "Shape",
                    "splineSurface",
                    vec![
                        ("shapeId", &id.to_string()),
                        ("castsShadows", "false"),
                        ("receiveShadows", "false"),
                        ("distanceBlending", "false"),
                        ("materialIds", &mat),
                    ],
                )
            }
            InsertKind::Primitive(p) => {
                let version = m.shapes().map_or(DEFAULT_SHAPES_VERSION, |s| s.version);
                let geo = p.geometry();
                let name = p.node_name();
                let id = m.add_shape_entity(|id| Entity::Mesh(geo.to_mesh(&format!("{name}Shape"), id, version))).to_string();
                let mat = m.default_material()?.to_string();
                m.create_top(
                    "Shape",
                    name,
                    vec![("shapeId", &id), ("castsShadows", "true"), ("receiveShadows", "true"), ("materialIds", &mat)],
                )
            }
        })?;
        self.selection.set([node]);
        Ok(node)
    }

    /// PP-Höhenmanipulator am Ursprung mit der Höhenkarte `file` (PNG oder DDS), Standardwerte wie GE 10.0.14 (T27).
    pub fn insert_height_manipulator(&mut self, file: &std::path::Path) -> Result<NodeId> {
        let node = self.with_transaction(t!("Insert PP height manipulator"), |m| {
            let node = m.create_top("PPHeightManipulator", "ppHeightManipulator", HEIGHT_MANIPULATOR_ATTRS.to_vec())?;
            m.set_height_map(node, file)?;
            Ok::<_, SceneError>(node)
        })?;
        self.selection.set([node]);
        Ok(node)
    }

    /// Andere Höhen-Map für einen Höhenmanipulator; Dateien im Mod werden relativ eingetragen.
    pub fn set_height_map(&mut self, node: NodeId, file: &std::path::Path) -> Result<()> {
        if !is_height_map(file) {
            let msg = t!("{} is not a PNG with 16-bit grayscale. The GIANTS Editor does not load other images and then deletes the height manipulator.", file.display());
            return Err(SceneError::Invalid(msg));
        }
        let filename = self.portable_filename(&self.base_dir(), file, self);
        self.execute(Command::SetFileRef { node, attr: "fileId".into(), filename: Some(filename) }).map(|_| ())
    }

    fn create_top(&mut self, tag: &str, name: &str, attrs: Vec<(&str, &str)>) -> Result<NodeId> {
        let mut all = vec![("name".to_string(), name.to_string())];
        all.extend(attrs.into_iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let out = self.execute(Command::CreateNode { parent: None, index: None, tag: tag.into(), attrs: all })?;
        out.created.ok_or_else(|| SceneError::Invalid(t!("{tag} was not created")))
    }

    /// materialId des Standardmaterials (`lambert1`, mittelgrau, ohne Texturen/Shader), falls vorhanden.
    pub fn find_default_material(&self) -> Option<u32> {
        self.find_plain_material(DEFAULT_MATERIAL_NAME, DEFAULT_MATERIAL_COLOR)
    }

    fn find_plain_material(&self, name: &str, color: [f32; 4]) -> Option<u32> {
        let plain = |m: &&crate::Material| {
            m.name == name
                && m.diffuse_color == Some(color)
                && m.diffuse_file.is_none()
                && m.normal_file.is_none()
                && m.custom_shader_file.is_none()
        };
        self.materials().iter().find(plain).map(|m| m.material_id)
    }

    /// [`Self::find_default_material`]; legt es bei Bedarf an.
    fn default_material(&mut self) -> Result<u32> {
        self.plain_material(DEFAULT_MATERIAL_NAME, DEFAULT_MATERIAL_COLOR)
    }

    /// Einfarbiges Material ohne Texturen und Shader; ein gleiches wird wiederverwendet.
    fn plain_material(&mut self, name: &str, color: [f32; 4]) -> Result<u32> {
        if let Some(id) = self.find_plain_material(name, color) {
            return Ok(id);
        }
        let doc = self.document();
        let section = doc.find(doc.root(), "Materials").ok_or_else(|| SceneError::Invalid(t!("i3d without <Materials>").into()))?;
        let id = self.next_material_id();
        self.execute(Command::CreateNode {
            parent: Some(section),
            index: None,
            tag: "Material".into(),
            attrs: vec![
                ("name".into(), name.into()),
                ("materialId".into(), id.to_string()),
                ("diffuseColor".into(), color.map(crate::math::fmt_g).join(" ")),
            ],
        })?;
        Ok(id)
    }
}

// ---------------------------------------------------------------------------------------------
// Geometrie
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
pub(crate) struct Builder {
    pub(crate) pos: Vec<Vec3>,
    nrm: Vec<Vec3>,
    uv: Vec<Vec2>,
    pub(crate) idx: Vec<u32>,
}

impl Builder {
    pub(crate) fn vertex(&mut self, p: Vec3, n: Vec3, uv: Vec2) -> u32 {
        self.pos.push(p);
        self.nrm.push(n.normalize_or_zero());
        self.uv.push(uv);
        (self.pos.len() - 1) as u32
    }

    /// Dreieck; die Windung wird so gelegt, dass die Geometrienormale zu den Vertex-Normalen zeigt (CCW außen).
    /// Entartete Dreiecke (Pole) entfallen.
    pub(crate) fn tri(&mut self, a: u32, b: u32, c: u32) {
        let p = [a, b, c].map(|i| self.pos[i as usize]);
        let g = (p[1] - p[0]).cross(p[2] - p[0]);
        if g.length_squared() < 1e-12 {
            return;
        }
        let n = self.nrm[a as usize] + self.nrm[b as usize] + self.nrm[c as usize];
        if g.dot(n) >= 0.0 {
            self.idx.extend([a, b, c]);
        } else {
            self.idx.extend([a, c, b]);
        }
    }

    /// Hängt `o` an.
    pub(crate) fn append(&mut self, o: Builder) {
        let n = self.pos.len() as u32;
        self.pos.extend(o.pos);
        self.nrm.extend(o.nrm);
        self.uv.extend(o.uv);
        self.idx.extend(o.idx.into_iter().map(|i| i + n));
    }

    /// Viereck aus vier Ecken (Umlaufreihenfolge), gemeinsame Normale.
    fn quad(&mut self, p: [Vec3; 4], n: Vec3, uv: [Vec2; 4]) {
        let i: Vec<u32> = (0..4).map(|k| self.vertex(p[k], n, uv[k])).collect();
        self.tri(i[0], i[1], i[2]);
        self.tri(i[0], i[2], i[3]);
    }

    /// Gitter (rows+1)×(cols+1) aus `f(u, v) -> (Position, Normale)`, u, v ∈ [0, 1].
    fn grid(&mut self, rows: u32, cols: u32, f: impl Fn(f32, f32) -> (Vec3, Vec3)) {
        let start = self.pos.len() as u32;
        for r in 0..=rows {
            for c in 0..=cols {
                let (u, v) = (c as f32 / cols as f32, r as f32 / rows as f32);
                let (p, n) = f(u, v);
                self.vertex(p, n, Vec2::new(u, v));
            }
        }
        let at = |r: u32, c: u32| start + r * (cols + 1) + c;
        for r in 0..rows {
            for c in 0..cols {
                self.tri(at(r, c), at(r, c + 1), at(r + 1, c + 1));
                self.tri(at(r, c), at(r + 1, c + 1), at(r + 1, c));
            }
        }
    }

    /// Kreisscheibe (Radius 0,5, Höhe `y`, Normale ±Y) als Fächer.
    fn disc(&mut self, y: f32, up: bool, segments: u32) {
        let n = if up { Vec3::Y } else { Vec3::NEG_Y };
        let center = self.vertex(Vec3::new(0.0, y, 0.0), n, Vec2::splat(0.5));
        let ring: Vec<u32> = (0..=segments)
            .map(|i| {
                let a = i as f32 / segments as f32 * std::f32::consts::TAU;
                let (s, c) = a.sin_cos();
                self.vertex(Vec3::new(0.5 * c, y, 0.5 * s), n, Vec2::new(0.5 + 0.5 * c, 0.5 + 0.5 * s))
            })
            .collect();
        for w in ring.windows(2) {
            self.tri(center, w[0], w[1]);
        }
    }

    fn finish(self) -> PrimitiveMesh {
        self.geometry()
    }

    pub(crate) fn geometry(&self) -> PrimitiveMesh {
        let n = self.pos.len();
        let mut tan = vec![Vec3::ZERO; n];
        let mut bit = vec![Vec3::ZERO; n];
        for t in self.idx.chunks_exact(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| i as usize);
            let (e1, e2) = (self.pos[b] - self.pos[a], self.pos[c] - self.pos[a]);
            let (d1, d2) = (self.uv[b] - self.uv[a], self.uv[c] - self.uv[a]);
            let det = d1.perp_dot(d2);
            if det.abs() < 1e-12 {
                continue;
            }
            let dpdu = (e1 * d2.y - e2 * d1.y) / det;
            let dpdv = (e2 * d1.x - e1 * d2.x) / det;
            for i in [a, b, c] {
                tan[i] += dpdu;
                bit[i] += dpdv;
            }
        }
        let tangents = (0..n)
            .map(|i| {
                let nm = self.nrm[i];
                let mut t = tan[i] - nm * nm.dot(tan[i]);
                if t.length_squared() < 1e-12 {
                    t = nm.any_orthonormal_vector();
                }
                let t = t.normalize();
                let w = if nm.cross(t).dot(bit[i]) < 0.0 { -1.0 } else { 1.0 };
                [t.x, t.y, t.z, w]
            })
            .collect();
        PrimitiveMesh {
            positions: self.pos.iter().map(|p| p.to_array()).collect(),
            normals: self.nrm.iter().map(|p| p.to_array()).collect(),
            uvs: self.uv.iter().map(|p| p.to_array()).collect(),
            tangents,
            indices: self.idx.clone(),
        }
    }
}

fn uv4() -> [Vec2; 4] {
    [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)]
}

fn cube(b: &mut Builder) {
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        for sign in [1.0f32, -1.0] {
            let n = axis * sign;
            // zwei Achsen in der Fläche
            let u = if axis == Vec3::Y { Vec3::X * sign } else { Vec3::Y.cross(n) };
            let v = n.cross(u);
            let c = n * 0.5;
            let p = [c - u * 0.5 - v * 0.5, c + u * 0.5 - v * 0.5, c + u * 0.5 + v * 0.5, c - u * 0.5 + v * 0.5];
            b.quad(p, n, uv4());
        }
    }
}

fn plane(b: &mut Builder) {
    let p = [Vec3::new(-0.5, 0.0, 0.5), Vec3::new(0.5, 0.0, 0.5), Vec3::new(0.5, 0.0, -0.5), Vec3::new(-0.5, 0.0, -0.5)];
    b.quad(p, Vec3::Y, uv4());
}

fn sphere(b: &mut Builder, rings: u32, segments: u32) {
    b.grid(rings, segments, |u, v| {
        let (theta, phi) = (u * std::f32::consts::TAU, v * std::f32::consts::PI);
        let n = Vec3::new(phi.sin() * theta.cos(), phi.cos(), phi.sin() * theta.sin());
        (n * 0.5, n)
    });
}

fn cylinder(b: &mut Builder, segments: u32) {
    b.grid(1, segments, |u, v| {
        let (s, c) = (u * std::f32::consts::TAU).sin_cos();
        (Vec3::new(0.5 * c, 0.5 - v, 0.5 * s), Vec3::new(c, 0.0, s))
    });
    b.disc(0.5, true, segments);
    b.disc(-0.5, false, segments);
}

fn cone(b: &mut Builder, segments: u32) {
    // Mantel: Radius 0,5, Höhe 1 → Normale (cos, 0,5, sin) normiert; Spitze oben
    b.grid(1, segments, |u, v| {
        let (s, c) = (u * std::f32::consts::TAU).sin_cos();
        let r = 0.5 * v;
        (Vec3::new(r * c, 0.5 - v, r * s), Vec3::new(c, 0.5, s))
    });
    b.disc(-0.5, false, segments);
}

fn pyramid(b: &mut Builder) {
    let apex = Vec3::new(0.0, 0.5, 0.0);
    let base = [Vec3::new(-0.5, -0.5, -0.5), Vec3::new(0.5, -0.5, -0.5), Vec3::new(0.5, -0.5, 0.5), Vec3::new(-0.5, -0.5, 0.5)];
    for k in 0..4 {
        let (p0, p1) = (base[k], base[(k + 1) % 4]);
        let mut n = (p1 - p0).cross(apex - p0).normalize();
        if n.dot(p0 + p1 + apex) < 0.0 {
            n = -n;
        }
        let i = [b.vertex(p0, n, Vec2::new(0.0, 1.0)), b.vertex(p1, n, Vec2::new(1.0, 1.0)), b.vertex(apex, n, Vec2::new(0.5, 0.0))];
        b.tri(i[0], i[1], i[2]);
    }
    b.quad([base[0], base[1], base[2], base[3]], Vec3::NEG_Y, uv4());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PathConfig;

    const XML: &str = "<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>\n<i3D name=\"t\" version=\"1.6\">\n  <Files>\n  </Files>\n  <Materials>\n    <Material name=\"red\" materialId=\"4\" diffuseColor=\"1 0 0 1\"/>\n  </Materials>\n  <Shapes>\n  </Shapes>\n  <Scene>\n    <TransformGroup name=\"group\" translation=\"5 0 0\" nodeId=\"7\"/>\n  </Scene>\n</i3D>\n";

    fn map() -> MapDocument {
        let doc = i3dxml::Document::from_bytes(XML.as_bytes()).unwrap();
        MapDocument::from_document(doc, None, PathConfig::default())
    }

    #[test]
    fn simple_objects_are_inserted_at_the_origin_as_one_undo_step() {
        for (kind, tag) in [
            (InsertKind::TransformGroup, "TransformGroup"),
            (InsertKind::Light, "Light"),
            (InsertKind::SpotLight, "Light"),
            (InsertKind::DirectionalLight, "Light"),
            (InsertKind::Camera, "Camera"),
            (InsertKind::AudioSource, "AudioSource"),
            (InsertKind::Note, "Note"),
        ] {
            let mut m = map();
            let group = m.find_by_name("group").unwrap();
            m.selection.set([group]);
            let n = m.insert_object(kind).unwrap();
            assert_eq!(m.tag(n), tag);
            assert_eq!(m.parent(n), None, "oberste Ebene");
            assert_eq!(m.world_matrix(n).unwrap().w_axis.truncate(), Vec3::ZERO, "{tag} am Ursprung");
            assert_eq!(m.node_id_attr(n), Some(8), "neue nodeId");
            assert_eq!(m.selection.nodes(), [n]);
            assert!(m.undo());
            assert!(!m.is_node(n));
            assert!(!m.undo(), "genau ein Undo-Schritt");
        }
    }

    /// Eingefügte Lichter entsprechen GE (samples/lichter.i3d, ohne nodeId).
    #[test]
    fn lights_are_inserted_with_ge_defaults() {
        let sample = [
            (InsertKind::Light, r#"<Light name="light" rotation="-40 0 -30" nodeId="8" type="point" color="1 1 1" emitDiffuse="true" emitSpecular="true" castShadowMap="true" depthMapBias="0.0012" depthMapSlopeScaleBias="2" depthMapSlopeClamp="0.0005" depthMapResolution="1024" shadowFarDistance="1000" shadowExtrusionDistance="200" softShadowsLightSize="0.5" softShadowsLightDistance="15" softShadowsDepthBiasFactor="1" softShadowsMaxPenumbraSize="0.5" range="500"/>"#),
            (InsertKind::SpotLight, r#"<Light name="light" rotation="-40 0 -30" nodeId="8" type="spot" color="1 1 1" emitDiffuse="true" emitSpecular="true" castShadowMap="true" depthMapBias="0.0012" depthMapSlopeScaleBias="2" depthMapSlopeClamp="0.0005" depthMapResolution="1024" shadowFarDistance="1000" shadowExtrusionDistance="200" softShadowsLightSize="0.01" softShadowsLightDistance="15" softShadowsDepthBiasFactor="5" softShadowsMaxPenumbraSize="0.5" range="500" coneAngle="60" dropOff="5"/>"#),
            (InsertKind::DirectionalLight, r#"<Light name="light" rotation="-40 0 -30" nodeId="8" type="directional" color="1 1 1" emitDiffuse="true" emitSpecular="true" castShadowMap="true" depthMapBias="0.0012" depthMapSlopeScaleBias="2" depthMapSlopeClamp="0.0005" depthMapResolution="1024" shadowFarDistance="1000" shadowExtrusionDistance="200" softShadowsLightSize="0.5" softShadowsLightDistance="15" softShadowsDepthBiasFactor="1" softShadowsMaxPenumbraSize="0.5" numShadowMapSplits="5" shadowMapSplitDistancesParameter="0.9" range="500"/>"#),
        ];
        for (kind, expected) in sample {
            let mut m = map();
            m.insert_object(kind).unwrap();
            let text = m.document().write();
            assert!(text.contains(expected), "{kind:?}:\n{text}");
        }
    }

    /// Text aus `T27_ge_create.i3d` (GE 10.0.14), Dateiname relativ.
    #[test]
    fn height_manipulator_like_the_ge() {
        let mut m = map();
        let dir = std::env::temp_dir().join(format!("betterge_insert_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("height8.png");
        let header = |depth, color| [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x08\0\0\0\x08"[..], &[depth, color, 0, 0, 0]].concat();
        for wrong in [header(8, 0), header(16, 2), Vec::new()] {
            std::fs::write(&file, wrong).unwrap();
            assert!(m.insert_height_manipulator(&file).is_err());
            assert!(!m.can_undo() && m.selection.is_empty(), "nichts angelegt");
        }
        let mut m = map();
        std::fs::write(&file, header(16, 0)).unwrap();
        let n = m.insert_height_manipulator(&file).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(m.kind(n), crate::NodeKind::HeightManipulator);
        let id = m.attr(n, "fileId").unwrap();
        assert!(m.file(id.parse().unwrap()).unwrap().filename.ends_with("height8.png"));
        let expected = format!(r#"<PPHeightManipulator name="ppHeightManipulator" nodeId="8" fileId="{id}" type="0" mode="2" noiseSeed="1" noiseFrequency="0.25" noisePersistence="0.6" noiseOctave="8" falloff="0" falloffEdge="0"/>"#);
        let text = m.document().write();
        assert!(text.contains(&expected), "{text}");
        assert_eq!(m.selection.nodes(), [n]);
        assert!(m.undo());
        assert!(!m.document().write().contains("height8"), "ein Undo-Schritt samt Datei");
    }

    #[test]
    fn primitives_add_a_mesh_and_a_shared_default_material() {
        let mut m = map();
        assert!(m.shapes().is_none());
        let a = m.insert_object(InsertKind::Primitive(Primitive::Cube)).unwrap();
        let b = m.insert_object(InsertKind::Primitive(Primitive::Sphere)).unwrap();
        assert_eq!(m.name(a), "cube");
        let (ia, ib) = (m.render_instance(a).unwrap(), m.render_instance(b).unwrap());
        assert_eq!((ia.shape_id, ib.shape_id), (1, 2));
        assert_eq!(ia.material_ids, ib.material_ids, "Standardmaterial wird geteilt");
        let mat = m.material(ia.material_ids[0]).unwrap();
        assert_eq!((mat.name.as_str(), mat.material_id, mat.diffuse_color), ("lambert1", 5, Some([0.5, 0.5, 0.5, 1.0])));
        let mesh = m.shape_entity(1).and_then(Entity::as_mesh).unwrap();
        assert_eq!(mesh.name, "cubeShape");
        assert_eq!((mesh.num_vertices(), mesh.num_triangles()), (24, 12));
        mesh.validate().unwrap();
        let shapes = m.shapes().unwrap();
        assert_eq!((shapes.version, shapes.seed), (DEFAULT_SHAPES_VERSION, DEFAULT_SHAPES_SEED));
        // Undo entfernt Node und Material (die Entity bleibt unreferenziert)
        assert!(m.undo());
        assert!(m.undo());
        assert!(!m.is_node(a));
        assert!(m.materials().iter().all(|x| x.name != "lambert1"));
        assert!(m.redo());
        assert_eq!(m.render_instance(a).unwrap().shape_id, 1);
    }

    #[test]
    fn undo_spline_restores_clean_document() {
        let mut m = map();
        assert!(!m.is_modified());
        let n = m.insert_object(InsertKind::Spline).unwrap();
        let id = m.spline(n).unwrap().id;
        assert!(m.is_modified());
        assert!(m.undo());
        assert!(m.shape_entity(id).is_none());
        assert!(!m.is_modified());
        assert!(m.redo());
        assert!(m.is_modified());
        m.shapes_mut().unwrap();
        assert!(m.undo());
        assert!(m.is_modified(), "direct edits are outside undo history");
    }

    #[test]
    fn spline_references_a_cubic_spline_entity() {
        let mut m = map();
        let n = m.insert_object(InsertKind::Spline).unwrap();
        let id: u32 = m.attr(n, "shapeId").unwrap().parse().unwrap();
        let s = m.shape_entity(id).and_then(Entity::as_spline).unwrap();
        assert_eq!(s.kind, SplineKind::Cubic);
        // wie GE 10.0.14 (T10b): 2 m gerade von +X nach −X
        assert_eq!(s.points, vec![[1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [-1.0, 0.0, 0.0]], "S, Mitte, E");
        assert_eq!(s.name, "splineGeometry");
        for a in ["castsShadows", "receiveShadows", "distanceBlending"] {
            assert_eq!(m.attr(n, a).as_deref(), Some("false"), "{a}");
        }
        assert!(m.attr(n, "materialIds").is_none());
        assert_eq!(m.spline(n).map(|s| s.id), Some(id));
    }

    #[test]
    fn spline_point_edits_are_undoable_and_saved() {
        let mut m = map();
        let n = m.insert_object(InsertKind::Spline).unwrap();
        let original = m.spline(n).unwrap().points.clone();
        m.take_changes();
        // Ziehen: mehrere Updates in einer Transaktion = ein Undo-Schritt
        m.begin_transaction("Move spline point");
        for k in 1..=5 {
            let mut p = original.clone();
            p[1] = [5.0, k as f32, 5.0];
            m.set_spline_points(n, p).unwrap();
        }
        m.commit_transaction();
        assert_eq!(m.spline(n).unwrap().points[1], [5.0, 5.0, 5.0]);
        let id = m.spline(n).unwrap().id;
        assert_eq!(m.take_changes().splines_changed, [id]);
        assert_eq!(m.undo_label(), Some("Move spline point"));
        assert!(m.undo());
        assert_eq!(m.spline(n).unwrap().points, original);
        assert_eq!(m.take_changes().splines_changed, [id]);
        assert!(m.undo(), "Insert");
        assert!(!m.is_node(n));
        assert!(m.redo());
        assert!(m.redo());
        assert_eq!(m.spline(n).unwrap().points[1], [5.0, 5.0, 5.0]);
        // ungültig
        assert!(m.set_spline_points(n, vec![[0.0; 3]]).is_err());
        let group = m.find_by_name("group").unwrap();
        assert!(m.set_spline_points(group, original.clone()).is_err());
        // Abbrechen stellt wieder her
        m.begin_transaction("x");
        m.set_spline_points(n, original.clone()).unwrap();
        m.cancel_transaction();
        assert_eq!(m.spline(n).unwrap().points[1], [5.0, 5.0, 5.0]);

        let dir = std::env::temp_dir().join(format!("be-spline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("spline.i3d");
        m.save(&target).unwrap();
        let back = MapDocument::open(&target).unwrap();
        let bn = back.find_by_name("spline").unwrap();
        assert_eq!(back.spline(bn).unwrap().points, vec![original[0], [5.0, 5.0, 5.0], original[2]]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn primitive_meshes_are_closed_outward_and_serialize() {
        for p in Primitive::ALL {
            let g = p.geometry();
            assert!(!g.indices.is_empty(), "{p:?}");
            let n = g.positions.len();
            assert!(g.normals.len() == n && g.uvs.len() == n && g.tangents.len() == n);
            let (mut volume, mut area) = (0.0f32, 0.0f32);
            for t in g.indices.chunks_exact(3) {
                let v = [t[0], t[1], t[2]].map(|i| Vec3::from(g.positions[i as usize]));
                let geo = (v[1] - v[0]).cross(v[2] - v[0]);
                let vn: Vec3 = [t[0], t[1], t[2]].iter().map(|&i| Vec3::from(g.normals[i as usize])).sum();
                assert!(geo.dot(vn) > 0.0, "{p:?}: CCW von außen");
                volume += v[0].dot(v[1].cross(v[2])) / 6.0;
                area += geo.length() * 0.5;
            }
            for (k, t) in g.tangents.iter().enumerate() {
                let (t3, nm) = (Vec3::new(t[0], t[1], t[2]), Vec3::from(g.normals[k]));
                assert!((t3.length() - 1.0).abs() < 1e-3 && t3.dot(nm).abs() < 1e-3 && t[3].abs() == 1.0, "{p:?} Tangente {k}");
            }
            let expected_volume = match p {
                Primitive::Cube => 1.0,
                Primitive::Plane => 0.0,
                Primitive::Sphere => std::f32::consts::PI / 6.0,
                Primitive::Cylinder => std::f32::consts::PI / 4.0,
                Primitive::Cone => std::f32::consts::PI / 12.0,
                Primitive::Pyramid => 1.0 / 3.0,
            };
            assert!((volume - expected_volume).abs() < 0.02, "{p:?}: Volumen {volume} statt {expected_volume}");
            if p == Primitive::Plane {
                assert!((area - 1.0).abs() < 1e-5);
            }
            let ext = g.positions.iter().flat_map(|q| q.iter().map(|c| c.abs())).fold(0.0f32, f32::max);
            assert!((ext - 0.5).abs() < 1e-5, "{p:?}: 1 m groß, mittig");
            let mesh = g.to_mesh("x", 3, 10);
            mesh.validate().unwrap();
            let raw = Entity::Mesh(mesh.clone()).to_raw(10).unwrap();
            assert_eq!(Entity::parse(&raw, 10).unwrap(), Entity::Mesh(mesh), "{p:?}: Roundtrip");
        }
    }

    #[test]
    fn uv_density_follows_the_area_ratio() {
        // Würfel: je Fläche 1 m² auf das ganze UV-Quadrat → 1; Kugel: UV-Fläche 1 auf π m² → 1/√π
        assert!((Primitive::Cube.geometry().uv_density() - 1.0).abs() < 1e-5);
        let s = Primitive::Sphere.geometry().uv_density();
        assert!((s - 1.0 / std::f32::consts::PI.sqrt()).abs() < 0.02, "{s}");
    }

    #[test]
    fn saving_a_new_map_with_primitives_writes_a_shapes_file_next_to_the_i3d() {
        let mut m = map();
        m.insert_object(InsertKind::Primitive(Primitive::Cone)).unwrap();
        let dir = std::env::temp_dir().join(format!("be-insert-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("neu.i3d");
        let rep = m.save(&target).unwrap();
        assert_eq!(rep.shapes.as_deref(), Some(dir.join("neu.i3d.shapes").as_path()));
        assert_eq!(m.shapes_file_ref().as_deref(), Some("neu.i3d.shapes"));
        assert!(!m.is_modified(), "Speichern hinterlässt keine offene Änderung");
        let back = MapDocument::open(&target).unwrap();
        let cone = back.find_by_name("cone").unwrap();
        let id = back.render_instance(cone).unwrap().shape_id;
        assert_eq!(back.shape_entity(id).and_then(Entity::as_mesh).unwrap().name, "coneShape");
        std::fs::remove_dir_all(&dir).ok();
    }
}
