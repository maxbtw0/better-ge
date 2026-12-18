//! Absturzberichte: Der Release-Build hat keine Konsole, ein Panic verschwand bisher spurlos. Der Panic-Hook schreibt
//! Meldung, Ort, Thread, Backtrace und die letzten Konsolenzeilen nach `%LOCALAPPDATA%/betterGE/crash/` und merkt
//! sich die Datei; beim nächsten Start weist die Konsole darauf hin. Meldung und Ort landen außerdem in der Log-Datei
//! der Sitzung, der Bericht nennt deren Pfad.

use std::path::{Path, PathBuf};

use crate::logging::LogBuffer;

const LOG_LINES: usize = 300;

pub fn dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("betterGE").join("crash")
}

/// Text des Berichts.
pub fn report(message: &str, location: &str, thread: &str, backtrace: &str, logs: Option<Vec<String>>) -> String {
    let mut s = format!(
        "Better GE {} – Absturz\nZeit (Unix): {}\nThread: {thread}\nOrt: {location}\nLog-Datei: {}\n\nMeldung:\n{message}\n\nBacktrace:\n{backtrace}\n",
        env!("CARGO_PKG_VERSION"),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        crate::file_log::current().map(|p| p.display().to_string()).unwrap_or_else(|| "(keine)".into()),
    );
    s.push_str("\nLetzte Konsolenzeilen:\n");
    match logs {
        Some(lines) => lines.iter().for_each(|l| {
            s.push_str(l);
            s.push('\n');
        }),
        None => s.push_str("(Log-Puffer war gesperrt)\n"),
    }
    s
}

/// Schreibt den Bericht nach `dir` und vermerkt ihn in `dir/last`.
pub fn write(dir: &Path, text: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let path = dir.join(format!("crash-{}-{:03}.txt", t.as_secs(), t.subsec_millis()));
    std::fs::write(&path, text)?;
    std::fs::write(dir.join("last"), path.to_string_lossy().as_bytes())?;
    Ok(path)
}

/// Bericht des letzten Absturzes (einmalig: der Vermerk wird entfernt).
pub fn take_last(dir: &Path) -> Option<PathBuf> {
    let marker = dir.join("last");
    let path = std::fs::read_to_string(&marker).ok()?;
    let _ = std::fs::remove_file(&marker);
    Some(PathBuf::from(path.trim()))
}

/// Installiert den Panic-Hook (der bisherige Hook läuft danach weiter, z. B. für stderr im Debug-Build).
pub fn install(logs: LogBuffer) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(keine Textmeldung)".into());
        let location = info.location().map(|l| l.to_string()).unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        let text = report(&message, &location, &thread, &backtrace, logs.try_tail(LOG_LINES));
        let written = write(&dir(), &text);
        crate::file_log::append_raw(&format!(
            "\n*** ABSTURZ (Panic) in Thread {thread} bei {location}: {message}\n*** Bericht: {}\n",
            written.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|e| format!("nicht geschrieben ({e})")),
        ));
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_contains_panic_details_and_log_tail() {
        let r = report("wgpu error: Validation Error", "wgpu_core.rs:1614:18", "main", "0: foo", Some(vec!["   1.00 INFO  app: Hallo".into()]));
        assert!(r.contains("wgpu error: Validation Error"));
        assert!(r.contains("Ort: wgpu_core.rs:1614:18"));
        assert!(r.contains("Thread: main"));
        assert!(r.ends_with("app: Hallo\n"));
        assert!(report("x", "", "t", "", None).contains("gesperrt"));
    }

    #[test]
    fn report_is_written_and_announced_once() {
        let dir = std::env::temp_dir().join(format!("bge-crash-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = write(&dir, "Bericht").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "Bericht");
        assert_eq!(take_last(&dir), Some(path));
        assert_eq!(take_last(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_tail_is_bounded() {
        let logs = LogBuffer::default();
        for i in 0..5 {
            logs.push(crate::logging::LogEntry { time: 0.0, level: tracing::Level::INFO, success: false, target: "t".into(), message: i.to_string() });
        }
        let tail = logs.try_tail(2).unwrap();
        assert_eq!(tail.len(), 2);
        assert!(tail[1].ends_with("t: 4"));
    }
}
