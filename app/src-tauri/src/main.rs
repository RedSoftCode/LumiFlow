// Lumiflow desktop app (Tauri 2): window, tray icon, settings, and the glue to the core engine.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
#[cfg(all(target_os = "linux", feature = "pw-direct"))]
mod capture_pw;
mod config;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use lumiflow_core::colors::to_hex;
use lumiflow_core::settings::PRESETS;
use lumiflow_core::{driver_infos, make_driver, Engine, FrameSource, Mode, Settings};
use serde_json::{json, Value};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, State, WebviewWindowBuilder, WindowEvent, Wry};

struct AppState {
    settings: Mutex<Settings>,
    engine: Mutex<Option<Engine>>,
    /// An error that happened before an engine existed (for example: no IP address)
    last_error: Mutex<Option<(String, String)>>,
    /// The window's close button was pressed and the page must ask what to do
    ask_close: AtomicBool,
    config_path: PathBuf,
}

/// Tray menu items we need to relabel.
struct TrayItems {
    toggle: MenuItem<Wry>,
}

fn is_french(settings: &Settings) -> bool {
    let lang = if settings.lang.is_empty() {
        std::env::var("LANG").unwrap_or_default()
    } else {
        settings.lang.clone()
    };
    lang.to_lowercase().starts_with("fr")
}

fn stop_engine(state: &AppState) {
    let engine = state.engine.lock().unwrap().take(); // never hold the lock while joining
    if let Some(mut e) = engine {
        e.stop();
    }
}

fn refresh_tray(app: &AppHandle) {
    let state = app.state::<AppState>();
    let running = state
        .engine
        .lock()
        .unwrap()
        .as_ref()
        .map_or(false, |e| e.is_running());
    let fr = is_french(&state.settings.lock().unwrap());
    if let Some(items) = app.try_state::<TrayItems>() {
        let label = match (running, fr) {
            (true, true) => "Arrêter la synchro",
            (true, false) => "Stop sync",
            (false, true) => "Démarrer la synchro",
            (false, false) => "Start sync",
        };
        let _ = items.toggle.set_text(label);
    }
}

fn start_engine(app: &AppHandle, mode: Mode) {
    let state = app.state::<AppState>();
    stop_engine(&state);
    *state.last_error.lock().unwrap() = None;
    let settings = state.settings.lock().unwrap().clone();
    if settings.ip.trim().is_empty() {
        *state.last_error.lock().unwrap() = Some(("no_ip".into(), "No IP address set".into()));
        return;
    }
    let driver = match make_driver(&settings.driver, settings.ip.trim()) {
        Ok(d) => d,
        Err(e) => {
            *state.last_error.lock().unwrap() = Some(("bad_driver".into(), e));
            return;
        }
    };
    let source: Option<Box<dyn FrameSource>> = if mode == Mode::Sync {
        Some(capture::make_source())
    } else {
        None
    };
    *state.engine.lock().unwrap() = Some(Engine::start(settings, mode, driver, source));
    refresh_tray(app);
}

fn quit(app: &AppHandle) {
    stop_engine(&app.state::<AppState>());
    app.exit(0);
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        return;
    }
    // The window was closed to the tray, which frees its web view: build it again. (From another
    // thread: creating a window inside an event handler can deadlock on Windows.)
    let app = app.clone();
    std::thread::spawn(move || {
        let Some(cfg) = app.config().app.windows.first().cloned() else {
            return;
        };
        match WebviewWindowBuilder::from_config(&app, &cfg).and_then(|b| b.build()) {
            Ok(w) => {
                let _ = w.set_focus();
            }
            Err(e) => eprintln!("lumiflow: cannot open the window: {e}"),
        }
    });
}

/// "Hide to the tray" closes the window for real: a hidden web view still holds 100+ MB of
/// memory and keeps its page running. The app goes on (see `RunEvent::ExitRequested` in
/// `main`) and the tray icon brings a fresh window back.
fn close_to_tray(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        // after the current command has answered the page
        let _ = app.run_on_main_thread(move || {
            let _ = w.destroy();
        });
    }
}

// ------------------------------------------------------------------ commands (called by the page)

#[tauri::command]
fn get_state(state: State<'_, AppState>) -> Value {
    let (snap, running) = match state.engine.lock().unwrap().as_ref() {
        Some(e) => (Some(e.snapshot()), e.is_running()),
        None => (None, false),
    };
    // Colors are kept as bytes by the engine; text is only made here, when the window asks.
    let (colors, fps, backend) = snap.as_ref().map_or((vec![], 0.0, String::new()), |s| {
        let colors: Vec<String> = s.colors.iter().map(|c| to_hex(*c)).collect();
        (colors, s.fps, s.backend.clone())
    });
    let engine = match (snap, state.last_error.lock().unwrap().clone()) {
        (Some(s), _) => {
            json!({"v": s.state, "code": s.code, "msg": s.msg, "mode": s.mode, "leds": s.leds})
        }
        (None, Some((code, msg))) => {
            json!({"v": "error", "code": code, "msg": msg, "mode": "", "leds": 0})
        }
        (None, None) => {
            json!({"v": "stopped", "code": "stopped", "msg": "", "mode": "", "leds": 0})
        }
    };
    let presets: Value = PRESETS
        .iter()
        .map(|(name, smooth, attack, fps)| {
            (
                (*name).to_string(),
                json!({"smooth": smooth, "attack": attack, "fps": fps}),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into();
    let drivers: Vec<Value> = driver_infos()
        .iter()
        .map(|d| json!({"id": d.id, "label": d.label, "default_leds": d.default_leds, "max_leds": d.max_leds, "note": d.note}))
        .collect();
    json!({
        "state": engine, "colors": colors, "fps": fps, "running": running,
        "settings": config::to_json(&state.settings.lock().unwrap()),
        "presets": presets, "drivers": drivers, "version": env!("CARGO_PKG_VERSION"), "backend": backend,
        "ask_close": state.ask_close.load(Ordering::SeqCst), "tray": true,
    })
}

#[tauri::command]
fn save_settings(app: AppHandle, state: State<'_, AppState>, settings: Value) {
    let mut s = state.settings.lock().unwrap();
    config::apply_json(&mut s, &settings);
    config::save(&state.config_path, &s);
    drop(s);
    refresh_tray(&app);
}

#[tauri::command]
fn start(app: AppHandle, mode: Option<String>) {
    let mode = Mode::parse(mode.as_deref().unwrap_or("sync"));
    std::thread::spawn(move || start_engine(&app, mode)); // starting can take a moment (wake-up, portal)
}

#[tauri::command]
fn stop(app: AppHandle, state: State<'_, AppState>) {
    *state.last_error.lock().unwrap() = None;
    stop_engine(&state);
    refresh_tray(&app);
}

/// The answer of the "hide or quit?" dialog.
#[tauri::command]
fn window_action(app: AppHandle, state: State<'_, AppState>, action: String, remember: bool) {
    state.ask_close.store(false, Ordering::SeqCst);
    if remember && (action == "hide" || action == "quit") {
        let mut s = state.settings.lock().unwrap();
        s.close_action = action.clone();
        config::save(&state.config_path, &s);
    }
    match action.as_str() {
        "hide" => close_to_tray(&app),
        "quit" => quit(&app),
        _ => {}
    }
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    quit(&app);
}

// ------------------------------------------------------------------ app

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            get_state,
            save_settings,
            start,
            stop,
            window_action,
            quit_app
        ])
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            let config_path = dir.join("config.json");
            let settings = config::load(&config_path);
            let fr = is_french(&settings);
            let autostart = settings.autostart && !settings.ip.is_empty();
            app.manage(AppState {
                settings: Mutex::new(settings),
                engine: Mutex::new(None),
                last_error: Mutex::new(None),
                ask_close: AtomicBool::new(false),
                config_path,
            });

            // Tray icon: keeps Lumiflow reachable when the window is hidden
            let open = MenuItem::with_id(
                app,
                "open",
                if fr {
                    "Ouvrir Lumiflow"
                } else {
                    "Open Lumiflow"
                },
                true,
                None::<&str>,
            )?;
            let toggle = MenuItem::with_id(
                app,
                "toggle",
                if fr {
                    "Démarrer la synchro"
                } else {
                    "Start sync"
                },
                true,
                None::<&str>,
            )?;
            let quit_item = MenuItem::with_id(
                app,
                "quit",
                if fr { "Quitter" } else { "Quit" },
                true,
                None::<&str>,
            )?;
            let menu = Menu::with_items(
                app,
                &[
                    &open,
                    &toggle,
                    &PredefinedMenuItem::separator(app)?,
                    &quit_item,
                ],
            )?;
            app.manage(TrayItems { toggle });
            let mut tray = TrayIconBuilder::with_id("main")
                .tooltip("Lumiflow")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => show_main(app),
                    "toggle" => {
                        let running = app
                            .state::<AppState>()
                            .engine
                            .lock()
                            .unwrap()
                            .as_ref()
                            .map_or(false, |e| e.is_running());
                        let app = app.clone();
                        std::thread::spawn(move || {
                            if running {
                                stop_engine(&app.state::<AppState>());
                                refresh_tray(&app);
                            } else {
                                start_engine(&app, Mode::Sync);
                            }
                        });
                    }
                    "quit" => quit(app),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;

            if autostart {
                start_engine(app.handle(), Mode::Sync);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // The close button sends Lumiflow to the tray or quits, as chosen by the user
                // (like Discord)
                let state = window.state::<AppState>();
                let action = state.settings.lock().unwrap().close_action.clone();
                match action.as_str() {
                    "quit" => {
                        api.prevent_close();
                        quit(window.app_handle());
                    }
                    "hide" => {} // let it close: the web view is freed, the tray stays
                    _ => {
                        api.prevent_close();
                        state.ask_close.store(true, Ordering::SeqCst); // the page shows its dialog
                    }
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while starting Lumiflow")
        .run(|_app, event| {
            // Closing the last window is not quitting: Lumiflow lives on in the tray. Real exits
            // (`app.exit`, the tray's Quit) carry an exit code and go through.
            if let RunEvent::ExitRequested {
                code: None, api, ..
            } = event
            {
                api.prevent_exit();
            }
        });
}
