//! Felder (Field Toolkit) und Pfade des Projekts.

use super::*;

/// Alle Felder unter der Feld-Wurzel.
#[pyfunction(name = "getFields")]
fn get_fields() -> PyResult<Vec<usize>> {
    ctx(|c| Ok(c.map.field_set().fields.iter().map(|f| f.node.index()).collect()))
}

/// Eckpunkte eines Felds in Weltkoordinaten.
#[pyfunction(name = "getFieldPoints")]
fn get_field_points(n: usize) -> PyResult<Vec<V3>> {
    ctx(|c| {
        let id = node(c, n)?;
        let set = c.map.field_set();
        let field = c.map.field_of(id).and_then(|f| set.by_node(f)).ok_or_else(|| PyValueError::new_err(format!("{} ist kein Feld", c.map.name(id))))?;
        Ok(field.points.iter().map(|p| v3(p.world)).collect())
    })
}

/// Feld aus Weltpunkten mit allen Unterelementen wie im Field Toolkit. Punkte und Mitte liegen auf dem Terrain,
/// die Auswahl bleibt. `simplify` = Fläche in m², unter der eine Ecke wegfällt.
#[pyfunction(name = "createField")]
#[pyo3(signature = (points, name=None, simplify=0.0))]
fn create_field(points: Vec<Vec<f32>>, name: Option<&str>, simplify: f32) -> PyResult<usize> {
    let points = super::terrain::ground_points(points)?;
    ctx(|c| {
        let points: Vec<_> = if simplify > 0.0 && points.len() > 3 {
            scene::fields::geom::simplify_vw(&points, simplify).into_iter().map(|i| points[i]).collect()
        } else {
            points
        };
        let ground = |p: scene::glam::Vec2| c.terrain_height.and_then(|h| h(p.x, p.y)).unwrap_or(0.0);
        let on_ground = |p: scene::glam::Vec2| Vec3::new(p.x, ground(p), p.y);
        let center = scene::fields::geom::polylabel(&points, 1.0).or_else(|| points.first().copied()).unwrap_or_default();
        let (world, center): (Vec<Vec3>, Vec3) = (points.iter().map(|&p| on_ground(p)).collect(), on_ground(center));
        let selected = c.map.selection.nodes().to_vec();
        let field = c.map.create_field(&world, center).map_err(err)?;
        c.map.selection.set(selected);
        if let Some(name) = name {
            c.map.rename_field(field, name).map_err(err)?;
        }
        Ok(field.index())
    })
}

/// Feldboden im Polygon der Felder malen (`value`: 2 = gegrubbert, 0 = kein Feld); gibt die geänderten Pixel zurück.
#[pyfunction(name = "paintFieldGround")]
#[pyo3(signature = (fields, value=2))]
fn paint_field_ground(fields: OneOrMany, value: u32) -> PyResult<usize> {
    ctx(|c| {
        let nodes = fields.into_vec().into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()?;
        c.map.paint_field_ground(&nodes, value).map(|r| r.pixels).map_err(err)
    })
}

/// Pfad der geöffneten i3d oder `None`.
#[pyfunction(name = "getMapPath")]
fn get_map_path() -> PyResult<Option<String>> {
    ctx(|c| Ok(c.map.path().map(|p| p.to_string_lossy().replace('\\', "/"))))
}

/// Dateiname aus der i3d (`$data/…`, relativ oder absolut) als absoluter Pfad.
#[pyfunction(name = "resolvePath")]
fn resolve_path(filename: &str) -> PyResult<String> {
    ctx(|c| Ok(c.map.resolve_path(filename).to_string_lossy().replace('\\', "/")))
}

functions!(get_fields, get_field_points, create_field, paint_field_ground, get_map_path, resolve_path);
