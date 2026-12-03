//! The daily report: one struct, in the shape of metrics.md section 2.3.
//!
//! Every string in a report is a closed enum or one of three fixed formats
//! (install id, date, version). `tests/no_free_strings.rs` enforces this by
//! walking the generated JSON Schema, and `telemetry-fields.md` is generated
//! from the doc comments below.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::Date;
use uuid::Uuid;

use crate::counter::{ClientBucket, Counter, DriverBucket, ErrorClass, Feature};

/// The report format version written in `schema`.
pub const REPORT_SCHEMA_VERSION: u32 = 1;

/// The pattern an install id matches: a lower-case hyphenated UUID.
pub const INSTALL_ID_PATTERN: &str =
    "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$";
/// The pattern a report day matches: `YYYY-MM-DD`.
pub const DAY_PATTERN: &str = "^[0-9]{4}-[0-9]{2}-[0-9]{2}$";
/// The pattern a version matches: `MAJOR.MINOR.PATCH` with an optional short
/// pre-release tag set at build time.
pub const VERSION_PATTERN: &str = "^[0-9]{1,5}\\.[0-9]{1,5}\\.[0-9]{1,5}(-[0-9A-Za-z.]{1,24})?$";

/// One day's telemetry report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// Version of this report format. Always 1 for now.
    pub schema: u32,
    /// Random id of this installation. Generated locally, derived from
    /// nothing, and replaced by `agentcode telemetry reset-id`.
    pub install_id: InstallId,
    /// The UTC calendar day the counts cover.
    pub day: ReportDay,
    /// The agentcode server version that sent the report.
    pub version: Version,
    /// Operating system family of the server.
    pub os: Os,
    /// CPU architecture of the server.
    pub arch: Arch,
    /// Client connections that completed `initialize` that day, by client kind.
    pub clients: ClientCounts,
    /// Sessions started that day, by driver kind.
    pub sessions_started: DriverCounts,
    /// Turns that completed that day, by driver kind.
    pub turns_completed: DriverCounts,
    /// Turns that failed that day, by driver kind.
    pub turns_failed: DriverCounts,
    /// How often some features were used that day.
    pub features: FeatureCounts,
    /// How often some error classes occurred that day.
    pub errors: ErrorCounts,
}

/// Counts by client kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClientCounts {
    /// Editor plugins, such as the Neovim plugin.
    pub editor: u64,
    /// The desktop app.
    pub desktop: u64,
    /// The web UI.
    pub web: u64,
    /// The command-line interface.
    pub cli: u64,
    /// Clients that reported any other kind.
    pub other: u64,
}

/// Counts by driver kind. Custom driver kinds are never named; they are
/// counted under `other`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DriverCounts {
    /// The Claude driver.
    pub claude: u64,
    /// The Codex driver.
    pub codex: u64,
    /// Any ACP agent (the agent's command is never included).
    pub acp: u64,
    /// The native agent loop (models and providers are never included).
    pub native: u64,
    /// Out-of-process drivers behind the extension host.
    pub ext: u64,
    /// Any other driver kind (its name is never included).
    pub other: u64,
}

/// Feature use counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FeatureCounts {
    /// Sessions started in their own git worktree.
    pub worktree_sessions: u64,
    /// Checkpoint reverts applied.
    pub reverts: u64,
    /// Sessions forked.
    pub forks: u64,
    /// Client connections over a non-loopback transport.
    pub remote_clients: u64,
}

/// Error class counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ErrorCounts {
    /// Driver processes or bridges that exited unexpectedly.
    pub driver_crash: u64,
    /// Times a client lost sync and reloaded a snapshot.
    pub sync_lost: u64,
    /// Database operations that found the database busy or locked.
    pub db_busy: u64,
}

impl Report {
    /// Builds the report of `day` from that day's stored counters, keyed by
    /// [`Counter::name`]. Names that are not counters are ignored, so a
    /// stray row can never reach a report.
    pub fn from_counters(
        install_id: InstallId,
        day: Date,
        counters: &BTreeMap<String, u64>,
    ) -> Self {
        let mut r = Self::empty(install_id, day);
        for c in Counter::all() {
            if let Some(n) = counters.get(&c.name()) {
                r.add(c, *n);
            }
        }
        r
    }

    /// An all-zero report for this build and machine.
    pub fn empty(install_id: InstallId, day: Date) -> Self {
        Self {
            schema: REPORT_SCHEMA_VERSION,
            install_id,
            day: ReportDay(day),
            version: Version::current(),
            os: Os::current(),
            arch: Arch::current(),
            clients: ClientCounts::default(),
            sessions_started: DriverCounts::default(),
            turns_completed: DriverCounts::default(),
            turns_failed: DriverCounts::default(),
            features: FeatureCounts::default(),
            errors: ErrorCounts::default(),
        }
    }

    /// Adds `n` to the slot of `counter` (saturating).
    pub fn add(&mut self, counter: Counter, n: u64) {
        let slot = match counter {
            Counter::ClientConnected(c) => self.clients.slot(c),
            Counter::SessionStarted(d) => self.sessions_started.slot(d),
            Counter::TurnCompleted(d) => self.turns_completed.slot(d),
            Counter::TurnFailed(d) => self.turns_failed.slot(d),
            Counter::Feature(f) => self.features.slot(f),
            Counter::Error(e) => self.errors.slot(e),
        };
        *slot = slot.saturating_add(n);
    }

    /// The report as the JSON value that is previewed, sent and logged.
    pub fn to_value(&self) -> Result<serde_json::Value, serde_json::Error> {
        serde_json::to_value(self)
    }

    /// The report's JSON Schema.
    pub fn json_schema() -> Schema {
        schemars::schema_for!(Report)
    }
}

impl ClientCounts {
    fn slot(&mut self, b: ClientBucket) -> &mut u64 {
        match b {
            ClientBucket::Editor => &mut self.editor,
            ClientBucket::Desktop => &mut self.desktop,
            ClientBucket::Web => &mut self.web,
            ClientBucket::Cli => &mut self.cli,
            ClientBucket::Other => &mut self.other,
        }
    }
}

impl DriverCounts {
    fn slot(&mut self, b: DriverBucket) -> &mut u64 {
        match b {
            DriverBucket::Claude => &mut self.claude,
            DriverBucket::Codex => &mut self.codex,
            DriverBucket::Acp => &mut self.acp,
            DriverBucket::Native => &mut self.native,
            DriverBucket::Ext => &mut self.ext,
            DriverBucket::Other => &mut self.other,
        }
    }
}

impl FeatureCounts {
    fn slot(&mut self, f: Feature) -> &mut u64 {
        match f {
            Feature::WorktreeSessions => &mut self.worktree_sessions,
            Feature::Reverts => &mut self.reverts,
            Feature::Forks => &mut self.forks,
            Feature::RemoteClients => &mut self.remote_clients,
        }
    }
}

impl ErrorCounts {
    fn slot(&mut self, e: ErrorClass) -> &mut u64 {
        match e {
            ErrorClass::DriverCrash => &mut self.driver_crash,
            ErrorClass::SyncLost => &mut self.sync_lost,
            ErrorClass::DbBusy => &mut self.db_busy,
        }
    }
}

/// The random install id: a UUID v4, written lower-case and hyphenated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InstallId(Uuid);

impl InstallId {
    /// A fresh random id.
    pub fn random() -> Self {
        Self(Uuid::new_v4())
    }

    /// Parses a stored id. `None` unless it is a hyphenated UUID.
    pub fn parse(s: &str) -> Option<Self> {
        Uuid::try_parse(s).ok().map(Self)
    }
}

impl fmt::Display for InstallId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0.hyphenated(), f)
    }
}

impl Serialize for InstallId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for InstallId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom("install id is not a UUID"))
    }
}

impl JsonSchema for InstallId {
    fn schema_name() -> Cow<'static, str> {
        "InstallId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A random UUID, lower-case and hyphenated.",
            "type": "string",
            "format": "uuid",
            "pattern": INSTALL_ID_PATTERN,
        })
    }
}

/// A UTC calendar day, written `YYYY-MM-DD`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ReportDay(pub Date);

impl fmt::Display for ReportDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let d = self.0;
        write!(
            f,
            "{:04}-{:02}-{:02}",
            d.year(),
            u8::from(d.month()),
            d.day()
        )
    }
}

impl ReportDay {
    /// Parses `YYYY-MM-DD`.
    pub fn parse(s: &str) -> Option<Self> {
        let mut parts = s.splitn(3, '-');
        let y: i32 = parts.next()?.parse().ok()?;
        let m: u8 = parts.next()?.parse().ok()?;
        let d: u8 = parts.next()?.parse().ok()?;
        let month = time::Month::try_from(m).ok()?;
        Date::from_calendar_date(y, month, d).ok().map(Self)
    }
}

impl Serialize for ReportDay {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ReportDay {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom("day is not YYYY-MM-DD"))
    }
}

impl JsonSchema for ReportDay {
    fn schema_name() -> Cow<'static, str> {
        "ReportDay".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A UTC calendar day, YYYY-MM-DD.",
            "type": "string",
            "format": "date",
            "pattern": DAY_PATTERN,
        })
    }
}

/// The server's version, `MAJOR.MINOR.PATCH` with an optional pre-release
/// tag. Set at build time from the crate version, never from input.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Version(String);

impl Version {
    /// This build's version.
    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|| Self("0.0.0".to_owned()))
    }

    /// Accepts only strings matching [`VERSION_PATTERN`].
    pub fn parse(s: &str) -> Option<Self> {
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (s, None),
        };
        let nums: Vec<&str> = core.split('.').collect();
        let nums_ok = nums.len() == 3
            && nums
                .iter()
                .all(|n| (1..=5).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()));
        let pre_ok = pre.is_none_or(|p| {
            (1..=24).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
        });
        (nums_ok && pre_ok).then(|| Self(s.to_owned()))
    }

    /// The version string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Serialize for Version {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom("not a version"))
    }
}

impl JsonSchema for Version {
    fn schema_name() -> Cow<'static, str> {
        "Version".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "MAJOR.MINOR.PATCH with an optional short pre-release tag.",
            "type": "string",
            "format": "version",
            "pattern": VERSION_PATTERN,
        })
    }
}

/// Operating system family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Os {
    /// Linux.
    Linux,
    /// macOS.
    Macos,
    /// Windows.
    Windows,
    /// FreeBSD.
    Freebsd,
    /// OpenBSD.
    Openbsd,
    /// NetBSD.
    Netbsd,
    /// Any other system.
    Other,
}

impl Os {
    /// The system this build targets.
    pub const fn current() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "freebsd") {
            Self::Freebsd
        } else if cfg!(target_os = "openbsd") {
            Self::Openbsd
        } else if cfg!(target_os = "netbsd") {
            Self::Netbsd
        } else {
            Self::Other
        }
    }
}

/// CPU architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum Arch {
    /// 64-bit x86.
    #[serde(rename = "x86_64")]
    X86_64,
    /// 64-bit ARM.
    #[serde(rename = "aarch64")]
    Aarch64,
    /// 32-bit x86.
    #[serde(rename = "x86")]
    X86,
    /// 32-bit ARM.
    #[serde(rename = "arm")]
    Arm,
    /// 64-bit RISC-V.
    #[serde(rename = "riscv64")]
    Riscv64,
    /// Any other architecture.
    #[serde(rename = "other")]
    Other,
}

impl Arch {
    /// The architecture this build targets.
    pub const fn current() -> Self {
        if cfg!(target_arch = "x86_64") {
            Self::X86_64
        } else if cfg!(target_arch = "aarch64") {
            Self::Aarch64
        } else if cfg!(target_arch = "x86") {
            Self::X86
        } else if cfg!(target_arch = "arm") {
            Self::Arm
        } else if cfg!(target_arch = "riscv64") {
            Self::Riscv64
        } else {
            Self::Other
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each counter's stored name is its path in the report JSON, so
    /// `from_counters` puts every count where its name says.
    #[test]
    fn every_counter_lands_at_its_name() {
        let counters: BTreeMap<String, u64> = Counter::all()
            .zip(1u64..)
            .map(|(c, n)| (c.name(), n))
            .collect();
        let day = Date::from_calendar_date(2026, time::Month::November, 29).unwrap();
        let v = Report::from_counters(InstallId::random(), day, &counters)
            .to_value()
            .unwrap();
        for (c, n) in Counter::all().zip(1u64..) {
            assert_eq!(v[c.group()][c.key()], n, "{}", c.name());
        }
        let stray = BTreeMap::from([("sessions_started.my-agent".to_owned(), 7)]);
        let v = Report::from_counters(InstallId::random(), day, &stray)
            .to_value()
            .unwrap();
        assert!(!v.to_string().contains("my-agent"));
    }
}
