use serde_json::{Value, json};
use url::Url;

pub const PREVIEW_READ_MAX_CHARS: usize = 24_000;
const PREVIEW_ACT_JS: &str = include_str!("preview_act.js");

/// Strict URL allowlist for embedded guest preview WebView2 (GHSA-9f4c-93c8-jc8g).
/// Allows `http:`, `https:`, `about:blank`, and `data:text/html`; blocks `file:`, `javascript:`, `cmd:`, etc.
pub fn is_allowed_preview_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "about:blank" {
        return true;
    }
    if trimmed.to_ascii_lowercase().starts_with("data:text/html") {
        return true;
    }
    let Ok(parsed) = Url::parse(trimmed) else {
        return false;
    };
    matches!(parsed.scheme(), "http" | "https")
}

/// Normalize an `http:` or `https:` URL to its ASCII origin (`https://example.com` or `http://127.0.0.1:5173`).
/// Returns `None` for non-HTTP(S) schemes, invalid URLs, or opaque origins.
pub fn preview_page_origin(raw: &str) -> Option<String> {
    let parsed = Url::parse(raw.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let origin = parsed.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

#[cfg(windows)]
fn strip_url_fragment(raw: &str) -> &str {
    raw.split('#').next().unwrap_or(raw)
}

/// JavaScript snippet that extracts the active preview page's URL, title, and visible text.
pub fn build_preview_read_script() -> &'static str {
    "({ url: String(location.href || ''), title: String(document.title || ''), text: String((document.body && document.body.innerText) || '') })"
}

/// Build the self-contained JavaScript call for `preview.act` (`drive_preview` / `annotate_preview`).
pub fn build_preview_act_script(action_params: &Value) -> Result<String, String> {
    let arg = serde_json::to_string(action_params)
        .map_err(|e| format!("Failed serializing preview action: {e}"))?;
    Ok(format!("({PREVIEW_ACT_JS})({arg})"))
}

/// Parse the JSON result string passed back by WebView2's `ExecuteScript` callback
/// (handles both direct JSON objects and double-encoded JSON strings).
pub fn parse_webview_eval_json(raw: &str) -> Value {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::String(inner)) => serde_json::from_str::<Value>(&inner).unwrap_or(Value::String(inner)),
        Ok(v) => v,
        Err(_) => json!({ "success": false, "error": format!("Invalid script reply: {raw}") }),
    }
}

/// Parse the JSON result string from a vault `ExecuteScript` callback in a single pass.
/// Preserves JS strings verbatim (no double-decoding) and never echoes raw output on error.
#[allow(clippy::result_unit_err)]
pub fn parse_webview_vault_eval_json(raw: &str) -> Result<Value, ()> {
    serde_json::from_str::<Value>(raw).map_err(|_| ())
}

/// Slice a raw preview read payload (`{ url, title, text }`) into the gateway `preview.read` window shape.
pub fn slice_preview_read_result(raw: Value, start: Option<usize>, count: Option<usize>) -> Value {
    let url = raw
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let title = raw
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let text = raw
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let chars: Vec<char> = text.chars().collect();
    let total = chars.len();
    let from = start.unwrap_or(0).min(total);
    let want = count
        .unwrap_or(PREVIEW_READ_MAX_CHARS)
        .clamp(1, PREVIEW_READ_MAX_CHARS);
    let to = from.saturating_add(want).min(total);
    let slice: String = chars[from..to].iter().collect();
    json!({
        "kind": "url",
        "url": url,
        "title": title,
        "start": from,
        "end": to,
        "total_chars": total,
        "text": slice,
    })
}

/// Convert logical client coordinates to physical pixel sizes using Win32 DPI.
pub fn scale_logical_rect_to_physical(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    dpi: u32,
) -> (i32, i32, i32, i32) {
    let scale = (dpi.max(96) as f64) / 96.0;
    (
        (x * scale).round() as i32,
        (y * scale).round() as i32,
        (width.max(10.0) * scale).round() as i32,
        (height.max(10.0) * scale).round() as i32,
    )
}

#[cfg(windows)]
#[allow(clippy::upper_case_acronyms)]
mod win32_host {
    use std::sync::Once;

    use crate::credentials::encode_wide_nul;

    type HWND = isize;
    type HINSTANCE = isize;
    type HICON = isize;
    type HCURSOR = isize;
    type HBRUSH = isize;
    type HMENU = isize;
    type WPARAM = usize;
    type LPARAM = isize;
    type LRESULT = isize;
    type WNDPROC = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

    const CS_HREDRAW: u32 = 0x0002;
    const CS_VREDRAW: u32 = 0x0001;
    const WS_POPUP: u32 = 0x8000_0000;
    const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
    const WS_CLIPCHILDREN: u32 = 0x0200_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;

    const HWND_TOP: HWND = 0;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_NOOWNERZORDER: u32 = 0x0200;

    const SW_HIDE: i32 = 0;
    const SW_SHOWNOACTIVATE: i32 = 4;

    #[repr(C)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct WNDCLASSEXW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: Option<WNDPROC>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: HINSTANCE,
        h_icon: HICON,
        h_cursor: HCURSOR,
        hbr_background: HBRUSH,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: HICON,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: HWND,
            menu: HMENU,
            instance: HINSTANCE,
            param: *mut core::ffi::c_void,
        ) -> HWND;
        fn DestroyWindow(hwnd: HWND) -> i32;
        fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
        fn ClientToScreen(hwnd: HWND, point: *mut POINT) -> i32;
        fn GetDpiForWindow(hwnd: HWND) -> u32;
        fn SetWindowPos(
            hwnd: HWND,
            insert_after: HWND,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn ShowWindow(hwnd: HWND, cmd_show: i32) -> i32;
        fn IsIconic(hwnd: HWND) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    }

    const HOST_CLASS_NAME: &str = "TinklightWebViewHost";
    static REGISTER_CLASS: Once = Once::new();

    fn ensure_class_registered(hinstance: HINSTANCE) {
        REGISTER_CLASS.call_once(|| {
            let class_w = encode_wide_nul(HOST_CLASS_NAME);
            let wc = WNDCLASSEXW {
                cb_size: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfn_wnd_proc: Some(DefWindowProcW),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: hinstance,
                h_icon: 0,
                h_cursor: 0,
                hbr_background: 0,
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: class_w.as_ptr(),
                h_icon_sm: 0,
            };
            // SAFETY: wc is valid for the duration of RegisterClassExW.
            unsafe {
                let _ = RegisterClassExW(&wc);
            }
        });
    }

    pub fn client_logical_to_screen_physical(
        owner_hwnd: isize,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) -> (i32, i32, i32, i32) {
        // SAFETY: owner_hwnd is a live Win32 window handle; GetDpiForWindow/ClientToScreen validate it.
        let dpi = unsafe { GetDpiForWindow(owner_hwnd) };
        let (px_x, px_y, pw, ph) = super::scale_logical_rect_to_physical(x, y, width, height, dpi);
        let mut pt = POINT { x: px_x, y: px_y };
        unsafe {
            let _ = ClientToScreen(owner_hwnd, &mut pt);
        }
        (pt.x, pt.y, pw, ph)
    }

    pub fn create_owned_popup(
        owner_hwnd: isize,
        sx: i32,
        sy: i32,
        pw: i32,
        ph: i32,
    ) -> Result<isize, String> {
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
        ensure_class_registered(hinstance);
        let class_w = encode_wide_nul(HOST_CLASS_NAME);
        // SAFETY: Creates a borderless owned WS_POPUP window above owner_hwnd's DirectComposition surface
        // without creating a taskbar entry (WS_EX_TOOLWINDOW) or stealing focus.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class_w.as_ptr(),
                std::ptr::null(),
                WS_POPUP | WS_CLIPSIBLINGS | WS_CLIPCHILDREN | WS_VISIBLE,
                sx,
                sy,
                pw,
                ph,
                owner_hwnd,
                0,
                hinstance,
                std::ptr::null_mut(),
            )
        };
        if hwnd == 0 {
            return Err("Failed creating WebView2 host popup window".to_string());
        }
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_TOP,
                sx,
                sy,
                pw,
                ph,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
        Ok(hwnd)
    }

    pub fn position_popup(host_hwnd: isize, sx: i32, sy: i32, pw: i32, ph: i32) {
        if host_hwnd == 0 {
            return;
        }
        unsafe {
            let _ = SetWindowPos(
                host_hwnd,
                HWND_TOP,
                sx,
                sy,
                pw,
                ph,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
    }

    pub fn set_popup_visible(owner_hwnd: isize, host_hwnd: isize, visible: bool) -> bool {
        if host_hwnd == 0 {
            return false;
        }
        let iconic = owner_hwnd != 0 && unsafe { IsIconic(owner_hwnd) != 0 };
        let effective = visible && !iconic;
        unsafe {
            let _ = ShowWindow(
                host_hwnd,
                if effective {
                    SW_SHOWNOACTIVATE
                } else {
                    SW_HIDE
                },
            );
            if effective {
                let _ = SetWindowPos(
                    host_hwnd,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
        }
        effective
    }

    pub fn destroy_popup(host_hwnd: isize) {
        if host_hwnd != 0 {
            unsafe {
                let _ = DestroyWindow(host_hwnd);
            }
        }
    }
}

#[cfg(windows)]
struct RawHwnd(std::num::NonZeroIsize);

#[cfg(windows)]
impl raw_window_handle::HasWindowHandle for RawHwnd {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let handle = raw_window_handle::Win32WindowHandle::new(self.0);
        // SAFETY: The caller guarantees `hwnd` is a valid live Win32 window handle for the duration
        // of child WebView2 creation.
        Ok(unsafe {
            raw_window_handle::WindowHandle::borrow_raw(raw_window_handle::RawWindowHandle::Win32(
                handle,
            ))
        })
    }
}

#[cfg(windows)]
static NEXT_WEBVIEW_INSTANCE_ID: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

#[cfg(windows)]
pub struct EmbeddedWebView {
    webview: Option<wry::WebView>,
    owner_hwnd: isize,
    host_hwnd: isize,
    instance_id: u64,
    doc_generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
    doc_ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(windows)]
impl Drop for EmbeddedWebView {
    fn drop(&mut self) {
        // Drop WebView2 COM objects first while the host HWND is still alive.
        self.webview.take();
        win32_host::destroy_popup(self.host_hwnd);
        self.host_hwnd = 0;
    }
}

#[cfg(windows)]
impl EmbeddedWebView {
    pub fn create_child_hwnd(
        owner_hwnd: isize,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        initial_url: Option<&str>,
    ) -> Result<Self, String> {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        use std::sync::{Arc, Mutex};
        use wry::Rect;
        use wry::dpi::{LogicalPosition, LogicalSize};

        if owner_hwnd == 0 {
            return Err("Invalid parent window handle".to_string());
        }

        let w = width.max(10.0);
        let h = height.max(10.0);
        let (sx, sy, pw, ph) =
            win32_host::client_logical_to_screen_physical(owner_hwnd, x, y, w, h);
        // Host WebView2 inside an owned borderless WS_POPUP window so it sits above GPUI's
        // topmost=true DirectComposition swapchain (WS_CHILD windows are occluded by it).
        let host_hwnd = win32_host::create_owned_popup(owner_hwnd, sx, sy, pw, ph)?;
        let Some(host_nz) = std::num::NonZeroIsize::new(host_hwnd) else {
            win32_host::destroy_popup(host_hwnd);
            return Err("Invalid WebView2 host window handle".to_string());
        };

        let instance_id = NEXT_WEBVIEW_INSTANCE_ID.fetch_add(1, Ordering::Relaxed);
        let doc_generation = Arc::new(AtomicU64::new(1));
        let doc_ready = Arc::new(AtomicBool::new(true));
        let last_nav_base_url = Arc::new(Mutex::new(
            initial_url
                .map(|u| strip_url_fragment(u).to_string())
                .unwrap_or_default(),
        ));

        let nav_gen = Arc::clone(&doc_generation);
        let nav_base = Arc::clone(&last_nav_base_url);
        let load_gen = Arc::clone(&doc_generation);
        let load_ready = Arc::clone(&doc_ready);
        let load_base = Arc::clone(&last_nav_base_url);

        let mut builder = wry::WebViewBuilder::new()
            .with_autoplay(true)
            // Deny ALL guest-initiated popups / new windows (GHSA-9f4c-93c8-jc8g).
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_navigation_handler(move |url| {
                let allowed = is_allowed_preview_url(&url);
                if allowed {
                    let base = strip_url_fragment(&url);
                    let mut guard = nav_base.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.as_str() != base {
                        guard.clear();
                        guard.push_str(base);
                        nav_gen.fetch_add(1, Ordering::AcqRel);
                    }
                }
                allowed
            })
            .with_on_page_load_handler(move |event, url| {
                let base = strip_url_fragment(&url);
                let mut guard = load_base.lock().unwrap_or_else(|e| e.into_inner());
                guard.clear();
                guard.push_str(base);
                drop(guard);
                load_gen.fetch_add(1, Ordering::AcqRel);
                match event {
                    wry::PageLoadEvent::Started => {
                        load_ready.store(false, Ordering::Release);
                    }
                    wry::PageLoadEvent::Finished => {
                        load_ready.store(true, Ordering::Release);
                    }
                }
            })
            .with_bounds(Rect {
                position: LogicalPosition::new(0.0, 0.0).into(),
                size: LogicalSize::new(w, h).into(),
            });

        if let Some(url) = initial_url
            && is_allowed_preview_url(url)
            && !url.trim().is_empty()
        {
            builder = builder.with_url(url);
        } else {
            builder = builder.with_html(DEFAULT_ARTIFACT_HTML);
        }

        match builder.build_as_child(&RawHwnd(host_nz)) {
            Ok(webview) => Ok(Self {
                webview: Some(webview),
                owner_hwnd,
                host_hwnd,
                instance_id,
                doc_generation,
                doc_ready,
            }),
            Err(e) => {
                win32_host::destroy_popup(host_hwnd);
                Err(format!("WebView2 init failed: {e}"))
            }
        }
    }

    pub fn create_child<W: raw_window_handle::HasWindowHandle>(
        window: &W,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        initial_url: Option<&str>,
    ) -> Result<Self, String> {
        let handle = window
            .window_handle()
            .map_err(|e| format!("Failed reading parent window handle: {e}"))?;
        let owner_hwnd = match handle.as_raw() {
            raw_window_handle::RawWindowHandle::Win32(h) => h.hwnd.get(),
            _ => return Err("Expected Win32 parent window handle".to_string()),
        };
        Self::create_child_hwnd(owner_hwnd, x, y, width, height, initial_url)
    }

    pub fn set_bounds(&self, x: f64, y: f64, width: f64, height: f64) {
        use wry::Rect;
        use wry::dpi::{LogicalPosition, LogicalSize};
        let w = width.max(10.0);
        let h = height.max(10.0);
        let (sx, sy, pw, ph) =
            win32_host::client_logical_to_screen_physical(self.owner_hwnd, x, y, w, h);
        win32_host::position_popup(self.host_hwnd, sx, sy, pw, ph);
        if let Some(wv) = &self.webview {
            let _ = wv.set_bounds(Rect {
                position: LogicalPosition::new(0.0, 0.0).into(),
                size: LogicalSize::new(w, h).into(),
            });
        }
    }

    pub fn set_visible(&self, visible: bool) {
        let effective = win32_host::set_popup_visible(self.owner_hwnd, self.host_hwnd, visible);
        if let Some(wv) = &self.webview {
            let _ = wv.set_visible(effective);
        }
    }

    pub fn url(&self) -> Option<String> {
        self.webview.as_ref().and_then(|wv| wv.url().ok())
    }

    pub fn load_url(&self, url: &str) -> Result<(), String> {
        use std::sync::atomic::Ordering;
        if !is_allowed_preview_url(url) {
            return Err(format!("Blocked URL scheme in preview: {url}"));
        }
        let Some(wv) = &self.webview else {
            return Err("WebView2 is closed".to_string());
        };
        let res = wv.load_url(url).map_err(|e| e.to_string());
        if res.is_ok() {
            self.doc_generation.fetch_add(1, Ordering::AcqRel);
            self.doc_ready.store(false, Ordering::Release);
        }
        res
    }

    pub fn load_html(&self, html: &str) -> Result<(), String> {
        use std::sync::atomic::Ordering;
        let Some(wv) = &self.webview else {
            return Err("WebView2 is closed".to_string());
        };
        let res = wv.load_html(html).map_err(|e| e.to_string());
        if res.is_ok() {
            self.doc_generation.fetch_add(1, Ordering::AcqRel);
            self.doc_ready.store(false, Ordering::Release);
        }
        res
    }

    pub fn reload(&self) {
        use std::sync::atomic::Ordering;
        if let Some(wv) = &self.webview {
            self.doc_generation.fetch_add(1, Ordering::AcqRel);
            self.doc_ready.store(false, Ordering::Release);
            let _ = wv.reload();
        }
    }

    pub fn go_back(&self) {
        use std::sync::atomic::Ordering;
        if let Some(wv) = &self.webview {
            self.doc_generation.fetch_add(1, Ordering::AcqRel);
            let _ = wv.evaluate_script("window.history.back()");
        }
    }

    pub fn go_forward(&self) {
        use std::sync::atomic::Ordering;
        if let Some(wv) = &self.webview {
            self.doc_generation.fetch_add(1, Ordering::AcqRel);
            let _ = wv.evaluate_script("window.history.forward()");
        }
    }

    /// Returns `(instance_id, doc_generation, doc_ready)` for document-pinned vault bindings.
    pub fn document_token(&self) -> (u64, u64, bool) {
        use std::sync::atomic::Ordering;
        (
            self.instance_id,
            self.doc_generation.load(Ordering::Acquire),
            self.doc_ready.load(Ordering::Acquire),
        )
    }

    /// Returns `(instance_id, doc_generation_arc, doc_ready_arc)` for async callback re-checks.
    pub fn document_handles(
        &self,
    ) -> (
        u64,
        std::sync::Arc<std::sync::atomic::AtomicU64>,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) {
        (
            self.instance_id,
            std::sync::Arc::clone(&self.doc_generation),
            std::sync::Arc::clone(&self.doc_ready),
        )
    }

    pub fn evaluate_script_with_callback(
        &self,
        js: &str,
        cb: impl Fn(String) + Send + 'static,
    ) -> Result<(), String> {
        let Some(wv) = &self.webview else {
            return Err("WebView2 is closed".to_string());
        };
        wv.evaluate_script_with_callback(js, cb)
            .map_err(|e| e.to_string())
    }
}

#[cfg(not(windows))]
pub struct EmbeddedWebView;

#[cfg(not(windows))]
impl EmbeddedWebView {
    pub fn create_child_hwnd(
        _hwnd: isize,
        _x: f64,
        _y: f64,
        _width: f64,
        _height: f64,
        _initial_url: Option<&str>,
    ) -> Result<Self, String> {
        Err("Embedded WebView2 is Windows-only".to_string())
    }
    pub fn create_child<W: raw_window_handle::HasWindowHandle>(
        _window: &W,
        _x: f64,
        _y: f64,
        _width: f64,
        _height: f64,
        _initial_url: Option<&str>,
    ) -> Result<Self, String> {
        Err("Embedded WebView2 is Windows-only".to_string())
    }
    pub fn set_bounds(&self, _x: f64, _y: f64, _w: f64, _h: f64) {}
    pub fn set_visible(&self, _v: bool) {}
    pub fn url(&self) -> Option<String> {
        None
    }
    pub fn load_url(&self, _url: &str) -> Result<(), String> {
        Ok(())
    }
    pub fn load_html(&self, _html: &str) -> Result<(), String> {
        Ok(())
    }
    pub fn reload(&self) {}
    pub fn go_back(&self) {}
    pub fn go_forward(&self) {}
    pub fn document_token(&self) -> (u64, u64, bool) {
        (0, 0, false)
    }
    pub fn document_handles(
        &self,
    ) -> (
        u64,
        std::sync::Arc<std::sync::atomic::AtomicU64>,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) {
        (
            0,
            std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        )
    }
    pub fn evaluate_script_with_callback(
        &self,
        _js: &str,
        _cb: impl Fn(String) + Send + 'static,
    ) -> Result<(), String> {
        Err("Embedded WebView2 is Windows-only".to_string())
    }
}

pub const DEFAULT_ARTIFACT_HTML: &str = r#"<!doctype html>
<html>
<head>
<meta charset="utf-8" />
<style>
  body { margin: 0; font-family: system-ui, sans-serif; background: #0d0d1c; color: #f2f2f2;
         display: flex; align-items: center; justify-content: center; height: 100vh; }
  .card { max-width: 360px; padding: 24px; border: 1px solid rgba(242,242,242,.12); border-radius: 10px;
          background: rgba(255,255,255,.04); }
  h2 { margin: 0 0 8px; font-size: 16px; color: #8585ff; }
  p { margin: 0; font-size: 13px; line-height: 1.5; color: rgba(242,242,242,.74); }
</style>
</head>
<body>
  <div class="card">
    <h2>Sandboxed Preview (WebView2)</h2>
    <p>Enter an <code>http://</code> or <code>https://</code> URL above, or click <b>Artifact Demo</b>. Guest popups are blocked by policy (GHSA-9f4c-93c8-jc8g).</p>
  </div>
</body>
</html>"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_webview_eval_json_handles_direct_and_double_encoded() {
        let direct = parse_webview_eval_json(r#"{"success":true,"acted":"clicked"}"#);
        assert_eq!(direct["success"], true);
        let double = parse_webview_eval_json(r#""{\"success\":true,\"count\":2}""#);
        assert_eq!(double["count"], 2);
    }

    #[test]
    fn slice_preview_read_result_windows_and_caps() {
        let raw = json!({
            "url": "https://example.com",
            "title": "Demo",
            "text": "abcdefghij"
        });
        let win = slice_preview_read_result(raw, Some(2), Some(4));
        assert_eq!(win["start"], 2);
        assert_eq!(win["end"], 6);
        assert_eq!(win["total_chars"], 10);
        assert_eq!(win["text"], "cdef");

        let huge = json!({
            "url": "https://example.com",
            "title": "Huge",
            "text": "x".repeat(PREVIEW_READ_MAX_CHARS + 500)
        });
        let capped = slice_preview_read_result(huge, None, Some(PREVIEW_READ_MAX_CHARS + 100));
        assert_eq!(capped["end"], PREVIEW_READ_MAX_CHARS);
        assert_eq!(capped["text"].as_str().unwrap().len(), PREVIEW_READ_MAX_CHARS);
    }

    #[test]
    fn build_preview_act_script_embeds_action_arg() {
        let script = build_preview_act_script(&json!({ "action": "elements", "max": 10 })).unwrap();
        assert!(script.contains("__hermesPreviewHolder"));
        assert!(script.ends_with(r#"({"action":"elements","max":10})"#));
    }

    #[test]
    fn scale_logical_rect_to_physical_respects_dpi() {
        assert_eq!(scale_logical_rect_to_physical(100.0, 50.0, 400.0, 300.0, 96), (100, 50, 400, 300));
        assert_eq!(scale_logical_rect_to_physical(100.0, 50.0, 400.0, 300.0, 144), (150, 75, 600, 450));
        assert_eq!(scale_logical_rect_to_physical(10.0, 20.0, 2.0, 3.0, 192), (20, 40, 20, 20));
    }

    #[test]
    fn preview_page_origin_normalizes_http_and_rejects_others() {
        assert_eq!(
            preview_page_origin("https://Example.com:443/login?next=/home"),
            Some("https://example.com".to_string())
        );
        assert_eq!(
            preview_page_origin("http://127.0.0.1:5173/app#tab"),
            Some("http://127.0.0.1:5173".to_string())
        );
        assert_eq!(preview_page_origin("about:blank"), None);
        assert_eq!(preview_page_origin("data:text/html,<h1>hi</h1>"), None);
        assert_eq!(preview_page_origin("file:///C:/secret.txt"), None);
        assert_eq!(preview_page_origin("javascript:alert(1)"), None);
        assert_eq!(preview_page_origin("not a url"), None);
    }

    #[test]
    fn parse_webview_vault_eval_json_preserves_strings_and_null_without_double_decode() {
        assert_eq!(
            parse_webview_vault_eval_json(r#""123""#),
            Ok(Value::String("123".to_string()))
        );
        assert_eq!(parse_webview_vault_eval_json("null"), Ok(Value::Null));
        assert_eq!(
            parse_webview_vault_eval_json(r#"{"ok":true,"n":2}"#),
            Ok(json!({ "ok": true, "n": 2 }))
        );
        assert_eq!(parse_webview_vault_eval_json("not-json-secret"), Err(()));
    }
}
