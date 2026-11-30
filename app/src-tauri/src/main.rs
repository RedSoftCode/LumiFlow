// Lumiflow desktop app (Tauri 2): window, tray icon, settings, and the glue to the core engine.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod update;
mod capture;
#[cfg(all(target_os = "linux", feature = "pw-direct"))]
mod capture_pw;
mod config;
mod desktop;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use lumiflow_core::colors::to_hex;
use lumiflow_core::settings::PRESETS;
use lumiflow_core::tty::{PortInfo, Tty};
use lumiflow_core::{flash, lamp};
use lumiflow_core::{driver_infos, make_output, Engine, FrameSource, Mode, Settings};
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
    let driver = match make_output(&settings.driver, settings.ip.trim(), &settings.bridge) {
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
                let _ = w.show(); // the window is declared hidden (see `--hidden` in `main`)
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
        "screen_saved": screen_saved(),
    })
}

#[tauri::command]
fn save_settings(app: AppHandle, state: State<'_, AppState>, settings: Value) {
    let mut s = state.settings.lock().unwrap();
    let login = s.login;
    config::apply_json(&mut s, &settings);
    config::save(&state.config_path, &s);
    let login = (login != s.login).then_some(s.login);
    drop(s);
    if let Some(on) = login {
        desktop::set_login(&app, on);
    }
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

/// A screen is remembered: the sync starts without asking which one to share.
fn screen_saved() -> bool {
    #[cfg(all(target_os = "linux", feature = "pw-direct"))]
    {
        capture_pw::token_file().is_some_and(|p| p.exists())
    }
    #[cfg(not(all(target_os = "linux", feature = "pw-direct")))]
    {
        false
    }
}

/// "Change screen": forget the remembered screen; a running sync restarts and asks again.
#[tauri::command]
fn forget_screen(app: AppHandle, state: State<'_, AppState>) {
    #[cfg(all(target_os = "linux", feature = "pw-direct"))]
    if let Some(p) = capture_pw::token_file() {
        let _ = std::fs::remove_file(p);
    }
    let running = state.engine.lock().unwrap().as_ref().is_some_and(|e| e.is_running());
    if running {
        std::thread::spawn(move || start_engine(&app, Mode::Sync));
    }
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

// ------------------------------------------------------------------ USB board

/// The lamp firmware built together with this app (empty when the app was built without it).
const LAMP_IMAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lamp_s2mini.bin"));
const LAMP_FW_VERSION: &str = env!("LUMIFLOW_FW_VERSION");
/// Progress of the running install, 0-100.
static INSTALL_PERCENT: AtomicU32 = AtomicU32::new(0);

const HOW_TO_INSTALL_MODE: &str =
    "Put the board in install mode: hold button 0, press and release RST, release 0. Then try again.";

/// The sync is using the USB port: nothing else may talk on it.
fn serial_busy(state: &AppState) -> bool {
    let running = state.engine.lock().unwrap().as_ref().is_some_and(|e| e.is_running());
    running && state.settings.lock().unwrap().driver == "serial"
}

fn board_json(port: &PortInfo, board: &lamp::Board) -> Value {
    match board {
        lamp::Board::Lamp(i) => json!({
            "port": port.path, "kind": "lamp", "fw": i.fw, "board": i.board, "leds": i.leds,
            "max_ma": i.max_ma, "order": i.order, "idle_ms": i.idle_ms,
            "wifi": i.wifi, "mqtt": i.mqtt, "ip": i.ip, "paired": i.paired, "sync": i.sync,
            "stored": i.stored.map(|n| json!({
                "ssid": n.ssid, "wifi_pass": n.wifi_pass, "mqtt_host": n.mqtt_host,
                "mqtt_user": n.mqtt_user, "mqtt_pass": n.mqtt_pass
            })),
            "network": !lamp::newer("0.3.1", &i.fw),
            "update": !LAMP_IMAGE.is_empty() && i.board == "s2mini" && lamp::newer(LAMP_FW_VERSION, &i.fw),
        }),
        lamp::Board::Loader => json!({"port": port.path, "kind": "new"}),
        lamp::Board::Other => json!({"port": port.path, "kind": "other"}),
    }
}

/// The boards plugged in by USB, and the firmware version this app can install.
#[tauri::command(async)]
fn lamp_scan(state: State<'_, AppState>) -> Value {
    if serial_busy(&state) {
        return json!({"busy": true});
    }
    let boards: Vec<Value> = lamp::scan().iter().map(|(p, b)| board_json(p, b)).collect();
    let bundled = if LAMP_IMAGE.is_empty() { Value::Null } else { json!(LAMP_FW_VERSION) };
    json!({"busy": false, "boards": boards, "bundled": bundled})
}

/// Changes one setting kept in the board.
#[tauri::command(async)]
fn lamp_set(state: State<'_, AppState>, port: String, key: String, value: u32) -> Result<Value, String> {
    if serial_busy(&state) {
        return Err("Stop the sync first.".into());
    }
    let key = match key.as_str() {
        "max_ma" => lamp::KEY_MAX_MA,
        "order" => lamp::KEY_ORDER,
        "pin" => lamp::KEY_PIN,
        "idle_ms" => lamp::KEY_IDLE_MS,
        _ => return Err("unknown setting".into()),
    };
    let value = u16::try_from(value).map_err(|_| "value too large".to_string())?;
    let mut tty = Tty::open(&port).map_err(|e| e.to_string())?;
    let info = lamp::set(&mut tty, key, value)?;
    Ok(json!({"max_ma": info.max_ma, "order": info.order, "pin": info.pin, "idle_ms": info.idle_ms}))
}

/// Step of the running network setup: (done, total).
static NET_DONE: AtomicU32 = AtomicU32::new(0);
static NET_TOTAL: AtomicU32 = AtomicU32::new(0);

#[tauri::command]
fn lamp_network_progress() -> Value {
    json!({"done": NET_DONE.load(Ordering::Relaxed), "total": NET_TOTAL.load(Ordering::Relaxed)})
}

/// Saves the Wi-Fi and broker settings in the board. Empty values are left as they are on the
/// board. Each saved value restarts the board, so it is found again before the next one.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
fn lamp_network(
    state: State<'_, AppState>,
    port: String,
    wifi_ssid: Option<String>,
    wifi_pass: Option<String>,
    mqtt_host: Option<String>,
    mqtt_port: Option<u32>,
    mqtt_user: Option<String>,
    mqtt_pass: Option<String>,
) -> Result<Value, String> {
    use std::thread::sleep;
    use std::time::Duration;

    if serial_busy(&state) {
        return Err("Stop the sync first.".into());
    }
    let keep = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    // passwords are kept as typed (spaces can be part of them)
    let keep_raw = |v: Option<String>| v.filter(|s| !s.is_empty());
    let texts: Vec<(u8, String)> = [
        (lamp::KEY_WIFI_SSID, keep(wifi_ssid)),
        (lamp::KEY_WIFI_PASS, keep_raw(wifi_pass)),
        (lamp::KEY_MQTT_HOST, keep(mqtt_host)),
        (lamp::KEY_MQTT_USER, keep(mqtt_user)),
        (lamp::KEY_MQTT_PASS, keep_raw(mqtt_pass)),
    ]
    .into_iter()
    .filter_map(|(k, v)| v.map(|v| (k, v)))
    .collect();
    for (_, v) in &texts {
        lamp::set_str_frame(0, v)?; // check every length before changing anything
    }
    let port_value = match mqtt_port {
        Some(p) if (1..=65535).contains(&p) => Some(p as u16),
        Some(_) => return Err("The MQTT port must be between 1 and 65535.".into()),
        None => None,
    };
    let total = texts.len() as u32 + u32::from(port_value.is_some());
    if total == 0 {
        return Err("Nothing to save.".into());
    }
    NET_DONE.store(0, Ordering::Relaxed);
    NET_TOTAL.store(total, Ordering::Relaxed);

    // Only ever write to a board that was recognised, and that knows these settings
    let mut path = match lamp::scan().into_iter().find(|(p, _)| p.path == port) {
        Some((_, lamp::Board::Lamp(i))) if lamp::newer("0.3.1", &i.fw) => {
            return Err("Update the board first: its firmware does not know the Wi-Fi settings yet.".into())
        }
        Some((p, lamp::Board::Lamp(_))) => p.path,
        _ => return Err("The board is no longer plugged in.".into()),
    };
    // the board restarts after each saved value: wait for it before the next one
    let reopen = || -> Result<String, String> {
        sleep(Duration::from_millis(1200));
        lamp::wait_for(false, Duration::from_secs(12))
            .map(|(p, _)| p.path)
            .ok_or_else(|| "The board did not come back after restarting. Unplug it and plug it in again.".to_string())
    };
    for (key, value) in &texts {
        let mut tty = Tty::open(&path).map_err(|e| e.to_string())?;
        lamp::set_str(&mut tty, *key, value)?;
        drop(tty);
        NET_DONE.fetch_add(1, Ordering::Relaxed);
        path = reopen()?;
    }
    if let Some(p) = port_value {
        let mut tty = Tty::open(&path).map_err(|e| e.to_string())?;
        lamp::set(&mut tty, lamp::KEY_MQTT_PORT, p)?;
        drop(tty);
        NET_DONE.fetch_add(1, Ordering::Relaxed);
        path = reopen()?;
    }
    // Joining Wi-Fi then the broker takes a while: ask every second, for up to 25 s, until the
    // board is connected (to the broker too when everything it needs for it is stored).
    let mut tty = Tty::open(&path).map_err(|e| e.to_string())?;
    let mut i = lamp::hello(&mut tty)?;
    for _ in 0..25 {
        let wants_mqtt = i.stored.map_or(true, |n| n.mqtt_ready());
        if i.wifi && (i.mqtt || !wants_mqtt) {
            break;
        }
        sleep(Duration::from_secs(1));
        i = lamp::hello(&mut tty)?;
    }
    let stored = i.stored.map(|n| json!({
        "ssid": n.ssid, "wifi_pass": n.wifi_pass, "mqtt_host": n.mqtt_host,
        "mqtt_user": n.mqtt_user, "mqtt_pass": n.mqtt_pass
    }));
    Ok(json!({"port": path, "wifi": i.wifi, "mqtt": i.mqtt, "ip": i.ip, "stored": stored}))
}

#[tauri::command]
fn lamp_progress() -> u32 {
    INSTALL_PERCENT.load(Ordering::Relaxed)
}

/// Installs (or updates) the firmware on the board at `port`.
#[tauri::command(async)]
fn lamp_install(state: State<'_, AppState>, port: String) -> Result<Value, String> {
    use std::thread::sleep;
    use std::time::Duration;

    if LAMP_IMAGE.is_empty() {
        return Err("This build of Lumiflow does not include the board firmware.".into());
    }
    if serial_busy(&state) {
        return Err("Stop the sync first.".into());
    }
    INSTALL_PERCENT.store(0, Ordering::Relaxed);
    // Only ever write to a board that was recognised
    let (found, board) = lamp::scan()
        .into_iter()
        .find(|(p, _)| p.path == port)
        .ok_or("The board is no longer plugged in.")?;
    let loader = match board {
        lamp::Board::Loader => found,
        lamp::Board::Lamp(_) => {
            // ask the running firmware to restart into the chip's loader
            let mut tty = Tty::open(&port).map_err(|e| e.to_string())?;
            let _ = lamp::ask(&mut tty, &lamp::control_frame(lamp::CMD_BOOTLOADER, &[]), Duration::from_millis(600));
            drop(tty);
            sleep(Duration::from_secs(1));
            lamp::wait_for(true, Duration::from_secs(8)).map(|(p, _)| p).ok_or(HOW_TO_INSTALL_MODE)?
        }
        lamp::Board::Other => return Err(HOW_TO_INSTALL_MODE.into()),
    };
    sleep(Duration::from_millis(300));
    let mut tty = Tty::open(&loader.path).map_err(|e| e.to_string())?;
    flash::install(&mut tty, LAMP_IMAGE, 0, &mut |p| {
        INSTALL_PERCENT.store((p * 100.0) as u32, Ordering::Relaxed)
    })?;
    flash::restart(&mut tty);
    drop(tty);
    // After a first install the board waits for its RST button; after an update it restarts alone
    match lamp::wait_for(false, Duration::from_secs(6)) {
        Some((p, lamp::Board::Lamp(i))) => Ok(json!({"port": p.path, "fw": i.fw, "press_rst": false})),
        _ => Ok(json!({"press_rst": true})),
    }
}

// ------------------------------------------------------------------ app updates

/// Is a newer Lumiflow published? See update.rs.
#[tauri::command(async)]
fn app_update_check() -> Result<Value, String> {
    update::check()
}

#[tauri::command]
fn app_update_progress() -> u32 {
    update::PROGRESS.load(Ordering::Relaxed)
}

/// Downloads and starts the new version, then quits this one.
#[tauri::command(async)]
fn app_update_install(app: AppHandle, url: String, size: u64) -> Result<(), String> {
    update::install(&url, size)?;
    quit(&app);
    Ok(())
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
            forget_screen,
            quit_app,
            lamp_scan,
            lamp_set,
            lamp_progress,
            lamp_install,
            lamp_network,
            lamp_network_progress,
            app_update_check,
            app_update_progress,
            app_update_install
        ])
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            let config_path = dir.join("config.json");
            let settings = config::load(&config_path);
            let fr = is_french(&settings);
            let autostart = settings.autostart && !settings.ip.is_empty();
            let login = settings.login;
            #[cfg(all(target_os = "linux", feature = "pw-direct"))]
            capture_pw::set_token_file(dir.join("screen-token"));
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

            // Applications menu (AppImage), and the login entry kept pointing at this copy
            desktop::install_menu_entry(app.handle());
            if login {
                desktop::set_login(app.handle(), true);
            }
            // The window is declared hidden so that a start at login shows nothing: open it
            // unless started that way (then close it for real, as "hide to the tray" does).
            if desktop::hidden_start() {
                close_to_tray(app.handle());
            } else if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            }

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
