//! Shop-Bilder und Mod-Icons. Gezeichnet wird erst nach dem Skript: Der Renderer sieht die Änderungen des Skripts erst,
//! wenn es fertig ist.

use std::cell::RefCell;
use std::path::PathBuf;

use pyo3::types::PyDict;
use scene::icon::{self, Backdrop, IconJob, IconKind, IconOptions};

use super::*;

/// Farbe einer Farbgruppe: Name aus `brandMaterialTemplates.xml` oder lineares RGB von 0 bis 1.
#[derive(Clone, Debug, PartialEq, FromPyObject)]
pub enum PreviewColor {
    Name(String),
    Rgb([f32; 3]),
}

/// Auftrag aus `ge.setConfigPreview` für das Fenster „Config-Preview“.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigPreview {
    pub enabled: bool,
    /// `None` = die schon gewählte bzw. zur i3d passende XML.
    pub xml: Option<PathBuf>,
    /// (Gruppe wie `wheelConfiguration`, Variante ab 1)
    pub configs: Vec<(String, usize)>,
    /// (Farbgruppe wie `rimColorConfiguration`, Farbe)
    pub colors: Vec<(String, PreviewColor)>,
    /// Reifenhersteller und -modell, z. B. `TRELLEBORG` und `TM900`.
    pub brand: Option<String>,
    pub tire: Option<String>,
    /// Stellungen von 0 (Transport) bis 1 (Arbeit).
    pub fold: Option<f32>,
    pub pipe: Option<f32>,
}

thread_local! {
    static PREVIEW: RefCell<Option<ConfigPreview>> = const { RefCell::new(None) };
    static JOBS: RefCell<Vec<IconJob>> = const { RefCell::new(Vec::new()) };
}

/// Aufträge des letzten Skripts, siehe [`crate::take_icon_jobs`].
pub(crate) fn take_jobs() -> Vec<IconJob> {
    JOBS.with_borrow_mut(std::mem::take)
}

pub(crate) fn take_preview() -> Option<ConfigPreview> {
    PREVIEW.with_borrow_mut(Option::take)
}

/// Fahrzeugkonfiguration am offenen Modell zeigen, die i3d bleibt unverändert.
#[pyfunction]
#[pyo3(signature = (enabled=true, xml=None, configs=None, *, colors=None, brand=None, tire=None, fold=None, pipe=None))]
#[allow(clippy::too_many_arguments)]
fn setConfigPreview(enabled: bool, xml: Option<&str>, configs: Option<std::collections::BTreeMap<String, usize>>, colors: Option<std::collections::BTreeMap<String, PreviewColor>>, brand: Option<String>, tire: Option<String>, fold: Option<f32>, pipe: Option<f32>) -> PyResult<()> {
    crate::sandbox::desktop_only("Configuration preview")?;
    ctx(|c| {
        let xml = xml.map(|x| c.map.resolve_path(x));
        xml.as_deref().map_or(Ok(()), check_read)?;
        if let Some(x) = xml.as_ref().filter(|x| !x.is_file()) {
            return Err(PyValueError::new_err(format!("{} missing", x.display())));
        }
        if [fold, pipe].into_iter().flatten().any(|v| !(0.0..=1.0).contains(&v)) {
            return Err(PyValueError::new_err("fold and pipe are between 0 and 1"));
        }
        let configs: Vec<_> = configs.unwrap_or_default().into_iter().collect();
        if configs.iter().any(|c| c.1 == 0) {
            return Err(PyValueError::new_err("Variants count from 1"));
        }
        let colors: Vec<_> = colors.unwrap_or_default().into_iter().collect();
        if colors.iter().any(|(_, c)| matches!(c, PreviewColor::Rgb(rgb) if !rgb.iter().all(|v| (0.0..=1.0).contains(v)))) {
            return Err(PyValueError::new_err("Colors: name of a brand color or (r, g, b) from 0 to 1"));
        }
        PREVIEW.with_borrow_mut(|p| *p = Some(ConfigPreview { enabled, xml, configs, colors, brand, tire, fold, pipe }));
        Ok(())
    })
}

fn kind_of(kind: &str) -> PyResult<IconKind> {
    match kind {
        "store" => Ok(IconKind::Store),
        "mod" => Ok(IconKind::Mod),
        _ => Err(PyValueError::new_err("kind: store or mod")),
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
                    let file = c.map.resolve_path(&file);
                    check_read(&file)?;
                    Backdrop::Image(file)
                } else {
                    return Err(PyValueError::new_err("background: None, (r, g, b) from 0 to 255 or an image file"));
                }
            }
            _ => return Err(PyValueError::new_err(format!("Unknown option: {key}"))),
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
            _ => return Err(PyValueError::new_err("path ends with .dds or .png")),
        };
        check_write(&file)?;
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

functions!(renderIcon, getIconFiles, setConfigPreview);
