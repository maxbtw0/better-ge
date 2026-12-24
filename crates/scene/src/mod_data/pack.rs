//! Mod-Ordner als ZIP packen. Eine vorhandene ZIP wird nur mit ausdrücklicher Erlaubnis ersetzt.

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use zip::write::SimpleFileOptions;

use super::Result;
use crate::paths::contains;
use crate::{PathConfig, SceneError};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackReport {
    pub files: usize,
    /// Größe der ZIP.
    pub bytes: u64,
    /// Ausgelassene Dateien und Ordner (relativ).
    pub skipped: Vec<String>,
}

/// Nicht in den Mod gehörend: Versionsverwaltung, Systemdateien, abgebrochene Speichervorgänge.
fn skip(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with('.') || n == "thumbs.db" || n == "desktop.ini" || n.ends_with(".tmp-save")
}

/// Alle Dateien unter `root` als (Pfad mit `/`, Datei), sortiert, dazu die ausgelassenen.
pub fn mod_files(root: &Path) -> Result<(Vec<(String, PathBuf)>, Vec<String>)> {
    let io = |p: &Path, e| SceneError::Io { path: p.to_path_buf(), source: e };
    let (mut files, mut skipped) = (Vec::new(), Vec::new());
    let mut dirs = vec![(String::new(), root.to_path_buf())];
    while let Some((prefix, dir)) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| io(&dir, e))? {
            let entry = entry.map_err(|e| io(&dir, e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = format!("{prefix}{name}");
            let kind = entry.file_type().map_err(|e| io(&entry.path(), e))?;
            if skip(&name) || !(kind.is_dir() || kind.is_file()) {
                skipped.push(rel);
            } else if kind.is_dir() {
                dirs.push((format!("{rel}/"), entry.path()));
            } else {
                files.push((rel, entry.path()));
            }
        }
    }
    files.sort();
    skipped.sort();
    Ok((files, skipped))
}

/// Packt den gespeicherten Stand von `root` nach `target`. `progress(fertig, gesamt)` bricht mit `false` ab; dann bleibt
/// nichts zurück und eine vorhandene ZIP unverändert.
pub fn pack(root: &Path, target: &Path, overwrite: bool, paths: &PathConfig, mut progress: impl FnMut(usize, usize) -> bool) -> Result<PackReport> {
    let invalid = |t: String| SceneError::Invalid(t);
    let io = |p: &Path, e| SceneError::Io { path: p.to_path_buf(), source: e };
    if !root.join("modDesc.xml").is_file() {
        return Err(invalid(format!("Keine modDesc.xml in {}", root.display())));
    }
    if paths.is_protected(target) {
        return Err(SceneError::ProtectedPath(target.to_path_buf()));
    }
    if contains(root, target) {
        return Err(invalid("Die ZIP darf nicht im Mod-Ordner selbst liegen".into()));
    }
    let exists = || invalid(format!("Die ZIP gibt es schon: {}", target.display()));
    if target.is_dir() || (!overwrite && target.exists()) {
        return Err(exists());
    }
    let (files, skipped) = mod_files(root)?;
    let mut tmp = target.as_os_str().to_owned();
    tmp.push(".tmp-save");
    let tmp = PathBuf::from(tmp);
    let mut write = || -> Result<u64> {
        let zip_err = |e: zip::result::ZipError| invalid(format!("{}: {e}", target.display()));
        let mut zip = zip::ZipWriter::new(BufWriter::new(File::create(&tmp).map_err(|e| io(&tmp, e))?));
        let mut buffer = vec![0; 1 << 20];
        for (i, (rel, path)) in files.iter().enumerate() {
            if !progress(i, files.len()) {
                return Err(invalid("Packen abgebrochen".into()));
            }
            let mut file = File::open(path).map_err(|e| io(path, e))?;
            let size = file.metadata().map_err(|e| io(path, e))?.len();
            zip.start_file(rel.as_str(), SimpleFileOptions::default().large_file(size >= u32::MAX as u64)).map_err(zip_err)?;
            loop {
                match file.read(&mut buffer).map_err(|e| io(path, e))? {
                    0 => break,
                    n => zip.write_all(&buffer[..n]).map_err(|e| io(&tmp, e))?,
                }
            }
        }
        let out = zip.finish().map_err(zip_err)?.into_inner().map_err(|e| io(&tmp, e.into_error()))?;
        out.sync_all().map_err(|e| io(&tmp, e))?;
        Ok(out.metadata().map_err(|e| io(&tmp, e))?.len())
    };
    let result = write().and_then(|bytes| {
        if !overwrite && target.exists() {
            return Err(exists());
        }
        std::fs::rename(&tmp, target).map_err(|e| io(target, e))?;
        Ok(PackReport { files: files.len(), bytes, skipped })
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}
