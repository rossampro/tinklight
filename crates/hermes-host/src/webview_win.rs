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
pub struct EmbeddedWebView {
    webview: wry::WebView,
}

#[cfg(windows)]
impl EmbeddedWebView {
    pub fn create_child_hwnd(
        hwnd: isize,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        initial_url: Option<&str>,
    ) -> Result<Self, String> {
        let nz = std::num::NonZeroIsize::new(hwnd)
            .ok_or_else(|| "Invalid parent window handle".to_string())?;
        Self::create_child(&RawHwnd(nz), x, y, width, height, initial_url)
    }

    pub fn create_child<W: raw_window_handle::HasWindowHandle>(
        window: &W,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        initial_url: Option<&str>,
    ) -> Result<Self, String> {
        use wry::Rect;
        use wry::dpi::{LogicalPosition, LogicalSize};

        let mut builder = wry::WebViewBuilder::new()
            // Deny ALL guest-initiated popups / new windows (GHSA-9f4c-93c8-jc8g).
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_navigation_handler(|url| is_allowed_preview_url(&url))
            .with_bounds(Rect {
                position: LogicalPosition::new(x, y).into(),
                size: LogicalSize::new(width.max(10.0), height.max(10.0)).into(),
            });

        if let Some(url) = initial_url
            && is_allowed_preview_url(url)
            && !url.trim().is_empty()
        {
            builder = builder.with_url(url);
        } else {
            builder = builder.with_html(DEFAULT_ARTIFACT_HTML);
        }

        let webview = builder
            .build_as_child(window)
            .map_err(|e| format!("WebView2 init failed: {e}"))?;
        Ok(Self { webview })
    }

    pub fn set_bounds(&self, x: f64, y: f64, width: f64, height: f64) {
        use wry::Rect;
        use wry::dpi::{LogicalPosition, LogicalSize};
        let _ = self.webview.set_bounds(Rect {
            position: LogicalPosition::new(x, y).into(),
            size: LogicalSize::new(width.max(10.0), height.max(10.0)).into(),
        });
    }

    pub fn set_visible(&self, visible: bool) {
        let _ = self.webview.set_visible(visible);
    }

    pub fn url(&self) -> Option<String> {
        self.webview.url().ok()
    }

    pub fn load_url(&self, url: &str) -> Result<(), String> {
        if !is_allowed_preview_url(url) {
            return Err(format!("Blocked URL scheme in preview: {url}"));
        }
        self.webview.load_url(url).map_err(|e| e.to_string())
    }

    pub fn load_html(&self, html: &str) -> Result<(), String> {
        self.webview.load_html(html).map_err(|e| e.to_string())
    }

    pub fn reload(&self) {
        let _ = self.webview.reload();
    }

    pub fn evaluate_script_with_callback(
        &self,
        js: &str,
        cb: impl Fn(String) + Send + 'static,
    ) -> Result<(), String> {
        self.webview
            .evaluate_script_with_callback(js, cb)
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
}
