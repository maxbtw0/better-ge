//! Schutz für Python-Skripte: eine kleine Sandbox im selben Prozess.
//!
//! Python meldet riskante Vorgänge als Audit-Ereignisse (`sys.addaudithook`, PEP 578); [`audit`] lehnt ab, was nicht erlaubt
//! ist. Was die API selbst auf die Platte schreibt oder von dort liest (`ge.saveAsset`, `ge.packMod`, …), läuft an Python
//! vorbei und fragt deshalb [`check_write`] bzw. [`check_read`].
//!
//! | Zugriff | Schreiben | Lesen | Prozesse, Netzwerk, Registry, `ctypes` |
//! |---|---|---|---|
//! | [`Access::Protected`] (Skripte, Konsole) | Mod der offenen I3D, Nutzerordner, Temp, freigegebene Ordner | alle Laufwerke | nein |
//! | [`Access::Remote`] (MCP) | wie oben ohne Temp und Nutzerskripte | zusätzlich nur Basegame und Python | nein, auch keine Threads |
//! | [`Access::Full`] (Schutz abgeschaltet) | alles | alles | ja |
//!
//! **Grenzen:** Das fängt Versehen und einfache Schadskripte ab. Gegen jemanden, der gezielt aus CPython ausbrechen will,
//! hilft nur ein eigener Prozess mit eingeschränkten Rechten. Threads meldet Python erst ab 3.12 (die Version im Installer);
//! davor laufen sie auch beim MCP, dann mit den Rechten eines Skripts und ohne Zugriff auf die Map.

use std::cell::{Cell, RefCell};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::{Arc, OnceLock, RwLock};

use pyo3::exceptions::{PyImportError, PyPermissionError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyInt, PyString, PyTuple};
use scene::MapDocument;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Access {
    Full,
    #[default]
    Protected,
    Remote,
}

/// Vorgaben der App, siehe [`configure`].
#[derive(Clone, Debug)]
pub struct Settings {
    /// Schutz für Skripte und Konsole; der MCP ist immer eingeschränkt.
    pub protect: bool,
    /// Vom Nutzer freigegebene Ordner (lesen und schreiben).
    pub folders: Vec<PathBuf>,
    /// Ordner von Better GE für Icons und Assets.
    pub user_dirs: Vec<PathBuf>,
    /// Nutzerskripte, für den MCP gesperrt.
    pub scripts_dir: Option<PathBuf>,
    /// Mod-Ordner des Spiels: nur für Funktionen der API (`createMod`, `packMod`), nicht für `open`.
    pub mods_dir: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { protect: true, folders: Vec::new(), user_dirs: Vec::new(), scripts_dir: None, mods_dir: None }
    }
}

/// Ordner in vergleichbarer Form: nach dem Namen und mit aufgelösten Verknüpfungen.
#[derive(Clone, Debug, PartialEq)]
struct Root {
    lexical: String,
    real: Option<String>,
}

impl Root {
    fn new(dir: &Path) -> Option<Root> {
        if dir.as_os_str().is_empty() {
            return None;
        }
        let abs = std::path::absolute(dir).ok()?;
        // Ein ganzes Laufwerk wird nie freigegeben (Map direkt unter `D:\`).
        abs.parent()?;
        let real = if on_drive(&abs) { real(&abs) } else { None };
        Some(Root { lexical: key(&abs), real })
    }
}

#[derive(Debug, Default)]
struct Policy {
    access: Access,
    write: Vec<Root>,
    /// Zusätzlich für Funktionen der API.
    api_write: Vec<Root>,
    read: Vec<Root>,
    never_write: Vec<Root>,
}

struct Target {
    lexical: String,
    /// `None`: Netzwerkpfad; der Zugriff allein würde schon eine Verbindung aufbauen.
    real: Option<String>,
}

impl Target {
    /// Teil hinter dem Ordner, wenn der Pfad darin liegt.
    fn below<'a>(&'a self, roots: &[Root]) -> Option<&'a str> {
        roots.iter().find_map(|r| match (&self.real, &r.real) {
            (Some(t), Some(r)) => strip(t, r),
            (None, None) => strip(&self.lexical, &r.lexical),
            _ => None,
        })
    }
}

fn strip<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let rest = path.strip_prefix(dir.trim_end_matches('/'))?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

fn key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.strip_prefix("//?/").unwrap_or(&s).trim_end_matches('/');
    if cfg!(windows) { s.to_lowercase() } else { s.to_string() }
}

fn on_drive(abs: &Path) -> bool {
    !matches!(abs.components().next(), Some(Component::Prefix(p)) if !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

/// Pfad mit aufgelösten Verknüpfungen; was es noch nicht gibt, hängt unverändert daran.
fn real(abs: &Path) -> Option<String> {
    let mut base = abs;
    let mut rest = Vec::new();
    loop {
        if let Ok(mut full) = std::fs::canonicalize(base) {
            full.extend(rest.iter().rev());
            return Some(key(&full));
        }
        // Verknüpfung ins Leere oder ohne Rechte: Ziel unbekannt
        if std::fs::symlink_metadata(base).is_ok() {
            return None;
        }
        rest.push(base.file_name()?);
        base = base.parent()?;
    }
}

/// `Err`: Pfad nicht auflösbar oder ein Gerät.
fn target(path: &Path) -> Result<Target, ()> {
    let abs = std::path::absolute(path).map_err(|_| ())?;
    let lexical = key(&abs);
    if lexical.split('/').any(|part| part == "..") {
        return Err(());
    }
    if on_drive(&abs) {
        return Ok(Target { real: Some(real(&abs).ok_or(())?), lexical });
    }
    match abs.components().next() {
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)) => Ok(Target { lexical, real: None }),
        _ => Err(()),
    }
}

static SETTINGS: RwLock<Option<Settings>> = RwLock::new(None);
// A headless process never switches back to the desktop editor. Only the
// caller's export operation can publish files, outside the interpreter.
static HEADLESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn configure_headless(read_dirs: Vec<PathBuf>) {
    HEADLESS.store(true, std::sync::atomic::Ordering::Release);
    configure(Settings { folders: read_dirs, ..Settings::default() });
}

pub(crate) fn headless() -> bool {
    HEADLESS.load(std::sync::atomic::Ordering::Acquire)
}

pub(crate) fn desktop_only(feature: &str) -> PyResult<()> {
    if headless() {
        return Err(pyo3::exceptions::PyRuntimeError::new_err(format!("{feature} is unavailable in headless mode")));
    }
    Ok(())
}
/// Gilt außerhalb eines Laufs, auch für Threads, die ein Skript gestartet hat.
static BASE: RwLock<Option<Arc<Policy>>> = RwLock::new(None);
/// Python samt Bibliotheken: für jeden lesbar, nur von hier kommen Erweiterungen mit nativem Code.
static PYTHON: OnceLock<Vec<Root>> = OnceLock::new();

thread_local! {
    static CURRENT: RefCell<Option<Arc<Policy>>> = const { RefCell::new(None) };
    static REMOTE: Cell<bool> = const { Cell::new(false) };
}

/// Einstellungen übernehmen; gilt ab dem nächsten Skriptlauf.
pub fn configure(settings: Settings) {
    *SETTINGS.write().unwrap_or_else(|e| e.into_inner()) = Some(settings);
    *BASE.write().unwrap_or_else(|e| e.into_inner()) = None;
}

fn policy(map: Option<&MapDocument>) -> Policy {
    let s = SETTINGS.read().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    let access = match (REMOTE.get() || headless(), s.protect) {
        (true, _) => Access::Remote,
        (_, true) => Access::Protected,
        _ => Access::Full,
    };
    if access == Access::Full {
        return Policy { access, ..Default::default() };
    }
    let remote = access == Access::Remote;
    let mut write: Vec<PathBuf> = s.folders.into_iter().chain(s.user_dirs).collect();
    if !remote {
        write.extend(s.scripts_dir);
        write.push(std::env::temp_dir());
    }
    let mut read = if headless() { std::mem::take(&mut write) } else { Vec::new() };
    let mut never_write = Vec::new();
    if let Some(map) = map {
        if let Some(file) = map.path().filter(|_| !headless()) {
            write.extend(scene::paths::mod_root(file).or_else(|| file.parent().map(Path::to_path_buf)));
        }
        let paths = map.path_config();
        read.push(paths.data_dir.clone());
        read.extend(paths.protected_dirs.iter().cloned());
        never_write.extend(paths.protected_dirs.iter().cloned());
    }
    let roots = |dirs: Vec<PathBuf>| dirs.iter().filter_map(|d| Root::new(d)).collect::<Vec<_>>();
    Policy { access, write: roots(write), api_write: roots(s.mods_dir.into_iter().collect()), read: roots(read), never_write: roots(never_write) }
}

fn current() -> Arc<Policy> {
    if let Some(p) = CURRENT.with_borrow(Clone::clone) {
        return p;
    }
    if let Some(p) = BASE.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return p.clone();
    }
    let p = Arc::new(policy(None));
    *BASE.write().unwrap_or_else(|e| e.into_inner()) = Some(p.clone());
    p
}

/// Regeln für diese Map, solange der Rückgabewert lebt.
#[must_use]
pub(crate) fn enter(map: Option<&MapDocument>) -> Scope {
    let p = Arc::new(policy(map));
    Scope(CURRENT.with_borrow_mut(|c| c.replace(p)))
}

pub(crate) struct Scope(Option<Arc<Policy>>);

impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.with_borrow_mut(|c| *c = self.0.take());
    }
}

/// Alles in `f` läuft mit den engeren Rechten des MCP.
pub(crate) fn remote<R>(f: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            REMOTE.set(self.0);
        }
    }
    let _reset = Reset(REMOTE.replace(true));
    f()
}

pub(crate) fn is_remote() -> bool {
    current().access == Access::Remote
}

// ------------------------------------------------------------------ Prüfungen

const HELP: &str = "Allowed folders and the protection itself: Settings > Scripts & MCP";

fn deny(what: impl std::fmt::Display) -> PyErr {
    PyPermissionError::new_err(format!("Better GE script protection: {what}. {HELP}"))
}

/// Dateien, die Windows beim Öffnen ausführt.
const PROGRAMS: [&str; 13] = ["exe", "dll", "pyd", "com", "scr", "bat", "cmd", "ps1", "vbs", "msi", "lnk", "url", "hta"];

fn write_error(p: &Policy, path: &Path, api: bool) -> Option<String> {
    if headless() {
        return Some("Headless Python cannot write files directly. Use save_as or --output".into());
    }
    if p.access == Access::Full {
        return None;
    }
    if path.as_os_str().eq_ignore_ascii_case("nul") {
        return None;
    }
    let denied = |why: &str| Some(format!("writing {} is not allowed ({why})", path.display()));
    let Ok(t) = target(path) else { return denied("path cannot be resolved") };
    if t.below(&p.never_write).is_some() {
        return denied("the base game is read-only");
    }
    let Some(rest) = t.below(&p.write).or_else(|| if api { t.below(&p.api_write) } else { None }) else {
        return denied("outside the mod folder of the open I3D and the allowed folders");
    };
    // `.git/hooks`, `.vscode` und ähnliche Ordner führen andere Programme aus.
    if rest.split('/').any(|part| part.starts_with('.')) {
        return denied("hidden files and folders are locked");
    }
    let name = rest.rsplit('/').next().unwrap_or_default().split(':').next().unwrap_or_default();
    if name.rsplit_once('.').is_some_and(|(_, ext)| PROGRAMS.contains(&ext)) {
        return denied("programs are locked");
    }
    None
}

/// Check a lazy asset read on behalf of an MCP request outside Python.
pub fn check_remote_read(map: &MapDocument, path: &Path) -> Result<(), String> {
    remote(|| read_error(&policy(Some(map)), path).map_or(Ok(()), Err))
}

fn read_error(p: &Policy, path: &Path) -> Option<String> {
    if p.access == Access::Full {
        return None;
    }
    let denied = |why: &str| Some(format!("reading {} is not allowed ({why})", path.display()));
    let Ok(t) = target(path) else { return denied("path cannot be resolved") };
    let known = || [&p.write, &p.api_write, &p.read, PYTHON.get().unwrap_or(&Vec::new())].iter().any(|r| t.below(r).is_some());
    match p.access {
        Access::Protected if t.real.is_none() && !known() => denied("network path"),
        Access::Remote if !known() => denied("outside the mod folder, the base game and the allowed folders"),
        _ => None,
    }
}

/// Schreibt eine Funktion der API nach `path`, fragt sie vorher hier.
pub(crate) fn check_write(path: &Path) -> PyResult<()> {
    write_error(&current(), path, true).map_or(Ok(()), |e| Err(deny(e)))
}

/// Gegenstück zu [`check_write`] für Dateien, die eine Funktion der API liest.
pub(crate) fn check_read(path: &Path) -> PyResult<()> {
    read_error(&current(), path).map_or(Ok(()), |e| Err(deny(e)))
}

/// Pfad aus einem Ereignis; `Ok(None)` bei einem offenen Datei-Handle.
fn path_arg(args: &Bound<'_, PyTuple>, i: usize) -> PyResult<Option<PathBuf>> {
    let v = args.get_item(i)?;
    if v.is_none() {
        return Ok(Some(PathBuf::from(".")));
    }
    if v.is_instance_of::<PyInt>() {
        return Ok(None);
    }
    if let Ok(b) = v.cast::<PyBytes>() {
        return Ok(Some(PathBuf::from(String::from_utf8_lossy(b.as_bytes()).into_owned())));
    }
    v.extract().map(Some).map_err(|_| deny("unknown path type"))
}

/// Native Schnittstellen und alles, was den Editor beenden oder den Schutz umgehen könnte.
const MODULES: [&str; 12] = [
    "ctypes", "_ctypes", "cffi", "_cffi_backend", "ssl", "_ssl", "faulthandler", "_msi", "_testcapi", "_testinternalcapi", "_interpreters", "_xxsubinterpreters",
];

/// Merker zum Schreiben in den Flags von `os.open`.
const WRITE_FLAGS: i64 = if cfg!(windows) { 0x1 | 0x2 | 0x8 | 0x40 | 0x100 | 0x200 } else { 0x1 | 0x2 | 0x40 | 0x200 | 0x400 };

fn check_event(p: &Policy, event: &str, args: &Bound<'_, PyTuple>) -> PyResult<()> {
    let write = |i| match path_arg(args, i)? {
        Some(path) => write_error(p, &path, false).map_or(Ok(()), |e| Err(deny(e))),
        None => Ok(()),
    };
    let read = |i| match path_arg(args, i)? {
        Some(path) => read_error(p, &path).map_or(Ok(()), |e| Err(deny(e))),
        None => Ok(()),
    };
    match event {
        "open" => {
            let mode = args.get_item(1)?.extract::<String>().is_ok_and(|m| m.contains(['w', 'a', 'x', '+']));
            let flags = args.get_item(2)?.extract::<i64>().is_ok_and(|f| f & WRITE_FLAGS != 0);
            if mode || flags { write(0) } else { read(0) }
        }
        "os.listdir" | "os.scandir" => read(0),
        "os.remove" | "os.rmdir" | "os.mkdir" | "os.truncate" | "os.chmod" | "os.utime" => write(0),
        "os.rename" => write(0).and_then(|_| write(1)),
        "_winapi.CopyFile2" => read(0).and_then(|_| write(1)),
        "import" => {
            let name: String = args.get_item(0)?.extract().unwrap_or_default();
            if MODULES.contains(&name.split('.').next().unwrap_or_default()) {
                return Err(PyImportError::new_err(format!("Better GE script protection: module {name} is locked. {HELP}")));
            }
            // Mit Dateiname: Erweiterung mit nativem Code
            let Ok(file) = args.get_item(1)?.extract::<PathBuf>() else { return Ok(()) };
            let trusted = target(&file).is_ok_and(|t| PYTHON.get().is_some_and(|r| t.below(r).is_some()) && t.below(&p.write).is_none());
            if trusted { Ok(()) } else { Err(PyImportError::new_err(format!("Better GE script protection: native module {} is locked. {HELP}", file.display()))) }
        }
        "os.add_dll_directory" => match path_arg(args, 0)? {
            Some(d) if target(&d).is_ok_and(|t| PYTHON.get().is_some_and(|r| t.below(r).is_some())) => Ok(()),
            _ => Err(deny("adding a DLL folder is not allowed")),
        },
        "os.system" | "os.startfile" | "os.startfile/2" | "os.fork" | "os.forkpty" | "os.kill" => Err(deny("starting or stopping programs is not allowed")),
        "os.link" | "os.symlink" => Err(deny("creating links is not allowed")),
        "os.chdir" | "os.putenv" | "os.unsetenv" => Err(deny("changing the working folder or environment of the editor is not allowed")),
        "gc.get_objects" | "gc.get_referrers" | "gc.get_referents" | "sys.addaudithook" | "cpython.PyInterpreterState_New" => Err(deny(format!("{event} is locked"))),
        "_thread.start_new_thread" | "_thread.start_joinable_thread" if p.access == Access::Remote => Err(deny("starting threads is not allowed")),
        _ => {
            let is = |group: &str| event.starts_with(group);
            if is("subprocess.") || is("os.exec") || is("os.spawn") || is("os.posix_spawn") || is("webbrowser.") || is("pty.") {
                Err(deny("starting programs is not allowed"))
            } else if is("socket.") {
                Err(deny("network access is not allowed"))
            } else if is("winreg.") || is("_wmi.") || is("_winapi.") || is("ctypes.") || is("sqlite3.") {
                Err(deny(format!("{event} is locked")))
            } else {
                Ok(())
            }
        }
    }
}

#[pyfunction]
fn audit(event: &str, args: &Bound<'_, PyTuple>) -> PyResult<()> {
    // Die häufigsten Ereignisse ohne Bedeutung zuerst
    if matches!(event, "object.__getattr__" | "exec" | "compile" | "marshal.loads" | "sys._getframe") {
        return Ok(());
    }
    let p = current();
    if p.access == Access::Full { Ok(()) } else { check_event(&p, event, args) }
}

/// `os._exit` und `os.abort` melden kein Ereignis und würden Better GE samt ungespeicherter Map beenden.
#[pyfunction]
#[pyo3(signature = (*_args))]
fn blocked_exit(_args: &Bound<'_, PyTuple>) -> PyResult<()> {
    Err(PyPermissionError::new_err("This would end Better GE without saving; use sys.exit() to end the script"))
}

/// Einmal je Prozess, bevor das erste Skript läuft.
pub(crate) fn install(py: Python<'_>) -> PyResult<()> {
    static INSTALLED: pyo3::sync::PyOnceLock<()> = pyo3::sync::PyOnceLock::new();
    INSTALLED
        .get_or_try_init(py, || {
            let sys = py.import("sys")?;
            let mut dirs: Vec<PathBuf> = sys.getattr("path")?.extract::<Vec<Bound<'_, PyAny>>>()?.iter().filter_map(|p| p.cast::<PyString>().ok()?.extract().ok()).collect();
            for name in ["prefix", "base_prefix", "exec_prefix"] {
                dirs.push(sys.getattr(name)?.extract()?);
            }
            let _ = PYTHON.set(dirs.iter().filter_map(|d| Root::new(d)).collect());
            let exit = wrap_pyfunction!(blocked_exit, py)?;
            for module in ["os", if cfg!(windows) { "nt" } else { "posix" }] {
                let module = py.import(module)?;
                module.setattr("_exit", &exit)?;
                module.setattr("abort", &exit)?;
            }
            sys.call_method1("addaudithook", (wrap_pyfunction!(audit, py)?,))?;
            Ok(())
        })
        .map(|_| ())
}

/// Gesperrte Module, die noch aus der Zeit vor dem Schutz geladen sind, wieder vergessen.
pub(crate) fn forget_locked_modules(py: Python<'_>) -> PyResult<()> {
    if current().access == Access::Full {
        return Ok(());
    }
    let modules = py.import("sys")?.getattr("modules")?;
    for name in MODULES {
        if modules.contains(name)? {
            modules.del_item(name)?;
        }
    }
    Ok(())
}
