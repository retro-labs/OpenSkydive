// SPDX-License-Identifier: GPL-3.0-only

//! The desktop shell: two windows, global shortcuts and the commands the web view calls.
//! Everything it knows about the product comes from the engine's view.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(any(target_os = "macos", windows)))]
compile_error!("OpenSkydive runs on macOS and Windows");

mod duplex;
#[cfg(target_os = "macos")]
mod macos;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use openskydive_bridge::Bridge;
use openskydive_engine::{Access, Command, Engine, HostSession, Keys, LocalCommand, Revision, Shell, View};
use openskydive_platform::{Point, Rect};
#[cfg(target_os = "macos")]
use openskydive_platform_macos::platform;
#[cfg(windows)]
use openskydive_platform_windows::platform;
use serde::Serialize;
use tauri::ipc::Response;
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, PhysicalPosition, Position, RunEvent, State,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

const MAIN: &str = "main";
const OVERLAY: &str = "overlay";
/// Show/hide, pick, dictate, stop, inspect. Control + Alt (Option on macOS).
const SHORTCUTS: [Code; 5] = [Code::Space, Code::KeyP, Code::KeyR, Code::Period, Code::KeyK];

struct Desk {
    engine: Engine,
    /// The connection dialog is open. Only the stop shortcut works meanwhile.
    modal: AtomicBool,
    /// Height of window chrome that the toolkit counts as part of the inner size.
    chrome: OnceLock<f64>,
}

#[derive(Serialize)]
struct Environment {
    macos: bool,
    keys: ShortcutLabels,
}

#[derive(Serialize)]
struct ShortcutLabels {
    pick: &'static str,
    inspect: &'static str,
    voice: &'static str,
    stop: &'static str,
}

const LABELS: ShortcutLabels = if cfg!(target_os = "macos") {
    ShortcutLabels {
        pick: "⌃⌥P",
        inspect: "⌃⌥K",
        voice: "⌃⌥R",
        stop: "⌃⌥.",
    }
} else {
    ShortcutLabels {
        pick: "Ctrl+Alt+P",
        inspect: "Ctrl+Alt+K",
        voice: "Ctrl+Alt+R",
        stop: "Ctrl+Alt+.",
    }
};

struct Window(AppHandle);

impl Window {
    /// The ring has a fixed offset. A control gets a fitted outline and cursor,
    /// with room for the label even when the control is a small icon.
    fn mark(&self, point: Point, label: &str, bounds: Option<Rect>) {
        let Some(overlay) = self.0.get_webview_window(OVERLAY) else {
            return;
        };
        let mac = cfg!(target_os = "macos");
        let scale = if mac {
            1.0
        } else {
            overlay
                .monitor_from_point(point.x, point.y)
                .ok()
                .flatten()
                .map_or(1.0, |monitor| monitor.scale_factor())
        };
        let (width, height, offset_y, outline) = match bounds {
            None => (260.0, 100.0, 66.0, None),
            Some(b) => {
                let w = b.width / scale;
                let h = b.height / scale;
                ((w + 76.0).max(260.0), h + 80.0, h / 2.0 + 40.0, Some([w, h]))
            }
        };
        let left = point.x - width * scale / 2.0;
        let top = point.y - offset_y * scale;
        let position: Position = if mac {
            LogicalPosition::new(left, top).into()
        } else {
            PhysicalPosition::new(left, top).into()
        };
        let _ = overlay.set_position(position);
        let _ = overlay.set_size(LogicalSize::new(width, height));
        let _ = self.0.emit_to(OVERLAY, "annotation", (label, outline));
        let _ = overlay.show();
    }
}

fn reveal(app: &AppHandle) {
    if let Some(main) = app.get_webview_window(MAIN) {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
    }
}

impl Shell for Window {
    fn render(&self, view: &View) {
        let _ = self.0.emit_to(MAIN, "view", view);
    }

    fn reveal(&self) {
        reveal(&self.0);
    }

    fn annotate(&self, point: Point, label: &str) {
        self.mark(point, label, None);
    }

    fn highlight(&self, bounds: Rect, label: &str) {
        let center = Point {
            x: bounds.x + bounds.width / 2.0,
            y: bounds.y + bounds.height / 2.0,
        };
        self.mark(center, label, Some(bounds));
    }

    fn clear_annotation(&self) {
        if let Some(overlay) = self.0.get_webview_window(OVERLAY) {
            let _ = overlay.hide();
        }
    }

    fn restore_draft(&self, text: &str) {
        let _ = self.0.emit_to(MAIN, "draft", text);
    }

    fn send_draft(&self) {
        let _ = self.0.emit_to(MAIN, "send", ());
    }

    fn preview(&self, tag: u64, jpeg: &[u8]) {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let _ = self.0.emit_to(MAIN, "preview", (tag, STANDARD.encode(jpeg)));
    }

    fn copy(&self, text: &str) {
        let _ = self.0.clipboard().write_text(text);
    }
}

#[tauri::command]
fn command(desk: State<'_, Desk>, command: Command) {
    desk.engine.command(command);
}

#[tauri::command]
async fn submit(desk: State<'_, Desk>, text: String, local_session: Option<u64>) -> Result<bool, String> {
    Ok(match local_session {
        Some(session) => desk.engine.submit_local(session, text).await,
        None => desk.engine.submit(text).await,
    })
}

#[tauri::command]
async fn revise(desk: State<'_, Desk>, mode: Revision, text: String) -> Result<bool, String> {
    Ok(desk.engine.revise(mode, text).await)
}

#[tauri::command]
async fn connect(desk: State<'_, Desk>, access: Access) -> Result<(), String> {
    desk.engine.connect(access).await.map_err(|failure| failure.0)
}

#[tauri::command]
async fn sessions(desk: State<'_, Desk>) -> Result<Vec<HostSession>, String> {
    desk.engine.sessions().await.map_err(|failure| failure.0)
}

#[tauri::command]
async fn view(desk: State<'_, Desk>) -> Result<Option<View>, String> {
    Ok(desk.engine.view().await)
}

/// JPEG bytes of the current target's capture, empty when there is none.
#[tauri::command]
async fn image(desk: State<'_, Desk>) -> Result<Response, String> {
    Ok(Response::new(
        desk.engine.image().await.map(|jpeg| jpeg.to_vec()).unwrap_or_default(),
    ))
}

#[tauri::command]
async fn choose_folder(app: AppHandle) -> Option<String> {
    let folder = app.dialog().file().blocking_pick_folder()?.into_path().ok()?;
    Some(folder.to_string_lossy().into_owned())
}

#[tauri::command]
fn environment() -> Environment {
    Environment {
        macos: cfg!(target_os = "macos"),
        keys: LABELS,
    }
}

#[tauri::command]
fn modal(desk: State<'_, Desk>, open: bool) {
    desk.modal.store(open, Ordering::Relaxed);
}

/// Makes the page's viewport exactly `height` tall, in logical units. `viewport` is its
/// current height. On macOS the size the toolkit calls inner still includes the title bar,
/// so the difference is measured once, before the first resize, and added back.
#[tauri::command]
fn fit(window: WebviewWindow, desk: State<'_, Desk>, height: f64, viewport: f64) {
    if let (Ok(inner), Ok(scale)) = (window.inner_size(), window.scale_factor()) {
        let chrome = *desk
            .chrome
            .get_or_init(|| (f64::from(inner.height) / scale - viewport).max(0.0));
        let _ = window.set_size(LogicalSize::new(f64::from(inner.width) / scale, height + chrome));
    }
}

fn shortcut(code: Code) -> Shortcut {
    Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), code)
}

fn pressed(app: &AppHandle, index: usize) {
    let desk = app.state::<Desk>();
    if desk.modal.load(Ordering::Relaxed) && index != 3 {
        return;
    }
    let main = app.get_webview_window(MAIN);
    if index == 0 && main.is_some_and(|main| main.is_focused().unwrap_or(false) && main.hide().is_ok()) {
        desk.engine.command(Command::Local(LocalCommand::Close));
        return;
    }
    match index {
        1 => desk.engine.command(Command::Pick),
        2 => desk.engine.command(Command::ToggleVoice),
        3 => desk.engine.command(Command::Stop),
        4 => {
            // Revealing the panel before the asynchronous traversal starts could
            // obscure the window under the pointer. The engine reveals on completion.
            desk.engine.command(Command::Local(LocalCommand::Scan));
            return;
        }
        _ => {}
    }
    // The pointer is sampled before this window can come forward and cover the target.
    let (engine, app) = (desk.engine.clone(), app.clone());
    tauri::async_runtime::spawn(async move {
        engine.view().await;
        reveal(&app);
    });
}

/// Next to the executable when bundled, in the source tree during development.
fn integrations(app: &AppHandle) -> PathBuf {
    let bundled = app
        .path()
        .resource_dir()
        .map(|directory| directory.join("Integrations"));
    match bundled {
        Ok(directory) if directory.join("bridge.mjs").is_file() => directory,
        _ => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Integrations"),
    }
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let bridge = Bridge::new(integrations(&handle));
    let keys = Keys {
        pick: LABELS.pick.into(),
        voice: LABELS.voice.into(),
    };
    let connector = Arc::new(bridge.clone());
    let window = Arc::new(Window(handle.clone()));
    let engine =
        tauri::async_runtime::block_on(async { Engine::start(platform(), connector.clone(), connector, window, keys) });
    let tools = engine.clone();
    bridge.serve(move |call| {
        let engine = tools.clone();
        Box::pin(async move { engine.tool(call).await })
    });
    // The web views call commands as soon as they load, so the state exists before the windows.
    app.manage(Desk {
        engine: engine.clone(),
        modal: AtomicBool::new(false),
        chrome: OnceLock::new(),
    });
    for config in &app.config().app.windows {
        let builder = WebviewWindowBuilder::from_config(&handle, config)?;
        #[cfg(target_os = "macos")]
        let builder = if config.label == MAIN {
            use tauri::window::{Effect, EffectsBuilder};
            let glass = EffectsBuilder::new()
                .effects([Effect::LiquidGlassRegular, Effect::Sidebar])
                .build();
            builder
                .transparent(true)
                .title_bar_style(tauri::TitleBarStyle::Overlay)
                .hidden_title(true)
                .traffic_light_position(LogicalPosition::new(18., 21.))
                .effects(glass)
        } else {
            builder
        };
        builder.build()?;
    }

    if let Some(overlay) = app.get_webview_window(OVERLAY) {
        overlay.set_ignore_cursor_events(true)?;
    }
    // Windows has no capture filter per application, so both windows opt out of captures.
    #[cfg(windows)]
    for label in [MAIN, OVERLAY] {
        if let Some(window) = app.get_webview_window(label) {
            window.set_content_protected(true)?;
        }
    }
    #[cfg(target_os = "macos")]
    macos::arrange(app.get_webview_window(MAIN), app.get_webview_window(OVERLAY));

    let registered = SHORTCUTS.map(|code| app.global_shortcut().register(shortcut(code)).is_ok());
    if registered.contains(&false) {
        engine.command(Command::Notice("有快捷键被其他应用占用，可使用窗口按钮".into()));
    }
    Ok(())
}

fn main() {
    let shortcuts = tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, pressed_shortcut, event| {
            let index = SHORTCUTS.iter().position(|code| &shortcut(*code) == pressed_shortcut);
            if let (ShortcutState::Pressed, Some(index)) = (event.state, index) {
                pressed(app, index);
            }
        })
        .build();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(shortcuts)
        .invoke_handler(tauri::generate_handler![
            command,
            submit,
            revise,
            connect,
            sessions,
            view,
            image,
            choose_folder,
            environment,
            modal,
            duplex::comni_status,
            duplex::open_comni,
            fit
        ])
        .setup(setup)
        .build(tauri::generate_context!())
        .expect("the application configuration is valid");
    app.run(|app, event| match event {
        // The session lives in the main window. Closing it ends the app, annotation included.
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::CloseRequested { .. },
            ..
        } if label == MAIN => app.exit(0),
        RunEvent::Exit => app.state::<Desk>().engine.command(Command::Shutdown),
        _ => {}
    });
}
