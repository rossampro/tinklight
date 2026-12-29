mod chat;
mod media;
mod ops;
mod pages;
mod usage;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use hermes_gateway::{GatewayHttpClient, GatewayWsClient};
use hermes_host::Win32TrayHost;
use hermes_protocol::GatewayEndpoint;
use hermes_ui::{AppCommand, GatewayUiUpdate};
use tokio::sync::mpsc;

pub(crate) use chat::{fetch_projects, fetch_sessions, fetch_subagents};
pub(crate) use pages::{fetch_groups, refresh_cron};

pub(super) struct RpcCtx<'a> {
    pub(super) client: &'a GatewayWsClient,
    pub(super) http_client: &'a Arc<GatewayHttpClient>,
    pub(super) img_http: &'a Option<reqwest::Client>,
    pub(super) active_endpoint: &'a Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>>,
    pub(super) ui_tx: &'a mpsc::UnboundedSender<GatewayUiUpdate>,
    pub(super) tray_slot: &'a Arc<OnceLock<Arc<Win32TrayHost>>>,
}

pub(crate) async fn dispatch_rpc_command(
    cmd: AppCommand,
    client: &GatewayWsClient,
    http_client: &Arc<GatewayHttpClient>,
    img_http: &Option<reqwest::Client>,
    active_endpoint: &Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>>,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
    tray_slot: &Arc<OnceLock<Arc<Win32TrayHost>>>,
) {
    let ctx = RpcCtx {
        client,
        http_client,
        img_http,
        active_endpoint,
        ui_tx,
        tray_slot,
    };
    if let Some(cmd) = chat::try_dispatch(cmd, &ctx).await
        && let Some(cmd) = pages::try_dispatch(cmd, &ctx).await
        && let Some(cmd) = ops::try_dispatch(cmd, &ctx).await
        && let Some(cmd) = usage::try_dispatch(cmd, &ctx).await
    {
        media::dispatch(cmd, &ctx).await;
    }
}

pub(super) fn uuid_like_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("rs-{nanos}-{seq}")
}
