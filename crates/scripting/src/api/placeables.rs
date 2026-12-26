//! Gesetzte Gebäude der Map, `placeables.xml` und Baugrenze (Fenster „Placeables der Map“).

use scene::glam::{Vec2, Vec3};
use scene::map_placeables::{MapFile, PlacedNode};

use super::*;

/// Gesetzte Gebäude als dicts.
#[pyfunction(name = "getPlaceables")]
fn get_placeables(py: Python<'_>) -> PyResult<Vec<Py<PyAny>>> {
    let placed = ctx(|c| Ok(c.map.placed_nodes()))?;
    let dict = |p: PlacedNode| -> PyResult<Py<PyAny>> {
        let d = pyo3::types::PyDict::new(py);
        d.set_item("node", p.node.index())?;
        d.set_item("name", p.name)?;
        d.set_item("uniqueId", p.unique_id)?;
        d.set_item("xmlFilename", p.xml_filename)?;
        Ok(d.into_any().unbind())
    };
    placed.into_iter().map(dict).collect()
}

/// Befunde als `(severity, text, node)`.
#[pyfunction(name = "checkPlaceables")]
fn check_placeables() -> PyResult<Vec<(String, String, Option<usize>)>> {
    ctx(|c| {
        let list = c.map.check_placeables();
        Ok(list.into_iter().map(|i| (super::checks::severity(i.severity).to_string(), super::english(i.text), i.node.map(|n| n.index()))).collect())
    })
}

#[pyfunction(name = "placePlaceable")]
#[pyo3(signature = (xml, x, y, z, yaw=0.0, reference=true))]
fn place_placeable(xml: &str, x: f32, y: f32, z: f32, yaw: f32, reference: bool) -> PyResult<usize> {
    ctx(|c| {
        let xml = c.map.resolve_path(xml);
        check_read(&xml)?;
        c.map.place_placeable(&xml, Vec3::new(x, y, z), yaw, reference).map(|n| n.index()).map_err(err)
    })
}

#[pyfunction(name = "duplicatePlaceable")]
fn duplicate_placeable(node: usize) -> PyResult<usize> {
    ctx(|c| {
        let n = super::node(c, node)?;
        c.map.duplicate_placeable(n).map(|n| n.index()).map_err(err)
    })
}

/// Ergänzt `uniqueId` und Einträge, gibt beide Anzahlen zurück.
#[pyfunction(name = "completePlaceables")]
fn complete_placeables() -> PyResult<(usize, usize)> {
    ctx(|c| c.map.complete_placeables().map(|done| (done.ids, done.entries)).map_err(err))
}

#[pyfunction(name = "removeOrphanedPlaceables")]
fn remove_orphaned_placeables() -> PyResult<usize> {
    ctx(|c| {
        c.map.load_map_files();
        c.map.remove_orphaned_entries().map_err(err)
    })
}

/// Pfad der `placeables.xml` der Map.
#[pyfunction(name = "getPlaceablesFile")]
fn get_placeables_file() -> PyResult<Option<String>> {
    ctx(|c| {
        c.map.load_map_files();
        Ok(c.map.map_file(MapFile::Placeables).map(|f| f.path.to_string_lossy().replace('\\', "/")))
    })
}

#[pyfunction(name = "getBuildBoundary")]
fn get_build_boundary() -> PyResult<Option<Vec<(f32, f32)>>> {
    ctx(|c| {
        c.map.load_map_files();
        Ok(c.map.boundary().map(|b| b.iter().map(|p| (p.x, p.y)).collect()))
    })
}

#[pyfunction(name = "setBuildBoundary")]
#[pyo3(signature = (points=None))]
fn set_build_boundary(points: Option<Vec<(f32, f32)>>) -> PyResult<()> {
    let points: Vec<Vec2> = points.unwrap_or_default().into_iter().map(Vec2::from).collect();
    ctx(|c| c.map.set_boundary(&points).map_err(err))
}

functions!(
    get_placeables,
    check_placeables,
    place_placeable,
    duplicate_placeable,
    complete_placeables,
    remove_orphaned_placeables,
    get_placeables_file,
    get_build_boundary,
    set_build_boundary
);
