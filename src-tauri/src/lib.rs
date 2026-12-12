//! Axon on a device. The host runs in the app's own process; the window is one way to
//! look at it. On Windows the process stays in the tray when the window closes; on
//! Android it outlives the screen as long as the system keeps the process.
//!
//!   invoke("rpc", {method, params}) → the host's calls (see axon-host)
//!   event "axon:event"              → every event on the assistant's bus
//!
//! A notification the assistant writes (`notify.sent`) is shown by the system here, in
//! the app's name, whether or not the window is open.
//!
//! On Android the assistant is opened by the app's Kotlin side before any window exists
//! (see `android.rs`): a foreground service keeps the process, and the window, when there
//! is one, finds the assistant already at work.

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
mod phone_sound;
mod log;

use axon_host::{Host, Options};
use axon_kernel::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};

/// The host belongs to the process, not to a window: when Android rebuilds the
/// activity, the new one finds the assistant already running.
static HOST: tokio::sync::Mutex<Option<Arc<Host>>> = tokio::sync::Mutex::const_new(None);
/// The app the events go to; replaced when the activity is rebuilt.
static APP: Mutex<Option<AppHandle>> = Mutex::new(None);

fn failure(kind: &str, message: impl std::fmt::Display) -> Value {
    json!({ "kind": kind, "message": message.to_string() })
}

/// A system language tag ("zh-Hans-CN", "ja_JP") as one of our languages.
fn language(tag: &str) -> String {
    match tag.to_lowercase().split(['-', '_']).next().unwrap_or_default() {
        "zh" => "zh-CN",
        "ja" => "ja",
        _ => "en",
    }
    .to_string()
}

/// Opens the assistant in `dir`, once in the life of the process.
async fn open(dir: PathBuf, locale: String) -> Result<Arc<Host>, Value> {
    let mut slot = HOST.lock().await;
    if let Some(host) = &*slot {
        return Ok(host.clone());
    }
    log::start(&dir);
    let options = Options { locale: Some(locale), ..Options::new(dir) };
    let host = Arc::new(Host::open(options).await.map_err(|e| failure(e.kind(), e))?);
    let _ = host.kernel().i18n().load(
        "shell",
        &[
            ("en", include_str!("../../locales/en/shell.ftl")),
            ("zh-CN", include_str!("../../locales/zh-CN/shell.ftl")),
            ("ja", include_str!("../../locales/ja/shell.ftl")),
        ],
    );
    tauri::async_runtime::spawn(forward(host.clone()));
    *slot = Some(host.clone());
    tracing::info!("the assistant is open");
    Ok(host)
}

/// The assistant for a window: the one already open, or opened now in the app's own
/// data directory.
async fn host(app: &AppHandle) -> Result<Arc<Host>, Value> {
    if let Some(host) = &*HOST.lock().await {
        return Ok(host.clone());
    }
    let dir = app.path().app_data_dir().map_err(|e| failure("io", e))?;
    open(dir, language(&sys_locale::get_locale().unwrap_or_default())).await
}

/// Passes every bus event to the window, if there is one, and the assistant's
/// notifications to the system.
async fn forward(host: Arc<Host>) {
    let mut events = host.subscribe("*");
    while let Some(event) = events.recv().await {
        let app = APP.lock().unwrap().clone();
        if let Some(app) = &app {
            let _ = app.emit("axon:event", &*event);
        }
        if event.topic == "notify.sent" {
            let text = |key: &str| event.payload[key].as_str().unwrap_or_default();
            announce(app.as_ref(), text("title"), text("body"), text("urgency"));
        }
        #[cfg(target_os = "android")]
        if event.topic == "schedule.next" {
            android::wake_at(event.payload["at"].as_i64());
        }
    }
}

/// The phone woke for a scheduled task: the scheduler looks now, and the phone stays
/// awake until what it fired has run (at most nine minutes; Android's own limit is ten).
#[cfg(target_os = "android")]
async fn woke() {
    let Some(host) = HOST.lock().await.clone() else { return };
    let checked = host.kernel().invoke("schedule.check", json!({ "wait_seconds": 540 }), "shell").await;
    match checked {
        Ok(c) => tracing::info!(fired = %c["fired"], idle = %c["idle"], "woken for the scheduled tasks"),
        Err(e) => tracing::warn!(error = %e, "woken, but the scheduler could not look"),
    }
}

/// Puts what the assistant wrote on the system's notification surface.
#[cfg(desktop)]
fn announce(app: Option<&AppHandle>, title: &str, body: &str, urgency: &str) {
    use tauri_plugin_notification::NotificationExt;
    let Some(app) = app else { return };
    // A summary waits in the app; only what needs the user now makes a sound.
    if urgency == "digest" {
        return;
    }
    let mut toast = app.notification().builder().title(title).body(body);
    if urgency == "urgent" {
        toast = toast.sound(if cfg!(windows) { "Reminder" } else { "message-new-instant" });
    }
    if let Err(e) = toast.show() {
        tracing::warn!(error = %e, "could not show the notification");
    }
}

#[cfg(target_os = "android")]
fn announce(_app: Option<&AppHandle>, title: &str, body: &str, urgency: &str) {
    android::show(title, body, urgency);
}

#[cfg(all(mobile, not(target_os = "android")))]
fn announce(_app: Option<&AppHandle>, _title: &str, _body: &str, _urgency: &str) {}

#[tauri::command]
async fn rpc(app: AppHandle, method: String, params: Value) -> Result<Value, Value> {
    let host = host(&app).await?;
    host.call(&method, params).await.map_err(|e| failure(e.kind(), e))
}

/// What depends on the device. A desktop: `{autostart}`, whether the app starts with the
/// system. Android: `{background}`, whether the system lets the app work while the phone
/// sleeps, and `{alarms}`, whether scheduled tasks wake it on the minute.
#[tauri::command]
fn shell_state(app: AppHandle) -> Value {
    #[cfg(desktop)]
    {
        use tauri_plugin_autostart::ManagerExt;
        json!({ "autostart": app.autolaunch().is_enabled().unwrap_or(false), "folders": true })
    }
    #[cfg(target_os = "android")]
    {
        let _ = app;
        let mut state = json!({});
        if let Some(on) = android::unrestricted() {
            state["background"] = json!(on);
        }
        if let Some(on) = android::exact_alarms() {
            state["alarms"] = json!(on);
        }
        state
    }
    #[cfg(all(mobile, not(target_os = "android")))]
    {
        let _ = app;
        json!({})
    }
}

/// Android: opens the system's question about working in the background.
#[tauri::command]
fn ask_background() {
    #[cfg(target_os = "android")]
    android::ask_unrestricted();
}

/// Android: opens the system's page that lets alarms ring on the minute.
#[tauri::command]
fn ask_alarms() {
    #[cfg(target_os = "android")]
    android::ask_exact_alarms();
}

/// A desktop: the system's folder picker, for the fields that take a folder. `None` when
/// the user closed it, and always on a phone, where a folder has no path to give.
#[tauri::command]
async fn pick_folder(app: AppHandle) -> Option<String> {
    #[cfg(desktop)]
    {
        use tauri_plugin_dialog::DialogExt;
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.dialog().file().pick_folder(move |picked| {
            let _ = tx.send(picked);
        });
        rx.await.ok().flatten().and_then(|p| p.into_path().ok()).map(|p| p.display().to_string())
    }
    #[cfg(mobile)]
    {
        let _ = app;
        None
    }
}

/// The end of the app's own log, for the diagnostics in the advanced settings.
#[tauri::command]
fn log_tail() -> String {
    log::tail(200)
}

#[tauri::command]
fn set_autostart(app: AppHandle, on: bool) -> Result<(), Value> {
    #[cfg(desktop)]
    {
        use tauri_plugin_autostart::ManagerExt;
        let launcher = app.autolaunch();
        if on { launcher.enable() } else { launcher.disable() }.map_err(|e| failure("io", e))
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, on);
        Ok(())
    }
}

#[cfg(desktop)]
fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// The tray is how the assistant stays reachable while it works with the window closed.
#[cfg(desktop)]
fn tray(app: &AppHandle, labels: (String, String)) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let open = MenuItem::with_id(app, "open", labels.0, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", labels.1, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let mut builder = TrayIconBuilder::with_id("axon").tooltip("Axon").menu(&menu).show_menu_on_left_click(false);
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();

    // A second start shows the window of the one that is running. Registered first, so
    // the second process leaves before it opens anything.
    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show(app)));
    }

    builder = builder.plugin(tauri_plugin_opener::init());

    #[cfg(desktop)]
    {
        builder = builder
            .plugin(tauri_plugin_notification::init())
            .plugin(tauri_plugin_dialog::init())
            .plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                Some(vec!["--hidden"]),
            ))
            // Closing the window does not stop the assistant; Quit in the tray does.
            .on_window_event(|window, event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            });
    }

    builder
        .setup(|app| {
            let handle = app.handle().clone();
            *APP.lock().unwrap() = Some(handle.clone());

            // Started with the system: stay in the tray.
            #[cfg(desktop)]
            if std::env::args().any(|a| a == "--hidden") {
                if let Some(window) = handle.get_webview_window("main") {
                    let _ = window.hide();
                }
            }

            let opened = tauri::async_runtime::block_on(host(&handle));
            if let Err(e) = &opened {
                // The window still opens and shows why; `rpc` tries again.
                tracing::error!(error = %e, "the assistant did not start");
            }

            #[cfg(desktop)]
            {
                let label = |key: &str, fallback: &str| match &opened {
                    Ok(host) => host.kernel().i18n().t(key, &[]),
                    Err(_) => fallback.to_string(),
                };
                tray(&handle, (label("tray-show", "Open Axon"), label("tray-quit", "Quit")))?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![rpc, shell_state, set_autostart, ask_background, ask_alarms, log_tail, pick_folder])
        .run(tauri::generate_context!())
        .expect("the Axon window could not be created");
}
