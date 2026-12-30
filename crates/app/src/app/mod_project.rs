use super::*;
use std::fs;
use std::io::{self, Read};
mod fs22;
pub(super) use fs22::Dialog;
pub(crate) use fs22::unattended;

pub(super) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn descriptor(scene: &Path) -> Option<PathBuf> {
    scene::paths::mod_root(scene).map(|p| p.join("modDesc.xml"))
}

fn files(root: &Path, extension: &str) -> Result<Vec<PathBuf>> {
    let mut dirs = vec![root.to_owned()];
    let mut out = Vec::new();
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let path = entry.path();
            if ty.is_dir() {
                dirs.push(path)
            } else if ty.is_file()
                && path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case(extension))
            {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

fn extract(path: &Path, paths: &scene::PathConfig) -> Result<PathBuf> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?)?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut dest = path.with_file_name(format!("{stem}_betterGE"));
    let mut i = 1;
    while dest.try_exists()? {
        i += 1;
        dest = path.with_file_name(format!("{stem}_betterGE_{i}"));
    }
    if paths.is_protected(&dest) {
        return Err(t!("Mod folder is inside the protected game directory").into());
    }
    let mut remaining = 16_u64 << 30;
    for i in 0..zip.len() {
        let f = zip.by_index(i)?;
        if f.is_symlink()
            || f.enclosed_name().is_none()
            || f.name()
                .split(['/', '\\'])
                .any(|s| s.contains(':') || s == ".." || s.ends_with(['.', ' ']))
        {
            return Err(t!("Invalid ZIP path: {}", f.name()).into());
        }
        remaining = remaining
            .checked_sub(f.size())
            .ok_or(t!("ZIP is larger than 16 GiB when extracted"))?;
    }
    fs::create_dir(&dest)?;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        if f.is_dir() {
            continue;
        }
        let target = dest.join(f.enclosed_name().ok_or(t!("Invalid ZIP path"))?);
        fs::create_dir_all(target.parent().ok_or(t!("ZIP path without folder"))?)?;
        let mut out = fs::File::create_new(target)?;
        let size = f.size();
        if io::copy(&mut f.by_ref().take(size + 1), &mut out)? != size {
            return Err(t!("Invalid ZIP size").into());
        }
    }
    let mut desc = files(&dest, "xml")?;
    desc.retain(|p| p.file_name().unwrap().eq_ignore_ascii_case("modDesc.xml"));
    if desc.len() != 1 {
        return Err(t!("ZIP must contain exactly one modDesc.xml").into());
    }
    Ok(desc.remove(0))
}

#[cfg(test)]
pub fn choose(path: &Path, paths: &scene::PathConfig) -> Result<Option<PathBuf>> {
    match begin(path, paths)? {
        Begin::Scene(scene) => Ok(scene),
        Begin::Fs22(_) => Ok(None),
    }
}

/// Mod für den FS22, bei dem noch offen ist, ob er konvertiert wird.
pub(super) struct Fs22Mod {
    path: PathBuf,
    desc: PathBuf,
    pub version: u32,
}

impl Fs22Mod {
    pub fn convert(&self) -> Result<Dialog> {
        Dialog::new(&self.path, &self.desc)
    }

    /// Ohne Konvertierung öffnen.
    pub fn scene(&self) -> Result<Option<PathBuf>> {
        choose_scene(self.desc.parent().unwrap())
    }
}

pub(super) enum Begin {
    /// Szene zum Öffnen (`None` = Auswahl abgebrochen).
    Scene(Option<PathBuf>),
    Fs22(Fs22Mod),
}

pub(super) fn begin(path: &Path, paths: &scene::PathConfig) -> Result<Begin> {
    let desc = if path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("zip"))
    {
        extract(path, paths)?
    } else if path
        .file_name()
        .is_some_and(|x| x.eq_ignore_ascii_case("modDesc.xml"))
    {
        path.to_owned()
    } else {
        return Err(t!("Please choose a modDesc.xml or a mod ZIP").into());
    };
    let xml = i3dxml::Document::from_bytes(&fs::read(&desc)?)?;
    if xml.tag(xml.root()) != "modDesc" {
        return Err(t!("Invalid modDesc.xml").into());
    }
    let root = desc.parent().unwrap();
    if let Some(version) = xml
        .get_raw(xml.root(), "descVersion")
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|v| *v < 91)
    {
        return Ok(Begin::Fs22(Fs22Mod { path: path.to_owned(), desc, version }));
    }
    choose_scene(root).map(Begin::Scene)
}

/// Einzige I3D des Mods, bei mehreren nach Auswahl.
fn choose_scene(root: &Path) -> Result<Option<PathBuf>> {
    let mut scenes = files(root, "i3d")?;
    match scenes.len() {
        0 => Err(t!("No I3D found in the mod").into()),
        1 => Ok(scenes.pop()),
        _ => {
            let selected = crate::file_dialog::with_dir(
                crate::file_dialog::FileDialog::new()
                    .set_title(t!("Choose a scene in the mod"))
                    .add_filter("I3D", &["i3d"]),
                root,
            )
            .pick_file();
            if let Some(p) = &selected {
                if !p.canonicalize()?.starts_with(root.canonicalize()?) {
                    return Err(t!("The scene must be inside the mod folder").into());
                }
            }
            Ok(selected)
        }
    }
}
