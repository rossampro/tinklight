use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use hermes_theme::{
    FONT_DISPLAY, GLOBAL_NAV_COLLAPSED_WIDTH, GLOBAL_NAV_WIDTH, TYPE_DISPLAY_SM, TYPE_META,
    ThemeMode, to_hsla,
};

use crate::app_view::HermesAppView;
use crate::primitives::{PortalIcon, make_tooltip, render_icon};
use crate::state::{ActivePage, ConnectionBanner};

const PRIMARY_PAGES: &[(ActivePage, PortalIcon)] = &[
    (ActivePage::Chat, PortalIcon::Chat),
    (ActivePage::Inbox, PortalIcon::Inbox),
    (ActivePage::Agents, PortalIcon::Agents),
    (ActivePage::Groups, PortalIcon::Groups),
    (ActivePage::Board, PortalIcon::Board),
    (ActivePage::Routines, PortalIcon::Routines),
    (ActivePage::Library, PortalIcon::Library),
    (ActivePage::Skills, PortalIcon::Skills),
    (ActivePage::Messaging, PortalIcon::Messaging),
];

const FOOTER_PAGES: &[(ActivePage, PortalIcon)] = &[
    (ActivePage::Connections, PortalIcon::Connections),
    (ActivePage::Settings, PortalIcon::Settings),
];

fn nav_row(
    page: ActivePage,
    icon: PortalIcon,
    active: bool,
    collapsed: bool,
    unread_badge: u64,
    p: &hermes_theme::PortalPalette,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let hover = to_hsla(p.surface_hover);
    let icon_color = if active {
        p.text_brand
    } else {
        p.text_tertiary
    };
    let badge_text = if unread_badge > 99 {
        "99+".to_string()
    } else {
        unread_badge.to_string()
    };
    div()
        .id(SharedString::from(format!("gnav-{}", page.label())))
        .cursor_pointer()
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .when(collapsed, |d| d.justify_center())
        .gap(px(9.0))
        .w_full()
        .h(px(34.0))
        .px(px(if collapsed { 0.0 } else { 10.0 }))
        .rounded(px(9.0))
        .bg(to_hsla(if active {
            p.surface_brand_selected
        } else {
            p.canvas
        }))
        .border_1()
        .border_color(to_hsla(if active {
            p.stroke_brand
        } else {
            p.canvas
        }))
        .hover(move |s| s.bg(hover))
        .when(collapsed, |d| {
            let lines = if unread_badge > 0 {
                vec![format!("{unread_badge} unread")]
            } else {
                vec![]
            };
            d.tooltip(make_tooltip(Some(page.label().to_string()), lines, *p))
        })
        .on_click(cx.listener(move |this, _, win, cx| {
            this.open_page(page, win, cx);
        }))
        .when(active, |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(2.0))
                    .w(px(3.0))
                    .h(px(16.0))
                    .rounded_full()
                    .bg(to_hsla(p.text_brand)),
            )
        })
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .w(px(18.0))
                .h(px(18.0))
                .child(render_icon(icon, 16.0, icon_color)),
        )
        .when(collapsed && unread_badge > 0, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(6.0))
                    .right(px(6.0))
                    .w(px(6.0))
                    .h(px(6.0))
                    .rounded_full()
                    .bg(to_hsla(p.text_brand)),
            )
        })
        .when(!collapsed, |d| {
            d.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(hermes_theme::ui_px(13.0))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(to_hsla(if active {
                        p.text_primary
                    } else {
                        p.text_secondary
                    }))
                    .child(page.label()),
            )
            .when(unread_badge > 0, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded_full()
                        .bg(to_hsla(p.surface_brand_selected))
                        .text_size(hermes_theme::ui_px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_brand))
                        .child(badge_text),
                )
            })
        })
}

pub fn render_global_nav(
    view: &HermesAppView,
    _window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let collapsed = view.state.prefs.nav_collapsed;
    let hover = to_hsla(p.surface_hover);
    let conn_color = match view.state.connection {
        ConnectionBanner::Connected => p.status_online,
        ConnectionBanner::Booting
        | ConnectionBanner::Connecting
        | ConnectionBanner::Reconnecting { .. } => p.status_pending,
        ConnectionBanner::Degraded(_) | ConnectionBanner::Exhausted(_) => p.status_error,
    };
    let next_mode = view.state.prefs.mode.toggled();
    let mode_lbl = match view.state.prefs.mode {
        ThemeMode::Dark => "Light",
        ThemeMode::Light => "Dark",
    };
    let mode_icon = match view.state.prefs.mode {
        ThemeMode::Dark => PortalIcon::Sun,
        ThemeMode::Light => PortalIcon::Moon,
    };

    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .when(collapsed, |d| d.w(px(GLOBAL_NAV_COLLAPSED_WIDTH)))
        .when(!collapsed, |d| d.w(hermes_theme::ui_px(GLOBAL_NAV_WIDTH)))
        .h_full()
        .px(px(if collapsed { 6.0 } else { 10.0 }))
        .py(px(10.0))
        .gap(px(4.0))
        .bg(to_hsla(p.canvas))
        .border_r_1()
        .border_color(to_hsla(p.stroke_divider))
        // Brand header + collapse toggle
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .when(collapsed, |d| d.justify_center())
                .w_full()
                .h(px(34.0))
                .px(px(if collapsed { 0.0 } else { 6.0 }))
                .mb(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.0))
                        .when(collapsed, |d| {
                            d.child(
                                div()
                                    .id("gnav-brand-badge")
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(30.0))
                                    .h(px(30.0))
                                    .rounded(px(9.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .border_1()
                                    .border_color(to_hsla(p.stroke_hairline))
                                    .tooltip(make_tooltip(Some("Tinklight".into()), vec![], *p))
                                    .child(
                                        div()
                                            .font_family(FONT_DISPLAY)
                                            .text_size(hermes_theme::ui_px(TYPE_DISPLAY_SM))
                                            .text_color(to_hsla(p.text_primary))
                                            .child("T"),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .bottom(px(-1.0))
                                            .right(px(-1.0))
                                            .w(px(6.0))
                                            .h(px(6.0))
                                            .rounded_full()
                                            .bg(to_hsla(conn_color)),
                                    ),
                            )
                        })
                        .when(!collapsed, |d| {
                            d.child(
                                div()
                                    .font_family(FONT_DISPLAY)
                                    .text_size(hermes_theme::ui_px(TYPE_DISPLAY_SM))
                                    .text_color(to_hsla(p.text_primary))
                                    .child("TINKLIGHT"),
                            )
                            .child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded_full()
                                    .bg(to_hsla(conn_color)),
                            )
                        }),
                )
                .when(!collapsed, |d| {
                    d.child(
                        div()
                            .id("gnav-collapse")
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(24.0))
                            .h(px(24.0))
                            .rounded(px(7.0))
                            .hover(move |s| s.bg(hover))
                            .tooltip(make_tooltip(Some("Collapse navigation".into()), vec![], *p))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                this.state.prefs.nav_collapsed = !this.state.prefs.nav_collapsed;
                                this.state.prefs.save();
                                cx.notify();
                            }))
                            .child(render_icon(PortalIcon::CollapseLeft, 14.0, p.text_quaternary)),
                    )
                }),
        )
        .when(collapsed, |d| {
            d.child(
                div()
                    .id("gnav-expand")
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w_full()
                    .h(px(26.0))
                    .mb(px(4.0))
                    .rounded(px(8.0))
                    .hover(move |s| s.bg(hover))
                    .tooltip(make_tooltip(Some("Expand navigation".into()), vec![], *p))
                    .on_click(cx.listener(|this, _, _win, cx| {
                        this.state.prefs.nav_collapsed = false;
                        this.state.prefs.save();
                        cx.notify();
                    }))
                    .child(render_icon(PortalIcon::ExpandRight, 14.0, p.text_quaternary)),
            )
        })
        // Primary destinations
        .children(PRIMARY_PAGES.iter().map(|&(pg, icon)| {
            let unread = if pg == ActivePage::Inbox {
                view.state.inbox_unread_count
            } else {
                0
            };
            nav_row(pg, icon, view.state.active_page == pg, collapsed, unread, p, cx)
        }))
        .child(div().flex_1())
        .child(
            div()
                .w_full()
                .h(px(1.0))
                .my(px(4.0))
                .bg(to_hsla(p.stroke_divider)),
        )
        // Pinned footer destinations (Connections, Settings)
        .children(
            FOOTER_PAGES
                .iter()
                .map(|&(pg, icon)| nav_row(pg, icon, view.state.active_page == pg, collapsed, 0, p, cx)),
        )
        .child(
            div()
                .id("gnav-theme")
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .when(collapsed, |d| d.justify_center())
                .gap(px(9.0))
                .w_full()
                .h(px(30.0))
                .px(px(if collapsed { 0.0 } else { 10.0 }))
                .rounded(px(9.0))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .hover(move |s| s.bg(hover))
                .when(collapsed, |d| {
                    d.tooltip(make_tooltip(
                        Some(format!("Switch to {mode_lbl} mode")),
                        vec![],
                        *p,
                    ))
                })
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.state.set_theme_mode(next_mode);
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(18.0))
                        .h(px(18.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(render_icon(mode_icon, 15.0, p.text_tertiary)),
                )
                .when(!collapsed, |d| d.child(mode_lbl)),
        )
}
