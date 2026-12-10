//! Python-Skripte für Better GE (eingebettetes CPython über PyO3).
//!
//! Ein Skript ist eine `.py`-Datei mit Kopfzeilen wie im GIANTS Editor:
//! ```text
//! # Name: Place Objects on Terrain
//! # Description: Setzt die ausgewählten Objekte auf das Terrain
//! ```
//! Mit `import betterGE as ge` greifen Skripte auf die API zu (siehe [`api`]), etwa mit `ge.getSelected()`.
//! Alle Änderungen laufen über Commands des [`MapDocument`]. Ein Skriptlauf ist genau ein Undo-Schritt und
//! wird bei einer Exception komplett zurückgerollt.
//!
//! Die EXE linkt gegen `python3.dll` (stabile ABI, jedes Python >= 3.8): Python muss installiert und im PATH sein.

mod api;

use std::path::{Path, PathBuf};

use pyo3::prelude::*;
use pyo3::types::PyDict;
use scene::MapDocument;

/// Ein ausführbares Skript.
#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    pub name: String,
    pub description: String,
    pub source: String,
    /// Datei (`None` = eingebaut).
    pub path: Option<PathBuf>,
}

impl Script {
    /// Liest Name/Beschreibung aus den Kopfzeilen (`# Name:` / `# Description:`); ohne Name der Dateiname.
    pub fn from_source(source: String, fallback_name: &str, path: Option<PathBuf>) -> Script {
        let mut name = None;
        let mut description = String::new();
        for line in source.lines() {
            let l = line.trim();
            if l.is_empty() {
                continue;
            }
            let Some(c) = l.strip_prefix('#') else { break };
            let c = c.trim();
            if let Some(v) = strip_key(c, "name") {
                name = Some(v.to_string());
            } else if let Some(v) = strip_key(c, "description") {
                description = v.to_string();
            }
        }
        Script { name: name.filter(|n| !n.is_empty()).unwrap_or_else(|| fallback_name.to_string()), description, source, path }
    }

    pub fn is_builtin(&self) -> bool {
        self.path.is_none()
    }
}

fn strip_key<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let (k, v) = line.split_once(':')?;
    k.trim().eq_ignore_ascii_case(key).then(|| v.trim())
}

const BUILTIN: &[(&str, &str)] = &[("place_objects_on_terrain", include_str!("../scripts/place_objects_on_terrain.py"))];

/// Die mitgelieferten Skripte (in die EXE eingebettet).
pub fn builtin_scripts() -> Vec<Script> {
    BUILTIN.iter().map(|(file, src)| Script::from_source(src.to_string(), file, None)).collect()
}

/// Alle `*.py` eines Ordners (nach Dateiname sortiert). Fehlender Ordner = leer; unlesbare Dateien werden
/// übersprungen.
pub fn scripts_in_dir(dir: &Path) -> Vec<Script> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("py")))
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|p| {
            let src = std::fs::read_to_string(&p).ok()?;
            let stem = p.file_stem()?.to_string_lossy().into_owned();
            Some(Script::from_source(src, &stem, Some(p)))
        })
        .collect()
}

/// Was ein Skript zur Laufzeit vom Editor braucht.
pub struct Context<'a> {
    pub map: &'a mut MapDocument,
    /// Terrainhöhe an Welt-x/z (`None` außerhalb). `None` = kein Terrain geladen.
    pub terrain_height: Option<&'a dyn Fn(f32, f32) -> Option<f32>>,
}

/// Ergebnis eines Skriptlaufs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunOutput {
    /// Ausgabe von `print` (stdout und stderr), zeilenweise.
    pub lines: Vec<String>,
}

/// Fehlgeschlagener Skriptlauf (Änderungen sind zurückgerollt).
#[derive(Clone, Debug, PartialEq)]
pub struct RunError {
    /// Python-Traceback bzw. Fehlermeldung.
    pub message: String,
    /// Bis zum Fehler ausgegebene Zeilen.
    pub lines: Vec<String>,
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// Führt ein Skript als einen Undo-Schritt (Bezeichnung = Skriptname) aus. Bei einer Exception wird alles
/// zurückgerollt. `SystemExit` beendet das Skript regulär.
pub fn run(script: &Script, ctx: Context<'_>) -> Result<RunOutput, RunError> {
    let map_ptr: *mut MapDocument = ctx.map;
    let nested = ctx.map.in_transaction();
    if !nested {
        ctx.map.begin_transaction(&script.name);
    }
    let file = script.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| format!("<{}>", script.name));
    let result = api::with_context(ctx, || Python::attach(|py| exec(py, &script.source, &file)));
    // SAFETY: der Kontext (und damit die geliehene Map) ist nach `with_context` wieder frei.
    let map = unsafe { &mut *map_ptr };
    if !nested {
        if result.is_ok() {
            map.commit_transaction();
        } else {
            map.cancel_transaction();
        }
    }
    result
}

fn exec(py: Python<'_>, source: &str, file: &str) -> Result<RunOutput, RunError> {
    // stdout/stderr umleiten und hinterher wiederherstellen.
    let sys = py.import("sys").map_err(|e| py_error(py, e, Vec::new()))?;
    let old_out = sys.getattr("stdout").ok();
    let old_err = sys.getattr("stderr").ok();
    let prepared = (|| -> PyResult<Bound<'_, PyAny>> {
        api::register(py)?;
        let buf = py.import("io")?.call_method0("StringIO")?;
        sys.setattr("stdout", &buf)?;
        sys.setattr("stderr", &buf)?;
        Ok(buf)
    })();
    let buf = match prepared {
        Ok(b) => b,
        Err(e) => return Err(py_error(py, e, Vec::new())),
    };
    let ran = (|| -> PyResult<()> {
        let builtins = py.import("builtins")?;
        let code = builtins.getattr("compile")?.call1((source, file, "exec"))?;
        let globals = PyDict::new(py);
        globals.set_item("__name__", "__main__")?;
        globals.set_item("__file__", file)?;
        globals.set_item("__builtins__", &builtins)?;
        match builtins.getattr("exec")?.call1((code, &globals)) {
            Ok(_) => Ok(()),
            Err(e) if e.is_instance_of::<pyo3::exceptions::PySystemExit>(py) => Ok(()),
            Err(e) => Err(e),
        }
    })();
    let text: String = buf.call_method0("getvalue").and_then(|v| v.extract()).unwrap_or_default();
    if let Some(o) = old_out {
        let _ = sys.setattr("stdout", o);
    }
    if let Some(e) = old_err {
        let _ = sys.setattr("stderr", e);
    }
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    match ran {
        Ok(()) => Ok(RunOutput { lines }),
        Err(e) => Err(py_error(py, e, lines)),
    }
}

fn py_error(py: Python<'_>, e: PyErr, lines: Vec<String>) -> RunError {
    let formatted = (|| -> PyResult<String> {
        let tb = py.import("traceback")?;
        let parts = tb.call_method1("format_exception", (e.get_type(py), e.value(py), e.traceback(py)))?;
        let parts: Vec<String> = parts.extract()?;
        Ok(parts.concat())
    })();
    RunError { message: formatted.unwrap_or_else(|_| e.to_string()).trim_end().to_string(), lines }
}
