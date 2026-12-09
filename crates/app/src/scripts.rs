//! Menü „Skripte“: Liste der Python-Skripte (eingebaut + Skriptordner). Ausführung: `scripting`-Crate.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use scripting::Script;

/// Ordner für eigene Skripte: `scripts/` neben der EXE.
pub fn user_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(|d| d.join("scripts"))
}

/// Legt den Skriptordner an und öffnet ihn im Explorer.
pub fn open_user_dir() -> std::io::Result<PathBuf> {
    let dir = user_dir().ok_or_else(|| std::io::Error::other("EXE-Pfad unbekannt"))?;
    std::fs::create_dir_all(&dir)?;
    #[cfg(windows)]
    std::process::Command::new("explorer").arg(&dir).spawn()?;
    Ok(dir)
}

/// Skriptliste, höchstens einmal pro Sekunde neu eingelesen (das Menü fragt jeden Frame).
#[derive(Default)]
pub struct ScriptList {
    scripts: Vec<Script>,
    scanned: Option<Instant>,
}

impl ScriptList {
    pub fn get(&mut self) -> &[Script] {
        if self.scanned.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            let mut list = scripting::builtin_scripts();
            if let Some(dir) = user_dir() {
                list.extend(scripting::scripts_in_dir(&dir));
            }
            self.scripts = list;
            self.scanned = Some(Instant::now());
        }
        &self.scripts
    }
}
