//! Other machines' servers, relayed: their projects and sessions listed
//! beside this server's own, and calls for them passed on
//! (docs/machines-and-git.md section 3).
//!
//! Not built yet. Work package M1 owns this directory and replaces this
//! file; until then the server relays nothing and says so in its
//! capabilities.

/// Whether this server relays other machines (`capabilities.machines`).
pub(crate) fn enabled() -> bool {
    false
}
