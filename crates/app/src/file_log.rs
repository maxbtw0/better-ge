//! Log-Datei: Jede Sitzung schreibt alle Log-Zeilen (gleicher Filter wie die Konsole) nach
//! `%LOCALAPPDATA%/betterGE/logs/betterGE-JJJJMMTT-HHMMSS.log`. Die Datei ist ungepuffert, jede Zeile liegt also sofort
//! auf der Platte – auch wenn der Prozess hart beendet wird (Treiberabsturz, Task-Manager), bei dem kein Panic-Hook
//! mehr läuft. Es werden nur die letzten [`KEEP`] Sitzungen aufbewahrt.

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::FormatTime;

/// Anzahl aufbewahrter Sitzungslogs (inklusive der aktuellen).
pub const KEEP: usize = 20;
const PREFIX: &str = "betterGE-";
const SUFFIX: &str = ".log";

static CURRENT: OnceLock<PathBuf> = OnceLock::new();

pub fn dir() -> PathBuf {
    crate::config::local_dir("logs")
}

/// Pfad der Log-Datei dieser Sitzung (falls sie angelegt werden konnte).
pub fn current() -> Option<&'static Path> {
    CURRENT.get().map(PathBuf::as_path)
}

/// Lokale Uhrzeit (Jahr, Monat, Tag, Stunde, Minute, Sekunde, Millisekunde).
#[cfg(windows)]
fn now() -> [u32; 7] {
    let mut t = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::SYSTEMTIME>() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds].map(u32::from)
}

/// Außerhalb von Windows: UTC.
#[cfg(not(windows))]
fn now() -> [u32; 7] {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs();
    let (y, m, day) = civil_from_days((secs / 86_400) as i64);
    let s = (secs % 86_400) as u32;
    [y as u32, m, day, s / 3600, s / 60 % 60, s % 60, d.subsec_millis()]
}

#[cfg(not(windows))]
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Zeitstempel der Log-Zeilen: lokale Uhrzeit statt Sekunden seit Start, damit sich Zeilen mit Nutzerberichten
/// („um 14:32 ist es abgestürzt“) zuordnen lassen.
pub struct LocalTime;

impl FormatTime for LocalTime {
    fn format_time(&self, w: &mut Writer<'_>) -> std::fmt::Result {
        let [y, mo, d, h, mi, s, ms] = now();
        write!(w, "{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}.{ms:03}")
    }
}

fn file_name(t: [u32; 7]) -> String {
    format!("{PREFIX}{:04}{:02}{:02}-{:02}{:02}{:02}{SUFFIX}", t[0], t[1], t[2], t[3], t[4], t[5])
}

/// Löscht die ältesten Sitzungslogs, sodass höchstens `keep` übrig bleiben (Name ist chronologisch sortierbar).
pub fn prune(dir: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut logs: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(PREFIX) && n.ends_with(SUFFIX)))
        .collect();
    logs.sort();
    let excess = logs.len().saturating_sub(keep);
    for p in &logs[..excess] {
        let _ = std::fs::remove_file(p);
    }
}

/// Legt die Log-Datei der Sitzung in `dir` an (alte Logs werden vorher aufgeräumt).
pub fn create(dir: &Path) -> std::io::Result<(PathBuf, File)> {
    std::fs::create_dir_all(dir)?;
    prune(dir, KEEP.saturating_sub(1));
    let mut path = dir.join(file_name(now()));
    // Zwei Starts in derselben Sekunde: nicht die Datei der anderen Instanz überschreiben.
    let mut n = 1;
    while path.exists() {
        n += 1;
        path = dir.join(file_name(now()).replace(SUFFIX, &format!("-{n}{SUFFIX}")));
    }
    let mut file = OpenOptions::new().create_new(true).append(true).open(&path)?;
    let [y, mo, d, h, mi, s, _] = now();
    let _ = writeln!(
        file,
        "{}", t!("Better GE {} – session started {y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}\nEXE: {}\nArguments: {:?}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(),
        std::env::args().skip(1).collect::<Vec<_>>(),
    ));
    Ok((path, file))
}

/// Legt die Sitzungsdatei im Standardordner an und merkt sich den Pfad. Der Writer ist ungepuffert.
pub fn open() -> Option<Mutex<File>> {
    match create(&dir()) {
        Ok((path, file)) => {
            let _ = CURRENT.set(path);
            Some(Mutex::new(file))
        }
        Err(e) => {
            eprintln!("Log-Datei konnte nicht angelegt werden: {e}");
            None
        }
    }
}

/// Hängt Text direkt an die Sitzungsdatei an – über einen eigenen Datei-Handle, ohne den Logging-Lock (für den
/// Panic-Hook: der Panic kann mitten in einem Log-Aufruf entstehen).
pub fn append_raw(text: &str) {
    if let Some(path) = current() {
        if let Ok(mut f) = OpenOptions::new().append(true).open(path) {
            let _ = f.write_all(text.as_bytes());
        }
    }
}

/// Öffnet den Log-Ordner im Explorer (die aktuelle Datei ist markiert).
pub fn reveal() -> std::io::Result<PathBuf> {
    let dir = dir();
    std::fs::create_dir_all(&dir)?;
    show_in_explorer(current(), &dir)?;
    Ok(current().map(Path::to_path_buf).unwrap_or(dir))
}

/// Öffnet den Explorer mit markierter `file`, ohne Datei den Ordner `dir`.
pub fn show_in_explorer(file: Option<&Path>, dir: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    if !crate::background::blocked("Explorer") {
        match file {
            Some(p) => select_command(p).spawn()?,
            None => std::process::Command::new("explorer").arg(crate::file_dialog::native_dir(dir)).spawn()?,
        };
    }
    Ok(())
}

/// Der Explorer erwartet nur den Pfad in Anführungszeichen, nicht das ganze Argument, und keine `/` im Pfad.
#[cfg(windows)]
pub fn select_command(file: &Path) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("explorer");
    cmd.raw_arg(format!("/select,\"{}\"", crate::file_dialog::native_dir(file).display()));
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bge-log-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// Regression: `"/select,C:\\Better GE\\…"` (alles in Anführungszeichen) öffnete nur „Dokumente“.
    #[cfg(windows)]
    #[test]
    fn explorer_selects_files_in_folders_with_spaces() {
        let cmd = select_command(Path::new("C:/Users/x/Better GE/config.ron"));
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args, [r#"/select,"C:\Users\x\Better GE\config.ron""#]);
    }

    #[test]
    fn events_land_in_file_immediately() {
        let dir = temp("write");
        let (path, file) = create(&dir).unwrap();
        let layer = tracing_subscriber::fmt::layer().with_ansi(false).with_timer(LocalTime).with_writer(Mutex::new(file));
        let subscriber = tracing_subscriber::registry().with(layer);
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(count = 3, "Map geladen");
            tracing::error!("Speichern fehlgeschlagen");
            // Ohne Flush/Drop schon lesbar: ein harter Absturz verliert keine Zeilen.
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.starts_with("Better GE "), "{text}");
            assert!(text.contains("INFO") && text.contains("Map geladen count=3"), "{text}");
            assert!(text.contains("ERROR") && text.contains("Speichern fehlgeschlagen"), "{text}");
            assert!(!text.contains('\u{1b}'), "keine ANSI-Farbcodes in der Datei");
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_sessions_are_pruned() {
        let dir = temp("prune");
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..KEEP + 5 {
            std::fs::write(dir.join(format!("{PREFIX}2026010{}-0000{:02}{SUFFIX}", i / 10, i % 10)), "").unwrap();
        }
        std::fs::write(dir.join("notizen.txt"), "").unwrap();
        let (path, _) = create(&dir).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names.len(), KEEP + 1, "{names:?}");
        assert!(names.contains(&"notizen.txt".to_string()));
        assert!(!names.contains(&format!("{PREFIX}20260100-000000{SUFFIX}")), "älteste Datei gelöscht");
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_second_starts_get_distinct_files() {
        let dir = temp("same");
        let (a, _) = create(&dir).unwrap();
        let (b, _) = create(&dir).unwrap();
        assert_ne!(a, b);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
