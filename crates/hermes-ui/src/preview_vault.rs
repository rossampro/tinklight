use std::time::{Duration, Instant};

use serde_json::Value;

pub const MAX_PREVIEW_VAULT_BINDINGS: usize = 16;
pub const AGENT_BINDING_TTL: Duration = Duration::from_secs(300);
pub const USER_BINDING_TTL: Duration = Duration::from_secs(60);
pub const PREVIEW_VAULT_NOT_SHOWN_CODE: i64 = 4404;
pub const PREVIEW_VAULT_NO_PAGE: &str = "No live preview page is available.";
pub const PREVIEW_VAULT_CHANGED: &str =
    "The selected preview page changed. Open a new target.";
pub const PREVIEW_VAULT_PAGE_FAILED: &str =
    "The preview page could not complete the vault action.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewDocRef {
    pub webview_instance_id: u64,
    pub doc_generation: u64,
    pub preview_tab_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PreviewVaultScope {
    pub connection_id: Option<String>,
    pub profile: String,
    pub session_id: String,
}

#[derive(Debug, Clone)]
struct PreviewVaultBinding {
    scope: PreviewVaultScope,
    doc: PreviewDocRef,
    is_user: bool,
    expires_at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultEvalCheck {
    Proceed {
        pinned_generation: u64,
        pinned_instance: u64,
    },
    Decline,
    Changed,
}

#[derive(Debug, Default)]
pub struct PreviewVaultRegistry {
    bindings: Vec<(String, PreviewVaultBinding)>,
}

impl PreviewVaultRegistry {
    pub fn prune(&mut self, now: Instant, make_room: bool) {
        self.bindings.retain(|(_, b)| b.expires_at > now);
        while make_room && self.bindings.len() >= MAX_PREVIEW_VAULT_BINDINGS {
            self.bindings.remove(0);
        }
    }

    pub fn open_agent(
        &mut self,
        scope: PreviewVaultScope,
        doc: PreviewDocRef,
        now: Instant,
    ) -> String {
        self.prune(now, true);
        let target = uuid::Uuid::new_v4().to_string();
        self.bindings.push((
            target.clone(),
            PreviewVaultBinding {
                scope,
                doc,
                is_user: false,
                expires_at: now + AGENT_BINDING_TTL,
            },
        ));
        target
    }

    pub fn open_user(&mut self, doc: PreviewDocRef, now: Instant) -> String {
        self.prune(now, true);
        let target = uuid::Uuid::new_v4().to_string();
        self.bindings.push((
            target.clone(),
            PreviewVaultBinding {
                scope: PreviewVaultScope::default(),
                doc,
                is_user: true,
                expires_at: now + USER_BINDING_TTL,
            },
        ));
        target
    }

    fn owns(binding: &PreviewVaultBinding, scope: &PreviewVaultScope) -> bool {
        if binding.is_user {
            scope.session_id.is_empty()
        } else {
            binding.scope.session_id == scope.session_id
                && binding.scope.connection_id == scope.connection_id
                && binding.scope.profile == scope.profile
        }
    }

    pub fn check_evaluate(
        &mut self,
        target: &str,
        scope: &PreviewVaultScope,
        live_doc: Option<&PreviewDocRef>,
        doc_ready: bool,
        session_active: bool,
        now: Instant,
    ) -> VaultEvalCheck {
        self.prune(now, false);
        let Some((_, binding)) = self.bindings.iter().find(|(t, _)| t == target) else {
            return VaultEvalCheck::Decline;
        };
        if !Self::owns(binding, scope) {
            return VaultEvalCheck::Decline;
        }
        if !doc_ready || live_doc != Some(&binding.doc) || (!binding.is_user && !session_active) {
            return VaultEvalCheck::Changed;
        }
        VaultEvalCheck::Proceed {
            pinned_generation: binding.doc.doc_generation,
            pinned_instance: binding.doc.webview_instance_id,
        }
    }

    pub fn close(&mut self, target: &str, scope: &PreviewVaultScope) -> bool {
        let Some(idx) = self
            .bindings
            .iter()
            .position(|(t, b)| t == target && Self::owns(b, scope))
        else {
            return false;
        };
        self.bindings.remove(idx);
        true
    }

    pub fn forget(&mut self, target: &str) {
        self.bindings.retain(|(t, _)| t != target);
    }

    pub fn clear(&mut self) {
        self.bindings.clear();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewVaultLogin {
    pub id: String,
    pub label: String,
    pub identifier: Option<String>,
    pub origin: Option<String>,
    pub allowed_origins: Vec<String>,
    pub backend: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewVaultSource {
    pub name: String,
    pub display_name: String,
    pub enabled: bool,
    pub needs_unlock: bool,
    pub unlocked: bool,
    pub installed: bool,
}

/// Exact origin match only (no parent-domain or wildcard matching, matching Hermes Desktop).
pub fn parse_vault_logins_for_origin(items: &[Value], page_origin: &str) -> Vec<PreviewVaultLogin> {
    items
        .iter()
        .filter_map(|item| {
            let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
            if kind != "login" {
                return None;
            }
            let id = item.get("id").and_then(Value::as_str)?.trim().to_string();
            if id.is_empty() {
                return None;
            }
            let origin = item
                .get("origin")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let allowed_origins: Vec<String> = item
                .get("allowed_origins")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let exact_match = origin.as_deref() == Some(page_origin)
                || allowed_origins.iter().any(|o| o == page_origin);
            if !exact_match {
                return None;
            }
            let label = item
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let identifier = item
                .get("identifier")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let backend = item
                .get("backend")
                .and_then(Value::as_str)
                .unwrap_or("local")
                .trim()
                .to_string();
            Some(PreviewVaultLogin {
                id,
                label,
                identifier,
                origin,
                allowed_origins,
                backend,
            })
        })
        .collect()
}

/// Filter to enabled, installed external managers that currently need unlocking.
pub fn parse_locked_vault_sources(sources: &[Value]) -> Vec<PreviewVaultSource> {
    sources
        .iter()
        .filter_map(|s| {
            let name = s.get("name").and_then(Value::as_str)?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            let enabled = s.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            let needs_unlock = s
                .get("needs_unlock")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let unlocked = s.get("unlocked").and_then(Value::as_bool).unwrap_or(false);
            let installed = s.get("installed").and_then(Value::as_bool).unwrap_or(false);
            if !(needs_unlock && enabled && installed && !unlocked) {
                return None;
            }
            let display_name = s
                .get("display_name")
                .and_then(Value::as_str)
                .filter(|d| !d.trim().is_empty())
                .unwrap_or(&name)
                .trim()
                .to_string();
            Some(PreviewVaultSource {
                name,
                display_name,
                enabled,
                needs_unlock,
                unlocked,
                installed,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_scope(conn: Option<&str>, profile: &str, sid: &str) -> PreviewVaultScope {
        PreviewVaultScope {
            connection_id: conn.map(str::to_string),
            profile: profile.to_string(),
            session_id: sid.to_string(),
        }
    }

    fn sample_doc(inst: u64, doc_gen: u64, tab: Option<&str>) -> PreviewDocRef {
        PreviewDocRef {
            webview_instance_id: inst,
            doc_generation: doc_gen,
            preview_tab_id: tab.map(str::to_string),
        }
    }

    #[test]
    fn agent_binding_open_evaluate_and_close() {
        let mut reg = PreviewVaultRegistry::default();
        let now = Instant::now();
        let scope = sample_scope(Some("local"), "default", "s1");
        let doc = sample_doc(1, 3, Some("tab-a"));
        let target = reg.open_agent(scope.clone(), doc.clone(), now);

        assert_eq!(
            reg.check_evaluate(&target, &scope, Some(&doc), true, true, now),
            VaultEvalCheck::Proceed {
                pinned_generation: 3,
                pinned_instance: 1,
            }
        );

        // Doc generation bump -> Changed
        let navigated = sample_doc(1, 4, Some("tab-a"));
        assert_eq!(
            reg.check_evaluate(&target, &scope, Some(&navigated), true, true, now),
            VaultEvalCheck::Changed
        );

        // Tab change -> Changed
        let other_tab = sample_doc(1, 3, Some("tab-b"));
        assert_eq!(
            reg.check_evaluate(&target, &scope, Some(&other_tab), true, true, now),
            VaultEvalCheck::Changed
        );

        // Not ready -> Changed
        assert_eq!(
            reg.check_evaluate(&target, &scope, Some(&doc), false, true, now),
            VaultEvalCheck::Changed
        );

        // Session no longer active -> Changed
        assert_eq!(
            reg.check_evaluate(&target, &scope, Some(&doc), true, false, now),
            VaultEvalCheck::Changed
        );

        // Foreign scope -> Decline
        let foreign = sample_scope(Some("local"), "other", "s1");
        assert_eq!(
            reg.check_evaluate(&target, &foreign, Some(&doc), true, true, now),
            VaultEvalCheck::Decline
        );
        assert!(!reg.close(&target, &foreign));

        // Unknown target -> Decline
        assert_eq!(
            reg.check_evaluate("missing", &scope, Some(&doc), true, true, now),
            VaultEvalCheck::Decline
        );

        // Owner close succeeds once
        assert!(reg.close(&target, &scope));
        assert!(!reg.close(&target, &scope));
    }

    #[test]
    fn user_binding_requires_sessionless_scope() {
        let mut reg = PreviewVaultRegistry::default();
        let now = Instant::now();
        let doc = sample_doc(2, 7, Some("tab-1"));
        let target = reg.open_user(doc.clone(), now);

        let with_session = sample_scope(Some("local"), "default", "s1");
        assert_eq!(
            reg.check_evaluate(&target, &with_session, Some(&doc), true, true, now),
            VaultEvalCheck::Decline
        );

        let sessionless = sample_scope(Some("local"), "default", "");
        assert_eq!(
            reg.check_evaluate(&target, &sessionless, Some(&doc), true, false, now),
            VaultEvalCheck::Proceed {
                pinned_generation: 7,
                pinned_instance: 2,
            }
        );

        reg.forget(&target);
        assert_eq!(
            reg.check_evaluate(&target, &sessionless, Some(&doc), true, false, now),
            VaultEvalCheck::Decline
        );
    }

    #[test]
    fn ttl_expiry_and_max_capacity_eviction() {
        let mut reg = PreviewVaultRegistry::default();
        let start = Instant::now();
        let doc = sample_doc(1, 1, None);
        let scope = sample_scope(None, "default", "s1");

        let first = reg.open_agent(scope.clone(), doc.clone(), start);
        for _ in 0..MAX_PREVIEW_VAULT_BINDINGS {
            let _ = reg.open_agent(scope.clone(), doc.clone(), start);
        }
        // Oldest binding was evicted.
        assert_eq!(
            reg.check_evaluate(&first, &scope, Some(&doc), true, true, start),
            VaultEvalCheck::Decline
        );

        let user_t = reg.open_user(doc.clone(), start);
        let expired = start + USER_BINDING_TTL + Duration::from_secs(1);
        let sessionless = PreviewVaultScope::default();
        assert_eq!(
            reg.check_evaluate(&user_t, &sessionless, Some(&doc), true, false, expired),
            VaultEvalCheck::Decline
        );
    }

    #[test]
    fn parses_exact_origin_logins_and_locked_sources() {
        let items = vec![
            json!({
                "id": "h1",
                "kind": "login",
                "label": "Example",
                "identifier": "alice@example.com",
                "origin": "https://example.com",
                "backend": "local"
            }),
            json!({
                "id": "h2",
                "kind": "login",
                "label": "Alt",
                "origin": "https://other.test",
                "allowed_origins": ["https://example.com"],
                "backend": "bitwarden"
            }),
            json!({
                "id": "h3",
                "kind": "login",
                "label": "Subdomain should not match",
                "origin": "https://sub.example.com",
                "backend": "local"
            }),
            json!({
                "id": "h4",
                "kind": "payment",
                "label": "Card",
                "origin": "https://example.com",
                "backend": "local"
            }),
        ];
        let logins = parse_vault_logins_for_origin(&items, "https://example.com");
        assert_eq!(logins.len(), 2);
        assert_eq!(logins[0].id, "h1");
        assert_eq!(logins[0].identifier.as_deref(), Some("alice@example.com"));
        assert_eq!(logins[1].id, "h2");
        assert_eq!(logins[1].backend, "bitwarden");

        let sources = vec![
            json!({
                "name": "local",
                "display_name": "Hermes vault",
                "enabled": true,
                "needs_unlock": false,
                "unlocked": true,
                "installed": true
            }),
            json!({
                "name": "bitwarden",
                "display_name": "Bitwarden",
                "enabled": true,
                "needs_unlock": true,
                "unlocked": false,
                "installed": true
            }),
            json!({
                "name": "onepassword",
                "display_name": "1Password",
                "enabled": true,
                "needs_unlock": true,
                "unlocked": false,
                "installed": false
            }),
        ];
        let locked = parse_locked_vault_sources(&sources);
        assert_eq!(locked.len(), 1);
        assert_eq!(locked[0].name, "bitwarden");
        assert_eq!(locked[0].display_name, "Bitwarden");
    }
}
