use url::Url;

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

#[cfg(windows)]
pub struct EmbeddedWebView {
    webview: wry::WebView,
}

#[cfg(windows)]
impl EmbeddedWebView {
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
}

#[cfg(not(windows))]
pub struct EmbeddedWebView;

#[cfg(not(windows))]
impl EmbeddedWebView {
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
    pub fn load_url(&self, _url: &str) -> Result<(), String> {
        Ok(())
    }
    pub fn load_html(&self, _html: &str) -> Result<(), String> {
        Ok(())
    }
    pub fn reload(&self) {}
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
