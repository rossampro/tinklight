use std::collections::HashSet;

use gpui::{ClipboardItem, Context, FontWeight, SharedString, Window, div, prelude::*, px};
use hermes_theme::{FONT_MONO, TYPE_BODY, TYPE_META, to_hsla};

use crate::app_view::HermesAppView;
use crate::pages::page_header;
use crate::primitives::{
    ImageClickCallback, extract_remote_image_urls, render_image_card, resolve_image_source,
};
use crate::state::{ActivePage, AppState, LibraryFilter, SessionKey, extract_html_code_block};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LibraryKind {
    Image,
    Artifact,
    File,
    Link,
}

impl LibraryKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Image => "Image",
            Self::Artifact => "Artifact",
            Self::File => "File",
            Self::Link => "Link",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LibraryItem {
    pub kind: LibraryKind,
    pub title: String,
    pub value: String,
    pub html_code: Option<String>,
    pub session_key: SessionKey,
    pub session_title: String,
    pub profile: String,
}

fn is_image_path_or_url(s: &str) -> bool {
    let lower = s
        .split('?')
        .next()
        .unwrap_or(s)
        .to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

fn short_name(val: &str) -> String {
    val.rsplit(['/', '\\'])
        .find(|s| !s.is_empty())
        .unwrap_or(val)
        .to_string()
}

/// Aggregate images, HTML/SVG artifacts, file references, and links across all loaded transcripts.
pub fn collect_library_items(state: &AppState) -> Vec<LibraryItem> {
    let mut seen: HashSet<(LibraryKind, String)> = HashSet::new();
    let mut out = Vec::new();

    for (key, tr) in &state.transcripts {
        let session_title = tr
            .title
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                state
                    .sessions_by_profile
                    .get(&key.profile)
                    .and_then(|rows| rows.iter().find(|r| r.id == key.session_id))
                    .map(|r| r.display_title().to_string())
            })
            .unwrap_or_else(|| key.session_id.clone());

        for msg in &tr.messages {
            // 1. Local/attached media paths
            for path in &msg.media_paths {
                let kind = if is_image_path_or_url(path) {
                    LibraryKind::Image
                } else {
                    LibraryKind::File
                };
                if seen.insert((kind, path.clone())) {
                    out.push(LibraryItem {
                        kind,
                        title: short_name(path),
                        value: path.clone(),
                        html_code: None,
                        session_key: key.clone(),
                        session_title: session_title.clone(),
                        profile: key.profile.clone(),
                    });
                }
            }
            // 2. Remote markdown images
            for url in extract_remote_image_urls(&msg.text) {
                if seen.insert((LibraryKind::Image, url.clone())) {
                    out.push(LibraryItem {
                        kind: LibraryKind::Image,
                        title: short_name(&url),
                        value: url,
                        html_code: None,
                        session_key: key.clone(),
                        session_title: session_title.clone(),
                        profile: key.profile.clone(),
                    });
                }
            }
            // 3. Fenced HTML/SVG artifacts
            if let Some(html) = extract_html_code_block(&msg.text)
                && seen.insert((LibraryKind::Artifact, html.clone()))
            {
                let is_svg = html.trim_start().starts_with("<svg");
                out.push(LibraryItem {
                    kind: LibraryKind::Artifact,
                    title: if is_svg {
                        "SVG Artifact".to_string()
                    } else {
                        "HTML Artifact".to_string()
                    },
                    value: html.chars().take(120).collect(),
                    html_code: Some(html),
                    session_key: key.clone(),
                    session_title: session_title.clone(),
                    profile: key.profile.clone(),
                });
            }
            // 4. Bare http(s) links
            for tok in msg.text.split_whitespace() {
                let cleaned = tok
                    .trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';' | '"' | '\''));
                if (cleaned.starts_with("https://") || cleaned.starts_with("http://"))
                    && cleaned.len() > 10
                    && !is_image_path_or_url(cleaned)
                    && seen.insert((LibraryKind::Link, cleaned.to_string()))
                {
                    out.push(LibraryItem {
                        kind: LibraryKind::Link,
                        title: cleaned.to_string(),
                        value: cleaned.to_string(),
                        html_code: None,
                        session_key: key.clone(),
                        session_title: session_title.clone(),
                        profile: key.profile.clone(),
                    });
                }
            }
        }
    }

    out
}

pub fn filter_library_items(
    items: &[LibraryItem],
    kind_filter: LibraryFilter,
    search: &str,
) -> Vec<LibraryItem> {
    let q = search.trim().to_ascii_lowercase();
    items
        .iter()
        .filter(|it| {
            let kind_ok = match kind_filter {
                LibraryFilter::All => true,
                LibraryFilter::Images => it.kind == LibraryKind::Image,
                LibraryFilter::Artifacts => it.kind == LibraryKind::Artifact,
                LibraryFilter::Files => it.kind == LibraryKind::File,
                LibraryFilter::Links => it.kind == LibraryKind::Link,
            };
            if !kind_ok {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            it.title.to_ascii_lowercase().contains(&q)
                || it.value.to_ascii_lowercase().contains(&q)
                || it.session_title.to_ascii_lowercase().contains(&q)
                || it.profile.to_ascii_lowercase().contains(&q)
        })
        .cloned()
        .collect()
}

pub fn render_library_page(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let all_items = collect_library_items(&view.state);
    let filtered = filter_library_items(
        &all_items,
        view.state.library_filter,
        &view.state.library_search,
    );

    let count_img = all_items.iter().filter(|i| i.kind == LibraryKind::Image).count();
    let count_art = all_items.iter().filter(|i| i.kind == LibraryKind::Artifact).count();
    let count_file = all_items.iter().filter(|i| i.kind == LibraryKind::File).count();
    let count_link = all_items.iter().filter(|i| i.kind == LibraryKind::Link).count();

    let search_focused = view
        .library_search_input
        .read(cx)
        .focus_handle
        .is_focused(window);
    let search_fh = view.library_search_input.read(cx).focus_handle.clone();

    let filter_bar = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .children(
                    [
                        (LibraryFilter::All, format!("All ({})", all_items.len())),
                        (LibraryFilter::Images, format!("Images ({count_img})")),
                        (LibraryFilter::Artifacts, format!("Artifacts ({count_art})")),
                        (LibraryFilter::Files, format!("Files ({count_file})")),
                        (LibraryFilter::Links, format!("Links ({count_link})")),
                    ]
                    .into_iter()
                    .map(|(f, label)| {
                        let active = view.state.library_filter == f;
                        div()
                            .id(SharedString::from(format!("lib-f-{label}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(if active {
                                p.surface_brand_selected
                            } else {
                                p.surface_keycap
                            }))
                            .border_1()
                            .border_color(to_hsla(if active {
                                p.stroke_brand
                            } else {
                                p.stroke_hairline
                            }))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(to_hsla(if active {
                                p.text_brand
                            } else {
                                p.text_secondary
                            }))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state.library_filter = f;
                                cx.notify();
                            }))
                            .child(label)
                    }),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .id("lib-search-box")
                        .cursor_text()
                        .w(px(220.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if search_focused {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&search_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            let h = this.library_search_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.library_search_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(&view.library_search_input, p, search_focused, cx)),
                )
                .when(!view.state.library_search.trim().is_empty(), |d| {
                    d.child(
                        div()
                            .id("lib-search-all-chats")
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_brand_selected))
                            .border_1()
                            .border_color(to_hsla(p.stroke_brand))
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_brand))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, win, cx| {
                                let query = this.state.library_search.trim().to_string();
                                let profile = this.state.active_profile.clone();
                                this.session_picker_input
                                    .update(cx, |i, cx| i.set_text(query.clone(), cx));
                                this.open_overlay(
                                    crate::state::ActiveOverlay::SessionPicker,
                                    win,
                                    cx,
                                );
                                let _ = this.cmd_tx.send(
                                    crate::bridge::AppCommand::SearchSessionsRemote {
                                        profile,
                                        query,
                                    },
                                );
                            }))
                            .child("Search all chats"),
                    )
                }),
        );

    let mut list = div().flex().flex_col().gap(px(10.0));
    if filtered.is_empty() {
        list = list.child(
            div()
                .p(px(20.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child("No images, artifacts, files, or links found in loaded chats yet."),
        );
    } else {
        for (idx, item) in filtered.into_iter().enumerate() {
            let open_key = item.session_key.clone();
            let val_copy = item.value.clone();
            let val_open = item.value.clone();
            let html_opt = item.html_code.clone();
            let kind = item.kind;
            let ve_img = cx.entity().clone();
            let on_img: ImageClickCallback =
                std::rc::Rc::new(move |source, label, local_path, remote_url, win, cx| {
                    ve_img.update(cx, |this, cx| {
                        this.open_image_lightbox(source, label, local_path, remote_url, win, cx);
                    });
                });
            let img_preview = if kind == LibraryKind::Image {
                resolve_image_source(&item.value)
                    .map(|(src, local_path, label)| {
                        render_image_card(
                            src,
                            label,
                            local_path,
                            None,
                            p,
                            format!("lib-img-{idx}"),
                            Some(on_img.clone()),
                        )
                    })
                    .or_else(|| {
                        view.state.remote_images.get(&item.value).cloned().map(|src| {
                            render_image_card(
                                src,
                                item.title.clone(),
                                None,
                                Some(item.value.clone()),
                                p,
                                format!("lib-rimg-{idx}"),
                                Some(on_img.clone()),
                            )
                        })
                    })
            } else {
                None
            };
            let is_video_item = matches!(kind, LibraryKind::Link | LibraryKind::File)
                && hermes_host::is_video_ext(&item.value);
            let val_play = item.value.clone();
            let title_play = item.title.clone();

            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(to_hsla(p.surface_machine))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(to_hsla(p.surface_brand_selected))
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(to_hsla(p.text_brand))
                                            .child(kind.label()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(hermes_theme::ui_px(TYPE_BODY))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(to_hsla(p.text_primary))
                                            .child(item.title),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .when_some(html_opt, |d, html| {
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!("lib-prev-{idx}")))
                                                .cursor_pointer()
                                                .px(px(8.0))
                                                .py(px(3.0))
                                                .rounded(px(4.0))
                                                .bg(to_hsla(p.surface_brand))
                                                .text_size(hermes_theme::ui_px(11.0))
                                                .text_color(to_hsla(p.text_on_brand))
                                                .on_click(cx.listener(move |this, _, win, cx| {
                                                    this.state.active_page = ActivePage::Chat;
                                                    this.preview_html_artifact(html.clone(), win, cx);
                                                }))
                                                .child("Preview"),
                                        )
                                    })
                                    .when(is_video_item, |d| {
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!("lib-play-{idx}")))
                                                .cursor_pointer()
                                                .px(px(8.0))
                                                .py(px(3.0))
                                                .rounded(px(4.0))
                                                .bg(to_hsla(p.surface_brand))
                                                .text_size(hermes_theme::ui_px(11.0))
                                                .text_color(to_hsla(p.text_on_brand))
                                                .on_click(cx.listener(move |this, _, win, cx| {
                                                    let (lp, ru) = if kind == LibraryKind::Link {
                                                        (None, Some(val_play.clone()))
                                                    } else {
                                                        (
                                                            Some(std::path::PathBuf::from(
                                                                &val_play,
                                                            )),
                                                            None,
                                                        )
                                                    };
                                                    this.open_video_player(
                                                        title_play.clone(),
                                                        lp,
                                                        ru,
                                                        win,
                                                        cx,
                                                    );
                                                }))
                                                .child("Play"),
                                        )
                                    })
                                    .when(
                                        matches!(kind, LibraryKind::Link | LibraryKind::File),
                                        |d| {
                                            d.child(
                                                div()
                                                    .id(SharedString::from(format!("lib-open-{idx}")))
                                                    .cursor_pointer()
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(4.0))
                                                    .bg(to_hsla(p.surface_keycap))
                                                    .text_size(hermes_theme::ui_px(11.0))
                                                    .text_color(to_hsla(p.text_primary))
                                                    .hover(move |s| s.bg(hover))
                                                    .on_click(move |_, _, _| {
                                                        if kind == LibraryKind::Link {
                                                            let _ = hermes_host::open_external_url(&val_open);
                                                        } else {
                                                            let _ = hermes_host::open_local_file(
                                                                std::path::Path::new(&val_open),
                                                            );
                                                        }
                                                    })
                                                    .child("Open"),
                                            )
                                        },
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("lib-cp-{idx}")))
                                            .cursor_pointer()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(4.0))
                                            .bg(to_hsla(p.surface_keycap))
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_secondary))
                                            .hover(move |s| s.bg(hover))
                                            .on_click(move |_, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    val_copy.clone(),
                                                ));
                                            })
                                            .child("Copy"),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("lib-chat-{idx}")))
                                            .cursor_pointer()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(4.0))
                                            .bg(to_hsla(p.surface_selected))
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_primary))
                                            .on_click(cx.listener(move |this, _, _win, cx| {
                                                this.state.active_page = ActivePage::Chat;
                                                this.resume_session(
                                                    &open_key.profile,
                                                    &open_key.session_id,
                                                    cx,
                                                );
                                            }))
                                            .child("Open chat"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_tertiary))
                            .truncate()
                            .child(format!(
                                "{} · {} ({})",
                                item.value, item.session_title, item.profile
                            )),
                    )
                    .children(img_preview),
            );
        }
    }

    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(page_header(
            "LIBRARY",
            "Cross-chat gallery of images, HTML/SVG artifacts, files, and links from loaded sessions.",
            p,
        ))
        .child(filter_bar)
        .child(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{ChatMessage, TranscriptState};

    #[test]
    fn collect_library_items_aggregates_and_deduplicates_across_sessions() {
        let mut st = AppState::default();
        let k1 = SessionKey::new("local", "default", "s1");
        let k2 = SessionKey::new("local", "work", "s2");
        let mut t1 = TranscriptState {
            title: Some("Design".into()),
            ..Default::default()
        };
        let mut m1 = ChatMessage::assistant_streaming();
        m1.text = "See https://example.com/docs\n```html\n<h1>Hi</h1>\n```".into();
        m1.media_paths.push("C:/tmp/shot.png".into());
        t1.messages.push(m1);

        let mut t2 = TranscriptState {
            title: Some("Dup".into()),
            ..Default::default()
        };
        let mut m2 = ChatMessage::assistant_streaming();
        m2.text = "Same https://example.com/docs".into();
        t2.messages.push(m2);

        st.transcripts.insert(k1, t1);
        st.transcripts.insert(k2, t2);

        let items = collect_library_items(&st);
        assert_eq!(items.iter().filter(|i| i.kind == LibraryKind::Image).count(), 1);
        assert_eq!(items.iter().filter(|i| i.kind == LibraryKind::Artifact).count(), 1);
        assert_eq!(items.iter().filter(|i| i.kind == LibraryKind::Link).count(), 1);
    }

    #[test]
    fn filter_library_items_filters_by_kind_and_query() {
        let key = SessionKey::new("local", "default", "s1");
        let items = vec![
            LibraryItem {
                kind: LibraryKind::Image,
                title: "chart.png".into(),
                value: "C:/out/chart.png".into(),
                html_code: None,
                session_key: key.clone(),
                session_title: "Metrics".into(),
                profile: "default".into(),
            },
            LibraryItem {
                kind: LibraryKind::Link,
                title: "https://nousresearch.com".into(),
                value: "https://nousresearch.com".into(),
                html_code: None,
                session_key: key,
                session_title: "Research".into(),
                profile: "default".into(),
            },
        ];
        assert_eq!(filter_library_items(&items, LibraryFilter::Images, "").len(), 1);
        assert_eq!(filter_library_items(&items, LibraryFilter::All, "nous").len(), 1);
        assert!(filter_library_items(&items, LibraryFilter::Files, "").is_empty());
    }
}
