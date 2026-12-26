//! Import von glTF/GLB, FBX und OBJ in eine i3d-Szene.
//!
//! 1. [`read`]: Datei → neutrales [`Model`] (rechtshändig, Y oben, Meter, UV mit v nach oben wie in der i3d).
//! 2. [`prepare`]: Meshes in GIANTS-Shapes umrechnen und Texturen als DDS schreiben. Dauert, läuft ohne die Map.
//! 3. [`insert`]: alles in einem Undo-Schritt in die Map einfügen.
//!
//! Welche Angaben ankommen, steht in `docs/format/model-import.md`.

#[macro_use]
extern crate i18n;

mod convert;
mod gltf;
mod texture;
mod ufbx_reader;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

pub use convert::{insert, prepare, Imported, Prepared, Target};

/// Dateiendungen, die [`read`] versteht.
pub const EXTENSIONS: &[&str] = &["glb", "gltf", "fbx", "obj"];

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Scene(#[from] scene::SceneError),
}

pub type Result<T> = std::result::Result<T, ImportError>;

pub(crate) fn invalid<T>(text: impl Into<String>) -> Result<T> {
    Err(ImportError::Invalid(text.into()))
}

/// Endung von `path`, die [`read`] versteht?
pub fn is_model(path: &Path) -> bool {
    path.extension().is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// OBJ-Dateien nennen weder Einheit noch Hochachse.
pub fn has_known_axes(path: &Path) -> bool {
    !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("obj"))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Zusätzlicher Faktor, wird in Geometrie und Abstände eingerechnet (die Objekte behalten Skalierung 1).
    pub scale: f32,
    /// Z ist oben (nur OBJ, siehe [`has_known_axes`]).
    pub z_up: bool,
    pub textures: bool,
    /// Größte Kantenlänge der geschriebenen Texturen.
    pub max_texture: u32,
    /// Normal Maps sind im DirectX-Format (Grün zeigt nach unten).
    pub directx_normals: bool,
    pub lights: bool,
    pub cameras: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { scale: 1.0, z_up: false, textures: true, max_texture: 4096, directx_normals: false, lights: false, cameras: false }
    }
}

/// Wohin das Modell kommt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    /// Koordinaten der Datei.
    File,
    /// Mitte der Unterkante des Modells an diesen Weltpunkt.
    At(Vec3),
}

// ---------------------------------------------------------------------------------------------
// Neutrales Modell
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Model {
    pub name: String,
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
    pub meshes: Vec<Mesh>,
    pub materials: Vec<Material>,
    pub images: Vec<Image>,
    /// Was die Datei enthält, aber nicht übernommen wird.
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub name: String,
    pub local: Mat4,
    pub children: Vec<usize>,
    pub content: Content,
    pub hidden: bool,
    /// Bone: entfällt, wenn nichts Sichtbares daran hängt.
    pub bone: bool,
    /// Umschaltabstände, wenn die Kinder LOD-Stufen sind.
    pub lod: Option<Vec<f32>>,
    /// Name, Typ (wie `scene::attributes::USER_ATTR_TYPES`), Wert.
    pub attributes: Vec<(String, &'static str, String)>,
}

#[derive(Clone, Debug, Default)]
pub enum Content {
    #[default]
    Empty,
    /// `materials`: Material je Slot ([`Mesh::tri_slot`]).
    Mesh { mesh: usize, materials: Vec<Option<usize>> },
    /// Blickrichtung −Z.
    Light(Light),
    /// `fov` senkrecht in Grad.
    Camera { fov: f32, near: f32, far: f32, orthographic: Option<f32> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Light {
    /// `point`, `spot` oder `directional`.
    pub kind: &'static str,
    pub color: [f32; 3],
    pub range: Option<f32>,
    /// Ganzer Öffnungswinkel in Grad.
    pub cone: f32,
}

/// Dreiecke mit Werten je Ecke.
#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub name: String,
    pub positions: Vec<Vec3>,
    /// Drei je Dreieck, Index in `positions`.
    pub corners: Vec<u32>,
    pub normals: Option<Vec<Vec3>>,
    pub uvs: [Option<Vec<[f32; 2]>>; 4],
    pub colors: Option<Vec<[f32; 4]>>,
    pub tri_slot: Vec<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Alpha {
    #[default]
    Opaque,
    /// Harte Kante.
    Mask,
    Blend,
}

/// Ein Kanal eines Bildes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Channel {
    pub image: usize,
    pub channel: usize,
    pub invert: bool,
}

#[derive(Clone, Debug)]
pub struct Material {
    pub name: String,
    /// Linear, multipliziert mit `base_map`.
    pub base: [f32; 4],
    pub base_map: Option<usize>,
    pub alpha: Alpha,
    /// Deckkraft aus einem anderen Bild als `base_map`.
    pub alpha_map: Option<Channel>,
    /// Rauheit bzw. Metalligkeit, multipliziert mit ihrer Map.
    pub roughness: f32,
    pub roughness_map: Option<Channel>,
    pub metallic: f32,
    pub metallic_map: Option<Channel>,
    pub occlusion_map: Option<Channel>,
    pub normal_map: Option<usize>,
    pub normal_scale: f32,
    /// Linear, multipliziert mit `emissive_map`.
    pub emissive: [f32; 3],
    pub emissive_map: Option<usize>,
    pub double_sided: bool,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            name: "material".into(),
            base: [1.0; 4],
            base_map: None,
            alpha: Alpha::Opaque,
            alpha_map: None,
            roughness: 0.75,
            roughness_map: None,
            metallic: 0.0,
            metallic_map: None,
            occlusion_map: None,
            normal_map: None,
            normal_scale: 1.0,
            emissive: [0.0; 3],
            emissive_map: None,
            double_sided: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Image {
    pub name: String,
    pub source: ImageSource,
}

#[derive(Clone, Debug)]
pub enum ImageSource {
    Bytes(Arc<[u8]>),
    File(PathBuf),
    Missing,
}

/// Zusammenfassung für den Dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Summary {
    /// Objekte mit Mesh.
    pub objects: usize,
    pub triangles: usize,
    pub materials: usize,
    pub images: usize,
    pub lights: usize,
    pub cameras: usize,
    /// Ausmaße in Metern (ohne [`Options::scale`]).
    pub size: Vec3,
}

impl Model {
    pub fn summary(&self) -> Summary {
        let mut s = Summary { materials: self.materials.len(), images: self.images.len(), ..Default::default() };
        let boxes: Vec<_> = self.meshes.iter().map(|m| scene::math::bounds3(m.positions.iter().copied())).collect();
        let mut points = Vec::new();
        let mut stack: Vec<(usize, Mat4)> = self.roots.iter().map(|&n| (n, Mat4::IDENTITY)).collect();
        while let Some((n, parent)) = stack.pop() {
            let node = &self.nodes[n];
            let world = parent * node.local;
            match &node.content {
                Content::Mesh { mesh, .. } => {
                    s.objects += 1;
                    s.triangles += self.meshes[*mesh].tri_slot.len();
                    if let Some((lo, hi)) = boxes[*mesh] {
                        points.extend(scene::math::box_corners(lo, hi).map(|p| world.transform_point3(p)));
                    }
                }
                Content::Light(_) => s.lights += 1,
                Content::Camera { .. } => s.cameras += 1,
                Content::Empty => {}
            }
            stack.extend(node.children.iter().map(|&c| (c, world)));
        }
        s.size = scene::math::bounds3(points).map_or(Vec3::ZERO, |(lo, hi)| hi - lo);
        s
    }

    fn warn(&mut self, text: impl Into<String>) {
        let text = text.into();
        if !self.warnings.contains(&text) {
            self.warnings.push(text);
        }
    }
}

/// Liest eine Modelldatei ([`EXTENSIONS`]).
pub fn read(path: &Path) -> Result<Model> {
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let mut model = match ext.as_str() {
        "glb" | "gltf" => gltf::read(path)?,
        "fbx" | "obj" => ufbx_reader::read(path, ext == "obj")?,
        _ => return invalid(t!("Unknown model format: {}", path.display())),
    };
    model.name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    if !model.nodes.iter().any(|n| matches!(n.content, Content::Mesh { .. })) {
        return invalid(t!("{} contains no triangles", path.display()));
    }
    let missing: Vec<&str> = model.images.iter().filter(|i| matches!(i.source, ImageSource::Missing)).map(|i| i.name.as_str()).collect();
    if !missing.is_empty() {
        let text = t!("{} texture(s) not found: {}", missing.len(), missing.join(", "));
        model.warn(text);
    }
    Ok(model)
}

/// Sucht eine referenzierte Bilddatei: wie angegeben, dann unter ihrem Namen in den üblichen Ordnern neben dem Modell.
/// Netzwerkpfade aus der Datei werden nicht geöffnet, sonst meldete Windows sich beim fremden Server an.
fn find_image(model: &Path, names: &[&str]) -> Option<PathBuf> {
    let dir = model.parent().unwrap_or(Path::new(""));
    let names: Vec<String> = names.iter().filter(|n| !n.is_empty()).map(|n| n.replace('\\', "/")).collect();
    for name in names.iter().filter(|n| !n.starts_with("//")) {
        let file = dir.join(name);
        if file.is_file() {
            return Some(file);
        }
    }
    let stem = model.file_stem().unwrap_or_default().to_string_lossy();
    let folders = [String::new(), "textures".into(), "texture".into(), "tex".into(), "maps".into(), "images".into(), format!("{stem}.fbm"), "../textures".into(), "..".into()];
    for name in &names {
        let base = Path::new(name).file_name()?;
        if let Some(file) = folders.iter().map(|f| dir.join(f).join(base)).find(|f| f.is_file()) {
            return Some(file);
        }
    }
    None
}

/// Name, den i3d und Shapes-Datei speichern können (Latin-1 ohne Steuerzeichen).
fn safe_name(name: &str, fallback: &str) -> String {
    let name: String = name.trim().chars().map(|c| if c.is_control() || c as u32 > 0xff { '_' } else { c }).collect();
    if name.chars().all(|c| c == '_') { fallback.to_string() } else { name }
}
