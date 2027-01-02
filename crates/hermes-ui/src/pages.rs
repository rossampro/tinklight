use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use hermes_theme::{
    FONT_DISPLAY, FONT_MONO, PortalAccent, SidebarStyle, TYPE_BODY, TYPE_DISPLAY_LG, TYPE_META,
    ThemeMode, to_hsla,
};
use serde_json::Value;

use crate::app_view::HermesAppView;
use crate::bridge::AppCommand;
use crate::state::ActivePage;

pub fn render_page(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let p = &view.state.palette;
    let body = match view.state.active_page {
        ActivePage::Agents => crate::bot_pages::render_agents_page(view, window, cx),
        ActivePage::Groups => crate::bot_pages::render_groups_page(view, window, cx),
        ActivePage::Board => crate::kanban_page::render_board_page(view, window, cx),
        ActivePage::Settings => render_settings(view, window, cx),
        ActivePage::Connections => crate::connections_page::render_connections(view, window, cx),
        ActivePage::Routines => render_routines(view, window, cx),
        ActivePage::Library => crate::library_page::render_library_page(view, window, cx),
        ActivePage::Inbox => crate::ops_page::render_ops_page(view, window, cx),
        ActivePage::Skills => render_skills(view, window, cx),
        ActivePage::Messaging => render_messaging(view, cx),
        ActivePage::Chat => div(),
    };

    let full_win_wp = view.state.active_wallpaper_image.is_some()
        && view.state.prefs.wallpaper_scope == hermes_theme::WallpaperScope::FullWindow;
    div()
        .id("page-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .track_scroll(&view.page_scroll)
        .when(!full_win_wp, |d| d.bg(to_hsla(p.stage)))
        .p(px(28.0))
        .child(
            div()
                .w_full()
                .min_w_0()
                .when(view.state.active_page == ActivePage::Settings, |d| {
                    d.max_w(hermes_theme::ui_px(1080.0))
                })
                .when(
                    !matches!(
                        view.state.active_page,
                        ActivePage::Board | ActivePage::Settings
                    ),
                    |d| d.max_w(hermes_theme::ui_px(860.0)),
                )
                .flex()
                .flex_col()
                .gap(px(20.0))
                .child(body),
        )
}

pub(crate) fn page_header(title: &str, subtitle: &str, p: &hermes_theme::PortalPalette) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .pb(px(8.0))
        .border_b_1()
        .border_color(to_hsla(p.stroke_divider))
        .child(
            div()
                .font_family(FONT_DISPLAY)
                .text_size(hermes_theme::ui_px(TYPE_DISPLAY_LG))
                .text_color(to_hsla(p.text_primary))
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child(subtitle.to_string()),
        )
}

fn render_wallpaper_settings(view: &HermesAppView, cx: &mut Context<HermesAppView>) -> gpui::Div {
    use hermes_theme::{
        WallpaperBlur, WallpaperPreset, WallpaperScope, WallpaperSource, from_rgb24,
    };

    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let cur_wp = &view.state.prefs.wallpaper;
    let active_wp = *cur_wp != WallpaperSource::None;

    let none_active = *cur_wp == WallpaperSource::None;
    let mut gallery = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(8.0))
        .child(
            div()
                .id("set-wp-none")
                .cursor_pointer()
                .w(hermes_theme::ui_px(112.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(5.0))
                .rounded(px(8.0))
                .bg(to_hsla(if none_active {
                    p.surface_brand_selected
                } else {
                    p.surface_machine
                }))
                .border_1()
                .border_color(to_hsla(if none_active {
                    p.stroke_brand
                } else {
                    p.stroke_hairline
                }))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _win, cx| {
                    this.state.set_wallpaper(WallpaperSource::None);
                    cx.notify();
                }))
                .child(
                    div()
                        .w_full()
                        .h(hermes_theme::ui_px(58.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.stage))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_quaternary))
                        .child("Default"),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_primary))
                        .truncate()
                        .child("None"),
                ),
        );

    for &preset in WallpaperPreset::ALL {
        let pid = preset.id().to_string();
        let key = format!("preset:{pid}");
        let is_active = matches!(cur_wp, WallpaperSource::Preset { id } if id == preset.id());
        let thumb = view.state.wallpaper_thumbs.get(&key).cloned();
        let pid_click = pid.clone();
        gallery = gallery.child(
            div()
                .id(SharedString::from(format!("set-wp-{pid}")))
                .cursor_pointer()
                .w(hermes_theme::ui_px(112.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(5.0))
                .rounded(px(8.0))
                .bg(to_hsla(if is_active {
                    p.surface_brand_selected
                } else {
                    p.surface_machine
                }))
                .border_1()
                .border_color(to_hsla(if is_active {
                    p.stroke_brand
                } else {
                    p.stroke_hairline
                }))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.state
                        .set_wallpaper(WallpaperSource::Preset { id: pid_click.clone() });
                    cx.notify();
                }))
                .child(
                    div()
                        .w_full()
                        .h(hermes_theme::ui_px(58.0))
                        .rounded(px(5.0))
                        .overflow_hidden()
                        .bg(to_hsla(p.stage))
                        .when_some(thumb, |d, src| {
                            d.child(
                                gpui::img(src)
                                    .w_full()
                                    .h_full()
                                    .object_fit(gpui::ObjectFit::Cover),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_primary))
                        .truncate()
                        .child(preset.label()),
                ),
        );
    }

    for (ci, cpath) in view.state.prefs.custom_wallpapers.iter().enumerate() {
        let key = format!("custom:{cpath}");
        let is_active = matches!(cur_wp, WallpaperSource::Custom { path } if path == cpath);
        let thumb = view.state.wallpaper_thumbs.get(&key).cloned();
        let label = std::path::Path::new(cpath)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| {
                // Strip the leading "<12hex>_" hash prefix if present.
                if s.len() > 13 && s.as_bytes()[12] == b'_' {
                    &s[13..]
                } else {
                    s
                }
            })
            .unwrap_or("Custom")
            .to_string();
        let cp_select = cpath.clone();
        let cp_del = cpath.clone();
        gallery = gallery.child(
            div()
                .id(SharedString::from(format!("set-wp-custom-{ci}")))
                .cursor_pointer()
                .w(hermes_theme::ui_px(112.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(5.0))
                .rounded(px(8.0))
                .bg(to_hsla(if is_active {
                    p.surface_brand_selected
                } else {
                    p.surface_machine
                }))
                .border_1()
                .border_color(to_hsla(if is_active {
                    p.stroke_brand
                } else {
                    p.stroke_hairline
                }))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.state.set_wallpaper(WallpaperSource::Custom {
                        path: cp_select.clone(),
                    });
                    cx.notify();
                }))
                .child(
                    div()
                        .w_full()
                        .h(hermes_theme::ui_px(58.0))
                        .rounded(px(5.0))
                        .overflow_hidden()
                        .bg(to_hsla(p.stage))
                        .when_some(thumb, |d, src| {
                            d.child(
                                gpui::img(src)
                                    .w_full()
                                    .h_full()
                                    .object_fit(gpui::ObjectFit::Cover),
                            )
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_primary))
                                .child(label),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("set-wp-rm-{ci}")))
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px(px(3.0))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_quaternary))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    cx.stop_propagation();
                                    this.state.remove_custom_wallpaper(&cp_del);
                                    cx.notify();
                                }))
                                .child("Ã—"),
                        ),
                ),
        );
    }

    let wp_size_tooltip = |palette: &hermes_theme::PortalPalette| {
        crate::primitives::make_tooltip(
            Some("Recommended wallpaper size".to_string()),
            vec![
                "Resolution: 1920Ã—1080 to 2560Ã—1440 (16:9 landscape)".to_string(),
                "Minimum: 1600Ã—900 Â· centered Cover crop (avoid tall portrait)".to_string(),
                "Files: PNG, JPEG, or WebP Â· up to 25 MB".to_string(),
                "Tip: Calmer center areas keep chat text crisp".to_string(),
            ],
            *palette,
        )
    };
    let wp_tt_delay = std::time::Duration::from_millis(200);

    gallery = gallery.child(
        div()
            .id("set-wp-upload")
            .cursor_pointer()
            .w(hermes_theme::ui_px(112.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(5.0))
            .rounded(px(8.0))
            .bg(to_hsla(p.surface_machine))
            .border_1()
            .border_color(to_hsla(p.stroke_hairline))
            .hover(move |s| s.bg(hover))
            .tooltip_show_delay(wp_tt_delay)
            .tooltip(wp_size_tooltip(p))
            .on_click(cx.listener(|this, _, _win, cx| {
                this.prompt_upload_wallpaper(cx);
            }))
            .child(
                div()
                    .w_full()
                    .h(hermes_theme::ui_px(58.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.surface_keycap))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(hermes_theme::ui_px(18.0))
                    .text_color(to_hsla(p.text_tertiary))
                    .child("+"),
            )
            .child(
                div()
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(p.text_secondary))
                    .truncate()
                    .child("Uploadâ€¦"),
            ),
    );

    let mut section = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Chat background"),
                )
                .child(
                    div()
                        .id("set-wp-size-info")
                        .cursor_pointer()
                        .w(hermes_theme::ui_px(18.0))
                        .h(hermes_theme::ui_px(18.0))
                        .rounded(px(999.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(hermes_theme::ui_px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_tertiary))
                        .hover(move |s| s.bg(hover))
                        .tooltip_show_delay(wp_tt_delay)
                        .tooltip(wp_size_tooltip(p))
                        .child("i"),
                ),
        )
        .child(gallery);

    if active_wp {
        let cur_vis = view.state.prefs.wallpaper_visibility;
        let vis_row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .w(hermes_theme::ui_px(86.0))
                    .flex_shrink_0()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_secondary))
                    .child("Visibility"),
            )
            .children([0.12_f32, 0.22, 0.32, 0.45, 0.60].into_iter().map(|v| {
                let active = (cur_vis - v).abs() < 0.04;
                let pct = (v * 100.0).round() as u32;
                div()
                    .id(SharedString::from(format!("set-wp-vis-{pct}")))
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(if active {
                        p.surface_brand_selected
                    } else {
                        p.surface_machine
                    }))
                    .border_1()
                    .border_color(to_hsla(if active {
                        p.stroke_brand
                    } else {
                        p.stroke_hairline
                    }))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_primary))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        this.state.set_wallpaper_visibility(v);
                        cx.notify();
                    }))
                    .child(format!("{pct}%"))
            }));

        let cur_blur = view.state.prefs.wallpaper_blur;
        let blur_row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .w(hermes_theme::ui_px(86.0))
                    .flex_shrink_0()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_secondary))
                    .child("Blur"),
            )
            .children(WallpaperBlur::ALL.iter().map(|&b| {
                let active = cur_blur == b;
                div()
                    .id(SharedString::from(format!("set-wp-blur-{}", b.label())))
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(if active {
                        p.surface_brand_selected
                    } else {
                        p.surface_machine
                    }))
                    .border_1()
                    .border_color(to_hsla(if active {
                        p.stroke_brand
                    } else {
                        p.stroke_hairline
                    }))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_primary))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        this.state.set_wallpaper_blur(b);
                        cx.notify();
                    }))
                    .child(b.label())
            }));

        let cur_scope = view.state.prefs.wallpaper_scope;
        let scope_row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .w(hermes_theme::ui_px(86.0))
                    .flex_shrink_0()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_secondary))
                    .child("Scope"),
            )
            .children(WallpaperScope::ALL.iter().map(|&sc| {
                let active = cur_scope == sc;
                div()
                    .id(SharedString::from(format!("set-wp-scope-{}", sc.label())))
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(if active {
                        p.surface_brand_selected
                    } else {
                        p.surface_machine
                    }))
                    .border_1()
                    .border_color(to_hsla(if active {
                        p.stroke_brand
                    } else {
                        p.stroke_hairline
                    }))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_primary))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        this.state.set_wallpaper_scope(sc);
                        cx.notify();
                    }))
                    .child(sc.label())
            }));

        let match_on = view.state.prefs.wallpaper_match_theme;
        let cur_accent_idx = view.state.prefs.wallpaper_accent_index;
        let extracted_accents = view
            .state
            .active_wallpaper_theme
            .as_ref()
            .map(|t| t.accents.clone())
            .unwrap_or_default();

        let match_row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .w(hermes_theme::ui_px(86.0))
                    .flex_shrink_0()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_secondary))
                    .child("Auto-theme"),
            )
            .child(
                div()
                    .id("set-wp-match-theme")
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(if match_on {
                        p.surface_brand_selected
                    } else {
                        p.surface_machine
                    }))
                    .border_1()
                    .border_color(to_hsla(if match_on {
                        p.stroke_brand
                    } else {
                        p.stroke_hairline
                    }))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_primary))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        this.state.set_wallpaper_match_theme(!match_on);
                        cx.notify();
                    }))
                    .child(if match_on { "Match image: On" } else { "Match image: Off" }),
            )
            .when(match_on && !extracted_accents.is_empty(), |d| {
                d.children(extracted_accents.into_iter().enumerate().map(|(idx, hex)| {
                    let selected = cur_accent_idx == idx;
                    let swatch = from_rgb24(hex);
                    div()
                        .id(SharedString::from(format!("set-wp-swatch-{idx}")))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(26.0))
                        .h(px(26.0))
                        .rounded_full()
                        .bg(to_hsla(swatch))
                        .border_2()
                        .border_color(to_hsla(if selected {
                            p.text_primary
                        } else {
                            p.stroke_hairline
                        }))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.state.set_wallpaper_accent_index(idx);
                            cx.notify();
                        }))
                }))
            });

        section = section
            .child(vis_row)
            .child(blur_row)
            .child(scope_row)
            .child(match_row);
    }

    section
}

fn render_settings(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);

    let mode_cards = div()
        .flex()
        .flex_row()
        .gap(px(10.0))
        .children([ThemeMode::Dark, ThemeMode::Light].into_iter().map(|m| {
            let active = view.state.prefs.mode == m;
            let lbl = match m {
                ThemeMode::Dark => "Dark",
                ThemeMode::Light => "Light",
            };
            div()
                .id(SharedString::from(format!("set-mode-{lbl}")))
                .cursor_pointer()
                .px(px(18.0))
                .py(px(10.0))
                .rounded(px(8.0))
                .bg(to_hsla(if active {
                    p.surface_brand_selected
                } else {
                    p.surface_machine
                }))
                .border_1()
                .border_color(to_hsla(if active {
                    p.stroke_brand
                } else {
                    p.stroke_hairline
                }))
                .text_size(hermes_theme::ui_px(TYPE_BODY))
                .text_color(to_hsla(p.text_primary))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.state.set_theme_mode(m);
                    cx.notify();
                }))
                .child(lbl)
        }));

    let accent_swatches = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(8.0))
        .children(PortalAccent::ALL.iter().map(|&ac| {
            let active = view.state.prefs.accent == ac;
            let (fill, _, _, _) = ac.tokens();
            div()
                .id(SharedString::from(format!("set-acc-{}", ac.label())))
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(if active {
                    p.surface_brand_selected
                } else {
                    p.surface_machine
                }))
                .border_1()
                .border_color(to_hsla(if active {
                    p.stroke_brand
                } else {
                    p.stroke_hairline
                }))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.state.set_accent(ac);
                    cx.notify();
                }))
                .child(div().w(px(12.0)).h(px(12.0)).rounded_full().bg(to_hsla(fill)))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_primary))
                        .child(ac.label()),
                )
        }));

    let density_row = div()
        .flex()
        .flex_row()
        .gap(px(8.0))
        .children(SidebarStyle::ALL.iter().map(|&st| {
            let active = view.state.prefs.sidebar_style == st;
            div()
                .id(SharedString::from(format!("set-den-{}", st.label())))
                .cursor_pointer()
                .px(px(12.0))
                .py(px(7.0))
                .rounded(px(6.0))
                .bg(to_hsla(if active {
                    p.surface_brand_selected
                } else {
                    p.surface_machine
                }))
                .border_1()
                .border_color(to_hsla(if active {
                    p.stroke_brand
                } else {
                    p.stroke_hairline
                }))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_primary))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.state.set_sidebar_style(st);
                    cx.notify();
                }))
                .child(st.label())
        }));

    let cur_chat_fs = view.state.prefs.chat_font_size;
    let chat_font_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .children(
            [
                ("Small", 12.0_f32),
                ("Default", 14.0_f32),
                ("Large", 16.0_f32),
                ("XL", 18.0_f32),
            ]
            .into_iter()
            .map(|(lbl, sz)| {
                let active = (cur_chat_fs - sz).abs() < 0.1;
                div()
                    .id(SharedString::from(format!("set-chat-fs-{lbl}")))
                    .cursor_pointer()
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(if active {
                        p.surface_brand_selected
                    } else {
                        p.surface_machine
                    }))
                    .border_1()
                    .border_color(to_hsla(if active {
                        p.stroke_brand
                    } else {
                        p.stroke_hairline
                    }))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_primary))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        this.set_chat_font_size(sz, cx);
                    }))
                    .child(lbl)
            }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .ml(px(6.0))
                .child(
                    div()
                        .id("set-chat-fs-dec")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_machine))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_primary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.step_chat_font_size(-1.0, cx);
                        }))
                        .child("âˆ’"),
                )
                .child(
                    div()
                        .min_w(hermes_theme::ui_px(54.0))
                        .flex()
                        .justify_center()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_primary))
                        .child(format!("{} px", cur_chat_fs.round() as u32)),
                )
                .child(
                    div()
                        .id("set-chat-fs-inc")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_machine))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_primary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.step_chat_font_size(1.0, cx);
                        }))
                        .child("+"),
                )
                .when(
                    (cur_chat_fs - crate::state::CHAT_FONT_SIZE_DEFAULT).abs() >= 0.1,
                    |d| {
                        d.child(
                            div()
                                .id("set-chat-fs-reset")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(p.stroke_hairline))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.set_chat_font_size(
                                        crate::state::CHAT_FONT_SIZE_DEFAULT,
                                        cx,
                                    );
                                }))
                                .child("Reset"),
                        )
                    },
                ),
        );

    let logs = hermes_host::recent_logs();
    let tail_logs = logs.iter().rev().take(12).cloned().collect::<Vec<_>>();

    let cur_tab = view.state.settings_tab;
    let nav_groups: &[(&str, &[(crate::state::SettingsTab, &str)])] = &[
        (
            "APPEARANCE & FEEL",
            &[
                (crate::state::SettingsTab::General, "Appearance"),
                (crate::state::SettingsTab::Behavior, "Behavior & Alerts"),
                (crate::state::SettingsTab::Voice, "Voice"),
            ],
        ),
        (
            "MODELS & ACCOUNTS",
            &[
                (crate::state::SettingsTab::Accounts, "Accounts & OAuth"),
                (crate::state::SettingsTab::Usage, "Usage & Quotas"),
                (crate::state::SettingsTab::LocalModels, "Local Models"),
            ],
        ),
        (
            "AGENT",
            &[
                (crate::state::SettingsTab::ConfigRouting, "Config & Routing"),
                (crate::state::SettingsTab::EnvEndpoints, "Env & Endpoints"),
                (crate::state::SettingsTab::MemoryLearning, "Memory & Learning"),
            ],
        ),
        (
            "SYSTEM",
            &[
                (crate::state::SettingsTab::System, "Execution & Updates"),
                (crate::state::SettingsTab::BackupImport, "Backup & Import"),
            ],
        ),
    ];

    let mut nav_col = div()
        .w(hermes_theme::ui_px(210.0))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .pr(px(16.0))
        .border_r_1()
        .border_color(to_hsla(p.stroke_divider));

    for &(group_title, items) in nav_groups {
        nav_col = nav_col.child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .px(px(10.0))
                        .pb(px(3.0))
                        .text_size(hermes_theme::ui_px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_quaternary))
                        .child(group_title),
                )
                .children(items.iter().map(|&(tab, label)| {
                    let active = cur_tab == tab;
                    div()
                        .id(SharedString::from(format!("settings-tab-{label}")))
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(7.0))
                        .bg(to_hsla(if active {
                            p.surface_brand_selected
                        } else {
                            p.canvas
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
                        .min_w_0()
                        .truncate()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.state.settings_tab = tab;
                            match tab {
                                crate::state::SettingsTab::Usage => {
                                    this.state.provider_usage_loading = true;
                                    let _ = this.cmd_tx.send(AppCommand::FetchProviderUsage {
                                        profile: this.state.active_profile.clone(),
                                        days: this.state.provider_usage_days,
                                    });
                                }
                                crate::state::SettingsTab::LocalModels => {
                                    let _ = this.cmd_tx.send(AppCommand::FetchLocalModels {
                                        profile: this.state.active_profile.clone(),
                                    });
                                }
                                crate::state::SettingsTab::ConfigRouting => {
                                    let _ = this.cmd_tx.send(AppCommand::FetchConfigAndRouting {
                                        profile: this.state.active_profile.clone(),
                                    });
                                }
                                crate::state::SettingsTab::EnvEndpoints => {
                                    let _ = this.cmd_tx.send(AppCommand::FetchEnvAndEndpoints {
                                        profile: this.state.active_profile.clone(),
                                    });
                                }
                                crate::state::SettingsTab::MemoryLearning => {
                                    let _ = this.cmd_tx.send(AppCommand::FetchMemoryLearning {
                                        profile: this.state.active_profile.clone(),
                                    });
                                }
                                crate::state::SettingsTab::Voice => {
                                    let _ = this.cmd_tx.send(AppCommand::FetchVoiceStatus {
                                        profile: this.state.active_profile.clone(),
                                    });
                                }
                                _ => {}
                            }
                            cx.notify();
                        }))
                        .child(label)
                })),
        );
    }

    let shell = div()
        .flex()
        .flex_col()
        .gap(px(18.0))
        .child(page_header(
            "SETTINGS",
            "Appearance, vibes, accounts, agent configuration, and system diagnostics.",
            p,
        ));

    let wrap_settings = |content: gpui::Div| -> gpui::Div {
        shell.child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(24.0))
                .w_full()
                .min_w_0()
                .child(nav_col)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .max_w(hermes_theme::ui_px(820.0))
                        .flex()
                        .flex_col()
                        .gap(px(16.0))
                        .child(content),
                ),
        )
    };

    match cur_tab {
        crate::state::SettingsTab::Usage => {
            return wrap_settings(crate::usage_page::render_provider_usage_panel(view, cx));
        }
        crate::state::SettingsTab::LocalModels => {
            return wrap_settings(crate::local_models_page::render_local_models_tab(
                view, window, cx,
            ));
        }
        crate::state::SettingsTab::ConfigRouting => {
            return wrap_settings(crate::settings_extra::render_config_routing_tab(
                view, window, cx,
            ));
        }
        crate::state::SettingsTab::EnvEndpoints => {
            return wrap_settings(crate::settings_extra::render_env_endpoints_tab(
                view, window, cx,
            ));
        }
        crate::state::SettingsTab::MemoryLearning => {
            return wrap_settings(crate::settings_extra::render_memory_learning_tab(
                view, window, cx,
            ));
        }
        crate::state::SettingsTab::Voice => {
            return wrap_settings(crate::voice_page::render_voice_tab(view, window, cx));
        }
        crate::state::SettingsTab::BackupImport => {
            return wrap_settings(crate::settings_extra::render_backup_import_tab(
                view, window, cx,
            ));
        }
        crate::state::SettingsTab::General
        | crate::state::SettingsTab::Behavior
        | crate::state::SettingsTab::Accounts
        | crate::state::SettingsTab::System => {}
    }

    let is_appearance = cur_tab == crate::state::SettingsTab::General;
    let is_behavior = cur_tab == crate::state::SettingsTab::Behavior;
    let is_accounts = cur_tab == crate::state::SettingsTab::Accounts;
    let is_system = cur_tab == crate::state::SettingsTab::System;

    let body = div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .when(is_appearance, |d| {
            let tint_on = view.state.prefs.bot_accent_tint;
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(16.0))
                    .rounded(px(10.0))
                    .bg(to_hsla(p.surface_machine))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Color mode"),
                    )
                    .child(mode_cards),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .p(px(16.0))
                    .rounded(px(10.0))
                    .bg(to_hsla(p.surface_machine))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Per-bot accent tint"),
                            )
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child("Subtly tints the active tab bar, greeting ring, and Send button with each bot's color."),
                            ),
                    )
                    .child(
                        div()
                            .id("set-bot-tint-toggle")
                            .flex_shrink_0()
                            .cursor_pointer()
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded(px(999.0))
                            .bg(to_hsla(if tint_on {
                                p.surface_brand
                            } else {
                                p.surface_keycap
                            }))
                            .border_1()
                            .border_color(to_hsla(if tint_on {
                                p.stroke_brand
                            } else {
                                p.stroke_hairline
                            }))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(to_hsla(if tint_on {
                                p.text_on_brand
                            } else {
                                p.text_secondary
                            }))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                this.state.prefs.bot_accent_tint =
                                    !this.state.prefs.bot_accent_tint;
                                this.state.prefs.save();
                                cx.notify();
                            }))
                            .child(if tint_on { "On" } else { "Off" }),
                    ),
            )
        })
        .when(is_appearance, |d| {
            d.child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Accent"),
                )
                .child(accent_swatches),
        )
        .child(render_wallpaper_settings(view, cx))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Sidebar view"),
                )
                .child(density_row),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Chat text size"),
                )
                .child(chat_font_row)
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("Scales chat messages, code blocks, and composer. Shortcuts: Ctrl+= / Ctrl+- / Ctrl+0"),
                ),
        )
        .child({
            let cur_ui_scale = view.state.prefs.ui_text_scale;
            let pct = (cur_ui_scale * 100.0).round() as u32;
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Interface text scale"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .children(
                            [
                                ("Compact", 0.85_f32),
                                ("Default", 1.00_f32),
                                ("Large", 1.15_f32),
                                ("XL", 1.30_f32),
                            ]
                            .into_iter()
                            .map(|(lbl, sc)| {
                                let active = (cur_ui_scale - sc).abs() < 0.01;
                                div()
                                    .id(SharedString::from(format!("set-ui-sc-{lbl}")))
                                    .cursor_pointer()
                                    .px(px(12.0))
                                    .py(px(7.0))
                                    .rounded(px(6.0))
                                    .bg(to_hsla(if active {
                                        p.surface_brand_selected
                                    } else {
                                        p.surface_machine
                                    }))
                                    .border_1()
                                    .border_color(to_hsla(if active {
                                        p.stroke_brand
                                    } else {
                                        p.stroke_hairline
                                    }))
                                    .hover(move |s| s.bg(hover))
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_primary))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        this.set_ui_text_scale(sc, cx);
                                    }))
                                    .child(lbl)
                            }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .ml(px(6.0))
                                .child(
                                    div()
                                        .id("set-ui-sc-dec")
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .rounded(px(6.0))
                                        .bg(to_hsla(p.surface_machine))
                                        .border_1()
                                        .border_color(to_hsla(p.stroke_hairline))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_primary))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(|this, _, _win, cx| {
                                            this.step_ui_text_scale(-0.05, cx);
                                        }))
                                        .child("âˆ’"),
                                )
                                .child(
                                    div()
                                        .min_w(hermes_theme::ui_px(54.0))
                                        .flex()
                                        .justify_center()
                                        .font_family(FONT_MONO)
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_secondary))
                                        .child(format!("{pct}%")),
                                )
                                .child(
                                    div()
                                        .id("set-ui-sc-inc")
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .rounded(px(6.0))
                                        .bg(to_hsla(p.surface_machine))
                                        .border_1()
                                        .border_color(to_hsla(p.stroke_hairline))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_primary))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(|this, _, _win, cx| {
                                            this.step_ui_text_scale(0.05, cx);
                                        }))
                                        .child("+"),
                                )
                                .when(
                                    (cur_ui_scale - crate::state::UI_TEXT_SCALE_DEFAULT).abs()
                                        > 0.01,
                                    |d| {
                                        d.child(
                                            div()
                                                .id("set-ui-sc-reset")
                                                .cursor_pointer()
                                                .px(px(10.0))
                                                .py(px(6.0))
                                                .rounded(px(6.0))
                                                .bg(to_hsla(p.surface_keycap))
                                                .border_1()
                                                .border_color(to_hsla(p.stroke_hairline))
                                                .text_size(hermes_theme::ui_px(TYPE_META))
                                                .text_color(to_hsla(p.text_secondary))
                                                .hover(move |s| s.bg(hover))
                                                .on_click(cx.listener(|this, _, _win, cx| {
                                                    this.set_ui_text_scale(
                                                        crate::state::UI_TEXT_SCALE_DEFAULT,
                                                        cx,
                                                    );
                                                }))
                                                .child("Reset"),
                                        )
                                    },
                                ),
                        ),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("Scales sidebars, tabs, menus, Kanban, and settings independently of chat text size."),
                )
        })
        })
        .when(is_behavior, |d| {
            let sfx_on = view.state.prefs.sound_effects;
            d.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(to_hsla(p.surface_machine))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Subtle UI sound cues"),
                            )
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child("Soft chimes on reply complete, approval requests, and Kanban Done."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("set-sfx-preview")
                                    .cursor_pointer()
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_secondary))
                                    .on_click(|_, _, _| {
                                        hermes_host::play_ui_chime(
                                            hermes_host::UiSoundCue::ReplyDone,
                                        );
                                    })
                                    .child("Preview"),
                            )
                            .child(
                                div()
                                    .id("set-sfx-toggle")
                                    .cursor_pointer()
                                    .px(px(12.0))
                                    .py(px(5.0))
                                    .rounded(px(999.0))
                                    .bg(to_hsla(if sfx_on {
                                        p.surface_brand
                                    } else {
                                        p.surface_keycap
                                    }))
                                    .border_1()
                                    .border_color(to_hsla(if sfx_on {
                                        p.stroke_brand
                                    } else {
                                        p.stroke_hairline
                                    }))
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(to_hsla(if sfx_on {
                                        p.text_on_brand
                                    } else {
                                        p.text_secondary
                                    }))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        this.state.prefs.sound_effects =
                                            !this.state.prefs.sound_effects;
                                        this.state.prefs.save();
                                        cx.notify();
                                    }))
                                    .child(if sfx_on { "On" } else { "Off" }),
                            ),
                    ),
            )
            .child({
                let cur_vibe = view.state.prefs.audio_visualizer;
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(to_hsla(p.surface_machine))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Audio visualizer"),
                            )
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child("CAVA-style spectrum behind in-app audio playback — from mellow sway to full chaos."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(crate::state::AudioVisualizerMode::ALL.iter().map(
                                |&mode| {
                                    let active = cur_vibe == mode;
                                    div()
                                        .id(SharedString::from(format!(
                                            "set-aud-vibe-{}",
                                            mode.slug()
                                        )))
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .py(px(5.0))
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
                                        .text_color(to_hsla(if active {
                                            p.text_primary
                                        } else {
                                            p.text_secondary
                                        }))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.set_audio_visualizer(mode, cx);
                                        }))
                                        .child(mode.label())
                                },
                            )),
                    )
            })
            .child({
            let smooth_on = view.state.prefs.smooth_animations;
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .p(px(14.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Smooth chat animations"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id("set-smooth-anim-on")
                                        .cursor_pointer()
                                        .px(px(12.0))
                                        .py(px(6.0))
                                        .rounded(px(6.0))
                                        .bg(to_hsla(if smooth_on {
                                            p.surface_brand_selected
                                        } else {
                                            p.surface_keycap
                                        }))
                                        .border_1()
                                        .border_color(to_hsla(if smooth_on {
                                            p.stroke_brand
                                        } else {
                                            p.stroke_hairline
                                        }))
                                        .hover(move |s| s.bg(hover))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_primary))
                                        .on_click(cx.listener(|this, _, _win, cx| {
                                            this.set_smooth_animations(true, cx);
                                        }))
                                        .child("On"),
                                )
                                .child(
                                    div()
                                        .id("set-smooth-anim-off")
                                        .cursor_pointer()
                                        .px(px(12.0))
                                        .py(px(6.0))
                                        .rounded(px(6.0))
                                        .bg(to_hsla(if !smooth_on {
                                            p.surface_brand_selected
                                        } else {
                                            p.surface_keycap
                                        }))
                                        .border_1()
                                        .border_color(to_hsla(if !smooth_on {
                                            p.stroke_brand
                                        } else {
                                            p.stroke_hairline
                                        }))
                                        .hover(move |s| s.bg(hover))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_primary))
                                        .on_click(cx.listener(|this, _, _win, cx| {
                                            this.set_smooth_animations(false, cx);
                                        }))
                                        .child("Off"),
                                ),
                        ),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("Smooth wheel scrolling, paced streaming text reveal, and message transitions."),
                )
        })
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .p(px(14.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .child("Show message timestamps"),
                )
                .child(
                    div()
                        .id("set-ts-toggle")
                        .flex_shrink_0()
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(if view.state.prefs.show_timestamps {
                            p.surface_brand
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(if view.state.prefs.show_timestamps {
                            p.text_on_brand
                        } else {
                            p.text_secondary
                        }))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.prefs.show_timestamps = !this.state.prefs.show_timestamps;
                            this.state.prefs.save();
                            cx.notify();
                        }))
                        .child(if view.state.prefs.show_timestamps { "On" } else { "Off" }),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .p(px(14.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .child("Desktop notifications"),
                        )
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("Show desktop notifications on approvals and background replies."),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("set-notif-test")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_secondary))
                                .on_click(cx.listener(|this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::NotifyDesktop {
                                        title: "Tinklight".to_string(),
                                        body: "Desktop notifications are working.".to_string(),
                                        profile: None,
                                        session_id: None,
                                    });
                                }))
                                .child("Test"),
                        )
                        .child(
                            div()
                                .id("set-notif-toggle")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(if view.state.prefs.notifications_enabled {
                                    p.surface_brand
                                } else {
                                    p.surface_keycap
                                }))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(if view.state.prefs.notifications_enabled {
                                    p.text_on_brand
                                } else {
                                    p.text_secondary
                                }))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.state.prefs.notifications_enabled =
                                        !this.state.prefs.notifications_enabled;
                                    this.state.prefs.save();
                                    cx.notify();
                                }))
                                .child(if view.state.prefs.notifications_enabled {
                                    "On"
                                } else {
                                    "Off"
                                }),
                        ),
                ),
        )
        })
        .when(is_system, |d| {
        d.child({
            let facts_line = view
                .state
                .device_facts
                .as_ref()
                .map(|f| {
                    let shell_note = if f.shell_available {
                        f.shell.clone()
                    } else {
                        format!("{} (install Git for Windows to enable commands)", f.shell)
                    };
                    format!("{} · {} · {}", f.hostname, f.os_version, shell_note)
                })
                .unwrap_or_else(|| "Detecting local device…".to_string());
            let cur_mode = view.state.prefs.device_bridge_mode;
            let mut mode_btns = div().flex().flex_row().flex_shrink_0().gap(px(4.0));
            for (mi, (label, mode)) in [
                ("Off", hermes_host::DeviceBridgeDefaultMode::Off),
                ("Ask", hermes_host::DeviceBridgeDefaultMode::Ask),
                ("Always", hermes_host::DeviceBridgeDefaultMode::Always),
            ]
            .into_iter()
            .enumerate()
            {
                let active = cur_mode == mode;
                mode_btns = mode_btns.child(
                    div()
                        .id(SharedString::from(format!("set-dev-mode-{mi}")))
                        .cursor_pointer()
                        .px(px(9.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(if active {
                            p.surface_brand
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(if active {
                            p.text_on_brand
                        } else {
                            p.text_secondary
                        }))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.state.prefs.device_bridge_mode = mode;
                            this.state.prefs.save();
                            this.sync_device_bridge_config();
                            cx.notify();
                        }))
                        .child(label),
                );
            }
            let overrides: Vec<(String, String)> = view
                .state
                .prefs
                .device_agent_modes
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let mut box_el = div()
                .w_full()
                .min_w_0()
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
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                                        .child("Remote device execution"),
                                )
                                .child(
                                    div()
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_tertiary))
                                        .child("Let remote Hermes agents run commands on this PC."),
                                )
                                .child(
                                    div()
                                        .text_size(hermes_theme::ui_px(10.5))
                                        .text_color(to_hsla(p.text_tertiary))
                                        .child(facts_line),
                                ),
                        )
                        .child(mode_btns),
                );
            if !overrides.is_empty() {
                let mut ov_col = div().flex().flex_col().gap(px(4.0));
                for (oi, (key, val)) in overrides.into_iter().enumerate() {
                    let k_tog = key.clone();
                    let k_del = key.clone();
                    let next_val = if val == "on" { "off" } else { "on" };
                    ov_col = ov_col.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(11.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(FONT_MONO)
                                    .text_color(to_hsla(p.text_secondary))
                                    .child(key),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_shrink_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("set-dev-ov-tog-{oi}")))
                                            .cursor_pointer()
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .bg(to_hsla(if val == "on" {
                                                p.surface_brand
                                            } else {
                                                p.danger_fill
                                            }))
                                            .text_color(to_hsla(if val == "on" {
                                                p.text_on_brand
                                            } else {
                                                p.badge_red_ink
                                            }))
                                            .on_click(cx.listener(move |this, _, _win, cx| {
                                                this.state
                                                    .prefs
                                                    .device_agent_modes
                                                    .insert(k_tog.clone(), next_val.to_string());
                                                this.state.prefs.save();
                                                this.sync_device_bridge_config();
                                                cx.notify();
                                            }))
                                            .child(if val == "on" { "On" } else { "Off" }),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("set-dev-ov-del-{oi}")))
                                            .cursor_pointer()
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .text_color(to_hsla(p.text_tertiary))
                                            .on_click(cx.listener(move |this, _, _win, cx| {
                                                this.state
                                                    .prefs
                                                    .device_agent_modes
                                                    .remove(&k_del);
                                                this.state.prefs.save();
                                                this.sync_device_bridge_config();
                                                cx.notify();
                                            }))
                                            .child("Reset"),
                                    ),
                            ),
                    );
                }
                box_el = box_el.child(ov_col);
            }
            box_el
        })
        .child({
            let cur_ver = hermes_host::app_display_version();
            let notice = view
                .state
                .app_update_notice
                .clone()
                .or_else(|| {
                    view.state
                        .app_update_available
                        .as_ref()
                        .map(|u| format!("Update available: v{}", u.version))
                });
            let dl_url = view
                .state
                .app_update_available
                .as_ref()
                .map(|u| u.html_url.clone())
                .unwrap_or_else(|| "https://github.com/rossampro/tinklight/releases".to_string());
            let checking = view.state.app_update_checking;
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .p(px(12.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .child(format!("App updates (v{cur_ver})")),
                        )
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child(
                                    notice.unwrap_or_else(|| {
                                        "Check GitHub Releases for newer versions of Tinklight."
                                            .to_string()
                                    }),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .gap(px(6.0))
                        .when_some(
                            if cfg!(target_os = "linux") {
                                view.state.app_update_available.as_ref().and_then(|u| {
                                    u.linux_tarball_url.clone().map(|tar| {
                                        (tar, u.sha256sums_url.clone(), u.tag.clone())
                                    })
                                })
                            } else {
                                None
                            },
                            |row, (tar, sums, tag)| {
                                row.child(
                                    div()
                                        .id("set-upd-install")
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(p.surface_brand))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_on_brand))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.state.app_update_notice =
                                                Some(format!("Starting install for {tag}…"));
                                            let _ = this.cmd_tx.send(
                                                AppCommand::InstallLinuxUpdate {
                                                    tarball_url: tar.clone(),
                                                    sha256sums_url: sums.clone(),
                                                    tag: tag.clone(),
                                                },
                                            );
                                            cx.notify();
                                        }))
                                        .child("Install update"),
                                )
                            },
                        )
                        .child(
                            div()
                                .id("set-upd-check")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.state.app_update_checking = true;
                                    this.state.app_update_notice =
                                        Some("Checking for updates…".to_string());
                                    let _ = this.cmd_tx.send(AppCommand::CheckAppUpdate);
                                    cx.notify();
                                }))
                                .child(if checking { "Checking…" } else { "Check now" }),
                        )
                        .child(
                            div()
                                .id("set-upd-releases")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(move |_, _, _| {
                                    let _ = hermes_host::open_external_url(&dl_url);
                                })
                                .child("Releases"),
                        ),
                )
        })
        })
        .when(is_behavior, |d| {
        d.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .p(px(14.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .child("Quick-entry shortcut (Alt+Shift+H)"),
                        )
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("Brings Hermes forward and focuses chat. Restart to apply changes."),
                        ),
                )
                .child(
                    div()
                        .id("set-hotkey-toggle")
                        .flex_shrink_0()
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(if view.state.prefs.global_hotkey_enabled {
                            p.surface_brand
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(if view.state.prefs.global_hotkey_enabled {
                            p.text_on_brand
                        } else {
                            p.text_secondary
                        }))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.prefs.global_hotkey_enabled =
                                !this.state.prefs.global_hotkey_enabled;
                            this.state.prefs.save();
                            cx.notify();
                        }))
                        .child(if view.state.prefs.global_hotkey_enabled {
                            "On"
                        } else {
                            "Off"
                        }),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .p(px(14.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .child("Minimize to tray"),
                        )
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("Keep Tinklight running in the system tray when closed."),
                        ),
                )
                .child(
                    div()
                        .id("set-tray-toggle")
                        .flex_shrink_0()
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(if view.state.prefs.minimize_to_tray {
                            p.surface_brand
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(if view.state.prefs.minimize_to_tray {
                            p.text_on_brand
                        } else {
                            p.text_secondary
                        }))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.prefs.minimize_to_tray =
                                !this.state.prefs.minimize_to_tray;
                            this.state.prefs.save();
                            cx.notify();
                        }))
                        .child(if view.state.prefs.minimize_to_tray {
                            "On"
                        } else {
                            "Off"
                        }),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .p(px(14.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .child("Launch at login"),
                        )
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("Start Tinklight automatically when you sign in."),
                        ),
                )
                .child(
                    div()
                        .id("set-autostart-toggle")
                        .flex_shrink_0()
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(if view.state.prefs.launch_at_login {
                            p.surface_brand
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(if view.state.prefs.launch_at_login {
                            p.text_on_brand
                        } else {
                            p.text_secondary
                        }))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            let next = !this.state.prefs.launch_at_login;
                            if let Err(e) = hermes_host::set_launch_at_login(next) {
                                this.state.settings_notice =
                                    Some(format!("Autostart update failed: {e}"));
                            } else {
                                this.state.prefs.launch_at_login = next;
                                this.state.prefs.save();
                            }
                            cx.notify();
                        }))
                        .child(if view.state.prefs.launch_at_login {
                            "On"
                        } else {
                            "Off"
                        }),
                ),
        )
        })
        .when(is_system, |d| {
        d.child({
            let prof_upd = view.state.active_profile.clone();
            let prof_chk = prof_upd.clone();
            let prof_app = prof_upd.clone();
            let prof_os = prof_upd.clone();
            let prof_ok = prof_upd.clone();
            let upd = view.state.update_status.as_ref();
            let cur_ver = upd
                .and_then(|v| v.get("current_version").or_else(|| v.get("version")))
                .and_then(Value::as_str)
                .unwrap_or(env!("CARGO_PKG_VERSION"))
                .to_string();
            let latest_ver = upd
                .and_then(|v| v.get("latest_version"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let avail = upd
                .and_then(|v| v.get("update_available"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let onb_label = view
                .state
                .onboarding_state
                .as_ref()
                .and_then(|v| v.get("status").or_else(|| v.get("step")))
                .and_then(Value::as_str)
                .unwrap_or("Not loaded")
                .to_string();
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Updates & Onboarding"),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(if latest_ver.is_empty() {
                            format!("Version: {cur_ver} Â· Onboarding: {onb_label}")
                        } else {
                            format!(
                                "Version: {cur_ver} â†’ {latest_ver} Â· Onboarding: {onb_label}"
                            )
                        }),
                )
                .when_some(view.state.update_notice.clone(), |d, note| {
                    d.child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_brand))
                            .child(note),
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
                                .id("set-upd-check")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::CheckForUpdates {
                                        profile: prof_chk.clone(),
                                    });
                                }))
                                .child("Check for updates"),
                        )
                        .when(avail, |d| {
                            d.child(
                                div()
                                    .id("set-upd-apply")
                                    .cursor_pointer()
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.surface_brand))
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_on_brand))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(AppCommand::ApplyUpdate {
                                            profile: prof_app.clone(),
                                        });
                                    }))
                                    .child("Apply update"),
                            )
                        })
                        .child(
                            div()
                                .id("set-onb-start")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_secondary))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::StartOnboarding {
                                        profile: prof_os.clone(),
                                    });
                                }))
                                .child("Start onboarding"),
                        )
                        .child(
                            div()
                                .id("set-onb-skip")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_secondary))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::SkipOnboarding {
                                        profile: prof_ok.clone(),
                                    });
                                }))
                                .child("Skip onboarding"),
                        ),
                )
        })
        })
        .when(is_accounts, |d| {
        d.child(render_account_card(view, p, cx))
        .child({
            let key_focused = view
                .provider_key_input
                .read(cx)
                .focus_handle
                .is_focused(window);
            let key_fh = view.provider_key_input.read(cx).focus_handle.clone();
            let slug_save = view.state.provider_slug_pick.clone();
            let slug_disc = view.state.provider_slug_pick.clone();
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Provider API keys"),
                )
                .when_some(view.state.settings_notice.clone(), |d, msg| {
                    d.child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_brand))
                            .child(msg),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(
                            ["openrouter", "openai", "anthropic", "nous", "gemini"]
                                .into_iter()
                                .map(|slug| {
                                    let active = view.state.provider_slug_pick == slug;
                                    div()
                                        .id(SharedString::from(format!("set-prov-{slug}")))
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(if active {
                                            p.surface_brand_selected
                                        } else {
                                            p.surface_keycap
                                        }))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_primary))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.state.provider_slug_pick = slug.to_string();
                                            cx.notify();
                                        }))
                                        .child(slug)
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("set-prov-key-box")
                                .cursor_text()
                                .flex_1()
                                .min_w_0()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(if key_focused {
                                    p.stroke_brand
                                } else {
                                    p.stroke_field
                                }))
                                .track_focus(&key_fh)
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let h = this.provider_key_input.read(cx).focus_handle.clone();
                                    win.focus(&h, cx);
                                }))
                                .on_key_down(cx.listener(|this, ev, win, cx| {
                                    this.provider_key_input
                                        .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                }))
                                .child(crate::primitives::TextInput::interactive_box(&view.provider_key_input, p, key_focused, cx)),
                        )
                        .child(
                            div()
                                .id("set-prov-save")
                                .cursor_pointer()
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    let api_key =
                                        this.provider_key_input.read(cx).text.trim().to_string();
                                    if api_key.is_empty() {
                                        return;
                                    }
                                    this.provider_key_input.update(cx, |i, cx| i.clear(cx));
                                    let _ = this.cmd_tx.send(AppCommand::SaveProviderKey {
                                        slug: slug_save.clone(),
                                        api_key,
                                    });
                                    cx.notify();
                                }))
                                .child("Save key"),
                        )
                        .child(
                            div()
                                .id("set-prov-disc")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.danger_tint))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_danger))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::DisconnectProvider {
                                        slug: slug_disc.clone(),
                                    });
                                }))
                                .child("Disconnect"),
                        ),
                )
        })
        .child({
            let prof_oa = view.state.active_profile.clone();
            let mut oa_card = div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("OAuth & CLI accounts"),
                        )
                        .child(
                            div()
                                .id("oauth-load-btn")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::FetchOAuthProviders {
                                        profile: prof_oa.clone(),
                                    });
                                }))
                                .child("Refresh"),
                        ),
                )
                .when_some(view.state.oauth_notice.clone(), |d, msg| {
                    d.child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_brand))
                            .child(msg),
                    )
                });
            if let Some((pid, sid, auth_url, user_code)) = view.state.oauth_active_flow.clone() {
                let cfh = view.oauth_code_input.read(cx).focus_handle.clone();
                let cfoc = cfh.is_focused(window);
                let pr_sub = view.state.active_profile.clone();
                oa_card = oa_card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .p(px(8.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_brand_selected))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .child(format!(
                                    "Signing in to {pid}{}{}",
                                    user_code
                                        .as_deref()
                                        .map(|c| format!(" Â· Code: {c}"))
                                        .unwrap_or_default(),
                                    auth_url
                                        .as_deref()
                                        .map(|_| " Â· Browser opened")
                                        .unwrap_or("")
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id("oauth-code-box")
                                        .flex_1()
                                        .min_w_0()
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(4.0))
                                        .bg(to_hsla(p.surface_keycap))
                                        .track_focus(&cfh)
                                        .on_key_down(cx.listener(|this, ev, win, cx| {
                                            this.oauth_code_input
                                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                        }))
                                        .child(crate::primitives::TextInput::interactive_box(
                                            &view.oauth_code_input,
                                            p,
                                            cfoc,
                                            cx,
                                        )),
                                )
                                .child(
                                    div()
                                        .id("oauth-code-sub")
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded(px(4.0))
                                        .bg(to_hsla(p.surface_brand))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_on_brand))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            let code = this
                                                .oauth_code_input
                                                .read(cx)
                                                .text
                                                .trim()
                                                .to_string();
                                            if !code.is_empty() {
                                                this.oauth_code_input
                                                    .update(cx, |i, cx| i.clear(cx));
                                                let _ = this.cmd_tx.send(
                                                    AppCommand::SubmitOAuthCode {
                                                        profile: pr_sub.clone(),
                                                        provider_id: pid.clone(),
                                                        session_id: sid.clone(),
                                                        code,
                                                    },
                                                );
                                            }
                                            cx.notify();
                                        }))
                                        .child("Submit"),
                                ),
                        ),
                );
            }
            for (oi, op) in view.state.oauth_providers.iter().enumerate() {
                let id = op
                    .get("id")
                    .or_else(|| op.get("provider"))
                    .and_then(Value::as_str)
                    .unwrap_or("provider")
                    .to_string();
                let label = op
                    .get("label")
                    .or_else(|| op.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_string();
                let connected = op
                    .get("connected")
                    .or_else(|| op.get("logged_in"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let pr1 = view.state.active_profile.clone();
                let pr2 = view.state.active_profile.clone();
                let pr3 = view.state.active_profile.clone();
                let id1 = id.clone();
                let id2 = id.clone();
                let id3 = id.clone();
                oa_card = oa_card.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .py(px(4.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .child(format!(
                                    "{label} Â· {}",
                                    if connected { "Connected" } else { "Not connected" }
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
                                        .id(SharedString::from(format!("oauth-start-{oi}")))
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded(px(4.0))
                                        .bg(to_hsla(p.surface_brand))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_on_brand))
                                        .on_click(cx.listener(move |this, _, _win, _cx| {
                                            let _ = this.cmd_tx.send(AppCommand::StartOAuthLogin {
                                                profile: pr1.clone(),
                                                provider_id: id1.clone(),
                                            });
                                        }))
                                        .child(if connected { "Re-auth" } else { "Sign in" }),
                                )
                                .when(connected, |d| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("oauth-ref-{oi}")))
                                            .cursor_pointer()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(4.0))
                                            .bg(to_hsla(p.surface_keycap))
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .on_click(cx.listener(move |this, _, _win, _cx| {
                                                let _ = this.cmd_tx.send(
                                                    AppCommand::RefreshProviderAuth {
                                                        profile: pr2.clone(),
                                                        provider: id2.clone(),
                                                    },
                                                );
                                            }))
                                            .child("Refresh"),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("oauth-disc-{oi}")))
                                            .cursor_pointer()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(4.0))
                                            .bg(to_hsla(p.danger_tint))
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_danger))
                                            .on_click(cx.listener(move |this, _, _win, _cx| {
                                                let _ = this.cmd_tx.send(
                                                    AppCommand::DisconnectOAuth {
                                                        profile: pr3.clone(),
                                                        provider_id: id3.clone(),
                                                    },
                                                );
                                            }))
                                            .child("Disconnect"),
                                    )
                                }),
                        ),
                );
            }
            oa_card
        })
        .when(!view.state.prompt_history_remote.is_empty(), |d| {
            let items: Vec<String> = view
                .state
                .prompt_history_remote
                .iter()
                .take(8)
                .cloned()
                .collect();
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(14.0))
                    .rounded(px(8.0))
                    .bg(to_hsla(p.surface_machine))
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Recent prompt history"),
                    )
                    .children(items.into_iter().enumerate().map(|(i, text)| {
                        let copy = text.clone();
                        div()
                            .id(SharedString::from(format!("set-hist-{i}")))
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.canvas))
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_secondary))
                            .truncate()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    copy.clone(),
                                ));
                            })
                            .child(text)
                    })),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Diagnostics"),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .child(format!(
                            "Home: {} | Window: {}ms | Attach: {}ms",
                            hermes_host::display_hermes_home(Some(&view.state.active_profile)),
                            view.state.spawn_to_window_ms.unwrap_or(0),
                            view.state.gateway_attach_ms.unwrap_or(0)
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("set-open-logs")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .hover(move |s| s.bg(hover))
                                .on_click(|_, _, _| {
                                    let _ = hermes_host::open_logs_dir();
                                })
                                .child("Open logs"),
                        )
                        .child(
                            div()
                                .id("set-reconnect")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.request_reconnect(cx);
                                }))
                                .child("Reconnect"),
                        ),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .p(px(8.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.code_bg))
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .children(tail_logs),
                ),
        )
        });
    wrap_settings(body)
}

fn render_account_card(
    view: &HermesAppView,
    p: &hermes_theme::PortalPalette,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let hover = to_hsla(p.surface_hover);
    let data = view
        .state
        .account_billing
        .as_ref()
        .or(view.state.account_free_tier.as_ref());

    let plan_badge = data.and_then(|v| {
        let logged_in = v.get("logged_in").and_then(Value::as_bool).unwrap_or(true);
        if !logged_in {
            return Some(("Signed out".to_string(), false));
        }
        if let Some(plan) = v
            .get("plan_usage")
            .and_then(|u| u.get("plan"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            return Some((plan.to_string(), true));
        }
        if v.get("free_tier_account").and_then(Value::as_bool) == Some(true) {
            return Some(("Free tier".to_string(), false));
        }
        None
    });

    let portal_url = data
        .and_then(|v| v.get("portal_url"))
        .and_then(Value::as_str)
        .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
        .map(ToString::to_string);

    let mut card = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .p(px(14.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.surface_machine))
        .border_1()
        .border_color(to_hsla(p.stroke_hairline))
        .child(
            div()
                .flex()
                .flex_row()
                .justify_between()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.text_primary))
                                .child("Account & Plan"),
                        )
                        .when_some(plan_badge, |d, (label, active)| {
                            d.child(
                                div()
                                    .px(px(7.0))
                                    .py(px(1.0))
                                    .rounded(px(999.0))
                                    .bg(to_hsla(if active {
                                        p.surface_brand_selected
                                    } else {
                                        p.badge_neutral_fill
                                    }))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(to_hsla(if active {
                                        p.text_brand
                                    } else {
                                        p.badge_neutral_ink
                                    }))
                                    .child(label),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .when_some(portal_url, |d, url| {
                            d.child(
                                div()
                                    .id("set-acct-portal")
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_brand))
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_on_brand))
                                    .on_click(move |_, _, _| {
                                        let _ = hermes_host::open_external_url(&url);
                                    })
                                    .child("Manage billing"),
                            )
                        })
                        .child(
                            div()
                                .id("set-acct-all-providers")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_brand_selected))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_brand))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.state.settings_tab = crate::state::SettingsTab::Usage;
                                    this.state.provider_usage_loading = true;
                                    let _ = this.cmd_tx.send(AppCommand::FetchProviderUsage {
                                        profile: this.state.active_profile.clone(),
                                        days: this.state.provider_usage_days,
                                    });
                                    cx.notify();
                                }))
                                .child("All providers â†’"),
                        )
                        .child(
                            div()
                                .id("set-acct-refresh")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::FetchAccountStatus);
                                }))
                                .child("Refresh"),
                        ),
                ),
        );

    let Some(v) = data else {
        return card.child(
            div()
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child("Account summary not loaded yet."),
        );
    };

    if v.get("logged_in").and_then(Value::as_bool) == Some(false) {
        return card.child(
            div()
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_secondary))
                .child("Not signed in to a Hermes account."),
        );
    }

    let org_name = v.get("org_name").and_then(Value::as_str).unwrap_or("");
    let role = v.get("role").and_then(Value::as_str).unwrap_or("");
    if !org_name.is_empty() || !role.is_empty() {
        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .when(!org_name.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_primary))
                            .child(org_name.to_string()),
                    )
                })
                .when(!role.is_empty(), |d| {
                    d.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.surface_keycap))
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(p.text_tertiary))
                            .child(role.to_string()),
                    )
                }),
        );
    }

    let balance = v
        .get("balance_display")
        .and_then(Value::as_str)
        .or_else(|| v.get("balance_usd").and_then(Value::as_str));
    let cap_spent = v
        .get("monthly_cap")
        .and_then(|c| c.get("spent_display"))
        .and_then(Value::as_str);
    let cap_limit = v
        .get("monthly_cap")
        .and_then(|c| c.get("limit_display"))
        .and_then(Value::as_str);

    if balance.is_some() || (cap_spent.is_some() && cap_limit.is_some()) {
        card = card.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(12.0))
                .when_some(balance, |d, bal| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w(px(120.0))
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.canvas))
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child("Credit balance"),
                            )
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.text_primary))
                                    .child(bal.to_string()),
                            ),
                    )
                })
                .when_some(cap_spent.zip(cap_limit), |d, (spent, limit)| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w(px(150.0))
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.canvas))
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child("Monthly spend"),
                            )
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.text_primary))
                                    .child(format!("{spent} / {limit}")),
                            ),
                    )
                }),
        );
    }

    if let Some(gauges) = v
        .get("plan_usage")
        .and_then(|u| u.get("gauges"))
        .and_then(Value::as_array)
        && !gauges.is_empty()
    {
        let mut col = div().flex().flex_col().gap(px(8.0));
        for g in gauges {
            let title = g
                .get("title")
                .or_else(|| g.get("label"))
                .and_then(Value::as_str)
                .unwrap_or("Usage");
            let frac = g
                .get("left_fraction")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                .clamp(0.0, 1.0) as f32;
            let pct = (frac * 100.0).round() as i32;
            let bar_color = match g.get("style").and_then(Value::as_str).unwrap_or("green") {
                "yellow" | "amber" => p.status_attention,
                "red" | "danger" => p.status_error,
                _ => p.status_online,
            };
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_secondary))
                                    .child(title.to_string()),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child(format!("{pct}% left")),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(6.0))
                            .rounded(px(999.0))
                            .bg(to_hsla(p.canvas))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(frac))
                                    .rounded(px(999.0))
                                    .bg(to_hsla(bar_color)),
                            ),
                    ),
            );
        }
        card = card.child(col);
    }

    if let Some(notice) = v
        .get("paused_reason")
        .or_else(|| v.get("error"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        card = card.child(
            div()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.danger_tint))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_danger))
                .child(notice.to_string()),
        );
    }

    card
}


fn render_routines(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let jobs = view
        .state
        .cron_data
        .as_ref()
        .map(crate::overview_pane::parse_cron_jobs)
        .unwrap_or_default();

    let mut content = div().flex().flex_col().gap(px(8.0));
    if jobs.is_empty() {
        content = content.child(
            div()
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child(match &view.state.cron_error {
                    Some(err) => err.clone(),
                    None => match &view.state.cron_data {
                        Some(_) => "No routines configured yet.".to_string(),
                        None => "No routines loaded. Click Refresh.".to_string(),
                    },
                }),
        );
    } else {
        for (i, job) in jobs.iter().enumerate() {
            let id = job.id.clone();
            let id_toggle = job.id.clone();
            let id_del = job.id.clone();
            let name = job.name.clone();
            let sched = job.schedule.clone();
            let status = job.status.clone();
            let paused = job.paused;
            let job_profile = job.profile.clone();
            let job_profile_tog = job.profile.clone();
            let job_profile_del = job.profile.clone();
            let show_profile = job.profile != "default";
            content = content.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(to_hsla(p.surface_machine))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(hermes_theme::ui_px(TYPE_BODY))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(name),
                                    )
                                    .when(show_profile, |d| {
                                        d.child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(99.0))
                                                .bg(to_hsla(p.surface_keycap))
                                                .font_family(FONT_MONO)
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_secondary))
                                                .child(job.profile.clone()),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child(format!("{sched} Â· {status}")),
                            ),
                    )
                    .when(!id.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("cron-run-{i}")))
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(p.surface_brand))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_on_brand))
                                        .on_click(cx.listener(move |this, _, _win, _cx| {
                                            let _ = this.cmd_tx.send(AppCommand::TriggerCron {
                                                job_id: id.clone(),
                                                profile: Some(job_profile.clone()),
                                            });
                                        }))
                                        .child("Run now"),
                                )
                                .child({
                                    let edit_id = id_toggle.clone();
                                    let edit_prof = job_profile_tog.clone();
                                    let edit_name = job.name.clone();
                                    let edit_sched = job.schedule.clone();
                                    let edit_prompt = job.prompt.clone();
                                    let edit_deliver = job.deliver.clone();
                                    div()
                                        .id(SharedString::from(format!("cron-edit-{i}")))
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(p.surface_keycap))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_secondary))
                                        .on_click(cx.listener(move |this, _, win, cx| {
                                            this.state.editing_cron =
                                                Some((edit_id.clone(), edit_prof.clone()));
                                            this.state.cron_deliver_pick = edit_deliver.clone();
                                            this.cron_name_input.update(cx, |inp, cx| {
                                                inp.set_text(edit_name.clone(), cx)
                                            });
                                            this.cron_sched_input.update(cx, |inp, cx| {
                                                inp.set_text(edit_sched.clone(), cx)
                                            });
                                            this.cron_prompt_input.update(cx, |inp, cx| {
                                                inp.set_text(edit_prompt.clone(), cx)
                                            });
                                            let fh = this.cron_name_input.read(cx).focus_handle.clone();
                                            win.focus(&fh, cx);
                                            cx.notify();
                                        }))
                                        .child("Edit")
                                })
                                .child({
                                    let runs_id = id_toggle.clone();
                                    let runs_prof = job_profile_tog.clone();
                                    let open_here =
                                        view.state.cron_runs_open_id.as_deref() == Some(runs_id.as_str());
                                    div()
                                        .id(SharedString::from(format!("cron-runs-{i}")))
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(if open_here {
                                            p.surface_brand_selected
                                        } else {
                                            p.surface_keycap
                                        }))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(if open_here {
                                            p.text_brand
                                        } else {
                                            p.text_secondary
                                        }))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            if this.state.cron_runs_open_id.as_deref()
                                                == Some(runs_id.as_str())
                                            {
                                                this.state.cron_runs_open_id = None;
                                            } else {
                                                this.state.cron_runs_open_id =
                                                    Some(runs_id.clone());
                                                let _ = this.cmd_tx.send(
                                                    AppCommand::FetchCronRuns {
                                                        job_id: runs_id.clone(),
                                                        profile: runs_prof.clone(),
                                                    },
                                                );
                                            }
                                            cx.notify();
                                        }))
                                        .child("Runs")
                                })
                                .child(
                                    div()
                                        .id(SharedString::from(format!("cron-tog-{i}")))
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(p.surface_keycap))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_secondary))
                                        .on_click(cx.listener(move |this, _, _win, _cx| {
                                            let _ = this.cmd_tx.send(AppCommand::ToggleCron {
                                                job_id: id_toggle.clone(),
                                                paused,
                                                profile: Some(job_profile_tog.clone()),
                                            });
                                        }))
                                        .child(if paused { "Resume" } else { "Pause" }),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("cron-del-{i}")))
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(p.danger_tint))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_danger))
                                        .on_click(cx.listener(move |this, _, _win, _cx| {
                                            let _ = this.cmd_tx.send(AppCommand::DeleteCron {
                                                job_id: id_del.clone(),
                                                profile: Some(job_profile_del.clone()),
                                            });
                                        }))
                                        .child("Delete"),
                                ),
                        )
                    }),
            );
            if view.state.cron_runs_open_id.as_deref() == Some(job.id.as_str()) {
                let runs = view
                    .state
                    .cron_runs_by_job
                    .get(&job.id)
                    .cloned()
                    .unwrap_or_default();
                let mut rbox = div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .ml(px(14.0))
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.canvas))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline));
                if runs.is_empty() {
                    rbox = rbox.child(
                        div()
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_tertiary))
                            .child("No run history recorded yet."),
                    );
                } else {
                    for (ri, r) in runs.iter().take(10).enumerate() {
                        let rsid = r
                            .get("id")
                            .or_else(|| r.get("session_id"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let rtitle = r
                            .get("title")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&rsid)
                            .to_string();
                        let rstatus = r
                            .get("execution_outcome")
                            .and_then(|o| o.get("status"))
                            .and_then(Value::as_str)
                            .unwrap_or("done")
                            .to_string();
                        let rprof = job.profile.clone();
                        rbox = rbox.child(
                            div()
                                .id(SharedString::from(format!("cron-run-hist-{i}-{ri}")))
                                .cursor_pointer()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    if !rsid.is_empty() {
                                        this.state.active_page = ActivePage::Chat;
                                        this.resume_session(&rprof, &rsid, cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_secondary))
                                        .child(rtitle),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.text_tertiary))
                                        .child(rstatus),
                                ),
                        );
                    }
                }
                content = content.child(rbox);
            }
        }
    }

    let n_foc = view.cron_name_input.read(cx).focus_handle.is_focused(window);
    let n_fh = view.cron_name_input.read(cx).focus_handle.clone();
    let s_foc = view.cron_sched_input.read(cx).focus_handle.is_focused(window);
    let s_fh = view.cron_sched_input.read(cx).focus_handle.clone();
    let pr_foc = view.cron_prompt_input.read(cx).focus_handle.is_focused(window);
    let pr_fh = view.cron_prompt_input.read(cx).focus_handle.clone();

    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(page_header("ROUTINES", "Scheduled cron jobs on the active gateway.", p))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("cron-new-name")
                                .cursor_text()
                                .flex_1()
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(if n_foc { p.stroke_brand } else { p.stroke_field }))
                                .track_focus(&n_fh)
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let h = this.cron_name_input.read(cx).focus_handle.clone();
                                    win.focus(&h, cx);
                                }))
                                .on_key_down(cx.listener(|this, ev, win, cx| {
                                    this.cron_name_input.update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                }))
                                .child(crate::primitives::TextInput::interactive_box(&view.cron_name_input, p, n_foc, cx)),
                        )
                        .child(
                            div()
                                .id("cron-new-sched")
                                .cursor_text()
                                .flex_1()
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(if s_foc { p.stroke_brand } else { p.stroke_field }))
                                .track_focus(&s_fh)
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let h = this.cron_sched_input.read(cx).focus_handle.clone();
                                    win.focus(&h, cx);
                                }))
                                .on_key_down(cx.listener(|this, ev, win, cx| {
                                    this.cron_sched_input.update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                }))
                                .child(crate::primitives::TextInput::interactive_box(&view.cron_sched_input, p, s_foc, cx)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("cron-new-prompt")
                                .cursor_text()
                                .flex_1()
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(if pr_foc { p.stroke_brand } else { p.stroke_field }))
                                .track_focus(&pr_fh)
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let h = this.cron_prompt_input.read(cx).focus_handle.clone();
                                    win.focus(&h, cx);
                                }))
                                .on_key_down(cx.listener(|this, ev, win, cx| {
                                    this.cron_prompt_input.update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                }))
                                .child(crate::primitives::TextInput::interactive_box(&view.cron_prompt_input, p, pr_foc, cx)),
                        )
                        .child({
                            let is_editing = view.state.editing_cron.is_some();
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id("cron-add-btn")
                                        .cursor_pointer()
                                        .px(px(12.0))
                                        .py(px(6.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(p.surface_brand))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_on_brand))
                                        .on_click(cx.listener(|this, _, _win, cx| {
                                            let name =
                                                this.cron_name_input.read(cx).text.trim().to_string();
                                            let schedule = this
                                                .cron_sched_input
                                                .read(cx)
                                                .text
                                                .trim()
                                                .to_string();
                                            let prompt = this
                                                .cron_prompt_input
                                                .read(cx)
                                                .text
                                                .trim()
                                                .to_string();
                                            if name.is_empty()
                                                || schedule.is_empty()
                                                || prompt.is_empty()
                                            {
                                                return;
                                            }
                                            let deliver = Some(this.state.cron_deliver_pick.clone());
                                            this.cron_name_input.update(cx, |i, cx| i.clear(cx));
                                            this.cron_sched_input.update(cx, |i, cx| i.clear(cx));
                                            this.cron_prompt_input.update(cx, |i, cx| i.clear(cx));
                                            if let Some((jid, jprof)) =
                                                this.state.editing_cron.take()
                                            {
                                                let _ = this.cmd_tx.send(AppCommand::UpdateCron {
                                                    job_id: jid,
                                                    profile: Some(jprof),
                                                    name,
                                                    schedule,
                                                    prompt,
                                                    deliver,
                                                });
                                            } else {
                                                let _ = this.cmd_tx.send(AppCommand::CreateCron {
                                                    name,
                                                    schedule,
                                                    prompt,
                                                    profile: Some(
                                                        this.state.active_profile.clone(),
                                                    ),
                                                    deliver,
                                                });
                                            }
                                            this.state.cron_deliver_pick = "local".to_string();
                                            cx.notify();
                                        }))
                                        .child(if is_editing { "Save" } else { "+ Add" }),
                                )
                                .when(is_editing, |d| {
                                    d.child(
                                        div()
                                            .id("cron-cancel-edit")
                                            .cursor_pointer()
                                            .px(px(10.0))
                                            .py(px(6.0))
                                            .rounded(px(5.0))
                                            .bg(to_hsla(p.surface_keycap))
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .on_click(cx.listener(|this, _, _win, cx| {
                                                this.state.editing_cron = None;
                                                this.state.cron_deliver_pick = "local".to_string();
                                                this.cron_name_input
                                                    .update(cx, |i, cx| i.clear(cx));
                                                this.cron_sched_input
                                                    .update(cx, |i, cx| i.clear(cx));
                                                this.cron_prompt_input
                                                    .update(cx, |i, cx| i.clear(cx));
                                                cx.notify();
                                            }))
                                            .child("Cancel"),
                                    )
                                })
                        }),
                )
                .child({
                    let mut target_opts: Vec<(String, String)> =
                        vec![("local".to_string(), "Local".to_string())];
                    for t in &view.state.cron_delivery_targets {
                        if let Some(id) = t
                            .get("id")
                            .or_else(|| t.get("target"))
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty() && *s != "local")
                        {
                            let lbl = t
                                .get("label")
                                .or_else(|| t.get("name"))
                                .and_then(Value::as_str)
                                .unwrap_or(id);
                            target_opts.push((id.to_string(), lbl.to_string()));
                        }
                    }
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("Deliver:"),
                        )
                        .children(target_opts.into_iter().enumerate().map(|(ti, (tid, tlbl))| {
                            let active = view.state.cron_deliver_pick == tid;
                            div()
                                .id(SharedString::from(format!("cron-deliv-{ti}")))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(99.0))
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
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(if active {
                                    p.text_brand
                                } else {
                                    p.text_secondary
                                }))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    this.state.cron_deliver_pick = tid.clone();
                                    cx.notify();
                                }))
                                .child(tlbl)
                        }))
                }),
        )
        .when(!view.state.cron_blueprints.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_tertiary))
                            .child("Blueprints:"),
                    )
                    .children(
                        view.state
                            .cron_blueprints
                            .iter()
                            .enumerate()
                            .map(|(bi, bp)| {
                                let bname = bp
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("Template")
                                    .to_string();
                                let bsched = bp
                                    .get("schedule")
                                    .and_then(Value::as_str)
                                    .unwrap_or("0 9 * * *")
                                    .to_string();
                                let bprompt = bp
                                    .get("prompt")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let label = bname.clone();
                                div()
                                    .id(SharedString::from(format!("cron-bp-{bi}")))
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(99.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .border_1()
                                    .border_color(to_hsla(p.stroke_hairline))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .on_click(cx.listener(move |this, _, win, cx| {
                                        this.state.editing_cron = None;
                                        this.cron_name_input
                                            .update(cx, |i, cx| i.set_text(bname.clone(), cx));
                                        this.cron_sched_input
                                            .update(cx, |i, cx| i.set_text(bsched.clone(), cx));
                                        this.cron_prompt_input
                                            .update(cx, |i, cx| i.set_text(bprompt.clone(), cx));
                                        let fh = this.cron_name_input.read(cx).focus_handle.clone();
                                        win.focus(&fh, cx);
                                        cx.notify();
                                    }))
                                    .child(label)
                            }),
                    ),
            )
        })
        .child(
            div()
                .id("cron-refresh")
                .cursor_pointer()
                .w(px(90.0))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .bg(to_hsla(p.surface_keycap))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .on_click(cx.listener(|this, _, _win, _cx| {
                    let _ = this.cmd_tx.send(AppCommand::FetchCron);
                }))
                .child("Refresh"),
        )
        .child(content)
}

#[derive(Debug, Clone, PartialEq)]
struct SkillRow {
    name: String,
    description: String,
    category: String,
    path: Option<String>,
    provenance: String,
    usage: u64,
    enabled: Option<bool>,
    locked: bool,
    revoked: bool,
}

fn skill_row_from_object(obj: &Value, fallback_category: &str) -> Option<SkillRow> {
    let name = obj.get("name").and_then(Value::as_str)?.trim().to_string();
    if name.is_empty() {
        return None;
    }
    let revoked = obj
        .get("revoked")
        .map(|v| v.as_str().is_some_and(|s| !s.is_empty()) || v.as_bool() == Some(true))
        .unwrap_or(false);
    Some(SkillRow {
        name,
        description: obj
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        category: obj
            .get("category")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_category)
            .to_string(),
        path: obj
            .get("path")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        provenance: obj
            .get("provenance")
            .or_else(|| obj.get("origin"))
            .or_else(|| obj.get("source"))
            .and_then(Value::as_str)
            .unwrap_or("local")
            .to_string(),
        usage: obj.get("usage").and_then(Value::as_u64).unwrap_or(0),
        enabled: obj.get("enabled").and_then(Value::as_bool),
        locked: obj.get("locked").and_then(Value::as_bool).unwrap_or(false),
        revoked,
    })
}

/// Normalize every skills payload shape (`GET /api/skills` array, `{skills:[...]}`, or
/// `skills.manage` `{skills:{category:[names]}}`) into sorted rows.
fn parse_skills_rows(data: &Value) -> Vec<SkillRow> {
    let mut rows = Vec::new();
    let list_value = if data.is_array() {
        Some(data)
    } else {
        data.get("skills")
    };
    match list_value {
        Some(Value::Array(items)) => {
            for item in items {
                if let Some(s) = item.as_str() {
                    rows.push(SkillRow {
                        name: s.to_string(),
                        description: String::new(),
                        category: "general".to_string(),
                        path: None,
                        provenance: "local".to_string(),
                        usage: 0,
                        enabled: None,
                        locked: false,
                        revoked: false,
                    });
                } else if let Some(row) = skill_row_from_object(item, "general") {
                    rows.push(row);
                }
            }
        }
        Some(Value::Object(map)) => {
            for (category, names) in map {
                let Some(arr) = names.as_array() else {
                    continue;
                };
                for item in arr {
                    if let Some(s) = item.as_str() {
                        rows.push(SkillRow {
                            name: s.to_string(),
                            description: String::new(),
                            category: category.clone(),
                            path: None,
                            provenance: "local".to_string(),
                            usage: 0,
                            enabled: None,
                            locked: false,
                            revoked: false,
                        });
                    } else if let Some(row) = skill_row_from_object(item, category) {
                        rows.push(row);
                    }
                }
            }
        }
        _ => {}
    }
    rows.sort_by(|a, b| {
        let a_on = a.enabled.unwrap_or(true) && !a.revoked;
        let b_on = b.enabled.unwrap_or(true) && !b.revoked;
        b_on.cmp(&a_on)
            .then_with(|| a.category.to_ascii_lowercase().cmp(&b.category.to_ascii_lowercase()))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    rows
}

fn render_skills(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();
    let q = view.state.skills_filter.trim().to_ascii_lowercase();
    let all_rows = view
        .state
        .skills_data
        .as_ref()
        .map(parse_skills_rows)
        .unwrap_or_default();
    let total = all_rows.len();
    let rows: Vec<SkillRow> = all_rows
        .into_iter()
        .filter(|r| {
            q.is_empty()
                || r.name.to_ascii_lowercase().contains(&q)
                || r.description.to_ascii_lowercase().contains(&q)
                || r.category.to_ascii_lowercase().contains(&q)
                || r.provenance.to_ascii_lowercase().contains(&q)
        })
        .collect();
    let shown = rows.len();
    let sk_foc = view.skills_filter_input.read(cx).focus_handle.is_focused(window);
    let sk_fh = view.skills_filter_input.read(cx).focus_handle.clone();
    let prof_refresh = profile.clone();
    let prof_reload = profile.clone();

    let mut list = div().flex().flex_col().gap(px(6.0));
    if rows.is_empty() {
        list = list.child(
            div()
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child(if view.state.skills_data.is_none() {
                    "Loading skillsâ€¦ click Refresh if nothing appears.".to_string()
                } else if total == 0 {
                    "No skills installed on this profile.".to_string()
                } else {
                    "No skills match your filter.".to_string()
                }),
        );
    } else {
        for (i, row) in rows.into_iter().take(200).enumerate() {
            let enabled = row.enabled.unwrap_or(true) && !row.revoked;
            let toggle_profile = profile.clone();
            let toggle_name = row.name.clone();
            let toggle_path = row.path.clone();
            let can_toggle = row.enabled.is_some() && !row.revoked;
            let (prov_fill, prov_ink) = match row.provenance.as_str() {
                "bundled" => (p.badge_green_fill, p.badge_green_ink),
                "hub" => (p.surface_brand_selected, p.text_brand),
                "external" => (p.badge_amber_fill, p.badge_amber_ink),
                _ => (p.badge_neutral_fill, p.badge_neutral_ink),
            };
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.surface_machine))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(to_hsla(if enabled {
                                                p.text_primary
                                            } else {
                                                p.text_tertiary
                                            }))
                                            .child(row.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(to_hsla(p.surface_keycap))
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(p.text_secondary))
                                            .child(row.category.clone()),
                                    )
                                    .child(
                                        div()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(to_hsla(prov_fill))
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(prov_ink))
                                            .child(row.provenance.clone()),
                                    )
                                    .when(row.usage > 0, |d| {
                                        d.child(
                                            div()
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_quaternary))
                                                .child(format!("{} uses", row.usage)),
                                        )
                                    })
                                    .when(row.locked, |d| {
                                        d.child(
                                            div()
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_quaternary))
                                                .child("locked"),
                                        )
                                    })
                                    .when(row.revoked, |d| {
                                        d.child(
                                            div()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(to_hsla(p.danger_tint))
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_danger))
                                                .child("revoked"),
                                        )
                                    }),
                            )
                            .when(!row.description.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_tertiary))
                                        .truncate()
                                        .child(row.description.clone()),
                                )
                            }),
                    )
                    .child({
                        let p_view = profile.clone();
                        let n_view = row.name.clone();
                        let p_lock = profile.clone();
                        let n_lock = row.name.clone();
                        let is_locked = row.locked;
                        div()
                            .flex()
                            .flex_row()
                            .flex_shrink_0()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .id(SharedString::from(format!("skill-view-{i}")))
                                    .cursor_pointer()
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        this.state.capabilities_tab =
                                            crate::state::CapabilitiesTab::Hub;
                                        let _ = this.cmd_tx.send(AppCommand::FetchSkillContent {
                                            profile: p_view.clone(),
                                            name: n_view.clone(),
                                        });
                                        cx.notify();
                                    }))
                                    .child("View"),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("skill-lock-{i}")))
                                    .cursor_pointer()
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(AppCommand::SetSkillLocked {
                                            profile: p_lock.clone(),
                                            name: n_lock.clone(),
                                            locked: !is_locked,
                                        });
                                    }))
                                    .child(if is_locked { "Unlock" } else { "Lock" }),
                            )
                    })
                    .when(can_toggle, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("skill-tog-{i}")))
                                .flex_shrink_0()
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(if enabled {
                                    p.surface_keycap
                                } else {
                                    p.surface_brand
                                }))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(if enabled {
                                    p.text_primary
                                } else {
                                    p.text_on_brand
                                }))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::ToggleSkill {
                                        profile: toggle_profile.clone(),
                                        name: toggle_name.clone(),
                                        path: toggle_path.clone(),
                                        enabled: !enabled,
                                    });
                                }))
                                .child(if enabled { "Disable" } else { "Enable" }),
                        )
                    }),
            );
        }
    }

    let mut root = div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(page_header(
            "CAPABILITIES",
            "Skills, MCP servers, toolsets, and plugins on the active profile.",
            p,
        ))
        .child(crate::capabilities_page::render_capabilities_tab_bar(view, cx));

    match view.state.capabilities_tab {
        crate::state::CapabilitiesTab::Hub => {
            return root.child(crate::capabilities_page::render_skills_hub_tab(
                view, window, cx,
            ));
        }
        crate::state::CapabilitiesTab::Mcp => {
            return root.child(crate::capabilities_page::render_mcp_tab(view, window, cx));
        }
        crate::state::CapabilitiesTab::Toolsets => {
            return root.child(crate::capabilities_page::render_toolsets_or_plugins_tab(
                view, false, cx,
            ));
        }
        crate::state::CapabilitiesTab::Plugins => {
            return root.child(crate::capabilities_page::render_toolsets_or_plugins_tab(
                view, true, cx,
            ));
        }
        crate::state::CapabilitiesTab::Skills => {}
    }

    root = root
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .id("skills-refresh")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, _cx| {
                            let _ = this.cmd_tx.send(AppCommand::FetchSkills {
                                profile: prof_refresh.clone(),
                            });
                        }))
                        .child("Refresh"),
                )
                .child(
                    div()
                        .id("skills-reload")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_brand))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_on_brand))
                        .on_click(cx.listener(move |this, _, _win, _cx| {
                            let _ = this.cmd_tx.send(AppCommand::ReloadSkills {
                                profile: prof_reload.clone(),
                            });
                        }))
                        .child("Reload skills"),
                )
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(999.0))
                        .bg(to_hsla(p.surface_brand_selected))
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_brand))
                        .child(format!("Profile: {profile}")),
                )
                .child(
                    div()
                        .id("skills-filter-box")
                        .cursor_text()
                        .flex_1()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if sk_foc {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&sk_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            let h = this.skills_filter_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.skills_filter_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(&view.skills_filter_input, p, sk_foc, cx)),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_quaternary))
                        .child(if shown == total {
                            format!("{total} skills")
                        } else {
                            format!("{shown} of {total}")
                        }),
                ),
        );

    if let Some(notice) = &view.state.skills_notice {
        let is_err = {
            let l = notice.to_ascii_lowercase();
            l.contains("error") || l.contains("fail")
        };
        root = root.child(
            div()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(if is_err {
                    p.danger_tint
                } else {
                    p.surface_brand_selected
                }))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(if is_err {
                    p.text_danger
                } else {
                    p.text_brand
                }))
                .child(notice.clone()),
        );
    }

    root.child(list)
}

fn platform_status_badge(plat: &Value, p: &hermes_theme::PortalPalette) -> (String, gpui::Rgba, gpui::Rgba) {
    let relay_exclusive = plat
        .get("relay_exclusive")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let configured = plat
        .get("configured")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let state = plat.get("state").and_then(Value::as_str).unwrap_or("");
    if relay_exclusive {
        return ("Relay".to_string(), p.surface_brand_selected, p.text_brand);
    }
    if !configured || state == "not_configured" {
        return ("Needs setup".to_string(), p.badge_amber_fill, p.badge_amber_ink);
    }
    match state {
        "connected" => ("Connected".to_string(), p.badge_green_fill, p.badge_green_ink),
        "pending_restart" => (
            "Restart needed".to_string(),
            p.badge_amber_fill,
            p.badge_amber_ink,
        ),
        "startup_failed" | "fatal" => (
            "Failed".to_string(),
            p.danger_tint,
            p.text_danger,
        ),
        "disabled" => ("Disabled".to_string(), p.badge_neutral_fill, p.badge_neutral_ink),
        "gateway_stopped" => (
            "Gateway stopped".to_string(),
            p.badge_neutral_fill,
            p.badge_neutral_ink,
        ),
        "" => ("Configured".to_string(), p.badge_neutral_fill, p.badge_neutral_ink),
        other => (
            other.replace('_', " "),
            p.badge_neutral_fill,
            p.badge_neutral_ink,
        ),
    }
}

fn render_platform_card(
    plat: &Value,
    profile: &str,
    expanded: bool,
    p: &hermes_theme::PortalPalette,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let hover = to_hsla(p.surface_hover);
    let id = plat.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let name = plat
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(&id)
        .to_string();
    let desc = plat
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let docs_url = plat
        .get("docs_url")
        .and_then(Value::as_str)
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
        .map(ToString::to_string);
    let enabled = plat.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    let configured = plat
        .get("configured")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let err_msg = plat
        .get("error_message")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string);
    let (badge_lbl, badge_bg, badge_fg) = platform_status_badge(plat, p);

    let id_expand = id.clone();
    let id_toggle = id.clone();
    let id_test = id.clone();
    let prof_toggle = profile.to_string();
    let prof_test = profile.to_string();

    let mut card = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(12.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.surface_machine))
        .border_1()
        .border_color(to_hsla(if expanded {
            p.stroke_brand
        } else {
            p.stroke_hairline
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(to_hsla(p.text_primary))
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .px(px(7.0))
                                        .py(px(1.0))
                                        .rounded(px(999.0))
                                        .bg(to_hsla(badge_bg))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(to_hsla(badge_fg))
                                        .child(badge_lbl),
                                ),
                        )
                        .when(!desc.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .truncate()
                                    .child(desc),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(6.0))
                        .when_some(docs_url, |d, url| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("msg-docs-{id}")))
                                    .cursor_pointer()
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(move |_, _, _| {
                                        let _ = hermes_host::open_external_url(&url);
                                    })
                                    .child("Docs"),
                            )
                        })
                        .when(configured, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("msg-test-{id}")))
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ =
                                            this.cmd_tx.send(AppCommand::TestMessagingPlatform {
                                                profile: prof_test.clone(),
                                                platform_id: id_test.clone(),
                                            });
                                    }))
                                    .child("Test"),
                            )
                        })
                        .when(configured || enabled, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("msg-tog-{id}")))
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(if enabled {
                                        p.surface_keycap
                                    } else {
                                        p.surface_brand
                                    }))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(if enabled {
                                        p.text_primary
                                    } else {
                                        p.text_on_brand
                                    }))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(
                                            AppCommand::ToggleMessagingPlatform {
                                                profile: prof_toggle.clone(),
                                                platform_id: id_toggle.clone(),
                                                enabled: !enabled,
                                            },
                                        );
                                    }))
                                    .child(if enabled { "Disable" } else { "Enable" }),
                            )
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("msg-det-{id}")))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    if this.state.expanded_platform_id.as_deref()
                                        == Some(id_expand.as_str())
                                    {
                                        this.state.expanded_platform_id = None;
                                    } else {
                                        this.state.expanded_platform_id = Some(id_expand.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(if expanded { "Hide" } else { "Details" }),
                        ),
                ),
        );

    if let Some(msg) = err_msg {
        card = card.child(
            div()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .bg(to_hsla(p.danger_tint))
                .text_size(hermes_theme::ui_px(11.0))
                .text_color(to_hsla(p.text_danger))
                .child(msg),
        );
    }

    if expanded {
        let mut details = div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .pt(px(6.0))
            .border_t_1()
            .border_color(to_hsla(p.stroke_divider));
        if let Some(hc) = plat
            .get("home_channel")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            details = details.child(
                div()
                    .font_family(FONT_MONO)
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(p.text_secondary))
                    .child(format!("Home channel: {hc}")),
            );
        }
        if let Some(ing) = plat
            .get("ingress_url")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            details = details.child(
                div()
                    .font_family(FONT_MONO)
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(p.text_tertiary))
                    .child(format!("Ingress: {ing}")),
            );
        }
        if let Some(env_vars) = plat.get("env_vars").and_then(Value::as_array) {
            for ev in env_vars {
                let key = ev.get("key").and_then(Value::as_str).unwrap_or("").to_string();
                let is_set = ev.get("is_set").and_then(Value::as_bool).unwrap_or(false);
                let required = ev.get("required").and_then(Value::as_bool).unwrap_or(false);
                let preview = ev
                    .get("redacted_value")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                details = details.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.canvas))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_primary))
                                        .truncate()
                                        .child(key),
                                )
                                .when(required, |d| {
                                    d.child(
                                        div()
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(p.text_quaternary))
                                            .child("required"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(6.0))
                                .when_some(preview, |d, val| {
                                    d.child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_tertiary))
                                            .child(val),
                                    )
                                })
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(to_hsla(if is_set {
                                            p.badge_green_fill
                                        } else if required {
                                            p.badge_amber_fill
                                        } else {
                                            p.badge_neutral_fill
                                        }))
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(if is_set {
                                            p.badge_green_ink
                                        } else if required {
                                            p.badge_amber_ink
                                        } else {
                                            p.badge_neutral_ink
                                        }))
                                        .child(if is_set { "Set" } else { "Missing" }),
                                ),
                        ),
                );
            }
        }
        card = card.child(details);
    }

    card
}

fn render_messaging(view: &HermesAppView, cx: &mut Context<HermesAppView>) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();
    let profile_refresh = profile.clone();

    let mut root = div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(page_header(
            "MESSAGING",
            "Gateway messaging channels, pairing requests, and linked credentials.",
            p,
        ))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .id("msg-refresh")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, _cx| {
                            let _ = this.cmd_tx.send(AppCommand::FetchMessaging {
                                profile: profile_refresh.clone(),
                            });
                        }))
                        .child("Refresh"),
                )
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(999.0))
                        .bg(to_hsla(p.surface_brand_selected))
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_brand))
                        .child(format!("Profile: {profile}")),
                ),
        );

    if let Some(notice) = &view.state.messaging_notice {
        let is_err = {
            let l = notice.to_ascii_lowercase();
            l.contains("error") || l.contains("fail")
        };
        root = root.child(
            div()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(if is_err {
                    p.danger_tint
                } else {
                    p.surface_brand_selected
                }))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(if is_err {
                    p.text_danger
                } else {
                    p.text_brand
                }))
                .child(notice.clone()),
        );
    }

    match view.state.messaging_data.as_ref() {
        None => {
            root = root.child(
                div()
                    .p(px(14.0))
                    .rounded(px(8.0))
                    .bg(to_hsla(p.surface_machine))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .child("Click Refresh to load messaging channels."),
            );
        }
        Some(data) => {
            if let Some(err) = data.get("error").and_then(Value::as_str) {
                root = root.child(
                    div()
                        .p(px(12.0))
                        .rounded(px(8.0))
                        .bg(to_hsla(p.danger_tint))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_danger))
                        .child(err.to_string()),
                );
            } else if let Some(platforms) = data.get("platforms").and_then(Value::as_array) {
                let mut configured = Vec::new();
                let mut available = Vec::new();
                for plat in platforms {
                    let is_set_up = plat
                        .get("configured")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                        || plat
                            .get("relay_exclusive")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                    if is_set_up {
                        configured.push(plat);
                    } else {
                        available.push(plat);
                    }
                }
                configured.sort_by_key(|pl| {
                    let rank = match pl.get("state").and_then(Value::as_str) {
                        Some("connected") => 0,
                        Some("startup_failed") | Some("fatal") => 1,
                        Some("pending_restart") => 2,
                        _ => 3,
                    };
                    (rank, pl.get("name").and_then(Value::as_str).unwrap_or(""))
                });

                if !configured.is_empty() {
                    let mut sec = div().flex().flex_col().gap(px(8.0)).child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.text_secondary))
                            .child(format!("Configured channels ({})", configured.len())),
                    );
                    for plat in configured {
                        let pid = plat.get("id").and_then(Value::as_str).unwrap_or("");
                        let exp = view.state.expanded_platform_id.as_deref() == Some(pid);
                        sec = sec.child(render_platform_card(plat, &profile, exp, p, cx));
                    }
                    root = root.child(sec);
                }

                if !available.is_empty() {
                    let mut sec = div().flex().flex_col().gap(px(8.0)).child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.text_secondary))
                            .child(format!("Available channels ({})", available.len())),
                    );
                    for plat in available {
                        let pid = plat.get("id").and_then(Value::as_str).unwrap_or("");
                        let exp = view.state.expanded_platform_id.as_deref() == Some(pid);
                        sec = sec.child(render_platform_card(plat, &profile, exp, p, cx));
                    }
                    root = root.child(sec);
                }
            }
        }
    }

    // Pairing card
    if let Some(pairing) = view.state.pairing_data.as_ref() {
        let pending = pairing
            .get("pending")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let approved = pairing
            .get("approved")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !pending.is_empty() || !approved.is_empty() {
            let mut card = div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Pairing"),
                );
            for (i, row) in pending.iter().enumerate() {
                let plat = row.get("platform").and_then(Value::as_str).unwrap_or("").to_string();
                let req_id = row
                    .get("request_id")
                    .or_else(|| row.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let user = row
                    .get("display_name")
                    .or_else(|| row.get("username"))
                    .or_else(|| row.get("user_id"))
                    .and_then(Value::as_str)
                    .unwrap_or("Pending user")
                    .to_string();
                let prof_app = profile.clone();
                card = card.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .p(px(8.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.canvas))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .child(format!("{plat} Ã‚Â· {user}")),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("pair-app-{i}")))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::ApprovePairing {
                                        profile: prof_app.clone(),
                                        platform: plat.clone(),
                                        request_id: req_id.clone(),
                                    });
                                }))
                                .child("Approve"),
                        ),
                );
            }
            for (i, row) in approved.iter().enumerate() {
                let plat = row.get("platform").and_then(Value::as_str).unwrap_or("").to_string();
                let uid = row.get("user_id").and_then(Value::as_str).unwrap_or("").to_string();
                let label = row
                    .get("display_name")
                    .or_else(|| row.get("username"))
                    .and_then(Value::as_str)
                    .unwrap_or(&uid)
                    .to_string();
                let prof_rev = profile.clone();
                card = card.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .p(px(8.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.canvas))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_secondary))
                                .child(format!("{plat} Ã‚Â· {label}")),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("pair-rev-{i}")))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.danger_tint))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_danger))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::RevokePairing {
                                        profile: prof_rev.clone(),
                                        platform: plat.clone(),
                                        user_id: uid.clone(),
                                    });
                                }))
                                .child("Revoke"),
                        ),
                );
            }
            root = root.child(card);
        }
    }

    // Connectors card (structured rows)
    if let Some(conn) = view.state.connectors_data.as_ref() {
        let items = conn
            .get("connectors")
            .or_else(|| conn.get("items"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !items.is_empty() {
            let mut card = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("Connectors ({})", items.len())),
                );
            for item in items.iter().take(40) {
                let title = item
                    .get("name")
                    .or_else(|| item.get("label"))
                    .or_else(|| item.get("slug"))
                    .and_then(Value::as_str)
                    .unwrap_or("Connector")
                    .to_string();
                let connected = item
                    .get("connected")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || item.get("status").and_then(Value::as_str) == Some("connected");
                card = card.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.canvas))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .child(title),
                        )
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(if connected {
                                    p.badge_green_fill
                                } else {
                                    p.badge_neutral_fill
                                }))
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(if connected {
                                    p.badge_green_ink
                                } else {
                                    p.badge_neutral_ink
                                }))
                                .child(if connected { "Connected" } else { "Available" }),
                        ),
                );
            }
            root = root.child(card);
        }
    }

    // Credential Vault card (metadata only Ã¢â‚¬â€ no raw JSON, no secrets)
    if let Some(vault) = view.state.vault_data.as_ref() {
        let items = vault
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(14.0))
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
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Credential Vault ({})", items.len())),
                    )
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_quaternary))
                            .child("Metadata only"),
                    ),
            );
        if items.is_empty() {
            card = card.child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .child("No saved logins."),
            );
        } else {
            for item in items {
                let label = item
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or("Saved item")
                    .to_string();
                let kind = item
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("item")
                    .to_string();
                let backend = item
                    .get("backend")
                    .and_then(Value::as_str)
                    .unwrap_or("local")
                    .to_string();
                let identifier = item.get("identifier").and_then(Value::as_str).unwrap_or("");
                let origin = item.get("origin").and_then(Value::as_str).unwrap_or("");
                let mut meta_parts = Vec::new();
                if !identifier.is_empty() {
                    meta_parts.push(identifier);
                }
                if !origin.is_empty() {
                    meta_parts.push(origin);
                }
                let subtitle = meta_parts.join(" Ã‚Â· ");

                card = card.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.canvas))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(hermes_theme::ui_px(TYPE_META))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(to_hsla(p.text_primary))
                                                .truncate()
                                                .child(label),
                                        )
                                        .child(
                                            div()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(to_hsla(p.surface_keycap))
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_tertiary))
                                                .child(kind),
                                        ),
                                )
                                .when(!subtitle.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_tertiary))
                                            .truncate()
                                            .child(subtitle),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.badge_neutral_fill))
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.badge_neutral_ink))
                                .child(backend),
                        ),
                );
            }
        }
        root = root.child(card);
    }

    root
}

#[cfg(test)]
mod skills_tests {
    use super::*;

    #[test]
    fn parse_skills_rows_handles_http_array_and_rpc_category_map() {
        let http = serde_json::json!([
            { "name": "zeta", "description": "z", "category": "dev", "enabled": false, "provenance": "hub" },
            { "name": "alpha", "description": "a", "category": "dev", "enabled": true, "provenance": "bundled", "usage": 3 }
        ]);
        let rows = parse_skills_rows(&http);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "alpha");
        assert_eq!(rows[0].usage, 3);
        assert_eq!(rows[1].enabled, Some(false));

        let rpc = serde_json::json!({ "skills": { "research": ["web", "arxiv"], "ops": ["deploy"] } });
        let rows = parse_skills_rows(&rpc);
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().any(|r| r.name == "deploy" && r.category == "ops"));
        assert!(rows.iter().all(|r| r.enabled.is_none()));

        let wrapped = serde_json::json!({ "skills": [ { "name": "one" }, "two" ] });
        assert_eq!(parse_skills_rows(&wrapped).len(), 2);
        assert!(parse_skills_rows(&serde_json::json!({ "error": "x" })).is_empty());
    }
}
