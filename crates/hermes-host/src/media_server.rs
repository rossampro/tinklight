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
const CHUNK_BYTES: usize = 64 * 1024;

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

#[derive(Clone)]
enum MediaEntry {
    LocalFile(PathBuf),
    RemoteUrl(String),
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

    if let Some(token) = path.strip_prefix("/media/") {
        let entry = entries.lock().ok().and_then(|m| m.get(token).cloned());
        let Some(MediaEntry::LocalFile(file_path)) = entry else {
            write_simple_response(&mut writer, "404 Not Found", "text/plain", b"Not found", head_only);
            return;
        };
        serve_local_file(&mut writer, &file_path, range_header.as_deref(), head_only);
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
}
