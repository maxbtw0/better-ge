//! Hintergrundmodus (`--background`): Better GE prüfen, während am PC weitergearbeitet wird.
//!
//! Zusagen in diesem Modus:
//! - Kein Fenster der App wird aktiv, liegt über anderen, steht auf dem Bildschirm oder in der Taskleiste. Die Fenster
//!   sind für Windows trotzdem sichtbar (nur neben allen Monitoren), sonst würde eframe nicht zeichnen und Screenshots
//!   blieben leer.
//! - Keine Datei-, Meldungs- oder Absturzdialoge, kein Explorer, kein Browser, kein Blender, nichts in die Zwischenablage.
//! - Einstellungen, Presets, Logs und Absturzvermerke des Nutzers bleiben unberührt: Gelesen und geschrieben wird eine
//!   Kopie in einem Temp-Ordner, der am Ende gelöscht wird.
//!
//! Die Fensterregeln gelten für alle Fenster des Haupt-Threads (auch Dock-Fenster), weil ein CBT-Hook jedes neue Fenster
//! abfängt. Wer Neues einbaut, das außerhalb davon etwas öffnet, fragt vorher [`blocked`].

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use eframe::egui;

static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Läuft die App im Hintergrundmodus?
pub fn active() -> bool {
    DIR.get().is_some()
}

/// Ersatz für die Ordner des Nutzers (`name`: „config“ oder „local“).
pub fn dir(name: &str) -> Option<PathBuf> {
    DIR.get().map(|d| d.join(name))
}

/// `true` im Hintergrundmodus; vermerkt im Log, was dort nicht aufgeht.
pub fn blocked(what: &str) -> bool {
    if active() {
        tracing::warn!("{}", t!("Background mode: {what} not opened"));
    }
    active()
}

/// Als Allererstes in `main` aufrufen (vor Log und Einstellungen).
pub fn init() -> Result<(), String> {
    let temp = std::env::temp_dir().join(format!("betterGE-background-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let config = temp.join("config");
    std::fs::create_dir_all(&config).map_err(|e| format!("{}: {e}", config.display()))?;
    // vor dem ersten normalen Start von 1.0 liegen die Einstellungen noch im alten Ordner
    let user = crate::config::config_dir().filter(|d| d.join("config.ron").is_file()).or_else(crate::config::legacy_config_dir);
    if let Some(user) = user {
        copy_settings(&user, &config).map_err(|e| format!("{}: {e}", user.display()))?;
    }
    #[cfg(windows)]
    windows::install()?;
    let _ = DIR.set(temp);
    Ok(())
}

/// Temp-Ordner entfernen (am Ende von `main`).
pub fn cleanup() {
    if let Some(d) = DIR.get() {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// Einstellungsdateien samt Unterordnern kopieren (fehlt der Ordner, gelten Standardwerte).
fn copy_settings(from: &Path, to: &Path) -> std::io::Result<()> {
    let Ok(entries) = std::fs::read_dir(from) else { return Ok(()) };
    for e in entries {
        let e = e?;
        // Assets können sehr groß sein und werden nur gelesen: Der Pfad steht in den Einstellungen.
        if e.file_name() == crate::config::ASSETS {
            continue;
        }
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            std::fs::create_dir_all(&target)?;
            copy_settings(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

/// Fenster nicht aktiv und nicht in der Taskleiste erzeugen. Muss auf jeden `ViewportBuilder` angewendet werden:
/// winit zeigt „aktive“ Fenster sonst mit `SW_SHOW`.
pub fn window(b: egui::ViewportBuilder) -> egui::ViewportBuilder {
    if active() {
        b.with_active(false).with_taskbar(false)
    } else {
        b
    }
}

/// Zwischenablage und Browser gehören dem Nutzer.
pub fn guard(ctx: &egui::Context) {
    if active() {
        ctx.on_end_pass("background", std::sync::Arc::new(|ui: &mut egui::Ui| ui.ctx().output_mut(|o| o.commands.clear())));
    }
}

#[cfg(windows)]
mod windows {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::System::Diagnostics::Debug::{SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    thread_local! {
        /// Ursprüngliche Fensterprozeduren.
        static PROCS: RefCell<HashMap<isize, WNDPROC>> = RefCell::default();
    }

    pub fn install() -> Result<(), String> {
        unsafe {
            // keine Fenster von Windows bei Absturz oder fehlenden Dateien
            SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
            if SetWindowsHookExW(WH_CBT, Some(cbt), std::ptr::null_mut(), GetCurrentThreadId()).is_null() {
                return Err(t!("Window hook not set: {}", std::io::Error::last_os_error()));
            }
        }
        Ok(())
    }

    /// Verhindert jedes Aktivieren und hängt sich vor die Fensterprozedur neuer Hauptfenster.
    unsafe extern "system" fn cbt(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        match code as u32 {
            HCBT_ACTIVATE => return 1,
            HCBT_CREATEWND => {
                let create = &*(*(l as *const CBT_CREATEWNDW)).lpcs;
                if create.style as u32 & WS_CHILD == 0 && create.style as u32 & WS_CAPTION == WS_CAPTION {
                    let hwnd = w as HWND;
                    let old = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
                    PROCS.with_borrow_mut(|p| p.insert(hwnd as isize, std::mem::transmute::<isize, WNDPROC>(old)));
                    SetWindowLongPtrW(hwnd, GWLP_WNDPROC, window_proc as *const () as isize);
                }
            }
            _ => {}
        }
        CallNextHookEx(std::ptr::null_mut(), code, w, l)
    }

    unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match msg {
            // winit setzt den erweiterten Stil bei jeder Zustandsänderung neu
            WM_STYLECHANGING if w as i32 == GWL_EXSTYLE => {
                let s = &mut *(l as *mut STYLESTRUCT);
                s.styleNew = ex_style(s.styleNew);
            }
            WM_WINDOWPOSCHANGING => {
                let p = &mut *(l as *mut WINDOWPOS);
                p.flags |= SWP_NOACTIVATE;
                p.hwndInsertAfter = HWND_BOTTOM;
                let mut now: RECT = std::mem::zeroed();
                GetWindowRect(hwnd, &mut now);
                let (x, y) = if p.flags & SWP_NOMOVE != 0 { (now.left, now.top) } else { (p.x, p.y) };
                let (cx, cy) = if p.flags & SWP_NOSIZE != 0 { (now.right - now.left, now.bottom - now.top) } else { (p.cx, p.cy) };
                let screen = [SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN].map(|m| GetSystemMetrics(m));
                if let Some(x) = off_screen([x, y, cx, cy], screen) {
                    (p.x, p.y) = (x, y);
                    p.flags &= !SWP_NOMOVE;
                }
            }
            _ => {}
        }
        let old = PROCS.with_borrow_mut(|p| if msg == WM_NCDESTROY { p.remove(&(hwnd as isize)) } else { p.get(&(hwnd as isize)).copied() }).flatten();
        CallWindowProcW(old, hwnd, msg, w, l)
    }

    /// Nicht aktivierbar, kein Eintrag in Taskleiste und Alt+Tab.
    fn ex_style(style: u32) -> u32 {
        (style | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) & !(WS_EX_APPWINDOW | WS_EX_TOPMOST)
    }

    /// Neues x eines Fensters, das den Bildschirmbereich berührt (beide: x, y, Breite, Höhe). Alle Fenster rücken um
    /// denselben Betrag nach rechts, ihre Lage zueinander (Andocken) bleibt also erhalten.
    fn off_screen([x, y, w, h]: [i32; 4], [sx, sy, sw, sh]: [i32; 4]) -> Option<i32> {
        let visible = x < sx + sw && x + w.max(1) > sx && y < sy + sh && y + h.max(1) > sy;
        visible.then(|| x + sw + w.max(0) + 200)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn windows_are_moved_beside_all_monitors_once() {
            let screen = [-1920, 0, 4480, 1440];
            for x in [-3000, -1950, 0, 2559] {
                let moved = off_screen([x, 100, 1600, 950], screen);
                let at = moved.unwrap_or(x);
                assert!(at >= 2560 || at + 1600 <= -1920, "{x} → {at}");
                assert_eq!(off_screen([at, 100, 1600, 950], screen), None, "bleibt danach liegen");
            }
        }

        #[test]
        fn style_keeps_windows_out_of_taskbar_and_focus() {
            let s = ex_style(WS_EX_APPWINDOW | WS_EX_TOPMOST | WS_EX_ACCEPTFILES);
            assert_eq!(s, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_ACCEPTFILES);
        }
    }
}

#[cfg(test)]
mod tests {
    /// Dialoge und fremde Programme nur über die Stellen, die den Hintergrundmodus kennen. Schlägt der Test an:
    /// `crate::file_dialog::FileDialog` verwenden bzw. vorher `crate::background::blocked(…)` fragen.
    #[test]
    fn dialogs_and_programs_respect_background_mode() {
        fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                if e.path().is_dir() {
                    sources(&e.path(), out);
                } else if e.path().extension().is_some_and(|x| x == "rs") {
                    out.push(e.path());
                }
            }
        }
        let mut files = Vec::new();
        sources(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
        assert!(files.len() > 50);
        for f in files.iter().filter(|f| !f.ends_with("background.rs")) {
            let text = std::fs::read_to_string(f).unwrap();
            assert!(f.ends_with("file_dialog.rs") || !text.contains("rfd::"), "{}: rfd direkt benutzt", f.display());
            for needle in ["process::Command::new", "ViewportCommand::Focus", "ViewportBuilder::default()"] {
                assert!(!text.contains(needle) || text.contains("background::"), "{}: {needle} ohne Hintergrundmodus", f.display());
            }
        }
    }
}
