#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

#[cfg(target_os = "windows")]
use gpui::WindowsWindowBackground;
use gpui::{
    App, AppContext, Bounds, QuitMode, Size, TitlebarOptions, WindowBounds, WindowOptions, px,
    size,
};
use hermes_gateway::{GatewayWsClient, TicketBridge};
use hermes_host::{
    SingleInstanceGuard, Win32TrayHost, apply_dwm_appearance, apply_window_icon_from_ico,
    hermes_home, log_line,
};
use hermes_protocol::{
    CommandsCatalogResult, ProfilesListResult, SessionListParams, SessionListResult,
};
use hermes_theme::{ThemeMode, register_bundled_fonts};
use hermes_ui::{AppCommand, AppState, GatewayUiUpdate, HermesAppView, UiPreferences};
use serde_json::json;
use tokio::sync::mpsc;

mod rpc_actions;
mod supervisor;

use supervisor::{connect_canonical, run_gateway_supervisor};

static HERMES_ICON_ICO: &[u8] = include_bytes!("../assets/icon.ico");
static TINKLIGHT_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

struct CliArgs {
    profile: String,
    session: Option<String>,
    popout: bool,
    smoke_gateway: bool,
    ws_url: Option<String>,
}

fn parse_args() -> CliArgs {
    let mut args = std::env::args().skip(1);
    let mut profile = "default".to_string();
    let mut session = None;
    let mut popout = false;
    let mut smoke_gateway = false;
    let mut ws_url = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--profile" => {
                if let Some(p) = args.next() {
                    profile = p;
                }
            }
            "--session" => session = args.next(),
            "--popout" => popout = true,
            "--smoke-gateway" => smoke_gateway = true,
            "--ws-url" => ws_url = args.next(),
            _ => {}
        }
    }
    CliArgs {
        profile,
        session,
        popout,
        smoke_gateway,
        ws_url,
    }
}

fn extract_win32_hwnd(win: &gpui::Window) -> isize {
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = HasWindowHandle::window_handle(win)
            && let RawWindowHandle::Win32(h) = handle.as_raw()
        {
            return h.hwnd.get();
        }
    }
    let _ = win;
    0
}

#[cfg(windows)]
fn attach_parent_console() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    // SAFETY: safe best-effort attach to caller's console when running --smoke-gateway.
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".to_string());
        log_line("PANIC", &format!("{msg} at {loc}"));
    }));
    hermes_host::migrate_legacy_state();
    hermes_host::register_windows_app_identity(
        "Tinklight.Desktop",
        "Tinklight",
        Some(TINKLIGHT_ICON_PNG),
    );
    let boot_start = Instant::now();
    let args = parse_args();

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .expect("tokio runtime"),
    );

    if args.smoke_gateway {
        #[cfg(windows)]
        attach_parent_console();
        let code = rt.block_on(run_smoke_gateway(
            boot_start,
            &args.profile,
            args.ws_url.as_deref(),
        ));
        std::process::exit(code);
    }

    let _guard = if args.popout {
        None
    } else {
        match SingleInstanceGuard::acquire(r"Local\Tinklight_SingleInstance") {
            Some(g) => Some(g),
            None => {
                log_line("INFO", "another Tinklight instance is already running");
                return;
            }
        }
    };

    log_line(
        "INFO",
        &format!(
            "starting tinklight version={} profile={} popout={} home={}",
            hermes_host::app_display_version(),
            args.profile,
            args.popout,
            hermes_host::display_hermes_home(Some(&args.profile))
        ),
    );

    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<AppCommand>();
    let (ui_tx, mut ui_rx) = mpsc::unbounded_channel::<GatewayUiUpdate>();
    let tray_slot: Arc<OnceLock<Arc<Win32TrayHost>>> = Arc::new(OnceLock::new());
    let prefs = UiPreferences::load();
    let initial_dark = prefs.mode == ThemeMode::Dark;
    let hotkey_enabled = prefs.global_hotkey_enabled;
    let profile_clone = args.profile.clone();
    let initial_session = args.session.clone();
    let is_popout = args.popout;
    let ws_url_override = args.ws_url.clone();
    let ui_tx_tray = ui_tx.clone();
    let tray_slot_bg = tray_slot.clone();

    let rt_bg = rt.clone();
    rt_bg.spawn(async move {
        run_gateway_supervisor(
            boot_start,
            profile_clone,
            initial_session,
            ws_url_override,
            tray_slot_bg,
            cmd_rx,
            ui_tx,
        )
        .await;
    });

    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            if let Err(e) = register_bundled_fonts(cx.text_system()) {
                log_line("WARN", &format!("font registration failed: {e}"));
            }

            let win_size = if is_popout {
                size(px(960.0), px(720.0))
            } else {
                let (w, h) = match (prefs.window_width, prefs.window_height) {
                    (Some(w), Some(h)) => hermes_ui::state::clamp_window_size(w, h),
                    _ => (1400.0, 880.0),
                };
                size(px(w), px(h))
            };
            let bounds = Bounds::centered(None, win_size, cx);
            let initial_window_bounds = if !is_popout && prefs.window_maximized {
                WindowBounds::Maximized(bounds)
            } else {
                WindowBounds::Windowed(bounds)
            };
            let options = WindowOptions {
                app_id: Some("tinklight".to_string()),
                window_bounds: Some(initial_window_bounds),
                titlebar: Some(TitlebarOptions {
                    title: Some(if is_popout {
                        "Tinklight — Pop-out".into()
                    } else {
                        "Tinklight".into()
                    }),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(Size {
                    width: px(640.0),
                    height: px(480.0),
                }),
                #[cfg(target_os = "windows")]
                windows_window_background: if initial_dark {
                    WindowsWindowBackground::MicaBackdrop
                } else {
                    WindowsWindowBackground::Opaque
                },
                ..Default::default()
            };

            let mut state = AppState::new(prefs, args.profile.clone());
            state.spawn_to_window_ms = Some(boot_start.elapsed().as_millis() as u64);

            let cmd_tx_view = cmd_tx.clone();
            let hwnd_holder = Arc::new(AtomicIsize::new(0));
            let hwnd_inner = hwnd_holder.clone();
            let window = cx
                .open_window(options, move |win, cx| {
                    let hwnd = extract_win32_hwnd(win);
                    hwnd_inner.store(hwnd, Ordering::Relaxed);
                    apply_window_icon_from_ico(hwnd, HERMES_ICON_ICO);
                    apply_dwm_appearance(hwnd, initial_dark, initial_dark);

                    let view = cx.new(|cx| {
                        let mut v = HermesAppView::new(cx, state, cmd_tx_view);
                        v.set_main_hwnd(hwnd);
                        v
                    });
                    view.update(cx, |v, cx| v.attach_window_observers(win, cx));
                    let fh = view.read(cx).composer_input.read(cx).focus_handle.clone();
                    win.focus(&fh, cx);
                    view
                })
                .expect("open main window");

            let hwnd = hwnd_holder.load(Ordering::Relaxed);
            if !is_popout && (!cfg!(windows) || hwnd != 0) {
                let tray = Arc::new(Win32TrayHost::start(
                    hwnd,
                    Some(HERMES_ICON_ICO),
                    hotkey_enabled,
                    Box::new(move |sig| {
                        let upd = match sig {
                            hermes_host::TraySignal::NotificationClicked {
                                profile: Some(profile),
                                session_id: Some(session_id),
                            } => GatewayUiUpdate::FocusSession {
                                profile,
                                session_id,
                            },
                            _ => GatewayUiUpdate::FocusQuickEntry,
                        };
                        let _ = ui_tx_tray.send(upd);
                    }),
                ));
                let _ = tray_slot.set(tray);
            }

            let view_entity = window.update(cx, |_v, _, cx| cx.entity()).ok();
            let spawn_ms = boot_start.elapsed().as_millis() as u64;
            log_line("INFO", &format!("window opened in {spawn_ms}ms"));

            if let Some(view_entity) = view_entity {
                let win_handle = window;
                cx.spawn(async move |cx| {
                    while let Some(update) = ui_rx.recv().await {
                        let is_focus = matches!(
                            update,
                            GatewayUiUpdate::FocusQuickEntry | GatewayUiUpdate::FocusSession { .. }
                        );
                        cx.update_entity(&view_entity, |view, cx| {
                            view.apply_update(update, cx);
                        });
                        if is_focus {
                            cx.update(|cx| cx.activate(true));
                            let _ = win_handle.update(cx, |view, win, cx| {
                                let fh = view.composer_input.read(cx).focus_handle.clone();
                                win.focus(&fh, cx);
                            });
                        }
                    }
                })
                .detach();
            }

            cx.activate(true);
        });
}

async fn run_smoke_gateway(boot_start: Instant, profile: &str, ws_url_override: Option<&str>) -> i32 {
    let (client, _events, _states) = GatewayWsClient::new(true);
    let tickets = Arc::new(TicketBridge::new());
    let result = connect_canonical(profile, ws_url_override, None, None, None, &client, &tickets).await;
    match result {
        Ok((_, attach_ms)) => {
            let profiles_res = client
                .call::<_, ProfilesListResult>("profiles.list", &json!({}))
                .await;
            let sessions_res = client
                .call::<_, SessionListResult>(
                    "session.list",
                    &SessionListParams {
                        profile: Some(profile.to_string()),
                        scope: Some("stored".to_string()),
                        limit: Some(25),
                        ..Default::default()
                    },
                )
                .await;
            let catalog_res = client
                .call::<_, CommandsCatalogResult>(
                    "commands.catalog",
                    &json!({ "profile": profile }),
                )
                .await;
            let profiles_summary = profiles_res.as_ref().ok().map(|r| {
                r.profiles
                    .iter()
                    .map(|p| json!({ "name": p.name, "label": p.display_label() }))
                    .collect::<Vec<_>>()
            });
            let ok = sessions_res.is_ok() && profiles_res.is_ok();
            let report = json!({
                "ok": ok,
                "total_ms": boot_start.elapsed().as_millis(),
                "gateway_attach_ms": attach_ms,
                "hermes_home": hermes_home(Some(profile)).display().to_string(),
                "profiles_count": profiles_res.as_ref().map(|r| r.profiles.len()).ok(),
                "profiles": profiles_summary,
                "profiles_err": profiles_res.as_ref().err().map(ToString::to_string),
                "sessions_count": sessions_res.as_ref().map(|r| r.sessions.len()).ok(),
                "sessions_err": sessions_res.as_ref().err().map(ToString::to_string),
                "catalog_pairs": catalog_res.as_ref().map(|c| c.pairs.len()).ok(),
            });
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            client.close().await;
            if ok { 0 } else { 1 }
        }
        Err(err) => {
            let report = json!({
                "ok": false,
                "total_ms": boot_start.elapsed().as_millis(),
                "error": err,
            });
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            1
        }
    }
}

