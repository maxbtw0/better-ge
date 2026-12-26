//! glTF 2.0 (`.gltf` mit Puffern daneben oder eingebettet, `.glb`). Eigener Leser statt `gltf`-Crate: Der lehnt
//! quantisierte Dateien (`KHR_mesh_quantization`) und Dateien mit kleinen Regelverstößen ab.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use base64::Engine;
use glam::{Mat4, Quat, Vec3, Vec4};
use serde_json::Value;

use crate::*;

/// Erweiterungen, ohne die eine Datei falsch aussähe und die hier umgesetzt sind.
const SUPPORTED: &[&str] = &[
    "KHR_texture_transform",
    "KHR_mesh_quantization",
    "KHR_lights_punctual",
    "KHR_materials_pbrSpecularGlossiness",
    "KHR_materials_emissive_strength",
    "EXT_texture_webp",
];

fn index(v: &Value) -> Option<usize> {
    v.as_u64().map(|i| i as usize)
}

fn number(v: &Value, default: f32) -> f32 {
    v.as_f64().map_or(default, |n| n as f32)
}

fn numbers<const N: usize>(v: &Value, default: [f32; N]) -> [f32; N] {
    std::array::from_fn(|i| number(&v[i], default[i]))
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// Zahlen eines Accessors, `width` je Element.
struct Data {
    width: usize,
    values: Vec<f32>,
}

impl Data {
    fn len(&self) -> usize {
        self.values.len() / self.width
    }
    fn get<const N: usize>(&self, i: usize, fill: f32) -> [f32; N] {
        let row = self.values.get(i * self.width..(i + 1) * self.width).unwrap_or(&[]);
        std::array::from_fn(|k| row.get(k).copied().unwrap_or(fill))
    }
}

struct Reader<'a> {
    path: &'a Path,
    json: Value,
    buffers: Vec<Arc<[u8]>>,
}

fn data_uri(uri: &str) -> Option<Result<Vec<u8>>> {
    let (head, body) = uri.strip_prefix("data:")?.split_once(',')?;
    if !head.ends_with(";base64") {
        return Some(Ok(percent_decode(body)));
    }
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new().with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    Some(engine.decode(body.trim()).map_err(|e| ImportError::Invalid(format!("Eingebettete Daten: {e}"))))
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push(h << 4 | l);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

fn file_name(uri: &str) -> String {
    String::from_utf8(percent_decode(uri)).unwrap_or_else(|_| uri.to_string())
}

/// JSON und Binärblock einer `.glb`.
fn split_glb(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>)> {
    let word = |o: usize| bytes.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    if word(4) != Some(2) {
        return invalid("Nur glTF 2.0 wird unterstützt");
    }
    let (mut json, mut bin) = (None, None);
    let mut at = 12;
    while let (Some(len), Some(kind)) = (word(at), word(at + 4)) {
        let Some(chunk) = (at + 8).checked_add(len as usize).and_then(|end| bytes.get(at + 8..end)) else {
            return invalid("GLB-Datei ist unvollständig");
        };
        match kind {
            0x4e4f_534a if json.is_none() => json = Some(chunk),
            0x004e_4942 if bin.is_none() => bin = Some(chunk),
            _ => {}
        }
        at += 8 + (len as usize).next_multiple_of(4);
    }
    json.map(|j| (j, bin)).ok_or_else(|| ImportError::Invalid("GLB ohne JSON-Teil".into()))
}

pub fn read(path: &Path) -> Result<Model> {
    let bytes = std::fs::read(path).map_err(|source| ImportError::Io { path: path.to_path_buf(), source })?;
    let (text, bin) = if bytes.starts_with(b"glTF") { split_glb(&bytes)? } else { (&bytes[..], None) };
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    let json: Value = serde_json::from_slice(text).map_err(|e| ImportError::Invalid(format!("glTF: {e}")))?;
    if !json["asset"]["version"].as_str().unwrap_or("2").starts_with('2') {
        return invalid("Nur glTF 2.0 wird unterstützt");
    }
    let required: Vec<&str> = list(&json["extensionsRequired"]).iter().filter_map(Value::as_str).collect();
    if required.iter().any(|e| matches!(*e, "KHR_draco_mesh_compression" | "EXT_meshopt_compression" | "KHR_meshopt_compression")) {
        return invalid("Die Geometrie ist komprimiert (Draco/Meshopt). Bitte in Blender öffnen und ohne Kompression exportieren.");
    }
    let mut r = Reader { path, json, buffers: Vec::new() };
    for (i, b) in list(&r.json["buffers"]).iter().enumerate() {
        r.buffers.push(match b["uri"].as_str() {
            None if i == 0 => bin.unwrap_or_default().into(),
            None => Vec::new().into(),
            Some(uri) => match data_uri(uri) {
                Some(data) => data?.into(),
                None => {
                    let name = file_name(uri);
                    let file = find_image(path, &[&name]).ok_or_else(|| ImportError::Invalid(format!("Datei fehlt neben der glTF: {name}")))?;
                    std::fs::read(&file).map_err(|source| ImportError::Io { path: file, source })?.into()
                }
            },
        });
    }
    let mut model = Model::default();
    let unknown: Vec<String> = list(&r.json["extensionsRequired"]).iter().filter_map(Value::as_str).filter(|e| !SUPPORTED.contains(e)).map(String::from).collect();
    if !unknown.is_empty() {
        model.warn(format!("Nicht unterstützte glTF-Erweiterungen: {}", unknown.join(", ")));
    }
    if !list(&r.json["animations"]).is_empty() {
        model.warn("Animationen werden nicht übernommen");
    }
    r.images(&mut model);
    let maps = r.materials(&mut model);
    r.scene(&mut model, &maps)?;
    Ok(model)
}

/// UV-Satz und Verschiebung der Grundfarben-Textur eines Materials: Die i3d kennt nur UV-Satz 0 ohne Verschiebung,
/// deshalb wandert beides in die UVs des Meshes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct UvSource {
    set: usize,
    offset: [f32; 2],
    scale: [f32; 2],
    rotation: f32,
}

impl UvSource {
    const DEFAULT: UvSource = UvSource { set: 0, offset: [0.0; 2], scale: [1.0; 2], rotation: 0.0 };

    fn of(texture: &Value) -> Self {
        let t = &texture["extensions"]["KHR_texture_transform"];
        Self {
            set: index(&t["texCoord"]).or(index(&texture["texCoord"])).unwrap_or(0),
            offset: numbers(&t["offset"], [0.0; 2]),
            scale: numbers(&t["scale"], [1.0; 2]),
            rotation: number(&t["rotation"], 0.0),
        }
    }

    fn apply(&self, [u, v]: [f32; 2]) -> [f32; 2] {
        let (s, c) = self.rotation.sin_cos();
        let (u, v) = (u * self.scale[0], v * self.scale[1]);
        [c * u + s * v + self.offset[0], -s * u + c * v + self.offset[1]]
    }
}

impl Reader<'_> {
    fn bytes(&self, view: usize) -> Option<(&[u8], usize)> {
        let v = &self.json["bufferViews"][view];
        let start = index(&v["byteOffset"]).unwrap_or(0);
        let buffer = self.buffers.get(index(&v["buffer"])?)?;
        let bytes = buffer.get(start..start.checked_add(index(&v["byteLength"])?)?)?;
        Some((bytes, index(&v["byteStride"]).unwrap_or(0)))
    }

    /// Werte eines Accessors; ganze Zahlen mit `normalized` werden auf 0..1 bzw. −1..1 gebracht.
    fn accessor(&self, i: usize) -> Result<Data> {
        self.try_accessor(i).ok_or_else(|| ImportError::Invalid(format!("glTF: Accessor {i} ist ungültig")))
    }

    fn try_accessor(&self, i: usize) -> Option<Data> {
        let a = self.json["accessors"].get(i)?;
        let width = match a["type"].as_str()? {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" | "MAT2" => 4,
            "MAT3" => 9,
            "MAT4" => 16,
            _ => return None,
        };
        let kind = a["componentType"].as_u64()?;
        let normalized = a["normalized"].as_bool().unwrap_or(false);
        let count = index(&a["count"])?;
        let mut values = match index(&a["bufferView"]) {
            Some(view) => self.numbers(view, index(&a["byteOffset"]).unwrap_or(0), kind, normalized, width, count)?,
            // Ohne Daten sind es Nullen (Grundlage für `sparse`); mehr als die Datei hergibt, ist ein Fehler.
            None if count <= 1 << 26 => vec![0.0; width.checked_mul(count)?],
            None => return None,
        };
        let sparse = &a["sparse"];
        if let Some(n) = index(&sparse["count"]) {
            let (at, new) = (&sparse["indices"], &sparse["values"]);
            let places = self.numbers(index(&at["bufferView"])?, index(&at["byteOffset"]).unwrap_or(0), at["componentType"].as_u64()?, false, 1, n)?;
            let new = self.numbers(index(&new["bufferView"])?, index(&new["byteOffset"]).unwrap_or(0), kind, normalized, width, n)?;
            for (k, place) in places.iter().enumerate() {
                let to = *place as usize * width;
                values.get_mut(to..to + width)?.copy_from_slice(&new[k * width..(k + 1) * width]);
            }
        }
        Some(Data { width, values })
    }

    fn numbers(&self, view: usize, offset: usize, kind: u64, normalized: bool, width: usize, count: usize) -> Option<Vec<f32>> {
        let (bytes, stride) = self.bytes(view)?;
        let size = match kind {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return None,
        };
        let stride = if stride == 0 { size * width } else { stride };
        if count == 0 {
            return Some(Vec::new());
        }
        let end = offset.checked_add(stride.checked_mul(count - 1)?)?.checked_add(size * width)?;
        let bytes = bytes.get(offset..end)?;
        let scale = |max: f32| if normalized { 1.0 / max } else { 1.0 };
        let mut out = Vec::with_capacity(count * width);
        for row in 0..count {
            for c in 0..width {
                let b = &bytes[row * stride + c * size..][..size];
                out.push(match kind {
                    5120 => (b[0] as i8 as f32 * scale(127.0)).max(if normalized { -1.0 } else { f32::MIN }),
                    5121 => b[0] as f32 * scale(255.0),
                    5122 => (i16::from_le_bytes([b[0], b[1]]) as f32 * scale(32767.0)).max(if normalized { -1.0 } else { f32::MIN }),
                    5123 => u16::from_le_bytes([b[0], b[1]]) as f32 * scale(65535.0),
                    5125 => u32::from_le_bytes(b.try_into().unwrap()) as f32,
                    _ => f32::from_le_bytes(b.try_into().unwrap()),
                });
            }
        }
        Some(out)
    }

    /// Indizes brauchen alle 32 Bit, f32 wäre ab 16,7 Mio. ungenau.
    fn indices(&self, i: usize) -> Result<Vec<u32>> {
        let read = || {
            let a = self.json["accessors"].get(i)?;
            if a["componentType"].as_u64()? != 5125 || !a["sparse"].is_null() {
                return Some(self.try_accessor(i)?.values.iter().map(|&v| v as u32).collect());
            }
            let (bytes, _) = self.bytes(index(&a["bufferView"])?)?;
            let start = index(&a["byteOffset"]).unwrap_or(0);
            let bytes = bytes.get(start..start.checked_add(index(&a["count"])?.checked_mul(4)?)?)?;
            Some(bytes.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect())
        };
        read().ok_or_else(|| ImportError::Invalid(format!("glTF: Accessor {i} ist ungültig")))
    }

    fn images(&self, model: &mut Model) {
        for (i, img) in list(&self.json["images"]).iter().enumerate() {
            let uri = img["uri"].as_str();
            let inline = uri.is_some_and(|u| u.starts_with("data:"));
            let file = uri.filter(|_| !inline).map(file_name);
            let named = img["name"].as_str().filter(|n| !n.is_empty()).map(String::from);
            let name = named.or_else(|| file.as_deref().and_then(|f| Path::new(f).file_stem()).map(|s| s.to_string_lossy().into_owned()));
            let source = match (&file, uri, index(&img["bufferView"])) {
                (Some(f), ..) => find_image(self.path, &[f]).map(ImageSource::File),
                (None, Some(uri), _) => data_uri(uri).and_then(|d| d.ok()).map(|d| ImageSource::Bytes(d.into())),
                (None, None, Some(view)) => self.bytes(view).map(|(b, _)| ImageSource::Bytes(b.into())),
                _ => None,
            };
            model.images.push(Image { name: name.unwrap_or_else(|| format!("image{i}")), source: source.unwrap_or(ImageSource::Missing) });
        }
    }

    /// Bild einer Texturangabe (`{index, texCoord}`).
    fn image(&self, texture: &Value) -> Option<usize> {
        let t = self.json["textures"].get(index(&texture["index"])?)?;
        let webp = &t["extensions"]["EXT_texture_webp"]["source"];
        index(webp).or(index(&t["source"])).filter(|&i| i < list(&self.json["images"]).len())
    }

    fn materials(&self, model: &mut Model) -> Vec<UvSource> {
        let mut uv = Vec::new();
        for (i, m) in list(&self.json["materials"]).iter().enumerate() {
            let pbr = &m["pbrMetallicRoughness"];
            let mr = &pbr["metallicRoughnessTexture"];
            let mut out = Material {
                name: m["name"].as_str().filter(|n| !n.is_empty()).map_or_else(|| format!("material{i}"), String::from),
                base: numbers(&pbr["baseColorFactor"], [1.0; 4]),
                roughness: number(&pbr["roughnessFactor"], 1.0),
                metallic: number(&pbr["metallicFactor"], 1.0),
                normal_scale: number(&m["normalTexture"]["scale"], 1.0),
                double_sided: m["doubleSided"].as_bool().unwrap_or(false),
                alpha: match m["alphaMode"].as_str() {
                    Some("MASK") => Alpha::Mask,
                    Some("BLEND") => Alpha::Blend,
                    _ => Alpha::Opaque,
                },
                ..Default::default()
            };
            let strength = number(&m["extensions"]["KHR_materials_emissive_strength"]["emissiveStrength"], 1.0);
            out.emissive = numbers(&m["emissiveFactor"], [0.0; 3]).map(|v| v * strength);
            let mut base = &pbr["baseColorTexture"];
            let sg = &m["extensions"]["KHR_materials_pbrSpecularGlossiness"];
            let mut gloss = &Value::Null;
            if sg.is_object() {
                out.base = numbers(&sg["diffuseFactor"], [1.0; 4]);
                out.roughness = 1.0 - number(&sg["glossinessFactor"], 1.0);
                out.metallic = 0.0;
                base = &sg["diffuseTexture"];
                gloss = &sg["specularGlossinessTexture"];
            }
            let source = [base, mr, &m["normalTexture"], &m["emissiveTexture"], gloss].into_iter().find(|t| t.is_object()).map_or(UvSource::DEFAULT, UvSource::of);
            let mut mapped = |t: &Value, what: &str| {
                let image = self.image(t)?;
                if UvSource::of(t) == source {
                    return Some(image);
                }
                model.warn(format!("{}: {what} liegt auf anderen UVs als die Grundfarbe und entfällt", out.name));
                None
            };
            out.base_map = mapped(base, "Farbtextur");
            out.normal_map = mapped(&m["normalTexture"], "Normal Map");
            out.emissive_map = mapped(&m["emissiveTexture"], "Leuchttextur");
            out.occlusion_map = mapped(&m["occlusionTexture"], "Verdeckung (AO)").map(|image| Channel { image, channel: 0, invert: false });
            if sg.is_object() {
                if let Some(image) = mapped(gloss, "Glanztextur") {
                    out.roughness = 1.0;
                    out.roughness_map = Some(Channel { image, channel: 3, invert: true });
                }
            } else if let Some(image) = mapped(mr, "Rauheit/Metall") {
                out.roughness_map = Some(Channel { image, channel: 1, invert: false });
                out.metallic_map = Some(Channel { image, channel: 2, invert: false });
            }
            uv.push(source);
            model.materials.push(out);
        }
        uv
    }

    fn mesh(&self, i: usize, model: &mut Model, uv: &[UvSource]) -> Result<(Mesh, Vec<Option<usize>>, Vec<Skinned>)> {
        let src = &self.json["meshes"][i];
        let mut out = Mesh { name: src["name"].as_str().unwrap_or("mesh").to_string(), ..Default::default() };
        let mut slots: Vec<Option<usize>> = Vec::new();
        let mut skin = Vec::new();
        let primitives = list(&src["primitives"]);
        // Ein Kanal gilt für das ganze Mesh, fehlende Werte einzelner Teile werden aufgefüllt.
        let has = |name: &str| primitives.iter().any(|p| !p["attributes"][name].is_null());
        let (mut normals, mut colors) = (Vec::new(), Vec::new());
        let all_normals = primitives.iter().all(|p| !p["attributes"]["NORMAL"].is_null());
        let mut uvs: [Vec<[f32; 2]>; 4] = Default::default();
        for p in primitives {
            let mode = p["mode"].as_u64().unwrap_or(4);
            if !(4..=6).contains(&mode) {
                model.warn("Punkte und Linien werden nicht übernommen");
                continue;
            }
            if !list(&p["targets"]).is_empty() {
                model.warn("Formschlüssel (Morph Targets) werden nicht übernommen");
            }
            let attr = |name: &str| index(&p["attributes"][name]).map(|a| self.accessor(a)).transpose();
            let Some(pos) = attr("POSITION")? else { continue };
            let material = index(&p["material"]).filter(|&m| m < uv.len());
            let slot = slots.iter().position(|s| *s == material).unwrap_or_else(|| {
                slots.push(material);
                slots.len() - 1
            });
            let base = out.positions.len() as u32;
            out.positions.extend((0..pos.len()).map(|v| Vec3::from(pos.get(v, 0.0))));
            let (joints, weights) = (attr("JOINTS_0")?, attr("WEIGHTS_0")?);
            skin.extend((0..pos.len()).map(|v| match (&joints, &weights) {
                (Some(j), Some(w)) => (j.get::<4>(v, 0.0).map(|j| j as usize), w.get(v, 0.0)),
                _ => ([0; 4], [0.0; 4]),
            }));
            let list: Vec<u32> = match index(&p["indices"]) {
                Some(a) => self.indices(a)?,
                None => (0..pos.len() as u32).collect(),
            };
            let tris: Vec<[u32; 3]> = match mode {
                4 => list.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect(),
                5 => list.windows(3).enumerate().map(|(k, t)| if k % 2 == 0 { [t[0], t[1], t[2]] } else { [t[1], t[0], t[2]] }).collect(),
                _ => list.windows(2).skip(1).map(|t| [list[0], t[0], t[1]]).collect(),
            };
            let normal = attr("NORMAL")?;
            let color = attr("COLOR_0")?;
            let sets = [attr("TEXCOORD_0")?, attr("TEXCOORD_1")?, attr("TEXCOORD_2")?, attr("TEXCOORD_3")?];
            let source = material.map_or(UvSource::DEFAULT, |m| uv[m]);
            for t in tris.into_iter().filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]) {
                if t.iter().any(|&v| v as usize >= pos.len()) {
                    return invalid(format!("glTF: Mesh {} verweist auf fehlende Punkte", out.name));
                }
                out.tri_slot.push(slot as u32);
                for v in t {
                    out.corners.push(base + v);
                    let v = v as usize;
                    if let Some(n) = &normal {
                        normals.push(Vec3::from(n.get(v, 0.0)));
                    }
                    colors.push(color.as_ref().map_or([1.0; 4], |c| c.get(v, 1.0)));
                    for (k, out) in uvs.iter_mut().enumerate() {
                        // Der Satz der Texturen kommt nach vorn und tauscht mit Satz 0.
                        let from = if k == 0 { source.set } else if k == source.set { 0 } else { k };
                        let set = sets.get(from).and_then(Option::as_ref).or(sets[0].as_ref().filter(|_| k == 0));
                        let raw = set.map_or([0.0; 2], |s| s.get(v, 0.0));
                        let [u, v] = if k == 0 { source.apply(raw) } else { raw };
                        out.push([u, 1.0 - v]);
                    }
                }
            }
        }
        out.normals = (all_normals && !normals.is_empty()).then_some(normals);
        out.colors = has("COLOR_0").then_some(colors);
        let used = (0..4).rev().find(|k| has(&format!("TEXCOORD_{k}"))).map_or(0, |k| k + 1);
        for (k, set) in uvs.into_iter().enumerate().take(used) {
            out.uvs[k] = Some(set);
        }
        Ok((out, slots, skin))
    }

    fn scene(&self, model: &mut Model, uv: &[UvSource]) -> Result<()> {
        let nodes = list(&self.json["nodes"]);
        let lights = list(&self.json["extensions"]["KHR_lights_punctual"]["lights"]);
        let children: Vec<Vec<usize>> = nodes.iter().map(|n| list(&n["children"]).iter().filter_map(index).filter(|&c| c < nodes.len()).collect()).collect();
        let scenes = list(&self.json["scenes"]);
        let roots: Vec<usize> = match scenes.get(index(&self.json["scene"]).unwrap_or(0)) {
            Some(s) => list(&s["nodes"]).iter().filter_map(index).filter(|&n| n < nodes.len()).collect(),
            None => {
                let nested: std::collections::HashSet<usize> = children.iter().flatten().copied().collect();
                (0..nodes.len()).filter(|n| !nested.contains(n)).collect()
            }
        };
        // Reihenfolge Eltern vor Kindern; jeder Node nur einmal, sonst liefen Zyklen endlos.
        let mut world: Vec<Option<Mat4>> = vec![None; nodes.len()];
        let mut order = Vec::new();
        let mut stack: Vec<(usize, Mat4)> = roots.iter().rev().map(|&n| (n, Mat4::IDENTITY)).collect();
        while let Some((n, parent)) = stack.pop() {
            if world[n].is_some() {
                return invalid(format!("glTF: Node {n} hat mehrere Eltern"));
            }
            let m = parent * local(&nodes[n]);
            world[n] = Some(m);
            order.push(n);
            stack.extend(children[n].iter().rev().map(|&c| (c, m)));
        }
        let joints: std::collections::HashSet<usize> = list(&self.json["skins"]).iter().flat_map(|s| list(&s["joints"])).filter_map(index).collect();
        model.roots = roots;
        model.nodes = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| Node {
                name: n["name"].as_str().map_or_else(|| format!("node{i}"), String::from),
                local: local(n),
                children: children[i].clone(),
                bone: joints.contains(&i),
                attributes: extras(&n["extras"]),
                hidden: n["extensions"]["KHR_node_visibility"]["visible"].as_bool() == Some(false),
                ..Default::default()
            })
            .collect();
        type Loaded = (usize, Vec<Option<usize>>, Vec<Skinned>);
        let mut meshes: HashMap<usize, Option<Loaded>> = HashMap::new();
        for n in order {
            let src = &nodes[n];
            let content = if let Some(i) = index(&src["mesh"]) {
                if let std::collections::hash_map::Entry::Vacant(e) = meshes.entry(i) {
                    let (mesh, slots, skin) = self.mesh(i, model, uv)?;
                    e.insert((!mesh.tri_slot.is_empty()).then(|| {
                        model.meshes.push(mesh);
                        (model.meshes.len() - 1, slots, skin)
                    }));
                }
                let Some((mesh, slots, skin)) = &meshes[&i] else { continue };
                let mut mesh = *mesh;
                if let Some(s) = index(&src["skin"]) {
                    if let Some(posed) = self.posed(&model.meshes[mesh], skin, s, &world, world[n].unwrap_or_default())? {
                        model.warn("Skinning wird nicht übernommen, Figuren kommen in ihrer Ausgangspose");
                        model.meshes.push(posed);
                        mesh = model.meshes.len() - 1;
                    }
                }
                Content::Mesh { mesh, materials: slots.clone() }
            } else if let Some(l) = index(&src["extensions"]["KHR_lights_punctual"]["light"]).and_then(|l| lights.get(l)) {
                let kind = match l["type"].as_str() {
                    Some("directional") => "directional",
                    Some("spot") => "spot",
                    _ => "point",
                };
                let cone = 2.0 * number(&l["spot"]["outerConeAngle"], std::f32::consts::FRAC_PI_4).to_degrees();
                Content::Light(Light { kind, color: numbers(&l["color"], [1.0; 3]), range: l["range"].as_f64().map(|r| r as f32), cone })
            } else if let Some(c) = index(&src["camera"]).map(|c| &self.json["cameras"][c]) {
                let (p, o) = (&c["perspective"], &c["orthographic"]);
                let lens = if o.is_object() { o } else { p };
                Content::Camera {
                    fov: number(&p["yfov"], 1.0).to_degrees(),
                    near: number(&lens["znear"], 0.1),
                    far: number(&lens["zfar"], 1000.0),
                    orthographic: o["ymag"].as_f64().map(|y| 2.0 * y as f32),
                }
            } else {
                continue;
            };
            model.nodes[n].content = content;
        }
        Ok(())
    }

    /// Mesh in der Pose der Datei, im Raum des Nodes (`node`: seine Weltmatrix). glTF ignoriert bei Skins die Lage des Nodes.
    fn posed(&self, mesh: &Mesh, skin: &[Skinned], s: usize, world: &[Option<Mat4>], node: Mat4) -> Result<Option<Mesh>> {
        let src = &self.json["skins"][s];
        let joints: Vec<usize> = list(&src["joints"]).iter().filter_map(index).collect();
        if skin.iter().all(|(_, w)| w.iter().all(|&w| w == 0.0)) || node.determinant().abs() < 1e-20 {
            return Ok(None);
        }
        let inverse = index(&src["inverseBindMatrices"]).map(|a| self.accessor(a)).transpose()?;
        let back = node.inverse();
        let matrices: Vec<Mat4> = joints
            .iter()
            .enumerate()
            .map(|(k, &j)| {
                let bind = inverse.as_ref().filter(|d| k < d.len()).map_or(Mat4::IDENTITY, |d| Mat4::from_cols_array(&d.get(k, 0.0)));
                back * world.get(j).copied().flatten().unwrap_or_default() * bind
            })
            .collect();
        let blend: Vec<Option<Mat4>> = skin
            .iter()
            .map(|(j, w)| {
                let sum: f32 = w.iter().sum();
                (sum > 0.0).then(|| (0..4).filter_map(|k| Some(*matrices.get(j[k])? * (w[k] / sum))).fold(Mat4::ZERO, |a, m| a + m))
            })
            .collect();
        let mut out = mesh.clone();
        for (p, m) in out.positions.iter_mut().zip(&blend) {
            if let Some(m) = m {
                *p = (*m * Vec4::from((*p, 1.0))).truncate();
            }
        }
        if let Some(normals) = &mut out.normals {
            for (n, &c) in normals.iter_mut().zip(&out.corners) {
                if let Some(m) = &blend[c as usize] {
                    *n = m.transform_vector3(*n).normalize_or_zero();
                }
            }
        }
        Ok(Some(out))
    }
}

/// Bones und Gewichte eines Punkts.
type Skinned = ([usize; 4], [f32; 4]);

fn local(n: &Value) -> Mat4 {
    if n["matrix"].is_array() {
        return Mat4::from_cols_array(&numbers(&n["matrix"], Mat4::IDENTITY.to_cols_array()));
    }
    let r = Quat::from_array(numbers(&n["rotation"], [0.0, 0.0, 0.0, 1.0]));
    let r = if r.length_squared() > 1e-12 { r.normalize() } else { Quat::IDENTITY };
    Mat4::from_scale_rotation_translation(numbers(&n["scale"], [1.0; 3]).into(), r, numbers(&n["translation"], [0.0; 3]).into())
}

/// Einfache Werte aus `extras` (Custom Properties aus Blender).
fn extras(v: &Value) -> Vec<(String, &'static str, String)> {
    let Some(map) = v.as_object() else { return Vec::new() };
    map.iter()
        .filter_map(|(k, v)| {
            let (kind, value) = match v {
                Value::Bool(b) => ("boolean", b.to_string()),
                Value::Number(n) if n.is_f64() => ("float", n.to_string()),
                Value::Number(n) => ("integer", n.to_string()),
                Value::String(s) => ("string", s.clone()),
                _ => return None,
            };
            Some((k.clone(), kind, value))
        })
        .collect()
}
