//! Programmordner anlegen, aktualisieren und entfernen. Das ist der einzige Teil, der Adminrechte brauchen kann.
//!
//! Entfernt wird nur, was in `install.list` steht: Fremde Dateien im Programmordner bleiben immer liegen.

use std::io;
use std::path::{Path, PathBuf};

use crate::payload::{is_inside, Payload};

pub const EXE: &str = "betterGE.exe";
pub const UNINSTALLER: &str = "Uninstall.exe";
pub const LIST: &str = "install.list";
/// Ordner, in den zuerst entpackt wird. Ein Abbruch lässt die alte Fassung damit unberührt.
const STAGING: &str = "~setup";

#[derive(Debug)]
pub enum Error {
    /// Better GE läuft noch.
    Running,
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

impl Error {
    const RUNNING: u32 = 2;
    const OTHER: u32 = 3;
    const OS: u32 = 1000;

    /// Exitcode des Prozesses mit Adminrechten.
    pub fn code(&self) -> u32 {
        match self {
            Error::Running => Self::RUNNING,
            Error::Io(e) => e.raw_os_error().map_or(Self::OTHER, |c| Self::OS + c as u32),
        }
    }

    pub fn from_code(code: u32) -> Result<(), Error> {
        match code {
            0 => Ok(()),
            Self::RUNNING => Err(Error::Running),
            c if c > Self::OS && c < 100_000 => Err(io::Error::from_raw_os_error((c - Self::OS) as i32).into()),
            c => Err(io::Error::other(t!("Unexpected error ({c})")).into()),
        }
    }
}

/// Eine laufende EXE lässt sich nicht zum Schreiben öffnen.
pub fn check_not_running(dir: &Path) -> Result<(), Error> {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    match std::fs::OpenOptions::new().write(true).open(dir.join(EXE)) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => Err(Error::Running),
        Err(e) => Err(e.into()),
    }
}

pub fn install(payload: &Payload, dir: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(dir)?;
    check_not_running(dir)?;
    let staging = dir.join(STAGING);
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    std::fs::create_dir(&staging)?;
    let result = replace(payload, dir, &staging);
    let _ = std::fs::remove_dir_all(&staging);
    result
}

fn replace(payload: &Payload, dir: &Path, staging: &Path) -> Result<(), Error> {
    let mut files = payload.unpack(staging)?;
    payload.write_stub(&staging.join(UNINSTALLER))?;
    files.push(UNINSTALLER.into());
    let old = read_list(dir).unwrap_or_default();
    // Zuerst alte und neue Dateien vermerken: Auch nach einem Abbruch beim Verschieben ist alles entfernbar.
    let mut all = files.clone();
    all.extend(old.iter().filter(|o| !files.contains(o)).cloned());
    write_list(dir, &all)?;
    for f in &files {
        let target = dir.join(f);
        std::fs::create_dir_all(target.parent().unwrap_or(dir))?;
        std::fs::rename(staging.join(f), target)?;
    }
    let obsolete: Vec<PathBuf> = old.into_iter().filter(|o| !files.contains(o)).collect();
    remove(dir, &obsolete)?;
    write_list(dir, &files)?;
    Ok(())
}

pub fn uninstall(dir: &Path) -> Result<(), Error> {
    check_not_running(dir)?;
    let files = read_list(dir)?;
    remove(dir, &files)?;
    std::fs::remove_file(dir.join(LIST))?;
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

/// Löscht Dateien und danach leere Ordner.
fn remove(dir: &Path, files: &[PathBuf]) -> io::Result<()> {
    let started = std::time::Instant::now();
    let mut folders = std::collections::BTreeSet::new();
    for f in files {
        // Der gestartete Deinstaller im Programmordner ist oft noch einen Moment aktiv, Virenscanner halten Dateien kurz fest.
        while let Err(e) = std::fs::remove_file(dir.join(f)) {
            if e.kind() == io::ErrorKind::NotFound {
                break;
            }
            if started.elapsed() > std::time::Duration::from_secs(5) {
                return Err(e);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        folders.extend(f.ancestors().skip(1).filter(|a| !a.as_os_str().is_empty()).map(Path::to_path_buf));
    }
    for f in folders.iter().rev() {
        let _ = std::fs::remove_dir(dir.join(f));
    }
    Ok(())
}

pub fn read_list(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let text = std::fs::read_to_string(dir.join(LIST))?;
    Ok(text.lines().map(PathBuf::from).filter(|p| is_inside(p)).collect())
}

fn write_list(dir: &Path, files: &[PathBuf]) -> io::Result<()> {
    let text: String = files.iter().map(|f| format!("{}\n", f.display())).collect();
    std::fs::write(dir.join(LIST), text)
}

/// Bereits entpackte Bytes (für den Fortschritt, auch wenn ein anderer Prozess entpackt).
pub fn unpacked(dir: &Path) -> u64 {
    fn size(dir: &Path) -> u64 {
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        // Metadaten über den Pfad: Der Verzeichniseintrag zeigt bei offenen Dateien noch die alte Größe.
        entries.map(|e| if e.path().is_dir() { size(&e.path()) } else { std::fs::metadata(e.path()).map_or(0, |m| m.len()) }).sum()
    }
    size(&dir.join(STAGING))
}

/// Braucht das Schreiben nach `dir` Adminrechte?
pub fn needs_admin(dir: &Path) -> bool {
    let Some(existing) = dir.ancestors().find(|a| a.is_dir()) else { return false };
    let probe = existing.join(format!("~betterGE-{}", std::process::id()));
    match std::fs::File::create_new(&probe) {
        Ok(_) => std::fs::remove_file(probe).is_err(),
        Err(e) => e.kind() == io::ErrorKind::PermissionDenied,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payload::tests::write_setup;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("betterGE-setup-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn install_update_and_uninstall_keep_foreign_files() {
        let base = temp("files");
        let (setup, dir) = (base.join("setup.exe"), base.join("Better GE"));
        write_setup(&setup, &[(EXE, "1"), ("scripts/Splines/a.py", "a"), ("scripts/old.py", "alt")]);
        let p = Payload::open(&setup).unwrap().unwrap();
        assert_eq!(p.unpacked, 5);
        install(&p, &dir).unwrap();
        assert_eq!(std::fs::read(dir.join(UNINSTALLER)).unwrap(), b"stub");
        assert!(Payload::open(&dir.join(UNINSTALLER)).unwrap().is_none());
        std::fs::write(dir.join("scripts/mine.py"), "eigenes").unwrap();

        write_setup(&setup, &[(EXE, "2"), ("scripts/Splines/a.py", "b")]);
        install(&Payload::open(&setup).unwrap().unwrap(), &dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(EXE)).unwrap(), "2");
        assert!(!dir.join("scripts/old.py").exists() && dir.join("scripts/mine.py").exists() && !dir.join(STAGING).exists());

        uninstall(&dir).unwrap();
        assert!(!dir.join(EXE).exists() && !dir.join("scripts/Splines").exists() && !dir.join(LIST).exists());
        assert_eq!(std::fs::read_to_string(dir.join("scripts/mine.py")).unwrap(), "eigenes");
        assert!(uninstall(&dir).is_err(), "ohne Liste wird nichts gelöscht");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn damaged_setup_leaves_the_old_version() {
        let base = temp("damaged");
        let (setup, dir) = (base.join("setup.exe"), base.join("app"));
        write_setup(&setup, &[(EXE, "1")]);
        install(&Payload::open(&setup).unwrap().unwrap(), &dir).unwrap();
        write_setup(&setup, &[(EXE, "2"), ("b", "xxxxxxxxxxxxxxxxxxxxxxxxxxxx")]);
        let mut bytes = std::fs::read(&setup).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid..mid + 8].fill(0);
        std::fs::write(&setup, bytes).unwrap();
        assert!(install(&Payload::open(&setup).unwrap().unwrap(), &dir).is_err());
        assert_eq!(std::fs::read_to_string(dir.join(EXE)).unwrap(), "1");
        assert!(!dir.join(STAGING).exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn running_program_is_detected() {
        use std::os::windows::fs::OpenOptionsExt;
        let base = temp("running");
        std::fs::write(base.join(EXE), "1").unwrap();
        assert!(check_not_running(&base).is_ok());
        let lock = std::fs::OpenOptions::new().read(true).share_mode(1).open(base.join(EXE)).unwrap();
        assert!(matches!(check_not_running(&base), Err(Error::Running)));
        drop(lock);

        // Eine laufende EXE verhält sich anders als eine geöffnete Datei.
        std::fs::copy(r"C:\Windows\System32\PING.EXE", base.join(EXE)).unwrap();
        let mut child = std::process::Command::new(base.join(EXE)).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let result = check_not_running(&base);
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(matches!(result, Err(Error::Running)), "{result:?}");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn removal_waits_for_a_file_in_use() {
        use std::os::windows::fs::OpenOptionsExt;
        let base = temp("busy");
        std::fs::write(base.join(UNINSTALLER), "1").unwrap();
        write_list(&base, &[UNINSTALLER.into()]).unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(1).open(base.join(UNINSTALLER)).unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            drop(lock);
        });
        uninstall(&base).unwrap();
        release.join().unwrap();
        assert!(!base.exists());
    }

    #[test]
    fn exit_codes_keep_the_error() {
        assert!(Error::from_code(0).is_ok());
        assert!(matches!(Error::from_code(Error::Running.code()), Err(Error::Running)));
        let Err(Error::Io(e)) = Error::from_code(Error::Io(io::Error::from_raw_os_error(112)).code()) else { panic!() };
        assert_eq!(e.raw_os_error(), Some(112));
    }
}
