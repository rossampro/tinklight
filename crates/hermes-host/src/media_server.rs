use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use crate::external::validate_external_url;

const VIDEO_EXTS: &[&str] = &["mp4", "webm", "mov", "m4v", "ogv", "mkv"];
const AUDIO_EXTS: &[&str] = &["mp3", "wav", "ogg", "m4a", "flac", "aac", "opus"];
const CHUNK_BYTES: usize = 64 * 1024;

/// Returns true if the given path or URL points to a common audio extension.
pub fn is_audio_ext(path_or_url: &str) -> bool {
    let stripped = path_or_url
        .split(['?', '#'])
        .next()
        .unwrap_or(path_or_url)
        .trim();
    Path::new(stripped)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| AUDIO_EXTS.iter().any(|v| v.eq_ignore_ascii_case(ext)))
}

/// Returns true if the given path or URL points to a `.pdf` file.
pub fn is_pdf_ext(path_or_url: &str) -> bool {
    let stripped = path_or_url
        .split(['?', '#'])
        .next()
        .unwrap_or(path_or_url)
        .trim();
    Path::new(stripped)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

/// Map an audio file path extension to a MIME type for HTTP streaming.
pub fn audio_mime_for_ext(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "m4a" | "aac" => "audio/mp4",
        "flac" => "audio/flac",
        _ => "application/octet-stream",
    }
}

/// Returns true if the given path or URL points to a common video extension.
pub fn is_video_ext(path_or_url: &str) -> bool {
    let stripped = path_or_url
        .split(['?', '#'])
        .next()
        .unwrap_or(path_or_url)
        .trim();
    Path::new(stripped)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| VIDEO_EXTS.iter().any(|v| v.eq_ignore_ascii_case(ext)))
}

/// Map a video file path extension to a MIME type for HTTP streaming.
pub fn video_mime_for_ext(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "ogv" => "video/ogg",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "m4a" | "aac" => "audio/mp4",
        "flac" => "audio/flac",
        _ => "application/octet-stream",
    }
}

/// Parse an HTTP `Range: bytes=...` header into an inclusive `(start, end)` byte offset pair.
pub fn parse_byte_range(header: &str, total: u64) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    let spec = header.trim().strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (start_s, end_s) = first.split_once('-')?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();

    if start_s.is_empty() {
        // Suffix range: bytes=-N
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        return Some((start, total - 1));
    }

    let start: u64 = start_s.parse().ok()?;
    if start >= total {
        return None;
    }
    let end = if end_s.is_empty() {
        total - 1
    } else {
        end_s.parse::<u64>().ok()?.min(total - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

/// Map a preview asset path extension to a MIME type for loopback HTTP serving.
pub fn preview_mime_for_ext(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "pdf" => "application/pdf",
        "md" | "txt" | "csv" | "xml" => "text/plain; charset=utf-8",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "ogv" => "video/ogg",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "m4a" | "aac" => "audio/mp4",
        "flac" => "audio/flac",
        _ => "application/octet-stream",
    }
}

/// Normalized target accepted by the embedded preview pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedPreviewTarget {
    Url(String),
    LocalFile(PathBuf),
}

fn percent_decode_path(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn percent_encode_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push_str(&format!("{b:02X}"));
        }
    }
    out
}

fn is_dangerous_scheme(lower: &str) -> bool {
    [
        "javascript:",
        "vbscript:",
        "cmd:",
        "ms-msdt:",
        "data:",
    ]
    .iter()
    .any(|p| lower.starts_with(p))
}

fn is_windows_drive_path(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/')
}

fn is_local_preview_extension(s: &str) -> bool {
    let stripped = s.split(['?', '#']).next().unwrap_or(s);
    Path::new(stripped)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "html" | "htm" | "svg" | "md" | "txt" | "json" | "csv" | "pdf"
            )
        })
}

/// Resolve a user- or agent-supplied preview target into either a safe URL or a verified local file.
/// Allows `http:`, `https:`, `about:blank`, `data:text/html`, `file://`, bare `localhost`, bare domains,
/// absolute paths, `~/` paths, and relative paths checked against `base_dirs`.
pub fn resolve_preview_target(raw: &str, base_dirs: &[&Path]) -> Result<ResolvedPreviewTarget, String> {
    let v = raw.trim().trim_matches('`').trim_matches('"').trim();
    if v.is_empty() {
        return Err("Preview target is empty.".to_string());
    }
    let lower = v.to_ascii_lowercase();
    if v == "about:blank" || lower.starts_with("data:text/html") {
        return Ok(ResolvedPreviewTarget::Url(v.to_string()));
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Ok(ResolvedPreviewTarget::Url(v.to_string()));
    }
    if is_dangerous_scheme(&lower) {
        return Err(format!("Blocked URL scheme in preview: {v}"));
    }
    if lower.starts_with("file://") {
        let parsed = url::Url::parse(v).map_err(|e| format!("Invalid file URL: {e}"))?;
        let mut path_str = percent_decode_path(parsed.path())
            .ok_or_else(|| format!("Invalid percent-encoding in file URL: {v}"))?;
        if cfg!(windows) {
            let bytes = path_str.as_bytes();
            if bytes.len() >= 3
                && bytes[0] == b'/'
                && bytes[1].is_ascii_alphabetic()
                && bytes[2] == b':'
            {
                path_str.remove(0);
            }
            path_str = path_str.replace('/', "\\");
        }
        let path = PathBuf::from(&path_str);
        if path.is_dir() {
            return Err(format!("Directories are not previewable: {}", path.display()));
        }
        if !path.is_file() {
            return Err(format!("Preview file not found: {}", path.display()));
        }
        return Ok(ResolvedPreviewTarget::LocalFile(path));
    }

    // Bare localhost / loopback host with optional port and path.
    let is_loopback = ["localhost", "127.0.0.1", "0.0.0.0", "[::1]"]
        .iter()
        .any(|host| {
            lower
                .strip_prefix(host)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
        });
    if is_loopback {
        return Ok(ResolvedPreviewTarget::Url(format!("http://{v}")));
    }

    // Home-relative path (~/... or ~\...)
    if let Some(rest) = v.strip_prefix("~/").or_else(|| v.strip_prefix("~\\"))
        && let Some(home) = dirs::home_dir()
    {
        let candidate = home.join(rest);
        if candidate.is_dir() {
            return Err(format!("Directories are not previewable: {}", candidate.display()));
        }
        if candidate.is_file() {
            return Ok(ResolvedPreviewTarget::LocalFile(candidate));
        }
        return Err(format!("Preview file not found: {}", candidate.display()));
    }

    // Absolute local path (Windows drive, UNC, or POSIX root).
    if is_windows_drive_path(v) || v.starts_with("\\\\") || v.starts_with('/') {
        let candidate = PathBuf::from(v);
        if candidate.is_dir() {
            return Err(format!("Directories are not previewable: {}", candidate.display()));
        }
        if candidate.is_file() {
            return Ok(ResolvedPreviewTarget::LocalFile(candidate));
        }
        return Err(format!("Preview file not found: {}", candidate.display()));
    }

    // Relative path resolved against caller-provided base directories.
    let rel = Path::new(v);
    for dir in base_dirs {
        let candidate = dir.join(rel);
        if candidate.is_file() {
            return Ok(ResolvedPreviewTarget::LocalFile(candidate));
        }
    }

    // Bare domain (e.g. example.com or docs.rs/path).
    if v.contains('.')
        && !v.contains(' ')
        && !v.contains('\\')
        && !is_local_preview_extension(v)
    {
        return Ok(ResolvedPreviewTarget::Url(format!("https://{v}")));
    }

    Err(format!("Preview file not found: {v}"))
}

#[derive(Clone)]
enum MediaEntry {
    LocalFile(PathBuf),
    RemoteUrl(String),
    PreviewDir {
        root_dir: PathBuf,
        entry_name: String,
    },
}

/// Minimal loopback-only HTTP server supporting HTML5 `<video>` playback and byte-range seeks
/// without exposing `file://` URLs inside the embedded WebView2 sandbox.
pub struct LocalMediaServer {
    port: u16,
    entries: Arc<Mutex<HashMap<String, MediaEntry>>>,
    next_id: AtomicU64,
}

impl LocalMediaServer {
    /// Return (and lazily start) the process-wide loopback media server.
    pub fn global() -> Result<&'static LocalMediaServer, String> {
        static INSTANCE: OnceLock<Result<LocalMediaServer, String>> = OnceLock::new();
        INSTANCE
            .get_or_init(LocalMediaServer::start)
            .as_ref()
            .map_err(Clone::clone)
    }

    fn start() -> Result<Self, String> {
        let listener =
            TcpListener::bind("127.0.0.1:0").map_err(|e| format!("media server bind failed: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("media server addr failed: {e}"))?
            .port();
        let entries: Arc<Mutex<HashMap<String, MediaEntry>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let entries_bg = Arc::clone(&entries);

        thread::Builder::new()
            .name("tinklight-media-srv".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else {
                        continue;
                    };
                    let entries = Arc::clone(&entries_bg);
                    let _ = thread::spawn(move || {
                        handle_connection(stream, &entries);
                    });
                }
            })
            .map_err(|e| format!("media server thread failed: {e}"))?;

        Ok(Self {
            port,
            entries,
            next_id: AtomicU64::new(1),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Register a local video file and return its loopback player URL (`http://127.0.0.1:<port>/player/<token>`).
    pub fn register_local_video(&self, path: &Path) -> Result<String, String> {
        if !path.is_file() {
            return Err(format!("Video file not found: {}", path.display()));
        }
        let path_str = path.to_string_lossy();
        if !is_video_ext(&path_str) {
            return Err(format!("Unsupported video file type: {}", path.display()));
        }
        let token = self.next_token();
        if let Ok(mut map) = self.entries.lock() {
            map.insert(token.clone(), MediaEntry::LocalFile(path.to_path_buf()));
        }
        Ok(format!("http://127.0.0.1:{}/player/{token}", self.port))
    }

    /// Validate and register a remote `http(s)://` video URL and return its loopback player URL.
    pub fn register_remote_video(&self, url: &str) -> Result<String, String> {
        let parsed = validate_external_url(url).map_err(|e| e.to_string())?;
        let token = self.next_token();
        if let Ok(mut map) = self.entries.lock() {
            map.insert(token.clone(), MediaEntry::RemoteUrl(parsed.to_string()));
        }
        Ok(format!("http://127.0.0.1:{}/player/{token}", self.port))
    }

    /// Register a local audio file and return its loopback player URL (`http://127.0.0.1:<port>/audio/<token>`).
    pub fn register_local_audio(&self, path: &Path) -> Result<String, String> {
        if !path.is_file() {
            return Err(format!("Audio file not found: {}", path.display()));
        }
        let path_str = path.to_string_lossy();
        if !is_audio_ext(&path_str) {
            return Err(format!("Unsupported audio file type: {}", path.display()));
        }
        let token = self.next_token();
        if let Ok(mut map) = self.entries.lock() {
            map.insert(token.clone(), MediaEntry::LocalFile(path.to_path_buf()));
        }
        Ok(format!("http://127.0.0.1:{}/audio/{token}", self.port))
    }

    /// Validate and register a remote `http(s)://` audio URL and return its loopback player URL.
    pub fn register_remote_audio(&self, url: &str) -> Result<String, String> {
        let parsed = validate_external_url(url).map_err(|e| e.to_string())?;
        let token = self.next_token();
        if let Ok(mut map) = self.entries.lock() {
            map.insert(token.clone(), MediaEntry::RemoteUrl(parsed.to_string()));
        }
        Ok(format!("http://127.0.0.1:{}/audio/{token}", self.port))
    }

    /// Register a local preview file (HTML, SVG, etc.) jailed to its parent directory so sibling
    /// relative assets (`.css`, `.js`, images) load safely over loopback HTTP without `file://`.
    pub fn register_local_preview_file(&self, path: &Path) -> Result<String, String> {
        if !path.is_file() {
            return Err(format!("Preview file not found: {}", path.display()));
        }
        let canon_file = std::fs::canonicalize(path)
            .map_err(|e| format!("Failed resolving preview file {}: {e}", path.display()))?;
        let root_dir = canon_file
            .parent()
            .ok_or_else(|| "Preview file has no parent directory.".to_string())?
            .to_path_buf();
        let entry_name = canon_file
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "Preview filename is not valid UTF-8.".to_string())?
            .to_string();
        let encoded_name = percent_encode_segment(&entry_name);
        let token = self.next_token();
        if let Ok(mut map) = self.entries.lock() {
            map.insert(
                token.clone(),
                MediaEntry::PreviewDir {
                    root_dir,
                    entry_name,
                },
            );
        }
        Ok(format!(
            "http://127.0.0.1:{}/preview/{token}/{encoded_name}",
            self.port
        ))
    }

    fn next_token(&self) -> String {
        let seq = self.next_id.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("vid-{seq}-{nanos:x}")
    }
}

fn escape_html_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn build_player_html(src: &str) -> String {
    let escaped = escape_html_attr(src);
    format!(
        r#"<!doctype html>
<html>
<head>
<meta charset="utf-8" />
<style>
  html, body {{
    margin: 0; padding: 0; width: 100%; height: 100%;
    background: #000; overflow: hidden;
    display: flex; align-items: center; justify-content: center;
  }}
  video {{
    width: 100%; height: 100%;
    background: #000; object-fit: contain;
    outline: none;
  }}
</style>
</head>
<body>
  <video controls autoplay playsinline src="{escaped}"></video>
</body>
</html>"#
    )
}

fn build_audio_html(src: &str) -> String {
    let escaped = escape_html_attr(src);
    format!(
        r#"<!doctype html>
<html>
<head>
<meta charset="utf-8" />
<style>
  html, body {{
    margin: 0; padding: 24px; width: 100%; height: 100%; box-sizing: border-box;
    background: #0d0d1c; color: #f2f2f2; font-family: system-ui, sans-serif;
    display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 16px;
  }}
  .badge {{
    font-size: 13px; letter-spacing: 0.08em; text-transform: uppercase;
    color: #8585ff; font-weight: 600;
  }}
  audio {{ width: min(560px, 90vw); }}
</style>
</head>
<body>
  <div class="badge">Audio Playback</div>
  <audio controls autoplay src="{escaped}"></audio>
</body>
</html>"#
    )
}

fn write_simple_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8], head_only: bool) {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    if !head_only {
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

fn handle_connection(stream: TcpStream, entries: &Arc<Mutex<HashMap<String, MediaEntry>>>) {
    let mut read_stream = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut writer = stream;
    let mut reader = BufReader::new(&mut read_stream);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("");
    let head_only = method.eq_ignore_ascii_case("HEAD");
    if !head_only && !method.eq_ignore_ascii_case("GET") {
        write_simple_response(&mut writer, "405 Method Not Allowed", "text/plain", b"Method not allowed", head_only);
        return;
    }

    let mut range_header: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':')
            && k.trim().eq_ignore_ascii_case("range")
        {
            range_header = Some(v.trim().to_string());
        }
    }

    let path = raw_path.split('?').next().unwrap_or(raw_path);

    if let Some(token) = path.strip_prefix("/player/") {
        let entry = entries.lock().ok().and_then(|m| m.get(token).cloned());
        let Some(entry) = entry else {
            write_simple_response(&mut writer, "404 Not Found", "text/plain", b"Not found", head_only);
            return;
        };
        let src = match entry {
            MediaEntry::LocalFile(_) => format!("/media/{token}"),
            MediaEntry::RemoteUrl(url) => url,
            MediaEntry::PreviewDir { .. } => {
                write_simple_response(&mut writer, "404 Not Found", "text/plain", b"Not found", head_only);
                return;
            }
        };
        let html = build_player_html(&src);
        write_simple_response(
            &mut writer,
            "200 OK",
            "text/html; charset=utf-8",
            html.as_bytes(),
            head_only,
        );
        return;
    }

    if let Some(token) = path.strip_prefix("/audio/") {
        let entry = entries.lock().ok().and_then(|m| m.get(token).cloned());
        let Some(entry) = entry else {
            write_simple_response(&mut writer, "404 Not Found", "text/plain", b"Not found", head_only);
            return;
        };
        let src = match entry {
            MediaEntry::LocalFile(_) => format!("/media/{token}"),
            MediaEntry::RemoteUrl(url) => url,
            MediaEntry::PreviewDir { .. } => {
                write_simple_response(&mut writer, "404 Not Found", "text/plain", b"Not found", head_only);
                return;
            }
        };
        let html = build_audio_html(&src);
        write_simple_response(
            &mut writer,
            "200 OK",
            "text/html; charset=utf-8",
            html.as_bytes(),
            head_only,
        );
        return;
    }

    if let Some(token) = path.strip_prefix("/media/") {
        let entry = entries.lock().ok().and_then(|m| m.get(token).cloned());
        let Some(MediaEntry::LocalFile(file_path)) = entry else {
            write_simple_response(&mut writer, "404 Not Found", "text/plain", b"Not found", head_only);
            return;
        };
        serve_local_file(&mut writer, &file_path, range_header.as_deref(), head_only);
        return;
    }

    if let Some(rest) = path.strip_prefix("/preview/") {
        let (token, rel_raw) = match rest.split_once('/') {
            Some((t, r)) => (t, r),
            None => (rest, ""),
        };
        let entry = entries.lock().ok().and_then(|m| m.get(token).cloned());
        let Some(MediaEntry::PreviewDir {
            root_dir,
            entry_name,
        }) = entry
        else {
            write_simple_response(&mut writer, "404 Not Found", "text/plain", b"Not found", head_only);
            return;
        };
        let rel_decoded = if rel_raw.is_empty() {
            entry_name
        } else {
            match percent_decode_path(rel_raw) {
                Some(s) => s,
                None => {
                    write_simple_response(&mut writer, "400 Bad Request", "text/plain", b"Bad path", head_only);
                    return;
                }
            }
        };
        if rel_decoded.contains('\0')
            || rel_decoded.starts_with('/')
            || rel_decoded.starts_with('\\')
            || is_windows_drive_path(&rel_decoded)
            || rel_decoded
                .split(['/', '\\'])
                .any(|seg| seg == "..")
        {
            write_simple_response(&mut writer, "403 Forbidden", "text/plain", b"Forbidden", head_only);
            return;
        }
        let candidate = root_dir.join(rel_decoded.replace('/', std::path::MAIN_SEPARATOR_STR));
        let Ok(canon_target) = std::fs::canonicalize(&candidate) else {
            write_simple_response(&mut writer, "404 Not Found", "text/plain", b"Not found", head_only);
            return;
        };
        if !canon_target.starts_with(&root_dir) || !canon_target.is_file() {
            write_simple_response(&mut writer, "403 Forbidden", "text/plain", b"Forbidden", head_only);
            return;
        }
        let Ok(bytes) = std::fs::read(&canon_target) else {
            write_simple_response(&mut writer, "500 Internal Server Error", "text/plain", b"Read failed", head_only);
            return;
        };
        let mime = preview_mime_for_ext(&canon_target);
        write_simple_response(&mut writer, "200 OK", mime, &bytes, head_only);
        return;
    }

    write_simple_response(&mut writer, "404 Not Found", "text/plain", b"Not found", head_only);
}

fn serve_local_file(
    writer: &mut TcpStream,
    file_path: &Path,
    range_header: Option<&str>,
    head_only: bool,
) {
    let mut file = match File::open(file_path) {
        Ok(f) => f,
        Err(_) => {
            write_simple_response(writer, "404 Not Found", "text/plain", b"File missing", head_only);
            return;
        }
    };
    let total = match file.metadata() {
        Ok(m) => m.len(),
        Err(_) => {
            write_simple_response(writer, "500 Internal Server Error", "text/plain", b"Stat failed", head_only);
            return;
        }
    };
    let mime = video_mime_for_ext(file_path);

    let (status, start, end) = if let Some(rh) = range_header {
        match parse_byte_range(rh, total) {
            Some((s, e)) => ("206 Partial Content", s, e),
            None => {
                let hdr = format!(
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nConnection: close\r\n\r\n"
                );
                let _ = writer.write_all(hdr.as_bytes());
                let _ = writer.flush();
                return;
            }
        }
    } else if total == 0 {
        let hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: 0\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n"
        );
        let _ = writer.write_all(hdr.as_bytes());
        let _ = writer.flush();
        return;
    } else {
        ("200 OK", 0, total - 1)
    };

    let content_len = end - start + 1;
    let header = if status.starts_with("206") {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {content_len}\r\nContent-Range: bytes {start}-{end}/{total}\r\nAccept-Ranges: bytes\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n"
        )
    } else {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {content_len}\r\nAccept-Ranges: bytes\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n"
        )
    };
    if writer.write_all(header.as_bytes()).is_err() {
        return;
    }
    if head_only {
        let _ = writer.flush();
        return;
    }
    if file.seek(SeekFrom::Start(start)).is_err() {
        return;
    }
    let mut remaining = content_len;
    let mut buf = vec![0u8; CHUNK_BYTES];
    while remaining > 0 {
        let want = (remaining as usize).min(buf.len());
        match file.read(&mut buf[..want]) {
            Ok(0) => break,
            Ok(n) => {
                if writer.write_all(&buf[..n]).is_err() {
                    break;
                }
                remaining -= n as u64;
            }
            Err(_) => break,
        }
    }
    let _ = writer.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_video_ext_and_mime_detection() {
        assert!(is_video_ext("clip.mp4"));
        assert!(is_video_ext("/tmp/demo.WEBM"));
        assert!(is_video_ext("https://example.com/v/out.mov?token=abc#t=3"));
        assert!(is_video_ext("movie.m4v"));
        assert!(!is_video_ext("photo.png"));
        assert!(!is_video_ext("notes.md"));
        assert!(!is_video_ext("noext"));

        assert_eq!(video_mime_for_ext(Path::new("a.mp4")), "video/mp4");
        assert_eq!(video_mime_for_ext(Path::new("a.webm")), "video/webm");
        assert_eq!(video_mime_for_ext(Path::new("a.mov")), "video/quicktime");
        assert_eq!(video_mime_for_ext(Path::new("a.ogv")), "video/ogg");
        assert_eq!(video_mime_for_ext(Path::new("a.mkv")), "video/x-matroska");
    }

    #[test]
    fn parse_byte_range_handles_open_closed_and_suffix() {
        assert_eq!(parse_byte_range("bytes=0-7", 100), Some((0, 7)));
        assert_eq!(parse_byte_range("bytes=10-", 100), Some((10, 99)));
        assert_eq!(parse_byte_range("bytes=-16", 100), Some((84, 99)));
        assert_eq!(parse_byte_range("bytes=50-500", 100), Some((50, 99)));
        assert_eq!(parse_byte_range("bytes=100-120", 100), None);
        assert_eq!(parse_byte_range("bytes=-0", 100), None);
        assert_eq!(parse_byte_range("bytes=5-2", 100), None);
        assert_eq!(parse_byte_range("bytes=0-1", 0), None);
    }

    #[test]
    fn loopback_server_serves_player_and_partial_content() {
        let dir = std::env::temp_dir().join(format!("tinklight_media_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file_path = dir.join("sample.mp4");
        let payload = b"0123456789abcdef";
        std::fs::write(&file_path, payload).unwrap();

        let srv = LocalMediaServer::start().unwrap();
        let player_url = srv.register_local_video(&file_path).unwrap();
        let token = player_url.rsplit('/').next().unwrap();
        let addr = format!("127.0.0.1:{}", srv.port());

        // 1) GET /player/<token>
        let mut s1 = TcpStream::connect(&addr).unwrap();
        write!(s1, "GET /player/{token} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").unwrap();
        let mut resp1 = String::new();
        s1.read_to_string(&mut resp1).unwrap();
        assert!(resp1.starts_with("HTTP/1.1 200 OK"));
        assert!(resp1.contains("<video controls autoplay"));
        assert!(resp1.contains(&format!("/media/{token}")));

        // 2) GET /media/<token> with Range: bytes=0-7
        let mut s2 = TcpStream::connect(&addr).unwrap();
        write!(
            s2,
            "GET /media/{token} HTTP/1.1\r\nHost: {addr}\r\nRange: bytes=0-7\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut resp2 = Vec::new();
        s2.read_to_end(&mut resp2).unwrap();
        let resp2_str = String::from_utf8_lossy(&resp2);
        assert!(resp2_str.starts_with("HTTP/1.1 206 Partial Content"));
        assert!(resp2_str.contains("Content-Range: bytes 0-7/16"));
        assert!(resp2_str.contains("Content-Type: video/mp4"));
        assert!(resp2.ends_with(b"01234567"));

        let _ = std::fs::remove_file(&file_path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn preview_dir_serves_html_and_siblings_and_blocks_traversal() {
        let dir = std::env::temp_dir().join(format!("tinklight_preview_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let html_path = dir.join("index.html");
        let css_path = dir.join("style.css");
        std::fs::write(&html_path, "<h1>Hello</h1>").unwrap();
        std::fs::write(&css_path, "h1 { color: red; }").unwrap();

        let srv = LocalMediaServer::start().unwrap();
        let preview_url = srv.register_local_preview_file(&html_path).unwrap();
        let token = preview_url
            .split("/preview/")
            .nth(1)
            .unwrap()
            .split('/')
            .next()
            .unwrap();
        let addr = format!("127.0.0.1:{}", srv.port());

        // HTML entry
        let mut s1 = TcpStream::connect(&addr).unwrap();
        write!(
            s1,
            "GET /preview/{token}/index.html HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut r1 = String::new();
        s1.read_to_string(&mut r1).unwrap();
        assert!(r1.starts_with("HTTP/1.1 200 OK"));
        assert!(r1.contains("text/html; charset=utf-8"));
        assert!(r1.contains("<h1>Hello</h1>"));

        // Sibling CSS
        let mut s2 = TcpStream::connect(&addr).unwrap();
        write!(
            s2,
            "GET /preview/{token}/style.css HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut r2 = String::new();
        s2.read_to_string(&mut r2).unwrap();
        assert!(r2.starts_with("HTTP/1.1 200 OK"));
        assert!(r2.contains("text/css; charset=utf-8"));

        // Path traversal blocked
        let mut s3 = TcpStream::connect(&addr).unwrap();
        write!(
            s3,
            "GET /preview/{token}/%2e%2e/secret.txt HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut r3 = String::new();
        s3.read_to_string(&mut r3).unwrap();
        assert!(r3.starts_with("HTTP/1.1 403 Forbidden"));

        let _ = std::fs::remove_file(&html_path);
        let _ = std::fs::remove_file(&css_path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn resolve_preview_target_handles_urls_local_files_and_blocks_bad_schemes() {
        let dir = std::env::temp_dir().join(format!("tinklight_resolve_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let html = dir.join("demo.html");
        std::fs::write(&html, "<p>ok</p>").unwrap();

        assert_eq!(
            resolve_preview_target("https://example.com", &[]).unwrap(),
            ResolvedPreviewTarget::Url("https://example.com".to_string())
        );
        assert_eq!(
            resolve_preview_target("localhost:3000/app", &[]).unwrap(),
            ResolvedPreviewTarget::Url("http://localhost:3000/app".to_string())
        );
        assert_eq!(
            resolve_preview_target("example.com/docs", &[]).unwrap(),
            ResolvedPreviewTarget::Url("https://example.com/docs".to_string())
        );
        assert_eq!(
            resolve_preview_target("demo.html", &[dir.as_path()]).unwrap(),
            ResolvedPreviewTarget::LocalFile(html.clone())
        );
        assert!(resolve_preview_target(&dir.display().to_string(), &[]).is_err());
        assert!(resolve_preview_target("javascript:alert(1)", &[]).is_err());
        assert!(resolve_preview_target("cmd://calc", &[]).is_err());

        let _ = std::fs::remove_file(&html);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn audio_and_pdf_ext_detection_and_audio_player_route() {
        assert!(is_audio_ext("note.mp3"));
        assert!(is_audio_ext("voice.WAV?v=1"));
        assert!(is_audio_ext("clip.ogg"));
        assert!(is_audio_ext("song.flac"));
        assert!(!is_audio_ext("clip.mp4"));
        assert!(is_pdf_ext("report.pdf"));
        assert!(is_pdf_ext("DOC.PDF#page=2"));
        assert!(!is_pdf_ext("index.html"));
        assert_eq!(audio_mime_for_ext(Path::new("a.mp3")), "audio/mpeg");
        assert_eq!(audio_mime_for_ext(Path::new("a.wav")), "audio/wav");

        let dir = std::env::temp_dir().join(format!("tinklight_audio_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mp3 = dir.join("sample.mp3");
        std::fs::write(&mp3, b"ID3demo").unwrap();
        let srv = LocalMediaServer::start().unwrap();
        let url = srv.register_local_audio(&mp3).unwrap();
        let token = url.rsplit('/').next().unwrap();
        let addr = format!("127.0.0.1:{}", srv.port());
        let mut s = TcpStream::connect(&addr).unwrap();
        write!(s, "GET /audio/{token} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        assert!(resp.starts_with("HTTP/1.1 200 OK"));
        assert!(resp.contains("<audio controls autoplay"));

        let _ = std::fs::remove_file(&mp3);
        let _ = std::fs::remove_dir(&dir);
    }
}
