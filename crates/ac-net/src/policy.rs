//! The bind policy and the WebSocket Origin allowlist (architecture.md
//! section 7).

use std::net::{IpAddr, SocketAddr};

use url::{Host, Url};

use crate::error::BindError;

/// Whether `addr` is a loopback address (127.0.0.0/8, `::1`, or an
/// IPv4-mapped loopback).
pub fn is_loopback(addr: IpAddr) -> bool {
    addr.to_canonical().is_loopback()
}

/// The bind policy: a WebSocket listener on anything other than loopback
/// needs TLS unless plaintext is explicitly allowed (for VPNs such as
/// Tailscale or WireGuard). `0.0.0.0` and `::` are not loopback.
pub fn check_bind(addr: SocketAddr, tls: bool, allow_plaintext: bool) -> Result<(), BindError> {
    if tls || allow_plaintext || is_loopback(addr.ip()) {
        Ok(())
    } else {
        Err(BindError::PlaintextNonLoopback { addr })
    }
}

/// The origins of the Tauri desktop app: `tauri://localhost` on macOS and
/// Linux, `http(s)://tauri.localhost` on Windows.
pub const TAURI_ORIGINS: [&str; 3] = [
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
];

/// Which `Origin` headers may open a WebSocket.
///
/// Allowed: no `Origin` header (a non-browser client), loopback origins
/// (`http` or `https` on `localhost`, `127.0.0.0/8` or `[::1]`, any port),
/// the Tauri app origins, and the configured extras. Everything else is
/// refused, including `null`. A same-origin page served from a non-loopback
/// address is not allowed automatically (that would let a DNS-rebinding page
/// in); add its origin as an extra.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OriginPolicy {
    extra: Vec<String>,
}

impl OriginPolicy {
    /// The default policy: loopback and Tauri origins only.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds allowed origins, such as `https://devbox.example:7433`. Each is
    /// normalised (lower-case scheme and host, default port dropped, no
    /// path).
    #[must_use]
    pub fn with_extra<I, S>(mut self, origins: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.extra
            .extend(origins.into_iter().map(|o| normalise(o.as_ref())));
        self
    }

    /// The configured extras, normalised.
    pub fn extra(&self) -> &[String] {
        &self.extra
    }

    /// Whether a request with this `Origin` header (or none) may upgrade.
    pub fn allows(&self, origin: Option<&str>) -> bool {
        let Some(origin) = origin else {
            return true;
        };
        let origin = normalise(origin);
        if TAURI_ORIGINS.contains(&origin.as_str()) || self.extra.contains(&origin) {
            return true;
        }
        let Ok(url) = Url::parse(&origin) else {
            return false;
        };
        if !matches!(url.scheme(), "http" | "https") {
            return false;
        }
        match url.host() {
            Some(Host::Domain(d)) => d == "localhost",
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => is_loopback(IpAddr::V6(ip)),
            None => false,
        }
    }
}

/// Lower-cases and canonicalises an origin; anything unparseable is kept
/// trimmed and lower-cased so it can only match itself.
fn normalise(origin: &str) -> String {
    let trimmed = origin.trim().trim_end_matches('/').to_ascii_lowercase();
    match Url::parse(&trimmed) {
        Ok(url) if url.origin().is_tuple() => url.origin().ascii_serialization(),
        _ => trimmed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plaintext_needs_loopback_or_permission() {
        let lo: SocketAddr = "127.0.0.1:7433".parse().unwrap();
        let lo6: SocketAddr = "[::1]:7433".parse().unwrap();
        let mapped: SocketAddr = "[::ffff:127.0.0.1]:7433".parse().unwrap();
        let any: SocketAddr = "0.0.0.0:7433".parse().unwrap();
        let lan: SocketAddr = "192.168.1.5:7433".parse().unwrap();
        for ok in [lo, lo6, mapped] {
            assert!(check_bind(ok, false, false).is_ok());
        }
        for bad in [any, lan] {
            assert!(matches!(
                check_bind(bad, false, false),
                Err(BindError::PlaintextNonLoopback { addr }) if addr == bad
            ));
            assert!(check_bind(bad, true, false).is_ok());
            assert!(check_bind(bad, false, true).is_ok());
        }
    }

    #[test]
    fn origin_allowlist() {
        let p = OriginPolicy::new().with_extra(["https://DevBox.example:7433/"]);
        for ok in [
            None,
            Some("http://localhost:5173"),
            Some("http://localhost"),
            Some("https://127.0.0.1:9000"),
            Some("http://127.1.2.3"),
            Some("http://[::1]:8080"),
            Some("tauri://localhost"),
            Some("http://tauri.localhost"),
            Some("https://tauri.localhost"),
            Some("https://devbox.example:7433"),
            Some("HTTP://LOCALHOST:1"),
        ] {
            assert!(p.allows(ok), "{ok:?} should be allowed");
        }
        for bad in [
            "null",
            "",
            "https://evil.example",
            "http://localhost.evil.example",
            "http://127.0.0.1.evil.example",
            "https://devbox.example:7434",
            "http://devbox.example:7433",
            "file://",
            "ws://localhost",
            "tauri://evil",
            "http://192.168.1.5:7433",
        ] {
            assert!(!p.allows(Some(bad)), "{bad:?} should be refused");
        }
    }
}
