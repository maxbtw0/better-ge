//! `USE_TEXTURE_ARRAY` of the building shader: FS22 stacked up to 16 pictures in one texture and picked one by the V
//! coordinate. The shader of FS25 has no such variation, it gets an array where it expects a plain texture and the game
//! crashes while loading. Every used layer becomes a plain texture with a material of its own.
use super::*;
use i3dxml::NodeId;
use shapes::{Entity, ShapesFile};

const VARIATIONS: [&str; 2] = ["USE_TEXTURE_ARRAY", "USE_TEXTURE_ARRAY_COLOR_MASK"];
const TEXTURES: [&str; 3] = ["Texture", "Normalmap", "Glossmap"];
/// Default of the shader, black to white.
const GRADIENT: &str = "defaultGradient_diffuse";

fn masked(xml: &Document, m: NodeId) -> Option<bool> {
    let v = xml.get_raw(m, "customShaderVariation")?;
    VARIATIONS.contains(&v).then_some(v == VARIATIONS[1])
}

pub(super) fn any(xml: &Document) -> bool {
    xml.iter_tag("Material").any(|m| masked(xml, m).is_some())
}

/// Layer of a face and whether its color comes from the gradient: `floor(v + 8)` and `u < 0` in the shader.
type Layer = (usize, bool);

fn layer(face: [[f32; 2]; 3]) -> (Layer, bool) {
    let middle = |k: usize| face.iter().map(|p| p[k]).sum::<f32>() / 3.0;
    let row = middle(1).floor();
    let crossing = face.iter().any(|p| p[1] < row - 0.01 || p[1] > row + 1.01);
    (((row + 8.0).max(0.0) as usize, middle(0) < 0.0), crossing)
}

/// Writes the plain textures into `changes` and returns the new shapes file.
#[allow(clippy::too_many_arguments)]
pub(super) fn flatten(
    xml: &mut Document,
    scene: &Path,
    binary: &[u8],
    root: &Path,
    base: &Path,
    old: &Path,
    changes: &mut BTreeMap<PathBuf, Vec<u8>>,
    log: &mut Vec<String>,
) -> Result<Vec<u8>> {
    let materials = xml
        .iter_tag("Material")
        .filter_map(|m| Some((xml.get_raw(m, "materialId")?.parse::<u32>().ok()?, (m, masked(xml, m)?))))
        .collect::<BTreeMap<_, _>>();
    let mut shapes = ShapesFile::from_bytes(binary)?;
    let mut uses = BTreeMap::<u32, Vec<(NodeId, Vec<Option<u32>>)>>::new();
    for n in xml.iter_tag("Shape") {
        let ids = i3dxml::id_list(xml.get_raw(n, "materialIds").unwrap_or("")).collect::<Vec<_>>();
        if let Some(id) = xml.get_raw(n, "shapeId").and_then(|s| s.parse().ok()) {
            uses.entry(id).or_default().push((n, ids));
        }
    }
    let source = xml.clone();
    let parent = xml.find(xml.root(), "Materials").ok_or(t!("Materials missing"))?;
    let mut next = xml.iter_tag("Material").filter_map(|m| xml.get_raw(m, "materialId")?.parse::<u32>().ok()).max().unwrap_or(0) + 1;
    let mut created = BTreeMap::<(u32, Layer), u32>::new();
    let (mut pictures, mut count) = (Pictures { root, base, old, scene, files: BTreeMap::new() }, 0);
    for (id, nodes) in uses {
        let array = |ids: &[Option<u32>], i: usize| ids.get(i).copied().flatten().filter(|id| materials.contains_key(id));
        let Some(Entity::Mesh(mesh)) = shapes.get_mut(id) else { continue };
        if !nodes.iter().any(|(_, ids)| (0..mesh.subsets.len()).any(|i| array(ids, i).is_some())) {
            continue;
        }
        let Some(uv) = &mesh.uvs[0] else { continue };
        let indices = mesh.absolute_indices();
        let (mut parts, mut crossing) = (vec![], 0);
        for (i, s) in mesh.subsets.iter().enumerate() {
            let list = indices.get(s.first_index as usize..(s.first_index + s.num_indices) as usize).ok_or(t!("{} – unexpected subsets", mesh.name))?;
            if !nodes.iter().any(|(_, ids)| array(ids, i).is_some()) {
                parts.push((i, None, list.to_vec()));
                continue;
            }
            let mut groups = BTreeMap::<Layer, Vec<u32>>::new();
            for face in list.chunks_exact(3) {
                let (key, over) = layer([face[0], face[1], face[2]].map(|i| uv[i as usize]));
                crossing += usize::from(over);
                groups.entry(key).or_default().extend(face);
            }
            parts.extend(groups.into_iter().map(|(key, list)| (i, Some(key), list)));
        }
        if crossing > 0 {
            log.push(t!("Check – {name}: {crossing} triangles over several texture layers assigned by centroid.", name = mesh.name));
        }
        for (n, ids) in &nodes {
            let mut list = vec![];
            for &(i, key, _) in &parts {
                let old_id = ids.get(i).copied().flatten();
                let new = match (array(ids, i), key) {
                    (Some(orig), Some((layer, gradient))) => {
                        let (m, colored) = materials[&orig];
                        let key = (orig, (layer, gradient && colored));
                        Some(match created.get(&key) {
                            Some(&id) => id,
                            None => {
                                let node = xml.copy_subtree(&source, m)?;
                                xml.append_child(parent, node)?;
                                let name = source.get_raw(m, "name").unwrap_or("material");
                                let suffix = if key.1 .1 { "_gray" } else { "" };
                                xml.set(node, "name", &format!("{name}_layer{layer}{suffix}"));
                                xml.set(node, "materialId", &next.to_string());
                                pictures.material(xml, node, key.1, changes, log)?;
                                created.insert(key, next);
                                next += 1;
                                next - 1
                            }
                        })
                    }
                    _ => old_id,
                };
                list.push(new.map(|v| v.to_string()).unwrap_or_default());
            }
            xml.set(*n, "materialIds", list.join(" ").trim_end());
        }
        count += usize::from(parts.len() > mesh.subsets.len());
        if parts.len() > mesh.subsets.len() {
            vehicle::partition(mesh, parts.into_iter().map(|(i, _, list)| (i, list)).collect())?;
        }
    }
    let gone = materials.values().map(|&(m, _)| m).collect::<Vec<_>>();
    xml.remove_elements(&gone)?;
    log.push(t!("Texture arrays of FS22 split – {layers} layer(s) got their own texture, {count} mesh(es) divided", layers = created.len()));
    let bytes = shapes.to_bytes()?;
    for m in ShapesFile::from_bytes(&bytes)?.meshes() {
        m.validate()?;
    }
    Ok(bytes)
}

struct Pictures<'a> {
    root: &'a Path,
    base: &'a Path,
    old: &'a Path,
    scene: &'a Path,
    /// `fileId` of the array and layer → `fileId` of the plain picture.
    files: BTreeMap<(String, Layer), Option<String>>,
}

impl Pictures<'_> {
    fn material(&mut self, xml: &mut Document, m: NodeId, layer: Layer, changes: &mut BTreeMap<PathBuf, Vec<u8>>, log: &mut Vec<String>) -> Result<()> {
        xml.remove_attr(m, "customShaderVariation");
        let gradient = xml.children(m).find(|&c| xml.get_raw(c, "name") == Some("mGradientMap"));
        let ramp = gradient.and_then(|c| self.path(xml, xml.get_raw(c, "fileId")?).map(|(p, _)| p));
        if let Some(c) = gradient {
            xml.remove(c)?;
        }
        for tag in TEXTURES {
            let Some(node) = xml.find(m, tag) else { continue };
            let Some(id) = xml.get_raw(node, "fileId").map(str::to_owned) else { continue };
            let layer = (layer.0, layer.1 && tag == "Texture");
            let new = match self.files.get(&(id.clone(), layer)) {
                Some(v) => v.clone(),
                None => {
                    let v = self.picture(xml, &id, layer, ramp.as_deref(), changes, log)?;
                    self.files.insert((id, layer), v.clone());
                    v
                }
            };
            match new {
                Some(id) => {
                    xml.set(node, "fileId", &id);
                }
                None => xml.remove(node)?,
            }
        }
        Ok(())
    }

    /// File on the disk and its name as in the scene. The original counts, game textures were redirected before.
    fn path(&self, xml: &Document, id: &str) -> Option<(PathBuf, String)> {
        let file = xml.iter_tag("File").find(|&f| xml.get_raw(f, "fileId") == Some(id))?;
        let name = xml.get(file, "filename")?.replace('\\', "/");
        let own = assets::resolve_texture_path(&self.base.join(&name));
        let path = own.or_else(|| {
            let rel = name.rsplit_once("extraTextures/").map(|(_, r)| r).or_else(|| name.strip_prefix("$data/"))?;
            assets::resolve_texture_path(&self.old.join(rel))
        })?;
        let real = path.canonicalize().ok()?;
        let inside = |dir: &Path| dir.canonicalize().is_ok_and(|d| real.starts_with(d));
        (inside(self.root) || inside(self.old)).then_some((path, name))
    }

    fn picture(&self, xml: &mut Document, id: &str, layer: Layer, ramp: Option<&Path>, changes: &mut BTreeMap<PathBuf, Vec<u8>>, log: &mut Vec<String>) -> Result<Option<String>> {
        let Some((path, name)) = self.path(xml, id) else { return Ok(None) };
        let ramp = ramp.filter(|p| !p.file_stem().is_some_and(|s| s.eq_ignore_ascii_case(GRADIENT)));
        let bytes = match single(&path, layer, ramp) {
            Ok(Some(b)) => b,
            // Already a plain texture
            Ok(None) => return Ok(Some(id.to_owned())),
            Err(e) => {
                log.push(t!("Check – texture array {name} not readable, material without texture: {e}"));
                return Ok(None);
            }
        };
        let stem = format!("{}_layer{}{}.dds", path.file_stem().unwrap_or_default().to_string_lossy(), layer.0, if layer.1 { "_gray" } else { "" });
        // Pictures of the game stay next to the scene.
        let folder = Path::new(&name).parent().filter(|_| !name.starts_with('$') && !name.starts_with("..")).unwrap_or(Path::new(""));
        let rel = folder.join(stem);
        changes.insert(self.scene.parent().unwrap_or(Path::new("")).join(&rel), bytes);
        Ok(Some(map_scene::file(xml, &rel.to_string_lossy().replace('\\', "/"))?))
    }
}

/// One layer as a plain texture with all mip levels, `None` without layers.
fn single(path: &Path, (layer, gray): Layer, ramp: Option<&Path>) -> Result<Option<Vec<u8>>> {
    use assets::{encode, TexFormat};
    let mut tex = assets::load_texture(path, &assets::LoadOptions { max_size: 16384 })?;
    let layers = std::mem::take(&mut tex.more_layers);
    if layers.is_empty() && !gray {
        return Ok(None);
    }
    if let Some(mips) = layer.min(layers.len()).checked_sub(1).and_then(|i| layers.get(i)) {
        tex.mips = mips.clone();
    }
    let format = if tex.format == TexFormat::Bc1 { encode::DdsFormat::Bc1 } else { encode::DdsFormat::Bc7 };
    let keep = !gray && matches!(tex.format, TexFormat::Bc1 | TexFormat::Bc7);
    let ends = match ramp {
        Some(p) => {
            let (w, h, px) = assets::load_rgba(p, 4096)?;
            // The shader counts the rows from below.
            let row = h - 1 - ((layer as f32 + 0.5) / 16.0 * h as f32).min(h as f32 - 1.0) as u32;
            let at = |x: u32| std::array::from_fn::<_, 3, _>(|c| linear(px[((row * w + x) * 4) as usize + c]));
            [at(0), at(w - 1)]
        }
        None => [[0.0; 3], [1.0; 3]],
    };
    let mut data = vec![];
    for level in 0..tex.mips.len() {
        if keep {
            data.extend_from_slice(&tex.mips[level]);
            continue;
        }
        let mut px = tex.decode_level(level)?;
        if gray {
            for p in px.chunks_exact_mut(4) {
                let t = linear(p[0]);
                for c in 0..3 {
                    p[c] = encoded(ends[0][c] + (ends[1][c] - ends[0][c]) * t);
                }
            }
        }
        let (w, h) = tex.mip_size(level);
        data.extend(encode::compress(w, h, &px, format));
    }
    Ok(Some(encode::with_mips(tex.width, tex.height, tex.mips.len() as u32, format, &data)))
}

fn linear(v: u8) -> f32 {
    let v = f32::from(v) / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn encoded(v: f32) -> u8 {
    let v = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Landersum crashed the game: the manure pits of the barns handed texture arrays to a shader without arrays.
    #[test]
    fn texture_arrays_become_plain_textures() -> Result<()> {
        let dir = crate::references::tests::temp_dir("texture_arrays");
        // 16 layers of one block, red grows with the layer.
        let color = |l: u8| [l * 16, 0, 0, 255].repeat(16);
        let data = (0..16).flat_map(|l| assets::encode::compress(4, 4, &color(l), assets::encode::DdsFormat::Bc1)).collect::<Vec<_>>();
        let mut array = assets::dds::build(4, 4, 1, b"DX10", Some(71), &data);
        array[140..144].copy_from_slice(&16u32.to_le_bytes());
        fs::create_dir_all(dir.join("house/textures"))?;
        fs::write(dir.join("house/textures/walls.dds"), array)?;
        // Three faces: layer 13, layer 8, layer 6 with the gradient.
        let mut mesh = scene::Primitive::Plane.geometry();
        mesh.positions = (0..9).map(|i| [i as f32, (i % 3) as f32, (i % 2) as f32]).collect();
        mesh.normals = vec![[0.0, 1.0, 0.0]; 9];
        mesh.tangents = vec![[1.0, 0.0, 0.0, 1.0]; 9];
        mesh.uvs = [[0.2, 5.1], [0.4, 0.5], [-0.3, -1.5]].iter().flat_map(|&uv| [uv; 3]).collect();
        mesh.indices = (0..9).collect();
        let shapes = ShapesFile { version: 7, seed: 1, entities: vec![Entity::Mesh(mesh.to_mesh("pit", 1, 7))] };
        let mut xml = Document::parse(
            r#"<i3D><Files><File fileId="1" filename="$data/shaders/buildingShader.xml"/><File fileId="2" filename="textures/walls.png"/></Files>
<Materials><Material name="plain" materialId="3"/><Material name="pit" materialId="4" customShaderId="1" customShaderVariation="USE_TEXTURE_ARRAY_COLOR_MASK"><Texture fileId="2"/><Glossmap fileId="2"/></Material></Materials>
<Scene><Shape shapeId="1" nodeId="1" materialIds="4"/><Shape shapeId="1" nodeId="2" materialIds="3"/></Scene></i3D>"#,
        )?;
        let mut changes = BTreeMap::new();
        assert!(any(&xml));
        let bytes = flatten(&mut xml, Path::new("house/house.i3d"), &shapes.to_bytes()?, &dir, &dir.join("house"), &dir, &mut changes, &mut vec![])?;
        assert!(!any(&xml), "{}", xml.write());
        let ids = xml.iter_tag("Shape").map(|n| xml.get_raw(n, "materialIds").unwrap()).collect::<Vec<_>>();
        assert_eq!(ids, ["5 6 7", "3 3 3"]);
        assert_eq!(ShapesFile::from_bytes(&bytes)?.mesh(1).unwrap().subsets.len(), 3);
        let red = |name: &str| -> Result<u8> {
            let t = assets::load_texture_bytes(&changes[&Path::new("house/textures").join(name)], &assets::LoadOptions { max_size: 64 })?;
            assert!(t.more_layers.is_empty());
            let px = t.decode_level(0)?;
            assert_eq!(px[1] == 0, !name.contains("gray"));
            Ok(px[0])
        };
        // Subsets in the order of the layers
        for (name, value) in [("walls_layer6_gray.dds", 96u8), ("walls_layer8.dds", 128), ("walls_layer13.dds", 208), ("walls_layer6.dds", 96)] {
            assert!(red(name)?.abs_diff(value) < 9, "{name}");
        }
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
