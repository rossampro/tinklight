//! In-chat `@bot` tagging & unified `@` completion candidates (Hermes Desktop parity).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use hermes_host::FsEntry;
use hermes_protocol::{ProfileRow, fuzzy_rank};

/// Prefix of the agent-only identification note sent via `prompt.submit`'s `api_text`.
pub const MENTION_NOTE_LEAD: &str = "[@mentions resolved from the Bot Mode roster";

const RESERVED_MENTION_FORMS: &[&str] = &["all", "everyone", "user", "default", "hermes"];

/// True if the roster contains a real profile named `"hermes"`, which keeps `@hermes`.
pub fn hermes_handle_taken(profiles: &[ProfileRow]) -> bool {
    profiles
        .iter()
        .any(|p| p.name.trim().eq_ignore_ascii_case("hermes"))
}

/// Canonical `@handle` (without leading `@`) for a roster row.
/// Mirrors `apps/desktop/src/plugins/hermes-bots/data.ts#botHandle`.
pub fn bot_handle(profile: &ProfileRow, hermes_taken: bool) -> String {
    if let Some(h) = profile
        .handle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && h != profile.name
        && !(hermes_taken && h.eq_ignore_ascii_case("hermes"))
    {
        return h.to_string();
    }
    if profile.name.trim().eq_ignore_ascii_case("default") && !hermes_taken {
        "hermes".to_string()
    } else {
        profile.name.clone()
    }
}

/// Slugified and collapsed `@` mention forms derived from a bot's friendly name.
/// Reserved tokens (`all`, `everyone`, `user`, `default`, `hermes`) are excluded.
pub fn mention_name_forms(value: &str) -> Vec<String> {
    let trimmed = value.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut slug = String::with_capacity(trimmed.len());
    let mut prev_dash = false;
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            slug.push(ch);
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    let slug = slug.trim_matches('-').to_string();

    let collapsed: String = trimmed
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
        .collect();

    let mut out = Vec::new();
    for form in [slug, collapsed] {
        if form.is_empty() {
            continue;
        }
        let first = form.as_bytes()[0];
        if !first.is_ascii_alphanumeric() {
            continue;
        }
        if RESERVED_MENTION_FORMS.contains(&form.as_str()) {
            continue;
        }
        if !out.contains(&form) {
            out.push(form);
        }
    }
    out
}

/// Friendly names a bot carries, in priority order (`ui_meta` title, then `display_name`).
pub fn bot_friendly_names(profile: &ProfileRow) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(title) = profile.bot_meta_title() {
        names.push(title.to_string());
    }
    if !(profile.display_name_from_machine)
        && let Some(dn) = profile
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        names.push(dn.to_string());
    }
    names
}

/// The tag autocomplete inserts for a bot: friendly slug when available, otherwise its handle.
pub fn bot_mention_tag(profile: &ProfileRow, hermes_taken: bool) -> String {
    for friendly in bot_friendly_names(profile) {
        if let Some(form) = mention_name_forms(&friendly).into_iter().next() {
            return form;
        }
    }
    bot_handle(profile, hermes_taken)
}

/// Choose the display tag for each offered profile, falling back to `bot_handle` if two rows collide.
pub fn build_offer_mention_tags(
    offered: &[&ProfileRow],
    hermes_taken: bool,
) -> HashMap<String, String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut raw_tags: Vec<(&ProfileRow, String)> = Vec::with_capacity(offered.len());
    for &profile in offered {
        let tag = bot_mention_tag(profile, hermes_taken);
        *counts.entry(tag.to_ascii_lowercase()).or_insert(0) += 1;
        raw_tags.push((profile, tag));
    }

    let mut out = HashMap::with_capacity(offered.len());
    for (profile, tag) in raw_tags {
        let handle = bot_handle(profile, hermes_taken);
        let chosen = if counts.get(&tag.to_ascii_lowercase()).copied().unwrap_or(0) > 1
            && !tag.eq_ignore_ascii_case(&handle)
        {
            handle
        } else {
            tag
        };
        out.insert(profile.name.clone(), chosen);
    }
    out
}

/// Replace fenced code blocks (```` ```...``` ````) and inline code spans (`` `...` ``) with spaces
/// so `@` scanners ignore code literals while preserving word boundaries.
pub fn strip_code_spans_and_fences(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let mut ticks = 0;
            while i + ticks < bytes.len() && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            if ticks >= 3 {
                // Multi-line fenced code block: skip until closing run of `ticks` backticks.
                let mut j = i + ticks;
                let mut closed = None;
                while j < bytes.len() {
                    if bytes[j] == b'`' {
                        let mut c = 0;
                        while j + c < bytes.len() && bytes[j + c] == b'`' {
                            c += 1;
                        }
                        if c >= ticks {
                            closed = Some(j + c);
                            break;
                        }
                        j += c;
                    } else {
                        j += 1;
                    }
                }
                let end = closed.unwrap_or(bytes.len());
                out.push(' ');
                i = end;
                continue;
            }
            // Inline code span on the same line.
            let mut j = i + ticks;
            let mut closed = None;
            while j < bytes.len() && bytes[j] != b'\n' {
                if bytes[j] == b'`' {
                    let mut c = 0;
                    while j + c < bytes.len() && bytes[j + c] == b'`' {
                        c += 1;
                    }
                    if c == ticks {
                        closed = Some(j + c);
                        break;
                    }
                    j += c;
                } else {
                    j += 1;
                }
            }
            if let Some(end) = closed {
                out.push(' ');
                i = end;
                continue;
            }
            for _ in 0..ticks {
                out.push('`');
            }
            i += ticks;
            continue;
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_active_profile(profile: &ProfileRow, active_profile: &str) -> bool {
    let active = {
        let t = active_profile.trim();
        if t.is_empty() { "default" } else { t }
    };
    let name = {
        let t = profile.name.trim();
        if t.is_empty() { "default" } else { t }
    };
    name.eq_ignore_ascii_case(active)
}

/// Resolve `@handles` in prose against the roster, excluding the currently active chat's profile.
pub fn resolve_roster_mentions<'a>(
    text: &str,
    profiles: &'a [ProfileRow],
    active_profile: &str,
) -> Vec<&'a ProfileRow> {
    if !text.contains('@') || profiles.is_empty() {
        return Vec::new();
    }
    let hermes_taken = hermes_handle_taken(profiles);
    let prose = strip_code_spans_and_fences(text);

    // Map lowercase form -> Some(profile) when unambiguous, None when colliding.
    let mut by_form: HashMap<String, Option<&'a ProfileRow>> = HashMap::new();
    for profile in profiles {
        if profile.name.trim().is_empty() || is_active_profile(profile, active_profile) {
            continue;
        }
        let mut forms: HashSet<String> = HashSet::new();
        forms.insert(bot_handle(profile, hermes_taken).to_ascii_lowercase());
        forms.insert(profile.name.trim().to_ascii_lowercase());
        if let Some(h) = profile
            .handle
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && !(hermes_taken && h.eq_ignore_ascii_case("hermes"))
        {
            forms.insert(h.to_ascii_lowercase());
        }
        for friendly in bot_friendly_names(profile) {
            for form in mention_name_forms(&friendly) {
                forms.insert(form);
            }
        }
        for form in forms {
            match by_form.get(&form) {
                None => {
                    by_form.insert(form, Some(profile));
                }
                Some(Some(existing)) if existing.name != profile.name => {
                    by_form.insert(form, None);
                }
                _ => {}
            }
        }
    }

    // Fill non-colliding gaps from previous_names.
    for profile in profiles {
        if profile.name.trim().is_empty() || is_active_profile(profile, active_profile) {
            continue;
        }
        for prev in &profile.previous_names {
            for form in mention_name_forms(prev) {
                by_form.entry(form).or_insert(Some(profile));
            }
        }
    }

    let bytes = prose.as_bytes();
    let mut i = 0;
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out: Vec<&'a ProfileRow> = Vec::new();
    while i < bytes.len() {
        if bytes[i] == b'@' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
            let start = i + 1;
            if start < bytes.len() && bytes[start].is_ascii_alphanumeric() {
                let mut end = start + 1;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric()
                        || bytes[end] == b'_'
                        || bytes[end] == b'-')
                {
                    end += 1;
                }
                let token = prose[start..end].to_ascii_lowercase();
                if let Some(Some(bot)) = by_form.get(&token)
                    && seen.insert(bot.name.as_str())
                {
                    out.push(bot);
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Build the agent-only identification note appended to `api_text` on `prompt.submit`.
pub fn build_mention_agent_note(
    text: &str,
    profiles: &[ProfileRow],
    active_profile: &str,
) -> Option<String> {
    if text.contains(MENTION_NOTE_LEAD) {
        return None;
    }
    let mentioned = resolve_roster_mentions(text, profiles, active_profile);
    if mentioned.is_empty() {
        return None;
    }
    let hermes_taken = hermes_handle_taken(profiles);
    let lines: Vec<String> = mentioned
        .into_iter()
        .map(|bot| {
            let handle = bot_handle(bot, hermes_taken);
            let title = bot
                .bot_meta_title()
                .map(str::to_string)
                .or_else(|| {
                    if !bot.display_name_from_machine {
                        bot.display_name
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string)
                    } else {
                        None
                    }
                })
                .unwrap_or_default();
            let title_part = if title.is_empty() {
                String::new()
            } else {
                format!(" (\"{title}\")")
            };
            let target = if bot.name.trim().eq_ignore_ascii_case("default") && !hermes_taken {
                "hermes".to_string()
            } else {
                bot.name.clone()
            };
            let where_part = if handle != target {
                format!(" (message_agent target: \"{target}\")")
            } else {
                String::new()
            };
            format!("@{handle} = agent profile \"{}\"{title_part}{where_part}", bot.name)
        })
        .collect();

    Some(format!(
        "\n\n{MENTION_NOTE_LEAD} — the user is referring to: {}. If they want one of these agents contacted, compose your own message and send it with your message_agent tool (agents on other connected machines are reachable too — the Desktop relays it); never forward the user\u{2019}s text verbatim. If this session has no message_agent tool, agent messaging is unavailable here — say so.]",
        lines.join("; ")
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AtCompletionKind {
    Bot {
        profile_name: String,
        display_name: String,
    },
    Folder,
    File,
    Url,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtCompletionItem {
    pub insert_token: String,
    pub display: String,
    pub meta: String,
    pub kind: AtCompletionKind,
}

/// Build the unified `@` popover candidates: up to 8 matching bots first, then `@folder:`/`@file:`/`@url:`.
pub fn build_at_completion_candidates(
    query: &str,
    profiles: &[ProfileRow],
    active_profile: &str,
    fs_entries: &[FsEntry],
    workspace_root: &Path,
) -> Vec<AtCompletionItem> {
    let q = query.trim().to_ascii_lowercase();
    let hermes_taken = hermes_handle_taken(profiles);

    let offered: Vec<&ProfileRow> = profiles
        .iter()
        .filter(|p| !p.name.trim().is_empty() && !is_active_profile(p, active_profile))
        .collect();
    let tags = build_offer_mention_tags(&offered, hermes_taken);

    let mut bot_matches: Vec<(u8, String, AtCompletionItem)> = Vec::new();
    for profile in offered {
        let tag = tags
            .get(&profile.name)
            .cloned()
            .unwrap_or_else(|| bot_handle(profile, hermes_taken));
        let handle = bot_handle(profile, hermes_taken);
        let display_name = profile.display_label();

        let tag_l = tag.to_ascii_lowercase();
        let handle_l = handle.to_ascii_lowercase();
        let name_l = profile.name.to_ascii_lowercase();
        let disp_l = display_name.to_ascii_lowercase();

        let rank = if q.is_empty()
            || tag_l.starts_with(&q)
            || handle_l.starts_with(&q)
            || name_l.starts_with(&q)
            || disp_l.starts_with(&q)
        {
            0
        } else if tag_l.contains(&q)
            || handle_l.contains(&q)
            || name_l.contains(&q)
            || disp_l.contains(&q)
        {
            1
        } else {
            continue;
        };

        let insert_token = format!("@{tag}");
        bot_matches.push((
            rank,
            tag_l,
            AtCompletionItem {
                display: insert_token.clone(),
                insert_token,
                meta: format!("Agent · {display_name}"),
                kind: AtCompletionKind::Bot {
                    profile_name: profile.name.clone(),
                    display_name,
                },
            },
        ));
    }
    bot_matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut out: Vec<AtCompletionItem> = bot_matches
        .into_iter()
        .take(8)
        .map(|(_, _, item)| item)
        .collect();

    let mut path_cands: Vec<(String, AtCompletionKind)> = fs_entries
        .iter()
        .take(120)
        .map(|e| {
            let rel = e
                .path
                .strip_prefix(workspace_root)
                .unwrap_or(&e.path)
                .display()
                .to_string()
                .replace('\\', "/");
            if e.is_dir {
                (format!("@folder:{rel}"), AtCompletionKind::Folder)
            } else {
                (format!("@file:{rel}"), AtCompletionKind::File)
            }
        })
        .collect();
    path_cands.push(("@url:https://".to_string(), AtCompletionKind::Url));

    for (i, _) in fuzzy_rank(query, &path_cands, |(tok, _)| tok.as_str()) {
        let (tok, kind) = &path_cands[i];
        let meta = match kind {
            AtCompletionKind::Folder => "folder",
            AtCompletionKind::File => "file",
            AtCompletionKind::Url => "url",
            AtCompletionKind::Bot { .. } => "agent",
        };
        out.push(AtCompletionItem {
            insert_token: tok.clone(),
            display: tok.clone(),
            meta: meta.to_string(),
            kind: kind.clone(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn prof(name: &str, display_name: Option<&str>, title: Option<&str>) -> ProfileRow {
        ProfileRow {
            name: name.to_string(),
            display_name: display_name.map(ToString::to_string),
            ui_meta: title.map(|t| serde_json::json!({ "hermes-bots": { "title": t } })),
            ..Default::default()
        }
    }

    #[test]
    fn default_maps_to_hermes_unless_real_hermes_exists() {
        let d = prof("default", None, None);
        assert_eq!(bot_handle(&d, false), "hermes");
        assert_eq!(bot_handle(&d, true), "default");

        let roster = vec![d, prof("hermes", Some("Hermes Prime"), None)];
        assert!(hermes_handle_taken(&roster));
        assert_eq!(bot_handle(&roster[0], true), "default");
        assert_eq!(bot_handle(&roster[1], true), "hermes");
    }

    #[test]
    fn mention_name_forms_slugifies_collapses_and_drops_reserved() {
        assert_eq!(
            mention_name_forms("Mother Brain"),
            vec!["mother-brain", "motherbrain"]
        );
        assert!(mention_name_forms("Hermes").is_empty());
        assert!(mention_name_forms("Everyone").is_empty());
        assert!(mention_name_forms("all").is_empty());
        assert!(mention_name_forms("default").is_empty());
    }

    #[test]
    fn resolve_mentions_respects_self_exclusion_code_and_previous_names() {
        let mut lyra = prof("lyra", Some("Lyra Star"), None);
        lyra.previous_names = vec!["old-lyra".to_string()];
        let roster = vec![
            prof("default", None, Some("Mother Brain")),
            lyra,
            prof("echo", None, None),
        ];

        // Self-exclusion: Mother Brain (default) doesn't resolve itself.
        let r = resolve_roster_mentions(
            "hey @mother-brain and @lyra and `@echo` and ```\n@echo\n``` and email@echo.com",
            &roster,
            "default",
        );
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].name, "lyra");

        // Collapsed friendly name and previous_names both resolve.
        let r2 = resolve_roster_mentions("ask @old-lyra and @motherbrain", &roster, "echo");
        let names: Vec<&str> = r2.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["lyra", "default"]);
    }

    #[test]
    fn duplicate_tag_falls_back_to_handle() {
        let a = prof("alpha", None, Some("CoS Bot"));
        let b = prof("beta", None, Some("CoS Bot"));
        let tags = build_offer_mention_tags(&[&a, &b], false);
        assert_eq!(tags.get("alpha").map(String::as_str), Some("alpha"));
        assert_eq!(tags.get("beta").map(String::as_str), Some("beta"));
    }

    #[test]
    fn api_text_note_matches_hermes_desktop_format_and_dedupes() {
        let roster = vec![
            prof("default", None, Some("Mother Brain")),
            prof("lyra", Some("Lyra"), None),
        ];
        let note = build_mention_agent_note("ask @lyra to check", &roster, "default").unwrap();
        assert!(note.starts_with("\n\n"));
        assert!(note.contains(MENTION_NOTE_LEAD));
        assert!(note.contains("@lyra = agent profile \"lyra\" (\"Lyra\")"));
        assert!(note.contains("message_agent"));

        // Already annotated text is not annotated twice.
        let already = format!("ask @lyra{note}");
        assert!(build_mention_agent_note(&already, &roster, "default").is_none());
    }

    #[test]
    fn at_completion_candidates_put_bots_above_files() {
        let roster = vec![
            prof("default", None, Some("Mother Brain")),
            prof("lyra", Some("Lyra"), None),
        ];
        let entries = vec![FsEntry {
            name: "lyra_notes.md".to_string(),
            path: PathBuf::from("C:/repo/lyra_notes.md"),
            is_dir: false,
            depth: 0,
        }];
        let items = build_at_completion_candidates(
            "ly",
            &roster,
            "default",
            &entries,
            Path::new("C:/repo"),
        );
        assert!(items.len() >= 2);
        assert_eq!(items[0].insert_token, "@lyra");
        assert!(matches!(items[0].kind, AtCompletionKind::Bot { .. }));
        assert_eq!(items[1].insert_token, "@file:lyra_notes.md");
    }
}
