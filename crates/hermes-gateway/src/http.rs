use std::sync::Arc;

use hermes_protocol::GatewayEndpoint;
use reqwest::{Client, Method};
use serde_json::Value;

use crate::tickets::{TicketBridge, TicketError, native_grant_purpose, routed_endpoint};

#[derive(Debug, thiserror::Error)]
pub enum GatewayHttpError {
    #[error("ticket error: {0}")]
    Ticket(#[from] TicketError),
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("gateway returned status {status}: {body}")]
    Status { status: u16, body: String },
}

pub struct GatewayHttpClient {
    http: Client,
    tickets: Arc<TicketBridge>,
}

impl GatewayHttpClient {
    pub fn new(tickets: Arc<TicketBridge>) -> Self {
        Self {
            http: Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .unwrap_or_default(),
            tickets,
        }
    }

    pub async fn request_json(
        &self,
        endpoint: &GatewayEndpoint,
        profile: Option<&str>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, GatewayHttpError> {
        let mut url = format!("{}{}", endpoint.api_origin.trim_end_matches('/'), path);
        if let Some(p) = profile.filter(|s| !s.is_empty())
            && !url.contains("profile=")
        {
            let sep = if url.contains('?') { '&' } else { '?' };
            url.push_str(&format!("{sep}profile={p}"));
        }
        let routed = routed_endpoint(endpoint, profile.unwrap_or("default"))?;
        let purpose = native_grant_purpose(path, method.as_str());
        let ticket = self.tickets.mint(&routed, purpose).await?;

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
}
