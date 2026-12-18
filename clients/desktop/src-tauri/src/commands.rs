//! The commands the web view can call. Each is listed in `build.rs` and
//! allowed for the main window in `capabilities/default.json`; nothing else
//! is exposed.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

use crate::binary::{BinaryLookup, FoundBinary};
use crate::bridge::{LinkEvent, LinkId, Links};
use crate::external;
use crate::local::LocalServer;
use crate::notify::{self, Note};
use crate::older::Outdated;
use crate::server_check::{CHECK_LIFETIME, CheckLinks};
use crate::store::{SecretStoreKind, ServerStore, ServersState, Settings};
use crate::target::{self, Target};

/// Everything the commands share.
pub struct AppState {
    pub links: Arc<Links>,
    pub local: LocalServer,
    pub ssh_log: PathBuf,
    pub servers: Arc<ServerStore>,
    pub settings: Arc<Settings>,
    pub binary: BinaryLookup,
    pub data_dir: PathBuf,
    pub notifier: Arc<notify::Notifier>,
    /// Links to WebSocket servers that are not in the list (`server_check`).
    pub checks: Arc<CheckLinks>,
}

/// What the web view needs to know before it mounts the app.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopInfo {
    pub version: &'static str,
    /// The `agentcode` binary, when found.
    pub binary: Option<FoundBinary>,
    /// Where it was looked for, in order.
    pub searched: Vec<PathBuf>,
    /// The local server's socket.
    pub socket: PathBuf,
    /// Where the server list and settings are kept.
    pub data_dir: PathBuf,
    /// Where new tokens go first.
    pub secret_store: SecretStoreKind,
    /// Whether clicking a notification opens its session on this platform.
    pub notification_click: bool,
}

#[tauri::command]
pub fn desktop_info(state: State<'_, AppState>) -> DesktopInfo {
    DesktopInfo {
        version: env!("CARGO_PKG_VERSION"),
        binary: state.binary.found.clone(),
        searched: state.binary.searched.clone(),
        socket: state.local.socket.clone(),
        data_dir: state.data_dir.clone(),
        secret_store: state.servers.secrets().preferred(),
        notification_click: cfg!(all(unix, not(target_os = "macos"))),
    }
}

/// Runs blocking store work (the credential store may talk over D-Bus) off
/// the async runtime's workers.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, crate::store::StoreError> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn servers_load(state: State<'_, AppState>) -> Result<ServersState, String> {
    let servers = Arc::clone(&state.servers);
    blocking(move || servers.load()).await
}

#[tauri::command]
pub async fn servers_save(state: State<'_, AppState>, list: ServersState) -> Result<(), String> {
    let servers = Arc::clone(&state.servers);
    blocking(move || servers.save(&list)).await
}

#[tauri::command]
pub async fn settings_load(state: State<'_, AppState>) -> Result<BTreeMap<String, String>, String> {
    let settings = Arc::clone(&state.settings);
    blocking(move || settings.load()).await
}

#[tauri::command]
pub async fn settings_set(
    state: State<'_, AppState>,
    key: String,
    value: Option<String>,
) -> Result<(), String> {
    let settings = Arc::clone(&state.settings);
    blocking(move || settings.set(&key, value.as_deref())).await
}

/// Opens a link to `target`; its messages and its end arrive on `on_event`.
/// A WebSocket server that is not in the saved list gets a check link only
/// (see `server_check`).
#[tauri::command]
pub async fn link_open(
    state: State<'_, AppState>,
    target: Target,
    on_event: Channel<LinkEvent>,
) -> Result<LinkId, String> {
    let check_only = match &target {
        Target::WebSocket { url } => {
            target::check_ws_url(url).map_err(|e| e.to_string())?;
            let servers = Arc::clone(&state.servers);
            let url = url.clone();
            !blocking(move || servers.lists_url(&url)).await?
        }
        _ => false,
    };
    let ssh_from = matches!(target, Target::Ssh { .. }).then(|| target::log_len(&state.ssh_log));
    let conn = target::open(&target, &state.local, &state.ssh_log)
        .await
        .map_err(|e| e.to_string())?;
    let ssh_log = state.ssh_log.clone();
    let sink = move |event: LinkEvent| {
        let event = match (event, ssh_from) {
            (LinkEvent::Closed { by, reason }, Some(from)) => LinkEvent::Closed {
                by,
                reason: match target::stderr_tail(&ssh_log, from) {
                    Some(tail) => format!("{reason} ({tail})"),
                    None => reason,
                },
            },
            (event, _) => event,
        };
        on_event.send(event).is_ok()
    };
    let id = state.links.attach(conn, sink);
    if check_only {
        state.checks.add(id);
        let links = Arc::clone(&state.links);
        let checks = Arc::clone(&state.checks);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(CHECK_LIFETIME).await;
            checks.remove(id);
            links.close(id).await;
        });
    }
    Ok(id)
}

#[tauri::command]
pub async fn link_send(
    state: State<'_, AppState>,
    id: LinkId,
    messages: Vec<String>,
) -> Result<(), String> {
    state
        .checks
        .allow(id, &messages)
        .map_err(|e| e.to_string())?;
    state
        .links
        .send(id, messages)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn link_close(state: State<'_, AppState>, id: LinkId) -> Result<bool, String> {
    state.checks.remove(id);
    Ok(state.links.close(id).await)
}

/// Opens a link from the page in the person's browser or mail program, or
/// says which address to show them first (see `external`).
#[tauri::command]
pub fn open_link(url: String, text: String, confirmed: bool) -> Result<external::Outcome, String> {
    external::open_link(&external::SystemOpener, &url, &text, confirmed).map_err(|e| e.to_string())
}

/// The local server an older version of the program left running because
/// something was going on in it, when there is one (see `older.rs`).
#[tauri::command]
pub fn local_server_outdated(state: State<'_, AppState>) -> Option<Outdated> {
    state.local.older.outdated()
}

/// Stops that server whatever is going on in it; the page's next connect
/// starts the new one.
#[tauri::command]
pub async fn local_server_restart(state: State<'_, AppState>) -> Result<Option<Outdated>, String> {
    let older = Arc::clone(&state.local.older);
    older.restart().await
}

#[tauri::command]
pub fn notify(app: AppHandle, state: State<'_, AppState>, note: Note) -> bool {
    notify::show(&app, &state.notifier, note)
}

#[tauri::command]
pub fn set_attention(app: AppHandle, waiting: u32, running: bool) {
    notify::set_attention(&app, waiting, running);
}
