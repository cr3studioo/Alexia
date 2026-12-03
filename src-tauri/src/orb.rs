// SPDX-License-Identifier: AGPL-3.0-only
//! The orb (D-P7-9): the hub's `/orb` page in a small window in the corner, and its three tray
//! items. What it draws is the hub's business. Windows only in P7 (D-P7-9).
//!
//! Hiding closes the window: a hidden page would keep its stream open, and the hub asks what music
//! is playing for as long as anyone watches.

use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Mutex;

use tauri::menu::CheckMenuItem;
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Manager, PhysicalPosition, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

const SIZE: f64 = 140.0;
const MARGIN: i32 = 24;
/// The hub's port, once it answers; 0 before.
static PORT: AtomicU16 = AtomicU16::new(0);
static SAVING: Mutex<()> = Mutex::new(());

/// `orb.json` in the app's config folder.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Settings { show: bool, click_through: bool, quiet: bool, at: Option<(i32, i32)> }

impl Default for Settings {
    fn default() -> Self { Settings { show: true, click_through: false, quiet: false, at: None } }
}

fn settings(app: &AppHandle) -> Settings {
    let text = app.path().app_config_dir().ok().and_then(|dir| std::fs::read_to_string(dir.join("orb.json")).ok());
    text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn remember(app: &AppHandle, change: impl FnOnce(&mut Settings)) {
    let _one = SAVING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut now = settings(app);
    change(&mut now);
    let saved = app.path().app_config_dir().map_err(|e| e.to_string()).and_then(|dir| {
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join("orb.json"), serde_json::to_vec(&now)?)).map_err(|e| e.to_string())
    });
    if let Err(error) = saved { eprintln!("The orb's settings were not saved: {error}"); }
}

/// Bottom-right of the work area `(x, y, width, height)`, `MARGIN` in from both edges.
fn corner(work_area: (i32, i32, u32, u32), size: (u32, u32)) -> (i32, i32) {
    let (x, y, width, height) = work_area;
    (x + width as i32 - size.0 as i32 - MARGIN, y + height as i32 - size.1 as i32 - MARGIN)
}

/// Where it was left, if a screen is still there; else the corner of the primary one.
fn place(window: &WebviewWindow) -> tauri::Result<()> {
    let screens = window.available_monitors()?;
    let on_screen = |&(x, y): &(i32, i32)| screens.iter().any(|screen| {
        let (at, size) = (screen.position(), screen.size());
        x >= at.x && y >= at.y && x < at.x + size.width as i32 && y < at.y + size.height as i32
    });
    let at = match settings(window.app_handle()).at.filter(on_screen) {
        Some(at) => at,
        None => {
            let Some(screen) = window.primary_monitor()? else { return Ok(()) };
            let (area, size) = (screen.work_area(), window.outer_size()?);
            corner((area.position.x, area.position.y, area.size.width, area.size.height), (size.width, size.height))
        }
    };
    window.set_position(PhysicalPosition::new(at.0, at.1))
}

fn page() -> Option<Url> {
    let port = PORT.load(Ordering::SeqCst);
    Url::parse(&format!("http://127.0.0.1:{port}/orb")).ok().filter(|_| port != 0)
}

/// Opens (or shows) the orb. With no hub yet it is only remembered, and `attached` opens it.
/// Never call this from a menu or window event: building a window there hangs on Windows.
pub fn show(app: &AppHandle) -> tauri::Result<()> {
    remember(app, |s| s.show = true);
    if let Some(window) = app.get_webview_window("orb") { return window.show(); }
    let Some(url) = page() else { return Ok(()) };
    let window = WebviewWindowBuilder::new(app, "orb", WebviewUrl::External(url))
        .title("Alexia orb")
        .inner_size(SIZE, SIZE)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .maximizable(false)
        .shadow(false)
        .focused(false)
        .visible(false)
        .on_navigation(|url| url.path() == "/orb")
        .on_page_load(|window, load| {
            if load.event() == PageLoadEvent::Finished { hush(&window, settings(window.app_handle()).quiet); }
        })
        .build()?;
    place(&window)?;
    window.set_ignore_cursor_events(settings(app).click_through)?;
    let app = app.clone();
    window.on_window_event(move |event| {
        // -32000 is where Windows puts a minimised window.
        if let WindowEvent::Moved(to) = event {
            if to.x > -32000 { remember(&app, |s| s.at = Some((to.x, to.y))); }
        }
    });
    window.show()
}

pub fn hide(app: &AppHandle) {
    remember(app, |s| s.show = false);
    close(app);
}

fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("orb") { let _ = window.destroy(); }
}

pub fn click_through(app: &AppHandle, on: bool) {
    remember(app, |s| s.click_through = on);
    if let Some(window) = app.get_webview_window("orb") { let _ = window.set_ignore_cursor_events(on); }
}

/// Said from the orb's own page, which holds the hub's token; the shell never reads it.
fn hush(window: &WebviewWindow, on: bool) {
    let _ = window.eval(format!(
        "fetch('/api/orb/quiet',{{method:'POST',headers:{{'x-alexia-token':document.getElementById('orb').getAttribute('data-token'),'content-type':'application/json'}},body:'{{\"on\":{on}}}'}})"
    ));
}

/// With no orb open it is remembered, and said when the page next loads.
pub async fn quiet(app: &AppHandle, on: bool) {
    remember(app, |s| s.quiet = on);
    if let Some(window) = app.get_webview_window("orb") { hush(&window, on); }
}

/// Lets the orb's page be dragged. Added here because `tauri.conf.json` names its capabilities.
pub fn allow(app: &AppHandle) -> tauri::Result<()> {
    app.add_capability(include_str!("../capabilities/orb.json"))
}

/// The hub answers on `port`: an open orb goes there, and a wanted one opens.
pub fn attached(app: &AppHandle, port: u16) {
    if !cfg!(windows) { return; }
    PORT.store(port, Ordering::SeqCst);
    if let (Some(window), Some(url)) = (app.get_webview_window("orb"), page()) {
        let _ = window.navigate(url);
    } else if settings(app).show {
        if let Err(error) = show(app) { eprintln!("The orb could not be shown: {error}"); }
    }
}

/// Compute mode: no orb, and none until a hub says so again.
pub fn gone(app: &AppHandle) {
    PORT.store(0, Ordering::SeqCst);
    close(app);
}

pub fn items(app: &AppHandle) -> tauri::Result<[CheckMenuItem<tauri::Wry>; 3]> {
    let now = settings(app);
    let item = |id: &str, text: &str, on: bool| CheckMenuItem::with_id(app, id, text, true, on, None::<&str>);
    Ok([
        item("orb-show", "Show orb", now.show)?,
        item("orb-click", "Click-through (turn off here)", now.click_through)?,
        item("orb-quiet", "Quiet orb", now.quiet)?,
    ])
}

/// A press on one of `items`. The menu has already moved its own tick; this follows it.
pub fn chosen(app: &AppHandle, id: &str) {
    let now = settings(app);
    match id {
        "orb-show" if now.show => hide(app),
        // Off the event's thread (see `show`).
        "orb-show" => {
            let app = app.clone();
            std::thread::spawn(move || if let Err(error) = show(&app) { eprintln!("The orb could not be shown: {error}"); });
        }
        "orb-click" => click_through(app, !now.click_through),
        "orb-quiet" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move { quiet(&app, !now.quiet).await });
        }
        _ => {}
    }
}

#[test]
fn corner_is_bottom_right_of_the_work_area() {
    assert_eq!(corner((0, 0, 1920, 1040), (140, 140)), (1756, 876));
    assert_eq!(corner((-1280, 40, 1280, 984), (210, 210)), (-234, 790));
}
