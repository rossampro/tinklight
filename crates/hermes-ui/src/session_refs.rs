//! Pure parser & linkifier for `@session:<profile>/<id>` references (Hermes Desktop parity).

use std::collections::HashSet;

use crate::bot_mentions::strip_code_spans_and_fences;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRef {
    pub raw_value: String,
    pub profile: Option<String>,
    pub session_id: String,
}

fn unwrap_quotes(raw: &str) -> Option<&str> {
    if raw.len() < 2 {
        return None;
    }
    let bytes = raw.as_bytes();
    let head = bytes[0];
    let tail = bytes[raw.len() - 1];
    if (head == b'`' && tail == b'`')
        || (head == b'"' && tail == b'"')
        || (head == b'\'' && tail == b'\'')
    {
        Some(&raw[1..raw.len() - 1])
    } else {
        None
    }
}

fn is_trailing_punct(ch: char) -> bool {
    matches!(ch, ',' | '.' | ';' | ':' | '!' | '?' | ')' | ']' | '}')
}

fn split_session_ref_value(raw: &str) -> (&str, &str) {
    if let Some(quoted) = unwrap_quotes(raw) {
        return (quoted, "");
    }
    let trimmed = raw.trim_end_matches(is_trailing_punct);
    (trimmed, &raw[trimmed.len()..])
}

/// Split `<profile>/<id>` (or bare `<id>`) into a `SessionRef`.
pub fn parse_session_ref_value(value: &str) -> Option<SessionRef> {
    let inner = unwrap_quotes(value.trim()).unwrap_or_else(|| value.trim());
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(slash) = trimmed.find('/') {
        let profile = trimmed[..slash].trim();
        let session_id = trimmed[slash + 1..].trim();
        if session_id.is_empty() {
            return None;
        }
        Some(SessionRef {
            raw_value: trimmed.to_string(),
            profile: (!profile.is_empty()).then(|| profile.to_string()),
            session_id: session_id.to_string(),
        })
    } else {
        Some(SessionRef {
            raw_value: trimmed.to_string(),
            profile: None,
            session_id: trimmed.to_string(),
        })
    }
}

/// Short identifying label before (or without) a resolved session title.
pub fn session_ref_fallback_label(value: &str) -> String {
    let Some(parsed) = parse_session_ref_value(value) else {
        return value.to_string();
    };
    let sid = parsed.session_id;
    if sid.chars().count() > 10 {
        let prefix: String = sid.chars().take(8).collect();
        format!("{prefix}…")
    } else {
        sid
    }
}

/// Percent-decode a `#session/...` fragment value.
pub fn decode_session_href_value(encoded: &str) -> String {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn encode_session_href_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

fn is_valid_session_ref_prefix(text: &str, start: usize) -> bool {
    if start == 0 {
        return true;
    }
    if text[..start].ends_with("](") {
        return false;
    }
    let Some(prev) = text[..start].chars().next_back() else {
        return true;
    };
    !(prev.is_alphanumeric() || prev == '_' || prev == '/')
}

/// Extract unique `@session:<profile>/<id>` (and `#session/<encoded>`) refs outside code blocks/spans.
pub fn extract_session_refs(text: &str) -> Vec<SessionRef> {
    if !text.contains("@session:") && !text.contains("#session/") {
        return Vec::new();
    }
    let prose = strip_code_spans_and_fences(text);
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();

    // Bare `@session:<value>` tokens.
    let mut offset = 0;
    while let Some(rel) = prose[offset..].find("@session:") {
        let abs = offset + rel;
        let val_start = abs + "@session:".len();
        if is_valid_session_ref_prefix(&prose, abs) {
            let tail = &prose[val_start..];
            let token_end = find_ref_token_end(tail);
            if token_end > 0 {
                let (value, _) = split_session_ref_value(&tail[..token_end]);
                if let Some(parsed) = parse_session_ref_value(value)
                    && seen.insert(parsed.raw_value.clone())
                {
                    out.push(parsed);
                }
                offset = val_start + token_end;
                continue;
            }
        }
        offset = val_start;
    }

    // Markdown `[label](#session/<encoded>)` links.
    let mut offset2 = 0;
    while let Some(rel) = prose[offset2..].find("](#session/") {
        let val_start = offset2 + rel + "](#session/".len();
        if let Some(close) = prose[val_start..].find(')') {
            let encoded = &prose[val_start..val_start + close];
            let decoded = decode_session_href_value(encoded);
            if let Some(parsed) = parse_session_ref_value(&decoded)
                && seen.insert(parsed.raw_value.clone())
            {
                out.push(parsed);
            }
            offset2 = val_start + close + 1;
        } else {
            break;
        }
    }

    out
}

fn find_ref_token_end(tail: &str) -> usize {
    let bytes = tail.as_bytes();
    if bytes.is_empty() {
        return 0;
    }
    let first = bytes[0];
    if matches!(first, b'`' | b'"' | b'\'')
        && let Some(close) = tail[1..].find(first as char)
    {
        let span = &tail[1..1 + close];
        if !span.contains('\n') {
            return close + 2;
        }
    }
    tail.find(char::is_whitespace).unwrap_or(tail.len())
}

/// Rewrite bare `@session:<value>` tokens outside code fences and inline code into
/// `[<resolved_title>](#session/<encoded>)`, preserving trailing punctuation.
pub fn linkify_session_refs_with_titles(
    text: &str,
    resolve_title: &dyn Fn(&SessionRef) -> String,
) -> String {
    if !text.contains("@session:") {
        return text.to_string();
    }

    let mut out = String::with_capacity(text.len());
    let mut in_fence = false;
    for chunk in text.split_inclusive('\n') {
        let line = chunk.strip_suffix('\n').unwrap_or(chunk);
        let has_nl = chunk.ends_with('\n');
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            out.push_str(chunk);
            continue;
        }
        if in_fence || !line.contains("@session:") {
            out.push_str(chunk);
            continue;
        }

        // Preserve inline code spans verbatim.
        let mut pos = 0;
        let bytes = line.as_bytes();
        while pos < bytes.len() {
            if bytes[pos] == b'`'
                && let Some(rel_end) = line[pos + 1..].find('`')
            {
                let end = pos + 1 + rel_end + 1;
                out.push_str(&line[pos..end]);
                pos = end;
                continue;
            }
            let next_tick = line[pos..].find('`').map(|r| pos + r).unwrap_or(bytes.len());
            let segment = &line[pos..next_tick];
            rewrite_segment(segment, resolve_title, &mut out);
            pos = next_tick;
        }
        if has_nl {
            out.push('\n');
        }
    }
    out
}

fn rewrite_segment(
    segment: &str,
    resolve_title: &dyn Fn(&SessionRef) -> String,
    out: &mut String,
) {
    let mut offset = 0;
    while let Some(rel) = segment[offset..].find("@session:") {
        let abs = offset + rel;
        let val_start = abs + "@session:".len();
        if is_valid_session_ref_prefix(segment, abs) {
            let tail = &segment[val_start..];
            let token_end = find_ref_token_end(tail);
            if token_end > 0 {
                let (value, trailing) = split_session_ref_value(&tail[..token_end]);
                if let Some(parsed) = parse_session_ref_value(value) {
                    let raw_label = resolve_title(&parsed);
                    let escaped_label = raw_label
                        .replace('\\', "\\\\")
                        .replace('[', "\\[")
                        .replace(']', "\\]");
                    let href = encode_session_href_value(&parsed.raw_value);
                    out.push_str(&segment[offset..abs]);
                    out.push('[');
                    out.push_str(&escaped_label);
                    out.push_str("](#session/");
                    out.push_str(&href);
                    out.push(')');
                    out.push_str(trailing);
                    offset = val_start + token_end;
                    continue;
                }
            }
        }
        out.push_str(&segment[offset..val_start]);
        offset = val_start;
    }
    out.push_str(&segment[offset..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_profile_and_bare_session_refs() {
        let r = parse_session_ref_value("default/local-3d6c54b7f1").unwrap();
        assert_eq!(r.profile.as_deref(), Some("default"));
        assert_eq!(r.session_id, "local-3d6c54b7f1");
        assert_eq!(session_ref_fallback_label(&r.raw_value), "local-3d…");

        let bare = parse_session_ref_value("abc123").unwrap();
        assert_eq!(bare.profile, None);
        assert_eq!(bare.session_id, "abc123");
        assert_eq!(session_ref_fallback_label(&bare.raw_value), "abc123");
    }

    #[test]
    fn extracts_session_refs_ignoring_code_and_punctuation() {
        let text = "From Ross HQ: @session:default/local-3d6c54b7f102f382. \
                    Skip `@session:default/ignored` and foo@session:default/nope.\n\
                    ```\n@session:default/fenced\n```";
        let refs = extract_session_refs(text);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].profile.as_deref(), Some("default"));
        assert_eq!(refs[0].session_id, "local-3d6c54b7f102f382");
    }

    #[test]
    fn linkifies_bare_session_refs_preserving_punctuation_and_code() {
        let text = "See @session:default/local-3d6c54b7f102f382. Keep `@session:default/code`.";
        let out = linkify_session_refs_with_titles(text, &|r| {
            if r.session_id == "local-3d6c54b7f102f382" {
                "Ross HQ".to_string()
            } else {
                session_ref_fallback_label(&r.raw_value)
            }
        });
        assert_eq!(
            out,
            "See [Ross HQ](#session/default/local-3d6c54b7f102f382). Keep `@session:default/code`."
        );
    }
}
