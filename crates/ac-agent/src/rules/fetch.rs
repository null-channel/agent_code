//! `fetch` rules: a pattern is a URL whose parts are matched as what they
//! are, not as one string.
//!
//! A pattern has the shape `scheme://host[:port][/path]`:
//!
//! - the scheme is a glob over the URL's scheme;
//! - the host is a glob over the host in which `*` matches within one label
//!   (`*.github.com` matches `api.github.com`, not `github.com` and not
//!   `a.b.github.com`), `**.` matches any number of labels, and a host of
//!   just `*` matches any host;
//! - the port, when given, is a glob over the port; when absent the URL
//!   must use the scheme's default port;
//! - the path, when given, is a glob over the path and query, in which `*`
//!   does cross `/` (`https://docs.rs/*` is everything on docs.rs); when
//!   absent only the root path matches.
//!
//! A URL carrying a user name or password is never matched by an `allow`.
//! A `deny` or `ask` pattern is matched leniently, so it covers more: any
//! port when it names none, any path when it has none, the path compared
//! without case and also percent-decoded, and also the pattern as a plain
//! glob over the whole URL text. A pattern that is not URL-shaped (and is
//! not `*`) only ever works as such a plain glob, for `deny` and `ask`.

use globset::{GlobBuilder, GlobMatcher};
use url::Url;

/// A parsed URL pattern.
#[derive(Debug, Clone)]
pub(crate) struct UrlPattern {
    scheme: GlobMatcher,
    /// `None`: any host.
    host: Option<GlobMatcher>,
    port: Option<GlobMatcher>,
    path: Option<(GlobMatcher, GlobMatcher)>,
    /// The host has no glob characters: the rule names one host.
    pub literal_host: bool,
}

/// The parts of a URL that fetch rules look at.
#[derive(Debug, Clone)]
pub(crate) struct FetchUrl {
    scheme: String,
    /// The host with `.` turned into `/`, so globs keep to one label.
    host: String,
    port: u16,
    explicit_port: bool,
    path: String,
    decoded_path: String,
    userinfo: bool,
}

fn glob(pattern: &str, separator: bool, ci: bool) -> Option<GlobMatcher> {
    GlobBuilder::new(pattern)
        .literal_separator(separator)
        .backslash_escape(true)
        .case_insensitive(ci)
        .build()
        .ok()
        .map(|g| g.compile_matcher())
}

fn host_key(host: &str) -> String {
    host.trim_end_matches('.')
        .to_ascii_lowercase()
        .replace('.', "/")
}

impl UrlPattern {
    /// `None` when the pattern is not URL-shaped or does not compile.
    pub(crate) fn parse(pattern: &str) -> Option<Self> {
        let (scheme, rest) = pattern.split_once("://")?;
        let (authority, path) = match rest.find('/') {
            Some(k) => (&rest[..k], Some(&rest[k..])),
            None => (rest, None),
        };
        if authority.is_empty() || authority.contains('@') {
            return None;
        }
        let (host, port) = if authority.starts_with('[') {
            let end = authority.find(']')?;
            let port = authority[end + 1..].strip_prefix(':');
            (&authority[..=end], port)
        } else {
            match authority.rsplit_once(':') {
                Some((h, p)) => (h, Some(p)),
                None => (authority, None),
            }
        };
        let literal_host = !host.contains(['*', '?', '[', '{', '\\']);
        let host = if host == "*" || host == "**" {
            None
        } else {
            Some(glob(&host_key(host), true, true)?)
        };
        let port = match port {
            Some(p) => Some(glob(p, false, false)?),
            None => None,
        };
        let path = match path {
            Some(p) => Some((glob(p, false, false)?, glob(p, false, true)?)),
            None => None,
        };
        Some(Self {
            scheme: glob(&scheme.to_ascii_lowercase(), false, true)?,
            host,
            port,
            path,
            literal_host,
        })
    }

    /// Whether the URL matches; `strict` for `allow` rules.
    pub(crate) fn matches(&self, u: &FetchUrl, strict: bool) -> bool {
        if !self.scheme.is_match(&u.scheme) {
            return false;
        }
        if strict && u.userinfo {
            return false;
        }
        if let Some(h) = &self.host
            && !h.is_match(&u.host)
        {
            return false;
        }
        let port_ok = match &self.port {
            Some(p) => p.is_match(u.port.to_string()),
            None => !strict || !u.explicit_port,
        };
        if !port_ok {
            return false;
        }
        match &self.path {
            Some((exact, _)) if strict => exact.is_match(&u.path),
            Some((_, ci)) => ci.is_match(&u.path) || ci.is_match(&u.decoded_path),
            None => !strict || u.path == "/",
        }
    }
}

impl FetchUrl {
    /// `None` when the text is not a URL with a host.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let url = Url::parse(text).ok()?;
        let host = url.host_str()?;
        let mut path = url.path().to_owned();
        if let Some(q) = url.query() {
            path.push('?');
            path.push_str(q);
        }
        Some(Self {
            scheme: url.scheme().to_ascii_lowercase(),
            host: host_key(host),
            port: url.port_or_known_default().unwrap_or(0),
            explicit_port: url.port().is_some(),
            decoded_path: percent_decode(&path),
            path,
            userinfo: !url.username().is_empty() || url.password().is_some(),
        })
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut k = 0;
    while k < bytes.len() {
        if bytes[k] == b'%'
            && let Some(hex) = s.get(k + 1..k + 3)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            k += 3;
            continue;
        }
        out.push(bytes[k]);
        k += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;
