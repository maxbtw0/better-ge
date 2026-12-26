//! Menü „Skripte“: Standardskripte (eingebaut, dazu `scripts/` neben der EXE) und Nutzerskripte
//! (`%APPDATA%/Better GE/scripts/`), Unterordner = Untermenüs. Ausführung: `scripting`-Crate.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use scripting::ScriptFolder;

/// Ordner für eigene Skripte im Nutzerordner.
pub fn user_dir() -> Option<PathBuf> {
    crate::config::config_dir().map(|d| d.join("scripts"))
}

/// Mitgelieferte Skripte im Programmordner.
fn standard_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(|d| d.join("scripts"))
}

/// Legt den Skriptordner an und öffnet ihn im Explorer.
pub fn open_user_dir() -> std::io::Result<PathBuf> {
    let dir = user_dir().ok_or_else(|| std::io::Error::other(t!("No configuration directory found")))?;
    std::fs::create_dir_all(&dir)?;
    #[cfg(windows)]
    if !crate::background::blocked("Explorer") {
        std::process::Command::new("explorer").arg(&dir).spawn()?;
    }
    Ok(dir)
}

/// Skriptlisten, höchstens einmal pro Sekunde neu eingelesen (das Menü fragt jeden Frame).
#[derive(Default)]
pub struct ScriptList {
    standard: ScriptFolder,
    user: ScriptFolder,
    scanned: Option<Instant>,
}

impl ScriptList {
    /// (Standardskripte, Nutzerskripte).
    pub fn get(&mut self) -> (&ScriptFolder, &ScriptFolder) {
        if self.scanned.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            self.standard = ScriptFolder::build(t!("Default scripts"), scripting::standard_scripts(standard_dir().as_deref()));
            let user = user_dir().map(|d| scripting::scripts_in_dir(&d)).unwrap_or_default();
            self.user = ScriptFolder::build(t!("User scripts"), user);
            self.scanned = Some(Instant::now());
        }
        (&self.standard, &self.user)
    }

    pub fn len(&mut self) -> usize {
        let (a, b) = self.get();
        a.len() + b.len()
    }
}
