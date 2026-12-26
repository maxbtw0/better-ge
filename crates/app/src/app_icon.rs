//! Programm-Icon der Fenster (Titelleiste, Taskleiste, Alt+Tab).
//!
//! Unter Windows kommt es aus der EXE (`build.rs`), weil die ICO für kleine Größen eigene Zeichnungen enthält.
//! eframe würde stattdessen ein einzelnes Bild herunterskalieren.

/// Icon für den `ViewportBuilder` des Hauptfensters. Leer heißt unter Windows: eframe setzt sein egui-Logo nicht.
pub fn viewport_icon() -> egui::IconData {
    #[cfg(windows)]
    return egui::IconData::default();
    #[cfg(not(windows))]
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon/betterGE.png")).expect("betterGE.png")
}

/// Setzt das Icon für die Fensterklasse und damit auch für alle später geöffneten Extrafenster.
#[cfg(windows)]
pub fn set_class_icon(cc: &eframe::CreationContext<'_>) {
    use eframe::wgpu::rwh::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    /// Nummer des Icons in `assets/icon/betterGE.rc`.
    const ICON_ID: usize = 1;

    let Ok(RawWindowHandle::Win32(handle)) = cc.window_handle().map(|h| h.as_raw()) else { return };
    let hwnd = handle.hwnd.get() as windows_sys::Win32::Foundation::HWND;
    for (slot, metric) in [(GCLP_HICON, SM_CXICON), (GCLP_HICONSM, SM_CXSMICON)] {
        // SAFETY: gültiges Fenster dieses Threads; das Icon bleibt mit LR_SHARED bis zum Programmende geladen.
        unsafe {
            let size = GetSystemMetrics(metric);
            let icon = LoadImageW(GetModuleHandleW(std::ptr::null()), ICON_ID as *const u16, IMAGE_ICON, size, size, LR_SHARED);
            if icon.is_null() {
                tracing::warn!("App icon ({size} px) could not be loaded: {}", std::io::Error::last_os_error());
            } else {
                SetClassLongPtrW(hwnd, slot, icon as isize);
            }
        }
    }
}

#[cfg(not(windows))]
pub fn set_class_icon(_cc: &eframe::CreationContext<'_>) {}
