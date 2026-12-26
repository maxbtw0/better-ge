//! Alles, was dem angemeldeten Nutzer gehört: Nutzerordner, Verknüpfungen, `.i3d`, Blender-Add-on und die Ablösung der
//! Installation von vor Version 1.0. Läuft immer ohne Adminrechte.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use i18n::Language;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
use winreg::RegKey;

use crate::files::{self, EXE};
use crate::win;

pub const APP: &str = "Better GE";
const PROG_ID: &str = "BetterGE.i3d";
const ADDON: &str = "better_ge_bridge";
/// Ordner des Add-ons im Programmordner (daneben liegt die ZIP zum Nachinstallieren).
const ADDON_SOURCE: &str = "blender_addon/better_ge_bridge";
const UNINSTALL: &str = r"Microsoft\Windows\CurrentVersion\Uninstall";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Ordner und Registry-Bereich des Nutzers. `--sandbox` lenkt alles in einen Testordner um.
#[derive(Clone)]
pub struct Env {
    pub roaming: PathBuf,
    pub local: PathBuf,
    pub desktop: PathBuf,
    pub program_files: PathBuf,
    /// Unter `HKEY_CURRENT_USER`.
    software: String,
    sandbox: bool,
}

impl Env {
    pub fn real() -> Option<Env> {
        let programs = ["ProgramW6432", "ProgramFiles"].iter().find_map(std::env::var_os);
        Some(Env {
            roaming: dirs::config_dir()?,
            local: dirs::data_local_dir()?,
            desktop: dirs::desktop_dir()?,
            program_files: programs.map_or_else(|| r"C:\Program Files".into(), PathBuf::from),
            software: "Software".into(),
            sandbox: false,
        })
    }

    pub fn sandbox(root: &Path) -> Env {
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        Env {
            roaming: root.join("Roaming"),
            local: root.join("Local"),
            desktop: root.join("Desktop"),
            program_files: root.join("Programme"),
            software: format!(r"Software\BetterGE-Setup-Test\{name}"),
            sandbox: true,
        }
    }

    /// Räumt den Registry-Bereich eines Testlaufs weg.
    pub fn drop_sandbox(&self) {
        if self.sandbox {
            let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&self.software);
            let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey(r"Software\BetterGE-Setup-Test");
        }
    }

    pub fn user_dir(&self) -> PathBuf {
        self.roaming.join(APP)
    }

    pub fn default_dir(&self) -> PathBuf {
        self.program_files.join(APP)
    }

    fn start_link(&self) -> PathBuf {
        self.roaming.join(r"Microsoft\Windows\Start Menu\Programs").join(format!("{APP}.lnk"))
    }

    fn desktop_link(&self) -> PathBuf {
        self.desktop.join(format!("{APP}.lnk"))
    }

    fn key(&self, path: &str) -> String {
        format!(r"{}\{path}", self.software)
    }

    fn read(&self, path: &str, value: &str) -> Option<String> {
        RegKey::predef(HKEY_CURRENT_USER).open_subkey(self.key(path)).ok()?.get_value(value).ok()
    }

    fn write(&self, path: &str, value: &str, data: &str) -> io::Result<()> {
        RegKey::predef(HKEY_CURRENT_USER).create_subkey(self.key(path))?.0.set_value(value, &data)
    }

    fn delete(&self, path: &str) {
        let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(self.key(path));
    }

    fn delete_value(&self, path: &str, value: &str) {
        if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(self.key(path), winreg::enums::KEY_SET_VALUE) {
            let _ = k.delete_value(value);
        }
    }

    // -------------------------------------------------------------- Eintrag unter „Installierte Apps“

    /// Ordner einer vorhandenen Installation ab Version 1.0.
    pub fn installed(&self) -> Option<PathBuf> {
        let machine = || -> Option<String> {
            let k = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(format!(r"Software\{UNINSTALL}\{APP}"), KEY_READ | KEY_WOW64_64KEY);
            k.ok()?.get_value("InstallLocation").ok()
        };
        let user = self.read(&format!(r"{UNINSTALL}\{APP}"), "InstallLocation");
        let dir = PathBuf::from(user.or_else(|| if self.sandbox { None } else { machine() })?);
        dir.join(files::LIST).is_file().then_some(dir)
    }

    /// Mit Adminrechten für den ganzen PC, sonst nur für den Nutzer.
    pub fn register(&self, dir: &Path, bytes: u64) -> io::Result<()> {
        let k = if win::is_admin() && !self.sandbox {
            RegKey::predef(HKEY_LOCAL_MACHINE).create_subkey(format!(r"Software\{UNINSTALL}\{APP}"))?.0
        } else {
            RegKey::predef(HKEY_CURRENT_USER).create_subkey(self.key(&format!(r"{UNINSTALL}\{APP}")))?.0
        };
        let exe = |name: &str| format!("\"{}\"", dir.join(name).display());
        k.set_value("DisplayName", &APP)?;
        k.set_value("DisplayVersion", &env!("CARGO_PKG_VERSION"))?;
        k.set_value("Publisher", &APP)?;
        k.set_value("DisplayIcon", &dir.join(EXE).display().to_string())?;
        k.set_value("InstallLocation", &dir.display().to_string())?;
        k.set_value("UninstallString", &exe(files::UNINSTALLER))?;
        k.set_value("QuietUninstallString", &format!("{} --silent", exe(files::UNINSTALLER)))?;
        k.set_value("EstimatedSize", &((bytes / 1024) as u32))?;
        k.set_value("NoModify", &1u32)?;
        k.set_value("NoRepair", &1u32)
    }

    pub fn unregister(&self) {
        self.delete(&format!(r"{UNINSTALL}\{APP}"));
        if win::is_admin() && !self.sandbox {
            let _ = RegKey::predef(HKEY_LOCAL_MACHINE).delete_subkey_all(format!(r"Software\{UNINSTALL}\{APP}"));
        }
    }

    // -------------------------------------------------------------- Sprache

    /// Sprache aus vorhandenen Einstellungen, auch aus denen von vor Version 1.0.
    pub fn saved_language(&self) -> Option<Language> {
        let text = [self.user_dir(), self.roaming.join("bettereditor")].iter().find_map(|d| std::fs::read_to_string(d.join("config.ron")).ok())?;
        let value = text.lines().find_map(|l| l.trim().strip_prefix("language:"))?.trim().trim_end_matches(',');
        Language::ALL.into_iter().find(|l| format!("{l:?}") == value)
    }

    // -------------------------------------------------------------- Dateizuordnung

    fn is_default(&self) -> bool {
        self.read(r"Classes\.i3d", "").as_deref() == Some(PROG_ID)
    }

    /// Hat der Nutzer in Windows ein anderes Programm festgelegt? Das darf kein Installer überschreiben.
    pub fn needs_confirmation(&self) -> bool {
        let chosen = self.read(r"Microsoft\Windows\CurrentVersion\Explorer\FileExts\.i3d\UserChoice", "ProgId");
        chosen.is_some_and(|c| c != PROG_ID)
    }

    fn associate(&self, exe: &Path, default: bool) -> io::Result<()> {
        let class = format!(r"Classes\{PROG_ID}");
        self.write(&class, "", "i3D")?;
        self.write(&format!(r"{class}\DefaultIcon"), "", &format!("\"{}\",0", exe.display()))?;
        self.write(&format!(r"{class}\shell\open\command"), "", &format!("\"{}\" \"%1\"", exe.display()))?;
        // „Öffnen mit“ und Einstellungen → Standard-Apps
        self.write(r"Classes\.i3d\OpenWithProgids", PROG_ID, "")?;
        let caps = r"Better GE\Capabilities";
        self.write(caps, "ApplicationName", APP)?;
        self.write(caps, "ApplicationDescription", "Better GE")?;
        self.write(&format!(r"{caps}\FileAssociations"), ".i3d", PROG_ID)?;
        self.write("RegisteredApplications", APP, &self.key(caps))?;
        if default && !self.is_default() {
            self.write(&class, "Previous", &self.read(r"Classes\.i3d", "").unwrap_or_default())?;
            self.write(r"Classes\.i3d", "", PROG_ID)?;
        } else if !default {
            self.restore_default();
        }
        self.refresh();
        Ok(())
    }

    /// Setzt wieder das Programm ein, das vor Better GE zuständig war.
    fn restore_default(&self) {
        if self.is_default() {
            match self.read(&format!(r"Classes\{PROG_ID}"), "Previous").filter(|p| !p.is_empty()) {
                Some(p) => drop(self.write(r"Classes\.i3d", "", &p)),
                None => self.delete_value(r"Classes\.i3d", ""),
            }
        }
    }

    fn remove_association(&self) {
        self.restore_default();
        self.delete(&format!(r"Classes\{PROG_ID}"));
        self.delete_value(r"Classes\.i3d\OpenWithProgids", PROG_ID);
        self.delete_value("RegisteredApplications", APP);
        self.delete("Better GE");
        self.refresh();
    }

    fn refresh(&self) {
        if !self.sandbox {
            win::associations_changed();
        }
    }

    // -------------------------------------------------------------- Blender

    /// Gefundene Blender-Versionen ab 3.6 (älteste mit dem Add-on geprüfte), neueste zuerst.
    pub fn blenders(&self) -> Vec<Blender> {
        let mut roots = vec![self.program_files.join("Blender Foundation"), self.local.join(r"Programs\Blender Foundation")];
        if self.sandbox {
            roots.push(r"C:\Program Files\Blender Foundation".into());
        }
        let mut dirs: Vec<PathBuf> = roots.iter().flat_map(|r| std::fs::read_dir(r).into_iter().flatten().flatten().map(|e| e.path())).collect();
        dirs.extend(steam_libraries().into_iter().map(|l| l.join(r"steamapps\common\Blender")));
        let mut out: Vec<Blender> = Vec::new();
        for dir in dirs.into_iter().filter(|d| d.join("blender.exe").is_file()) {
            // Jede Installation enthält einen Ordner mit ihrer Version, z. B. `5.0`.
            let names = std::fs::read_dir(&dir).into_iter().flatten().flatten().filter_map(|e| parse_version(&e.file_name().to_string_lossy()));
            if let Some(version) = names.max().filter(|v| *v >= (3, 6)) {
                if out.iter().all(|b| b.version != version) {
                    let addon = self.addon_dir(version).is_dir();
                    out.push(Blender { version, exe: dir.join("blender.exe"), addon });
                }
            }
        }
        out.sort_by_key(|b| std::cmp::Reverse(b.version));
        out
    }

    fn blender_user_dir(&self, (major, minor): (u32, u32)) -> PathBuf {
        self.roaming.join(r"Blender Foundation\Blender").join(format!("{major}.{minor}"))
    }

    fn addon_dir(&self, version: (u32, u32)) -> PathBuf {
        self.blender_user_dir(version).join(r"scripts\addons").join(ADDON)
    }

    /// Alle Ordner, in denen das Add-on liegt (auch von inzwischen entfernten Blender-Versionen).
    pub fn installed_addons(&self) -> Vec<PathBuf> {
        let versions = std::fs::read_dir(self.roaming.join(r"Blender Foundation\Blender")).into_iter().flatten().flatten();
        versions.map(|e| e.path().join(r"scripts\addons").join(ADDON)).filter(|p| p.is_dir()).collect()
    }

    /// Kopiert das Add-on und schaltet es ein. `Ok(false)`: kopiert, aber noch nicht eingeschaltet.
    fn install_addon(&self, source: &Path, b: &Blender) -> io::Result<bool> {
        let target = self.addon_dir(b.version);
        if target.exists() {
            std::fs::remove_dir_all(&target)?;
        }
        copy_missing(source, &target)?;
        let user = self.blender_user_dir(b.version);
        // Ohne eigene Einstellungen bietet Blender beim ersten Start an, die der Vorversion zu übernehmen. Würden wir
        // hier welche speichern, fiele das weg.
        if !user.join(r"config\userpref.blend").is_file() {
            return Ok(false);
        }
        let script = format!("import addon_utils, bpy\nassert addon_utils.enable('{ADDON}', default_set=True, persistent=True)\nbpy.ops.wm.save_userpref()");
        let mut cmd = Command::new(&b.exe);
        cmd.args(["--background", "--python-exit-code", "1", "--python-expr", &script]).creation_flags(CREATE_NO_WINDOW);
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        if self.sandbox {
            cmd.env("BLENDER_USER_CONFIG", user.join("config")).env("BLENDER_USER_SCRIPTS", user.join("scripts"));
        }
        let mut child = cmd.spawn()?;
        for _ in 0..600 {
            if let Some(status) = child.try_wait()? {
                return Ok(status.success());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = child.kill();
        Ok(false)
    }

    // -------------------------------------------------------------- Installation von vor Version 1.0 (NSIS)

    pub fn legacy(&self) -> Option<PathBuf> {
        let known = self.read(&format!(r"{UNINSTALL}\BetterGE"), "InstallLocation").map(PathBuf::from);
        let dirs = [known, Some(self.local.join(r"Programs\Better GE"))];
        dirs.into_iter().flatten().find(|d| d.join("betterGE-python").is_dir() && d.join(files::UNINSTALLER).is_file() && !d.join(files::LIST).exists())
    }

    /// Eigene Skripte und Icons lagen neben der EXE: in den Nutzerordner verschieben. Muss vor dem Kopieren der neuen
    /// Dateien laufen, weil im gleichen Ordner danach die Standardskripte liegen.
    pub fn adopt_legacy_files(&self, dir: &Path) -> io::Result<()> {
        for name in ["scripts", "icons"] {
            let (from, to) = (dir.join(name), self.user_dir().join(name));
            if from.is_dir() {
                copy_missing(&from, &to)?;
                remove_copied(&from, &to)?;
            }
        }
        Ok(())
    }

    fn remove_legacy(&self, old: &Path, new: &Path) -> Result<(), String> {
        if !same(old, new) {
            // `_?=`: im Ordner selbst laufen und warten, statt sich nach %TEMP% zu kopieren. Muss ohne
            // Anführungszeichen am Ende stehen.
            let exe = old.join(files::UNINSTALLER);
            if self.sandbox {
                std::fs::remove_dir_all(old).map_err(|e| e.to_string())?;
            } else {
                let status = Command::new(&exe).raw_arg(format!("/S _?={}", old.display())).status().map_err(|e| e.to_string())?;
                if !status.success() {
                    return Err(t!("The previous version in {} could not be removed. Close it and uninstall it in the Windows settings.", old.display()));
                }
                let _ = std::fs::remove_file(exe);
                let _ = std::fs::remove_dir(old);
            }
        }
        self.delete(&format!(r"{UNINSTALL}\BetterGE"));
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Blender {
    pub version: (u32, u32),
    pub exe: PathBuf,
    /// Add-on ist schon installiert.
    pub addon: bool,
}

impl Blender {
    pub fn name(&self) -> String {
        format!("Blender {}.{}", self.version.0, self.version.1)
    }
}

/// Auswahl auf den Seiten des Installers.
#[derive(Clone)]
pub struct Options {
    pub dir: PathBuf,
    pub language: Language,
    pub desktop: bool,
    pub i3d: bool,
    pub blenders: Vec<(Blender, bool)>,
}

impl Options {
    /// Vorauswahl: bei einem Update der jetzige Zustand.
    pub fn new(env: &Env) -> Options {
        let update = env.installed();
        let blenders = env.blenders();
        let any = blenders.iter().any(|b| b.addon);
        Options {
            language: env.saved_language().unwrap_or_else(Language::system),
            desktop: update.is_none() || env.desktop_link().exists(),
            i3d: update.is_some() && env.is_default(),
            blenders: blenders.into_iter().enumerate().map(|(i, b)| (b.clone(), if any || update.is_some() { b.addon } else { i == 0 })).collect(),
            dir: update.unwrap_or_else(|| env.default_dir()),
        }
    }
}

/// Alles nach dem Kopieren der Programmdateien. Fehler hier machen die Installation nicht ungültig und kommen als
/// Hinweise zurück.
pub fn finish_install(env: &Env, o: &Options, legacy: Option<&Path>) -> Vec<String> {
    let mut notes = Vec::new();
    let user = env.user_dir();
    for name in ["scripts", "icons", "assets"] {
        if let Err(e) = std::fs::create_dir_all(user.join(name)) {
            notes.push(t!("Folder not created: {} ({e})", user.join(name).display()));
        }
    }
    // Die App übernimmt die Sprache beim nächsten Start. Ihre Einstellungen selbst fasst der Installer nicht an.
    if env.saved_language() != Some(o.language) {
        if let Err(e) = std::fs::write(user.join("language"), o.language.code()) {
            notes.push(t!("Language not saved: {e}"));
        }
    }
    if let Some(old) = legacy {
        notes.extend(env.remove_legacy(old, &o.dir).err());
    }
    let exe = o.dir.join(EXE);
    let mut links = vec![env.start_link()];
    if o.desktop {
        links.push(env.desktop_link());
    } else {
        let _ = std::fs::remove_file(env.desktop_link());
    }
    for l in links {
        if let Err(e) = win::create_shortcut(&l, &exe) {
            notes.push(t!("Shortcut not created: {} ({e})", l.display()));
        }
    }
    if let Err(e) = env.associate(&exe, o.i3d) {
        notes.push(t!("i3d files not linked: {e}"));
    }
    for (b, _) in o.blenders.iter().filter(|b| b.1) {
        match env.install_addon(&o.dir.join(ADDON_SOURCE), b) {
            Ok(true) => {}
            Ok(false) => notes.push(t!("{}: Please switch on “Better GE Bridge” once under Preferences → Add-ons.", b.name())),
            Err(e) => notes.push(t!("{}: Add-on not installed ({e})", b.name())),
        }
    }
    notes
}

/// Verknüpfungen, Zuordnung und Zwischenspeicher entfernen, auf Wunsch auch Add-on und eigene Dateien.
pub fn finish_uninstall(env: &Env, addons: bool, user_files: bool) -> Vec<String> {
    let mut notes = Vec::new();
    for l in [env.start_link(), env.desktop_link()] {
        let _ = std::fs::remove_file(l);
    }
    env.remove_association();
    env.unregister();
    let mut remove = vec![env.local.join(r"betterGE\startup-v1"), env.local.join(r"bettereditor\shader_cache")];
    if addons {
        remove.extend(env.installed_addons());
    }
    if user_files {
        remove.extend([env.user_dir(), env.roaming.join("bettereditor"), env.local.join("betterGE"), env.local.join("bettereditor")]);
    }
    for d in remove.iter().filter(|d| d.exists()) {
        if let Err(e) = std::fs::remove_dir_all(d) {
            notes.push(t!("Not completely removed: {} ({e})", d.display()));
        }
    }
    notes
}

fn same(a: &Path, b: &Path) -> bool {
    let full = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    full(a) == full(b)
}

fn copy_missing(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.path().is_dir() {
            copy_missing(&e.path(), &target)?;
        } else if !target.exists() {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

/// Löscht in `from`, was in `to` gleich vorhanden ist. Abweichende Dateien bleiben.
fn remove_copied(from: &Path, to: &Path) -> io::Result<()> {
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.path().is_dir() {
            remove_copied(&e.path(), &target)?;
        } else if std::fs::read(e.path())? == std::fs::read(&target)? {
            std::fs::remove_file(e.path())?;
        }
    }
    let _ = std::fs::remove_dir(from);
    Ok(())
}

fn parse_version(name: &str) -> Option<(u32, u32)> {
    let (a, b) = name.split_once('.')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

fn steam_libraries() -> Vec<PathBuf> {
    let steam: Option<String> = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Valve\Steam").and_then(|k| k.get_value("SteamPath")).ok();
    let Some(steam) = steam.map(PathBuf::from) else { return Vec::new() };
    let text = std::fs::read_to_string(steam.join(r"steamapps\libraryfolders.vdf")).unwrap_or_default();
    let paths = text.lines().filter_map(|l| l.trim().strip_prefix("\"path\"")).map(|p| PathBuf::from(p.trim().trim_matches('"').replace(r"\\", r"\")));
    std::iter::once(steam.clone()).chain(paths).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Box_(Env, PathBuf);
    impl Drop for Box_ {
        fn drop(&mut self) {
            self.0.drop_sandbox();
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }
    fn sandbox(name: &str) -> Box_ {
        let root = std::env::temp_dir().join(format!("betterGE-user-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Box_(Env::sandbox(&root), root)
    }
    fn write(p: PathBuf, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// [Nutzer] Auch Blender 3.x wird angeboten, ab 3.6: ältere Versionen sind mit dem Add-on nicht geprüft.
    #[test]
    fn blender_3_is_found_from_3_6_on() {
        let s = sandbox("blender");
        let env = &s.0;
        for v in ["3.5", "3.6", "3.9"] {
            let dir = env.local.join(r"Programs\Blender Foundation").join(format!("Blender {v}"));
            write(dir.join("blender.exe"), "");
            write(dir.join(v).join("x"), "");
        }
        let found: Vec<_> = env.blenders().iter().map(|b| b.version).collect();
        assert!(found.contains(&(3, 6)) && found.contains(&(3, 9)) && !found.contains(&(3, 5)), "{found:?}");
    }

    #[test]
    fn i3d_goes_back_to_the_previous_program() {
        let s = sandbox("i3d");
        let (env, exe) = (&s.0, Path::new(r"C:\x\betterGE.exe"));
        env.write(r"Classes\.i3d", "", "i3DFileFormat").unwrap();
        env.associate(exe, false).unwrap();
        assert!(!env.is_default());
        env.associate(exe, true).unwrap();
        env.associate(exe, true).unwrap();
        assert!(env.is_default());
        env.associate(exe, false).unwrap();
        assert_eq!(env.read(r"Classes\.i3d", "").as_deref(), Some("i3DFileFormat"));
        env.associate(exe, true).unwrap();
        env.remove_association();
        assert_eq!(env.read(r"Classes\.i3d", "").as_deref(), Some("i3DFileFormat"));
        assert!(env.read(&format!(r"Classes\{PROG_ID}"), "").is_none());
    }

    #[test]
    fn install_replaces_the_nsis_version_and_keeps_own_files() {
        let s = sandbox("legacy");
        let env = &s.0;
        let old = env.local.join(r"Programs\Better GE");
        write(old.join("Uninstall.exe"), "");
        write(old.join(r"betterGE-python\x"), "");
        write(old.join(r"scripts\Map\mine.py"), "eigenes");
        write(old.join(r"icons\a.png"), "alt");
        write(env.user_dir().join(r"icons\a.png"), "neu");
        write(env.roaming.join(r"bettereditor\config.ron"), "(\n    language: German,\n)");
        assert_eq!(env.legacy(), Some(old.clone()));
        assert_eq!(env.saved_language(), Some(Language::German));

        let mut o = Options::new(env);
        assert!(o.desktop && !o.i3d);
        o.blenders.clear();
        o.language = Language::English;
        write(o.dir.join(EXE), "");
        env.adopt_legacy_files(&old).unwrap();
        assert!(old.join(r"icons\a.png").exists(), "abweichende Datei bleibt bis zuletzt liegen");
        let notes = finish_install(env, &o, Some(&old));
        assert_eq!(notes, Vec::<String>::new());
        assert_eq!(std::fs::read_to_string(env.user_dir().join(r"scripts\Map\mine.py")).unwrap(), "eigenes");
        assert_eq!(std::fs::read_to_string(env.user_dir().join(r"icons\a.png")).unwrap(), "neu");
        assert_eq!(std::fs::read_to_string(env.user_dir().join("language")).unwrap(), "en");
        assert!(env.desktop_link().exists() && env.start_link().exists() && env.legacy().is_none());

        assert!(finish_uninstall(env, true, false).is_empty());
        assert!(!env.desktop_link().exists() && env.user_dir().join(r"scripts\Map\mine.py").exists());
        assert!(finish_uninstall(env, true, true).is_empty());
        assert!(!env.user_dir().exists());
    }
}
