use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px, rgb};
use hermes_theme::{FONT_MONO, TYPE_BODY, TYPE_META, to_hsla};
use serde_json::Value;

use crate::app_view::HermesAppView;
use crate::bridge::AppCommand;
use crate::pages::page_header;
use crate::shell_sidebar::render_bot_avatar;
use crate::state::ActivePage;

const BOT_COLORS: &[(&str, &str)] = &[
    ("Blue", "#2a4bf0"),
    ("Violet", "#6d28d9"),
    ("Pink", "#b0124f"),
    ("Teal", "#0f766e"),
    ("Orange", "#a33f00"),
    ("Emerald", "#047857"),
    ("Indigo", "#3730a3"),
    ("Slate", "#475569"),
];

fn parse_swatch(hex: &str) -> gpui::Rgba {
    let trimmed = hex.trim().trim_start_matches('#');
    u32::from_str_radix(trimmed, 16)
        .map(rgb)
        .unwrap_or_else(|_| rgb(0x2a4bf0))
}

fn input_field(
    id: &'static str,
    input: &gpui::Entity<crate::primitives::TextInput>,
    window: &mut Window,
    p: &hermes_theme::PortalPalette,
    multiline: bool,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let fh = input.read(cx).focus_handle.clone();
    let focused = fh.is_focused(window);
    let inp_key = input.clone();
    let inp_click = input.clone();
    div()
        .id(id)
        .cursor_text()
        .track_focus(&fh)
        .on_key_down(cx.listener(move |_this, ev, win, cx| {
            inp_key.update(cx, |i, cx| i.handle_key_down(ev, win, cx));
        }))
        .on_click(cx.listener(move |_this, _, win, cx| {
            let h = inp_click.read(cx).focus_handle.clone();
            win.focus(&h, cx);
        }))
        .w_full()
        .when(multiline, |d| d.min_h(px(72.0)).max_h(px(160.0)))
        .when(!multiline, |d| d.h(px(34.0)))
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .bg(to_hsla(p.surface_keycap))
        .border_1()
        .border_color(to_hsla(if focused {
            p.stroke_brand
        } else {
            p.stroke_hairline
        }))
        .flex()
        .when(!multiline, |d| d.items_center())
        .overflow_hidden()
        .child(crate::primitives::TextInput::interactive_box(
            input, p, focused, cx,
        ))
}

pub fn render_agents_page(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let selected = view
        .state
        .editing_profile
        .clone()
        .unwrap_or_else(|| view.state.active_profile.clone());
    let selected_row = view.state.profiles.iter().find(|r| r.name == selected);
    let is_default = selected_row.is_some_and(|r| r.is_default || r.name == "default");

    let profile_pills = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(6.0))
        .children(view.state.profiles.iter().map(|prof| {
            let active = prof.name == selected;
            let pname = prof.name.clone();
            let pname_edit = pname.clone();
            let label = prof.display_label();
            let swatch = prof
                .bot_meta_color()
                .map(parse_swatch)
                .unwrap_or_else(|| rgb(0x2a4bf0));
            div()
                .id(SharedString::from(format!("bot-sel-{pname}")))
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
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
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.state.editing_profile = Some(pname_edit.clone());
                    this.state.bot_status_msg = None;
                    if let Some(row) = this.state.profiles.iter().find(|r| r.name == pname_edit) {
                        this.state.bot_model_pick = row.model.clone().unwrap_or_default();
                        this.state.bot_provider_pick = row.provider.clone().unwrap_or_default();
                    }
                    let _ = this.cmd_tx.send(AppCommand::DescribeProfile {
                        name: pname_edit.clone(),
                    });
                    cx.notify();
                }))
                .child(render_bot_avatar(
                    view.state.profile_avatars.get(&pname),
                    &label,
                    swatch,
                    18.0,
                    4.0,
                ))
                .child(
                    div()
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(p.text_primary))
                        .child(label),
                )
        }));

    let detail_summary = view.state.profile_detail.as_ref().map(|d| {
        let model_str = d
            .model
            .get("default")
            .and_then(Value::as_str)
            .unwrap_or("inherited");
        let skills_on = d
            .skills
            .iter()
            .filter(|s| s.get("enabled").and_then(Value::as_bool).unwrap_or(true))
            .count();
        let toolsets_on = d
            .toolsets
            .iter()
            .filter(|t| t.get("enabled").and_then(Value::as_bool).unwrap_or(true))
            .count();
        let mcp_on = d
            .mcp_servers
            .iter()
            .filter(|m| m.get("enabled").and_then(Value::as_bool).unwrap_or(true))
            .count();
        format!("Model: {model_str} · {skills_on} skills · {toolsets_on} toolsets · {mcp_on} MCP")
    });

    let color_swatches = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(6.0))
        .children(BOT_COLORS.iter().map(|(label, hex)| {
            let active = view.state.bot_color_pick.eq_ignore_ascii_case(hex);
            let hex_s = (*hex).to_string();
            div()
                .id(SharedString::from(format!("bot-col-{label}")))
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(5.0))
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
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.state.bot_color_pick = hex_s.clone();
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(10.0))
                        .h(px(10.0))
                        .rounded_full()
                        .bg(to_hsla(parse_swatch(hex))),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(to_hsla(p.text_primary))
                        .child(*label),
                )
        }));

    let save_name = selected.clone();
    let open_chat_name = selected.clone();
    let del_name = selected.clone();
    let photo_set_name = selected.clone();
    let photo_rm_name = selected.clone();
    let selected_label = selected_row
        .map(|r| r.display_label())
        .unwrap_or_else(|| selected.clone());
    let selected_color = selected_row
        .and_then(|r| r.bot_meta_color())
        .map(parse_swatch)
        .unwrap_or_else(|| parse_swatch(&view.state.bot_color_pick));
    let selected_has_avatar = selected_row.is_some_and(|r| r.has_avatar)
        || view.state.profile_avatars.contains_key(&selected);

    div()
        .flex()
        .flex_col()
        .gap(px(18.0))
        .child(page_header(
            "AGENTS",
            "Create, customize, and open canonical Bot Chats across your profiles.",
            p,
        ))
        .when_some(view.state.bot_status_msg.clone(), |d, msg| {
            d.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.surface_brand_selected))
                    .text_size(px(TYPE_META))
                    .text_color(to_hsla(p.text_primary))
                    .child(msg),
            )
        })
        .child(profile_pills)
        .when(
            view.state
                .screen_status_by_profile
                .get(&selected)
                .and_then(|v| v.get("running"))
                .and_then(serde_json::Value::as_bool)
                == Some(true),
            |d| {
                let thumb = view.state.screen_thumbnails.get(&selected).cloned();
                let open_prof = selected.clone();
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .p(px(12.0))
                        .rounded(px(8.0))
                        .bg(to_hsla(p.surface_machine))
                        .border_1()
                        .border_color(to_hsla(p.stroke_brand))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .when_some(thumb, |d, src| {
                                    d.child(
                                        div()
                                            .w(px(96.0))
                                            .h(px(54.0))
                                            .rounded(px(4.0))
                                            .overflow_hidden()
                                            .child(gpui::img(src).w_full().h_full()),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child("Live bot screen active"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(to_hsla(p.text_tertiary))
                                                .child("Open the Screen tab to view or take over."),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("bot-open-screen")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(px(TYPE_META))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(move |this, _, win, cx| {
                                    this.state.active_profile = open_prof.clone();
                                    this.state.active_page = ActivePage::Chat;
                                    this.state.right_open = true;
                                    this.select_right_tab(
                                        crate::state::RightPaneTab::Screen,
                                        win,
                                        cx,
                                    );
                                }))
                                .child("Open Screen"),
                        ),
                )
            },
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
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
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .child(render_bot_avatar(
                                    view.state.profile_avatars.get(&selected),
                                    &selected_label,
                                    selected_color,
                                    44.0,
                                    8.0,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_size(px(TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(to_hsla(p.text_primary))
                                                .child(format!("Edit bot: {selected}")),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .id("bot-set-photo")
                                                        .cursor_pointer()
                                                        .px(px(8.0))
                                                        .py(px(3.0))
                                                        .rounded(px(4.0))
                                                        .bg(to_hsla(p.surface_keycap))
                                                        .text_size(px(11.0))
                                                        .text_color(to_hsla(p.text_secondary))
                                                        .hover(move |s| s.bg(hover))
                                                        .on_click(cx.listener(
                                                            move |this, _, _win, cx| {
                                                                this.prompt_avatar_image(
                                                                    photo_set_name.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child("Set photo"),
                                                )
                                                .when(selected_has_avatar, |d| {
                                                    d.child(
                                                        div()
                                                            .id("bot-rm-photo")
                                                            .cursor_pointer()
                                                            .px(px(8.0))
                                                            .py(px(3.0))
                                                            .rounded(px(4.0))
                                                            .bg(to_hsla(p.danger_tint))
                                                            .text_size(px(11.0))
                                                            .text_color(to_hsla(p.text_danger))
                                                            .on_click(cx.listener(
                                                                move |this, _, _win, cx| {
                                                                    let _ = this.cmd_tx.send(
                                                                        AppCommand::SetProfileAvatar {
                                                                            name: photo_rm_name
                                                                                .clone(),
                                                                            path: None,
                                                                        },
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child("Remove photo"),
                                                    )
                                                }),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("bot-open-canonical")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(px(TYPE_META))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    this.state.active_page = ActivePage::Chat;
                                    this.open_profile(&open_chat_name, cx);
                                }))
                                .child("Open Bot Chat"),
                        ),
                )
                .when_some(detail_summary, |d, sum| {
                    d.child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.0))
                            .text_color(to_hsla(p.text_tertiary))
                            .child(sum),
                    )
                })
                .child(
                    div()
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .child("Default model"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_field))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(FONT_MONO)
                                .text_size(px(TYPE_META))
                                .text_color(to_hsla(if view.state.bot_model_pick.is_empty() {
                                    p.text_tertiary
                                } else {
                                    p.text_primary
                                }))
                                .child(if view.state.bot_model_pick.is_empty() {
                                    "Inherited".to_string()
                                } else if view.state.bot_provider_pick.is_empty() {
                                    view.state.bot_model_pick.clone()
                                } else {
                                    format!(
                                        "{} / {}",
                                        view.state.bot_provider_pick, view.state.bot_model_pick
                                    )
                                }),
                        )
                        .child(
                            div()
                                .id("bot-pick-model")
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_selected))
                                .text_size(px(11.0))
                                .text_color(to_hsla(p.text_primary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.open_bot_model_picker(win, cx);
                                }))
                                .child("Choose model…"),
                        ),
                )
                .child(div().text_size(px(TYPE_META)).text_color(to_hsla(p.text_secondary)).child("Display title"))
                .child(input_field("bot-title-inp", &view.bot_title_input, window, p, false, cx))
                .child(div().text_size(px(TYPE_META)).text_color(to_hsla(p.text_secondary)).child("Badge color"))
                .child(color_swatches)
                .child(div().text_size(px(TYPE_META)).text_color(to_hsla(p.text_secondary)).child("Description"))
                .child(input_field("bot-desc-inp", &view.bot_desc_input, window, p, false, cx))
                .child(div().text_size(px(TYPE_META)).text_color(to_hsla(p.text_secondary)).child("SOUL.md instructions"))
                .child(input_field("bot-soul-inp", &view.bot_soul_input, window, p, true, cx))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .pt(px(4.0))
                        .child(
                            div()
                                .id("bot-save-btn")
                                .cursor_pointer()
                                .px(px(14.0))
                                .py(px(7.0))
                                .rounded(px(6.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(px(TYPE_META))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    let title = this.bot_title_input.read(cx).text.trim().to_string();
                                    let desc = this.bot_desc_input.read(cx).text.trim().to_string();
                                    let soul = this.bot_soul_input.read(cx).text.clone();
                                    let color = (!this.state.bot_color_pick.is_empty())
                                        .then(|| this.state.bot_color_pick.clone());
                                    let exp_rev = this
                                        .state
                                        .profiles
                                        .iter()
                                        .find(|r| r.name == save_name)
                                        .and_then(|r| r.ui_meta_revisions.as_ref())
                                        .and_then(|m| m.get("hermes-bots"))
                                        .and_then(Value::as_u64);
                                    let model = (!this.state.bot_model_pick.trim().is_empty())
                                        .then(|| this.state.bot_model_pick.trim().to_string());
                                    let provider = (!this.state.bot_provider_pick.trim().is_empty())
                                        .then(|| this.state.bot_provider_pick.trim().to_string());
                                    let _ = this.cmd_tx.send(AppCommand::ConfigureProfile {
                                        name: save_name.clone(),
                                        title: (!title.is_empty()).then_some(title),
                                        color,
                                        description: Some(desc),
                                        soul: Some(soul),
                                        model,
                                        provider,
                                        expected_revision: exp_rev,
                                    });
                                    this.state.bot_status_msg = Some(format!("Saving {save_name}…"));
                                    cx.notify();
                                }))
                                .child("Save changes"),
                        )
                        .when(!is_default, |d| {
                            d.child(
                                div()
                                    .id("bot-del-btn")
                                    .cursor_pointer()
                                    .px(px(12.0))
                                    .py(px(7.0))
                                    .rounded(px(6.0))
                                    .bg(to_hsla(p.badge_red_fill))
                                    .text_size(px(TYPE_META))
                                    .text_color(to_hsla(p.badge_red_ink))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        let _ = this.cmd_tx.send(AppCommand::DeleteProfile {
                                            name: del_name.clone(),
                                        });
                                        this.state.bot_status_msg =
                                            Some(format!("Deleting {del_name}…"));
                                        cx.notify();
                                    }))
                                    .child("Delete bot"),
                            )
                        }),
                ),
        )
        .child(
            div()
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
                        .text_size(px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_primary))
                        .child("Create new bot"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().flex_1().child(input_field(
                            "bot-new-name",
                            &view.bot_name_input,
                            window,
                            p,
                            false,
                            cx,
                        )))
                        .child(
                            div()
                                .id("bot-create-btn")
                                .cursor_pointer()
                                .px(px(14.0))
                                .py(px(7.0))
                                .rounded(px(6.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(px(TYPE_META))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    let raw_name = this.bot_name_input.read(cx).text.trim().to_string();
                                    if raw_name.is_empty() {
                                        return;
                                    }
                                    let slug = raw_name
                                        .to_ascii_lowercase()
                                        .replace(' ', "-")
                                        .chars()
                                        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                                        .collect::<String>();
                                    if slug.is_empty() {
                                        this.state.bot_status_msg =
                                            Some("Bot name must contain letters or digits.".to_string());
                                        cx.notify();
                                        return;
                                    }
                                    let _ = this.cmd_tx.send(AppCommand::CreateProfile {
                                        name: slug.clone(),
                                        description: String::new(),
                                        soul: String::new(),
                                        model: None,
                                        provider: None,
                                    });
                                    this.bot_name_input.update(cx, |i, cx| i.clear(cx));
                                    this.state.bot_status_msg = Some(format!("Creating {slug}…"));
                                    cx.notify();
                                }))
                                .child("+ Create"),
                        ),
                ),
        )
}

pub fn render_groups_page(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let can_create = view
        .state
        .groups_caps
        .as_ref()
        .is_some_and(|c| c.supports("groups.create"));
    let can_send = view
        .state
        .groups_caps
        .as_ref()
        .is_some_and(|c| c.supports("groups.send"));
    let seatable: Vec<String> = view
        .state
        .groups_caps
        .as_ref()
        .and_then(|c| c.seatable_profiles.clone())
        .unwrap_or_else(|| view.state.profiles.iter().map(|r| r.name.clone()).collect());

    let active_room = view
        .state
        .active_group_id
        .as_ref()
        .and_then(|id| view.state.group_rooms.iter().find(|r| &r.room_id == id));

    let mut page = div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(page_header(
            "GROUPS",
            "Hosted multi-bot rooms backed by canonical groups.* RPCs.",
            p,
        ))
        .when_some(view.state.group_status_msg.clone(), |d, msg| {
            d.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.surface_brand_selected))
                    .text_size(px(TYPE_META))
                    .text_color(to_hsla(p.text_primary))
                    .child(msg),
            )
        });

    if can_create {
        let member_pills = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(6.0))
            .children(seatable.into_iter().map(|name| {
                let picked = view.state.new_group_members.contains(&name);
                let n = name.clone();
                div()
                    .id(SharedString::from(format!("grp-pick-{name}")))
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(if picked {
                        p.surface_brand_selected
                    } else {
                        p.surface_keycap
                    }))
                    .border_1()
                    .border_color(to_hsla(if picked {
                        p.stroke_brand
                    } else {
                        p.stroke_hairline
                    }))
                    .text_size(px(11.0))
                    .text_color(to_hsla(p.text_primary))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        if this.state.new_group_members.contains(&n) {
                            this.state.new_group_members.remove(&n);
                        } else {
                            this.state.new_group_members.insert(n.clone());
                        }
                        cx.notify();
                    }))
                    .child(name)
            }));

        page = page.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(member_pills)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().flex_1().child(input_field(
                            "grp-new-name",
                            &view.group_name_input,
                            window,
                            p,
                            false,
                            cx,
                        )))
                        .child(
                            div()
                                .id("grp-create-btn")
                                .cursor_pointer()
                                .px(px(12.0))
                                .py(px(7.0))
                                .rounded(px(6.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(px(TYPE_META))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    let name = this.group_name_input.read(cx).text.trim().to_string();
                                    let members: Vec<String> =
                                        this.state.new_group_members.iter().cloned().collect();
                                    if name.is_empty() || members.is_empty() {
                                        this.state.group_status_msg =
                                            Some("Enter a room name and select at least one bot.".into());
                                        cx.notify();
                                        return;
                                    }
                                    let _ = this
                                        .cmd_tx
                                        .send(AppCommand::CreateGroup { name, members });
                                    this.group_name_input.update(cx, |i, cx| i.clear(cx));
                                    this.state.new_group_members.clear();
                                    cx.notify();
                                }))
                                .child("+ New Room"),
                        ),
                ),
        );
    }

    let room_pills = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(6.0))
        .children(view.state.group_rooms.iter().map(|room| {
            let active = view.state.active_group_id.as_deref() == Some(room.room_id.as_str());
            let rid = room.room_id.clone();
            div()
                .id(SharedString::from(format!("grp-room-{}", room.room_id)))
                .cursor_pointer()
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
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.state.active_group_id = Some(rid.clone());
                    let _ = this.cmd_tx.send(AppCommand::OpenGroup {
                        room_id: rid.clone(),
                    });
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(p.text_primary))
                        .child(format!("{} ({})", room.name, room.members.len())),
                )
        }));

    page = page.child(room_pills);

    if let Some(room) = active_room {
        let rid_stop = room.room_id.clone();
        let rid_disband = room.room_id.clone();
        let rid_send = room.room_id.clone();
        let events = view
            .state
            .group_events
            .get(&room.room_id)
            .cloned()
            .unwrap_or_default();

        let mut feed = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(8.0))
            .bg(to_hsla(p.surface_machine))
            .border_1()
            .border_color(to_hsla(p.stroke_hairline));

        if events.is_empty() {
            feed = feed.child(
                div()
                    .text_size(px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .child("No messages yet in this room."),
            );
        } else {
            for ev in events {
                let sender = ev
                    .actor
                    .display_name
                    .clone()
                    .or_else(|| ev.actor.profile.clone())
                    .unwrap_or_else(|| ev.actor.kind.clone());
                let body = ev
                    .payload
                    .get("text")
                    .and_then(Value::as_str)
                    .or_else(|| ev.payload.get("content").and_then(Value::as_str))
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("[{}]", ev.kind));
                feed = feed.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .pb(px(6.0))
                        .border_b_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.text_brand))
                                .child(sender),
                        )
                        .child(
                            div()
                                .text_size(px(TYPE_BODY))
                                .text_color(to_hsla(p.text_primary))
                                .child(body),
                        ),
                );
            }
        }

        page = page.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.text_primary))
                                .child(room.name.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id("grp-stop")
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(p.surface_keycap))
                                        .text_size(px(11.0))
                                        .text_color(to_hsla(p.text_secondary))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            let _ = this.cmd_tx.send(AppCommand::StopGroup {
                                                room_id: rid_stop.clone(),
                                            });
                                            cx.notify();
                                        }))
                                        .child("Stop"),
                                )
                                .child(
                                    div()
                                        .id("grp-disband")
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(p.badge_red_fill))
                                        .text_size(px(11.0))
                                        .text_color(to_hsla(p.badge_red_ink))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            let _ = this.cmd_tx.send(AppCommand::DisbandGroup {
                                                room_id: rid_disband.clone(),
                                            });
                                            cx.notify();
                                        }))
                                        .child("Disband"),
                                ),
                        ),
                )
                .child(feed)
                .when(can_send, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_end()
                            .gap(px(8.0))
                            .child(div().flex_1().child(input_field(
                                "grp-msg-inp",
                                &view.group_msg_input,
                                window,
                                p,
                                true,
                                cx,
                            )))
                            .child(
                                div()
                                    .id("grp-send-btn")
                                    .cursor_pointer()
                                    .px(px(14.0))
                                    .py(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(to_hsla(p.surface_brand))
                                    .text_size(px(TYPE_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.text_on_brand))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        let text =
                                            this.group_msg_input.read(cx).text.trim().to_string();
                                        if text.is_empty() {
                                            return;
                                        }
                                        this.group_msg_input.update(cx, |i, cx| i.clear(cx));
                                        let _ = this.cmd_tx.send(AppCommand::SendGroupMessage {
                                            room_id: rid_send.clone(),
                                            text,
                                        });
                                        cx.notify();
                                    }))
                                    .child("Send"),
                            ),
                    )
                }),
        );
    } else if view.state.group_rooms.is_empty() {
        page = page.child(
            div()
                .text_size(px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child(if view.state.groups_caps.is_none() {
                    "Hosted groups not available on this gateway."
                } else {
                    "No group rooms yet. Create one above."
                }),
        );
    }

    page
}

const KANBAN_LANES: &[(&str, &str)] = &[
    ("backlog", "Backlog"),
    ("todo", "To Do"),
    ("running", "Running"),
    ("review", "Review"),
    ("done", "Done"),
];

pub fn render_board_page(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let slug = view.state.kanban_slug.clone();
    let slug_refresh = slug.clone();
    let slug_add = slug.clone();

    let tasks: Vec<Value> = view
        .state
        .kanban_board
        .as_ref()
        .and_then(|b| {
            b.get("tasks")
                .and_then(Value::as_array)
                .cloned()
                .or_else(|| {
                    b.get("columns").and_then(Value::as_array).map(|cols| {
                        cols.iter()
                            .flat_map(|c| {
                                c.get("tasks")
                                    .and_then(Value::as_array)
                                    .cloned()
                                    .unwrap_or_default()
                            })
                            .collect()
                    })
                })
        })
        .unwrap_or_default();

    let board_bar = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .id("kb-board-default")
                .cursor_pointer()
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .bg(to_hsla(if slug.is_empty() {
                    p.surface_brand_selected
                } else {
                    p.surface_keycap
                }))
                .text_size(px(11.0))
                .text_color(to_hsla(if slug.is_empty() {
                    p.text_brand
                } else {
                    p.text_secondary
                }))
                .on_click(cx.listener(|this, _, _win, cx| {
                    this.state.kanban_slug.clear();
                    let _ = this.cmd_tx.send(AppCommand::FetchKanban {
                        board: String::new(),
                    });
                    cx.notify();
                }))
                .child("Default"),
        )
        .children(view.state.kanban_boards.iter().enumerate().map(|(bi, b)| {
            let b_slug = b
                .get("slug")
                .or_else(|| b.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let b_name = b
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&b_slug)
                .to_string();
            let active = !b_slug.is_empty() && slug == b_slug;
            div()
                .id(SharedString::from(format!("kb-board-{bi}")))
                .cursor_pointer()
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .bg(to_hsla(if active {
                    p.surface_brand_selected
                } else {
                    p.surface_keycap
                }))
                .text_size(px(11.0))
                .text_color(to_hsla(if active {
                    p.text_brand
                } else {
                    p.text_secondary
                }))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.state.kanban_slug = b_slug.clone();
                    let _ = this.cmd_tx.send(AppCommand::FetchKanban {
                        board: b_slug.clone(),
                    });
                    cx.notify();
                }))
                .child(b_name)
        }))
        .child(div().w(px(160.0)).child(input_field(
            "kb-new-board",
            &view.kanban_board_input,
            window,
            p,
            false,
            cx,
        )))
        .child(
            div()
                .id("kb-add-board")
                .cursor_pointer()
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(4.0))
                .bg(to_hsla(p.surface_keycap))
                .text_size(px(11.0))
                .text_color(to_hsla(p.text_secondary))
                .on_click(cx.listener(|this, _, _win, cx| {
                    let name = this.kanban_board_input.read(cx).text.trim().to_string();
                    if name.is_empty() {
                        return;
                    }
                    this.kanban_board_input.update(cx, |i, cx| i.clear(cx));
                    let _ = this.cmd_tx.send(AppCommand::CreateKanbanBoard { name });
                    cx.notify();
                }))
                .child("+ Board"),
        );

    let assignee_pills = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(4.0))
        .children(view.state.profiles.iter().map(|prof| {
            let active = view.state.kanban_assignee == prof.name;
            let pname = prof.name.clone();
            div()
                .id(SharedString::from(format!("kb-asg-{pname}")))
                .cursor_pointer()
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .bg(to_hsla(if active {
                    p.surface_brand_selected
                } else {
                    p.surface_keycap
                }))
                .text_size(px(11.0))
                .text_color(to_hsla(p.text_primary))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.state.kanban_assignee = pname.clone();
                    cx.notify();
                }))
                .child(prof.display_label())
        }));

    let mut cols_row = div().flex().flex_row().gap(px(10.0)).w_full().overflow_hidden();
    for (lane_idx, (lane_key, lane_label)) in KANBAN_LANES.iter().enumerate() {
        let lane_tasks: Vec<&Value> = tasks
            .iter()
            .filter(|t| {
                let st = t
                    .get("status")
                    .or_else(|| t.get("lane"))
                    .and_then(Value::as_str)
                    .unwrap_or("todo")
                    .to_ascii_lowercase();
                match *lane_key {
                    "backlog" => st == "backlog",
                    "todo" => st == "todo" || st == "ready" || st == "queued" || st == "pending",
                    "running" => st == "running" || st == "in_progress" || st == "active",
                    "review" => st == "review" || st == "blocked",
                    "done" => st == "done" || st == "completed" || st == "complete",
                    _ => false,
                }
            })
            .collect();

        let mut col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(6.0))
            .p(px(8.0))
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
                    .pb(px(4.0))
                    .border_b_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .child(
                        div()
                            .text_size(px(TYPE_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.text_primary))
                            .child(*lane_label),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(to_hsla(p.text_quaternary))
                            .child(lane_tasks.len().to_string()),
                    ),
            );

        for task in lane_tasks {
            let tid = task
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let title = task
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("(untitled)")
                .to_string();
            let desc = task
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let assignee = task
                .get("assignee")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let prev_lane = lane_idx.checked_sub(1).map(|i| KANBAN_LANES[i].0);
            let next_lane = KANBAN_LANES.get(lane_idx + 1).map(|l| l.0);
            let tid_l = tid.clone();
            let tid_r = tid.clone();
            let tid_e = tid.clone();
            let tid_d = tid.clone();
            let title_e = title.clone();
            let desc_e = desc.clone();
            let asg_e = assignee.clone();
            let lane_e = lane_key.to_string();
            let sl_l = slug.clone();
            let sl_r = slug.clone();
            let sl_d = slug.clone();

            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.canvas))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .child(
                        div()
                            .text_size(px(TYPE_META))
                            .text_color(to_hsla(p.text_primary))
                            .child(title),
                    )
                    .when(!assignee.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.0))
                                .text_color(to_hsla(p.text_brand))
                                .child(format!("@{assignee}")),
                        )
                    })
                    .when(!tid.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .pt(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap(px(4.0))
                                        .when_some(prev_lane, |r, target| {
                                            r.child(
                                                div()
                                                    .id(SharedString::from(format!("kb-prev-{tid}")))
                                                    .cursor_pointer()
                                                    .px(px(5.0))
                                                    .rounded(px(3.0))
                                                    .bg(to_hsla(p.surface_keycap))
                                                    .text_size(px(11.0))
                                                    .text_color(to_hsla(p.text_secondary))
                                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                                        let _ = this.cmd_tx.send(AppCommand::MoveKanbanTask {
                                                            board: sl_l.clone(),
                                                            task_id: tid_l.clone(),
                                                            status: target.to_string(),
                                                        });
                                                        cx.notify();
                                                    }))
                                                    .child("←"),
                                            )
                                        })
                                        .when_some(next_lane, |r, target| {
                                            r.child(
                                                div()
                                                    .id(SharedString::from(format!("kb-next-{tid}")))
                                                    .cursor_pointer()
                                                    .px(px(5.0))
                                                    .rounded(px(3.0))
                                                    .bg(to_hsla(p.surface_keycap))
                                                    .text_size(px(11.0))
                                                    .text_color(to_hsla(p.text_secondary))
                                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                                        let _ = this.cmd_tx.send(AppCommand::MoveKanbanTask {
                                                            board: sl_r.clone(),
                                                            task_id: tid_r.clone(),
                                                            status: target.to_string(),
                                                        });
                                                        cx.notify();
                                                    }))
                                                    .child("→"),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("kb-edit-{tid}")))
                                                .cursor_pointer()
                                                .text_size(px(10.0))
                                                .text_color(to_hsla(p.text_brand))
                                                .on_click(cx.listener(move |this, _, win, cx| {
                                                    this.kanban_edit_title_input.update(cx, |i, cx| {
                                                        i.set_text(title_e.clone(), cx)
                                                    });
                                                    this.kanban_edit_desc_input.update(cx, |i, cx| {
                                                        i.set_text(desc_e.clone(), cx)
                                                    });
                                                    this.state.kanban_editing_task = Some((
                                                        tid_e.clone(),
                                                        lane_e.clone(),
                                                        asg_e.clone(),
                                                    ));
                                                    let h = this
                                                        .kanban_edit_title_input
                                                        .read(cx)
                                                        .focus_handle
                                                        .clone();
                                                    win.focus(&h, cx);
                                                    cx.notify();
                                                }))
                                                .child("Edit"),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("kb-del-{tid}")))
                                                .cursor_pointer()
                                                .text_size(px(11.0))
                                                .text_color(to_hsla(p.text_quaternary))
                                                .on_click(cx.listener(move |this, _, _win, cx| {
                                                    let _ = this.cmd_tx.send(
                                                        AppCommand::DeleteKanbanTask {
                                                            board: sl_d.clone(),
                                                            task_id: tid_d.clone(),
                                                        },
                                                    );
                                                    cx.notify();
                                                }))
                                                .child("×"),
                                        ),
                                ),
                        )
                    }),
            );
        }
        cols_row = cols_row.child(col);
    }

    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(page_header(
            "BOARD",
            "Multi-agent Kanban board backed by /api/plugins/kanban/*.",
            p,
        ))
        .when_some(view.state.kanban_status_msg.clone(), |d, msg| {
            d.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.surface_machine))
                    .text_size(px(TYPE_META))
                    .text_color(to_hsla(p.text_secondary))
                    .child(msg),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1().child(input_field(
                    "kb-new-title",
                    &view.kanban_title_input,
                    window,
                    p,
                    false,
                    cx,
                )))
                .child(
                    div()
                        .id("kb-add-btn")
                        .cursor_pointer()
                        .px(px(12.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_brand))
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(p.text_on_brand))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            let title = this.kanban_title_input.read(cx).text.trim().to_string();
                            if title.is_empty() {
                                return;
                            }
                            let assignee = (!this.state.kanban_assignee.is_empty())
                                .then(|| this.state.kanban_assignee.clone());
                            this.kanban_title_input.update(cx, |i, cx| i.clear(cx));
                            let _ = this.cmd_tx.send(AppCommand::CreateKanbanTask {
                                board: slug_add.clone(),
                                title,
                                assignee,
                                status: "todo".to_string(),
                            });
                            cx.notify();
                        }))
                        .child("+ Task"),
                )
                .child(
                    div()
                        .id("kb-refresh-btn")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            let _ = this.cmd_tx.send(AppCommand::FetchKanban {
                                board: slug_refresh.clone(),
                            });
                            cx.notify();
                        }))
                        .child("Refresh"),
                ),
        )
        .child(board_bar)
        .when_some(view.state.kanban_editing_task.clone(), |d, (etid, estatus, easg)| {
            let sl_save = slug.clone();
            let tid_save = etid.clone();
            let st_save = estatus.clone();
            let asg_save = easg.clone();
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(to_hsla(p.surface_machine))
                    .border_1()
                    .border_color(to_hsla(p.stroke_brand))
                    .child(
                        div()
                            .text_size(px(TYPE_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.text_brand))
                            .child(format!("Edit task ({etid})")),
                    )
                    .child(input_field(
                        "kb-edit-title",
                        &view.kanban_edit_title_input,
                        window,
                        p,
                        false,
                        cx,
                    ))
                    .child(input_field(
                        "kb-edit-desc",
                        &view.kanban_edit_desc_input,
                        window,
                        p,
                        true,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(4.0))
                            .children(KANBAN_LANES.iter().map(|(lk, ll)| {
                                let active = estatus == *lk;
                                let lk_s = (*lk).to_string();
                                div()
                                    .id(SharedString::from(format!("kb-est-{lk}")))
                                    .cursor_pointer()
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(if active {
                                        p.surface_brand_selected
                                    } else {
                                        p.surface_keycap
                                    }))
                                    .text_size(px(10.0))
                                    .text_color(to_hsla(if active {
                                        p.text_brand
                                    } else {
                                        p.text_secondary
                                    }))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        if let Some((_, ref mut st, _)) =
                                            this.state.kanban_editing_task
                                        {
                                            *st = lk_s.clone();
                                        }
                                        cx.notify();
                                    }))
                                    .child(*ll)
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("kb-edit-save")
                                    .cursor_pointer()
                                    .px(px(12.0))
                                    .py(px(5.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.surface_brand))
                                    .text_size(px(TYPE_META))
                                    .text_color(to_hsla(p.text_on_brand))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        let title = this
                                            .kanban_edit_title_input
                                            .read(cx)
                                            .text
                                            .trim()
                                            .to_string();
                                        let description =
                                            this.kanban_edit_desc_input.read(cx).text.clone();
                                        if title.is_empty() {
                                            return;
                                        }
                                        let _ = this.cmd_tx.send(AppCommand::UpdateKanbanTask {
                                            board: sl_save.clone(),
                                            task_id: tid_save.clone(),
                                            title,
                                            description,
                                            assignee: (!asg_save.is_empty())
                                                .then(|| asg_save.clone()),
                                            status: st_save.clone(),
                                        });
                                        this.state.kanban_editing_task = None;
                                        cx.notify();
                                    }))
                                    .child("Save"),
                            )
                            .child(
                                div()
                                    .id("kb-edit-cancel")
                                    .cursor_pointer()
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(px(TYPE_META))
                                    .text_color(to_hsla(p.text_secondary))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        this.state.kanban_editing_task = None;
                                        cx.notify();
                                    }))
                                    .child("Cancel"),
                            ),
                    ),
            )
        })
        .child(assignee_pills)
        .child(cols_row)
}
