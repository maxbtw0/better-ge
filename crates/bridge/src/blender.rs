//! Blender finden und starten.
//!
//! Gesucht wird in: Einstellung (fester Pfad), Steam-Bibliotheken (`steamapps/libraryfolders.vdf` der
//! Standard-Steam-Installation und der Bibliothek des Spiels), `Program Files/Blender Foundation/*`,
//! `%LOCALAPPDATA%/Programs/Blender Foundation/*`. Die Version liefert `blender --version`; die höchste gewinnt.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::BridgeError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installation {
    pub exe: PathBuf,
    pub version: (u32, u32, u32),
}

impl Installation {
    pub fn version_string(&self) -> String {
        format!("{}.{}.{}", self.version.0, self.version.1, self.version.2)
    }
}

fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// Pfade der `path`-Einträge einer `libraryfolders.vdf`.
pub fn parse_library_folders(vdf: &str) -> Vec<PathBuf> {
    vdf.lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix("\"path\"")?.trim();
            let v = rest.strip_prefix('"')?.strip_suffix('"')?;
            Some(PathBuf::from(v.replace("\\\\", "\\")))
        })
        .collect()
}

/// Mögliche `blender.exe` (existierend, ohne Duplikate). `game_dir`: FS25-Ordner (seine Steam-Bibliothek wird mit
/// durchsucht).
pub fn candidates(game_dir: Option<&Path>) -> Vec<PathBuf> {
    let exe = if cfg!(windows) { "blender.exe" } else { "blender" };
    let mut steam_roots = vec![PathBuf::from("C:/Program Files (x86)/Steam"), PathBuf::from("C:/Program Files/Steam")];
    if let Some(g) = game_dir {
        // …/steamapps/common/Farming Simulator 25 → Bibliothekswurzel
        if let Some(root) = g.ancestors().find(|a| a.file_name().is_some_and(|n| n.eq_ignore_ascii_case("steamapps"))).and_then(Path::parent) {
            steam_roots.push(root.to_path_buf());
        }
    }
    let mut libs: Vec<PathBuf> = steam_roots.clone();
    for r in &steam_roots {
        if let Ok(s) = std::fs::read_to_string(r.join("steamapps/libraryfolders.vdf")) {
            libs.extend(parse_library_folders(&s));
        }
    }
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if p.is_file() && !out.iter().any(|o| o.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy())) {
            out.push(p);
        }
    };
    for l in libs {
        push(l.join("steamapps/common/Blender").join(exe));
    }
    let mut foundations = vec![PathBuf::from("C:/Program Files/Blender Foundation")];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        foundations.push(PathBuf::from(local).join("Programs/Blender Foundation"));
    }
    for f in foundations {
        if let Ok(rd) = std::fs::read_dir(&f) {
            for e in rd.flatten() {
                push(e.path().join(exe));
            }
        }
    }
    out
}

/// Version aus der Ausgabe von `blender --version` (`Blender 5.3.1`).
pub fn parse_version(out: &str) -> Option<(u32, u32, u32)> {
    let line = out.lines().find_map(|l| l.trim().strip_prefix("Blender "))?;
    let v = line.split_whitespace().next()?;
    let mut it = v.split('.').map(|p| p.trim_matches(|c: char| !c.is_ascii_digit()).parse::<u32>().ok());
    Some((it.next()??, it.next().flatten().unwrap_or(0), it.next().flatten().unwrap_or(0)))
}

pub fn version_of(exe: &Path) -> Option<(u32, u32, u32)> {
    let out = hidden(&mut Command::new(exe)).arg("--version").output().ok()?;
    parse_version(&String::from_utf8_lossy(&out.stdout))
}

/// Alle gefundenen Installationen, neueste zuerst. `fixed`: Pfad aus den Einstellungen (gewinnt immer).
pub fn installations(fixed: Option<&Path>, game_dir: Option<&Path>) -> Vec<Installation> {
    let mut list: Vec<Installation> = candidates(game_dir)
        .into_iter()
        .filter_map(|exe| Some(Installation { version: version_of(&exe)?, exe }))
        .collect();
    list.sort_by(|a, b| b.version.cmp(&a.version));
    if let Some(f) = fixed.filter(|f| f.is_file()) {
        list.retain(|i| i.exe != f);
        list.insert(0, Installation { version: version_of(f).unwrap_or((0, 0, 0)), exe: f.to_path_buf() });
    }
    list
}

/// Startet Blender mit dem Bootstrap-Skript, das das Add-on lädt und das Paket öffnet.
pub fn launch(exe: &Path, bootstrap: &Path, package: &Path) -> Result<(), BridgeError> {
    hidden(&mut Command::new(exe))
        .arg("--python")
        .arg(bootstrap)
        .arg("--")
        .arg("--bge-package")
        .arg(package)
        .spawn()
        .map(|_| ())
        .map_err(|e| BridgeError::Blender(format!("{}: {e}", exe.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_library_folders_are_parsed() {
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"S:\\\\SteamLibrary\"\n\t}\n}";
        assert_eq!(parse_library_folders(vdf), [PathBuf::from("C:\\Program Files (x86)\\Steam"), PathBuf::from("S:\\SteamLibrary")]);
    }

    #[test]
    fn version_line_is_parsed() {
        assert_eq!(parse_version("Blender 5.3.1\n\tbuild date: 2026"), Some((5, 3, 1)));
        assert_eq!(parse_version("Blender 4.2.3 LTS\n"), Some((4, 2, 3)));
        assert_eq!(parse_version("nichts"), None);
    }
}
