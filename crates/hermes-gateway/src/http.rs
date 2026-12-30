use std::sync::Arc;

use hermes_protocol::GatewayEndpoint;
use reqwest::{Client, Method};
use serde_json::Value;
use tokio::sync::RwLock;

use crate::connections::SavedConnection;
use crate::tickets::{TicketBridge, TicketError, native_grant_purpose};

#[derive(Debug, thiserror::Error)]
pub enum GatewayHttpError {
    #[error("ticket error: {0}")]
    Ticket(#[from] TicketError),
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("gateway returned status {status}: {body}")]
    Status { status: u16, body: String },
}

/// Percent-encode a single URI component (leaves `A-Za-z0-9-_.~` unescaped).
pub fn encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub struct GatewayHttpClient {
    http: Client,
    tickets: Arc<TicketBridge>,
    remote_conn: RwLock<Option<(SavedConnection, Option<String>)>>,
}

impl GatewayHttpClient {
    pub fn new(tickets: Arc<TicketBridge>) -> Self {
        Self {
            http: Client::builder()
                .timeout(std::time::Duration::from_secs(50))
                .build()
                .unwrap_or_default(),
            tickets,
            remote_conn: RwLock::new(None),
        }
    }

    pub async fn set_remote_connection(&self, conn: Option<(SavedConnection, Option<String>)>) {
        *self.remote_conn.write().await = conn;
    }

    pub async fn request_json(
        &self,
        endpoint: &GatewayEndpoint,
        profile: Option<&str>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, GatewayHttpError> {
        if endpoint.transport.as_deref() == Some("remote") {
            let remote = self.remote_conn.read().await.clone().ok_or_else(|| {
                GatewayHttpError::Ticket(TicketError::Failed(
                    "No active remote connection".to_string(),
                ))
            })?;
            let (conn, manual_bearer) = remote;
            let (base_url, headers, bearer_used) = Box::pin(
                crate::remote_auth::resolve_remote_http_headers(
                    &conn,
                    manual_bearer.as_deref(),
                    &self.tickets,
                    None,
                ),
            )
            .await
            .map_err(|e| GatewayHttpError::Ticket(TicketError::Failed(e)))?;

            let mut url = format!("{}{}", base_url.trim_end_matches('/'), path);
            if let Some(p) = profile.filter(|s| !s.is_empty())
                && !url.contains("profile=")
            {
                let sep = if url.contains('?') { '&' } else { '?' };
                url.push_str(&format!("{sep}profile={}", encode_uri_component(p)));
            }

            let mut req = self.http.request(method.clone(), &url).headers(headers);
            if let Some(ref b) = body {
                req = req.json(b);
            }
            let mut resp = req.send().await?;

            if resp.status().as_u16() == 401
                && let Some(ref rejected) = bearer_used
            {
                let (retry_base, retry_headers, _) = Box::pin(
                    crate::remote_auth::resolve_remote_http_headers(
                        &conn,
                        manual_bearer.as_deref(),
                        &self.tickets,
                        Some(rejected),
                    ),
                )
                .await
                .map_err(|e| GatewayHttpError::Ticket(TicketError::Failed(e)))?;
                let mut retry_url = format!("{}{}", retry_base.trim_end_matches('/'), path);
                if let Some(p) = profile.filter(|s| !s.is_empty())
                    && !retry_url.contains("profile=")
                {
                    let sep = if retry_url.contains('?') { '&' } else { '?' };
                    retry_url.push_str(&format!("{sep}profile={}", encode_uri_component(p)));
                }
                let mut retry_req = self.http.request(method, &retry_url).headers(retry_headers);
                if let Some(ref b) = body {
                    retry_req = retry_req.json(b);
                }
                resp = retry_req.send().await?;
            }

            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(GatewayHttpError::Status {
                    status: status.as_u16(),
                    body: text,
                });
            }
            return Ok(serde_json::from_str(&text).unwrap_or(Value::Null));
        }

        let mut url = format!("{}{}", endpoint.api_origin.trim_end_matches('/'), path);
        if let Some(p) = profile.filter(|s| !s.is_empty())
            && !url.contains("profile=")
        {
            let sep = if url.contains('?') { '&' } else { '?' };
            url.push_str(&format!("{sep}profile={}", encode_uri_component(p)));
        }
        let purpose = native_grant_purpose(path, method.as_str());
        let ticket = self
            .tickets
            .mint_for_profile(endpoint, profile, purpose)
            .await?;

        let mut req = self
            .http
            .request(method, &url)
            .header("X-Hermes-Gateway-Ticket", ticket.expose());
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(GatewayHttpError::Status {
                status: status.as_u16(),
                body: text,
            });
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    pub async fn get_bytes(
        &self,
        endpoint: &GatewayEndpoint,
        profile: Option<&str>,
        path: &str,
        max_bytes: usize,
    ) -> Result<(Vec<u8>, Option<String>), GatewayHttpError> {
        let mut resp = if endpoint.transport.as_deref() == Some("remote") {
            let remote = self.remote_conn.read().await.clone().ok_or_else(|| {
                GatewayHttpError::Ticket(TicketError::Failed(
                    "No active remote connection".to_string(),
                ))
            })?;
            let (conn, manual_bearer) = remote;
            let (base_url, headers, bearer_used) = Box::pin(
                crate::remote_auth::resolve_remote_http_headers(
                    &conn,
                    manual_bearer.as_deref(),
                    &self.tickets,
                    None,
                ),
            )
            .await
            .map_err(|e| GatewayHttpError::Ticket(TicketError::Failed(e)))?;

            let mut url = format!("{}{}", base_url.trim_end_matches('/'), path);
            if let Some(p) = profile.filter(|s| !s.is_empty())
                && !url.contains("profile=")
            {
                let sep = if url.contains('?') { '&' } else { '?' };
                url.push_str(&format!("{sep}profile={}", encode_uri_component(p)));
            }
            let mut r = self.http.request(Method::GET, &url).headers(headers).send().await?;
            if r.status().as_u16() == 401
                && let Some(ref rejected) = bearer_used
            {
                let (retry_base, retry_headers, _) = Box::pin(
                    crate::remote_auth::resolve_remote_http_headers(
                        &conn,
                        manual_bearer.as_deref(),
                        &self.tickets,
                        Some(rejected),
                    ),
                )
                .await
                .map_err(|e| GatewayHttpError::Ticket(TicketError::Failed(e)))?;
                let mut retry_url = format!("{}{}", retry_base.trim_end_matches('/'), path);
                if let Some(p) = profile.filter(|s| !s.is_empty())
                    && !retry_url.contains("profile=")
                {
                    let sep = if retry_url.contains('?') { '&' } else { '?' };
                    retry_url.push_str(&format!("{sep}profile={}", encode_uri_component(p)));
                }
                r = self
                    .http
                    .request(Method::GET, &retry_url)
                    .headers(retry_headers)
                    .send()
                    .await?;
            }
            r
        } else {
            let mut url = format!("{}{}", endpoint.api_origin.trim_end_matches('/'), path);
            if let Some(p) = profile.filter(|s| !s.is_empty())
                && !url.contains("profile=")
            {
                let sep = if url.contains('?') { '&' } else { '?' };
                url.push_str(&format!("{sep}profile={}", encode_uri_component(p)));
            }
            let purpose = native_grant_purpose(path, Method::GET.as_str());
            let ticket = self
                .tickets
                .mint_for_profile(endpoint, profile, purpose)
                .await?;
            self.http
                .request(Method::GET, &url)
                .header("X-Hermes-Gateway-Ticket", ticket.expose())
                .send()
                .await?
        };

        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(GatewayHttpError::Status {
                status: status.as_u16(),
                body: text,
            });
        }
        let mime = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(';').next())
            .map(|s| s.trim().to_ascii_lowercase());
        if let Some(len) = resp.content_length()
            && len > max_bytes as u64
        {
            return Err(GatewayHttpError::Status {
                status: 413,
                body: format!("file exceeds {max_bytes} byte limit"),
            });
        }
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await? {
            if body.len().saturating_add(chunk.len()) > max_bytes {
                return Err(GatewayHttpError::Status {
                    status: 413,
                    body: format!("file exceeds {max_bytes} byte limit"),
                });
            }
            body.extend_from_slice(&chunk);
        }
        Ok((body, mime))
    }

    pub async fn get_json(
        &self,
        endpoint: &GatewayEndpoint,
        profile: Option<&str>,
        path: &str,
    ) -> Result<Value, GatewayHttpError> {
        self.request_json(endpoint, profile, Method::GET, path, None)
            .await
    }

    pub async fn post_json(
        &self,
        endpoint: &GatewayEndpoint,
        profile: Option<&str>,
        path: &str,
        body: Value,
    ) -> Result<Value, GatewayHttpError> {
        self.request_json(endpoint, profile, Method::POST, path, Some(body))
            .await
    }

    pub async fn put_json(
        &self,
        endpoint: &GatewayEndpoint,
        profile: Option<&str>,
        path: &str,
        body: Value,
    ) -> Result<Value, GatewayHttpError> {
        self.request_json(endpoint, profile, Method::PUT, path, Some(body))
            .await
    }

    pub async fn patch_json(
        &self,
        endpoint: &GatewayEndpoint,
        profile: Option<&str>,
        path: &str,
        body: Value,
    ) -> Result<Value, GatewayHttpError> {
        self.request_json(endpoint, profile, Method::PATCH, path, Some(body))
            .await
    }

    pub async fn delete_json(
        &self,
        endpoint: &GatewayEndpoint,
        profile: Option<&str>,
        path: &str,
    ) -> Result<Value, GatewayHttpError> {
        self.request_json(endpoint, profile, Method::DELETE, path, None)
            .await
    }

    pub async fn delete_json_body(
        &self,
        endpoint: &GatewayEndpoint,
        profile: Option<&str>,
        path: &str,
        body: Value,
    ) -> Result<Value, GatewayHttpError> {
        self.request_json(endpoint, profile, Method::DELETE, path, Some(body))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tickets::TicketPurpose;

    #[test]
    fn encode_uri_component_and_query_stripping() {
        assert_eq!(
            encode_uri_component("foo/bar baz+1?x=2"),
            "foo%2Fbar%20baz%2B1%3Fx%3D2"
        );
        assert_eq!(encode_uri_component("safe_id-1.0~a"), "safe_id-1.0~a");
        assert_eq!(
            native_grant_purpose("/api/profiles?foo=1", "POST"),
            TicketPurpose::NativeProfileCreate
        );
        assert_eq!(
            native_grant_purpose("/api/profiles/alice?x=y", "PATCH"),
            TicketPurpose::NativeProfileRegistry
        );
    }
}
