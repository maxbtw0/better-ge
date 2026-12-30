//! Umgebungsvorschau: Uhrzeit, Datum, Wetter und die Voreinstellungen der `environment.xml`. Wirkt nur auf die Ansicht,
//! die Map gilt danach nicht als geändert.

use pyo3::types::PyDict;
use scene::environment::xml::{PresetField, PresetKind};
use scene::environment::{sun, Blend, Source, Weather};

use super::*;

/// `"CLOUDY"` oder `("CLOUDY", "RAIN", 0.5)` zum Überblenden.
#[derive(FromPyObject)]
enum BlendArg {
    One(String),
    Two(String, String, f32),
}

fn preset_kind(name: &str) -> PyResult<PresetKind> {
    match name {
        "clouds" => Ok(PresetKind::Clouds),
        "rain" => Ok(PresetKind::Rain),
        _ => Err(PyValueError::new_err(format!("Kind “{name}” does not exist, possible are clouds and rain"))),
    }
}

fn range(name: &str, v: f32, lo: f32, hi: f32) -> PyResult<f32> {
    if (lo..=hi).contains(&v) { Ok(v) } else { Err(PyValueError::new_err(format!("{name} must be between {lo} and {hi}, not {v}"))) }
}

fn blend(c: &Context<'_>, k: PresetKind, arg: BlendArg) -> PyResult<Blend> {
    let b = match arg {
        BlendArg::One(a) => Blend { from: a.clone(), to: a, mix: 0.0 },
        BlendArg::Two(from, to, mix) => Blend { from, to, mix: range("Share", mix, 0.0, 1.0)? },
    };
    let known = c.map.environment().xml.as_ref().map(|x| x.presets(k)).unwrap_or_default();
    for id in [&b.from, &b.to] {
        // Ohne Niederschlag ist der Name leer.
        if !(known.contains(id) || id.is_empty() && k == PresetKind::Rain) {
            return Err(PyValueError::new_err(format!("Preset “{id}” does not exist")));
        }
    }
    Ok(b)
}

/// Stand der Vorschau als dict, mit Herkunft der Werte (`source`: map, basegame oder builtin).
#[pyfunction(name = "getEnvironment")]
fn get_environment(py: Python<'_>) -> PyResult<Py<PyDict>> {
    ctx(|c| {
        c.map.ensure_environment();
        let env = c.map.environment();
        let p = &env.preview;
        let (month, day) = sun::month_day(p.day);
        let (source, file) = match &env.source {
            Source::Map(f) => ("map", Some(f)),
            Source::Basegame(f) => ("basegame", Some(f)),
            _ => ("builtin", None),
        };
        let d = PyDict::new(py);
        d.set_item("enabled", p.enabled)?;
        d.set_item("hour", p.hour)?;
        d.set_item("month", month)?;
        d.set_item("day", day)?;
        d.set_item("season", p.season().key())?;
        d.set_item("weather", p.weather.key())?;
        d.set_item("clouds", (&p.clouds.from, &p.clouds.to, p.clouds.mix))?;
        d.set_item("rain", (&p.rain.from, &p.rain.to, p.rain.mix))?;
        d.set_item("fog", p.fog)?;
        d.set_item("wind", p.wind)?;
        d.set_item("windDirection", p.wind_direction)?;
        d.set_item("snow", p.snow)?;
        d.set_item("wetness", p.wetness)?;
        d.set_item("latitude", env.latitude())?;
        d.set_item("source", source)?;
        d.set_item("filename", file.map(|f| f.display().to_string()))?;
        d.set_item("problems", env.problems.iter().map(super::english).collect::<Vec<_>>())?;
        Ok(d.unbind())
    })
}

/// Genannte Werte der Vorschau ändern. `weather` wählt zuerst passende Wolken, Niederschlag, Wind, Schnee und Nässe,
/// die übrigen Angaben gehen vor. Bei einem ungültigen Wert ändert sich nichts.
#[pyfunction(name = "setEnvironment")]
#[pyo3(signature = (enabled=None, hour=None, month=None, day=None, weather=None, clouds=None, rain=None, fog=None, wind=None, windDirection=None, snow=None, wetness=None))]
#[allow(clippy::too_many_arguments)]
fn set_environment(
    enabled: Option<bool>, hour: Option<f32>, month: Option<u32>, day: Option<u32>, weather: Option<&str>, clouds: Option<BlendArg>, rain: Option<BlendArg>,
    fog: Option<f32>, wind: Option<f32>, windDirection: Option<f32>, snow: Option<f32>, wetness: Option<f32>,
) -> PyResult<()> {
    ctx(|c| {
        c.map.ensure_environment();
        let hour = hour.map(|v| range("hour", v, 0.0, 24.0)).transpose()?;
        let unit = |name: &str, v: Option<f32>| v.map(|v| range(name, v, 0.0, 1.0)).transpose();
        let (fog, wind, snow, wetness) = (unit("fog", fog)?, unit("wind", wind)?, unit("snow", snow)?, unit("wetness", wetness)?);
        let windDirection = windDirection.map(|v| range("windDirection", v, 0.0, 360.0)).transpose()?;
        let now = sun::month_day(c.map.environment().preview.day);
        let m = month.unwrap_or(now.0);
        if !(1..=12).contains(&m) {
            return Err(PyValueError::new_err(format!("month must be between 1 and 12, not {m}")));
        }
        if day.is_some_and(|d| !(1..=sun::days_in_month(m)).contains(&d)) {
            return Err(PyValueError::new_err(format!("Month {m} has {} days", sun::days_in_month(m))));
        }
        let weather = weather
            .map(|w| Weather::ALL.into_iter().find(|x| x.key() == w).ok_or_else(|| PyValueError::new_err(format!("Weather “{w}” does not exist"))))
            .transpose()?;
        let clouds = clouds.map(|b| blend(c, PresetKind::Clouds, b)).transpose()?;
        let rain = rain.map(|b| blend(c, PresetKind::Rain, b)).transpose()?;

        let env = c.map.environment_mut();
        env.preview.day = sun::day_of_year(m, day.unwrap_or(now.1));
        if let Some(w) = weather {
            env.set_weather(w);
        }
        let p = &mut env.preview;
        macro_rules! set { ($($field:ident = $value:expr),*) => { $( if let Some(v) = $value { p.$field = v; } )* } }
        set!(enabled = enabled, hour = hour, clouds = clouds, rain = rain, fog = fog, wind = wind, wind_direction = windDirection, snow = snow, wetness = wetness);
        Ok(())
    })
}

/// Namen der Voreinstellungen; `kind` = `"clouds"` oder `"rain"`.
#[pyfunction(name = "getEnvironmentPresets")]
fn get_environment_presets(kind: &str) -> PyResult<Vec<String>> {
    let k = preset_kind(kind)?;
    ctx(|c| {
        c.map.ensure_environment();
        Ok(c.map.environment().xml.as_ref().map(|x| x.presets(k)).unwrap_or_default())
    })
}

fn preset(c: &Context<'_>, k: PresetKind, name: &str) -> PyResult<()> {
    let known = c.map.environment().xml.as_ref().is_some_and(|x| x.presets(k).iter().any(|p| p == name));
    if known { Ok(()) } else { Err(PyValueError::new_err(format!("Preset “{name}” does not exist"))) }
}

/// Werte einer Voreinstellung als dict.
#[pyfunction(name = "getEnvironmentPreset")]
fn get_environment_preset(py: Python<'_>, kind: &str, name: &str) -> PyResult<Py<PyDict>> {
    let k = preset_kind(kind)?;
    ctx(|c| {
        c.map.ensure_environment();
        preset(c, k, name)?;
        let xml = c.map.environment().xml.as_ref().expect("geprüft");
        let d = PyDict::new(py);
        for f in k.fields() {
            d.set_item(f.key, xml.value(k, name, f).unwrap_or(f.default))?;
        }
        Ok(d.unbind())
    })
}

/// Einen Wert einer Voreinstellung ändern. In die Datei kommt er erst mit `saveEnvironment()`.
#[pyfunction(name = "setEnvironmentPreset")]
fn set_environment_preset(kind: &str, name: &str, key: &str, value: f32) -> PyResult<()> {
    crate::sandbox::desktop_only("Editing environment presets")?;
    let k = preset_kind(kind)?;
    let f: &'static PresetField = k.fields().iter().find(|f| f.key == key).ok_or_else(|| PyValueError::new_err(format!("Value “{key}” does not exist")))?;
    if !value.is_finite() {
        return Err(PyValueError::new_err("The value must be a number"));
    }
    ctx(|c| {
        c.map.ensure_environment();
        preset(c, k, name)?;
        c.map.environment_mut().xml.as_mut().expect("geprüft").set_value(k, name, f, value).map_err(err)
    })
}

/// Geänderte Voreinstellungen in die environment.xml der Map schreiben, liefert ihren Pfad.
#[pyfunction(name = "saveEnvironment")]
fn save_environment() -> PyResult<String> {
    crate::sandbox::desktop_only("Saving environment presets")?;
    ctx(|c| {
        c.map.ensure_environment();
        c.map.save_environment().map(|p| p.display().to_string()).map_err(err)
    })
}

/// Alle ungespeicherten Änderungen an Voreinstellungen verwerfen.
#[pyfunction(name = "revertEnvironment")]
fn revert_environment() -> PyResult<()> {
    ctx(|c| {
        if let Some(x) = c.map.environment_mut().xml.as_mut() {
            x.revert_all();
        }
        Ok(())
    })
}

functions!(
    get_environment, set_environment, get_environment_presets, get_environment_preset, set_environment_preset, save_environment, revert_environment,
);
