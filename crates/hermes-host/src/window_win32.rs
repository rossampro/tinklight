/// Apply Windows 11 DWM immersive dark mode and optional Mica backdrop to an HWND.
/// Graceful no-op on failure or non-Windows platforms.
#[cfg(windows)]
pub fn apply_dwm_appearance(hwnd: isize, dark: bool, mica: bool) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
    };

    if hwnd == 0 {
        return;
    }
    let hwnd = hwnd as HWND;
    let dark_val: i32 = if dark { 1 } else { 0 };
    // SAFETY: DwmSetWindowAttribute validates the HWND and attribute size; errors are ignored.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark_val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        // DWMSBT_MAINWINDOW (2) = Mica, DWMSBT_DISABLE (1) = none.
        let backdrop: i32 = if mica { 2 } else { 1 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            (&backdrop as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
}

#[cfg(not(windows))]
pub fn apply_dwm_appearance(_hwnd: isize, _dark: bool, _mica: bool) {}
