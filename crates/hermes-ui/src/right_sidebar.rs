use gpui::{Context, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px, rgb};
use hermes_theme::{FONT_MONO, TYPE_COMPACT, TYPE_META, to_hsla};

use crate::app_view::HermesAppView;
use crate::primitives::render_highlighted_code;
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
                        .text_size(px(TYPE_META))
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
                        .text_size(px(11.0))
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
                        .text_size(px(12.0))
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
        RightPaneTab::Files => render_files_tab(view, cx),
        RightPaneTab::Review => render_review_tab(view, window, cx),
        RightPaneTab::Preview => render_preview_tab(view, window, cx),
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
        .text_size(px(12.0))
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
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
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
                                .text_size(px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.pty.clear_screen();
                                    this.state.terminal_lines = this.pty.snapshot_lines();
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
                                .text_size(px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    let _ = this.pty.restart(&this.state.workspace_root, 96, 28);
                                    this.state.terminal_lines = this.pty.snapshot_lines();
                                    cx.notify();
                                }))
                                .child("Restart"),
                        ),
                ),
        )
        .child(screen)
}

fn render_files_tab(view: &HermesAppView, cx: &mut Context<HermesAppView>) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);

    let mut tree = div()
        .id("files-tree-scroll")
        .flex()
        .flex_col()
        .w_full()
        .flex_1()
        .overflow_y_scroll()
        .track_scroll(&view.files_scroll)
        .py(px(4.0));

    for (idx, entry) in view.state.fs_entries.iter().enumerate() {
        let indent = 8.0 + (entry.depth as f32) * 14.0;
        let path = entry.path.clone();
        let is_dir = entry.is_dir;
        let expanded = is_dir && view.state.fs_expanded.contains(&path);
        let selected = view.state.preview_file_path.as_ref() == Some(&path);
        let icon = if is_dir {
            if expanded { "▾ " } else { "▸ " }
        } else {
            "  "
        };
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
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(to_hsla(p.text_quaternary))
                        .child(icon),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(if is_dir {
                            p.text_primary
                        } else {
                            p.text_secondary
                        }))
                        .child(entry.name.clone()),
                ),
        );
    }

    let preview_pane = view.state.preview_file_text.as_ref().map(|content| {
        let name = view
            .state
            .preview_file_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_string();
        let path_copy = view
            .state
            .preview_file_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .w_full()
            .h(px(260.0))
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
                            .text_size(px(11.0))
                            .text_color(to_hsla(p.text_secondary))
                            .child(name),
                    )
                    .child(
                        div()
                            .id("file-copy-path")
                            .cursor_pointer()
                            .text_size(px(11.0))
                            .text_color(to_hsla(p.text_brand))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    path_copy.clone(),
                                ));
                            })
                            .child("Copy path"),
                    ),
            )
            .child(
                div()
                    .id("file-preview-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p(px(8.0))
                    .child(render_highlighted_code(content, p)),
            )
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
                        .text_size(px(11.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(view.state.workspace_root.display().to_string()),
                )
                .child(
                    div()
                        .id("files-open-folder")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            if let Some(dir) = hermes_host::pick_workspace_folder() {
                                this.state.workspace_root = dir;
                                this.state.fs_expanded.clear();
                                this.state.rebuild_fs_entries();
                                this.refresh_git_review();
                                cx.notify();
                            }
                        }))
                        .child("Open"),
                )
                .child(
                    div()
                        .id("files-refresh")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_size(px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.rebuild_fs_entries();
                            cx.notify();
                        }))
                        .child("↻"),
                ),
        )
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

    let (branch, files, wt_count) = match &view.state.git_snapshot {
        Some(snap) => (snap.branch.clone(), snap.files.clone(), snap.worktrees.len()),
        None => ("—".to_string(), Vec::new(), 0),
    };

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
                .text_size(px(TYPE_META))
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
                            .text_size(px(11.0))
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
                            .text_size(px(11.0))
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
                            .text_size(px(10.0))
                            .text_color(to_hsla(p.text_secondary))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                cx.stop_propagation();
                                if let Some(snap) = &this.state.git_snapshot {
                                    let res = if staged {
                                        hermes_host::git_unstage(&snap.repo_root, &path_stage)
                                    } else {
                                        hermes_host::git_stage(&snap.repo_root, &path_stage)
                                    };
                                    this.state.git_status_msg = res.err();
                                }
                                this.refresh_git_review();
                                cx.notify();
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
                                .text_size(px(10.0))
                                .text_color(to_hsla(p.text_danger))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    cx.stop_propagation();
                                    if let Some(snap) = &this.state.git_snapshot {
                                        let res =
                                            hermes_host::git_revert(&snap.repo_root, &path_revert);
                                        this.state.git_status_msg = res.err();
                                    }
                                    this.refresh_git_review();
                                    cx.notify();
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
            .text_size(px(11.0))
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
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_brand_selected))
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .text_color(to_hsla(p.text_brand))
                                .child(branch),
                        )
                        .when(wt_count > 1, |d| {
                            d.child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(to_hsla(p.text_quaternary))
                                    .child(format!("{wt_count} wt")),
                            )
                        }),
                )
                .child(
                    div()
                        .id("git-refresh")
                        .cursor_pointer()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_size(px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.refresh_git_review();
                            cx.notify();
                        }))
                        .child("Refresh"),
                ),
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
                        .text_size(px(11.0))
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
                        .child(view.commit_input.read(cx).render_box(p, commit_focused)),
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
                                .text_size(px(TYPE_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    let msg = this.commit_input.read(cx).text.clone();
                                    if let Some(snap) = &this.state.git_snapshot {
                                        match hermes_host::git_commit(&snap.repo_root, &msg) {
                                            Ok(_) => {
                                                this.commit_input.update(cx, |i, cx| i.clear(cx));
                                                this.state.git_status_msg =
                                                    Some("Committed.".to_string());
                                            }
                                            Err(e) => {
                                                this.state.git_status_msg = Some(e);
                                            }
                                        }
                                    }
                                    this.refresh_git_review();
                                    cx.notify();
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
                                .text_size(px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    if let Some(snap) = &this.state.git_snapshot {
                                        this.state.git_status_msg =
                                            Some(match hermes_host::git_push(&snap.repo_root) {
                                                Ok(_) => "Pushed.".to_string(),
                                                Err(e) => e,
                                            });
                                    }
                                    cx.notify();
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
                .gap(px(5.0))
                .px(px(8.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(to_hsla(p.stroke_hairline))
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
                        .child(view.preview_url_input.read(cx).render_box(p, url_focused)),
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
                        .text_size(px(11.0))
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
                        .text_size(px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.load_preview_artifact_demo(win, cx);
                        }))
                        .child("Demo"),
                )
                .child(
                    div()
                        .id("preview-ext")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(4.0))
                        .text_size(px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, _cx| {
                            let url = this.state.preview_url.clone();
                            if !url.is_empty() {
                                let _ = hermes_host::open_external_url(&url);
                            }
                        }))
                        .child("↗"),
                ),
        )
        .children(view.state.preview_error.as_ref().map(|e| {
            div()
                .px(px(10.0))
                .py(px(6.0))
                .bg(to_hsla(p.danger_tint))
                .text_size(px(TYPE_COMPACT))
                .text_color(to_hsla(p.text_danger))
                .child(e.clone())
        }))
        .child(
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
                        .text_size(px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("Sandboxed WebView2 preview area (hidden while modal overlays open)."),
                ),
        )
}
