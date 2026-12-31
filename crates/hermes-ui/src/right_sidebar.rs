use gpui::{Context, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px, rgb};
use hermes_theme::{FONT_MONO, TYPE_COMPACT, TYPE_META, to_hsla};

use serde_json::Value;
use crate::app_view::HermesAppView;
use crate::primitives::{PortalIcon, render_highlighted_code, render_icon};
use crate::state::RightPaneTab;

pub(crate) fn right_pane_width(tab: RightPaneTab, wide: bool, custom_width: Option<f32>) -> f32 {
    custom_width
        .map(|w| w.clamp(240.0, 820.0))
        .unwrap_or_else(|| {
            if wide {
                600.0
            } else if tab == RightPaneTab::Overview {
                320.0
            } else {
                420.0
            }
        })
}

pub fn render_right_sidebar(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let width = right_pane_width(
        view.state.right_tab,
        view.state.right_wide,
        view.state.prefs.right_width,
    );
    let resizing = view.resizing_right_sidebar;
    let handle_border = to_hsla(if resizing {
        p.stroke_brand
    } else {
        p.stroke_divider
    });
    let handle_hover = to_hsla(p.stroke_brand);

    let tab_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w_full()
        .h(px(36.0))
        .px(px(8.0))
        .bg(to_hsla(p.canvas))
        .border_b_1()
        .border_color(to_hsla(p.stroke_divider))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(2.0))
                .children(RightPaneTab::ALL.iter().map(|&tab| {
                    let active = view.state.right_tab == tab;
                    div()
                        .id(SharedString::from(format!("rtab-{}", tab.label())))
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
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
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, win, cx| {
                            this.select_right_tab(tab, win, cx);
                        }))
                        .child(tab.label())
                })),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .id("rpane-width")
                        .cursor_pointer()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.state.prefs.right_width = None;
                            this.state.right_wide = !this.state.right_wide;
                            this.state.prefs.save();
                            this.sync_terminal_size(win);
                            this.sync_preview_webview(win, cx);
                            cx.notify();
                        }))
                        .child(if view.state.right_wide { "Narrow" } else { "Wide" }),
                )
                .child(
                    div()
                        .id("rpane-close")
                        .cursor_pointer()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_size(hermes_theme::ui_px(12.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.toggle_right_sidebar(win, cx);
                        }))
                        .child("×"),
                ),
        );

    let body = match view.state.right_tab {
        RightPaneTab::Overview => crate::overview_pane::render_overview_tab(view, window, cx),
        RightPaneTab::Terminal => render_terminal_tab(view, window, cx),
        RightPaneTab::Files => render_files_tab(view, window, cx),
        RightPaneTab::Review => render_review_tab(view, window, cx),
        RightPaneTab::Preview => render_preview_tab(view, window, cx),
        RightPaneTab::Screen => render_screen_tab(view, cx),
    };

    div()
        .flex()
        .flex_row()
        .w(px(width))
        .flex_shrink_0()
        .h_full()
        .child(
            div()
                .id("right-pane-resize-handle")
                .flex_shrink_0()
                .w(px(5.0))
                .h_full()
                .cursor_col_resize()
                .bg(to_hsla(p.sidebar))
                .border_l_1()
                .border_color(handle_border)
                .hover(move |s| s.border_color(handle_hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _win, cx| {
                        this.resizing_right_sidebar = true;
                        cx.notify();
                    }),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(to_hsla(p.sidebar))
                .overflow_hidden()
                .child(tab_bar)
                .child(body),
        )
}

fn render_terminal_tab(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let focused = view.terminal_focus.is_focused(window);
    let fh = view.terminal_focus.clone();
    let cwd_label = view.state.workspace_root.display().to_string();

    let mut screen = div()
        .id("term-screen")
        .flex_1()
        .w_full()
        .p(px(10.0))
        .bg(to_hsla(p.code_bg))
        .overflow_y_scroll()
        .font_family(FONT_MONO)
        .text_size(hermes_theme::ui_px(12.0))
        .line_height(px(17.0))
        .text_color(to_hsla(p.text_primary))
        .track_focus(&fh)
        .cursor_text()
        .border_1()
        .border_color(to_hsla(if focused {
            p.stroke_brand
        } else {
            p.stroke_hairline
        }))
        .on_click(cx.listener(|this, _, win, cx| {
            let h = this.terminal_focus.clone();
            win.focus(&h, cx);
        }))
        .on_key_down(cx.listener(|this, ev, _win, cx| {
            this.handle_terminal_key(ev, cx);
        }));

    if view.state.terminal_styled.is_empty() && view.state.terminal_lines.is_empty() {
        screen = screen.child(
            div()
                .text_color(to_hsla(p.text_tertiary))
                .child("Click here and press any key to interact with ConPTY shell (Ctrl+Shift+C/V copy/paste)…"),
        );
    } else if !view.state.terminal_styled.is_empty() {
        let cursor_bg = to_hsla(p.text_brand);
        let cursor_fg = to_hsla(p.text_on_brand);
        for line in &view.state.terminal_styled {
            if line.spans.is_empty() {
                screen = screen.child(div().w_full().min_h(px(17.0)).child(" "));
                continue;
            }
            let mut row = div().flex().flex_row().w_full().min_h(px(17.0));
            for span in &line.spans {
                let mut seg = div()
                    .when(span.bold, |d| d.font_weight(FontWeight::BOLD))
                    .child(span.text.clone());
                if span.is_cursor && focused {
                    seg = seg.bg(cursor_bg).text_color(cursor_fg);
                } else {
                    if let Some(fg) = span.fg {
                        seg = seg.text_color(to_hsla(rgb(fg)));
                    }
                    if let Some(bg) = span.bg {
                        seg = seg.bg(to_hsla(rgb(bg)));
                    }
                }
                row = row.child(seg);
            }
            screen = screen.child(row);
        }
    } else {
        for line in &view.state.terminal_lines {
            screen = screen.child(
                div()
                    .w_full()
                    .min_h(px(17.0))
                    .child(if line.is_empty() {
                        " ".to_string()
                    } else {
                        line.clone()
                    }),
            );
        }
    }

    let mut terminal_subtabs: Option<gpui::Div> = None;
    if !view.state.agent_terminals.is_empty() {
        let mut subtabs = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .px(px(8.0))
            .py(px(4.0))
            .border_b_1()
            .border_color(to_hsla(p.stroke_hairline))
            .bg(to_hsla(p.canvas));
        let shell_active = view.state.selected_terminal_tab.is_none();
        subtabs = subtabs.child(
            div()
                .id("term-subtab-shell")
                .cursor_pointer()
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(to_hsla(if shell_active {
                    p.surface_brand_selected
                } else {
                    p.surface_keycap
                }))
                .text_size(hermes_theme::ui_px(10.5))
                .text_color(to_hsla(if shell_active {
                    p.text_brand
                } else {
                    p.text_secondary
                }))
                .on_click(cx.listener(|this, _, _win, cx| {
                    this.state.selected_terminal_tab = None;
                    cx.notify();
                }))
                .child("Shell"),
        );
        for (ti, buf) in view.state.agent_terminals.iter().enumerate() {
            let pid_sel = buf.process_id.clone();
            let pid_close = buf.process_id.clone();
            let active = view.state.selected_terminal_tab.as_deref() == Some(buf.process_id.as_str());
            let short = if buf.process_id.len() > 14 {
                format!("{}…", &buf.process_id[..14])
            } else {
                buf.process_id.clone()
            };
            subtabs = subtabs.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(7.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(to_hsla(if active {
                        p.surface_brand_selected
                    } else {
                        p.surface_keycap
                    }))
                    .text_size(hermes_theme::ui_px(10.5))
                    .text_color(to_hsla(if active {
                        p.text_brand
                    } else {
                        p.text_secondary
                    }))
                    .child(
                        div()
                            .id(SharedString::from(format!("term-agent-{ti}")))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state.selected_terminal_tab = Some(pid_sel.clone());
                                cx.notify();
                            }))
                            .child(short),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("term-agent-x-{ti}")))
                            .cursor_pointer()
                            .text_color(to_hsla(p.text_tertiary))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state
                                    .agent_terminals
                                    .retain(|b| b.process_id != pid_close);
                                if this.state.selected_terminal_tab.as_deref()
                                    == Some(pid_close.as_str())
                                {
                                    this.state.selected_terminal_tab = None;
                                }
                                cx.notify();
                            }))
                            .child("×"),
                    ),
            );
        }
        if let Some(sel_id) = view.state.selected_terminal_tab.as_deref()
            && let Some(buf) = view
                .state
                .agent_terminals
                .iter()
                .find(|b| b.process_id == sel_id)
        {
            let copy_text = buf.text.clone();
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .w_full()
                .overflow_hidden()
                .child(subtabs)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(10.0))
                        .py(px(5.0))
                        .border_b_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child(format!("Agent process: {}", buf.process_id)),
                        )
                        .child(
                            div()
                                .id("term-agent-copy")
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(move |_, _win, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        copy_text.clone(),
                                    ));
                                })
                                .child("Copy"),
                        ),
                )
                .child(
                    div()
                        .id("term-agent-screen")
                        .flex_1()
                        .w_full()
                        .p(px(10.0))
                        .bg(to_hsla(p.code_bg))
                        .overflow_y_scroll()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.5))
                        .text_color(to_hsla(p.text_primary))
                        .child(buf.text.clone()),
                );
        }
        terminal_subtabs = Some(subtabs);
    }

    div()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .overflow_hidden()
        .when_some(terminal_subtabs, |d, st| d.child(st))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(cwd_label),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .gap(px(4.0))
                        .child(
                            div()
                                .id("term-clear")
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.pty.clear_screen();
                                    this.state.terminal_lines = this.pty.snapshot_lines();
                                    this.state.terminal_styled = this.pty.snapshot_styled_lines();
                                    cx.notify();
                                }))
                                .child("Clear"),
                        )
                        .child(
                            div()
                                .id("term-restart")
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    let _ = this.pty.restart(&this.state.workspace_root, 96, 28);
                                    this.state.terminal_lines = this.pty.snapshot_lines();
                                    this.state.terminal_styled = this.pty.snapshot_styled_lines();
                                    cx.notify();
                                }))
                                .child("Restart"),
                        ),
                ),
        )
        .child(screen)
}

fn render_files_tab(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let remote = view.state.fs_remote_mode;
    let profile = view.state.active_profile.clone();

    let mut tree = div()
        .id("files-tree-scroll")
        .flex()
        .flex_col()
        .w_full()
        .flex_1()
        .overflow_y_scroll()
        .track_scroll(&view.files_scroll)
        .py(px(4.0));

    if remote {
        if view.state.fs_remote_entries.is_empty() {
            tree = tree.child(
                div()
                    .p(px(12.0))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .child("No remote entries loaded. Click ↻ to fetch."),
            );
        } else {
            for (idx, item) in view.state.fs_remote_entries.iter().enumerate() {
                let name = item
                    .get("name")
                    .or_else(|| item.get("path"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("?")
                    .to_string();
                let entry_path = item
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .map(ToString::to_string)
                    .unwrap_or_else(|| {
                        if view.state.fs_remote_path == "." || view.state.fs_remote_path.is_empty()
                        {
                            name.clone()
                        } else {
                            format!("{}/{}", view.state.fs_remote_path.trim_end_matches('/'), name)
                        }
                    });
                let is_dir = item
                    .get("is_dir")
                    .and_then(serde_json::Value::as_bool)
                    .or_else(|| item.get("type").and_then(|t| t.as_str()).map(|s| s == "dir" || s == "directory"))
                    .unwrap_or(false);
                let prof_c = profile.clone();
                let path_c = entry_path.clone();
                tree = tree.child(
                    div()
                        .id(SharedString::from(format!("rfs-{idx}")))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .w_full()
                        .px(px(10.0))
                        .py(px(3.0))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            if is_dir {
                                let _ = this.cmd_tx.send(crate::bridge::AppCommand::ListRemoteFs {
                                    profile: prof_c.clone(),
                                    path: path_c.clone(),
                                });
                            } else {
                                let _ =
                                    this.cmd_tx.send(crate::bridge::AppCommand::ReadRemoteFile {
                                        profile: prof_c.clone(),
                                        path: path_c.clone(),
                                    });
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_quaternary))
                                .child(if is_dir { "▸" } else { "·" }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(if is_dir {
                                    p.text_primary
                                } else {
                                    p.text_secondary
                                }))
                                .child(name),
                        ),
                );
            }
        }
    } else {
        for (idx, entry) in view.state.fs_entries.iter().enumerate() {
            let indent = 8.0 + (entry.depth as f32) * 14.0;
            let path = entry.path.clone();
            let is_dir = entry.is_dir;
            let expanded = is_dir && view.state.fs_expanded.contains(&path);
            let selected = view.state.preview_file_path.as_ref() == Some(&path);
            tree = tree.child(
                div()
                    .id(SharedString::from(format!("fs-{idx}")))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .w_full()
                    .pl(px(indent))
                    .pr(px(10.0))
                    .py(px(3.0))
                    .bg(to_hsla(if selected {
                        p.surface_brand_selected
                    } else {
                        p.sidebar
                    }))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        if is_dir {
                            if this.state.fs_expanded.contains(&path) {
                                this.state.fs_expanded.remove(&path);
                            } else {
                                this.state.fs_expanded.insert(path.clone());
                            }
                            this.state.rebuild_fs_entries();
                        } else {
                            this.state.fs_editing_file = false;
                            this.state.fs_confirm_delete = None;
                            this.state.preview_file_path = Some(path.clone());
                            this.state.preview_file_text =
                                Some(match hermes_host::read_text_preview(&path, 256 * 1024) {
                                    Ok(t) => t,
                                    Err(e) => e,
                                });
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(14.0))
                            .flex_shrink_0()
                            .when(is_dir, |d| {
                                d.child(render_icon(
                                    if expanded {
                                        PortalIcon::ChevronDown
                                    } else {
                                        PortalIcon::ChevronRight
                                    },
                                    10.0,
                                    p.text_quaternary,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(if is_dir {
                                p.text_primary
                            } else {
                                p.text_secondary
                            }))
                            .child(entry.name.clone()),
                    ),
            );
        }
    }

    let new_focused = view.fs_new_name_input.read(cx).focus_handle.is_focused(window);
    let new_fh = view.fs_new_name_input.read(cx).focus_handle.clone();
    let edit_focused = view.fs_edit_input.read(cx).focus_handle.is_focused(window);
    let edit_fh = view.fs_edit_input.read(cx).focus_handle.clone();

    let preview_pane = view.state.preview_file_text.as_ref().map(|content| {
        let cur_path = view.state.preview_file_path.clone();
        let name = cur_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_string();
        let path_preview = cur_path.clone().filter(|p| {
            p.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "html" | "htm" | "svg" | "pdf"
                )
            })
        });
        let path_copy = cur_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let path_save = cur_path.clone();
        let path_ren = cur_path.clone();
        let path_del = cur_path.clone();
        let content_for_edit = content.clone();
        let confirm_del = view.state.fs_confirm_delete.as_ref() == cur_path.as_ref()
            && cur_path.is_some();
        let editing = view.state.fs_editing_file;
        let prof_save = profile.clone();
        let prof_del = profile.clone();

        div()
            .flex()
            .flex_col()
            .w_full()
            .h(px(270.0))
            .flex_shrink_0()
            .border_t_1()
            .border_color(to_hsla(p.stroke_divider))
            .bg(to_hsla(p.code_bg))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(4.0))
                    .px(px(10.0))
                    .py(px(4.0))
                    .border_b_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_secondary))
                            .child(name),
                    )
                    .when_some(path_preview, |d, pv_path| {
                        d.child(
                            div()
                                .id("file-live-preview")
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_brand_selected))
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_brand))
                                .on_click(cx.listener(move |this, _, win, cx| {
                                    this.load_preview_url(
                                        pv_path.display().to_string(),
                                        win,
                                        cx,
                                    );
                                }))
                                .child("Live Preview"),
                        )
                    })
                    .when(editing, |d| {
                        d.child(
                            div()
                                .id("file-edit-save")
                                .cursor_pointer()
                                .px(px(5.0))
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_brand))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    let new_text = this.fs_edit_input.read(cx).text.clone();
                                    if let Some(ref pth) = path_save {
                                        if this.state.fs_remote_mode {
                                            let _ = this.cmd_tx.send(
                                                crate::bridge::AppCommand::WriteRemoteFile {
                                                    profile: prof_save.clone(),
                                                    path: pth.display().to_string(),
                                                    content: new_text.clone(),
                                                },
                                            );
                                            this.state.preview_file_text = Some(new_text);
                                        } else {
                                            match hermes_host::write_text_file(pth, &new_text) {
                                                Ok(()) => {
                                                    this.state.preview_file_text = Some(new_text);
                                                    this.state.fs_notice =
                                                        Some("File saved.".to_string());
                                                }
                                                Err(e) => {
                                                    this.state.fs_notice = Some(e);
                                                }
                                            }
                                        }
                                    }
                                    this.state.fs_editing_file = false;
                                    cx.notify();
                                }))
                                .child("Save"),
                        )
                        .child(
                            div()
                                .id("file-edit-cancel")
                                .cursor_pointer()
                                .px(px(5.0))
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.state.fs_editing_file = false;
                                    cx.notify();
                                }))
                                .child("Cancel"),
                        )
                    })
                    .when(!editing, |d| {
                        d.child(
                            div()
                                .id("file-edit-start")
                                .cursor_pointer()
                                .px(px(4.0))
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_brand))
                                .on_click(cx.listener(move |this, _, win, cx| {
                                    this.fs_edit_input
                                        .update(cx, |i, cx| i.set_text(content_for_edit.clone(), cx));
                                    this.state.fs_editing_file = true;
                                    let h = this.fs_edit_input.read(cx).focus_handle.clone();
                                    win.focus(&h, cx);
                                    cx.notify();
                                }))
                                .child("Edit"),
                        )
                        .when(!remote, |d| {
                            d.child(
                                div()
                                    .id("file-rename-btn")
                                    .cursor_pointer()
                                    .px(px(4.0))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        let new_name = this
                                            .fs_new_name_input
                                            .read(cx)
                                            .text
                                            .trim()
                                            .to_string();
                                        if new_name.is_empty() {
                                            this.state.fs_notice = Some(
                                                "Type target name in the input box above to rename."
                                                    .to_string(),
                                            );
                                            cx.notify();
                                            return;
                                        }
                                        if let Some(ref old_path) = path_ren {
                                            let dest = old_path
                                                .parent()
                                                .unwrap_or(&this.state.workspace_root)
                                                .join(&new_name);
                                            match hermes_host::rename_entry(old_path, &dest) {
                                                Ok(()) => {
                                                    this.fs_new_name_input
                                                        .update(cx, |i, cx| i.clear(cx));
                                                    this.state.preview_file_path = Some(dest);
                                                    this.state.fs_notice =
                                                        Some(format!("Renamed to {new_name}"));
                                                    this.state.rebuild_fs_entries();
                                                }
                                                Err(e) => {
                                                    this.state.fs_notice = Some(e);
                                                }
                                            }
                                        }
                                        cx.notify();
                                    }))
                                    .child("Rename"),
                            )
                        })
                        .child(
                            div()
                                .id("file-delete-btn")
                                .cursor_pointer()
                                .px(px(4.0))
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(if confirm_del {
                                    p.text_danger
                                } else {
                                    p.text_tertiary
                                }))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    let Some(ref pth) = path_del else {
                                        return;
                                    };
                                    if !confirm_del {
                                        this.state.fs_confirm_delete = Some(pth.clone());
                                        cx.notify();
                                        return;
                                    }
                                    if this.state.fs_remote_mode {
                                        let _ = this.cmd_tx.send(
                                            crate::bridge::AppCommand::DeleteRemoteFsEntry {
                                                profile: prof_del.clone(),
                                                path: pth.display().to_string(),
                                            },
                                        );
                                        this.state.preview_file_path = None;
                                        this.state.preview_file_text = None;
                                    } else {
                                        match hermes_host::delete_entry(pth) {
                                            Ok(()) => {
                                                this.state.preview_file_path = None;
                                                this.state.preview_file_text = None;
                                                this.state.fs_notice = Some("Deleted.".to_string());
                                                this.state.rebuild_fs_entries();
                                            }
                                            Err(e) => {
                                                this.state.fs_notice = Some(e);
                                            }
                                        }
                                    }
                                    this.state.fs_confirm_delete = None;
                                    cx.notify();
                                }))
                                .child(if confirm_del { "Confirm?" } else { "Del" }),
                        )
                        .child(
                            div()
                                .id("file-copy-path")
                                .cursor_pointer()
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_secondary))
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        path_copy.clone(),
                                    ));
                                })
                                .child("Copy"),
                        )
                    }),
            )
            .child(if editing {
                div()
                    .id("file-edit-box")
                    .cursor_text()
                    .flex_1()
                    .overflow_y_scroll()
                    .p(px(8.0))
                    .track_focus(&edit_fh)
                    .on_click(cx.listener(|this, _, win, cx| {
                        let h = this.fs_edit_input.read(cx).focus_handle.clone();
                        win.focus(&h, cx);
                    }))
                    .on_key_down(cx.listener(|this, ev, win, cx| {
                        this.fs_edit_input
                            .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                    }))
                    .child(crate::primitives::TextInput::interactive_box(
                        &view.fs_edit_input,
                        p,
                        edit_focused,
                        cx,
                    ))
            } else {
                div()
                    .id("file-preview-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p(px(8.0))
                    .child(render_highlighted_code(content, p))
            })
    });

    let prof_tog = profile.clone();
    let prof_ref = profile.clone();
    let prof_mkf = profile.clone();
    let prof_mkd = profile.clone();

    div()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(5.0))
                .px(px(10.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(if remote {
                            view.state.fs_remote_path.clone()
                        } else {
                            view.state.workspace_root.display().to_string()
                        }),
                )
                .child(
                    div()
                        .id("files-mode-toggle")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(if remote {
                            p.surface_brand_selected
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(10.0))
                        .text_color(to_hsla(if remote {
                            p.text_brand
                        } else {
                            p.text_secondary
                        }))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.state.fs_remote_mode = !this.state.fs_remote_mode;
                            this.state.fs_editing_file = false;
                            this.state.fs_confirm_delete = None;
                            if this.state.fs_remote_mode {
                                let pth = this.state.fs_remote_path.clone();
                                let _ = this.cmd_tx.send(crate::bridge::AppCommand::ListRemoteFs {
                                    profile: prof_tog.clone(),
                                    path: pth,
                                });
                            }
                            cx.notify();
                        }))
                        .child(if remote { "Remote" } else { "Local" }),
                )
                .when(!remote, |d| {
                    d.child(
                        div()
                            .id("files-open-folder")
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(p.text_secondary))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                this.prompt_workspace_folder(cx);
                            }))
                            .child("Open"),
                    )
                })
                .child(
                    div()
                        .id("files-refresh")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(5.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            if this.state.fs_remote_mode {
                                let pth = this.state.fs_remote_path.clone();
                                let _ = this.cmd_tx.send(crate::bridge::AppCommand::ListRemoteFs {
                                    profile: prof_ref.clone(),
                                    path: pth,
                                });
                            } else {
                                this.state.rebuild_fs_entries();
                            }
                            cx.notify();
                        }))
                        .child("↻"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .px(px(8.0))
                .py(px(5.0))
                .border_b_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .id("fs-new-name-box")
                        .cursor_text()
                        .flex_1()
                        .min_w_0()
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if new_focused {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&new_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            let h = this.fs_new_name_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.fs_new_name_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(
                            &view.fs_new_name_input,
                            p,
                            new_focused,
                            cx,
                        )),
                )
                .child(
                    div()
                        .id("fs-mkfile")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(10.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            let name = this.fs_new_name_input.read(cx).text.trim().to_string();
                            if name.is_empty() {
                                return;
                            }
                            if this.state.fs_remote_mode {
                                let base = this.state.fs_remote_path.trim_end_matches('/');
                                let target = if base.is_empty() || base == "." {
                                    name
                                } else {
                                    format!("{base}/{name}")
                                };
                                let _ = this.cmd_tx.send(
                                    crate::bridge::AppCommand::CreateRemoteFsEntry {
                                        profile: prof_mkf.clone(),
                                        path: target,
                                        is_dir: false,
                                    },
                                );
                            } else {
                                let target = this.state.workspace_root.join(&name);
                                match hermes_host::create_file(&target) {
                                    Ok(()) => {
                                        this.state.fs_notice = Some(format!("Created {name}"));
                                        this.state.rebuild_fs_entries();
                                    }
                                    Err(e) => this.state.fs_notice = Some(e),
                                }
                            }
                            this.fs_new_name_input.update(cx, |i, cx| i.clear(cx));
                            cx.notify();
                        }))
                        .child("+File"),
                )
                .child(
                    div()
                        .id("fs-mkdir")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(10.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            let name = this.fs_new_name_input.read(cx).text.trim().to_string();
                            if name.is_empty() {
                                return;
                            }
                            if this.state.fs_remote_mode {
                                let base = this.state.fs_remote_path.trim_end_matches('/');
                                let target = if base.is_empty() || base == "." {
                                    name
                                } else {
                                    format!("{base}/{name}")
                                };
                                let _ = this.cmd_tx.send(
                                    crate::bridge::AppCommand::CreateRemoteFsEntry {
                                        profile: prof_mkd.clone(),
                                        path: target,
                                        is_dir: true,
                                    },
                                );
                            } else {
                                let target = this.state.workspace_root.join(&name);
                                match hermes_host::create_dir(&target) {
                                    Ok(()) => {
                                        this.state.fs_notice = Some(format!("Created {name}/"));
                                        this.state.rebuild_fs_entries();
                                    }
                                    Err(e) => this.state.fs_notice = Some(e),
                                }
                            }
                            this.fs_new_name_input.update(cx, |i, cx| i.clear(cx));
                            cx.notify();
                        }))
                        .child("+Dir"),
                ),
        )
        .when_some(view.state.fs_notice.clone(), |d, note| {
            d.child(
                div()
                    .px(px(10.0))
                    .py(px(4.0))
                    .bg(to_hsla(p.surface_machine))
                    .text_size(hermes_theme::ui_px(10.0))
                    .text_color(to_hsla(p.text_secondary))
                    .child(note),
            )
        })
        .child(tree)
        .children(preview_pane)
}

fn render_review_tab(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let commit_focused = view.commit_input.read(cx).focus_handle.is_focused(window);
    let commit_fh = view.commit_input.read(cx).focus_handle.clone();

    let (branch, branches, files, worktrees) = match &view.state.git_snapshot {
        Some(snap) => (
            snap.branch.clone(),
            snap.branches.clone(),
            snap.files.clone(),
            snap.worktrees.clone(),
        ),
        None => ("—".to_string(), Vec::new(), Vec::new(), Vec::new()),
    };
    let wt_count = worktrees.len();
    let in_git = view.state.git_snapshot.is_some();
    let br_focused = view
        .git_branch_input
        .read(cx)
        .focus_handle
        .is_focused(window);
    let br_fh = view.git_branch_input.read(cx).focus_handle.clone();
    let pr_focused = view
        .git_pr_title_input
        .read(cx)
        .focus_handle
        .is_focused(window);
    let pr_fh = view.git_pr_title_input.read(cx).focus_handle.clone();

    let mut list = div()
        .id("git-files-scroll")
        .flex()
        .flex_col()
        .w_full()
        .flex_1()
        .overflow_y_scroll()
        .track_scroll(&view.review_scroll)
        .py(px(4.0));

    if files.is_empty() {
        list = list.child(
            div()
                .p(px(12.0))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child("Working tree clean."),
        );
    } else {
        for (idx, f) in files.into_iter().enumerate() {
            let path_click = f.path.clone();
            let path_stage = f.path.clone();
            let path_revert = f.path.clone();
            let staged = f.is_staged();
            let badge = f.badge();
            let badge_col = match badge {
                'A' | '?' => p.status_online,
                'D' => p.status_error,
                _ => p.status_attention,
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("git-f-{idx}")))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(10.0))
                    .py(px(4.0))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        this.open_git_diff(path_click.clone(), staged, cx);
                    }))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_hsla(badge_col))
                            .child(badge.to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_primary))
                            .child(f.path),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("git-st-{idx}")))
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(3.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(p.text_secondary))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                cx.stop_propagation();
                                this.git_stage_toggle(path_stage.clone(), staged, cx);
                            }))
                            .child(if staged { "Unstage" } else { "Stage" }),
                    )
                    .when(!staged && badge != '?', |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("git-rv-{idx}")))
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(3.0))
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_danger))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    cx.stop_propagation();
                                    this.git_revert_file(path_revert.clone(), cx);
                                }))
                                .child("Revert"),
                        )
                    }),
            );
        }
    }

    let diff_view = (!view.state.git_diff_text.is_empty()).then(|| {
        let mut dbox = div()
            .id("git-diff-scroll")
            .h(px(210.0))
            .flex_shrink_0()
            .overflow_y_scroll()
            .p(px(8.0))
            .bg(to_hsla(p.code_bg))
            .border_t_1()
            .border_color(to_hsla(p.stroke_divider))
            .font_family(FONT_MONO)
            .text_size(hermes_theme::ui_px(11.0))
            .line_height(px(16.0));
        for line in view.state.git_diff_text.lines().take(300) {
            let color = if line.starts_with('+') && !line.starts_with("+++") {
                rgb(0x3fd68a)
            } else if line.starts_with('-') && !line.starts_with("---") {
                rgb(0xff7373)
            } else if line.starts_with("@@") {
                p.text_brand
            } else {
                p.text_secondary
            };
            dbox = dbox.child(div().text_color(to_hsla(color)).child(line.to_string()));
        }
        dbox
    });

    div()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("git-branch-pill")
                                .cursor_pointer()
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(if view.state.git_branches_open {
                                    p.surface_brand
                                } else {
                                    p.surface_brand_selected
                                }))
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(if view.state.git_branches_open {
                                    p.text_on_brand
                                } else {
                                    p.text_brand
                                }))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.state.git_branches_open = !this.state.git_branches_open;
                                    this.state.git_worktrees_open = false;
                                    this.state.git_prs_open = false;
                                    cx.notify();
                                }))
                                .child(branch.clone()),
                        )
                        .when(in_git, |d| {
                            d.child(
                                div()
                                    .id("git-wt-pill")
                                    .cursor_pointer()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(if view.state.git_worktrees_open {
                                        p.surface_brand_selected
                                    } else {
                                        p.surface_keycap
                                    }))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        this.state.git_worktrees_open =
                                            !this.state.git_worktrees_open;
                                        this.state.git_branches_open = false;
                                        this.state.git_prs_open = false;
                                        cx.notify();
                                    }))
                                    .child(format!("{wt_count} wt")),
                            )
                            .child(
                                div()
                                    .id("git-pr-pill")
                                    .cursor_pointer()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(if view.state.git_prs_open {
                                        p.surface_brand_selected
                                    } else {
                                        p.surface_keycap
                                    }))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        this.state.git_prs_open = !this.state.git_prs_open;
                                        this.state.git_branches_open = false;
                                        this.state.git_worktrees_open = false;
                                        if this.state.git_prs_open {
                                            this.refresh_git_prs(cx);
                                        }
                                        cx.notify();
                                    }))
                                    .child("PRs"),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(4.0))
                        .child(
                            div()
                                .id("git-checkpoints")
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_brand))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, _cx| {
                                    if let Some(key) = this.state.active_key().cloned() {
                                        let _ = this.cmd_tx.send(
                                            crate::bridge::AppCommand::FetchRollbackDiff {
                                                profile: key.profile,
                                                session_id: key.session_id,
                                            },
                                        );
                                    }
                                }))
                                .child("Checkpoints"),
                        )
                        .child(
                            div()
                                .id("git-refresh")
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.refresh_git_review(cx);
                                    cx.notify();
                                }))
                                .child("Refresh"),
                        ),
                ),
        )
        .when(view.state.git_branches_open, |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .p(px(8.0))
                    .border_b_1()
                    .border_color(to_hsla(p.stroke_divider))
                    .bg(to_hsla(p.surface_machine))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .id("git-br-input")
                                    .cursor_text()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(6.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .border_1()
                                    .border_color(to_hsla(if br_focused {
                                        p.stroke_brand
                                    } else {
                                        p.stroke_field
                                    }))
                                    .track_focus(&br_fh)
                                    .on_click(cx.listener(|this, _, win, cx| {
                                        let h = this.git_branch_input.read(cx).focus_handle.clone();
                                        win.focus(&h, cx);
                                    }))
                                    .on_key_down(cx.listener(|this, ev, win, cx| {
                                        this.git_branch_input
                                            .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                    }))
                                    .child(crate::primitives::TextInput::interactive_box(
                                        &view.git_branch_input,
                                        p,
                                        br_focused,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .id("git-br-new")
                                    .cursor_pointer()
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_brand))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_on_brand))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        let name = this
                                            .git_branch_input
                                            .read(cx)
                                            .text
                                            .trim()
                                            .to_string();
                                        if name.is_empty() {
                                            return;
                                        }
                                        this.git_branch_input.update(cx, |i, cx| i.clear(cx));
                                        this.git_checkout_branch(name, true, cx);
                                    }))
                                    .child("New branch"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(4.0))
                            .children(branches.iter().enumerate().map(|(bi, bname)| {
                                let is_cur = bname == &branch;
                                let b_click = bname.clone();
                                div()
                                    .id(SharedString::from(format!("git-br-{bi}")))
                                    .cursor_pointer()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(if is_cur {
                                        p.surface_brand_selected
                                    } else {
                                        p.surface_keycap
                                    }))
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(if is_cur {
                                        p.text_brand
                                    } else {
                                        p.text_secondary
                                    }))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        if !is_cur {
                                            this.git_checkout_branch(b_click.clone(), false, cx);
                                        }
                                    }))
                                    .child(bname.clone())
                            })),
                    ),
            )
        })
        .when(view.state.git_worktrees_open, |d| {
            let main_root = view
                .state
                .git_snapshot
                .as_ref()
                .map(|s| s.repo_root.display().to_string())
                .unwrap_or_default();
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .p(px(8.0))
                    .border_b_1()
                    .border_color(to_hsla(p.stroke_divider))
                    .bg(to_hsla(p.surface_machine))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .id("git-wt-input")
                                    .cursor_text()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(6.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .border_1()
                                    .border_color(to_hsla(if br_focused {
                                        p.stroke_brand
                                    } else {
                                        p.stroke_field
                                    }))
                                    .track_focus(&br_fh)
                                    .on_click(cx.listener(|this, _, win, cx| {
                                        let h = this.git_branch_input.read(cx).focus_handle.clone();
                                        win.focus(&h, cx);
                                    }))
                                    .on_key_down(cx.listener(|this, ev, win, cx| {
                                        this.git_branch_input
                                            .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                    }))
                                    .child(crate::primitives::TextInput::interactive_box(
                                        &view.git_branch_input,
                                        p,
                                        br_focused,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .id("git-wt-add")
                                    .cursor_pointer()
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_brand))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_on_brand))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        let name = this
                                            .git_branch_input
                                            .read(cx)
                                            .text
                                            .trim()
                                            .to_string();
                                        if name.is_empty() {
                                            return;
                                        }
                                        this.git_branch_input.update(cx, |i, cx| i.clear(cx));
                                        this.git_add_worktree(name, cx);
                                    }))
                                    .child("+ Worktree"),
                            ),
                    )
                    .children(worktrees.iter().enumerate().map(|(wi, wt)| {
                        let wt_path = wt.path.clone();
                        let wt_rm = wt.path.clone();
                        let is_main = wi == 0 || wt.path == main_root;
                        let wt_lbl = wt
                            .branch
                            .clone()
                            .unwrap_or_else(|| "detached".to_string());
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .px(px(6.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.canvas))
                            .child(
                                div()
                                    .id(SharedString::from(format!("git-wt-open-{wi}")))
                                    .cursor_pointer()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_primary))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        this.state.workspace_root =
                                            std::path::PathBuf::from(&wt_path);
                                        this.state.rebuild_fs_entries();
                                        this.refresh_git_review(cx);
                                        cx.notify();
                                    }))
                                    .child(format!("{wt_lbl} · {}", wt.path)),
                            )
                            .when(!is_main, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("git-wt-rm-{wi}")))
                                        .cursor_pointer()
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.text_danger))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.git_remove_worktree(wt_rm.clone(), cx);
                                        }))
                                        .child("Remove"),
                                )
                            })
                    })),
            )
        })
        .when(view.state.git_prs_open, |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .p(px(8.0))
                    .border_b_1()
                    .border_color(to_hsla(p.stroke_divider))
                    .bg(to_hsla(p.surface_machine))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .id("git-pr-input")
                                    .cursor_text()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(6.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .border_1()
                                    .border_color(to_hsla(if pr_focused {
                                        p.stroke_brand
                                    } else {
                                        p.stroke_field
                                    }))
                                    .track_focus(&pr_fh)
                                    .on_click(cx.listener(|this, _, win, cx| {
                                        let h =
                                            this.git_pr_title_input.read(cx).focus_handle.clone();
                                        win.focus(&h, cx);
                                    }))
                                    .on_key_down(cx.listener(|this, ev, win, cx| {
                                        this.git_pr_title_input
                                            .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                    }))
                                    .child(crate::primitives::TextInput::interactive_box(
                                        &view.git_pr_title_input,
                                        p,
                                        pr_focused,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .id("git-pr-create")
                                    .cursor_pointer()
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_brand))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_on_brand))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        let title = this
                                            .git_pr_title_input
                                            .read(cx)
                                            .text
                                            .trim()
                                            .to_string();
                                        if title.is_empty() {
                                            return;
                                        }
                                        this.git_pr_title_input.update(cx, |i, cx| i.clear(cx));
                                        this.create_git_pr(title, cx);
                                    }))
                                    .child("Create PR"),
                            ),
                    )
                    .when_some(view.state.git_pr_error.clone(), |d, e| {
                        d.child(
                            div()
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_danger))
                                .child(e),
                        )
                    })
                    .when(view.state.git_prs.is_empty() && view.state.git_pr_error.is_none(), |d| {
                        d.child(
                            div()
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("No open PRs found."),
                        )
                    })
                    .children(view.state.git_prs.iter().enumerate().map(|(pi, pr)| {
                        let url = pr.url.clone();
                        div()
                            .id(SharedString::from(format!("git-pr-row-{pi}")))
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .px(px(6.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.canvas))
                            .on_click(move |_, _, _| {
                                if !url.is_empty() {
                                    let _ = hermes_host::open_external_url(&url);
                                }
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_primary))
                                    .child(format!("#{} {}", pr.number, pr.title)),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(9.0))
                                    .text_color(to_hsla(p.text_brand))
                                    .child(pr.head_ref.clone()),
                            )
                    })),
            )
        })
        .when(
            view.state.rollback_diff_stat.is_some()
                || view.state.rollback_diff_text.is_some()
                || view.state.rollback_diff_error.is_some(),
            |d| {
                let stat = view
                    .state
                    .rollback_diff_stat
                    .clone()
                    .unwrap_or_default();
                let diff = view
                    .state
                    .rollback_diff_text
                    .clone()
                    .unwrap_or_default();
                let err = view.state.rollback_diff_error.clone();
                let snippet: String = diff.lines().take(18).collect::<Vec<_>>().join("\n");
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .p(px(8.0))
                        .border_b_1()
                        .border_color(to_hsla(p.stroke_divider))
                        .bg(to_hsla(p.code_bg))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.text_brand))
                                        .child(if !stat.is_empty() {
                                            format!("Session checkpoints: {stat}")
                                        } else {
                                            "Session checkpoints".to_string()
                                        }),
                                )
                                .child(
                                    div()
                                        .id("git-cp-rollback")
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(3.0))
                                        .bg(to_hsla(p.danger_tint))
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.text_danger))
                                        .on_click(cx.listener(|this, _, _win, cx| {
                                            this.submit_text("/rollback".to_string(), cx);
                                        }))
                                        .child("Rollback"),
                                ),
                        )
                        .when_some(err, |d, e| {
                            d.child(
                                div()
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_danger))
                                    .child(e),
                            )
                        })
                        .when(!snippet.is_empty(), |d| {
                            d.child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .child(snippet),
                            )
                        }),
                )
            },
        )
        .child(list)
        .children(diff_view)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(10.0))
                .border_t_1()
                .border_color(to_hsla(p.stroke_divider))
                .children(view.state.git_status_msg.as_ref().map(|m| {
                    div()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .child(m.clone())
                }))
                .child(
                    div()
                        .id("git-commit-input")
                        .cursor_text()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if commit_focused {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&commit_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            let h = this.commit_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.commit_input
                                .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(&view.commit_input, p, commit_focused, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("git-commit-btn")
                                .cursor_pointer()
                                .flex_1()
                                .flex()
                                .items_center()
                                .justify_center()
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    let msg = this.commit_input.read(cx).text.clone();
                                    this.git_commit_changes(msg, cx);
                                }))
                                .child("Commit"),
                        )
                        .child(
                            div()
                                .id("git-push-btn")
                                .cursor_pointer()
                                .px(px(12.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_selected))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.git_push_changes(cx);
                                }))
                                .child("Push"),
                        ),
                ),
        )
}

fn render_preview_tab(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let url_focused = view.preview_url_input.read(cx).focus_handle.is_focused(window);
    let url_fh = view.preview_url_input.read(cx).focus_handle.clone();

    let tab_strip = (view.state.preview_tabs.len() > 1).then(|| {
        div()
            .id("preview-tabs-strip")
            .flex()
            .flex_row()
            .items_center()
            .flex_shrink_0()
            .h(px(28.0))
            .w_full()
            .px(px(6.0))
            .gap(px(4.0))
            .overflow_x_scroll()
            .bg(to_hsla(p.canvas))
            .border_b_1()
            .border_color(to_hsla(p.stroke_hairline))
            .children(view.state.preview_tabs.iter().enumerate().map(|(idx, tab)| {
                let active = view.state.active_preview_tab == Some(idx);
                div()
                    .id(SharedString::from(format!("preview-tab-{idx}")))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .max_w(px(160.0))
                    .px(px(7.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(to_hsla(if active {
                        p.surface_brand_selected
                    } else {
                        p.surface_keycap
                    }))
                    .text_size(hermes_theme::ui_px(10.0))
                    .text_color(to_hsla(if active {
                        p.text_brand
                    } else {
                        p.text_secondary
                    }))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, win, cx| {
                        this.select_preview_tab(idx, win, cx);
                    }))
                    .child(div().truncate().child(tab.label.clone()))
                    .child(
                        div()
                            .id(SharedString::from(format!("preview-tab-close-{idx}")))
                            .cursor_pointer()
                            .px(px(2.0))
                            .text_color(to_hsla(p.text_tertiary))
                            .on_click(cx.listener(move |this, _, win, cx| {
                                cx.stop_propagation();
                                this.close_preview_tab(idx, win, cx);
                            }))
                            .child("×"),
                    )
            }))
    });

    div()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .overflow_hidden()
        .children(tab_strip)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .h(px(36.0))
                .gap(px(5.0))
                .px(px(8.0))
                .border_b_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .id("preview-back")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(4.0))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, _cx| {
                            if let Some(wv) = &this.webview {
                                wv.go_back();
                            }
                        }))
                        .child("←"),
                )
                .child(
                    div()
                        .id("preview-fwd")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(4.0))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, _cx| {
                            if let Some(wv) = &this.webview {
                                wv.go_forward();
                            }
                        }))
                        .child("→"),
                )
                .child(
                    div()
                        .id("preview-reload")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(4.0))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, _cx| {
                            if let Some(wv) = &this.webview {
                                wv.reload();
                            }
                        }))
                        .child("↻"),
                )
                .child(
                    div()
                        .id("preview-url-box")
                        .cursor_text()
                        .flex_1()
                        .min_w_0()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if url_focused {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&url_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            let h = this.preview_url_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.preview_url_input
                                .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(&view.preview_url_input, p, url_focused, cx)),
                )
                .child(
                    div()
                        .id("preview-go")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_brand))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_on_brand))
                        .on_click(cx.listener(|this, _, win, cx| {
                            let url = this.preview_url_input.read(cx).text.clone();
                            this.load_preview_url(url, win, cx);
                        }))
                        .child("Go"),
                )
                .child(
                    div()
                        .id("preview-demo")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.load_preview_artifact_demo(win, cx);
                        }))
                        .child("Demo"),
                )
                .when_some(view.state.preview_label.clone(), |d, lbl| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.surface_brand_selected))
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(p.text_brand))
                            .child(lbl),
                    )
                })
                .when(
                    cfg!(windows)
                        && hermes_host::preview_page_origin(&view.current_preview_url()).is_some(),
                    |d| {
                        d.child(
                            div()
                                .id("preview-vault-fill")
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px(px(6.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.open_preview_vault_picker(win, cx);
                                }))
                                .child("Key"),
                        )
                    },
                )
                .child(
                    div()
                        .id("preview-ext")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(4.0))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, _cx| {
                            if let Some(ref local_path) = this.state.preview_local_path {
                                let _ = hermes_host::open_local_file(local_path);
                            } else {
                                let url = this.state.preview_url.clone();
                                if !url.is_empty() {
                                    let _ = hermes_host::open_external_url(&url);
                                }
                            }
                        }))
                        .child("↗"),
                ),
        )
        .children(view.state.preview_error.as_ref().map(|e| {
            div()
                .flex_shrink_0()
                .min_h(px(28.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .py(px(4.0))
                .bg(to_hsla(p.danger_tint))
                .text_size(hermes_theme::ui_px(TYPE_COMPACT))
                .text_color(to_hsla(p.text_danger))
                .child(e.clone())
        }))
        .child(if cfg!(windows) {
            // Child WebView2 HWND overlays this exact region when Preview tab is visible & no modal open.
            div()
                .flex_1()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(16.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(if view.webview_creating {
                            "Initializing Preview (WebView2)…"
                        } else {
                            "Sandboxed WebView2 preview area (hidden while modal overlays open)."
                        }),
                )
        } else {
            let target_display = view
                .state
                .preview_local_path
                .as_ref()
                .map(|lp| lp.display().to_string())
                .unwrap_or_else(|| view.state.preview_url.clone());
            let copy_val = target_display.clone();
            let has_target = !target_display.trim().is_empty();
            div()
                .flex_1()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .p(px(20.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_primary))
                        .child("Preview opens in your system browser on Linux"),
                )
                .when(has_target, |d| {
                    d.child(
                        div()
                            .max_w(px(340.0))
                            .truncate()
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_tertiary))
                            .child(target_display),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("preview-linux-open")
                                    .cursor_pointer()
                                    .px(px(12.0))
                                    .py(px(5.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.surface_brand))
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_on_brand))
                                    .on_click(cx.listener(|this, _, _win, _cx| {
                                        if let Some(ref local_path) = this.state.preview_local_path {
                                            let _ = hermes_host::open_local_file(local_path);
                                        } else if !this.state.preview_url.is_empty() {
                                            let _ = hermes_host::open_external_url(
                                                &this.state.preview_url,
                                            );
                                        }
                                    }))
                                    .child("Open in Browser"),
                            )
                            .child(
                                div()
                                    .id("preview-linux-copy")
                                    .cursor_pointer()
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_secondary))
                                    .on_click(move |_, _win, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            copy_val.clone(),
                                        ));
                                    })
                                    .child("Copy"),
                            ),
                    )
                })
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenStatusSummary {
    pub running: bool,
    pub lease_holder: String,
    pub status_label: String,
}

pub fn parse_screen_status_summary(
    status: Option<&Value>,
    unavailable: bool,
) -> ScreenStatusSummary {
    if unavailable {
        return ScreenStatusSummary {
            running: false,
            lease_holder: "none".to_string(),
            status_label: "Unavailable".to_string(),
        };
    }
    let Some(v) = status else {
        return ScreenStatusSummary {
            running: false,
            lease_holder: "none".to_string(),
            status_label: "Unknown".to_string(),
        };
    };
    let running = v.get("running").and_then(Value::as_bool).unwrap_or(false);
    let lease_holder = v
        .get("lease")
        .and_then(|l| l.get("holder"))
        .and_then(Value::as_str)
        .unwrap_or("agent")
        .to_string();
    let status_label = if !running {
        "Stopped".to_string()
    } else if lease_holder == "human" {
        "Live (You control)".to_string()
    } else {
        "Live (Bot control)".to_string()
    };
    ScreenStatusSummary {
        running,
        lease_holder,
        status_label,
    }
}

fn render_screen_tab(view: &HermesAppView, cx: &mut Context<HermesAppView>) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();
    let unavailable = view.state.screen_unavailable.contains(&profile);
    let status_val = view.state.screen_status_by_profile.get(&profile);
    let summary = parse_screen_status_summary(status_val, unavailable);
    let viewer_id = view.state.screen_viewer_id_by_profile.get(&profile).cloned();
    let thumb = view.state.screen_thumbnails.get(&profile).cloned();

    let prof_ref = profile.clone();
    let prof_start = profile.clone();
    let prof_stop = profile.clone();
    let prof_take = profile.clone();
    let prof_rel = profile.clone();

    div()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .w(px(7.0))
                                .h(px(7.0))
                                .rounded_full()
                                .bg(to_hsla(if summary.running {
                                    p.status_online
                                } else if unavailable {
                                    p.text_quaternary
                                } else {
                                    p.status_pending
                                })),
                        )
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_hsla(p.text_primary))
                                .child(summary.status_label),
                        ),
                )
                .child(
                    div()
                        .id("scr-refresh")
                        .cursor_pointer()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, _cx| {
                            let _ = this.cmd_tx.send(crate::bridge::AppCommand::FetchScreenStatus {
                                profile: prof_ref.clone(),
                            });
                        }))
                        .child("Refresh"),
                ),
        )
        .when(!unavailable, |d| {
            d.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .border_b_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .when(!summary.running, |d| {
                        d.child(
                            div()
                                .id("scr-start")
                                .cursor_pointer()
                                .px(px(9.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(
                                        crate::bridge::AppCommand::StartBotScreen {
                                            profile: prof_start.clone(),
                                        },
                                    );
                                }))
                                .child("Start"),
                        )
                    })
                    .when(summary.running, |d| {
                        d.child(
                            div()
                                .id("scr-stop")
                                .cursor_pointer()
                                .px(px(9.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.danger_tint))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_danger))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(
                                        crate::bridge::AppCommand::StopBotScreen {
                                            profile: prof_stop.clone(),
                                            force: false,
                                        },
                                    );
                                }))
                                .child("Stop"),
                        )
                        .when(summary.lease_holder != "human", |d| {
                            d.child(
                                div()
                                    .id("scr-take")
                                    .cursor_pointer()
                                    .px(px(9.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_selected))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_primary))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(
                                            crate::bridge::AppCommand::AcquireScreenLease {
                                                profile: prof_take.clone(),
                                            },
                                        );
                                    }))
                                    .child("Take over"),
                            )
                        })
                        .when_some(viewer_id, |d, vid| {
                            d.child(
                                div()
                                    .id("scr-release")
                                    .cursor_pointer()
                                    .px(px(9.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(
                                            crate::bridge::AppCommand::ReleaseScreenLease {
                                                profile: prof_rel.clone(),
                                                viewer_id: vid.clone(),
                                            },
                                        );
                                    }))
                                    .child("Hand back"),
                            )
                        })
                    }),
            )
        })
        .when_some(view.state.screen_notice.clone(), |d, note| {
            d.child(
                div()
                    .px(px(10.0))
                    .py(px(5.0))
                    .bg(to_hsla(p.surface_brand_selected))
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(p.text_brand))
                    .child(note),
            )
        })
        .when_some(
            view.state
                .display_install_logs
                .get(&view.state.active_profile)
                .filter(|l| !l.is_empty())
                .cloned(),
            |d, lines| {
                d.child(
                    div()
                        .id("scr-install-logs")
                        .w_full()
                        .max_h(px(140.0))
                        .overflow_y_scroll()
                        .px(px(10.0))
                        .py(px(6.0))
                        .bg(to_hsla(p.code_bg))
                        .border_b_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(10.5))
                        .text_color(to_hsla(p.text_secondary))
                        .child(lines.join("\n")),
                )
            },
        )
        .child(
            div()
                .flex_1()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .p(px(12.0))
                .child(if let Some(src) = thumb {
                    div()
                        .w_full()
                        .rounded(px(6.0))
                        .overflow_hidden()
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .child(gpui::img(src).w_full())
                } else if unavailable {
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("Bot Desktop (Xvnc/Xfce) is not installed or enabled on this host.")
                } else if view.state.screen_suppressed.is_some() {
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .child("Human holds control — thumbnail paused for privacy.")
                } else if summary.running {
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("Waiting for screen frame…")
                } else {
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("Screen is stopped. Click Start to launch the bot desktop.")
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_screen_status_summary_handles_states() {
        let u = parse_screen_status_summary(None, true);
        assert!(!u.running);
        assert_eq!(u.status_label, "Unavailable");

        let stopped = json!({ "running": false });
        assert_eq!(parse_screen_status_summary(Some(&stopped), false).status_label, "Stopped");

        let bot_live = json!({ "running": true, "lease": { "holder": "agent" } });
        assert_eq!(
            parse_screen_status_summary(Some(&bot_live), false).status_label,
            "Live (Bot control)"
        );

        let human_live = json!({ "running": true, "lease": { "holder": "human" } });
        assert_eq!(
            parse_screen_status_summary(Some(&human_live), false).status_label,
            "Live (You control)"
        );
    }
}
