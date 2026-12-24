//! Shop-Bilder und Mod-Icons. Gezeichnet wird erst nach dem Skript: Der Renderer sieht die Änderungen des Skripts erst,
//! wenn es fertig ist.

use std::cell::RefCell;
use std::path::PathBuf;

use pyo3::types::PyDict;
use scene::icon::{self, Backdrop, IconJob, IconKind, IconOptions};

use super::*;

thread_local! {
    static JOBS: RefCell<Vec<IconJob>> = const { RefCell::new(Vec::new()) };
}

/// Aufträge des letzten Skripts, siehe [`crate::take_icon_jobs`].
pub(crate) fn take_jobs() -> Vec<IconJob> {
    JOBS.with_borrow_mut(std::mem::take)
}

fn kind_of(kind: &str) -> PyResult<IconKind> {
    match kind {
        "store" => Ok(IconKind::Store),
        "mod" => Ok(IconKind::Mod),
        _ => Err(PyValueError::new_err("kind: store oder mod")),
    }
}

fn apply(o: &mut IconOptions, c: &Context<'_>, options: &Bound<'_, PyDict>) -> PyResult<()> {
    for (key, v) in options {
        let key: String = key.extract()?;
        match key.as_str() {
            "cameraY" => o.camera_y = v.extract()?,
            "cameraX" => o.camera_x = v.extract()?,
            "fov" => o.fov = v.extract()?,
            "light" => o.light = v.extract()?,
            "lightSide" => o.light_side = v.extract()?,
            "lightHeight" => o.light_height = v.extract()?,
            "shadows" => o.shadows = v.extract()?,
            "shadowStrength" => o.shadow_strength = v.extract()?,
            "center" => o.center = v.extract()?,
            "autoHeight" => o.auto_height = v.extract()?,
            "margin" => o.margin = v.extract()?,
            "offset" => o.offset = v.extract()?,
            "renderSize" => o.render_size = v.extract()?,
            "size" => o.size = v.extract()?,
            "background" => {
                o.backdrop = if v.is_none() {
                    Backdrop::Transparent
                } else if let Ok(rgb) = v.extract::<[u8; 3]>() {
                    Backdrop::Color(rgb)
                } else if let Ok(file) = v.extract::<String>() {
                    Backdrop::Image(c.map.resolve_path(&file))
                } else {
                    return Err(PyValueError::new_err("background: None, (r, g, b) von 0 bis 255 oder eine Bilddatei"));
                }
            }
            _ => return Err(PyValueError::new_err(format!("Unbekannte Option: {key}"))),
        }
    }
    Ok(())
}

/// Icon nach dem Skript zeichnen und als `.dds` oder `.png` speichern.
#[pyfunction]
#[pyo3(signature = (path, nodes=None, kind="store", *, overwrite=false, **options))]
fn renderIcon(path: &str, nodes: Option<OneOrMany>, kind: &str, overwrite: bool, options: Option<&Bound<'_, PyDict>>) -> PyResult<String> {
    ctx(|c| {
        let mut o = IconOptions::preset(kind_of(kind)?);
        if let Some(options) = options {
            apply(&mut o, c, options)?;
        }
        let file: PathBuf = c.map.resolve_path(path);
        let ext = file.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        (o.dds, o.png) = match ext.as_str() {
            "dds" => (true, false),
            "png" => (false, true),
            _ => return Err(PyValueError::new_err("path endet auf .dds oder .png")),
        };
        icon::check_target(&file, c.map.path_config(), overwrite).map_err(err)?;
        let nodes = match nodes {
            None => Vec::new(),
            Some(list) => list.into_vec().into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()?,
        };
        let name = file.to_string_lossy().replace('\\', "/");
        JOBS.with_borrow_mut(|j| j.push(IconJob { path: file, nodes, options: o.sanitized(), overwrite }));
        Ok(name)
    })
}

/// Icon-Dateien, die die XMLs des Mods zur offenen i3d nennen.
#[pyfunction]
fn getIconFiles() -> PyResult<Vec<(&'static str, String)>> {
    ctx(|c| {
        let Some(scene) = c.map.path() else { return Ok(Vec::new()) };
        let name = |k| if k == IconKind::Store { "store" } else { "mod" };
        Ok(icon::icon_files(scene, c.map.path_config()).into_iter().map(|f| (name(f.kind), f.path.to_string_lossy().replace('\\', "/"))).collect())
    })
}

functions!(renderIcon, getIconFiles);
