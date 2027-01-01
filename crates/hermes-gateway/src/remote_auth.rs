use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::Client;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};
use url::Url;

use crate::connections::SavedConnection;
use crate::ensure::{ensure_local_gateway, find_hermes_binary};
use crate::http::{GatewayHttpClient, encode_uri_component};
use crate::tickets::TicketBridge;

const TOKENS_FILENAME: &str = "gateway-connection-tokens.json";
const REFRESH_SKEW_SECS: i64 = 60;
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
struct StoredTokenSet {
    access_token: String,
    refresh_token: String,
    expires_at: i64,
    provider: String,
    user_id: String,
    login_id: Option<String>,
    base_url: String,
}

fn oauth_keyring_target(conn_id: &str) -> String {
    format!("{}:oauth", hermes_host::credential_target(conn_id))
}

fn serialize_token_set(set: &StoredTokenSet) -> Result<String, String> {
    let mut entry = json!({
        "accessToken": set.access_token,
        "refreshToken": set.refresh_token,
        "expiresAt": set.expires_at,
        "provider": set.provider,
        "userId": set.user_id,
        "baseUrl": set.base_url,
    });
    if let Some(login_id) = &set.login_id {
        entry["loginId"] = json!(login_id);
    }
    serde_json::to_string(&entry).map_err(|e| format!("failed to serialize token set: {e}"))
}

#[cfg(not(test))]
fn deserialize_token_set(raw: &str, expected_base_url: &str) -> Option<StoredTokenSet> {
    let entry: Value = serde_json::from_str(raw).ok()?;
    let access_token = entry
        .get("accessToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let stored_base = entry
        .get("baseUrl")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_end_matches('/');
    let expected_norm = expected_base_url.trim_end_matches('/');
    if !stored_base.is_empty() && !expected_norm.is_empty() && stored_base != expected_norm {
        return None;
    }
    Some(StoredTokenSet {
        access_token,
        refresh_token: entry
            .get("refreshToken")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        expires_at: entry
            .get("expiresAt")
            .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
            .unwrap_or(0),
        provider: entry
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        user_id: entry
            .get("userId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        login_id: entry
            .get("loginId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        base_url: stored_base.to_string(),
    })
}

fn read_oauth_token_for_conn(
    conn: &SavedConnection,
    tokens_path: &Path,
    raw_id: &str,
    base_url: &str,
) -> Option<StoredTokenSet> {
    #[cfg(not(test))]
    if shared_connection_id(conn).is_none()
        && let Some(raw) = hermes_host::load_secret(&oauth_keyring_target(&conn.id))
        && let Some(tok) = deserialize_token_set(&raw, base_url)
    {
        return Some(tok);
    }
    let _ = conn;
    read_stored_token_from_path(tokens_path, raw_id, base_url)
}

fn write_oauth_token_for_conn(
    conn: &SavedConnection,
    tokens_path: &Path,
    raw_id: &str,
    token_set: &StoredTokenSet,
) -> Result<(), String> {
    #[cfg(not(test))]
    let result = write_oauth_token_with(
        conn,
        tokens_path,
        raw_id,
        token_set,
        cfg!(windows),
        hermes_host::store_secret,
    );
    // Unit tests must never reach the real OS keyring.
    #[cfg(test)]
    let result = {
        let _ = conn;
        write_stored_token_to_path(tokens_path, raw_id, token_set)
    };
    result
}

/// Shared Hermes connections keep using the shared token file. App-owned ones go
/// to the OS keyring; `file_fallback` (Windows only) allows the token file if that
/// write fails.
fn write_oauth_token_with(
    conn: &SavedConnection,
    tokens_path: &Path,
    raw_id: &str,
    token_set: &StoredTokenSet,
    file_fallback: bool,
    store: impl FnOnce(&str, &str) -> Result<(), String>,
) -> Result<(), String> {
    if shared_connection_id(conn).is_none() {
        let encoded = serialize_token_set(token_set)?;
        let Err(err) = store(&oauth_keyring_target(&conn.id), &encoded) else {
            return Ok(());
        };
        if !file_fallback {
            return Err(err);
        }
        hermes_host::log_line(
            "WARN",
            &format!(
                "keyring write failed for {}; falling back to token file",
                conn.id
            ),
        );
    }
    write_stored_token_to_path(tokens_path, raw_id, token_set)
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// True when the token has no known expiry or is within 60 seconds of expiring.
pub fn token_needs_refresh(expires_at: i64, now_secs: i64) -> bool {
    expires_at <= 0 || now_secs >= expires_at - REFRESH_SKEW_SECS
}

/// Build `ws(s)://<host><prefix>/api/ws?<key>=<encoded_value>` from an HTTP(S) or WS(S) base URL.
pub fn build_ws_url_with_query_param(
    base_url: &str,
    key: &str,
    value: &str,
) -> Result<String, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let mut parsed = Url::parse(trimmed).map_err(|e| format!("invalid remote URL: {e}"))?;
    let ws_scheme = match parsed.scheme() {
        "http" | "ws" => "ws",
        "https" | "wss" => "wss",
        other => return Err(format!("unsupported remote URL scheme: {other}")),
    };
    parsed
        .set_scheme(ws_scheme)
        .map_err(|_| "failed to set websocket scheme".to_string())?;
    let path = parsed.path().trim_end_matches('/');
    let ws_path = if path.ends_with("/api/ws") {
        path.to_string()
    } else {
        format!("{path}/api/ws")
    };
    parsed.set_path(&ws_path);
    parsed.set_query(Some(&format!(
        "{}={}",
        encode_uri_component(key),
        encode_uri_component(value)
    )));
    Ok(parsed.to_string())
}

pub fn remote_api_origin(conn: &SavedConnection) -> Result<String, String> {
    resolve_base_url(conn)
}

fn resolve_base_url(conn: &SavedConnection) -> Result<String, String> {
    if let Some(origin) = conn.api_origin.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(origin.trim_end_matches('/').to_string());
    }
    let raw_ws = conn
        .ws_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("connection '{}' is missing a URL", conn.label))?;
    let mut parsed = Url::parse(raw_ws).map_err(|e| format!("invalid remote URL: {e}"))?;
    let http_scheme = match parsed.scheme() {
        "ws" | "http" => "http",
        "wss" | "https" => "https",
        other => return Err(format!("unsupported remote URL scheme: {other}")),
    };
    parsed
        .set_scheme(http_scheme)
        .map_err(|_| "failed to set HTTP scheme".to_string())?;
    let base_path = parsed
        .path()
        .trim_end_matches('/')
        .strip_suffix("/api/ws")
        .unwrap_or_else(|| parsed.path().trim_end_matches('/'))
        .to_string();
    parsed.set_path(&base_path);
    parsed.set_query(None);
    parsed.set_fragment(None);
    Ok(parsed.to_string().trim_end_matches('/').to_string())
}

fn shared_connection_id(conn: &SavedConnection) -> Option<&str> {
    conn.shared_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| conn.id.strip_prefix("shared-").filter(|s| !s.is_empty()))
}

fn normalize_url_for_match(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if let Ok(parsed) = Url::parse(trimmed) {
        let mut s = format!("{}://{}", parsed.scheme().to_ascii_lowercase(), parsed.host_str().unwrap_or("").to_ascii_lowercase());
        if let Some(port) = parsed.port() {
            s.push_str(&format!(":{port}"));
        }
        let path = parsed.path().trim_end_matches('/');
        s.push_str(path);
        s
    } else {
        trimmed.to_ascii_lowercase()
    }
}

fn build_extra_headers(conn: &SavedConnection) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (k, v) in &conn.extra_headers {
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            map.insert(name, val);
        }
    }
    map
}

fn build_http_client() -> Result<Client, String> {
    Client::builder()
        .timeout(HTTP_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| format!("failed to build HTTP client: {e}"))
}

fn parse_token_entry(entry: &Value) -> Option<StoredTokenSet> {
    let access_token = entry
        .get("accessToken")
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if access_token.is_empty() {
        return None;
    }
    let refresh_token = entry
        .get("refreshToken")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let expires_at = entry
        .get("expiresAt")
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(0);
    let provider = entry
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let user_id = entry
        .get("userId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let login_id = entry
        .get("loginId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let base_url = entry
        .get("baseUrl")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_end_matches('/')
        .to_string();
    Some(StoredTokenSet {
        access_token,
        refresh_token,
        expires_at,
        provider,
        user_id,
        login_id,
        base_url,
    })
}

fn read_stored_token_from_path(
    path: &Path,
    raw_id: &str,
    expected_base_url: &str,
) -> Option<StoredTokenSet> {
    let raw = fs::read_to_string(path).ok()?;
    let doc: Value = serde_json::from_str(&raw).ok()?;
    let entry = doc.get("tokens")?.get(raw_id)?;
    let set = parse_token_entry(entry)?;
    if !set.base_url.is_empty()
        && normalize_url_for_match(&set.base_url) != normalize_url_for_match(expected_base_url)
    {
        return None;
    }
    Some(set)
}

fn write_stored_token_to_path(
    path: &Path,
    raw_id: &str,
    set: &StoredTokenSet,
) -> Result<(), String> {
    let mut doc: Value = fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({ "version": 1, "revision": 0, "tokens": {} }));

    let obj = doc
        .as_object_mut()
        .ok_or_else(|| "invalid token store JSON".to_string())?;
    if !obj.contains_key("version") {
        obj.insert("version".to_string(), json!(1));
    }
    let rev = obj
        .get("revision")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .saturating_add(1);
    obj.insert("revision".to_string(), json!(rev));

    let tokens_val = obj.entry("tokens").or_insert_with(|| json!({}));
    if !tokens_val.is_object() {
        *tokens_val = json!({});
    }
    let mut entry = json!({
        "accessToken": set.access_token,
        "refreshToken": set.refresh_token,
        "expiresAt": set.expires_at,
        "provider": set.provider,
        "userId": set.user_id,
        "baseUrl": set.base_url,
    });
    if let Some(login_id) = &set.login_id {
        entry["loginId"] = json!(login_id);
    }
    if let Some(tokens_map) = tokens_val.as_object_mut() {
        tokens_map.insert(raw_id.to_string(), entry);
    }

    let encoded = serde_json::to_string_pretty(&doc)
        .map_err(|e| format!("failed to serialize token store: {e}"))?;

    let parent = path
        .parent()
        .ok_or_else(|| "token store path missing parent directory".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("failed to create token dir: {e}"))?;
    let tmp_path = parent.join(format!(
        ".{TOKENS_FILENAME}.tmp.{}.{}",
        std::process::id(),
        now_unix_secs()
    ));
    {
        let mut file = fs::File::create(&tmp_path)
            .map_err(|e| format!("failed to create temp token file: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
        }
        file.write_all(encoded.as_bytes())
            .map_err(|e| format!("failed to write temp token file: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("failed to sync temp token file: {e}"))?;
    }
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("failed to replace token store: {e}"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

async fn refresh_oauth_token(
    client: &Client,
    tokens_path: &Path,
    raw_id: &str,
    base_url: &str,
    conn: &SavedConnection,
    old: &StoredTokenSet,
) -> Result<StoredTokenSet, String> {
    if old.refresh_token.trim().is_empty() {
        return Err(format!(
            "Sign-in expired for {}; sign in again via Hermes",
            conn.label
        ));
    }
    let url = format!("{base_url}/auth/native/refresh");
    let mut headers = build_extra_headers(conn);
    headers.insert(
        reqwest::header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    let resp = client
        .post(&url)
        .headers(headers)
        .json(&json!({
            "refresh_token": old.refresh_token,
            "provider": old.provider,
        }))
        .send()
        .await
        .map_err(|e| format!("Could not reach {base_url} to refresh sign-in: {e}"))?;

    let status = resp.status();
    if status.as_u16() == 401 {
        return Err(format!(
            "Sign-in expired for {}; sign in again via Hermes",
            conn.label
        ));
    }
    if !status.is_success() {
        return Err(format!(
            "{base_url} could not refresh sign-in (HTTP {})",
            status.as_u16()
        ));
    }
    let header_login_id = resp
        .headers()
        .get("X-Hermes-Login-Id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("Invalid token refresh response from {base_url}: {e}"))?;
    let access_token = body
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{base_url} refresh response missing access_token"))?
        .to_string();
    let refresh_token = body
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_default();
    let expires_at = body
        .get("expires_at")
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(0);
    let provider = body
        .get("provider")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_else(|| old.provider.clone());
    let user_id = body
        .get("user_id")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_else(|| old.user_id.clone());
    let body_login_id = body
        .get("login_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let updated = StoredTokenSet {
        access_token,
        refresh_token,
        expires_at,
        provider,
        user_id,
        login_id: header_login_id.or(body_login_id).or_else(|| old.login_id.clone()),
        base_url: base_url.to_string(),
    };
    if let Err(e) = write_oauth_token_for_conn(conn, tokens_path, raw_id, &updated) {
        hermes_host::log_line(
            "WARN",
            &format!("failed to persist refreshed OAuth token for {raw_id}: {e}"),
        );
    }
    Ok(updated)
}

async fn mint_cloud_machine_pass(
    conn: &SavedConnection,
    account_id: &str,
    machine_id: &str,
    rejected_token: Option<&str>,
    tickets: &Arc<TicketBridge>,
) -> Result<String, String> {
    let hermes_bin = find_hermes_binary().map_err(|e| e.to_string())?;
    let home = hermes_host::hermes_home(Some("default"));
    let (local_ep, stale_warn) = ensure_local_gateway(&hermes_bin, &home, Some("default"))
        .await
        .map_err(|e| format!("local gateway required for cloud connection '{}': {e}", conn.label))?;
    if let Some(w) = stale_warn {
        hermes_host::log_line("WARN", &w);
    }
    let http = GatewayHttpClient::new(tickets.clone());
    let path = format!(
        "/api/cloud/agents/{}/token?account={}",
        encode_uri_component(machine_id),
        encode_uri_component(account_id)
    );
    let body = match rejected_token.filter(|s| !s.is_empty()) {
        Some(tok) => json!({ "rejectedToken": tok }),
        None => json!({}),
    };
    let resp = http
        .post_json(&local_ep, None, &path, body)
        .await
        .map_err(|e| {
            let lower = e.to_string().to_ascii_lowercase();
            if lower.contains("insufficient_scope")
                || lower.contains("403")
                || lower.contains("401")
            {
                format!(
                    "Nous Cloud sign-in expired or missing scope for '{}' — Sign in to Nous again ({e})",
                    conn.label
                )
            } else {
                format!("failed to mint cloud machine pass for '{}': {e}", conn.label)
            }
        })?;
    resp.get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .ok_or_else(|| format!("cloud token response missing access_token for '{}'", conn.label))
}

async fn obtain_bearer_token(
    client: &Client,
    conn: &SavedConnection,
    base_url: &str,
    tickets: &Arc<TicketBridge>,
    rejected_token: Option<&str>,
) -> Result<String, String> {
    if let (Some(account_id), Some(machine_id)) = (
        conn.cloud_account_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        conn.cloud_machine_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        return mint_cloud_machine_pass(conn, account_id, machine_id, rejected_token, tickets)
            .await;
    }

    let raw_id = shared_connection_id(conn).unwrap_or(conn.id.as_str());
    let tokens_path = hermes_host::hermes_root().join(TOKENS_FILENAME);
    let stored = read_oauth_token_for_conn(conn, &tokens_path, raw_id, base_url).ok_or_else(|| {
        format!(
            "Not signed in to {}; click Sign in first",
            conn.label
        )
    })?;

    let forced = rejected_token.is_some_and(|r| r == stored.access_token);
    if !forced && !token_needs_refresh(stored.expires_at, now_unix_secs()) {
        return Ok(stored.access_token);
    }

    let refreshed =
        refresh_oauth_token(client, &tokens_path, raw_id, base_url, conn, &stored).await?;
    Ok(refreshed.access_token)
}

async fn post_ws_ticket(
    client: &Client,
    base_url: &str,
    bearer: &str,
    conn: &SavedConnection,
) -> Result<reqwest::Response, String> {
    let url = format!("{base_url}/api/auth/ws-ticket");
    let mut headers = build_extra_headers(conn);
    let auth_val = HeaderValue::from_str(&format!("Bearer {bearer}"))
        .map_err(|_| "invalid bearer token header".to_string())?;
    headers.insert(reqwest::header::AUTHORIZATION, auth_val);
    client
        .post(&url)
        .headers(headers)
        .send()
        .await
        .map_err(|e| format!("Could not reach {base_url} to mint WebSocket ticket: {e}"))
}

/// Resolve base URL and auth headers for HTTP requests against a remote gateway.
///
/// For OAuth/cloud-linked connections, returns `(base_url, headers, Some(bearer_token))`
/// so callers can retry once with `rejected_token = Some(&bearer_token)` on HTTP 401.
/// For static-token connections, sends `X-Hermes-Session-Token` and `Authorization: Bearer`.
pub async fn resolve_remote_http_headers(
    conn: &SavedConnection,
    manual_bearer: Option<&str>,
    tickets: &Arc<TicketBridge>,
    rejected_token: Option<&str>,
) -> Result<(String, HeaderMap, Option<String>), String> {
    let base_url = resolve_base_url(conn)?;
    let is_oauth = conn.auth_mode.as_deref() == Some("oauth")
        || (conn.cloud_account_id.is_some() && conn.cloud_machine_id.is_some());

    if is_oauth {
        let client = build_http_client()?;
        let bearer = obtain_bearer_token(&client, conn, &base_url, tickets, rejected_token).await?;
        let mut headers = build_extra_headers(conn);
        let auth_val = HeaderValue::from_str(&format!("Bearer {bearer}"))
            .map_err(|_| "invalid bearer token header".to_string())?;
        headers.insert(reqwest::header::AUTHORIZATION, auth_val);
        return Ok((base_url, headers, Some(bearer)));
    }

    let mut headers = build_extra_headers(conn);
    if let Some(tok) = manual_bearer.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(sess_val) = HeaderValue::from_str(tok) {
            headers.insert(
                HeaderName::from_static("x-hermes-session-token"),
                sess_val,
            );
        }
        if let Ok(auth_val) = HeaderValue::from_str(&format!("Bearer {tok}")) {
            headers.insert(reqwest::header::AUTHORIZATION, auth_val);
        }
    }
    Ok((base_url, headers, None))
}

/// Resolve the dialable WebSocket URL and optional bearer header for a remote connection.
///
/// For OAuth and cloud-linked connections, exchanges a Bearer token for a single-use
/// `?ticket=...` via `POST /api/auth/ws-ticket` (retrying once with forced refresh on 401).
/// Never logs or exposes token/ticket values in errors.
pub async fn resolve_remote_ws_url(
    conn: &SavedConnection,
    manual_bearer: Option<&str>,
    tickets: &Arc<TicketBridge>,
) -> Result<(String, Option<String>), String> {
    let is_oauth = conn.auth_mode.as_deref() == Some("oauth")
        || (conn.cloud_account_id.is_some() && conn.cloud_machine_id.is_some());

    if !is_oauth {
        let ws_url = conn
            .ws_url
            .clone()
            .or_else(|| conn.api_origin.as_deref().and_then(crate::connections::normalize_ws_from_origin))
            .ok_or_else(|| format!("connection '{}' is missing a WebSocket URL", conn.label))?;
        return Ok((ws_url, manual_bearer.map(ToString::to_string)));
    }

    let base_url = resolve_base_url(conn)?;
    let client = build_http_client()?;

    let mut bearer = obtain_bearer_token(&client, conn, &base_url, tickets, None).await?;
    let mut resp = post_ws_ticket(&client, &base_url, &bearer, conn).await?;
    if resp.status().as_u16() == 401 {
        let rejected = bearer.clone();
        bearer = obtain_bearer_token(&client, conn, &base_url, tickets, Some(&rejected)).await?;
        resp = post_ws_ticket(&client, &base_url, &bearer, conn).await?;
    }

    let status = resp.status();
    if !status.is_success() {
        return Err(format!(
            "{base_url} refused WebSocket ticket (HTTP {})",
            status.as_u16()
        ));
    }

    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("Invalid WebSocket ticket response from {base_url}: {e}"))?;
    let ws_ticket = body
        .get("ticket")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{base_url} did not return a WebSocket ticket"))?;

    let ws_url = build_ws_url_with_query_param(&base_url, "ticket", ws_ticket)?;
    Ok((ws_url, None))
}

fn b64url_no_pad(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((bytes.len() * 4).div_ceil(3));
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        }
    }
    out
}

/// Generate a PKCE `(verifier, S256 challenge)` pair (RFC 7636 §4).
pub fn generate_pkce_pair() -> (String, String) {
    use sha2::{Digest, Sha256};

    let mut raw = [0u8; 32];
    raw[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    raw[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    let verifier = b64url_no_pad(&raw);
    let challenge = b64url_no_pad(&Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

/// Build the gateway's native PKCE authorize URL (RFC 8252).
pub fn build_native_authorize_url(
    base_url: &str,
    challenge: &str,
    redirect_uri: &str,
    state: &str,
) -> String {
    let base = base_url.trim().trim_end_matches('/');
    format!(
        "{base}/auth/native/authorize?code_challenge={}&code_challenge_method=S256&redirect_uri={}&state={}",
        encode_uri_component(challenge),
        encode_uri_component(redirect_uri),
        encode_uri_component(state),
    )
}

type CallbackParams = (Option<String>, Option<String>, Option<String>, Option<String>);

fn parse_callback_request_line(request_line: &str) -> Result<CallbackParams, String> {
    let target = request_line
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| "Malformed OAuth callback request".to_string())?;
    let parsed = Url::parse(&format!("http://127.0.0.1{target}"))
        .map_err(|e| format!("Invalid OAuth callback URL: {e}"))?;
    let mut code = None;
    let mut state = None;
    let mut error = None;
    let mut error_description = None;
    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" if !v.is_empty() => code = Some(v.into_owned()),
            "state" if !v.is_empty() => state = Some(v.into_owned()),
            "error" if !v.is_empty() => error = Some(v.into_owned()),
            "error_description" if !v.is_empty() => error_description = Some(v.into_owned()),
            _ => {}
        }
    }
    Ok((code, state, error, error_description))
}

/// Perform RFC 8252 PKCE native OAuth sign-in against a remote Hermes gateway.
///
/// Opens the system browser to `/auth/native/authorize`, listens on `127.0.0.1:0`
/// for the single loopback redirect, exchanges the authorization code at
/// `/auth/native/token`, and atomically saves the token set to
/// `<hermes_root>/gateway-connection-tokens.json`.
/// Never logs or returns authorization codes, verifiers, or tokens.
pub async fn sign_in_remote_gateway(conn: &SavedConnection) -> Result<String, String> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    let base_url = resolve_base_url(conn)?;
    let raw_id = shared_connection_id(conn).unwrap_or(conn.id.as_str());

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Could not bind local OAuth callback port: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Could not read local OAuth callback port: {e}"))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");

    let (verifier, challenge) = generate_pkce_pair();
    let mut state_bytes = [0u8; 24];
    state_bytes[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    state_bytes[16..].copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..8]);
    let state = b64url_no_pad(&state_bytes);

    let authorize_url = build_native_authorize_url(&base_url, &challenge, &redirect_uri, &state);
    hermes_host::open_external_url(&authorize_url)
        .map_err(|e| format!("Could not open browser: {e}"))?;

    let (mut stream, _) = tokio::time::timeout(Duration::from_secs(300), listener.accept())
        .await
        .map_err(|_| "Timed out waiting for browser sign-in callback (5 min)".to_string())?
        .map_err(|e| format!("Failed accepting OAuth callback: {e}"))?;

    let mut req_line = String::new();
    let mut reader = BufReader::new(&mut stream);
    reader
        .read_line(&mut req_line)
        .await
        .map_err(|e| format!("Failed reading OAuth callback: {e}"))?;
    let (code, cb_state, error, error_desc) = parse_callback_request_line(&req_line)?;

    let (ok_page, err_msg) = if cb_state.as_deref() != Some(state.as_str()) {
        (false, Some("Sign-in state mismatch. Please try again.".to_string()))
    } else if let Some(err) = error {
        let detail = error_desc
            .map(|d| format!(" ({d})"))
            .unwrap_or_default();
        (false, Some(format!("Gateway refused sign-in: {err}{detail}")))
    } else if code.is_none() {
        (false, Some("OAuth callback was missing authorization code.".to_string()))
    } else {
        (true, None)
    };

    let body_html = if ok_page {
        "<!doctype html><html><body style=\"font-family:sans-serif;padding:2rem\"><h2>Signed in to Tinklight</h2><p>You can close this browser tab.</p></body></html>".to_string()
    } else {
        let msg = err_msg.as_deref().unwrap_or("Sign-in failed.");
        format!(
            "<!doctype html><html><body style=\"font-family:sans-serif;padding:2rem\"><h2>Sign-in failed</h2><p>{msg}</p></body></html>"
        )
    };
    let http_resp = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        if ok_page { 200 } else { 400 },
        if ok_page { "OK" } else { "Bad Request" },
        body_html.len(),
        body_html
    );
    let _ = stream.write_all(http_resp.as_bytes()).await;
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;

    if let Some(msg) = err_msg {
        return Err(msg);
    }
    let code = code.ok_or_else(|| "OAuth callback missing code".to_string())?;

    let client = build_http_client()?;
    let mut headers = build_extra_headers(conn);
    headers.insert(
        reqwest::header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    let resp = client
        .post(format!("{base_url}/auth/native/token"))
        .headers(headers)
        .json(&json!({
            "code": code,
            "code_verifier": verifier,
        }))
        .send()
        .await
        .map_err(|e| format!("Could not reach {base_url} to complete sign-in: {e}"))?;

    let status = resp.status();
    if !status.is_success() {
        return Err(format!(
            "{base_url} refused sign-in code (HTTP {})",
            status.as_u16()
        ));
    }
    let header_login_id = resp
        .headers()
        .get("X-Hermes-Login-Id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("Invalid token response from {base_url}: {e}"))?;
    let access_token = body
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{base_url} token response missing access_token"))?
        .to_string();
    let refresh_token = body
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_default();
    let expires_at = body
        .get("expires_at")
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(0);
    let provider = body
        .get("provider")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_default();
    let user_id = body
        .get("user_id")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_default();
    let body_login_id = body
        .get("login_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let token_set = StoredTokenSet {
        access_token,
        refresh_token,
        expires_at,
        provider,
        user_id,
        login_id: header_login_id.or(body_login_id),
        base_url: base_url.clone(),
    };
    let tokens_path = hermes_host::hermes_root().join(TOKENS_FILENAME);
    write_oauth_token_for_conn(conn, &tokens_path, raw_id, &token_set)?;
    Ok(format!("Signed in to {}", conn.label))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteAuthStatus {
    Local,
    Ssh,
    CloudManaged,
    OAuthSignedIn { provider: String, expires_at: i64 },
    OAuthRefreshable { provider: String },
    OAuthNeedsSignIn,
    TokenSaved,
    NoToken,
}

impl RemoteAuthStatus {
    pub fn label(&self) -> String {
        match self {
            Self::Local => "Local pipe".to_string(),
            Self::Ssh => "SSH key / agent".to_string(),
            Self::CloudManaged => "Cloud · Nous".to_string(),
            Self::OAuthSignedIn { provider, .. } if !provider.is_empty() => {
                format!("OAuth · {provider}")
            }
            Self::OAuthSignedIn { .. } => "OAuth · Signed in".to_string(),
            Self::OAuthRefreshable { provider } if !provider.is_empty() => {
                format!("OAuth · Refresh ({provider})")
            }
            Self::OAuthRefreshable { .. } => "OAuth · Auto-refresh".to_string(),
            Self::OAuthNeedsSignIn => "Sign-in required".to_string(),
            Self::TokenSaved => "Token saved".to_string(),
            Self::NoToken => "No token".to_string(),
        }
    }
}

pub fn inspect_connection_auth_status(
    conn: &SavedConnection,
    has_keyring_token: bool,
) -> RemoteAuthStatus {
    let tokens_path = hermes_host::hermes_root().join(TOKENS_FILENAME);
    inspect_connection_auth_status_at(conn, has_keyring_token, &tokens_path)
}

pub fn inspect_connection_auth_status_at(
    conn: &SavedConnection,
    has_keyring_token: bool,
    tokens_path: &Path,
) -> RemoteAuthStatus {
    match conn.kind {
        crate::connections::ConnectionKind::Local => return RemoteAuthStatus::Local,
        crate::connections::ConnectionKind::Ssh => return RemoteAuthStatus::Ssh,
        crate::connections::ConnectionKind::RemoteUrl => {}
    }
    if conn.cloud_account_id.is_some() && conn.cloud_machine_id.is_some() {
        return RemoteAuthStatus::CloudManaged;
    }
    if conn.auth_mode.as_deref() == Some("oauth") {
        let Ok(base_url) = resolve_base_url(conn) else {
            return RemoteAuthStatus::OAuthNeedsSignIn;
        };
        let raw_id = shared_connection_id(conn).unwrap_or(conn.id.as_str());
        let Some(stored) = read_oauth_token_for_conn(conn, tokens_path, raw_id, &base_url) else {
            return RemoteAuthStatus::OAuthNeedsSignIn;
        };
        if !token_needs_refresh(stored.expires_at, now_unix_secs()) {
            return RemoteAuthStatus::OAuthSignedIn {
                provider: stored.provider,
                expires_at: stored.expires_at,
            };
        }
        if !stored.refresh_token.trim().is_empty() {
            return RemoteAuthStatus::OAuthRefreshable {
                provider: stored.provider,
            };
        }
        return RemoteAuthStatus::OAuthNeedsSignIn;
    }
    if has_keyring_token {
        RemoteAuthStatus::TokenSaved
    } else {
        RemoteAuthStatus::NoToken
    }
}

fn remove_stored_token_from_path(path: &Path, raw_id: &str) -> Result<(), String> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Ok(());
    };
    let Ok(mut doc) = serde_json::from_str::<Value>(&raw) else {
        return Ok(());
    };
    let Some(obj) = doc.as_object_mut() else {
        return Ok(());
    };
    let removed = obj
        .get_mut("tokens")
        .and_then(Value::as_object_mut)
        .and_then(|m| m.remove(raw_id))
        .is_some();
    if !removed {
        return Ok(());
    }
    let rev = obj
        .get("revision")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .saturating_add(1);
    obj.insert("revision".to_string(), json!(rev));
    let encoded = serde_json::to_string_pretty(&doc)
        .map_err(|e| format!("failed to serialize token store: {e}"))?;
    let parent = path
        .parent()
        .ok_or_else(|| "token store path missing parent directory".to_string())?;
    let tmp_path = parent.join(format!(
        ".{TOKENS_FILENAME}.tmp.{}.{}",
        std::process::id(),
        now_unix_secs()
    ));
    {
        let mut file = fs::File::create(&tmp_path)
            .map_err(|e| format!("failed to create temp token file: {e}"))?;
        file.write_all(encoded.as_bytes())
            .map_err(|e| format!("failed to write temp token file: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("failed to sync temp token file: {e}"))?;
    }
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("failed to replace token store: {e}"));
    }
    Ok(())
}

pub fn sign_out_remote_gateway(conn: &SavedConnection) -> Result<(), String> {
    let tokens_path = hermes_host::hermes_root().join(TOKENS_FILENAME);
    sign_out_remote_gateway_at(conn, &tokens_path)?;
    hermes_host::delete_secret(&hermes_host::credential_target(&conn.id));
    hermes_host::delete_secret(&oauth_keyring_target(&conn.id));
    Ok(())
}

pub fn sign_out_remote_gateway_at(
    conn: &SavedConnection,
    tokens_path: &Path,
) -> Result<(), String> {
    let raw_id = shared_connection_id(conn).unwrap_or(conn.id.as_str());
    remove_stored_token_from_path(tokens_path, raw_id)
}

/// Probe reachability & authentication for a local, SSH, cloud, or remote URL connection.
pub async fn test_connection(
    conn: &SavedConnection,
    manual_bearer: Option<&str>,
    tickets: &Arc<TicketBridge>,
) -> Result<String, String> {
    match conn.kind {
        crate::connections::ConnectionKind::Local => {
            let hermes_bin = find_hermes_binary().map_err(|e| e.to_string())?;
            let home = hermes_host::hermes_home(Some("default"));
            let (ep, _) = ensure_local_gateway(&hermes_bin, &home, Some("default"))
                .await
                .map_err(|e| format!("Local gateway unavailable: {e}"))?;
            let http = GatewayHttpClient::new(tickets.clone());
            http.get_json(&ep, None, "/api/health")
                .await
                .map_err(|e| format!("Health check failed: {e}"))?;
            Ok("Reachable & authenticated".to_string())
        }
        crate::connections::ConnectionKind::Ssh => {
            let _sess = crate::ssh_tunnel::SshGatewaySession::connect(conn).await?;
            Ok("SSH gateway reachable".to_string())
        }
        crate::connections::ConnectionKind::RemoteUrl => {
            let (base_url, headers, _bearer) =
                match resolve_remote_http_headers(conn, manual_bearer, tickets, None).await {
                    Ok(res) => res,
                    Err(auth_err) => {
                        if let Ok(origin) = resolve_base_url(conn)
                            && let Ok(client) = build_http_client()
                            && let Ok(resp) = client
                                .get(format!("{origin}/api/auth/providers"))
                                .headers(build_extra_headers(conn))
                                .send()
                                .await
                            && resp.status().is_success()
                        {
                            let hint = resp
                                .json::<Value>()
                                .await
                                .ok()
                                .and_then(|v| {
                                    v.get("providers")
                                        .and_then(Value::as_array)
                                        .map(|arr| {
                                            arr.iter()
                                                .filter_map(|p| {
                                                    p.get("displayName")
                                                        .or_else(|| p.get("name"))
                                                        .and_then(Value::as_str)
                                                })
                                                .collect::<Vec<_>>()
                                                .join(" / ")
                                        })
                                })
                                .filter(|s| !s.is_empty());
                            if let Some(p) = hint {
                                return Err(format!("Reachable — sign-in required ({p})"));
                            }
                            return Err("Reachable — sign-in required".to_string());
                        }
                        return Err(auth_err);
                    }
                };
            let client = build_http_client()?;
            let resp = client
                .get(format!("{base_url}/api/health"))
                .headers(headers)
                .send()
                .await
                .map_err(|e| format!("Could not reach {base_url}: {e}"))?;
            let status = resp.status();
            if status.is_success() {
                Ok("Reachable & authenticated".to_string())
            } else if status.as_u16() == 401 {
                Err("Authentication refused (HTTP 401)".to_string())
            } else {
                Err(format!("Gateway returned HTTP {}", status.as_u16()))
            }
        }
    }
}

/// Fetch Hermes Cloud accounts and machines from the local gateway (`/api/cloud/machines`).
pub async fn fetch_cloud_machines(
    tickets: &Arc<TicketBridge>,
    refresh_account: Option<&str>,
) -> Result<Value, String> {
    let hermes_bin = find_hermes_binary().map_err(|e| e.to_string())?;
    let home = hermes_host::hermes_home(Some("default"));
    let (ep, _) = ensure_local_gateway(&hermes_bin, &home, Some("default"))
        .await
        .map_err(|e| format!("Local gateway required for Hermes Cloud: {e}"))?;
    let http = GatewayHttpClient::new(tickets.clone());
    if let Some(acct) = refresh_account.map(str::trim).filter(|s| !s.is_empty()) {
        http.post_json(
            &ep,
            None,
            "/api/cloud/machines/refresh",
            json!({ "accountId": acct }),
        )
        .await
        .map_err(|e| format!("Could not refresh Cloud machines: {e}"))
    } else {
        http.get_json(&ep, None, "/api/cloud/machines")
            .await
            .map_err(|e| format!("Could not load Cloud machines: {e}"))
    }
}

/// Request the local gateway to wake/start a Hermes Cloud machine.
pub async fn start_cloud_machine(
    tickets: &Arc<TicketBridge>,
    account_id: &str,
    machine_id: &str,
) -> Result<Value, String> {
    let hermes_bin = find_hermes_binary().map_err(|e| e.to_string())?;
    let home = hermes_host::hermes_home(Some("default"));
    let (ep, _) = ensure_local_gateway(&hermes_bin, &home, Some("default"))
        .await
        .map_err(|e| format!("Local gateway required for Hermes Cloud: {e}"))?;
    let http = GatewayHttpClient::new(tickets.clone());
    let path = format!(
        "/api/cloud/agents/{}/start?account={}",
        encode_uri_component(machine_id),
        encode_uri_component(account_id)
    );
    http.post_json(&ep, None, &path, json!({}))
        .await
        .map_err(|e| format!("Could not start Cloud machine: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_ws_url_with_query_param_handles_schemes_paths_and_encoding() {
        assert_eq!(
            build_ws_url_with_query_param("https://gateway.example.com/", "ticket", "a+b/c=1")
                .unwrap(),
            "wss://gateway.example.com/api/ws?ticket=a%2Bb%2Fc%3D1"
        );
        assert_eq!(
            build_ws_url_with_query_param("http://127.0.0.1:9120", "ticket", "tok_1").unwrap(),
            "ws://127.0.0.1:9120/api/ws?ticket=tok_1"
        );
        assert_eq!(
            build_ws_url_with_query_param("https://proxy.example/hermes/", "ticket", "t1").unwrap(),
            "wss://proxy.example/hermes/api/ws?ticket=t1"
        );
        assert_eq!(
            build_ws_url_with_query_param("wss://gw.example/api/ws", "ticket", "t2").unwrap(),
            "wss://gw.example/api/ws?ticket=t2"
        );
        assert!(build_ws_url_with_query_param("ftp://bad.example", "ticket", "t").is_err());
    }

    #[test]
    fn token_needs_refresh_respects_skew_and_missing_expiry() {
        assert!(token_needs_refresh(0, 1_000));
        assert!(token_needs_refresh(-1, 1_000));
        assert!(token_needs_refresh(1_059, 1_000));
        assert!(token_needs_refresh(1_060, 1_000));
        assert!(!token_needs_refresh(1_061, 1_000));
        assert!(!token_needs_refresh(2_000, 1_000));
    }

    #[test]
    fn token_store_roundtrip_preserves_other_entries_and_keys() {
        let dir = std::env::temp_dir().join(format!("tinklight-tok-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(TOKENS_FILENAME);

        let initial = json!({
            "version": 1,
            "revision": 4,
            "unbound": { "https://other.test": { "accessToken": "keep" } },
            "tokens": {
                "other-conn": {
                    "accessToken": "other-at",
                    "refreshToken": "other-rt",
                    "expiresAt": 9999999999i64,
                    "provider": "nous",
                    "userId": "u1",
                    "baseUrl": "https://other.example"
                }
            }
        });
        fs::write(&path, serde_json::to_string_pretty(&initial).unwrap()).unwrap();

        let updated = StoredTokenSet {
            access_token: "new-at".to_string(),
            refresh_token: "new-rt".to_string(),
            expires_at: 1_900_000_000,
            provider: "nous".to_string(),
            user_id: "u2".to_string(),
            login_id: Some("native:123".to_string()),
            base_url: "https://gateway.example.com".to_string(),
        };
        write_stored_token_to_path(&path, "leviathan", &updated).unwrap();

        let read_back = read_stored_token_from_path(
            &path,
            "leviathan",
            "https://gateway.example.com/",
        )
        .unwrap();
        assert_eq!(read_back, updated);

        // Wrong baseUrl must not match.
        assert!(read_stored_token_from_path(&path, "leviathan", "https://evil.example").is_none());

        let doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(doc["revision"], 5);
        assert_eq!(doc["unbound"]["https://other.test"]["accessToken"], "keep");
        assert_eq!(doc["tokens"]["other-conn"]["accessToken"], "other-at");
        assert_eq!(doc["tokens"]["leviathan"]["loginId"], "native:123");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pkce_pair_and_authorize_url_and_callback_parse() {
        use sha2::{Digest, Sha256};

        let (verifier, challenge) = generate_pkce_pair();
        assert!(!verifier.is_empty());
        assert!(!verifier.contains('='));
        assert!(!verifier.contains('+'));
        assert!(!verifier.contains('/'));
        assert_eq!(challenge, b64url_no_pad(&Sha256::digest(verifier.as_bytes())));

        let url = build_native_authorize_url(
            "https://gateway.example.com/",
            "chal_1",
            "http://127.0.0.1:41234/callback",
            "st_1",
        );
        assert!(url.starts_with("https://gateway.example.com/auth/native/authorize?"));
        assert!(url.contains("code_challenge=chal_1"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A41234%2Fcallback"));
        assert!(url.contains("state=st_1"));

        let (code, state, err, desc) =
            parse_callback_request_line("GET /callback?code=abc123&state=st_1 HTTP/1.1\r\n")
                .unwrap();
        assert_eq!(code.as_deref(), Some("abc123"));
        assert_eq!(state.as_deref(), Some("st_1"));
        assert!(err.is_none());
        assert!(desc.is_none());
    }

    #[test]
    fn non_shared_oauth_connection_resolves_and_signs_out_token_by_id() {
        let dir = std::env::temp_dir().join(format!(
            "tinklight-oauth-id-test-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(TOKENS_FILENAME);
        let conn = SavedConnection {
            id: "remote-custom-1".to_string(),
            label: "Homelab".to_string(),
            kind: crate::connections::ConnectionKind::RemoteUrl,
            ws_url: Some("wss://homelab.example/api/ws".to_string()),
            api_origin: Some("https://homelab.example".to_string()),
            auth_mode: Some("oauth".to_string()),
            ..SavedConnection::local_default()
        };
        let other = SavedConnection {
            id: "remote-other".to_string(),
            label: "Other".to_string(),
            kind: crate::connections::ConnectionKind::RemoteUrl,
            ws_url: Some("wss://other.example/api/ws".to_string()),
            api_origin: Some("https://other.example".to_string()),
            auth_mode: Some("oauth".to_string()),
            ..SavedConnection::local_default()
        };
        let now = now_unix_secs();
        let set = StoredTokenSet {
            access_token: "tok-a".to_string(),
            refresh_token: "ref-a".to_string(),
            expires_at: now + 3600,
            provider: "nous".to_string(),
            user_id: "u1".to_string(),
            login_id: None,
            base_url: "https://homelab.example".to_string(),
        };
        write_stored_token_to_path(&path, &conn.id, &set).unwrap();
        write_stored_token_to_path(
            &path,
            &other.id,
            &StoredTokenSet {
                base_url: "https://other.example".to_string(),
                ..set.clone()
            },
        )
        .unwrap();

        assert!(matches!(
            inspect_connection_auth_status_at(&conn, false, &path),
            RemoteAuthStatus::OAuthSignedIn { .. }
        ));
        sign_out_remote_gateway_at(&conn, &path).unwrap();
        assert_eq!(
            inspect_connection_auth_status_at(&conn, false, &path),
            RemoteAuthStatus::OAuthNeedsSignIn
        );
        // Other connection token is preserved.
        assert!(matches!(
            inspect_connection_auth_status_at(&other, false, &path),
            RemoteAuthStatus::OAuthSignedIn { .. }
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn inspect_connection_auth_status_classifies_all_modes() {
        let dir = std::env::temp_dir().join(format!(
            "tinklight-auth-status-test-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(TOKENS_FILENAME);

        assert_eq!(
            inspect_connection_auth_status_at(&SavedConnection::local_default(), false, &path),
            RemoteAuthStatus::Local
        );

        let ssh = SavedConnection {
            kind: crate::connections::ConnectionKind::Ssh,
            ssh_host: Some("arch.local".to_string()),
            ..SavedConnection::local_default()
        };
        assert_eq!(
            inspect_connection_auth_status_at(&ssh, false, &path),
            RemoteAuthStatus::Ssh
        );

        let cloud = SavedConnection {
            kind: crate::connections::ConnectionKind::RemoteUrl,
            api_origin: Some("https://agent.nous.example".to_string()),
            cloud_account_id: Some("acct".to_string()),
            cloud_machine_id: Some("mach".to_string()),
            auth_mode: Some("oauth".to_string()),
            ..SavedConnection::local_default()
        };
        assert_eq!(
            inspect_connection_auth_status_at(&cloud, false, &path),
            RemoteAuthStatus::CloudManaged
        );

        let tok_conn = SavedConnection {
            id: "remote-tok".to_string(),
            kind: crate::connections::ConnectionKind::RemoteUrl,
            ws_url: Some("wss://box.example/api/ws".to_string()),
            ..SavedConnection::local_default()
        };
        assert_eq!(
            inspect_connection_auth_status_at(&tok_conn, true, &path),
            RemoteAuthStatus::TokenSaved
        );
        assert_eq!(
            inspect_connection_auth_status_at(&tok_conn, false, &path),
            RemoteAuthStatus::NoToken
        );

        let oauth_ref = SavedConnection {
            id: "remote-ref".to_string(),
            kind: crate::connections::ConnectionKind::RemoteUrl,
            api_origin: Some("https://ref.example".to_string()),
            auth_mode: Some("oauth".to_string()),
            ..SavedConnection::local_default()
        };
        write_stored_token_to_path(
            &path,
            &oauth_ref.id,
            &StoredTokenSet {
                access_token: "expired".to_string(),
                refresh_token: "valid-refresh".to_string(),
                expires_at: 100,
                provider: "github".to_string(),
                user_id: "u".to_string(),
                login_id: None,
                base_url: "https://ref.example".to_string(),
            },
        )
        .unwrap();
        assert_eq!(
            inspect_connection_auth_status_at(&oauth_ref, false, &path),
            RemoteAuthStatus::OAuthRefreshable {
                provider: "github".to_string()
            }
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn oauth_keyring_failure_only_writes_file_when_allowed_or_shared() {
        let dir = std::env::temp_dir().join(format!("tl-oauth-store-{}", std::process::id()));
        let path = dir.join(TOKENS_FILENAME);
        let set = StoredTokenSet {
            access_token: "synthetic-access".into(),
            refresh_token: "synthetic-refresh".into(),
            expires_at: 0,
            provider: String::new(),
            user_id: String::new(),
            login_id: None,
            base_url: String::new(),
        };
        let mut conn = SavedConnection {
            id: "remote-synthetic".into(),
            ..SavedConnection::local_default()
        };
        conn.shared_id = None;
        let fail = |_: &str, _: &str| Err("synthetic keyring failure".to_string());

        assert!(write_oauth_token_with(&conn, &path, "id", &set, false, fail).is_err());
        assert!(!path.exists());

        assert!(write_oauth_token_with(&conn, &path, "id", &set, true, fail).is_ok());
        assert!(path.exists());
        fs::remove_file(&path).unwrap();

        conn.shared_id = Some("synthetic-shared".into());
        assert!(write_oauth_token_with(&conn, &path, "id", &set, false, fail).is_ok());
        assert!(path.exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
