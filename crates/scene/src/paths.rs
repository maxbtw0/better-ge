//! Path resolution (`$data/...`, relative to the i3d) and the basegame write protection.

use std::path::{Component, Path, PathBuf};

/// Default FS25 install directory (Steam).
pub const DEFAULT_GAME_DIR: &str = "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25";

/// Paths of the `path` entries of a Steam `libraryfolders.vdf`.
pub fn parse_library_folders(vdf: &str) -> Vec<PathBuf> {
    let path = |line: &str| {
        let value = line.trim().strip_prefix("\"path\"")?.trim();
        Some(PathBuf::from(value.strip_prefix('"')?.strip_suffix('"')?.replace("\\\\", "\\")))
    };
    vdf.lines().filter_map(path).collect()
}

/// Steam libraries: the default ones, the one `game` lies in and those registered there (may repeat or be missing).
pub fn steam_libraries(game: Option<&Path>) -> Vec<PathBuf> {
    let mut libraries = vec![PathBuf::from("C:/Program Files (x86)/Steam"), PathBuf::from("C:/Program Files/Steam")];
    let steamapps = game.and_then(|g| g.ancestors().find(|a| a.file_name().is_some_and(|n| n.eq_ignore_ascii_case("steamapps"))));
    libraries.extend(steamapps.and_then(Path::parent).map(Path::to_path_buf));
    let registered = libraries.iter().filter_map(|l| std::fs::read_to_string(l.join("steamapps/libraryfolders.vdf")).ok());
    let registered: Vec<PathBuf> = registered.flat_map(|vdf| parse_library_folders(&vdf)).collect();
    libraries.extend(registered);
    libraries
}

/// Where `$data` points to and which directories must never be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathConfig {
    /// Target of `$data/...` (basegame `data` directory).
    pub data_dir: PathBuf,
    /// Saving into any of these directories (or below) fails with [`crate::SceneError::ProtectedPath`].
    pub protected_dirs: Vec<PathBuf>,
}

impl Default for PathConfig {
    fn default() -> Self {
        Self::with_game_dir(DEFAULT_GAME_DIR)
    }
}

impl PathConfig {
    /// `data_dir = game_dir/data`, the whole game directory is protected.
    pub fn with_game_dir(game_dir: impl Into<PathBuf>) -> Self {
        let game_dir = game_dir.into();
        PathConfig { data_dir: game_dir.join("data"), protected_dirs: vec![game_dir] }
    }

    /// Custom `data` directory; protects its parent (the game directory) and the data directory itself.
    pub fn with_data_dir(data_dir: impl Into<PathBuf>) -> Self {
        let data_dir: PathBuf = data_dir.into();
        let mut protected_dirs = vec![data_dir.clone()];
        if let Some(p) = data_dir.parent().filter(|p| !p.as_os_str().is_empty()) {
            protected_dirs.push(p.to_path_buf());
        }
        PathConfig { data_dir, protected_dirs }
    }

    /// Resolve a filename from the i3d: `$data/...` -> `data_dir/...`, absolute paths stay, everything else
    /// is relative to `base_dir` (the directory of the i3d).
    pub fn resolve(&self, base_dir: &Path, filename: &str) -> PathBuf {
        if let Some(rest) = filename.strip_prefix("$data/").or_else(|| filename.strip_prefix("$data\\")) {
            return self.data_dir.join(rest);
        }
        let p = Path::new(filename);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            base_dir.join(p)
        }
    }

    /// Inverse of [`Self::resolve`] for a file picked by the user: below `data_dir` → `$data/...`, below
    /// `base_dir` (the i3d directory) → relative path, otherwise the absolute path. Always `/` separators.
    pub fn to_i3d_filename(&self, base_dir: &Path, path: &Path) -> String {
        let p = key_case_preserving(path);
        let strip = |dir: &Path| {
            let d = key_case_preserving(dir);
            let (pl, dl) = (p.to_lowercase(), d.to_lowercase());
            let cmp = if cfg!(windows) { (pl.as_str(), dl.as_str()) } else { (p.as_str(), d.as_str()) };
            (is_within(cmp.0, cmp.1) && p.len() > d.len()).then(|| p[d.len()..].trim_start_matches('/').to_string())
        };
        if let Some(rest) = strip(&self.data_dir) {
            return format!("$data/{rest}");
        }
        if let Some(rest) = strip(base_dir) {
            return rest;
        }
        p
    }

    /// `true` if `path` lies in (or is) one of the protected directories. Symlinks/junctions of existing
    /// ancestors are resolved; comparison is case-insensitive on Windows.
    pub fn is_protected(&self, path: &Path) -> bool {
        let cands = normalized_forms(path);
        self.protected_dirs.iter().any(|dir| {
            let dirs = normalized_forms(dir);
            cands.iter().any(|c| dirs.iter().any(|d| is_within(c, d)))
        })
    }
}

/// Lexically normalized absolute form plus the form with the longest existing ancestor canonicalized.
fn normalized_forms(path: &Path) -> Vec<String> {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let lex = lexical(&abs);
    let mut out = vec![key(&lex)];
    // canonicalize the longest existing ancestor
    let mut base = lex.clone();
    let mut rest = Vec::new();
    loop {
        if let Ok(c) = std::fs::canonicalize(&base) {
            let mut full = c;
            for r in rest.iter().rev() {
                full.push(r);
            }
            out.push(key(&full));
            break;
        }
        match (base.file_name().map(|n| n.to_os_string()), base.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                base = parent.to_path_buf();
            }
            _ => break,
        }
    }
    out
}

pub fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => std::path::absolute(a).ok() == std::path::absolute(b).ok(),
    }
}

/// Liegt `file` in `dir` (oder darunter)? Rein nach dem Namen.
pub fn contains(dir: &Path, file: &Path) -> bool {
    let full = |p: &Path| key(&lexical(&std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())));
    is_within(&full(file), &full(dir))
}

/// Pfad von `file` relativ zu `base` (auch mit `../`), wenn beide in `root` liegen.
pub fn relative_within(root: &Path, base: &Path, file: &Path) -> Option<String> {
    if !contains(root, base) || !contains(root, file) {
        return None;
    }
    let parts = |p: &Path| -> Vec<String> { lexical(p).to_string_lossy().replace('\\', "/").split('/').map(str::to_string).collect() };
    let (base, file) = (parts(base), parts(file));
    let same = |a: &str, b: &str| if cfg!(windows) { a.to_lowercase() == b.to_lowercase() } else { a == b };
    let shared = base.iter().zip(&file).take_while(|(a, b)| same(a, b)).count();
    let up = std::iter::repeat_n("..".to_string(), base.len() - shared);
    Some(up.chain(file[shared..].iter().cloned()).collect::<Vec<_>>().join("/"))
}

/// Mod-Ordner einer Datei: der nächste Ordner darüber mit `modDesc.xml`.
pub fn mod_root(file: &Path) -> Option<PathBuf> {
    file.ancestors().skip(1).find(|p| p.join("modDesc.xml").is_file()).map(Path::to_path_buf)
}

/// Without `.` and `..`, purely by name.
pub fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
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

/// Comparable string: `/` separators, no `\\?\` prefix, no trailing slash, lowercase on Windows.
pub(crate) fn key(p: &Path) -> String {
    let mut s = p.to_string_lossy().replace('\\', "/");
    for pre in ["//?/UNC/", "//?/"] {
        if let Some(r) = s.strip_prefix(pre) {
            s = if pre.contains("UNC") { format!("//{r}") } else { r.to_string() };
        }
    }
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    if cfg!(windows) {
        s = s.to_lowercase();
    }
    s
}

/// Absolute, lexically normalized, `/` separators, original case.
fn key_case_preserving(p: &Path) -> String {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let s = lexical(&abs).to_string_lossy().replace('\\', "/");
    s.strip_prefix("//?/").map(str::to_string).unwrap_or(s).trim_end_matches('/').to_string()
}

fn is_within(path: &str, dir: &str) -> bool {
    path == dir || (path.starts_with(dir) && (dir.ends_with('/') || path.as_bytes().get(dir.len()) == Some(&b'/')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_library_folders_are_read() {
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"S:\\\\SteamLibrary\"\n\t}\n}";
        assert_eq!(parse_library_folders(vdf), [PathBuf::from("C:\\Program Files (x86)\\Steam"), PathBuf::from("S:\\SteamLibrary")]);
    }

    #[test]
    fn resolve_paths() {
        let c = PathConfig::with_game_dir("G:/game");
        assert_eq!(c.resolve(Path::new("D:/maps/m"), "$data/a/b.png"), PathBuf::from("G:/game/data/a/b.png"));
        assert_eq!(c.resolve(Path::new("D:/maps/m"), "x/y.dds"), PathBuf::from("D:/maps/m/x/y.dds"));
    }

    #[test]
    fn i3d_filename_inverse() {
        let c = PathConfig::with_game_dir("G:/game");
        let base = Path::new("D:/maps/m");
        assert_eq!(c.to_i3d_filename(base, Path::new("G:/game/data/a/b_diffuse.dds")), "$data/a/b_diffuse.dds");
        assert_eq!(c.to_i3d_filename(base, Path::new("D:/maps/m/textures/x.png")), "textures/x.png");
        assert_eq!(c.to_i3d_filename(base, Path::new("E:/other/y.png")), "E:/other/y.png");
        if cfg!(windows) {
            assert_eq!(c.to_i3d_filename(base, Path::new("d:\\maps\\m\\t\\z.dds")), "t/z.dds");
        }
        // Rückweg
        assert_eq!(c.resolve(base, &c.to_i3d_filename(base, Path::new("G:/game/data/q.png"))), PathBuf::from("G:/game/data/q.png"));
    }

    #[test]
    fn protection() {
        let c = PathConfig::with_game_dir("C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25");
        assert!(c.is_protected(Path::new(
            "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/maps/mapUS/mapUS.i3d"
        )));
        assert!(c.is_protected(Path::new(
            "c:\\program files (x86)\\steam\\steamapps\\common\\farming simulator 25\\x\\..\\data\\a.i3d"
        )) || !cfg!(windows));
        assert!(!c.is_protected(Path::new(
            "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25 Mods/a.i3d"
        )));
        assert!(!c.is_protected(Path::new("C:/temp/a.i3d")));
    }
}
