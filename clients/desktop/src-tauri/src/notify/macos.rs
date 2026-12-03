//! Notifications on macOS, through `notify-rust`. They are shown without a
//! click action, so nothing waits for them: each is handed to the async
//! runtime's bounded pool of blocking threads and done when shown.

use std::sync::Arc;

use tauri::AppHandle;

use super::{OpenSession, clip, escape_markup};

#[derive(Default)]
pub struct Notifier;

pub struct Shown {
    pub title: String,
    pub body: String,
    pub open: OpenSession,
}

impl Notifier {
    pub fn new() -> Arc<Self> {
        Arc::new(Self)
    }

    pub fn show(self: &Arc<Self>, _app: &AppHandle, note: Shown) {
        tauri::async_runtime::spawn_blocking(move || {
            let _ = &note.open;
            let mut n = notify_rust::Notification::new();
            n.appname("agentcode")
                .summary(&clip(&note.title, 120))
                .body(&escape_markup(&clip(&note.body, 400)));
            if let Err(e) = n.show() {
                tracing::warn!(error = %e, "could not show a notification");
            }
        });
    }

    pub fn pending(&self) -> usize {
        0
    }
}
