//! Notifications through the desktop's notification server
//! (`org.freedesktop.Notifications` on the session bus), with one handler
//! for all of them.
//!
//! One bus connection is made on the first notification and kept. One task
//! listens on it for `ActionInvoked` and `NotificationClosed` from the
//! notification server and looks the id up in a bounded [`Pending`] map: a
//! click raises the window and opens the session. No thread or task waits
//! per notification, so they cannot pile up however many are shown. A new
//! notification for a session replaces the one still shown for it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use futures::StreamExt;
use tauri::{AppHandle, Emitter};
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream};

use super::pending::Pending;
use super::{OPEN_SESSION_EVENT, OpenSession, bring_up, clip, escape_markup};

const BUS_NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "org.freedesktop.Notifications";
/// The action a click on the notification's body invokes.
const DEFAULT_ACTION: &str = "default";

/// Shows notifications and handles their clicks.
#[derive(Default)]
pub struct Notifier {
    connection: tokio::sync::Mutex<Option<Connection>>,
    pending: Arc<Mutex<Pending>>,
}

/// What one notification says and opens.
pub struct Shown {
    pub title: String,
    pub body: String,
    pub open: OpenSession,
}

fn lock(pending: &Mutex<Pending>) -> std::sync::MutexGuard<'_, Pending> {
    // A plain map; a panic elsewhere cannot leave it half-written.
    pending.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The notification server's signals, clicks and closes in one stream: a
/// server sends `ActionInvoked` and then `NotificationClosed` for a click,
/// and two streams could hand them over in the other order.
fn signal_rule() -> zbus::Result<MatchRule<'static>> {
    MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BUS_NAME)
        .interface(INTERFACE)
        .path(PATH)
        .build()
}

impl Notifier {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Shows `note` in the background; failures are logged.
    pub fn show(self: &Arc<Self>, app: &AppHandle, note: Shown) {
        let this = Arc::clone(self);
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            match this.send(&app, note).await {
                Ok(()) => {}
                // The bus connection broke: connect again for the next one
                // (its listener ends with it). Other errors (no notification
                // server) keep the connection and its one listener.
                Err(e @ zbus::Error::InputOutput(_)) => {
                    tracing::warn!(error = %e, "lost the session bus");
                    *this.connection.lock().await = None;
                }
                Err(e) => tracing::warn!(error = %e, "could not show a notification"),
            }
        });
    }

    /// Notifications remembered for a click, for tests and logs.
    pub fn pending(&self) -> usize {
        lock(&self.pending).len()
    }

    async fn connection(&self, app: &AppHandle) -> zbus::Result<Connection> {
        let mut slot = self.connection.lock().await;
        if let Some(c) = &*slot {
            return Ok(c.clone());
        }
        let c = Connection::session().await?;
        let signals = MessageStream::for_match_rule(signal_rule()?, &c, None).await?;
        tauri::async_runtime::spawn(listen(app.clone(), Arc::clone(&self.pending), signals));
        *slot = Some(c.clone());
        Ok(c)
    }

    async fn send(&self, app: &AppHandle, note: Shown) -> zbus::Result<()> {
        let c = self.connection(app).await?;
        let replaces = lock(&self.pending).replaces(&note.open);
        let hints: HashMap<&str, zbus::Variant<'_>> = HashMap::new();
        let reply = c
            .call_method(
                Some(BUS_NAME),
                PATH,
                Some(INTERFACE),
                "Notify",
                &(
                    "agentcode",
                    replaces,
                    "",
                    clip(&note.title, 120),
                    escape_markup(&clip(&note.body, 400)),
                    vec![DEFAULT_ACTION, "Open"],
                    hints,
                    -1_i32,
                ),
            )
            .await?;
        let id: u32 = reply.body().deserialize()?;
        lock(&self.pending).insert(id, note.open);
        Ok(())
    }
}

/// The one handler: clicks open their session, closes are forgotten.
async fn listen(
    app: AppHandle,
    pending: Arc<Mutex<Pending>>,
    mut signals: impl futures::Stream<Item = zbus::Result<zbus::Message>> + Unpin,
) {
    while let Some(message) = signals.next().await {
        let Ok(message) = message else { continue };
        let header = message.header();
        match header.member().map(|m| m.as_str()) {
            Some("ActionInvoked") => {
                let Ok((id, action)) = message.body().deserialize::<(u32, String)>() else {
                    continue;
                };
                let open = lock(&pending).take(id);
                if action == DEFAULT_ACTION
                    && let Some(open) = open
                {
                    bring_up(&app);
                    let _ = app.emit(OPEN_SESSION_EVENT, &open);
                }
            }
            Some("NotificationClosed") => {
                if let Ok((id, _reason)) = message.body().deserialize::<(u32, u32)>() {
                    lock(&pending).forget(id);
                }
            }
            _ => {}
        }
    }
}
