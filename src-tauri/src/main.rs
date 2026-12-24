//! StellarLight: ambient lighting for WLED that lives in the system tray.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod layout;
mod menu;
mod screen;
mod settings;
mod system;

use engine::Engine;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder};

static APP: OnceLock<AppHandle> = OnceLock::new();

type Shared<'a> = State<'a, Arc<Engine>>;

#[derive(serde::Serialize)]
struct Monitor {
    name: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

#[tauri::command]
fn get_settings(engine: Shared) -> settings::Settings {
    engine.settings()
}

#[tauri::command]
fn save_settings(engine: Shared, settings: settings::Settings) -> Result<(), String> {
    engine.apply(settings)
}

#[tauri::command]
fn get_status(engine: Shared) -> serde_json::Value {
    let mut value = serde_json::to_value(engine.status()).unwrap_or_default();
    value["test"] = engine.test.load(Ordering::SeqCst).into();
    value["enabled"] = engine.settings().enabled.into();
    value["autostart"] = system::autostart().into();
    value
}

#[tauri::command]
fn get_monitors(app: AppHandle) -> Result<Vec<Monitor>, String> {
    let monitors = app.available_monitors().map_err(|e| e.to_string())?;
    Ok(monitors
        .iter()
        .map(|m| Monitor { name: m.name().map(|n| n.trim_start_matches(r"\\.\").replace("DISPLAY", "Display ")).unwrap_or_default(), x: m.position().x, y: m.position().y, width: m.size().width, height: m.size().height })
        .collect())
}

#[tauri::command]
fn set_test(engine: Shared, on: bool) {
    engine.test.store(on, Ordering::SeqCst);
}

/// Where each LED samples from, so the editor shows exactly what the engine does.
#[tauri::command]
fn get_zones(engine: Shared) -> Vec<layout::Led> {
    layout::leds(&engine.settings())
}

#[tauri::command]
fn highlight(engine: Shared, segment: usize) {
    engine.highlight(segment);
}

#[tauri::command]
fn set_autostart(on: bool) -> Result<(), String> {
    system::set_autostart(on)
}

#[tauri::command]
fn default_settings() -> settings::Settings {
    settings::Settings::default()
}

#[tauri::command]
fn open_dashboard(engine: Shared) {
    let host = engine.settings().host;
    if !host.is_empty() {
        system::open_dashboard(&host);
    }
}

/// Looks for WLED at an address the user typed. Off the UI thread: it can take seconds.
#[tauri::command(async)]
fn probe_wled(host: String) -> Result<engine::Wled, String> {
    let valid = settings::Settings { host: host.clone(), path: vec![settings::Point { x: 0.0, y: 0.0, led: None }; 2], ..Default::default() };
    if host.is_empty() {
        return Err("Enter your WLED controller's IP address or name".into());
    }
    valid.validate()?;
    engine::probe(&host)
}

/// Screen rectangles as [left, top, right, bottom], without the switched-off and rotated ones.
fn screens(app: &AppHandle, off: &[[i32; 2]]) -> Vec<[i32; 4]> {
    let all: Vec<[i32; 4]> = app
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let (at, size) = (m.position(), m.size());
            [at.x, at.y, at.x + size.width as i32, at.y + size.height as i32]
        })
        .collect();
    let rotated = screen::rotated();
    let on: Vec<[i32; 4]> = all.iter().copied().filter(|m| !off.contains(&[m[0], m[1]]) && !rotated.contains(&[m[0], m[1]])).collect();
    if on.is_empty() { all } else { on }
}

#[tauri::command]
fn auto_path(app: AppHandle, engine: Shared, sides: layout::Sides) -> Vec<settings::Point> {
    layout::outline(&screens(&app, &engine.settings().off_monitors), sides)
}

/// The window (and its WebView) exists only while open.
fn open_settings(app: &AppHandle) {
    let app = app.clone();
    // Creating a WebView from inside a window procedure can deadlock on Windows.
    std::thread::spawn(move || {
        if let Some(window) = app.get_webview_window("settings") {
            let _ = window.unminimize();
            let _ = window.set_focus();
            return;
        }
        let built = WebviewWindowBuilder::new(&app, "settings", WebviewUrl::App("index.html".into()))
            .title("StellarLight")
            .inner_size(880.0, 660.0)
            .min_inner_size(720.0, 540.0)
            .decorations(false)
            .center()
            .build();
        if let Err(e) = built {
            eprintln!("cannot open settings: {e}");
        }
    });
}

fn pick(action: menu::Action) {
    let Some(app) = APP.get() else { return };
    let engine = app.state::<Arc<Engine>>();
    let result = match action {
        menu::Action::ToggleLighting => engine.update(|s| s.enabled = !s.enabled),
        menu::Action::ToggleTest => {
            engine.test.fetch_xor(true, Ordering::SeqCst);
            Ok(())
        }
        menu::Action::Brightness(level) => engine.update(|s| s.brightness = f32::from(level) / 100.0),
        menu::Action::Settings => {
            open_settings(app);
            Ok(())
        }
        menu::Action::Dashboard => {
            match engine.settings().host {
                host if host.is_empty() => open_settings(app),
                host => system::open_dashboard(&host),
            }
            Ok(())
        }
        menu::Action::ToggleAutostart => system::set_autostart(!system::autostart()),
        menu::Action::Quit => {
            app.exit(0);
            Ok(())
        }
    };
    if let Err(e) = result {
        eprintln!("{e}");
    }
}

fn model(engine: &Engine) -> menu::Model {
    let s = engine.settings();
    let status = engine.status();
    let test = engine.test.load(Ordering::SeqCst);
    let (text, health) = if s.host.is_empty() {
        ("Connect your WLED in Settings".to_string(), 2)
    } else if !s.enabled && !test {
        ("Paused".to_string(), 0)
    } else if let Some(error) = status.error {
        (error, 2)
    } else if status.reachable == Some(false) {
        (format!("WLED not responding at {}", s.host), 2)
    } else {
        (format!("{} at {:.0} fps", if test { "Testing" } else { "Lighting" }, status.fps), 1)
    };
    menu::Model {
        light: menu::theme_is_light(&s.theme),
        status: text,
        health,
        lighting: s.enabled,
        test,
        autostart: system::autostart(),
        brightness: (s.brightness * 100.0).round() as u8,
    }
}

fn main() {
    let app = tauri::Builder::default()
        // A second launch just brings up the settings of the running copy.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if !args.iter().any(|a| a == "--menu") {
                return open_settings(app);
            }
            let handle = app.clone();
            // The menu window must be created on the main thread.
            let _ = app.run_on_main_thread(move || {
                if let Ok(p) = handle.cursor_position() {
                    let (x, y) = (p.x as i32, p.y as i32);
                    let icon = windows::Win32::Foundation::RECT { left: x, top: y, right: x, bottom: y };
                    menu::show(icon, model(&handle.state::<Arc<Engine>>()), pick);
                }
            });
        }))
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            get_status,
            get_monitors,
            set_test,
            highlight,
            get_zones,
            set_autostart,
            default_settings,
            open_dashboard,
            probe_wled,
            auto_path
        ])
        .setup(|app| {
            let _ = APP.set(app.handle().clone());
            let strip = layout::outline(&screens(app.handle(), &[]), layout::Sides::All);
            let settings = settings::load(strip);
            // Until a controller is connected, launching shows the setup instead of only a tray icon.
            let setup = settings.host.is_empty();
            app.manage(Engine::start(settings));
            if setup {
                open_settings(app.handle());
            }
            let mut tray = TrayIconBuilder::new().tooltip("StellarLight").on_tray_icon_event(|tray, event| {
                let TrayIconEvent::Click { button, button_state: MouseButtonState::Up, rect, .. } = event else { return };
                let app = tray.app_handle();
                match button {
                    MouseButton::Left => open_settings(app),
                    MouseButton::Right => {
                        let at = rect.position.to_physical::<i32>(1.0);
                        let size = rect.size.to_physical::<i32>(1.0);
                        let icon = windows::Win32::Foundation::RECT { left: at.x, top: at.y, right: at.x + size.width, bottom: at.y + size.height };
                        menu::show(icon, model(&app.state::<Arc<Engine>>()), pick);
                    }
                    MouseButton::Middle => pick(menu::Action::ToggleLighting),
                }
            });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            Ok(())
        })
        .build(tauri::generate_context!());
    match app {
        Ok(app) => app.run(|_, event| {
            // Closing the settings window must not quit the tray app.
            if let tauri::RunEvent::ExitRequested { code: None, api, .. } = event {
                api.prevent_exit();
            }
        }),
        Err(e) => eprintln!("StellarLight failed to start: {e}"),
    }
}
