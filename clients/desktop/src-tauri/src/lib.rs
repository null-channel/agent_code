//! The desktop shell's Rust side. It does only what a web page cannot:
//!
//! - carries JSON-RPC between the web view and the local server's Unix
//!   socket (starting the server when none runs) or an ssh child process
//!   ([`bridge`], [`local`], [`target`]);
//! - keeps the server list and settings in the app's data directory and
//!   tokens in the credential store ([`store`]);
//! - finds the `agentcode` binary ([`binary`]);
//! - shows notifications and the tray and badge indicator ([`notify`]);
//! - keeps the window on the app's own page ([`navigation`]).
//!
//! Everything else (the UI, WebSocket servers, reconnecting) is the web app.
//! It makes no network connection of its own: no update check, no analytics,
//! no crash reporting.

pub mod binary;
pub mod bridge;
mod commands;
pub mod local;
pub mod navigation;
pub mod notify;
pub mod store;
pub mod target;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use tauri::Manager;
use tauri::webview::PageLoadEvent;

use crate::bridge::Links;
use crate::commands::AppState;
use crate::local::LocalServer;
use crate::store::{OsKeychain, PROBE_LIMIT, Secrets, ServerStore, Settings};

/// The command names, for `build.rs` and the capability file. Keep in step
/// with `generate_handler!` below.
pub const COMMANDS: &[&str] = &[
    "desktop_info",
    "servers_load",
    "servers_save",
    "settings_load",
    "settings_set",
    "link_open",
    "link_send",
    "link_close",
    "notify",
    "set_attention",
];

fn state_for(data_dir: PathBuf) -> AppState {
    let binary = binary::find_for_this_process();
    let local = LocalServer::from_env(binary.found.as_ref().map(|b| b.path.clone()));
    // The credential store is asked on a thread of its own: a hung Secret
    // Service must not hold up the window.
    let secrets = Secrets::probing(
        OsKeychain::probe_in_background(PROBE_LIMIT),
        data_dir.join("tokens.json"),
    );
    AppState {
        links: Links::new(),
        local,
        ssh_log: data_dir.join("logs").join("ssh.log"),
        servers: Arc::new(ServerStore::new(data_dir.join("servers.json"), secrets)),
        settings: Arc::new(Settings::new(data_dir.join("settings.json"))),
        binary,
        data_dir,
        notifier: notify::Notifier::new(),
    }
}

/// Runs the app until its window closes or Quit is chosen.
pub fn run() {
    let context = tauri::generate_context!();
    let dev_url = if tauri::is_dev() {
        context.config().build.dev_url.clone()
    } else {
        None
    };
    let result = tauri::Builder::default()
        .plugin(navigation::guard(dev_url))
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            app.manage(state_for(data_dir));
            if let Err(e) = notify::install_tray(app.handle()) {
                tracing::info!(error = %e, "no tray icon on this desktop");
            }
            Ok(())
        })
        .on_page_load(|webview, payload| {
            // A reload starts a new page whose channels are new: links of the
            // old page have nobody to deliver to.
            if payload.event() == PageLoadEvent::Started
                && let Some(state) = webview.try_state::<AppState>()
            {
                state.links.close_all();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::desktop_info,
            commands::servers_load,
            commands::servers_save,
            commands::settings_load,
            commands::settings_set,
            commands::link_open,
            commands::link_send,
            commands::link_close,
            commands::notify,
            commands::set_attention,
        ])
        .build(context);
    match result {
        Ok(app) => app.run(|handle, event| {
            if let tauri::RunEvent::Exit = event
                && let Some(state) = handle.try_state::<AppState>()
            {
                state.links.close_all();
            }
        }),
        Err(e) => {
            eprintln!("agentcode desktop could not start: {e}");
            std::process::exit(1);
        }
    }
}
