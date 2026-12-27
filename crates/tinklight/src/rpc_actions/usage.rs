use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use chrono::{DateTime, Local, TimeZone, Utc};
use hermes_ui::{
    AppCommand, GatewayUiUpdate, ProviderUsageCard, ProviderUsageStatus, UsageWindowRow,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::RpcCtx;

const CODEX_DEFAULT_BASE_URL: &str = "https://chatgpt.com/backend-api/codex";
const ANTHROPIC_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const OPENROUTER_API_BASE: &str = "https://openrouter.ai/api/v1";

static USAGE_HTTP_CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
static FETCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn shared_http_client() -> Option<&'static reqwest::Client> {
    USAGE_HTTP_CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(12))
                .connect_timeout(Duration::from_secs(5))
                .pool_idle_timeout(Duration::from_secs(90))
                .build()
                .ok()
        })
        .as_ref()
}

enum UsagePiece {
    DirectCard(Box<ProviderUsageCard>),
    ModelOptions(Option<Value>),
    Analytics(Option<Value>),
}

fn assemble_cards(
    direct_cards: &[ProviderUsageCard],
    model_opts: Option<&Value>,
    analytics: Option<&Value>,
    now: DateTime<Utc>,
    checked_at: &str,
) -> Vec<ProviderUsageCard> {
    let mut cards: Vec<ProviderUsageCard> = direct_cards.to_vec();

    // Fallback/supplement from gateway model.options cached usage (e.g. remote gateways).
    if let Some(providers) = model_opts
        .and_then(|v| v.get("providers"))
        .and_then(Value::as_array)
    {
        for prov in providers {
            let Some(slug) = prov.get("slug").and_then(Value::as_str) else {
                continue;
            };
            let norm = normalize_provider_slug(slug);
            if cards.iter().any(|c| c.provider_id == norm) {
                continue;
            }
            if let Some(mut fallback) = parse_gateway_model_option_usage(prov, now) {
                fallback.checked_at = Some(checked_at.to_string());
                cards.push(fallback);
            }
        }
    }

    // Merge local analytics token/cost/session stats into matching cards.
    merge_local_analytics(&mut cards, analytics, checked_at);

    // Sort consistently: ChatGPT/Codex, Claude/Anthropic, Nous, OpenRouter, then alpha.
    cards.sort_by(|a, b| {
        provider_sort_rank(&a.provider_id)
            .cmp(&provider_sort_rank(&b.provider_id))
            .then_with(|| a.display_name.cmp(&b.display_name))
    });

    cards
}

pub(super) async fn try_dispatch(cmd: AppCommand, ctx: &RpcCtx<'_>) -> Option<AppCommand> {
    match cmd {
        AppCommand::FetchProviderUsage { profile, days } => {
            let cl = ctx.client.clone();
            let http = ctx.http_client.clone();
            let ep_slot = ctx.active_endpoint.clone();
            let tx = ctx.ui_tx.clone();
            let my_seq = FETCH_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
            tokio::spawn(async move {
                let checked_at = Local::now().format("%H:%M:%S").to_string();
                let now = Utc::now();

                // Read local auth stores strictly read-only on a blocking thread.
                let prof_for_creds = profile.clone();
                let creds = tokio::task::spawn_blocking(move || {
                    discover_local_credentials(&prof_for_creds, now)
                })
                .await
                .unwrap_or_default();

                if FETCH_SEQ.load(Ordering::Relaxed) != my_seq {
                    return;
                }

                let ep = ep_slot.lock().await.clone();
                let (piece_tx, mut piece_rx) = mpsc::unbounded_channel::<UsagePiece>();

                // Spawn all 6 independent probes concurrently so fast providers render immediately.
                if let (Some(rc), Some(c)) = (shared_http_client(), creds.codex) {
                    let ptx = piece_tx.clone();
                    let ts = checked_at.clone();
                    tokio::spawn(async move {
                        let card = probe_codex(rc, &c, now, &ts).await;
                        let _ = ptx.send(UsagePiece::DirectCard(Box::new(card)));
                    });
                }

                if let (Some(rc), Some(c)) = (shared_http_client(), creds.anthropic) {
                    let ptx = piece_tx.clone();
                    let ts = checked_at.clone();
                    tokio::spawn(async move {
                        let card = probe_anthropic(rc, &c, now, &ts).await;
                        let _ = ptx.send(UsagePiece::DirectCard(Box::new(card)));
                    });
                }

                if let (Some(rc), Some(c)) = (shared_http_client(), creds.openrouter) {
                    let ptx = piece_tx.clone();
                    let ts = checked_at.clone();
                    tokio::spawn(async move {
                        let card = probe_openrouter(rc, &c, &ts).await;
                        let _ = ptx.send(UsagePiece::DirectCard(Box::new(card)));
                    });
                }

                {
                    let ptx = piece_tx.clone();
                    let cl_nous = cl.clone();
                    let nous_reqs = creds.nous_requests;
                    let nous_cd = creds.nous_cooldown;
                    let ts = checked_at.clone();
                    tokio::spawn(async move {
                        let (billing, free_tier) = tokio::join!(
                            cl_nous.call_raw("billing.state", json!({}), 10_000),
                            cl_nous.call_raw("free_tier.status", json!({}), 10_000),
                        );
                        if let Some(c) = parse_nous_billing_card(
                            billing.ok().as_ref(),
                            free_tier.ok().as_ref(),
                            nous_reqs,
                            nous_cd,
                            now,
                            &ts,
                        ) {
                            let _ = ptx.send(UsagePiece::DirectCard(Box::new(c)));
                        }
                    });
                }

                {
                    let ptx = piece_tx.clone();
                    let cl_opts = cl.clone();
                    let prof = profile.clone();
                    tokio::spawn(async move {
                        let opts = cl_opts
                            .call_raw(
                                "model.options",
                                json!({ "profile": prof, "refresh": false }),
                                8_000,
                            )
                            .await
                            .ok();
                        let _ = ptx.send(UsagePiece::ModelOptions(opts));
                    });
                }

                {
                    let ptx = piece_tx.clone();
                    let prof = profile.clone();
                    tokio::spawn(async move {
                        let analytics = if let Some(ep) = ep.as_ref() {
                            http.get_json(
                                ep,
                                Some(&prof),
                                &format!("/api/analytics/usage?days={days}"),
                            )
                            .await
                            .ok()
                        } else {
                            None
                        };
                        let _ = ptx.send(UsagePiece::Analytics(analytics));
                    });
                }

                // Drop original sender so piece_rx closes once all spawned probes finish.
                drop(piece_tx);

                let mut direct_cards: Vec<ProviderUsageCard> = Vec::new();
                let mut model_opts: Option<Value> = None;
                let mut analytics: Option<Value> = None;

                while let Some(piece) = piece_rx.recv().await {
                    if FETCH_SEQ.load(Ordering::Relaxed) != my_seq {
                        return;
                    }
                    match piece {
                        UsagePiece::DirectCard(card) => {
                            direct_cards.retain(|c| c.provider_id != card.provider_id);
                            direct_cards.push(*card);
                        }
                        UsagePiece::ModelOptions(v) => model_opts = v,
                        UsagePiece::Analytics(v) => analytics = v,
                    }
                    let cards = assemble_cards(
                        &direct_cards,
                        model_opts.as_ref(),
                        analytics.as_ref(),
                        now,
                        &checked_at,
                    );
                    if !cards.is_empty() {
                        let now_ts = Local::now().format("%H:%M:%S").to_string();
                        let _ = tx.send(GatewayUiUpdate::ProviderUsageLoaded {
                            cards,
                            checked_at: now_ts,
                            notice: None,
                            done: false,
                        });
                    }
                }

                if FETCH_SEQ.load(Ordering::Relaxed) != my_seq {
                    return;
                }

                let final_ts = Local::now().format("%H:%M:%S").to_string();
                let cards = assemble_cards(
                    &direct_cards,
                    model_opts.as_ref(),
                    analytics.as_ref(),
                    now,
                    &checked_at,
                );
                let notice = if cards.is_empty() {
                    Some("No attached provider usage credentials or analytics found.".to_string())
                } else {
                    None
                };
                let _ = tx.send(GatewayUiUpdate::ProviderUsageLoaded {
                    cards,
                    checked_at: final_ts,
                    notice,
                    done: true,
                });
            });
            None
        }
        AppCommand::RedeemCodexReset { profile, force } => {
            let tx = ctx.ui_tx.clone();
            tokio::spawn(async move {
                let now = Utc::now();
                let prof = profile.clone();
                let creds = tokio::task::spawn_blocking(move || {
                    discover_local_credentials(&prof, now)
                })
                .await
                .unwrap_or_default();
                let Some(cred) = creds.codex else {
                    let _ = tx.send(GatewayUiUpdate::ProviderUsageNotice(
                        "No Codex OAuth credentials found in auth.json.".to_string(),
                    ));
                    return;
                };
                let Some(rc) = shared_http_client() else {
                    let _ = tx.send(GatewayUiUpdate::ProviderUsageNotice(
                        "HTTP client unavailable.".to_string(),
                    ));
                    return;
                };
                let claims = decode_codex_jwt_claims(&cred.access_token);
                let usage_url = codex_usage_url(cred.base_url.as_deref());
                let consume_url = codex_consume_url(cred.base_url.as_deref());
                let acct_id = cred
                    .account_id
                    .as_deref()
                    .or(claims.account_id.as_deref());

                let mut get_req = rc
                    .get(&usage_url)
                    .bearer_auth(&cred.access_token)
                    .header("Accept", "application/json")
                    .header("User-Agent", "codex-cli");
                if let Some(aid) = acct_id {
                    get_req = get_req.header("ChatGPT-Account-ID", aid);
                }
                if let Some(res) = claims.residency.as_deref() {
                    get_req = get_req.header("x-openai-internal-codex-residency", res);
                }

                let payload = match get_req.send().await {
                    Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
                        Ok(v) => v,
                        Err(_) => {
                            let _ = tx.send(GatewayUiUpdate::ProviderUsageNotice(
                                "Invalid JSON from Codex usage API.".to_string(),
                            ));
                            return;
                        }
                    },
                    Ok(resp) => {
                        let _ = tx.send(GatewayUiUpdate::ProviderUsageNotice(format!(
                            "Could not check reset eligibility (HTTP {}).",
                            resp.status().as_u16()
                        )));
                        return;
                    }
                    Err(_) => {
                        let _ = tx.send(GatewayUiUpdate::ProviderUsageNotice(
                            "Could not reach Codex usage endpoint.".to_string(),
                        ));
                        return;
                    }
                };

                let available = payload
                    .get("rate_limit_reset_credits")
                    .and_then(|r| r.get("available_count"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                if available <= 0 {
                    let _ = tx.send(GatewayUiUpdate::ProviderUsageNotice(
                        "No banked reset credits on this account.".to_string(),
                    ));
                    return;
                }

                let worst_used = payload
                    .get("rate_limit")
                    .into_iter()
                    .flat_map(|rl| {
                        ["primary_window", "secondary_window"]
                            .into_iter()
                            .filter_map(move |k| {
                                rl.get(k)
                                    .and_then(|w| w.get("used_percent"))
                                    .and_then(Value::as_f64)
                            })
                    })
                    .reduce(f64::max)
                    .unwrap_or(0.0);

                if !force && worst_used < 100.0 {
                    let _ = tx.send(GatewayUiUpdate::ProviderUsageNotice(format!(
                        "Not redeeming: busiest window is only {worst_used:.0}% used ({available} banked reset(s) available). Use `/usage reset --force` to redeem early."
                    )));
                    return;
                }

                let mut post_req = rc
                    .post(&consume_url)
                    .bearer_auth(&cred.access_token)
                    .header("Accept", "application/json")
                    .header("Content-Type", "application/json")
                    .header("User-Agent", "codex-cli")
                    .json(&json!({ "redeem_request_id": uuid::Uuid::new_v4().to_string() }));
                if let Some(aid) = acct_id {
                    post_req = post_req.header("ChatGPT-Account-ID", aid);
                }
                if let Some(res) = claims.residency.as_deref() {
                    post_req = post_req.header("x-openai-internal-codex-residency", res);
                }

                let msg = match post_req.send().await {
                    Ok(resp) if resp.status().is_success() => {
                        let body = resp.json::<Value>().await.unwrap_or(Value::Null);
                        match body
                            .get("code")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_ascii_lowercase()
                            .as_str()
                        {
                            "reset" => format!(
                                "Reset redeemed! {} banked reset(s) remaining.",
                                (available - 1).max(0)
                            ),
                            "nothing_to_reset" => {
                                "Backend reports nothing to reset — credit was not spent.".to_string()
                            }
                            "no_credit" => {
                                "No available reset credit on this account.".to_string()
                            }
                            "already_redeemed" => {
                                "Redemption already processed — no extra credit spent.".to_string()
                            }
                            _ => "Unexpected reply from Codex reset endpoint.".to_string(),
                        }
                    }
                    Ok(resp) => format!("Reset redemption failed (HTTP {}).", resp.status().as_u16()),
                    Err(_) => "Could not reach Codex reset endpoint.".to_string(),
                };
                let _ = tx.send(GatewayUiUpdate::ProviderUsageNotice(msg));
            });
            None
        }
        other => Some(other),
    }
}

fn provider_sort_rank(id: &str) -> u8 {
    match id {
        "openai-codex" => 0,
        "anthropic" => 1,
        "nous" => 2,
        "openrouter" => 3,
        _ => 10,
    }
}

fn normalize_provider_slug(slug: &str) -> String {
    let s = slug.trim().to_ascii_lowercase();
    match s.as_str() {
        "codex" | "chatgpt" => "openai-codex".to_string(),
        "claude" => "anthropic".to_string(),
        "nous-portal" | "nousresearch" => "nous".to_string(),
        _ => s,
    }
}

fn display_name_for_provider(id: &str) -> String {
    match id {
        "openai-codex" => "ChatGPT / OpenAI Codex".to_string(),
        "anthropic" => "Claude / Anthropic".to_string(),
        "nous" => "Nous Portal".to_string(),
        "openrouter" => "OpenRouter".to_string(),
        "openai" => "OpenAI".to_string(),
        "gemini" => "Google Gemini".to_string(),
        other => title_case_slug(other),
    }
}

#[derive(Debug, Default)]
struct LocalCredentials {
    codex: Option<CodexCred>,
    anthropic: Option<AnthropicCred>,
    openrouter: Option<OpenRouterCred>,
    nous_requests: Option<u64>,
    nous_cooldown: Option<String>,
}

#[derive(Debug)]
struct CodexCred {
    access_token: String,
    account_id: Option<String>,
    base_url: Option<String>,
    pool_requests: Option<u64>,
    cooldown_note: Option<String>,
}

#[derive(Debug)]
struct AnthropicCred {
    oauth_token: Option<String>,
    has_non_oauth_key: bool,
    auth_source: String,
    pool_requests: Option<u64>,
    cooldown_note: Option<String>,
    expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug)]
struct OpenRouterCred {
    api_key: String,
    pool_requests: Option<u64>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct CodexJwtClaims {
    account_id: Option<String>,
    plan_type: Option<String>,
    residency: Option<String>,
}

fn read_json_file(path: &Path) -> Option<Value> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn discover_local_credentials(profile: &str, now: DateTime<Utc>) -> LocalCredentials {
    let root_store = read_json_file(&hermes_host::hermes_root().join("auth.json"));
    let prof_path = hermes_host::hermes_home(Some(profile)).join("auth.json");
    let prof_store = if prof_path != hermes_host::hermes_root().join("auth.json") {
        read_json_file(&prof_path)
    } else {
        None
    };
    let stores: Vec<&Value> = [prof_store.as_ref(), root_store.as_ref()]
        .into_iter()
        .flatten()
        .collect();

    let mut out = LocalCredentials::default();

    // --- OpenAI Codex / ChatGPT ---
    let mut codex_token: Option<String> = None;
    let mut codex_account_id: Option<String> = None;
    let mut codex_base_url: Option<String> = None;
    let mut codex_requests: u64 = 0;
    let mut codex_saw_pool = false;
    let mut codex_cooldown: Option<String> = None;

    for store in &stores {
        if codex_token.is_none()
            && let Some(prov) = store.get("providers").and_then(|p| p.get("openai-codex"))
        {
            if let Some(tok) = prov
                .get("tokens")
                .and_then(|t| t.get("access_token"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                codex_token = Some(tok.to_string());
                codex_account_id = prov
                    .get("tokens")
                    .and_then(|t| t.get("account_id"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
            }
            if codex_base_url.is_none() {
                codex_base_url = prov
                    .get("base_url")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
            }
        }
        if let Some(pool) = store
            .get("credential_pool")
            .and_then(|p| p.get("openai-codex"))
            .and_then(Value::as_array)
        {
            codex_saw_pool = true;
            for entry in pool {
                if let Some(rc) = entry.get("request_count").and_then(Value::as_u64) {
                    codex_requests = codex_requests.saturating_add(rc);
                }
                let status = entry
                    .get("last_status")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if status != "dead" && codex_token.is_none() {
                    if let Some(tok) = entry
                        .get("access_token")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        codex_token = Some(tok.to_string());
                    }
                    if codex_base_url.is_none() {
                        codex_base_url = entry
                            .get("base_url")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string);
                    }
                }
                if codex_cooldown.is_none() {
                    codex_cooldown = extract_pool_cooldown_note(entry, now);
                }
            }
        }
    }
    if let Some(tok) = codex_token {
        out.codex = Some(CodexCred {
            access_token: tok,
            account_id: codex_account_id,
            base_url: codex_base_url,
            pool_requests: codex_saw_pool.then_some(codex_requests),
            cooldown_note: codex_cooldown,
        });
    }

    // --- Anthropic / Claude ---
    let mut anth_oauth: Option<String> = None;
    let mut anth_has_api_key = false;
    let mut anth_source = "Claude OAuth".to_string();
    let mut anth_requests: u64 = 0;
    let mut anth_saw_pool = false;
    let mut anth_cooldown: Option<String> = None;
    let mut anth_expires: Option<DateTime<Utc>> = None;

    for store in &stores {
        if let Some(pool) = store
            .get("credential_pool")
            .and_then(|p| p.get("anthropic"))
            .and_then(Value::as_array)
        {
            anth_saw_pool = true;
            let mut sorted: Vec<&Value> = pool.iter().collect();
            sorted.sort_by_key(|e| e.get("priority").and_then(Value::as_i64).unwrap_or(100));
            for entry in sorted {
                if let Some(rc) = entry.get("request_count").and_then(Value::as_u64) {
                    anth_requests = anth_requests.saturating_add(rc);
                }
                if anth_cooldown.is_none() {
                    anth_cooldown = extract_pool_cooldown_note(entry, now);
                }
                let status = entry
                    .get("last_status")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if status == "dead" {
                    continue;
                }
                let raw_key = entry
                    .get("access_token")
                    .or_else(|| entry.get("api_key"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if !raw_key.is_empty() && anth_oauth.is_none() {
                    if is_anthropic_oauth_token(raw_key) {
                        anth_oauth = Some(raw_key.to_string());
                        if let Some(src) = entry.get("source").and_then(Value::as_str)
                            && src.contains("claude_code")
                        {
                            anth_source = "Claude Code OAuth".to_string();
                        } else {
                            anth_source = "Claude OAuth".to_string();
                        }
                        if let Some(exp_ms) = entry.get("expires_at_ms").and_then(Value::as_i64) {
                            anth_expires = Utc.timestamp_millis_opt(exp_ms).single();
                        }
                    } else {
                        anth_has_api_key = true;
                    }
                }
            }
        }
        if anth_oauth.is_none()
            && let Some(prov) = store.get("providers").and_then(|p| p.get("anthropic"))
            && let Some(tok) = prov
                .get("access_token")
                .or_else(|| prov.get("tokens").and_then(|t| t.get("access_token")))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            if is_anthropic_oauth_token(tok) {
                anth_oauth = Some(tok.to_string());
                anth_source = "Claude OAuth".to_string();
            } else {
                anth_has_api_key = true;
            }
        }
    }
    // Read-only fallback: ~/.claude/.credentials.json
    if anth_oauth.is_none()
        && let Some(home) = dirs::home_dir()
        && let Some(cc) = read_json_file(&home.join(".claude").join(".credentials.json"))
        && let Some(tok) = cc
            .get("claudeAiOauth")
            .and_then(|o| o.get("accessToken"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| is_anthropic_oauth_token(s))
    {
        anth_oauth = Some(tok.to_string());
        anth_source = "Claude Code OAuth".to_string();
        if let Some(exp_ms) = cc
            .get("claudeAiOauth")
            .and_then(|o| o.get("expiresAt"))
            .and_then(Value::as_i64)
        {
            anth_expires = Utc.timestamp_millis_opt(exp_ms).single();
        }
    }
    if anth_oauth.is_some() || anth_has_api_key || anth_saw_pool {
        out.anthropic = Some(AnthropicCred {
            oauth_token: anth_oauth,
            has_non_oauth_key: anth_has_api_key,
            auth_source: anth_source,
            pool_requests: anth_saw_pool.then_some(anth_requests),
            cooldown_note: anth_cooldown,
            expires_at: anth_expires,
        });
    }

    // --- Nous pool stats ---
    let mut nous_requests: u64 = 0;
    let mut nous_saw_pool = false;
    let mut nous_cooldown: Option<String> = None;
    for store in &stores {
        if let Some(pool) = store
            .get("credential_pool")
            .and_then(|p| p.get("nous"))
            .and_then(Value::as_array)
        {
            nous_saw_pool = true;
            for entry in pool {
                if let Some(rc) = entry.get("request_count").and_then(Value::as_u64) {
                    nous_requests = nous_requests.saturating_add(rc);
                }
                if nous_cooldown.is_none() {
                    nous_cooldown = extract_pool_cooldown_note(entry, now);
                }
            }
        }
    }
    out.nous_requests = nous_saw_pool.then_some(nous_requests);
    out.nous_cooldown = nous_cooldown;

    // --- OpenRouter ---
    let mut or_key: Option<String> = None;
    let mut or_requests: u64 = 0;
    let mut or_saw_pool = false;
    for store in &stores {
        if let Some(pool) = store
            .get("credential_pool")
            .and_then(|p| p.get("openrouter"))
            .and_then(Value::as_array)
        {
            or_saw_pool = true;
            for entry in pool {
                if let Some(rc) = entry.get("request_count").and_then(Value::as_u64) {
                    or_requests = or_requests.saturating_add(rc);
                }
                let status = entry
                    .get("last_status")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if status != "dead"
                    && or_key.is_none()
                    && let Some(k) = entry
                        .get("api_key")
                        .or_else(|| entry.get("access_token"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                {
                    or_key = Some(k.to_string());
                }
            }
        }
    }
    if or_key.is_none() {
        or_key = std::env::var("OPENROUTER_API_KEY")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }
    if let Some(k) = or_key {
        out.openrouter = Some(OpenRouterCred {
            api_key: k,
            pool_requests: or_saw_pool.then_some(or_requests),
        });
    }

    out
}

fn extract_pool_cooldown_note(entry: &Value, now: DateTime<Utc>) -> Option<String> {
    if let Some(reset_val) = entry.get("last_error_reset_at")
        && let Some(dt) = parse_dt_value(reset_val)
        && dt > now
    {
        return Some(format!(
            "Cooldown until {}",
            format_reset_countdown(dt, now)
        ));
    }
    if let Some(cds) = entry.get("model_cooldowns").and_then(Value::as_object) {
        let mut active: Vec<String> = Vec::new();
        for (model, val) in cds {
            if let Some(dt) = parse_dt_value(val)
                && dt > now
            {
                active.push(format!("{model} ({})", format_reset_countdown(dt, now)));
            }
        }
        if !active.is_empty() {
            return Some(format!("Model cooldown: {}", active.join(", ")));
        }
    }
    if entry.get("last_status").and_then(Value::as_str) == Some("exhausted") {
        let reason = entry
            .get("last_error_reason")
            .and_then(Value::as_str)
            .unwrap_or("rate limited");
        return Some(format!("Pool entry exhausted: {reason}"));
    }
    None
}

async fn probe_codex(
    client: &reqwest::Client,
    cred: &CodexCred,
    now: DateTime<Utc>,
    checked_at: &str,
) -> ProviderUsageCard {
    let claims = decode_codex_jwt_claims(&cred.access_token);
    let url = codex_usage_url(cred.base_url.as_deref());
    let mut req = client
        .get(&url)
        .bearer_auth(&cred.access_token)
        .header("Accept", "application/json")
        .header("User-Agent", "codex-cli");
    let acct_id = cred
        .account_id
        .as_deref()
        .or(claims.account_id.as_deref());
    if let Some(aid) = acct_id {
        req = req.header("ChatGPT-Account-ID", aid);
    }
    if let Some(res) = claims.residency.as_deref() {
        req = req.header("x-openai-internal-codex-residency", res);
    }

    let mut card = ProviderUsageCard {
        provider_id: "openai-codex".to_string(),
        display_name: "ChatGPT / OpenAI Codex".to_string(),
        plan_label: claims.plan_type.as_deref().map(title_case_slug),
        auth_source: Some("ChatGPT OAuth".to_string()),
        status: ProviderUsageStatus::Unavailable,
        windows: Vec::new(),
        details: Vec::new(),
        local_requests: cred.pool_requests,
        local_sessions: None,
        local_tokens: None,
        local_cost_usd: None,
        cooldown_note: cred.cooldown_note.clone(),
        error: None,
        can_refresh_auth: true,
        banked_resets: None,
        checked_at: Some(checked_at.to_string()),
    };

    match req.send().await {
        Ok(resp) => {
            let status = resp.status();
            if status.is_success() {
                match resp.json::<Value>().await {
                    Ok(payload) => {
                        let (plan, windows, details) = parse_codex_usage_payload(
                            &payload,
                            claims.plan_type.as_deref(),
                            now,
                        );
                        if let Some(pl) = plan {
                            card.plan_label = Some(pl);
                        }
                        card.status = if windows
                            .iter()
                            .any(|w| !w.model_scoped && w.used_percent.unwrap_or(0.0) >= 100.0)
                        {
                            ProviderUsageStatus::RateLimited
                        } else {
                            ProviderUsageStatus::Ok
                        };
                        card.windows = windows;
                        card.banked_resets = details
                            .iter()
                            .find_map(|d| d.strip_prefix("Banked resets: "))
                            .and_then(|s| s.parse::<u32>().ok());
                        card.details = details;
                    }
                    Err(_) => {
                        card.status = ProviderUsageStatus::Error;
                        card.error = Some("Invalid JSON response from Codex usage API.".to_string());
                    }
                }
            } else if status.as_u16() == 401 || status.as_u16() == 403 {
                card.status = ProviderUsageStatus::AuthExpired;
                card.error = Some(format!(
                    "Token expired or rejected (HTTP {}). Click Refresh auth or run a turn.",
                    status.as_u16()
                ));
            } else if status.as_u16() == 429 {
                card.status = ProviderUsageStatus::RateLimited;
                card.error = Some("Usage endpoint rate-limited (HTTP 429).".to_string());
            } else {
                card.status = ProviderUsageStatus::Error;
                card.error = Some(format!("Codex usage check failed (HTTP {}).", status.as_u16()));
            }
        }
        Err(_) => {
            card.status = ProviderUsageStatus::Error;
            card.error = Some("Could not reach Codex usage endpoint.".to_string());
        }
    }

    card
}

async fn probe_anthropic(
    client: &reqwest::Client,
    cred: &AnthropicCred,
    now: DateTime<Utc>,
    checked_at: &str,
) -> ProviderUsageCard {
    let mut card = ProviderUsageCard {
        provider_id: "anthropic".to_string(),
        display_name: "Claude / Anthropic".to_string(),
        plan_label: None,
        auth_source: Some(if cred.oauth_token.is_some() {
            cred.auth_source.clone()
        } else if cred.has_non_oauth_key {
            "API key".to_string()
        } else {
            "Pool".to_string()
        }),
        status: ProviderUsageStatus::Unavailable,
        windows: Vec::new(),
        details: Vec::new(),
        local_requests: cred.pool_requests,
        local_sessions: None,
        local_tokens: None,
        local_cost_usd: None,
        cooldown_note: cred.cooldown_note.clone(),
        error: None,
        can_refresh_auth: cred.oauth_token.is_some(),
        banked_resets: None,
        checked_at: Some(checked_at.to_string()),
    };

    let Some(token) = cred.oauth_token.as_deref() else {
        card.status = ProviderUsageStatus::Unavailable;
        card.error = Some(
            "Anthropic account limits require Claude OAuth (API keys use pay-as-you-go)."
                .to_string(),
        );
        return card;
    };

    if let Some(exp) = cred.expires_at
        && exp <= now
    {
        card.details
            .push("Stored OAuth access token appears expired".to_string());
    }

    let req = client
        .get(ANTHROPIC_USAGE_URL)
        .bearer_auth(token)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("User-Agent", "claude-code/2.1.0");

    match req.send().await {
        Ok(resp) => {
            let status = resp.status();
            if status.is_success() {
                match resp.json::<Value>().await {
                    Ok(payload) => {
                        let (windows, mut details) = parse_anthropic_usage_payload(&payload, now);
                        card.status = if windows
                            .iter()
                            .any(|w| !w.model_scoped && w.used_percent.unwrap_or(0.0) >= 100.0)
                        {
                            ProviderUsageStatus::RateLimited
                        } else {
                            ProviderUsageStatus::Ok
                        };
                        card.windows = windows;
                        card.details.append(&mut details);
                    }
                    Err(_) => {
                        card.status = ProviderUsageStatus::Error;
                        card.error =
                            Some("Invalid JSON response from Anthropic usage API.".to_string());
                    }
                }
            } else if status.as_u16() == 401 || status.as_u16() == 403 {
                card.status = ProviderUsageStatus::AuthExpired;
                card.error = Some(format!(
                    "Token expired or rejected (HTTP {}). Click Refresh auth or run a turn.",
                    status.as_u16()
                ));
            } else if status.as_u16() == 429 {
                let retry_after = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .map(|s| format!(" Retry after {s}s."))
                    .unwrap_or_default();
                card.status = ProviderUsageStatus::RateLimited;
                card.error = Some(format!(
                    "Anthropic usage endpoint rate-limited (HTTP 429).{retry_after}"
                ));
            } else {
                card.status = ProviderUsageStatus::Error;
                card.error = Some(format!(
                    "Anthropic usage check failed (HTTP {}).",
                    status.as_u16()
                ));
            }
        }
        Err(_) => {
            card.status = ProviderUsageStatus::Error;
            card.error = Some("Could not reach Anthropic usage endpoint.".to_string());
        }
    }

    card
}

async fn probe_openrouter(
    client: &reqwest::Client,
    cred: &OpenRouterCred,
    checked_at: &str,
) -> ProviderUsageCard {
    let mut card = ProviderUsageCard {
        provider_id: "openrouter".to_string(),
        display_name: "OpenRouter".to_string(),
        plan_label: None,
        auth_source: Some("API key".to_string()),
        status: ProviderUsageStatus::Unavailable,
        windows: Vec::new(),
        details: Vec::new(),
        local_requests: cred.pool_requests,
        local_sessions: None,
        local_tokens: None,
        local_cost_usd: None,
        cooldown_note: None,
        error: None,
        can_refresh_auth: false,
        banked_resets: None,
        checked_at: Some(checked_at.to_string()),
    };

    let credits_fut = client
        .get(format!("{OPENROUTER_API_BASE}/credits"))
        .bearer_auth(&cred.api_key)
        .header("Accept", "application/json")
        .send();
    let key_fut = client
        .get(format!("{OPENROUTER_API_BASE}/key"))
        .bearer_auth(&cred.api_key)
        .header("Accept", "application/json")
        .send();
    let (credits_res, key_res) = tokio::join!(credits_fut, key_fut);

    let credits_data = match credits_res {
        Ok(resp) if resp.status().is_success() => resp
            .json::<Value>()
            .await
            .ok()
            .and_then(|v| v.get("data").cloned())
            .unwrap_or(Value::Null),
        Ok(resp) if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 => {
            card.status = ProviderUsageStatus::AuthExpired;
            card.error = Some(format!(
                "OpenRouter key rejected (HTTP {}).",
                resp.status().as_u16()
            ));
            return card;
        }
        Ok(resp) => {
            card.status = ProviderUsageStatus::Error;
            card.error = Some(format!(
                "OpenRouter credits check failed (HTTP {}).",
                resp.status().as_u16()
            ));
            return card;
        }
        Err(_) => {
            card.status = ProviderUsageStatus::Error;
            card.error = Some("Could not reach OpenRouter credits endpoint.".to_string());
            return card;
        }
    };

    let total_credits = credits_data
        .get("total_credits")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let total_usage = credits_data
        .get("total_usage")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let balance = (total_credits - total_usage).max(0.0);
    card.details
        .push(format!("Credits balance: ${balance:.2}"));

    if let Ok(resp) = key_res
        && resp.status().is_success()
        && let Ok(val) = resp.json::<Value>().await
        && let Some(kd) = val.get("data")
    {
        if let (Some(limit), Some(rem)) = (
            kd.get("limit").and_then(Value::as_f64),
            kd.get("limit_remaining").and_then(Value::as_f64),
        ) && limit > 0.0
            && rem >= 0.0
            && rem <= limit
        {
            let used_pct = (((limit - rem) / limit) * 100.0).clamp(0.0, 100.0) as f32;
            let reset_str = kd
                .get("limit_reset")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            card.windows.push(UsageWindowRow {
                label: "API key quota".to_string(),
                used_percent: Some(used_pct),
                reset_label: reset_str,
                detail: Some(format!("${rem:.2} of ${limit:.2} remaining")),
                model_scoped: false,
            });
        }
        if let Some(usage) = kd.get("usage").and_then(Value::as_f64) {
            let mut parts = vec![format!("Key usage: ${usage:.2} total")];
            for (k, lbl) in [
                ("usage_daily", "today"),
                ("usage_weekly", "this week"),
                ("usage_monthly", "this month"),
            ] {
                if let Some(v) = kd.get(k).and_then(Value::as_f64)
                    && v > 0.0
                {
                    parts.push(format!("${v:.2} {lbl}"));
                }
            }
            card.details.push(parts.join(" · "));
        }
    }

    card.status = ProviderUsageStatus::Ok;
    card
}

// ============================================================================
// Pure helper & parser functions (unit-tested below)
// ============================================================================

fn decode_base64url(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

fn decode_codex_jwt_claims(token: &str) -> CodexJwtClaims {
    let mut parts = token.split('.');
    let _header = parts.next();
    let Some(payload_b64) = parts.next() else {
        return CodexJwtClaims::default();
    };
    let Some(bytes) = decode_base64url(payload_b64) else {
        return CodexJwtClaims::default();
    };
    let Ok(json) = serde_json::from_slice::<Value>(&bytes) else {
        return CodexJwtClaims::default();
    };
    let Some(auth) = json.get("https://api.openai.com/auth") else {
        return CodexJwtClaims::default();
    };
    let account_id = auth
        .get("chatgpt_account_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let plan_type = auth
        .get("chatgpt_plan_type")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let residency = auth
        .get("chatgpt_data_residency")
        .or_else(|| auth.get("chatgpt_compute_residency"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    CodexJwtClaims {
        account_id,
        plan_type,
        residency,
    }
}

fn codex_usage_url(base_url: Option<&str>) -> String {
    let trimmed = base_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(CODEX_DEFAULT_BASE_URL)
        .trim_end_matches('/');
    let stripped = trimmed.strip_suffix("/codex").unwrap_or(trimmed);
    if stripped.contains("/backend-api") {
        format!("{stripped}/wham/usage")
    } else {
        format!("{stripped}/api/codex/usage")
    }
}

fn codex_consume_url(base_url: Option<&str>) -> String {
    let trimmed = base_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(CODEX_DEFAULT_BASE_URL)
        .trim_end_matches('/');
    let stripped = trimmed.strip_suffix("/codex").unwrap_or(trimmed);
    if stripped.contains("/backend-api") {
        format!("{stripped}/wham/rate-limit-reset-credits/consume")
    } else {
        format!("{stripped}/api/codex/rate-limit-reset-credits/consume")
    }
}

fn is_anthropic_oauth_token(key: &str) -> bool {
    let k = key.trim();
    if k.is_empty() {
        return false;
    }
    if k.starts_with("sk-ant-api")
        || k.starts_with("sk-ant-usr")
        || k.starts_with("sk-ant-svc")
        || k.starts_with("sk-ant-admin")
    {
        return false;
    }
    k.starts_with("sk-ant-") || k.starts_with("eyJ") || k.starts_with("cc-")
}

fn parse_dt_value(val: &Value) -> Option<DateTime<Utc>> {
    if let Some(secs) = val.as_f64() {
        if !secs.is_finite() {
            return None;
        }
        let secs_f = if secs > 1_000_000_000_000.0 {
            secs / 1000.0
        } else {
            secs
        };
        let whole = secs_f.trunc() as i64;
        let nanos = ((secs_f.fract().abs()) * 1_000_000_000.0) as u32;
        return Utc.timestamp_opt(whole, nanos).single();
    }
    let text = val.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn format_reset_countdown(dt: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let local = dt.with_timezone(&Local);
    let secs = (dt - now).num_seconds();
    if secs <= 0 {
        return "now".to_string();
    }
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    if hours >= 24 {
        let days = hours / 24;
        let rem_h = hours % 24;
        format!("in {days}d {rem_h}h ({})", local.format("%a %H:%M"))
    } else if hours > 0 {
        format!("in {hours}h {mins}m ({})", local.format("%H:%M"))
    } else {
        format!("in {mins}m ({})", local.format("%H:%M"))
    }
}

fn title_case_slug(s: &str) -> String {
    s.trim()
        .replace(['_', '-'], " ")
        .split_whitespace()
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn codex_window_label(win: &Value, fallback: &str) -> String {
    match win.get("limit_window_seconds").and_then(Value::as_i64) {
        Some(18_000) => "5h Session".to_string(),
        Some(604_800) => "7d Weekly".to_string(),
        _ => fallback.to_string(),
    }
}

fn parse_codex_usage_payload(
    payload: &Value,
    jwt_plan: Option<&str>,
    now: DateTime<Utc>,
) -> (Option<String>, Vec<UsageWindowRow>, Vec<String>) {
    let plan = payload
        .get("plan_type")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or(jwt_plan)
        .map(title_case_slug);

    let mut windows = Vec::new();
    if let Some(rl) = payload.get("rate_limit") {
        for (key, fallback) in [
            ("primary_window", "5h Session"),
            ("secondary_window", "7d Weekly"),
        ] {
            if let Some(win) = rl.get(key)
                && let Some(used) = win.get("used_percent").and_then(Value::as_f64)
            {
                let reset_label = win
                    .get("reset_at")
                    .and_then(parse_dt_value)
                    .map(|dt| format_reset_countdown(dt, now));
                windows.push(UsageWindowRow {
                    label: codex_window_label(win, fallback),
                    used_percent: Some((used as f32).clamp(0.0, 100.0)),
                    reset_label,
                    detail: None,
                    model_scoped: false,
                });
            }
        }
    }

    if let Some(extras) = payload
        .get("additional_rate_limits")
        .and_then(Value::as_array)
    {
        for extra in extras {
            let prefix = extra
                .get("limit_name")
                .or_else(|| extra.get("metered_feature"))
                .and_then(Value::as_str)
                .map(title_case_slug)
                .unwrap_or_else(|| "Model".to_string());
            if let Some(rl) = extra.get("rate_limit") {
                for (key, fallback) in [
                    ("primary_window", "5h Session"),
                    ("secondary_window", "7d Weekly"),
                ] {
                    if let Some(win) = rl.get(key)
                        && let Some(used) = win.get("used_percent").and_then(Value::as_f64)
                    {
                        let reset_label = win
                            .get("reset_at")
                            .and_then(parse_dt_value)
                            .map(|dt| format_reset_countdown(dt, now));
                        windows.push(UsageWindowRow {
                            label: format!("{prefix} {}", codex_window_label(win, fallback)),
                            used_percent: Some((used as f32).clamp(0.0, 100.0)),
                            reset_label,
                            detail: None,
                            model_scoped: true,
                        });
                    }
                }
            }
        }
    }

    let mut details = Vec::new();
    if let Some(count) = payload
        .get("rate_limit_reset_credits")
        .and_then(|r| r.get("available_count"))
        .and_then(Value::as_i64)
        && count > 0
    {
        details.push(format!("Banked resets: {count}"));
    }
    if let Some(credits) = payload.get("credits")
        && credits.get("has_credits").and_then(Value::as_bool) == Some(true)
    {
        if let Some(bal) = credits.get("balance").and_then(Value::as_f64) {
            details.push(format!("Credits balance: ${bal:.2}"));
        } else if credits.get("unlimited").and_then(Value::as_bool) == Some(true) {
            details.push("Credits balance: unlimited".to_string());
        }
    }

    (plan, windows, details)
}

fn parse_anthropic_usage_payload(
    payload: &Value,
    now: DateTime<Utc>,
) -> (Vec<UsageWindowRow>, Vec<String>) {
    let mut windows = Vec::new();
    for (key, label, model_scoped) in [
        ("five_hour", "5h Session", false),
        ("seven_day", "7d Weekly", false),
        ("seven_day_opus", "Opus Weekly", true),
        ("seven_day_sonnet", "Sonnet Weekly", true),
    ] {
        if let Some(win) = payload.get(key)
            && let Some(raw_used) = win.get("utilization").and_then(Value::as_f64)
        {
            let pct = if (0.0..=1.0).contains(&raw_used) {
                raw_used * 100.0
            } else {
                raw_used
            };
            let reset_label = win
                .get("resets_at")
                .and_then(parse_dt_value)
                .map(|dt| format_reset_countdown(dt, now));
            windows.push(UsageWindowRow {
                label: label.to_string(),
                used_percent: Some((pct as f32).clamp(0.0, 100.0)),
                reset_label,
                detail: None,
                model_scoped,
            });
        }
    }

    let mut details = Vec::new();
    if let Some(extra) = payload.get("extra_usage")
        && extra.get("is_enabled").and_then(Value::as_bool) == Some(true)
        && let (Some(used), Some(limit)) = (
            extra.get("used_credits").and_then(Value::as_f64),
            extra.get("monthly_limit").and_then(Value::as_f64),
        )
    {
        let currency = extra
            .get("currency")
            .and_then(Value::as_str)
            .unwrap_or("USD");
        details.push(format!("Extra usage: {used:.2} / {limit:.2} {currency}"));
    }

    (windows, details)
}

fn parse_nous_billing_card(
    billing: Option<&Value>,
    free_tier: Option<&Value>,
    pool_requests: Option<u64>,
    cooldown_note: Option<String>,
    now: DateTime<Utc>,
    checked_at: &str,
) -> Option<ProviderUsageCard> {
    let data = billing.or(free_tier)?;
    if data.get("logged_in").and_then(Value::as_bool) == Some(false) && pool_requests.is_none() {
        return None;
    }

    let plan_label = data
        .get("plan_usage")
        .and_then(|u| u.get("plan"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            (data.get("free_tier_account").and_then(Value::as_bool) == Some(true))
                .then(|| "Free tier".to_string())
        });

    let mut windows = Vec::new();
    if let Some(gauges) = data
        .get("plan_usage")
        .and_then(|u| u.get("gauges"))
        .and_then(Value::as_array)
    {
        for g in gauges {
            let label = g
                .get("title")
                .or_else(|| g.get("label"))
                .and_then(Value::as_str)
                .unwrap_or("Usage")
                .to_string();
            let used_percent = g
                .get("left_fraction")
                .and_then(Value::as_f64)
                .map(|lf| ((1.0 - lf.clamp(0.0, 1.0)) * 100.0) as f32);
            let reset_label = g
                .get("resets_at")
                .or_else(|| g.get("resets_at_ms"))
                .and_then(parse_dt_value)
                .map(|dt| format_reset_countdown(dt, now));
            windows.push(UsageWindowRow {
                label,
                used_percent,
                reset_label,
                detail: None,
                model_scoped: false,
            });
        }
    }

    let mut details = Vec::new();
    if let Some(bal) = data
        .get("balance_display")
        .or_else(|| data.get("balance_usd"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        details.push(format!("Credit balance: {bal}"));
    }
    if let (Some(spent), Some(limit)) = (
        data.get("monthly_cap")
            .and_then(|c| c.get("spent_display"))
            .and_then(Value::as_str),
        data.get("monthly_cap")
            .and_then(|c| c.get("limit_display"))
            .and_then(Value::as_str),
    ) {
        details.push(format!("Monthly spend: {spent} / {limit}"));
    }
    if let Some(org) = data
        .get("org_name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        details.push(format!("Org: {org}"));
    }

    let error = data
        .get("paused_reason")
        .or_else(|| data.get("error"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string);

    let status = if data.get("logged_in").and_then(Value::as_bool) == Some(false) {
        ProviderUsageStatus::AuthExpired
    } else if error.is_some() {
        ProviderUsageStatus::RateLimited
    } else {
        ProviderUsageStatus::Ok
    };

    Some(ProviderUsageCard {
        provider_id: "nous".to_string(),
        display_name: "Nous Portal".to_string(),
        plan_label,
        auth_source: Some("Nous Account".to_string()),
        status,
        windows,
        details,
        local_requests: pool_requests,
        local_sessions: None,
        local_tokens: None,
        local_cost_usd: None,
        cooldown_note,
        error,
        can_refresh_auth: false,
        banked_resets: None,
        checked_at: Some(checked_at.to_string()),
    })
}

fn parse_gateway_model_option_usage(prov: &Value, now: DateTime<Utc>) -> Option<ProviderUsageCard> {
    let usage = prov.get("usage")?;
    let slug = prov.get("slug").and_then(Value::as_str)?;
    let norm = normalize_provider_slug(slug);
    let raw_windows = usage.get("windows").and_then(Value::as_array)?;
    if raw_windows.is_empty() {
        return None;
    }

    let mut windows = Vec::new();
    for w in raw_windows {
        let label = w
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("Usage")
            .to_string();
        let used_percent = w
            .get("used_percent")
            .and_then(Value::as_f64)
            .map(|p| (p as f32).clamp(0.0, 100.0));
        let reset_label = w
            .get("resets_at")
            .and_then(parse_dt_value)
            .map(|dt| format_reset_countdown(dt, now));
        let model_scoped = w.get("scope").and_then(Value::as_str) == Some("model");
        windows.push(UsageWindowRow {
            label,
            used_percent,
            reset_label,
            detail: None,
            model_scoped,
        });
    }

    Some(ProviderUsageCard {
        provider_id: norm.clone(),
        display_name: display_name_for_provider(&norm),
        plan_label: None,
        auth_source: Some("Gateway cache".to_string()),
        status: ProviderUsageStatus::Ok,
        windows,
        details: Vec::new(),
        local_requests: None,
        local_sessions: None,
        local_tokens: None,
        local_cost_usd: None,
        cooldown_note: None,
        error: None,
        can_refresh_auth: false,
        banked_resets: None,
        checked_at: None,
    })
}

fn infer_provider_from_model(model: &str) -> Option<&'static str> {
    let m = model.trim().to_ascii_lowercase();
    if m.starts_with("openrouter/") {
        return Some("openrouter");
    }
    if m.starts_with("claude") || m.starts_with("anthropic/") {
        return Some("anthropic");
    }
    if m.starts_with("gpt")
        || m.starts_with("codex")
        || m.starts_with("o1")
        || m.starts_with("o3")
        || m.starts_with("o4")
        || m.starts_with("openai/")
    {
        return Some("openai-codex");
    }
    if m.starts_with("nous") || m.starts_with("hermes") {
        return Some("nous");
    }
    None
}

fn merge_local_analytics(
    cards: &mut Vec<ProviderUsageCard>,
    analytics: Option<&Value>,
    checked_at: &str,
) {
    let Some(val) = analytics else {
        return;
    };

    let mut tokens_by_prov: HashMap<String, u64> = HashMap::new();
    let mut cost_by_prov: HashMap<String, f64> = HashMap::new();
    let mut sessions_by_prov: HashMap<String, u64> = HashMap::new();

    if let Some(by_prov) = val.get("by_provider").and_then(Value::as_array) {
        for row in by_prov {
            let Some(pid) = row.get("provider").and_then(Value::as_str) else {
                continue;
            };
            let norm = normalize_provider_slug(pid);
            let toks = row
                .get("total_tokens")
                .or_else(|| row.get("tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let cost = row
                .get("total_cost")
                .or_else(|| row.get("cost"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let sess = row.get("sessions").and_then(Value::as_u64).unwrap_or(0);
            *tokens_by_prov.entry(norm.clone()).or_insert(0) += toks;
            *cost_by_prov.entry(norm.clone()).or_insert(0.0) += cost;
            *sessions_by_prov.entry(norm).or_insert(0) += sess;
        }
    } else if let Some(by_model) = val.get("by_model").and_then(Value::as_array) {
        for row in by_model {
            let Some(model) = row.get("model").and_then(Value::as_str) else {
                continue;
            };
            let pid = row
                .get("provider")
                .and_then(Value::as_str)
                .map(normalize_provider_slug)
                .or_else(|| infer_provider_from_model(model).map(ToString::to_string));
            let Some(norm) = pid else {
                continue;
            };
            let toks = row
                .get("total_tokens")
                .or_else(|| row.get("tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let cost = row
                .get("total_cost")
                .or_else(|| row.get("cost"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let sess = row.get("sessions").and_then(Value::as_u64).unwrap_or(0);
            *tokens_by_prov.entry(norm.clone()).or_insert(0) += toks;
            *cost_by_prov.entry(norm.clone()).or_insert(0.0) += cost;
            *sessions_by_prov.entry(norm).or_insert(0) += sess;
        }
    }

    for card in cards.iter_mut() {
        if let Some(&t) = tokens_by_prov.get(&card.provider_id)
            && t > 0
        {
            card.local_tokens = Some(t);
        }
        if let Some(&c) = cost_by_prov.get(&card.provider_id)
            && c > 0.0
        {
            card.local_cost_usd = Some(c);
        }
        if let Some(&s) = sessions_by_prov.get(&card.provider_id)
            && s > 0
        {
            card.local_sessions = Some(s);
        }
    }

    for (pid, toks) in tokens_by_prov {
        if toks == 0 && cost_by_prov.get(&pid).copied().unwrap_or(0.0) <= 0.0 {
            continue;
        }
        if !cards.iter().any(|c| c.provider_id == pid) {
            cards.push(ProviderUsageCard {
                provider_id: pid.clone(),
                display_name: display_name_for_provider(&pid),
                plan_label: None,
                auth_source: Some("Local analytics".to_string()),
                status: ProviderUsageStatus::Unavailable,
                windows: Vec::new(),
                details: Vec::new(),
                local_requests: None,
                local_sessions: sessions_by_prov.get(&pid).copied().filter(|&s| s > 0),
                local_tokens: (toks > 0).then_some(toks),
                local_cost_usd: cost_by_prov.get(&pid).copied().filter(|&c| c > 0.0),
                cooldown_note: None,
                error: None,
                can_refresh_auth: false,
                banked_resets: None,
                checked_at: Some(checked_at.to_string()),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_b64url(input: &[u8]) -> String {
        hermes_protocol::encode_base64(input)
            .replace('+', "-")
            .replace('/', "_")
            .trim_end_matches('=')
            .to_string()
    }

    #[test]
    fn base64url_and_codex_jwt_claims_decode() {
        let header = encode_b64url(r#"{"alg":"none"}"#.as_bytes());
        let claims_json = json!({
            "https://api.openai.com/auth": {
                "chatgpt_account_id": "acct_123",
                "chatgpt_plan_type": "prolite",
                "chatgpt_data_residency": "us"
            }
        });
        let payload = encode_b64url(claims_json.to_string().as_bytes());
        let fake_jwt = format!("{header}.{payload}.sig");
        let claims = decode_codex_jwt_claims(&fake_jwt);
        assert_eq!(claims.account_id.as_deref(), Some("acct_123"));
        assert_eq!(claims.plan_type.as_deref(), Some("prolite"));
        assert_eq!(claims.residency.as_deref(), Some("us"));
        assert_eq!(decode_codex_jwt_claims("not-a-jwt"), CodexJwtClaims::default());
    }

    #[test]
    fn codex_usage_url_handles_backend_api_and_custom() {
        assert_eq!(
            codex_usage_url(None),
            "https://chatgpt.com/backend-api/wham/usage"
        );
        assert_eq!(
            codex_usage_url(Some("https://chatgpt.com/backend-api/codex/")),
            "https://chatgpt.com/backend-api/wham/usage"
        );
        assert_eq!(
            codex_usage_url(Some("https://proxy.example.com/codex")),
            "https://proxy.example.com/api/codex/usage"
        );
        assert_eq!(
            codex_consume_url(None),
            "https://chatgpt.com/backend-api/wham/rate-limit-reset-credits/consume"
        );
        assert_eq!(
            codex_consume_url(Some("https://proxy.example.com/codex")),
            "https://proxy.example.com/api/codex/rate-limit-reset-credits/consume"
        );
    }

    #[test]
    fn anthropic_oauth_token_classification() {
        let prefix = ["sk", "ant"].join("-");
        let oauth_sample = format!("{prefix}-oat01-demo");
        let api_sample = format!("{prefix}-api03-demo");
        let admin_sample = format!("{prefix}-admin-demo");
        let jwt_sample = format!("{}.x.y", encode_b64url(r#"{"alg":"RS256"}"#.as_bytes()));
        assert!(is_anthropic_oauth_token(&oauth_sample));
        assert!(is_anthropic_oauth_token(&jwt_sample));
        assert!(is_anthropic_oauth_token("cc-token"));
        assert!(!is_anthropic_oauth_token(&api_sample));
        assert!(!is_anthropic_oauth_token(&admin_sample));
        assert!(!is_anthropic_oauth_token(""));
    }

    #[test]
    fn parse_codex_usage_payload_extracts_windows_and_credits() {
        let now = Utc.with_ymd_and_hms(2026, 12, 26, 12, 0, 0).unwrap();
        let reset = (now + chrono::Duration::hours(2)).timestamp();
        let payload = json!({
            "plan_type": "plus",
            "rate_limit": {
                "primary_window": {
                    "used_percent": 42.5,
                    "limit_window_seconds": 18000,
                    "reset_at": reset
                },
                "secondary_window": {
                    "used_percent": 18.0,
                    "limit_window_seconds": 604800,
                    "reset_at": reset
                }
            },
            "rate_limit_reset_credits": { "available_count": 2 },
            "credits": { "has_credits": true, "balance": 12.5 }
        });
        let (plan, windows, details) = parse_codex_usage_payload(&payload, None, now);
        assert_eq!(plan.as_deref(), Some("Plus"));
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].label, "5h Session");
        assert!((windows[0].used_percent.unwrap() - 42.5).abs() < 0.01);
        assert_eq!(windows[1].label, "7d Weekly");
        assert!(details.contains(&"Banked resets: 2".to_string()));
        assert!(details.contains(&"Credits balance: $12.50".to_string()));
    }

    #[test]
    fn parse_anthropic_usage_payload_scales_fractions_and_extra_usage() {
        let now = Utc.with_ymd_and_hms(2026, 12, 26, 12, 0, 0).unwrap();
        let payload = json!({
            "five_hour": { "utilization": 0.65, "resets_at": "2026-12-26T15:00:00Z" },
            "seven_day": { "utilization": 34.0, "resets_at": "2026-12-30T00:00:00Z" },
            "seven_day_opus": { "utilization": 0.80 },
            "extra_usage": { "is_enabled": true, "used_credits": 4.2, "monthly_limit": 20.0, "currency": "USD" }
        });
        let (windows, details) = parse_anthropic_usage_payload(&payload, now);
        assert_eq!(windows.len(), 3);
        assert!((windows[0].used_percent.unwrap() - 65.0).abs() < 0.01);
        assert!(!windows[0].model_scoped);
        assert!((windows[1].used_percent.unwrap() - 34.0).abs() < 0.01);
        assert!((windows[2].used_percent.unwrap() - 80.0).abs() < 0.01);
        assert!(windows[2].model_scoped);
        assert_eq!(details, vec!["Extra usage: 4.20 / 20.00 USD".to_string()]);
    }

    #[test]
    fn merge_local_analytics_attributes_by_model_and_creates_fallback_card() {
        let mut cards = vec![ProviderUsageCard {
            provider_id: "openai-codex".to_string(),
            display_name: "ChatGPT / OpenAI Codex".to_string(),
            plan_label: None,
            auth_source: Some("ChatGPT OAuth".to_string()),
            status: ProviderUsageStatus::Ok,
            windows: Vec::new(),
            details: Vec::new(),
            local_requests: Some(10),
            local_sessions: None,
            local_tokens: None,
            local_cost_usd: None,
            cooldown_note: None,
            error: None,
            can_refresh_auth: true,
            banked_resets: None,
            checked_at: None,
        }];
        let analytics = json!({
            "by_model": [
                { "model": "gpt-5.3-codex", "total_tokens": 50000, "total_cost": 1.25, "sessions": 4 },
                { "model": "claude-sonnet-4-5", "total_tokens": 12000, "total_cost": 0.40, "sessions": 2 }
            ]
        });
        merge_local_analytics(&mut cards, Some(&analytics), "12:00:00");
        assert_eq!(cards[0].local_tokens, Some(50000));
        assert_eq!(cards[0].local_sessions, Some(4));
        assert!((cards[0].local_cost_usd.unwrap() - 1.25).abs() < 0.001);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[1].provider_id, "anthropic");
        assert_eq!(cards[1].local_tokens, Some(12000));
    }

    #[test]
    fn assemble_cards_merges_direct_fallback_and_analytics_sorted() {
        let now = Utc.with_ymd_and_hms(2026, 12, 26, 12, 0, 0).unwrap();
        let direct = vec![ProviderUsageCard {
            provider_id: "anthropic".to_string(),
            display_name: "Claude / Anthropic".to_string(),
            plan_label: None,
            auth_source: Some("Claude OAuth".to_string()),
            status: ProviderUsageStatus::Ok,
            windows: Vec::new(),
            details: Vec::new(),
            local_requests: Some(5),
            local_sessions: None,
            local_tokens: None,
            local_cost_usd: None,
            cooldown_note: None,
            error: None,
            can_refresh_auth: true,
            banked_resets: None,
            checked_at: Some("12:00:00".to_string()),
        }];
        let model_opts = json!({
            "providers": [
                {
                    "slug": "anthropic",
                    "usage": { "windows": [{ "label": "5h Session", "used_percent": 99.0 }] }
                },
                {
                    "slug": "openai-codex",
                    "usage": { "windows": [{ "label": "5h Session", "used_percent": 20.0 }] }
                }
            ]
        });
        let analytics = json!({
            "by_model": [
                { "model": "claude-sonnet-4-5", "total_tokens": 9000, "total_cost": 0.15, "sessions": 1 }
            ]
        });
        let assembled = assemble_cards(
            &direct,
            Some(&model_opts),
            Some(&analytics),
            now,
            "12:00:00",
        );
        assert_eq!(assembled.len(), 2);
        // openai-codex sorts before anthropic
        assert_eq!(assembled[0].provider_id, "openai-codex");
        assert_eq!(assembled[0].auth_source.as_deref(), Some("Gateway cache"));
        // direct anthropic card is preserved (not overwritten by gateway cache) and gets analytics
        assert_eq!(assembled[1].provider_id, "anthropic");
        assert_eq!(assembled[1].auth_source.as_deref(), Some("Claude OAuth"));
        assert_eq!(assembled[1].local_tokens, Some(9000));
    }
}
