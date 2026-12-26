//! Installer und Deinstaller von Better GE.
//!
//! Dieselbe EXE ist beides: Mit angehängten Programmdateien ([`payload`]) installiert sie, ohne entfernt sie das
//! Programm, in dessen Ordner sie liegt. Die Oberfläche läuft immer mit den Rechten des Nutzers. Nur für das Schreiben
//! in den Programmordner startet sie sich bei Bedarf ein zweites Mal mit Adminrechten (`--worker-…`).
//!
//! Weitere Aufrufe: `--silent [--dir ordner]` ohne Oberfläche, `--sandbox ordner` für Tests ohne Spuren beim Nutzer,
//! `--shots ordner` für Bilder aller Seiten.

#![cfg_attr(not(test), windows_subsystem = "windows")]

#[macro_use]
extern crate i18n;

mod files;
mod payload;
mod ui;
mod user;
mod win;

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use files::Error;
use payload::Payload;
use user::{Env, Options};

#[derive(Default)]
struct Args {
    silent: bool,
    dir: Option<PathBuf>,
    previous: Option<PathBuf>,
    sandbox: Option<PathBuf>,
    shots: Option<PathBuf>,
    uninstall: Option<PathBuf>,
    worker_install: Option<PathBuf>,
    worker_uninstall: Option<PathBuf>,
}

fn parse_args() -> Args {
    let mut a = Args::default();
    let mut it = std::env::args_os().skip(1);
    while let Some(name) = it.next() {
        let slot = match name.to_string_lossy().as_ref() {
            "--silent" => {
                a.silent = true;
                continue;
            }
            "--dir" => &mut a.dir,
            "--previous" => &mut a.previous,
            "--sandbox" => &mut a.sandbox,
            "--shots" => &mut a.shots,
            "--uninstall" => &mut a.uninstall,
            "--worker-install" => &mut a.worker_install,
            "--worker-uninstall" => &mut a.worker_uninstall,
            _ => continue,
        };
        *slot = it.next().map(PathBuf::from);
    }
    a
}

fn main() {
    let args = parse_args();
    std::process::exit(match run(&args) {
        Ok(()) => 0,
        Err(e) => e.code() as i32,
    });
}

fn run(args: &Args) -> Result<(), Error> {
    let exe = std::env::current_exe()?;
    let env = args.sandbox.as_deref().map(Env::sandbox).or_else(Env::real).ok_or(std::io::ErrorKind::NotFound).map_err(std::io::Error::from)?;
    let payload = Payload::open(&exe)?;
    if let Some(dir) = &args.worker_uninstall {
        return work_uninstall(&env, dir);
    }
    if let (Some(dir), Some(p)) = (&args.worker_install, &payload) {
        return work_install(&env, p, dir, args.previous.as_deref());
    }
    i18n::set_language(env.saved_language().unwrap_or_else(i18n::Language::system));
    if let Some(dir) = &args.shots {
        return ui::shots(env, dir, payload).map_err(|e| std::io::Error::other(e).into());
    }

    if let Some(payload) = payload {
        let mut options = Options::new(&env);
        if let Some(d) = &args.dir {
            options.dir = d.clone();
        }
        if args.silent {
            return install(&env, &options, &payload).map(|_| ());
        }
        return ui::install(env, options, payload).map_err(|e| std::io::Error::other(e).into());
    }

    let Some(dir) = &args.uninstall else {
        return start_uninstaller(&exe, args);
    };
    let result = if args.silent { uninstall(&env, dir, true, false).map(|_| ()) } else { ui::uninstall(env, dir.clone()).map_err(|e| std::io::Error::other(e).into()) };
    delete_temp_copy(&exe);
    result
}

/// Installiert mit den gewählten Optionen und liefert Hinweise zu Teilen, die nicht geklappt haben.
pub fn install(env: &Env, o: &Options, payload: &Payload) -> Result<Vec<String>, Error> {
    let legacy = env.legacy();
    if let Some(old) = &legacy {
        files::check_not_running(old)?;
        env.adopt_legacy_files(old)?;
    }
    let previous = env.installed().filter(|p| *p != o.dir);
    if let Some(p) = &previous {
        files::check_not_running(p)?;
    }
    let admin = !win::is_admin() && (files::needs_admin(&o.dir) || previous.as_deref().is_some_and(files::needs_admin));
    if admin {
        let dir = o.dir.to_string_lossy();
        let old = previous.as_ref().map(|p| p.to_string_lossy());
        let mut args = vec!["--worker-install", dir.as_ref()];
        if let Some(p) = &old {
            args.extend(["--previous", p.as_ref()]);
        }
        Error::from_code(win::run_as_admin(&std::env::current_exe()?, &args)?)?;
        // Der Eintrag gilt jetzt für den ganzen PC.
        env.unregister();
    } else {
        work_install(env, payload, &o.dir, previous.as_deref())?;
    }
    Ok(user::finish_install(env, o, legacy.as_deref()))
}

fn work_install(env: &Env, payload: &Payload, dir: &Path, previous: Option<&Path>) -> Result<(), Error> {
    files::install(payload, dir)?;
    if let Some(p) = previous {
        files::uninstall(p)?;
    }
    env.register(dir, payload.unpacked)?;
    Ok(())
}

pub fn uninstall(env: &Env, dir: &Path, addons: bool, user_files: bool) -> Result<Vec<String>, Error> {
    files::check_not_running(dir)?;
    if !win::is_admin() && files::needs_admin(dir) {
        let path = dir.to_string_lossy();
        Error::from_code(win::run_as_admin(&std::env::current_exe()?, &["--worker-uninstall", path.as_ref()])?)?;
    } else {
        work_uninstall(env, dir)?;
    }
    Ok(user::finish_uninstall(env, addons, user_files))
}

fn work_uninstall(env: &Env, dir: &Path) -> Result<(), Error> {
    files::uninstall(dir)?;
    env.unregister();
    Ok(())
}

const TEMP_PREFIX: &str = "betterGE-uninstall-";

/// Eine laufende EXE kann sich nicht selbst löschen: Der Deinstaller arbeitet deshalb aus einer Kopie in %TEMP%.
fn start_uninstaller(exe: &Path, args: &Args) -> Result<(), Error> {
    let dir = exe.parent().unwrap_or(Path::new(""));
    if !dir.join(files::LIST).is_file() {
        let text = t!("This setup file is incomplete. Please download it again.");
        rfd::MessageDialog::new().set_title(user::APP).set_description(text).set_level(rfd::MessageLevel::Error).show();
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidData).into());
    }
    let temp = std::env::temp_dir().join(format!("{TEMP_PREFIX}{}", std::process::id()));
    std::fs::create_dir_all(&temp)?;
    let copy = temp.join(files::UNINSTALLER);
    std::fs::copy(exe, &copy)?;
    let mut cmd = std::process::Command::new(copy);
    // Der Arbeitsordner darf nicht im Programmordner liegen, sonst lässt er sich nicht löschen.
    cmd.current_dir(std::env::temp_dir()).arg("--uninstall").arg(dir);
    if args.silent {
        cmd.arg("--silent");
    }
    if let Some(s) = &args.sandbox {
        cmd.arg("--sandbox").arg(s);
    }
    cmd.spawn()?;
    Ok(())
}

/// Löscht die Kopie in %TEMP%, sobald dieser Prozess beendet ist.
fn delete_temp_copy(exe: &Path) {
    let Some(dir) = exe.parent().filter(|d| d.file_name().is_some_and(|n| n.to_string_lossy().starts_with(TEMP_PREFIX))) else { return };
    let line = format!("/d /c ping -n 3 127.0.0.1 >nul & del \"{}\" & rmdir \"{}\"", exe.display(), dir.display());
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("cmd").raw_arg(line).current_dir(std::env::temp_dir()).creation_flags(CREATE_NO_WINDOW).spawn();
}
