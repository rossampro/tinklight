use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, ClipboardItem, Context, FontWeight, MouseButton,
    SharedString, Window, div, ease_out_quint, list, prelude::*, px,
};
use hermes_protocol::{ServerRequestKind, fuzzy_rank};
use hermes_theme::{
    FONT_DISPLAY, FONT_MONO, TYPE_BODY, TYPE_DISPLAY_LG, TYPE_META, color_mix, to_hsla,
};
use serde_json::json;

use crate::app_view::HermesAppView;
use crate::primitives::{
    FileOpenCallback, ImageClickCallback, PortalIcon, SelectFocusCallback, SessionOpenCallback,
    StreamRevealState, VideoClickCallback, make_tooltip, render_animated_chevron,
    render_audio_card, render_collapsible_image_card, render_icon, render_image_card,
    render_markdown, render_markdown_with_callbacks, render_selectable_text,
    render_smooth_spinner, render_streaming_pulse, render_thinking_wave, render_video_card,
    resolve_image_source, wrap_smooth_scroll,
};
use crate::state::{ChatMessage, MessageRole, PendingRequest, extract_html_code_block};

/// Detect an active `@ref` token at the end of the composer text.
/// Returns `(byte_start_of_at, query_after_at)` when preceded by start-of-string or whitespace.
/// Find the active `/command` or `/skill` token around `cursor` anywhere in `text`.
/// Returns `(token_start, token_end, query_after_slash)` where `token_start` is at start
/// of input or preceded by whitespace (so URLs like `https://a/b` never trigger it).
pub fn active_slash_token(text: &str, cursor: usize) -> Option<(usize, usize, &str)> {
    let mut cur = cursor.min(text.len());
    while cur > 0 && !text.is_char_boundary(cur) {
        cur -= 1;
    }
    let start = text[..cur]
        .rfind(char::is_whitespace)
        .map(|i| {
            let ch = text[i..].chars().next().unwrap_or(' ');
            i + ch.len_utf8()
        })
        .unwrap_or(0);
    let end = text[cur..]
        .find(char::is_whitespace)
        .map(|rel| cur + rel)
        .unwrap_or(text.len());
    let token = &text[start..end];
    if !token.starts_with('/') {
        return None;
    }
    if start > 0 && !text[..start].chars().last().is_some_and(char::is_whitespace) {
        return None;
    }
    let q_end = cur.max(start + 1).min(end);
    Some((start, end, &text[start + 1..q_end]))
}

#[cfg(test)]
mod slash_token_tests {
    use super::*;

    #[test]
    fn active_slash_token_matches_start_mid_line_and_ignores_urls() {
        assert_eq!(active_slash_token("/rev", 4), Some((0, 4, "rev")));
        assert_eq!(
            active_slash_token("please run /ross-docs now", 21),
            Some((11, 21, "ross-docs"))
        );
        assert_eq!(
            active_slash_token("line1\n/sk", 9),
            Some((6, 9, "sk"))
        );
        assert_eq!(active_slash_token("see https://example.com/foo", 27), None);
        assert_eq!(active_slash_token("hello world", 5), None);
        assert_eq!(active_slash_token("/done next", 10), None);
    }
}

pub fn active_at_token(text: &str) -> Option<(usize, &str)> {
    let at_pos = text.rfind('@')?;
    if at_pos > 0 {
        let prev = text[..at_pos].chars().next_back()?;
        if !prev.is_whitespace() {
            return None;
        }
    }
    let query = &text[at_pos + 1..];
    if query.chars().any(char::is_whitespace) {
        return None;
    }
    Some((at_pos, query))
}

/// Extract `(goal, optional_status_or_summary)` from a `delegate_task` tool call for inline rendering.
pub fn summarize_delegate_tool(
    args_preview: Option<&str>,
    result_text: Option<&str>,
) -> Option<(String, Option<String>)> {
    let goal = args_preview
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .and_then(|v| {
            v.get("goal")
                .or_else(|| v.get("task"))
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string)
                .or_else(|| {
                    v.get("tasks")
                        .and_then(serde_json::Value::as_array)
                        .and_then(|arr| arr.first())
                        .and_then(|t| t.get("goal"))
                        .and_then(serde_json::Value::as_str)
                        .map(ToString::to_string)
                })
        })
        .map(|g| g.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())?;
    let status = result_text
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .and_then(|v| {
            v.get("status")
                .or_else(|| v.get("summary"))
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string)
        });
    Some((goal, status))
}

pub fn render_transcript(
    view: &HermesAppView,
    _window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> AnyElement {
    let p = view.state.palette;
    let Some(tr) = view.state.active_transcript() else {
        return render_empty_hero(view, cx).into_any_element();
    };

    if tr.messages.is_empty() && tr.pending_requests.is_empty() {
        return render_empty_hero(view, cx).into_any_element();
    }

    let show_ts = view.state.prefs.show_timestamps;
    let show_thinking = view.state.prefs.show_thinking;
    let chat_font_size = view.state.prefs.chat_font_size;
    let remote_images = std::rc::Rc::clone(&view.state.remote_images);
    let selecting_id = view.state.selecting_message_id.clone();
    let select_input = view.select_msg_input.clone();
    let list_state = view.transcript_list.clone();
    let max_scroll = f32::from(list_state.max_offset_for_scrollbar().y).max(0.0);
    let cur_scroll = (-f32::from(list_state.scroll_px_offset_for_scrollbar().y)).clamp(0.0, max_scroll);
    let scrolled_up = max_scroll > 40.0
        && !list_state.is_following_tail()
        && (max_scroll - cur_scroll) > 48.0;
    let smooth_on = view.state.prefs.smooth_animations;
    let scroll_anim = std::rc::Rc::clone(&view.transcript_scroll_anim);
    let transition_seq = view.transcript_transition_seq;
    let active_sid = view.state.active_session_id().map(ToString::to_string);
    let remote_working = active_sid.as_deref().is_some_and(|sid| {
        matches!(
            view.state
                .remote_session_status
                .get(sid)
                .map(String::as_str),
            Some("working" | "starting")
        )
    });
    let live_subagents = tr.subagents.iter().filter(|s| s.is_live()).count();
    let has_streaming_tail = tr
        .messages
        .last()
        .is_some_and(|m| m.role == MessageRole::Assistant && m.streaming);
    let fallback_label = if let Some(st) = tr.status_text.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        st.to_string()
    } else if live_subagents > 0 {
        format!(
            "Working ({live_subagents} sub-agent{} running)…",
            if live_subagents == 1 { "" } else { "s" }
        )
    } else {
        "Working…".to_string()
    };
    let show_fallback_working =
        !has_streaming_tail && (tr.running || remote_working || live_subagents > 0);
    let view_entity = cx.entity();

    let list_el = list(list_state, move |idx, win, cx| {
        let (msg, is_match, copied_feedback, visible_text_len, status_text, live_subs) = {
            let v = view_entity.read(cx);
            let Some(t) = v.state.active_transcript() else {
                return div().into_any_element();
            };
            let Some(m) = t.messages.get(idx).cloned() else {
                return div().into_any_element();
            };
            let vlen = (m.streaming && v.state.prefs.smooth_animations)
                .then(|| v.stream_reveals.get(&m.id).map(|s| s.displayed_len))
                .flatten();
            (
                m,
                v.state.find_matches.contains(&idx),
                v.state.copied_feedback.clone(),
                vlen,
                t.status_text.clone(),
                t.subagents.iter().filter(|s| s.is_live()).count(),
            )
        };
        let is_selecting = selecting_id.as_deref() == Some(msg.id.as_str());
        div()
            .w_full()
            .flex()
            .flex_row()
            .justify_center()
            .child(render_message_row(
                &msg,
                &p,
                show_ts,
                show_thinking,
                chat_font_size,
                is_match,
                is_selecting,
                copied_feedback.as_deref(),
                visible_text_len,
                status_text.as_deref(),
                live_subs,
                &remote_images,
                select_input.clone(),
                view_entity.clone(),
                win,
                cx,
            ))
            .into_any_element()
    })
    .size_full();

    let scroll_wrapped = wrap_smooth_scroll(list_el.into_any_element(), scroll_anim, smooth_on);

    let has_wallpaper = view.state.active_wallpaper_image.is_some();
    let hover = to_hsla(p.surface_hover);
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .overflow_hidden()
        .when(!has_wallpaper, |d| d.bg(to_hsla(p.stage)))
        .child(
            div()
                .flex_1()
                .w_full()
                .child(scroll_wrapped)
                .with_animation(
                    SharedString::from(format!("transcript-switch-{transition_seq}")),
                    Animation::new(Duration::from_millis(140)).with_easing(ease_out_quint()),
                    |el, d| el.opacity(0.35 + 0.65 * d),
                ),
        )
        .when(show_fallback_working, |d| {
            d.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .max_w(px(780.0))
                            .px(px(20.0))
                            .py(px(6.0))
                            .child(render_thinking_wave(
                                "transcript-working-fallback",
                                fallback_label,
                                p.text_brand,
                                p.text_tertiary,
                            )),
                    ),
            )
        })
        .when(scrolled_up, |d| {
            d.child(
                div()
                    .id("jump-to-latest")
                    .cursor_pointer()
                    .absolute()
                    .bottom(px(12.0))
                    .right(px(24.0))
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(99.0))
                    .bg(to_hsla(p.floating))
                    .border_1()
                    .border_color(to_hsla(p.stroke_floating))
                    .text_size(hermes_theme::ui_px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(to_hsla(p.text_primary))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(|this, _, win, cx| {
                        this.smooth_scroll_transcript_to_end(win, cx);
                    }))
                    .child("↓ Jump to latest")
                    .with_animation(
                        "jump-to-latest-enter",
                        Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                        |el, d| el.opacity(d).mb(px(-6.0 * (1.0 - d))),
                    ),
            )
        })
        .into_any_element()
}

fn bot_accent_hsla(view: &HermesAppView) -> Option<gpui::Hsla> {
    if !view.state.prefs.bot_accent_tint {
        return None;
    }
    let hex = view
        .state
        .profiles
        .iter()
        .find(|pr| pr.name == view.state.active_profile)
        .and_then(|pr| pr.bot_meta_color())?;
    let rgba = crate::shell_sidebar::parse_hex_color(hex)?;
    Some(to_hsla(rgba))
}

fn contrasting_ink(bg: gpui::Hsla) -> gpui::Hsla {
    if bg.color.lightness > 0.62 {
        to_hsla(gpui::rgb(0x111116))
    } else {
        to_hsla(gpui::rgb(0xffffff))
    }
}

fn render_empty_hero(view: &HermesAppView, cx: &mut Context<HermesAppView>) -> gpui::Div {
    use chrono::Timelike;
    let p = &view.state.palette;
    let active_prof = view
        .state
        .profiles
        .iter()
        .find(|pr| pr.name == view.state.active_profile);
    let bot_label = active_prof
        .map(|pr| pr.display_label())
        .unwrap_or_else(|| view.state.active_profile.clone());
    let bot_color = active_prof
        .and_then(|pr| pr.bot_meta_color())
        .and_then(|hex| {
            u32::from_str_radix(hex.trim().trim_start_matches('#'), 16)
                .ok()
                .map(gpui::rgb)
        })
        .unwrap_or(p.surface_brand);
    let ring_color = bot_accent_hsla(view).unwrap_or_else(|| to_hsla(p.stroke_brand));
    let greeting = format!(
        "{}, {}!",
        crate::state::time_of_day_greeting(chrono::Local::now().hour()),
        bot_label
    );
    let bot_avatar = view.state.profile_avatars.get(&view.state.active_profile);
    let model = if view.state.active_model.is_empty() {
        "Waiting for gateway model...".to_string()
    } else {
        view.state.active_model.clone()
    };
    let timing = view
        .state
        .spawn_to_window_ms
        .map(|ms| format!("Window {ms}ms"))
        .unwrap_or_default();

    let starters = [
        "Summarize today's focus",
        "Review open Kanban tasks",
        "Check system & gateway status",
        "Help me brainstorm an idea",
    ];
    let hover = to_hsla(p.surface_hover);

    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .flex_1()
        .w_full()
        .gap(px(14.0))
        .px(px(24.0))
        .when(view.state.active_wallpaper_image.is_none(), |d| {
            d.bg(to_hsla(p.stage))
        })
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .p(px(3.0))
                        .rounded_full()
                        .border_2()
                        .border_color(gpui::ColorExt::opacity(&ring_color, 0.65))
                        .child(crate::shell_sidebar::render_bot_avatar(
                            bot_avatar,
                            &bot_label,
                            bot_color,
                            48.0,
                            24.0,
                        )),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(to_hsla(p.text_secondary))
                        .child(bot_label),
                ),
        )
        .child(
            div()
                .font_family(FONT_DISPLAY)
                .text_size(hermes_theme::ui_px(TYPE_DISPLAY_LG))
                .text_color(to_hsla(p.text_primary))
                .child(greeting),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(999.0))
                        .bg(to_hsla(p.surface_brand_selected))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_brand))
                        .child(model),
                )
                .when(!timing.is_empty(), |d| {
                    d.child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_quaternary))
                            .child(timing),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .pt(px(8.0))
                .children(starters.iter().enumerate().map(|(i, prompt)| {
                    let text = (*prompt).to_string();
                    div()
                        .id(SharedString::from(format!("starter-{i}")))
                        .cursor_pointer()
                        .px(px(12.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_machine))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.submit_text(text.clone(), cx);
                        }))
                        .child(*prompt)
                })),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_message_row(
    msg: &ChatMessage,
    p: &hermes_theme::PortalPalette,
    show_ts: bool,
    show_thinking: bool,
    chat_font_size: f32,
    is_find_match: bool,
    is_selecting: bool,
    copied_feedback: Option<&str>,
    visible_text_len: Option<usize>,
    status_text: Option<&str>,
    live_subagents: usize,
    remote_images: &std::collections::HashMap<String, gpui::ImageSource>,
    select_input: gpui::Entity<crate::primitives::TextInput>,
    view_entity: gpui::Entity<HermesAppView>,
    window: &mut Window,
    cx: &mut gpui::App,
) -> AnyElement {
    let chat_selection = view_entity.read(cx).chat_selection.clone();
    let on_sel_focus: SelectFocusCallback = {
        let ve = view_entity.clone();
        std::rc::Rc::new(move |win, cx| {
            ve.update(cx, |this, cx| {
                let fh = this.chat_selection_focus.clone();
                win.focus(&fh, cx);
                cx.notify();
            });
        })
    };
    let ve_copy_cb = view_entity.clone();
    let on_copy: crate::primitives::CopyCallback =
        std::rc::Rc::new(move |key: String, cx: &mut gpui::App| {
            ve_copy_cb.update(cx, |v, cx| v.mark_copied(key, cx));
        });
    let outer = div()
        .w_full()
        .max_w(px(780.0))
        .px(px(20.0))
        .py(px(10.0))
        .when(is_find_match, |d| d.bg(to_hsla(p.surface_brand_selected)));

    let is_fresh = msg.is_fresh(Duration::from_millis(650));
    let row = match msg.role {
        MessageRole::User => {
            let actions = render_message_actions(
                msg,
                p,
                is_selecting,
                copied_feedback,
                view_entity.clone(),
                true,
            );
            let mut extra_media = div().flex().flex_col().items_end().gap(px(6.0));
            let mut has_media = false;
            let on_img_u: ImageClickCallback = {
                let ve = view_entity.clone();
                std::rc::Rc::new(move |source, label, local_path, remote_url, win, cx| {
                    ve.update(cx, |this, cx| {
                        this.open_image_lightbox(source, label, local_path, remote_url, win, cx);
                    });
                })
            };
            let on_vid_u: VideoClickCallback = {
                let ve = view_entity.clone();
                std::rc::Rc::new(move |label, local_path, remote_url, win, cx| {
                    ve.update(cx, |this, cx| {
                        this.open_video_player(label, local_path, remote_url, win, cx);
                    });
                })
            };
            for (ii, img) in msg.inline_images.iter().enumerate() {
                has_media = true;
                let ck = format!("user-inline-img-{}-{ii}", msg.id);
                let is_collapsed = view_entity
                    .read(cx)
                    .state
                    .collapsed_images
                    .contains(&ck);
                let ve_tgl = view_entity.clone();
                let mid_tgl = msg.id.clone();
                let ck_tgl = ck.clone();
                let on_tgl = std::rc::Rc::new(move |_win: &mut Window, cx: &mut gpui::App| {
                    ve_tgl.update(cx, |v, cx| v.toggle_image_collapsed(&mid_tgl, &ck_tgl, cx));
                });
                extra_media = extra_media.child(render_collapsible_image_card(
                    img.source.clone(),
                    img.label.clone(),
                    None,
                    None,
                    p,
                    format!("user-inline-img-open-{}-{ii}", msg.id),
                    Some(on_img_u.clone()),
                    is_collapsed,
                    Some(on_tgl),
                ));
            }
            for (mi, raw_media) in msg.media_paths.iter().enumerate() {
                if hermes_host::is_audio_ext(raw_media) {
                    let pth = std::path::PathBuf::from(raw_media);
                    let (local_path, remote_url, label) = if pth.is_file() {
                        let lbl = pth
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("audio")
                            .to_string();
                        (Some(pth), None, lbl)
                    } else if raw_media.starts_with("http://") || raw_media.starts_with("https://")
                    {
                        let lbl = raw_media
                            .split(['?', '#'])
                            .next()
                            .unwrap_or(raw_media)
                            .rsplit('/')
                            .next()
                            .unwrap_or("audio")
                            .to_string();
                        (None, Some(raw_media.clone()), lbl)
                    } else {
                        continue;
                    };
                    has_media = true;
                    extra_media = extra_media.child(render_audio_card(
                        label,
                        local_path,
                        remote_url,
                        p,
                        format!("user-aud-{}-{mi}", msg.id),
                        Some(on_vid_u.clone()),
                    ));
                } else if hermes_host::is_video_ext(raw_media) {
                    let pth = std::path::PathBuf::from(raw_media);
                    let (local_path, remote_url, label) = if pth.is_file() {
                        let lbl = pth
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("video")
                            .to_string();
                        (Some(pth), None, lbl)
                    } else if raw_media.starts_with("http://") || raw_media.starts_with("https://")
                    {
                        let lbl = raw_media
                            .split(['?', '#'])
                            .next()
                            .unwrap_or(raw_media)
                            .rsplit('/')
                            .next()
                            .unwrap_or("video")
                            .to_string();
                        (None, Some(raw_media.clone()), lbl)
                    } else {
                        continue;
                    };
                    has_media = true;
                    extra_media = extra_media.child(render_video_card(
                        label,
                        local_path,
                        remote_url,
                        p,
                        format!("user-vid-{}-{mi}", msg.id),
                        Some(on_vid_u.clone()),
                    ));
                } else if let Some((src, local_path, label)) = resolve_image_source(raw_media) {
                    has_media = true;
                    let ck = format!("user-img-{}-{mi}", msg.id);
                    let is_collapsed = view_entity
                        .read(cx)
                        .state
                        .collapsed_images
                        .contains(&ck);
                    let ve_tgl = view_entity.clone();
                    let mid_tgl = msg.id.clone();
                    let ck_tgl = ck.clone();
                    let on_tgl = std::rc::Rc::new(move |_win: &mut Window, cx: &mut gpui::App| {
                        ve_tgl.update(cx, |v, cx| v.toggle_image_collapsed(&mid_tgl, &ck_tgl, cx));
                    });
                    extra_media = extra_media.child(render_collapsible_image_card(
                        src,
                        label,
                        local_path,
                        None,
                        p,
                        format!("user-img-open-{}-{mi}", msg.id),
                        Some(on_img_u.clone()),
                        is_collapsed,
                        Some(on_tgl),
                    ));
                }
            }
            let bubble = if is_selecting {
                render_select_box(msg.id.clone(), select_input, view_entity.clone(), p, window, cx)
            } else {
                div()
                    .max_w(px(680.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(16.0))
                    .bg(to_hsla(p.user_bubble))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .text_size(px(chat_font_size))
                    .line_height(px((chat_font_size * 1.5).round()))
                    .text_color(to_hsla(p.text_primary))
                    .child(render_selectable_text(
                        format!("user-msg-{}", msg.id),
                        msg.text.clone(),
                        Vec::new(),
                        Vec::new(),
                        chat_font_size,
                        (chat_font_size * 1.5).round(),
                        to_hsla(p.text_primary),
                        to_hsla(p.surface_brand_selected),
                        false,
                        chat_selection.clone(),
                        on_sel_focus.clone(),
                    ))
                    .into_any_element()
            };
            let user_session_pills = render_session_ref_pills(
                &msg.text,
                &format!("u-{}", msg.id),
                p,
                &view_entity,
                cx,
            );
            outer.child(
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .w_full()
                    .gap(px(3.0))
                    .when(!msg.text.trim().is_empty() || is_selecting || !has_media, |d| {
                        d.child(bubble)
                    })
                    .when_some(user_session_pills, |d, pills| d.child(pills))
                    .when(has_media, |d| d.child(extra_media))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .when(show_ts && msg.timestamp.is_some(), |d| {
                                d.child(
                                    div()
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_quaternary))
                                        .child(msg.timestamp.clone().unwrap_or_default()),
                                )
                            })
                            .child(actions),
                    ),
            )
        }
        MessageRole::System => {
            let line_count = msg.text.lines().count();
            let char_count = msg.text.chars().count();
            if char_count > 240 || line_count > 3 {
                let first_line = msg
                    .text
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("System message")
                    .trim();
                let preview: String = first_line.chars().take(100).collect();
                let mid = msg.id.clone();
                let ve_toggle = view_entity.clone();
                let copy_text = msg.text.clone();
                let hover = to_hsla(p.surface_hover);
                let mut card = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(780.0))
                    .min_w_0()
                    .overflow_hidden()
                    .rounded(px(6.0))
                    .bg(to_hsla(p.surface_machine))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .child(
                        div()
                            .id(SharedString::from(format!("sys-toggle-{}", msg.id)))
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(12.0))
                            .py(px(7.0))
                            .hover(move |s| s.bg(hover))
                            .on_click(move |_, _win, cx| {
                                ve_toggle.update(cx, |this, cx| {
                                    this.toggle_notice_expanded(&mid, cx);
                                });
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(render_animated_chevron(
                                        SharedString::from(format!("sys-chev-{}", msg.id)),
                                        msg.notice_expanded,
                                        10.0,
                                        p.text_quaternary,
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(FONT_MONO)
                                            .text_size(px((chat_font_size - 2.0).max(10.0)))
                                            .text_color(to_hsla(p.text_secondary))
                                            .child(preview),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(FONT_MONO)
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(p.text_quaternary))
                                            .child(format!("{char_count} chars")),
                                    ),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("sys-copy-{}", msg.id)))
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(move |_, _win, cx| {
                                        cx.stop_propagation();
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_text.clone(),
                                        ));
                                    })
                                    .child("Copy"),
                            ),
                    );
                if msg.notice_expanded {
                    card = card.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .border_t_1()
                            .border_color(to_hsla(p.stroke_hairline))
                            .px(px(12.0))
                            .py(px(8.0))
                            .font_family(FONT_MONO)
                            .text_size(px((chat_font_size - 2.0).max(10.0)))
                            .text_color(to_hsla(p.text_secondary))
                            .child(msg.text.clone())
                            .with_animation(
                                SharedString::from(format!("sys-expand-{}", msg.id)),
                                Animation::new(Duration::from_millis(160))
                                    .with_easing(ease_out_quint()),
                                |el, d| el.opacity(d).mt(px(4.0 * (1.0 - d))),
                            ),
                    );
                }
                outer.child(card)
            } else {
                outer.child(
                    div()
                        .w_full()
                        .max_w(px(760.0))
                        .min_w_0()
                        .overflow_hidden()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_machine))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .font_family(FONT_MONO)
                        .text_size(px((chat_font_size - 2.0).max(10.0)))
                        .text_color(to_hsla(p.text_secondary))
                        .child(msg.text.clone()),
                )
            }
        }
        MessageRole::ReviewNote => {
            let label = msg
                .notice_title
                .clone()
                .unwrap_or_else(|| "Self-improvement review".to_string());
            let detail = msg.text.clone();
            let show_review_btn = detail.to_ascii_lowercase().contains("/memory pending");

            let elapsed_ms = msg
                .created_at
                .map(|t| t.elapsed().as_millis() as f32)
                .unwrap_or(1000.0);
            let playing = elapsed_ms < 950.0;
            if playing {
                window.request_animation_frame();
            }
            let icon_alpha = if playing {
                (elapsed_ms / 200.0).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let title_alpha = if playing {
                ((elapsed_ms - 35.0) / 480.0).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let detail_alpha = if playing {
                ((elapsed_ms - 550.0) / 400.0).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let glow_alpha = if playing && elapsed_ms < 740.0 {
                (1.0 - (elapsed_ms / 740.0)) * 0.22
            } else {
                0.0
            };
            let icon_color = gpui::hsla(38.0 / 360.0, 0.72, 0.66, icon_alpha);
            let title_color = gpui::hsla(38.0 / 360.0, 0.68, 0.70, title_alpha);
            let mut detail_color = to_hsla(p.text_secondary);
            detail_color.alpha *= detail_alpha;
            let row_bg = gpui::hsla(38.0 / 360.0, 0.65, 0.55, glow_alpha * 0.28);
            let row_border = gpui::hsla(38.0 / 360.0, 0.72, 0.66, glow_alpha);
            let hover = to_hsla(p.surface_hover);

            let ve_review = view_entity.clone();
            outer.child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .w_full()
                    .max_w(px(780.0))
                    .min_w_0()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(row_bg)
                    .border_1()
                    .border_color(row_border)
                    .child(
                        div()
                            .flex_shrink_0()
                            .pt(px(1.0))
                            .text_size(px((chat_font_size - 1.0).max(11.0)))
                            .text_color(icon_color)
                            .child("💡"),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px((chat_font_size - 1.0).max(11.0)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(title_color)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px((chat_font_size - 1.0).max(11.0)))
                            .text_color(detail_color)
                            .child(detail),
                    )
                    .when(show_review_btn, |d| {
                        let mut btn_color = to_hsla(p.text_brand);
                        btn_color.alpha *= detail_alpha;
                        d.child(
                            div()
                                .id(SharedString::from(format!("review-mem-{}", msg.id)))
                                .flex_shrink_0()
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .text_size(px((chat_font_size - 1.0).max(11.0)))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(btn_color)
                                .hover(move |s| s.bg(hover))
                                .on_click(move |_, _win, cx| {
                                    ve_review.update(cx, |this, cx| {
                                        this.run_slash_command("/memory pending", cx);
                                    });
                                })
                                .child("Review changes"),
                        )
                    }),
            )
        }
        MessageRole::Notice => {
            let title = msg
                .notice_title
                .clone()
                .unwrap_or_else(|| "Notice".to_string());
            let low = title.to_ascii_lowercase();
            let badge = if low.contains("delegation")
                || low.contains("subagent")
                || low.contains("sub-agent")
            {
                "Sub-agent"
            } else if low.contains("kanban") {
                "Kanban"
            } else if low.contains("cron") {
                "Cron"
            } else if low.contains("background")
                || low.contains("important")
                || low.contains("process")
            {
                "Background"
            } else {
                "Notice"
            };
            let hint = if msg.notice_expanded {
                "click to collapse".to_string()
            } else if msg.text.is_empty() {
                "empty".to_string()
            } else {
                format!("{} chars", msg.text.chars().count())
            };
            let mid = msg.id.clone();
            let ve_toggle = view_entity.clone();
            let copy_text = msg.text.clone();
            let hover = to_hsla(p.surface_hover);

            let mut card = div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(px(780.0))
                .min_w_0()
                .overflow_hidden()
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .id(SharedString::from(format!("notice-toggle-{}", msg.id)))
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .hover(move |s| s.bg(hover))
                        .on_click(move |_, _win, cx| {
                            ve_toggle.update(cx, |this, cx| {
                                this.toggle_notice_expanded(&mid, cx);
                            });
                        })
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap(px(7.0))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .child(render_animated_chevron(
                                            SharedString::from(format!("notice-chev-{}", msg.id)),
                                            msg.notice_expanded,
                                            11.0,
                                            p.text_quaternary,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(99.0))
                                        .bg(to_hsla(p.surface_brand_selected))
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(to_hsla(p.text_brand))
                                        .child(badge),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_primary))
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .font_family(FONT_MONO)
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.text_quaternary))
                                        .child(hint),
                                ),
                        )
                        .when(!copy_text.is_empty(), |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("notice-copy-{}", msg.id)))
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(move |_, _win, cx| {
                                        cx.stop_propagation();
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_text.clone(),
                                        ));
                                    })
                                    .child("Copy"),
                            )
                        }),
                );

            if msg.notice_expanded && !msg.text.is_empty() {
                let on_img_n: ImageClickCallback = {
                    let ve = view_entity.clone();
                    std::rc::Rc::new(move |source, label, local_path, remote_url, win, cx| {
                        ve.update(cx, |this, cx| {
                            this.open_image_lightbox(source, label, local_path, remote_url, win, cx);
                        });
                    })
                };
                let on_vid_n: VideoClickCallback = {
                    let ve = view_entity.clone();
                    std::rc::Rc::new(move |label, local_path, remote_url, win, cx| {
                        ve.update(cx, |this, cx| {
                            this.open_video_player(label, local_path, remote_url, win, cx);
                        });
                    })
                };
                card = card.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .border_t_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .px(px(12.0))
                        .py(px(10.0))
                        .child(render_markdown(
                            &msg.text,
                            p,
                            chat_font_size,
                            &msg.id,
                            remote_images,
                            copied_feedback,
                            Some(on_copy.clone()),
                            Some(on_img_n),
                            Some(on_vid_n),
                            Some((&chat_selection, &on_sel_focus)),
                        ))
                        .with_animation(
                            SharedString::from(format!("notice-expand-{}", msg.id)),
                            Animation::new(Duration::from_millis(160))
                                .with_easing(ease_out_quint()),
                            |el, d| el.opacity(d).mt(px(4.0 * (1.0 - d))),
                        ),
                );
            }

            outer.child(card)
        }
        MessageRole::Assistant => {
            let mut body = div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .w_full()
                .min_w_0()
                .max_w(px(780.0));

            if show_thinking && !msg.thinking.is_empty() {
                let cleaned_thinking = format_reasoning_display(&msg.thinking);
                if !cleaned_thinking.trim().is_empty() {
                    let think_id = SharedString::from(format!("think-toggle-{}", msg.id));
                    let mid = msg.id.clone();
                    let ve = view_entity.clone();
                    let is_thinking_live = msg.streaming && msg.text.is_empty();
                    let header_label = match extract_thought_heading(&cleaned_thinking) {
                        Some(title) if is_thinking_live => format!("Thinking · {title}…"),
                        Some(title) => format!("Thought · {title}"),
                        None => {
                            let char_count = cleaned_thinking.chars().count();
                            if is_thinking_live {
                                format!("Thinking… ({char_count} chars)")
                            } else {
                                format!("Thought ({char_count} chars)")
                            }
                        }
                    };
                    let think_font = (chat_font_size - 2.0).max(10.0);
                    let mut think_palette = *p;
                    think_palette.text_primary = p.text_tertiary;
                    think_palette.text_secondary = p.text_tertiary;

                    let mut think_card = div()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(10.0))
                        .bg(to_hsla(p.surface_machine))
                        .border_l_2()
                        .border_color(to_hsla(p.stroke_control))
                        .child(
                            div()
                                .id(think_id)
                                .cursor_pointer()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(think_font))
                                .text_color(to_hsla(p.text_tertiary))
                                .on_click(move |_, _, cx| {
                                    let mid = mid.clone();
                                    ve.update(cx, |v, cx| {
                                        v.toggle_thinking(&mid, cx);
                                    });
                                })
                                .child(render_animated_chevron(
                                    SharedString::from(format!("think-chev-{}", msg.id)),
                                    msg.thinking_expanded,
                                    10.0,
                                    p.text_quaternary,
                                ))
                                .when(is_thinking_live, |d| {
                                    d.child(render_smooth_spinner(
                                        SharedString::from(format!("think-spin-{}", msg.id)),
                                        10.0,
                                        p.text_brand,
                                    ))
                                })
                                .child(div().flex_1().min_w_0().truncate().child(header_label)),
                        );

                    if msg.thinking_expanded {
                        think_card = think_card.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .pt(px(6.0))
                                .border_t_1()
                                .border_color(to_hsla(p.stroke_hairline))
                                .child(render_markdown(
                                    &cleaned_thinking,
                                    &think_palette,
                                    think_font,
                                    &format!("{}-think", msg.id),
                                    remote_images,
                                    copied_feedback,
                                    Some(on_copy.clone()),
                                    None,
                                    None,
                                    Some((&chat_selection, &on_sel_focus)),
                                ))
                                .with_animation(
                                    SharedString::from(format!("think-expand-{}", msg.id)),
                                    Animation::new(Duration::from_millis(160))
                                        .with_easing(ease_out_quint()),
                                    |el, d| el.opacity(d).mt(px(4.0 * (1.0 - d))),
                                ),
                        );
                    }

                    body = body.child(think_card);
                }
            }

            let on_img_a: ImageClickCallback = {
                let ve = view_entity.clone();
                std::rc::Rc::new(move |source, label, local_path, remote_url, win, cx| {
                    ve.update(cx, |this, cx| {
                        this.open_image_lightbox(source, label, local_path, remote_url, win, cx);
                    });
                })
            };
            let on_vid_a: VideoClickCallback = {
                let ve = view_entity.clone();
                std::rc::Rc::new(move |label, local_path, remote_url, win, cx| {
                    ve.update(cx, |this, cx| {
                        this.open_video_player(label, local_path, remote_url, win, cx);
                    });
                })
            };

            if msg.tools.len() == 1 {
                body = body.child(render_tool_row(
                    &msg.tools[0],
                    0,
                    &msg.id,
                    p,
                    chat_font_size,
                    copied_feedback,
                    &on_copy,
                    &on_img_a,
                    remote_images,
                    &view_entity,
                ));
            } else if msg.tools.len() >= 2 {
                let summary = crate::tool_display::summarize_tool_run(&msg.tools);
                let grp_id = SharedString::from(format!("tool-grp-{}", msg.id));
                let mid_grp = msg.id.clone();
                let ve_grp = view_entity.clone();
                let hover_bg = to_hsla(p.surface_hover);
                let lead_glyph: AnyElement = if summary.live && !msg.tools_group_expanded {
                    render_smooth_spinner(
                        SharedString::from(format!("tool-grp-spin-{}", msg.id)),
                        11.0,
                        p.text_brand,
                    )
                } else if summary.has_error {
                    div()
                        .w(px(12.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(hermes_theme::ui_px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(to_hsla(p.text_danger))
                        .child("!")
                        .into_any_element()
                } else {
                    div()
                        .w(px(12.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(hermes_theme::ui_px(10.0))
                        .text_color(to_hsla(p.text_quaternary))
                        .child("✓")
                        .into_any_element()
                };

                let mut grp_col = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .id(grp_id)
                            .cursor_pointer()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(6.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(move |_, _, cx| {
                                let mid = mid_grp.clone();
                                ve_grp.update(cx, |v, cx| {
                                    v.toggle_tools_group(&mid, cx);
                                });
                            })
                            .child(div().flex_shrink_0().flex().items_center().child(lead_glyph))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .font_weight(if summary.live {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(to_hsla(if summary.live {
                                        p.text_primary
                                    } else {
                                        p.text_secondary
                                    }))
                                    .child(summary.label),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_quaternary))
                                    .child(format!("{} steps", summary.step_count)),
                            )
                            .when_some(summary.duration_label, |d, dur| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .font_family(FONT_MONO)
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.text_quaternary))
                                        .child(dur),
                                )
                            })
                            .child(render_animated_chevron(
                                SharedString::from(format!("tool-grp-chev-{}", msg.id)),
                                msg.tools_group_expanded,
                                10.0,
                                p.text_quaternary,
                            )),
                    );

                if msg.tools_group_expanded {
                    let mut nested = div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .min_w_0()
                        .gap(px(2.0))
                        .ml(px(11.0))
                        .pl(px(10.0))
                        .border_l_2()
                        .border_color(to_hsla(p.stroke_hairline));
                    for (t_idx, tool) in msg.tools.iter().enumerate() {
                        nested = nested.child(render_tool_row(
                            tool,
                            t_idx,
                            &msg.id,
                            p,
                            chat_font_size,
                            copied_feedback,
                            &on_copy,
                            &on_img_a,
                            remote_images,
                            &view_entity,
                        ));
                    }
                    grp_col = grp_col.child(nested.with_animation(
                        SharedString::from(format!("tool-grp-expand-{}", msg.id)),
                        Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
                        |el, d| el.opacity(d).mt(px(3.0 * (1.0 - d))),
                    ));
                }

                body = body.child(grp_col);
            }

            let shown_text = if msg.streaming {
                if let Some(vlen) = visible_text_len {
                    let safe_len = StreamRevealState::snap_to_char_boundary(
                        &msg.text,
                        vlen.min(msg.text.len()),
                    );
                    &msg.text[..safe_len]
                } else {
                    &msg.text
                }
            } else {
                &msg.text
            };
            if is_selecting && !msg.text.is_empty() {
                body = body.child(render_select_box(
                    msg.id.clone(),
                    select_input,
                    view_entity.clone(),
                    p,
                    window,
                    cx,
                ));
            } else if !shown_text.is_empty() {
                let is_remote = view_entity.read(cx).state.connection_id != "local";
                let on_file: Option<FileOpenCallback> = is_remote.then(|| {
                    let ve_f = view_entity.clone();
                    std::rc::Rc::new(move |path: String, label: String, cx: &mut gpui::App| {
                        ve_f.update(cx, |v, cx| v.open_remote_file(path, label, cx));
                    }) as FileOpenCallback
                });
                let on_session: Option<SessionOpenCallback> = Some({
                    let ve_s = view_entity.clone();
                    std::rc::Rc::new(move |raw: String, _win: &mut Window, cx: &mut gpui::App| {
                        ve_s.update(cx, |v, cx| v.open_session_ref(&raw, cx));
                    })
                });
                let linkified_text = if shown_text.contains("@session:") {
                    let ve_ref = view_entity.read(cx);
                    crate::session_refs::linkify_session_refs_with_titles(shown_text, &|sref| {
                        ve_ref.state.resolve_session_ref(sref).title
                    })
                } else {
                    shown_text.to_string()
                };
                let collapsed_snapshot = view_entity.read(cx).state.collapsed_images.clone();
                let on_toggle_img = {
                    let ve_ti = view_entity.clone();
                    let mid_ti = msg.id.clone();
                    std::rc::Rc::new(move |ck: String, _win: &mut Window, cx: &mut gpui::App| {
                        ve_ti.update(cx, |v, cx| v.toggle_image_collapsed(&mid_ti, &ck, cx));
                    })
                };
                let mut response_card = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(14.0))
                    .bg(to_hsla(p.assistant_bubble))
                    .border_1()
                    .border_color(to_hsla(hermes_theme::with_alpha(p.stroke_hairline, 0.45)))
                    .child(render_markdown_with_callbacks(
                        &linkified_text,
                        p,
                        chat_font_size,
                        &msg.id,
                        remote_images,
                        copied_feedback,
                        Some(on_copy.clone()),
                        Some(on_img_a.clone()),
                        Some(on_vid_a.clone()),
                        on_file,
                        on_session,
                        Some((&chat_selection, &on_sel_focus)),
                        Some(&collapsed_snapshot),
                        Some(on_toggle_img),
                    ));
                if msg.streaming {
                    let st_trimmed = status_text.map(str::trim).filter(|s| !s.is_empty());
                    response_card = response_card.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_start()
                            .gap(px(6.0))
                            .pt(px(2.0))
                            .child(div().flex_shrink_0().pt(px(5.0)).child(render_streaming_pulse(
                                SharedString::from(format!("stream-pulse-{}", msg.id)),
                                p.text_brand,
                            )))
                            .when_some(st_trimmed, |d, st| {
                                d.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_tertiary))
                                        .child(st.to_string()),
                                )
                            }),
                    );
                }
                body = body.child(response_card);
            } else if msg.streaming {
                let wave_label = if let Some(st) =
                    status_text.map(str::trim).filter(|s| !s.is_empty())
                {
                    st.to_string()
                } else if let Some(tool) = msg.tools.iter().find(|t| !t.done) {
                    format!("Running {}…", tool.name)
                } else if !msg.thinking.is_empty() {
                    "Thinking…".to_string()
                } else if live_subagents > 0 {
                    format!(
                        "Working ({live_subagents} sub-agent{} running)…",
                        if live_subagents == 1 { "" } else { "s" }
                    )
                } else {
                    "Working…".to_string()
                };
                body = body.child(render_thinking_wave(
                    SharedString::from(format!("think-wave-{}", msg.id)),
                    wave_label,
                    p.text_brand,
                    p.text_tertiary,
                ));
            }

            for (mi, raw_media) in msg.media_paths.iter().enumerate() {
                if !text_mentions_media_path(&msg.text, raw_media) {
                    if hermes_host::is_audio_ext(raw_media) {
                        let pth = std::path::PathBuf::from(raw_media);
                        let (local_path, remote_url, label) = if pth.is_file() {
                            let lbl = pth
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("audio")
                                .to_string();
                            (Some(pth), None, lbl)
                        } else if raw_media.starts_with("http://")
                            || raw_media.starts_with("https://")
                        {
                            let lbl = raw_media
                                .split(['?', '#'])
                                .next()
                                .unwrap_or(raw_media)
                                .rsplit('/')
                                .next()
                                .unwrap_or("audio")
                                .to_string();
                            (None, Some(raw_media.clone()), lbl)
                        } else {
                            continue;
                        };
                        body = body.child(render_audio_card(
                            label,
                            local_path,
                            remote_url,
                            p,
                            format!("asst-aud-{}-{mi}", msg.id),
                            Some(on_vid_a.clone()),
                        ));
                    } else if hermes_host::is_video_ext(raw_media) {
                        let pth = std::path::PathBuf::from(raw_media);
                        let (local_path, remote_url, label) = if pth.is_file() {
                            let lbl = pth
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("video")
                                .to_string();
                            (Some(pth), None, lbl)
                        } else if raw_media.starts_with("http://")
                            || raw_media.starts_with("https://")
                        {
                            let lbl = raw_media
                                .split(['?', '#'])
                                .next()
                                .unwrap_or(raw_media)
                                .rsplit('/')
                                .next()
                                .unwrap_or("video")
                                .to_string();
                            (None, Some(raw_media.clone()), lbl)
                        } else {
                            continue;
                        };
                        body = body.child(render_video_card(
                            label,
                            local_path,
                            remote_url,
                            p,
                            format!("asst-vid-{}-{mi}", msg.id),
                            Some(on_vid_a.clone()),
                        ));
                    } else if let Some((src, local_path, label)) = resolve_image_source(raw_media) {
                        let ck = format!("asst-img-{}-{mi}", msg.id);
                        let is_collapsed = view_entity
                            .read(cx)
                            .state
                            .collapsed_images
                            .contains(&ck);
                        let ve_tgl = view_entity.clone();
                        let mid_tgl = msg.id.clone();
                        let ck_tgl = ck.clone();
                        let on_tgl = std::rc::Rc::new(
                            move |_win: &mut Window, cx: &mut gpui::App| {
                                ve_tgl.update(cx, |v, cx| {
                                    v.toggle_image_collapsed(&mid_tgl, &ck_tgl, cx)
                                });
                            },
                        );
                        body = body.child(render_collapsible_image_card(
                            src,
                            label,
                            local_path,
                            None,
                            p,
                            format!("asst-img-open-{}-{mi}", msg.id),
                            Some(on_img_a.clone()),
                            is_collapsed,
                            Some(on_tgl),
                        ));
                    }
                }
            }

            if let Some(pills) = render_session_ref_pills(
                shown_text,
                &format!("a-{}", msg.id),
                p,
                &view_entity,
                cx,
            ) {
                body = body.child(pills);
            }

            if let Some(err) = &msg.error {
                body = body.child(
                    div()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.danger_tint))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_danger))
                        .child(err.clone()),
                );
            }

            if !msg.streaming && !msg.text.is_empty() {
                let mut footer = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .pt(px(2.0));
                if show_ts || msg.usage_summary.is_some() {
                    let mut meta_parts = Vec::new();
                    if show_ts && let Some(ts) = &msg.timestamp {
                        meta_parts.push(ts.clone());
                    }
                    if let Some(u) = &msg.usage_summary {
                        meta_parts.push(u.clone());
                    }
                    if !meta_parts.is_empty() {
                        footer = footer.child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_quaternary))
                                .child(meta_parts.join(" · ")),
                        );
                    }
                }
                footer = footer.child(render_message_actions(
                    msg,
                    p,
                    is_selecting,
                    copied_feedback,
                    view_entity,
                    false,
                ));
                body = body.child(footer);
            }

            outer.child(body)
        }
    };
    if is_fresh {
        row.with_animation(
            SharedString::from(format!("msg-enter-{}", msg.id)),
            Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()),
            |el, d| el.opacity(d).mt(px(8.0 * (1.0 - d))),
        )
        .into_any_element()
    } else {
        row.into_any_element()
    }
}

fn render_select_box(
    msg_id: String,
    select_input: gpui::Entity<crate::primitives::TextInput>,
    view_entity: gpui::Entity<HermesAppView>,
    p: &hermes_theme::PortalPalette,
    window: &mut Window,
    cx: &mut gpui::App,
) -> AnyElement {
    let focused = select_input.read(cx).focus_handle.is_focused(window);
    let fh = select_input.read(cx).focus_handle.clone();
    let si_down = select_input.clone();
    let si_move = select_input.clone();
    let si_key = select_input.clone();
    let ve_done = view_entity.clone();
    let ve_done_esc = view_entity.clone();
    let mid_done = msg_id.clone();
    let hover = to_hsla(p.surface_hover);
    let _ = (si_down, si_move);

    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .w_full()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.surface_machine))
        .border_1()
        .border_color(to_hsla(p.stroke_brand))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(10.0))
                        .text_color(to_hsla(p.text_brand))
                        .child("Drag to select text · Ctrl+C to copy · Esc to close"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("msg-select-done-{msg_id}")))
                        .cursor_pointer()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_primary))
                        .hover(move |s| s.bg(hover))
                        .on_click(move |_, win, cx| {
                            let mid = mid_done.clone();
                            ve_done.update(cx, |v, cx| {
                                v.toggle_select_message(mid, String::new(), win, cx);
                            });
                        })
                        .child("Done"),
                ),
        )
        .child(
            div()
                .id(SharedString::from(format!("msg-select-box-{msg_id}")))
                .cursor_text()
                .w_full()
                .track_focus(&fh)
                .on_key_down(move |ev: &gpui::KeyDownEvent, win, cx| {
                    if ev.keystroke.key == "escape" {
                        cx.stop_propagation();
                        ve_done_esc.update(cx, |v, cx| {
                            v.state.selecting_message_id = None;
                            let h = v.composer_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                            cx.notify();
                        });
                        return;
                    }
                    si_key.update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                })
                .child(crate::primitives::TextInput::interactive_box(
                    &select_input,
                    p,
                    focused,
                    cx,
                )),
        )
        .into_any_element()
}

fn render_message_actions(
    msg: &ChatMessage,
    p: &hermes_theme::PortalPalette,
    is_selecting: bool,
    copied_feedback: Option<&str>,
    view_entity: gpui::Entity<HermesAppView>,
    is_user: bool,
) -> gpui::Div {
    let hover = to_hsla(p.surface_hover);
    let mid = msg.id.clone();
    let copy_text = msg.text.clone();
    let copy_key = format!("msg-{mid}");
    let is_copied = copied_feedback == Some(copy_key.as_str());
    let select_text = msg.text.clone();
    let select_id = msg.id.clone();
    let quote_text = msg.text.clone();
    let quote_id = msg.id.clone();
    let row_id = msg.row_id;
    let html_artifact = (!is_user).then(|| extract_html_code_block(&msg.text)).flatten();

    let ve_select = view_entity.clone();
    let ve_copy = view_entity.clone();
    let ve_quote = view_entity.clone();
    let ve_branch = view_entity.clone();
    let ve_rewind = view_entity.clone();
    let ve_speak = view_entity.clone();
    let speak_text = msg.text.clone();
    let ve_html = view_entity.clone();

    let mut bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.0))
        .when(!is_user && !msg.text.trim().is_empty(), |d| {
            let primary = to_hsla(p.text_primary);
            d.child(
                div()
                    .id(SharedString::from(format!("msg-speak-{mid}")))
                    .cursor_pointer()
                    .px(px(7.0))
                    .py(px(3.0))
                    .rounded(px(7.0))
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(p.text_tertiary))
                    .hover(move |s| s.bg(hover).text_color(primary))
                    .on_click(move |_, _, cx| {
                        let txt = speak_text.clone();
                        ve_speak.update(cx, |v, cx| v.speak_message(txt, cx));
                    })
                    .child("Speak"),
            )
        })
        .child({
            let primary = to_hsla(p.text_primary);
            div()
                .id(SharedString::from(format!("msg-copy-{mid}")))
                .cursor_pointer()
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(7.0))
                .when(is_copied, |d| d.bg(to_hsla(p.badge_green_fill)))
                .text_size(hermes_theme::ui_px(11.0))
                .text_color(to_hsla(if is_copied {
                    p.badge_green_ink
                } else {
                    p.text_quaternary
                }))
                .hover(move |s| s.bg(hover).text_color(primary))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                    let key = copy_key.clone();
                    ve_copy.update(cx, |v, cx| v.mark_copied(key, cx));
                })
                .child(if is_copied { "Copied ✓" } else { "Copy" })
        })
        .when(!msg.text.is_empty(), |d| {
            let primary = to_hsla(p.text_primary);
            d.child(
                div()
                    .id(SharedString::from(format!("msg-select-{mid}")))
                    .cursor_pointer()
                    .px(px(7.0))
                    .py(px(3.0))
                    .rounded(px(7.0))
                    .when(is_selecting, |d| d.bg(to_hsla(p.surface_brand_selected)))
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(if is_selecting {
                        p.text_brand
                    } else {
                        p.text_quaternary
                    }))
                    .hover(move |s| s.bg(hover).text_color(primary))
                    .on_click(move |_, win, cx| {
                        let sid = select_id.clone();
                        let st = select_text.clone();
                        ve_select.update(cx, |v, cx| v.toggle_select_message(sid, st, win, cx));
                    })
                    .child(if is_selecting { "Done" } else { "Select" }),
            )
        })
        .child({
            let primary = to_hsla(p.text_primary);
            div()
                .id(SharedString::from(format!("msg-quote-{mid}")))
                .cursor_pointer()
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(7.0))
                .text_size(hermes_theme::ui_px(11.0))
                .text_color(to_hsla(p.text_quaternary))
                .hover(move |s| s.bg(hover).text_color(primary))
                .on_click(move |_, _, cx| {
                    let qid = quote_id.clone();
                    let qt = quote_text.clone();
                    ve_quote.update(cx, |v, cx| v.set_reply_quote(qid, &qt, cx));
                })
                .child("Quote")
        })
        .child({
            let primary = to_hsla(p.text_primary);
            div()
                .id(SharedString::from(format!("msg-branch-{mid}")))
                .cursor_pointer()
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(7.0))
                .text_size(hermes_theme::ui_px(11.0))
                .text_color(to_hsla(p.text_quaternary))
                .hover(move |s| s.bg(hover).text_color(primary))
                .on_click(move |_, _, cx| {
                    ve_branch.update(cx, |v, cx| v.branch_message(row_id, cx));
                })
                .child("Branch")
        });

    if is_user && let Some(rid) = row_id {
        let rewind_text = msg.text.clone();
        let primary = to_hsla(p.text_primary);
        bar = bar.child(
            div()
                .id(SharedString::from(format!("msg-rewind-{mid}")))
                .cursor_pointer()
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(7.0))
                .text_size(hermes_theme::ui_px(11.0))
                .text_color(to_hsla(p.text_quaternary))
                .hover(move |s| s.bg(hover).text_color(primary))
                .on_click(move |_, _, cx| {
                    let rt = rewind_text.clone();
                    ve_rewind.update(cx, |v, cx| v.rewind_message(rid, rt, cx));
                })
                .child("Edit/Rewind"),
        );
    }

    if let Some(html) = html_artifact {
        bar = bar.child(
            div()
                .id(SharedString::from(format!("msg-preview-html-{mid}")))
                .cursor_pointer()
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(7.0))
                .bg(to_hsla(p.surface_brand_selected))
                .text_size(hermes_theme::ui_px(11.0))
                .text_color(to_hsla(p.text_brand))
                .hover(move |s| s.bg(hover))
                .on_click(move |_, win, cx| {
                    let h = html.clone();
                    ve_html.update(cx, |v, cx| v.preview_html_artifact(h, win, cx));
                })
                .child("Preview HTML"),
        );
    }

    if !is_user && let Some(rid) = msg.row_id {
        for (ri, emoji) in ["👍", "👎"].into_iter().enumerate() {
            let active = msg.reactions.iter().any(|r| r == emoji);
            let ve_r = view_entity.clone();
            let emo = emoji.to_string();
            bar = bar.child(
                div()
                    .id(SharedString::from(format!("msg-react-{mid}-{ri}")))
                    .cursor_pointer()
                    .px(px(4.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(to_hsla(if active {
                        p.surface_brand_selected
                    } else {
                        p.stage
                    }))
                    .text_size(hermes_theme::ui_px(11.0))
                    .hover(move |s| s.bg(hover))
                    .on_click(move |_, _, cx| {
                        let e = emo.clone();
                        ve_r.update(cx, |v, _cx| {
                            if let Some(key) = v.state.active_key().cloned() {
                                let _ = v.cmd_tx.send(crate::bridge::AppCommand::ReactMessage {
                                    profile: key.profile,
                                    session_id: key.session_id,
                                    row_id: rid,
                                    emoji: e,
                                });
                            }
                        });
                    })
                    .child(emoji),
            );
        }
    }

    bar
}

pub fn render_server_requests(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> Option<gpui::Div> {
    let tr = view.state.active_transcript()?;
    let active_conn = tr.pending_connection.as_ref().filter(|c| !c.settled);
    if tr.pending_requests.is_empty() && active_conn.is_none() {
        return None;
    }
    let p = &view.state.palette;
    let mut inner = div()
        .id("server-requests-stack")
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .max_w(px(780.0))
        .min_w_0()
        .max_h(px(360.0))
        .overflow_y_scroll()
        .gap(px(8.0))
        .px(px(20.0))
        .pb(px(8.0));

    for (idx, req) in tr.pending_requests.iter().enumerate() {
        inner = inner.child(render_single_request(idx, req, view, p, window, cx));
    }
    if let Some(conn_op) = active_conn {
        inner = inner.child(render_connection_op_card(conn_op, view, p, window, cx));
    }
    Some(
        div()
            .flex()
            .flex_row()
            .justify_center()
            .flex_shrink_0()
            .w_full()
            .child(inner),
    )
}

fn connection_op_title(op: &crate::state::PendingConnectionOp) -> &'static str {
    let Some(first) = op.targets.first() else {
        return "Connect apps";
    };
    match first.kind.as_str() {
        "plugin" => "Install plugin",
        "skill" => "Install skill",
        "connector" => "Connect app",
        _ => match (first.action.as_str(), first.update) {
            ("install", true) => "Update MCP server",
            ("install", false) => "Install MCP server",
            ("authorize", _) => "Authorize MCP server",
            ("enable", _) => "Enable MCP server",
            ("disable", _) => "Disable MCP server",
            ("remove", _) => "Remove MCP server",
            _ => "Connect MCP server",
        },
    }
}

fn connection_action_label(target: &crate::state::PendingConnectionTarget) -> &'static str {
    if target.kind == "plugin" || target.kind == "skill" {
        return "Install";
    }
    match (target.action.as_str(), target.update) {
        ("install", true) => "Update",
        ("install", false) => "Install",
        ("authorize", _) => "Authorize",
        ("enable", _) => "Enable",
        ("disable", _) => "Disable",
        ("remove", _) => "Remove",
        _ => "Connect",
    }
}

fn render_connection_op_card(
    op: &crate::state::PendingConnectionOp,
    view: &HermesAppView,
    p: &hermes_theme::PortalPalette,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let hover = to_hsla(p.surface_hover);
    let any_resolved = op.targets.iter().any(|t| t.is_resolved());
    let any_unresolved = op.targets.iter().any(|t| !t.is_resolved());

    let mut card = div()
        .id("connection-op-card")
        .flex()
        .flex_col()
        .gap(px(10.0))
        .w_full()
        .min_w_0()
        .p(px(12.0))
        .rounded(px(12.0))
        .bg(to_hsla(p.elevated))
        .border_1()
        .border_color(to_hsla(p.stroke_brand))
        .shadow_sm()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_brand))
                        .child(connection_op_title(op)),
                ),
        );

    if op.targets.is_empty() && !op.display_suggested.is_empty() {
        card = card.child(
            div()
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_secondary))
                .child(format!("Suggested: {}", op.display_suggested.join(", "))),
        );
    }

    for (ti, target) in op.targets.iter().enumerate() {
        let state_label = match target.state.as_str() {
            "connected" => "Connected",
            "initiated" => "Waiting…",
            "skipped" => "Skipped",
            "failed" => "Failed",
            "expired" => "Expired",
            "not_connected" => "Not connected",
            _ => "Pending",
        };
        let state_color = match target.state.as_str() {
            "connected" => p.status_online,
            "failed" | "expired" => p.text_danger,
            "initiated" => p.status_attention,
            _ => p.text_tertiary,
        };
        let kind_label = match target.kind.as_str() {
            "mcp" => "MCP",
            "plugin" => "Plugin",
            "skill" => "Skill",
            _ => "Connector",
        };

        let mut row = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(8.0))
            .bg(to_hsla(p.surface_keycap))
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
                            .gap(px(6.0))
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.text_primary))
                                    .truncate()
                                    .child(target.display_name().to_string()),
                            )
                            .child(
                                div()
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_brand_selected))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_brand))
                                    .child(kind_label),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(state_color))
                            .child(if target.state == "connected" && target.tool_count > 0 {
                                format!("{state_label} ({} tools)", target.tool_count)
                            } else {
                                state_label.to_string()
                            }),
                    ),
            );

        if let Some(desc) = target
            .description
            .as_deref()
            .or(target.detail.as_deref())
            .filter(|s| !s.trim().is_empty())
        {
            row = row.child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_secondary))
                    .child(desc.to_string()),
            );
        }
        if let Some(instr) = target.instructions.as_deref().filter(|s| !s.trim().is_empty()) {
            row = row.child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .child(instr.to_string()),
            );
        }
        if let Some(err) = target
            .discovery_error
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            row = row.child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_danger))
                    .child(err.to_string()),
            );
        }

        if let Some(launch_target) = target.launch_target.as_deref().filter(|s| !s.is_empty())
            && !target.is_resolved()
        {
            let prefix = if target.launch_kind.as_deref() == Some("stdio") {
                "Command"
            } else {
                "URL"
            };
            let mut lines = format!("{prefix}: {launch_target}");
            if let Some(prev) = target.launch_previous_target.as_deref().filter(|s| !s.is_empty()) {
                lines.push_str(&format!("\nPrevious: {prev}"));
            }
            if let Some(cwd) = target.launch_cwd.as_deref().filter(|s| !s.is_empty()) {
                lines.push_str(&format!("\nCWD: {cwd}"));
            }
            if !target.launch_env.is_empty() {
                lines.push_str(&format!("\nEnv: {}", target.launch_env.join(", ")));
            }
            row = row.child(
                div()
                    .id(SharedString::from(format!("conn-launch-{ti}")))
                    .w_full()
                    .min_w_0()
                    .max_h(px(120.0))
                    .overflow_y_scroll()
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.code_bg))
                    .font_family(FONT_MONO)
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(p.text_primary))
                    .child(lines),
            );
        }

        let env_names: Vec<String> = target.required_env.iter().map(|f| f.name.clone()).collect();
        if target.state == "pending" && !target.required_env.is_empty() {
            for (fi, field) in target.required_env.iter().enumerate() {
                let inp_key = format!("{}:{}:{}", op.op_id, target.name, field.name);
                if let Some(ent) = view.connection_env_inputs.get(&inp_key) {
                    let fh = ent.read(cx).focus_handle.clone();
                    let focused = fh.is_focused(window);
                    let ent_key = ent.clone();
                    let ent_click = ent.clone();
                    let label = if field.required {
                        format!("{} *", field.name)
                    } else {
                        field.name.clone()
                    };
                    row = row.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .child(match field.prompt.as_deref().filter(|s| !s.is_empty()) {
                                        Some(pr) => format!("{label} — {pr}"),
                                        None => label,
                                    }),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("conn-env-{ti}-{fi}")))
                                    .w_full()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(to_hsla(p.canvas))
                                    .border_1()
                                    .border_color(to_hsla(p.stroke_field))
                                    .track_focus(&fh)
                                    .on_key_down(move |ev, win, cx| {
                                        ent_key.update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                                    })
                                    .on_click(move |_, win, cx| {
                                        let fh = ent_click.read(cx).focus_handle.clone();
                                        win.focus(&fh, cx);
                                    })
                                    .child(crate::primitives::TextInput::interactive_box(
                                        ent, p, focused, cx,
                                    )),
                            ),
                    );
                }
            }
        }

        let is_oauth_pending =
            target.action == "authorize" && target.required_env.is_empty() && target.state == "pending";
        let mut actions = div().flex().flex_row().flex_wrap().items_center().gap(px(6.0));
        match target.state.as_str() {
            "pending" if !is_oauth_pending => {
                let op_id_a = op.op_id.clone();
                let name_a = target.name.clone();
                let env_a = env_names.clone();
                let op_id_s = op.op_id.clone();
                let name_s = target.name.clone();
                actions = actions
                    .child(
                        div()
                            .id(SharedString::from(format!("conn-act-{ti}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.respond_connection_target(
                                    op_id_a.clone(),
                                    name_a.clone(),
                                    "approved",
                                    env_a.clone(),
                                    cx,
                                );
                            }))
                            .child(connection_action_label(target)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("conn-skip-{ti}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.canvas))
                            .border_1()
                            .border_color(to_hsla(p.stroke_hairline))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_secondary))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.respond_connection_target(
                                    op_id_s.clone(),
                                    name_s.clone(),
                                    "skipped",
                                    Vec::new(),
                                    cx,
                                );
                            }))
                            .child("Skip"),
                    );
            }
            "initiated" => {
                if let Some(url) = target.connect_url.clone() {
                    let op_id_s = op.op_id.clone();
                    let name_s = target.name.clone();
                    actions = actions
                        .child(
                            div()
                                .id(SharedString::from(format!("conn-open-{ti}")))
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(move |_, _win, _cx| {
                                    let _ = hermes_host::open_external_url(&url);
                                })
                                .child("Open in browser"),
                        )
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("Waiting for sign-in…"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("conn-skip-init-{ti}")))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    this.respond_connection_target(
                                        op_id_s.clone(),
                                        name_s.clone(),
                                        "skipped",
                                        Vec::new(),
                                        cx,
                                    );
                                }))
                                .child("Skip"),
                        );
                } else {
                    actions = actions.child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_tertiary))
                            .child("Working…"),
                    );
                }
            }
            "failed" | "expired" => {
                let name_r = target.name.clone();
                let op_id_s = op.op_id.clone();
                let name_s = target.name.clone();
                actions = actions
                    .child(
                        div()
                            .id(SharedString::from(format!("conn-retry-{ti}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.reissue_connection_target(name_r.clone(), cx);
                            }))
                            .child("Retry"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("conn-skip-fail-{ti}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.canvas))
                            .border_1()
                            .border_color(to_hsla(p.stroke_hairline))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_secondary))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.respond_connection_target(
                                    op_id_s.clone(),
                                    name_s.clone(),
                                    "skipped",
                                    Vec::new(),
                                    cx,
                                );
                            }))
                            .child("Skip"),
                    );
            }
            _ => {}
        }

        if is_oauth_pending {
            row = row.child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .child("Preparing sign-in link…"),
            );
        } else {
            row = row.child(actions);
        }
        card = card.child(row);
    }

    let mut footer = div().flex().flex_row().items_center().gap(px(8.0));
    if any_unresolved {
        let op_id_sk = op.op_id.clone();
        let payload_sk = op.skip_remaining_payload();
        footer = footer.child(
            div()
                .id("conn-skip-remaining")
                .cursor_pointer()
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.surface_keycap))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_secondary))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.skip_remaining_connection_targets(op_id_sk.clone(), payload_sk.clone(), cx);
                }))
                .child(if any_resolved { "Skip remaining" } else { "Skip" }),
        );
    }
    if any_resolved || op.targets.is_empty() {
        let op_id_c = op.op_id.clone();
        footer = footer.child(
            div()
                .id("conn-continue")
                .cursor_pointer()
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.surface_brand))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .font_weight(FontWeight::MEDIUM)
                .text_color(to_hsla(p.text_on_brand))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.continue_connection_op(op_id_c.clone(), cx);
                }))
                .child("Continue"),
        );
    }

    card.child(footer)
}

fn render_single_request(
    idx: usize,
    req: &PendingRequest,
    view: &HermesAppView,
    p: &hermes_theme::PortalPalette,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let card = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(12.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.elevated))
        .border_1()
        .border_color(to_hsla(p.stroke_floating));

    match &req.kind {
        ServerRequestKind::Approval(ap) => {
            let header_title = match ap.kind.as_deref() {
                Some("access") => "Folder access required",
                Some("network") => "Network access required",
                Some("schedule") => "Schedule approval required",
                Some("schedule_edit") => "Schedule edit approval",
                _ => "Approval required",
            };
            let cmd = ap
                .command
                .as_deref()
                .or(ap.path.as_deref())
                .or(ap.host.as_deref())
                .or(ap.label.as_deref())
                .or(ap.description.as_deref())
                .unwrap_or("Action requires approval")
                .to_string();
            let desc = ap
                .description
                .as_deref()
                .filter(|d| !d.trim().is_empty() && *d != cmd)
                .map(ToString::to_string);
            let why = req.why.clone();
            let meta_badges: Vec<String> = {
                let mut b = Vec::new();
                if let Some(acc) = ap.access.as_deref().filter(|s| !s.trim().is_empty()) {
                    b.push(format!("access: {acc}"));
                }
                if let Some(ro) = ap.runs_on.as_deref().filter(|s| !s.trim().is_empty()) {
                    b.push(format!("on: {ro}"));
                }
                if let Some(rk) = ap.risk.as_deref().filter(|s| !s.trim().is_empty()) {
                    b.push(rk.to_string());
                }
                if let Some(eff) = ap.effect.as_ref().and_then(|v| v.as_object()) {
                    let act = eff
                        .get("action")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("action");
                    let recips = eff
                        .get("recipients")
                        .and_then(serde_json::Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(serde_json::Value::as_str)
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    if recips.is_empty() {
                        b.push(format!("effect: {act}"));
                    } else {
                        b.push(format!("effect: {act} → {recips}"));
                    }
                    if let Some(acct) = eff.get("account").and_then(serde_json::Value::as_str)
                        && !acct.is_empty()
                    {
                        b.push(format!("as: {acct}"));
                    }
                    if eff.get("reversible").and_then(serde_json::Value::as_bool) == Some(false) {
                        b.push("irreversible".to_string());
                    }
                }
                b
            };
            let choices = if req.choices.is_empty() {
                vec!["once".to_string(), "session".to_string(), "deny".to_string()]
            } else {
                req.choices.clone()
            };

            let mut buttons = div().flex().flex_row().flex_wrap().gap(px(8.0));
            for (ci, choice) in choices.into_iter().enumerate() {
                let label = match choice.as_str() {
                    "once" => "Allow once",
                    "session" => "Allow session",
                    "always" => "Always allow",
                    "deny" => "Deny",
                    other => other,
                };
                let (btn_bg, btn_fg) = match choice.as_str() {
                    "once" => (p.surface_brand, p.text_on_brand),
                    "deny" => (p.danger_fill, p.badge_red_ink),
                    _ => (p.surface_selected, p.text_primary),
                };
                let req_id_click = req.id.clone();
                let choice_click = choice.clone();
                buttons = buttons.child(
                    div()
                        .id(SharedString::from(format!("ap-{idx}-{ci}")))
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(btn_bg))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(if choice == "once" {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(to_hsla(btn_fg))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.answer_approval(&req_id_click, &choice_click, cx);
                        }))
                        .child(label.to_string()),
                );
            }
            let save_req_id = req.id.clone();
            buttons = buttons.child(
                div()
                    .id(SharedString::from(format!("ap-save-rule-{idx}")))
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.surface_keycap))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_secondary))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        if let Some(key) = this.state.active_key().cloned() {
                            let _ = this.cmd_tx.send(crate::bridge::AppCommand::SaveApprovalRule {
                                profile: key.profile,
                                session_id: key.session_id,
                                request_id: save_req_id.clone(),
                            });
                            cx.notify();
                        }
                    }))
                    .child("Save rule"),
            );

            let hover = to_hsla(p.surface_hover);
            let copy_payload = match &desc {
                Some(d) => format!("{d}\n\n{cmd}"),
                None => cmd.clone(),
            };
            let mut body = div()
                .id(SharedString::from(format!("ap-body-{idx}")))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .w_full()
                .min_w_0()
                .max_h(px(210.0))
                .overflow_y_scroll();
            if let Some(d) = desc {
                body = body.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .text_color(to_hsla(p.text_primary))
                        .child(d),
                );
            }
            if !meta_badges.is_empty() {
                let mut badge_row = div().flex().flex_row().flex_wrap().gap(px(4.0));
                for mb in meta_badges {
                    badge_row = badge_row.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(to_hsla(p.stroke_hairline))
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(p.text_secondary))
                            .child(mb),
                    );
                }
                body = body.child(badge_row);
            }
            if let Some(w) = why {
                body = body.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .child(w),
                );
            }
            if let Some(jobs) = ap.jobs.as_ref().filter(|j| j.len() >= 2) {
                let mut job_list = div().flex().flex_col().gap(px(3.0));
                for (ji, job) in jobs.iter().enumerate() {
                    let jidx = job
                        .get("index")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or((ji + 1) as u64);
                    let included = !req.excluded_jobs.contains(&jidx);
                    let jname = job
                        .get("name")
                        .or_else(|| job.get("summary"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("Scheduled job")
                        .to_string();
                    let rid_j = req.id.clone();
                    job_list = job_list.child(
                        div()
                            .id(SharedString::from(format!("ap-job-{idx}-{ji}")))
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(6.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(if included {
                                p.text_primary
                            } else {
                                p.text_tertiary
                            }))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.toggle_approval_job(&rid_j, jidx, cx);
                            }))
                            .child(if included { "☑" } else { "☐" })
                            .child(jname),
                    );
                }
                body = body.child(job_list);
            }
            body = body.child(
                div()
                    .w_full()
                    .min_w_0()
                    .p(px(8.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.code_bg))
                    .font_family(FONT_MONO)
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_primary))
                    .child(cmd),
            );

            card.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.status_attention))
                            .child(header_title),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("ap-copy-{idx}")))
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(p.text_tertiary))
                            .hover(move |s| s.bg(hover))
                            .on_click(move |_, _win, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copy_payload.clone(),
                                ));
                            })
                            .child("Copy"),
                    ),
            )
            .child(body)
            .child(div().flex_shrink_0().child(buttons))
        }
        ServerRequestKind::Clarify(cl) => {
            let prompt = cl
                .questions
                .first()
                .map(|q| q.question.clone())
                .unwrap_or_else(|| "Clarification needed".to_string());
            let qid = cl
                .questions
                .first()
                .map(|q| q.qid.clone())
                .unwrap_or_else(|| "q1".to_string());
            let choices = cl
                .questions
                .first()
                .and_then(|q| q.choices.clone())
                .unwrap_or_default();
            let req_id_cancel = req.id.clone();
            let qid_cancel = qid.clone();

            let mut el = card
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.status_pending))
                        .child("Clarification"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("cl-body-{idx}")))
                        .w_full()
                        .min_w_0()
                        .max_h(px(160.0))
                        .overflow_y_scroll()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .text_color(to_hsla(p.text_primary))
                        .child(prompt),
                );
            if !choices.is_empty() {
                let mut row = div().flex().flex_row().flex_wrap().gap(px(6.0));
                for (ci, ch) in choices.into_iter().enumerate() {
                    let rid = req.id.clone();
                    let qk = qid.clone();
                    let val = ch.clone();
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("cl-{idx}-{ci}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_selected))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_primary))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.answer_clarify(&rid, &qk, val.clone(), cx);
                            }))
                            .child(ch),
                    );
                }
                el = el.child(row);
            }
            let rid_sub = req.id.clone();
            let qid_sub = qid.clone();
            let focused = view.clarify_input.read(cx).focus_handle.is_focused(window);
            let fh = view.clarify_input.read(cx).focus_handle.clone();
            el.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("cl-input-{idx}")))
                            .flex_1()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(to_hsla(p.stroke_field))
                            .track_focus(&fh)
                            .on_key_down(cx.listener(|this, ev, win, cx| {
                                this.clarify_input
                                    .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                            }))
                            .on_click(cx.listener(|this, _, win, cx| {
                                let fh = this.clarify_input.read(cx).focus_handle.clone();
                                win.focus(&fh, cx);
                            }))
                            .child(crate::primitives::TextInput::interactive_box(&view.clarify_input, p, focused, cx)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("cl-send-{idx}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                let ans = this.clarify_input.read(cx).text.clone();
                                this.clarify_input.update(cx, |inp, cx| inp.clear(cx));
                                this.answer_clarify(&rid_sub, &qid_sub, ans, cx);
                            }))
                            .child("Submit"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("cl-cancel-{idx}")))
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_secondary))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.answer_clarify(&req_id_cancel, &qid_cancel, String::new(), cx);
                            }))
                            .child("Skip"),
                    ),
            )
        }
        ServerRequestKind::Sudo(s) => {
            let label = format!("Sudo password required: {}", s.command);
            render_secret_prompt_card(idx, req, view, p, window, cx, label, "value")
        }
        ServerRequestKind::DisplayInstallSudo(d) => {
            let label = d
                .description
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Bot Screen package install requires sudo password".to_string());
            render_secret_prompt_card(idx, req, view, p, window, cx, label, "value")
        }
        ServerRequestKind::Secret(s) => {
            let label = if s.prompt.is_empty() {
                format!("Secret required: {}", s.env_var)
            } else {
                s.prompt.clone()
            };
            render_secret_prompt_card(idx, req, view, p, window, cx, label, "value")
        }
        ServerRequestKind::VaultUnlock(v) => {
            let name = if v.display_name.trim().is_empty() {
                v.backend.as_str()
            } else {
                v.display_name.as_str()
            };
            let label = format!("Unlock {name} ({}) master password", v.backend);
            render_secret_prompt_card(idx, req, view, p, window, cx, label, "value")
        }
        ServerRequestKind::VaultCode(v) => {
            let site = v
                .site
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("account");
            let hint = v
                .hint
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|h| format!(" ({h})"))
                .unwrap_or_default();
            let label = format!("Enter verification code for {site}{hint}");
            render_secret_prompt_card(idx, req, view, p, window, cx, label, "value")
        }
        ServerRequestKind::VaultSaveLogin(v) => {
            let site = if v.site.trim().is_empty() {
                v.origin.as_str()
            } else {
                v.site.as_str()
            };
            let h_ok = req.handle.clone();
            let h_cancel = req.handle.clone();
            let rid_ok = req.id.clone();
            let rid_cancel = req.id.clone();
            let id_focused = view
                .vault_identifier_input
                .read(cx)
                .focus_handle
                .is_focused(window);
            let pw_focused = view.secret_input.read(cx).focus_handle.is_focused(window);
            let id_fh = view.vault_identifier_input.read(cx).focus_handle.clone();
            let pw_fh = view.secret_input.read(cx).focus_handle.clone();
            card.child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(to_hsla(p.text_primary))
                    .child(format!("Save login for {site}")),
            )
            .child(
                div()
                    .id(SharedString::from(format!("vault-id-{idx}")))
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.surface_keycap))
                    .border_1()
                    .border_color(to_hsla(p.stroke_field))
                    .track_focus(&id_fh)
                    .on_key_down(cx.listener(|this, ev, win, cx| {
                        this.vault_identifier_input
                            .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                    }))
                    .on_click(cx.listener(|this, _, win, cx| {
                        let fh = this.vault_identifier_input.read(cx).focus_handle.clone();
                        win.focus(&fh, cx);
                    }))
                    .child(crate::primitives::TextInput::interactive_box(
                        &view.vault_identifier_input,
                        p,
                        id_focused,
                        cx,
                    )),
            )
            .child(
                div()
                    .id(SharedString::from(format!("vault-pw-{idx}")))
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.surface_keycap))
                    .border_1()
                    .border_color(to_hsla(p.stroke_field))
                    .track_focus(&pw_fh)
                    .on_key_down(cx.listener(|this, ev, win, cx| {
                        this.secret_input
                            .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                    }))
                    .on_click(cx.listener(|this, _, win, cx| {
                        let fh = this.secret_input.read(cx).focus_handle.clone();
                        win.focus(&fh, cx);
                    }))
                    .child(crate::primitives::TextInput::interactive_box(
                        &view.secret_input,
                        p,
                        pw_focused,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("vault-save-{idx}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                let identifier =
                                    this.vault_identifier_input.read(cx).text.clone();
                                let password = this.secret_input.read(cx).text.clone();
                                this.vault_identifier_input
                                    .update(cx, |inp, cx| inp.clear(cx));
                                this.secret_input.update(cx, |inp, cx| inp.clear(cx));
                                if let Some(h) = &h_ok {
                                    let val = serde_json::to_string(&json!({
                                        "identifier": identifier,
                                        "password": password,
                                    }))
                                    .unwrap_or_default();
                                    let _ = h.respond(json!({ "value": val }));
                                }
                                this.remove_pending_request(&rid_ok);
                                cx.notify();
                            }))
                            .child("Save"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("vault-skip-{idx}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_secondary))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.vault_identifier_input
                                    .update(cx, |inp, cx| inp.clear(cx));
                                this.secret_input.update(cx, |inp, cx| inp.clear(cx));
                                if let Some(h) = &h_cancel {
                                    let _ = h.respond(json!({ "value": "" }));
                                }
                                this.remove_pending_request(&rid_cancel);
                                cx.notify();
                            }))
                            .child("Skip"),
                    ),
            )
        }
        ServerRequestKind::DeviceAuthorize(da) => {
            let rid_allow_agent = req.id.clone();
            let rid_allow_once = req.id.clone();
            let rid_deny = req.id.clone();
            let prof_label = da
                .profile
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("agent")
                .to_string();
            let tool_label = da.tool.clone();
            let summary = da.summary.clone();
            let detail = da
                .detail
                .clone()
                .filter(|s| !s.trim().is_empty());
            card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.status_attention))
                            .child("Remote agent wants to use this computer"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .child(prof_label),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_brand))
                                    .child(tool_label),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_BODY))
                    .text_color(to_hsla(p.text_primary))
                    .child(summary),
            )
            .when_some(detail, |d, det| {
                d.child(
                    div()
                        .id(SharedString::from(format!("dev-det-{idx}")))
                        .w_full()
                        .max_h(px(140.0))
                        .overflow_y_scroll()
                        .p(px(8.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.code_bg))
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_primary))
                        .child(det),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("dev-allow-agent-{idx}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.answer_device_authorize(
                                    &rid_allow_agent,
                                    "session",
                                    Some("on"),
                                    cx,
                                );
                            }))
                            .child("Allow for this agent"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("dev-allow-once-{idx}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_selected))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_primary))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.answer_device_authorize(
                                    &rid_allow_once,
                                    "once",
                                    None,
                                    cx,
                                );
                            }))
                            .child("Allow once"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("dev-deny-{idx}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.danger_fill))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.badge_red_ink))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.answer_device_authorize(
                                    &rid_deny,
                                    "deny",
                                    Some("off"),
                                    cx,
                                );
                            }))
                            .child("Don't allow"),
                    ),
            )
        }
        ServerRequestKind::ThemePick(tp) => {
            let h_cancel = req.handle.clone();
            let rid_cancel = req.id.clone();
            let is_layout = tp.picker.eq_ignore_ascii_case("layout");
            let mut row = div().flex().flex_row().flex_wrap().gap(px(6.0));
            if is_layout {
                for (li, (id_str, label, style)) in [
                    ("cards", "Cards", hermes_theme::SidebarStyle::Cards),
                    ("slim", "Slim", hermes_theme::SidebarStyle::Slim),
                    ("rows", "Rows", hermes_theme::SidebarStyle::Rows),
                ]
                .into_iter()
                .enumerate()
                {
                    let h = req.handle.clone();
                    let rid = req.id.clone();
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("tp-lay-{idx}-{li}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_primary))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state.prefs.sidebar_style = style;
                                this.state.prefs.save();
                                if let Some(h) = &h {
                                    let _ = h.respond(json!({ "picked": { "layout": id_str } }));
                                }
                                this.remove_pending_request(&rid);
                                cx.notify();
                            }))
                            .child(label),
                    );
                }
            } else {
                for (mi, (m_id, m_label, mode)) in [
                    ("dark", "Dark", hermes_theme::ThemeMode::Dark),
                    ("light", "Light", hermes_theme::ThemeMode::Light),
                ]
                .into_iter()
                .enumerate()
                {
                    let h = req.handle.clone();
                    let rid = req.id.clone();
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("tp-mode-{idx}-{mi}")))
                            .cursor_pointer()
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_primary))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state.set_theme_mode(mode);
                                let accent = format!("{:?}", this.state.prefs.accent).to_ascii_lowercase();
                                if let Some(h) = &h {
                                    let _ = h.respond(json!({ "picked": { "mode": m_id, "accent": accent } }));
                                }
                                this.remove_pending_request(&rid);
                                cx.notify();
                            }))
                            .child(m_label),
                    );
                }
                for (ai, (a_id, a_label, acc)) in [
                    ("blue", "Blue", hermes_theme::PortalAccent::Blue),
                    ("violet", "Violet", hermes_theme::PortalAccent::Violet),
                    ("pink", "Pink", hermes_theme::PortalAccent::Pink),
                    ("red", "Red", hermes_theme::PortalAccent::Red),
                    ("orange", "Orange", hermes_theme::PortalAccent::Orange),
                    ("yellow", "Yellow", hermes_theme::PortalAccent::Yellow),
                    ("green", "Green", hermes_theme::PortalAccent::Green),
                    ("cyan", "Cyan", hermes_theme::PortalAccent::Cyan),
                ]
                .into_iter()
                .enumerate()
                {
                    let h = req.handle.clone();
                    let rid = req.id.clone();
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("tp-acc-{idx}-{ai}")))
                            .cursor_pointer()
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_selected))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_primary))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state.set_accent(acc);
                                let mode = format!("{:?}", this.state.prefs.mode).to_ascii_lowercase();
                                if let Some(h) = &h {
                                    let _ = h.respond(json!({ "picked": { "accent": a_id, "mode": mode } }));
                                }
                                this.remove_pending_request(&rid);
                                cx.notify();
                            }))
                            .child(a_label),
                    );
                }
            }
            card.child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(to_hsla(p.text_primary))
                    .child(if is_layout {
                        "Choose a chat layout"
                    } else {
                        "Choose a theme accent or mode"
                    }),
            )
            .child(row)
            .child(
                div()
                    .id(SharedString::from(format!("tp-cancel-{idx}")))
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        if let Some(h) = &h_cancel {
                            let _ = h.respond(json!({ "cancelled": true }));
                        }
                        this.remove_pending_request(&rid_cancel);
                        cx.notify();
                    }))
                    .child("Cancel"),
            )
        }
        ServerRequestKind::SetupBeat(sb) => {
            let h_skip = req.handle.clone();
            let rid_skip = req.id.clone();
            let title = sb
                .question
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("Setup: {}", sb.beat));
            let mut opts_row = div().flex().flex_row().flex_wrap().gap(px(6.0));
            if let Some(opts) = sb.card.get("options").and_then(serde_json::Value::as_array) {
                for (oi, opt) in opts.iter().enumerate() {
                    let oid = opt
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let olabel = opt
                        .get("label")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(&oid)
                        .to_string();
                    let beat_key = sb.beat.clone();
                    let h = req.handle.clone();
                    let rid = req.id.clone();
                    let olabel_resp = olabel.clone();
                    opts_row = opts_row.child(
                        div()
                            .id(SharedString::from(format!("sb-opt-{idx}-{oi}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                if let Some(h) = &h {
                                    let _ = h.respond(json!({
                                        "answer": {
                                            beat_key.clone(): oid,
                                            "label": olabel_resp,
                                        }
                                    }));
                                }
                                this.remove_pending_request(&rid);
                                cx.notify();
                            }))
                            .child(olabel),
                    );
                }
            } else if sb.beat == "name" {
                let h_ok = req.handle.clone();
                let rid_ok = req.id.clone();
                let fh = view.vault_identifier_input.read(cx).focus_handle.clone();
                let focused = fh.is_focused(window);
                opts_row = opts_row
                    .w_full()
                    .child(
                        div()
                            .id(SharedString::from(format!("sb-name-{idx}")))
                            .flex_1()
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(to_hsla(p.stroke_field))
                            .track_focus(&fh)
                            .on_key_down(cx.listener(|this, ev, win, cx| {
                                this.vault_identifier_input
                                    .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                            }))
                            .on_click(cx.listener(|this, _, win, cx| {
                                let fh = this.vault_identifier_input.read(cx).focus_handle.clone();
                                win.focus(&fh, cx);
                            }))
                            .child(crate::primitives::TextInput::interactive_box(
                                &view.vault_identifier_input,
                                p,
                                focused,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("sb-name-ok-{idx}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                let name = this.vault_identifier_input.read(cx).text.trim().to_string();
                                this.vault_identifier_input
                                    .update(cx, |inp, cx| inp.clear(cx));
                                if let Some(h) = &h_ok {
                                    let _ = h.respond(json!({ "answer": { "name": name } }));
                                }
                                this.remove_pending_request(&rid_ok);
                                cx.notify();
                            }))
                            .child("Continue"),
                    );
            }
            card.child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(to_hsla(p.text_primary))
                    .child(title),
            )
            .child(opts_row)
            .child(
                div()
                    .id(SharedString::from(format!("sb-skip-{idx}")))
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        if let Some(h) = &h_skip {
                            let _ = h.respond(json!({}));
                        }
                        this.remove_pending_request(&rid_skip);
                        cx.notify();
                    }))
                    .child("Skip"),
            )
        }
        ServerRequestKind::Connection(val) => {
            let service = val
                .get("provider")
                .or_else(|| val.get("service"))
                .or_else(|| val.get("name"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("External service")
                .to_string();
            let message = val
                .get("message")
                .or_else(|| val.get("description"))
                .or_else(|| val.get("prompt"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Approve this connection request to continue.")
                .to_string();
            let auth_url = val
                .get("auth_url")
                .or_else(|| val.get("url"))
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let h_ok = req.handle.clone();
            let h_deny = req.handle.clone();
            let rid_ok = req.id.clone();
            let rid_deny = req.id.clone();
            card.child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(to_hsla(p.text_primary))
                    .child(format!("Connection request: {service}")),
            )
            .child(
                div()
                    .id(SharedString::from(format!("conn-body-{idx}")))
                    .w_full()
                    .min_w_0()
                    .max_h(px(140.0))
                    .overflow_y_scroll()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_secondary))
                    .child(message),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.0))
                    .when_some(auth_url, |d, u| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("conn-open-{idx}")))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_brand))
                                .on_click(move |_, _, _| {
                                    let _ = hermes_host::open_external_url(&u);
                                })
                                .child("Open link"),
                        )
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("conn-ok-{idx}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                if let Some(h) = &h_ok {
                                    let _ = h.respond(serde_json::json!({
                                        "approved": true,
                                        "ok": true
                                    }));
                                }
                                this.remove_pending_request(&rid_ok);
                                cx.notify();
                            }))
                            .child("Approve"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("conn-deny-{idx}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.danger_tint))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_danger))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                if let Some(h) = &h_deny {
                                    let _ = h.respond(serde_json::json!({
                                        "approved": false,
                                        "ok": false
                                    }));
                                }
                                this.remove_pending_request(&rid_deny);
                                cx.notify();
                            }))
                            .child("Deny"),
                    ),
            )
        }
        _ => {
            let h = req.handle.clone();
            let rid = req.id.clone();
            card.child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_secondary))
                    .child(format!("Request: {}", req.method)),
            )
            .child(
                div()
                    .id(SharedString::from(format!("req-dismiss-{idx}")))
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .bg(to_hsla(p.surface_keycap))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_primary))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        if let Some(h) = &h {
                            h.fail(-32601, "unsupported in desktop-rs preview");
                        }
                        this.remove_pending_request(&rid);
                        cx.notify();
                    }))
                    .child("Dismiss"),
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_secret_prompt_card(
    idx: usize,
    req: &PendingRequest,
    view: &HermesAppView,
    p: &hermes_theme::PortalPalette,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
    label: String,
    result_key: &'static str,
) -> gpui::Div {
    let h_ok = req.handle.clone();
    let h_cancel = req.handle.clone();
    let rid_ok = req.id.clone();
    let rid_cancel = req.id.clone();
    let focused = view.secret_input.read(cx).focus_handle.is_focused(window);
    let fh = view.secret_input.read(cx).focus_handle.clone();
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(12.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.elevated))
        .border_1()
        .border_color(to_hsla(p.status_pending))
        .child(
            div()
                .id(SharedString::from(format!("sec-body-{idx}")))
                .w_full()
                .min_w_0()
                .max_h(px(120.0))
                .overflow_y_scroll()
                .text_size(hermes_theme::ui_px(TYPE_META))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.text_primary))
                .child(label),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(
                    div()
                        .id(SharedString::from(format!("sec-in-{idx}")))
                        .flex_1()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_field))
                        .track_focus(&fh)
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.secret_input
                                .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                        }))
                        .on_click(cx.listener(|this, _, win, cx| {
                            let fh = this.secret_input.read(cx).focus_handle.clone();
                            win.focus(&fh, cx);
                        }))
                        .child(crate::primitives::TextInput::interactive_box(&view.secret_input, p, focused, cx)),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("sec-ok-{idx}")))
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_brand))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_on_brand))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            let val = this.secret_input.read(cx).text.clone();
                            this.secret_input.update(cx, |inp, cx| inp.clear(cx));
                            if let Some(h) = &h_ok {
                                h.respond(json!({ result_key: val }));
                            }
                            this.remove_pending_request(&rid_ok);
                            cx.notify();
                        }))
                        .child("Submit"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("sec-cancel-{idx}")))
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            if let Some(h) = &h_cancel {
                                h.respond(json!({ "cancelled": true }));
                            }
                            this.remove_pending_request(&rid_cancel);
                            cx.notify();
                        }))
                        .child("Cancel"),
                ),
        )
}

pub fn render_composer(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let is_streaming = view.state.active_transcript().is_some_and(|t| t.running);
    let comp_text = view.composer_input.read(cx).text.clone();
    let comp_cursor = view.composer_input.read(cx).cursor;
    let comp_focused = view.composer_input.read(cx).focus_handle.is_focused(window);
    let comp_fh = view.composer_input.read(cx).focus_handle.clone();
    let hover = to_hsla(p.surface_hover);

    let active_slash = active_slash_token(&comp_text, comp_cursor).map(|(s, e, q)| (s, e, q.to_string()));
    let slash_matches = if let Some((_, _, ref q)) = active_slash {
        fuzzy_rank(q, &view.state.slash_suggestions, |s| &s.name)
            .into_iter()
            .map(|(i, _)| view.state.slash_suggestions[i].clone())
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };

    let at_matches: Vec<(String, crate::bot_mentions::AtCompletionItem)> = if slash_matches.is_empty()
        && let Some((at_pos, q)) = active_at_token(&comp_text)
    {
        crate::bot_mentions::build_at_completion_candidates(
            q,
            &view.state.profiles,
            &view.state.active_profile,
            &view.state.fs_entries,
            &view.state.workspace_root,
        )
        .into_iter()
        .map(|item| {
            let replaced = format!("{}{} ", &comp_text[..at_pos], item.insert_token);
            (replaced, item)
        })
        .collect()
    } else {
        Vec::new()
    };

    let model_pill = if view.state.active_model.is_empty() {
        "Model".to_string()
    } else {
        view.state
            .active_model
            .rsplit('/')
            .next()
            .unwrap_or(&view.state.active_model)
            .to_string()
    };

    let mut wrapper = div()
        .relative()
        .flex()
        .flex_col()
        .items_center()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .px(px(24.0))
        .pb(px(18.0))
        .pt(px(6.0))
        .when(view.state.active_wallpaper_image.is_none(), |d| {
            d.bg(to_hsla(p.stage))
        });

    // Inline slash autocomplete popover above composer.
    if !slash_matches.is_empty() {
        let sel = view.state.slash_selected.min(slash_matches.len() - 1);
        let pop = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(520.0))
            .mb(px(8.0))
            .p(px(6.0))
            .rounded(px(8.0))
            .bg(to_hsla(p.floating))
            .border_1()
            .border_color(to_hsla(p.stroke_floating));
        let mut list = div()
            .id("slash-popover-scroll")
            .flex()
            .flex_col()
            .gap(px(2.0))
            .max_h(px(260.0))
            .overflow_y_scroll()
            .track_scroll(&view.slash_scroll);
        for (i, item) in slash_matches.iter().enumerate() {
            let (tok_start, tok_end) = active_slash
                .as_ref()
                .map(|(s, e, _)| (*s, *e))
                .unwrap_or((0, comp_text.len()));
            let insert_text = format!("{} ", item.name);
            let chosen = format!(
                "{}{}{}",
                &comp_text[..tok_start],
                insert_text,
                &comp_text[tok_end..]
            );
            let new_cursor = tok_start + insert_text.len();
            let is_sel = i == sel;
            list = list.child(
                div()
                    .id(SharedString::from(format!("slash-item-{i}")))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(if is_sel {
                        p.surface_brand_selected
                    } else {
                        p.floating
                    }))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, win, cx| {
                        this.composer_input.update(cx, |inp, cx| {
                            inp.set_text(chosen.clone(), cx);
                            inp.cursor = new_cursor.min(inp.text.len());
                            inp.selection_anchor = None;
                            cx.notify();
                        });
                        let fh = this.composer_input.read(cx).focus_handle.clone();
                        win.focus(&fh, cx);
                    }))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_hsla(if item.is_extension {
                                p.text_brand
                            } else {
                                p.text_primary
                            }))
                            .child(item.name.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_tertiary))
                            .child(if item.description.is_empty() && item.is_extension {
                                "skill / custom".to_string()
                            } else {
                                item.description.clone()
                            }),
                    ),
            );
        }
        wrapper = wrapper.child(pop.child(list));
    } else if !at_matches.is_empty() {
        let sel = view.state.at_ref_selected.min(at_matches.len() - 1);
        let pop = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(520.0))
            .mb(px(8.0))
            .p(px(6.0))
            .rounded(px(8.0))
            .bg(to_hsla(p.floating))
            .border_1()
            .border_color(to_hsla(p.stroke_floating));
        let mut list = div()
            .id("at-popover-scroll")
            .flex()
            .flex_col()
            .gap(px(2.0))
            .max_h(px(240.0))
            .overflow_y_scroll()
            .track_scroll(&view.at_ref_scroll);
        for (i, (replacement, item)) in at_matches.iter().enumerate() {
            let chosen = replacement.clone();
            let is_sel = i == sel;
            let bot_info = match &item.kind {
                crate::bot_mentions::AtCompletionKind::Bot {
                    profile_name,
                    display_name,
                } => Some((profile_name.clone(), display_name.clone())),
                _ => None,
            };
            let is_bot = bot_info.is_some();
            let bot_avatar_el = bot_info.map(|(pname, dname)| {
                let avatar = view.state.profile_avatars.get(&pname);
                let color = view
                    .state
                    .profiles
                    .iter()
                    .find(|pr| pr.name == pname)
                    .and_then(|pr| pr.bot_meta_color())
                    .and_then(|hex| {
                        u32::from_str_radix(hex.trim().trim_start_matches('#'), 16)
                            .ok()
                            .map(gpui::rgb)
                    })
                    .unwrap_or(p.surface_brand);
                crate::shell_sidebar::render_bot_avatar(avatar, &dname, color, 16.0, 4.0)
            });
            list = list.child(
                div()
                    .id(SharedString::from(format!("at-item-{i}")))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(if is_sel {
                        p.surface_brand_selected
                    } else {
                        p.floating
                    }))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, win, cx| {
                        this.composer_input
                            .update(cx, |inp, cx| inp.set_text(chosen.clone(), cx));
                        let fh = this.composer_input.read(cx).focus_handle.clone();
                        win.focus(&fh, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .min_w_0()
                            .when_some(bot_avatar_el, |d, av| d.child(av))
                            .child(
                                div()
                                    .truncate()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .font_weight(if is_bot {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(to_hsla(if is_bot {
                                        p.text_brand
                                    } else {
                                        p.text_primary
                                    }))
                                    .child(item.display.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .truncate()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_tertiary))
                            .child(item.meta.clone()),
                    ),
            );
        }
        wrapper = wrapper.child(pop.child(list));
    }

    // Restored draft notice (goneSessionVerdict -> draft, dismissible, non-hijacking).
    if let Some(notice) = &view.state.gone_draft_notice {
        wrapper = wrapper.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .max_w(px(780.0))
                .min_w_0()
                .overflow_hidden()
                .mb(px(6.0))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.surface_brand_selected))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_primary))
                .child(div().flex_1().min_w_0().child(notice.clone()))
                .child(
                    div()
                        .id("dismiss-gone-notice")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .text_color(to_hsla(p.text_tertiary))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.gone_draft_notice = None;
                            cx.notify();
                        }))
                        .child("×"),
                ),
        );
    }

    // Quote-reply banner.
    if let Some((_, snippet)) = &view.state.reply_to {
        wrapper = wrapper.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .max_w(px(780.0))
                .min_w_0()
                .overflow_hidden()
                .mb(px(6.0))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.surface_machine))
                .border_l_2()
                .border_color(to_hsla(p.stroke_brand))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_secondary))
                .child(div().flex_1().min_w_0().truncate().child(format!("Quoting: {snippet}")))
                .child(
                    div()
                        .id("dismiss-reply-quote")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .pl(px(8.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.reply_to = None;
                            cx.notify();
                        }))
                        .child("×"),
                ),
        );
    }

    // Sub-agents status stack (live + recent finished children).
    if let Some(tr) = view.state.active_transcript()
        && !tr.subagents.is_empty()
    {
        let live_count = tr.subagents.iter().filter(|s| s.is_live()).count();
        let done_count = tr.subagents.len().saturating_sub(live_count);
        let badge = if live_count > 0 {
            format!("{live_count} running")
        } else {
            format!("{done_count} done")
        };
        let collapsed = tr.subagents_collapsed;
        let steer_focused = view
            .subagent_steer_input
            .read(cx)
            .focus_handle
            .is_focused(window);
        let steer_fh = view.subagent_steer_input.read(cx).focus_handle.clone();

        let mut card = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(780.0))
            .min_w_0()
            .overflow_hidden()
            .gap(px(4.0))
            .mb(px(6.0))
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(8.0))
            .bg(to_hsla(p.surface_machine))
            .border_1()
            .border_color(to_hsla(p.stroke_hairline))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("subagents-header-toggle")
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                if let Some(tr) = this.state.active_transcript_mut() {
                                    tr.subagents_collapsed = !tr.subagents_collapsed;
                                }
                                cx.notify();
                            }))
                            .child(render_animated_chevron(
                                "subagents-header-chev",
                                !collapsed,
                                10.0,
                                p.text_quaternary,
                            ))
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.text_primary))
                                    .child("Sub-agents"),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(99.0))
                                    .bg(to_hsla(if live_count > 0 {
                                        p.surface_brand_selected
                                    } else {
                                        p.badge_neutral_fill
                                    }))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(if live_count > 0 {
                                        p.text_brand
                                    } else {
                                        p.badge_neutral_ink
                                    }))
                                    .child(badge),
                            ),
                    )
                    .when(done_count > 0, |d| {
                        d.child(
                            div()
                                .id("subagents-clear-done")
                                .cursor_pointer()
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.state.clear_finished_subagents();
                                    cx.notify();
                                }))
                                .child("Clear done"),
                        )
                    }),
            );

        if !collapsed {
            for (i, sub) in tr.subagents.iter().enumerate() {
                let is_live = sub.is_live();
                let dot_color = match sub.status.as_str() {
                    "running" => p.text_brand,
                    "queued" => p.text_tertiary,
                    "completed" => p.status_online,
                    _ => p.status_error,
                };
                let goal_label = if sub.goal.trim().is_empty() {
                    sub.id.clone()
                } else {
                    sub.goal.clone()
                };
                let goal_summary = goal_label.split_whitespace().collect::<Vec<_>>().join(" ");
                let meta_text = if let Some(dur) = sub.duration_s {
                    format!("{dur:.1}s")
                } else if sub.tool_count > 0 {
                    format!("{} tools", sub.tool_count)
                } else {
                    sub.status.clone()
                };
                let sub_id_toggle = sub.id.clone();
                let sub_id_stop = sub.id.clone();
                let sub_id_steer = sub.id.clone();
                let sub_id_steer_btn = sub.id.clone();
                let child_open = sub.child_session_id.clone();
                let is_steering_this =
                    view.steering_subagent_id.as_deref() == Some(sub.id.as_str());

                let mut row = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(px(4.0))
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.canvas))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id(SharedString::from(format!("sub-row-{i}")))
                                    .cursor_pointer()
                                    .flex()
                                    .flex_row()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .items_center()
                                    .gap(px(6.0))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        this.state.toggle_subagent_expanded(&sub_id_toggle);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .w(px(6.0))
                                            .h(px(6.0))
                                            .rounded_full()
                                            .bg(to_hsla(dot_color)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .truncate()
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .text_color(to_hsla(p.text_primary))
                                            .child(goal_summary),
                                    )
                                    .when_some(
                                        is_live.then(|| sub.current_tool.clone()).flatten(),
                                        |d, tool| {
                                            d.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(5.0))
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(to_hsla(p.surface_keycap))
                                                    .font_family(FONT_MONO)
                                                    .text_size(hermes_theme::ui_px(10.0))
                                                    .text_color(to_hsla(p.text_secondary))
                                                    .child(format!("⚙ {tool}")),
                                            )
                                        },
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(FONT_MONO)
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(p.text_tertiary))
                                            .child(meta_text),
                                    ),
                            )
                            .when_some(child_open, |d, csid| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("sub-open-{i}")))
                                        .cursor_pointer()
                                        .flex_shrink_0()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(to_hsla(p.surface_keycap))
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.text_secondary))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.open_subagent_session(csid.clone(), cx);
                                        }))
                                        .child("Open"),
                                )
                            })
                            .when(is_live, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("sub-stop-{i}")))
                                        .cursor_pointer()
                                        .flex_shrink_0()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(to_hsla(p.danger_tint))
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.text_danger))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.interrupt_subagent(sub_id_stop.clone(), cx);
                                        }))
                                        .child("Stop"),
                                )
                            }),
                    );

                if sub.expanded {
                    let tail: Vec<String> = sub
                        .recent_activity
                        .iter()
                        .rev()
                        .take(6)
                        .rev()
                        .cloned()
                        .collect();
                    row = row
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .child(goal_label),
                        )
                        .when_some(sub.model.clone(), |d, m| {
                            d.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .truncate()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child(format!("Model: {m}")),
                            )
                        })
                        .when(!tail.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .gap(px(2.0))
                                    .p(px(6.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.code_bg))
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .children(tail.into_iter().map(|line| {
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .child(line)
                                    })),
                            )
                        })
                        .when_some(sub.summary.clone(), |d, sum| {
                            d.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_primary))
                                    .child(sum),
                            )
                        })
                        .when(is_live, |d| {
                            let s_id_focus = sub_id_steer.clone();
                            let s_id_key = sub_id_steer.clone();
                            let s_id_btn = sub_id_steer_btn.clone();
                            let box_focused = steer_focused && is_steering_this;
                            d.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(6.0))
                                    .pt(px(2.0))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("sub-steer-in-{i}")))
                                            .cursor_text()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(4.0))
                                            .bg(to_hsla(p.surface_keycap))
                                            .border_1()
                                            .border_color(to_hsla(if box_focused {
                                                p.stroke_brand
                                            } else {
                                                p.stroke_field
                                            }))
                                            .track_focus(&steer_fh)
                                            .on_click(cx.listener(move |this, _, win, cx| {
                                                this.steering_subagent_id =
                                                    Some(s_id_focus.clone());
                                                let h = this
                                                    .subagent_steer_input
                                                    .read(cx)
                                                    .focus_handle
                                                    .clone();
                                                win.focus(&h, cx);
                                                cx.notify();
                                            }))
                                            .on_key_down(cx.listener(
                                                move |this, ev: &gpui::KeyDownEvent, win, cx| {
                                                if ev.keystroke.key == "enter" {
                                                    let txt = this
                                                        .subagent_steer_input
                                                        .read(cx)
                                                        .text
                                                        .clone();
                                                    this.steer_subagent(
                                                        s_id_key.clone(),
                                                        txt,
                                                        cx,
                                                    );
                                                } else {
                                                    this.subagent_steer_input.update(
                                                        cx,
                                                        |inp, cx| {
                                                            inp.handle_key_down(ev, win, cx)
                                                        },
                                                    );
                                                }
                                            }))
                                            .child(
                                                crate::primitives::TextInput::interactive_box(&view.subagent_steer_input, p, box_focused, cx),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("sub-steer-btn-{i}")))
                                            .cursor_pointer()
                                            .flex_shrink_0()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(4.0))
                                            .bg(to_hsla(p.surface_brand))
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(p.text_on_brand))
                                            .on_click(cx.listener(move |this, _, _win, cx| {
                                                let txt = this
                                                    .subagent_steer_input
                                                    .read(cx)
                                                    .text
                                                    .clone();
                                                this.steer_subagent(s_id_btn.clone(), txt, cx);
                                            }))
                                            .child("Steer"),
                                    ),
                            )
                        });
                }

                card = card.child(row);
            }
        }
        wrapper = wrapper.child(card);
    }

    // Background processes card (running and recently exited processes owned by this session).
    if let Some((bg_procs, bg_collapsed, active_key)) = view.state.active_key().and_then(|k| {
        view.state.transcripts.get(k).and_then(|tr| {
            (!tr.bg_processes.is_empty())
                .then(|| (tr.bg_processes.clone(), tr.bg_processes_collapsed, k.clone()))
        })
    }) {
        let running_count = bg_procs.iter().filter(|bp| bp.is_running()).count();
        let finished_count = bg_procs.len().saturating_sub(running_count);
        let header_meta = if running_count > 0 {
            format!("{running_count} running")
        } else {
            format!("{} done", bg_procs.len())
        };
        let key_toggle = active_key.clone();
        let key_refresh = active_key.clone();
        let key_clear = active_key.clone();
        let mut bg_card = div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .w_full()
            .max_w(px(780.0))
            .px(px(10.0))
            .py(px(7.0))
            .mb(px(6.0))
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
                            .id("bg-procs-toggle")
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                if let Some(tr) = this.state.transcripts.get_mut(&key_toggle) {
                                    tr.bg_processes_collapsed = !tr.bg_processes_collapsed;
                                }
                                cx.notify();
                            }))
                            .child(render_animated_chevron(
                                SharedString::from("bg-procs-chev"),
                                !bg_collapsed,
                                10.0,
                                p.text_tertiary,
                            ))
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.text_primary))
                                    .child("Background processes"),
                            )
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(10.5))
                                    .text_color(to_hsla(if running_count > 0 {
                                        p.badge_amber_ink
                                    } else {
                                        p.text_tertiary
                                    }))
                                    .child(header_meta),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .when(finished_count > 0, |d| {
                                let label = if running_count == 0 {
                                    "Clear"
                                } else {
                                    "Clear done"
                                };
                                d.child(
                                    div()
                                        .id("bg-procs-clear")
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .text_size(hermes_theme::ui_px(10.5))
                                        .text_color(to_hsla(p.text_secondary))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.state.clear_finished_bg_processes(&key_clear);
                                            cx.notify();
                                        }))
                                        .child(label),
                                )
                            })
                            .child(
                                div()
                                    .id("bg-procs-refresh")
                                    .cursor_pointer()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .text_size(hermes_theme::ui_px(10.5))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(
                                            crate::bridge::AppCommand::FetchBgProcesses {
                                                profile: key_refresh.profile.clone(),
                                                session_id: key_refresh.session_id.clone(),
                                            },
                                        );
                                    }))
                                    .child("Refresh"),
                            ),
                    ),
            );
        if !bg_collapsed {
            for (bi, proc_item) in bg_procs.into_iter().enumerate() {
                let is_running = proc_item.is_running();
                let is_failed = proc_item.is_failed();
                let glyph: AnyElement = if is_running {
                    render_smooth_spinner(
                        SharedString::from(format!("bg-proc-spin-{bi}")),
                        10.0,
                        p.text_brand,
                    )
                } else if is_failed {
                    div()
                        .text_size(hermes_theme::ui_px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(to_hsla(p.text_danger))
                        .child("!")
                        .into_any_element()
                } else {
                    div()
                        .text_size(hermes_theme::ui_px(10.5))
                        .text_color(to_hsla(p.status_online))
                        .child("✓")
                        .into_any_element()
                };
                let meta = if is_running {
                    proc_item.uptime_seconds.map(|s| {
                        if s >= 60 {
                            format!("{}m {}s", s / 60, s % 60)
                        } else {
                            format!("{s}s")
                        }
                    })
                } else {
                    proc_item.exit_code.map(|c| format!("exit {c}"))
                };
                let has_term = view
                    .state
                    .agent_terminals
                    .iter()
                    .any(|b| b.process_id == proc_item.id);
                let has_out = proc_item.output_tail.is_some();
                let pid_out = proc_item.id.clone();
                let pid_term = proc_item.id.clone();
                let pid_stop = proc_item.id.clone();
                let pid_dim = proc_item.id.clone();
                let key_out = active_key.clone();
                let key_stop = active_key.clone();
                let key_dim = active_key.clone();

                let mut row = div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .w_full()
                    .min_w_0()
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.surface_keycap))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .w_full()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().flex_shrink_0().child(glyph))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(FONT_MONO)
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_primary))
                                            .child(proc_item.title_line()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .flex_shrink_0()
                                    .gap(px(4.0))
                                    .when_some(meta, |d, m| {
                                        d.child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(if is_failed {
                                                    p.text_danger
                                                } else {
                                                    p.text_tertiary
                                                }))
                                                .child(m),
                                        )
                                    })
                                    .when(has_out, |d| {
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!("bg-out-{bi}")))
                                                .cursor_pointer()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_secondary))
                                                .hover(move |s| s.bg(hover))
                                                .on_click(cx.listener(move |this, _, _win, cx| {
                                                    if let Some(tr) =
                                                        this.state.transcripts.get_mut(&key_out)
                                                        && let Some(item) = tr
                                                            .bg_processes
                                                            .iter_mut()
                                                            .find(|bp| bp.id == pid_out)
                                                    {
                                                        item.expanded = !item.expanded;
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(if proc_item.expanded {
                                                    "Hide"
                                                } else {
                                                    "Output"
                                                }),
                                        )
                                    })
                                    .when(has_term, |d| {
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!("bg-term-{bi}")))
                                                .cursor_pointer()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_brand))
                                                .hover(move |s| s.bg(hover))
                                                .on_click(cx.listener(move |this, _, _win, cx| {
                                                    this.state.selected_terminal_tab =
                                                        Some(pid_term.clone());
                                                    this.state.right_tab =
                                                        crate::state::RightPaneTab::Terminal;
                                                    this.state.right_open = true;
                                                    this.state.remember_right_open_for_active();
                                                    cx.notify();
                                                }))
                                                .child("Terminal"),
                                        )
                                    })
                                    .when(is_running, |d| {
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!("bg-stop-{bi}")))
                                                .cursor_pointer()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(to_hsla(p.danger_fill))
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.badge_red_ink))
                                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                                    let _ = this.cmd_tx.send(
                                                        crate::bridge::AppCommand::KillBgProcess {
                                                            profile: key_stop.profile.clone(),
                                                            session_id: key_stop.session_id.clone(),
                                                            process_id: pid_stop.clone(),
                                                        },
                                                    );
                                                }))
                                                .child("Stop"),
                                        )
                                    })
                                    .when(!is_running, |d| {
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!("bg-x-{bi}")))
                                                .cursor_pointer()
                                                .px(px(4.0))
                                                .text_size(hermes_theme::ui_px(11.0))
                                                .text_color(to_hsla(p.text_tertiary))
                                                .on_click(cx.listener(move |this, _, _win, cx| {
                                                    this.state
                                                        .dismiss_bg_process(&key_dim, &pid_dim);
                                                    cx.notify();
                                                }))
                                                .child("×"),
                                        )
                                    }),
                            ),
                    );
                if proc_item.expanded
                    && let Some(tail) = proc_item.output_tail
                {
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("bg-out-box-{bi}")))
                            .w_full()
                            .max_h(px(140.0))
                            .overflow_y_scroll()
                            .p(px(6.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.code_bg))
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(10.5))
                            .text_color(to_hsla(p.text_secondary))
                            .child(tail),
                    );
                }
                bg_card = bg_card.child(row);
            }
        }
        wrapper = wrapper.child(bg_card);
    }

    // Vibe hearts indicator on detected affection reaction (animated float-up + fade).
    if view
        .state
        .vibe_hearts_until
        .is_some_and(|t| t > std::time::Instant::now())
    {
        let heart_ink = bot_accent_hsla(view).unwrap_or_else(|| to_hsla(p.text_brand));
        let hearts = div()
            .flex()
            .flex_row()
            .justify_center()
            .w_full()
            .max_w(px(780.0))
            .mb(px(4.0))
            .text_size(hermes_theme::ui_px(15.0))
            .text_color(heart_ink)
            .child("♥   ♡   ♥");
        if view.state.prefs.smooth_animations {
            wrapper = wrapper.child(hearts.with_animation(
                "vibe-hearts-float",
                Animation::new(Duration::from_millis(2400)).with_easing(ease_out_quint()),
                |el, d| {
                    let opacity = if d < 0.2 {
                        d / 0.2
                    } else {
                        ((1.0 - d) / 0.8).max(0.0)
                    };
                    el.opacity(opacity).mb(px(4.0 + 18.0 * d))
                },
            ));
        } else {
            wrapper = wrapper.child(hearts);
        }
    }

    // Agent notices strip (credits, disk, model refusals, billing step-up).
    for (ni, notice) in view.state.agent_notices.clone().into_iter().enumerate() {
        let is_err = notice.level == "error";
        let is_warn = notice.level == "warn" || notice.level == "warning";
        let (bg, border, fg) = if is_err {
            (p.danger_tint, p.text_danger, p.text_danger)
        } else if is_warn {
            (p.surface_keycap, p.status_attention, p.status_attention)
        } else {
            (p.surface_keycap, p.stroke_hairline, p.text_secondary)
        };
        let dismiss_key = notice.key.clone();
        let action_url = notice.action_url.clone();
        let action_label = notice
            .action_label
            .clone()
            .unwrap_or_else(|| "Open".to_string());
        wrapper = wrapper.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .max_w(px(780.0))
                .px(px(10.0))
                .py(px(6.0))
                .mb(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(bg))
                .border_1()
                .border_color(to_hsla(border))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(fg))
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(div().child(notice.text))
                        .when_some(notice.detail, |d, det| {
                            d.child(
                                div()
                                    .text_size(hermes_theme::ui_px(10.5))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child(det),
                            )
                        }),
                )
                .when_some(action_url, |d, url| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("agent-notice-act-{ni}")))
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(move |_, _, _| {
                                let _ = hermes_host::open_external_url(&url);
                            })
                            .child(action_label),
                    )
                })
                .child(
                    div()
                        .id(SharedString::from(format!("agent-notice-x-{ni}")))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.state.agent_notices.retain(|n| n.key != dismiss_key);
                            cx.notify();
                        }))
                        .child("×"),
                ),
        );
    }

    // Queued prompts strip (while a turn is running).
    // Billing block banner.
    if let Some(bb) = view.state.active_transcript().and_then(|t| t.billing_block.clone()) {
        let bb_url = bb.url.clone();
        wrapper = wrapper.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .max_w(px(780.0))
                .px(px(10.0))
                .py(px(6.0))
                .mb(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.danger_tint))
                .border_1()
                .border_color(to_hsla(p.text_danger))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_danger))
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(format!("{}: {}", bb.provider, bb.message)),
                )
                .child(
                    div()
                        .id("billing-block-cta")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_brand))
                        .text_color(to_hsla(p.text_on_brand))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            if let Some(url) = &bb_url {
                                let _ = hermes_host::open_external_url(url);
                            } else {
                                this.state.active_page = crate::state::ActivePage::Settings;
                                cx.notify();
                            }
                        }))
                        .child(if bb.url.is_some() {
                            "Billing"
                        } else {
                            "Settings"
                        }),
                ),
        );
    }

    // Queue held / unknown turn recovery strip.
    if let Some(tr) = view.state.active_transcript()
        && (tr.queue_held || tr.unknown_admission.is_some())
    {
        let unk = tr.unknown_admission.clone();
        let held = tr.queue_held;
        wrapper = wrapper.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .max_w(px(780.0))
                .px(px(10.0))
                .py(px(6.0))
                .mb(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.badge_amber_fill))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.badge_amber_ink))
                .gap(px(8.0))
                .child(
                    div().flex_1().min_w_0().truncate().child(
                        if unk.is_some() {
                            "Previous turn status is unknown — acknowledge to resume queue."
                        } else {
                            "Queue is paused."
                        },
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .gap(px(6.0))
                        .when_some(unk, |d, (adm_id, exec_gen)| {
                            d.child(
                                div()
                                    .id("resolve-unknown-btn")
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_brand))
                                    .text_color(to_hsla(p.text_on_brand))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        if let Some(key) = this.state.active_key().cloned() {
                                            let _ = this.cmd_tx.send(
                                                crate::bridge::AppCommand::ResolveUnknown {
                                                    profile: key.profile,
                                                    session_id: key.session_id,
                                                    admission_id: adm_id.clone(),
                                                    execution_generation: exec_gen,
                                                },
                                            );
                                            cx.notify();
                                        }
                                    }))
                                    .child("Acknowledge"),
                            )
                        })
                        .when(held, |d| {
                            d.child(
                                div()
                                    .id("resume-queue-btn")
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_color(to_hsla(p.text_primary))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        if let Some(key) = this.state.active_key().cloned() {
                                            let _ = this.cmd_tx.send(
                                                crate::bridge::AppCommand::ResumeQueue {
                                                    profile: key.profile,
                                                    session_id: key.session_id,
                                                },
                                            );
                                            cx.notify();
                                        }
                                    }))
                                    .child("Resume queue"),
                            )
                        }),
                ),
        );
    }

    // Active Goal / Loop / Heartbeat control strip.
    if let Some(tr) = view.state.active_transcript()
        && !tr.control.is_empty()
    {
        let mut ctrl_strip = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(780.0))
            .gap(px(4.0))
            .mb(px(6.0));
        if let Some(goal) = &tr.control.goal {
            let title = goal
                .get("title")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Active goal")
                .to_string();
            let status = goal
                .get("status")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("active");
            let turns = goal
                .get("turns_used")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let is_paused = status == "paused";
            let toggle_act = if is_paused {
                "goal.resume"
            } else {
                "goal.pause"
            };
            ctrl_strip = ctrl_strip.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.surface_machine))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(to_hsla(p.text_primary))
                            .child(format!("Goal ({status} · {turns} turns): {title}")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("ctrl-goal-toggle")
                                    .cursor_pointer()
                                    .text_color(to_hsla(p.text_brand))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        if let Some(key) = this.state.active_key().cloned() {
                                            let _ = this.cmd_tx.send(
                                                crate::bridge::AppCommand::SessionControlAction {
                                                    profile: key.profile,
                                                    session_id: key.session_id,
                                                    action: toggle_act.to_string(),
                                                    args: None,
                                                },
                                            );
                                            cx.notify();
                                        }
                                    }))
                                    .child(if is_paused { "Resume" } else { "Pause" }),
                            )
                            .child(
                                div()
                                    .id("ctrl-goal-clear")
                                    .cursor_pointer()
                                    .text_color(to_hsla(p.text_tertiary))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        if let Some(key) = this.state.active_key().cloned() {
                                            let _ = this.cmd_tx.send(
                                                crate::bridge::AppCommand::SessionControlAction {
                                                    profile: key.profile,
                                                    session_id: key.session_id,
                                                    action: "goal.clear".to_string(),
                                                    args: None,
                                                },
                                            );
                                            cx.notify();
                                        }
                                    }))
                                    .child("Clear"),
                            ),
                    ),
            );
        }
        if let Some(lp) = tr
            .control
            .loop_state
            .as_ref()
            .or(tr.control.heartbeat.as_ref())
        {
            let is_hb = tr.control.loop_state.is_none();
            let prompt = lp
                .get("prompt")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Scheduled loop")
                .to_string();
            let status = lp
                .get("status")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("active");
            let ticks = lp
                .get("ticks_fired")
                .or_else(|| lp.get("fire_count"))
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let is_paused = status == "paused";
            let toggle_act = match (is_hb, is_paused) {
                (true, true) => "heartbeat.resume",
                (true, false) => "heartbeat.pause",
                (false, true) => "loop.resume",
                (false, false) => "loop.pause",
            };
            let stop_act = if is_hb {
                "heartbeat.clear"
            } else {
                "loop.stop"
            };
            ctrl_strip = ctrl_strip.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.surface_machine))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(to_hsla(p.text_primary))
                            .child(format!(
                                "{} ({status} · {ticks} runs): {prompt}",
                                if is_hb { "Heartbeat" } else { "Loop" }
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("ctrl-loop-toggle")
                                    .cursor_pointer()
                                    .text_color(to_hsla(p.text_brand))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        if let Some(key) = this.state.active_key().cloned() {
                                            let _ = this.cmd_tx.send(
                                                crate::bridge::AppCommand::SessionControlAction {
                                                    profile: key.profile,
                                                    session_id: key.session_id,
                                                    action: toggle_act.to_string(),
                                                    args: None,
                                                },
                                            );
                                            cx.notify();
                                        }
                                    }))
                                    .child(if is_paused { "Resume" } else { "Pause" }),
                            )
                            .child(
                                div()
                                    .id("ctrl-loop-stop")
                                    .cursor_pointer()
                                    .text_color(to_hsla(p.text_tertiary))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        if let Some(key) = this.state.active_key().cloned() {
                                            let _ = this.cmd_tx.send(
                                                crate::bridge::AppCommand::SessionControlAction {
                                                    profile: key.profile,
                                                    session_id: key.session_id,
                                                    action: stop_act.to_string(),
                                                    args: None,
                                                },
                                            );
                                            cx.notify();
                                        }
                                    }))
                                    .child("Stop"),
                            ),
                    ),
            );
        }
        wrapper = wrapper.child(ctrl_strip);
    }

    // Live Todo checklist strip.
    if let Some(tr) = view.state.active_transcript()
        && !tr.todos.is_empty()
    {
        let total = tr.todos.iter().filter(|t| t.status != "cancelled").count();
        let done = tr.todos.iter().filter(|t| t.status == "completed").count();
        let mut todo_box = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(780.0))
            .px(px(10.0))
            .py(px(6.0))
            .mb(px(6.0))
            .gap(px(2.0))
            .rounded(px(6.0))
            .bg(to_hsla(p.surface_machine))
            .border_1()
            .border_color(to_hsla(p.stroke_hairline))
            .child(
                div()
                    .font_family(FONT_MONO)
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(p.text_tertiary))
                    .child(format!("Tasks {done}/{total}")),
            );
        for item in tr.todos.iter().take(8) {
            let mark = match item.status.as_str() {
                "completed" | "done" => "✓",
                "in_progress" => "◐",
                "cancelled" => "×",
                _ => "○",
            };
            todo_box = todo_box.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(6.0))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(if item.status == "completed" {
                        p.text_tertiary
                    } else {
                        p.text_primary
                    }))
                    .child(div().font_family(FONT_MONO).child(mark))
                    .child(div().flex_1().min_w_0().truncate().child(item.content.clone())),
            );
        }
        wrapper = wrapper.child(todo_box);
    }

    // Prompt suggestion chip.
    if let Some(sug) = view
        .state
        .active_transcript()
        .and_then(|t| t.prompt_suggestion.clone())
    {
        let sug_fill = sug.clone();
        wrapper = wrapper.child(
            div()
                .id("prompt-suggestion-chip")
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .max_w(px(780.0))
                .px(px(10.0))
                .py(px(4.0))
                .mb(px(6.0))
                .rounded(px(99.0))
                .bg(to_hsla(p.surface_keycap))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_secondary))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    if let Some(tr) = this.state.active_transcript_mut() {
                        tr.prompt_suggestion = None;
                    }
                    this.composer_input
                        .update(cx, |inp, cx| inp.set_text(sug_fill.clone(), cx));
                    cx.notify();
                }))
                .child(format!("Suggestion: {sug} (Tab)")),
        );
    }

    if let Some(tr) = view.state.active_transcript()
        && !tr.queued_prompts.is_empty()
    {
        let mut qstrip = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(780.0))
            .min_w_0()
            .overflow_hidden()
            .gap(px(4.0))
            .mb(px(6.0));
        let editing_id = view.state.editing_queued_admission.clone();
        for qp in &tr.queued_prompts {
            let adm_cancel = qp.admission_id.clone();
            let qtext: String = qp.text.chars().take(90).collect();
            let can_steer = qp.can_steer;
            let can_replace = qp.can_replace;
            if editing_id.as_deref() == Some(qp.admission_id.as_str()) {
                let adm_save = qp.admission_id.clone();
                let efh = view.queued_edit_input.read(cx).focus_handle.clone();
                let efocus = efh.is_focused(window);
                qstrip = qstrip.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_machine))
                        .border_1()
                        .border_color(to_hsla(p.stroke_brand))
                        .child(
                            div()
                                .id("q-edit-box")
                                .flex_1()
                                .min_w_0()
                                .track_focus(&efh)
                                .on_key_down(cx.listener(|this, ev, win, cx| {
                                    this.queued_edit_input
                                        .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                }))
                                .child(crate::primitives::TextInput::interactive_box(
                                    &view.queued_edit_input,
                                    p,
                                    efocus,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .id("q-edit-save")
                                .cursor_pointer()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_brand))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    let txt = this.queued_edit_input.read(cx).text.trim().to_string();
                                    this.state.editing_queued_admission = None;
                                    if !txt.is_empty()
                                        && let Some(key) = this.state.active_key().cloned()
                                    {
                                        let _ = this.cmd_tx.send(
                                            crate::bridge::AppCommand::ReplaceQueued {
                                                profile: key.profile,
                                                session_id: key.session_id,
                                                admission_id: adm_save.clone(),
                                                text: txt,
                                            },
                                        );
                                    }
                                    cx.notify();
                                }))
                                .child("Save"),
                        )
                        .child(
                            div()
                                .id("q-edit-cancel")
                                .cursor_pointer()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_tertiary))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.state.editing_queued_admission = None;
                                    cx.notify();
                                }))
                                .child("Cancel"),
                        ),
                );
                continue;
            }
            qstrip = qstrip.child(
                div()
                    .flex()
                    .flex_row()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.badge_amber_fill))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.badge_amber_ink))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("Queued: {qtext}")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(6.0))
                            .when(can_steer, |d| {
                                let adm_steer = qp.admission_id.clone();
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "q-steer-{}",
                                            qp.admission_id
                                        )))
                                        .cursor_pointer()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.steer_queued_prompt(adm_steer.clone(), cx);
                                        }))
                                        .child("Steer"),
                                )
                            })
                            .when(can_replace, |d| {
                                let adm_edit = qp.admission_id.clone();
                                let cur_text = qp.text.clone();
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "q-edit-{}",
                                            qp.admission_id
                                        )))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, win, cx| {
                                            this.state.editing_queued_admission =
                                                Some(adm_edit.clone());
                                            this.queued_edit_input
                                                .update(cx, |i, cx| i.set_text(cur_text.clone(), cx));
                                            let h = this
                                                .queued_edit_input
                                                .read(cx)
                                                .focus_handle
                                                .clone();
                                            win.focus(&h, cx);
                                            cx.notify();
                                        }))
                                        .child("Edit"),
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("q-cancel-{}", qp.admission_id)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        this.cancel_queued_prompt(adm_cancel.clone(), cx);
                                    }))
                                    .child("×"),
                            ),
                    ),
            );
        }
        wrapper = wrapper.child(qstrip);
    }

    // Context breakdown popover above composer.
    if view.state.context_popover_open
        && let Some(tr) = view.state.active_transcript()
    {
        let cb = tr.context_breakdown.clone();
        let cfh = view.compact_focus_input.read(cx).focus_handle.clone();
        let cfocus = cfh.is_focused(window);
        let mut pop = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(780.0))
            .p(px(10.0))
            .mb(px(6.0))
            .gap(px(6.0))
            .rounded(px(8.0))
            .bg(to_hsla(p.floating))
            .border_1()
            .border_color(to_hsla(p.stroke_floating))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.text_primary))
                            .child("Context usage"),
                    )
                    .child(
                        div()
                            .id("ctx-pop-close")
                            .cursor_pointer()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_tertiary))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                this.state.context_popover_open = false;
                                cx.notify();
                            }))
                            .child("×"),
                    ),
            );
        if let Some(b) = cb {
            let pct = b.context_percent.clamp(0.0, 100.0);
            pop = pop
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .child(format!(
                            "{} / {} tok ({:.0}%){}",
                            b.context_used,
                            b.context_max,
                            pct,
                            b.prompt_cache
                                .as_deref()
                                .map(|c| format!(" · {c}"))
                                .unwrap_or_default()
                        )),
                )
                .child(
                    div().w_full().h(px(5.0)).rounded_full().bg(to_hsla(p.surface_keycap)).child(
                        div()
                            .h_full()
                            .w(gpui::relative((pct / 100.0).max(0.02)))
                            .rounded_full()
                            .bg(to_hsla(if pct > 85.0 {
                                p.text_danger
                            } else {
                                p.surface_brand
                            })),
                    ),
                );
            for (lbl, toks) in b.categories.iter().take(6) {
                pop = pop.child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_between()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(lbl.clone())
                        .child(div().font_family(FONT_MONO).child(format!("~{toks}"))),
                );
            }
        } else {
            pop = pop.child(
                div()
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(p.text_tertiary))
                    .child("Loading context breakdown…"),
            );
        }
        pop = pop.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .pt(px(4.0))
                .child(
                    div()
                        .id("compact-focus-box")
                        .flex_1()
                        .min_w_0()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .track_focus(&cfh)
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.compact_focus_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(
                            &view.compact_focus_input,
                            p,
                            cfocus,
                            cx,
                        )),
                )
                    .child(
                        div()
                            .id("compact-run-btn")
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(
                                if view
                                    .state
                                    .active_transcript()
                                    .is_some_and(|t| t.compressing.is_some())
                                {
                                    p.surface_keycap
                                } else {
                                    p.surface_brand
                                },
                            ))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(
                                if view
                                    .state
                                    .active_transcript()
                                    .is_some_and(|t| t.compressing.is_some())
                                {
                                    p.text_tertiary
                                } else {
                                    p.text_on_brand
                                },
                            ))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                let focus = this.compact_focus_input.read(cx).text.trim().to_string();
                                let opt = (!focus.is_empty()).then_some(focus);
                                this.compact_focus_input.update(cx, |i, cx| i.clear(cx));
                                this.state.context_popover_open = false;
                                this.compress_active_session_with_focus(opt, cx);
                            }))
                            .child(
                                if view
                                    .state
                                    .active_transcript()
                                    .is_some_and(|t| t.compressing.is_some())
                                {
                                    "Compacting…"
                                } else {
                                    "Compact"
                                },
                            ),
                    ),
        );
        wrapper = wrapper.child(pop);
    }

    let compressing_snap = view
        .state
        .active_transcript()
        .and_then(|t| t.compressing.as_ref())
        .map(|c| {
            (
                c.phase_label(),
                c.progress_fraction(),
                c.elapsed_display(),
                c.detail.clone(),
                c.focus.clone(),
                c.send_blocked_recently(),
            )
        });
    let is_compacting = compressing_snap.is_some();
    if let Some((phase_lbl, frac, elapsed, detail, focus, blocked_recently)) = compressing_snap {
        wrapper = wrapper.child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(px(780.0))
                .min_w_0()
                .gap(px(6.0))
                .mb(px(8.0))
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(if blocked_recently {
                    p.status_attention
                } else {
                    p.stroke_brand
                }))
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
                                .min_w_0()
                                .gap(px(8.0))
                                .child(render_smooth_spinner(
                                    "compress-card-spin",
                                    12.0,
                                    p.text_brand,
                                ))
                                .child(
                                    div()
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(to_hsla(p.text_primary))
                                        .child("Compressing context"),
                                )
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(99.0))
                                        .bg(to_hsla(p.surface_brand_selected))
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(to_hsla(p.text_brand))
                                        .child(phase_lbl),
                                )
                                .when_some(focus, |d, f| {
                                    d.child(
                                        div()
                                            .truncate()
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(p.text_tertiary))
                                            .child(format!("focus: {f}")),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .child(elapsed),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(5.0))
                        .rounded(px(99.0))
                        .overflow_hidden()
                        .bg(to_hsla(p.surface_keycap))
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(frac))
                                .rounded(px(99.0))
                                .bg(to_hsla(p.surface_brand)),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(0.0))
                                .bottom(px(0.0))
                                .w(gpui::relative(0.28))
                                .rounded(px(99.0))
                                .bg(to_hsla(p.text_brand))
                                .opacity(0.45)
                                .with_animation(
                                    "compress-bar-sweep",
                                    Animation::new(Duration::from_millis(1400)).repeat_synced(),
                                    |el, d| el.left(gpui::relative(-0.28 + 1.28 * d)),
                                ),
                        ),
                )
                .when_some(detail, |d, det| {
                    d.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(p.text_tertiary))
                            .child(det),
                    )
                })
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(if blocked_recently {
                            p.status_attention
                        } else {
                            p.text_secondary
                        }))
                        .child(if blocked_recently {
                            "Still compressing — your draft is preserved and ready to send once complete."
                        } else {
                            "Messages are paused while compressing — draft below; sending unlocks automatically when ready."
                        }),
                ),
        );
    }

    // Active hands-free Voice Chat call bar.
    if view.state.voice_call_active {
        let phase = view.state.voice_call_phase;
        let muted = view.state.voice_call_muted;
        let level = view.state.voice_call_level;
        let engine_label = crate::voice_page::voice_mode_display_label(&view.state.voice_call_engine);
        let level_norm = (level * 12.0).clamp(0.0, 1.0);
        let bar_weights: [f32; 5] = [0.45, 0.85, 1.0, 0.72, 0.40];
        let bar_color = to_hsla(if muted {
            p.text_quaternary
        } else {
            p.text_brand
        });
        let bars = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.5))
            .h(px(16.0))
            .children(bar_weights.into_iter().map(|w| {
                let h_px = match phase {
                    crate::state::VoiceCallPhase::Listening => 4.0 + level_norm * 12.0 * w,
                    crate::state::VoiceCallPhase::Speaking
                    | crate::state::VoiceCallPhase::Thinking
                    | crate::state::VoiceCallPhase::Connecting => 6.0 + 7.0 * w,
                    crate::state::VoiceCallPhase::Transcribing => 5.0 + 4.0 * w,
                    crate::state::VoiceCallPhase::Muted | crate::state::VoiceCallPhase::Idle => 3.5,
                };
                div()
                    .w(px(3.0))
                    .h(px(h_px))
                    .rounded_full()
                    .bg(bar_color)
            }));
        let mute_icon = if muted {
            PortalIcon::MicOff
        } else {
            PortalIcon::Mic
        };
        let end_hover = to_hsla(p.danger_tint);
        let is_live = view.state.voice_call_is_gpt_live;
        let caption = view.state.voice_call_caption.trim().to_string();
        let call_bar = div()
            .id("composer-voice-call-bar")
            .flex()
            .flex_col()
            .gap(px(5.0))
            .w_full()
            .max_w(px(780.0))
            .mb(px(8.0))
            .px(px(14.0))
            .py(px(9.0))
            .rounded(px(14.0))
            .bg(to_hsla(p.elevated))
            .border_1()
            .border_color(to_hsla(p.stroke_brand))
            .shadow_sm()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(9.0))
                            .child(bars)
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.text_primary))
                                    .child(phase.label()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded_full()
                                    .bg(to_hsla(p.surface_brand_selected))
                                    .text_size(hermes_theme::ui_px(10.5))
                                    .text_color(to_hsla(p.text_brand))
                                    .when(is_live, |d| {
                                        d.child(
                                            div()
                                                .w(px(5.0))
                                                .h(px(5.0))
                                                .rounded_full()
                                                .bg(to_hsla(p.status_online)),
                                        )
                                    })
                                    .child(engine_label),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .when(
                                !is_live && phase == crate::state::VoiceCallPhase::Listening,
                                |d| {
                                    d.child(
                                        div()
                                            .id("composer-voice-send-now")
                                            .cursor_pointer()
                                            .h(px(26.0))
                                            .px(px(9.0))
                                            .flex()
                                            .items_center()
                                            .rounded(px(8.0))
                                            .bg(to_hsla(p.surface_keycap))
                                            .border_1()
                                            .border_color(to_hsla(p.stroke_hairline))
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .text_color(to_hsla(p.text_primary))
                                            .hover(move |s| s.bg(hover))
                                            .on_click(cx.listener(|this, _, _win, cx| {
                                                this.finish_voice_call_utterance(cx);
                                            }))
                                            .child("Send now"),
                                    )
                                },
                            )
                            .when(phase == crate::state::VoiceCallPhase::Speaking, |d| {
                                d.child(
                                    div()
                                        .id("composer-voice-skip")
                                        .cursor_pointer()
                                        .h(px(26.0))
                                        .px(px(9.0))
                                        .flex()
                                        .items_center()
                                        .rounded(px(8.0))
                                        .bg(to_hsla(p.surface_keycap))
                                        .border_1()
                                        .border_color(to_hsla(p.stroke_hairline))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_primary))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(|this, _, _win, cx| {
                                            this.skip_voice_call_speech(cx);
                                        }))
                                        .child("Skip"),
                                )
                            })
                            .child(
                                div()
                                    .id("composer-voice-mute")
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(28.0))
                                    .h(px(26.0))
                                    .rounded(px(8.0))
                                    .bg(to_hsla(if muted {
                                        p.surface_brand_selected
                                    } else {
                                        p.surface_keycap
                                    }))
                                    .border_1()
                                    .border_color(to_hsla(if muted {
                                        p.stroke_brand
                                    } else {
                                        p.stroke_hairline
                                    }))
                                    .hover(move |s| s.bg(hover))
                                    .tooltip(make_tooltip(
                                        Some(if muted {
                                            "Unmute mic".into()
                                        } else {
                                            "Mute mic".into()
                                        }),
                                        vec![],
                                        *p,
                                    ))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        this.toggle_voice_call_mute(cx);
                                    }))
                                    .child(render_icon(
                                        mute_icon,
                                        13.0,
                                        if muted {
                                            p.text_brand
                                        } else {
                                            p.text_secondary
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .id("composer-voice-end")
                                    .cursor_pointer()
                                    .h(px(26.0))
                                    .px(px(10.0))
                                    .flex()
                                    .items_center()
                                    .rounded(px(8.0))
                                    .bg(to_hsla(p.danger_tint))
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(to_hsla(p.text_danger))
                                    .hover(move |s| s.bg(end_hover))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        this.stop_voice_call(cx);
                                    }))
                                    .child("End"),
                            ),
                    ),
            )
            .when(!caption.is_empty(), |d| {
                d.child(
                    div()
                        .w_full()
                        .truncate()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(caption),
                )
            });
        wrapper = wrapper.child(call_bar);
    }

    if let Some(note) = view
        .state
        .voice_notice
        .clone()
        .filter(|s| !s.trim().is_empty())
    {
        let dismiss_hover = to_hsla(p.surface_hover);
        wrapper = wrapper.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .w_full()
                .max_w(px(780.0))
                .mb(px(6.0))
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.elevated))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_secondary))
                .child(div().flex_1().min_w_0().child(note))
                .child(
                    div()
                        .id("composer-voice-notice-dismiss")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(4.0))
                        .rounded(px(4.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .hover(move |s| s.bg(dismiss_hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.voice_notice = None;
                            cx.notify();
                        }))
                        .child("×"),
                ),
        );
    }

    // Attached files / pasted images strip.
    if !view.state.attached_files.is_empty() {
        let mut strip = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_end()
            .w_full()
            .max_w(px(780.0))
            .min_w_0()
            .gap(px(8.0))
            .mb(px(6.0));
        for (i, att) in view.state.attached_files.iter().enumerate() {
            let name = att.display_name();
            if let Some(img_src) = att.image_source() {
                let img_src_click = img_src.clone();
                let name_click = name.clone();
                let local_path = att.local_path();
                let border_hover = to_hsla(p.stroke_brand);
                strip = strip.child(
                    div()
                        .id(SharedString::from(format!("att-thumb-{i}")))
                        .relative()
                        .cursor_pointer()
                        .w(px(72.0))
                        .h(px(72.0))
                        .flex_shrink_0()
                        .rounded(px(10.0))
                        .overflow_hidden()
                        .bg(to_hsla(p.surface_machine))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .hover(move |s| s.border_color(border_hover))
                        .tooltip(make_tooltip(
                            Some(name),
                            vec!["Click to preview full size".to_string()],
                            *p,
                        ))
                        .on_click(cx.listener(move |this, _, win, cx| {
                            this.open_image_lightbox(
                                img_src_click.clone(),
                                name_click.clone(),
                                local_path.clone(),
                                None,
                                win,
                                cx,
                            );
                        }))
                        .child(
                            gpui::img(img_src)
                                .w_full()
                                .h_full()
                                .object_fit(gpui::ObjectFit::Cover),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("rm-att-{i}")))
                                .absolute()
                                .top(px(4.0))
                                .right(px(4.0))
                                .w(px(18.0))
                                .h(px(18.0))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(gpui::rgba(0x000000c0))
                                .text_size(px(11.0))
                                .text_color(gpui::rgb(0xffffff))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    cx.stop_propagation();
                                    if i < this.state.attached_files.len() {
                                        this.state.attached_files.remove(i);
                                        cx.notify();
                                    }
                                }))
                                .child("×"),
                        ),
                );
            } else {
                strip = strip.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(3.0))
                        .rounded_full()
                        .bg(to_hsla(p.surface_machine))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .child(name)
                        .child(
                            div()
                                .id(SharedString::from(format!("rm-att-{i}")))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    if i < this.state.attached_files.len() {
                                        this.state.attached_files.remove(i);
                                        cx.notify();
                                    }
                                }))
                                .child("×"),
                        ),
                );
            }
        }
        wrapper = wrapper.child(strip);
    }

    // Main Portal composer card (centered max-width 780px column).
    let bot_accent = bot_accent_hsla(view);
    let has_pending_approval = view.state.active_transcript().is_some_and(|t| {
        t.pending_requests
            .iter()
            .any(|r| matches!(r.kind, hermes_protocol::ServerRequestKind::Approval(_)))
    });
    let glow_border = if has_pending_approval {
        Some(to_hsla(p.status_attention))
    } else if is_streaming {
        Some(bot_accent.unwrap_or_else(|| to_hsla(p.stroke_brand)))
    } else {
        None
    };
    let composer_card = div()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(780.0))
        .rounded(px(18.0))
        .bg(to_hsla(p.composer_fill))
        .border_1()
        .border_color(if let Some(gb) = glow_border {
            gb
        } else if comp_focused {
            to_hsla(color_mix(p.stroke_brand, 0.45, p.stroke_control))
        } else {
            to_hsla(p.stroke_hairline)
        })
        .px(px(14.0))
        .pt(px(12.0))
        .pb(px(10.0))
        .gap(px(10.0))
            .child(
                div()
                    .id("composer-input-area")
                    .cursor_text()
                    .min_h(px(40.0))
                    .max_h(px(160.0))
                    .w_full()
                    .track_focus(&comp_fh)
                    .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, win, cx| {
                        if ev.keystroke.key == "escape" {
                            cx.stop_propagation();
                        }
                        this.composer_input
                            .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                    }))
                    .child(crate::primitives::TextInput::interactive_box(
                        &view.composer_input,
                        p,
                        comp_focused,
                        cx,
                    )),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("composer-attach")
                                    .cursor_pointer()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(5.0))
                                    .h(px(26.0))
                                    .px(px(8.0))
                                    .rounded(px(8.0))
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_secondary))
                                    .hover(move |s| s.bg(hover))
                                    .tooltip(make_tooltip(
                                        Some("Attach files or images".into()),
                                        vec![],
                                        *p,
                                    ))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        this.prompt_attach_files(cx);
                                    }))
                                    .child(render_icon(PortalIcon::Plus, 11.0, p.text_secondary))
                                    .child("Attach"),
                            )
                            .child({
                                let primary = to_hsla(p.text_primary);
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .h(px(26.0))
                                    .px(px(2.0))
                                    .gap(px(2.0))
                                    .rounded(px(8.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .border_1()
                                    .border_color(to_hsla(p.stroke_hairline))
                                    .child(
                                        div()
                                            .id("fmt-bold")
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .h(px(20.0))
                                            .px(px(6.0))
                                            .rounded(px(6.0))
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(to_hsla(p.text_tertiary))
                                            .hover(move |s| s.bg(hover).text_color(primary))
                                            .tooltip(make_tooltip(
                                                Some("Bold (Ctrl+B)".into()),
                                                vec![],
                                                *p,
                                            ))
                                            .on_click(cx.listener(|this, _, win, cx| {
                                                this.composer_input.update(cx, |inp, cx| {
                                                    inp.wrap_selection("**", "**", cx);
                                                });
                                                let fh = this.composer_input.read(cx).focus_handle.clone();
                                                win.focus(&fh, cx);
                                            }))
                                            .child("B"),
                                    )
                                    .child(
                                        div()
                                            .id("fmt-italic")
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .h(px(20.0))
                                            .px(px(6.0))
                                            .rounded(px(6.0))
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .italic()
                                            .text_color(to_hsla(p.text_tertiary))
                                            .hover(move |s| s.bg(hover).text_color(primary))
                                            .tooltip(make_tooltip(
                                                Some("Italic (Ctrl+I)".into()),
                                                vec![],
                                                *p,
                                            ))
                                            .on_click(cx.listener(|this, _, win, cx| {
                                                this.composer_input.update(cx, |inp, cx| {
                                                    inp.wrap_selection("*", "*", cx);
                                                });
                                                let fh = this.composer_input.read(cx).focus_handle.clone();
                                                win.focus(&fh, cx);
                                            }))
                                            .child("I"),
                                    )
                                    .child(
                                        div()
                                            .id("fmt-strike")
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .h(px(20.0))
                                            .px(px(6.0))
                                            .rounded(px(6.0))
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .line_through()
                                            .text_color(to_hsla(p.text_tertiary))
                                            .hover(move |s| s.bg(hover).text_color(primary))
                                            .tooltip(make_tooltip(
                                                Some("Strikethrough (Ctrl+Shift+X)".into()),
                                                vec![],
                                                *p,
                                            ))
                                            .on_click(cx.listener(|this, _, win, cx| {
                                                this.composer_input.update(cx, |inp, cx| {
                                                    inp.wrap_selection("~~", "~~", cx);
                                                });
                                                let fh = this.composer_input.read(cx).focus_handle.clone();
                                                win.focus(&fh, cx);
                                            }))
                                            .child("S"),
                                    )
                                    .child(
                                        div()
                                            .id("fmt-code")
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .h(px(20.0))
                                            .px(px(6.0))
                                            .rounded(px(6.0))
                                            .font_family(FONT_MONO)
                                            .text_size(hermes_theme::ui_px(10.5))
                                            .text_color(to_hsla(p.text_tertiary))
                                            .hover(move |s| s.bg(hover).text_color(primary))
                                            .tooltip(make_tooltip(
                                                Some("Inline code (Ctrl+E)".into()),
                                                vec![],
                                                *p,
                                            ))
                                            .on_click(cx.listener(|this, _, win, cx| {
                                                this.composer_input.update(cx, |inp, cx| {
                                                    inp.wrap_selection("`", "`", cx);
                                                });
                                                let fh = this.composer_input.read(cx).focus_handle.clone();
                                                win.focus(&fh, cx);
                                            }))
                                            .child("</>"),
                                    )
                            })
                            .child({
                                let recording = view.state.voice_recording && !view.state.voice_call_active;
                                let call_active = view.state.voice_call_active;
                                let (_, resolved_mode, _) =
                                    crate::voice_page::resolve_voice_chat_summary(
                                        view.state.voice_live_status.as_ref(),
                                    );
                                let resolved_label =
                                    crate::voice_page::voice_mode_display_label(&resolved_mode);
                                let voice_tip_title = if call_active {
                                    "End Voice Chat".to_string()
                                } else {
                                    "Start Voice Chat".to_string()
                                };
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .id("composer-mic")
                                            .cursor_pointer()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(5.0))
                                            .h(px(26.0))
                                            .px(px(8.0))
                                            .rounded(px(8.0))
                                            .bg(to_hsla(if recording {
                                                p.danger_tint
                                            } else {
                                                p.surface_keycap
                                            }))
                                            .border_1()
                                            .border_color(to_hsla(if recording {
                                                p.text_danger
                                            } else {
                                                p.stroke_hairline
                                            }))
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .text_color(to_hsla(if recording {
                                                p.text_danger
                                            } else {
                                                p.text_secondary
                                            }))
                                            .hover(move |s| s.bg(hover))
                                            .tooltip(make_tooltip(
                                                Some("Voice dictation".into()),
                                                vec![],
                                                *p,
                                            ))
                                            .on_click(cx.listener(|this, _, _win, cx| {
                                                this.toggle_mic_recording(cx);
                                            }))
                                            .when(!recording, |d| {
                                                d.child(render_icon(
                                                    PortalIcon::Mic,
                                                    12.0,
                                                    p.text_secondary,
                                                ))
                                            })
                                            .child(if recording { "● Stop" } else { "Mic" }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .child(
                                                div()
                                                    .id("composer-voice-call")
                                                    .cursor_pointer()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .h(px(26.0))
                                                    .px(px(8.0))
                                                    .rounded_l(px(8.0))
                                                    .bg(to_hsla(if call_active {
                                                        p.surface_brand_selected
                                                    } else {
                                                        p.surface_keycap
                                                    }))
                                                    .border_1()
                                                    .border_color(to_hsla(if call_active {
                                                        p.stroke_brand
                                                    } else {
                                                        p.stroke_hairline
                                                    }))
                                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                                    .text_color(to_hsla(if call_active {
                                                        p.text_brand
                                                    } else {
                                                        p.text_secondary
                                                    }))
                                                    .hover(move |s| s.bg(hover))
                                                    .tooltip(make_tooltip(
                                                        Some(voice_tip_title),
                                                        vec![format!("Mode: {resolved_label}")],
                                                        *p,
                                                    ))
                                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                                        if call_active {
                                                            this.stop_voice_call(cx);
                                                        } else {
                                                            this.start_voice_call(cx);
                                                        }
                                                    }))
                                                    .child(render_icon(
                                                        PortalIcon::AudioLines,
                                                        13.0,
                                                        if call_active {
                                                            p.text_brand
                                                        } else {
                                                            p.text_secondary
                                                        },
                                                    ))
                                                    .child("Voice"),
                                            )
                                            .child(
                                                div()
                                                    .id("composer-voice-engine")
                                                    .cursor_pointer()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .h(px(26.0))
                                                    .px(px(5.0))
                                                    .rounded_r(px(8.0))
                                                    .bg(to_hsla(if view.state.voice_engine_menu_open {
                                                        p.surface_brand_selected
                                                    } else {
                                                        p.surface_keycap
                                                    }))
                                                    .border_t_1()
                                                    .border_b_1()
                                                    .border_r_1()
                                                    .border_color(to_hsla(if call_active {
                                                        p.stroke_brand
                                                    } else {
                                                        p.stroke_hairline
                                                    }))
                                                    .hover(move |s| s.bg(hover))
                                                    .tooltip(make_tooltip(
                                                        Some("Voice engine & options".into()),
                                                        vec![],
                                                        *p,
                                                    ))
                                                    .on_click(cx.listener(|this, _, _win, cx| {
                                                        cx.stop_propagation();
                                                        this.toggle_voice_engine_menu(cx);
                                                    }))
                                                    .child(render_icon(
                                                        PortalIcon::ChevronDown,
                                                        10.0,
                                                        p.text_tertiary,
                                                    )),
                                            ),
                                    )
                            })
                            .child(
                                div()
                                    .w(px(1.0))
                                    .h(px(14.0))
                                    .bg(to_hsla(p.stroke_divider)),
                            )
                            .child(
                                div()
                                    .id("composer-model")
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .h(px(26.0))
                                    .px(px(8.0))
                                    .rounded(px(8.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .border_1()
                                    .border_color(to_hsla(p.stroke_hairline))
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_secondary))
                                    .hover(move |s| s.bg(hover))
                                    .tooltip(make_tooltip(
                                        Some("Switch model".into()),
                                        vec![view.state.active_model.clone()],
                                        *p,
                                    ))
                                    .on_click(cx.listener(|this, _, win, cx| {
                                        this.open_overlay(
                                            crate::state::ActiveOverlay::ModelPicker,
                                            win,
                                            cx,
                                        );
                                    }))
                                    .child(model_pill),
                            )
                            .when(view.state.active_key().is_some(), |d| {
                                let tr = view.state.active_transcript();
                                let cur_eff = tr.and_then(|t| t.reasoning_effort.as_deref());
                                let cur_wire = tr.and_then(|t| t.reasoning_effort_wire.as_deref());
                                let caps = crate::state::model_reasoning_caps(
                                    &view.state.model_providers,
                                    &view.state.active_provider,
                                    &view.state.active_model,
                                );
                                let thinking_on = crate::state::is_thinking_enabled(cur_eff);
                                let pill_text = crate::state::reasoning_pill_label(cur_eff, cur_wire);
                                let effort_lbl = if thinking_on {
                                    format!("Thinking: {pill_text}")
                                } else {
                                    "Thinking: Off".to_string()
                                };
                                let menu_open = view.state.reasoning_menu_open;
                                let context_fill = tr.and_then(|t| t.effective_context_fill());
                                let tokens_pair = tr.and_then(|t| t.total_tokens);
                                d.when(caps.supports_reasoning, |d| {
                                    d.child(
                                        div()
                                            .id("composer-effort")
                                            .cursor_pointer()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(5.0))
                                            .h(px(26.0))
                                            .px(px(8.0))
                                            .rounded(px(8.0))
                                            .bg(to_hsla(if menu_open {
                                                p.surface_brand_selected
                                            } else {
                                                p.surface_keycap
                                            }))
                                            .border_1()
                                            .border_color(to_hsla(if menu_open {
                                                p.stroke_brand
                                            } else {
                                                p.stroke_hairline
                                            }))
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .text_color(to_hsla(if thinking_on {
                                                p.text_primary
                                            } else {
                                                p.text_tertiary
                                            }))
                                            .hover(move |s| s.bg(hover))
                                            .tooltip(make_tooltip(
                                                Some("Configure thinking effort".into()),
                                                vec![],
                                                *p,
                                            ))
                                            .on_click(cx.listener(|this, _, _win, cx| {
                                                cx.stop_propagation();
                                                this.toggle_reasoning_menu(cx);
                                            }))
                                            .child(effort_lbl)
                                            .child(render_icon(
                                                PortalIcon::ChevronDown,
                                                10.0,
                                                p.text_tertiary,
                                            )),
                                    )
                                })
                                .child({
                                    let ws_lbl = view
                                        .state
                                        .workspace_root
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("Folder")
                                        .to_string();
                                    let ws_full = view.state.workspace_root.display().to_string();
                                    div()
                                        .id("composer-ws")
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .h(px(26.0))
                                        .max_w(px(120.0))
                                        .truncate()
                                        .px(px(8.0))
                                        .rounded(px(8.0))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_tertiary))
                                        .hover(move |s| s.bg(hover))
                                        .tooltip(make_tooltip(
                                            Some("Workspace folder".into()),
                                            vec![ws_full],
                                            *p,
                                        ))
                                        .on_click(cx.listener(|this, _, _win, cx| {
                                            this.prompt_workspace_folder(cx);
                                        }))
                                        .child(ws_lbl)
                                })
                                .child({
                                    let appr_mode = view.state.effective_approval_mode();
                                    let (label, bg, border, ink, next_mode) = match appr_mode {
                                        "smart" => (
                                            "Smart",
                                            p.surface_brand_selected,
                                            p.stroke_brand,
                                            p.text_brand,
                                            "off",
                                        ),
                                        "off" => (
                                            "No approval",
                                            p.badge_amber_fill,
                                            p.status_attention,
                                            p.badge_amber_ink,
                                            "manual",
                                        ),
                                        _ => (
                                            "Ask",
                                            p.surface_keycap,
                                            p.stroke_hairline,
                                            p.text_tertiary,
                                            "smart",
                                        ),
                                    };
                                    div()
                                        .id("composer-yolo")
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .h(px(26.0))
                                        .px(px(8.0))
                                        .rounded(px(8.0))
                                        .bg(to_hsla(bg))
                                        .border_1()
                                        .border_color(to_hsla(border))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(ink))
                                        .hover(move |s| s.bg(hover))
                                        .tooltip(make_tooltip(
                                            Some(
                                                "Approval mode: Ask / Smart / No approval (click to cycle)"
                                                    .into(),
                                            ),
                                            vec![],
                                            *p,
                                        ))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            let profile = this.state.active_profile.clone();
                                            this.state
                                                .approval_mode_by_profile
                                                .insert(profile.clone(), next_mode.to_string());
                                            let _ = this.cmd_tx.send(
                                                crate::bridge::AppCommand::UpdateConfigPatch {
                                                    profile: profile.clone(),
                                                    patch: serde_json::json!({
                                                        "approvals": { "mode": next_mode }
                                                    }),
                                                },
                                            );
                                            let yolo_next = next_mode == "off";
                                            if let Some(key) = this.state.active_key().cloned() {
                                                if let Some(tr) =
                                                    this.state.transcripts.get_mut(&key)
                                                {
                                                    tr.yolo_enabled = yolo_next;
                                                }
                                                let _ = this.cmd_tx.send(
                                                    crate::bridge::AppCommand::SetYoloMode {
                                                        profile: key.profile,
                                                        session_id: key.session_id,
                                                        enabled: yolo_next,
                                                    },
                                                );
                                            }
                                            cx.notify();
                                        }))
                                        .child(label)
                                })
                                .when(is_streaming, |d| {
                                    let bm = view
                                        .state
                                        .active_transcript()
                                        .map(|t| t.busy_mode)
                                        .unwrap_or_default();
                                    let next_bm = bm.next();
                                    d.child(
                                        div()
                                            .id("composer-busy-mode")
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .h(px(26.0))
                                            .px(px(8.0))
                                            .rounded(px(8.0))
                                            .bg(to_hsla(p.surface_keycap))
                                            .border_1()
                                            .border_color(to_hsla(p.stroke_hairline))
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .text_color(to_hsla(p.text_secondary))
                                            .hover(move |s| s.bg(hover))
                                            .tooltip(make_tooltip(
                                                Some("Streaming queue behavior".into()),
                                                vec![],
                                                *p,
                                            ))
                                            .on_click(cx.listener(move |this, _, _win, cx| {
                                                if let Some(key) = this.state.active_key().cloned()
                                                {
                                                    if let Some(tr) =
                                                        this.state.transcripts.get_mut(&key)
                                                    {
                                                        tr.busy_mode = next_bm;
                                                    }
                                                    let _ = this.cmd_tx.send(
                                                        crate::bridge::AppCommand::SetBusyMode {
                                                            profile: key.profile,
                                                            session_id: key.session_id,
                                                            mode: next_bm.wire().to_string(),
                                                        },
                                                    );
                                                    cx.notify();
                                                }
                                            }))
                                            .child(format!("Busy: {}", bm.label())),
                                    )
                                })
                                .child(
                                    div()
                                        .id("composer-compact")
                                        .cursor_pointer()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .h(px(26.0))
                                        .px(px(8.0))
                                        .rounded(px(8.0))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_tertiary))
                                        .hover(move |s| s.bg(hover))
                                        .tooltip({
                                            let lines = match context_fill {
                                                Some(cf) if cf.max > 0 => vec![
                                                    format!(
                                                        "{} / {} tok ({:.0}% full)",
                                                        crate::usage_page::format_token_count(cf.used),
                                                        crate::usage_page::format_token_count(cf.max),
                                                        cf.percent
                                                    ),
                                                    "Click for breakdown & compress".to_string(),
                                                ],
                                                Some(cf) => vec![
                                                    format!("{:.0}% full", cf.percent),
                                                    "Click for breakdown & compress".to_string(),
                                                ],
                                                None => vec!["Click for breakdown & compress".to_string()],
                                            };
                                            make_tooltip(Some("Context window".into()), lines, *p)
                                        })
                                        .on_click(cx.listener(|this, _, _win, cx| {
                                            this.state.context_popover_open =
                                                !this.state.context_popover_open;
                                            if this.state.context_popover_open
                                                && let Some(key) = this.state.active_key().cloned()
                                            {
                                                let _ = this.cmd_tx.send(
                                                    crate::bridge::AppCommand::FetchContextBreakdown {
                                                        profile: key.profile,
                                                        session_id: key.session_id,
                                                    },
                                                );
                                            }
                                            cx.notify();
                                        }))
                                        .child("Context")
                                        .when_some(context_fill, |d, cf| {
                                            let bar_color = if cf.percent >= 85.0 {
                                                p.status_error
                                            } else if cf.percent >= 70.0 {
                                                p.status_attention
                                            } else {
                                                p.surface_brand
                                            };
                                            let pct_color = if cf.percent >= 85.0 {
                                                p.text_danger
                                            } else if cf.percent >= 70.0 {
                                                p.status_attention
                                            } else {
                                                p.text_secondary
                                            };
                                            d.child(
                                                div()
                                                    .w(px(34.0))
                                                    .h(px(4.0))
                                                    .rounded_full()
                                                    .overflow_hidden()
                                                    .bg(to_hsla(p.surface_keycap))
                                                    .child(
                                                        div()
                                                            .h_full()
                                                            .w(gpui::relative(
                                                                (cf.percent / 100.0).clamp(0.03, 1.0),
                                                            ))
                                                            .rounded_full()
                                                            .bg(to_hsla(bar_color)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .font_family(FONT_MONO)
                                                    .text_size(hermes_theme::ui_px(11.0))
                                                    .text_color(to_hsla(pct_color))
                                                    .child(format!("{:.0}%", cf.percent)),
                                            )
                                        }),
                                )
                                .when_some(tokens_pair, |d, (i, o)| {
                                    d.child(
                                        div()
                                            .id("composer-session-tokens")
                                            .font_family(FONT_MONO)
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_quaternary))
                                            .tooltip(make_tooltip(
                                                Some("Session token totals".into()),
                                                vec![format!(
                                                    "{i} input · {o} output (cumulative across turns)"
                                                )],
                                                *p,
                                            ))
                                            .child(format!(
                                                "{} in · {} out",
                                                crate::usage_page::format_token_count(i),
                                                crate::usage_page::format_token_count(o)
                                            )),
                                    )
                                })
                            }),
                    )
                    .child(if is_compacting {
                        div()
                            .id("composer-cta")
                            .flex_shrink_0()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(32.0))
                            .h(px(32.0))
                            .rounded_full()
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(to_hsla(p.stroke_brand))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                if let Some(key) = this.state.active_key().cloned()
                                    && let Some(tr) = this.state.transcripts.get_mut(&key)
                                    && let Some(c) = tr.compressing.as_mut()
                                {
                                    c.blocked_send_at = Some(std::time::Instant::now());
                                }
                                cx.notify();
                            }))
                            .child(render_smooth_spinner(
                                "composer-compress-spin",
                                13.0,
                                p.text_brand,
                            ))
                            .into_any_element()
                    } else {
                        let cta_bg = bot_accent.unwrap_or_else(|| to_hsla(p.composer_cta_fill));
                        let cta_ink = bot_accent
                            .map(contrasting_ink)
                            .unwrap_or_else(|| to_hsla(p.composer_cta_ink));
                        div()
                            .id("composer-cta")
                            .flex_shrink_0()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(32.0))
                            .h(px(32.0))
                            .rounded_full()
                            .bg(cta_bg)
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cta_ink)
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                if is_streaming {
                                    this.interrupt_active(cx);
                                } else {
                                    let text = this.composer_input.read(cx).text.clone();
                                    this.submit_text(text, cx);
                                }
                            }))
                            .child(if is_streaming { "■" } else { "↑" })
                            .into_any_element()
                    }),
            );
    if let Some(gb) = glow_border
        && view.state.prefs.smooth_animations
    {
        let pulse_id = if has_pending_approval {
            "composer-glow-approval"
        } else {
            "composer-glow-stream"
        };
        wrapper.child(composer_card.with_animation(
            pulse_id,
            Animation::new(Duration::from_millis(1400))
                .repeat_synced()
                .with_easing(gpui::pulsating_between(0.35, 0.95)),
            move |el, a| el.border_color(gpui::ColorExt::opacity(&gb, a)),
        ))
    } else {
        wrapper.child(composer_card)
    }
}

/// Floating popover for selecting Voice Chat / Live Voice mode and quick options.
pub fn render_voice_engine_menu(
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let (selected, _resolved, engines) =
        crate::voice_page::resolve_voice_chat_summary(view.state.voice_live_status.as_ref());
    let auto_speak = view.state.voice_auto_speak;

    let mut card = div()
        .id("voice-engine-menu")
        .absolute()
        .bottom(px(88.0))
        .left(px(140.0))
        .w(px(264.0))
        .p(px(6.0))
        .rounded(px(12.0))
        .bg(to_hsla(p.floating))
        .border_1()
        .border_color(to_hsla(p.stroke_floating))
        .shadow_lg()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .px(px(8.0))
                .py(px(4.0))
                .text_size(hermes_theme::ui_px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.text_tertiary))
                .child("Voice Mode"),
        );

    for &(mode_id, mode_label) in crate::voice_page::VOICE_CHAT_MODES {
        let active = selected == mode_id;
        let eng_status = engines.iter().find(|e| e.id == mode_id);
        let status_badge = match mode_id {
            "auto" | "chained" => None,
            _ => Some(if eng_status.is_some_and(|e| e.ready) {
                ("Ready", p.status_online)
            } else {
                ("Key needed", p.text_quaternary)
            }),
        };
        card = card.child(
            div()
                .id(SharedString::from(format!("voice-menu-{mode_id}")))
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(8.0))
                .when(active, |d| d.bg(to_hsla(p.surface_brand_selected)))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.select_voice_engine_mode(mode_id, cx);
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .w(px(12.0))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_brand))
                                .child(if active { "✓" } else { "" }),
                        )
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(to_hsla(if active {
                                    p.text_primary
                                } else {
                                    p.text_secondary
                                }))
                                .child(mode_label),
                        ),
                )
                .when_some(status_badge, |d, (badge_txt, badge_col)| {
                    d.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .w(px(5.0))
                                    .h(px(5.0))
                                    .rounded_full()
                                    .bg(to_hsla(badge_col)),
                            )
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(badge_col))
                                    .child(badge_txt),
                            ),
                    )
                }),
        );
    }

    card = card
        .child(
            div()
                .my(px(4.0))
                .mx(px(4.0))
                .h(px(1.0))
                .bg(to_hsla(p.stroke_divider)),
        )
        .child(
            div()
                .id("voice-menu-autospeak")
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(8.0))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _win, cx| {
                    this.toggle_auto_speak(cx);
                }))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .child("Auto-speak replies"),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(to_hsla(if auto_speak {
                            p.text_brand
                        } else {
                            p.text_quaternary
                        }))
                        .child(if auto_speak { "On" } else { "Off" }),
                ),
        )
        .child(
            div()
                .id("voice-menu-settings")
                .cursor_pointer()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(8.0))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, win, cx| {
                    this.state.voice_engine_menu_open = false;
                    this.state.settings_tab = crate::state::SettingsTab::Voice;
                    this.open_page(crate::state::ActivePage::Settings, win, cx);
                }))
                .child("Voice settings…"),
        );

    card
}

/// Floating popover for configuring Thinking mode (on/off, show in chat) and reasoning effort.
pub fn render_reasoning_menu(
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let tr = view.state.active_transcript();
    let cur_eff = tr.and_then(|t| t.reasoning_effort.as_deref());
    let cur_wire = tr.and_then(|t| t.reasoning_effort_wire.as_deref());
    let thinking_on = crate::state::is_thinking_enabled(cur_eff);
    let show_thinking = view.state.prefs.show_thinking;
    let caps = crate::state::model_reasoning_caps(
        &view.state.model_providers,
        &view.state.active_provider,
        &view.state.active_model,
    );
    let selected_level = if thinking_on {
        cur_eff
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("medium")
            .to_ascii_lowercase()
    } else {
        String::new()
    };

    let mut card = div()
        .id("reasoning-menu-card")
        .absolute()
        .bottom(px(60.0))
        .left(px(96.0))
        .w(px(236.0))
        .p(px(6.0))
        .rounded(px(10.0))
        .bg(to_hsla(p.elevated))
        .border_1()
        .border_color(to_hsla(p.stroke_floating))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            div()
                .px(px(8.0))
                .py(px(3.0))
                .text_size(hermes_theme::ui_px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.text_quaternary))
                .child("THINKING"),
        );

    if caps.can_disable {
        card = card.child(
            div()
                .id("rmenu-toggle-enabled")
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _win, cx| {
                    this.toggle_thinking_enabled(cx);
                }))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_primary))
                        .child("Thinking"),
                )
                .child(
                    div()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(999.0))
                        .bg(to_hsla(if thinking_on {
                            p.surface_brand
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(if thinking_on {
                            p.text_on_brand
                        } else {
                            p.text_tertiary
                        }))
                        .child(if thinking_on { "On" } else { "Off" }),
                ),
        );
    }

    card = card
        .child(
            div()
                .id("rmenu-toggle-show")
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _win, cx| {
                    this.toggle_show_thinking(cx);
                }))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_primary))
                        .child("Show in chat"),
                )
                .child(
                    div()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(999.0))
                        .bg(to_hsla(if show_thinking {
                            p.surface_brand_selected
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(if show_thinking {
                            p.text_brand
                        } else {
                            p.text_tertiary
                        }))
                        .child(if show_thinking { "On" } else { "Off" }),
                ),
        )
        .child(
            div()
                .my(px(4.0))
                .h(px(1.0))
                .w_full()
                .bg(to_hsla(p.stroke_divider)),
        )
        .child(
            div()
                .px(px(8.0))
                .py(px(3.0))
                .text_size(hermes_theme::ui_px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.text_quaternary))
                .child("EFFORT"),
        );

    for level in caps.levels {
        let is_selected = selected_level == level;
        let clamped_note = cur_wire
            .map(str::trim)
            .filter(|w| !w.is_empty() && is_selected && !w.eq_ignore_ascii_case(&level))
            .map(|w| format!(" (sends {})", crate::state::reasoning_long_label(w)));
        let label = format!(
            "{}{}",
            crate::state::reasoning_long_label(&level),
            clamped_note.unwrap_or_default()
        );
        let level_click = level.clone();
        card = card.child(
            div()
                .id(SharedString::from(format!("rmenu-eff-{level}")))
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(to_hsla(if is_selected {
                    p.surface_brand_selected
                } else {
                    p.elevated
                }))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.set_reasoning_effort(level_click.clone(), true, cx);
                }))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(if is_selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(to_hsla(if is_selected {
                            p.text_brand
                        } else {
                            p.text_primary
                        }))
                        .child(label),
                )
                .when(is_selected, |d| {
                    d.child(
                        div()
                            .text_size(hermes_theme::ui_px(11.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(to_hsla(p.text_brand))
                            .child("✓"),
                    )
                }),
        );
    }

    // Transparent backdrop inside `center` dismisses the popover on outside click.
    div()
        .id("reasoning-menu-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .on_click(cx.listener(|this, _, _win, cx| {
            this.state.reasoning_menu_open = false;
            cx.notify();
        }))
        .child(card)
}

/// Secondary side-by-side chat pane rendered when `state.split_session` is set.
pub fn render_split_pane(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let p = view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let Some(split_key) = view.state.split_session.clone() else {
        return div().id("split-pane-empty");
    };
    let focused = view.state.split_focused;
    let bot_label = view
        .state
        .profiles
        .iter()
        .find(|pr| pr.name == split_key.profile)
        .map(|pr| pr.display_label())
        .unwrap_or_else(|| split_key.profile.clone());
    let title = view
        .state
        .transcripts
        .get(&split_key)
        .and_then(|t| t.title.clone())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            view.state
                .sessions_by_profile
                .get(&split_key.profile)
                .and_then(|rows| rows.iter().find(|r| r.id == split_key.session_id))
                .map(|r| r.display_title().to_string())
        })
        .unwrap_or_else(|| "Split chat".to_string());
    let is_streaming = view
        .state
        .transcripts
        .get(&split_key)
        .is_some_and(|t| t.running);

    let show_ts = view.state.prefs.show_timestamps;
    let show_thinking = view.state.prefs.show_thinking;
    let chat_font_size = view.state.prefs.chat_font_size;
    let remote_images = std::rc::Rc::clone(&view.state.remote_images);
    let select_input = view.select_msg_input.clone();
    let list_state = view.split_transcript_list.clone();
    let smooth_on = view.state.prefs.smooth_animations;
    let split_scroll_anim = std::rc::Rc::clone(&view.split_transcript_scroll_anim);
    let split_tr = view.state.transcripts.get(&split_key);
    let split_remote_working = matches!(
        view.state
            .remote_session_status
            .get(&split_key.session_id)
            .map(String::as_str),
        Some("working" | "starting")
    );
    let split_live_subs = split_tr
        .map(|t| t.subagents.iter().filter(|s| s.is_live()).count())
        .unwrap_or(0);
    let split_has_streaming_tail = split_tr
        .and_then(|t| t.messages.last())
        .is_some_and(|m| m.role == MessageRole::Assistant && m.streaming);
    let split_fallback_label = if let Some(st) = split_tr
        .and_then(|t| t.status_text.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        st.to_string()
    } else if split_live_subs > 0 {
        format!(
            "Working ({split_live_subs} sub-agent{} running)…",
            if split_live_subs == 1 { "" } else { "s" }
        )
    } else {
        "Working…".to_string()
    };
    let split_compressing = split_tr
        .and_then(|t| t.compressing.as_ref())
        .map(|c| (c.phase_label(), c.progress_fraction(), c.elapsed_display()));
    let split_is_compacting = split_compressing.is_some();
    let split_show_fallback_working = !split_has_streaming_tail
        && !split_is_compacting
        && (is_streaming || split_remote_working || split_live_subs > 0);
    let view_entity = cx.entity();
    let key_for_list = split_key.clone();

    let transcript_el = list(list_state, move |idx, win, cx| {
        let (msg, is_match, copied_feedback, visible_text_len, status_text, live_subs) = {
            let v = view_entity.read(cx);
            let Some(t) = v.state.transcripts.get(&key_for_list) else {
                return div().into_any_element();
            };
            let Some(m) = t.messages.get(idx).cloned() else {
                return div().into_any_element();
            };
            let vlen = (m.streaming && v.state.prefs.smooth_animations)
                .then(|| v.stream_reveals.get(&m.id).map(|s| s.displayed_len))
                .flatten();
            (
                m,
                false,
                v.state.copied_feedback.clone(),
                vlen,
                t.status_text.clone(),
                t.subagents.iter().filter(|s| s.is_live()).count(),
            )
        };
        div()
            .w_full()
            .flex()
            .flex_row()
            .justify_center()
            .child(render_message_row(
                &msg,
                &p,
                show_ts,
                show_thinking,
                chat_font_size,
                is_match,
                false,
                copied_feedback.as_deref(),
                visible_text_len,
                status_text.as_deref(),
                live_subs,
                &remote_images,
                select_input.clone(),
                view_entity.clone(),
                win,
                cx,
            ))
            .into_any_element()
    })
    .size_full();
    let transcript_el =
        wrap_smooth_scroll(transcript_el.into_any_element(), split_scroll_anim, smooth_on);

    let input_focused = view
        .split_composer_input
        .read(cx)
        .focus_handle
        .is_focused(window);
    let input_fh = view.split_composer_input.read(cx).focus_handle.clone();

    let split_chat_wp = view.state.active_wallpaper_image.is_some()
        && view.state.prefs.wallpaper_scope == hermes_theme::WallpaperScope::ChatOnly;
    div()
        .id("split-pane-root")
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .h_full()
        .when(view.state.active_wallpaper_image.is_none(), |d| {
            d.bg(to_hsla(p.stage))
        })
        .border_t_2()
        .border_color(to_hsla(if focused {
            p.stroke_brand
        } else {
            p.stage
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _win, cx| {
                if !this.state.split_focused {
                    this.state.split_focused = true;
                    cx.notify();
                }
            }),
        )
        .when(split_chat_wp, |d| {
            d.children(crate::app_view::render_wallpaper_backdrop(view))
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .h(px(34.0))
                .px(px(10.0))
                .bg(to_hsla(p.canvas))
                .border_b_1()
                .border_color(to_hsla(p.stroke_divider))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.0))
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_brand_selected))
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_brand))
                                .child(bot_label),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_hsla(p.text_primary))
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .gap(px(4.0))
                        .child(
                            div()
                                .id("split-swap-btn")
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.state.swap_split_with_primary();
                                    this.sync_transcript_list_len();
                                    this.sync_split_transcript_list_len();
                                    cx.notify();
                                }))
                                .child("Swap"),
                        )
                        .child(
                            div()
                                .id("split-close-btn")
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_size(hermes_theme::ui_px(12.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.state.close_split_pane();
                                    cx.notify();
                                }))
                                .child("×"),
                        ),
                ),
        )
        .child(div().flex_1().w_full().overflow_hidden().child(transcript_el))
        .when(split_show_fallback_working, |d| {
            d.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .max_w(px(780.0))
                            .px(px(20.0))
                            .py(px(6.0))
                            .child(render_thinking_wave(
                                "split-working-fallback",
                                split_fallback_label,
                                p.text_brand,
                                p.text_tertiary,
                            )),
                    ),
            )
        })
        .when_some(split_compressing, |d, (phase_lbl, frac, elapsed)| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(12.0))
                    .py(px(6.0))
                    .bg(to_hsla(p.surface_machine))
                    .border_t_1()
                    .border_color(to_hsla(p.stroke_brand))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(render_smooth_spinner(
                                        "split-compress-spin",
                                        11.0,
                                        p.text_brand,
                                    ))
                                    .child(
                                        div()
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_primary))
                                            .child(format!("Compressing ({phase_lbl}) — paused")),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .child(elapsed),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(4.0))
                            .rounded(px(99.0))
                            .overflow_hidden()
                            .bg(to_hsla(p.surface_keycap))
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(frac))
                                    .rounded(px(99.0))
                                    .bg(to_hsla(p.surface_brand)),
                            ),
                    ),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(10.0))
                .border_t_1()
                .border_color(to_hsla(p.stroke_divider))
                .when(view.state.active_wallpaper_image.is_none(), |d| {
                    d.bg(to_hsla(p.stage))
                })
                .child(
                    div()
                        .id("split-composer-box")
                        .cursor_text()
                        .flex_1()
                        .min_w_0()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(8.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if input_focused {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&input_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.state.split_focused = true;
                            let h = this.split_composer_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                            cx.notify();
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.split_composer_input
                                .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(
                            &view.split_composer_input,
                            &p,
                            input_focused,
                            cx,
                        )),
                )
                .child(if split_is_compacting {
                    div()
                        .id("split-composer-cta")
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .w(px(30.0))
                        .h(px(30.0))
                        .rounded_full()
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_brand))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            if let Some(key) = this.state.split_session.clone()
                                && let Some(tr) = this.state.transcripts.get_mut(&key)
                                && let Some(c) = tr.compressing.as_mut()
                            {
                                c.blocked_send_at = Some(std::time::Instant::now());
                            }
                            cx.notify();
                        }))
                        .child(render_smooth_spinner(
                            "split-composer-compress-spin",
                            12.0,
                            p.text_brand,
                        ))
                        .into_any_element()
                } else {
                    div()
                        .id("split-composer-cta")
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .w(px(30.0))
                        .h(px(30.0))
                        .rounded_full()
                        .bg(to_hsla(p.composer_cta_fill))
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.composer_cta_ink))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            if is_streaming {
                                if let Some(key) = this.state.split_session.clone() {
                                    let generation = this
                                        .state
                                        .transcripts
                                        .get(&key)
                                        .map(|t| t.execution_generation)
                                        .unwrap_or(0);
                                    let _ = this.cmd_tx.send(
                                        crate::bridge::AppCommand::InterruptSession {
                                            profile: key.profile,
                                            session_id: key.session_id,
                                            execution_generation: generation,
                                        },
                                    );
                                }
                            } else {
                                let text = this.split_composer_input.read(cx).text.clone();
                                this.submit_split_text(text, cx);
                            }
                        }))
                        .child(if is_streaming { "■" } else { "↑" })
                        .into_any_element()
                }),
        )
}

fn text_mentions_media_path(text: &str, raw_media: &str) -> bool {
    if text.contains(raw_media) {
        return true;
    }
    let norm_raw = raw_media.replace('\\', "/");
    let norm_text = text.replace('\\', "/");
    if norm_text.contains(&norm_raw) {
        return true;
    }
    let decoded_text = crate::session_refs::decode_session_href_value(&norm_text);
    decoded_text.contains(&norm_raw)
}

fn render_session_ref_pills(
    text: &str,
    id_prefix: &str,
    p: &hermes_theme::PortalPalette,
    view_entity: &gpui::Entity<HermesAppView>,
    cx: &gpui::App,
) -> Option<AnyElement> {
    let refs = crate::session_refs::extract_session_refs(text);
    if refs.is_empty() {
        return None;
    }
    let hover = to_hsla(p.surface_hover);
    let state = &view_entity.read(cx).state;
    let mut row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .pt(px(2.0));

    for (ri, sref) in refs.into_iter().enumerate() {
        let resolved = state.resolve_session_ref(&sref);
        let ve = view_entity.clone();
        let raw_click = resolved.raw_value.clone();
        let tt_lines = vec![
            format!("Agent: {} ({})", resolved.profile_label, resolved.profile),
            format!("Session: {}", resolved.session_id),
            "Click to open conversation".to_string(),
        ];
        let tt = make_tooltip(Some(resolved.title.clone()), tt_lines, *p);
        row = row.child(
            div()
                .id(SharedString::from(format!("sref-pill-{id_prefix}-{ri}")))
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .max_w(px(360.0))
                .px(px(9.0))
                .py(px(3.0))
                .rounded(px(999.0))
                .bg(to_hsla(p.surface_brand_selected))
                .border_1()
                .border_color(to_hsla(p.stroke_brand))
                .hover(move |s| s.bg(hover))
                .tooltip_show_delay(Duration::from_millis(200))
                .tooltip(tt)
                .on_click(move |_, _win, cx| {
                    let raw = raw_click.clone();
                    ve.update(cx, |v, cx| v.open_session_ref(&raw, cx));
                })
                .child(render_icon(PortalIcon::Chat, 11.0, p.text_brand))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(hermes_theme::ui_px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(to_hsla(p.text_brand))
                        .child(resolved.title),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(hermes_theme::ui_px(10.5))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(format!("· {}", resolved.profile_label)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(hermes_theme::ui_px(10.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("↗"),
                ),
        );
    }
    Some(row.into_any_element())
}

#[allow(clippy::too_many_arguments)]
fn render_tool_row(
    tool: &crate::state::ToolCallItem,
    t_idx: usize,
    msg_id: &str,
    p: &hermes_theme::PortalPalette,
    chat_font_size: f32,
    copied_feedback: Option<&str>,
    on_copy: &crate::primitives::CopyCallback,
    on_image: &ImageClickCallback,
    remote_images: &std::collections::HashMap<String, gpui::ImageSource>,
    view_entity: &gpui::Entity<HermesAppView>,
) -> AnyElement {
    let info = crate::tool_display::describe_tool(tool);
    let hover_bg = to_hsla(p.surface_hover);
    let mid = msg_id.to_string();
    let ve = view_entity.clone();
    let toggle_id = SharedString::from(format!("tool-toggle-{msg_id}-{t_idx}"));
    let copy_key = format!("tool-{msg_id}-{t_idx}");
    let is_copied = copied_feedback == Some(copy_key.as_str());

    let glyph: AnyElement = if !tool.done {
        render_smooth_spinner(
            SharedString::from(format!("tool-spin-{msg_id}-{t_idx}")),
            11.0,
            p.text_brand,
        )
    } else if tool.error {
        div()
            .w(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .text_size(hermes_theme::ui_px(11.0))
            .font_weight(FontWeight::BOLD)
            .text_color(to_hsla(p.text_danger))
            .child("!")
            .into_any_element()
    } else {
        div()
            .w(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .text_size(hermes_theme::ui_px(10.0))
            .text_color(to_hsla(p.text_quaternary))
            .child("✓")
            .into_any_element()
    };

    let header = div()
        .id(toggle_id)
        .w_full()
        .min_w_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(6.0))
        .py(px(if tool.expanded { 6.0 } else { 3.0 }))
        .when(info.has_details, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_, _, cx| {
                    let mid = mid.clone();
                    ve.update(cx, |v, cx| {
                        v.toggle_tool(&mid, t_idx, cx);
                    });
                })
        })
        .when(!tool.expanded, |d| d.rounded(px(6.0)))
        .when(tool.expanded, |d| {
            d.px(px(10.0))
                .border_b_1()
                .border_color(to_hsla(p.stroke_hairline))
        })
        .child(div().flex_shrink_0().flex().items_center().child(glyph))
        .child(
            div()
                .flex_shrink_0()
                .text_size(hermes_theme::ui_px(TYPE_META))
                .font_weight(if !tool.done {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(to_hsla(if tool.error {
                    p.text_danger
                } else if !tool.done {
                    p.text_primary
                } else {
                    p.text_secondary
                }))
                .child(info.verb),
        )
        .when_some(info.target, |d, target| {
            d.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(FONT_MONO)
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(p.text_tertiary))
                    .child(target),
            )
        })
        .when_some(info.device_badge, |d, badge| {
            d.child(
                div()
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(999.0))
                    .bg(to_hsla(p.surface_keycap))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .text_size(hermes_theme::ui_px(10.0))
                    .text_color(to_hsla(p.text_secondary))
                    .child(badge),
            )
        })
        .when(tool.expanded, |d| {
            d.when_some(info.copy_text.clone(), |d, copy_payload| {
                let on_copy = on_copy.clone();
                let copy_key = copy_key.clone();
                d.child(
                    div()
                        .id(SharedString::from(format!("tool-copy-{msg_id}-{t_idx}")))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_size(hermes_theme::ui_px(10.0))
                        .text_color(to_hsla(if is_copied {
                            p.text_brand
                        } else {
                            p.text_tertiary
                        }))
                        .hover(move |s| s.bg(hover_bg))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                copy_payload.clone(),
                            ));
                            on_copy(copy_key.clone(), cx);
                        })
                        .child(if is_copied { "Copied ✓" } else { "Copy" }),
                )
            })
        })
        .when_some(info.duration_label, |d, dur| {
            d.child(
                div()
                    .flex_shrink_0()
                    .font_family(FONT_MONO)
                    .text_size(hermes_theme::ui_px(10.0))
                    .text_color(to_hsla(p.text_quaternary))
                    .child(dur),
            )
        })
        .when_some(tool.risk_warning.as_ref(), |d, warn| {
            d.child(
                div()
                    .flex_shrink_0()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(to_hsla(p.danger_tint))
                    .text_size(hermes_theme::ui_px(10.0))
                    .text_color(to_hsla(p.text_danger))
                    .child(format!("⚠ {warn}")),
            )
        })
        .when(!tool.expanded && tool.image_path.as_deref().is_some_and(|s| !s.trim().is_empty()), |d| {
            d.child(
                div()
                    .flex_shrink_0()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(to_hsla(p.surface_keycap))
                    .font_family(FONT_MONO)
                    .text_size(hermes_theme::ui_px(10.0))
                    .text_color(to_hsla(p.text_tertiary))
                    .child("image"),
            )
        })
        .when(info.has_details, |d| {
            d.child(render_animated_chevron(
                SharedString::from(format!("tool-chev-{msg_id}-{t_idx}")),
                tool.expanded,
                10.0,
                p.text_quaternary,
            ))
        });

    if !tool.expanded {
        if !tool.done {
            return header
                .with_animation(
                    SharedString::from(format!("tool-pulse-{msg_id}-{t_idx}")),
                    Animation::new(Duration::from_millis(1100))
                        .repeat_synced()
                        .with_easing(gpui::pulsating_between(0.7, 1.0)),
                    |el, a| el.opacity(a),
                )
                .into_any_element();
        }
        if tool.is_fresh(Duration::from_millis(650)) {
            return header
                .with_animation(
                    SharedString::from(format!("tool-enter-{msg_id}-{t_idx}")),
                    Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
                    |el, d| el.opacity(d).mt(px(4.0 * (1.0 - d))),
                )
                .into_any_element();
        }
        return header.into_any_element();
    }

    let mono_sz = px((chat_font_size - 3.0).max(10.0));
    let mut drawer_body = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .w_full()
        .min_w_0()
        .px(px(10.0))
        .py(px(8.0));

    if let Some(args) = info.formatted_args {
        drawer_body = drawer_body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .w_full()
                .min_w_0()
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(to_hsla(p.text_tertiary))
                        .child("ARGUMENTS"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("tool-args-{msg_id}-{t_idx}")))
                        .w_full()
                        .min_w_0()
                        .max_h(px(180.0))
                        .overflow_y_scroll()
                        .font_family(FONT_MONO)
                        .text_size(mono_sz)
                        .text_color(to_hsla(p.text_secondary))
                        .child(args),
                ),
        );
    }

    if let Some(raw_img) = tool
        .image_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let resolved = resolve_image_source(raw_img).or_else(|| {
            remote_images
                .get(raw_img)
                .cloned()
                .map(|src| (src, None, raw_img.to_string()))
        });
        if let Some((src, local_path, label)) = resolved {
            let remote_url = local_path.is_none().then(|| raw_img.to_string());
            drawer_body = drawer_body.child(
                div()
                    .w_full()
                    .max_w(px(288.0))
                    .child(render_image_card(
                        src,
                        label,
                        local_path,
                        remote_url,
                        p,
                        format!("tool-img-{msg_id}-{t_idx}"),
                        Some(on_image.clone()),
                    )),
            );
        }
    }

    if let Some(res) = tool
        .result_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let res_lower = res.to_ascii_lowercase();
        let show_enable_device = tool.error
            && (res_lower.contains("execution on this computer")
                || res_lower.contains("user's computer is not connected"));
        let ve_dev = view_entity.clone();
        drawer_body = drawer_body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .w_full()
                .min_w_0()
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(to_hsla(if tool.error {
                            p.text_danger
                        } else {
                            p.text_tertiary
                        }))
                        .child(if tool.error { "ERROR" } else { "OUTPUT" }),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("tool-out-{msg_id}-{t_idx}")))
                        .w_full()
                        .min_w_0()
                        .max_h(px(220.0))
                        .overflow_y_scroll()
                        .font_family(FONT_MONO)
                        .text_size(mono_sz)
                        .text_color(to_hsla(if tool.error {
                            p.text_danger
                        } else {
                            p.text_secondary
                        }))
                        .child(res.to_string()),
                )
                .when(show_enable_device, |col| {
                    col.child(
                        div().pt(px(4.0)).child(
                            div()
                                .id(SharedString::from(format!(
                                    "tool-enable-device-{msg_id}-{t_idx}"
                                )))
                                .cursor_pointer()
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(move |_, _, cx| {
                                    ve_dev.update(cx, |v, cx| {
                                        v.state.prefs.device_bridge_mode =
                                            hermes_host::DeviceBridgeDefaultMode::Ask;
                                        v.state.prefs.save();
                                        v.sync_device_bridge_config();
                                        cx.notify();
                                    });
                                })
                                .child("Enable Execution on this computer (Ask)"),
                        ),
                    )
                }),
        );
    }

    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .rounded(px(6.0))
        .bg(to_hsla(p.surface_machine))
        .border_1()
        .border_color(to_hsla(if tool.error {
            p.status_error
        } else {
            p.stroke_hairline
        }))
        .child(header)
        .child(drawer_body.with_animation(
            SharedString::from(format!("tool-expand-{msg_id}-{t_idx}")),
            Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
            |el, d| el.opacity(d).mt(px(3.0 * (1.0 - d))),
        ))
        .into_any_element()
}

pub(crate) fn format_reasoning_display(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for tag in ["think", "thinking", "reasoning", "thought"] {
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        if s.len() >= open.len() + close.len()
            && s.get(..open.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(&open))
            && s.get(s.len() - close.len()..)
                .is_some_and(|p| p.eq_ignore_ascii_case(&close))
        {
            s = s[open.len()..s.len() - close.len()].trim().to_string();
            break;
        }
    }
    // Split glued OpenAI summary parts ("**One****Two**" -> "**One**\n\n**Two**").
    let separated = s.replace("****", "**\n\n**");
    separated.trim_start().to_string()
}

pub(crate) fn extract_thought_heading(reasoning: &str) -> Option<String> {
    let first = reasoning.lines().map(str::trim).find(|l| !l.is_empty())?;
    let raw_title = if let Some(rest) = first.strip_prefix("**") {
        let end = rest.find("**")?;
        rest[..end].trim()
    } else {
        first
            .strip_prefix("### ")
            .or_else(|| first.strip_prefix("## "))
            .or_else(|| first.strip_prefix("# "))?
            .trim()
    };
    if raw_title.is_empty() {
        return None;
    }
    let truncated: String = raw_title.chars().take(72).collect();
    if raw_title.chars().count() > 72 {
        Some(format!("{truncated}…"))
    } else {
        Some(truncated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_at_token_detects_trailing_ref() {
        assert_eq!(active_at_token("@main"), Some((0, "main")));
        assert_eq!(active_at_token("look at @src/lib"), Some((8, "src/lib")));
        assert_eq!(active_at_token("email@example.com"), None);
        assert_eq!(active_at_token("@file:a.rs next"), None);
        assert_eq!(active_at_token("plain text"), None);
    }

    #[test]
    fn summarize_delegate_tool_extracts_goal_and_status() {
        let out = summarize_delegate_tool(
            Some(r#"{"goal":"Map the\n  rust client"}"#),
            Some(r#"{"status":"completed"}"#),
        );
        assert_eq!(
            out,
            Some(("Map the rust client".to_string(), Some("completed".to_string())))
        );
        assert_eq!(summarize_delegate_tool(Some("{}"), None), None);
    }

    #[test]
    fn format_reasoning_display_handles_multibyte_utf8_boundaries() {
        let mid = "0123456789’trailing text that is long enough";
        assert_eq!(format_reasoning_display(mid), mid);

        let tail = "012345678901234567890123456789’tail";
        assert_eq!(format_reasoning_display(tail), tail);

        assert_eq!(
            format_reasoning_display("<Reasoning>  hello world  </REASONING>"),
            "hello world"
        );
    }

    #[test]
    fn format_reasoning_display_and_extract_thought_heading() {
        assert_eq!(
            format_reasoning_display("<think>**One****Two**</think>"),
            "**One**\n\n**Two**"
        );
        assert_eq!(
            extract_thought_heading("**Locating design context**\nMore text"),
            Some("Locating design context".to_string())
        );
        assert_eq!(
            extract_thought_heading("## Inspecting repo"),
            Some("Inspecting repo".to_string())
        );
        assert_eq!(extract_thought_heading("Plain prose thought"), None);
    }
}
