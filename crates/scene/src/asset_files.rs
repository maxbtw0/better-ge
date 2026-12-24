//! Eine i3d samt allen Dateien, die sie braucht, in einen anderen Ordner kopieren (Asset-Ordner → Map und zurück).
//!
//! Dateien neben der i3d behalten ihre relative Lage, alles von außerhalb kommt nach `files/`. `$data/…` bleibt ein
//! Verweis ins Basegame. Vorhandene Dateien werden nie überschrieben: Passt der Ordner nicht zum Inhalt, entsteht
//! ein weiterer (`name_2`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use i3dxml::Document;

use crate::paths::{contains, lexical};
use crate::{PathConfig, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Ordner für Dateien, die nicht neben der i3d lagen.
const EXTERNAL_DIR: &str = "files";

#[derive(Debug)]
pub struct Installed {
    /// Die i3d am Ziel.
    pub file: PathBuf,
    /// Neu angelegte Szenen (`.i3d`, `.shapes`, `.anim`).
    scenes: Vec<PathBuf>,
}

impl Installed {
    /// Löscht die hier neu angelegten Szenendateien wieder; Texturen bleiben.
    pub(crate) fn remove_scene(&self) {
        for p in &self.scenes {
            let _ = std::fs::remove_file(p);
        }
    }
}

enum Content {
    Copy(PathBuf),
    Bytes(Vec<u8>),
}

struct Plan<'a> {
    base: PathBuf,
    paths: &'a PathConfig,
    /// Quelle → Ziel relativ zum neuen Ordner.
    targets: HashMap<PathBuf, String>,
    files: Vec<(String, Content)>,
}

fn io(path: &Path, source: std::io::Error) -> SceneError {
    SceneError::Io { path: path.to_path_buf(), source }
}

/// Tatsächliche Datei zu einem Verweis; Texturen stehen als `.png` in der i3d, liegen aber oft als `.dds` vor.
fn existing(path: &Path) -> Option<PathBuf> {
    let dds = path.with_extension("dds");
    let texture = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if texture && dds.is_file() {
        return Some(dds);
    }
    path.is_file().then(|| path.to_path_buf())
}

impl Plan<'_> {
    /// Ziel einer Datei relativ zum neuen Ordner, je Quelle eindeutig.
    fn target(&mut self, source: &Path) -> (String, bool) {
        if let Some(t) = self.targets.get(source) {
            return (t.clone(), false);
        }
        let slashes = |p: &Path| p.to_string_lossy().replace('\\', "/");
        let name = match source.strip_prefix(&self.base) {
            Ok(rel) => slashes(rel),
            Err(_) => {
                let file = source.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let taken = |t: &str| self.targets.values().any(|v| v.eq_ignore_ascii_case(t));
                (1..)
                    .map(|i| if i == 1 { format!("{EXTERNAL_DIR}/{file}") } else { format!("{EXTERNAL_DIR}/{i}_{file}") })
                    .find(|t| !taken(t))
                    .expect("endlos")
            }
        };
        self.targets.insert(source.to_path_buf(), name.clone());
        (name, true)
    }

    /// Nimmt eine i3d mit allen Verweisen auf und liefert ihr Ziel.
    fn scene(&mut self, source: &Path) -> Result<String> {
        let (target, new) = self.target(source);
        if !new {
            return Ok(target);
        }
        let bytes = std::fs::read(source).map_err(|e| io(source, e))?;
        let mut doc = Document::from_bytes(&bytes).map_err(|e| SceneError::Parse { path: source.to_path_buf(), source: e })?;
        let dir = source.parent().unwrap_or(Path::new("")).to_path_buf();
        let mut changed = false;
        let links: Vec<_> = doc
            .iter()
            .filter_map(|n| match doc.tag(n) {
                "File" => Some((n, "filename")),
                "Shapes" => Some((n, "externalShapesFile")),
                "Animation" => Some((n, "externalAnimFile")),
                _ => None,
            })
            .collect();
        for (n, attr) in links {
            let Some(name) = doc.get(n, attr).map(|v| v.into_owned()).filter(|v| !v.is_empty()) else { continue };
            let wanted = lexical(&self.paths.resolve(&dir, &name));
            if contains(&self.paths.data_dir, &wanted) {
                if !name.starts_with("$data") {
                    doc.set(n, attr, &self.paths.to_i3d_filename(&dir, &wanted));
                    changed = true;
                }
                continue;
            }
            let Some(file) = existing(&wanted) else {
                if attr == "externalShapesFile" {
                    return Err(SceneError::Invalid(format!("Geometrie fehlt: {}", wanted.display())));
                }
                continue; // fehlt schon in der Vorlage
            };
            let linked = if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("i3d")) {
                self.scene(&file)?
            } else {
                let (t, new) = self.target(&file);
                if new {
                    self.files.push((t.clone(), Content::Copy(file.clone())));
                }
                t
            };
            // Verweis nur ändern, wenn die Datei relativ zu dieser i3d woanders landet.
            let from = PathBuf::from("/").join(&target);
            let here = from.parent().unwrap_or(Path::new("/"));
            let to = PathBuf::from("/").join(&linked);
            let relative = relative(here, &to);
            let original = relative_of(&name, &file);
            if relative != original {
                doc.set(n, attr, &relative);
                changed = true;
            }
        }
        let content = if changed {
            Content::Bytes(doc.to_bytes().map_err(|e| SceneError::Invalid(format!("encoding: {e}")))?)
        } else {
            Content::Bytes(bytes)
        };
        self.files.push((target.clone(), content));
        Ok(target)
    }
}

/// Der Verweis aus der i3d in der Schreibweise von [`relative`], mit der Endung der vorhandenen Datei.
fn relative_of(name: &str, file: &Path) -> String {
    let name = name.replace('\\', "/");
    let name = name.strip_prefix("./").unwrap_or(&name);
    match file.extension() {
        Some(ext) => Path::new(name).with_extension(ext).to_string_lossy().replace('\\', "/"),
        None => name.to_string(),
    }
}

fn relative(dir: &Path, file: &Path) -> String {
    let parts = |p: &Path| -> Vec<String> { p.to_string_lossy().replace('\\', "/").split('/').filter(|s| !s.is_empty()).map(str::to_string).collect() };
    let (dir, file) = (parts(dir), parts(file));
    let shared = dir.iter().zip(&file).take_while(|(a, b)| a == b).count();
    let up = std::iter::repeat_n("..".to_string(), dir.len() - shared);
    up.chain(file[shared..].iter().cloned()).collect::<Vec<_>>().join("/")
}

/// Kopiert `file` und alles, was sie braucht, nach `target_dir/<name>/`. Liegt dort schon derselbe Inhalt, wird er
/// weiterverwendet.
pub fn install(file: &Path, target_dir: &Path, paths: &PathConfig) -> Result<Installed> {
    if paths.is_protected(target_dir) {
        return Err(SceneError::ProtectedPath(target_dir.to_path_buf()));
    }
    let file = lexical(&std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf()));
    let base = file.parent().unwrap_or(Path::new("")).to_path_buf();
    let mut plan = Plan { base, paths, targets: HashMap::new(), files: Vec::new() };
    let main = plan.scene(&file)?;
    let stem = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    // Vorhandene Dateien müssen gleich sein, sonst der nächste Ordner.
    let fits = |dir: &Path| {
        plan.files.iter().all(|(rel, content)| {
            let old = dir.join(rel);
            match content {
                _ if !old.exists() => true,
                Content::Copy(src) => same_content(src, &old),
                Content::Bytes(b) => std::fs::read(&old).is_ok_and(|o| &o == b),
            }
        })
    };
    let dir = (1..)
        .map(|i| target_dir.join(if i == 1 { stem.clone() } else { format!("{stem}_{i}") }))
        .find(|d| fits(d))
        .expect("endlos");
    let mut scenes = Vec::new();
    for (rel, content) in &plan.files {
        let to = dir.join(rel);
        if to.exists() {
            continue;
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
        }
        match content {
            Content::Copy(src) => std::fs::copy(src, &to).map(|_| ()).map_err(|e| io(src, e))?,
            Content::Bytes(b) => crate::write_atomic(&to, b)?,
        }
        if to.extension().is_some_and(|e| ["i3d", "shapes", "anim"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
            scenes.push(to);
        }
    }
    Ok(Installed { file: dir.join(main), scenes })
}

fn same_content(a: &Path, b: &Path) -> bool {
    let len = |p: &Path| std::fs::metadata(p).map(|m| m.len()).ok();
    len(a) == len(b) && std::fs::read(a).ok() == std::fs::read(b).ok()
}
