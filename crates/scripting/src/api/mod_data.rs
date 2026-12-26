//! Mod-Daten: `modDesc.xml` und Shop-XMLs des Mods, zu dem die offene i3d gehört.

use std::path::Path;

use scene::mod_data::{self as md, StoreItem};
use serde_json::{json, Map, Value};

use super::*;

/// Mod-Daten laden, falls noch nicht geschehen.
fn open(c: &mut Context<'_>) -> PyResult<()> {
    if c.map.mod_data().is_none() && !c.map.open_mod_data().map_err(err)?.0 {
        return Err(PyRuntimeError::new_err("The I3D does not belong to a mod (no modDesc.xml in the folders above)"));
    }
    Ok(())
}

fn with_mod<R>(f: impl FnOnce(&mut Context<'_>) -> PyResult<R>) -> PyResult<R> {
    ctx(|c| {
        open(c)?;
        f(c)
    })
}

fn texts(list: Vec<(String, String)>) -> Value {
    Value::Object(list.into_iter().map(|(l, t)| (l, json!(t))).collect::<Map<_, _>>())
}

fn store_item(c: &Context<'_>, xml: &str) -> PyResult<StoreItem> {
    let same = |i: &StoreItem| i.xml.replace('\\', "/").eq_ignore_ascii_case(&xml.replace('\\', "/"));
    c.map.store_items().into_iter().find(same).ok_or_else(|| PyValueError::new_err(format!("Not a shop entry: {xml}")))
}

fn unknown(key: &str, known: &str) -> PyErr {
    PyValueError::new_err(format!("Unknown entry “{key}”, possible: {known}"))
}

/// Alle Angaben als dict.
#[pyfunction(name = "getModData")]
fn get_mod_data(py: Python<'_>) -> PyResult<Py<PyAny>> {
    with_mod(|c| {
        let (m, d) = (c.map.mod_data().expect("geladen"), c.map.mod_desc().expect("geladen"));
        let r = d.root();
        let multiplayer = d.find(r, "multiplayer").is_some_and(|n| md::attribute(d, n, "supported") == "true");
        let items = c.map.store_items().into_iter().map(|i| {
            let s = c.map.store_data(&i);
            let mut v = json!({ "xml": i.xml });
            if let Some(s) = s {
                v = json!({ "xml": i.xml, "kind": s.kind, "name": texts(s.name), "price": s.price, "category": s.category, "image": s.image });
            }
            v
        });
        let maps = c.map.mod_maps().into_iter().map(|m| {
            let mut v = json!({ "id": m.id, "title": texts(m.title), "icon": m.icon });
            for ((key, _), file) in md::MAP_FILES.iter().zip(m.files) {
                v[*key] = json!(file);
            }
            v
        });
        let info = json!({
            "name": m.name(), "path": m.root().to_string_lossy(),
            "descVersion": md::attribute(d, r, "descVersion"), "author": md::child_text(d, r, "author"), "version": md::child_text(d, r, "version"),
            "icon": md::child_text(d, r, "iconFilename"), "multiplayer": multiplayer,
            "title": texts(md::localized(d, r, "title")), "description": texts(md::localized(d, r, "description")),
            "storeItems": items.collect::<Vec<_>>(), "maps": maps.collect::<Vec<_>>(),
        });
        to_py(py, &info)
    })
}

/// `author`, `version`, `descVersion`, `icon` (Text) oder `multiplayer` (bool) setzen.
#[pyfunction(name = "setModValue")]
fn set_mod_value(key: &str, value: Bound<'_, PyAny>) -> PyResult<()> {
    if key == "multiplayer" {
        let on: bool = value.extract()?;
        return with_mod(|c| c.map.edit_mod_desc(t!("Multiplayer"), None, |d| md::set_multiplayer(d, on)).map_err(err));
    }
    let text = value.str()?.to_string();
    let tag = match key {
        "author" | "version" => key,
        "icon" => "iconFilename",
        "descVersion" => {
            text.parse::<u32>().map_err(|_| PyValueError::new_err("descVersion must be a number"))?;
            ""
        }
        _ => return Err(unknown(key, "author, version, descVersion, icon, multiplayer")),
    };
    with_mod(|c| {
        let edit = |d: &mut md::Xml| match tag {
            "" => {
                md::set_attribute(d, d.root(), "descVersion", &text);
                Ok(())
            }
            tag => md::set_child_text(d, d.root(), tag, &text),
        };
        c.map.edit_mod_desc(t!("Mod data"), None, edit).map_err(err)
    })
}

/// Titel oder Beschreibung einer Sprache; `None` entfernt sie.
#[pyfunction(name = "setModText")]
fn set_mod_text(kind: &str, language: &str, text: Option<&str>) -> PyResult<()> {
    if !matches!(kind, "title" | "description") {
        return Err(unknown(kind, "title, description"));
    }
    with_mod(|c| c.map.edit_mod_desc(t!("Mod text"), None, |d| md::set_localized(d, d.root(), kind, language, text)).map_err(err))
}

#[pyfunction(name = "addStoreItem")]
fn add_store_item(xml: &str) -> PyResult<()> {
    with_mod(|c| c.map.add_store_item(xml).map_err(err))
}

#[pyfunction(name = "removeStoreItem")]
fn remove_store_item(xml: &str) -> PyResult<()> {
    with_mod(|c| {
        let el = store_item(c, xml)?.el;
        c.map.remove_mod_entry(el, "Remove shop entry").map_err(err)
    })
}

/// `name` (mit `language`, leer = ohne Sprache), `price`, `category` oder `image` eines Shop-Eintrags.
#[pyfunction(name = "setStoreValue")]
#[pyo3(signature = (xml, key, value, language=""))]
fn set_store_value(xml: &str, key: &str, value: Bound<'_, PyAny>, language: &str) -> PyResult<()> {
    if !matches!(key, "name" | "price" | "category" | "image") {
        return Err(unknown(key, "name, price, category, image"));
    }
    let text = value.str()?.to_string();
    with_mod(|c| {
        let item = store_item(c, xml)?;
        let edit = |d: &mut md::Xml, s| if key == "name" { md::set_localized(d, s, key, language, Some(&text)) } else { md::set_child_text(d, s, key, &text) };
        c.map.edit_store_data(&item, "Shop data", None, edit).map_err(err)
    })
}

#[pyfunction(name = "addModMap")]
#[pyo3(signature = (id, configFilename=""))]
#[allow(non_snake_case)]
fn add_mod_map(id: &str, configFilename: &str) -> PyResult<()> {
    with_mod(|c| c.map.add_mod_map(id, configFilename).map_err(err))
}

#[pyfunction(name = "removeModMap")]
fn remove_mod_map(id: &str) -> PyResult<()> {
    with_mod(|c| {
        let m = c.map.mod_maps().into_iter().find(|m| m.id == id).ok_or_else(|| PyValueError::new_err(format!("No map “{id}”")))?;
        c.map.remove_mod_entry(m.el, "Remove map").map_err(err)
    })
}

/// `[("error" | "warning", Text, Datei oder None), …]`, ungespeicherte Änderungen zählen mit.
#[pyfunction(name = "checkMod")]
fn check_mod() -> PyResult<Vec<(&'static str, String, Option<String>)>> {
    with_mod(|c| {
        let found = md::check::check(c.map.mod_data().expect("geladen").root(), &c.map.unsaved_xml_files()).map_err(err)?;
        let level = |s| if s == md::check::Severity::Error { "error" } else { "warning" };
        Ok(found.into_iter().map(|f| (level(f.severity), super::english(f.text), f.file.map(|p| p.to_string_lossy().into_owned()))).collect())
    })
}

/// Gespeicherten Stand als ZIP packen; gibt die Zahl der Dateien zurück.
#[pyfunction(name = "packMod")]
#[pyo3(signature = (path, overwrite=false))]
fn pack_mod(path: &str, overwrite: bool) -> PyResult<usize> {
    with_mod(|c| {
        check_write(Path::new(path))?;
        let m = c.map.mod_data().expect("geladen");
        md::pack::pack(m.root(), Path::new(path), overwrite, c.map.path_config(), |_, _| true).map(|r| r.files).map_err(err)
    })
}

functions!(
    get_mod_data, set_mod_value, set_mod_text, add_store_item, remove_store_item, set_store_value, add_mod_map, remove_mod_map, check_mod, pack_mod,
);
