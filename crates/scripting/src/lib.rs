//! Python-Skripte für Better GE (eingebettetes CPython über PyO3).
//!
//! Ein Skript ist eine `.py`-Datei mit Kopfzeilen wie im GIANTS Editor:
//! ```text
//! # Name: Place Objects on Terrain
//! # Description: Setzt die ausgewählten Objekte auf das Terrain
//! ```
//! Skripte liegen in zwei Bereichen wie im GE: **Standardskripte** (mitgeliefert, in die EXE eingebettet, Quelle
//! `crates/scripting/scripts/`) und **Nutzerskripte** (`%APPDATA%/Better GE/scripts/`). Beide dürfen Unterordner
//! haben; jeder Ordner wird im Menü ein Untermenü ([`Script::folder`], [`ScriptFolder`]).
//! Mit `import betterGE as ge` greifen Skripte auf die API zu (siehe [`api`]), etwa mit `ge.getSelected()`.
//! Alle Änderungen laufen über Commands des [`MapDocument`]. Ein Skriptlauf ist genau ein Undo-Schritt und
//! wird bei einer Exception komplett zurückgerollt.
//!
//! Die EXE linkt gegen `python3.dll` (stabile ABI, jedes Python >= 3.8): Python muss installiert und im PATH sein.

#[macro_use]
extern crate i18n;

mod api;
pub mod editor;
pub mod reference;
pub mod sandbox;
pub mod ui;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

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
    /// Unterordner relativ zum Skriptbereich (leer = oberste Ebene), z. B. `["Map", "Felder"]`.
    pub folder: Vec<String>,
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
        Script {
            name: name.filter(|n| !n.is_empty()).unwrap_or_else(|| fallback_name.to_string()),
            description,
            source,
            path,
            folder: Vec::new(),
        }
    }

    fn in_folder(mut self, folder: Vec<String>) -> Script {
        self.folder = folder;
        self
    }

    pub fn is_builtin(&self) -> bool {
        self.path.is_none()
    }
}

fn strip_key<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let (k, v) = line.split_once(':')?;
    k.trim().eq_ignore_ascii_case(key).then(|| v.trim())
}

/// Standardskripte: Pfad relativ zu `scripts/` (Unterordner mit `/`) und Quelltext.
const BUILTIN: &[(&str, &str)] = &[
    ("Splines/align_spline_to_collision.py", include_str!("../scripts/Splines/align_spline_to_collision.py")),
    ("Splines/fence_and_power_line.py", include_str!("../scripts/Splines/fence_and_power_line.py")),
    ("Splines/paint_by_spline.py", include_str!("../scripts/Splines/paint_by_spline.py")),
    ("Splines/parallel_spline.py", include_str!("../scripts/Splines/parallel_spline.py")),
    ("Splines/place_objects_along_spline.py", include_str!("../scripts/Splines/place_objects_along_spline.py")),
    ("Splines/river_from_spline.py", include_str!("../scripts/Splines/river_from_spline.py")),
    ("Splines/simplify_spline.py", include_str!("../scripts/Splines/simplify_spline.py")),
    ("Splines/terrain_height_by_spline.py", include_str!("../scripts/Splines/terrain_height_by_spline.py")),
    ("array_tool.py", include_str!("../scripts/array_tool.py")),
    ("clip_distances.py", include_str!("../scripts/clip_distances.py")),
    ("export_i3d_mapping.py", include_str!("../scripts/export_i3d_mapping.py")),
    ("place_objects_on_terrain.py", include_str!("../scripts/place_objects_on_terrain.py")),
    ("random_rotation.py", include_str!("../scripts/random_rotation.py")),
    ("rename_numbered.py", include_str!("../scripts/rename_numbered.py")),
];

/// Die Standardskripte (in die EXE eingebettet).
pub fn builtin_scripts() -> Vec<Script> {
    BUILTIN
        .iter()
        .map(|(rel, src)| {
            let mut parts: Vec<String> = rel.split('/').map(str::to_string).collect();
            let file = parts.pop().unwrap_or_default();
            let stem = file.strip_suffix(".py").unwrap_or(&file);
            Script::from_source(src.to_string(), stem, None).in_folder(parts)
        })
        .collect()
}

/// Standardskripte einer Installation: Dateien aus `dir` (Ordner `scripts/` im Programmordner) ersetzen das eingebettete
/// Skript mit gleichem Namen im gleichen Unterordner oder kommen dazu. Sie gelten wie die eingebetteten als
/// schreibgeschützt (`path = None`).
pub fn standard_scripts(dir: Option<&Path>) -> Vec<Script> {
    let mut out = builtin_scripts();
    for mut s in dir.map(scripts_in_dir).unwrap_or_default() {
        s.path = None;
        match out.iter_mut().find(|b| b.name == s.name && b.folder == s.folder) {
            Some(b) => *b = s,
            None => out.push(s),
        }
    }
    out
}

/// Alle `*.py` eines Ordners samt Unterordnern ([`Script::folder`] = Pfad relativ zu `dir`). Fehlender Ordner =
/// leer; unlesbare Dateien sowie versteckte Ordner und `__pycache__` werden übersprungen.
pub fn scripts_in_dir(dir: &Path) -> Vec<Script> {
    let mut out = Vec::new();
    collect_scripts(dir, &mut Vec::new(), &mut out, 0);
    out
}

fn collect_scripts(dir: &Path, folder: &mut Vec<String>, out: &mut Vec<Script>, depth: usize) {
    // Schutz gegen Verknüpfungsschleifen.
    if depth > 16 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if p.is_dir() {
            if name.starts_with('.') || name == "__pycache__" {
                continue;
            }
            folder.push(name);
            collect_scripts(&p, folder, out, depth + 1);
            folder.pop();
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("py")) {
            let Ok(src) = std::fs::read_to_string(&p) else { continue };
            let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            out.push(Script::from_source(src, &stem, Some(p.clone())).in_folder(folder.clone()));
        }
    }
}

/// Ordnerbaum für das Menü: erst die Unterordner, dann die Skripte, beides alphabetisch (ohne Groß/Klein).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptFolder {
    pub name: String,
    pub folders: Vec<ScriptFolder>,
    pub scripts: Vec<Script>,
}

impl ScriptFolder {
    pub fn build(name: &str, scripts: impl IntoIterator<Item = Script>) -> ScriptFolder {
        let mut root = ScriptFolder { name: name.to_string(), ..Default::default() };
        for s in scripts {
            let mut f = &mut root;
            for part in s.folder.clone() {
                let i = match f.folders.iter().position(|c| c.name == part) {
                    Some(i) => i,
                    None => {
                        f.folders.push(ScriptFolder { name: part, ..Default::default() });
                        f.folders.len() - 1
                    }
                };
                f = &mut f.folders[i];
            }
            f.scripts.push(s);
        }
        root.sort();
        root
    }

    fn sort(&mut self) {
        self.folders.sort_by_key(|f| f.name.to_lowercase());
        self.scripts.sort_by_key(|s| s.name.to_lowercase());
        for f in &mut self.folders {
            f.sort();
        }
    }

    /// Anzahl der Skripte in diesem Ordner und allen Unterordnern.
    pub fn len(&self) -> usize {
        self.scripts.len() + self.folders.iter().map(ScriptFolder::len).sum::<usize>()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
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

/// Icons, die Skripte seit dem letzten Aufruf mit `ge.renderIcon` bestellt haben. Der Editor zeichnet sie, sobald die
/// Szene samt Texturen auf dem neuen Stand ist.
pub fn take_icon_jobs() -> Vec<scene::icon::IconJob> {
    api::icons::take_jobs()
}

pub use api::icons::{ConfigPreview, PreviewColor};

/// Letzter Aufruf von `ge.setConfigPreview` seit dem vorigen Abholen.
pub fn take_config_preview() -> Option<ConfigPreview> {
    api::icons::take_preview()
}

/// Führt ein Skript als einen Undo-Schritt (Bezeichnung = Skriptname) aus. Bei einer Exception wird alles
/// zurückgerollt. `SystemExit` beendet das Skript regulär.
pub fn run(script: &Script, ctx: Context<'_>) -> Result<RunOutput, RunError> {
    let file = script
        .path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| format!("<{}>", script.name));
    transaction(ctx, &script.name, || {
        exec(|py, builtins| {
            let code = builtins.getattr("compile")?.call1((&script.source, &file, "exec"))?;
            let globals = PyDict::new(py);
            globals.set_item("__name__", "__main__")?;
            globals.set_item("__file__", &file)?;
            globals.set_item("__builtins__", builtins)?;
            builtins.getattr("exec")?.call1((code, globals))?;
            Ok(())
        })
    })
}

/// Führt das Python-Skript einer Platzierungsregel aus (`rule.python`, relativ zur Map), auch aus einem laufenden Skript
/// heraus. Das Skript bekommt Maske und Zusammenstellung über `ge.getPlacementRule()`.
pub fn run_placement_rule(ctx: Context<'_>, rule: &scene::procedural::Rule, options: &scene::procedural::PlaceOptions) -> Result<RunOutput, RunError> {
    let file = rule.python.as_deref().unwrap_or_default();
    let path = ctx.map.resolve_path(file);
    let error = |e: String| RunError { message: e, lines: Vec::new() };
    sandbox::check_read(&path).map_err(|e| error(e.to_string()))?;
    let source = std::fs::read_to_string(&path).map_err(|e| error(format!("{} cannot be read: {e}", path.display())))?;
    let script = Script { name: rule.preset.name.clone(), ..Script::from_source(source, file, Some(path)) };
    api::procedural::with_rule(rule, options, || run(&script, ctx))
}

/// Eine Sitzung behält Python-Variablen, aber keine Referenz auf das geöffnete Dokument.
#[derive(Default)]
pub struct Console {
    globals: Option<Py<PyDict>>,
}

impl Console {
    fn namespace<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        if let Some(globals) = &self.globals {
            return Ok(globals.bind(py).clone());
        }
        api::register(py)?;
        let globals = PyDict::new(py);
        globals.set_item("__name__", "__console__")?;
        globals.set_item("ge", py.import("betterGE")?)?;
        self.globals = Some(globals.clone().unbind());
        Ok(globals)
    }

    /// None bedeutet, dass Python noch eine Fortsetzungszeile erwartet.
    pub fn submit(&mut self, source: &str, ctx: Option<Context<'_>>) -> Option<Result<RunOutput, RunError>> {
        let mut incomplete = false;
        let mut run = || {
            exec(|py, builtins| {
                let globals = self.namespace(py)?;
                let file = "<Python console>";
                if py
                    .import("codeop")?
                    .call_method1("compile_command", (source, file, "exec"))?
                    .is_none()
                {
                    incomplete = true;
                    return Ok(());
                }
                interactive(py, builtins, source, file, &globals)
            })
        };
        let result = match ctx {
            Some(ctx) if ctx.map.in_transaction() => Err(RunError {
                message: t!("Please finish the current edit first.").into(),
                lines: vec![],
            }),
            Some(ctx) => transaction(ctx, t!("Python console"), run),
            None => run(),
        };
        (!incomplete).then_some(result)
    }

    /// Ein Aufruf des MCP: ganzer Quelltext mit den engeren Rechten aus [`sandbox::Access::Remote`], als ein Undo-Schritt
    /// [`REMOTE_NAME`]. Nach `limit` wird das Skript abgebrochen und zurückgerollt, sonst hinge der Editor.
    pub fn run_remote(&mut self, source: &str, ctx: Option<Context<'_>>, limit: Duration) -> Result<RunOutput, RunError> {
        self.run_limited(source, None, ctx, limit)
    }

    /// CLI scripts use normal file semantics, but the same limits and undo as MCP.
    pub fn run_file(&mut self, source: &str, path: &Path, ctx: Context<'_>, limit: Duration) -> Result<RunOutput, RunError> {
        self.run_limited(source, Some(path), Some(ctx), limit)
    }

    fn run_limited(&mut self, source: &str, file: Option<&Path>, ctx: Option<Context<'_>>, limit: Duration) -> Result<RunOutput, RunError> {
        let mut stopped = false;
        let mut run = || {
            exec(|py, builtins| {
                let globals = self.namespace(py)?;
                let (result, late) = limited(py, limit, || {
                    if let Some(file) = file {
                        let name = file.display().to_string();
                        globals.set_item("__name__", "__main__")?;
                        globals.set_item("__file__", &name)?;
                        let code = builtins.call_method1("compile", (source, name, "exec"))?;
                        builtins.call_method1("exec", (code, &globals))?;
                        Ok(())
                    } else {
                        interactive(py, builtins, source, "<MCP>", &globals)
                    }
                })?;
                stopped = late;
                result
            })
        };
        let result = sandbox::remote(|| match ctx {
            Some(ctx) if ctx.map.in_transaction() => Err(RunError { message: "The user is editing right now, try again".into(), lines: vec![] }),
            Some(ctx) => transaction(ctx, REMOTE_NAME, run),
            None => {
                let _scope = sandbox::enter(None);
                run()
            }
        });
        result.map_err(|e| if stopped { RunError { message: format!("Stopped after {} s", limit.as_secs()), ..e } } else { e })
    }

    pub fn completions(&mut self, prefix: &str) -> Vec<String> {
        Python::attach(|py| -> PyResult<_> {
            let globals = self.namespace(py)?;
            let completer = py.import("rlcompleter")?.call_method1("Completer", (globals,))?;
            let mut matches = Vec::new();
            for i in 0..256 {
                let item = completer.call_method1("complete", (prefix, i))?;
                if item.is_none() {
                    break;
                }
                matches.push(item.extract::<String>()?);
            }
            Ok(matches)
        })
        .unwrap_or_default()
    }
}

/// Bezeichnung der Undo-Schritte von [`Console::run_remote`].
pub const REMOTE_NAME: &str = "MCP";

/// Wie in der interaktiven Konsole: Werte einzelner Ausdrücke erscheinen in der Ausgabe.
fn interactive(py: Python<'_>, builtins: &Bound<'_, PyModule>, source: &str, file: &str, globals: &Bound<'_, PyDict>) -> PyResult<()> {
    let ast = py.import("ast")?;
    let body = ast.call_method1("parse", (source, file))?.getattr("body")?;
    let tree = ast.call_method1("Interactive", (body,))?;
    let code = builtins.call_method1("compile", (tree, file, "single"))?;
    builtins.call_method1("exec", (code, globals))?;
    Ok(())
}

/// Führt `run` aus und wirft nach `limit` ein `KeyboardInterrupt` in diesen Thread, notfalls mehrmals. Liefert auch, ob das
/// nötig war.
fn limited<R>(py: Python<'_>, limit: Duration, run: impl FnOnce() -> PyResult<R>) -> PyResult<(PyResult<R>, bool)> {
    let thread: std::ffi::c_long = py.import("_thread")?.call_method0("get_ident")?.extract()?;
    let interrupt = |exception: *mut pyo3::ffi::PyObject| unsafe {
        // SAFETY: nur mit gehaltenem GIL aufgerufen; ein Nullzeiger nimmt eine wartende Ausnahme zurück.
        pyo3::ffi::PyThreadState_SetAsyncExc(thread as _, exception)
    };
    // Gelesen und geschrieben wird nur mit GIL: Nach dem Ende von `run` kommt keine Ausnahme mehr.
    let (done, late) = (AtomicBool::new(false), AtomicBool::new(false));
    let (finish, finished) = std::sync::mpsc::channel::<()>();
    let result = std::thread::scope(|s| {
        s.spawn(|| {
            let finished = finished;
            let mut wait = limit;
            while finished.recv_timeout(wait) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                Python::attach(|py| {
                    if !done.load(Ordering::SeqCst) {
                        late.store(true, Ordering::SeqCst);
                        interrupt(py.get_type::<pyo3::exceptions::PyKeyboardInterrupt>().as_ptr());
                    }
                });
                wait = Duration::from_millis(500);
            }
        });
        let result = run();
        done.store(true, Ordering::SeqCst);
        interrupt(std::ptr::null_mut());
        drop(finish);
        // Der Wächter braucht vielleicht gerade den GIL.
        py.detach(|| ());
        result
    });
    let late = late.load(Ordering::SeqCst);
    // Hat das Skript den Abbruch verschluckt, zählt es trotzdem als abgebrochen.
    let result = if late { result.and(Err(pyo3::exceptions::PyKeyboardInterrupt::new_err("time limit"))) } else { result };
    Ok((result, late))
}

fn transaction(ctx: Context<'_>, name: &str, run: impl FnOnce() -> Result<RunOutput, RunError>) -> Result<RunOutput, RunError> {
    let map_ptr: *mut MapDocument = ctx.map;
    let nested = ctx.map.in_transaction();
    let _scope = sandbox::enter(Some(&*ctx.map));
    if !nested {
        ctx.map.begin_transaction(name);
    }
    let result = api::with_context(ctx, run);
    // SAFETY: der Kontext (und damit die geliehene Map) ist nach `with_context` wieder frei.
    let map = unsafe { &mut *map_ptr };
    if !nested {
        if result.is_ok() {
            map.commit_transaction();
        } else {
            map.cancel_transaction();
            api::icons::take_jobs();
        }
    }
    result
}

fn exec(run: impl FnOnce(Python<'_>, &Bound<'_, PyModule>) -> PyResult<()>) -> Result<RunOutput, RunError> {
    // sys.stdout und sys.stderr sind prozessweit, auch wenn Python den GIL freigibt.
    static OUTPUT: std::sync::Mutex<()> = std::sync::Mutex::new(());
    thread_local!(static RUNNING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            RUNNING.set(false);
        }
    }
    if RUNNING.get() {
        // Skript im Skript (`ge.runPlacementRules`): `print` landet in der Ausgabe des äußeren.
        return Python::attach(|py| match run(py, &py.import("builtins").map_err(|e| py_error(py, e, Vec::new()))?) {
            Err(e) if !e.is_instance_of::<pyo3::exceptions::PySystemExit>(py) => Err(py_error(py, e, Vec::new())),
            _ => Ok(RunOutput::default()),
        });
    }
    let _guard = OUTPUT.lock().unwrap_or_else(|e| e.into_inner());
    RUNNING.set(true);
    let _done = Done;
    Python::attach(|py| capture(py, || run(py, &py.import("builtins")?)))
}

fn capture(py: Python<'_>, run: impl FnOnce() -> PyResult<()>) -> Result<RunOutput, RunError> {
    // stdout/stderr umleiten und hinterher wiederherstellen.
    let sys = py.import("sys").map_err(|e| py_error(py, e, Vec::new()))?;
    let old_out = sys.getattr("stdout").ok();
    let old_err = sys.getattr("stderr").ok();
    let prepared = (|| -> PyResult<Bound<'_, PyAny>> {
        api::register(py)?;
        sandbox::forget_locked_modules(py)?;
        let buf = py.import("io")?.call_method0("StringIO")?;
        sys.setattr("stdout", &buf)?;
        sys.setattr("stderr", &buf)?;
        Ok(buf)
    })();
    let buf = match prepared {
        Ok(b) => b,
        Err(e) => return Err(py_error(py, e, Vec::new())),
    };
    let ran = match run() {
        Err(e) if e.is_instance_of::<pyo3::exceptions::PySystemExit>(py) => Ok(()),
        result => result,
    };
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
    RunError {
        message: formatted.unwrap_or_else(|_| e.to_string()).trim_end().to_string(),
        lines,
    }
}
