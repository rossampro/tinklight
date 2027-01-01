use gpui::{
    Context, FontWeight, MouseButton, SharedString, Window, WindowControlArea, div, prelude::*, px,
    rgb,
};
use hermes_theme::{FONT_MONO, TITLEBAR_HEIGHT, TYPE_KEYCAP, TYPE_META, color_mix, to_hsla};

use crate::app_view::HermesAppView;
use crate::primitives::{PortalIcon, make_tooltip, render_icon, render_smooth_spinner};
use crate::state::{
    ActiveOverlay, ActivePage, AttentionLevel, ConnectionBanner, TabContextMenuState,
};

#[derive(Clone)]
struct DraggedTab {
    from_idx: usize,
    title: String,
    color: gpui::Rgba,
}

struct DraggedTabView {
    title: String,
    color: gpui::Rgba,
    bg: gpui::Rgba,
    border: gpui::Rgba,
    text: gpui::Rgba,
}

impl gpui::Render for DraggedTabView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(9.0))
            .bg(to_hsla(self.bg))
            .border_1()
            .border_color(to_hsla(self.border))
            .shadow_md()
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(8.0))
                    .h(px(8.0))
                    .rounded_full()
                    .bg(to_hsla(self.color)),
            )
            .child(
                div()
                    .max_w(px(180.0))
                    .truncate()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(to_hsla(self.text))
                    .child(self.title.clone()),
            )
    }
}

fn page_icon(page: ActivePage) -> PortalIcon {
    match page {
        ActivePage::Chat => PortalIcon::Chat,
        ActivePage::Inbox => PortalIcon::Inbox,
        ActivePage::Agents => PortalIcon::Agents,
        ActivePage::Groups => PortalIcon::Groups,
        ActivePage::Board => PortalIcon::Board,
        ActivePage::Routines => PortalIcon::Routines,
        ActivePage::Library => PortalIcon::Library,
        ActivePage::Skills => PortalIcon::Skills,
        ActivePage::Messaging => PortalIcon::Messaging,
        ActivePage::Connections => PortalIcon::Connections,
        ActivePage::Settings => PortalIcon::Settings,
    }
}

pub fn render_titlebar(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let bar_bg = color_mix(p.canvas, 0.72, p.sidebar);
    let hover = to_hsla(p.surface_hover);
    let primary = to_hsla(p.text_primary);
    let secondary = to_hsla(p.text_secondary);
    let stroke_control = to_hsla(p.stroke_control);
    let is_maximized = window.is_maximized();
    let close_hover = to_hsla(rgb(0xc42b1c));
    let close_icon_hover = to_hsla(rgb(0xffffff));
    let conn_color = match view.state.connection {
        ConnectionBanner::Connected => p.status_online,
        ConnectionBanner::Booting
        | ConnectionBanner::Connecting
        | ConnectionBanner::Reconnecting { .. } => p.status_pending,
        ConnectionBanner::Degraded(_) | ConnectionBanner::Exhausted(_) => p.status_error,
    };

    let model_label = if view.state.active_model.is_empty() {
        "Model".to_string()
    } else {
        view.state
            .active_model
            .rsplit('/')
            .next()
            .unwrap_or(&view.state.active_model)
            .to_string()
    };

    let mut tabs_zone = div()
        .id("titlebar-tabs-scroll")
        .flex()
        .flex_row()
        .flex_shrink_1()
        .min_w_0()
        .overflow_x_scroll()
        .h_full()
        .pl(px(8.0))
        .gap(px(2.0))
        .when(view.state.active_page == ActivePage::Chat, |d| d.items_end())
        .when(view.state.active_page != ActivePage::Chat, |d| d.items_center());

    if view.state.active_page == ActivePage::Chat {
        let active_tab = view.state.active_tab;
        for (idx, tab) in view.state.tabs.iter().enumerate() {
            let active = active_tab == Some(idx);
            let prev_active = idx > 0 && active_tab == Some(idx - 1);
            if idx > 0 && !active && !prev_active {
                tabs_zone = tabs_zone.child(
                    div()
                        .flex_shrink_0()
                        .w(px(1.0))
                        .h(px(14.0))
                        .mb(px(12.0))
                        .bg(to_hsla(p.stroke_divider)),
                );
            }

            let prof_row = view
                .state
                .profiles
                .iter()
                .find(|pr| pr.name == tab.key.profile);
            let bot_label = prof_row
                .map(hermes_protocol::ProfileRow::display_label)
                .unwrap_or_else(|| tab.key.profile.clone());
            let bot_color = prof_row
                .and_then(hermes_protocol::ProfileRow::bot_meta_color)
                .and_then(crate::shell_sidebar::parse_hex_color)
                .unwrap_or_else(|| crate::shell_sidebar::agent_tile_color(&tab.key.profile));
            let bot_avatar = view.state.profile_avatars.get(&tab.key.profile);
            let display_title = if tab.title.trim().eq_ignore_ascii_case("bot chat") {
                format!("{bot_label} · Bot Chat")
            } else {
                tab.title.clone()
            };
            let tab_attn = view
                .state
                .session_attention(&tab.key.profile, &tab.key.session_id);
            let tab_dot = match tab_attn {
                AttentionLevel::Approval => Some(p.status_attention),
                AttentionLevel::Input => Some(p.status_pending),
                AttentionLevel::Failure => Some(p.status_error),
                AttentionLevel::Unread => Some(p.status_online),
                AttentionLevel::Running | AttentionLevel::None => None,
            };
            let tab_grp = SharedString::from(format!("tab-grp-{idx}"));
            let active_bg = to_hsla(color_mix(p.surface_brand_selected, 0.50, p.elevated));
            let close_chip_hover = to_hsla(p.surface_selected);
            let tooltip_title = display_title.clone();
            let tooltip_bot = bot_label.clone();
            let palette_copy = *p;
            let drag_bg = p.floating;
            let drag_border = p.stroke_brand;
            let drag_text = p.text_primary;
            let drop_accent = to_hsla(p.stroke_brand);

            let tab_el = div()
                .id(SharedString::from(format!("tab-{idx}")))
                .group(tab_grp.clone())
                .cursor_pointer()
                .relative()
                .overflow_hidden()
                .flex()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .gap(px(6.0))
                .px(px(10.0))
                .when(active, |d| {
                    d.h(px(35.0))
                        .rounded_t(px(10.0))
                        .bg(active_bg)
                        .border_t_1()
                        .border_l_1()
                        .border_r_1()
                        .border_color(stroke_control)
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .h(px(2.0))
                                .bg(if view.state.prefs.bot_accent_tint {
                                    to_hsla(bot_color)
                                } else {
                                    to_hsla(p.text_brand)
                                }),
                        )
                })
                .when(!active, |d| {
                    d.h(px(32.0))
                        .mb(px(3.0))
                        .rounded(px(9.0))
                        .hover(move |s| s.bg(hover))
                })
                .tooltip(make_tooltip(
                    Some(tooltip_title),
                    vec![tooltip_bot],
                    palette_copy,
                ))
                .on_drag(
                    DraggedTab {
                        from_idx: idx,
                        title: display_title.clone(),
                        color: bot_color,
                    },
                    move |drag, _pos, _win, cx| {
                        cx.new(|_| DraggedTabView {
                            title: drag.title.clone(),
                            color: drag.color,
                            bg: drag_bg,
                            border: drag_border,
                            text: drag_text,
                        })
                    },
                )
                .drag_over::<DraggedTab>(move |style, dragged, _win, _cx| {
                    if dragged.from_idx > idx {
                        style.border_l_2().border_color(drop_accent)
                    } else if dragged.from_idx < idx {
                        style.border_r_2().border_color(drop_accent)
                    } else {
                        style
                    }
                })
                .on_drop(cx.listener(move |this, dragged: &DraggedTab, _win, cx| {
                    if this.state.move_tab(dragged.from_idx, idx) {
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _win, cx| {
                        cx.stop_propagation();
                        this.close_tab_at(idx, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _win, cx| {
                        cx.stop_propagation();
                        this.state.context_menu_session = None;
                        this.state.confirm_delete_session = None;
                        this.state.tab_context_menu = Some(TabContextMenuState {
                            tab_idx: idx,
                            anchor_x: f32::from(ev.position.x),
                            confirm_delete: false,
                        });
                        cx.notify();
                    }),
                )
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.select_tab(idx, cx);
                }))
                .child(crate::shell_sidebar::render_bot_avatar(
                    bot_avatar,
                    &bot_label,
                    bot_color,
                    16.0,
                    999.0,
                ))
                .when(tab_attn == AttentionLevel::Running, |d| {
                    d.child(render_smooth_spinner(
                        SharedString::from(format!("tab-spin-{idx}")),
                        11.0,
                        p.text_brand,
                    ))
                })
                .when_some(tab_dot, |d, color| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .bg(to_hsla(color)),
                    )
                })
                .child(
                    div()
                        .max_w(px(200.0))
                        .truncate()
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
                        .when(!active, |d| {
                            d.group_hover(tab_grp.clone(), move |s| s.text_color(primary))
                        })
                        .child(display_title),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("tab-close-{idx}")))
                        .cursor_pointer()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded(px(6.0))
                        .hover(move |s| s.bg(close_chip_hover))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            cx.stop_propagation();
                            this.close_tab_at(idx, cx);
                        }))
                        .child(
                            render_icon(
                                PortalIcon::WindowClose,
                                8.5,
                                if active {
                                    p.text_tertiary
                                } else {
                                    p.text_quaternary
                                },
                            )
                            .group_hover(tab_grp, move |s| s.text_color(secondary)),
                        ),
                );
            tabs_zone = tabs_zone.child(tab_el);
        }
        let tab_count = view.state.tabs.len();
        let drop_end_accent = to_hsla(p.stroke_brand);
        tabs_zone = tabs_zone.child(
            div()
                .id("tab-new")
                .group("tab-new")
                .cursor_pointer()
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .w(px(26.0))
                .h(px(26.0))
                .mb(px(6.0))
                .ml(px(4.0))
                .rounded(px(8.0))
                .hover(move |s| s.bg(hover))
                .drag_over::<DraggedTab>(move |style, dragged, _win, _cx| {
                    if dragged.from_idx + 1 < tab_count {
                        style.border_l_2().border_color(drop_end_accent)
                    } else {
                        style
                    }
                })
                .on_drop(cx.listener(|this, dragged: &DraggedTab, _win, cx| {
                    let last = this.state.tabs.len().saturating_sub(1);
                    if this.state.move_tab(dragged.from_idx, last) {
                        cx.notify();
                    }
                }))
                .tooltip(make_tooltip(
                    Some("New chat".into()),
                    vec!["Ctrl+N".into()],
                    *p,
                ))
                .on_click(cx.listener(|this, _, _win, cx| {
                    let prof = this.state.active_profile.clone();
                    this.create_session(&prof, cx);
                }))
                .child(
                    render_icon(PortalIcon::Plus, 12.0, p.text_tertiary)
                        .group_hover("tab-new", move |s| s.text_color(primary)),
                ),
        );
    } else {
        tabs_zone = tabs_zone.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .pl(px(6.0))
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(to_hsla(conn_color)),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("Tinklight"),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_quaternary))
                        .child("/"),
                )
                .child(render_icon(
                    page_icon(view.state.active_page),
                    13.0,
                    p.text_brand,
                ))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_primary))
                        .child(view.state.active_page.label()),
                ),
        );
    }

    let model_tooltip_lines = if view.state.active_model.is_empty() {
        vec!["Pick a model".to_string()]
    } else {
        vec![view.state.active_model.clone()]
    };

    div()
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .h(px(TITLEBAR_HEIGHT))
        .bg(to_hsla(bar_bg))
        .border_b_1()
        .border_color(to_hsla(p.stroke_divider))
        .when(
            view.state.active_page == ActivePage::Chat && !view.state.sidebar_open,
            |d| {
                d.child(
                    div()
                        .id("tb-expand-chats")
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(5.0))
                        .h(px(26.0))
                        .ml(px(8.0))
                        .px(px(8.0))
                        .rounded(px(8.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover).border_color(stroke_control))
                        .tooltip(make_tooltip(
                            Some("Show Chats sidebar".into()),
                            vec!["Ctrl+B".into()],
                            *p,
                        ))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.toggle_sidebar(cx);
                        }))
                        .child(render_icon(PortalIcon::ExpandRight, 13.0, p.text_secondary))
                        .child("Chats"),
                )
            },
        )
        .child(tabs_zone)
        // Full-width native drag spacer fills all remaining space between tabs and actions.
        .child(
            div()
                .flex_1()
                .min_w(px(48.0))
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        // Right utility controls + native Win11 window buttons.
        .child(
            div()
                .flex()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .h_full()
                .gap(px(4.0))
                // Model picker pill
                .child(
                    div()
                        .id("tb-model")
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .h(px(26.0))
                        .px(px(9.0))
                        .rounded(px(8.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .hover(move |s| s.bg(hover).border_color(stroke_control))
                        .tooltip(make_tooltip(
                            Some("Switch model".into()),
                            model_tooltip_lines,
                            *p,
                        ))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.open_overlay(ActiveOverlay::ModelPicker, win, cx);
                        }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(to_hsla(p.text_brand)),
                        )
                        .child(
                            div()
                                .max_w(px(140.0))
                                .truncate()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_hsla(p.text_primary))
                                .child(model_label),
                        )
                        .child(render_icon(
                            PortalIcon::ChevronDown,
                            10.0,
                            p.text_tertiary,
                        )),
                )
                .when(
                    view.state.active_page == ActivePage::Chat && view.state.active_key().is_some(),
                    |d| {
                        let split_on = view.state.split_session.is_some();
                        let split_tip = if split_on {
                            "Close split pane"
                        } else {
                            "Split pane"
                        };
                        d.child(
                            div()
                                .w(px(1.0))
                                .h(px(14.0))
                                .mx(px(2.0))
                                .bg(to_hsla(p.stroke_divider)),
                        )
                        .child(
                            div()
                                .id("tb-split")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(28.0))
                                .h(px(26.0))
                                .rounded(px(8.0))
                                .when(split_on, |d| {
                                    d.bg(to_hsla(p.surface_brand_selected))
                                        .border_1()
                                        .border_color(to_hsla(p.stroke_brand))
                                })
                                .hover(move |s| s.bg(hover))
                                .tooltip(make_tooltip(Some(split_tip.into()), vec![], *p))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.toggle_split_pane(cx);
                                }))
                                .child(render_icon(
                                    PortalIcon::SplitPane,
                                    14.0,
                                    if split_on {
                                        p.text_brand
                                    } else {
                                        p.text_secondary
                                    },
                                )),
                        )
                        .child(
                            div()
                                .id("tab-popout")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(28.0))
                                .h(px(26.0))
                                .rounded(px(8.0))
                                .hover(move |s| s.bg(hover))
                                .tooltip(make_tooltip(
                                    Some("Pop out window".into()),
                                    vec![],
                                    *p,
                                ))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.pop_out_active_session(cx);
                                }))
                                .child(render_icon(PortalIcon::PopOut, 13.0, p.text_secondary)),
                        )
                    },
                )
                .when(view.state.active_page == ActivePage::Chat, |d| {
                    let right_open = view.state.right_open;
                    d.child(
                        div()
                            .id("tb-right-pane")
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .h(px(26.0))
                            .px(px(8.0))
                            .rounded(px(8.0))
                            .when(right_open, |d| {
                                d.bg(to_hsla(p.surface_brand_selected))
                                    .border_1()
                                    .border_color(to_hsla(p.stroke_brand))
                            })
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(if right_open {
                                p.text_brand
                            } else {
                                p.text_secondary
                            }))
                            .hover(move |s| s.bg(hover))
                            .tooltip(make_tooltip(
                                Some("Toggle right panel".into()),
                                vec![r"Ctrl+\".into()],
                                *p,
                            ))
                            .on_click(cx.listener(|this, _, win, cx| {
                                this.toggle_right_sidebar(win, cx);
                            }))
                            .child(render_icon(
                                PortalIcon::PanelRight,
                                13.0,
                                if right_open {
                                    p.text_brand
                                } else {
                                    p.text_secondary
                                },
                            ))
                            .child(view.state.right_tab.label()),
                    )
                })
                .child(
                    div()
                        .id("tb-palette")
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .h(px(26.0))
                        .px(px(8.0))
                        .rounded(px(8.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_keycap))
                        .hover(move |s| s.bg(hover).border_color(stroke_control))
                        .tooltip(make_tooltip(
                            Some("Command palette".into()),
                            vec!["Ctrl+K".into()],
                            *p,
                        ))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.open_overlay(ActiveOverlay::CommandPalette, win, cx);
                        }))
                        .child(render_icon(PortalIcon::Search, 12.0, p.text_tertiary))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(TYPE_KEYCAP))
                                .text_color(to_hsla(p.text_secondary))
                                .child("Ctrl+K"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .items_center()
                        .h_full()
                        .gap(px(0.0))
                        .child(
                            div()
                                .w(px(1.0))
                                .h(px(16.0))
                                .ml(px(4.0))
                                .mr(px(2.0))
                                .bg(to_hsla(p.stroke_divider)),
                        )
                        .child(
                            div()
                                .id("win-min")
                                .group("win-min")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(46.0))
                                .h_full()
                                .window_control_area(WindowControlArea::Min)
                                .hover(move |s| s.bg(hover))
                                .on_click(|_, win, _| win.minimize_window())
                                .child(
                                    render_icon(PortalIcon::WindowMinimize, 11.0, p.text_secondary)
                                        .group_hover("win-min", move |s| s.text_color(primary)),
                                ),
                        )
                        .child(
                            div()
                                .id("win-max")
                                .group("win-max")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(46.0))
                                .h_full()
                                .window_control_area(WindowControlArea::Max)
                                .hover(move |s| s.bg(hover))
                                .on_click(|_, win, _| win.zoom_window())
                                .child(
                                    render_icon(
                                        if is_maximized {
                                            PortalIcon::WindowRestore
                                        } else {
                                            PortalIcon::WindowMaximize
                                        },
                                        11.0,
                                        p.text_secondary,
                                    )
                                    .group_hover("win-max", move |s| s.text_color(primary)),
                                ),
                        )
                        .child(
                            div()
                                .id("win-close")
                                .group("win-close")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(46.0))
                                .h_full()
                                .window_control_area(WindowControlArea::Close)
                                .hover(move |s| s.bg(close_hover))
                                .on_click(|_, win, _| win.remove_window())
                                .child(
                                    render_icon(PortalIcon::WindowClose, 11.0, p.text_secondary)
                                        .group_hover("win-close", move |s| {
                                            s.text_color(close_icon_hover)
                                        }),
                                ),
                        ),
                ),
        )
}

pub(crate) fn menu_divider(color: gpui::Rgba) -> gpui::Div {
    div()
        .my(px(4.0))
        .mx(px(4.0))
        .h(px(1.0))
        .bg(to_hsla(color))
}

pub(crate) fn menu_item(
    id: &'static str,
    label: String,
    disabled: bool,
    danger: bool,
    p: &hermes_theme::PortalPalette,
    on_click: impl Fn(&mut HermesAppView, &mut Window, &mut Context<HermesAppView>) + 'static,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let hover = to_hsla(if danger {
        p.danger_tint
    } else {
        p.surface_hover
    });
    let text_color = to_hsla(if disabled {
        p.text_quaternary
    } else if danger {
        p.text_danger
    } else {
        p.text_primary
    });
    div()
        .id(id)
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(7.0))
        .text_size(hermes_theme::ui_px(TYPE_META))
        .text_color(text_color)
        .when(!disabled, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, win, cx| {
                    on_click(this, win, cx);
                }))
        })
        .child(div().flex_1().min_w_0().truncate().child(label))
}

pub fn render_tab_context_menu(
    view: &HermesAppView,
    window: &Window,
    cx: &mut Context<HermesAppView>,
) -> Option<gpui::Stateful<gpui::Div>> {
    let menu = view.state.tab_context_menu.clone()?;
    let tab = view.state.tabs.get(menu.tab_idx)?.clone();
    let p = &view.state.palette;
    let menu_w = 224.0_f32;
    let vp_w = f32::from(window.viewport_size().width).max(menu_w + 16.0);
    let left_x = menu.anchor_x.clamp(8.0, (vp_w - menu_w - 8.0).max(8.0));

    let idx = menu.tab_idx;
    let tab_count = view.state.tabs.len();
    let profile = tab.key.profile.clone();
    let sid = tab.key.session_id.clone();
    let title = tab.title.clone();
    let is_local = view.state.connection_registry.active().kind
        == hermes_gateway::ConnectionKind::Local;
    let already_split = view.state.split_session.as_ref() == Some(&tab.key);
    let is_pinned = view.state.pinned_set.contains(&sid);
    let is_unread = view.state.is_session_unread(&profile, &sid);
    let copied_id = view.state.copied_feedback.as_deref() == Some(&format!("sid-{sid}"));

    let mut card = div()
        .id("tab-ctx-card")
        .absolute()
        .left(px(left_x))
        .top(px(TITLEBAR_HEIGHT + 2.0))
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
                .and_then(crate::shell_sidebar::parse_hex_color)
                .unwrap_or_else(|| crate::shell_sidebar::agent_tile_color(&profile));
            let bot_avatar = view.state.profile_avatars.get(&profile);
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(5.0))
                .child(crate::shell_sidebar::render_bot_avatar(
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
            "tctx-split",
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
                    this.state.tab_context_menu = None;
                    this.open_in_split(&prof, &s, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-popout",
            "Open in new window".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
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
                "tctx-terminal",
                "Open in terminal".to_string(),
                false,
                false,
                p,
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    this.open_session_in_terminal(&prof, &s, cx);
                },
                cx,
            ))
        })
        .child(menu_divider(p.stroke_divider))
        // Identity
        .child(menu_item(
            "tctx-rename",
            "Rename…".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                let t = title.clone();
                move |this, win, cx| {
                    this.begin_rename_session_from_tab(prof.clone(), s.clone(), t.clone(), win, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-pin",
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
                    this.state.tab_context_menu = None;
                    this.state.toggle_pin_session(&s);
                    cx.notify();
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-unread",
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
                    this.state.tab_context_menu = None;
                    this.toggle_session_unread(&prof, &s, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-copy-id",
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
                    this.state.tab_context_menu = None;
                    this.copy_session_id(&s, cx);
                }
            },
            cx,
        ))
        .child(menu_divider(p.stroke_divider))
        // Work
        .child(menu_item(
            "tctx-project",
            "Move to project…".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.open_move_to_project_modal(prof.clone(), s.clone(), cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-branch",
            "Branch chat".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    this.branch_session_for(&prof, &s, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-export",
            "Export chat…".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    this.prompt_export_session(prof.clone(), s.clone(), cx);
                }
            },
            cx,
        ))
        .child(menu_divider(p.stroke_divider))
        // Tab
        .child(menu_item(
            "tctx-reload",
            "Reload tab".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    this.resume_session(&prof, &s, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-move-left",
            "Move tab left".to_string(),
            idx == 0,
            false,
            p,
            move |this, _, cx| {
                if idx > 0 && this.state.move_tab(idx, idx - 1) {
                    cx.notify();
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-move-right",
            "Move tab right".to_string(),
            idx + 1 >= tab_count,
            false,
            p,
            move |this, _, cx| {
                if this.state.move_tab(idx, idx + 1) {
                    cx.notify();
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-close",
            "Close".to_string(),
            false,
            false,
            p,
            move |this, _, cx| {
                this.close_tab_at(idx, cx);
            },
            cx,
        ))
        .child(menu_item(
            "tctx-close-others",
            "Close others".to_string(),
            tab_count <= 1,
            false,
            p,
            move |this, _, cx| {
                this.close_other_tabs_at(idx, cx);
            },
            cx,
        ))
        .child(menu_item(
            "tctx-close-right",
            "Close to the right".to_string(),
            idx + 1 >= tab_count,
            false,
            p,
            move |this, _, cx| {
                this.close_tabs_to_right_of(idx, cx);
            },
            cx,
        ))
        .child(menu_item(
            "tctx-close-all",
            "Close all".to_string(),
            tab_count == 0,
            false,
            p,
            |this, _, cx| {
                this.close_all_tabs(cx);
            },
            cx,
        ))
        .child(menu_divider(p.stroke_divider))
        // Danger
        .child(menu_item(
            "tctx-archive",
            "Archive".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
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
                        .id("tctx-delete-confirm")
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
                            this.state.tab_context_menu = None;
                            this.delete_session(&prof, &s, cx);
                        }))
                        .child("Confirm delete"),
                )
                .child(
                    div()
                        .id("tctx-delete-cancel")
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |st| st.bg(hover_cancel))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = &mut this.state.tab_context_menu {
                                m.confirm_delete = false;
                            }
                            cx.notify();
                        }))
                        .child("Cancel"),
                ),
        );
    } else {
        card = card.child(menu_item(
            "tctx-delete",
            "Delete".to_string(),
            false,
            true,
            p,
            |this, _, cx| {
                if let Some(m) = &mut this.state.tab_context_menu {
                    m.confirm_delete = true;
                }
                cx.notify();
            },
            cx,
        ));
    }

    Some(
        div()
            .id("tab-ctx-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.state.tab_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.state.tab_context_menu = None;
                    cx.notify();
                }),
            )
            .child(card),
    )
}

pub fn render_tab_rename_modal(
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> Option<gpui::Stateful<gpui::Div>> {
    if !view.state.renaming_from_tab || view.state.renaming_session.is_none() {
        return None;
    }
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let modal = div()
        .id("tab-rename-card")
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
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .text_size(hermes_theme::ui_px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.text_primary))
                .child("Rename chat"),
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
                .child(view.rename_input.clone()),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(6.0))
                .child(
                    div()
                        .id("tab-rename-cancel")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_rename_session(cx);
                        }))
                        .child("Cancel"),
                )
                .child(
                    div()
                        .id("tab-rename-save")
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
                            this.commit_rename_session(cx);
                        }))
                        .child("Save"),
                ),
        );

    Some(
        div()
            .id("tab-rename-backdrop")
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
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.cancel_rename_session(cx);
                }),
            )
            .child(modal),
    )
}
