//! Rückweg: Rückpaket lesen, mit der Baseline vergleichen ([`Plan`]) und als **ein** Undo-Schritt anwenden.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use glam::{Mat4, Vec3};
use scene::attributes::{self, FieldKind, FieldValue};
use scene::math::fmt_g;
use scene::{Command, MapDocument, NodeId, NodeKind, Transform};
use serde_json::Value;

use crate::display::{normalize_skin, NO_SKIN};
use crate::export::{bone_matrices, material_out, material_slot_names, mesh_uid, STRUCTURAL};
use crate::merge::{self, MergeInput, Returned};
use crate::package::*;
use crate::session::{NodeBase, Session};
use crate::BridgeError;

/// Ein gelesenes Rückpaket.
pub struct ReturnPackage {
    pub man: ReturnManifest,
    pub meshes: HashMap<String, RawMesh>,
}

/// Mesh aus dem Rückpaket (noch ohne Bone-Zuordnung).
pub struct RawMesh {
    pub info: MeshIn,
    pub ret: Returned,
    /// Je Blender-Vertex: (Gruppenindex, Gewicht).
    pub groups: Vec<Vec<(u32, f32)>>,
}

pub fn read_return(dir: &Path) -> Result<ReturnPackage, BridgeError> {
    let man: ReturnManifest = read_json(&dir.join("manifest.json"))?;
    if man.format != FORMAT {
        return Err(BridgeError::Package(format!("Rückpaket-Format {} (erwartet {FORMAT})", man.format)));
    }
    let mut meshes = HashMap::new();
    for info in &man.meshes {
        let path = dir.join(&info.file);
        let bytes = std::fs::read(&path).map_err(|e| BridgeError::io(&path, e))?;
        let r = BinReader { bytes: &bytes, sections: &info.sections };
        let verts = BinReader::require(r.f32s::<3>("verts")?, "verts")?;
        let corner_vert: Vec<u32> = BinReader::require(r.i32_1("corner_vert")?, "corner_vert")?.into_iter().map(|v| v.max(0) as u32).collect();
        let nc = corner_vert.len();
        if nc != info.num_tris as usize * 3 || corner_vert.iter().any(|&v| v as usize >= verts.len()) {
            return Err(BridgeError::Package(format!("Mesh {}: Ecken passen nicht zu Dreiecken/Vertices", info.name)));
        }
        let check = |n: usize, name: &str| {
            if n != nc {
                Err(BridgeError::Package(format!("Mesh {}: Puffer {name} hat {n} statt {nc} Einträge", info.name)))
            } else {
                Ok(())
            }
        };
        let vid = r.i32_1("corner_vid")?.unwrap_or_else(|| vec![0; nc]);
        check(vid.len(), "corner_vid")?;
        let corner_normal = r.f32s::<3>("corner_normal")?;
        if let Some(n) = &corner_normal {
            check(n.len(), "corner_normal")?;
        }
        let mut corner_uv: [Option<Vec<[f32; 2]>>; 4] = Default::default();
        let mut free = 0;
        for (i, name) in info.uv_names.iter().enumerate() {
            let Some(uv) = r.f32s::<2>(&format!("corner_uv{i}"))? else { continue };
            check(uv.len(), "corner_uv")?;
            // UV0…UV3 nach Namen, andere Namen auf freie Plätze
            let slot = name.strip_prefix("UV").and_then(|s| s.parse::<usize>().ok()).filter(|&k| k < 4 && corner_uv[k].is_none());
            let slot = slot.or_else(|| {
                while free < 4 && corner_uv[free].is_some() {
                    free += 1;
                }
                (free < 4).then_some(free)
            });
            if let Some(k) = slot {
                corner_uv[k] = Some(uv);
            }
        }
        let corner_color = r.f32s::<4>("corner_color")?;
        if let Some(c) = &corner_color {
            check(c.len(), "corner_color")?;
        }
        let corner_generic = r.f32_1("corner_generic")?;
        if let Some(g) = &corner_generic {
            check(g.len(), "corner_generic")?;
        }
        let tri_slot: Vec<u32> = BinReader::require(r.i32_1("tri_slot")?, "tri_slot")?.into_iter().map(|v| v.max(0) as u32).collect();
        if tri_slot.len() != info.num_tris as usize {
            return Err(BridgeError::Package(format!("Mesh {}: tri_slot passt nicht", info.name)));
        }
        let mut groups = vec![Vec::new(); verts.len()];
        if let (Some(count), Some(gi), Some(gw)) = (r.i32_1("vg_count")?, r.i32_1("vg_group")?, r.f32_1("vg_weight")?) {
            let mut k = 0;
            for (v, &c) in count.iter().enumerate().take(verts.len()) {
                for _ in 0..c.max(0) {
                    if let (Some(&g), Some(&w)) = (gi.get(k), gw.get(k)) {
                        groups[v].push((g.max(0) as u32, w));
                    }
                    k += 1;
                }
            }
        }
        let ret = Returned {
            verts,
            vert_skin: Vec::new(),
            corner_vert,
            corner_claim: vid.into_iter().map(|v| (v > 0).then(|| v as u32 - 1)).collect(),
            corner_normal,
            corner_uv,
            corner_color,
            corner_generic,
            tri_slot,
            skin_known: false,
        };
        meshes.insert(info.uid.clone(), RawMesh { info: info.clone(), ret, groups });
    }
    Ok(ReturnPackage { man, meshes })
}

// ---------------------------------------------------------------------------------------------
// Plan
// ---------------------------------------------------------------------------------------------

/// Eltern-Bezug für neue/verschobene Nodes.
#[derive(Clone, Debug, PartialEq)]
pub enum ParentRef {
    Scene,
    Node(NodeId),
    /// In diesem Plan neu angelegt (uid).
    Created(String),
}

#[derive(Clone, Debug)]
enum Op {
    NewMaterial { uid: String, id: u32, name: String, attrs: Vec<(String, String)>, cmds: Vec<MatCmd> },
    Material { id: u32, cmd: MatCmd },
    Mesh { shape_id: u32, mesh: Box<shapes::Mesh> },
    Create { uid: String, parent: ParentRef, tag: String, attrs: Vec<(String, String)> },
    Move { node: NodeId, parent: ParentRef },
    Node(Command),
    Delete { index: usize },
}

/// Material-Befehl ohne Element-Id (die steht erst beim Anwenden fest).
#[derive(Clone, Debug)]
enum MatCmd {
    Attr(String, Option<String>),
    Shader(Option<String>),
    Param(String, Option<String>),
    Texture(String, Option<String>),
    CustomMap(String, Option<String>),
}

/// Eine Zeile der Änderungsliste.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanLine {
    pub text: String,
    /// Wert wurde seit dem Export auch in Better GE geändert (wird überschrieben).
    pub conflict: bool,
}

/// Löschung, die im Dialog abgewählt werden kann.
#[derive(Clone, Debug)]
pub struct Deletion {
    pub uid: String,
    pub node: NodeId,
    pub label: String,
    pub enabled: bool,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub seq: u64,
    /// `MapDocument::revision` beim Planen (Anwenden verlangt denselben Stand).
    pub revision: u64,
    pub lines: Vec<PlanLine>,
    pub warnings: Vec<String>,
    pub deletions: Vec<Deletion>,
    ops: Vec<Op>,
    new_materials: Vec<(String, u32)>,
    new_meshes: Vec<(String, u32)>,
    /// Neue Materialien nach dem Anwenden mit gleichen zusammenfassen ([`ReturnManifest::merge_materials`]).
    pub merge_materials: bool,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Anzahl der Änderungen (ohne abgewählte Löschungen).
    pub fn len(&self) -> usize {
        self.ops
            .iter()
            .filter(|o| match o {
                Op::Delete { index } => self.deletions[*index].enabled,
                _ => true,
            })
            .count()
    }
}

fn parse_list(s: &str) -> Vec<u32> {
    s.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter_map(|v| v.trim().parse().ok()).collect()
}

fn fmt_list(v: &[u32]) -> String {
    v.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

fn fmt_floats(v: &[f64]) -> String {
    v.iter().map(|&f| fmt_g(f as f32)).collect::<Vec<_>>().join(" ")
}

fn floats_eq(a: &[f64], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| ((*x as f32) - y).abs() <= 1e-6 * y.abs().max(1.0))
}

/// Feldwert aus einem JSON-Wert von Blender.
fn field_from_json(spec: &scene::FieldSpec, v: &Value) -> Option<FieldValue> {
    Some(match spec.kind {
        FieldKind::Bool { .. } => FieldValue::Bool(v.as_bool()?),
        FieldKind::Num { .. } | FieldKind::NumAlways { .. } => FieldValue::Num(v.as_f64()?),
        FieldKind::Hex | FieldKind::HexDefault { .. } => match v {
            Value::String(s) if s.trim().is_empty() => FieldValue::Unset,
            Value::String(s) => FieldValue::Hex(attributes::parse_hex(s)?),
            Value::Number(n) => FieldValue::Hex(n.as_u64()? as u32),
            _ => return None,
        },
        FieldKind::Text | FieldKind::Choice { .. } => FieldValue::Text(v.as_str()?.to_string()),
        FieldKind::Color { .. } => {
            let a = v.as_array()?;
            if a.len() < 3 {
                return None;
            }
            FieldValue::Color([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?])
        }
    })
}

fn field_eq(a: &FieldValue, b: &FieldValue) -> bool {
    match (a, b) {
        (FieldValue::Num(x), FieldValue::Num(y)) => fmt_g(*x as f32) == fmt_g(*y as f32),
        (FieldValue::Color(x), FieldValue::Color(y)) => x.iter().zip(y).all(|(p, q)| fmt_g(*p as f32) == fmt_g(*q as f32)),
        _ => a == b,
    }
}

/// Text eines unbekannten Attributs aus einem JSON-Wert.
fn raw_from_json(v: &Value) -> Option<String> {
    Some(match v {
        Value::Bool(b) => b.to_string(),
        Value::String(s) => s.clone(),
        Value::Number(n) => fmt_g(n.as_f64()? as f32),
        Value::Array(a) => a.iter().map(|x| x.as_f64().map(|f| fmt_g(f as f32))).collect::<Option<Vec<_>>>()?.join(" "),
        _ => return None,
    })
}

fn mat_close(a: &Mat4, b: &Mat4) -> bool {
    let s = b.w_axis.truncate().abs().max_element().max(1.0);
    a.to_cols_array().iter().zip(b.to_cols_array()).all(|(x, y)| (x - y).abs() <= 1e-4 * s)
}

/// Neue Transformation: Komponenten, die zum Original passen, behalten dessen Wert.
fn merged_transform(base: &Transform, o: &ObjectIn) -> Transform {
    let pick = |b: Vec3, n: [f32; 3], tol: f32| {
        let n = Vec3::from(n);
        Vec3::from_array(std::array::from_fn(|k| if (b[k] - n[k]).abs() <= tol * b[k].abs().max(1.0) { b[k] } else { n[k] }))
    };
    Transform {
        translation: pick(base.translation, o.translation, 1e-5),
        rotation_deg: pick(base.rotation_deg, o.rotation, 1e-4),
        scale: pick(base.scale, o.scale, 1e-5),
    }
}

/// Dateiname wie in der i3d (absolute Pfade aus Blender → `$data/…` bzw. relativ).
fn i3d_filename(map: &MapDocument, f: &str) -> String {
    let p = Path::new(f);
    if p.is_absolute() {
        map.path_config().to_i3d_filename(&map.base_dir(), p)
    } else {
        f.replace('\\', "/")
    }
}

fn same_file(a: &str, b: &str) -> bool {
    a.replace('\\', "/").eq_ignore_ascii_case(&b.replace('\\', "/"))
}

/// Setzt Material-Slot-Namen: bestehende Subsets (`origin` = `Some`) bekommen den in Blender geänderten Namen
/// ihres Materials (`changes`), neue Subsets den Slot-Namen ihres Materials (`slot_of`). Liefert, ob sich etwas
/// geändert hat. Ohne Slot-Liste (Shapes-Version < 9) nichts.
fn apply_slot_names(
    mesh: &mut shapes::Mesh,
    origin: &[Option<usize>],
    materials: &[u32],
    changes: &HashMap<u32, String>,
    slot_of: &HashMap<u32, String>,
) -> bool {
    let n = mesh.subsets.len();
    let Some(names) = mesh.material_slots.as_mut() else { return false };
    names.resize(n, String::new());
    let mut changed = false;
    for (i, name) in names.iter_mut().enumerate() {
        let Some(&mat) = materials.get(i) else { continue };
        let want = match origin.get(i).copied().flatten() {
            Some(_) => changes.get(&mat),
            None => slot_of.get(&mat).or(changes.get(&mat)),
        };
        if let Some(w) = want.filter(|w| *w != name) {
            *name = w.clone();
            changed = true;
        }
    }
    changed
}

/// Material-Unterschiede (Blender ↔ Stand `base`).
fn material_cmds(map: &MapDocument, base: &MaterialOut, m: &MaterialIn) -> Vec<(MatCmd, String)> {
    let mut out = Vec::new();
    if m.name != base.name && !m.name.is_empty() {
        out.push((MatCmd::Attr("name".into(), Some(m.name.clone())), format!("Name → {}", m.name)));
    }
    if !m.giants {
        return out;
    }
    let shader = m.shader.as_deref().filter(|s| !s.is_empty()).map(|s| i3d_filename(map, s));
    if !match (&shader, &base.shader) {
        (Some(a), Some(b)) => same_file(a, b),
        (None, None) => true,
        _ => false,
    } {
        out.push((MatCmd::Shader(shader.clone()), format!("Shader → {}", shader.as_deref().unwrap_or("keiner"))));
    }
    let var = m.variation.clone().filter(|v| !v.is_empty());
    if var != base.variation {
        out.push((MatCmd::Attr("customShaderVariation".into(), var.clone()), format!("Variation → {}", var.as_deref().unwrap_or("keine"))));
    }
    for (name, vals) in &m.params {
        let old = base.params.iter().find(|p| &p.0 == name).map(|p| assets::shader_xml::parse_floats(&p.1));
        if old.as_deref().is_some_and(|o| floats_eq(vals, o)) {
            continue;
        }
        let v = fmt_floats(vals);
        out.push((MatCmd::Param(name.clone(), Some(v.clone())), format!("{name} = {v}")));
    }
    for (name, _) in &base.params {
        if !m.params.iter().any(|p| &p.0 == name) {
            out.push((MatCmd::Param(name.clone(), None), format!("{name} zurückgesetzt")));
        }
    }
    let tex_diff = |new: &[(String, String)], old: &[TextureOut], custom: bool, out: &mut Vec<(MatCmd, String)>| {
        for (slot, f) in new {
            let f = i3d_filename(map, f);
            let same = old.iter().any(|t| &t.slot == slot && same_file(&t.filename, &f));
            if same {
                continue;
            }
            let cmd = if f.is_empty() {
                if !old.iter().any(|t| &t.slot == slot) {
                    continue;
                }
                if custom { MatCmd::CustomMap(slot.clone(), None) } else { MatCmd::Texture(slot.clone(), None) }
            } else if custom {
                MatCmd::CustomMap(slot.clone(), Some(f.clone()))
            } else {
                MatCmd::Texture(slot.clone(), Some(f.clone()))
            };
            out.push((cmd, format!("{slot} → {}", if f.is_empty() { "entfernt" } else { &f })));
        }
        for t in old {
            if !new.iter().any(|(s, _)| s == &t.slot) {
                let cmd = if custom { MatCmd::CustomMap(t.slot.clone(), None) } else { MatCmd::Texture(t.slot.clone(), None) };
                out.push((cmd, format!("{} entfernt", t.slot)));
            }
        }
    };
    tex_diff(&m.textures, &base.textures, false, &mut out);
    tex_diff(&m.custom_maps, &base.custom_maps, true, &mut out);
    for (k, v) in &m.attrs {
        if base.attrs.iter().any(|(bk, bv)| bk == k && bv == v) {
            continue;
        }
        out.push((MatCmd::Attr(k.clone(), Some(v.clone())), format!("{k} = {v}")));
    }
    out
}

struct Ctx<'a> {
    map: &'a MapDocument,
    session: &'a Session,
    /// Material-uid → Id (bestehend, früher angelegt oder neu vergeben).
    mat_ids: HashMap<String, u32>,
    default_material: Option<u32>,
}

impl Ctx<'_> {
    /// Node einer uid (bestehend, Proxy, früher angelegt).
    fn node_of(&self, uid: &str) -> Option<NodeId> {
        self.session
            .node(uid)
            .map(|b| b.node)
            .or_else(|| self.session.proxies.get(uid).copied())
            .or_else(|| self.session.created_nodes.get(uid).copied())
            .filter(|&n| self.map.is_node(n))
    }
}

/// Vergleicht ein Rückpaket mit der Sitzung.
pub fn plan(map: &MapDocument, session: &Session, pkg: &ReturnPackage) -> Result<Plan, BridgeError> {
    if pkg.man.session != session.id {
        return Err(BridgeError::Package(format!("Rückpaket gehört zu Sitzung {}, aktiv ist {}", pkg.man.session, session.id)));
    }
    let mut lines = Vec::new();
    let mut warnings = Vec::new();
    let mut ops = Vec::new();
    let mut ctx = Ctx { map, session, mat_ids: HashMap::new(), default_material: None };

    // ---- Materialien
    let mut next_mat = map.materials().iter().map(|m| m.material_id).max().unwrap_or(0) + 1;
    let mut new_materials = Vec::new();
    let mut material_ops = Vec::new();
    let cur_slots = material_slot_names(map);
    // Slot-Namen: in Blender geändert (gilt für alle Subsets der übertragenen Meshes mit dem Material) bzw. für neue
    // Subsets (Slot-Name des Materials)
    let mut slot_changes: HashMap<u32, String> = HashMap::new();
    let mut slot_of: HashMap<u32, String> = HashMap::new();
    let slot_line = |name: &str, s: &str| {
        if s.is_empty() {
            format!("Material {name}: Slot-Name entfernt")
        } else {
            format!("Material {name}: Slot-Name → {s}")
        }
    };
    for m in &pkg.man.materials {
        if let Some(base) = session.materials.get(&m.uid) {
            let Some(cur) = map.material(base.material_id) else {
                warnings.push(format!("Material {} existiert nicht mehr", base.name));
                continue;
            };
            ctx.mat_ids.insert(m.uid.clone(), base.material_id);
            let conflict = material_out(map, cur, base.used, &cur_slots) != *base;
            for (cmd, text) in material_cmds(map, base, m) {
                lines.push(PlanLine { text: format!("Material {}: {text}", base.name), conflict });
                material_ops.push(Op::Material { id: base.material_id, cmd });
            }
            slot_of.insert(base.material_id, m.slot_name.clone().unwrap_or_else(|| base.slot_name.clone()));
            if let Some(s) = m.slot_name.as_ref().filter(|s| **s != base.slot_name) {
                // Zeile nur, solange die Map noch nicht so heißt (erneutes Senden); die Änderung gilt trotzdem für den Abgleich
                if cur_slots.get(&base.material_id).map_or("", String::as_str) != s {
                    lines.push(PlanLine { text: slot_line(&base.name, s), conflict });
                }
                slot_changes.insert(base.material_id, s.clone());
            }
        } else if let Some(&id) = session.created_materials.get(&m.uid).filter(|id| map.material(**id).is_some()) {
            ctx.mat_ids.insert(m.uid.clone(), id);
            let cur = material_out(map, map.material(id).unwrap(), true, &cur_slots);
            for (cmd, text) in material_cmds(map, &cur, m) {
                lines.push(PlanLine { text: format!("Material {}: {text}", cur.name), conflict: false });
                material_ops.push(Op::Material { id, cmd });
            }
            slot_of.insert(id, m.slot_name.clone().unwrap_or_else(|| cur.slot_name.clone()));
            if let Some(s) = m.slot_name.as_ref().filter(|s| **s != cur.slot_name) {
                lines.push(PlanLine { text: slot_line(&cur.name, s), conflict: false });
                slot_changes.insert(id, s.clone());
            }
        } else {
            let id = next_mat;
            next_mat += 1;
            ctx.mat_ids.insert(m.uid.clone(), id);
            slot_of.insert(id, m.slot_name.clone().unwrap_or_default());
            let base = MaterialOut::default();
            let mut attrs = m.attrs.clone();
            if !m.giants && !attrs.iter().any(|(k, _)| k == "diffuseColor") {
                attrs.push(("diffuseColor".into(), m.base_color.map(fmt_g).join(" ")));
            }
            let mut mm = m.clone();
            mm.attrs.clear();
            mm.name = String::new();
            let cmds = material_cmds(map, &base, &mm).into_iter().map(|c| c.0).collect();
            lines.push(PlanLine { text: format!("Neues Material {} (Id {id})", m.name), conflict: false });
            new_materials.push((m.uid.clone(), id));
            let name = if m.name.is_empty() { format!("material{id}") } else { m.name.clone() };
            ops.push(Op::NewMaterial { uid: m.uid.clone(), id, name, attrs, cmds });
        }
    }
    ops.extend(material_ops);
    // Standardmaterial für leere Slots
    let needs_default = pkg.man.objects.iter().any(|o| o.mesh.is_some() && (o.materials.is_empty() || o.materials.iter().any(|m| m.is_none())));
    if needs_default {
        let existing = map.materials().iter().find(|m| {
            m.name == scene::insert::DEFAULT_MATERIAL_NAME && m.diffuse_file.is_none() && m.custom_shader_file.is_none() && m.normal_file.is_none()
        });
        ctx.default_material = Some(match existing {
            Some(m) => m.material_id,
            None => {
                let id = next_mat;
                ops.insert(
                    0,
                    Op::NewMaterial {
                        uid: String::new(),
                        id,
                        name: scene::insert::DEFAULT_MATERIAL_NAME.into(),
                        attrs: vec![("diffuseColor".into(), "0.5 0.5 0.5 1".into())],
                        cmds: Vec::new(),
                    },
                );
                lines.push(PlanLine { text: format!("Neues Material {} (Id {id})", scene::insert::DEFAULT_MATERIAL_NAME), conflict: false });
                id
            }
        });
    }

    // ---- Objekte
    let objects: HashMap<&str, &ObjectIn> = pkg.man.objects.iter().map(|o| (o.uid.as_str(), o)).collect();
    let slot_ids = |ctx: &Ctx, o: &ObjectIn, fallback: &[u32]| -> Vec<u32> {
        let mut v: Vec<u32> = o
            .materials
            .iter()
            .enumerate()
            .map(|(i, m)| {
                m.as_ref()
                    .and_then(|u| ctx.mat_ids.get(u).copied())
                    .or_else(|| fallback.get(i).copied())
                    .or(ctx.default_material)
                    .unwrap_or(0)
            })
            .collect();
        if v.is_empty() {
            v.extend(fallback.first().copied().or(ctx.default_material));
        }
        v
    };

    // ---- Meshes
    let mut next_shape = map.next_shape_id();
    let mut shape_of_mesh: HashMap<String, u32> = HashMap::new();
    let mut new_meshes = Vec::new();
    let mut node_cmds: Vec<Op> = Vec::new();
    for (uid, raw) in &pkg.meshes {
        // Objekte mit diesem Mesh (bestehende zuerst)
        let mut users: Vec<&ObjectIn> = pkg.man.objects.iter().filter(|o| o.mesh.as_deref() == Some(uid)).collect();
        users.sort_by_key(|o| session.node(&o.uid).is_none());
        let Some(first) = users.first().copied() else { continue };
        if let Some(base) = session.meshes.get(uid) {
            shape_of_mesh.insert(uid.clone(), base.shape_id);
            let owner_obj = users.iter().find(|o| session.node(&o.uid).is_some_and(|b| b.node == base.owner)).copied().unwrap_or(first);
            let orig_materials: Vec<u32> = session.nodes.iter().find(|b| b.node == base.owner).map(|b| b.materials.clone()).unwrap_or_default();
            let slots = slot_ids(&ctx, owner_obj, &orig_materials);
            // Bones: Vertex-Gruppen → Index in skinBindNodeIds (neue Bones werden angehängt)
            let mut bones = base.bones.clone();
            let mut group_bone: Vec<Option<u16>> = Vec::new();
            for (name, buid) in &raw.info.groups {
                let node = buid.as_deref().and_then(|u| ctx.node_of(u)).or_else(|| {
                    session.nodes.iter().find(|b| &b.name == name).map(|b| b.node).or_else(|| {
                        session.proxies.values().copied().find(|&p| &map.name(p) == name)
                    })
                });
                group_bone.push(node.and_then(|n| {
                    let i = bones.iter().position(|b| *b == Some(n)).unwrap_or_else(|| {
                        bones.push(Some(n));
                        bones.len() - 1
                    });
                    (i < 256).then_some(i as u16)
                }));
            }
            let skinned = base.display.mode != crate::display::SkinMode::None;
            let mut ret = raw.ret.clone();
            ret.vert_skin = raw
                .groups
                .iter()
                .map(|g| {
                    let pairs: Vec<(u16, f32)> =
                        g.iter().filter_map(|&(gi, w)| group_bone.get(gi as usize).copied().flatten().map(|b| (b, w))).collect();
                    normalize_skin(&pairs)
                })
                .collect();
            ret.skin_known = skinned && ret.vert_skin.iter().any(|s| *s != NO_SKIN);
            if !ret.skin_known {
                bones.truncate(base.bones.len());
            }
            let mut bone_mats = base.display.bone_mats.clone();
            if bones.len() > bone_mats.len() {
                let extra = bone_matrices(map, base.owner, &bones[bone_mats.len()..]);
                bone_mats.extend(extra);
            }
            let res = merge::merge(
                &MergeInput { mesh: &base.mesh, display: &base.display, orig_materials: &orig_materials, slot_materials: &slots, bone_mats: &bone_mats },
                &ret,
            );
            warnings.extend(res.warnings.iter().cloned());
            let mut mesh = res.mesh.clone();
            let slots_changed = apply_slot_names(&mut mesh, &res.subset_origin, &res.materials, &slot_changes, &slot_of);
            let current = map.shape_entity(base.shape_id).and_then(|e| e.as_mesh());
            if (res.changed || slots_changed) && mesh != base.mesh && current != Some(&mesh) {
                let s = &res.stats;
                let mut parts = Vec::new();
                if slots_changed {
                    parts.push("Slot-Namen".to_string());
                }
                if s.moved_tris > 0 {
                    parts.push(format!("{} Dreiecke in neue Subsets (Material)", s.moved_tris));
                }
                if s.new_tris > 0 {
                    parts.push(format!("{} neue/geänderte Dreiecke", s.new_tris));
                }
                if s.removed_tris > s.moved_tris + s.new_tris {
                    parts.push(format!("{} Dreiecke entfernt", s.removed_tris - s.moved_tris - s.new_tris));
                }
                if s.updated_verts > 0 {
                    parts.push(format!("{} Vertices geändert", s.updated_verts));
                }
                if s.new_subsets > 0 {
                    parts.push(format!("{} neue Subsets", s.new_subsets));
                }
                if s.dropped_subsets > 0 {
                    parts.push(format!("{} Subsets entfallen", s.dropped_subsets));
                }
                if parts.is_empty() {
                    parts.push("Vertex-Daten geändert".into());
                }
                lines.push(PlanLine { text: format!("Mesh {} (shapeId {}): {}", base.mesh.name, base.shape_id, parts.join(", ")), conflict: false });
                ops.push(Op::Mesh { shape_id: base.shape_id, mesh: Box::new(mesh) });
            }
            // materialIds aller Nodes mit diesem Shape
            let new_count = res.subset_origin.iter().filter(|o| o.is_none()).count();
            for &n in map.nodes() {
                if map.kind(n) != NodeKind::Shape || map.attr(n, "shapeId").and_then(|s| s.trim().parse::<u32>().ok()) != Some(base.shape_id) {
                    continue;
                }
                let cur = map.attr(n, "materialIds").map(|s| parse_list(&s)).unwrap_or_default();
                let obj = users.iter().find(|o| session.node(&o.uid).is_some_and(|b| b.node == n));
                let own_slots = obj.map(|o| slot_ids(&ctx, o, &cur));
                let new: Vec<u32> = res
                    .subset_origin
                    .iter()
                    .enumerate()
                    .map(|(i, o)| match (o, &own_slots) {
                        (Some(s), Some(sl)) => sl.get(*s).copied().unwrap_or(res.materials[i]),
                        (Some(s), None) => cur.get(*s).or(cur.last()).copied().unwrap_or(res.materials[i]),
                        (None, _) => res.materials[i],
                    })
                    .collect();
                if new != cur {
                    let others = if obj.is_none() && new_count > 0 { " (weitere Instanz des Shapes)" } else { "" };
                    lines.push(PlanLine { text: format!("{}: materialIds {} → {}{others}", map.name(n), fmt_list(&cur), fmt_list(&new)), conflict: false });
                    node_cmds.push(Op::Node(Command::SetAttribute { node: n, name: "materialIds".into(), value: Some(fmt_list(&new)) }));
                }
                if bones.len() > base.bones.len() && map.attr(n, "skinBindNodeIds").is_some() {
                    let ids: Option<Vec<String>> = bones.iter().map(|b| b.and_then(|b| map.node_id_attr(b)).map(|v| v.to_string())).collect();
                    match ids {
                        Some(ids) => {
                            lines.push(PlanLine { text: format!("{}: {} neue Bones", map.name(n), bones.len() - base.bones.len()), conflict: false });
                            node_cmds.push(Op::Node(Command::SetAttribute { node: n, name: "skinBindNodeIds".into(), value: Some(ids.join(" ")) }));
                        }
                        None => warnings.push(format!("{}: Bones ohne nodeId, Gewichte nicht übernommen", map.name(n))),
                    }
                }
            }
        } else {
            let (id, existed) = match session.created_meshes.get(uid).filter(|id| map.shape_entity(**id).is_some()) {
                Some(&id) => (id, true),
                None => {
                    let id = next_shape;
                    next_shape += 1;
                    new_meshes.push((uid.clone(), id));
                    (id, false)
                }
            };
            shape_of_mesh.insert(uid.clone(), id);
            let slots = slot_ids(&ctx, first, &[]);
            let mut ret = raw.ret.clone();
            // Gewichte nur, wenn Gruppen auf Bones zeigen (neue Meshes: weighted)
            let group_node: Vec<Option<NodeId>> = raw.info.groups.iter().map(|(_, u)| u.as_deref().and_then(|u| ctx.node_of(u))).collect();
            let mut bones: Vec<NodeId> = Vec::new();
            ret.vert_skin = raw
                .groups
                .iter()
                .map(|g| {
                    let pairs: Vec<(u16, f32)> = g
                        .iter()
                        .filter_map(|&(gi, w)| {
                            let n = group_node.get(gi as usize).copied().flatten()?;
                            let i = bones.iter().position(|b| *b == n).unwrap_or_else(|| {
                                bones.push(n);
                                bones.len() - 1
                            });
                            (i < 256).then_some((i as u16, w))
                        })
                        .collect();
                    normalize_skin(&pairs)
                })
                .collect();
            ret.skin_known = ret.vert_skin.iter().any(|s| *s != NO_SKIN);
            let name = format!("{}Shape", raw.info.name);
            let (mut mesh, mats) = merge::build_new(&ret, &slots, &name, id, map.shapes_version(), ret.skin_known);
            let origin = vec![None; mats.len()];
            apply_slot_names(&mut mesh, &origin, &mats, &slot_changes, &slot_of);
            let unchanged = existed && map.shape_entity(id).and_then(|e| e.as_mesh()) == Some(&mesh);
            if !unchanged {
                lines.push(PlanLine {
                    text: format!("{} Mesh {name} (shapeId {id}, {} Dreiecke)", if existed { "Geändertes" } else { "Neues" }, mesh.num_triangles()),
                    conflict: false,
                });
                ops.push(Op::Mesh { shape_id: id, mesh: Box::new(mesh) });
            }
            if ret.skin_known {
                warnings.push(format!("{}: neues gewichtetes Mesh – Bind-Pose = aktuelle Lage der Bones", raw.info.name));
            }
        }
    }
    ops.extend(node_cmds);

    // ---- Nodes
    let mut creates = Vec::new();
    let mut moves = Vec::new();
    let mut cmds = Vec::new();
    let present: HashSet<&str> = pkg.man.objects.iter().map(|o| o.uid.as_str()).collect();
    let parent_ref = |ctx: &Ctx, p: &Option<String>| -> Result<ParentRef, String> {
        match p.as_deref() {
            None | Some(ROOT_UID) => Ok(ParentRef::Scene),
            Some(u) => match ctx.node_of(u) {
                Some(n) => Ok(ParentRef::Node(n)),
                None if objects.contains_key(u) => Ok(ParentRef::Created(u.to_string())),
                None => Err(u.to_string()),
            },
        }
    };
    // Reihenfolge: Eltern vor Kindern
    let mut order: Vec<&ObjectIn> = Vec::new();
    let mut placed: HashSet<&str> = HashSet::new();
    let mut pending: Vec<&ObjectIn> = pkg.man.objects.iter().collect();
    while !pending.is_empty() {
        let before = pending.len();
        pending.retain(|o| {
            let ready = match o.parent.as_deref() {
                Some(p) if objects.contains_key(p) && p != o.uid => placed.contains(p),
                _ => true,
            };
            if ready {
                order.push(o);
                placed.insert(o.uid.as_str());
            }
            !ready
        });
        if pending.len() == before {
            warnings.push("Zyklische Elternbeziehung in Blender".into());
            order.append(&mut pending);
        }
    }
    for o in order {
        let existing = session.node(&o.uid).cloned().or_else(|| {
            let n = *session.created_nodes.get(&o.uid)?;
            map.is_node(n).then(|| current_base(map, session, n, &o.uid))
        });
        match existing {
            Some(base) => {
                if !map.is_node(base.node) {
                    warnings.push(format!("{} wurde in Better GE gelöscht – Änderungen übersprungen", base.name));
                    continue;
                }
                diff_node(&ctx, &base, o, &shape_of_mesh, &mut lines, &mut moves, &mut cmds, &mut warnings, &parent_ref);
            }
            None => {
                let parent = match parent_ref(&ctx, &o.parent) {
                    Ok(p) => p,
                    Err(u) => {
                        warnings.push(format!("{}: Eltern {u} unbekannt, unter die Szene gehängt", o.name));
                        ParentRef::Scene
                    }
                };
                let tag = if o.mesh.is_some() { "Shape" } else { "TransformGroup" };
                let mut attrs = vec![("name".to_string(), o.name.clone())];
                let t = Transform { translation: Vec3::from(o.translation), rotation_deg: Vec3::from(o.rotation), scale: Vec3::from(o.scale) };
                for (k, v, d) in [("translation", t.translation, 0.0), ("rotation", t.rotation_deg, 0.0), ("scale", t.scale, 1.0)] {
                    if v != Vec3::splat(d) {
                        attrs.push((k.into(), v.to_array().map(fmt_g).join(" ")));
                    }
                }
                let kind = NodeKind::from_tag(tag);
                for (k, v) in &o.attrs {
                    let text = match attributes::field(k).filter(|s| s.applies.matches(kind)) {
                        Some(spec) => field_from_json(spec, v).and_then(|fv| spec.format(&fv)),
                        None => raw_from_json(v),
                    };
                    if let Some(text) = text {
                        if !STRUCTURAL.contains(&k.as_str()) {
                            attrs.push((k.clone(), text));
                        }
                    }
                }
                if let Some(m) = &o.mesh {
                    match shape_of_mesh.get(m) {
                        Some(id) => {
                            attrs.push(("shapeId".into(), id.to_string()));
                            for k in ["castsShadows", "receiveShadows"] {
                                if !attrs.iter().any(|a| a.0 == k) {
                                    attrs.push((k.into(), "true".into()));
                                }
                            }
                            let fallback: Vec<u32> = ctx.default_material.into_iter().collect();
                            let n_sub = ops
                                .iter()
                                .find_map(|op| match op {
                                    Op::Mesh { shape_id, mesh } if shape_id == id => Some(mesh.subsets.len()),
                                    _ => None,
                                })
                                .or_else(|| map.shape_entity(*id).and_then(|e| e.as_mesh()).map(|m| m.subsets.len()));
                            let mut mats = slot_ids(&ctx, o, &fallback);
                            // Materialien der genutzten Slots in Subset-Reihenfolge
                            if let Some(raw) = pkg.meshes.get(m) {
                                let used: BTreeSet<u32> = raw.ret.tri_slot.iter().copied().collect();
                                if !session.meshes.contains_key(m) {
                                    mats = used.iter().map(|&s| mats.get(s as usize).or(mats.last()).copied().unwrap_or(0)).collect();
                                }
                            }
                            if let Some(n) = n_sub {
                                mats.resize(n, *mats.last().unwrap_or(&0));
                            }
                            attrs.push(("materialIds".into(), fmt_list(&mats)));
                        }
                        None => warnings.push(format!("{}: Mesh fehlt im Rückpaket", o.name)),
                    }
                }
                lines.push(PlanLine { text: format!("Neu: {tag} {}", o.name), conflict: false });
                creates.push(Op::Create { uid: o.uid.clone(), parent, tag: tag.into(), attrs });
            }
        }
    }
    ops.extend(creates);
    ops.extend(moves);
    ops.extend(cmds);

    // ---- Löschungen (nur oberste)
    let mut deletions = Vec::new();
    if pkg.man.objects.is_empty() {
        warnings.push("Rückpaket enthält keine Objekte – Löschungen werden nicht übernommen".into());
    } else {
        let gone: HashSet<&str> = session.nodes.iter().map(|b| b.uid.as_str()).filter(|u| !present.contains(u)).collect();
        for b in &session.nodes {
            if !gone.contains(b.uid.as_str()) || !map.is_node(b.node) {
                continue;
            }
            let mut p = b.parent.as_deref();
            let mut covered = false;
            while let Some(u) = p {
                if gone.contains(u) {
                    covered = true;
                    break;
                }
                p = session.node(u).and_then(|x| x.parent.as_deref());
            }
            if !covered {
                deletions.push(Deletion { uid: b.uid.clone(), node: b.node, label: format!("Löschen: {}", b.name), enabled: true });
            }
        }
        for (uid, &n) in &session.created_nodes {
            if !present.contains(uid.as_str()) && map.is_node(n) {
                deletions.push(Deletion { uid: uid.clone(), node: n, label: format!("Löschen: {}", map.name(n)), enabled: true });
            }
        }
        // in Blender gelöschte Eltern: Kinder, die weiterleben, wurden schon umgehängt; Nachfahren entfallen
        let del_nodes: Vec<NodeId> = deletions.iter().map(|d| d.node).collect();
        deletions.retain(|d| !std::iter::successors(map.parent(d.node), |&p| map.parent(p)).any(|a| del_nodes.contains(&a)));
        for i in 0..deletions.len() {
            ops.push(Op::Delete { index: i });
        }
    }

    if pkg.man.merge_materials && !new_materials.is_empty() {
        lines.push(PlanLine { text: "Neue Materialien werden mit gleichen zusammengefasst (Name egal)".into(), conflict: false });
    }
    Ok(Plan { seq: pkg.man.seq, revision: map.revision(), lines, warnings, deletions, ops, new_materials, new_meshes, merge_materials: pkg.man.merge_materials })
}

/// Zustand eines früher angelegten Nodes als Baseline.
fn current_base(map: &MapDocument, session: &Session, n: NodeId, uid: &str) -> NodeBase {
    let parent = map.parent(n).map(|p| {
        session
            .nodes
            .iter()
            .find(|b| b.node == p)
            .map(|b| b.uid.clone())
            .or_else(|| session.proxies.iter().find(|(_, &v)| v == p).map(|(k, _)| k.clone()))
            .or_else(|| session.created_nodes.iter().find(|(_, &v)| v == p).map(|(k, _)| k.clone()))
            .unwrap_or_else(|| format!("?{}", p.index()))
    });
    NodeBase {
        uid: uid.into(),
        node: n,
        tag: map.tag(n).into(),
        name: map.name(n),
        parent,
        transform: map.local_transform(n),
        attrs: map.attrs(n).into_iter().filter(|(k, _)| !STRUCTURAL.contains(&k.as_str())).collect(),
        mesh: map.attr(n, "shapeId").and_then(|s| s.trim().parse().ok()).map(mesh_uid),
        materials: map.attr(n, "materialIds").map(|s| parse_list(&s)).unwrap_or_default(),
    }
}

type ParentFn<'a> = dyn Fn(&Ctx, &Option<String>) -> Result<ParentRef, String> + 'a;

#[allow(clippy::too_many_arguments)]
fn diff_node(
    ctx: &Ctx,
    base: &NodeBase,
    o: &ObjectIn,
    shape_of_mesh: &HashMap<String, u32>,
    lines: &mut Vec<PlanLine>,
    moves: &mut Vec<Op>,
    cmds: &mut Vec<Op>,
    warnings: &mut Vec<String>,
    parent_ref: &ParentFn,
) {
    let map = ctx.map;
    let n = base.node;
    let name = &base.name;
    if o.name != base.name && !o.name.is_empty() {
        lines.push(PlanLine { text: format!("{name}: umbenannt in {}", o.name), conflict: map.name(n) != base.name });
        cmds.push(Op::Node(Command::Rename { node: n, name: o.name.clone() }));
    }
    let new_parent = match o.parent.as_deref() {
        Some(ROOT_UID) => None,
        p => p.map(str::to_string),
    };
    let moved = new_parent != base.parent;
    if moved {
        match parent_ref(ctx, &new_parent) {
            Ok(p) => {
                let pname = match &p {
                    ParentRef::Scene => "Szene".to_string(),
                    ParentRef::Node(x) => map.name(*x),
                    ParentRef::Created(u) => u.clone(),
                };
                lines.push(PlanLine { text: format!("{name}: verschoben unter {pname}"), conflict: false });
                moves.push(Op::Move { node: n, parent: p });
            }
            Err(u) => warnings.push(format!("{name}: neuer Eltern-Node {u} unbekannt, nicht verschoben")),
        }
    }
    let new_m = Mat4::from_cols_array(&o.matrix);
    if moved || !mat_close(&new_m, &base.transform.matrix()) {
        let t = merged_transform(&base.transform, o);
        if t != base.transform || moved {
            lines.push(PlanLine { text: format!("{name}: Transformation"), conflict: map.local_transform(n) != base.transform });
            cmds.push(Op::Node(Command::SetTransform { node: n, transform: t }));
        }
    }
    let kind = map.kind(n);
    for (k, v) in &o.attrs {
        if STRUCTURAL.contains(&k.as_str()) {
            continue;
        }
        let raw = base.attrs.iter().find(|a| &a.0 == k).map(|a| a.1.as_str());
        let cur = map.attr(n, k);
        let conflict = cur.as_deref() != raw;
        match attributes::field(k).filter(|s| s.applies.matches(kind)) {
            Some(spec) => {
                let Some(new) = field_from_json(spec, v) else {
                    warnings.push(format!("{name}: Wert von {k} unlesbar"));
                    continue;
                };
                let old = spec.parse(raw);
                if field_eq(&new, &old) {
                    continue;
                }
                let text = spec.format(&new);
                lines.push(PlanLine { text: format!("{name}: {k} {} → {}", raw.unwrap_or("–"), text.as_deref().unwrap_or("Standard")), conflict });
                cmds.push(Op::Node(Command::SetAttribute { node: n, name: k.clone(), value: text }));
            }
            None => {
                let Some(text) = raw_from_json(v) else { continue };
                let same = match (raw, v) {
                    (Some(r), Value::Bool(b)) => (r.trim() == "true") == *b,
                    (Some(r), Value::Number(x)) => r.trim().parse::<f64>().ok().is_some_and(|y| fmt_g(y as f32) == fmt_g(x.as_f64().unwrap_or(0.0) as f32)),
                    (Some(r), _) => r == text,
                    (None, _) => false,
                };
                if same {
                    continue;
                }
                lines.push(PlanLine { text: format!("{name}: {k} {} → {text}", raw.unwrap_or("–")), conflict });
                cmds.push(Op::Node(Command::SetAttribute { node: n, name: k.clone(), value: Some(text) }));
            }
        }
    }
    if o.mesh != base.mesh {
        if let Some(id) = o.mesh.as_ref().and_then(|m| shape_of_mesh.get(m)) {
            lines.push(PlanLine { text: format!("{name}: anderes Mesh (shapeId {id})"), conflict: false });
            cmds.push(Op::Node(Command::SetAttribute { node: n, name: "shapeId".into(), value: Some(id.to_string()) }));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Anwenden
// ---------------------------------------------------------------------------------------------

/// Ergebnis von [`apply`].
#[derive(Clone, Debug, Default)]
pub struct Applied {
    pub changes: usize,
    /// Logzeilen der zusammengefassten Materialien.
    pub merged: Vec<String>,
}

/// Wendet den Plan als ein Undo-Schritt an und merkt sich neu angelegte Objekte in der Sitzung.
pub fn apply(map: &mut MapDocument, session: &mut Session, plan: &Plan) -> Result<Applied, BridgeError> {
    if map.revision() != plan.revision {
        return Err(BridgeError::Stale);
    }
    map.begin_transaction("Aus Blender übernehmen");
    match run(map, session, plan).and_then(|mut a| {
        if plan.merge_materials {
            a.merged = merge_new_materials(map, session, plan)?;
        }
        Ok(a)
    }) {
        Ok(a) => {
            map.commit_transaction();
            session.last_seq = session.last_seq.max(plan.seq);
            Ok(a)
        }
        Err(e) => {
            map.cancel_transaction();
            Err(e)
        }
    }
}

/// Fasst neu angelegte Materialien mit gleichen vorhandenen zusammen (Name egal); die Sitzung vergisst sie, damit
/// erneutes Senden wieder neu anlegt und zusammenfasst statt das vorhandene Material zu ändern.
fn merge_new_materials(map: &mut MapDocument, session: &mut Session, plan: &Plan) -> Result<Vec<String>, BridgeError> {
    let mut out = Vec::new();
    for (uid, id) in &plan.new_materials {
        let Some(name) = map.material(*id).map(|m| m.name.clone()) else { continue };
        let Some(into) = map.identical_material(*id) else { continue };
        let into_name = map.material(into).map(|m| m.name.clone()).unwrap_or_default();
        let n = map.merge_material(*id, into)?;
        session.created_materials.remove(uid);
        out.push(format!("Material „{name}“ aus Blender mit „{into_name}“ (materialId {into}) zusammengefasst, {n} Verweise"));
    }
    Ok(out)
}

fn run(map: &mut MapDocument, session: &mut Session, plan: &Plan) -> Result<Applied, BridgeError> {
    let mut created: HashMap<String, NodeId> = HashMap::new();
    let mut changes = 0;
    let resolve = |p: &ParentRef, created: &HashMap<String, NodeId>| -> Result<Option<NodeId>, BridgeError> {
        Ok(match p {
            ParentRef::Scene => None,
            ParentRef::Node(n) => Some(*n),
            ParentRef::Created(u) => Some(*created.get(u).ok_or_else(|| BridgeError::Package(format!("Eltern {u} wurde nicht angelegt")))?),
        })
    };
    for op in &plan.ops {
        match op {
            Op::NewMaterial { uid, id, name, attrs, cmds } => {
                if map.material(*id).is_some() {
                    return Err(BridgeError::Stale);
                }
                let section = map
                    .document()
                    .find(map.document().root(), "Materials")
                    .ok_or_else(|| BridgeError::Package("i3d ohne <Materials>".into()))?;
                let mut all = vec![("name".to_string(), name.clone()), ("materialId".to_string(), id.to_string())];
                all.extend(attrs.iter().filter(|a| a.0 != "name" && a.0 != "materialId").cloned());
                let out = map.execute(Command::CreateNode { parent: Some(section), index: None, tag: "Material".into(), attrs: all })?;
                let node = out.created.ok_or_else(|| BridgeError::Package("Material nicht angelegt".into()))?;
                for c in cmds {
                    map.execute(mat_command(node, c))?;
                }
                if !uid.is_empty() {
                    session.created_materials.insert(uid.clone(), *id);
                }
            }
            Op::Material { id, cmd } => {
                let node = map.material(*id).ok_or_else(|| BridgeError::Package(format!("Material {id} fehlt")))?.node;
                map.execute(mat_command(node, cmd))?;
            }
            Op::Mesh { shape_id, mesh } => {
                map.set_shape_entity(*shape_id, Some(shapes::Entity::Mesh((**mesh).clone())))?;
            }
            Op::Create { uid, parent, tag, attrs } => {
                let parent = resolve(parent, &created)?;
                let out = map.execute(Command::CreateNode { parent, index: None, tag: tag.clone(), attrs: attrs.clone() })?;
                let node = out.created.ok_or_else(|| BridgeError::Package(format!("{tag} nicht angelegt")))?;
                created.insert(uid.clone(), node);
                session.created_nodes.insert(uid.clone(), node);
            }
            Op::Move { node, parent } => {
                let parent = resolve(parent, &created)?;
                if map.parent(*node) != parent {
                    map.execute(Command::MoveNode { node: *node, new_parent: parent, index: None, keep_world: false })?;
                }
            }
            Op::Node(c) => {
                map.execute(c.clone())?;
            }
            Op::Delete { index } => {
                let d = &plan.deletions[*index];
                if !d.enabled || !map.is_node(d.node) {
                    continue;
                }
                map.execute(Command::DeleteNode { node: d.node })?;
                session.created_nodes.remove(&d.uid);
            }
        }
        changes += 1;
    }
    for (uid, id) in &plan.new_meshes {
        session.created_meshes.insert(uid.clone(), *id);
    }
    for (uid, id) in &plan.new_materials {
        session.created_materials.insert(uid.clone(), *id);
    }
    Ok(Applied { changes, merged: Vec::new() })
}

fn mat_command(material: NodeId, c: &MatCmd) -> Command {
    match c.clone() {
        MatCmd::Attr(name, value) => Command::SetAttribute { node: material, name, value },
        MatCmd::Shader(filename) => Command::SetCustomShader { material, filename },
        MatCmd::Param(name, value) => Command::SetCustomParameter { material, name, value },
        MatCmd::Texture(slot, filename) => Command::SetMaterialTexture { material, slot, filename },
        MatCmd::CustomMap(name, filename) => Command::SetCustomMap { material, name, filename },
    }
}

