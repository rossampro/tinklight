//! Native Windows 11 app icon, window raise/focus, system tray,
//! balloon/toast notifications, and global quick-entry hotkey (`Alt+Shift+H`).

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TraySignal {
    Activate,
    QuickEntry,
    NotificationClicked {
        profile: Option<String>,
        session_id: Option<String>,
    },
}

/// Registry subkey under `HKCU` for an explicit `AppUserModelID`.
pub fn app_user_model_reg_subkey(aumid: &str) -> String {
    format!(r"Software\Classes\AppUserModelId\{aumid}")
}

/// Select the best-matching image entry from a Windows `.ico` file buffer.
/// Returns the raw DIB or PNG payload slice for `CreateIconFromResourceEx`.
pub fn pick_ico_entry(ico: &[u8], preferred_size: u8) -> Option<&[u8]> {
    if ico.len() < 6 {
        return None;
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let icon_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if reserved != 0 || icon_type != 1 || count == 0 {
        return None;
    }
    let table_end = 6usize.checked_add(count.checked_mul(16)?)?;
    if ico.len() < table_end {
        return None;
    }

    let target = if preferred_size == 0 {
        256i32
    } else {
        preferred_size as i32
    };
    let mut best: Option<(i32, usize, usize)> = None;
    for i in 0..count {
        let base = 6 + i * 16;
        let width_raw = ico[base];
        let width = if width_raw == 0 {
            256i32
        } else {
            width_raw as i32
        };
        let bytes_in_res = u32::from_le_bytes([
            ico[base + 8],
            ico[base + 9],
            ico[base + 10],
            ico[base + 11],
        ]) as usize;
        let image_offset = u32::from_le_bytes([
            ico[base + 12],
            ico[base + 13],
            ico[base + 14],
            ico[base + 15],
        ]) as usize;
        let end = image_offset.checked_add(bytes_in_res)?;
        if bytes_in_res == 0 || end > ico.len() {
            continue;
        }
        let dist = (width - target).abs();
        if best.is_none_or(|(best_dist, _, _)| dist < best_dist) {
            best = Some((dist, image_offset, end));
        }
    }
    let (_, start, end) = best?;
    ico.get(start..end)
}

#[cfg(windows)]
#[allow(clippy::upper_case_acronyms)]
mod imp {
    use std::cell::Cell;
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread::{self, JoinHandle};

    use super::{TraySignal, pick_ico_entry};
    use crate::credentials::encode_wide_nul;

    type HWND = isize;
    type HICON = isize;
    type HINSTANCE = isize;
    type WPARAM = usize;
    type LPARAM = isize;
    type LRESULT = isize;
    type WNDPROC = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

    const WM_CLOSE: u32 = 0x0010;
    const WM_DESTROY: u32 = 0x0002;
    const WM_SETICON: u32 = 0x0080;
    const WM_HOTKEY: u32 = 0x0312;
    const WM_LBUTTONUP: isize = 0x0202;
    const WM_LBUTTONDBLCLK: isize = 0x0203;
    const NIN_BALLOONUSERCLICK: isize = 0x0405;
    const WM_APP: u32 = 0x8000;
    const WM_TRAY_CALLBACK: u32 = WM_APP + 1;

    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;
    const HWND_MESSAGE: HWND = -3;
    const GWLP_USERDATA: i32 = -21;

    const NIM_ADD: u32 = 0;
    const NIM_MODIFY: u32 = 1;
    const NIM_DELETE: u32 = 2;

    const NIF_MESSAGE: u32 = 0x0000_0001;
    const NIF_ICON: u32 = 0x0000_0002;
    const NIF_TIP: u32 = 0x0000_0004;
    const NIF_INFO: u32 = 0x0000_0010;
    const NIIF_INFO: u32 = 0x0000_0001;
    const NIIF_USER: u32 = 0x0000_0004;
    const NIIF_LARGE_ICON: u32 = 0x0000_0020;

    #[cfg(not(test))]
    type HKEY = usize;
    #[cfg(not(test))]
    const HKEY_CURRENT_USER: HKEY = 0x8000_0001;
    #[cfg(not(test))]
    const KEY_WRITE: u32 = 0x0002_0006;
    #[cfg(not(test))]
    const REG_SZ: u32 = 1;
    #[cfg(not(test))]
    const REG_OPTION_NON_VOLATILE: u32 = 0;

    const MOD_ALT: u32 = 0x0001;
    const MOD_SHIFT: u32 = 0x0004;
    const MOD_NOREPEAT: u32 = 0x4000;
    const VK_H: u32 = 0x48;
    const HOTKEY_ID: i32 = 1;
    const TRAY_ICON_ID: u32 = 1;
    const IDI_APPLICATION: usize = 32512;

    #[repr(C)]
    struct WNDCLASSEXW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: Option<WNDPROC>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: HINSTANCE,
        h_icon: HICON,
        h_cursor: isize,
        hbr_background: isize,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: HICON,
    }

    #[repr(C)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct MSG {
        hwnd: HWND,
        message: u32,
        w_param: WPARAM,
        l_param: LPARAM,
        time: u32,
        pt: POINT,
    }

    #[repr(C)]
    struct NOTIFYICONDATAW {
        cb_size: u32,
        h_wnd: HWND,
        u_id: u32,
        u_flags: u32,
        u_callback_message: u32,
        h_icon: HICON,
        sz_tip: [u16; 128],
        dw_state: u32,
        dw_state_mask: u32,
        sz_info: [u16; 256],
        u_timeout_or_version: u32,
        sz_info_title: [u16; 64],
        dw_info_flags: u32,
        guid_item: [u8; 16],
        h_balloon_icon: HICON,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateIconFromResourceEx(
            presbits: *const u8,
            dw_res_size: u32,
            f_icon: i32,
            dw_ver: u32,
            cx_desired: i32,
            cy_desired: i32,
            flags: u32,
        ) -> HICON;
        fn DestroyIcon(h_icon: HICON) -> i32;
        fn LoadIconW(h_instance: HINSTANCE, lp_icon_name: *const u16) -> HICON;
        fn SendMessageW(h_wnd: HWND, msg: u32, w_param: WPARAM, l_param: LPARAM) -> LRESULT;
        fn PostMessageW(h_wnd: HWND, msg: u32, w_param: WPARAM, l_param: LPARAM) -> i32;
        fn ShowWindow(h_wnd: HWND, n_cmd_show: i32) -> i32;
        fn IsIconic(h_wnd: HWND) -> i32;
        fn SetForegroundWindow(h_wnd: HWND) -> i32;
        fn GetForegroundWindow() -> HWND;
        fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
        fn CreateWindowExW(
            dw_ex_style: u32,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: u32,
            x: i32,
            y: i32,
            n_width: i32,
            n_height: i32,
            h_wnd_parent: HWND,
            h_menu: isize,
            h_instance: HINSTANCE,
            lp_param: *mut std::ffi::c_void,
        ) -> HWND;
        fn DestroyWindow(h_wnd: HWND) -> i32;
        fn DefWindowProcW(h_wnd: HWND, msg: u32, w_param: WPARAM, l_param: LPARAM) -> LRESULT;
        fn GetMessageW(
            lp_msg: *mut MSG,
            h_wnd: HWND,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> i32;
        fn TranslateMessage(lp_msg: *const MSG) -> i32;
        fn DispatchMessageW(lp_msg: *const MSG) -> LRESULT;
        fn PostQuitMessage(n_exit_code: i32);
        fn SetWindowLongPtrW(h_wnd: HWND, n_index: i32, dw_new_long: isize) -> isize;
        fn GetWindowLongPtrW(h_wnd: HWND, n_index: i32) -> isize;
        fn RegisterHotKey(h_wnd: HWND, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(h_wnd: HWND, id: i32) -> i32;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn Shell_NotifyIconW(dw_message: u32, lp_data: *const NOTIFYICONDATAW) -> i32;
        #[cfg(not(test))]
        fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
    }

    #[cfg(not(test))]
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegCreateKeyExW(
            h_key: HKEY,
            lp_sub_key: *const u16,
            reserved: u32,
            lp_class: *const u16,
            dw_options: u32,
            sam_desired: u32,
            lp_security_attributes: *const std::ffi::c_void,
            phk_result: *mut HKEY,
            lpdw_disposition: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            h_key: HKEY,
            lp_value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegCloseKey(h_key: HKEY) -> i32;
    }

    pub fn register_windows_app_identity(
        aumid: &str,
        display_name: &str,
        icon_png: Option<&[u8]>,
    ) {
        #[cfg(test)]
        {
            let _ = (aumid, display_name, icon_png);
        }
        #[cfg(not(test))]
        {
            let aumid_w = encode_wide_nul(aumid);
            unsafe {
                let _ = SetCurrentProcessExplicitAppUserModelID(aumid_w.as_ptr());
            }

            let icon_path = icon_png.and_then(|bytes| {
                let dir = crate::paths::desktop_state_dir();
                let path = dir.join("app-icon.png");
                let needs_write = std::fs::read(&path)
                    .map(|existing| existing != bytes)
                    .unwrap_or(true);
                if needs_write {
                    let _ = std::fs::create_dir_all(&dir);
                    std::fs::write(&path, bytes).ok()?;
                }
                Some(path)
            });

            let subkey_w = encode_wide_nul(&super::app_user_model_reg_subkey(aumid));
            let mut hkey: HKEY = 0;
            let rc = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    subkey_w.as_ptr(),
                    0,
                    std::ptr::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_WRITE,
                    std::ptr::null(),
                    &mut hkey,
                    std::ptr::null_mut(),
                )
            };
            if rc == 0 && hkey != 0 {
                let set_sz = |name: &str, val: &str| {
                    let name_w = encode_wide_nul(name);
                    let val_w = encode_wide_nul(val);
                    let byte_len = (val_w.len() * std::mem::size_of::<u16>()) as u32;
                    unsafe {
                        let _ = RegSetValueExW(
                            hkey,
                            name_w.as_ptr(),
                            0,
                            REG_SZ,
                            val_w.as_ptr() as *const u8,
                            byte_len,
                        );
                    }
                };
                set_sz("DisplayName", display_name);
                if let Some(ref path) = icon_path {
                    set_sz("IconUri", &path.to_string_lossy());
                }
                unsafe {
                    let _ = RegCloseKey(hkey);
                }
            }
        }
    }

    fn create_hicon(ico_bytes: &[u8], size: i32) -> HICON {
        let Some(slice) = pick_ico_entry(ico_bytes, size.clamp(0, 255) as u8) else {
            return 0;
        };
        // SAFETY: slice bounds are checked by pick_ico_entry; Win32 copies icon data internally.
        unsafe {
            CreateIconFromResourceEx(
                slice.as_ptr(),
                slice.len() as u32,
                1,
                0x0003_0000,
                size,
                size,
                0,
            )
        }
    }

    fn copy_wide_trunc<const N: usize>(dst: &mut [u16; N], s: &str) {
        dst.fill(0);
        for (slot, unit) in dst.iter_mut().take(N - 1).zip(s.encode_utf16()) {
            *slot = unit;
        }
    }

    pub fn apply_window_icon_from_ico(hwnd: isize, ico_bytes: &[u8]) {
        if hwnd == 0 {
            return;
        }
        let big = create_hicon(ico_bytes, 32);
        let small = create_hicon(ico_bytes, 16);
        // SAFETY: WM_SETICON associates the HICONs with the live HWND.
        unsafe {
            if big != 0 {
                let _ = SendMessageW(hwnd, WM_SETICON, ICON_BIG, big);
            }
            if small != 0 {
                let _ = SendMessageW(hwnd, WM_SETICON, ICON_SMALL, small);
            }
        }
    }

    pub fn raise_window(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        // SAFETY: Win32 ignores invalid HWNDs gracefully.
        unsafe {
            if IsIconic(hwnd) != 0 {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }

    pub fn is_window_foreground(hwnd: isize) -> bool {
        if hwnd == 0 {
            return false;
        }
        // SAFETY: pure HWND comparison.
        unsafe { GetForegroundWindow() == hwnd }
    }

    type NotificationTargetSlot = Arc<Mutex<Option<(String, String)>>>;

    struct TrayThreadState {
        main_hwnd: HWND,
        last_notification_target: NotificationTargetSlot,
        on_signal: Box<dyn Fn(TraySignal) + Send + 'static>,
    }

    thread_local! {
        static ACTIVE_TRAY_STATE: Cell<*mut TrayThreadState> = const { Cell::new(std::ptr::null_mut()) };
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        w_param: WPARAM,
        l_param: LPARAM,
    ) -> LRESULT {
        let mut ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayThreadState };
        if ptr.is_null() {
            ptr = ACTIVE_TRAY_STATE.with(Cell::get);
        }
        match msg {
            WM_TRAY_CALLBACK => {
                if l_param == NIN_BALLOONUSERCLICK && !ptr.is_null() {
                    let st = unsafe { &*ptr };
                    raise_window(st.main_hwnd);
                    let target = st
                        .last_notification_target
                        .lock()
                        .ok()
                        .and_then(|g| g.clone());
                    let (profile, session_id) = match target {
                        Some((p, s)) => (Some(p), Some(s)),
                        None => (None, None),
                    };
                    (st.on_signal)(TraySignal::NotificationClicked {
                        profile,
                        session_id,
                    });
                } else if (l_param == WM_LBUTTONUP || l_param == WM_LBUTTONDBLCLK)
                    && !ptr.is_null()
                {
                    let st = unsafe { &*ptr };
                    raise_window(st.main_hwnd);
                    (st.on_signal)(TraySignal::Activate);
                }
                0
            }
            WM_HOTKEY => {
                if !ptr.is_null() {
                    let st = unsafe { &*ptr };
                    raise_window(st.main_hwnd);
                    (st.on_signal)(TraySignal::QuickEntry);
                }
                0
            }
            WM_CLOSE => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                0
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
        }
    }

    pub struct Win32TrayHost {
        main_hwnd: HWND,
        tray_hwnd: HWND,
        balloon_icon: HICON,
        last_notification_target: NotificationTargetSlot,
        thread: Option<JoinHandle<()>>,
    }

    impl Win32TrayHost {
        pub fn start(
            main_hwnd: isize,
            ico_bytes: Option<&'static [u8]>,
            enable_hotkey: bool,
            on_signal: Box<dyn Fn(TraySignal) + Send + 'static>,
        ) -> Self {
            let last_notification_target: NotificationTargetSlot = Arc::new(Mutex::new(None));
            let target_thread = last_notification_target.clone();
            let (ready_tx, ready_rx) = mpsc::channel::<HWND>();
            let handle = thread::Builder::new()
                .name("hermes-win32-tray".to_string())
                .spawn(move || {
                    let class_name = encode_wide_nul("TinklightTrayClass");
                    let window_name = encode_wide_nul("Tinklight Tray");
                    let wc = WNDCLASSEXW {
                        cb_size: std::mem::size_of::<WNDCLASSEXW>() as u32,
                        style: 0,
                        lpfn_wnd_proc: Some(tray_wnd_proc),
                        cb_cls_extra: 0,
                        cb_wnd_extra: 0,
                        h_instance: 0,
                        h_icon: 0,
                        h_cursor: 0,
                        hbr_background: 0,
                        lpsz_menu_name: std::ptr::null(),
                        lpsz_class_name: class_name.as_ptr(),
                        h_icon_sm: 0,
                    };
                    // SAFETY: registers a thread-local message-only window class.
                    unsafe {
                        let _ = RegisterClassExW(&wc);
                    }
                    let state_ptr = Box::into_raw(Box::new(TrayThreadState {
                        main_hwnd,
                        last_notification_target: target_thread,
                        on_signal,
                    }));
                    ACTIVE_TRAY_STATE.with(|c| c.set(state_ptr));

                    // SAFETY: creates a message-only window (HWND_MESSAGE).
                    let tray_hwnd = unsafe {
                        CreateWindowExW(
                            0,
                            class_name.as_ptr(),
                            window_name.as_ptr(),
                            0,
                            0,
                            0,
                            0,
                            0,
                            HWND_MESSAGE,
                            0,
                            0,
                            std::ptr::null_mut(),
                        )
                    };
                    if tray_hwnd == 0 {
                        ACTIVE_TRAY_STATE.with(|c| c.set(std::ptr::null_mut()));
                        unsafe {
                            drop(Box::from_raw(state_ptr));
                        }
                        let _ = ready_tx.send(0);
                        return;
                    }
                    unsafe {
                        let _ = SetWindowLongPtrW(tray_hwnd, GWLP_USERDATA, state_ptr as isize);
                    }

                    let owned_icon = ico_bytes.map(|b| create_hicon(b, 16)).unwrap_or(0);
                    let h_icon = if owned_icon != 0 {
                        owned_icon
                    } else {
                        unsafe { LoadIconW(0, IDI_APPLICATION as *const u16) }
                    };

                    // SAFETY: NOTIFYICONDATAW is valid when zeroed with cb_size set.
                    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
                    nid.cb_size = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                    nid.h_wnd = tray_hwnd;
                    nid.u_id = TRAY_ICON_ID;
                    nid.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
                    nid.u_callback_message = WM_TRAY_CALLBACK;
                    nid.h_icon = h_icon;
                    copy_wide_trunc(&mut nid.sz_tip, "Tinklight");
                    unsafe {
                        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
                    }

                    if enable_hotkey {
                        unsafe {
                            let _ = RegisterHotKey(
                                tray_hwnd,
                                HOTKEY_ID,
                                MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
                                VK_H,
                            );
                        }
                    }

                    let _ = ready_tx.send(tray_hwnd);

                    let mut msg: MSG = unsafe { std::mem::zeroed() };
                    while unsafe { GetMessageW(&mut msg, 0, 0, 0) } > 0 {
                        unsafe {
                            let _ = TranslateMessage(&msg);
                            let _ = DispatchMessageW(&msg);
                        }
                    }

                    unsafe {
                        let _ = UnregisterHotKey(tray_hwnd, HOTKEY_ID);
                        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                        if owned_icon != 0 {
                            let _ = DestroyIcon(owned_icon);
                        }
                        ACTIVE_TRAY_STATE.with(|c| c.set(std::ptr::null_mut()));
                        drop(Box::from_raw(state_ptr));
                    }
                })
                .ok();

            let tray_hwnd = ready_rx.recv().unwrap_or(0);
            let balloon_icon = ico_bytes.map(|b| create_hicon(b, 48)).unwrap_or(0);
            Self {
                main_hwnd,
                tray_hwnd,
                balloon_icon,
                last_notification_target,
                thread: handle,
            }
        }

        pub fn set_attention_tip(
            &self,
            pending_approvals: usize,
            unread_count: usize,
            flash_window: bool,
        ) {
            if self.tray_hwnd != 0 {
                let tip = if pending_approvals > 0 {
                    format!("Tinklight — {pending_approvals} waiting")
                } else if unread_count > 0 {
                    format!("Tinklight — {unread_count} unread")
                } else {
                    "Tinklight".to_string()
                };
                // SAFETY: NOTIFYICONDATAW is valid when zeroed with cb_size set.
                let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
                nid.cb_size = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                nid.h_wnd = self.tray_hwnd;
                nid.u_id = TRAY_ICON_ID;
                nid.u_flags = NIF_TIP;
                copy_wide_trunc(&mut nid.sz_tip, &tip);
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
                }
            }
            if flash_window && self.main_hwnd != 0 && !is_window_foreground(self.main_hwnd) {
                #[repr(C)]
                struct FlashWInfo {
                    cb_size: u32,
                    hwnd: isize,
                    dw_flags: u32,
                    u_count: u32,
                    dw_timeout: u32,
                }
                #[link(name = "user32")]
                unsafe extern "system" {
                    fn FlashWindowEx(pfwi: *const FlashWInfo) -> i32;
                }
                const FLASHW_TRAY: u32 = 0x0000_0002;
                const FLASHW_TIMERNOFG: u32 = 0x0000_000C;
                let info = FlashWInfo {
                    cb_size: std::mem::size_of::<FlashWInfo>() as u32,
                    hwnd: self.main_hwnd,
                    dw_flags: FLASHW_TRAY | FLASHW_TIMERNOFG,
                    u_count: 3,
                    dw_timeout: 0,
                };
                // SAFETY: valid FlashWInfo pointer with initialized cb_size.
                unsafe {
                    let _ = FlashWindowEx(&info);
                }
            }
        }

        pub fn notify(&self, title: &str, body: &str) {
            self.notify_for_session(title, body, None, None);
        }

        pub fn notify_for_session(
            &self,
            title: &str,
            body: &str,
            profile: Option<&str>,
            session_id: Option<&str>,
        ) {
            if let Ok(mut slot) = self.last_notification_target.lock() {
                *slot = match (profile, session_id) {
                    (Some(p), Some(s)) if !s.trim().is_empty() => {
                        Some((p.to_string(), s.to_string()))
                    }
                    _ => None,
                };
            }
            if self.tray_hwnd == 0 {
                return;
            }
            // SAFETY: NOTIFYICONDATAW is valid when zeroed with cb_size set.
            let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
            nid.cb_size = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.h_wnd = self.tray_hwnd;
            nid.u_id = TRAY_ICON_ID;
            nid.u_flags = NIF_INFO;
            if self.balloon_icon != 0 {
                nid.dw_info_flags = NIIF_USER | NIIF_LARGE_ICON;
                nid.h_balloon_icon = self.balloon_icon;
            } else {
                nid.dw_info_flags = NIIF_INFO;
            }
            copy_wide_trunc(&mut nid.sz_info_title, title);
            copy_wide_trunc(&mut nid.sz_info, body);
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
            }
        }
    }

    impl Drop for Win32TrayHost {
        fn drop(&mut self) {
            if self.tray_hwnd != 0 {
                unsafe {
                    let _ = PostMessageW(self.tray_hwnd, WM_CLOSE, 0, 0);
                }
            }
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
            if self.balloon_icon != 0 {
                unsafe {
                    let _ = DestroyIcon(self.balloon_icon);
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::TraySignal;

    pub fn apply_window_icon_from_ico(_hwnd: isize, _ico_bytes: &[u8]) {}
    pub fn raise_window(_hwnd: isize) {}
    pub fn is_window_foreground(_hwnd: isize) -> bool {
        true
    }
    pub fn register_windows_app_identity(
        _aumid: &str,
        _display_name: &str,
        icon_png: Option<&[u8]>,
    ) {
        if let Some(png) = icon_png {
            let dir = crate::paths::desktop_state_dir();
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("app-icon.png"), png);
        }
    }

    pub struct Win32TrayHost;

    impl Win32TrayHost {
        pub fn start(
            _main_hwnd: isize,
            _ico_bytes: Option<&'static [u8]>,
            _enable_hotkey: bool,
            _on_signal: Box<dyn Fn(TraySignal) + Send + 'static>,
        ) -> Self {
            Self
        }

        pub fn set_attention_tip(
            &self,
            _pending_approvals: usize,
            _unread_count: usize,
            _flash_window: bool,
        ) {
        }

        pub fn notify(&self, title: &str, body: &str) {
            self.notify_for_session(title, body, None, None);
        }

        pub fn notify_for_session(
            &self,
            title: &str,
            body: &str,
            _profile: Option<&str>,
            _session_id: Option<&str>,
        ) {
            let title = title.to_string();
            let body = body.to_string();
            let icon_path = crate::paths::desktop_state_dir().join("app-icon.png");
            std::thread::spawn(move || {
                let mut cmd = std::process::Command::new("notify-send");
                cmd.arg("--app-name=Tinklight");
                if icon_path.is_file() {
                    cmd.arg(format!("--icon={}", icon_path.display()));
                }
                cmd.arg("--").arg(&title).arg(&body);
                match cmd.output() {
                    Ok(out) if out.status.success() => {}
                    Ok(out) => {
                        let stderr = String::from_utf8_lossy(&out.stderr);
                        let stderr = stderr.trim();
                        crate::files::log_line(
                            "WARN",
                            &format!(
                                "notify-send exited {} for '{title}': {stderr}",
                                out.status
                            ),
                        );
                    }
                    Err(e) => {
                        crate::files::log_line(
                            "WARN",
                            &format!("failed to run notify-send for '{title}': {e}"),
                        );
                    }
                }
            });
        }
    }
}

pub use imp::{
    Win32TrayHost, apply_window_icon_from_ico, is_window_foreground, raise_window,
    register_windows_app_identity,
};

/// Enable or disable launching Tinklight at OS login.
pub fn set_launch_at_login(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let mut cmd = std::process::Command::new("reg");
        cmd.creation_flags(CREATE_NO_WINDOW);
        if enabled {
            let val = format!("\"{}\"", exe.display());
            cmd.args(["add", RUN_KEY, "/v", "Tinklight", "/t", "REG_SZ", "/d", &val, "/f"]);
        } else {
            cmd.args(["delete", RUN_KEY, "/v", "Tinklight", "/f"]);
        }
        let out = cmd.output().map_err(|e| format!("reg failed: {e}"))?;
        if !out.status.success() && enabled {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if stderr.is_empty() {
                format!("reg exited {}", out.status)
            } else {
                stderr
            });
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let home = dirs::home_dir().ok_or_else(|| "Could not locate home directory".to_string())?;
        let dir = home.join(".config").join("autostart");
        let desktop_file = dir.join("tinklight.desktop");
        if enabled {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let content = format!(
                "[Desktop Entry]\nType=Application\nName=Tinklight\nExec=\"{}\"\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
                exe.display()
            );
            std::fs::write(&desktop_file, content).map_err(|e| e.to_string())?;
        } else if desktop_file.exists() {
            let _ = std::fs::remove_file(&desktop_file);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_ico() -> Vec<u8> {
        let mut buf = Vec::new();
        // ICONDIR header: reserved=0, type=1 (icon), count=2
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(&2u16.to_le_bytes());
        // Entry 0: 16x16 at offset 38 (6 + 32), len 4
        buf.extend_from_slice(&[16, 16, 0, 0]);
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(&32u16.to_le_bytes());
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&38u32.to_le_bytes());
        // Entry 1: 32x32 at offset 42, len 4
        buf.extend_from_slice(&[32, 32, 0, 0]);
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(&32u16.to_le_bytes());
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&42u32.to_le_bytes());
        // Payloads
        buf.extend_from_slice(&[0x16, 0x16, 0x16, 0x16]);
        buf.extend_from_slice(&[0x32, 0x32, 0x32, 0x32]);
        buf
    }

    #[test]
    fn pick_ico_entry_selects_closest_size() {
        let ico = synthetic_ico();
        assert_eq!(pick_ico_entry(&ico, 16), Some(&[0x16u8; 4][..]));
        assert_eq!(pick_ico_entry(&ico, 32), Some(&[0x32u8; 4][..]));
        assert_eq!(pick_ico_entry(&ico, 48), Some(&[0x32u8; 4][..]));
    }

    #[test]
    fn pick_ico_entry_rejects_invalid_or_truncated() {
        assert_eq!(pick_ico_entry(&[], 16), None);
        assert_eq!(pick_ico_entry(&[0, 0, 2, 0, 1, 0], 16), None); // cursor type=2
        let mut bad = synthetic_ico();
        bad.truncate(44);
        // Entry 1 truncated (42..46), entry 0 still valid (38..42)
        assert_eq!(pick_ico_entry(&bad, 32), Some(&[0x16u8; 4][..]));
    }

    #[test]
    fn app_user_model_reg_subkey_formats_expected_path() {
        assert_eq!(
            app_user_model_reg_subkey("Tinklight.Desktop"),
            r"Software\Classes\AppUserModelId\Tinklight.Desktop"
        );
    }
}
