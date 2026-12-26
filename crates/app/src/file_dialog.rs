//! Startordner für rfd-Dateidialoge.
//!
//! Der Windows-Dialog (`SHCreateItemFromParsingName`) lehnt Pfade mit `/` ab; rfd ignoriert den Fehler still und
//! öffnet dann den zuletzt benutzten Ordner. Pfade daher vorher in die native Form bringen.

use std::path::{Path, PathBuf};

/// Absolut, lexikalisch normalisiert, mit nativen Trennzeichen.
pub fn native_dir(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let s = abs.to_string_lossy();
    let s = if cfg!(windows) { s.replace('/', "\\") } else { s.into_owned() };
    scene::paths::lexical(Path::new(&s))
}

/// Dateidialog wie `rfd::FileDialog`; im Hintergrundmodus geht er nicht auf und liefert wie „Abbrechen“ nichts.
pub struct FileDialog(rfd::FileDialog);

impl FileDialog {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self(rfd::FileDialog::new())
    }

    pub fn add_filter(self, name: impl Into<String>, extensions: &[impl ToString]) -> Self {
        Self(self.0.add_filter(name, extensions))
    }

    pub fn set_directory(self, path: impl AsRef<Path>) -> Self {
        Self(self.0.set_directory(path))
    }

    pub fn set_file_name(self, name: impl Into<String>) -> Self {
        Self(self.0.set_file_name(name))
    }

    pub fn set_title(self, title: impl Into<String>) -> Self {
        Self(self.0.set_title(title))
    }

    pub fn pick_file(self) -> Option<PathBuf> {
        (!crate::background::blocked(t!("File dialog"))).then(|| self.0.pick_file())?
    }

    pub fn pick_folder(self) -> Option<PathBuf> {
        (!crate::background::blocked(t!("Folder dialog"))).then(|| self.0.pick_folder())?
    }

    pub fn save_file(self) -> Option<PathBuf> {
        (!crate::background::blocked(t!("Save dialog"))).then(|| self.0.save_file())?
    }
}

/// Ja/Nein/Abbrechen-Frage (`None` = Abbrechen, auch im Hintergrundmodus).
pub fn ask(title: &str, text: String) -> Option<bool> {
    if crate::background::blocked(title) {
        return None;
    }
    match rfd::MessageDialog::new().set_title(title).set_description(text).set_buttons(rfd::MessageButtons::YesNoCancel).show() {
        rfd::MessageDialogResult::Yes => Some(true),
        rfd::MessageDialogResult::No => Some(false),
        _ => None,
    }
}

/// `set_directory` mit nativem Pfad (nur wenn der Ordner existiert).
pub fn with_dir(d: FileDialog, dir: &Path) -> FileDialog {
    if dir.is_dir() {
        d.set_directory(native_dir(dir))
    } else {
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn forward_slashes_become_native_for_the_windows_dialog() {
        // Regression: $data/shaders aus dem Standard-Spielpfad (mit /) öffnete den zuletzt benutzten Ordner.
        let p = Path::new(scene::paths::DEFAULT_GAME_DIR).join("data").join("shaders");
        let n = native_dir(&p).to_string_lossy().into_owned();
        assert!(!n.contains('/'), "{n}");
        assert_eq!(n, "C:\\Program Files (x86)\\Steam\\steamapps\\common\\Farming Simulator 25\\data\\shaders");
        assert_eq!(native_dir(Path::new("D:/a/./b/../c")).to_string_lossy(), "D:\\a\\c");
    }
}
