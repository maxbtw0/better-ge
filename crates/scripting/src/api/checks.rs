//! Map-Prüfung (Fenster „Map-Prüfung“).

use scene::fields::paint::Severity;
use scene::map_check::{CheckKind, CheckReport, Finding};

use super::*;

/// Prüfungen zu den Namen aus Python (`None` = alle).
fn kinds(names: Option<Vec<String>>) -> PyResult<Vec<CheckKind>> {
    let Some(names) = names else { return Ok(CheckKind::ALL.to_vec()) };
    let find = |n: String| {
        CheckKind::ALL.into_iter().find(|k| k.key() == n).ok_or_else(|| {
            let known: Vec<&str> = CheckKind::ALL.iter().map(|k| k.key()).collect();
            PyValueError::new_err(format!("unknown check {n:?}, possible: {}", known.join(", ")))
        })
    };
    names.into_iter().map(find).collect()
}

fn run(names: Option<Vec<String>>) -> PyResult<CheckReport> {
    let kinds = kinds(names)?;
    ctx(|c| Ok(c.map.check(&kinds)))
}

pub(super) fn severity(s: Severity) -> &'static str {
    match s {
        Severity::Info => "info",
        Severity::Warning => "warning",
        Severity::Error => "error",
    }
}

fn to_dict(py: Python<'_>, f: &Finding) -> PyResult<Py<PyAny>> {
    let d = pyo3::types::PyDict::new(py);
    d.set_item("check", f.kind.key())?;
    d.set_item("severity", severity(f.severity))?;
    d.set_item("node", f.node.map(|n| n.index()))?;
    d.set_item("text", super::english(&f.text))?;
    d.set_item("position", f.at.map(v3))?;
    d.set_item("offset", f.offset)?;
    Ok(d.into_any().unbind())
}

/// Befunde der Map-Prüfung als dicts.
#[pyfunction(name = "checkMap")]
#[pyo3(signature = (checks=None))]
fn check_map(py: Python<'_>, checks: Option<Vec<String>>) -> PyResult<Vec<Py<PyAny>>> {
    run(checks)?.findings.iter().map(|f| to_dict(py, f)).collect()
}

/// Bäume je Art, auch die in referenzierten i3ds.
#[pyfunction(name = "countTrees")]
fn count_trees() -> PyResult<std::collections::BTreeMap<String, usize>> {
    Ok(run(Some(Vec::new()))?.trees)
}

/// Schwebende Bäume, Decals und Parkplätze auf den Boden setzen (`nodes=None`: alle gefundenen).
#[pyfunction(name = "placeOnGround")]
#[pyo3(signature = (nodes=None))]
fn place_on_ground(nodes: Option<Vec<usize>>) -> PyResult<usize> {
    let kinds: Vec<CheckKind> = CheckKind::ALL.into_iter().filter(|k| k.can_be_grounded()).collect();
    ctx(|c| {
        let nodes = nodes.map(|v| v.into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()).transpose()?;
        let mut findings = c.map.check(&kinds).findings;
        findings.retain(|f| nodes.as_ref().is_none_or(|v| f.node.is_some_and(|n| v.contains(&n))));
        c.map.place_on_ground(&findings).map_err(err)
    })
}

#[pyfunction(name = "getStartPoint")]
fn get_start_point() -> PyResult<Option<usize>> {
    ctx(|c| Ok(c.map.start_point().map(|n| n.index())))
}

#[pyfunction(name = "createStartPoint")]
fn create_start_point(x: f32, z: f32) -> PyResult<usize> {
    ctx(|c| c.map.create_start_point(scene::glam::Vec2::new(x, z)).map(|n| n.index()).map_err(err))
}

functions!(check_map, count_trees, place_on_ground, get_start_point, create_start_point);
