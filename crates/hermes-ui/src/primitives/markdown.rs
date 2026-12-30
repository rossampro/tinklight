use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClipboardItem, FontStyle, FontWeight, HighlightStyle, Hsla, Image,
    ImageFormat, ImageSource, InteractiveText, ObjectFit, SharedString, StrikethroughStyle,
    StyledText, UnderlineStyle, Window, div, img, prelude::*, px, rgb,
};
use hermes_protocol::decode_base64;
use hermes_theme::{FONT_MONO, PortalPalette, TYPE_COMPACT, TYPE_META, ThemeMode, to_hsla};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::primitives::selectable_text::{
    SelectFocusCallback, SharedChatSelection, render_selectable_text,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SpanStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: bool,
}

impl SpanStyle {
    fn is_plain(self) -> bool {
        !self.bold && !self.italic && !self.strike && !self.code && !self.link
    }

    fn merge(self, other: Self) -> Self {
        Self {
            bold: self.bold || other.bold,
            italic: self.italic || other.italic,
            strike: self.strike || other.strike,
            code: self.code || other.code,
            link: self.link || other.link,
        }
    }

    fn to_highlight(self, palette: &PortalPalette) -> HighlightStyle {
        let mut h = HighlightStyle::default();
        if self.bold {
            h.font_weight = Some(FontWeight::BOLD);
        }
        if self.italic {
            h.font_style = Some(FontStyle::Italic);
        }
        if self.strike {
            h.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.0),
                color: Some(to_hsla(palette.text_tertiary)),
            });
        }
        if self.code {
            h.background_color = Some(to_hsla(palette.code_bg));
            h.color = Some(to_hsla(palette.text_brand));
        }
        if self.link {
            h.color = Some(to_hsla(palette.text_brand));
            h.underline = Some(UnderlineStyle {
                thickness: px(1.0),
                color: Some(to_hsla(palette.text_brand)),
                wavy: false,
            });
        }
        h
    }
}

#[derive(Debug, Clone, Default)]
struct RichText {
    text: String,
    spans: Vec<(Range<usize>, SpanStyle)>,
    links: Vec<(Range<usize>, String)>,
}

impl RichText {
    fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    fn trim(&mut self) {
        let lead = self.text.len() - self.text.trim_start().len();
        let trimmed_end = self.text.trim_end().len();
        if lead == 0 && trimmed_end == self.text.len() {
            return;
        }
        if lead >= trimmed_end {
            self.text.clear();
            self.spans.clear();
            self.links.clear();
            return;
        }
        self.text = self.text[lead..trimmed_end].to_string();
        let new_len = self.text.len();
        self.spans = self
            .spans
            .drain(..)
            .filter_map(|(r, st)| {
                let s = r.start.saturating_sub(lead);
                let e = r.end.saturating_sub(lead).min(new_len);
                (s < e).then_some((s..e, st))
            })
            .collect();
        self.links = self
            .links
            .drain(..)
            .filter_map(|(r, url)| {
                let s = r.start.saturating_sub(lead);
                let e = r.end.saturating_sub(lead).min(new_len);
                (s < e).then_some((s..e, url))
            })
            .collect();
    }

    fn add_bare_autolinks(&mut self) {
        let bytes = self.text.as_bytes();
        let mut i = 0;
        let mut extra_links = Vec::new();
        while i < bytes.len() {
            let rest = &self.text[i..];
            let scheme_len = if rest.starts_with("https://") {
                8
            } else if rest.starts_with("http://") {
                7
            } else {
                let step = rest.chars().next().map_or(1, char::len_utf8);
                i += step;
                continue;
            };
            let start = i;
            let mut end = start + scheme_len;
            while end < bytes.len() {
                let b = bytes[end];
                if b.is_ascii_whitespace() || matches!(b, b'<' | b'>' | b'"' | b'\'') {
                    break;
                }
                end += 1;
            }
            while end > start + scheme_len
                && matches!(
                    bytes[end - 1],
                    b'.' | b',' | b';' | b':' | b')' | b']' | b'!' | b'?'
                )
            {
                end -= 1;
            }
            if end > start + scheme_len {
                let overlaps_link = self
                    .links
                    .iter()
                    .any(|(r, _)| r.start < end && r.end > start);
                let overlaps_code = self
                    .spans
                    .iter()
                    .any(|(r, st)| st.code && r.start < end && r.end > start);
                if !overlaps_link && !overlaps_code {
                    let url = self.text[start..end].to_string();
                    extra_links.push((start..end, url));
                }
            }
            i = end.max(start + 1);
        }
        for (range, url) in extra_links {
            self.spans.push((
                range.clone(),
                SpanStyle {
                    link: true,
                    ..Default::default()
                },
            ));
            self.links.push((range, url));
        }
        self.links.sort_by_key(|(r, _)| r.start);
    }

    fn finalize(mut self) -> Self {
        self.trim();
        self.add_bare_autolinks();
        self.spans = flatten_styled_runs(self.text.len(), &self.spans);
        self
    }

    fn clear(&mut self) {
        self.text.clear();
        self.spans.clear();
        self.links.clear();
    }
}

/// Flatten possibly overlapping inline style spans into sorted, disjoint, non-empty byte ranges.
fn flatten_styled_runs(
    text_len: usize,
    spans: &[(Range<usize>, SpanStyle)],
) -> Vec<(Range<usize>, SpanStyle)> {
    if text_len == 0 || spans.is_empty() {
        return Vec::new();
    }
    let mut bounds = Vec::with_capacity(spans.len() * 2 + 2);
    for (r, st) in spans {
        if st.is_plain() {
            continue;
        }
        let s = r.start.min(text_len);
        let e = r.end.min(text_len);
        if s < e {
            bounds.push(s);
            bounds.push(e);
        }
    }
    if bounds.is_empty() {
        return Vec::new();
    }
    bounds.sort_unstable();
    bounds.dedup();

    let mut out: Vec<(Range<usize>, SpanStyle)> = Vec::new();
    for pair in bounds.windows(2) {
        let s = pair[0];
        let e = pair[1];
        if s >= e {
            continue;
        }
        let mut merged = SpanStyle::default();
        for (r, st) in spans {
            if r.start <= s && r.end >= e {
                merged = merged.merge(*st);
            }
        }
        if merged.is_plain() {
            continue;
        }
        if let Some((last_r, last_st)) = out.last_mut()
            && last_r.end == s
            && *last_st == merged
        {
            last_r.end = e;
        } else {
            out.push((s..e, merged));
        }
    }
    out
}

enum Block {
    Paragraph(RichText),
    Heading(u8, RichText),
    Code { lang: String, code: String },
    Bullet(RichText),
    Quote(RichText),
    Table { headers: Vec<RichText>, rows: Vec<Vec<RichText>> },
    Image { alt: String, dest: String },
    MediaFile { label: String, path: PathBuf },
}

/// Decode `%XX` UTF-8 percent-encoding sequences cleanly.
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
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

/// Normalize `file://`, `#media:`, or bare Windows/POSIX local paths into a `PathBuf`.
pub fn normalize_local_media_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw
        .trim()
        .trim_matches(|c| c == '"' || c == '\'' || c == '`');
    if trimmed.is_empty() {
        return None;
    }
    let decoded = if let Some(rest) = trimmed.strip_prefix("#media:") {
        percent_decode(rest)
    } else if let Some(rest) = trimmed.strip_prefix("file:///") {
        let dec = percent_decode(rest);
        // On Windows, `file:///C:/foo.png` becomes `C:/foo.png`; on POSIX preserve leading `/`.
        let is_win_drive = dec.len() >= 2
            && dec.as_bytes()[0].is_ascii_alphabetic()
            && dec.as_bytes()[1] == b':';
        if is_win_drive { dec } else { format!("/{dec}") }
    } else if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("data:")
    {
        return None;
    } else {
        trimmed.to_string()
    };
    let candidate = decoded.trim();
    if candidate.is_empty() {
        return None;
    }
    let p = PathBuf::from(candidate);
    if p.is_absolute() || candidate.contains('/') || candidate.contains('\\') {
        Some(p)
    } else {
        None
    }
}

fn image_format_from_ext(ext: &str) -> Option<ImageFormat> {
    match ext.to_ascii_lowercase().as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "webp" => Some(ImageFormat::Webp),
        "gif" => Some(ImageFormat::Gif),
        _ => None,
    }
}

fn is_image_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .and_then(image_format_from_ext)
        .is_some()
}

/// Extract unique `http://` / `https://` markdown image URLs in document order.
pub fn extract_remote_image_urls(markdown: &str) -> Vec<String> {
    extract_remote_image_refs(markdown, false)
}

/// Extract unique remote image URLs, and (when `include_remote_paths` is true)
/// non-local filesystem image paths from markdown images and `MEDIA:`/`#media:` refs.
pub fn extract_remote_image_refs(markdown: &str, include_remote_paths: bool) -> Vec<String> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TABLES);
    let mut seen = HashSet::new();
    let mut urls = Vec::new();
    for ev in Parser::new_ext(markdown, opts) {
        if let Event::Start(Tag::Image { dest_url, .. }) = ev {
            let url = dest_url.trim().to_string();
            if url.starts_with("https://") || url.starts_with("http://") {
                if seen.insert(url.clone()) {
                    urls.push(url);
                }
            } else if include_remote_paths
                && let Some(p) = normalize_local_media_path(&url)
                && is_image_path(&p)
                && !p.is_file()
                && seen.insert(url.clone())
            {
                urls.push(url);
            }
        }
    }
    if include_remote_paths {
        let mut in_fence = false;
        for line in markdown.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") {
                in_fence = !in_fence;
                continue;
            }
            if !in_fence && (line.contains("MEDIA:") || line.contains("](#media:")) {
                let (refs, _) = extract_media_refs_from_line(line);
                for (_, dest) in refs {
                    let key = dest.trim().to_string();
                    if let Some(p) = normalize_local_media_path(&key)
                        && is_image_path(&p)
                        && !p.is_file()
                        && seen.insert(key.clone())
                    {
                        urls.push(key);
                    }
                }
            }
        }
    }
    urls
}

/// Resolve a `data:image/...;base64,...` URI or existing local image file into a GPUI `ImageSource`.
pub fn resolve_image_source(raw: &str) -> Option<(ImageSource, Option<PathBuf>, String)> {
    let trimmed = raw
        .trim()
        .trim_matches(|c| c == '"' || c == '\'' || c == '`');
    if let Some(rest) = trimmed.strip_prefix("data:image/")
        && let Some((fmt_str, b64)) = rest.split_once(";base64,")
    {
        let fmt = image_format_from_ext(fmt_str.split('+').next().unwrap_or(fmt_str))?;
        let bytes = decode_base64(b64)?;
        let source = ImageSource::Image(Arc::new(Image::from_bytes(fmt, bytes)));
        return Some((source, None, format!("image.{fmt_str}")));
    }
    let path = normalize_local_media_path(trimmed)?;
    if !is_image_path(&path) || !path.is_file() {
        return None;
    }
    let label = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("image")
        .to_string();
    Some((ImageSource::from(path.clone()), Some(path), label))
}

/// Extract `MEDIA:<path>` directives and `[label](#media:<encoded>)` links from one line.
/// Returns `(label, raw_dest)` pairs plus the remaining non-media prose.
pub fn extract_media_refs_from_line(line: &str) -> (Vec<(String, String)>, String) {
    let mut refs = Vec::new();
    let trimmed = line.trim();

    if let Some(pos) = trimmed.find("MEDIA:") {
        let before = trimmed[..pos].trim_end();
        let after = trimmed[pos + "MEDIA:".len()..].trim();
        let (path_part, trailing) = if let Some(rest) = after.strip_prefix('"') {
            match rest.find('"') {
                Some(end) => (rest[..end].to_string(), rest[end + 1..].trim().to_string()),
                None => (rest.to_string(), String::new()),
            }
        } else if let Some(rest) = after.strip_prefix('\'') {
            match rest.find('\'') {
                Some(end) => (rest[..end].to_string(), rest[end + 1..].trim().to_string()),
                None => (rest.to_string(), String::new()),
            }
        } else {
            // Preserve spaces in Windows/POSIX file paths when MEDIA: occupies the tail of the line.
            (after.to_string(), String::new())
        };
        if !path_part.is_empty() {
            let label = PathBuf::from(&path_part)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("media")
                .to_string();
            refs.push((label, path_part));
            let mut remainder = before.to_string();
            if !trailing.is_empty() {
                if !remainder.is_empty() {
                    remainder.push(' ');
                }
                remainder.push_str(&trailing);
            }
            return (refs, remainder);
        }
    }

    // Parse `[label](#media:<encoded>)` markdown links inline.
    let mut rest = line;
    let mut remainder = String::new();
    while let Some(open_br) = rest.find('[') {
        let after_open = &rest[open_br + 1..];
        let Some(close_br) = after_open.find("](#media:") else {
            remainder.push_str(&rest[..open_br + 1]);
            rest = after_open;
            continue;
        };
        let label = after_open[..close_br].to_string();
        let after_scheme = &after_open[close_br + "](#media:".len()..];
        let Some(close_paren) = after_scheme.find(')') else {
            remainder.push_str(&rest[..open_br + 1]);
            rest = after_open;
            continue;
        };
        let encoded = &after_scheme[..close_paren];
        remainder.push_str(&rest[..open_br]);
        refs.push((label, format!("#media:{encoded}")));
        rest = &after_scheme[close_paren + 1..];
    }
    remainder.push_str(rest);
    (refs, remainder.trim().to_string())
}

fn parse_blocks(input: &str) -> Vec<Block> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TABLES);

    // Pre-split outside fenced code blocks so `MEDIA:<path>` and `[...](#media:...)` become native cards.
    let mut blocks = Vec::new();
    let mut prose_buf = String::new();
    let mut in_fence = false;
    for line in input.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            prose_buf.push_str(line);
            prose_buf.push('\n');
            continue;
        }
        if !in_fence && (line.contains("MEDIA:") || line.contains("](#media:")) {
            let (refs, remainder) = extract_media_refs_from_line(line);
            if !refs.is_empty() {
                if !remainder.is_empty() {
                    prose_buf.push_str(&remainder);
                    prose_buf.push('\n');
                }
                if !prose_buf.trim().is_empty() {
                    parse_markdown_chunk(&prose_buf, opts, &mut blocks);
                    prose_buf.clear();
                }
                for (label, dest) in refs {
                    if let Some(p) = normalize_local_media_path(&dest)
                        && !is_image_path(&p)
                    {
                        blocks.push(Block::MediaFile { label, path: p });
                    } else {
                        blocks.push(Block::Image { alt: label, dest });
                    }
                }
                continue;
            }
        }
        prose_buf.push_str(line);
        prose_buf.push('\n');
    }
    if !prose_buf.trim().is_empty() {
        parse_markdown_chunk(&prose_buf, opts, &mut blocks);
    }
    blocks
}

fn parse_markdown_chunk(input: &str, opts: Options, blocks: &mut Vec<Block>) {
    let parser = Parser::new_ext(input, opts);

    let mut buf = RichText::default();
    let mut heading_level: Option<u8> = None;
    let mut in_code: Option<(String, String)> = None;
    let mut in_image: Option<(String, String)> = None;
    let mut in_list_item = false;
    let mut in_quote = false;

    // Inline style stack entries: (start_byte_offset, style_kind)
    let mut bold_starts: Vec<usize> = Vec::new();
    let mut italic_starts: Vec<usize> = Vec::new();
    let mut strike_starts: Vec<usize> = Vec::new();
    let mut link_starts: Vec<(usize, String)> = Vec::new();

    // Table state
    let mut in_table = false;
    let mut in_table_head = false;
    let mut table_headers: Vec<RichText> = Vec::new();
    let mut table_rows: Vec<Vec<RichText>> = Vec::new();
    let mut current_row: Vec<RichText> = Vec::new();
    let mut in_cell = false;

    for ev in parser {
        match ev {
            Event::Start(Tag::Image { dest_url, .. }) => {
                if !in_table {
                    flush_text(blocks, &mut buf, heading_level, in_list_item, in_quote);
                }
                in_image = Some((dest_url.to_string(), String::new()));
            }
            Event::End(TagEnd::Image) => {
                if let Some((dest, alt)) = in_image.take() {
                    if in_table {
                        buf.text.push_str(&alt);
                    } else {
                        blocks.push(Block::Image { alt, dest });
                    }
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                flush_text(blocks, &mut buf, heading_level, in_list_item, in_quote);
                heading_level = Some(level as u8);
            }
            Event::End(TagEnd::Heading(_)) => {
                if !buf.is_blank() {
                    let rt = std::mem::take(&mut buf).finalize();
                    blocks.push(Block::Heading(heading_level.unwrap_or(2), rt));
                }
                buf.clear();
                heading_level = None;
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush_text(blocks, &mut buf, heading_level, in_list_item, in_quote);
                let lang = match kind {
                    CodeBlockKind::Fenced(l) => l.to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                in_code = Some((lang, String::new()));
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((lang, code)) = in_code.take() {
                    blocks.push(Block::Code {
                        lang,
                        code: code.trim_end_matches('\n').to_string(),
                    });
                }
            }
            Event::Start(Tag::Table(_)) => {
                flush_text(blocks, &mut buf, heading_level, in_list_item, in_quote);
                in_table = true;
                table_headers.clear();
                table_rows.clear();
            }
            Event::End(TagEnd::Table) => {
                in_table = false;
                in_table_head = false;
                if !table_headers.is_empty() || !table_rows.is_empty() {
                    blocks.push(Block::Table {
                        headers: std::mem::take(&mut table_headers),
                        rows: std::mem::take(&mut table_rows),
                    });
                }
            }
            Event::Start(Tag::TableHead) => {
                in_table_head = true;
                current_row.clear();
            }
            Event::End(TagEnd::TableHead) => {
                in_table_head = false;
                table_headers = std::mem::take(&mut current_row);
            }
            Event::Start(Tag::TableRow) => {
                current_row.clear();
            }
            Event::End(TagEnd::TableRow) => {
                if !in_table_head && !current_row.is_empty() {
                    table_rows.push(std::mem::take(&mut current_row));
                }
            }
            Event::Start(Tag::TableCell) => {
                in_cell = true;
                buf.clear();
                bold_starts.clear();
                italic_starts.clear();
                strike_starts.clear();
                link_starts.clear();
            }
            Event::End(TagEnd::TableCell) => {
                in_cell = false;
                current_row.push(std::mem::take(&mut buf).finalize());
            }
            Event::Start(Tag::Item) => {
                flush_text(blocks, &mut buf, heading_level, in_list_item, in_quote);
                in_list_item = true;
            }
            Event::End(TagEnd::Item) => {
                if !buf.is_blank() {
                    let rt = std::mem::take(&mut buf).finalize();
                    blocks.push(Block::Bullet(rt));
                }
                buf.clear();
                in_list_item = false;
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush_text(blocks, &mut buf, heading_level, in_list_item, in_quote);
                in_quote = true;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                if !buf.is_blank() {
                    let rt = std::mem::take(&mut buf).finalize();
                    blocks.push(Block::Quote(rt));
                }
                buf.clear();
                in_quote = false;
            }
            Event::Start(Tag::Strong) => {
                bold_starts.push(buf.text.len());
            }
            Event::End(TagEnd::Strong) => {
                if let Some(s) = bold_starts.pop()
                    && s < buf.text.len()
                {
                    buf.spans.push((
                        s..buf.text.len(),
                        SpanStyle {
                            bold: true,
                            ..Default::default()
                        },
                    ));
                }
            }
            Event::Start(Tag::Emphasis) => {
                italic_starts.push(buf.text.len());
            }
            Event::End(TagEnd::Emphasis) => {
                if let Some(s) = italic_starts.pop()
                    && s < buf.text.len()
                {
                    buf.spans.push((
                        s..buf.text.len(),
                        SpanStyle {
                            italic: true,
                            ..Default::default()
                        },
                    ));
                }
            }
            Event::Start(Tag::Strikethrough) => {
                strike_starts.push(buf.text.len());
            }
            Event::End(TagEnd::Strikethrough) => {
                if let Some(s) = strike_starts.pop()
                    && s < buf.text.len()
                {
                    buf.spans.push((
                        s..buf.text.len(),
                        SpanStyle {
                            strike: true,
                            ..Default::default()
                        },
                    ));
                }
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                link_starts.push((buf.text.len(), dest_url.to_string()));
            }
            Event::End(TagEnd::Link) => {
                if let Some((s, url)) = link_starts.pop()
                    && s < buf.text.len()
                {
                    buf.spans.push((
                        s..buf.text.len(),
                        SpanStyle {
                            link: true,
                            ..Default::default()
                        },
                    ));
                    buf.links.push((s..buf.text.len(), url));
                }
            }
            Event::End(TagEnd::Paragraph) => {
                if in_code.is_none() && !in_list_item && !in_quote && !in_cell {
                    if !buf.is_blank() {
                        let rt = std::mem::take(&mut buf).finalize();
                        blocks.push(Block::Paragraph(rt));
                    }
                    buf.clear();
                } else if in_list_item || in_quote {
                    buf.text.push(' ');
                }
            }
            Event::Text(t) => {
                if let Some((_, alt)) = &mut in_image {
                    alt.push_str(&t);
                } else if let Some((_, code)) = &mut in_code {
                    code.push_str(&t);
                } else {
                    buf.text.push_str(&t);
                }
            }
            Event::Code(c) => {
                if let Some((_, alt)) = &mut in_image {
                    alt.push_str(&c);
                } else {
                    let s = buf.text.len();
                    buf.text.push_str(&c);
                    let e = buf.text.len();
                    if s < e {
                        buf.spans.push((
                            s..e,
                            SpanStyle {
                                code: true,
                                ..Default::default()
                            },
                        ));
                    }
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some((_, code)) = &mut in_code {
                    code.push('\n');
                } else if !in_cell {
                    buf.text.push('\n');
                } else {
                    buf.text.push(' ');
                }
            }
            _ => {}
        }
    }
    flush_text(blocks, &mut buf, heading_level, in_list_item, in_quote);
}

fn flush_text(
    blocks: &mut Vec<Block>,
    buf: &mut RichText,
    heading: Option<u8>,
    in_list: bool,
    in_quote: bool,
) {
    if buf.is_blank() {
        buf.clear();
        return;
    }
    let rt = std::mem::take(buf).finalize();
    if let Some(level) = heading {
        blocks.push(Block::Heading(level, rt));
    } else if in_list {
        blocks.push(Block::Bullet(rt));
    } else if in_quote {
        blocks.push(Block::Quote(rt));
    } else {
        blocks.push(Block::Paragraph(rt));
    }
}

#[allow(clippy::too_many_arguments)]
fn render_rich_text(
    rt: RichText,
    palette: &PortalPalette,
    id: String,
    font_size: f32,
    line_height: f32,
    default_color: Hsla,
    selection: Option<(&SharedChatSelection, &SelectFocusCallback)>,
    on_session: Option<&SessionOpenCallback>,
) -> AnyElement {
    let highlights: Vec<(Range<usize>, HighlightStyle)> = rt
        .spans
        .into_iter()
        .map(|(r, st)| (r, st.to_highlight(palette)))
        .collect();
    if let Some((sel, on_focus)) = selection {
        return render_selectable_text(
            id,
            rt.text,
            highlights,
            rt.links,
            font_size,
            line_height,
            default_color,
            to_hsla(palette.surface_brand_selected),
            false,
            std::rc::Rc::clone(sel),
            std::rc::Rc::clone(on_focus),
        );
    }
    let styled = if highlights.is_empty() {
        StyledText::new(SharedString::from(rt.text))
    } else {
        StyledText::new(SharedString::from(rt.text)).with_highlights(highlights)
    };
    if rt.links.is_empty() {
        return styled.into_any_element();
    }
    let (ranges, urls): (Vec<Range<usize>>, Vec<String>) = rt.links.into_iter().unzip();
    let on_session_cb = on_session.cloned();
    InteractiveText::new(SharedString::from(id), styled)
        .on_click(ranges, move |idx, win, cx| {
            if let Some(url) = urls.get(idx) {
                if let Some(raw) = url.strip_prefix("#session/") {
                    if let Some(cb) = &on_session_cb {
                        let decoded = crate::session_refs::decode_session_href_value(raw);
                        cb(decoded, win, cx);
                    }
                } else {
                    let _ = hermes_host::open_external_url(url);
                }
            }
        })
        .into_any_element()
}

fn syntax_highlights(code: &str, palette: &PortalPalette) -> Vec<(Range<usize>, HighlightStyle)> {
    let (kw_col, _str_col, comment_col, num_col) = syntax_colors(palette.mode);
    let mut out = Vec::new();
    let mut offset = 0usize;
    for chunk in code.split_inclusive('\n') {
        let line = chunk.strip_suffix('\n').unwrap_or(chunk);
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") || trimmed.starts_with('#') {
            if !line.is_empty() {
                out.push((
                    offset..(offset + line.len()),
                    HighlightStyle {
                        color: Some(to_hsla(comment_col)),
                        ..Default::default()
                    },
                ));
            }
        } else {
            let mut tok_start: Option<usize> = None;
            for (bi, ch) in line.char_indices() {
                if ch.is_alphanumeric() || ch == '_' || ch == '.' {
                    if tok_start.is_none() {
                        tok_start = Some(bi);
                    }
                } else if let Some(s) = tok_start.take() {
                    let tok = &line[s..bi];
                    if KEYWORDS.contains(&tok) {
                        out.push((
                            (offset + s)..(offset + bi),
                            HighlightStyle {
                                color: Some(to_hsla(kw_col)),
                                ..Default::default()
                            },
                        ));
                    } else if tok.chars().all(|c| c.is_ascii_digit() || c == '.')
                        && tok.chars().any(|c| c.is_ascii_digit())
                    {
                        out.push((
                            (offset + s)..(offset + bi),
                            HighlightStyle {
                                color: Some(to_hsla(num_col)),
                                ..Default::default()
                            },
                        ));
                    }
                }
            }
            if let Some(s) = tok_start {
                let tok = &line[s..];
                if KEYWORDS.contains(&tok) {
                    out.push((
                        (offset + s)..(offset + line.len()),
                        HighlightStyle {
                            color: Some(to_hsla(kw_col)),
                            ..Default::default()
                        },
                    ));
                } else if tok.chars().all(|c| c.is_ascii_digit() || c == '.')
                    && tok.chars().any(|c| c.is_ascii_digit())
                {
                    out.push((
                        (offset + s)..(offset + line.len()),
                        HighlightStyle {
                            color: Some(to_hsla(num_col)),
                            ..Default::default()
                        },
                    ));
                }
            }
        }
        offset += chunk.len();
    }
    out
}

const KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "pub", "use", "struct", "enum", "impl", "match", "if", "else", "for",
    "while", "loop", "return", "async", "await", "mod", "const", "type", "def", "class", "import",
    "from", "export", "function", "interface", "true", "false", "None", "Some", "Ok", "Err",
    "null", "undefined", "self", "Self", "in", "as", "where", "ref", "static", "move", "break",
    "continue",
];

fn syntax_colors(mode: ThemeMode) -> (gpui::Rgba, gpui::Rgba, gpui::Rgba, gpui::Rgba) {
    match mode {
        ThemeMode::Dark => (rgb(0xa5b4fc), rgb(0x6ee7b7), rgb(0x6b7280), rgb(0xfcd34d)),
        ThemeMode::Light => (rgb(0x4338ca), rgb(0x047857), rgb(0x6b7280), rgb(0xb45309)),
    }
}

pub type ImageClickCallback = std::rc::Rc<
    dyn Fn(ImageSource, String, Option<PathBuf>, Option<String>, &mut Window, &mut App),
>;
pub type VideoClickCallback =
    std::rc::Rc<dyn Fn(String, Option<PathBuf>, Option<String>, &mut Window, &mut App)>;
pub type SessionOpenCallback = std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>;
pub type ImageToggleCallback = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;
pub type ImageKeyToggleCallback = std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Render an inline image attachment card: clicking the image zooms in-app; footer has secondary `Open`.
pub fn render_image_card(
    source: ImageSource,
    label: String,
    local_path: Option<PathBuf>,
    remote_url: Option<String>,
    palette: &PortalPalette,
    id: String,
    on_open: Option<ImageClickCallback>,
) -> AnyElement {
    render_collapsible_image_card(
        source, label, local_path, remote_url, palette, id, on_open, false, None,
    )
}

/// Render an inline image card with an optional `Hide` / `Show image` collapse toggle.
#[allow(clippy::too_many_arguments)]
pub fn render_collapsible_image_card(
    source: ImageSource,
    label: String,
    local_path: Option<PathBuf>,
    remote_url: Option<String>,
    palette: &PortalPalette,
    id: String,
    on_open: Option<ImageClickCallback>,
    collapsed: bool,
    on_toggle: Option<ImageToggleCallback>,
) -> AnyElement {
    let hover = to_hsla(palette.surface_hover);
    let has_external = local_path.is_some() || remote_url.is_some();

    if collapsed {
        let on_expand = on_toggle.clone();
        return div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .w_full()
            .max_w(px(520.0))
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(to_hsla(palette.stroke_hairline))
            .bg(to_hsla(palette.code_bg))
            .child(
                div()
                    .id(SharedString::from(format!("{id}-expand")))
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(4.0))
                    .hover(move |s| s.bg(hover))
                    .when_some(on_expand, |d, cb| {
                        d.on_click(move |_, win, cx| cb(win, cx))
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(TYPE_META))
                            .text_color(to_hsla(palette.text_quaternary))
                            .child("▸"),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(palette.surface_keycap))
                            .font_family(FONT_MONO)
                            .text_size(px(10.0))
                            .text_color(to_hsla(palette.text_tertiary))
                            .child("Image"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(FONT_MONO)
                            .text_size(px(TYPE_META))
                            .text_color(to_hsla(palette.text_secondary))
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(TYPE_META))
                            .text_color(to_hsla(palette.text_brand))
                            .child("Show image"),
                    ),
            )
            .when(has_external, |d| {
                d.child(
                    div()
                        .id(SharedString::from(id))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(palette.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(move |_, _, _| {
                            if let Some(ref path) = local_path {
                                let _ = hermes_host::open_local_file(path);
                            } else if let Some(ref url) = remote_url {
                                let _ = hermes_host::open_external_url(url);
                            }
                        })
                        .child("Open"),
                )
            })
            .into_any_element();
    }

    let img_click_src = source.clone();
    let img_click_lbl = label.clone();
    let img_click_local = local_path.clone();
    let img_click_remote = remote_url.clone();
    let img_box = div()
        .id(SharedString::from(format!("{id}-zoom")))
        .cursor_pointer()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .when_some(on_open, |d, cb| {
            d.on_click(move |_, win, cx| {
                cb(
                    img_click_src.clone(),
                    img_click_lbl.clone(),
                    img_click_local.clone(),
                    img_click_remote.clone(),
                    win,
                    cx,
                );
            })
        })
        .child(
            img(source)
                .w_full()
                .max_h(px(400.0))
                .object_fit(ObjectFit::Contain),
        );

    let toggle_id = SharedString::from(format!("{id}-hide"));
    div()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(520.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(to_hsla(palette.stroke_hairline))
        .bg(to_hsla(palette.code_bg))
        .overflow_hidden()
        .child(img_box)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(5.0))
                .border_t_1()
                .border_color(to_hsla(palette.stroke_hairline))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(palette.text_tertiary))
                        .truncate()
                        .child(label),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .flex_shrink_0()
                        .when_some(on_toggle, |d, cb| {
                            d.child(
                                div()
                                    .id(toggle_id)
                                    .cursor_pointer()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .text_size(px(TYPE_META))
                                    .text_color(to_hsla(palette.text_tertiary))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(move |_, win, cx| cb(win, cx))
                                    .child("Hide"),
                            )
                        })
                        .when(has_external, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(id))
                                    .cursor_pointer()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .text_size(px(TYPE_META))
                                    .text_color(to_hsla(palette.text_secondary))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(move |_, _, _| {
                                        if let Some(ref path) = local_path {
                                            let _ = hermes_host::open_local_file(path);
                                        } else if let Some(ref url) = remote_url {
                                            let _ = hermes_host::open_external_url(url);
                                        }
                                    })
                                    .child("Open"),
                            )
                        }),
                ),
        )
        .into_any_element()
}

/// Render an inline audio attachment card that launches the in-app HTML5 audio player modal.
pub fn render_audio_card(
    label: String,
    local_path: Option<PathBuf>,
    remote_url: Option<String>,
    palette: &PortalPalette,
    id: String,
    on_play: Option<VideoClickCallback>,
) -> AnyElement {
    let hover = to_hsla(palette.surface_hover);
    let play_lbl = label.clone();
    let play_local = local_path.clone();
    let play_remote = remote_url.clone();
    let open_local = local_path.clone();
    let open_remote = remote_url.clone();
    let has_external = local_path.is_some() || remote_url.is_some();

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .max_w(px(440.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(8.0))
        .bg(to_hsla(palette.surface_machine))
        .border_1()
        .border_color(to_hsla(palette.stroke_hairline))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .id(SharedString::from(format!("{id}-play")))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded_full()
                        .bg(to_hsla(palette.surface_brand))
                        .text_size(px(12.0))
                        .text_color(to_hsla(palette.text_on_brand))
                        .when_some(on_play, |d, cb| {
                            d.on_click(move |_, win, cx| {
                                cb(
                                    play_lbl.clone(),
                                    play_local.clone(),
                                    play_remote.clone(),
                                    win,
                                    cx,
                                );
                            })
                        })
                        .child("▶"),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(palette.text_primary))
                        .truncate()
                        .child(format!("♪ {label}")),
                ),
        )
        .when(has_external, |d| {
            d.child(
                div()
                    .id(SharedString::from(format!("{id}-open")))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .text_size(px(TYPE_META))
                    .text_color(to_hsla(palette.text_brand))
                    .hover(move |s| s.bg(hover))
                    .on_click(move |_, _, _| {
                        if let Some(ref path) = open_local {
                            let _ = hermes_host::open_local_file(path);
                        } else if let Some(ref url) = open_remote {
                            let _ = hermes_host::open_external_url(url);
                        }
                    })
                    .child("Open"),
            )
        })
        .into_any_element()
}

/// Render an inline video attachment card that launches the in-app WebView2 player modal.
pub fn render_video_card(
    label: String,
    local_path: Option<PathBuf>,
    remote_url: Option<String>,
    palette: &PortalPalette,
    id: String,
    on_play: Option<VideoClickCallback>,
) -> AnyElement {
    let hover = to_hsla(palette.surface_hover);
    let play_lbl = label.clone();
    let play_local = local_path.clone();
    let play_remote = remote_url.clone();
    let has_external = local_path.is_some() || remote_url.is_some();

    let stage = div()
        .id(SharedString::from(format!("{id}-play")))
        .cursor_pointer()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .w_full()
        .h(px(128.0))
        .bg(rgb(0x0b0c12))
        .hover(move |s| s.bg(rgb(0x131520)))
        .when_some(on_play, |d, cb| {
            d.on_click(move |_, win, cx| {
                cb(
                    play_lbl.clone(),
                    play_local.clone(),
                    play_remote.clone(),
                    win,
                    cx,
                );
            })
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(px(44.0))
                .h(px(44.0))
                .rounded_full()
                .bg(to_hsla(palette.surface_brand))
                .text_size(px(18.0))
                .text_color(to_hsla(palette.text_on_brand))
                .child("▶"),
        )
        .child(
            div()
                .text_size(px(TYPE_META))
                .text_color(to_hsla(palette.text_secondary))
                .child("Play video in Tinklight"),
        );

    div()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(460.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(to_hsla(palette.stroke_hairline))
        .bg(to_hsla(palette.code_bg))
        .overflow_hidden()
        .child(stage)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(5.0))
                .border_t_1()
                .border_color(to_hsla(palette.stroke_hairline))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(palette.text_tertiary))
                        .truncate()
                        .child(label),
                )
                .when(has_external, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("{id}-ext")))
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .text_size(px(TYPE_META))
                            .text_color(to_hsla(palette.text_secondary))
                            .hover(move |s| s.bg(hover))
                            .on_click(move |_, _, _| {
                                if let Some(ref path) = local_path {
                                    let _ = hermes_host::open_local_file(path);
                                } else if let Some(ref url) = remote_url {
                                    let _ = hermes_host::open_external_url(url);
                                }
                            })
                            .child("Open"),
                    )
                }),
        )
        .into_any_element()
}

/// Lightweight per-line syntax colorizer for fenced code blocks & file previews.
pub fn render_highlighted_code(code: &str, palette: &PortalPalette) -> gpui::Div {
    render_highlighted_code_sized(code, palette, TYPE_COMPACT)
}

/// Lightweight per-line syntax colorizer with explicit font size.
pub fn render_highlighted_code_sized(
    code: &str,
    palette: &PortalPalette,
    font_size: f32,
) -> gpui::Div {
    let (kw_col, str_col, cmt_col, num_col) = syntax_colors(palette.mode);
    let mut lines_col = div()
        .flex()
        .flex_col()
        .w_full()
        .font_family(FONT_MONO)
        .text_size(px(font_size))
        .line_height(px((font_size * 1.45).round()));

    for line in code.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") || trimmed.starts_with('#') || trimmed.starts_with("-- ") {
            lines_col = lines_col.child(
                div()
                    .text_color(to_hsla(cmt_col))
                    .child(line.to_string()),
            );
            continue;
        }
        let mut row = div().flex().flex_row().flex_wrap().w_full();
        let mut cur = String::new();
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '"' || ch == '\'' {
                if !cur.is_empty() {
                    row = push_code_token(row, &cur, palette, kw_col, num_col);
                    cur.clear();
                }
                let quote = ch;
                let mut s = String::from(quote);
                while let Some(nc) = chars.next() {
                    s.push(nc);
                    if nc == '\\' && let Some(esc) = chars.next() {
                        s.push(esc);
                        continue;
                    }
                    if nc == quote {
                        break;
                    }
                }
                row = row.child(div().text_color(to_hsla(str_col)).child(s));
            } else if ch.is_alphanumeric() || ch == '_' {
                cur.push(ch);
            } else {
                if !cur.is_empty() {
                    row = push_code_token(row, &cur, palette, kw_col, num_col);
                    cur.clear();
                }
                row = row.child(
                    div()
                        .text_color(to_hsla(palette.text_secondary))
                        .child(ch.to_string()),
                );
            }
        }
        if !cur.is_empty() {
            row = push_code_token(row, &cur, palette, kw_col, num_col);
        }
        lines_col = lines_col.child(row);
    }
    lines_col
}

fn push_code_token(
    row: gpui::Div,
    tok: &str,
    palette: &PortalPalette,
    kw_col: gpui::Rgba,
    num_col: gpui::Rgba,
) -> gpui::Div {
    let color = if KEYWORDS.contains(&tok) {
        kw_col
    } else if tok.chars().all(|c| c.is_ascii_digit() || c == '.')
        && tok.chars().any(|c| c.is_ascii_digit())
    {
        num_col
    } else {
        palette.text_primary
    };
    row.child(div().text_color(to_hsla(color)).child(tok.to_string()))
}

/// Render markdown content into flat, token-styled GPUI elements.
pub type CopyCallback = std::rc::Rc<dyn Fn(String, &mut App)>;
pub type FileOpenCallback = std::rc::Rc<dyn Fn(String, String, &mut App)>;

#[allow(clippy::too_many_arguments)]
pub fn render_markdown(
    text: &str,
    palette: &PortalPalette,
    body_size: f32,
    msg_id: &str,
    remote_images: &HashMap<String, ImageSource>,
    copied_feedback: Option<&str>,
    on_copy: Option<CopyCallback>,
    on_image: Option<ImageClickCallback>,
    on_video: Option<VideoClickCallback>,
    selection: Option<(&SharedChatSelection, &SelectFocusCallback)>,
) -> AnyElement {
    render_markdown_with_file_cb(
        text,
        palette,
        body_size,
        msg_id,
        remote_images,
        copied_feedback,
        on_copy,
        on_image,
        on_video,
        None,
        selection,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_markdown_with_file_cb(
    text: &str,
    palette: &PortalPalette,
    body_size: f32,
    msg_id: &str,
    remote_images: &HashMap<String, ImageSource>,
    copied_feedback: Option<&str>,
    on_copy: Option<CopyCallback>,
    on_image: Option<ImageClickCallback>,
    on_video: Option<VideoClickCallback>,
    on_file: Option<FileOpenCallback>,
    selection: Option<(&SharedChatSelection, &SelectFocusCallback)>,
) -> AnyElement {
    render_markdown_with_callbacks(
        text,
        palette,
        body_size,
        msg_id,
        remote_images,
        copied_feedback,
        on_copy,
        on_image,
        on_video,
        on_file,
        None,
        selection,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_markdown_with_callbacks(
    text: &str,
    palette: &PortalPalette,
    body_size: f32,
    msg_id: &str,
    remote_images: &HashMap<String, ImageSource>,
    copied_feedback: Option<&str>,
    on_copy: Option<CopyCallback>,
    on_image: Option<ImageClickCallback>,
    on_video: Option<VideoClickCallback>,
    on_file: Option<FileOpenCallback>,
    on_session: Option<SessionOpenCallback>,
    selection: Option<(&SharedChatSelection, &SelectFocusCallback)>,
    collapsed_images: Option<&std::collections::HashSet<String>>,
    on_toggle_image: Option<ImageKeyToggleCallback>,
) -> AnyElement {
    let blocks = parse_blocks(text);
    let line_h = (body_size * 1.5).round();
    let table_size = (body_size - 2.0).max(10.0);
    let table_lh = (table_size * 1.45).round();
    let code_size = (body_size - 1.0).max(10.0);
    let code_lh = (code_size * 1.55).round();
    let mut container = div().flex().flex_col().gap(px(8.0)).w_full();

    for (idx, block) in blocks.into_iter().enumerate() {
        let el = match block {
            Block::Heading(level, content) => {
                let size = match level {
                    1 => body_size + 6.0,
                    2 => body_size + 3.0,
                    _ => body_size + 1.0,
                };
                div()
                    .text_size(px(size))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(to_hsla(palette.text_primary))
                    .pt(px(4.0))
                    .child(render_rich_text(
                        content,
                        palette,
                        format!("md-h-{msg_id}-{idx}"),
                        size,
                        (size * 1.35).round(),
                        to_hsla(palette.text_primary),
                        selection,
                        on_session.as_ref(),
                    ))
                    .into_any_element()
            }
            Block::Paragraph(content) => {
                let single_video_url = if content.links.len() == 1 {
                    let url = &content.links[0].1;
                    hermes_host::is_video_ext(url).then(|| url.clone())
                } else {
                    None
                };
                let p_el = div()
                    .text_size(px(body_size))
                    .line_height(px(line_h))
                    .text_color(to_hsla(palette.text_primary))
                    .child(render_rich_text(
                        content,
                        palette,
                        format!("md-p-{msg_id}-{idx}"),
                        body_size,
                        line_h,
                        to_hsla(palette.text_primary),
                        selection,
                        on_session.as_ref(),
                    ));
                if let Some(url) = single_video_url {
                    let lbl = url
                        .split(['?', '#'])
                        .next()
                        .unwrap_or(&url)
                        .rsplit('/')
                        .next()
                        .unwrap_or("video")
                        .to_string();
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(p_el)
                        .child(render_video_card(
                            lbl,
                            None,
                            Some(url),
                            palette,
                            format!("md-pvid-{msg_id}-{idx}"),
                            on_video.clone(),
                        ))
                        .into_any_element()
                } else {
                    p_el.into_any_element()
                }
            }
            Block::Bullet(content) => div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .pl(px(6.0))
                .text_size(px(body_size))
                .line_height(px(line_h))
                .text_color(to_hsla(palette.text_primary))
                .child(
                    div()
                        .text_color(to_hsla(palette.text_tertiary))
                        .child("•"),
                )
                .child(div().flex_1().min_w_0().child(render_rich_text(
                    content,
                    palette,
                    format!("md-li-{msg_id}-{idx}"),
                    body_size,
                    line_h,
                    to_hsla(palette.text_primary),
                    selection,
                    on_session.as_ref(),
                )))
                .into_any_element(),
            Block::Quote(content) => {
                let copy_q = content.text.clone();
                let copy_key = format!("quote-{msg_id}-{idx}");
                let is_copied = copied_feedback == Some(copy_key.as_str());
                let on_copy_q = on_copy.clone();
                let hover = to_hsla(palette.surface_hover);
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(8.0))
                    .pl(px(12.0))
                    .border_l_2()
                    .border_color(to_hsla(palette.stroke_brand))
                    .text_size(px(body_size))
                    .line_height(px(line_h))
                    .text_color(to_hsla(palette.text_secondary))
                    .child(div().flex_1().min_w_0().child(render_rich_text(
                        content,
                        palette,
                        format!("md-q-{msg_id}-{idx}"),
                        body_size,
                        line_h,
                        to_hsla(palette.text_secondary),
                        selection,
                        on_session.as_ref(),
                    )))
                    .child(
                        div()
                            .id(SharedString::from(format!("copy-quote-{msg_id}-{idx}")))
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .text_size(px(TYPE_META))
                            .text_color(to_hsla(if is_copied {
                                palette.status_online
                            } else {
                                palette.text_tertiary
                            }))
                            .hover(move |s| s.bg(hover))
                            .on_click(move |_ev, _win, cx: &mut App| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_q.clone()));
                                if let Some(cb) = &on_copy_q {
                                    cb(copy_key.clone(), cx);
                                }
                            })
                            .child(if is_copied { "Copied ✓" } else { "Copy" }),
                    )
                    .into_any_element()
            }
            Block::Table { headers, rows } => {
                let mut tbl = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(to_hsla(palette.stroke_hairline))
                    .overflow_hidden();

                if !headers.is_empty() {
                    let mut hrow = div()
                        .flex()
                        .flex_row()
                        .w_full()
                        .bg(to_hsla(palette.surface_machine))
                        .border_b_1()
                        .border_color(to_hsla(palette.stroke_hairline));
                    for (ci, cell) in headers.into_iter().enumerate() {
                        hrow = hrow.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(10.0))
                                .py(px(6.0))
                                .text_size(px(table_size))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_hsla(palette.text_primary))
                                .when(ci > 0, |d| {
                                    d.border_l_1().border_color(to_hsla(palette.stroke_hairline))
                                })
                                .child(render_rich_text(
                                    cell,
                                    palette,
                                    format!("md-th-{msg_id}-{idx}-{ci}"),
                                    table_size,
                                    table_lh,
                                    to_hsla(palette.text_primary),
                                    selection,
                                    on_session.as_ref(),
                                )),
                        );
                    }
                    tbl = tbl.child(hrow);
                }

                for (ri, row_cells) in rows.into_iter().enumerate() {
                    let mut rdiv = div()
                        .flex()
                        .flex_row()
                        .w_full()
                        .when(ri > 0, |d| {
                            d.border_t_1().border_color(to_hsla(palette.stroke_hairline))
                        });
                    for (ci, cell) in row_cells.into_iter().enumerate() {
                        rdiv = rdiv.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(10.0))
                                .py(px(6.0))
                                .text_size(px(table_size))
                                .text_color(to_hsla(palette.text_secondary))
                                .when(ci > 0, |d| {
                                    d.border_l_1().border_color(to_hsla(palette.stroke_hairline))
                                })
                                .child(render_rich_text(
                                    cell,
                                    palette,
                                    format!("md-td-{msg_id}-{idx}-{ri}-{ci}"),
                                    table_size,
                                    table_lh,
                                    to_hsla(palette.text_secondary),
                                    selection,
                                    on_session.as_ref(),
                                )),
                        );
                    }
                    tbl = tbl.child(rdiv);
                }
                tbl.into_any_element()
            }
            Block::Image { alt, dest } => {
                if hermes_host::is_video_ext(&dest) {
                    let local_path = normalize_local_media_path(&dest).filter(|p| p.is_file());
                    let remote_url = local_path.is_none().then(|| dest.trim().to_string());
                    let lbl = if alt.trim().is_empty() {
                        local_path
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .and_then(|s| s.to_str())
                            .unwrap_or_else(|| dest.trim())
                            .to_string()
                    } else {
                        alt
                    };
                    render_video_card(
                        lbl,
                        local_path,
                        remote_url,
                        palette,
                        format!("md-vid-{msg_id}-{idx}"),
                        on_video.clone(),
                    )
                } else if let Some((source, local_path, fallback_label)) =
                    resolve_image_source(&dest)
                {
                    let lbl = if alt.trim().is_empty() {
                        fallback_label
                    } else {
                        alt
                    };
                    let collapse_key = format!("md-img-{msg_id}-{idx}");
                    let is_collapsed =
                        collapsed_images.is_some_and(|s| s.contains(&collapse_key));
                    let on_toggle_cb = on_toggle_image.as_ref().map(|cb| {
                        let cb = std::rc::Rc::clone(cb);
                        let ck = collapse_key.clone();
                        std::rc::Rc::new(move |win: &mut Window, cx: &mut App| {
                            cb(ck.clone(), win, cx);
                        }) as std::rc::Rc<dyn Fn(&mut Window, &mut App)>
                    });
                    render_collapsible_image_card(
                        source,
                        lbl,
                        local_path,
                        None,
                        palette,
                        format!("md-img-open-{msg_id}-{idx}"),
                        on_image.clone(),
                        is_collapsed,
                        on_toggle_cb,
                    )
                } else if let Some(remote_src) = remote_images.get(dest.trim()).cloned() {
                    let lbl = if alt.trim().is_empty() {
                        dest.trim().to_string()
                    } else {
                        alt
                    };
                    let collapse_key = format!("md-rimg-{msg_id}-{idx}");
                    let is_collapsed =
                        collapsed_images.is_some_and(|s| s.contains(&collapse_key));
                    let on_toggle_cb = on_toggle_image.as_ref().map(|cb| {
                        let cb = std::rc::Rc::clone(cb);
                        let ck = collapse_key.clone();
                        std::rc::Rc::new(move |win: &mut Window, cx: &mut App| {
                            cb(ck.clone(), win, cx);
                        }) as std::rc::Rc<dyn Fn(&mut Window, &mut App)>
                    });
                    render_collapsible_image_card(
                        remote_src,
                        lbl,
                        None,
                        Some(dest.trim().to_string()),
                        palette,
                        format!("md-rimg-{msg_id}-{idx}"),
                        on_image.clone(),
                        is_collapsed,
                        on_toggle_cb,
                    )
                } else {
                    div()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(palette.surface_machine))
                        .border_1()
                        .border_color(to_hsla(palette.stroke_hairline))
                        .font_family(FONT_MONO)
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(palette.text_tertiary))
                        .child(if alt.is_empty() {
                            format!("[Image: {dest}]")
                        } else {
                            format!("[Image: {alt}] ({dest})")
                        })
                        .into_any_element()
                }
            }
            Block::MediaFile { label, path } => {
                let hover = to_hsla(palette.surface_hover);
                let exists = path.is_file();
                if exists && hermes_host::is_video_ext(&path.to_string_lossy()) {
                    render_video_card(
                        label,
                        Some(path),
                        None,
                        palette,
                        format!("md-vid-file-{msg_id}-{idx}"),
                        on_video.clone(),
                    )
                } else if exists && hermes_host::is_audio_ext(&path.to_string_lossy()) {
                    render_audio_card(
                        label,
                        Some(path),
                        None,
                        palette,
                        format!("md-aud-file-{msg_id}-{idx}"),
                        on_video.clone(),
                    )
                } else {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .max_w(px(420.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(palette.surface_machine))
                    .border_1()
                    .border_color(to_hsla(palette.stroke_hairline))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(TYPE_META))
                            .text_color(to_hsla(palette.text_secondary))
                            .truncate()
                            .child(format!("📎 {label}")),
                    )
                    .when(exists, |d| {
                        let open_path = path.clone();
                        d.child(
                            div()
                                .id(SharedString::from(format!("md-file-open-{msg_id}-{idx}")))
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_size(px(TYPE_META))
                                .text_color(to_hsla(palette.text_brand))
                                .hover(move |s| s.bg(hover))
                                .on_click(move |_, _, _| {
                                    let _ = hermes_host::open_local_file(&open_path);
                                })
                                .child("Open"),
                        )
                    })
                    .when(!exists && on_file.is_some(), |d| {
                        let open_cb = on_file.clone().unwrap();
                        let remote_path = path.to_string_lossy().into_owned();
                        let file_label = label.clone();
                        d.child(
                            div()
                                .id(SharedString::from(format!("md-rfile-open-{msg_id}-{idx}")))
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_size(px(TYPE_META))
                                .text_color(to_hsla(palette.text_brand))
                                .hover(move |s| s.bg(hover))
                                .on_click(move |_, _, cx| {
                                    open_cb(remote_path.clone(), file_label.clone(), cx);
                                })
                                .child("Open"),
                        )
                    })
                    .into_any_element()
                }
            }
            Block::Code { lang, code } => {
                let lang_label = if lang.is_empty() {
                    "code".to_string()
                } else {
                    lang
                };
                let copy_code = code.clone();
                let copy_key = format!("code-{msg_id}-{idx}");
                let is_copied = copied_feedback == Some(copy_key.as_str());
                let on_copy_btn = on_copy.clone();
                let btn_id = SharedString::from(format!("copy-code-{msg_id}-{idx}"));
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(to_hsla(palette.stroke_hairline))
                    .bg(to_hsla(palette.code_bg))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px(px(10.0))
                            .py(px(5.0))
                            .border_b_1()
                            .border_color(to_hsla(palette.stroke_hairline))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(TYPE_META))
                                    .text_color(to_hsla(palette.text_tertiary))
                                    .child(lang_label),
                            )
                            .child(
                                div()
                                    .id(btn_id)
                                    .cursor_pointer()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .text_size(px(TYPE_META))
                                    .text_color(to_hsla(if is_copied {
                                        palette.status_online
                                    } else {
                                        palette.text_secondary
                                    }))
                                    .hover({
                                        let h = to_hsla(palette.surface_hover);
                                        move |s| s.bg(h)
                                    })
                                    .on_click(move |_ev, _win, cx: &mut App| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_code.clone(),
                                        ));
                                        if let Some(cb) = &on_copy_btn {
                                            cb(copy_key.clone(), cx);
                                        }
                                    })
                                    .child(if is_copied { "Copied ✓" } else { "Copy" }),
                            ),
                    )
                    .child(div().p(px(10.0)).child(if let Some((sel, on_focus)) = selection {
                        let hi = syntax_highlights(&code, palette);
                        render_selectable_text(
                            format!("md-code-{msg_id}-{idx}"),
                            code,
                            hi,
                            Vec::new(),
                            code_size,
                            code_lh,
                            to_hsla(palette.text_primary),
                            to_hsla(palette.surface_brand_selected),
                            true,
                            std::rc::Rc::clone(sel),
                            std::rc::Rc::clone(on_focus),
                        )
                    } else {
                        render_highlighted_code_sized(&code, palette, code_size).into_any_element()
                    }))
                    .into_any_element()
            }
        };
        container = container.child(el);
    }

    container.into_any_element()
}

/// Items extracted from a message's markdown blocks for the Overview pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MarkdownItems {
    /// `(kind, title, content)` — kind is `"html"`, `"svg"`, or `"code"`.
    pub artifacts: Vec<(String, String, String)>,
    /// `(label, target, is_image)`
    pub files: Vec<(String, String, bool)>,
    /// `(label, href)` for `http://` and `https://` links.
    pub links: Vec<(String, String)>,
}

fn extract_html_title(code: &str) -> Option<String> {
    let lower = code.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let after_open = code[start..].find('>')? + start + 1;
    let end = lower[after_open..].find("</title>")? + after_open;
    let title = code[after_open..end].trim();
    (!title.is_empty()).then(|| title.chars().take(48).collect())
}

fn snippet_title(lang: &str, code: &str) -> String {
    if matches!(lang, "html" | "htm")
        && let Some(t) = extract_html_title(code)
    {
        return t;
    }
    if let Some(first) = code.lines().map(str::trim).find(|l| !l.is_empty()) {
        let truncated: String = first.chars().take(48).collect();
        if !truncated.is_empty() {
            return truncated;
        }
    }
    match lang {
        "html" | "htm" => "HTML snippet".to_string(),
        "svg" => "SVG graphic".to_string(),
        "" => "Code snippet".to_string(),
        other => format!("{other} snippet"),
    }
}

fn collect_rich_text_links(rt: &RichText, out: &mut Vec<(String, String)>) {
    for (range, href) in &rt.links {
        if !(href.starts_with("http://") || href.starts_with("https://")) {
            continue;
        }
        let label = rt
            .text
            .get(range.clone())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(href.as_str())
            .to_string();
        out.push((label, href.clone()));
    }
}

/// Extract artifacts, files/images, and `http(s)` links from markdown text.
pub fn extract_markdown_items(text: &str) -> MarkdownItems {
    let mut items = MarkdownItems::default();
    for block in parse_blocks(text) {
        match block {
            Block::Code { lang, code } => {
                let l = lang.trim().to_ascii_lowercase();
                if matches!(l.as_str(), "html" | "htm") {
                    items
                        .artifacts
                        .push(("html".to_string(), snippet_title(&l, &code), code));
                } else if l == "svg" {
                    items
                        .artifacts
                        .push(("svg".to_string(), snippet_title(&l, &code), code));
                } else if !code.trim().is_empty() && code.lines().count() >= 4 {
                    items
                        .artifacts
                        .push(("code".to_string(), snippet_title(&l, &code), code));
                }
            }
            Block::Image { alt, dest } => {
                let trimmed = dest.trim();
                if !trimmed.is_empty() {
                    let label = if alt.trim().is_empty() {
                        trimmed
                            .rsplit(['/', '\\'])
                            .next()
                            .unwrap_or("image")
                            .to_string()
                    } else {
                        alt.trim().to_string()
                    };
                    items.files.push((label, trimmed.to_string(), true));
                }
            }
            Block::MediaFile { label, path } => {
                items.files.push((label, path.display().to_string(), false));
            }
            Block::Heading(_, rt)
            | Block::Paragraph(rt)
            | Block::Bullet(rt)
            | Block::Quote(rt) => collect_rich_text_links(&rt, &mut items.links),
            Block::Table { headers, rows } => {
                for h in &headers {
                    collect_rich_text_links(h, &mut items.links);
                }
                for row in &rows {
                    for cell in row {
                        collect_rich_text_links(cell, &mut items.links);
                    }
                }
            }
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decode_and_file_uri_normalize_windows_paths() {
        assert_eq!(percent_decode("C%3A%2Ftmp%2Fmy%20pic.png"), "C:/tmp/my pic.png");
        assert_eq!(
            normalize_local_media_path("file:///C:/Users/Ross/shot%201.png"),
            Some(PathBuf::from("C:/Users/Ross/shot 1.png"))
        );
        assert_eq!(
            normalize_local_media_path("#media:%2Ftmp%2Fcat.png"),
            Some(PathBuf::from("/tmp/cat.png"))
        );
        assert!(normalize_local_media_path("https://example.com/a.png").is_none());
    }

    #[test]
    fn extracts_media_directive_and_markdown_images() {
        let (refs, rem) = extract_media_refs_from_line("Here it is MEDIA:C:\\tmp\\out.png");
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].1, "C:\\tmp\\out.png");
        assert_eq!(rem, "Here it is");

        let (mrefs, mrem) =
            extract_media_refs_from_line("Look: [Image: cat.png](#media:%2Ftmp%2Fcat.png) ok");
        assert_eq!(mrefs.len(), 1);
        assert_eq!(mrefs[0].0, "Image: cat.png");
        assert_eq!(mrefs[0].1, "#media:%2Ftmp%2Fcat.png");
        assert_eq!(mrem, "Look:  ok");

        let blocks = parse_blocks("Intro\n![chart](C:/tmp/chart.png)\nMEDIA:C:/tmp/a.mp3");
        assert!(matches!(&blocks[1], Block::Image { alt, .. } if alt == "chart"));
        assert!(matches!(&blocks[2], Block::MediaFile { label, .. } if label == "a.mp3"));
    }

    #[test]
    fn flatten_styled_runs_splits_nested_bold_italic_and_links() {
        let spans = vec![
            (
                0..10,
                SpanStyle {
                    bold: true,
                    ..Default::default()
                },
            ),
            (
                3..10,
                SpanStyle {
                    italic: true,
                    ..Default::default()
                },
            ),
            (
                0..6,
                SpanStyle {
                    link: true,
                    ..Default::default()
                },
            ),
        ];
        let flat = flatten_styled_runs(10, &spans);
        assert_eq!(flat.len(), 3);
        assert_eq!(flat[0].0, 0..3);
        assert!(flat[0].1.bold && flat[0].1.link && !flat[0].1.italic);
        assert_eq!(flat[1].0, 3..6);
        assert!(flat[1].1.bold && flat[1].1.link && flat[1].1.italic);
        assert_eq!(flat[2].0, 6..10);
        assert!(flat[2].1.bold && flat[2].1.italic && !flat[2].1.link);
        // Ensure strictly sorted & non-overlapping.
        for pair in flat.windows(2) {
            assert!(pair[0].0.end <= pair[1].0.start);
        }
    }

    #[test]
    fn parses_inline_styles_links_and_bare_urls() {
        let blocks = parse_blocks(
            "Hello ***bold italic*** ~~gone~~ `code` [**click**](https://example.com) and https://nous.test/docs.",
        );
        assert_eq!(blocks.len(), 1);
        let Block::Paragraph(rt) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(rt.links.len(), 2);
        assert_eq!(rt.links[0].1, "https://example.com");
        assert_eq!(rt.links[1].1, "https://nous.test/docs");
        assert!(rt.spans.iter().any(|(_, s)| s.bold && s.italic));
        assert!(rt.spans.iter().any(|(_, s)| s.strike));
        assert!(rt.spans.iter().any(|(_, s)| s.code));
        assert!(rt.spans.iter().any(|(_, s)| s.bold && s.link));
        for pair in rt.spans.windows(2) {
            assert!(pair[0].0.end <= pair[1].0.start);
        }
    }

    #[test]
    fn parses_markdown_tables() {
        let md = "| Key | Val |\n| --- | --- |\n| **a** | `1` |\n| b | 2 |\n";
        let blocks = parse_blocks(md);
        assert_eq!(blocks.len(), 1);
        let Block::Table { headers, rows } = &blocks[0] else {
            panic!("expected table");
        };
        assert_eq!(headers.len(), 2);
        assert_eq!(headers[0].text, "Key");
        assert_eq!(headers[1].text, "Val");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][0].text, "a");
        assert!(rows[0][0].spans.iter().any(|(_, s)| s.bold));
        assert_eq!(rows[0][1].text, "1");
        assert!(rows[0][1].spans.iter().any(|(_, s)| s.code));
    }

    #[test]
    fn extracts_remote_image_urls_deduped() {
        let md = "![a](https://img.test/1.png) ![b](http://img.test/2.jpg) ![c](https://img.test/1.png) ![d](C:/local.png)";
        assert_eq!(
            extract_remote_image_urls(md),
            vec!["https://img.test/1.png", "http://img.test/2.jpg"]
        );
    }

    #[test]
    fn extract_remote_image_refs_includes_remote_fs_images_only() {
        let md = "![cover](C:/Users/Ross/Pictures/00.png)\nMEDIA:C:/Users/Ross/Pictures/01.jpg\nMEDIA:C:/Users/Ross/Pictures/book.pdf\n![web](https://example.com/x.png)\n";
        assert_eq!(
            extract_remote_image_refs(md, true),
            vec![
                "C:/Users/Ross/Pictures/00.png",
                "https://example.com/x.png",
                "C:/Users/Ross/Pictures/01.jpg",
            ]
        );
        assert_eq!(
            extract_remote_image_refs(md, false),
            vec!["https://example.com/x.png"]
        );
    }
}
