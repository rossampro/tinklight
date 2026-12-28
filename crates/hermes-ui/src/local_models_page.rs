use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use hermes_theme::{FONT_MONO, TYPE_BODY, TYPE_META, to_hsla};
use serde_json::Value;

use crate::app_view::HermesAppView;
use crate::bridge::AppCommand;

pub(crate) fn format_bytes(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= GIB {
        format!("{:.1} GB", bytes as f64 / GIB)
    } else if bytes as f64 >= MIB {
        format!("{:.0} MB", bytes as f64 / MIB)
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalJobRow {
    pub id: String,
    pub label: String,
    pub status: String,
    pub percent: u32,
    pub error: Option<String>,
}

impl LocalJobRow {
    pub fn is_active(&self) -> bool {
        matches!(self.status.as_str(), "running" | "paused")
    }
}

pub(crate) fn parse_local_jobs(val: &Value) -> Vec<LocalJobRow> {
    let arr = val
        .as_array()
        .or_else(|| val.get("jobs").and_then(Value::as_array));
    let Some(items) = arr else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|j| {
            let obj = j.as_object()?;
            let id = obj
                .get("id")
                .or_else(|| obj.get("job_id"))
                .and_then(Value::as_str)?
                .to_string();
            let status = obj
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("running")
                .to_string();
            let label = obj
                .get("label")
                .or_else(|| obj.get("model_id"))
                .or_else(|| obj.get("kind"))
                .or_else(|| obj.get("stage"))
                .and_then(Value::as_str)
                .unwrap_or("Local job")
                .to_string();
            let pct_raw = obj
                .get("percent")
                .and_then(Value::as_f64)
                .or_else(|| {
                    let done = obj.get("downloaded_bytes").and_then(Value::as_f64)?;
                    let total = obj.get("total_bytes").and_then(Value::as_f64)?;
                    (total > 0.0).then_some((done / total) * 100.0)
                })
                .unwrap_or(0.0);
            let percent = pct_raw.round().clamp(0.0, 100.0) as u32;
            let error = obj
                .get("error")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            Some(LocalJobRow {
                id,
                label,
                status,
                percent,
                error,
            })
        })
        .collect()
}

pub(crate) fn has_active_local_jobs(val: Option<&Value>) -> bool {
    val.map(parse_local_jobs)
        .is_some_and(|jobs| jobs.iter().any(LocalJobRow::is_active))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StagedModelRow {
    pub id: String,
    pub display_name: String,
    pub size_bytes: u64,
    pub loaded: bool,
    pub active: bool,
}

pub(crate) fn parse_staged_models(status: &Value) -> Vec<StagedModelRow> {
    let active_id = status
        .get("active_model_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let loaded_map = status.get("loaded_models").and_then(Value::as_object);
    let Some(items) = status.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|m| {
            let obj = m.as_object()?;
            let id = obj
                .get("model_id")
                .or_else(|| obj.get("id"))
                .and_then(Value::as_str)?
                .to_string();
            let display_name = obj
                .get("display_name")
                .or_else(|| obj.get("name"))
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_string();
            let size_bytes = obj
                .get("size_bytes")
                .or_else(|| obj.get("bytes"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let loaded = loaded_map.is_some_and(|map| map.contains_key(&id))
                || obj.get("loaded").and_then(Value::as_bool) == Some(true);
            let active = !active_id.is_empty() && active_id == id;
            Some(StagedModelRow {
                id,
                display_name,
                size_bytes,
                loaded,
                active,
            })
        })
        .collect()
}

pub(crate) fn parse_catalog_models(catalog: &Value) -> Vec<Value> {
    catalog
        .as_array()
        .or_else(|| catalog.get("models").and_then(Value::as_array))
        .cloned()
        .unwrap_or_default()
}

fn action_pill(
    id: SharedString,
    label: &'static str,
    bg: gpui::Rgba,
    fg: gpui::Rgba,
    hover: gpui::Hsla,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .cursor_pointer()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(5.0))
        .bg(to_hsla(bg))
        .text_size(hermes_theme::ui_px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(to_hsla(fg))
        .hover(move |s| s.bg(hover))
        .child(label)
}

pub fn render_local_models_tab(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();

    let mut root = div().flex().flex_col().gap(px(16.0));

    if let Some(notice) = &view.state.local_models_notice {
        let is_err = notice.to_ascii_lowercase().contains("error")
            || notice.to_ascii_lowercase().contains("fail")
            || notice.to_ascii_lowercase().contains("requires a local");
        root = root.child(
            div()
                .px(px(12.0))
                .py(px(8.0))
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
                    p.text_primary
                }))
                .child(notice.clone()),
        );
    }

    // 1) Hardware & Memory Budget card
    if let Some(hw) = view.state.local_models_hardware.as_ref() {
        let gpu_name = hw.get("gpu_name").and_then(Value::as_str).unwrap_or("CPU / Integrated");
        let vram_label = hw
            .get("vram_label")
            .and_then(Value::as_str)
            .unwrap_or("—");
        let vram_usable = hw
            .get("vram_usable_bytes")
            .and_then(Value::as_u64)
            .map(format_bytes)
            .unwrap_or_else(|| "—".to_string());
        let ram_avail = hw
            .get("ram_available_bytes")
            .and_then(Value::as_u64)
            .map(format_bytes)
            .unwrap_or_else(|| "—".to_string());
        let ram_total = hw
            .get("ram_total_bytes")
            .and_then(Value::as_u64)
            .map(format_bytes)
            .unwrap_or_else(|| "—".to_string());
        let util = hw.get("gpu_util_percent").and_then(Value::as_f64);
        let uma = hw.get("uma").and_then(Value::as_bool).unwrap_or(false);

        root = root.child(
            div()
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
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Hardware Budget"),
                        )
                        .when(uma, |d| {
                            d.child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(99.0))
                                    .bg(to_hsla(p.surface_brand_selected))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_brand))
                                    .child("Unified Memory"),
                            )
                        }),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .child(format!(
                            "Device: {gpu_name} · VRAM: {vram_usable} usable / {vram_label}{}",
                            util.map(|u| format!(" · Util: {u:.0}%")).unwrap_or_default()
                        )),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(format!("System RAM: {ram_avail} free / {ram_total} total")),
                ),
        );
    }

    // 2) llama.cpp Runtime & Server card
    let status_val = view.state.local_models_status.as_ref();
    let runtime_installed = status_val
        .and_then(|s| s.get("runtime_installed"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let runtime_backend = status_val
        .and_then(|s| s.get("runtime_backend"))
        .and_then(Value::as_str)
        .unwrap_or("none");
    let tag = status_val
        .and_then(|s| s.get("tag"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let update_available = status_val
        .and_then(|s| s.get("update_available"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let server_running = status_val
        .and_then(|s| s.get("server_running"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let server_url = status_val
        .and_then(|s| s.get("server_base_url"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let staged = status_val.map(parse_staged_models).unwrap_or_default();

    let prof_refresh = profile.clone();
    let prof_srv = profile.clone();
    let prof_rt = profile.clone();
    let prof_qs = profile.clone();

    root = root.child(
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
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w(px(8.0))
                                    .h(px(8.0))
                                    .rounded_full()
                                    .bg(to_hsla(if server_running {
                                        p.status_online
                                    } else {
                                        p.text_quaternary
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(if server_running {
                                        "llama.cpp Server · Running"
                                    } else {
                                        "llama.cpp Server · Stopped"
                                    }),
                            )
                            .when(update_available, |d| {
                                d.child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(99.0))
                                        .bg(to_hsla(p.badge_amber_fill))
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.badge_amber_ink))
                                        .child("Update available"),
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
                                action_pill(
                                    "lm-refresh".into(),
                                    "Refresh",
                                    p.surface_keycap,
                                    p.text_secondary,
                                    hover,
                                )
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::FetchLocalModels {
                                        profile: prof_refresh.clone(),
                                    });
                                })),
                            )
                            .when(runtime_installed, |d| {
                                let act = if server_running { "stop" } else { "start" };
                                let lbl = if server_running {
                                    "Stop Server"
                                } else {
                                    "Start Server"
                                };
                                let (bg, fg) = if server_running {
                                    (p.danger_tint, p.text_danger)
                                } else {
                                    (p.surface_brand, p.text_on_brand)
                                };
                                d.child(
                                    action_pill("lm-server-toggle".into(), lbl, bg, fg, hover)
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.state.local_models_notice = Some(format!(
                                                "{} llama.cpp server…",
                                                if act == "stop" { "Stopping" } else { "Starting" }
                                            ));
                                            let _ = this.cmd_tx.send(
                                                AppCommand::LocalServerAction {
                                                    profile: prof_srv.clone(),
                                                    action: act.to_string(),
                                                },
                                            );
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .font_family(FONT_MONO)
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_secondary))
                    .child(if runtime_installed {
                        if server_running && !server_url.is_empty() {
                            format!("Runtime: {runtime_backend} {tag} · Endpoint: {server_url}")
                        } else {
                            format!("Runtime: {runtime_backend} {tag} · Server stopped")
                        }
                    } else if status_val.is_none() {
                        "Loading local runtime status…".to_string()
                    } else {
                        "llama.cpp runtime is not installed yet.".to_string()
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(8.0))
                    .when(!runtime_installed || update_available, |d| {
                        let lbl = if update_available {
                            "Update Runtime"
                        } else {
                            "Install Runtime"
                        };
                        d.child(
                            action_pill(
                                "lm-install-rt".into(),
                                lbl,
                                p.surface_brand,
                                p.text_on_brand,
                                hover,
                            )
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state.local_models_notice =
                                    Some("Starting llama.cpp runtime install…".to_string());
                                let _ = this.cmd_tx.send(AppCommand::InstallLocalRuntime {
                                    profile: prof_rt.clone(),
                                    backend: None,
                                });
                                cx.notify();
                            })),
                        )
                    })
                    .when(!runtime_installed || staged.is_empty(), |d| {
                        d.child(
                            action_pill(
                                "lm-quickstart".into(),
                                "One-click Quickstart",
                                p.surface_keycap,
                                p.text_primary,
                                hover,
                            )
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state.local_models_notice =
                                    Some("Starting local quickstart…".to_string());
                                let _ = this.cmd_tx.send(AppCommand::QuickstartLocalModels {
                                    profile: prof_qs.clone(),
                                    model_id: None,
                                });
                                cx.notify();
                            })),
                        )
                    }),
            ),
    );

    // 3) Active Jobs strip
    let jobs = view
        .state
        .local_models_jobs
        .as_ref()
        .map(parse_local_jobs)
        .unwrap_or_default();
    let active_jobs: Vec<LocalJobRow> = jobs.into_iter().filter(LocalJobRow::is_active).collect();
    if !active_jobs.is_empty() {
        let mut jobs_card = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(14.0))
            .rounded(px(8.0))
            .bg(to_hsla(p.surface_machine))
            .border_1()
            .border_color(to_hsla(p.stroke_brand))
            .child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Active Jobs ({})", active_jobs.len())),
            );
        for (i, job) in active_jobs.iter().enumerate() {
            let frac = (job.percent as f32 / 100.0).clamp(0.0, 1.0);
            let is_paused = job.status == "paused";
            let action = if is_paused { "resume" } else { "pause" };
            let job_id = job.id.clone();
            let prof_job = profile.clone();
            jobs_card = jobs_card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.canvas))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_primary))
                                    .child(format!("{} · {} ({}%)", job.label, job.status, job.percent)),
                            )
                            .child(
                                action_pill(
                                    SharedString::from(format!("lm-job-ctl-{i}")),
                                    if is_paused { "Resume" } else { "Pause" },
                                    p.surface_keycap,
                                    p.text_secondary,
                                    hover,
                                )
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::ControlLocalDownload {
                                        profile: prof_job.clone(),
                                        job_id: job_id.clone(),
                                        action: action.to_string(),
                                    });
                                })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(5.0))
                            .rounded(px(99.0))
                            .bg(to_hsla(p.surface_keycap))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(frac))
                                    .rounded(px(99.0))
                                    .bg(to_hsla(p.surface_brand)),
                            ),
                    ),
            );
        }
        root = root.child(jobs_card);
    }

    // 4) Staged (downloaded) models
    let mut staged_card = div()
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
                .child(format!("Installed Local Models ({})", staged.len())),
        );
    if staged.is_empty() {
        staged_card = staged_card.child(
            div()
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child("No local GGUF models downloaded yet."),
        );
    } else {
        for (i, m) in staged.iter().enumerate() {
            let mid_act = m.id.clone();
            let mid_ej = m.id.clone();
            let mid_del = m.id.clone();
            let prof_act = profile.clone();
            let prof_ej = profile.clone();
            let prof_del = profile.clone();
            staged_card = staged_card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .p(px(8.0))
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
                                            .truncate()
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(m.display_name.clone()),
                                    )
                                    .when(m.active, |d| {
                                        d.child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(99.0))
                                                .bg(to_hsla(p.surface_brand_selected))
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_brand))
                                                .child("Active"),
                                        )
                                    })
                                    .when(m.loaded, |d| {
                                        d.child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(99.0))
                                                .bg(to_hsla(p.badge_green_fill))
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.badge_green_ink))
                                                .child("Loaded"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child(format!("{} · {}", m.id, format_bytes(m.size_bytes))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .when(!m.active, |d| {
                                d.child(
                                    action_pill(
                                        SharedString::from(format!("lm-act-{i}")),
                                        "Activate",
                                        p.surface_brand,
                                        p.text_on_brand,
                                        hover,
                                    )
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(AppCommand::ActivateLocalModel {
                                            profile: prof_act.clone(),
                                            model_id: mid_act.clone(),
                                        });
                                    })),
                                )
                            })
                            .when(m.loaded, |d| {
                                d.child(
                                    action_pill(
                                        SharedString::from(format!("lm-ej-{i}")),
                                        "Eject",
                                        p.surface_keycap,
                                        p.text_secondary,
                                        hover,
                                    )
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(AppCommand::EjectLocalModel {
                                            profile: prof_ej.clone(),
                                            model_id: mid_ej.clone(),
                                        });
                                    })),
                                )
                            })
                            .child(
                                action_pill(
                                    SharedString::from(format!("lm-del-{i}")),
                                    "Delete",
                                    p.danger_tint,
                                    p.text_danger,
                                    hover,
                                )
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::DeleteLocalModel {
                                        profile: prof_del.clone(),
                                        model_id: mid_del.clone(),
                                    });
                                })),
                            ),
                    ),
            );
        }
    }
    root = root.child(staged_card);

    // 5) Curated Catalog
    let catalog = view
        .state
        .local_models_catalog
        .as_ref()
        .map(parse_catalog_models)
        .unwrap_or_default();
    if !catalog.is_empty() {
        let mut cat_card = div()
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
                    .child("Curated Catalog"),
            );
        for (i, item) in catalog.iter().take(20).enumerate() {
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let name = item
                .get("display_name")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_string();
            let desc = item
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let ctx_lbl = item
                .get("native_context_label")
                .and_then(Value::as_str)
                .unwrap_or("");
            let rec = item
                .get("recommended")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let downloaded = item
                .get("downloaded")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let prof_dl = profile.clone();
            let id_dl = id.clone();
            cat_card = cat_card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .p(px(8.0))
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
                                            .truncate()
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(name),
                                    )
                                    .when(rec, |d| {
                                        d.child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(99.0))
                                                .bg(to_hsla(p.surface_brand_selected))
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_brand))
                                                .child("Recommended"),
                                        )
                                    })
                                    .when(!ctx_lbl.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_tertiary))
                                                .child(ctx_lbl.to_string()),
                                        )
                                    }),
                            )
                            .when(!desc.is_empty(), |d| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_tertiary))
                                        .child(desc),
                                )
                            }),
                    )
                    .when(!id.is_empty(), |d| {
                        d.child(
                            action_pill(
                                SharedString::from(format!("lm-cat-dl-{i}")),
                                if downloaded { "Activate" } else { "Download" },
                                if downloaded {
                                    p.surface_keycap
                                } else {
                                    p.surface_brand
                                },
                                if downloaded {
                                    p.text_primary
                                } else {
                                    p.text_on_brand
                                },
                                hover,
                            )
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                if downloaded {
                                    let _ = this.cmd_tx.send(AppCommand::ActivateLocalModel {
                                        profile: prof_dl.clone(),
                                        model_id: id_dl.clone(),
                                    });
                                } else {
                                    this.state.local_models_notice =
                                        Some(format!("Starting download for {id_dl}…"));
                                    let _ = this.cmd_tx.send(AppCommand::DownloadLocalModel {
                                        profile: prof_dl.clone(),
                                        model_id: id_dl.clone(),
                                    });
                                }
                                cx.notify();
                            })),
                        )
                    }),
            );
        }
        root = root.child(cat_card);
    }

    // 6) Hugging Face GGUF Browser & Local Sideload
    let hf_foc = view.hf_search_input.read(cx).focus_handle.is_focused(window);
    let hf_fh = view.hf_search_input.read(cx).focus_handle.clone();
    let sl_foc = view
        .sideload_path_input
        .read(cx)
        .focus_handle
        .is_focused(window);
    let sl_fh = view.sideload_path_input.read(cx).focus_handle.clone();
    let prof_hf = profile.clone();
    let prof_sl = profile.clone();

    let mut browse_card = div()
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
                .text_size(hermes_theme::ui_px(TYPE_BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Hugging Face GGUF Search & Sideload"),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(
                    div()
                        .id("lm-hf-search")
                        .cursor_text()
                        .flex_1()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if hf_foc {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&hf_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            let h = this.hf_search_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.hf_search_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(&view.hf_search_input, p, hf_foc, cx)),
                )
                .child(
                    action_pill(
                        "lm-hf-go".into(),
                        "Search HF",
                        p.surface_brand,
                        p.text_on_brand,
                        hover,
                    )
                    .on_click(cx.listener(move |this, _, _win, _cx| {
                        let q = this.hf_search_input.read(_cx).text.trim().to_string();
                        if !q.is_empty() {
                            let _ = this.cmd_tx.send(AppCommand::SearchHfModels {
                                profile: prof_hf.clone(),
                                query: q,
                            });
                        }
                    })),
                ),
        );

    if !view.state.hf_search_hits.is_empty() {
        for (i, hit) in view.state.hf_search_hits.iter().take(12).enumerate() {
            let repo = hit
                .get("repo")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let dls = hit.get("downloads").and_then(Value::as_u64).unwrap_or(0);
            let prof_files = profile.clone();
            let repo_files = repo.clone();
            let is_sel = view.state.hf_selected_repo.as_deref() == Some(repo.as_str());
            browse_card = browse_card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .p(px(7.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(if is_sel {
                        p.surface_brand_selected
                    } else {
                        p.canvas
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(11.0))
                            .child(format!("{repo} ({dls} dl)")),
                    )
                    .child(
                        action_pill(
                            SharedString::from(format!("lm-hf-files-{i}")),
                            "Files",
                            p.surface_keycap,
                            p.text_primary,
                            hover,
                        )
                        .on_click(cx.listener(move |this, _, _win, _cx| {
                            let _ = this.cmd_tx.send(AppCommand::ListHfRepoFiles {
                                profile: prof_files.clone(),
                                repo: repo_files.clone(),
                            });
                        })),
                    ),
            );
        }
    }

    if let Some(repo) = view.state.hf_selected_repo.clone()
        && !view.state.hf_repo_files.is_empty()
    {
        browse_card = browse_card.child(
            div()
                .pt(px(4.0))
                .text_size(hermes_theme::ui_px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.text_secondary))
                .child(format!("GGUF files in {repo}")),
        );
        for (i, f) in view.state.hf_repo_files.iter().take(12).enumerate() {
            let label = f
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("file")
                .to_string();
            let bytes = f.get("total_bytes").and_then(Value::as_u64).unwrap_or(0);
            let fit = f.get("fit").and_then(Value::as_str).unwrap_or("unknown");
            let paths: Vec<String> = f
                .get("paths")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let (fit_bg, fit_fg) = match fit {
                "fits-gpu" => (p.badge_green_fill, p.badge_green_ink),
                "needs-ram" => (p.badge_amber_fill, p.badge_amber_ink),
                "too-big" => (p.danger_tint, p.text_danger),
                _ => (p.badge_neutral_fill, p.badge_neutral_ink),
            };
            let prof_b = profile.clone();
            let repo_b = repo.clone();
            browse_card = browse_card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .p(px(6.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.canvas))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .truncate()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .child(format!("{label} ({})", format_bytes(bytes))),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(99.0))
                                    .bg(to_hsla(fit_bg))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(fit_fg))
                                    .child(fit.to_string()),
                            ),
                    )
                    .child(
                        action_pill(
                            SharedString::from(format!("lm-hf-dl-{i}")),
                            "Download",
                            p.surface_brand,
                            p.text_on_brand,
                            hover,
                        )
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.state.local_models_notice =
                                Some(format!("Starting download from {repo_b}…"));
                            let _ = this.cmd_tx.send(AppCommand::DownloadBrowsedModel {
                                profile: prof_b.clone(),
                                repo: repo_b.clone(),
                                paths: paths.clone(),
                            });
                            cx.notify();
                        })),
                    ),
            );
        }
    }

    // Sideload row
    browse_card = browse_card.child(
        div()
            .flex()
            .flex_row()
            .gap(px(8.0))
            .pt(px(4.0))
            .border_t_1()
            .border_color(to_hsla(p.stroke_divider))
            .child(
                div()
                    .id("lm-sideload-in")
                    .cursor_text()
                    .flex_1()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.surface_keycap))
                    .border_1()
                    .border_color(to_hsla(if sl_foc {
                        p.stroke_brand
                    } else {
                        p.stroke_field
                    }))
                    .track_focus(&sl_fh)
                    .on_click(cx.listener(|this, _, win, cx| {
                        let h = this.sideload_path_input.read(cx).focus_handle.clone();
                        win.focus(&h, cx);
                    }))
                    .on_key_down(cx.listener(|this, ev, win, cx| {
                        this.sideload_path_input
                            .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                    }))
                    .child(crate::primitives::TextInput::interactive_box(&view.sideload_path_input, p, sl_foc, cx)),
            )
            .child(
                action_pill(
                    "lm-sideload-go".into(),
                    "Sideload",
                    p.surface_keycap,
                    p.text_primary,
                    hover,
                )
                .on_click(cx.listener(move |this, _, _win, cx| {
                    let path = this.sideload_path_input.read(cx).text.trim().to_string();
                    if !path.is_empty() {
                        let _ = this.cmd_tx.send(AppCommand::SideloadLocalModel {
                            profile: prof_sl.clone(),
                            path,
                        });
                    }
                })),
            ),
    );

    root.child(browse_card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats_bytes_human_readable() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5 MB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.0 GB");
    }

    #[test]
    fn parses_jobs_and_staged_models() {
        let jobs = parse_local_jobs(&json!({
            "jobs": [
                { "id": "j1", "label": "qwen3", "status": "running", "downloaded_bytes": 50, "total_bytes": 100 },
                { "id": "j2", "label": "done-job", "status": "completed", "percent": 100 }
            ]
        }));
        assert_eq!(jobs.len(), 2);
        assert!(jobs[0].is_active());
        assert_eq!(jobs[0].percent, 50);
        assert!(!jobs[1].is_active());

        let staged = parse_staged_models(&json!({
            "active_model_id": "m1",
            "loaded_models": { "m1": {} },
            "models": [
                { "model_id": "m1", "display_name": "Qwen 3", "size_bytes": 4_000_000_000u64 },
                { "model_id": "m2", "display_name": "Llama 3", "size_bytes": 2_000_000_000u64 }
            ]
        }));
        assert_eq!(staged.len(), 2);
        assert!(staged[0].active && staged[0].loaded);
        assert!(!staged[1].active && !staged[1].loaded);
    }
}
