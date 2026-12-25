//! Gelände formen, Bodentexturen und Foliage malen, Data Planes lesen und schreiben.
//!
//! Punkte sind Welt-Koordinaten `(x, z)` oder `(x, y, z)` (y wird ignoriert). Jeder Aufruf ist ein Pinselstrich.

use scene::brush::{BitsMatch, Brush, BrushShape, Dab, Erosion, HeightOp, Noise, NoiseParams, PaintFilter, PaintOp, PlaneCondition, PlanePaint, RasterMap, ReplaceLimit};
use scene::glam::Vec2;
use scene::{MapDocument, PlaneDef, PlaneKind};
use serde_json::json;

use super::*;

pub(super) fn ground_points(points: Vec<Vec<f32>>) -> PyResult<Vec<Vec2>> {
    let point = |p: Vec<f32>| match p[..] {
        [x, z] | [x, _, z] if x.is_finite() && z.is_finite() => Ok(Vec2::new(x, z)),
        _ => Err(PyValueError::new_err("Punkte als (x, z) oder (x, y, z) angeben")),
    };
    points.into_iter().map(point).collect()
}

fn polygon(points: Vec<Vec<f32>>) -> PyResult<Vec<Vec2>> {
    let p = ground_points(points)?;
    if p.len() < 3 {
        return Err(PyValueError::new_err("Ein Polygon braucht mindestens 3 Punkte"));
    }
    Ok(p)
}

/// Pinselabdrücke einer Punktliste.
struct Pen {
    dabs: Vec<Dab>,
}

impl Pen {
    #[allow(clippy::too_many_arguments)]
    fn new(points: Vec<Vec<f32>>, radius: f32, strength: f32, hardness: f32, shape: &str, connect: bool, seed: u32, noise: Option<(f32, f32, u32)>) -> PyResult<Pen> {
        if !radius.is_finite() || radius <= 0.0 {
            return Err(PyValueError::new_err("radius muss größer als 0 sein"));
        }
        if !(0.0..=1.0).contains(&strength) || !(0.0..=1.0).contains(&hardness) {
            return Err(PyValueError::new_err("strength und hardness liegen zwischen 0 und 1"));
        }
        let shape = match shape {
            "round" => BrushShape::Round,
            "square" => BrushShape::Square,
            _ => return Err(PyValueError::new_err("shape: round oder square")),
        };
        let points = ground_points(points)?;
        let mut centers: Vec<Vec2> = points.first().copied().into_iter().collect();
        for w in points.windows(2) {
            // Abstand wie beim Malen im Viewport
            let steps = if connect { (w[0].distance(w[1]) / (radius * 0.25).max(0.1)).ceil().max(1.0) as usize } else { 1 };
            centers.extend((1..=steps).map(|k| w[0].lerp(w[1], k as f32 / steps as f32)));
        }
        let noise = noise.map(|(frequency, persistence, octaves)| Noise { params: NoiseParams { seed, persistence, frequency, octaves }, only_add: false });
        let dab = |(i, center): (usize, Vec2)| Dab {
            brush: Brush { center, radius, hardness, opacity: strength, shape },
            // 0,1 s: die Stärke wirkt je Abdruck genau einmal (`brush::rate`)
            dt: 1.0 / scene::brush::RATE_PER_SECOND,
            seed: seed.wrapping_add(i as u32 + 1).wrapping_mul(0x9e37_79b9),
            noise,
        };
        Ok(Pen { dabs: centers.into_iter().enumerate().map(dab).collect() })
    }

    /// Alle Abdrücke als ein Strich; Summe der geänderten Texel.
    fn stroke(&self, map: &mut MapDocument, label: &str, f: impl Fn(&mut MapDocument, &Dab) -> Result<usize, SceneError>) -> PyResult<usize> {
        map.with_stroke(label, |m| self.dabs.iter().try_fold(0, |n, d| Ok(n + f(m, d)?))).map_err(err)
    }
}

pub(super) fn op(remove: bool) -> PaintOp {
    if remove { PaintOp::Remove } else { PaintOp::Add }
}

/// Layer-Indizes einer Bodentextur (Name aus `getGroundTextures` oder eines einzelnen Layers).
pub(super) fn texture_layers(c: &Context<'_>, name: &str) -> PyResult<Vec<usize>> {
    let (l, groups) = ground_textures(c)?;
    let group = groups.into_iter().find(|g| g.name.eq_ignore_ascii_case(name)).map(|g| g.layers);
    let found = group.or_else(|| l.layers.iter().position(|x| x.name.eq_ignore_ascii_case(name)).map(|i| vec![i]));
    found.filter(|l| !l.is_empty()).ok_or_else(|| PyValueError::new_err(format!("Bodentextur {name} nicht gefunden")))
}

/// Ein FoliageType in seiner Density Map.
pub(super) struct Foliage {
    def: PlaneDef,
    /// Position + 1.
    index: u32,
}

impl Foliage {
    pub(super) fn find(c: &Context<'_>, name: &str) -> PyResult<Foliage> {
        let defs = c.map.plane_defs().into_iter().filter(|d| d.kind == PlaneKind::Foliage);
        let found = defs.filter_map(|def| {
            let i = def.foliage_types.iter().position(|t| t.eq_ignore_ascii_case(name))?;
            Some(Foliage { def, index: i as u32 + 1 })
        });
        found.into_iter().next().ok_or_else(|| PyValueError::new_err(format!("FoliageType {name} nicht gefunden")))
    }

    fn type_bits(&self) -> u32 {
        self.def.type_index_channels
    }

    fn state_bits(&self) -> u32 {
        self.def.num_channels.max(1).saturating_sub(self.type_bits())
    }

    fn type_match(&self) -> Option<BitsMatch> {
        (self.type_bits() > 0).then(|| BitsMatch { first: 0, num: self.type_bits(), value: self.index })
    }

    pub(super) fn paint(&self, state: u32) -> PyResult<PlanePaint> {
        let max = ::terrain::grid::bit_mask(self.state_bits());
        if state == 0 || state > max {
            return Err(PyValueError::new_err(format!("state liegt zwischen 1 und {max}")));
        }
        let value = if self.type_bits() > 0 { self.index | state << self.type_bits() } else { state };
        Ok(PlanePaint { file_id: self.def.file_id, first: 0, num: self.def.num_channels.max(1), value, remove_where: self.type_match() })
    }
}

/// Wo gemalt werden darf: Neigung (Grad), Bodentextur, Foliage.
pub(super) fn filter(c: &mut Context<'_>, slope: Option<(f32, f32)>, texture: Option<&str>, foliage: Option<&str>) -> PyResult<PaintFilter> {
    if slope.is_some() {
        c.map.load_heightmap().map_err(err)?;
    }
    if texture.is_some() && c.map.terrain_weights().is_none() {
        return Err(PyRuntimeError::new_err("Textur-Weights noch nicht geladen"));
    }
    let on_layers = texture.map(|t| texture_layers(c, t)).transpose()?;
    let condition = |f: Foliage| PlaneCondition { file_id: f.def.file_id, bits: f.type_match().into_iter().collect(), nonzero: true };
    let plane = foliage.map(|f| Foliage::find(c, f).map(condition)).transpose()?;
    Ok(PaintFilter { slope, on_layers, plane })
}

// ------------------------------------------------------------------ Abfragen

/// Lage und Auflösung des Terrains als dict.
#[pyfunction(name = "getTerrainInfo")]
fn get_terrain_info(py: Python<'_>) -> PyResult<Py<PyAny>> {
    ctx(|c| {
        c.map.load_heightmap().map_err(err)?;
        let g = c.map.terrain_geo().ok_or_else(|| PyRuntimeError::new_err("Die Map hat kein Terrain"))?;
        let (w, h) = c.map.heightmap().map(|h| (h.width, h.height)).expect("geladen");
        let info = json!({
            "node": c.map.terrain_node().map(|n| n.index()), "origin": g.origin.to_array(), "size": g.size,
            "unitsPerPixel": g.units_per_pixel, "heightScale": g.height_scale, "width": w, "height": h,
        });
        to_py(py, &info)
    })
}

/// Neigung in Grad an Welt-x/z (`None` außerhalb).
#[pyfunction(name = "getTerrainSlope")]
fn get_terrain_slope(x: f32, z: f32) -> PyResult<Option<f32>> {
    ctx(|c| {
        c.map.load_heightmap().map_err(err)?;
        Ok(c.map.terrain_slope_at(x, z))
    })
}

/// Name des stärksten Textur-Layers an Welt-x/z.
#[pyfunction(name = "getGroundTextureAt")]
fn get_ground_texture_at(x: f32, z: f32) -> PyResult<Option<String>> {
    ctx(|c| {
        let (l, _) = ground_textures(c)?;
        if c.map.terrain_weights().is_none() {
            return Err(PyRuntimeError::new_err("Textur-Weights noch nicht geladen"));
        }
        Ok(c.map.texture_layer_at(x, z).and_then(|i| l.layers.get(i)).map(|l| l.name.clone()))
    })
}

// ------------------------------------------------------------------ Höhe

/// Gelände formen, je Punkt ein Abdruck.
#[pyfunction(name = "sculptTerrain")]
#[pyo3(signature = (points, radius, mode="raise", *, amount=1.0, height=None, limit=None, strength=1.0, hardness=0.5, shape="round", connect=false, noise=None, seed=0, drops=50))]
#[allow(clippy::too_many_arguments)]
fn sculpt_terrain(
    points: Vec<Vec<f32>>, radius: f32, mode: &str, amount: f32, height: Option<f32>, limit: Option<&str>, strength: f32, hardness: f32, shape: &str,
    connect: bool, noise: Option<(f32, f32, u32)>, seed: u32, drops: u32,
) -> PyResult<usize> {
    let mut pen = Pen::new(points, radius, strength, hardness, shape, connect, seed, noise)?;
    let limit = match limit {
        None => ReplaceLimit::None,
        Some("raise") => ReplaceLimit::OnlyRaise,
        Some("lower") => ReplaceLimit::OnlyLower,
        Some(_) => return Err(PyValueError::new_err("limit: raise oder lower")),
    };
    let op = match mode {
        "raise" | "lower" => {
            if !amount.is_finite() || amount < 0.0 {
                return Err(PyValueError::new_err("amount ist eine Höhe in Metern ab 0"));
            }
            // Zeit so wählen, dass die Mitte je Abdruck um `amount · strength` Meter steigt
            let dt = amount / (radius.max(0.25) * scene::brush::RAISE_RATE);
            pen.dabs.iter_mut().for_each(|d| d.dt = dt);
            if mode == "raise" { HeightOp::Raise } else { HeightOp::Lower }
        }
        "smooth" => HeightOp::Smooth,
        "flatten" => match height {
            Some(height) if height.is_finite() => HeightOp::Replace { height, limit },
            _ => return Err(PyValueError::new_err("flatten braucht height (Welthöhe in m)")),
        },
        "erode" => {
            pen.dabs.iter_mut().for_each(|d| d.dt = 1.0);
            HeightOp::Erode(Erosion { drops, ..Default::default() })
        }
        _ => return Err(PyValueError::new_err("mode: raise, lower, smooth, flatten oder erode")),
    };
    ctx(|c| {
        c.map.load_heightmap().map_err(err)?;
        pen.stroke(c.map, "Terrain formen", |m, d| m.brush_heights(d, &op))
    })
}

fn check_rect(x: usize, y: usize, w: usize, h: usize, size: (usize, usize)) -> PyResult<()> {
    let fits = |a: usize, n: usize, size: usize| a.checked_add(n).is_some_and(|e| e <= size);
    if fits(x, w, size.0) && fits(y, h, size.1) {
        Ok(())
    } else {
        Err(PyValueError::new_err(format!("Ausschnitt liegt außerhalb von {} × {} Texeln", size.0, size.1)))
    }
}

/// Breite und Höhe gleich langer Zeilen.
fn rows_size<T>(rows: &[Vec<T>]) -> PyResult<(usize, usize)> {
    let w = rows.first().map_or(0, Vec::len);
    if rows.iter().any(|r| r.len() != w) {
        return Err(PyValueError::new_err("Alle Zeilen müssen gleich lang sein"));
    }
    Ok((w, rows.len()))
}

/// Welthöhen eines Heightmap-Ausschnitts, zeilenweise.
#[pyfunction(name = "getTerrainHeights")]
fn get_terrain_heights(x: usize, y: usize, width: usize, height: usize) -> PyResult<Vec<Vec<f32>>> {
    ctx(|c| {
        c.map.load_heightmap().map_err(err)?;
        let geo = c.map.terrain_geo().ok_or_else(|| PyRuntimeError::new_err("Die Map hat kein Terrain"))?;
        let g = c.map.heightmap().expect("geladen");
        check_rect(x, y, width, height, (g.width, g.height))?;
        let world = |v: &u16| geo.origin.y + *v as f32 / 65535.0 * geo.height_scale;
        Ok((y..y + height).map(|r| g.data[r * g.width + x..][..width].iter().map(world).collect()).collect())
    })
}

/// Welthöhen eines Heightmap-Ausschnitts setzen; gibt die geänderten Texel zurück.
#[pyfunction(name = "setTerrainHeights")]
fn set_terrain_heights(x: usize, y: usize, rows: Vec<Vec<f32>>) -> PyResult<usize> {
    let (w, h) = rows_size(&rows)?;
    if rows.iter().flatten().any(|v| !v.is_finite()) {
        return Err(PyValueError::new_err("Höhen müssen endliche Zahlen sein"));
    }
    ctx(|c| {
        c.map.load_heightmap().map_err(err)?;
        let geo = c.map.terrain_geo().ok_or_else(|| PyRuntimeError::new_err("Die Map hat kein Terrain"))?;
        let size = c.map.heightmap().map(|g| (g.width, g.height)).expect("geladen");
        check_rect(x, y, w, h, size)?;
        let raw = |v: f32| ((v - geo.origin.y) / geo.height_scale * 65535.0).round().clamp(0.0, 65535.0) as u16;
        let edit = |g: &mut ::terrain::Grid<u16>, _: [usize; 4]| {
            for (r, row) in rows.iter().enumerate() {
                let start = (y + r) * g.width + x;
                g.data[start..start + w].iter_mut().zip(row).for_each(|(t, &v)| *t = raw(v));
            }
        };
        c.map.edit_heights("Terrain formen", [x, y, w, h], edit).map_err(err)
    })
}

// ------------------------------------------------------------------ Texturen und Foliage

/// Bodentextur mit dem Pinsel malen oder entfernen.
#[pyfunction(name = "paintGroundTexture")]
#[pyo3(signature = (name, points, radius, *, remove=false, strength=1.0, hardness=1.0, shape="round", connect=false, noise=None, seed=0, slope=None, onTexture=None, onFoliage=None))]
#[allow(clippy::too_many_arguments)]
fn paint_ground_texture(
    name: &str, points: Vec<Vec<f32>>, radius: f32, remove: bool, strength: f32, hardness: f32, shape: &str, connect: bool, noise: Option<(f32, f32, u32)>,
    seed: u32, slope: Option<(f32, f32)>, onTexture: Option<&str>, onFoliage: Option<&str>,
) -> PyResult<usize> {
    let pen = Pen::new(points, radius, strength, hardness, shape, connect, seed, noise)?;
    ctx(|c| {
        let layers = texture_layers(c, name)?;
        let f = filter(c, slope, onTexture, onFoliage)?;
        pen.stroke(c.map, "Textur malen", |m, d| m.brush_texture(d, &layers, op(remove), &f))
    })
}

/// Polygon mit einer Bodentextur füllen.
#[pyfunction(name = "fillGroundTexture")]
#[pyo3(signature = (name, polygon, *, remove=false, slope=None, onTexture=None, onFoliage=None))]
fn fill_ground_texture(name: &str, polygon: Vec<Vec<f32>>, remove: bool, slope: Option<(f32, f32)>, onTexture: Option<&str>, onFoliage: Option<&str>) -> PyResult<usize> {
    let area = self::polygon(polygon)?;
    ctx(|c| {
        let layers = texture_layers(c, name)?;
        let f = filter(c, slope, onTexture, onFoliage)?;
        c.map.fill_texture(&area, &layers, op(remove), &f).map_err(err)
    })
}

/// Foliage an Welt-x/z als `[(Typ, Zustand), …]`, höchstens ein Eintrag je Density Map.
#[pyfunction(name = "getFoliageAt")]
fn get_foliage_at(x: f32, z: f32) -> PyResult<Vec<(String, u32)>> {
    ctx(|c| {
        let mut out = Vec::new();
        for d in c.map.plane_defs().into_iter().filter(|d| d.kind == PlaneKind::Foliage) {
            let v = c.map.plane_value_at(d.file_id, x, z).map_err(err)?.unwrap_or(0);
            let bits = d.type_index_channels;
            let (index, state) = if bits > 0 { (v & ::terrain::grid::bit_mask(bits), v >> bits) } else { ((v != 0) as u32, v) };
            if let Some(name) = (index as usize).checked_sub(1).and_then(|i| d.foliage_types.get(i)) {
                out.push((name.clone(), state));
            }
        }
        Ok(out)
    })
}

/// Foliage mit dem Pinsel malen; `remove=True` entfernt nur diesen Typ.
#[pyfunction(name = "paintFoliage")]
#[pyo3(signature = (name, points, radius, state=1, *, remove=false, strength=1.0, hardness=1.0, shape="round", connect=false, noise=None, seed=0, slope=None, onTexture=None, onFoliage=None))]
#[allow(clippy::too_many_arguments)]
fn paint_foliage(
    name: &str, points: Vec<Vec<f32>>, radius: f32, state: u32, remove: bool, strength: f32, hardness: f32, shape: &str, connect: bool,
    noise: Option<(f32, f32, u32)>, seed: u32, slope: Option<(f32, f32)>, onTexture: Option<&str>, onFoliage: Option<&str>,
) -> PyResult<usize> {
    let pen = Pen::new(points, radius, strength, hardness, shape, connect, seed, noise)?;
    ctx(|c| {
        let paint = Foliage::find(c, name)?.paint(state)?;
        let f = filter(c, slope, onTexture, onFoliage)?;
        pen.stroke(c.map, "Foliage malen", |m, d| m.brush_plane(d, &paint, op(remove), &f))
    })
}

/// Polygon mit Foliage füllen; `remove=True` entfernt nur diesen Typ.
#[pyfunction(name = "fillFoliage")]
#[pyo3(signature = (name, polygon, state=1, *, remove=false, slope=None, onTexture=None, onFoliage=None))]
fn fill_foliage(
    name: &str, polygon: Vec<Vec<f32>>, state: u32, remove: bool, slope: Option<(f32, f32)>, onTexture: Option<&str>, onFoliage: Option<&str>,
) -> PyResult<usize> {
    let area = self::polygon(polygon)?;
    ctx(|c| {
        let paint = Foliage::find(c, name)?.paint(state)?;
        let f = filter(c, slope, onTexture, onFoliage)?;
        c.map.fill_plane(&area, &paint, op(remove), &f).map_err(err)
    })
}

// ------------------------------------------------------------------ Data Planes

/// Data Plane (Name oder Datei-Id) und Kanäle (`group=None` = alle).
pub(super) fn plane_bits(c: &Context<'_>, plane: &Bound<'_, PyAny>, group: Option<&str>) -> PyResult<(PlaneDef, u32, u32)> {
    let defs = c.map.plane_defs();
    let found = match plane.extract::<u32>() {
        Ok(id) => defs.into_iter().find(|d| d.file_id == id),
        Err(_) => {
            let name: String = plane.extract()?;
            defs.into_iter().find(|d| d.name.eq_ignore_ascii_case(&name))
        }
    };
    let def = found.ok_or_else(|| PyValueError::new_err(format!("Data Plane {plane} nicht gefunden")))?;
    let (first, num) = match group {
        Some(g) => def.group(g).map(|g| (g.first_channel, g.num_channels)).ok_or_else(|| PyValueError::new_err(format!("{} hat keine Gruppe {g}", def.name)))?,
        None => (0, def.num_channels.max(1)),
    };
    Ok((def, first, num))
}

pub(super) fn check_value(value: u32, num: u32) -> PyResult<()> {
    let max = ::terrain::grid::bit_mask(num);
    if value > max {
        return Err(PyValueError::new_err(format!("Wert {value} passt nicht in {num} Kanäle (höchstens {max})")));
    }
    Ok(())
}

/// Alle Data Planes (Info-Layer, Feldboden, Foliage) als Liste von dicts.
#[pyfunction(name = "getDataPlanes")]
fn get_data_planes(py: Python<'_>) -> PyResult<Py<PyAny>> {
    ctx(|c| {
        let group = |g: &scene::PlaneGroup| json!({ "name": g.name, "first": g.first_channel, "channels": g.num_channels, "options": g.options });
        let plane = |d: &PlaneDef| {
            json!({
                "id": d.file_id, "name": d.name, "file": d.disk_filename(), "channels": d.num_channels, "typeChannels": d.type_index_channels,
                "kind": match d.kind { PlaneKind::Info => "info", PlaneKind::Detail => "detail", PlaneKind::Foliage => "foliage", PlaneKind::Mask => "mask" },
                "groups": d.groups.iter().map(group).collect::<Vec<_>>(), "foliageTypes": d.foliage_types,
            })
        };
        to_py(py, &c.map.plane_defs().iter().map(plane).collect::<Vec<_>>())
    })
}

/// (Breite, Höhe) einer Data Plane in Pixeln.
#[pyfunction(name = "getDataPlaneSize")]
fn get_data_plane_size(plane: Bound<'_, PyAny>) -> PyResult<(usize, usize)> {
    ctx(|c| {
        let (def, ..) = plane_bits(c, &plane, None)?;
        c.map.load_plane(def.file_id).map_err(err)?;
        let img = c.map.plane(def.file_id).expect("geladen");
        Ok((img.width(), img.height()))
    })
}

/// Wert an Welt-x/z (`None` außerhalb).
#[pyfunction(name = "getDataPlaneValue")]
#[pyo3(signature = (plane, x, z, group=None))]
fn get_data_plane_value(plane: Bound<'_, PyAny>, x: f32, z: f32, group: Option<&str>) -> PyResult<Option<u32>> {
    ctx(|c| {
        let (def, first, num) = plane_bits(c, &plane, group)?;
        let v = c.map.plane_value_at(def.file_id, x, z).map_err(err)?;
        Ok(v.map(|v| (v >> first) & ::terrain::grid::bit_mask(num)))
    })
}

/// Wert des Pixels an Welt-x/z setzen; `False`, wenn außerhalb oder unverändert.
#[pyfunction(name = "setDataPlaneValue")]
#[pyo3(signature = (plane, x, z, value, group=None))]
fn set_data_plane_value(plane: Bound<'_, PyAny>, x: f32, z: f32, value: u32, group: Option<&str>) -> PyResult<bool> {
    ctx(|c| {
        let (def, first, num) = plane_bits(c, &plane, group)?;
        check_value(value, num)?;
        c.map.load_plane(def.file_id).map_err(err)?;
        let geo = c.map.terrain_geo().ok_or_else(|| PyRuntimeError::new_err("Die Map hat kein Terrain"))?;
        let img = c.map.plane(def.file_id).expect("geladen");
        let Some((px, py)) = RasterMap::texels(geo, img.width(), img.height()).texel(Vec2::new(x, z)) else { return Ok(false) };
        let n = c.map.edit_plane(def.file_id, "Malen", [px, py, 1, 1], |img, _| img.set_bits(px, py, first, num, value)).map_err(err)?;
        Ok(n > 0)
    })
}

/// Werte mit dem Pinsel malen; `remove=True` setzt nur Pixel mit diesem Wert auf 0.
#[pyfunction(name = "paintDataPlane")]
#[pyo3(signature = (plane, value, points, radius, group=None, *, remove=false, strength=1.0, hardness=1.0, shape="round", connect=false, noise=None, seed=0, slope=None, onTexture=None, onFoliage=None))]
#[allow(clippy::too_many_arguments)]
fn paint_data_plane(
    plane: Bound<'_, PyAny>, value: u32, points: Vec<Vec<f32>>, radius: f32, group: Option<&str>, remove: bool, strength: f32, hardness: f32, shape: &str,
    connect: bool, noise: Option<(f32, f32, u32)>, seed: u32, slope: Option<(f32, f32)>, onTexture: Option<&str>, onFoliage: Option<&str>,
) -> PyResult<usize> {
    let pen = Pen::new(points, radius, strength, hardness, shape, connect, seed, noise)?;
    ctx(|c| {
        let paint = plane_paint(c, &plane, value, group)?;
        let f = filter(c, slope, onTexture, onFoliage)?;
        pen.stroke(c.map, "Data Plane malen", |m, d| m.brush_plane(d, &paint, op(remove), &f))
    })
}

pub(super) fn plane_paint(c: &Context<'_>, plane: &Bound<'_, PyAny>, value: u32, group: Option<&str>) -> PyResult<PlanePaint> {
    let (def, first, num) = plane_bits(c, plane, group)?;
    check_value(value, num)?;
    Ok(PlanePaint { file_id: def.file_id, first, num, value, remove_where: Some(BitsMatch { first, num, value }) })
}

/// Polygon füllen, Flächenregel wie im GIANTS Editor.
#[pyfunction(name = "fillDataPlane")]
#[pyo3(signature = (plane, value, polygon, group=None, *, remove=false, slope=None, onTexture=None, onFoliage=None))]
#[allow(clippy::too_many_arguments)]
fn fill_data_plane(
    plane: Bound<'_, PyAny>, value: u32, polygon: Vec<Vec<f32>>, group: Option<&str>, remove: bool, slope: Option<(f32, f32)>, onTexture: Option<&str>,
    onFoliage: Option<&str>,
) -> PyResult<usize> {
    let area = self::polygon(polygon)?;
    ctx(|c| {
        let paint = plane_paint(c, &plane, value, group)?;
        let f = filter(c, slope, onTexture, onFoliage)?;
        c.map.fill_plane(&area, &paint, op(remove), &f).map_err(err)
    })
}

/// Werte eines Pixel-Ausschnitts, zeilenweise.
#[pyfunction(name = "getDataPlanePixels")]
#[pyo3(signature = (plane, x, y, width, height, group=None))]
fn get_data_plane_pixels(plane: Bound<'_, PyAny>, x: usize, y: usize, width: usize, height: usize, group: Option<&str>) -> PyResult<Vec<Vec<u32>>> {
    ctx(|c| {
        let (def, first, num) = plane_bits(c, &plane, group)?;
        c.map.load_plane(def.file_id).map_err(err)?;
        let img = c.map.plane(def.file_id).expect("geladen");
        check_rect(x, y, width, height, (img.width(), img.height()))?;
        Ok((y..y + height).map(|r| (x..x + width).map(|p| img.get_bits(p, r, first, num)).collect()).collect())
    })
}

/// Werte eines Pixel-Ausschnitts setzen; gibt die geänderten Pixel zurück.
#[pyfunction(name = "setDataPlanePixels")]
#[pyo3(signature = (plane, x, y, rows, group=None))]
fn set_data_plane_pixels(plane: Bound<'_, PyAny>, x: usize, y: usize, rows: Vec<Vec<u32>>, group: Option<&str>) -> PyResult<usize> {
    let (w, h) = rows_size(&rows)?;
    ctx(|c| {
        let (def, first, num) = plane_bits(c, &plane, group)?;
        rows.iter().flatten().try_for_each(|&v| check_value(v, num))?;
        c.map.load_plane(def.file_id).map_err(err)?;
        let img = c.map.plane(def.file_id).expect("geladen");
        check_rect(x, y, w, h, (img.width(), img.height()))?;
        let edit = |img: &mut scene::PlaneImage, _: [usize; 4]| {
            for (r, row) in rows.iter().enumerate() {
                for (p, &v) in row.iter().enumerate() {
                    img.set_bits(x + p, y + r, first, num, v);
                }
            }
        };
        c.map.edit_plane(def.file_id, "Data Plane ändern", [x, y, w, h], edit).map_err(err)
    })
}

functions!(
    get_terrain_info, get_terrain_slope, get_ground_texture_at, sculpt_terrain, get_terrain_heights, set_terrain_heights, paint_ground_texture,
    fill_ground_texture, get_foliage_at, paint_foliage, fill_foliage, get_data_planes, get_data_plane_size, get_data_plane_value, set_data_plane_value,
    paint_data_plane, fill_data_plane, get_data_plane_pixels, set_data_plane_pixels,
);
