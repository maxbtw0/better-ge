//! GIANTS TestRunner im Hintergrund ausführen. Das Programm bringt der Nutzer mit (GDN-Download), Better GE startet es
//! ohne Konsolenfenster. Der TestRunner selbst öffnet zwischendurch den GIANTS Editor, das lässt sich nur mit
//! `--skipGuiPrograms` vermeiden (Schalter laut `--help` der Version 0.9.25).

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use scene::mod_data::report::{find_reports, read_report, ReportEntry};

/// Programme aus den Einstellungen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Programs {
    pub runner: PathBuf,
    /// `None` = GIANTS Editor selbst suchen.
    pub editor: Option<PathBuf>,
    pub game_dir: PathBuf,
}

/// `editor.exe` des neuesten GIANTS Editor für FS25. Ohne Vorgabe sucht der TestRunner selbst und könnte einen neueren
/// Editor für ein anderes Spiel treffen (10.5.x gehört zu Project Motor Racing).
pub fn detect_editor(dirs: &[PathBuf]) -> Option<PathBuf> {
    let found = dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().filter_map(|e| {
        let version = scene::collision::ge_version(&e.file_name().to_string_lossy()).filter(|v| v.starts_with(&[10, 0]))?;
        let exe = e.path().join("editor.exe");
        exe.is_file().then_some((version, exe))
    });
    found.max().map(|(_, exe)| exe)
}

#[derive(Clone, Debug)]
pub struct Report {
    pub entries: Vec<ReportEntry>,
    /// Bericht vorhanden, aber nicht lesbar.
    pub unreadable: Option<String>,
    pub xml: Option<PathBuf>,
    pub html: Option<PathBuf>,
    pub dir: PathBuf,
    /// Ohne GIANTS Editor gelaufen: I3D- und Shader-Prüfung fehlen.
    pub without_editor: bool,
}

#[derive(Debug)]
pub enum Failure {
    Cancelled,
    Failed(String),
}

fn arguments(p: &Programs, editor: Option<&Path>, root: &Path, out: &Path, skip_gui: bool) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec!["--noPause".into(), "--disableAutoOpen".into(), "--outputPath".into(), out.into(), "--logPath".into(), out.into()];
    if p.game_dir.is_dir() {
        a.extend(["--gamePath".into(), crate::file_dialog::native_dir(&p.game_dir).into()]);
    }
    if let Some(e) = editor {
        a.extend(["--editorPath".into(), crate::file_dialog::native_dir(e).into()]);
    }
    if skip_gui {
        a.push("--skipGuiPrograms".into());
    }
    a.push(crate::file_dialog::native_dir(root).into());
    a
}

/// Beendet beim Abbrechen und Schließen auch die Kindprozesse. Der TestRunner startet sich selbst noch einmal und daraus
/// den GIANTS Editor; `Child::kill` träfe nur den ersten Prozess.
#[cfg(windows)]
struct Tree(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Tree {
    fn new(child: &Child) -> std::io::Result<Tree> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::*;
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let tree = Tree(job);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = std::mem::size_of_val(&info) as u32;
            let ok = SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const info).cast(), size) != 0
                && AssignProcessToJobObject(job, child.as_raw_handle()) != 0;
            if ok { Ok(tree) } else { Err(std::io::Error::last_os_error()) }
        }
    }
}

#[cfg(windows)]
impl Drop for Tree {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(not(windows))]
struct Tree;

#[cfg(not(windows))]
impl Tree {
    fn new(_: &Child) -> std::io::Result<Tree> {
        Ok(Tree)
    }
}

/// Jede Zeile nach `line`, die letzten bleiben für Fehlermeldungen.
fn follow(pipe: Option<impl Read + Send + 'static>, line: Arc<Mutex<Vec<String>>>) {
    let Some(pipe) = pipe else { return };
    std::thread::spawn(move || {
        let mut r = BufReader::new(pipe);
        let mut buf = Vec::new();
        while r.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
            push_line(&line, &String::from_utf8_lossy(&buf));
            buf.clear();
        }
    });
}

fn push_line(lines: &Mutex<Vec<String>>, text: &str) {
    let text = text.trim();
    if !text.is_empty() {
        let mut l = lines.lock().unwrap_or_else(|e| e.into_inner());
        l.push(text.to_string());
        let extra = l.len().saturating_sub(20);
        l.drain(..extra);
    }
}

/// Letzte Zeile der Log-Datei: Umgeleitete Ausgaben kommen aus dem Programm nur blockweise.
fn log_line(dir: &Path) -> Option<String> {
    use std::io::Seek;
    let log = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("log")))?;
    let mut f = std::fs::File::open(log).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(std::io::SeekFrom::Start(len.saturating_sub(2048))).ok()?;
    let mut tail = Vec::new();
    f.read_to_end(&mut tail).ok()?;
    String::from_utf8_lossy(&tail).lines().rev().map(str::trim).find(|l| !l.is_empty()).map(str::to_string)
}

/// Prüflauf bis zum Ende (blockiert). `status` bekommt die jeweils letzte Ausgabezeile.
pub fn run(p: &Programs, root: &Path, skip_gui: bool, cancel: &AtomicBool, status: &Mutex<String>) -> Result<Report, Failure> {
    let failed = |t: String| Failure::Failed(t);
    // Der TestRunner öffnet den GIANTS Editor
    if crate::background::blocked("TestRunner") {
        return Err(failed("im Hintergrundmodus gesperrt".into()));
    }
    if !p.runner.is_file() {
        return Err(failed(format!("TestRunner nicht gefunden: {}", p.runner.display())));
    }
    // eigener Ordner je Mod und Editor-Instanz, der vorige Bericht wird ersetzt
    let name = root.file_name().unwrap_or_default().to_string_lossy();
    let out = std::env::temp_dir().join("betterGE_testrunner").join(format!("{name}-{}", std::process::id()));
    if out.exists() {
        std::fs::remove_dir_all(&out).map_err(|e| failed(format!("{}: {e}", out.display())))?;
    }
    std::fs::create_dir_all(&out).map_err(|e| failed(format!("{}: {e}", out.display())))?;
    let editor = p.editor.clone().filter(|e| e.is_file()).or_else(|| detect_editor(&scene::collision::default_ge_dirs()));
    let mut cmd = Command::new(&p.runner);
    cmd.args(arguments(p, editor.as_deref(), root, &out, skip_gui)).current_dir(&out).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| failed(format!("{}: {e}", p.runner.display())))?;
    let tree = Tree::new(&child);
    if let Err(e) = &tree {
        // ohne Job ließe sich der Lauf nicht sauber abbrechen
        let _ = child.kill();
        return Err(failed(format!("Prozessgruppe: {e}")));
    }
    let lines = Arc::new(Mutex::new(Vec::new()));
    follow(child.stdout.take(), lines.clone());
    follow(child.stderr.take(), lines.clone());
    let last = || lines.lock().unwrap_or_else(|e| e.into_inner()).last().cloned();
    let code = loop {
        if cancel.load(Ordering::Relaxed) {
            drop(tree);
            let _ = child.wait();
            return Err(Failure::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(code)) => break code,
            Ok(None) => {}
            Err(e) => return Err(failed(e.to_string())),
        }
        if let Some(l) = log_line(&out).or_else(last) {
            *status.lock().unwrap_or_else(|e| e.into_inner()) = l;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let (xml, html) = find_reports(&out).map_err(|e| failed(e.to_string()))?;
    if xml.is_none() && html.is_none() {
        std::thread::sleep(Duration::from_millis(100));
        let tail = log_line(&out).or_else(last).unwrap_or_else(|| "ohne Ausgabe".into());
        return Err(failed(format!("Der TestRunner hat keinen Bericht geschrieben ({code}): {tail}")));
    }
    let (entries, unreadable) = match xml.as_deref().map(|x| read_report(x, root)) {
        Some(Ok(e)) => (e, None),
        Some(Err(e)) => (Vec::new(), Some(e.to_string())),
        None => (Vec::new(), Some("kein XML-Bericht".into())),
    };
    Ok(Report { entries, unreadable, xml, html, dir: out, without_editor: skip_gui })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Attrappe statt des echten Programms: eine Batchdatei, die das Ausgabeverzeichnis aus den Schaltern liest.
    fn fake(name: &str, body: &str) -> (PathBuf, Programs) {
        let base = std::env::temp_dir().join(format!("bge runner {name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join(format!("FS25_{name}"))).unwrap();
        std::fs::write(base.join(format!("FS25_{name}/modDesc.xml")), "<modDesc/>").unwrap();
        let bat = base.join("runner.cmd");
        std::fs::write(&bat, format!("@echo off\r\necho %* > \"%~4\\args.txt\"\r\n{body}\r\n")).unwrap();
        let root = base.join(format!("FS25_{name}"));
        (root, Programs { runner: bat, editor: None, game_dir: "C:/nonexistent".into() })
    }

    #[test]
    fn a_run_is_quiet_and_its_report_is_read() {
        let (root, p) = fake("ok", "echo ^<testResult^>^<testGroup name=\"ModDescCheck\" passed=\"False\"^>^<title^>^<error^>'modDesc.xml' kaputt^</error^>^</title^>^</testGroup^>^</testResult^> > \"%~4\\testResult_x.xml\"\r\necho fertig");
        let status = Mutex::new(String::new());
        let r = run(&p, &root, true, &AtomicBool::new(false), &status).unwrap();
        assert_eq!((r.entries.len(), r.entries[0].module.as_str()), (1, "ModDescCheck"));
        assert_eq!(r.entries[0].file.as_deref(), Some(root.join("modDesc.xml").as_path()));
        let args = std::fs::read_to_string(r.dir.join("args.txt")).unwrap();
        for a in ["--noPause", "--disableAutoOpen", "--outputPath", "--logPath", "--skipGuiPrograms", "FS25_ok"] {
            assert!(args.contains(a), "{a} fehlt: {args}");
        }
        std::fs::remove_dir_all(&r.dir).unwrap();
        std::fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_run_without_report_fails_with_the_last_output() {
        let (root, p) = fake("bad", "echo Game installation not found\r\nexit /b 3");
        let e = run(&p, &root, false, &AtomicBool::new(false), &Mutex::new(String::new())).unwrap_err();
        assert!(matches!(&e, Failure::Failed(t) if t.contains("Game installation not found")), "{e:?}");
        assert!(matches!(run(&Programs::default(), &root, false, &AtomicBool::new(false), &Mutex::new(String::new())), Err(Failure::Failed(_))));
        std::fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn cancelling_ends_the_child_processes_too() {
        // der Enkelprozess schriebe nach drei Sekunden eine Datei
        let (root, p) = fake("cancel", "cmd /c \"ping -n 4 127.0.0.1 > nul & echo x > \"%~4\\late.txt\"\"");
        let cancel = Arc::new(AtomicBool::new(false));
        let c = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(700));
            c.store(true, Ordering::Relaxed);
        });
        let start = std::time::Instant::now();
        let r = run(&p, &root, false, &cancel, &Mutex::new(String::new()));
        assert!(matches!(r, Err(Failure::Cancelled)) && start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_secs(4));
        let out = std::env::temp_dir().join("betterGE_testrunner").join(format!("FS25_cancel-{}", std::process::id()));
        assert!(out.join("args.txt").is_file() && !out.join("late.txt").exists());
        std::fs::remove_dir_all(&out).unwrap();
        std::fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_editor_for_fs25_is_preferred_over_newer_ones() {
        let dir = std::env::temp_dir().join(format!("bge-editors-{}", std::process::id()));
        for v in ["10.0.9", "10.0.14", "10.5.1", "9.0.6_64-bit"] {
            let d = dir.join(format!("GIANTS_Editor_{v}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("editor.exe"), "x").unwrap();
        }
        assert_eq!(detect_editor(std::slice::from_ref(&dir)), Some(dir.join("GIANTS_Editor_10.0.14").join("editor.exe")));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
