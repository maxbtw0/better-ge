//! Rückweg: Rückpaket lesen, mit der Baseline vergleichen ([`Plan`]) und als **ein** Undo-Schritt anwenden.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

use glam::{Mat4, Vec3};
use rayon::prelude::*;
use scene::attributes::{self, FieldKind, FieldValue};
use scene::math::fmt_g;
use scene::{Command, MapDocument, NewNode, NewParent, NodeId, NodeKind, Transform, UserAttrEdit};
use serde_json::Value;

use crate::display::{normalize_skin, NO_SKIN};
use crate::export::{bone_matrices, material_out, mesh_uid, shape_id_of, skin_bones, user_attrs, STRUCTURAL};
use crate::merge::{self, MergeInput, MergeResult, Returned};
use crate::package::*;
use crate::session::{MeshBase, NodeBase, Session};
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

/// i3d und Shapes-Datei sind Latin-1: andere Zeichen würden das Speichern der Map verhindern und werden zu `_`.
fn keep_latin1(man: &mut ReturnManifest) {
    let mut changed: Vec<String> = Vec::new();
    let mut fix = |s: &mut String| {
        if s.chars().any(|c| c as u32 > 0xff) {
            let new: String = s.chars().map(|c| if c as u32 > 0xff { '_' } else { c }).collect();
            changed.push(format!("„{s}“ enthält Zeichen, die es in der i3d nicht gibt, gespeichert als „{new}“"));
            *s = new;
        }
    };
    let text = |v: &mut Value, fix: &mut dyn FnMut(&mut String)| {
        if let Value::String(s) = v {
            fix(s);
        }
    };
    for o in &mut man.objects {
        fix(&mut o.name);
        o.attrs.values_mut().for_each(|v| text(v, &mut fix));
        for (name, _, v) in o.user_attrs.iter_mut().flatten() {
            fix(name);
            text(v, &mut fix);
        }
    }
    man.meshes.iter_mut().for_each(|m| fix(&mut m.name));
    man.curves.iter_mut().for_each(|c| fix(&mut c.name));
    for m in &mut man.materials {
        fix(&mut m.name);
        m.slot_name.iter_mut().for_each(&mut fix);
    }
    changed.dedup();
    man.warnings.extend(changed);
}

pub fn read_return(dir: &Path) -> Result<ReturnPackage, BridgeError> {
    let mut man: ReturnManifest = read_json(&dir.join("manifest.json"))?;
    keep_latin1(&mut man);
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
        let normal_same: Vec<bool> = r.i32_1("corner_normal_same")?.unwrap_or_default().into_iter().map(|v| v != 0).collect();
        if !normal_same.is_empty() {
            check(normal_same.len(), "corner_normal_same")?;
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
            normal_same,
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
    Spline { shape_id: u32, spline: shapes::Spline },
    Create { uid: String, parent: ParentRef, tag: String, attrs: Vec<(String, String)> },
    Move { node: NodeId, parent: ParentRef },
    Node(Command),
    /// Benutzerattribut setzen (`Some((Typ, Wert))`) oder entfernen.
    UserAttr { node: ParentRef, name: String, value: Option<(String, String)> },
    /// `skinBindNodeIds` (nach dem Anlegen aller Nodes; neue Bones haben vorher keine nodeId).
    Bones { node: ParentRef, bones: Vec<ParentRef> },
    /// Instanz-Parameter (`<PerInstanceMaterialParameters>`) einer Vorlage auf ihre Kopie übertragen.
    InstanceParams { uid: String, source: NodeId },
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
    /// Felder, die dieser Plan setzt ([`Session::applied`]).
    touched: Vec<(String, String)>,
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
    i3dxml::id_list(s).flatten().collect()
}

fn fmt_list(v: &[u32]) -> String {
    i3dxml::fmt_id_list(v.iter().copied())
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
        (FieldValue::Num(x), FieldValue::Num(y)) => x == y || fmt_g(*x as f32) == fmt_g(*y as f32),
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

/// Vergleich eines Attributs aus Blender mit seinem Text in der i3d.
enum AttrDiff {
    Same,
    Unreadable,
    /// Neuer Text (`None` = Attribut entfernen, Standardwert).
    Set(Option<String>),
}

fn attr_diff(kind: NodeKind, name: &str, raw: Option<&str>, v: &Value) -> AttrDiff {
    if let Some(spec) = attributes::field(name).filter(|s| s.applies.matches(kind)) {
        let Some(new) = field_from_json(spec, v) else { return AttrDiff::Unreadable };
        return if field_eq(&new, &spec.parse(raw)) { AttrDiff::Same } else { AttrDiff::Set(spec.format(&new)) };
    }
    let Some(text) = raw_from_json(v) else { return AttrDiff::Unreadable };
    let same = match (raw, v) {
        (Some(r), Value::Bool(b)) => (r.trim() == "true") == *b,
        (Some(r), Value::Number(x)) => r.trim().parse::<f64>().ok().is_some_and(|y| fmt_g(y as f32) == fmt_g(x.as_f64().unwrap_or(0.0) as f32)),
        (Some(r), _) => r == text,
        (None, _) => false,
    };
    if same {
        AttrDiff::Same
    } else {
        AttrDiff::Set(Some(text))
    }
}

/// Text eines Benutzerattributs (`boolean`, `integer`, `float`, sonst Text).
fn user_text(kind: &str, v: &Value) -> Option<String> {
    Some(match (kind, v) {
        (_, Value::String(s)) => s.clone(),
        ("boolean", Value::Number(n)) => (n.as_f64()? != 0.0).to_string(),
        ("integer", Value::Number(n)) => format!("{}", n.as_f64()?.round() as i64),
        _ => return raw_from_json(v),
    })
}

fn user_same(kind: &str, raw: &str, v: &Value) -> bool {
    match (kind, v) {
        ("boolean", Value::Bool(b)) => (raw.trim() == "true") == *b,
        ("integer" | "float", Value::Number(n)) => match (raw.trim().parse::<f64>(), n.as_f64()) {
            (Ok(r), Some(x)) => r == x || (kind == "float" && fmt_g(r as f32) == fmt_g(x as f32)),
            _ => false,
        },
        _ => user_text(kind, v).as_deref() == Some(raw),
    }
}

/// Shape-Entity zu einer Mesh-/Spline-uid aus Blender.
#[derive(Clone, Debug)]
struct ShapeInfo {
    id: u32,
    /// Je Subset: Blender-Slot (`None` = fest vorgegebenes Material aus `materials`). Splines: leer.
    origin: Vec<Option<usize>>,
    materials: Vec<u32>,
    /// `skinBindNodeIds` (leer = kein Skin).
    bones: Vec<Option<NodeId>>,
}

impl ShapeInfo {
    fn spline(id: u32) -> ShapeInfo {
        ShapeInfo { id, origin: Vec::new(), materials: Vec::new(), bones: Vec::new() }
    }

    /// `materialIds` eines Nodes mit den Slot-Materialien `slots`.
    fn node_materials(&self, slots: &[u32]) -> Vec<u32> {
        self.origin.iter().zip(&self.materials).map(|(o, &m)| o.and_then(|s| slots.get(s).copied()).unwrap_or(m)).collect()
    }
}

fn same_entity(current: Option<&shapes::Mesh>, mesh: &shapes::Mesh) -> bool {
    current.is_some_and(|c| merge::same_mesh(c, mesh))
}

/// Ergebnis von [`Ctx::merge_mesh`].
struct Merged {
    res: MergeResult,
    mesh: shapes::Mesh,
    bones: Vec<Option<NodeId>>,
    slots_changed: bool,
    channels_added: bool,
}

/// Spline aus Blender-Daten auf Grundlage von `base` (Name, unbekannte Bits) und die Abweichung bei Bézierkurven.
fn curve_spline(c: &CurveIn, mut base: shapes::Spline) -> Result<(shapes::Spline, f32), String> {
    let vec = |v: &[[f32; 3]]| v.iter().map(|&p| Vec3::from(p)).collect::<Vec<_>>();
    if c.points.len() < 2 || c.points.iter().chain(&c.left).chain(&c.right).flatten().any(|v| !v.is_finite()) {
        return Err("braucht mindestens 2 gültige Punkte".into());
    }
    let mut error = 0.0;
    match c.kind.as_str() {
        "cubic" => (base.kind, base.points) = (shapes::SplineKind::Cubic, c.points.clone()),
        "linear" => (base.kind, base.points) = (shapes::SplineKind::Linear, c.points.clone()),
        "bezier" if c.left.len() == c.points.len() && c.right.len() == c.points.len() => {
            let pts: Vec<[Vec3; 3]> = vec(&c.left).into_iter().zip(vec(&c.points)).zip(vec(&c.right)).map(|((l, p), r)| [l, p, r]).collect();
            let fit = scene::spline::fit_bezier(c.closed, &pts);
            error = fit.error;
            base.kind = fit.kind;
            base.points = fit.cvs.iter().map(|p| p.to_array()).collect();
        }
        k => return Err(format!("unbekannte Kurvenart {k}")),
    }
    base.flags1 = (base.flags1 & !1) | c.closed as u32;
    Ok((base, error))
}

struct Ctx<'a> {
    map: &'a MapDocument,
    session: &'a Session,
    /// Material-uid → Id (bestehend, früher angelegt oder neu vergeben).
    mat_ids: HashMap<String, u32>,
    default_material: Option<u32>,
    /// Benutzerattribute aller Nodes, die welche haben.
    user_attrs: HashMap<NodeId, Vec<(String, String, String)>>,
    touched: Mutex<Vec<(String, String)>>,
}

impl Ctx<'_> {
    /// Feld wurde früher schon aus Blender übernommen.
    fn applied(&self, uid: &str, key: &str) -> bool {
        self.session.applied.get(uid).is_some_and(|keys| keys.contains(key))
    }

    fn touch(&self, uid: &str, key: &str) {
        self.touched.lock().unwrap_or_else(|e| e.into_inner()).push((uid.into(), key.into()));
    }

    /// uid eines Nodes in dieser Sitzung.
    fn uid_of(&self, n: NodeId) -> Option<&str> {
        let s = self.session;
        s.base_of(n)
            .map(|b| b.uid.as_str())
            .or_else(|| s.proxies.iter().chain(&s.created_nodes).find(|(_, &v)| v == n).map(|(k, _)| k.as_str()))
    }

    /// Vertex-Gruppen → Bones (neue werden angehängt) und Abgleich mit dem Exportstand `base`.
    fn merge_mesh(
        &self,
        base: &MeshBase,
        raw: &RawMesh,
        slots: &[u32],
        slot_changes: &HashMap<u32, String>,
        slot_of: &HashMap<u32, String>,
    ) -> Merged {
        let (map, session) = (self.map, self.session);
        let orig_materials: Vec<u32> = session.base_of(base.owner).map(|b| b.materials.clone()).unwrap_or_default();
        let mut bones = base.bones.clone();
        let mut group_bone: Vec<Option<u16>> = Vec::new();
        for (name, buid) in &raw.info.groups {
            let node = buid.as_deref().and_then(|u| self.node_of(u)).or_else(|| {
                session
                    .nodes
                    .iter()
                    .find(|b| &b.name == name)
                    .map(|b| b.node)
                    .or_else(|| session.proxies.values().copied().find(|&p| &map.name(p) == name))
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
        ret.restore_normals(&base.display);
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
        let extended = merge::add_channels(&base.mesh, &base.display, &ret);
        let (mesh, display) = extended.as_ref().map_or((&base.mesh, &base.display), |(m, d)| (m, d));
        let res = merge::merge(
            &MergeInput { mesh, display, orig_materials: &orig_materials, slot_materials: slots, bone_mats: &bone_mats },
            &ret,
        );
        let mut mesh = res.mesh.clone();
        let slots_changed = apply_slot_names(&mut mesh, &res.subset_origin, &res.materials, slot_changes, slot_of);
        Merged { res, mesh, bones, slots_changed, channels_added: extended.is_some() }
    }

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
    let user_attrs = map.nodes().iter().copied().zip(user_attrs(map, map.nodes())).filter(|(_, l)| !l.is_empty()).collect();
    let mut ctx = Ctx { map, session, mat_ids: HashMap::new(), default_material: None, user_attrs, touched: Mutex::default() };
    warnings.extend(pkg.man.warnings.iter().cloned());

    // ---- Materialien
    let mut next_mat = map.next_material_id();
    let mut new_materials = Vec::new();
    let mut material_ops = Vec::new();
    let cur_slots = map.material_slot_names();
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
        ctx.default_material = Some(match map.find_default_material() {
            Some(id) => id,
            None => {
                let id = next_mat;
                ops.insert(
                    0,
                    Op::NewMaterial {
                        uid: String::new(),
                        id,
                        name: scene::insert::DEFAULT_MATERIAL_NAME.into(),
                        attrs: vec![("diffuseColor".into(), scene::insert::DEFAULT_DIFFUSE_COLOR.into())],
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

    // ---- Meshes (erst bestehende, dann neue; feste Reihenfolge, damit neue shapeIds reproduzierbar sind)
    let mut next_shape = map.next_shape_id();
    let mut shape_infos: HashMap<String, ShapeInfo> = HashMap::new();
    let mut new_meshes = Vec::new();
    let mut node_cmds: Vec<Op> = Vec::new();
    // shapeIds, die dieser Plan ändert (unveränderte Kopien dürfen sie dann nicht mitbenutzen)
    let mut changed_shapes: HashSet<u32> = HashSet::new();
    let mut mesh_uids: Vec<&String> = pkg.meshes.keys().collect();
    mesh_uids.sort_by_key(|u| (!session.meshes.contains_key(*u), *u));
    let mut objects_of: HashMap<&str, Vec<&ObjectIn>> = HashMap::new();
    for o in &pkg.man.objects {
        if let Some(mesh) = &o.mesh {
            objects_of.entry(mesh).or_default().push(o);
        }
    }
    let mut nodes_of_shape: HashMap<u32, Vec<NodeId>> = HashMap::new();
    for n in map.nodes_of_kind(NodeKind::Shape) {
        if let Some(id) = map.shape_id(n) {
            nodes_of_shape.entry(id).or_default().push(n);
        }
    }
    let created_nodes: HashSet<NodeId> = session.created_nodes.values().copied().collect();
    for users in objects_of.values_mut() {
        // bestehende Objekte zuerst
        users.sort_by_key(|o| session.node(&o.uid).is_none());
    }
    // Abgleich mit dem Exportstand: der teure Teil, für alle Meshes gleichzeitig
    let merged: Vec<Option<Merged>> = mesh_uids
        .par_iter()
        .with_max_len(1)
        .map(|uid| {
            let (base, users) = (session.meshes.get(*uid)?, objects_of.get(uid.as_str())?);
            let owner_obj = users.iter().find(|o| session.node(&o.uid).is_some_and(|b| b.node == base.owner)).or(users.first())?;
            let orig_materials = session.base_of(base.owner).map(|b| b.materials.clone()).unwrap_or_default();
            let slots = slot_ids(&ctx, owner_obj, &orig_materials);
            Some(ctx.merge_mesh(base, &pkg.meshes[*uid], &slots, &slot_changes, &slot_of))
        })
        .collect();
    for (uid, merged) in mesh_uids.into_iter().zip(merged) {
        let raw = &pkg.meshes[uid];
        let users = objects_of.remove(uid.as_str()).unwrap_or_default();
        let Some(first) = users.first().copied() else { continue };
        if let (Some(base), Some(Merged { res, mesh, bones, slots_changed, channels_added })) = (session.meshes.get(uid), merged) {
            warnings.extend(res.warnings.iter().cloned());
            shape_infos.insert(
                uid.clone(),
                ShapeInfo { id: base.shape_id, origin: res.subset_origin.clone(), materials: res.materials.clone(), bones: bones.clone() },
            );
            let current = map.shape_entity(base.shape_id).and_then(|e| e.as_mesh());
            let changed = (res.changed || slots_changed || channels_added) && !merge::same_mesh(&mesh, &base.mesh);
            if changed && map.is_surface_shape(base.shape_id) {
                warnings.push(format!("{}: Spline-Oberflächen werden nur in Better GE bearbeitet, Mesh nicht übernommen", raw.info.name));
                continue;
            }
            if (changed || ctx.applied(uid, "@mesh")) && !same_entity(current, &mesh) {
                let s = &res.stats;
                let mut parts = Vec::new();
                if slots_changed {
                    parts.push("Slot-Namen".to_string());
                }
                if channels_added {
                    parts.push("neue UV-Sätze/Vertexfarben".to_string());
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
                ctx.touch(uid, "@mesh");
                changed_shapes.insert(base.shape_id);
                ops.push(Op::Mesh { shape_id: base.shape_id, mesh: Box::new(mesh) });
            }
            // materialIds aller Nodes mit diesem Shape
            let new_count = res.subset_origin.iter().filter(|o| o.is_none()).count();
            let user_of: HashMap<NodeId, &ObjectIn> = users.iter().rev().filter_map(|&o| Some((ctx.node_of(&o.uid)?, o))).collect();
            for &n in nodes_of_shape.get(&base.shape_id).into_iter().flatten() {
                let cur = map.attr(n, "materialIds").map(|s| parse_list(&s)).unwrap_or_default();
                let obj = user_of.get(&n).copied();
                // Kopie mit eigenem (bisher unverändertem) Mesh: ihre Einträge setzt der Objektabgleich
                if obj.is_none() && created_nodes.contains(&n) {
                    continue;
                }
                let own_slots = obj.map(|o| slot_ids(&ctx, o, &cur));
                let mut new: Vec<u32> = res
                    .subset_origin
                    .iter()
                    .enumerate()
                    .map(|(i, o)| match (o, &own_slots) {
                        (Some(s), Some(sl)) => sl.get(*s).copied().unwrap_or(res.materials[i]),
                        (Some(s), None) => cur.get(*s).or(cur.last()).copied().unwrap_or(res.materials[i]),
                        (None, _) => res.materials[i],
                    })
                    .collect();
                // überzählige Einträge bleiben stehen
                new.extend(cur.iter().skip(current.unwrap_or(&base.mesh).subsets.len()));
                // weniger Einträge als Subsets (kommt im Basegame vor): der letzte gilt für den Rest
                let short = cur.len() < new.len() && !cur.is_empty() && new.iter().enumerate().all(|(i, m)| m == cur.get(i).or(cur.last()).unwrap());
                if new != cur && !(short && new_count == 0) {
                    let others = if obj.is_none() && new_count > 0 { " (weitere Instanz des Shapes)" } else { "" };
                    lines.push(PlanLine { text: format!("{}: materialIds {} → {}{others}", map.name(n), fmt_list(&cur), fmt_list(&new)), conflict: false });
                    node_cmds.push(Op::Node(Command::SetAttribute { node: n, name: "materialIds".into(), value: Some(fmt_list(&new)) }));
                }
                if bones.len() > base.bones.len() && map.attr(n, "skinBindNodeIds").is_some() {
                    let ids: Option<Vec<String>> = bones.iter().map(|b| b.and_then(|b| map.node_id_attr(b)).map(|v| v.to_string())).collect();
                    match ids.map(|i| i.join(" ")) {
                        Some(ids) if map.attr(n, "skinBindNodeIds").as_deref() == Some(&ids) => {}
                        Some(ids) => {
                            lines.push(PlanLine { text: format!("{}: {} neue Bones", map.name(n), bones.len() - base.bones.len()), conflict: false });
                            node_cmds.push(Op::Node(Command::SetAttribute { node: n, name: "skinBindNodeIds".into(), value: Some(ids) }));
                        }
                        None => warnings.push(format!("{}: Bones ohne nodeId, Gewichte nicht übernommen", map.name(n))),
                    }
                }
            }
            continue;
        }
        let created = session.created_meshes.get(uid).copied().filter(|&id| map.shape_entity(id).is_some());
        let slots = slot_ids(&ctx, first, &[]);
        // In Blender kopiertes Mesh (Umschalt+D): gegen die Vorlage abgleichen, damit Skin-Art, Baumdaten, Kollision,
        // Tangenten, Slot-Namen usw. erhalten bleiben. Unverändert = dieselbe shapeId.
        if let Some(base) = raw.info.sources.iter().find_map(|s| session.meshes.get(s)) {
            let Merged { res, mut mesh, bones, .. } = ctx.merge_mesh(base, raw, &slots, &slot_changes, &slot_of);
            let untouched = merge::same_mesh(&mesh, &base.mesh)
                && bones.len() == base.bones.len()
                && !changed_shapes.contains(&base.shape_id)
                && same_entity(map.shape_entity(base.shape_id).and_then(|e| e.as_mesh()), &base.mesh);
            let mut info = ShapeInfo { id: base.shape_id, origin: res.subset_origin, materials: res.materials, bones };
            if created.is_some() || !untouched {
                warnings.extend(res.warnings);
                info.id = created.unwrap_or_else(|| {
                    next_shape += 1;
                    new_meshes.push((uid.clone(), next_shape - 1));
                    next_shape - 1
                });
                mesh.id = info.id;
                if !same_entity(map.shape_entity(info.id).and_then(|e| e.as_mesh()), &mesh) {
                    let verb = if created.is_some() { "Geändertes" } else { "Neues" };
                    lines.push(PlanLine {
                        text: format!("{verb} Mesh {} (shapeId {}, Kopie von {}, {} Dreiecke)", mesh.name, info.id, base.shape_id, mesh.num_triangles()),
                        conflict: false,
                    });
                    ops.push(Op::Mesh { shape_id: info.id, mesh: Box::new(mesh) });
                }
            }
            shape_infos.insert(uid.clone(), info);
            continue;
        }
        let id = created.unwrap_or_else(|| {
            next_shape += 1;
            new_meshes.push((uid.clone(), next_shape - 1));
            next_shape - 1
        });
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
        let used: BTreeSet<u32> = raw.ret.tri_slot.iter().copied().collect();
        shape_infos.insert(
            uid.clone(),
            ShapeInfo {
                id,
                origin: used.iter().map(|&s| Some(s as usize)).collect(),
                materials: mats,
                bones: if ret.skin_known { bones.iter().copied().map(Some).collect() } else { Vec::new() },
            },
        );
        if !same_entity(map.shape_entity(id).and_then(|e| e.as_mesh()), &mesh) {
            let verb = if created.is_some() { "Geändertes" } else { "Neues" };
            lines.push(PlanLine { text: format!("{verb} Mesh {name} (shapeId {id}, {} Dreiecke)", mesh.num_triangles()), conflict: false });
            ops.push(Op::Mesh { shape_id: id, mesh: Box::new(mesh) });
            if ret.skin_known {
                warnings.push(format!("{}: neues gewichtetes Mesh – Bind-Pose = aktuelle Lage der Bones", raw.info.name));
            }
        }
    }

    // ---- Splines
    let used_curves: HashSet<&str> = pkg.man.objects.iter().filter_map(|o| o.curve.as_deref()).collect();
    for c in &pkg.man.curves {
        if !used_curves.contains(c.uid.as_str()) {
            continue;
        }
        let known = session.curves.get(&c.uid);
        let created = session.created_meshes.get(&c.uid).copied().filter(|&id| map.shape_entity(id).is_some());
        let id = known.map(|s| s.id).or(created).unwrap_or(next_shape);
        let template = known.or_else(|| c.sources.iter().find_map(|s| session.curves.get(s))).cloned().unwrap_or_else(|| shapes::Spline {
            kind: shapes::SplineKind::Cubic,
            name: format!("{}Shape", c.name),
            id,
            flags1: 0,
            points: Vec::new(),
            flags2: (map.shapes_version() >= 10).then_some(0),
            tail: Vec::new(),
        });
        // Unverändertes bleibt, wie es ist – auch Splines mit nur einem Punkt
        let same = |b: &&shapes::Spline| {
            c.kind == crate::export::spline_kind_name(b.kind) && c.closed == b.is_closed() && c.points == b.points
        };
        let result = match Some(&template).filter(same) {
            Some(t) => Ok((t.clone(), 0.0)),
            None => curve_spline(c, template),
        };
        let (mut spline, error) = match result {
            Ok(v) => v,
            Err(e) => {
                warnings.push(format!("Kurve {}: {e}, nicht übernommen", c.name));
                if let Some(s) = known {
                    shape_infos.insert(c.uid.clone(), ShapeInfo::spline(s.id));
                }
                continue;
            }
        };
        spline.id = id;
        if known.is_none() && created.is_none() {
            next_shape += 1;
            new_meshes.push((c.uid.clone(), id));
        }
        if error > scene::spline::BEZIER_TOLERANCE {
            warnings.push(format!("Kurve {}: Bézierkurve nur auf {:.1} cm genau angenähert", c.name, error * 100.0));
        }
        shape_infos.insert(c.uid.clone(), ShapeInfo::spline(id));
        let current = map.shape_entity(id).and_then(|e| e.as_spline());
        let dirty = known.is_none_or(|b| *b != spline) || ctx.applied(&c.uid, "@spline");
        if !dirty || current == Some(&spline) {
            continue;
        }
        let what = format!(
            "{}{}, {} Punkte",
            if spline.kind == shapes::SplineKind::Linear { "linear" } else { "kubisch" },
            if spline.is_closed() { ", geschlossen" } else { "" },
            spline.points.len()
        );
        let verb = if known.is_some() || created.is_some() { "geändert" } else { "neu" };
        let conflict = known.is_some_and(|b| current != Some(b)) && !ctx.applied(&c.uid, "@spline");
        lines.push(PlanLine { text: format!("Spline {} (shapeId {id}) {verb}: {what}", c.name), conflict });
        ctx.touch(&c.uid, "@spline");
        ops.push(Op::Spline { shape_id: id, spline });
    }
    ops.extend(node_cmds);

    // ---- Nodes
    let mut creates = Vec::new();
    let mut moves = Vec::new();
    let mut cmds = Vec::new();
    let mut late = Vec::new();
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
    let diffs: Vec<Option<NodeOps>> = order
        .par_iter()
        .map(|o| {
            let base = session.node(&o.uid).map(Cow::Borrowed).or_else(|| {
                let n = *session.created_nodes.get(&o.uid)?;
                map.is_node(n).then(|| Cow::Owned(current_base(map, session, n, &o.uid)))
            })?;
            let mut out = NodeOps::default();
            if map.is_node(base.node) {
                diff_node(&ctx, &base, o, &shape_infos, &slot_ids, &mut out, &parent_ref);
            } else {
                out.warnings.push(format!("{} wurde in Better GE gelöscht – Änderungen übersprungen", base.name));
            }
            Some(out)
        })
        .collect();
    for (o, diff) in order.into_iter().zip(diffs) {
        match diff {
            Some(diff) => {
                lines.extend(diff.lines);
                moves.extend(diff.moves);
                cmds.extend(diff.cmds);
                warnings.extend(diff.warnings);
            }
            None => {
                let parent = match parent_ref(&ctx, &o.parent) {
                    Ok(p) => p,
                    Err(u) => {
                        warnings.push(format!("{}: Eltern {u} unbekannt, unter die Szene gehängt", o.name));
                        ParentRef::Scene
                    }
                };
                let data = o.mesh.as_ref().or(o.curve.as_ref());
                let info = data.and_then(|d| shape_infos.get(d));
                if data.is_some() && info.is_none() {
                    warnings.push(format!("{}: Mesh bzw. Kurve fehlt im Rückpaket", o.name));
                }
                let mut tag = if data.is_some() { "Shape" } else { o.tag.as_str() };
                let mut src = o
                    .sources
                    .iter()
                    .find_map(|u| {
                        session.node(u).cloned().or_else(|| {
                            let n = *session.created_nodes.get(u)?;
                            map.is_node(n).then(|| current_base(map, session, n, u))
                        })
                    })
                    .filter(|s| s.tag == tag);
                // Shapes ohne Geometrie aus Blender und Navigationsmeshes brauchen die shapeId ihrer Vorlage; ein zweites
                // Terrain gibt es nicht
                let copyable = match NodeKind::from_tag(tag) {
                    NodeKind::Shape => info.is_some() || src.as_ref().is_some_and(|s| data.is_none() && s.shape_id.is_some()),
                    NodeKind::NavigationMesh | NodeKind::HeightManipulator | NodeKind::Other => src.is_some(),
                    NodeKind::TerrainTransformGroup => false,
                    _ => true,
                };
                if !copyable {
                    warnings.push(format!("{}: {tag} lässt sich so nicht neu anlegen, wird zu TransformGroup", o.name));
                    tag = "TransformGroup";
                    src = None;
                }
                let kind = NodeKind::from_tag(tag);
                let mut attrs = vec![("name".to_string(), o.name.clone())];
                let t = Transform { translation: Vec3::from(o.translation), rotation_deg: Vec3::from(o.rotation), scale: Vec3::from(o.scale) };
                for (k, v, d) in [("translation", t.translation, 0.0), ("rotation", t.rotation_deg, 0.0), ("scale", t.scale, 1.0)] {
                    if !v.abs_diff_eq(Vec3::splat(d), 1e-6) && !(k == "scale" && kind == NodeKind::Camera) {
                        attrs.push((k.into(), v.to_array().map(fmt_g).join(" ")));
                    }
                }
                for (k, v) in o.attrs.iter().filter(|(k, _)| copyable && !STRUCTURAL.contains(&k.as_str())) {
                    // unverändert gegenüber der Vorlage: ihr Text (auch: fehlt dort)
                    let raw = src.as_ref().and_then(|s| s.attrs.iter().find(|a| &a.0 == k).map(|a| a.1.as_str()));
                    let text = match attr_diff(kind, k, raw, v) {
                        AttrDiff::Same if src.is_some() => raw.map(str::to_string),
                        AttrDiff::Same => match attributes::field(k).filter(|s| s.applies.matches(kind)) {
                            Some(spec) => field_from_json(spec, v).and_then(|fv| spec.format(&fv)),
                            None => raw_from_json(v),
                        },
                        AttrDiff::Set(t) => t,
                        AttrDiff::Unreadable => {
                            warnings.push(format!("{}: Wert von {k} unlesbar", o.name));
                            None
                        }
                    };
                    attrs.extend(text.map(|t| (k.clone(), t)));
                    ctx.touch(&o.uid, k);
                }
                if kind == NodeKind::Light && src.is_none() {
                    add_light_defaults(&mut attrs);
                }
                if let Some(info) = info {
                    attrs.push(("shapeId".into(), info.id.to_string()));
                    if o.mesh.is_some() {
                        let fallback: Vec<u32> = ctx.default_material.into_iter().collect();
                        attrs.push(("materialIds".into(), fmt_list(&info.node_materials(&slot_ids(&ctx, o, &fallback)))));
                    }
                    if src.is_none() {
                        let defaults: &[(&str, &str)] = if o.curve.is_some() {
                            &[("castsShadows", "false"), ("receiveShadows", "false"), ("distanceBlending", "false")]
                        } else {
                            &[("castsShadows", "true"), ("receiveShadows", "true")]
                        };
                        for (k, v) in defaults {
                            if !attrs.iter().any(|a| a.0 == *k) {
                                attrs.push((k.to_string(), v.to_string()));
                            }
                        }
                    }
                }
                let me = ParentRef::Created(o.uid.clone());
                // Vorlage noch in der Map: nicht in Blender sichtbare Daten von dort
                let src_node = src.as_ref().map(|s| s.node).filter(|&n| map.is_node(n));
                if let Some(s) = src_node {
                    if info.is_none() {
                        for k in ["shapeId", "materialIds"] {
                            attrs.extend(map.attr(s, k).map(|v| (k.to_string(), v)));
                        }
                    }
                    if kind == NodeKind::Shape && !map.instance_parameters(s).is_empty() {
                        late.push(Op::InstanceParams { uid: o.uid.clone(), source: s });
                    }
                }
                // Bones: mitkopierte Bones ersetzen die der Vorlage
                let src_bones = src_node.map(|s| skin_bones(map, s)).unwrap_or_default();
                let bones = match info {
                    Some(i) if !i.bones.is_empty() && i.bones.len() != src_bones.len() => i.bones.clone(),
                    _ => src_bones,
                };
                if !bones.is_empty() {
                    match bones.iter().copied().collect::<Option<Vec<NodeId>>>() {
                        Some(b) => late.push(Op::Bones { node: me.clone(), bones: b.into_iter().map(|b| remap_bone(&ctx, &objects, o, b)).collect() }),
                        None => attrs.extend(src_node.and_then(|s| map.attr(s, "skinBindNodeIds")).map(|v| ("skinBindNodeIds".to_string(), v))),
                    }
                }
                for (name, kind, v) in o.user_attrs.iter().flatten() {
                    let raw = src.as_ref().and_then(|s| s.user_attrs.iter().find(|a| &a.0 == name)).map(|a| a.2.as_str());
                    let text = raw.filter(|r| user_same(kind, r, v)).map(str::to_string).or_else(|| user_text(kind, v));
                    if let Some(text) = text {
                        late.push(Op::UserAttr { node: me.clone(), name: name.clone(), value: Some((kind.clone(), text)) });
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
    ops.extend(late);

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
        let del_nodes: HashSet<NodeId> = deletions.iter().map(|d| d.node).collect();
        deletions.retain(|d| !std::iter::successors(map.parent(d.node), |&p| map.parent(p)).any(|a| del_nodes.contains(&a)));
        for i in 0..deletions.len() {
            ops.push(Op::Delete { index: i });
        }
    }

    if pkg.man.merge_materials && !new_materials.is_empty() {
        lines.push(PlanLine { text: "Neue Materialien werden mit gleichen zusammengefasst (Name egal)".into(), conflict: false });
    }
    Ok(Plan {
        seq: pkg.man.seq,
        revision: map.revision(),
        lines,
        warnings,
        deletions,
        ops,
        touched: ctx.touched.into_inner().unwrap_or_else(|e| e.into_inner()),
        new_materials,
        new_meshes,
        merge_materials: pkg.man.merge_materials,
    })
}

/// Ergänzt bei neuen Lichtern, was GE für diesen Typ immer schreibt (wie „Erstellen → Licht“).
fn add_light_defaults(attrs: &mut Vec<(String, String)>) {
    let get = |attrs: &[(String, String)], k: &str| attrs.iter().find(|a| a.0 == k).map(|a| a.1.clone());
    let kind = match get(attrs, "type").as_deref() {
        Some("spot") => "spot",
        Some("directional") => "directional",
        _ => "point",
    };
    let shadow = get(attrs, "castShadowMap").as_deref() == Some("true");
    for (k, v) in scene::insert::light_attrs(kind) {
        let shadow_only = k.contains("hadow") || k.starts_with("depthMap");
        if k != "rotation" && k != "castShadowMap" && (shadow || !shadow_only) && get(attrs, k).is_none() {
            attrs.push((k.into(), v.into()));
        }
    }
}

/// Bone `b` einer Vorlage für die Kopie `o`: der in Blender mitkopierte Bone aus demselben kopierten Teilbaum, sonst
/// die einzige Kopie neben ihm, sonst `b` selbst.
fn remap_bone(ctx: &Ctx, objects: &HashMap<&str, &ObjectIn>, o: &ObjectIn, b: NodeId) -> ParentRef {
    let is_new = |u: &str| objects.contains_key(u) && ctx.node_of(u).is_none();
    let Some(buid) = ctx.uid_of(b) else { return ParentRef::Node(b) };
    let copies: Vec<&ObjectIn> = objects.values().copied().filter(|x| x.sources.iter().any(|s| s == buid) && is_new(&x.uid)).collect();
    if copies.is_empty() {
        return ParentRef::Node(b);
    }
    let parent_of = |u: &str| objects.get(u).and_then(|x| x.parent.clone());
    // oberster neuer Vorfahr
    let top = |o: &ObjectIn| {
        let mut uid = o.uid.clone();
        for _ in 0..objects.len() {
            match parent_of(&uid).filter(|p| is_new(p)) {
                Some(p) => uid = p,
                None => break,
            }
        }
        uid
    };
    let own = top(o);
    if let Some(c) = copies.iter().filter(|c| top(c) == own).min_by_key(|c| &c.uid) {
        return ParentRef::Created(c.uid.clone());
    }
    let beside: Vec<&&ObjectIn> = copies.iter().filter(|c| parent_of(&top(c)) == parent_of(&own)).collect();
    match beside[..] {
        [c] => ParentRef::Created(c.uid.clone()),
        _ => ParentRef::Node(b),
    }
}

/// Zustand eines früher angelegten Nodes als Baseline.
fn current_base(map: &MapDocument, session: &Session, n: NodeId, uid: &str) -> NodeBase {
    let parent = map.parent(n).map(|p| {
        session
            .base_of(p)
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
        mesh: shape_id_of(map, n).filter(|_| map.spline(n).is_none()).map(mesh_uid),
        curve: map.spline(n).map(|s| mesh_uid(s.id)),
        shape_id: shape_id_of(map, n),
        user_attrs: user_attrs(map, &[n]).pop().unwrap_or_default(),
        materials: map.attr(n, "materialIds").map(|s| parse_list(&s)).unwrap_or_default(),
    }
}

type ParentFn<'a> = dyn Fn(&Ctx, &Option<String>) -> Result<ParentRef, String> + Sync + 'a;

type SlotFn<'a> = dyn Fn(&Ctx, &ObjectIn, &[u32]) -> Vec<u32> + Sync + 'a;

#[derive(Default)]
struct NodeOps {
    lines: Vec<PlanLine>,
    moves: Vec<Op>,
    cmds: Vec<Op>,
    warnings: Vec<String>,
}

/// Unterschiede eines bestehenden Nodes. Ein Feld wird übernommen, wenn es vom Exportstand abweicht oder schon einmal aus
/// Blender kam ([`Session::applied`]) – und in der Map noch nicht so steht.
fn diff_node(
    ctx: &Ctx,
    base: &NodeBase,
    o: &ObjectIn,
    shapes: &HashMap<String, ShapeInfo>,
    slot_ids: &SlotFn,
    out: &mut NodeOps,
    parent_ref: &ParentFn,
) {
    let map = ctx.map;
    let n = base.node;
    let uid = &base.uid;
    let name = &base.name;
    let kind = map.kind(n);
    let cur_name = map.name(n);
    if !o.name.is_empty() && (o.name != base.name || ctx.applied(uid, "@name")) && o.name != cur_name {
        let conflict = cur_name != base.name && !ctx.applied(uid, "@name");
        out.lines.push(PlanLine { text: format!("{name}: umbenannt in {}", o.name), conflict });
        out.cmds.push(Op::Node(Command::Rename { node: n, name: o.name.clone() }));
        ctx.touch(uid, "@name");
    }
    let new_parent = match o.parent.as_deref() {
        Some(ROOT_UID) => None,
        p => p.map(str::to_string),
    };
    let mut moved = false;
    if new_parent != base.parent || ctx.applied(uid, "@parent") {
        match parent_ref(ctx, &new_parent) {
            Ok(p) => {
                let cur = map.parent(n).map_or(ParentRef::Scene, ParentRef::Node);
                if p != cur && map.persp_camera() == Some(n) {
                    out.warnings.push(format!("{name}: die Editor-Kamera bleibt direkt unter der Szene"));
                } else if p != cur {
                    let pname = match &p {
                        ParentRef::Scene => "Szene".to_string(),
                        ParentRef::Node(x) => map.name(*x),
                        ParentRef::Created(u) => u.clone(),
                    };
                    moved = true;
                    out.lines.push(PlanLine { text: format!("{name}: verschoben unter {pname}"), conflict: false });
                    out.moves.push(Op::Move { node: n, parent: p });
                    ctx.touch(uid, "@parent");
                }
            }
            Err(u) => out.warnings.push(format!("{name}: neuer Eltern-Node {u} unbekannt, nicht verschoben")),
        }
    }
    let mut merged = merged_transform(&base.transform, o);
    let mut new_m = Mat4::from_cols_array(&o.matrix);
    if kind == NodeKind::Camera {
        // Kameras haben in der i3d keine Skalierung
        merged.scale = base.transform.scale;
        new_m = merged.matrix();
    }
    let cur_t = map.local_transform(n);
    let again = ctx.applied(uid, "@transform");
    if moved || again || !mat_close(&new_m, &base.transform.matrix()) {
        let t = merged;
        if moved || ((again || t != base.transform) && !mat_close(&t.matrix(), &cur_t.matrix())) {
            let conflict = cur_t != base.transform && !again;
            out.lines.push(PlanLine { text: format!("{name}: Transformation"), conflict });
            out.cmds.push(Op::Node(Command::SetTransform { node: n, transform: t }));
            ctx.touch(uid, "@transform");
        }
    }
    let mut set_attr = |k: &str, text: Option<String>, shown: &str| {
        let cur = map.attr(n, k);
        if cur == text {
            return;
        }
        let raw = base.attrs.iter().find(|a| a.0 == k).map(|a| a.1.as_str());
        let conflict = cur.as_deref() != raw && !ctx.applied(uid, k);
        out.lines.push(PlanLine { text: format!("{name}: {k} {} → {shown}", cur.as_deref().unwrap_or("–")), conflict });
        out.cmds.push(Op::Node(Command::SetAttribute { node: n, name: k.into(), value: text }));
        ctx.touch(uid, k);
    };
    for (k, v) in o.attrs.iter().filter(|(k, _)| !STRUCTURAL.contains(&k.as_str())) {
        let raw = base.attrs.iter().find(|a| &a.0 == k).map(|a| a.1.as_str());
        // steht in der Map schon so (auch: Standardwert ausgeschrieben)
        if ctx.applied(uid, k) && matches!(attr_diff(kind, k, map.attr(n, k).as_deref(), v), AttrDiff::Same) {
            continue;
        }
        match attr_diff(kind, k, raw, v) {
            AttrDiff::Same if ctx.applied(uid, k) => set_attr(k, raw.map(str::to_string), raw.unwrap_or("Standard")),
            AttrDiff::Same => {}
            AttrDiff::Unreadable => out.warnings.push(format!("{name}: Wert von {k} unlesbar")),
            AttrDiff::Set(text) => {
                let shown = text.clone().unwrap_or_else(|| "Standard".into());
                set_attr(k, text, &shown);
            }
        }
    }
    // in Blender gelöschte Properties (bei neuen Nodes nur, was Blender schon einmal geschickt hat)
    let exported = ctx.session.node(uid).is_some();
    for (k, _) in base.attrs.iter().filter(|(k, _)| !o.attrs.contains_key(k) && (exported || ctx.applied(uid, k))) {
        set_attr(k, None, "entfernt");
    }
    // neuer Lichttyp: was GE nur für diesen Typ schreibt
    if kind == NodeKind::Light {
        let light = o.attrs.get("type").and_then(Value::as_str).unwrap_or("point");
        let old = base.attrs.iter().find(|a| a.0 == "type").map_or("point", |a| a.1.as_str());
        if light != old {
            for k in attributes::light_type_attrs(light) {
                // fehlt bisher und steht in Blender auf dem Standardwert
                let spec = attributes::field(k).expect("Lichtfeld");
                let standard = o.attrs.get(*k).is_none_or(|v| matches!(attr_diff(kind, k, None, v), AttrDiff::Same));
                if map.attr(n, k).is_none() && standard {
                    let text = spec.format(&spec.parse(None));
                    let shown = text.clone().unwrap_or_default();
                    set_attr(k, text, &shown);
                }
            }
        }
    }
    diff_user_attrs(ctx, base, o, out);

    // andere Geometrie
    let Some(data) = o.mesh.as_ref().or(o.curve.as_ref()) else { return };
    let Some(info) = shapes.get(data) else { return };
    if kind != NodeKind::Shape {
        out.warnings.push(format!("{name}: {} kann keine Geometrie tragen, Mesh bzw. Kurve nicht übernommen", base.tag));
        return;
    }
    let swapped = (Some(info.id) != base.shape_id || ctx.applied(uid, "@shape")) && shape_id_of(map, n) != Some(info.id);
    if swapped {
        out.lines.push(PlanLine { text: format!("{name}: andere Geometrie (shapeId {})", info.id), conflict: false });
        out.cmds.push(Op::Node(Command::SetAttribute { node: n, name: "shapeId".into(), value: Some(info.id.to_string()) }));
        ctx.touch(uid, "@shape");
        if !info.bones.is_empty() && skin_bones(map, n).len() != info.bones.len() {
            if let Some(b) = info.bones.iter().copied().collect::<Option<Vec<_>>>() {
                out.cmds.push(Op::Bones { node: ParentRef::Node(n), bones: b.into_iter().map(ParentRef::Node).collect() });
            }
        }
    }
    // materialIds: bei den exportierten Meshes erledigt das der Mesh-Abgleich (alle Nodes mit diesem Shape)
    if o.mesh.is_some() && (swapped || !ctx.session.meshes.contains_key(data)) {
        let cur = map.attr(n, "materialIds").map(|s| parse_list(&s)).unwrap_or_default();
        let new = info.node_materials(&slot_ids(ctx, o, &cur));
        if new != cur {
            out.lines.push(PlanLine { text: format!("{name}: materialIds {} → {}", fmt_list(&cur), fmt_list(&new)), conflict: false });
            out.cmds.push(Op::Node(Command::SetAttribute { node: n, name: "materialIds".into(), value: Some(fmt_list(&new)) }));
        }
    }
}

fn diff_user_attrs(ctx: &Ctx, base: &NodeBase, o: &ObjectIn, out: &mut NodeOps) {
    let Some(user) = &o.user_attrs else { return };
    let (uid, name) = (&base.uid, &base.name);
    let cur = ctx.user_attrs.get(&base.node).map_or(&[][..], Vec::as_slice);
    let find = |l: &[(String, String, String)], k: &str| l.iter().find(|a| a.0 == k).map(|a| (a.1.clone(), a.2.clone()));
    let applied = |k: &str| ctx.applied(uid, &format!("@user:{k}"));
    let mut want: Vec<(String, Option<(String, String)>)> = Vec::new();
    for (k, kind, v) in user {
        let b = find(&base.user_attrs, k);
        let same = b.clone().filter(|(bk, bv)| bk == kind && user_same(kind, bv, v));
        let Some(v) = same.or_else(|| user_text(kind, v).map(|t| (kind.clone(), t))) else {
            out.warnings.push(format!("{name}: Wert von Benutzerattribut {k} unlesbar"));
            continue;
        };
        if b.as_ref() != Some(&v) || applied(k) {
            want.push((k.clone(), Some(v)));
        }
    }
    // in Blender gelöscht (auch: dort ergänzt, übernommen und wieder gelöscht)
    let gone = |k: &str| !user.iter().any(|u| u.0 == k);
    want.extend(base.user_attrs.iter().filter(|b| gone(&b.0)).map(|b| (b.0.clone(), None)));
    want.extend(cur.iter().filter(|c| applied(&c.0) && gone(&c.0) && find(&base.user_attrs, &c.0).is_none()).map(|c| (c.0.clone(), None)));
    for (k, v) in want {
        let c = find(cur, &k);
        if c == v {
            continue;
        }
        let conflict = c != find(&base.user_attrs, &k) && !applied(&k);
        let show = |v: &Option<(String, String)>| v.as_ref().map_or("–".to_string(), |v| v.1.clone());
        out.lines.push(PlanLine { text: format!("{name}: Benutzerattribut {k} {} → {}", show(&c), show(&v)), conflict });
        ctx.touch(uid, &format!("@user:{k}"));
        out.cmds.push(Op::UserAttr { node: ParentRef::Node(base.node), name: k, value: v });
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
    let applied = map.with_transaction("Aus Blender übernehmen", |map| {
        let mut a = run(map, session, plan)?;
        if plan.merge_materials {
            a.merged = merge_new_materials(map, session, plan)?;
        }
        Ok::<_, BridgeError>(a)
    })?;
    session.last_seq = session.last_seq.max(plan.seq);
    for (uid, key) in &plan.touched {
        session.applied.entry(uid.clone()).or_default().insert(key.clone());
    }
    Ok(applied)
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
    let mut user_attributes = Vec::new();
    let resolve = |p: &ParentRef, created: &HashMap<String, NodeId>| -> Result<Option<NodeId>, BridgeError> {
        Ok(match p {
            ParentRef::Scene => None,
            ParentRef::Node(n) => Some(*n),
            ParentRef::Created(u) => Some(*created.get(u).ok_or_else(|| BridgeError::Package(format!("Eltern {u} wurde nicht angelegt")))?),
        })
    };
    let mut ops = plan.ops.iter().peekable();
    while let Some(op) = ops.next() {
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
            Op::Spline { shape_id, spline } => {
                map.set_shape_entity(*shape_id, Some(shapes::Entity::Spline(spline.clone())))?;
            }
            Op::UserAttr { node, name, value } => {
                let node = resolve(node, &created)?.ok_or(BridgeError::Stale)?;
                user_attributes.push(UserAttrEdit { node, name: name.clone(), value: value.clone() });
            }
            Op::Bones { node, bones } => {
                let node = resolve(node, &created)?.ok_or(BridgeError::Stale)?;
                let mut ids = Vec::with_capacity(bones.len());
                for b in bones {
                    let b = resolve(b, &created)?.ok_or(BridgeError::Stale)?;
                    ids.push(map.node_id_attr(b).ok_or_else(|| BridgeError::Package(format!("Bone {} ohne nodeId", map.name(b))))?.to_string());
                }
                map.execute(Command::SetAttribute { node, name: "skinBindNodeIds".into(), value: Some(ids.join(" ")) })?;
            }
            Op::InstanceParams { uid, source } => {
                let shape = *created.get(uid).ok_or(BridgeError::Stale)?;
                for p in map.instance_parameters(*source) {
                    map.execute(Command::SetInstanceParameter { shape, material_index: p.material_index, name: p.name, value: Some(p.value) })?;
                }
            }
            // Aufeinanderfolgende Strukturänderungen gemeinsam
            Op::Create { .. } => {
                let mut uids: Vec<&String> = Vec::new();
                let mut index: HashMap<&String, usize> = HashMap::new();
                let mut nodes = Vec::new();
                let mut next = Some(op);
                while let Some(Op::Create { uid, parent, tag, attrs }) = next {
                    let parent = match parent {
                        ParentRef::Created(u) if index.contains_key(u) => NewParent::Created(index[u]),
                        p => NewParent::Node(resolve(p, &created)?),
                    };
                    index.insert(uid, nodes.len());
                    uids.push(uid);
                    nodes.push(NewNode { parent, tag: tag.clone(), attrs: attrs.clone() });
                    next = ops.next_if(|op| matches!(op, Op::Create { .. }));
                }
                for (uid, node) in uids.iter().zip(map.create_nodes("Anlegen", &nodes)?) {
                    created.insert((*uid).clone(), node);
                    session.created_nodes.insert((*uid).clone(), node);
                }
                changes += nodes.len();
                continue;
            }
            Op::Move { .. } => {
                let mut moves = Vec::new();
                let mut next = Some(op);
                while let Some(Op::Move { node, parent }) = next {
                    moves.push((*node, resolve(parent, &created)?));
                    next = ops.next_if(|op| matches!(op, Op::Move { .. }));
                }
                changes += moves.len();
                moves.retain(|(node, parent)| map.parent(*node) != *parent);
                map.reparent_nodes("Verschieben", &moves)?;
                continue;
            }
            Op::Node(c) => {
                map.execute(c.clone())?;
            }
            Op::Delete { index } => {
                // Aufeinanderfolgende gemeinsam: jede Strukturänderung baut den Szenengraphen neu auf.
                let mut nodes = Vec::new();
                let mut next = Some(*index);
                while let Some(i) = next {
                    let d = &plan.deletions[i];
                    if d.enabled && map.is_node(d.node) {
                        nodes.push(d.node);
                        session.created_nodes.remove(&d.uid);
                    }
                    next = match ops.peek() {
                        Some(Op::Delete { index }) => {
                            ops.next();
                            Some(*index)
                        }
                        _ => None,
                    };
                }
                if !nodes.is_empty() {
                    changes += map.top_level(&nodes).len();
                    map.execute(Command::DeleteNodes { nodes })?;
                }
                continue;
            }
        }
        changes += 1;
    }
    if !user_attributes.is_empty() {
        map.edit_user_attributes("Benutzerattribut", &user_attributes)?;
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

