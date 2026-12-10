//! Startordner für rfd-Dateidialoge.
//!
//! Der Windows-Dialog (`SHCreateItemFromParsingName`) lehnt Pfade mit `/` ab; rfd ignoriert den Fehler still und
//! öffnet dann den zuletzt benutzten Ordner. Pfade daher vorher in die native Form bringen.

use std::path::{Component, Path, PathBuf};

/// Absolut, lexikalisch normalisiert, mit nativen Trennzeichen.
pub fn native_dir(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let s = abs.to_string_lossy();
    let s = if cfg!(windows) { s.replace('/', "\\") } else { s.into_owned() };
    let mut out = PathBuf::new();
    for c in Path::new(&s).components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

/// `set_directory` mit nativem Pfad (nur wenn der Ordner existiert).
pub fn with_dir(d: rfd::FileDialog, dir: &Path) -> rfd::FileDialog {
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
