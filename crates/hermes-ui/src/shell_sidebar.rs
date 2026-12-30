use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px, rgb};
use hermes_theme::{
    AGENT_COLLAPSE_GUTTER, AGENT_TILE_SIZE, INDENT_GUIDE_X, MACHINE_RADIUS, SIDEBAR_WIDTH,
    TITLE_ALIGN_X, TYPE_BODY, TYPE_META, to_hsla, with_alpha,
};

use crate::app_view::HermesAppView;
use crate::primitives::{PortalIcon, make_tooltip, render_icon, render_smooth_spinner};
use crate::state::{AttentionLevel, ConnectionBanner};

#[derive(Clone)]
struct DraggedBot {
    profile: String,
    label: String,
    color: gpui::Rgba,
}

struct DraggedBotView {
    label: String,
    color: gpui::Rgba,
    bg: gpui::Rgba,
    border: gpui::Rgba,
    text: gpui::Rgba,
}

impl gpui::Render for DraggedBotView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(8.0))
            .bg(to_hsla(self.bg))
            .border_1()
            .border_color(to_hsla(self.border))
            .shadow_md()
            .child(
                div()
                    .w(px(10.0))
                    .h(px(10.0))
                    .rounded_full()
                    .bg(to_hsla(self.color)),
            )
            .child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(to_hsla(self.text))
                    .child(self.label.clone()),
            )
    }
}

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
                    .rounded(px(radius_px))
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
    for prof in view.state.ordered_profiles() {
        if view.state.hidden_set.contains(&prof.name) {
            hidden_profiles.push(prof);
        } else {
            visible_profiles.push(prof);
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

            let pname_over = pname.clone();
            let pname_drop = pname.clone();
            let drag_bg = p.floating;
            let drag_border = p.stroke_brand;
            let drag_text = p.text_primary;
            let drop_accent = to_hsla(p.stroke_brand);

            let mut agent_row = div()
                .id(SharedString::from(format!("agent-row-{pname}")))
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
                .on_drag(
                    DraggedBot {
                        profile: pname.clone(),
                        label: display_label.clone(),
                        color: tile_color,
                    },
                    move |drag, _pos, _win, cx| {
                        cx.new(|_| DraggedBotView {
                            label: drag.label.clone(),
                            color: drag.color,
                            bg: drag_bg,
                            border: drag_border,
                            text: drag_text,
                        })
                    },
                )
                .drag_over::<DraggedBot>(move |style, dragged, _win, _cx| {
                    if dragged.profile != pname_over {
                        style.border_t_2().border_color(drop_accent)
                    } else {
                        style
                    }
                })
                .on_drop(cx.listener(move |this, dragged: &DraggedBot, _win, cx| {
                    this.state.reorder_agent(&dragged.profile, &pname_drop);
                    cx.notify();
                }))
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

            let pname_proj = pname.clone();
            agent_row = agent_row
                .child(
                    div()
                        .id(SharedString::from(format!("agent-new-proj-{pname}")))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px(px(4.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, win, cx| {
                            this.open_create_project_modal(pname_proj.clone(), None, win, cx);
                        }))
                        .child(render_icon(PortalIcon::Folder, 11.0, p.text_quaternary)),
                )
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

            let active_projects: Vec<hermes_protocol::ProjectRow> = view
                .state
                .active_projects_for(&pname)
                .into_iter()
                .cloned()
                .collect();

            if !effective_collapsed && (!filtered.is_empty() || !active_projects.is_empty()) {
                let mut by_project: std::collections::HashMap<
                    String,
                    Vec<hermes_protocol::SessionListRow>,
                > = std::collections::HashMap::new();
                let mut loose: Vec<hermes_protocol::SessionListRow> = Vec::new();
                for row in filtered {
                    if let Some(pid) =
                        crate::state::resolve_session_project_id(&row, &active_projects)
                    {
                        by_project.entry(pid.to_string()).or_default().push(row);
                    } else {
                        loose.push(row);
                    }
                }

                let mut sections: Vec<(
                    Option<hermes_protocol::ProjectRow>,
                    Vec<hermes_protocol::SessionListRow>,
                )> = Vec::with_capacity(active_projects.len() + 1);
                for proj in &active_projects {
                    let rows = by_project.remove(&proj.id).unwrap_or_default();
                    if !query.is_empty() && rows.is_empty() {
                        continue;
                    }
                    sections.push((Some(proj.clone()), rows));
                }
                if !loose.is_empty() {
                    sections.push((None, loose));
                }

                for (proj_opt, section_rows) in sections {
                    let mut in_project = false;
                    if let Some(proj) = proj_opt {
                        in_project = true;
                        let pid = proj.id.clone();
                        let proj_collapsed = if query.is_empty() {
                            view.state.is_project_collapsed(&pname, &pid)
                        } else {
                            false
                        };
                        let proj_menu_open = view
                            .state
                            .project_context_menu
                            .as_ref()
                            .is_some_and(|(mp, mid)| mp == &pname && mid == &pid);
                        let proj_renaming = view
                            .state
                            .renaming_project
                            .as_ref()
                            .is_some_and(|(rp, rid)| rp == &pname && rid == &pid);
                        let proj_confirm_del = view
                            .state
                            .confirm_delete_project
                            .as_ref()
                            .is_some_and(|(dp, did)| dp == &pname && did == &pid);

                        let p_tog = pname.clone();
                        let pid_tog = pid.clone();
                        let p_ctx = pname.clone();
                        let pid_ctx = pid.clone();
                        let p_new = pname.clone();
                        let pid_new = pid.clone();
                        let cwd_new = proj
                            .primary_path
                            .clone()
                            .or_else(|| proj.folders.first().map(|f| f.path.clone()));
                        let p_menu_new = pname.clone();
                        let pid_menu_new = pid.clone();
                        let cwd_menu_new = cwd_new.clone();
                        let p_ren = pname.clone();
                        let pid_ren = pid.clone();
                        let name_ren = proj.name.clone();
                        let p_fld = pname.clone();
                        let pid_fld = pid.clone();
                        let p_del = pname.clone();
                        let pid_del = pid.clone();
                        let p_del_ask = pname.clone();
                        let pid_del_ask = pid.clone();
                        let p_menu_btn = pname.clone();
                        let pid_menu_btn = pid.clone();

                        let row_count = section_rows.len();
                        let mut prow = div()
                            .id(SharedString::from(format!("proj-hdr-{pname}-{pid}")))
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .w_full()
                            .min_w_0()
                            .gap(px(4.0))
                            .pl(px(14.0))
                            .pr(px(8.0))
                            .py(px(4.0))
                            .mt(px(3.0))
                            .rounded(px(6.0))
                            .hover(move |s| s.bg(hover))
                            .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let cur = (p_ctx.clone(), pid_ctx.clone());
                                if this.state.project_context_menu.as_ref() == Some(&cur) {
                                    this.state.project_context_menu = None;
                                } else {
                                    this.state.project_context_menu = Some(cur);
                                }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.toggle_project_collapsed(&p_tog, &pid_tog);
                                cx.notify();
                            }))
                            .child(render_icon(
                                if proj_collapsed {
                                    PortalIcon::ChevronRight
                                } else {
                                    PortalIcon::ChevronDown
                                },
                                10.0,
                                p.text_quaternary,
                            ))
                            .child(render_icon(PortalIcon::Folder, 12.0, p.text_brand));

                        if proj_renaming {
                            prow = prow.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(4.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.stage))
                                    .border_1()
                                    .border_color(to_hsla(p.stroke_brand))
                                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(view.project_name_input.clone()),
                            );
                        } else {
                            prow = prow
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(to_hsla(p.text_secondary))
                                        .child(proj.name.clone()),
                                )
                                .when(row_count > 0, |d| {
                                    d.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(p.text_quaternary))
                                            .child(row_count.to_string()),
                                    )
                                })
                                .child(
                                    div()
                                        .id(SharedString::from(format!("proj-new-{pname}-{pid}")))
                                        .cursor_pointer()
                                        .flex_shrink_0()
                                        .px(px(4.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .text_size(hermes_theme::ui_px(12.0))
                                        .text_color(to_hsla(p.text_quaternary))
                                        .hover(move |s| s.bg(hover))
                                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.create_session_in_project(
                                                &p_new,
                                                &pid_new,
                                                cwd_new.clone(),
                                                cx,
                                            );
                                        }))
                                        .child("+"),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("proj-more-{pname}-{pid}")))
                                        .cursor_pointer()
                                        .flex_shrink_0()
                                        .px(px(4.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_quaternary))
                                        .hover(move |s| s.bg(hover))
                                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            let cur = (p_menu_btn.clone(), pid_menu_btn.clone());
                                            if this.state.project_context_menu.as_ref() == Some(&cur)
                                            {
                                                this.state.project_context_menu = None;
                                            } else {
                                                this.state.project_context_menu = Some(cur);
                                            }
                                            cx.notify();
                                        }))
                                        .child("⋯"),
                                );
                        }

                        group = group.child(prow);

                        if proj_menu_open {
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
                                    .ml(px(22.0))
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
                                            .id(SharedString::from(format!("pctx-new-{pname}-{pid}")))
                                            .cursor_pointer()
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_primary))
                                            .hover(move |s| s.bg(hover))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.create_session_in_project(
                                                    &p_menu_new,
                                                    &pid_menu_new,
                                                    cwd_menu_new.clone(),
                                                    cx,
                                                );
                                            }))
                                            .child("New chat"),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("pctx-ren-{pname}-{pid}")))
                                            .cursor_pointer()
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_secondary))
                                            .hover(move |s| s.bg(hover))
                                            .on_click(cx.listener(move |this, _, win, cx| {
                                                this.begin_rename_project(
                                                    p_ren.clone(),
                                                    pid_ren.clone(),
                                                    name_ren.clone(),
                                                    win,
                                                    cx,
                                                );
                                            }))
                                            .child("Rename"),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("pctx-fld-{pname}-{pid}")))
                                            .cursor_pointer()
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_secondary))
                                            .hover(move |s| s.bg(hover))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.prompt_add_project_folder(
                                                    p_fld.clone(),
                                                    pid_fld.clone(),
                                                    cx,
                                                );
                                            }))
                                            .child("Add folder"),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("pctx-del-{pname}-{pid}")))
                                            .cursor_pointer()
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_danger))
                                            .hover(move |s| s.bg(hover))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if proj_confirm_del {
                                                    this.delete_project(&p_del, &pid_del, cx);
                                                } else {
                                                    this.state.confirm_delete_project = Some((
                                                        p_del_ask.clone(),
                                                        pid_del_ask.clone(),
                                                    ));
                                                    cx.notify();
                                                }
                                            }))
                                            .child(if proj_confirm_del {
                                                "Confirm delete?"
                                            } else {
                                                "Delete"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("pctx-x-{pname}-{pid}")))
                                            .cursor_pointer()
                                            .px(px(4.0))
                                            .py(px(2.0))
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_quaternary))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.state.project_context_menu = None;
                                                this.state.confirm_delete_project = None;
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    ),
                            );
                        }

                        if proj_collapsed {
                            continue;
                        }
                        if section_rows.is_empty() {
                            let p_empty = pname.clone();
                            let pid_empty = pid.clone();
                            let cwd_empty = proj
                                .primary_path
                                .clone()
                                .or_else(|| proj.folders.first().map(|f| f.path.clone()));
                            group = group.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .pl(px(30.0))
                                    .pr(px(8.0))
                                    .py(px(3.0))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_quaternary))
                                    .child("No chats yet")
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "proj-empty-new-{pname}-{pid}"
                                            )))
                                            .cursor_pointer()
                                            .text_color(to_hsla(p.text_brand))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.create_session_in_project(
                                                    &p_empty,
                                                    &pid_empty,
                                                    cwd_empty.clone(),
                                                    cx,
                                                );
                                            }))
                                            .child("+ New chat"),
                                    ),
                            );
                            continue;
                        }
                    }

                    let clusters = group_branch_sessions(&section_rows, &view.state.pinned_set);
                    let flat_rows: Vec<(hermes_protocol::SessionListRow, bool)> = clusters
                        .into_iter()
                        .flat_map(|(parent, kids)| {
                            std::iter::once((parent, false))
                                .chain(kids.into_iter().map(|k| (k, true)))
                        })
                        .collect();
                    let is_loose_unfiltered = !in_project && query.is_empty();
                    let total_loose = flat_rows.len();
                    let vis_limit = view.state.visible_session_limit(&pname);
                    let has_more_remote = view
                        .state
                        .session_has_more_remote
                        .get(&pname)
                        .copied()
                        .unwrap_or(false);
                    let show_load_more =
                        is_loose_unfiltered && (total_loose > vis_limit || has_more_remote);
                    let display_rows: Vec<(hermes_protocol::SessionListRow, bool)> =
                        if is_loose_unfiltered && total_loose > vis_limit {
                            flat_rows.into_iter().take(vis_limit).collect()
                        } else {
                            flat_rows
                        };
                    for (row, is_branch) in display_rows {
                        let sid = row.id.clone();
                        let sid_click = sid.clone();
                        let sid_del = sid.clone();
                        let sid_ctx = sid.clone();
                        let is_pinned = view.state.pinned_set.contains(&sid);
                        let p_click = pname.clone();
                        let p_del = pname.clone();
                        let p_ctx = pname.clone();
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
                    let title_ctx = raw_title;
                    let is_renaming = view
                        .state
                        .renaming_session
                        .as_ref()
                        .is_some_and(|(rp, rs)| rp == &pname && rs == &sid);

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

                    let row_grp = SharedString::from(format!("srow-grp-{pname}-{sid}"));
                    let mut srow = div()
                        .id(SharedString::from(format!("sess-{pname}-{sid}")))
                        .group(row_grp.clone())
                        .cursor_pointer()
                        .flex_shrink_0()
                        .relative()
                        .flex()
                        .flex_row()
                        .items_center()
                        .mx(px(4.0))
                        .my(px(2.0))
                        .min_h(px(density.session_row_height()))
                        .pr(px(6.0))
                        .rounded(px(9.0))
                        .when(is_active, |d| {
                            d.bg(to_hsla(p.surface_brand_selected))
                                .border_1()
                                .border_color(to_hsla(p.stroke_brand))
                        })
                        .hover(move |s| s.bg(hover))
                        .on_mouse_down(
                            gpui::MouseButton::Right,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _win, cx| {
                                cx.stop_propagation();
                                let same = this.state.context_menu_session.as_ref().is_some_and(
                                    |m| m.profile == p_ctx && m.session_id == sid_ctx,
                                );
                                this.state.tab_context_menu = None;
                                this.state.project_context_menu = None;
                                this.state.renaming_session = None;
                                if same {
                                    this.state.context_menu_session = None;
                                } else {
                                    this.state.context_menu_session = Some(
                                        crate::state::SessionContextMenuState {
                                            profile: p_ctx.clone(),
                                            session_id: sid_ctx.clone(),
                                            title: title_ctx.clone(),
                                            anchor_x: f32::from(ev.position.x),
                                            anchor_y: f32::from(ev.position.y),
                                            confirm_delete: false,
                                        },
                                    );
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
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(6.0))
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
                            let del_hover = to_hsla(p.surface_selected);
                            let del_reveal = to_hsla(p.text_tertiary);
                            div()
                                .id(SharedString::from(format!("sess-del-{pname}-{sid}")))
                                .cursor_pointer()
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .justify_center()
                                .w(px(18.0))
                                .h(px(18.0))
                                .rounded(px(6.0))
                                .hover(move |s| s.bg(del_hover))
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
                                .child(
                                    render_icon(
                                        PortalIcon::WindowClose,
                                        8.5,
                                        with_alpha(p.text_quaternary, 0.0),
                                    )
                                    .group_hover(row_grp, move |s| s.text_color(del_reveal)),
                                )
                        })
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.state.context_menu_session = None;
                            this.state.confirm_delete_session = None;
                            this.resume_session(&p_click, &sid_click, cx);
                        }));
                    group = group.child(srow);
                    }
                    if show_load_more {
                        let remaining = total_loose.saturating_sub(vis_limit);
                        let label = if remaining > 0 && has_more_remote {
                            format!("Load more ({remaining}+ more)")
                        } else if remaining > 0 {
                            format!("Load more ({remaining} more)")
                        } else {
                            "Load more…".to_string()
                        };
                        let p_more = pname.clone();
                        group = group.child(
                            div()
                                .id(SharedString::from(format!("load-more-{pname}")))
                                .cursor_pointer()
                                .flex()
                                .flex_row()
                                .items_center()
                                .w_full()
                                .pl(px(TITLE_ALIGN_X))
                                .pr(px(8.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_brand))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    this.load_more_sessions(&p_more, cx);
                                }))
                                .child(label),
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
            // Footer: Archived toggle + segmented density control.
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .mt(px(4.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(to_hsla(p.stroke_divider))
                .child(
                    div()
                        .id("sidebar-archived-toggle")
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .h(px(24.0))
                        .px(px(8.0))
                        .rounded(px(7.0))
                        .bg(to_hsla(if view.state.show_archived_sidebar {
                            p.surface_brand_selected
                        } else {
                            p.surface_keycap
                        }))
                        .border_1()
                        .border_color(to_hsla(if view.state.show_archived_sidebar {
                            p.stroke_brand
                        } else {
                            p.stroke_hairline
                        }))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(if view.state.show_archived_sidebar {
                            p.text_brand
                        } else {
                            p.text_tertiary
                        }))
                        .hover(move |s| s.bg(hover))
                        .tooltip(make_tooltip(
                            Some("Toggle archived chats".into()),
                            vec![],
                            *p,
                        ))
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
                        .items_center()
                        .gap(px(2.0))
                        .p(px(2.0))
                        .rounded(px(8.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .children(hermes_theme::SidebarStyle::ALL.iter().map(|&st| {
                            let active = view.state.prefs.sidebar_style == st;
                            let lbl = match st {
                                hermes_theme::SidebarStyle::Cards => "Cards",
                                hermes_theme::SidebarStyle::Slim => "Slim",
                                hermes_theme::SidebarStyle::Rows => "Rows",
                            };
                            let seg_hover = to_hsla(p.surface_hover);
                            div()
                                .id(SharedString::from(format!("density-{lbl}")))
                                .cursor_pointer()
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(6.0))
                                .text_size(hermes_theme::ui_px(11.0))
                                .when(active, |d| {
                                    d.bg(to_hsla(p.surface_brand_selected))
                                        .font_weight(FontWeight::MEDIUM)
                                })
                                .text_color(to_hsla(if active {
                                    p.text_brand
                                } else {
                                    p.text_tertiary
                                }))
                                .when(!active, |d| d.hover(move |s| s.bg(seg_hover)))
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
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .w(px(28.0))
                                        .h(px(28.0))
                                        .rounded(px(8.0))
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
                                        .hover(move |s| s.bg(hover))
                                        .tooltip(make_tooltip(
                                            Some("Filter chats".into()),
                                            vec![],
                                            *p,
                                        ))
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
                                        .child(render_icon(
                                            PortalIcon::Search,
                                            13.0,
                                            if show_search {
                                                p.text_brand
                                            } else {
                                                p.text_secondary
                                            },
                                        )),
                                )
                                .child(
                                    div()
                                        .id("sidebar-collapse-btn")
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .w(px(28.0))
                                        .h(px(28.0))
                                        .rounded(px(8.0))
                                        .hover(move |s| s.bg(hover))
                                        .tooltip(make_tooltip(
                                            Some("Hide Chats sidebar".into()),
                                            vec!["Ctrl+B".into()],
                                            *p,
                                        ))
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
                .child({
                    let stroke_ctrl = to_hsla(p.stroke_control);
                    div()
                        .id("sidebar-new-chat")
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .h(px(36.0))
                        .px(px(12.0))
                        .rounded(px(10.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .text_color(to_hsla(p.text_primary))
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .hover(move |s| s.bg(hover).border_color(stroke_ctrl))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            let prof = this.state.active_profile.clone();
                            this.create_session(&prof, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(7.0))
                                .child(render_icon(PortalIcon::Plus, 13.0, p.text_brand))
                                .child("New chat"),
                        )
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(6.0))
                                .bg(to_hsla(p.surface_machine))
                                .font_family(hermes_theme::FONT_MONO)
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("Ctrl+N"),
                        )
                })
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
                        .rounded(px(11.0))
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

pub fn render_move_to_project_modal(
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> Option<gpui::Stateful<gpui::Div>> {
    let (profile, session_id) = view.state.move_to_project_session.clone()?;
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);

    let row_opt = view
        .state
        .sessions_by_profile
        .get(&profile)
        .and_then(|rows| {
            rows.iter()
                .find(|r| r.id == session_id || r.effective_id() == session_id)
        })
        .cloned();
    let session_title = row_opt
        .as_ref()
        .map(|r| r.display_title().to_string())
        .unwrap_or_else(|| "Chat".to_string());
    let explicit_pid = row_opt.as_ref().and_then(|r| r.project_id.clone());

    let active_projects: Vec<hermes_protocol::ProjectRow> = view
        .state
        .active_projects_for(&profile)
        .into_iter()
        .cloned()
        .collect();
    let resolved_pid = row_opt
        .as_ref()
        .and_then(|r| crate::state::resolve_session_project_id(r, &active_projects))
        .map(ToString::to_string);

    let mut list = div().flex().flex_col().gap(px(4.0)).w_full().max_h(px(260.0));
    if active_projects.is_empty() {
        list = list.child(
            div()
                .px(px(8.0))
                .py(px(8.0))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_quaternary))
                .child("No projects yet for this agent."),
        );
    } else {
        for proj in &active_projects {
            let pid = proj.id.clone();
            let is_current = resolved_pid.as_deref() == Some(pid.as_str());
            let p_assign = profile.clone();
            let sid_assign = session_id.clone();
            let pid_assign = pid.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("mtp-opt-{pid}")))
                    .cursor_pointer()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(if is_current {
                        p.surface_brand_selected
                    } else {
                        p.stage
                    }))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.assign_session_project(
                            &p_assign,
                            &sid_assign,
                            hermes_protocol::ProjectMembershipEdit::Assigned(pid_assign.clone()),
                            cx,
                        );
                    }))
                    .child(render_icon(
                        PortalIcon::Folder,
                        12.0,
                        if is_current {
                            p.text_brand
                        } else {
                            p.text_tertiary
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(if is_current {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(to_hsla(p.text_primary))
                            .child(proj.name.clone()),
                    )
                    .when(is_current, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_brand))
                                .child("✓"),
                        )
                    }),
            );
        }
    }

    let show_detach =
        resolved_pid.is_some() || explicit_pid.as_deref().is_some_and(|s| !s.is_empty());
    let show_auto = explicit_pid.is_some();

    let p_det = profile.clone();
    let sid_det = session_id.clone();
    let p_auto = profile.clone();
    let sid_auto = session_id.clone();
    let p_new = profile;
    let sid_new = session_id;

    let modal = div()
        .id("move-project-card")
        .mt(px(72.0))
        .w(px(360.0))
        .p(px(16.0))
        .rounded(px(10.0))
        .bg(to_hsla(p.floating))
        .border_1()
        .border_color(to_hsla(p.stroke_floating))
        .shadow_lg()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w_0()
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_primary))
                        .child("Move to project"),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .truncate()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(session_title),
                ),
        )
        .child(list)
        .when(show_detach || show_auto, |d| {
            d.child(
                div()
                    .pt(px(6.0))
                    .border_t_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .when(show_detach, |d| {
                        d.child(
                            div()
                                .id("mtp-detach")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.assign_session_project(
                                        &p_det,
                                        &sid_det,
                                        hermes_protocol::ProjectMembershipEdit::Detached,
                                        cx,
                                    );
                                }))
                                .child("Remove from project"),
                        )
                    })
                    .when(show_auto, |d| {
                        d.child(
                            div()
                                .id("mtp-auto")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_tertiary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.assign_session_project(
                                        &p_auto,
                                        &sid_auto,
                                        hermes_protocol::ProjectMembershipEdit::Auto,
                                        cx,
                                    );
                                }))
                                .child("Auto (by folder)"),
                        )
                    }),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .pt(px(6.0))
                .border_t_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .id("mtp-new-proj")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_brand_selected))
                        .border_1()
                        .border_color(to_hsla(p.stroke_brand))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_brand))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, win, cx| {
                            this.open_create_project_modal(
                                p_new.clone(),
                                Some(sid_new.clone()),
                                win,
                                cx,
                            );
                        }))
                        .child("+ New project…"),
                )
                .child(
                    div()
                        .id("mtp-cancel")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.move_to_project_session = None;
                            cx.notify();
                        }))
                        .child("Close"),
                ),
        );

    Some(
        div()
            .id("move-project-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.35))
            .flex()
            .flex_col()
            .items_center()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.state.move_to_project_session = None;
                    cx.notify();
                }),
            )
            .child(modal),
    )
}

pub fn render_create_project_modal(
    view: &HermesAppView,
    _window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> Option<gpui::Stateful<gpui::Div>> {
    let state = view.state.create_project_modal.as_ref()?;
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let title = if state.assign_session.is_some() {
        "New project & move chat"
    } else {
        "New project"
    };
    let folder_lbl = state
        .folder_path
        .clone()
        .unwrap_or_else(|| "No folder attached".to_string());
    let has_folder = state.folder_path.is_some();

    let modal = div()
        .id("create-project-card")
        .mt(px(72.0))
        .w(px(380.0))
        .p(px(16.0))
        .rounded(px(10.0))
        .bg(to_hsla(p.floating))
        .border_1()
        .border_color(to_hsla(p.stroke_floating))
        .shadow_lg()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .text_size(hermes_theme::ui_px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.text_primary))
                .child(title),
        )
        .child(
            div()
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.stage))
                .border_1()
                .border_color(to_hsla(p.stroke_control))
                .child(view.project_name_input.clone()),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(if has_folder {
                            p.text_secondary
                        } else {
                            p.text_quaternary
                        }))
                        .child(folder_lbl),
                )
                .when(has_folder, |d| {
                    d.child(
                        div()
                            .id("cp-folder-clear")
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px(px(5.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_quaternary))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(m) = this.state.create_project_modal.as_mut() {
                                    m.folder_path = None;
                                }
                                cx.notify();
                            }))
                            .child("×"),
                    )
                })
                .child(
                    div()
                        .id("cp-folder-pick")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pick_create_project_folder(cx);
                        }))
                        .child("Choose folder…"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(6.0))
                .child(
                    div()
                        .id("cp-cancel")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_create_project(cx);
                        }))
                        .child("Cancel"),
                )
                .child(
                    div()
                        .id("cp-save")
                        .cursor_pointer()
                        .px(px(12.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_brand_selected))
                        .border_1()
                        .border_color(to_hsla(p.stroke_brand))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_brand))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.commit_create_project(cx);
                        }))
                        .child("Create"),
                ),
        );

    Some(
        div()
            .id("create-project-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.35))
            .flex()
            .flex_col()
            .items_center()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.cancel_create_project(cx);
                }),
            )
            .child(modal),
    )
}

pub fn render_session_context_menu(
    view: &HermesAppView,
    window: &Window,
    cx: &mut Context<HermesAppView>,
) -> Option<gpui::Stateful<gpui::Div>> {
    use crate::shell_titlebar::{menu_divider, menu_item};
    use gpui::MouseButton;

    let menu = view.state.context_menu_session.clone()?;
    let p = &view.state.palette;
    let menu_w = 224.0_f32;
    let est_menu_h = if menu.confirm_delete { 448.0_f32 } else { 420.0_f32 };
    let vp = window.viewport_size();
    let vp_w = f32::from(vp.width).max(menu_w + 16.0);
    let vp_h = f32::from(vp.height).max(est_menu_h + 16.0);
    let left_x = menu.anchor_x.clamp(8.0, (vp_w - menu_w - 8.0).max(8.0));
    let top_y = menu.anchor_y.clamp(8.0, (vp_h - est_menu_h - 8.0).max(8.0));

    let profile = menu.profile.clone();
    let sid = menu.session_id.clone();
    let title = menu.title.clone();
    let key = crate::state::SessionKey::new(view.state.connection_id.clone(), &profile, &sid);
    let is_local = view.state.connection_registry.active().kind
        == hermes_gateway::ConnectionKind::Local;
    let already_tabbed = view.state.tabs.iter().any(|t| t.key == key);
    let already_split = view.state.split_session.as_ref() == Some(&key);
    let is_pinned = view.state.pinned_set.contains(&sid);
    let is_unread = view.state.is_session_unread(&profile, &sid);
    let copied_id = view.state.copied_feedback.as_deref() == Some(&format!("sid-{sid}"));

    let mut card = div()
        .id("sess-ctx-card")
        .absolute()
        .left(px(left_x))
        .top(px(top_y))
        .w(px(menu_w))
        .p(px(6.0))
        .rounded(px(12.0))
        .bg(to_hsla(p.floating))
        .border_1()
        .border_color(to_hsla(p.stroke_floating))
        .shadow_lg()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        // Header
        .child({
            let prof_row = view.state.profiles.iter().find(|pr| pr.name == profile);
            let bot_label = prof_row
                .map(hermes_protocol::ProfileRow::display_label)
                .unwrap_or_else(|| profile.clone());
            let bot_color = prof_row
                .and_then(hermes_protocol::ProfileRow::bot_meta_color)
                .and_then(parse_hex_color)
                .unwrap_or_else(|| agent_tile_color(&profile));
            let bot_avatar = view.state.profile_avatars.get(&profile);
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(5.0))
                .child(render_bot_avatar(
                    bot_avatar,
                    &bot_label,
                    bot_color,
                    14.0,
                    999.0,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(hermes_theme::ui_px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_secondary))
                        .child(title.clone()),
                )
                .when(profile != "default", |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(p.text_tertiary))
                            .child(profile.clone()),
                    )
                })
        })
        .child(menu_divider(p.stroke_divider))
        // Open
        .child(menu_item(
            "sctx-open-tab",
            if already_tabbed {
                "Switch to tab".to_string()
            } else {
                "Open in new tab".to_string()
            },
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                let t = title.clone();
                move |this, _, cx| {
                    this.state.context_menu_session = None;
                    this.open_session_in_new_tab(&prof, &s, &t, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "sctx-split",
            if already_split {
                "Open in split (active)".to_string()
            } else {
                "Open in split".to_string()
            },
            already_split,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.context_menu_session = None;
                    this.open_in_split(&prof, &s, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "sctx-popout",
            "Open in new window".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.context_menu_session = None;
                    let _ = this.cmd_tx.send(crate::bridge::AppCommand::PopOutSession {
                        profile: prof.clone(),
                        session_id: s.clone(),
                    });
                    cx.notify();
                }
            },
            cx,
        ))
        .when(is_local, |d| {
            let prof = profile.clone();
            let s = sid.clone();
            d.child(menu_item(
                "sctx-terminal",
                "Open in terminal".to_string(),
                false,
                false,
                p,
                move |this, _, cx| {
                    this.state.context_menu_session = None;
                    this.open_session_in_terminal(&prof, &s, cx);
                },
                cx,
            ))
        })
        .child(menu_divider(p.stroke_divider))
        // Identity
        .child(menu_item(
            "sctx-rename",
            "Rename…".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                let t = title.clone();
                move |this, win, cx| {
                    this.state.context_menu_session = None;
                    this.begin_rename_session(prof.clone(), s.clone(), t.clone(), win, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "sctx-pin",
            if is_pinned {
                "Unpin chat".to_string()
            } else {
                "Pin chat".to_string()
            },
            false,
            false,
            p,
            {
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.context_menu_session = None;
                    this.state.toggle_pin_session(&s);
                    cx.notify();
                }
            },
            cx,
        ))
        .child(menu_item(
            "sctx-unread",
            if is_unread {
                "Mark as read".to_string()
            } else {
                "Mark as unread".to_string()
            },
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.context_menu_session = None;
                    this.toggle_session_unread(&prof, &s, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "sctx-copy-id",
            if copied_id {
                "Copied ID ✓".to_string()
            } else {
                "Copy session ID".to_string()
            },
            false,
            false,
            p,
            {
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.context_menu_session = None;
                    this.copy_session_id(&s, cx);
                }
            },
            cx,
        ))
        .child(menu_divider(p.stroke_divider))
        // Work
        .child(menu_item(
            "sctx-project",
            "Move to project…".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.context_menu_session = None;
                    this.open_move_to_project_modal(prof.clone(), s.clone(), cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "sctx-branch",
            "Branch chat".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.context_menu_session = None;
                    this.branch_session_for(&prof, &s, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "sctx-export",
            "Export chat…".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.context_menu_session = None;
                    this.prompt_export_session(prof.clone(), s.clone(), cx);
                }
            },
            cx,
        ))
        .child(menu_divider(p.stroke_divider))
        // Danger
        .child(menu_item(
            "sctx-archive",
            "Archive".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.context_menu_session = None;
                    this.archive_session(&prof, &s, cx);
                }
            },
            cx,
        ));

    if menu.confirm_delete {
        let hover_cancel = to_hsla(p.surface_hover);
        let hover_del = to_hsla(p.danger_tint);
        let prof = profile.clone();
        let s = sid.clone();
        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .px(px(4.0))
                .pt(px(2.0))
                .child(
                    div()
                        .id("sctx-delete-confirm")
                        .cursor_pointer()
                        .flex_1()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.danger_tint))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_danger))
                        .hover(move |st| st.bg(hover_del))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.context_menu_session = None;
                            this.delete_session(&prof, &s, cx);
                        }))
                        .child("Confirm delete"),
                )
                .child(
                    div()
                        .id("sctx-delete-cancel")
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |st| st.bg(hover_cancel))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = &mut this.state.context_menu_session {
                                m.confirm_delete = false;
                            }
                            cx.notify();
                        }))
                        .child("Cancel"),
                ),
        );
    } else {
        card = card.child(menu_item(
            "sctx-delete",
            "Delete".to_string(),
            false,
            true,
            p,
            |this, _, cx| {
                if let Some(m) = &mut this.state.context_menu_session {
                    m.confirm_delete = true;
                }
                cx.notify();
            },
            cx,
        ));
    }

    Some(
        div()
            .id("sess-ctx-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.state.context_menu_session = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.state.context_menu_session = None;
                    cx.notify();
                }),
            )
            .child(card),
    )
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
