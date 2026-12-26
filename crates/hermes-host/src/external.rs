use url::Url;

#[derive(Debug, thiserror::Error)]
pub enum ExternalUrlError {
    #[error("invalid URL: {0}")]
    Invalid(#[from] url::ParseError),
    #[error("blocked non-http(s) URL scheme: {0}")]
    BlockedScheme(String),
    #[error("failed to open URL: {0}")]
    Launch(String),
}

/// Strictly allow only `http:` and `https:` schemes (GHSA-9f4c-93c8-jc8g).
pub fn validate_external_url(raw: &str) -> Result<Url, ExternalUrlError> {
    let parsed = Url::parse(raw.trim())?;
    match parsed.scheme() {
        "http" | "https" => Ok(parsed),
        other => Err(ExternalUrlError::BlockedScheme(other.to_string())),
    }
}

pub fn open_external_url(raw: &str) -> Result<(), ExternalUrlError> {
    let url = validate_external_url(raw)?;
    let url_str = url.to_string();
    std::thread::Builder::new()
        .name("tinklight-open-url".into())
        .spawn(move || {
            if let Err(e) = open::that_detached(&url_str) {
                crate::files::log_line("WARN", &format!("failed to open URL {url_str}: {e}"));
            }
        })
        .map(|_| ())
        .map_err(|e| ExternalUrlError::Launch(e.to_string()))
}
