use gpui::{
    Context, FontWeight, MouseButton, SharedString, Window, WindowControlArea, div, prelude::*, px,
    rgb,
};
use hermes_theme::{FONT_MONO, TITLEBAR_HEIGHT, TYPE_KEYCAP, TYPE_META, to_hsla};

use crate::app_view::HermesAppView;
use crate::primitives::{PortalIcon, render_icon, render_spinner};
use crate::state::{ActiveOverlay, ActivePage, AttentionLevel, ConnectionBanner};

pub fn render_titlebar(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let primary = to_hsla(p.text_primary);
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
        .flex_1()
        .items_center()
        .gap(px(4.0))
        .pl(px(10.0))
        .h_full()
        .min_w_0()
        .max_w_full()
        .overflow_x_scroll();

    if view.state.active_page == ActivePage::Chat {
        for (idx, tab) in view.state.tabs.iter().enumerate() {
            let active = view.state.active_tab == Some(idx);
            let title = tab.title.clone();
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
            tabs_zone = tabs_zone.child(
                div()
                    .id(SharedString::from(format!("tab-{idx}")))
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(28.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(if active {
                        p.surface_brand_selected
                    } else {
                        p.canvas
                    }))
                    .border_1()
                    .border_color(to_hsla(if active {
                        p.stroke_brand
                    } else {
                        p.stroke_hairline
                    }))
                    .hover(move |s| s.bg(hover))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, _win, cx| {
                            cx.stop_propagation();
                            this.close_tab_at(idx, cx);
                        }),
                    )
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        this.select_tab(idx, cx);
                    }))
                    .when(tab_attn == AttentionLevel::Running, |d| {
                        d.child(render_spinner(view.spinner_frame, 11.0, p.text_brand))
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
                            .max_w(px(190.0))
                            .truncate()
                            .text_size(px(TYPE_META))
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
                            .child(title),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("tab-close-{idx}")))
                            .cursor_pointer()
                            .text_size(px(11.0))
                            .text_color(to_hsla(p.text_quaternary))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                cx.stop_propagation();
                                this.close_tab_at(idx, cx);
                            }))
                            .child("×"),
                    ),
            );
        }
        tabs_zone = tabs_zone.child(
            div()
                .id("tab-new")
                .cursor_pointer()
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .w(px(26.0))
                .h(px(26.0))
                .rounded(px(5.0))
                .text_size(px(14.0))
                .text_color(to_hsla(p.text_tertiary))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _win, cx| {
                    let prof = this.state.active_profile.clone();
                    this.create_session(&prof, cx);
                }))
                .child("+"),
        );
    } else {
        tabs_zone = tabs_zone.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .pl(px(6.0))
                .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(to_hsla(conn_color)))
                .child(
                    div()
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("Hermes /"),
                )
                .child(
                    div()
                        .text_size(px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_primary))
                        .child(view.state.active_page.label()),
                ),
        );
    }

    div()
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .h(px(TITLEBAR_HEIGHT))
        .bg(to_hsla(p.canvas))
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
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.toggle_sidebar(cx);
                        }))
                        .child(render_icon(PortalIcon::ExpandRight, 13.0, p.text_secondary))
                        .child("Chats"),
                )
            },
        )
        .child(tabs_zone)
        // Dedicated drag spacer so tabs/buttons remain 100% clickable.
        .child(
            div()
                .flex_shrink_0()
                .w(px(72.0))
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
                .when(
                    view.state.active_page == ActivePage::Chat && view.state.active_key().is_some(),
                    |d| {
                        let split_on = view.state.split_session.is_some();
                        d.child(
                            div()
                                .id("tb-split")
                                .cursor_pointer()
                                .px(px(7.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(if split_on {
                                    p.surface_brand_selected
                                } else {
                                    p.canvas
                                }))
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .text_color(to_hsla(if split_on {
                                    p.text_brand
                                } else {
                                    p.text_tertiary
                                }))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.toggle_split_pane(cx);
                                }))
                                .child("Split"),
                        )
                        .child(
                            div()
                                .id("tab-popout")
                                .cursor_pointer()
                                .px(px(7.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.pop_out_active_session(cx);
                                }))
                                .child("Pop"),
                        )
                    },
                )
                .child(
                    div()
                        .id("tb-model")
                        .cursor_pointer()
                        .max_w(px(160.0))
                        .truncate()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.open_overlay(ActiveOverlay::ModelPicker, win, cx);
                        }))
                        .child(model_label),
                )
                .when(view.state.active_page == ActivePage::Chat, |d| {
                    d.child(
                        div()
                            .id("tb-right-pane")
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(if view.state.right_open {
                                p.surface_brand_selected
                            } else {
                                p.canvas
                            }))
                            .text_size(px(TYPE_META))
                            .text_color(to_hsla(if view.state.right_open {
                                p.text_brand
                            } else {
                                p.text_secondary
                            }))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, win, cx| {
                                this.toggle_right_sidebar(win, cx);
                            }))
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
                        .px(px(7.0))
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_keycap))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.open_overlay(ActiveOverlay::CommandPalette, win, cx);
                        }))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(TYPE_KEYCAP))
                                .text_color(to_hsla(p.text_tertiary))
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
                        .ml(px(4.0))
                        .gap(px(0.0))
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
                                    render_icon(PortalIcon::WindowMinimize, 12.0, p.text_secondary)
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
                                        12.0,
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
                                    render_icon(PortalIcon::WindowClose, 12.0, p.text_secondary)
                                        .group_hover("win-close", move |s| {
                                            s.text_color(close_icon_hover)
                                        }),
                                ),
                        ),
                ),
        )
}
