//! Navigationsmeshes erzeugen und auslesen.

use pyo3::types::PyDict;
use scene::navmesh::{Animal, ANIMALS, BASEGAME_MASK, Cull, Params, Sources, TerrainSource};
use serde_json::json;

use super::*;

/// Erzeugt ein Navigationsmesh, Vorgaben wie im Fenster (und im GE). `target` ersetzt ein vorhandenes.
#[pyfunction(name = "createNavMesh")]
#[pyo3(signature = (name="NavMesh", target=None, **options))]
fn create_nav_mesh(name: &str, target: Option<usize>, options: Option<Bound<'_, PyDict>>) -> PyResult<usize> {
    let (mut p, mut s) = (Params::default(), Sources::default());
    let (mut terrain, mut detail, mut layer, mut channels) = (true, 1usize, None::<String>, 1u32);
    let mut nodes: Option<Vec<usize>> = None;
    // Zuerst, damit einzelne Optionen die Vorlage überschreiben
    if let Some(key) = options.as_ref().map(|o| o.get_item("animal")).transpose()?.flatten() {
        let key: String = key.extract()?;
        let known = || ANIMALS.map(|a| a.key).join(", ");
        p = Animal::find(&key).ok_or_else(|| PyValueError::new_err(format!("animal: {}", known())))?.params(p);
        s.mask = BASEGAME_MASK;
    }
    for (key, v) in options.iter().flat_map(|o| o.iter()) {
        let key: String = key.extract()?;
        let slot = match key.as_str() {
            "cellSize" => &mut p.cell_size,
            "cellHeight" => &mut p.cell_height,
            "agentHeight" => &mut p.agent_height,
            "agentRadius" => &mut p.agent_radius,
            "maxClimb" => &mut p.agent_max_climb,
            "maxSlope" => &mut p.agent_max_slope,
            "minRegionSize" => &mut p.min_region_size,
            "mergeRegionSize" => &mut p.merge_region_size,
            "maxEdgeLength" => &mut p.max_edge_length,
            "maxEdgeError" => &mut p.max_edge_error,
            other => {
                match other {
                    "animal" => {}
                    "mask" => s.mask = v.extract()?,
                    "nodes" => nodes = v.extract()?,
                    "terrain" => terrain = v.extract()?,
                    "terrainStep" => detail = v.extract()?,
                    "infoLayer" => layer = v.extract()?,
                    "infoChannels" => channels = v.extract()?,
                    _ => return Err(PyValueError::new_err(format!("createNavMesh: unbekannte Option {other}"))),
                }
                continue;
            }
        };
        *slot = v.extract()?;
    }
    ctx(|c| {
        let target = target.map(|t| node(c, t)).transpose()?;
        if target.is_some_and(|t| c.map.tag(t) != "NavigationMesh") {
            return Err(PyValueError::new_err("createNavMesh: target ist kein NavigationMesh"));
        }
        if let Some(nodes) = nodes {
            if nodes.is_empty() {
                return Err(PyValueError::new_err("createNavMesh: nodes ist leer"));
            }
            s.roots = nodes.into_iter().map(|n| node(c, n)).collect::<PyResult<_>>()?;
        }
        let cull = layer.map(|layer| Cull { layer, channels });
        s.terrain = terrain.then_some(TerrainSource { step: detail.max(1), cull });
        let geometry = c.map.navmesh_geometry(&s, target).map_err(err)?;
        if let Some(l) = geometry.missing_layer {
            return Err(PyValueError::new_err(format!("createNavMesh: Info-Layer {l} fehlt")));
        }
        let built = geometry.build(&p).map_err(err)?;
        c.map.set_navmesh(target, name, &p, &built).map(|n| n.index()).map_err(err)
    })
}

/// Ecken in Weltkoordinaten, Polygone und ihre Nachbarn als dict oder `None` ohne Mesh.
#[pyfunction(name = "getNavMesh")]
fn get_nav_mesh(py: Python<'_>, n: usize) -> PyResult<Option<Py<PyAny>>> {
    ctx(|c| {
        let id = node(c, n)?;
        let (Some(mesh), Some(world)) = (c.map.navmesh(id), c.map.world_matrix(id)) else { return Ok(None) };
        let neighbours = |p: &shapes::NavPoly| p.neighbours.iter().map(|&o| (o != u16::MAX).then_some(o)).collect::<Vec<_>>();
        let value = json!({
            "cellSize": mesh.cell_size,
            "cellHeight": mesh.cell_height,
            "vertices": mesh.vertices.iter().map(|&v| world.transform_point3(v.into()).to_array()).collect::<Vec<_>>(),
            "polygons": mesh.polys.iter().map(|p| &p.vertices).collect::<Vec<_>>(),
            "neighbours": mesh.polys.iter().map(neighbours).collect::<Vec<_>>(),
        });
        to_py(py, &value).map(Some)
    })
}

functions!(create_nav_mesh, get_nav_mesh);
