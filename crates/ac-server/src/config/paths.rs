//! Where configuration and data live, and the usage time zone setting.

use std::path::PathBuf;

use time::UtcOffset;

use super::file::ConfigError;

/// The file name in the config directory and in `.agentcode/`.
pub const CONFIG_FILE: &str = "config.toml";
/// The project directory holding `config.toml` and `agents/`.
pub const PROJECT_DIR: &str = ".agentcode";
/// The agents directory under the config directory or `.agentcode/`.
pub const AGENTS_DIR: &str = "agents";

/// Where configuration and data live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigPaths {
    /// The config directory (`config.toml`, `agents/`).
    pub config_dir: PathBuf,
    /// The data directory (database, worktrees).
    pub data_dir: PathBuf,
}

impl ConfigPaths {
    /// From the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// From an environment lookup (for tests).
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let var = |k: &str| get(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = var("HOME");
        let base = |xdg: &str, rel: &str, what: &'static str| {
            var(xdg)
                .filter(|p| p.is_absolute())
                .or_else(|| home.as_ref().map(|h| h.join(rel)))
                .map(|p| p.join("agentcode"))
                .ok_or(ConfigError::NoDirectory(what))
        };
        Ok(Self {
            config_dir: base("XDG_CONFIG_HOME", ".config", "CONFIG")?,
            data_dir: base("XDG_DATA_HOME", ".local/share", "DATA")?,
        })
    }

    /// `<config dir>/config.toml`.
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join(CONFIG_FILE)
    }

    /// `<config dir>/agents`.
    pub fn agents_dir(&self) -> PathBuf {
        self.config_dir.join(AGENTS_DIR)
    }
}

/// How `usage/summary` decides what day a row falls on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UsageTimeZone {
    /// The machine's offset, read when the server starts.
    #[default]
    Local,
    /// A fixed offset (`utc` is zero).
    Fixed(UtcOffset),
}

impl UsageTimeZone {
    pub(super) fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("local") {
            return Some(Self::Local);
        }
        if s.eq_ignore_ascii_case("utc") || s == "Z" {
            return Some(Self::Fixed(UtcOffset::UTC));
        }
        let (sign, rest) = match s.as_bytes().first()? {
            b'+' => (1i8, &s[1..]),
            b'-' => (-1i8, &s[1..]),
            _ => return None,
        };
        let (h, m) = rest.split_once(':').unwrap_or((rest, "0"));
        let h: i8 = h.parse().ok()?;
        let m: i8 = m.parse().ok()?;
        UtcOffset::from_hms(sign * h, sign * m, 0)
            .ok()
            .map(Self::Fixed)
    }

    /// The zone to group days in. Call before the async runtime starts:
    /// reading the local offset needs a single-threaded process.
    pub fn resolve(self) -> ac_usage::LocalZone {
        match self {
            Self::Local => ac_usage::LocalZone::detect(),
            Self::Fixed(o) => ac_usage::LocalZone::Fixed(o),
        }
    }
}
