//! The closed set of things telemetry counts (metrics.md section 2.3).
//!
//! Other crates increment counters only through [`Counter`]. Every value is
//! built from closed enums, so nothing a user typed (an agent name, a
//! command line, a model id) can become a counter name or reach a report.

use ac_protocol::DriverKind;
use ac_protocol::model::agent::ClientKind;

/// A driver kind as counted. Only the built-in kinds have their own bucket;
/// every other kind string is counted as [`DriverBucket::Other`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DriverBucket {
    /// The Claude driver.
    Claude,
    /// The Codex driver.
    Codex,
    /// Any ACP agent.
    Acp,
    /// The native Rust loop.
    Native,
    /// An out-of-process driver behind the extension host.
    Ext,
    /// Any other kind, including custom names.
    Other,
}

impl DriverBucket {
    /// Every bucket, in report order.
    pub const ALL: [Self; 6] = [
        Self::Claude,
        Self::Codex,
        Self::Acp,
        Self::Native,
        Self::Ext,
        Self::Other,
    ];

    /// The bucket's key in a report.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Acp => "acp",
            Self::Native => "native",
            Self::Ext => "ext",
            Self::Other => "other",
        }
    }

    /// Buckets a driver kind as written in config. Exact, case-sensitive
    /// match against the built-in kinds; anything else is `Other`. This is
    /// counting, not behaviour: no code path depends on the result except
    /// which counter goes up.
    pub fn from_kind(kind: &DriverKind) -> Self {
        Self::ALL
            .into_iter()
            .filter(|b| *b != Self::Other)
            .find(|b| b.as_str() == kind.as_str())
            .unwrap_or(Self::Other)
    }
}

/// A client kind as counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ClientBucket {
    /// An editor plugin.
    Editor,
    /// The desktop app.
    Desktop,
    /// The web UI.
    Web,
    /// The command-line interface.
    Cli,
    /// Any other or unknown client kind.
    Other,
}

impl ClientBucket {
    /// Every bucket, in report order.
    pub const ALL: [Self; 5] = [
        Self::Editor,
        Self::Desktop,
        Self::Web,
        Self::Cli,
        Self::Other,
    ];

    /// The bucket's key in a report.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Editor => "editor",
            Self::Desktop => "desktop",
            Self::Web => "web",
            Self::Cli => "cli",
            Self::Other => "other",
        }
    }

    /// Buckets a protocol client kind. Unknown kinds are `Other`.
    pub fn from_kind(kind: &ClientKind) -> Self {
        match kind {
            ClientKind::Editor => Self::Editor,
            ClientKind::Desktop => Self::Desktop,
            ClientKind::Web => Self::Web,
            ClientKind::Cli => Self::Cli,
            ClientKind::Other | ClientKind::Unknown(_) => Self::Other,
        }
    }
}

/// A feature whose use is counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Feature {
    /// A session was started in its own git worktree.
    WorktreeSessions,
    /// A checkpoint revert was applied.
    Reverts,
    /// A session was forked.
    Forks,
    /// A client connected over a non-loopback transport.
    RemoteClients,
}

impl Feature {
    /// Every feature, in report order.
    pub const ALL: [Self; 4] = [
        Self::WorktreeSessions,
        Self::Reverts,
        Self::Forks,
        Self::RemoteClients,
    ];

    /// The feature's key in a report.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WorktreeSessions => "worktree_sessions",
            Self::Reverts => "reverts",
            Self::Forks => "forks",
            Self::RemoteClients => "remote_clients",
        }
    }
}

/// An error class whose occurrences are counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ErrorClass {
    /// A driver process or bridge exited unexpectedly.
    DriverCrash,
    /// A client lost sync and had to reload a snapshot.
    SyncLost,
    /// The database reported busy or locked.
    DbBusy,
}

impl ErrorClass {
    /// Every error class, in report order.
    pub const ALL: [Self; 3] = [Self::DriverCrash, Self::SyncLost, Self::DbBusy];

    /// The error class's key in a report.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DriverCrash => "driver_crash",
            Self::SyncLost => "sync_lost",
            Self::DbBusy => "db_busy",
        }
    }
}

/// One countable event. This is the only way other crates feed telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Counter {
    /// A client finished `initialize`.
    ClientConnected(ClientBucket),
    /// A session was started.
    SessionStarted(DriverBucket),
    /// A turn completed.
    TurnCompleted(DriverBucket),
    /// A turn failed.
    TurnFailed(DriverBucket),
    /// A feature was used.
    Feature(Feature),
    /// An error occurred.
    Error(ErrorClass),
}

impl Counter {
    /// A client of this kind finished `initialize`.
    pub fn client_connected(kind: &ClientKind) -> Self {
        Self::ClientConnected(ClientBucket::from_kind(kind))
    }

    /// A session was started on a driver of this kind.
    pub fn session_started(kind: &DriverKind) -> Self {
        Self::SessionStarted(DriverBucket::from_kind(kind))
    }

    /// A turn completed on a driver of this kind.
    pub fn turn_completed(kind: &DriverKind) -> Self {
        Self::TurnCompleted(DriverBucket::from_kind(kind))
    }

    /// A turn failed on a driver of this kind.
    pub fn turn_failed(kind: &DriverKind) -> Self {
        Self::TurnFailed(DriverBucket::from_kind(kind))
    }

    /// The report group this counter belongs to.
    pub const fn group(self) -> &'static str {
        match self {
            Self::ClientConnected(_) => "clients",
            Self::SessionStarted(_) => "sessions_started",
            Self::TurnCompleted(_) => "turns_completed",
            Self::TurnFailed(_) => "turns_failed",
            Self::Feature(_) => "features",
            Self::Error(_) => "errors",
        }
    }

    /// The key within the group.
    pub const fn key(self) -> &'static str {
        match self {
            Self::ClientConnected(c) => c.as_str(),
            Self::SessionStarted(d) | Self::TurnCompleted(d) | Self::TurnFailed(d) => d.as_str(),
            Self::Feature(f) => f.as_str(),
            Self::Error(e) => e.as_str(),
        }
    }

    /// The name stored in `ac-store`'s counter table: `group.key`, which is
    /// also the counter's path in the report JSON.
    pub fn name(self) -> String {
        format!("{}.{}", self.group(), self.key())
    }

    /// Every counter there is.
    pub fn all() -> impl Iterator<Item = Self> {
        let clients = ClientBucket::ALL.into_iter().map(Self::ClientConnected);
        let started = DriverBucket::ALL.into_iter().map(Self::SessionStarted);
        let completed = DriverBucket::ALL.into_iter().map(Self::TurnCompleted);
        let failed = DriverBucket::ALL.into_iter().map(Self::TurnFailed);
        let features = Feature::ALL.into_iter().map(Self::Feature);
        let errors = ErrorClass::ALL.into_iter().map(Self::Error);
        clients
            .chain(started)
            .chain(completed)
            .chain(failed)
            .chain(features)
            .chain(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn built_in_kinds_get_their_own_bucket() {
        for b in DriverBucket::ALL {
            if b != DriverBucket::Other {
                assert_eq!(DriverBucket::from_kind(&DriverKind::from(b.as_str())), b);
            }
        }
    }

    #[test]
    fn custom_kinds_fall_into_other() {
        for name in ["my-secret-agent", "Claude", "", "other", "codex "] {
            assert_eq!(
                DriverBucket::from_kind(&DriverKind::from(name)),
                DriverBucket::Other,
                "{name:?}"
            );
        }
        assert_eq!(
            ClientBucket::from_kind(&ClientKind::Unknown("vscode-fork".into())),
            ClientBucket::Other
        );
    }

    #[test]
    fn names_are_unique() {
        let names: Vec<String> = Counter::all().map(Counter::name).collect();
        let set: BTreeSet<&String> = names.iter().collect();
        assert_eq!(names.len(), set.len());
        assert_eq!(names.len(), 5 + 6 * 3 + 4 + 3);
    }
}
