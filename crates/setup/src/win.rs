//! Windows-Aufrufe: Adminrechte, Verknüpfungen, Explorer benachrichtigen.

use std::io;
use std::path::Path;

use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

pub fn is_admin() -> bool {
    // SAFETY: Aufruf ohne Vorbedingungen.
    unsafe { IsUserAnAdmin().as_bool() }
}

/// Fehler mit Windows-Fehlernummer (`HRESULT_FROM_WIN32` zurückgerechnet).
fn io_error(e: windows::core::Error) -> io::Error {
    let code = e.code().0;
    io::Error::from_raw_os_error(if code as u32 >> 16 == 0x8007 { code & 0xffff } else { code })
}

/// Startet `exe` mit Adminrechten, wartet und liefert den Exitcode. Lehnt der Nutzer ab: Windows-Fehler 1223.
pub fn run_as_admin(exe: &Path, args: &[&str]) -> io::Result<u32> {
    let file = HSTRING::from(exe);
    let args = HSTRING::from(args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: `file` und `args` leben bis nach dem Aufruf, das Handle wird genau einmal geschlossen.
    unsafe {
        ShellExecuteExW(&mut info).map_err(io_error)?;
        let mut code = 0;
        let waited = WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0;
        let result = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        result.map_err(io_error)?;
        if waited { Ok(code) } else { Err(io::Error::last_os_error()) }
    }
}

/// Anführungszeichen nach den Regeln von `CommandLineToArgvW`: Backslashes davor verdoppeln.
fn quote(arg: &str) -> String {
    let trailing = arg.len() - arg.trim_end_matches('\\').len();
    format!("\"{}{}\"", arg.replace('"', ""), "\\".repeat(trailing))
}

pub fn create_shortcut(link: &Path, target: &Path) -> io::Result<()> {
    if let Some(p) = link.parent() {
        std::fs::create_dir_all(p)?;
    }
    let make = || -> windows::core::Result<()> {
        // SAFETY: COM wird im eigenen Thread initialisiert, alle Zeichenketten leben bis zum Ende.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shell.SetPath(&HSTRING::from(target))?;
            if let Some(dir) = target.parent() {
                shell.SetWorkingDirectory(&HSTRING::from(dir))?;
            }
            shell.cast::<IPersistFile>()?.Save(&HSTRING::from(link), true)
        }
    };
    make().map_err(io_error)
}

/// Explorer soll Dateizuordnungen neu lesen.
pub fn associations_changed() {
    // SAFETY: SHCNF_IDLIST ohne Elemente.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) }
}

/// Öffnet eine Adresse wie `ms-settings:` im zuständigen Programm.
pub fn open(what: &str) {
    let what = HSTRING::from(what);
    // SAFETY: `what` lebt bis nach dem Aufruf.
    unsafe {
        ShellExecuteW(None, w!("open"), &what, None, None, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL);
    }
}

/// Icon aus der EXE für Taskleiste und Alt+Tab (Nummer 1 in `setup.rc`).
pub fn set_class_icon(cc: &eframe::CreationContext<'_>) {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;
    let Some(hwnd) = window(cc) else { return };
    for (slot, metric) in [(GCLP_HICON, SM_CXICON), (GCLP_HICONSM, SM_CXSMICON)] {
        // SAFETY: gültiges Fenster dieses Threads; das Icon bleibt mit LR_SHARED bis zum Programmende geladen.
        unsafe {
            let size = GetSystemMetrics(metric);
            let Ok(module) = GetModuleHandleW(None) else { return };
            if let Ok(icon) = LoadImageW(Some(module.into()), PCWSTR(1 as *const u16), IMAGE_ICON, size, size, LR_SHARED) {
                SetClassLongPtrW(hwnd, slot, icon.0 as isize);
            }
        }
    }
}

fn window(cc: &eframe::CreationContext<'_>) -> Option<windows::Win32::Foundation::HWND> {
    use eframe::wgpu::rwh::{HasWindowHandle, RawWindowHandle};
    let Ok(RawWindowHandle::Win32(h)) = cc.window_handle().map(|h| h.as_raw()) else { return None };
    Some(windows::Win32::Foundation::HWND(h.hwnd.get() as *mut _))
}

/// Runde Ecken wie bei anderen Fenstern von Windows 11 (ältere Versionen lehnen das ab).
pub fn round_corners(cc: &eframe::CreationContext<'_>) {
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
    let Some(hwnd) = window(cc) else { return };
    let round = DWMWCP_ROUND;
    // SAFETY: gültiges Fenster dieses Threads, Größe passt zum Wert.
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const round).cast(), size_of_val(&round) as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_survive_quoting() {
        assert_eq!(quote(r"C:\Program Files\Better GE"), r#""C:\Program Files\Better GE""#);
        assert_eq!(quote(r"D:\"), r#""D:\\""#);
    }

    #[test]
    fn shortcut_is_written() {
        let link = std::env::temp_dir().join(format!("betterGE-link-{}/a.lnk", std::process::id()));
        create_shortcut(&link, Path::new(r"C:\Windows\explorer.exe")).unwrap();
        assert!(std::fs::metadata(&link).unwrap().len() > 100);
        std::fs::remove_dir_all(link.parent().unwrap()).unwrap();
    }
}
