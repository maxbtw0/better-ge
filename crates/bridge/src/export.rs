//! Export: ausgewählte Teilbäume (oder die ganze Szene) → Austauschpaket + [`Session`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use glam::Mat4;
use scene::attributes::{self, FieldKind, FieldValue};
use scene::{MapDocument, Material, NodeId, NodeKind};
use serde_json::json;

use crate::display::{BlenderMesh, Display};
use crate::package::*;
use crate::session::{MeshBase, NodeBase, Session};
use crate::BridgeError;

/// Attribute, die die Struktur beschreiben und eigens übertragen werden.
pub const STRUCTURAL: &[&str] = &["name", "nodeId", "translation", "rotation", "scale", "shapeId", "materialIds", "skinBindNodeIds"];

pub fn node_uid(n: NodeId) -> String {
    format!("n{}", n.index())
}

pub fn proxy_uid(n: NodeId) -> String {
    format!("p{}", n.index())
}

pub fn mesh_uid(shape_id: u32) -> String {
    format!("s{shape_id}")
}

pub fn material_uid(material_id: u32) -> String {
    format!("m{material_id}")
}

/// Typ und JSON-Wert eines Feldwerts.
pub fn field_json(spec: &scene::FieldSpec, v: &FieldValue) -> Option<(String, serde_json::Value)> {
    let int = matches!(spec.kind, FieldKind::Num { int: true, .. } | FieldKind::NumAlways { int: true, .. });
    Some(match v {
        FieldValue::Bool(b) => ("bool".into(), json!(b)),
        FieldValue::Num(x) if int => ("int".into(), json!(x.round() as i64)),
        FieldValue::Num(x) => ("float".into(), json!(x)),
        FieldValue::Hex(h) => ("hex".into(), json!(attributes::fmt_hex(*h))),
        FieldValue::Text(t) if matches!(spec.kind, FieldKind::Choice { .. }) => ("choice".into(), json!(t)),
        FieldValue::Text(t) => ("text".into(), json!(t)),
        FieldValue::Color(c) => ("color".into(), json!(c)),
        FieldValue::Unset => return None,
    })
}

/// Typisierte Attribute eines Nodes (alle Rohattribute außer [`STRUCTURAL`] und alle Schemafelder mit Standardwert).
pub fn typed_attrs(map: &MapDocument, n: NodeId) -> (Vec<AttrOut>, Vec<(String, String)>) {
    let kind = map.kind(n);
    let raw: Vec<(String, String)> = map.attrs(n).into_iter().filter(|(k, _)| !STRUCTURAL.contains(&k.as_str())).collect();
    let mut out = Vec::new();
    for (k, v) in &raw {
        let typed = attributes::field(k)
            .filter(|s| s.applies.matches(kind))
            .and_then(|s| field_json(s, &s.parse(Some(v))));
        let (kind, value) = typed.unwrap_or_else(|| match v.as_str() {
            "true" => ("bool".into(), json!(true)),
            "false" => ("bool".into(), json!(false)),
            _ => ("text".into(), json!(v)),
        });
        out.push(AttrOut { name: k.clone(), kind, value });
    }
    for spec in attributes::FIELDS.iter().filter(|s| s.applies.matches(kind)) {
        if raw.iter().any(|(k, _)| k == spec.name) {
            continue;
        }
        if let Some((kind, value)) = field_json(spec, &spec.parse(None)) {
            out.push(AttrOut { name: spec.name.into(), kind, value });
        }
    }
    (out, raw)
}

/// Slot-Name je materialId: der häufigste nicht leere Material-Slot-Name der Subsets, die das Material benutzen
/// (bei Gleichstand der alphabetisch erste).
pub fn material_slot_names(map: &MapDocument) -> HashMap<u32, String> {
    let mut counts: HashMap<u32, HashMap<&str, usize>> = HashMap::new();
    for &n in map.nodes() {
        if map.kind(n) != NodeKind::Shape {
            continue;
        }
        let Some(id) = map.attr(n, "shapeId").and_then(|s| s.trim().parse::<u32>().ok()) else { continue };
        let Some(slots) = map.shape_entity(id).and_then(|e| e.as_mesh()).and_then(|m| m.material_slots.as_ref()) else { continue };
        if slots.iter().all(String::is_empty) {
            continue;
        }
        let Some(ids) = map.attr(n, "materialIds") else { continue };
        for (i, mid) in ids.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter_map(|v| v.trim().parse::<u32>().ok()).enumerate() {
            if let Some(s) = slots.get(i).filter(|s| !s.is_empty()) {
                *counts.entry(mid).or_default().entry(s.as_str()).or_default() += 1;
            }
        }
    }
    counts
        .into_iter()
        .filter_map(|(mid, c)| c.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0))).map(|(s, _)| (mid, s.to_string())))
        .collect()
}

/// Zustand eines Materials (`slots`: [`material_slot_names`]).
pub fn material_out(map: &MapDocument, m: &Material, used: bool, slots: &HashMap<u32, String>) -> MaterialOut {
    let file = |id: u32| map.file(id);
    let tex = |slot: &str, id: u32| {
        let f = file(id);
        TextureOut {
            slot: slot.into(),
            filename: f.map(|f| f.filename.clone()).unwrap_or_default(),
            path: f
                .and_then(|f| assets::resolve_texture_path(&f.path))
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default(),
        }
    };
    MaterialOut {
        uid: material_uid(m.material_id),
        material_id: m.material_id,
        name: m.name.clone(),
        used,
        shader: m.custom_shader_file.and_then(file).map(|f| f.filename.clone()),
        variation: m.custom_shader_variation.clone(),
        params: m.custom_parameters.clone(),
        textures: m.textures.iter().filter(|t| t.slot != "Custommap").map(|t| tex(&t.slot, t.file_id)).collect(),
        custom_maps: m.custom_maps.iter().map(|c| tex(&c.name, c.file_id)).collect(),
        attrs: map
            .attrs(m.node)
            .into_iter()
            .filter(|(k, _)| !matches!(k.as_str(), "name" | "materialId" | "customShaderId" | "customShaderVariation"))
            .collect(),
        slot_name: slots.get(&m.material_id).cloned().unwrap_or_default(),
    }
}

fn shader_out(filename: &str, path: &Path) -> Option<ShaderOut> {
    let x = assets::shader_xml::ShaderXml::load(path).ok()?;
    Some(ShaderOut {
        filename: filename.into(),
        params: x
            .parameters
            .iter()
            .map(|p| ShaderParamOut {
                name: p.name.clone(),
                group: p.group.clone(),
                comps: p.kind.components() as u32,
                default: p.default_floats(),
                min: p.min_value.clone(),
                max: p.max_value.clone(),
                description: p.description.clone(),
            })
            .collect(),
        textures: x
            .textures
            .iter()
            .map(|t| ShaderTextureOut { name: t.name.clone(), group: t.group.clone(), default: t.default_filename.clone() })
            .collect(),
        variations: x.variations.iter().map(|v| ShaderVariationOut { name: v.name.clone(), groups: v.groups.clone() }).collect(),
    })
}

fn schema() -> Vec<FieldOut> {
    use scene::attributes::{Applies, Tab};
    attributes::FIELDS
        .iter()
        .map(|f| {
            let (kind, default, options) = match f.kind {
                FieldKind::Bool { default, .. } => ("bool", json!(default), vec![]),
                FieldKind::Num { default, int } => (if int { "int" } else { "float" }, json!(default), vec![]),
                FieldKind::NumAlways { default, int } => (if int { "int" } else { "float" }, json!(default), vec![]),
                FieldKind::Hex => ("hex", json!(null), vec![]),
                FieldKind::HexDefault { default } => ("hex", json!(default), vec![]),
                FieldKind::Text => ("text", json!(null), vec![]),
                FieldKind::Choice { options, default } => ("choice", json!(default), options.iter().map(|s| s.to_string()).collect()),
                FieldKind::Color { default } => ("color", json!(default), vec![]),
            };
            FieldOut {
                name: f.name.into(),
                label: f.label.into(),
                tab: match f.tab {
                    Tab::Transform => "Transform",
                    Tab::Shape => "Form",
                    Tab::Light => "Licht",
                    Tab::Visibility => "Sichtbarkeit",
                    Tab::RigidBody => "Rigid Body",
                }
                .into(),
                kind: kind.into(),
                default,
                options,
                applies: match f.applies {
                    Applies::Any => "Any",
                    Applies::Shape => "Shape",
                    Applies::Group => "Group",
                    Applies::Light => "Light",
                }
                .into(),
            }
        })
        .collect()
}

fn mat_cols(m: &Mat4) -> [f32; 16] {
    m.to_cols_array()
}

/// Benutzerattribute eines Nodes (Name, Typ, Wert).
pub fn user_attrs(map: &MapDocument, n: NodeId) -> Vec<(String, String, String)> {
    map.user_attributes(n).into_iter().map(|a| (a.name, a.kind, a.value)).collect()
}

pub fn shape_id_of(map: &MapDocument, n: NodeId) -> Option<u32> {
    map.attr(n, "shapeId").and_then(|s| s.trim().parse().ok())
}

/// `cubic`/`linear`.
pub fn spline_kind_name(k: shapes::SplineKind) -> &'static str {
    match k {
        shapes::SplineKind::Cubic => "cubic",
        shapes::SplineKind::Linear => "linear",
    }
}

/// `skinBindNodeIds` eines Nodes, aufgelöst.
pub fn skin_bones(map: &MapDocument, n: NodeId) -> Vec<Option<NodeId>> {
    map.attr(n, "skinBindNodeIds")
        .map(|s| s.split_ascii_whitespace().map(|v| v.parse().ok().and_then(|id| map.find_by_node_id(id))).collect())
        .unwrap_or_default()
}

/// Bind-Matrizen der Bones im Shape-Raum (`Shape⁻¹ · Bone`, unauflösbar = Einheit).
pub fn bone_matrices(map: &MapDocument, shape_node: NodeId, bones: &[Option<NodeId>]) -> Vec<Mat4> {
    let inv = map.world_matrix(shape_node).unwrap_or(Mat4::IDENTITY).inverse();
    bones.iter().map(|b| b.and_then(|b| map.world_matrix(b)).map_or(Mat4::IDENTITY, |w| inv * w)).collect()
}

/// Exportiert `roots` (leer = ganze Szene) nach `dir` und liefert die Sitzung.
pub fn export(map: &MapDocument, roots: &[NodeId], dir: &Path, session_id: &str) -> Result<(Session, Manifest), BridgeError> {
    std::fs::create_dir_all(dir.join("return")).map_err(|e| BridgeError::io(dir, e))?;
    // Wurzeln: gültig, nicht in einer anderen Wurzel enthalten, in Szenenreihenfolge
    let mut roots: Vec<NodeId> = if roots.is_empty() { map.roots() } else { roots.iter().copied().filter(|&n| map.is_node(n)).collect() };
    roots.sort_by_key(|&n| map.scene_position(n));
    roots.dedup();
    let all: HashSet<NodeId> = roots.iter().copied().collect();
    roots.retain(|&r| !std::iter::successors(map.parent(r), |&p| map.parent(p)).any(|a| all.contains(&a)));
    if roots.is_empty() {
        return Err(BridgeError::Nothing);
    }
    let mut order: Vec<NodeId> = Vec::new();
    for &r in &roots {
        order.extend_from_slice(map.subtree(r));
    }
    let in_set: HashSet<NodeId> = order.iter().copied().collect();

    // Proxies: Eltern der Wurzeln und Bones außerhalb der Auswahl
    let mut proxies: Vec<NodeId> = Vec::new();
    let add_proxy = |n: NodeId, proxies: &mut Vec<NodeId>| {
        if !in_set.contains(&n) && !proxies.contains(&n) {
            proxies.push(n);
        }
    };
    for &r in &roots {
        if let Some(p) = map.parent(r) {
            add_proxy(p, &mut proxies);
        }
    }
    for &n in &order {
        if map.kind(n) == NodeKind::Shape {
            for b in skin_bones(map, n).into_iter().flatten() {
                add_proxy(b, &mut proxies);
            }
        }
    }
    let uid_of = |n: NodeId| if in_set.contains(&n) { Some(node_uid(n)) } else if proxies.contains(&n) { Some(proxy_uid(n)) } else { None };

    let mut session = Session { id: session_id.into(), dir: dir.to_path_buf(), map_path: map.path().map(Path::to_path_buf), ..Default::default() };
    let mut man = Manifest {
        format: FORMAT,
        session: session_id.into(),
        map_path: map.path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        map_name: map.path().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Unbenannt".into()),
        return_dir: session.return_dir().to_string_lossy().replace('\\', "/"),
        data_dir: map.path_config().data_dir.to_string_lossy().replace('\\', "/"),
        map_dir: map.base_dir().to_string_lossy().replace('\\', "/"),
        schema: schema(),
        ..Default::default()
    };

    for &p in &proxies {
        let t = scene::Transform::from_matrix(&map.world_matrix(p).unwrap_or(Mat4::IDENTITY));
        let uid = proxy_uid(p);
        session.proxies.insert(uid.clone(), p);
        man.nodes.push(NodeOut {
            uid,
            tag: map.tag(p).into(),
            name: map.name(p),
            parent: None,
            proxy: true,
            translation: t.translation.to_array(),
            rotation: t.rotation_deg.to_array(),
            scale: t.scale.to_array(),
            ..Default::default()
        });
    }

    let mut used_materials: HashSet<u32> = HashSet::new();
    for &n in &order {
        let t = map.local_transform(n);
        let (attrs, raw) = typed_attrs(map, n);
        let parent = map.parent(n).and_then(uid_of);
        let materials: Vec<u32> = map
            .attr(n, "materialIds")
            .map(|s| s.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter_map(|v| v.trim().parse().ok()).collect())
            .unwrap_or_default();
        used_materials.extend(&materials);
        let mut mesh = None;
        let mut curve = None;
        let shape_id = shape_id_of(map, n);
        if let Some(s) = map.spline(n).filter(|s| !s.points.is_empty() && s.points.iter().flatten().all(|v| v.is_finite())) {
            let uid = mesh_uid(s.id);
            if !session.curves.contains_key(&uid) {
                man.curves.push(CurveOut {
                    uid: uid.clone(),
                    shape_id: s.id,
                    name: s.name.clone(),
                    kind: spline_kind_name(s.kind).into(),
                    closed: s.is_closed(),
                    points: s.points.clone(),
                });
                session.curves.insert(uid.clone(), s.clone());
            }
            curve = Some(uid);
        }
        if map.kind(n) == NodeKind::Shape {
            if let Some(id) = shape_id {
                if let Some(m) = map.shape_entity(id).and_then(|e| e.as_mesh()) {
                    let uid = mesh_uid(id);
                    if !session.meshes.contains_key(&uid) {
                        let bones = skin_bones(map, n);
                        let mats = bone_matrices(map, n, &bones);
                        let display = Display::new(m, &mats);
                        let bm = BlenderMesh::new(&display);
                        let w = bm.write(&display);
                        let file = format!("mesh_{id}.bin");
                        std::fs::write(dir.join(&file), &w.bytes).map_err(|e| BridgeError::io(&dir.join(&file), e))?;
                        man.meshes.push(MeshOut {
                            uid: uid.clone(),
                            shape_id: id,
                            name: m.name.clone(),
                            file,
                            num_verts: bm.verts.len() as u32,
                            num_tris: bm.tris.len() as u32,
                            num_subsets: m.subsets.len() as u32,
                            uv_sets: m.num_uv_sets() as u32,
                            has_normals: m.normals.is_some(),
                            has_color: m.colors.is_some(),
                            has_generic: m.generic.is_some(),
                            skin: display.mode.name().into(),
                            bones: bones
                                .iter()
                                .zip(&mats)
                                .map(|(b, mat)| BoneOut {
                                    node: b.and_then(uid_of),
                                    name: b.map(|b| map.name(b)).unwrap_or_default(),
                                    matrix: mat_cols(mat),
                                })
                                .collect(),
                            sections: w.sections,
                        });
                        session.meshes.insert(uid.clone(), MeshBase { uid: uid.clone(), shape_id: id, mesh: m.clone(), display, bones, owner: n });
                    }
                    mesh = Some(uid);
                }
            }
        }
        let uid = node_uid(n);
        let user = user_attrs(map, n);
        man.nodes.push(NodeOut {
            uid: uid.clone(),
            tag: map.tag(n).into(),
            name: map.name(n),
            parent: parent.clone(),
            proxy: false,
            translation: t.translation.to_array(),
            rotation: t.rotation_deg.to_array(),
            scale: t.scale.to_array(),
            attrs,
            mesh: mesh.clone(),
            curve: curve.clone(),
            materials: materials.iter().map(|&m| material_uid(m)).collect(),
            user_attrs: user.clone(),
        });
        session.node_index.insert(uid.clone(), session.nodes.len());
        session.nodes.push(NodeBase {
            uid,
            node: n,
            tag: map.tag(n).into(),
            name: map.name(n),
            parent,
            transform: t,
            attrs: raw,
            mesh,
            curve,
            shape_id,
            materials,
            user_attrs: user,
        });
    }

    let slots = material_slot_names(map);
    for m in map.materials() {
        let out = material_out(map, m, used_materials.contains(&m.material_id), &slots);
        session.materials.insert(out.uid.clone(), out.clone());
        man.materials.push(out);
    }

    // Shader: alle aus $data/shaders und alle von Materialien benutzten
    let mut shader_files: Vec<(String, PathBuf)> = Vec::new();
    let data_shaders = map.path_config().data_dir.join("shaders");
    if let Ok(rd) = std::fs::read_dir(&data_shaders) {
        let mut names: Vec<String> = rd
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.to_ascii_lowercase().ends_with(".xml"))
            .collect();
        names.sort();
        for n in names {
            shader_files.push((format!("$data/shaders/{n}"), data_shaders.join(&n)));
        }
    }
    let mut seen: HashMap<String, ()> = shader_files.iter().map(|(f, _)| (f.to_ascii_lowercase(), ())).collect();
    for m in &man.materials {
        if let Some(f) = &m.shader {
            if seen.insert(f.to_ascii_lowercase(), ()).is_none() {
                shader_files.push((f.clone(), map.resolve_path(f)));
            }
        }
    }
    man.shaders = shader_files.iter().filter_map(|(f, p)| shader_out(f, p)).collect();

    write_json(&dir.join("manifest.json"), &man)?;
    Ok((session, man))
}
