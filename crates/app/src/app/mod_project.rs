use super::*;
use std::fs;
use std::io::{self, Read};
mod fs22;
pub(super) use fs22::Dialog;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn descriptor(scene: &Path) -> Option<PathBuf> {
    scene
        .ancestors()
        .skip(1)
        .map(|p| p.join("modDesc.xml"))
        .find(|p| p.is_file())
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
        return Err("Mod-Ordner liegt im geschützten Spielverzeichnis".into());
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
            return Err(format!("Unzulässiger ZIP-Pfad: {}", f.name()).into());
        }
        remaining = remaining
            .checked_sub(f.size())
            .ok_or("ZIP entpackt größer als 16 GiB")?;
    }
    fs::create_dir(&dest)?;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        if f.is_dir() {
            continue;
        }
        let target = dest.join(f.enclosed_name().ok_or("ZIP-Pfad ungültig")?);
        fs::create_dir_all(target.parent().ok_or("ZIP-Pfad ohne Ordner")?)?;
        let mut out = fs::File::create_new(target)?;
        let size = f.size();
        if io::copy(&mut f.by_ref().take(size + 1), &mut out)? != size {
            return Err("ZIP-Größe ungültig".into());
        }
    }
    let mut desc = files(&dest, "xml")?;
    desc.retain(|p| p.file_name().unwrap().eq_ignore_ascii_case("modDesc.xml"));
    if desc.len() != 1 {
        return Err("ZIP muss genau eine modDesc.xml enthalten".into());
    }
    Ok(desc.remove(0))
}

#[cfg(test)]
pub fn choose(path: &Path, paths: &scene::PathConfig) -> Result<Option<PathBuf>> {
    begin(path, paths, &mut None)
}

pub(super) fn begin(
    path: &Path,
    paths: &scene::PathConfig,
    dialog: &mut Option<Dialog>,
) -> Result<Option<PathBuf>> {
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
        return Err("Bitte modDesc.xml oder eine Mod-ZIP wählen".into());
    };
    let xml = i3dxml::Document::from_bytes(&fs::read(&desc)?)?;
    if xml.tag(xml.root()) != "modDesc" {
        return Err("Ungültige modDesc.xml".into());
    }
    let root = desc.parent().unwrap();
    if let Some(version) = xml
        .get_raw(xml.root(), "descVersion")
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|v| *v < 91)
    {
        let answer = rfd::MessageDialog::new()
            .set_title("FS22-Mod erkannt")
            .set_description(format!("descVersion {version} – als FS25-Mod konvertieren?\n\nJa – Inhalt und Konvertierungsvorschau anzeigen\nNein – ohne Konvertierung öffnen"))
            .set_buttons(rfd::MessageButtons::YesNoCancel)
            .show();
        match answer {
            rfd::MessageDialogResult::Yes => {
                *dialog = Some(Dialog::new(path, &desc, paths)?);
                return Ok(None);
            }
            rfd::MessageDialogResult::No => {}
            _ => return Ok(None),
        }
    }
    let mut scenes = files(root, "i3d")?;
    match scenes.len() {
        0 => Err("Keine I3D im Mod gefunden".into()),
        1 => Ok(scenes.pop()),
        _ => {
            let selected = crate::file_dialog::with_dir(
                rfd::FileDialog::new()
                    .set_title("Szene im Mod auswählen")
                    .add_filter("I3D", &["i3d"]),
                root,
            )
            .pick_file();
            if let Some(p) = &selected {
                if !p.canonicalize()?.starts_with(root.canonicalize()?) {
                    return Err("Die Szene muss im Mod-Ordner liegen".into());
                }
            }
            Ok(selected)
        }
    }
}
