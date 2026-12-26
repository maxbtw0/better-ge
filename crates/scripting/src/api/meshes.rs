//! Kennzahlen und Prüfungen von Meshes (wie im Mesh-Viewer), rein lesend.

use serde_json::json;

use super::*;

/// Kennzahlen eines Mesh-Shapes als dict; `checks` nennt je Befund nur die Anzahl der Stellen.
#[pyfunction(name = "getMeshInfo")]
fn get_mesh_info(py: Python<'_>, n: usize) -> PyResult<Py<PyAny>> {
    ctx(|c| {
        let info = c.map.mesh_info(node(c, n)?).map_err(|e| PyValueError::new_err(english(e)))?;
        let mut value = serde_json::to_value(&info).map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        value["checks"] = info.checks.iter().map(|k| json!({"problem": k.problem, "severity": k.severity, "text": super::english(&k.text), "count": k.items.len()})).collect();
        to_py(py, &value)
    })
}

/// Befunde mit den Nummern der betroffenen Vertices bzw. Dreiecke (`items`).
#[pyfunction(name = "getMeshChecks")]
fn get_mesh_checks(py: Python<'_>, n: usize) -> PyResult<Py<PyAny>> {
    ctx(|c| to_py(py, &c.map.mesh_info(node(c, n)?).map_err(|e| PyValueError::new_err(english(e)))?.checks))
}

functions!(get_mesh_info, get_mesh_checks);
