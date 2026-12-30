//! The tray icon and the windows: a Tauri 2 shell that hosts the existing HTML UI in WebView2 (ADR 0005).
//!
//! NOTE: Windows load the page from the loopback control API, exactly as the Chromium launcher did, and get no Tauri IPC.
//! NOTE: Closing a window destroys it, so WebView2 processes exist only while a window is open. The tray keeps the app alive.
//! NOTE: Hub work never runs on this thread. The tray only reads status and calls the same service the API uses (ADR 0004).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::{Color, Effect, EffectsBuilder};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

use crate::service::Service;

const LOG: &str = "copyclip.tray";
const CLICK_DEBOUNCE: Duration = Duration::from_millis(600);
const REVEAL_FALLBACK: Duration = Duration::from_secs(5);
// NOTE: The first three features are the ones the webview library disables by default, and passing arguments replaces its list.
// NOTE: CalculateNativeWinOcclusion makes the engine treat a cloaked window as covered and stop drawing it.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion";
/// The solid colour behind the page, matching the app theme in app.css, so the first frame is never white.
fn first_frame_color() -> Color {
    if copyclip_platform::shell::apps_use_light_theme() {
        Color(0xec, 0xee, 0xf2, 0xff)
    } else {
        Color(0x19, 0x19, 0x1c, 0xff)
    }
}

static APP: OnceLock<AppHandle> = OnceLock::new();

pub struct Shell {
    pub service: Arc<Service>,
    pub base_url: String,
    pub token: String,
    pub open_ui: bool,
}

fn launch_url(shell: &Shell, route: &str) -> String {
    format!("{}/?t={}&host=tauri#/{route}", shell.base_url, shell.token)
}

/// Ask the running app to open or focus the main window on `route`. Safe from any thread.
pub fn open_window(route: &str) {
    let Some(app) = APP.get() else { return };
    let (app2, route) = (app.clone(), route.to_string());
    let _ = app.run_on_main_thread(move || show_main(&app2, &route));
}

pub fn quit() {
    if let Some(app) = APP.get() {
        app.exit(0);
    }
}

/// Show or hide the quick flyout. Safe from any thread, used by the flyout hotkey.
pub fn toggle_flyout() {
    let Some(app) = APP.get() else { return };
    let app2 = app.clone();
    let _ = app.run_on_main_thread(move || show_flyout(&app2, None));
}

/// Refresh the tray tooltip and menu now, for example after a hotkey paused sync. Safe from any thread.
pub fn refresh() {
    let Some(app) = APP.get() else { return };
    let app2 = app.clone();
    let _ = app.run_on_main_thread(move || refresh_tray(&app2));
}

fn shell_state(app: &AppHandle) -> Arc<Shell> {
    app.state::<Arc<Shell>>().inner().clone()
}

/// Keep a window out of sight, or bring it into sight. A cloaked window still draws its page, unlike a hidden one.
fn set_cloaked(win: &WebviewWindow, cloaked: bool) {
    if let Ok(hwnd) = win.hwnd() {
        copyclip_platform::shell::set_window_cloaked(hwnd.0 as isize, cloaked);
    }
}

/// Bring a cloaked window into sight, once.
// NOTE: The window already has focus from `build_cloaked`, and focusing again here takes focus off the page, so the flyout never hears that it lost focus.
fn reveal(win: &WebviewWindow, waiting: &AtomicBool, opened: Instant, why: &str) {
    if waiting.swap(false, Ordering::SeqCst) {
        set_cloaked(win, false);
        log::info!(target: LOG, "{} window shown after {} ms ({why})", win.label(), opened.elapsed().as_millis());
    }
}

/// Build a window that draws out of sight and appears when the page reports ready, or after `REVEAL_FALLBACK` when it never does.
// NOTE: A see-through window that is in sight before its page has painted shows whatever is behind it.
fn build_cloaked<'a>(app: &AppHandle, builder: WebviewWindowBuilder<'a, tauri::Wry, AppHandle>) -> tauri::Result<(WebviewWindow, Arc<AtomicBool>)> {
    let opened = Instant::now();
    let waiting = Arc::new(AtomicBool::new(true));
    let flag = waiting.clone();
    let win = builder
        .additional_browser_args(BROWSER_ARGS)
        .visible(false)
        .on_document_title_changed(move |w, title| {
            if title.ends_with("ready") {
                reveal(&w, &flag, opened, "page painted");
            }
        })
        .build()?;
    set_cloaked(&win, true);
    let _ = win.show();
    let _ = win.set_focus();
    let (app, label, pending) = (app.clone(), win.label().to_string(), waiting.clone());
    std::thread::spawn(move || {
        std::thread::sleep(REVEAL_FALLBACK);
        let app2 = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(w) = app2.get_webview_window(&label) {
                reveal(&w, &pending, opened, "fallback");
            }
        });
    });
    Ok((win, waiting))
}

fn show_main(app: &AppHandle, route: &str) {
    let shell = shell_state(app);
    if let Some(w) = app.get_webview_window("main") {
        let _ = shell.service.navigate(route);
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let Ok(url) = launch_url(&shell, route).parse() else { return };
    let built = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
        .title("CopyClip")
        .inner_size(1120.0, 760.0)
        .min_inner_size(760.0, 520.0)
        .center()
        .background_color(first_frame_color())
        .transparent(true)
        .effects(EffectsBuilder::new().effect(Effect::Mica).build());
    if let Err(e) = build_cloaked(app, built) {
        log::error!(target: LOG, "could not open the CopyClip window: {e}");
    }
}

fn show_flyout(app: &AppHandle, at: Option<(f64, f64)>) {
    if let Some(w) = app.get_webview_window("flyout") {
        let _ = w.close();
        return;
    }
    let shell = shell_state(app);
    let Ok(url) = launch_url(&shell, "flyout").parse() else { return };
    let (w, h) = (380.0, 520.0);
    let scale = app.primary_monitor().ok().flatten().map(|m| m.scale_factor()).unwrap_or(1.0);
    let mut b = WebviewWindowBuilder::new(app, "flyout", WebviewUrl::External(url))
        .title("CopyClip")
        .inner_size(w, h)
        .decorations(false)
        .resizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .background_color(first_frame_color())
        .transparent(true)
        .effects(EffectsBuilder::new().effect(Effect::Acrylic).build());
    if let Some((px, py)) = at {
        let (x, y) = (px / scale, py / scale);
        b = b.position((x - w).max(8.0), (y - h - 12.0).max(8.0));
    } else {
        b = b.center();
    }
    match build_cloaked(app, b) {
        Ok((win, waiting)) => {
            let w2 = win.clone();
            win.on_window_event(move |e| {
                // NOTE: The flyout closes when it loses focus, but focus can move while it is still out of sight.
                if matches!(e, WindowEvent::Focused(false)) && !waiting.load(Ordering::SeqCst) {
                    let _ = w2.close();
                }
            });
        }
        Err(e) => log::error!(target: LOG, "could not open the flyout: {e}"),
    }
}

fn left_click_mode(shell: &Shell) -> String {
    copyclip_core::config::load_config(&shell.service.config_path, false)
        .ok()
        .and_then(|c| c.get("tray_left_click").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| "window".into())
}

fn device_rows(shell: &Shell) -> Vec<(String, String, bool)> {
    let status = shell.service.status();
    status["nodes"]
        .as_object()
        .map(|nodes| {
            nodes
                .iter()
                .filter(|(n, _)| *n != "laptop")
                .map(|(n, info)| {
                    let mut state = if info["available"] == true { "connected".to_string() } else { "unreachable".to_string() };
                    if info["locked"] == true {
                        state.push_str(", locked");
                    }
                    let paused = info["paused"] == true;
                    if paused {
                        state.push_str(" (paused)");
                    }
                    let label = info["label"].as_str().unwrap_or(n).to_string();
                    (n.clone(), format!("{label}: {state}"), paused)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn tooltip(shell: &Shell) -> String {
    let status = shell.service.status();
    if status["paused"] == true {
        return "CopyClip: paused".into();
    }
    let rows = device_rows(shell);
    let up =
        status["nodes"].as_object().map(|n| n.iter().filter(|(k, v)| *k != "laptop" && v["available"] == true && v["paused"] != true).count()).unwrap_or(0);
    format!("CopyClip: {up}/{} connected", rows.len())
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let shell = shell_state(app);
    let paused = shell.service.hub.paused();
    let sep = || PredefinedMenuItem::separator(app);
    let open = MenuItem::with_id(app, "open", "Open CopyClip", true, None::<&str>)?;
    let pause: Box<dyn tauri::menu::IsMenuItem<tauri::Wry>> = if paused {
        Box::new(MenuItem::with_id(app, "resume", "Resume sync", true, None::<&str>)?)
    } else {
        Box::new(Submenu::with_id_and_items(
            app,
            "pause",
            "Pause sync",
            true,
            &[
                &MenuItem::with_id(app, "pause15", "For 15 minutes", true, None::<&str>)?,
                &MenuItem::with_id(app, "pause60", "For 1 hour", true, None::<&str>)?,
                &MenuItem::with_id(app, "pause_forever", "Until I resume", true, None::<&str>)?,
            ],
        )?)
    };
    let mut devices: Vec<Submenu<tauri::Wry>> = Vec::new();
    for (name, label, dev_paused) in device_rows(&shell) {
        let toggle = MenuItem::with_id(app, format!("dev:{name}"), if dev_paused { "Resume sync" } else { "Pause sync" }, true, None::<&str>)?;
        devices.push(Submenu::with_id_and_items(app, format!("devmenu:{name}"), label, true, &[&toggle])?);
    }
    let send = MenuItem::with_id(app, "send", "Send current clipboard to devices", true, None::<&str>)?;
    let shots = MenuItem::with_id(app, "shots", "Open screenshots folder", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    let logs = MenuItem::with_id(app, "logs", "View logs", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let (s1, s2, s3, s4) = (sep()?, sep()?, sep()?, sep()?);
    let mut items: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = vec![&open, &s1, pause.as_ref(), &s2];
    for d in &devices {
        items.push(d);
    }
    items.extend([&s3 as &dyn tauri::menu::IsMenuItem<tauri::Wry>, &send, &shots, &settings, &logs, &s4, &quit]);
    Menu::with_items(app, &items)
}

fn on_menu(app: &AppHandle, id: &str) {
    let shell = shell_state(app);
    let svc = &shell.service;
    match id {
        "open" => show_main(app, "overview"),
        "settings" => show_main(app, "settings"),
        "logs" => show_main(app, "logs"),
        "resume" | "pause_forever" => {
            let _ = svc.set_paused(id == "pause_forever", None);
        }
        "pause15" => {
            let _ = svc.set_paused(true, Some(15.0));
        }
        "pause60" => {
            let _ = svc.set_paused(true, Some(60.0));
        }
        "send" => {
            let svc = svc.clone();
            std::thread::spawn(move || {
                if let Err(e) = svc.send_clipboard() {
                    log::warn!(target: LOG, "send clipboard from tray failed: {}", e.message);
                }
            });
        }
        "shots" => {
            if let Err(e) = svc.open_folder("screenshots") {
                log::error!(target: LOG, "could not open the screenshots folder: {}", e.message);
            }
        }
        "quit" => app.exit(0),
        other => {
            if let Some(name) = other.strip_prefix("dev:") {
                let paused = svc.hub.is_device_paused(name);
                let _ = svc.device_pause(name, !paused);
            }
        }
    }
    refresh_tray(app);
}

fn refresh_tray(app: &AppHandle) {
    let shell = shell_state(app);
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(tooltip(&shell)));
        if let Ok(menu) = build_menu(app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

/// Run the tray and window event loop on this thread until Quit. Returns when the app exits.
pub fn run(shell: Shell, on_exit: Arc<dyn Fn()>) {
    copyclip_platform::shell::allow_dark_menus();
    let open_ui = shell.open_ui;
    let shell = Arc::new(shell);
    let last_click: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
    let app = tauri::Builder::default()
        .manage(shell.clone())
        .setup(move |app| {
            let handle = app.handle().clone();
            let _ = APP.set(handle.clone());
            crate::hotkeys::start(shell.service.clone());
            let menu = build_menu(&handle)?;
            let lc = last_click.clone();
            let mut tray = TrayIconBuilder::with_id("main")
                .tooltip(tooltip(&shell))
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| on_menu(app, event.id.as_ref()))
                .on_tray_icon_event(move |tray, event| match event {
                    TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, position, .. } => {
                        let mut last = lc.lock().unwrap();
                        if last.is_some_and(|t| t.elapsed() < CLICK_DEBOUNCE) {
                            return;
                        }
                        *last = Some(Instant::now());
                        let app = tray.app_handle();
                        let shell = shell_state(app);
                        if left_click_mode(&shell) == "flyout" {
                            show_flyout(app, Some((position.x, position.y)));
                        } else {
                            show_main(app, "overview");
                        }
                    }
                    TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => show_main(tray.app_handle(), "overview"),
                    TrayIconEvent::Enter { .. } => refresh_tray(tray.app_handle()),
                    _ => {}
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            let h2 = handle.clone();
            std::thread::Builder::new().name("copyclip-tray-refresh".into()).spawn(move || loop {
                std::thread::sleep(Duration::from_secs(5));
                let h3 = h2.clone();
                if h2.run_on_main_thread(move || refresh_tray(&h3)).is_err() {
                    break;
                }
            })?;
            if open_ui {
                show_main(&handle, "overview");
            }
            Ok(())
        })
        .build(tauri::generate_context!());
    let app = match app {
        Ok(a) => a,
        Err(e) => {
            log::error!(target: LOG, "the tray and window shell could not start: {e}");
            return;
        }
    };
    // run_return hands control back after Quit. A Windows shutdown or restart never returns, so `on_exit` runs inside the Exit event (BUG-036).
    app.run_return(move |_app, event| match event {
        // Closing the last window must not end the app. Only Quit (an explicit exit code) does.
        RunEvent::ExitRequested { api, code: None, .. } => api.prevent_exit(),
        RunEvent::Exit => on_exit(),
        _ => {}
    });
}
