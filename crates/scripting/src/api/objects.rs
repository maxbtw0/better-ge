//! Objekte anlegen und ihre Eigenschaften wie im Attribut-Fenster lesen und setzen: Felder mit Typ und Standardwert,
//! Rigid Body, Kollisionsfilter und Benutzerattribute.

use scene::attributes::{self, FieldKind, FieldSpec};
use scene::{FieldValue, InsertKind, Primitive, RigidBody};
use serde_json::{json, Value};

use super::*;

const KINDS: &[(&str, InsertKind)] = &[
    ("transformGroup", InsertKind::TransformGroup),
    ("pointLight", InsertKind::Light),
    ("spotLight", InsertKind::SpotLight),
    ("directionalLight", InsertKind::DirectionalLight),
    ("camera", InsertKind::Camera),
    ("audioSource", InsertKind::AudioSource),
    ("note", InsertKind::Note),
    ("splineSurface", InsertKind::SplineSurface),
    ("cube", InsertKind::Primitive(Primitive::Cube)),
    ("plane", InsertKind::Primitive(Primitive::Plane)),
    ("sphere", InsertKind::Primitive(Primitive::Sphere)),
    ("cylinder", InsertKind::Primitive(Primitive::Cylinder)),
    ("cone", InsertKind::Primitive(Primitive::Cone)),
    ("pyramid", InsertKind::Primitive(Primitive::Pyramid)),
];

/// Objekt an einer Weltposition anlegen, die Auswahl bleibt.
pub(super) fn insert(c: &mut Context<'_>, kind: InsertKind, name: Option<&str>, parent: Option<usize>, position: Option<V3>) -> PyResult<NodeId> {
    let parent = parent.map(|p| node(c, p)).transpose()?;
    let position = Vec3::from(position.unwrap_or_default());
    if !position.is_finite() {
        return Err(PyValueError::new_err("Position muss aus endlichen Zahlen bestehen"));
    }
    let selected = c.map.selection.nodes().to_vec();
    let id = c.map.insert_object(kind).map_err(err)?;
    c.map.selection.set(selected);
    place(c, id, name, parent, position)
}

/// Neuen Node benennen, an die Weltposition setzen und einhängen.
fn place(c: &mut Context<'_>, id: NodeId, name: Option<&str>, parent: Option<NodeId>, position: Vec3) -> PyResult<NodeId> {
    let mut run = |cmd| c.map.execute(cmd).map(|_| ()).map_err(err);
    if let Some(name) = name {
        run(Command::Rename { node: id, name: name.into() })?;
    }
    let transform = Transform { translation: position, ..c.map.local_transform(id) };
    let mut run = |cmd| c.map.execute(cmd).map(|_| ()).map_err(err);
    run(Command::SetTransform { node: id, transform })?;
    if parent.is_some() {
        run(Command::MoveNode { node: id, new_parent: parent, index: None, keep_world: true })?;
    }
    Ok(id)
}

/// Objekt anlegen; `kind` siehe Tabelle in `api.rs`.
#[pyfunction(name = "createObject")]
#[pyo3(signature = (kind, name=None, parent=None, position=None))]
fn create_object(kind: &str, name: Option<&str>, parent: Option<usize>, position: Option<V3>) -> PyResult<usize> {
    let names = || KINDS.iter().map(|k| k.0).collect::<Vec<_>>().join(", ");
    let kind = KINDS.iter().find(|k| k.0 == kind).ok_or_else(|| PyValueError::new_err(format!("kind: {}", names())))?.1;
    ctx(|c| Ok(insert(c, kind, name, parent, position)?.index()))
}

/// PP-Höhenmanipulator mit einer Höhen-Map (PNG, 16-Bit-Graustufen) anlegen.
#[pyfunction(name = "createHeightManipulator")]
#[pyo3(signature = (path, name=None, parent=None, position=None))]
fn create_height_manipulator(path: std::path::PathBuf, name: Option<&str>, parent: Option<usize>, position: Option<V3>) -> PyResult<usize> {
    ctx(|c| {
        let parent = parent.map(|p| node(c, p)).transpose()?;
        let position = Vec3::from(position.unwrap_or_default());
        if !position.is_finite() {
            return Err(PyValueError::new_err("Position muss aus endlichen Zahlen bestehen"));
        }
        let path = height_map_file(c, &path)?;
        let selected = c.map.selection.nodes().to_vec();
        let id = c.map.insert_height_manipulator(&path).map_err(err)?;
        c.map.selection.set(selected);
        Ok(place(c, id, name, parent, position)?.index())
    })
}

fn height_map_file(c: &Context<'_>, path: &std::path::Path) -> PyResult<std::path::PathBuf> {
    let file = c.map.resolve_path(&path.to_string_lossy());
    if file.is_file() { Ok(file) } else { Err(PyValueError::new_err(format!("Datei nicht gefunden: {}", file.display()))) }
}

/// Höhen-Map eines Höhenmanipulators tauschen.
#[pyfunction(name = "setHeightManipulatorFile")]
fn set_height_manipulator_file(n: usize, path: std::path::PathBuf) -> PyResult<()> {
    ctx(|c| {
        let id = node(c, n)?;
        if c.map.kind(id) != scene::NodeKind::HeightManipulator {
            return Err(PyValueError::new_err(format!("{} ist kein Höhenmanipulator", c.map.name(id))));
        }
        let path = height_map_file(c, &path)?;
        c.map.set_height_map(id, &path).map_err(err)
    })
}

/// Nodes in einer neuen TransformGroup zusammenfassen und diese auswählen; die Weltlage bleibt.
#[pyfunction(name = "groupNodes")]
#[pyo3(signature = (nodes, name="Group"))]
fn group_nodes(nodes: Vec<usize>, name: &str) -> PyResult<usize> {
    ctx(|c| {
        let nodes = nodes.into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()?;
        Ok(c.map.group_nodes(&nodes, name).map_err(err)?.index())
    })
}

/// Transformation zurücksetzen, ohne dass sich in der Welt etwas ändert; gibt `[(Node, Grund), …]` der übersprungenen zurück.
#[pyfunction(name = "freezeTransforms")]
#[pyo3(signature = (nodes, translation=true, rotation=true, scale=true, keepInstances=true))]
#[allow(non_snake_case)]
fn freeze_transforms(nodes: Vec<usize>, translation: bool, rotation: bool, scale: bool, keepInstances: bool) -> PyResult<Vec<(usize, &'static str)>> {
    ctx(|c| {
        let nodes = nodes.into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()?;
        let options = scene::freeze::FreezeOptions { translation, rotation, scale, keep_instances: keepInstances };
        let report = c.map.freeze_transforms(&nodes, options).map_err(err)?;
        Ok(report.skipped.into_iter().map(|(n, reason)| (n.index(), reason)).collect())
    })
}

/// Node zum GE-Indexpfad `0>2|1` oder `None`.
#[pyfunction(name = "getNodeByIndexPath")]
fn get_node_by_index_path(path: &str) -> PyResult<Option<usize>> {
    ctx(|c| Ok(c.map.node_by_index_path(path).map(|n| n.index())))
}

/// Alle XML-Attribute als dict (Text).
#[pyfunction(name = "getAttributes")]
fn get_attributes(n: usize) -> PyResult<std::collections::HashMap<String, String>> {
    ctx(|c| Ok(c.map.attrs(node(c, n)?).into_iter().collect()))
}

// ------------------------------------------------------------------ Eigenschaften

fn field(c: &Context<'_>, id: NodeId, name: &str) -> PyResult<&'static FieldSpec> {
    let kind = c.map.kind(id);
    let spec = attributes::field(name).filter(|f| f.applies.matches(kind));
    spec.ok_or_else(|| PyValueError::new_err(format!("{} hat keine Eigenschaft {name} (siehe getProperties)", c.map.tag(id))))
}

fn is_int(kind: FieldKind) -> bool {
    matches!(kind, FieldKind::Num { int: true, .. } | FieldKind::NumAlways { int: true, .. })
}

fn to_json(spec: &FieldSpec, v: FieldValue) -> Value {
    match v {
        FieldValue::Bool(v) => json!(v),
        FieldValue::Num(v) if is_int(spec.kind) => json!(v.round() as i64),
        FieldValue::Num(v) => json!(v),
        FieldValue::Hex(v) => json!(v),
        FieldValue::Text(v) => json!(v),
        FieldValue::Color(v) => json!(v),
        FieldValue::Unset => Value::Null,
    }
}

fn from_json(spec: &FieldSpec, v: &Value) -> PyResult<FieldValue> {
    let expected = match spec.kind {
        FieldKind::Bool { .. } => "True oder False".to_string(),
        k if is_int(k) => "eine ganze Zahl".into(),
        FieldKind::Num { .. } | FieldKind::NumAlways { .. } => "eine Zahl".into(),
        FieldKind::Hex | FieldKind::HexDefault { .. } => "eine Bitmaske (0 bis 0xffffffff)".into(),
        FieldKind::Text => "Text".into(),
        FieldKind::Choice { options, .. } => options.join(", "),
        FieldKind::Color { .. } => "eine Farbe (r, g, b)".into(),
    };
    let value = match (spec.kind, v) {
        (_, Value::Null) => Some(FieldValue::Unset),
        (FieldKind::Bool { .. }, Value::Bool(v)) => Some(FieldValue::Bool(*v)),
        (k, v) if is_int(k) => v.as_i64().map(|v| FieldValue::Num(v as f64)),
        (FieldKind::Num { .. } | FieldKind::NumAlways { .. }, v) => v.as_f64().map(FieldValue::Num),
        (FieldKind::Hex | FieldKind::HexDefault { .. }, v) => v.as_u64().and_then(|v| u32::try_from(v).ok()).map(FieldValue::Hex),
        (FieldKind::Text, Value::String(v)) => Some(FieldValue::Text(v.clone())),
        (FieldKind::Choice { options, .. }, v) => {
            let text = v.as_str().map_or_else(|| v.to_string(), str::to_string);
            options.contains(&text.as_str()).then_some(FieldValue::Text(text))
        }
        (FieldKind::Color { .. }, Value::Array(v)) => {
            let v: Option<Vec<f64>> = v.iter().map(Value::as_f64).collect();
            v.and_then(|v| <[f64; 3]>::try_from(v).ok()).map(FieldValue::Color)
        }
        _ => None,
    };
    value.ok_or_else(|| PyValueError::new_err(format!("{}: erwartet {expected}", spec.name)))
}

/// Alle Eigenschaften, die es für den Node gibt, als dict (`None` = nicht gesetzt, kein Standardwert).
#[pyfunction(name = "getProperties")]
fn get_properties(py: Python<'_>, n: usize) -> PyResult<Py<PyAny>> {
    ctx(|c| {
        let id = node(c, n)?;
        let kind = c.map.kind(id);
        let fields = attributes::FIELDS.iter().filter(|f| f.applies.matches(kind));
        let values: serde_json::Map<String, Value> = fields.map(|f| (f.name.to_string(), to_json(f, c.map.field_value(id, f)))).collect();
        to_py(py, &values)
    })
}

/// Wert mit passendem Typ, ohne Attribut der Standardwert.
#[pyfunction(name = "getProperty")]
fn get_property(py: Python<'_>, n: usize, name: &str) -> PyResult<Py<PyAny>> {
    ctx(|c| {
        let id = node(c, n)?;
        let spec = field(c, id, name)?;
        to_py(py, &to_json(spec, c.map.field_value(id, spec)))
    })
}

/// Wert setzen; der Standardwert und `None` entfernen das Attribut wie im GIANTS Editor.
#[pyfunction(name = "setProperty")]
fn set_property(n: usize, name: &str, value: Bound<'_, PyAny>) -> PyResult<()> {
    ctx(|c| {
        let id = node(c, n)?;
        let spec = field(c, id, name)?;
        let value = from_json(spec, &from_py(&value)?)?;
        match (name, &value) {
            ("type", FieldValue::Text(kind)) => return c.map.set_light_type(id, kind).map_err(err),
            ("compoundChild", FieldValue::Bool(on)) => return c.map.set_compound_child(id, *on).map_err(err),
            _ => {}
        }
        if spec.format(&value) == c.map.attr(id, name) {
            return Ok(());
        }
        let cmd = c.map.field_command(id, spec, &value);
        c.map.execute(cmd).map(|_| ()).map_err(err)
    })
}

/// Eigene Sichtbarkeitsbedingung entfernen („Parent verwenden“).
#[pyfunction(name = "clearVisibilityCondition")]
fn clear_visibility_condition(n: usize) -> PyResult<()> {
    ctx(|c| {
        let id = node(c, n)?;
        c.map.clear_visibility_condition(id).map_err(err)
    })
}

/// `{Gruppe: übersprungene Ziele}`; `groups=None` = alle außer der Transformation.
#[pyfunction(name = "transferAttributes")]
#[pyo3(signature = (source, targets, groups=None))]
fn transfer_attributes(source: usize, targets: OneOrMany, groups: Option<Vec<String>>) -> PyResult<std::collections::HashMap<&'static str, usize>> {
    use scene::attribute_transfer::{Group, Groups};
    let mut set = groups.as_ref().map_or_else(Groups::default, |_| Groups::NONE);
    for name in groups.into_iter().flatten() {
        let names = || Group::ALL.map(Group::key).join(", ");
        let group = Group::ALL.into_iter().find(|g| g.key() == name).ok_or_else(|| PyValueError::new_err(format!("groups: {}", names())))?;
        *set.get_mut(group) = true;
    }
    let targets = match targets {
        OneOrMany::One(n) => vec![n],
        OneOrMany::Many(v) => v,
    };
    ctx(|c| {
        let source = node(c, source)?;
        let targets = targets.into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()?;
        let report = c.map.transfer_attributes(source, &targets, set).map_err(err)?;
        Ok(report.skipped.into_iter().map(|(g, n)| (g.key(), n)).collect())
    })
}

// ------------------------------------------------------------------ Physik

const BODIES: [(&str, RigidBody); 4] =
    [("none", RigidBody::None), ("static", RigidBody::Static), ("dynamic", RigidBody::Dynamic), ("kinematic", RigidBody::Kinematic)];

/// `none`, `static`, `dynamic` oder `kinematic`.
#[pyfunction(name = "getRigidBody")]
fn get_rigid_body(n: usize) -> PyResult<&'static str> {
    ctx(|c| {
        let body = c.map.rigid_body(node(c, n)?);
        Ok(BODIES.iter().find(|b| b.1 == body).expect("vollständig").0)
    })
}

#[pyfunction(name = "setRigidBody")]
fn set_rigid_body(n: usize, kind: &str) -> PyResult<()> {
    let body = BODIES.iter().find(|b| b.0 == kind).ok_or_else(|| PyValueError::new_err("kind: none, static, dynamic oder kinematic"))?.1;
    ctx(|c| {
        let id = node(c, n)?;
        if !attributes::Applies::Group.matches(c.map.kind(id)) {
            return Err(PyValueError::new_err(format!("{} kann kein Rigid Body sein", c.map.tag(id))));
        }
        c.map.set_rigid_body(id, body).map_err(err)
    })
}

/// `(Gruppe, Maske)` des Kollisionsfilters.
#[pyfunction(name = "getCollisionFilter")]
fn get_collision_filter(n: usize) -> PyResult<(u32, u32)> {
    ctx(|c| {
        let id = node(c, n)?;
        let bits = |name| match field(c, id, name).map(|f| c.map.field_value(id, f)) {
            Ok(FieldValue::Hex(v)) => Ok(v),
            Ok(_) => Ok(scene::collision::DEFAULT_FILTER),
            Err(e) => Err(e),
        };
        Ok((bits("collisionFilterGroup")?, bits("collisionFilterMask")?))
    })
}

#[pyfunction(name = "setCollisionFilter")]
fn set_collision_filter(n: usize, group: u32, mask: u32) -> PyResult<()> {
    ctx(|c| {
        let id = node(c, n)?;
        field(c, id, "collisionFilterGroup")?;
        c.map.set_collision_filter(id, group, mask).map_err(err)
    })
}

/// `(Masse, Schwerpunkt)` wie im Attribut-Fenster oder `None` ohne geschlossenes Mesh.
#[pyfunction(name = "getMass")]
fn get_mass(n: usize) -> PyResult<Option<(f64, [f64; 3])>> {
    ctx(|c| Ok(c.map.rigid_body_mass(node(c, n)?)))
}

// ------------------------------------------------------------------ Benutzerattribute

/// Benutzerattribute als dict `Name → Wert` mit passendem Python-Typ.
#[pyfunction(name = "getUserAttributes")]
fn get_user_attributes(py: Python<'_>, n: usize) -> PyResult<Py<PyAny>> {
    ctx(|c| {
        let value = |kind: &str, v: String| match kind {
            "boolean" => json!(v.trim() == "true"),
            "integer" => v.trim().parse::<i64>().map_or(json!(v), |v| json!(v)),
            "float" => v.trim().parse::<f64>().map_or(json!(v), |v| json!(v)),
            _ => json!(v),
        };
        let list = c.map.user_attributes(node(c, n)?);
        to_py(py, &list.into_iter().map(|a| (a.name, value(&a.kind, a.value))).collect::<serde_json::Map<_, _>>())
    })
}

/// Typ eines Benutzerattributs oder `None`.
#[pyfunction(name = "getUserAttributeType")]
fn get_user_attribute_type(n: usize, name: &str) -> PyResult<Option<String>> {
    ctx(|c| Ok(c.map.user_attributes(node(c, n)?).into_iter().find(|a| a.name == name).map(|a| a.kind)))
}

/// Benutzerattribut anlegen oder ändern. Ohne `type` bleibt der bisherige Typ, sonst ergibt er sich aus dem Wert.
#[pyfunction(name = "setUserAttribute")]
#[pyo3(signature = (n, name, value, r#type=None))]
fn set_user_attribute(n: usize, name: &str, value: Bound<'_, PyAny>, r#type: Option<String>) -> PyResult<()> {
    ctx(|c| {
        let id = node(c, n)?;
        let value = from_py(&value)?;
        let natural = match &value {
            Value::Bool(_) => "boolean",
            Value::Number(v) if v.is_f64() => "float",
            Value::Number(_) => "integer",
            Value::String(_) => "string",
            _ => return Err(PyValueError::new_err("Wert: Text, Zahl, True oder False")),
        };
        let old = c.map.user_attributes(id).into_iter().find(|a| a.name == name).map(|a| a.kind);
        let kind = r#type.or(old).unwrap_or_else(|| natural.into());
        let text = match (kind.as_str(), &value) {
            ("string" | "scriptCallback", Value::String(v)) => v.clone(),
            ("boolean", Value::Bool(v)) => v.to_string(),
            ("integer", Value::Number(v)) if !v.is_f64() => v.to_string(),
            ("float", Value::Number(v)) => scene::math::fmt_g(v.as_f64().unwrap_or(0.0) as f32),
            _ if !attributes::USER_ATTR_TYPES.contains(&kind.as_str()) => {
                return Err(PyValueError::new_err(format!("type: {}", attributes::USER_ATTR_TYPES.join(", "))));
            }
            _ => return Err(PyValueError::new_err(format!("{name}: Wert {value} passt nicht zum Typ {kind}"))),
        };
        c.map.set_user_attribute(id, name, &kind, &text).map_err(err)
    })
}

#[pyfunction(name = "removeUserAttribute")]
fn remove_user_attribute(n: usize, name: &str) -> PyResult<()> {
    ctx(|c| {
        let id = node(c, n)?;
        if !c.map.user_attributes(id).iter().any(|a| a.name == name) {
            return Err(PyValueError::new_err(format!("{} hat kein Benutzerattribut {name}", c.map.name(id))));
        }
        c.map.remove_user_attribute(id, name).map_err(err)
    })
}

functions!(
    create_object, create_height_manipulator, set_height_manipulator_file, group_nodes, freeze_transforms, get_node_by_index_path, get_attributes, get_properties, get_property, set_property, clear_visibility_condition, get_rigid_body,
    set_rigid_body, get_collision_filter, set_collision_filter, get_mass, get_user_attributes, get_user_attribute_type, set_user_attribute,
    remove_user_attribute, transfer_attributes,
);
