//! `<Files>` and `<Materials>` as simple read-only tables (rebuilt after edits touching them).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use i3dxml::{Document, NodeId};

use crate::math::parse_floats;
use crate::paths::PathConfig;

/// `<File fileId filename>`.
#[derive(Clone, Debug, PartialEq)]
pub struct FileEntry {
    pub node: NodeId,
    pub file_id: u32,
    /// As written in the i3d (unescaped), e.g. `$data/foliage/grass/grass.xml`.
    pub filename: String,
    /// Resolved absolute path (`$data` -> data dir, relative -> i3d directory).
    pub path: PathBuf,
}

/// Texture slot of a material (`<Texture fileId>`, `<Normalmap>`, `<Glossmap>`, ...).
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialTexture {
    /// The child element (e.g. to edit `Normalmap bumpDepth`).
    pub node: NodeId,
    /// Child tag: `Texture`, `Normalmap`, `Glossmap`, `Emissivemap`, `Reflectionmap`, `Refractionmap`, ...
    pub slot: String,
    pub file_id: u32,
}

/// `<PerInstanceMaterialParameter nodeId><CustomParameter materialIndex name value>`: shader parameter of one shape
/// instance (shader XML `perShapeInstance="true"`).
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceParameter {
    /// Index into the shape's `materialIds`.
    pub material_index: u32,
    pub name: String,
    /// As stored (GE: every component followed by a space, e.g. `"-0.008 "`).
    pub value: String,
}

/// `<Custommap name fileId>` (custom-shader texture, names defined by the shader XML).
#[derive(Clone, Debug, PartialEq)]
pub struct CustomMap {
    pub node: NodeId,
    pub name: String,
    pub file_id: u32,
}

/// Werte aus `<Refractionmap>`. Der Slot kann rein auf die gerenderte Szene verweisen und hat dann keine Datei.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Refraction {
    pub coefficient: f32,
    pub bump_scale: f32,
    pub ssr: bool,
}

/// `<Material>`: the standard (non-custom-shader) fields of the GE material editor.
/// Mapping to GE fields, see `docs/format/i3d-scene.md` ("Materialien").
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub node: NodeId,
    pub material_id: u32,
    pub name: String,
    /// `diffuseColor` (RGBA) if present (GE writes it only without diffuse map).
    pub diffuse_color: Option<[f32; 4]>,
    /// File id of the `<Texture>` child (diffuse map).
    pub diffuse_file: Option<u32>,
    pub normal_file: Option<u32>,
    /// `<Normalmap bumpDepth>` (GE "Bump Tiefe", default 1, omitted when 1).
    pub bump_depth: Option<f32>,
    /// `<Glossmap>` (`*_specular` texture: R = smoothness, G = AO, B = metallic [H]).
    pub gloss_file: Option<u32>,
    /// `specularColor` "R G B" (same channel layout as the gloss map, used without gloss map):
    /// R = smoothness ("Glätte"), G = AO (GE writes 1), B = metallic ("Metalligkeit") [H].
    pub specular_color: Option<[f32; 3]>,
    /// `<Emissivemap fileId>`.
    pub emissive_file: Option<u32>,
    /// `emissiveColor` (RGBA) if present.
    pub emissive_color: Option<[f32; 4]>,
    /// `shadingRate` (e.g. `2x2`).
    pub shading_rate: Option<String>,
    pub custom_shader_file: Option<u32>,
    pub custom_shader_variation: Option<String>,
    pub alpha_blending: bool,
    pub refraction: Option<Refraction>,
    /// All texture-like children with a `fileId`, in document order.
    pub textures: Vec<MaterialTexture>,
    /// `<CustomParameter name value>` children.
    pub custom_parameters: Vec<(String, String)>,
    /// `<Custommap name fileId>` children (also listed in `textures` with slot `Custommap`).
    pub custom_maps: Vec<CustomMap>,
}

impl Material {
    /// Child element of a texture slot (`Texture`, `Normalmap`, ...).
    pub fn slot_node(&self, slot: &str) -> Option<NodeId> {
        self.textures.iter().find(|t| t.slot == slot).map(|t| t.node)
    }

    /// File id of a texture slot.
    pub fn slot_file(&self, slot: &str) -> Option<u32> {
        self.textures.iter().find(|t| t.slot == slot).map(|t| t.file_id)
    }
}

/// Relative order of the standard texture slots among a material's children (basegame: e.g.
/// `CustomParameter, Custommap, Texture, Normalmap, Glossmap` or `Refractionmap, Texture, Normalmap, Glossmap`;
/// `CustomParameter`/`Custommap` come before *or* after the slots). A new slot is inserted next to the
/// existing slots in this order, otherwise appended.
pub const MATERIAL_SLOT_ORDER: &[&str] = &["Reflectionmap", "Refractionmap", "Texture", "Normalmap", "Glossmap", "Emissivemap"];

#[derive(Clone, Debug, Default)]
pub(crate) struct Tables {
    pub files: Vec<FileEntry>,
    pub file_index: HashMap<u32, usize>,
    pub materials: Vec<Material>,
    pub material_index: HashMap<u32, usize>,
}

fn attr_u32(doc: &Document, id: NodeId, name: &str) -> Option<u32> {
    doc.get_raw(id, name).and_then(|v| v.trim().parse().ok())
}

impl Tables {
    pub fn build(doc: &Document, base_dir: &Path, paths: &PathConfig) -> Tables {
        let mut t = Tables::default();
        let root = doc.root();
        if let Some(files) = doc.find(root, "Files") {
            for f in doc.children(files).filter(|&c| doc.tag(c) == "File") {
                let (Some(file_id), Some(filename)) = (attr_u32(doc, f, "fileId"), doc.get(f, "filename")) else {
                    continue;
                };
                let filename = filename.into_owned();
                let path = paths.resolve(base_dir, &filename);
                t.file_index.entry(file_id).or_insert(t.files.len());
                t.files.push(FileEntry { node: f, file_id, filename, path });
            }
        }
        if let Some(mats) = doc.find(root, "Materials") {
            for m in doc.children(mats).filter(|&c| doc.tag(c) == "Material") {
                let Some(material_id) = attr_u32(doc, m, "materialId") else { continue };
                let mut mat = Material {
                    node: m,
                    material_id,
                    name: doc.get(m, "name").map(|s| s.into_owned()).unwrap_or_default(),
                    diffuse_color: doc.get_raw(m, "diffuseColor").map(|v| {
                        let f = parse_floats(v);
                        [0, 1, 2, 3].map(|i| f.get(i).copied().unwrap_or(1.0))
                    }),
                    diffuse_file: None,
                    normal_file: None,
                    bump_depth: None,
                    gloss_file: None,
                    specular_color: doc.get_raw(m, "specularColor").map(|v| {
                        let f = parse_floats(v);
                        [0, 1, 2].map(|i| f.get(i).copied().unwrap_or(0.0))
                    }),
                    emissive_file: None,
                    emissive_color: doc.get_raw(m, "emissiveColor").map(|v| {
                        let f = parse_floats(v);
                        [0, 1, 2, 3].map(|i| f.get(i).copied().unwrap_or(1.0))
                    }),
                    shading_rate: doc.get(m, "shadingRate").map(|s| s.into_owned()),
                    custom_shader_file: attr_u32(doc, m, "customShaderId"),
                    custom_shader_variation: doc.get(m, "customShaderVariation").map(|s| s.into_owned()),
                    alpha_blending: doc.get_raw(m, "alphaBlending") == Some("true"),
                    refraction: None,
                    textures: Vec::new(),
                    custom_parameters: Vec::new(),
                    custom_maps: Vec::new(),
                };
                for c in doc.children(m) {
                    let tag = doc.tag(c);
                    if tag == "CustomParameter" {
                        if let (Some(n), Some(v)) = (doc.get(c, "name"), doc.get(c, "value")) {
                            mat.custom_parameters.push((n.into_owned(), v.into_owned()));
                        }
                        continue;
                    }
                    if tag == "Refractionmap" {
                        let number = |name| doc.get_raw(c, name).and_then(|v| v.trim().parse().ok());
                        mat.refraction = Some(Refraction {
                            coefficient: number("coeff").unwrap_or(1.0),
                            bump_scale: number("bumpScale").unwrap_or(0.01),
                            ssr: doc.get_raw(c, "withSSRData") == Some("true"),
                        });
                    }
                    let Some(fid) = attr_u32(doc, c, "fileId") else { continue };
                    match tag {
                        "Texture" => mat.diffuse_file = Some(fid),
                        "Normalmap" => {
                            mat.normal_file = Some(fid);
                            mat.bump_depth = doc.get_raw(c, "bumpDepth").and_then(|v| v.trim().parse().ok());
                        }
                        "Glossmap" => mat.gloss_file = Some(fid),
                        "Emissivemap" => mat.emissive_file = Some(fid),
                        "Custommap" => {
                            let name = doc.get(c, "name").map(|s| s.into_owned()).unwrap_or_default();
                            mat.custom_maps.push(CustomMap { node: c, name, file_id: fid });
                        }
                        _ => {}
                    }
                    mat.textures.push(MaterialTexture { node: c, slot: tag.to_string(), file_id: fid });
                }
                t.material_index.entry(material_id).or_insert(t.materials.len());
                t.materials.push(mat);
            }
        }
        t
    }
}
