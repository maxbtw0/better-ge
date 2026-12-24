//! Flächen bearbeiten: Streifen entlang von Splines oder die ganze Karte. Jeder Texel wird genau einmal bearbeitet,
//! auch in engen Kurven und wo sich Splines nahe kommen (`scene::brush::area`).

use pyo3::types::PyDict;
use scene::brush::area::{Band, PaintArea, Side, TerrainStrip};
use scene::brush::{BitsMatch, PaintFilter, PlaneCondition, ReplaceLimit};
use scene::spline::Curve;

use super::splines::curve;
use super::terrain::{filter, op, plane_bits, plane_paint, texture_layers, Foliage};
use super::*;

/// Eine Spline oder mehrere als Weltkurven.
fn curves(c: &Context<'_>, nodes: OneOrMany) -> PyResult<Vec<Curve>> {
    nodes.into_vec().into_iter().map(|n| curve(c, n)).collect()
}

/// Gelände auf Splinehöhe bringen, `falloff` = weicher Übergang je Seite.
#[pyfunction(name = "shapeTerrainAlongSpline")]
#[pyo3(signature = (splines, width, falloff=0.0, *, offset=0.0, limit=None))]
fn shape_terrain_along_spline(splines: OneOrMany, width: f32, falloff: f32, offset: f32, limit: Option<&str>) -> PyResult<usize> {
    if !(width >= 0.0 && falloff >= 0.0 && width + falloff <= 2000.0) || !offset.is_finite() {
        return Err(PyValueError::new_err("width und falloff liegen zwischen 0 und 2000 m, offset ist eine Höhe in m"));
    }
    let limit = match limit {
        None => ReplaceLimit::None,
        Some("raise") => ReplaceLimit::OnlyRaise,
        Some("lower") => ReplaceLimit::OnlyLower,
        Some(_) => return Err(PyValueError::new_err("limit: raise oder lower")),
    };
    ctx(|c| {
        let curves = curves(c, splines)?;
        c.map.load_heightmap().map_err(err)?;
        c.map.shape_terrain_along(&curves, &TerrainStrip { width, falloff, offset, limit }).map_err(err)
    })
}

/// Bedingungen `[(plane, group, value), …]`, `value=None` = irgendein Wert außer 0.
fn conditions(c: &Context<'_>, list: &Bound<'_, PyAny>) -> PyResult<Vec<PlaneCondition>> {
    let list: Vec<(Bound<'_, PyAny>, Option<String>, Option<u32>)> = list.extract()?;
    let condition = |(plane, group, value): (Bound<'_, PyAny>, Option<String>, Option<u32>)| {
        let (def, first, num) = plane_bits(c, &plane, group.as_deref())?;
        match value {
            Some(value) => {
                super::terrain::check_value(value, num)?;
                Ok(vec![PlaneCondition { file_id: def.file_id, bits: vec![BitsMatch { first, num, value }], nonzero: false }])
            }
            None if group.is_none() => Ok(vec![PlaneCondition { file_id: def.file_id, bits: vec![], nonzero: true }]),
            None => Err(PyValueError::new_err("Bedingung mit Kanalgruppe braucht einen Wert")),
        }
    };
    Ok(list.into_iter().map(condition).collect::<PyResult<Vec<_>>>()?.into_iter().flatten().collect())
}

/// Optionen der `paint…Area`-Funktionen.
fn options(c: &mut Context<'_>, kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<(PaintArea, PaintFilter, bool)> {
    let mut area = PaintArea::default();
    let mut band = Band { curves: Vec::new(), inner: 0.0, outer: 0.0, side: Side::Both, fray: 0.0 };
    let (mut splines, mut remove) = (false, false);
    let (mut slope, mut texture, mut foliage): (Option<(f32, f32)>, Option<String>, Option<String>) = (None, None, None);
    for (key, v) in kwargs.into_iter().flatten() {
        if v.is_none() {
            continue;
        }
        match key.extract::<String>()?.as_str() {
            "splines" => {
                band.curves = curves(c, v.extract()?)?;
                splines = true;
            }
            "inner" => band.inner = v.extract()?,
            "outer" => band.outer = v.extract()?,
            "side" => {
                band.side = match v.extract::<String>()?.as_str() {
                    "both" => Side::Both,
                    "left" => Side::Left,
                    "right" => Side::Right,
                    _ => return Err(PyValueError::new_err("side: both, left oder right")),
                }
            }
            "fray" => band.fray = v.extract()?,
            "share" => area.share = v.extract()?,
            "patch" => area.patch = v.extract()?,
            "seed" => area.seed = v.extract()?,
            "onPlane" => area.only_on = conditions(c, &v)?,
            "notOnPlane" => area.not_on = conditions(c, &v)?,
            "remove" => remove = v.extract()?,
            "slope" => slope = Some(v.extract()?),
            "onTexture" => texture = Some(v.extract()?),
            "onFoliage" => foliage = Some(v.extract()?),
            other => return Err(PyValueError::new_err(format!("Unbekannte Option {other}"))),
        }
    }
    if splines {
        if !(band.inner >= 0.0 && band.outer > band.inner && band.outer <= 2000.0 && (0.0..=1000.0).contains(&band.fray)) {
            return Err(PyValueError::new_err("Streifen: 0 ≤ inner < outer ≤ 2000 m, fray ab 0"));
        }
        area.band = Some(band);
    }
    if !(area.share.0 <= area.share.1 && area.patch >= 0.0 && area.patch.is_finite()) {
        return Err(PyValueError::new_err("share=(von, bis) zwischen 0 und 1, patch ab 0"));
    }
    let filter = filter(c, slope, texture.as_deref(), foliage.as_deref())?;
    Ok((area, filter, remove))
}

/// Bodentextur auf einer Fläche.
#[pyfunction(name = "paintGroundTextureArea")]
#[pyo3(signature = (name, **options))]
fn paint_ground_texture_area(name: &str, options: Option<Bound<'_, PyDict>>) -> PyResult<usize> {
    ctx(|c| {
        let layers = texture_layers(c, name)?;
        let (area, filter, remove) = self::options(c, options.as_ref())?;
        c.map.paint_texture_area(&area, &layers, op(remove), &filter).map_err(err)
    })
}

/// Foliage auf einer Fläche; `remove=True` entfernt nur diesen Typ.
#[pyfunction(name = "paintFoliageArea")]
#[pyo3(signature = (name, state=1, **options))]
fn paint_foliage_area(name: &str, state: u32, options: Option<Bound<'_, PyDict>>) -> PyResult<usize> {
    ctx(|c| {
        let paint = Foliage::find(c, name)?.paint(state)?;
        let (area, filter, remove) = self::options(c, options.as_ref())?;
        c.map.paint_plane_area(&area, &paint, op(remove), &filter).map_err(err)
    })
}

/// Werte einer Data Plane auf einer Fläche; `remove=True` setzt nur Pixel mit diesem Wert auf 0.
#[pyfunction(name = "paintDataPlaneArea")]
#[pyo3(signature = (plane, value, group=None, **options))]
fn paint_data_plane_area(plane: Bound<'_, PyAny>, value: u32, group: Option<&str>, options: Option<Bound<'_, PyDict>>) -> PyResult<usize> {
    ctx(|c| {
        let paint = plane_paint(c, &plane, value, group)?;
        let (area, filter, remove) = self::options(c, options.as_ref())?;
        c.map.paint_plane_area(&area, &paint, op(remove), &filter).map_err(err)
    })
}

functions!(shape_terrain_along_spline, paint_ground_texture_area, paint_foliage_area, paint_data_plane_area);
