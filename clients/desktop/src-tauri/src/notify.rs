//! Native notifications and the "waiting for you" indicator.
//!
//! The web view decides what deserves a notification (a session finished a
//! turn or needs an answer, see `src/attention.ts`) and calls [`show`]. The
//! shell shows it only while the window is not focused. On Linux a click on
//! the notification raises the window and tells the web view to open the
//! session ([`OPEN_SESSION_EVENT`]); on macOS the notification is shown
//! without a click action.
//!
//! The tray icon's tooltip (and on Linux its label) and the dock or taskbar
//! badge show how many sessions wait for an answer ([`set_attention`]).

use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

/// The event the web view listens to: open this session on this server.
pub const OPEN_SESSION_EVENT: &str = "agentcode://open-session";
/// The main window's label (see `tauri.conf.json`).
pub const MAIN_WINDOW: &str = "main";
const TRAY_ID: &str = "main";

/// A notification the web view asks for.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Note {
    pub title: String,
    pub body: String,
    pub server_id: String,
    pub session_id: String,
}

/// What a click on a notification opens.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenSession {
    pub server_id: String,
    pub session_id: String,
}

/// Whether the main window has the focus.
pub fn window_focused(app: &AppHandle) -> bool {
    app.get_webview_window(MAIN_WINDOW)
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false)
}

/// Shows the main window, raises it and focuses it.
pub fn bring_up(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Shows `note` unless the window is focused. Returns whether it was shown.
pub fn show(app: &AppHandle, note: Note) -> bool {
    if window_focused(app) {
        return false;
    }
    let app = app.clone();
    // Showing (and on Linux waiting for a click) blocks; keep it off the
    // main thread and the async runtime.
    std::thread::spawn(move || {
        let open = OpenSession {
            server_id: note.server_id.clone(),
            session_id: note.session_id.clone(),
        };
        let mut n = notify_rust::Notification::new();
        n.appname("agentcode")
            .summary(&clip(&note.title, 120))
            .body(&escape_markup(&clip(&note.body, 400)));
        #[cfg(all(unix, not(target_os = "macos")))]
        n.action("default", "Open");
        match n.show() {
            #[cfg(all(unix, not(target_os = "macos")))]
            Ok(handle) => handle.wait_for_action(|action| {
                if action == "default" {
                    bring_up(&app);
                    let _ = app.emit(OPEN_SESSION_EVENT, &open);
                }
            }),
            #[cfg(not(all(unix, not(target_os = "macos"))))]
            Ok(_) => {
                let _ = (&app, &open);
            }
            Err(e) => tracing::warn!(error = %e, "could not show a notification"),
        }
    });
    true
}

/// Shortens text to `max` characters.
fn clip(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

/// Notification servers may read a small markup in the body; text from a
/// server (session titles) must not be read as markup.
fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Adds the tray icon: a click shows the window; its menu has Show and Quit.
/// Fails on desktops without a tray (the app works without one).
pub fn install_tray(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Show agentcode", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("agentcode")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => bring_up(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                bring_up(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// The text of the indicator for `waiting` sessions.
pub fn attention_text(waiting: u32) -> String {
    match waiting {
        0 => "agentcode".to_owned(),
        1 => "agentcode: 1 session is waiting for you".to_owned(),
        n => format!("agentcode: {n} sessions are waiting for you"),
    }
}

/// Shows how many sessions wait for an answer on the tray icon and the
/// window's badge. Platforms without one of them ignore it.
pub fn set_attention(app: &AppHandle, waiting: u32) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(attention_text(waiting)));
        let label = (waiting > 0).then(|| waiting.to_string());
        let _ = tray.set_title(label);
    }
    if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
        let _ = w.set_badge_count((waiting > 0).then_some(i64::from(waiting)));
    }
}

#[cfg(test)]
mod tests;
