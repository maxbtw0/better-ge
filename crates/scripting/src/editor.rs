//! Python-Hilfen für den Script Editor: Syntaxprüfung und Vervollständigung (siehe `editor.py`). Der bearbeitete Code
//! wird dabei nicht ausgeführt.

use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;

/// Erster Syntaxfehler eines Skripts. Zeilen und Spalten (in Zeichen) zählen ab 1.
#[derive(Clone, Debug, PartialEq)]
pub struct SyntaxError {
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    /// 0 = unbekannt.
    pub end_column: usize,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    pub name: String,
    /// `function`, `class`, `module`, `keyword` oder `value`.
    pub kind: String,
    /// Signatur, sonst leer.
    pub detail: String,
}

fn module(py: Python<'_>) -> PyResult<&Bound<'_, PyModule>> {
    static MODULE: PyOnceLock<Py<PyModule>> = PyOnceLock::new();
    crate::api::register(py)?;
    let m = MODULE.get_or_try_init(py, || -> PyResult<_> {
        let m = PyModule::new(py, "betterGE_editor")?;
        let builtins = py.import("builtins")?;
        let code = builtins.call_method1("compile", (include_str!("editor.py"), "<betterGE_editor>", "exec"))?;
        builtins.call_method1("exec", (code, m.dict()))?;
        Ok(m.unbind())
    })?;
    Ok(m.bind(py))
}

pub fn check_syntax(source: &str) -> Option<SyntaxError> {
    Python::attach(|py| -> PyResult<_> {
        let found: Option<(usize, usize, usize, usize, String)> = module(py)?.call_method1("check", (source,))?.extract()?;
        Ok(found.map(|(line, column, end_line, end_column, message)| SyntaxError { line, column, end_line, end_column, message }))
    })
    .unwrap_or_else(|e| Some(SyntaxError { line: 1, column: 1, end_line: 1, end_column: 0, message: e.to_string() }))
}

/// Vorschläge für die Stelle `cursor` (Byte-Index in `source`).
pub fn complete(source: &str, cursor: usize) -> Vec<Completion> {
    Python::attach(|py| -> PyResult<_> {
        let found: Vec<(String, String, String)> = module(py)?.call_method1("complete", (source, &source[..cursor]))?.extract()?;
        Ok(found.into_iter().map(|(name, kind, detail)| Completion { name, kind, detail }).collect())
    })
    .unwrap_or_default()
}
