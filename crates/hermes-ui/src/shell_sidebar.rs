use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px, rgb};
use hermes_theme::{
    AGENT_COLLAPSE_GUTTER, AGENT_TILE_SIZE, INDENT_GUIDE_X, MACHINE_RADIUS, SIDEBAR_WIDTH,
    TITLE_ALIGN_X, TYPE_BODY, TYPE_META, to_hsla,
};

use crate::app_view::HermesAppView;
use crate::primitives::{PortalIcon, render_icon, render_smooth_spinner};
use crate::state::{AttentionLevel, ConnectionBanner};

fn attention_dot_color(level: AttentionLevel, p: &hermes_theme::PortalPalette) -> Option<gpui::Rgba> {
    match level {
        AttentionLevel::Approval => Some(p.status_attention),
        AttentionLevel::Input => Some(p.status_pending),
        AttentionLevel::Failure => Some(p.status_error),
        AttentionLevel::Running => Some(p.text_brand),
        AttentionLevel::Unread => Some(p.status_online),
        AttentionLevel::None => None,
    }
}

pub(crate) fn parse_hex_color(s: &str) -> Option<gpui::Rgba> {
    let hex = s.trim().strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().map(rgb)
}

pub(crate) fn agent_tile_color(name: &str) -> gpui::Rgba {
    const PALETTE: &[u32] = &[
        0x2a4bf0, 0x6d28d9, 0xb0124f, 0x0f766e, 0xa33f00, 0x1d4ed8, 0x047857,
    ];
    let hash = name.bytes().fold(0usize, |acc, b| acc.wrapping_add(b as usize));
    rgb(PALETTE[hash % PALETTE.len()])
}

pub(crate) fn group_branch_sessions(
    rows: &[hermes_protocol::SessionListRow],
    pinned: &std::collections::HashSet<String>,
) -> Vec<(hermes_protocol::SessionListRow, Vec<hermes_protocol::SessionListRow>)> {
    use std::collections::{HashMap, HashSet};
    let by_id: HashMap<&str, usize> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| (r.id.as_str(), i))
        .collect();

    let mut root_of: Vec<usize> = (0..rows.len()).collect();
    for (i, slot) in root_of.iter_mut().enumerate() {
        let mut cur = i;
        let mut visited = HashSet::new();
        visited.insert(cur);
        for _ in 0..16 {
            let Some(pid) = rows[cur].parent_session_id.as_deref().map(str::trim) else {
                break;
            };
            if pid.is_empty() {
                break;
            }
            let Some(&parent_idx) = by_id.get(pid) else {
                break;
            };
            if !visited.insert(parent_idx) {
                break;
            }
            cur = parent_idx;
        }
        *slot = cur;
    }

    let mut children_map: HashMap<usize, Vec<hermes_protocol::SessionListRow>> = HashMap::new();
    let mut parents: Vec<(usize, hermes_protocol::SessionListRow)> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        if root_of[i] == i {
            parents.push((i, row.clone()));
        } else {
            children_map.entry(root_of[i]).or_default().push(row.clone());
        }
    }

    parents.sort_by(|(_, a), (_, b)| {
        let ap = pinned.contains(&a.id);
        let bp = pinned.contains(&b.id);
        bp.cmp(&ap)
            .then_with(|| b.recency_secs().total_cmp(&a.recency_secs()))
    });

    parents
        .into_iter()
        .map(|(idx, p)| {
            let kids = children_map.remove(&idx).unwrap_or_default();
            (p, kids)
        })
        .collect()
}

pub(crate) fn render_bot_avatar(
    avatar: Option<&gpui::ImageSource>,
    label: &str,
    tile_color: gpui::Rgba,
    size_px: f32,
    radius_px: f32,
) -> gpui::Div {
    if let Some(src) = avatar {
        div()
            .flex_shrink_0()
            .w(px(size_px))
            .h(px(size_px))
            .rounded(px(radius_px))
            .overflow_hidden()
            .bg(to_hsla(tile_color))
            .child(
                gpui::img(src.clone())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover),
            )
    } else {
        let initial = label
            .chars()
            .next()
            .unwrap_or('H')
            .to_ascii_uppercase()
            .to_string();
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .w(px(size_px))
            .h(px(size_px))
            .rounded(px(radius_px))
            .bg(to_hsla(tile_color))
            .text_size(hermes_theme::ui_px((size_px * 0.55).max(9.0)))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(to_hsla(rgb(0xf2f2f2)))
            .child(initial)
    }
}

pub fn render_sidebar(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let density = view.state.prefs.sidebar_style;
    let hover = to_hsla(p.surface_hover);
    let query = view.state.sidebar_filter.trim().to_ascii_lowercase();
    let active_sid = view.state.active_session_id().map(ToString::to_string);
    let search_focused = view.search_input.read(cx).focus_handle.is_focused(window);

    let mut visible_profiles = Vec::new();
    let mut hidden_profiles = Vec::new();
    for prof in &view.state.profiles {
        if view.state.hidden_set.contains(&prof.name) {
            hidden_profiles.push(prof.clone());
        } else {
            visible_profiles.push(prof.clone());
        }
    }

    let mut machine_body = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .w_full()
        .px(px(6.0))
        .py(px(6.0));
    if !view.state.machine_collapsed {
        for prof in visible_profiles {
            let pname = prof.name.clone();
            let pname_toggle = pname.clone();
            let pname_open = pname.clone();
            let pname_new = pname.clone();
            let pname_edit = pname.clone();
            let pname_hide = pname.clone();
            let collapsed = view.state.collapsed_set.contains(&pname);
            let is_active_profile = view.state.active_profile == pname;
            let sessions: Vec<_> = view
                .state
                .sessions_by_profile
                .get(&pname)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|s| {
                    !s.is_hidden_from_sidebar()
                        && !s
                            .profile
                            .as_deref()
                            .is_some_and(|rp| !rp.trim().is_empty() && rp.trim() != pname)
                })
                .collect();
            let filtered: Vec<_> = if query.is_empty() {
                sessions
            } else {
                sessions
                    .into_iter()
                    .filter(|s| s.display_title().to_ascii_lowercase().contains(&query))
                    .collect()
            };
            let display_label = prof.display_label();
            if !query.is_empty()
                && filtered.is_empty()
                && !display_label.to_ascii_lowercase().contains(&query)
            {
                continue;
            }
            let effective_collapsed = if query.is_empty() { collapsed } else { false };
            let agent_level = view.state.agent_attention(&pname);
            let agent_attn = attention_dot_color(agent_level, p);
            let tile_color = prof
                .bot_meta_color()
                .and_then(parse_hex_color)
                .unwrap_or_else(|| agent_tile_color(&pname));
            let avatar = view.state.profile_avatars.get(&pname);
            let avatar_size = match density {
                hermes_theme::SidebarStyle::Cards => AGENT_TILE_SIZE,
                hermes_theme::SidebarStyle::Slim => 24.0,
                hermes_theme::SidebarStyle::Rows => 20.0,
            };

            let mut agent_row = div()
                .flex()
                .flex_row()
                .items_center()
                .w_full()
                .min_h(px(density.agent_row_height()))
                .px(px(8.0))
                .rounded(px(9.0))
                .bg(to_hsla(if is_active_profile {
                    p.surface_brand_selected
                } else {
                    p.elevated
                }))
                .border_1()
                .border_color(to_hsla(if is_active_profile {
                    p.stroke_brand
                } else {
                    p.stroke_hairline
                }))
                .hover(move |s| s.bg(hover))
                // 16px leading collapse chevron gutter.
                .child(
                    div()
                        .id(SharedString::from(format!("agent-col-{pname}")))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(AGENT_COLLAPSE_GUTTER))
                        .h(px(24.0))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.state.toggle_agent_collapsed(&pname_toggle);
                            cx.notify();
                        }))
                        .child(render_icon(
                            if collapsed {
                                PortalIcon::ChevronRight
                            } else {
                                PortalIcon::ChevronDown
                            },
                            12.0,
                            p.text_quaternary,
                        )),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("agent-open-{pname}")))
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.open_profile(&pname_open, cx);
                        }))
                        .child(
                            render_bot_avatar(
                                avatar,
                                &display_label,
                                tile_color,
                                avatar_size,
                                999.0,
                            )
                            .ml(px(4.0)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pl(px(8.0))
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .font_weight(if is_active_profile {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(to_hsla(p.text_primary))
                                .truncate()
                                .child(display_label),
                        ),
                );

            if agent_level == AttentionLevel::Running {
                agent_row = agent_row.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .mr(px(6.0))
                        .child(render_smooth_spinner(
                            SharedString::from(format!("agent-spin-{pname}")),
                            12.0,
                            p.text_brand,
                        )),
                );
            } else if let Some(dot) = agent_attn {
                agent_row = agent_row.child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .mr(px(6.0))
                        .rounded_full()
                        .bg(to_hsla(dot)),
                );
            }

            if density.show_inline_count() && !filtered.is_empty() {
                agent_row = agent_row.child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_quaternary))
                        .mr(px(4.0))
                        .child(filtered.len().to_string()),
                );
            }

            agent_row = agent_row
                .child(
                    div()
                        .id(SharedString::from(format!("agent-edit-{pname}")))
                        .cursor_pointer()
                        .px(px(4.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_quaternary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, win, cx| {
                            this.state.editing_profile = Some(pname_edit.clone());
                            this.open_page(crate::state::ActivePage::Agents, win, cx);
                        }))
                        .child("⚙"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("agent-new-{pname}")))
                        .cursor_pointer()
                        .px(px(5.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_size(hermes_theme::ui_px(13.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.create_session(&pname_new, cx);
                        }))
                        .child("+"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("agent-hide-{pname}")))
                        .cursor_pointer()
                        .px(px(4.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_quaternary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.state.toggle_agent_hidden(&pname_hide);
                            cx.notify();
                        }))
                        .child("×"),
                );

            let mut group = div().flex().flex_col().w_full().child(agent_row);

            if !effective_collapsed && !filtered.is_empty() {
                let clusters = group_branch_sessions(&filtered, &view.state.pinned_set);
                let flat_rows: Vec<(hermes_protocol::SessionListRow, bool)> = clusters
                    .into_iter()
                    .flat_map(|(parent, kids)| {
                        std::iter::once((parent, false))
                            .chain(kids.into_iter().map(|k| (k, true)))
                    })
                    .collect();
                for (row, is_branch) in flat_rows {
                    let sid = row.id.clone();
                    let sid_click = sid.clone();
                    let sid_del = sid.clone();
                    let sid_ctx = sid.clone();
                    let sid_ren = sid.clone();
                    let sid_pop = sid.clone();
                    let sid_pin = sid.clone();
                    let sid_menu_arch = sid.clone();
                    let sid_menu_del = sid.clone();
                    let is_pinned = view.state.pinned_set.contains(&sid);
                    let p_click = pname.clone();
                    let p_del = pname.clone();
                    let p_ctx = pname.clone();
                    let p_ren = pname.clone();
                    let p_pop = pname.clone();
                    let p_menu_arch = pname.clone();
                    let p_menu_del = pname.clone();
                    let is_active = active_sid.as_deref() == Some(sid.as_str());
                    let s_level = view.state.session_row_attention(&pname, &row);
                    let s_attn = attention_dot_color(s_level, p);
                    let live_subs = view.state.active_subagent_count(&pname, &sid);
                    let raw_title = row.display_title().to_string();
                    let title = if is_branch {
                        format!("↳ {raw_title}")
                    } else if is_pinned {
                        format!("★ {raw_title}")
                    } else {
                        raw_title.clone()
                    };
                    let title_ren = raw_title;
                    let is_renaming = view
                        .state
                        .renaming_session
                        .as_ref()
                        .is_some_and(|(rp, rs)| rp == &pname && rs == &sid);
                    let menu_open = view
                        .state
                        .context_menu_session
                        .as_ref()
                        .is_some_and(|(mp, ms)| mp == &pname && ms == &sid);

                    if is_renaming {
                        let ren_focused =
                            view.rename_input.read(cx).focus_handle.is_focused(window);
                        let ren_fh = view.rename_input.read(cx).focus_handle.clone();
                        let rename_row = div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .w_full()
                            .pl(px(TITLE_ALIGN_X))
                            .pr(px(6.0))
                            .py(px(2.0))
                            .child(
                                div()
                                    .id(SharedString::from(format!("sess-ren-in-{pname}-{sid}")))
                                    .cursor_text()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .border_1()
                                    .border_color(to_hsla(if ren_focused {
                                        p.stroke_brand
                                    } else {
                                        p.stroke_field
                                    }))
                                    .track_focus(&ren_fh)
                                    .on_key_down(cx.listener(
                                        |this, ev: &gpui::KeyDownEvent, win, cx| {
                                            match ev.keystroke.key.as_str() {
                                                "enter" => {
                                                    cx.stop_propagation();
                                                    this.commit_rename_session(cx);
                                                    let fh = this
                                                        .composer_input
                                                        .read(cx)
                                                        .focus_handle
                                                        .clone();
                                                    win.focus(&fh, cx);
                                                }
                                                "escape" => {
                                                    cx.stop_propagation();
                                                    this.cancel_rename_session(cx);
                                                    let fh = this
                                                        .composer_input
                                                        .read(cx)
                                                        .focus_handle
                                                        .clone();
                                                    win.focus(&fh, cx);
                                                }
                                                _ => {
                                                    this.rename_input.update(cx, |inp, cx| {
                                                        inp.handle_key_down(ev, win, cx);
                                                    });
                                                }
                                            }
                                        },
                                    ))
                                    .child(crate::primitives::TextInput::interactive_box(
                                        &view.rename_input,
                                        p,
                                        ren_focused,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("sess-ren-ok-{pname}-{sid}")))
                                    .cursor_pointer()
                                    .px(px(5.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_brand))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_on_brand))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        this.commit_rename_session(cx);
                                    }))
                                    .child("Save"),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("sess-ren-x-{pname}-{sid}")))
                                    .cursor_pointer()
                                    .px(px(4.0))
                                    .py(px(2.0))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        this.cancel_rename_session(cx);
                                    }))
                                    .child("×"),
                            );
                        group = group.child(rename_row);
                        continue;
                    }

                    let mut srow = div()
                        .id(SharedString::from(format!("sess-{pname}-{sid}")))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .relative()
                        .flex()
                        .flex_row()
                        .items_center()
                        .mx(px(4.0))
                        .my(px(2.0))
                        .min_h(px(density.session_row_height()))
                        .pr(px(8.0))
                        .rounded(px(6.0))
                        .when(is_active, |d| {
                            d.bg(to_hsla(p.surface_brand_selected))
                                .border_1()
                                .border_color(to_hsla(p.stroke_brand))
                        })
                        .hover(move |s| s.bg(hover))
                        .on_mouse_down(
                            gpui::MouseButton::Right,
                            cx.listener(move |this, _ev: &gpui::MouseDownEvent, _win, cx| {
                                cx.stop_propagation();
                                let cur = (p_ctx.clone(), sid_ctx.clone());
                                if this.state.context_menu_session.as_ref() == Some(&cur) {
                                    this.state.context_menu_session = None;
                                } else {
                                    this.state.renaming_session = None;
                                    this.state.context_menu_session = Some(cur);
                                }
                                cx.notify();
                            }),
                        )
                        // 1px 20% indent guide at 36px from machine card edge.
                        .child(
                            div()
                                .absolute()
                                .left(px(INDENT_GUIDE_X))
                                .top(px(0.0))
                                .bottom(px(0.0))
                                .w(px(1.0))
                                .bg(to_hsla(p.indent_guide)),
                        )
                        // Leading status mark in gutter between indent guide (28px) and title (46px).
                        .when(s_level == AttentionLevel::Running, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .left(px(INDENT_GUIDE_X + 3.5))
                                    .top(px(0.0))
                                    .bottom(px(0.0))
                                    .flex()
                                    .items_center()
                                    .child(render_smooth_spinner(
                                        SharedString::from(format!("sess-spin-{sid}")),
                                        11.0,
                                        p.text_brand,
                                    )),
                            )
                        })
                        .when(
                            s_level != AttentionLevel::Running && s_attn.is_some(),
                            |d| {
                                let dot = s_attn.unwrap_or(p.text_brand);
                                d.child(
                                    div()
                                        .absolute()
                                        .left(px(INDENT_GUIDE_X + 6.0))
                                        .top(px(0.0))
                                        .bottom(px(0.0))
                                        .flex()
                                        .items_center()
                                        .child(
                                            div()
                                                .w(px(6.0))
                                                .h(px(6.0))
                                                .rounded_full()
                                                .bg(to_hsla(dot)),
                                        ),
                                )
                            },
                        )
                        // Titles sit clear of the gutter mark so dots and spinners never touch text.
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pl(px(TITLE_ALIGN_X + 4.0))
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .text_color(to_hsla(if is_active {
                                    p.text_primary
                                } else {
                                    p.text_secondary
                                }))
                                .font_weight(if is_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .truncate()
                                .child(title),
                        );
                    if live_subs > 0 {
                        srow = srow.child(
                            div()
                                .flex_shrink_0()
                                .mr(px(4.0))
                                .px(px(4.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_brand_selected))
                                .font_family(hermes_theme::FONT_MONO)
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_brand))
                                .child(format!("⚡{live_subs}")),
                        );
                    } else if s_level == AttentionLevel::Running {
                        let status_lbl = if view.state.is_session_compacting(&pname, &sid) {
                            "Compacting"
                        } else {
                            "Working"
                        };
                        srow = srow.child(
                            div()
                                .flex_shrink_0()
                                .mr(px(4.0))
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_brand))
                                .child(status_lbl),
                        );
                    }
                    let is_confirm_del = view
                        .state
                        .confirm_delete_session
                        .as_ref()
                        .is_some_and(|(dp, ds)| dp == &pname && ds == &sid);
                    srow = srow
                        .child(if is_confirm_del {
                            let p_cdel = p_del.clone();
                            let sid_cdel = sid_del.clone();
                            div()
                                .id(SharedString::from(format!("sess-cdel-{pname}-{sid}")))
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.danger_tint))
                                .text_size(hermes_theme::ui_px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.text_danger))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    cx.stop_propagation();
                                    this.state.confirm_delete_session = None;
                                    this.delete_session(&p_cdel, &sid_cdel, cx);
                                }))
                                .child("Delete?")
                        } else {
                            let p_ask = p_del.clone();
                            let sid_ask = sid_del.clone();
                            div()
                                .id(SharedString::from(format!("sess-del-{pname}-{sid}")))
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px(px(3.0))
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_quaternary))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    cx.stop_propagation();
                                    this.state.context_menu_session = None;
                                    this.state.confirm_delete_session =
                                        Some((p_ask.clone(), sid_ask.clone()));
                                    cx.notify();
                                }))
                                .child("×")
                        })
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.state.context_menu_session = None;
                            this.state.confirm_delete_session = None;
                            this.resume_session(&p_click, &sid_click, cx);
                        }));
                    group = group.child(srow);

                    if menu_open {
                        group = group.child(
                            div()
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap(px(4.0))
                                .ml(px(TITLE_ALIGN_X))
                                .mr(px(8.0))
                                .mb(px(3.0))
                                .px(px(6.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(to_hsla(p.floating))
                                .border_1()
                                .border_color(to_hsla(p.stroke_floating))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("ctx-ren-{pname}-{sid}")))
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_primary))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(move |this, _, win, cx| {
                                            this.begin_rename_session(
                                                p_ren.clone(),
                                                sid_ren.clone(),
                                                title_ren.clone(),
                                                win,
                                                cx,
                                            );
                                        }))
                                        .child("Rename"),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("ctx-spl-{pname}-{sid}")))
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_secondary))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener({
                                            let p_spl = p_pop.clone();
                                            let sid_spl = sid_pop.clone();
                                            move |this, _, _win, cx| {
                                                this.state.context_menu_session = None;
                                                this.open_in_split(&p_spl, &sid_spl, cx);
                                            }
                                        }))
                                        .child("Split"),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("ctx-pop-{pname}-{sid}")))
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_secondary))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.state.context_menu_session = None;
                                            let _ = this.cmd_tx.send(
                                                crate::bridge::AppCommand::PopOutSession {
                                                    profile: p_pop.clone(),
                                                    session_id: sid_pop.clone(),
                                                },
                                            );
                                            cx.notify();
                                        }))
                                        .child("Pop out"),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("ctx-pin-{pname}-{sid}")))
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(if is_pinned {
                                            p.text_brand
                                        } else {
                                            p.text_secondary
                                        }))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.state.context_menu_session = None;
                                            this.state.toggle_pin_session(&sid_pin);
                                            cx.notify();
                                        }))
                                        .child(if is_pinned { "Unpin" } else { "Pin" }),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("ctx-arc-{pname}-{sid}")))
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_secondary))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.state.context_menu_session = None;
                                            this.archive_session(&p_menu_arch, &sid_menu_arch, cx);
                                        }))
                                        .child("Archive"),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("ctx-del-{pname}-{sid}")))
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_danger))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.state.context_menu_session = None;
                                            this.delete_session(&p_menu_del, &sid_menu_del, cx);
                                        }))
                                        .child("Delete"),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("ctx-x-{pname}-{sid}")))
                                        .cursor_pointer()
                                        .px(px(4.0))
                                        .py(px(2.0))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_quaternary))
                                        .on_click(cx.listener(|this, _, _win, cx| {
                                            this.state.context_menu_session = None;
                                            cx.notify();
                                        }))
                                        .child("×"),
                                ),
                        );
                    }
                }
            }
            machine_body = machine_body.child(group);
        }
    }

    let show_status_word = matches!(density, hermes_theme::SidebarStyle::Cards)
        || !matches!(view.state.connection, ConnectionBanner::Connected);
    let machine_status = match &view.state.connection {
        ConnectionBanner::Connected => ("Connected", p.status_online),
        ConnectionBanner::Connecting | ConnectionBanner::Booting => ("Connecting", p.status_pending),
        ConnectionBanner::Reconnecting { .. } => ("Reconnecting", p.status_pending),
        ConnectionBanner::Degraded(_) | ConnectionBanner::Exhausted(_) => ("Offline", p.status_error),
    };

    let machine_header = div()
        .id("machine-header")
        .cursor_pointer()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w_full()
        .min_h(px(density.machine_header_height()))
        .px(px(10.0))
        .bg(to_hsla(p.surface_machine_header))
        .rounded_t(px(MACHINE_RADIUS))
        .when(view.state.machine_collapsed, |d| {
            d.rounded_b(px(MACHINE_RADIUS))
        })
        .on_click(cx.listener(|this, _, _win, cx| {
            this.state.machine_collapsed = !this.state.machine_collapsed;
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(render_icon(
                    if view.state.machine_collapsed {
                        PortalIcon::ChevronRight
                    } else {
                        PortalIcon::ChevronDown
                    },
                    12.0,
                    p.text_quaternary,
                ))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_primary))
                        .child(view.state.machine_label.clone()),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(to_hsla(machine_status.1)),
                )
                .when(show_status_word, |d| {
                    d.child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(machine_status.1))
                            .child(machine_status.0),
                    )
                }),
        );

    let machine_card = div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(px(MACHINE_RADIUS))
        .bg(to_hsla(p.surface_machine))
        .overflow_hidden()
        .child(machine_header)
        .when(!view.state.machine_collapsed, |d| d.child(machine_body));

    // Pinned Hidden Agents disclosure OUTSIDE main scroll viewport (DESIGN.md invariant).
    let hidden_count = hidden_profiles.len();
    let hidden_footer = div()
        .flex()
        .flex_col()
        .w_full()
        .border_t_1()
        .border_color(to_hsla(p.stroke_divider))
        .px(px(10.0))
        .py(px(8.0))
        .when(hidden_count > 0, |d| {
            d.child(
                div()
                    .id("hidden-agents-toggle")
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .py(px(4.0))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .on_click(cx.listener(|this, _, _win, cx| {
                        this.state.prefs.hidden_agents_expanded =
                            !this.state.prefs.hidden_agents_expanded;
                        this.state.prefs.save();
                        cx.notify();
                    }))
                    .child(format!("Hidden agents ({hidden_count})"))
                    .child(render_icon(
                        if view.state.prefs.hidden_agents_expanded {
                            PortalIcon::ChevronDown
                        } else {
                            PortalIcon::ChevronRight
                        },
                        12.0,
                        p.text_quaternary,
                    )),
            )
            .when(view.state.prefs.hidden_agents_expanded, |list| {
                let mut rows = div()
                    .id("hidden-agents-scroll")
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .max_h(px(120.0))
                    .overflow_y_scroll();
                for hp in hidden_profiles {
                    let hname = hp.name.clone();
                    let hlabel = hp.display_label();
                    let hcolor = hp
                        .bot_meta_color()
                        .and_then(parse_hex_color)
                        .unwrap_or_else(|| agent_tile_color(&hname));
                    let havatar = view.state.profile_avatars.get(&hname);
                    rows = rows.child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px(px(6.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(render_bot_avatar(havatar, &hlabel, hcolor, 16.0, 3.0))
                                    .child(
                                        div()
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .text_color(to_hsla(p.text_secondary))
                                            .child(hlabel),
                                    ),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("show-agent-{hname}")))
                                    .cursor_pointer()
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_brand))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        this.state.toggle_agent_hidden(&hname);
                                        cx.notify();
                                    }))
                                    .child("Show"),
                            ),
                    );
                }
                list.child(rows)
            })
        })
        .child(
            // Quick density cycler in footer.
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .pt(px(4.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_quaternary))
                        .child("Density"),
                )
                .child(
                    div()
                        .id("sidebar-archived-toggle")
                        .cursor_pointer()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(if view.state.show_archived_sidebar {
                            p.surface_brand_selected
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(if view.state.show_archived_sidebar {
                            p.text_brand
                        } else {
                            p.text_tertiary
                        }))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.show_archived_sidebar = !this.state.show_archived_sidebar;
                            if this.state.show_archived_sidebar {
                                let _ = this.cmd_tx.send(
                                    crate::bridge::AppCommand::FetchArchivedSessions {
                                        profile: this.state.active_profile.clone(),
                                    },
                                );
                            }
                            cx.notify();
                        }))
                        .child("Archived"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(4.0))
                        .children(hermes_theme::SidebarStyle::ALL.iter().map(|&st| {
                            let active = view.state.prefs.sidebar_style == st;
                            let lbl = match st {
                                hermes_theme::SidebarStyle::Cards => "Cards",
                                hermes_theme::SidebarStyle::Slim => "Slim",
                                hermes_theme::SidebarStyle::Rows => "Rows",
                            };
                            div()
                                .id(SharedString::from(format!("density-{lbl}")))
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_size(hermes_theme::ui_px(11.0))
                                .bg(to_hsla(if active {
                                    p.surface_brand_selected
                                } else {
                                    p.surface_keycap
                                }))
                                .text_color(to_hsla(if active {
                                    p.text_brand
                                } else {
                                    p.text_tertiary
                                }))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    this.state.set_sidebar_style(st);
                                    cx.notify();
                                }))
                                .child(lbl)
                        })),
                ),
        );

    let search_handle = view.search_input.read(cx).focus_handle.clone();
    let show_search =
        view.state.sidebar_search_open || !view.state.sidebar_filter.trim().is_empty();
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(SIDEBAR_WIDTH))
        .h_full()
        .bg(to_hsla(p.sidebar))
        .border_r_1()
        .border_color(to_hsla(p.stroke_divider))
        // Portal Chats wordmark header + toggleable search + subtle New chat row.
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .px(px(16.0))
                .pt(px(16.0))
                .pb(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_family(hermes_theme::FONT_DISPLAY)
                                .text_size(hermes_theme::ui_px(26.0))
                                .text_color(to_hsla(p.text_primary))
                                .child("Chats"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .id("sidebar-search-toggle")
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .bg(to_hsla(if show_search {
                                            p.surface_brand_selected
                                        } else {
                                            p.surface_keycap
                                        }))
                                        .border_1()
                                        .border_color(to_hsla(if show_search {
                                            p.stroke_brand
                                        } else {
                                            p.stroke_hairline
                                        }))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(if show_search {
                                            p.text_brand
                                        } else {
                                            p.text_secondary
                                        }))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(|this, _, win, cx| {
                                            this.state.sidebar_search_open =
                                                !this.state.sidebar_search_open;
                                            if this.state.sidebar_search_open {
                                                let fh =
                                                    this.search_input.read(cx).focus_handle.clone();
                                                win.focus(&fh, cx);
                                            } else {
                                                this.state.sidebar_filter.clear();
                                                this.search_input.update(cx, |i, cx| i.clear(cx));
                                            }
                                            cx.notify();
                                        }))
                                        .child("Search"),
                                )
                                .child(
                                    div()
                                        .id("sidebar-collapse-btn")
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .w(px(26.0))
                                        .h(px(26.0))
                                        .rounded(px(6.0))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(|this, _, _win, cx| {
                                            this.toggle_sidebar(cx);
                                        }))
                                        .child(render_icon(
                                            PortalIcon::CollapseLeft,
                                            14.0,
                                            p.text_tertiary,
                                        )),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("sidebar-new-chat")
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .h(px(36.0))
                        .px(px(12.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .text_color(to_hsla(p.text_primary))
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            let prof = this.state.active_profile.clone();
                            this.create_session(&prof, cx);
                        }))
                        .child("+ New chat")
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_machine))
                                .font_family(hermes_theme::FONT_MONO)
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("Ctrl+N"),
                        ),
                )
                .when(show_search, |d| {
                    d.child(
                        div()
                            .id("sidebar-search-box")
                            .cursor_text()
                            .track_focus(&search_handle)
                            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, win, cx| {
                                if ev.keystroke.key == "escape" {
                                    cx.stop_propagation();
                                    this.state.sidebar_search_open = false;
                                    this.state.sidebar_filter.clear();
                                    this.search_input.update(cx, |i, cx| i.clear(cx));
                                    let fh = this.composer_input.read(cx).focus_handle.clone();
                                    win.focus(&fh, cx);
                                    cx.notify();
                                    return;
                                }
                                this.search_input
                                    .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                            }))
                            .on_click(cx.listener(|this, _, win, cx| {
                                let fh = this.search_input.read(cx).focus_handle.clone();
                                win.focus(&fh, cx);
                            }))
                            .flex()
                            .items_center()
                            .h(px(30.0))
                            .px(px(9.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(to_hsla(if search_focused {
                                p.stroke_brand
                            } else {
                                p.stroke_hairline
                            }))
                            .child(crate::primitives::TextInput::interactive_box(
                                &view.search_input,
                                p,
                                search_focused,
                                cx,
                            )),
                    )
                    .when(!view.state.sidebar_filter.trim().is_empty(), |d| {
                        d.child(
                            div()
                                .id("sidebar-search-history")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .h(px(26.0))
                                .px(px(8.0))
                                .rounded(px(6.0))
                                .bg(to_hsla(p.surface_brand_selected))
                                .border_1()
                                .border_color(to_hsla(p.stroke_brand))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_brand))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let query = this.state.sidebar_filter.trim().to_string();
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
                                .child("Search history"),
                        )
                    })
                }),
        )
        // Scrollable machine/agent/session list area.
        .child(
            div()
                .id("sidebar-scroll")
                .flex_1()
                .overflow_y_scroll()
                .track_scroll(&view.sidebar_scroll)
                .px(px(12.0))
                .pb(px(12.0))
                .child(machine_card)
                .when(view.state.show_archived_sidebar, |d| {
                    let prof = view.state.active_profile.clone();
                    let archived = view
                        .state
                        .archived_sessions_by_profile
                        .get(&prof)
                        .cloned()
                        .unwrap_or_default();
                    let mut box_el = div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .mt(px(10.0))
                        .p(px(8.0))
                        .rounded(px(8.0))
                        .bg(to_hsla(p.surface_machine))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.text_tertiary))
                                .child(format!("Archived ({})", archived.len())),
                        );
                    for (ai, arow) in archived.iter().take(25).enumerate() {
                        let asid = arow.id.clone();
                        let asid_rest = asid.clone();
                        let aprof = prof.clone();
                        let aprof_rest = prof.clone();
                        box_el = box_el.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("arch-open-{ai}")))
                                        .cursor_pointer()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_secondary))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.resume_session(&aprof, &asid, cx);
                                        }))
                                        .child(arow.display_title().to_string()),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("arch-rest-{ai}")))
                                        .cursor_pointer()
                                        .flex_shrink_0()
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.text_brand))
                                        .on_click(cx.listener(move |this, _, _win, _cx| {
                                            let _ = this.cmd_tx.send(
                                                crate::bridge::AppCommand::UnarchiveSession {
                                                    profile: aprof_rest.clone(),
                                                    session_id: asid_rest.clone(),
                                                },
                                            );
                                        }))
                                        .child("Restore"),
                                ),
                        );
                    }
                    d.child(box_el)
                }),
        )
        .child(hidden_footer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hermes_protocol::SessionListRow;
    use serde_json::json;
    use std::collections::HashSet;

    #[test]
    fn group_branch_sessions_nests_children_and_sorts_pinned_first() {
        let rows = vec![
            SessionListRow {
                id: "p1".into(),
                started_at: Some(json!(100.0)),
                ..Default::default()
            },
            SessionListRow {
                id: "p2".into(),
                started_at: Some(json!(200.0)),
                ..Default::default()
            },
            SessionListRow {
                id: "b1".into(),
                parent_session_id: Some("p2".into()),
                started_at: Some(json!(250.0)),
                ..Default::default()
            },
        ];
        let mut pinned = HashSet::new();
        pinned.insert("p1".to_string());
        let grouped = group_branch_sessions(&rows, &pinned);
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].0.id, "p1");
        assert!(grouped[0].1.is_empty());
        assert_eq!(grouped[1].0.id, "p2");
        assert_eq!(grouped[1].1.len(), 1);
        assert_eq!(grouped[1].1[0].id, "b1");
    }
}
