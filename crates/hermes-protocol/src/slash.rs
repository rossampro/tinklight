use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::catalog::DESKTOP_SLASH_REGISTRY;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopActionId {
    New,
    Help,
    Clear,
    Skin,
    Stop,
    Title,
    Timestamps,
    Palette,
    Retry,
    History,
    Config,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopPickerId {
    Model,
    Session,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopUnavailableReason {
    Advanced,
    ComposerVoice,
    Messaging,
    Settings,
    Terminal,
}

impl DesktopUnavailableReason {
    pub fn from_registry(s: &str) -> Option<Self> {
        match s {
            "advanced" => Some(Self::Advanced),
            "composer-voice" => Some(Self::ComposerVoice),
            "messaging" => Some(Self::Messaging),
            "settings" => Some(Self::Settings),
            "terminal" => Some(Self::Terminal),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopCommandSurface {
    Action(DesktopActionId),
    Picker(DesktopPickerId),
    Exec,
    Unavailable(DesktopUnavailableReason),
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct CommandCatalogMeta {
    #[serde(default)]
    pub desktop: Option<String>,
    #[serde(default)]
    pub argument_mode: Option<String>,
    #[serde(default)]
    pub desktop_subcommands: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct CommandsCatalogResult {
    #[serde(default)]
    pub pairs: Vec<Vec<String>>,
    #[serde(default)]
    pub canon: HashMap<String, String>,
    #[serde(default)]
    pub commands: HashMap<String, CommandCatalogMeta>,
    #[serde(default)]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopSlashSuggestion {
    pub name: String,
    pub description: String,
    pub is_extension: bool,
}

/// Normalize to lowercase with leading `/` and hyphen spelling.
pub fn canonical_slash_name(input: &str) -> String {
    let trimmed = input.trim();
    let token = trimmed.split_whitespace().next().unwrap_or("");
    let bare = token.trim_start_matches('/').to_ascii_lowercase();
    if bare.is_empty() {
        return String::new();
    }
    format!("/{}", bare.replace('_', "-"))
}

const TS_ONLY_NO_DESKTOP_SURFACE: &[&str] = &["/density", "/details", "/logs", "/mouse", "/pets"];

pub fn lookup_registry_disposition(name: &str) -> Option<Option<&'static str>> {
    let canon = canonical_slash_name(name);
    DESKTOP_SLASH_REGISTRY
        .iter()
        .find(|(k, _)| *k == canon)
        .map(|(_, v)| *v)
}

pub fn lookup_command_surface(name: &str) -> DesktopCommandSurface {
    let canon = canonical_slash_name(name);
    match canon.as_str() {
        "/new" | "/reset" => return DesktopCommandSurface::Action(DesktopActionId::New),
        "/help" => return DesktopCommandSurface::Action(DesktopActionId::Help),
        "/skin" => return DesktopCommandSurface::Action(DesktopActionId::Skin),
        "/stop" => return DesktopCommandSurface::Action(DesktopActionId::Stop),
        "/title" => return DesktopCommandSurface::Action(DesktopActionId::Title),
        "/timestamps" | "/ts" => return DesktopCommandSurface::Action(DesktopActionId::Timestamps),
        "/palette" => return DesktopCommandSurface::Action(DesktopActionId::Palette),
        "/retry" => return DesktopCommandSurface::Action(DesktopActionId::Retry),
        "/history" => return DesktopCommandSurface::Action(DesktopActionId::History),
        "/config" => return DesktopCommandSurface::Action(DesktopActionId::Config),
        "/model" => return DesktopCommandSurface::Picker(DesktopPickerId::Model),
        "/resume" => return DesktopCommandSurface::Picker(DesktopPickerId::Session),
        _ => {}
    }

    if TS_ONLY_NO_DESKTOP_SURFACE.contains(&canon.as_str()) {
        return DesktopCommandSurface::Unavailable(DesktopUnavailableReason::Terminal);
    }

    if let Some(Some(reason)) = lookup_registry_disposition(&canon)
        && let Some(parsed) = DesktopUnavailableReason::from_registry(reason)
    {
        return DesktopCommandSurface::Unavailable(parsed);
    }

    DesktopCommandSurface::Exec
}

/// True for any command that is NOT a known built-in (user skills, quick commands, plugin commands).
/// Always flows through BOTH discovery/suggestions and execution!
pub fn is_desktop_slash_extension_command(name: &str) -> bool {
    let canon = canonical_slash_name(name);
    if canon.is_empty() {
        return false;
    }
    if TS_ONLY_NO_DESKTOP_SURFACE.contains(&canon.as_str()) {
        return false;
    }
    lookup_registry_disposition(&canon).is_none()
}

/// Execution gate: built-ins with a desktop surface AND all extension commands execute.
pub fn is_desktop_slash_command(name: &str) -> bool {
    let canon = canonical_slash_name(name);
    if canon.is_empty() {
        return false;
    }
    if is_desktop_slash_extension_command(&canon) {
        return true;
    }
    !matches!(
        lookup_command_surface(&canon),
        DesktopCommandSurface::Unavailable(_)
    )
}

/// Discovery/suggestion gate: hides terminal/messaging/advanced/hidden noise while keeping
/// user skills and quick commands visible.
pub fn is_desktop_slash_suggestion(name: &str) -> bool {
    let canon = canonical_slash_name(name);
    if canon.is_empty() {
        return false;
    }
    if is_desktop_slash_extension_command(&canon) {
        return true;
    }
    !matches!(
        lookup_command_surface(&canon),
        DesktopCommandSurface::Unavailable(_)
    )
}

/// Offline fallback suggestions built from the generated desktop slash registry.
pub fn offline_slash_suggestions() -> Vec<DesktopSlashSuggestion> {
    let mut out = Vec::new();
    for (name, _) in DESKTOP_SLASH_REGISTRY {
        if is_desktop_slash_suggestion(name) {
            out.push(DesktopSlashSuggestion {
                name: (*name).to_string(),
                description: default_description(name).to_string(),
                is_extension: false,
            });
        }
    }
    out
}

/// Filter a live `commands.catalog` response using the same curation invariants.
pub fn filter_desktop_catalog_suggestions(
    catalog: &CommandsCatalogResult,
) -> Vec<DesktopSlashSuggestion> {
    let mut out = Vec::new();
    for pair in &catalog.pairs {
        let Some(raw_name) = pair.first() else {
            continue;
        };
        let desc = pair.get(1).cloned().unwrap_or_default();
        let canon = canonical_slash_name(raw_name);
        if canon.is_empty() {
            continue;
        }
        let is_ext = is_desktop_slash_extension_command(&canon);
        let allowed_by_meta = catalog
            .commands
            .get(&canon)
            .and_then(|m| m.desktop.as_deref())
            .is_none_or(|d| d.is_empty() || d == "desktop");
        if is_ext || (is_desktop_slash_suggestion(&canon) && allowed_by_meta) {
            out.push(DesktopSlashSuggestion {
                name: canon,
                description: desc,
                is_extension: is_ext,
            });
        }
    }
    if out.is_empty() {
        return offline_slash_suggestions();
    }
    out
}

fn default_description(name: &str) -> &'static str {
    match name {
        "/new" => "Start a new chat",
        "/model" => "Switch model",
        "/resume" => "Switch or resume session",
        "/help" => "Show available commands",
        "/status" => "Show gateway & session status",
        "/context" => "Inspect current context usage",
        "/usage" => "Show token usage",
        "/compact" | "/compress" => "Compress conversation context",
        "/stop" => "Stop the active turn",
        "/retry" => "Retry the last turn",
        "/title" => "Set or show session title",
        "/skin" => "Switch visual skin",
        "/timestamps" | "/ts" => "Toggle message timestamps",
        "/palette" => "Open command palette",
        "/version" => "Show Hermes version",
        "/whoami" => "Show current profile & identity",
        "/save" => "Save session transcript",
        "/diff" => "Show workspace diff",
        "/review" => "Review git changes",
        _ => "",
    }
}
