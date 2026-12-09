//! Das Python-Modul `bettereditor`. Nodes sind ganze Zahlen (interne Node-Ids, gültig bis zur nächsten
//! strukturellen Änderung). `node=None` steht bei den Koordinatenfunktionen für den Weltraum.
//!
//! | Funktion | |
//! |---|---|
//! | `get_selection()` / `set_selection(nodes)` | Auswahl (Auswahlreihenfolge) |
//! | `sort_by_hierarchy(nodes)` | Baumreihenfolge (Eltern vor Kindern) |
//! | `get_root_nodes()`, `get_children(n)`, `get_parent(n)` | Hierarchie (`get_parent` → `None` an der Wurzel) |
//! | `find_by_name(name)` | erster Node mit dem Namen oder `None` |
//! | `get_name(n)`, `set_name(n, name)`, `get_type(n)` | Name, XML-Tag (`Shape`, `TransformGroup`, …) |
//! | `get_attribute(n, name)`, `set_attribute(n, name, value)` | XML-Attribut (`value=None` entfernt) |
//! | `get_translation/rotation/scale(n)`, `set_…(n, x, y, z)` | lokale Transformation (Rotation in Grad) |
//! | `get_world_translation(n)` | Weltposition des Pivots |
//! | `world_to_local(n, x, y, z)`, `local_to_world(n, x, y, z)` | Punkte |
//! | `world_direction_to_local(n, x, y, z)`, `local_direction_to_world(n, x, y, z)` | Richtungen |
//! | `has_terrain()`, `get_terrain_height(x, z)` | Terrainhöhe an Welt-x/z (`None` außerhalb) |

use std::cell::Cell;

use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::wrap_pyfunction;
use scene::glam::{Mat4, Vec3};
use scene::{Command, NodeId, SceneError};

use crate::Context;

thread_local! {
    static CTX: Cell<*mut Context<'static>> = const { Cell::new(std::ptr::null_mut()) };
}

/// Macht `ctx` für die Modulfunktionen verfügbar, solange `f` läuft.
pub(crate) fn with_context<R>(mut ctx: Context<'_>, f: impl FnOnce() -> R) -> R {
    struct Reset(*mut Context<'static>);
    impl Drop for Reset {
        fn drop(&mut self) {
            CTX.with(|c| c.set(self.0));
        }
    }
    // Lebensdauer wird gelöscht; der Zeiger ist nur innerhalb dieses Aufrufs gesetzt.
    let ptr = (&mut ctx as *mut Context<'_>).cast::<Context<'static>>();
    let _reset = Reset(CTX.with(|c| c.replace(ptr)));
    f()
}

fn ctx<R>(f: impl FnOnce(&mut Context<'_>) -> PyResult<R>) -> PyResult<R> {
    let p = CTX.with(|c| c.get());
    if p.is_null() {
        return Err(PyRuntimeError::new_err("bettereditor: kein Skriptlauf aktiv"));
    }
    // SAFETY: gesetzt von `with_context` für die Dauer des Skriptlaufs (gleicher Thread, keine Rekursion).
    f(unsafe { &mut *p })
}

fn node(c: &Context<'_>, n: usize) -> PyResult<NodeId> {
    let id = NodeId::from_index(n);
    if c.map.is_node(id) {
        Ok(id)
    } else {
        Err(PyValueError::new_err(format!("{n} ist kein Scene-Node")))
    }
}

fn err(e: SceneError) -> PyErr {
    PyRuntimeError::new_err(e.to_string())
}

type V3 = (f32, f32, f32);

fn v3(v: Vec3) -> V3 {
    (v.x, v.y, v.z)
}

/// Weltmatrix eines Nodes; `None` = Welt.
fn frame(c: &Context<'_>, n: Option<usize>) -> PyResult<Mat4> {
    match n {
        None => Ok(Mat4::IDENTITY),
        Some(n) => {
            let id = node(c, n)?;
            Ok(c.map.world_matrix(id).unwrap_or(Mat4::IDENTITY))
        }
    }
}

// ------------------------------------------------------------------ Auswahl/Hierarchie

#[pyfunction]
fn get_selection() -> PyResult<Vec<usize>> {
    ctx(|c| Ok(c.map.selection.nodes().iter().filter(|&&n| c.map.is_node(n)).map(|n| n.index()).collect()))
}

#[pyfunction]
fn set_selection(nodes: Vec<usize>) -> PyResult<()> {
    ctx(|c| {
        let ids = nodes.into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()?;
        c.map.selection.set(ids);
        Ok(())
    })
}

#[pyfunction]
fn sort_by_hierarchy(nodes: Vec<usize>) -> PyResult<Vec<usize>> {
    ctx(|c| {
        let set = nodes.into_iter().map(|n| node(c, n)).collect::<PyResult<std::collections::HashSet<_>>>()?;
        Ok(c.map.nodes().iter().filter(|n| set.contains(n)).map(|n| n.index()).collect())
    })
}

#[pyfunction]
fn get_root_nodes() -> PyResult<Vec<usize>> {
    ctx(|c| Ok(c.map.roots().iter().map(|n| n.index()).collect()))
}

#[pyfunction]
fn get_children(n: usize) -> PyResult<Vec<usize>> {
    ctx(|c| Ok(c.map.children(node(c, n)?).iter().map(|n| n.index()).collect()))
}

#[pyfunction]
fn get_parent(n: usize) -> PyResult<Option<usize>> {
    ctx(|c| Ok(c.map.parent(node(c, n)?).filter(|&p| c.map.is_node(p)).map(|p| p.index())))
}

#[pyfunction]
fn find_by_name(name: &str) -> PyResult<Option<usize>> {
    ctx(|c| Ok(c.map.find_by_name(name).map(|n| n.index())))
}

#[pyfunction]
fn get_name(n: usize) -> PyResult<String> {
    ctx(|c| Ok(c.map.name(node(c, n)?)))
}

#[pyfunction]
fn set_name(n: usize, name: String) -> PyResult<()> {
    ctx(|c| {
        let node = node(c, n)?;
        c.map.execute(Command::Rename { node, name }).map(|_| ()).map_err(err)
    })
}

#[pyfunction]
fn get_type(n: usize) -> PyResult<String> {
    ctx(|c| Ok(c.map.tag(node(c, n)?).to_string()))
}

#[pyfunction]
fn get_attribute(n: usize, name: &str) -> PyResult<Option<String>> {
    ctx(|c| Ok(c.map.attr(node(c, n)?, name)))
}

#[pyfunction]
#[pyo3(signature = (n, name, value))]
fn set_attribute(n: usize, name: String, value: Option<String>) -> PyResult<()> {
    ctx(|c| {
        let node = node(c, n)?;
        c.map.execute(Command::SetAttribute { node, name, value }).map(|_| ()).map_err(err)
    })
}

// ------------------------------------------------------------------ Transformation

fn edit_transform(n: usize, f: impl FnOnce(&mut scene::Transform)) -> PyResult<()> {
    ctx(|c| {
        let node = node(c, n)?;
        let mut transform = c.map.local_transform(node);
        f(&mut transform);
        c.map.execute(Command::SetTransform { node, transform }).map(|_| ()).map_err(err)
    })
}

#[pyfunction]
fn get_translation(n: usize) -> PyResult<V3> {
    ctx(|c| Ok(v3(c.map.local_transform(node(c, n)?).translation)))
}

#[pyfunction]
fn set_translation(n: usize, x: f32, y: f32, z: f32) -> PyResult<()> {
    edit_transform(n, |t| t.translation = Vec3::new(x, y, z))
}

#[pyfunction]
fn get_rotation(n: usize) -> PyResult<V3> {
    ctx(|c| Ok(v3(c.map.local_transform(node(c, n)?).rotation_deg)))
}

#[pyfunction]
fn set_rotation(n: usize, x: f32, y: f32, z: f32) -> PyResult<()> {
    edit_transform(n, |t| t.rotation_deg = Vec3::new(x, y, z))
}

#[pyfunction]
fn get_scale(n: usize) -> PyResult<V3> {
    ctx(|c| Ok(v3(c.map.local_transform(node(c, n)?).scale)))
}

#[pyfunction]
fn set_scale(n: usize, x: f32, y: f32, z: f32) -> PyResult<()> {
    edit_transform(n, |t| t.scale = Vec3::new(x, y, z))
}

#[pyfunction]
fn get_world_translation(n: usize) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, Some(n))?.w_axis.truncate())))
}

#[pyfunction]
fn world_to_local(n: Option<usize>, x: f32, y: f32, z: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, n)?.inverse().transform_point3(Vec3::new(x, y, z)))))
}

#[pyfunction]
fn local_to_world(n: Option<usize>, x: f32, y: f32, z: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, n)?.transform_point3(Vec3::new(x, y, z)))))
}

#[pyfunction]
fn world_direction_to_local(n: Option<usize>, x: f32, y: f32, z: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, n)?.inverse().transform_vector3(Vec3::new(x, y, z)))))
}

#[pyfunction]
fn local_direction_to_world(n: Option<usize>, x: f32, y: f32, z: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, n)?.transform_vector3(Vec3::new(x, y, z)))))
}

// ------------------------------------------------------------------ Terrain

#[pyfunction]
fn has_terrain() -> PyResult<bool> {
    ctx(|c| Ok(c.terrain_height.is_some()))
}

#[pyfunction]
fn get_terrain_height(x: f32, z: f32) -> PyResult<Option<f32>> {
    ctx(|c| match c.terrain_height {
        Some(h) => Ok(h(x, z)),
        None => Err(PyRuntimeError::new_err("kein Terrain geladen")),
    })
}

/// Legt das Modul `bettereditor` in `sys.modules` ab (einmal pro Interpreter).
pub(crate) fn register(py: Python<'_>) -> PyResult<()> {
    let modules = py.import("sys")?.getattr("modules")?;
    if modules.contains("bettereditor")? {
        return Ok(());
    }
    let m = PyModule::new(py, "bettereditor")?;
    macro_rules! add {
        ($($f:ident),* $(,)?) => { $( m.add_function(wrap_pyfunction!($f, &m)?)?; )* };
    }
    add!(
        get_selection,
        set_selection,
        sort_by_hierarchy,
        get_root_nodes,
        get_children,
        get_parent,
        find_by_name,
        get_name,
        set_name,
        get_type,
        get_attribute,
        set_attribute,
        get_translation,
        set_translation,
        get_rotation,
        set_rotation,
        get_scale,
        set_scale,
        get_world_translation,
        world_to_local,
        local_to_world,
        world_direction_to_local,
        local_direction_to_world,
        has_terrain,
        get_terrain_height,
    );
    modules.set_item("bettereditor", m)?;
    Ok(())
}
