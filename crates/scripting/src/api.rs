//! Das Python-Modul `betterGE`, üblicher Import `import betterGE as ge`.
//! Nodes sind ganze Zahlen (interne Node-Ids, gültig bis zur nächsten
//! strukturellen Änderung). `node=None` steht bei den Koordinatenfunktionen für den Weltraum.
//!
//! | Funktion | |
//! |---|---|
//! | `getSelected()` / `setSelection(nodes)` | Auswahl (Auswahlreihenfolge) |
//! | `sortByHierarchy(nodes)` | Baumreihenfolge (Eltern vor Kindern) |
//! | `getRootNodes()`, `getChildren(n)`, `getParent(n)` | Hierarchie (`getParent` → `None` an der Wurzel) |
//! | `findByName(name)` | erster Node mit dem Namen oder `None` |
//! | `getName(n)`, `setName(n, name)`, `getType(n)` | Name, XML-Tag (`Shape`, `TransformGroup`, …) |
//! | `getAttribute(n, name)`, `setAttribute(n, name, value)` | XML-Attribut (`value=None` entfernt) |
//! | `getMaterialSlotName(n, subset=0)`, `setMaterialSlotName(n, name, subset=0)` | Material-Slot-Name eines Shape-Subsets (`.i3d.shapes`) |
//! | `getTranslation(n)`, `getRotation(n)`, `getScale(n)` und die entsprechenden Setter | lokale Transformation (Rotation in Grad) |
//! | `getWorldTranslation(n)` | Weltposition des Pivots |
//! | `worldToLocal(n, x, y, z)`, `localToWorld(n, x, y, z)` | Punkte |
//! | `worldDirectionToLocal(n, x, y, z)`, `localDirectionToWorld(n, x, y, z)` | Richtungen |
//! | `hasTerrain()`, `getTerrainHeight(x, z)` | Terrainhöhe an Welt-x/z (`None` außerhalb) |
//! | `Window(title, width=None, height=None, onClose=None)` | Skriptfenster mit Widgets und Callbacks (siehe [`crate::ui`] / `ui.py`) |
//! | `setClipboard(text)` | Text in die Zwischenablage legen |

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
        return Err(PyRuntimeError::new_err("Better GE: keine Map im aktuellen Python-Kontext geöffnet"));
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

#[pyfunction(name = "getSelected")]
fn get_selection() -> PyResult<Vec<usize>> {
    ctx(|c| Ok(c.map.selection.nodes().iter().filter(|&&n| c.map.is_node(n)).map(|n| n.index()).collect()))
}

#[pyfunction(name = "setSelection")]
fn set_selection(nodes: Vec<usize>) -> PyResult<()> {
    ctx(|c| {
        let ids = nodes.into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()?;
        c.map.selection.set(ids);
        Ok(())
    })
}

#[pyfunction(name = "sortByHierarchy")]
fn sort_by_hierarchy(nodes: Vec<usize>) -> PyResult<Vec<usize>> {
    ctx(|c| {
        let set = nodes.into_iter().map(|n| node(c, n)).collect::<PyResult<std::collections::HashSet<_>>>()?;
        Ok(c.map.nodes().iter().filter(|n| set.contains(n)).map(|n| n.index()).collect())
    })
}

#[pyfunction(name = "getRootNodes")]
fn get_root_nodes() -> PyResult<Vec<usize>> {
    ctx(|c| Ok(c.map.roots().iter().map(|n| n.index()).collect()))
}

#[pyfunction(name = "getChildren")]
fn get_children(n: usize) -> PyResult<Vec<usize>> {
    ctx(|c| Ok(c.map.children(node(c, n)?).iter().map(|n| n.index()).collect()))
}

#[pyfunction(name = "getParent")]
fn get_parent(n: usize) -> PyResult<Option<usize>> {
    ctx(|c| Ok(c.map.parent(node(c, n)?).filter(|&p| c.map.is_node(p)).map(|p| p.index())))
}

#[pyfunction(name = "findByName")]
fn find_by_name(name: &str) -> PyResult<Option<usize>> {
    ctx(|c| Ok(c.map.find_by_name(name).map(|n| n.index())))
}

#[pyfunction(name = "getName")]
fn get_name(n: usize) -> PyResult<String> {
    ctx(|c| Ok(c.map.name(node(c, n)?)))
}

#[pyfunction(name = "setName")]
fn set_name(n: usize, name: String) -> PyResult<()> {
    ctx(|c| {
        let node = node(c, n)?;
        c.map.execute(Command::Rename { node, name }).map(|_| ()).map_err(err)
    })
}

#[pyfunction(name = "getType")]
fn get_type(n: usize) -> PyResult<String> {
    ctx(|c| Ok(c.map.tag(node(c, n)?).to_string()))
}

#[pyfunction(name = "getAttribute")]
fn get_attribute(n: usize, name: &str) -> PyResult<Option<String>> {
    ctx(|c| Ok(c.map.attr(node(c, n)?, name)))
}

#[pyfunction(name = "setAttribute")]
#[pyo3(signature = (n, name, value))]
fn set_attribute(n: usize, name: String, value: Option<String>) -> PyResult<()> {
    ctx(|c| {
        let node = node(c, n)?;
        c.map.execute(Command::SetAttribute { node, name, value }).map(|_| ()).map_err(err)
    })
}

fn shape_id(c: &Context<'_>, n: usize) -> PyResult<u32> {
    let node = node(c, n)?;
    c.map
        .attr(node, "shapeId")
        .and_then(|s| s.trim().parse().ok())
        .ok_or_else(|| PyValueError::new_err(format!("{} hat keine shapeId", c.map.name(node))))
}

#[pyfunction(name = "getMaterialSlotName")]
#[pyo3(signature = (n, subset=0))]
fn get_material_slot_name(n: usize, subset: usize) -> PyResult<String> {
    ctx(|c| {
        let id = shape_id(c, n)?;
        c.map
            .material_slot_name(id, subset)
            .map(str::to_string)
            .ok_or_else(|| PyValueError::new_err(format!("shapeId {id}: kein Subset {subset} (oder Shapes-Version < 9)")))
    })
}

#[pyfunction(name = "setMaterialSlotName")]
#[pyo3(signature = (n, name, subset=0))]
fn set_material_slot_name(n: usize, name: String, subset: usize) -> PyResult<()> {
    ctx(|c| {
        let id = shape_id(c, n)?;
        c.map.set_material_slot_name(id, subset, &name).map_err(err)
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

#[pyfunction(name = "getTranslation")]
fn get_translation(n: usize) -> PyResult<V3> {
    ctx(|c| Ok(v3(c.map.local_transform(node(c, n)?).translation)))
}

#[pyfunction(name = "setTranslation")]
fn set_translation(n: usize, x: f32, y: f32, z: f32) -> PyResult<()> {
    edit_transform(n, |t| t.translation = Vec3::new(x, y, z))
}

#[pyfunction(name = "getRotation")]
fn get_rotation(n: usize) -> PyResult<V3> {
    ctx(|c| Ok(v3(c.map.local_transform(node(c, n)?).rotation_deg)))
}

#[pyfunction(name = "setRotation")]
fn set_rotation(n: usize, x: f32, y: f32, z: f32) -> PyResult<()> {
    edit_transform(n, |t| t.rotation_deg = Vec3::new(x, y, z))
}

#[pyfunction(name = "getScale")]
fn get_scale(n: usize) -> PyResult<V3> {
    ctx(|c| Ok(v3(c.map.local_transform(node(c, n)?).scale)))
}

#[pyfunction(name = "setScale")]
fn set_scale(n: usize, x: f32, y: f32, z: f32) -> PyResult<()> {
    edit_transform(n, |t| t.scale = Vec3::new(x, y, z))
}

#[pyfunction(name = "getWorldTranslation")]
fn get_world_translation(n: usize) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, Some(n))?.w_axis.truncate())))
}

#[pyfunction(name = "worldToLocal")]
fn world_to_local(n: Option<usize>, x: f32, y: f32, z: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, n)?.inverse().transform_point3(Vec3::new(x, y, z)))))
}

#[pyfunction(name = "localToWorld")]
fn local_to_world(n: Option<usize>, x: f32, y: f32, z: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, n)?.transform_point3(Vec3::new(x, y, z)))))
}

#[pyfunction(name = "worldDirectionToLocal")]
fn world_direction_to_local(n: Option<usize>, x: f32, y: f32, z: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, n)?.inverse().transform_vector3(Vec3::new(x, y, z)))))
}

#[pyfunction(name = "localDirectionToWorld")]
fn local_direction_to_world(n: Option<usize>, x: f32, y: f32, z: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, n)?.transform_vector3(Vec3::new(x, y, z)))))
}

// ------------------------------------------------------------------ Terrain

#[pyfunction(name = "hasTerrain")]
fn has_terrain() -> PyResult<bool> {
    ctx(|c| Ok(c.terrain_height.is_some()))
}

#[pyfunction(name = "getTerrainHeight")]
fn get_terrain_height(x: f32, z: f32) -> PyResult<Option<f32>> {
    ctx(|c| match c.terrain_height {
        Some(h) => Ok(h(x, z)),
        None => Err(PyRuntimeError::new_err("kein Terrain geladen")),
    })
}

/// Registriert `betterGE` und den bisherigen Importnamen `bettereditor` im Interpreter.
pub(crate) fn register(py: Python<'_>) -> PyResult<()> {
    let modules = py.import("sys")?.getattr("modules")?;
    if modules.contains("betterGE")? {
        return Ok(());
    }
    let m = PyModule::new(py, "betterGE")?;
    macro_rules! add {
        ($($f:ident),* $(,)?) => { $(
            let function = wrap_pyfunction!($f, &m)?;
            m.add(stringify!($f), &function)?;
            m.add_function(function)?;
        )* };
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
        get_material_slot_name,
        set_material_slot_name,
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
    crate::ui::register(py, &m)?;
    modules.set_item("bettereditor", &m)?;
    modules.set_item("betterGE", m)?;
    Ok(())
}
