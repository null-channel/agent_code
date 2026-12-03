//! Where reports go, how long a send may take, and the environment
//! overrides that force telemetry off (metrics.md section 2.1).

use std::time::Duration;

use url::{Host, Url};

use crate::error::{Error, Result};

/// The endpoint compiled in, from `AGENTCODE_TELEMETRY_ENDPOINT` at build
/// time. Empty when the build sets none, in which case nothing is ever sent
/// unless config names an endpoint.
pub const BUILD_DEFAULT_ENDPOINT: &str = match option_env!("AGENTCODE_TELEMETRY_ENDPOINT") {
    Some(e) => e,
    None => "",
};

/// Telemetry configuration, normally built from the server's config file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetryConfig {
    /// Where reports are POSTed. `None`: nothing is sent; preview still works.
    pub endpoint: Option<Url>,
    /// How long one send may take before it is abandoned.
    pub timeout: Duration,
    /// How often the background loop checks whether a report is due.
    pub check_interval: Duration,
    /// After a failed send, how long to wait before trying again.
    pub retry_after: Duration,
}

impl Default for TelemetryConfig {
    /// The build-time default endpoint (possibly none) and default timings.
    fn default() -> Self {
        Self {
            endpoint: parse_endpoint(BUILD_DEFAULT_ENDPOINT).ok().flatten(),
            timeout: Duration::from_secs(10),
            check_interval: Duration::from_secs(60 * 60),
            retry_after: Duration::from_secs(60 * 60),
        }
    }
}

impl TelemetryConfig {
    /// Defaults, with the endpoint taken from config when given: `None` keeps
    /// the build-time default; `Some("")` empties it; anything else must be
    /// an `https` URL (plain `http` only to a loopback address).
    pub fn with_endpoint_setting(setting: Option<&str>) -> Result<Self> {
        let mut c = Self::default();
        if let Some(s) = setting {
            c.endpoint = parse_endpoint(s)?;
        }
        Ok(c)
    }
}

/// Parses an endpoint. Empty or blank means none.
pub fn parse_endpoint(s: &str) -> Result<Option<Url>> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let parsed = Url::parse(s);
    // The error names the endpoint without credentials, query or fragment,
    // which may hold secrets; an unparsable value is not echoed at all.
    let shown = match &parsed {
        Ok(u) => redacted(u),
        Err(_) => "(unparsable)".to_owned(),
    };
    let invalid = |reason: &str| Error::InvalidEndpoint {
        endpoint: shown.clone(),
        reason: reason.to_owned(),
    };
    let url = parsed.map_err(|e| invalid(&e.to_string()))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("credentials in the URL are not allowed"));
    }
    let loopback = match url.host() {
        Some(Host::Ipv4(a)) => a.is_loopback(),
        Some(Host::Ipv6(a)) => a.is_loopback(),
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        None => return Err(invalid("no host")),
    };
    match url.scheme() {
        "https" => Ok(Some(url)),
        "http" if loopback => Ok(Some(url)),
        "http" => Err(invalid("plain http is allowed only to a loopback address")),
        _ => Err(invalid("scheme must be https")),
    }
}

/// `scheme://host[:port]/path` of `url`, without user, password, query or
/// fragment.
fn redacted(url: &Url) -> String {
    let host = url.host_str().unwrap_or("");
    match url.port() {
        Some(p) => format!("{}://{host}:{p}{}", url.scheme(), url.path()),
        None => format!("{}://{host}{}", url.scheme(), url.path()),
    }
}

/// Which environment variable forced telemetry off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForcedOffBy {
    /// `DO_NOT_TRACK` is set to a true value.
    DoNotTrack,
    /// `AGENTCODE_TELEMETRY=off`.
    AgentcodeTelemetry,
}

impl ForcedOffBy {
    /// A sentence for `telemetry/status`.
    pub fn reason(self) -> &'static str {
        match self {
            Self::DoNotTrack => "forced off by DO_NOT_TRACK",
            Self::AgentcodeTelemetry => "forced off by AGENTCODE_TELEMETRY=off",
        }
    }
}

/// The environment's say over telemetry, read once at start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EnvOverride {
    /// Set when the environment forces telemetry off.
    pub forced_off: Option<ForcedOffBy>,
}

impl EnvOverride {
    /// No override.
    pub const NONE: Self = Self { forced_off: None };

    /// Reads `DO_NOT_TRACK` and `AGENTCODE_TELEMETRY` from the process
    /// environment.
    pub fn from_env() -> Self {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// Reads the two variables through `get`.
    ///
    /// `DO_NOT_TRACK` forces off for any non-empty value other than `0` or
    /// `false` (erring towards off). `AGENTCODE_TELEMETRY` forces off for
    /// `off`, `0`, `false` or `no`, in any case.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Self {
        let dnt = get("DO_NOT_TRACK").map(|v| v.trim().to_ascii_lowercase());
        if let Some(v) = dnt
            && !v.is_empty()
            && v != "0"
            && v != "false"
        {
            return Self {
                forced_off: Some(ForcedOffBy::DoNotTrack),
            };
        }
        let ac = get("AGENTCODE_TELEMETRY").map(|v| v.trim().to_ascii_lowercase());
        if let Some(v) = ac
            && ["off", "0", "false", "no"].contains(&v.as_str())
        {
            return Self {
                forced_off: Some(ForcedOffBy::AgentcodeTelemetry),
            };
        }
        Self::NONE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> EnvOverride {
        EnvOverride::from_lookup(|k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_owned())
        })
    }

    #[test]
    fn env_overrides() {
        assert_eq!(env(&[]).forced_off, None);
        assert_eq!(
            env(&[("DO_NOT_TRACK", "1")]).forced_off,
            Some(ForcedOffBy::DoNotTrack)
        );
        assert_eq!(env(&[("DO_NOT_TRACK", "0")]).forced_off, None);
        assert_eq!(
            env(&[("AGENTCODE_TELEMETRY", "off")]).forced_off,
            Some(ForcedOffBy::AgentcodeTelemetry)
        );
        assert_eq!(
            env(&[("AGENTCODE_TELEMETRY", "OFF")]).forced_off,
            Some(ForcedOffBy::AgentcodeTelemetry)
        );
        assert_eq!(env(&[("AGENTCODE_TELEMETRY", "on")]).forced_off, None);
    }

    #[test]
    fn endpoints() {
        assert_eq!(parse_endpoint("").unwrap(), None);
        assert_eq!(parse_endpoint("  ").unwrap(), None);
        assert!(parse_endpoint("https://t.example/v1").unwrap().is_some());
        assert!(parse_endpoint("http://127.0.0.1:9/r").unwrap().is_some());
        assert!(parse_endpoint("http://t.example/v1").is_err());
        assert!(parse_endpoint("https://u:p@t.example/").is_err());
        assert!(parse_endpoint("ftp://t.example/").is_err());
        let c = TelemetryConfig::with_endpoint_setting(Some("")).unwrap();
        assert_eq!(c.endpoint, None);
    }

    #[test]
    fn endpoint_errors_never_echo_secrets() {
        for bad in [
            "https://user:hunter2@t.example/r?token=hunter2",
            "http://t.example/r?token=hunter2#hunter2",
            "ftp://t.example/?k=hunter2",
            "not a url hunter2",
        ] {
            let e = parse_endpoint(bad).unwrap_err().to_string();
            assert!(!e.contains("hunter2"), "{e}");
        }
        let e = parse_endpoint("http://t.example:8080/r?k=v")
            .unwrap_err()
            .to_string();
        assert!(e.contains("http://t.example:8080/r"), "{e}");
    }
}
