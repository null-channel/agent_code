//! A remote's URL as a project shows it: credentials removed, and the key
//! that names the repository whatever form the URL takes
//! (docs/machines-and-git.md section 4).
//!
//! - `url`: for `http` and `https`, any user name and password are dropped;
//!   for other forms a password is dropped and the user kept (`git@`).
//! - `key`: host in lower case, a port only when it is not the scheme's
//!   default, `/`, then the path without a leading `/`, a trailing `/` or a
//!   final `.git`. The scp form (`git@host:path`) is read as SSH. A remote
//!   that is a directory gives its absolute path without a final `.git`.
//!   The path's case is kept.

use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use ac_protocol::model::ProjectRemote;
use regex::Regex;

/// The parts of a remote's URL.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Parsed {
    /// `scheme://[user[:password]@]host[:port][/path]`.
    Url {
        /// A remote helper prefix (`helper::`), kept in the URL.
        helper: Option<String>,
        scheme: String,
        user: Option<String>,
        password: Option<String>,
        host: String,
        port: Option<String>,
        path: String,
    },
    /// `[user[:password]@]host:path`, read as SSH.
    Scp {
        user: Option<String>,
        password: Option<String>,
        host: String,
        path: String,
    },
    /// A directory: a path, or a `file://` URL.
    Local {
        /// The URL as written.
        url: String,
        /// The path it names.
        path: String,
    },
}

fn default_port(scheme: &str) -> Option<&'static str> {
    Some(match scheme {
        "http" => "80",
        "https" => "443",
        "ssh" | "git+ssh" | "ssh+git" => "22",
        "git" => "9418",
        "ftp" => "21",
        "ftps" => "990",
        _ => return None,
    })
}

fn is_scheme(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// `user[:password]` from the part before the last `@`.
fn split_userinfo(info: &str) -> (Option<String>, Option<String>) {
    match info.split_once(':') {
        Some((u, p)) => (Some(u.to_owned()), Some(p.to_owned())),
        None => (Some(info.to_owned()), None),
    }
}

/// `host[:port]`, with a bracketed IPv6 host kept in brackets.
fn split_host_port(hp: &str) -> (String, Option<String>) {
    if hp.starts_with('[')
        && let Some(end) = hp.find(']')
    {
        let host = hp[..=end].to_owned();
        let port = hp[end + 1..]
            .strip_prefix(':')
            .filter(|p| !p.is_empty())
            .map(str::to_owned);
        return (host, port);
    }
    match hp.rsplit_once(':') {
        Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) => {
            (h.to_owned(), (!p.is_empty()).then(|| p.to_owned()))
        }
        _ => (hp.to_owned(), None),
    }
}

fn parse(raw: &str) -> Option<Parsed> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    // `<helper>::<address>`: a remote helper, as git reads it.
    if let Some((helper, rest)) = raw.split_once("::")
        && is_scheme(helper)
        && !rest.is_empty()
    {
        return match parse(rest)? {
            Parsed::Url {
                scheme,
                user,
                password,
                host,
                port,
                path,
                ..
            } => Some(Parsed::Url {
                helper: Some(helper.to_owned()),
                scheme,
                user,
                password,
                host,
                port,
                path,
            }),
            _ => None,
        };
    }
    if let Some((scheme, rest)) = raw.split_once("://")
        && is_scheme(scheme)
    {
        let scheme = scheme.to_ascii_lowercase();
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        if scheme == "file" {
            let path = if path.is_empty() { "/" } else { path };
            return Some(Parsed::Local {
                url: raw.to_owned(),
                path: path.to_owned(),
            });
        }
        let (user, password, hostport) = match authority.rsplit_once('@') {
            Some((info, hp)) => {
                let (u, p) = split_userinfo(info);
                (u, p, hp)
            }
            None => (None, None, authority),
        };
        let (host, port) = split_host_port(hostport);
        if host.is_empty() {
            return None;
        }
        return Some(Parsed::Url {
            helper: None,
            scheme,
            user,
            password,
            host,
            port,
            path: path.to_owned(),
        });
    }
    // `user:password@host:path`: the first `:` is inside the user info.
    if let Some((info, rest)) = raw.split_once('@')
        && info.contains(':')
        && !info.contains('/')
        && let Some((host, path)) = rest.split_once(':')
        && !host.is_empty()
        && !host.contains('/')
    {
        let (user, password) = split_userinfo(info);
        return Some(Parsed::Scp {
            user,
            password,
            host: host.to_owned(),
            path: path.to_owned(),
        });
    }
    // The scp form: a `:` with no `/` before it (git's own rule).
    if let Some(colon) = raw.find(':')
        && !raw[..colon].contains('/')
    {
        let (before, path) = (&raw[..colon], &raw[colon + 1..]);
        let (user, host) = match before.rsplit_once('@') {
            Some((u, h)) => (Some(u.to_owned()), h),
            None => (None, before),
        };
        if !host.is_empty() {
            return Some(Parsed::Scp {
                user,
                password: None,
                host: host.to_owned(),
                path: path.to_owned(),
            });
        }
    }
    Some(Parsed::Local {
        url: raw.to_owned(),
        path: raw.to_owned(),
    })
}

/// A path without a leading `/`, a trailing `/` or a final `.git`.
fn key_path(path: &str) -> &str {
    let p = path.trim_start_matches('/').trim_end_matches('/');
    let p = p.strip_suffix(".git").unwrap_or(p);
    p.trim_end_matches('/')
}

/// `path` made absolute against `base` and with `.` and `..` worked out,
/// without touching the file system.
fn absolute(path: &str, base: Option<&Path>) -> Option<PathBuf> {
    let p = Path::new(path);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        base?.join(p)
    };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    Some(out)
}

/// The remote a project shows for an `origin` URL. A relative directory is
/// taken from `base` (the repository's top level); without one it is
/// `None`, as is an empty URL.
pub fn project_remote(raw: &str, base: Option<&Path>) -> Option<ProjectRemote> {
    match parse(raw)? {
        Parsed::Url {
            helper,
            scheme,
            user,
            password: _,
            host,
            port,
            path,
        } => {
            let web = matches!(scheme.as_str(), "http" | "https");
            let user = if web { None } else { user };
            let port_url = port.as_ref().map_or(String::new(), |p| format!(":{p}"));
            let helper = helper.map_or(String::new(), |h| format!("{h}::"));
            let user_part = user.map_or(String::new(), |u| format!("{u}@"));
            let url = format!("{helper}{scheme}://{user_part}{host}{port_url}{path}");
            let port_key = match (&port, default_port(&scheme)) {
                (Some(p), Some(d)) if p == d => String::new(),
                (Some(p), _) => format!(":{p}"),
                (None, _) => String::new(),
            };
            let key = format!(
                "{}{port_key}/{}",
                host.to_ascii_lowercase(),
                key_path(&path)
            );
            Some(ProjectRemote { url, key })
        }
        Parsed::Scp {
            user, host, path, ..
        } => {
            let user_part = user.map_or(String::new(), |u| format!("{u}@"));
            let url = format!("{user_part}{host}:{path}");
            let key = format!("{}/{}", host.to_ascii_lowercase(), key_path(&path));
            Some(ProjectRemote { url, key })
        }
        Parsed::Local { url, path } => {
            let abs = absolute(&path, base)?;
            let text = abs.to_string_lossy();
            let trimmed = text.trim_end_matches('/');
            let trimmed = trimmed.strip_suffix(".git").unwrap_or(trimmed);
            let trimmed = trimmed.trim_end_matches('/');
            let key = if trimmed.is_empty() { "/" } else { trimmed };
            Some(ProjectRemote {
                url,
                key: key.to_owned(),
            })
        }
    }
}

/// The name a clone of `raw` gets: the last component of its path, without
/// a final `.git`. `None` when there is none.
pub fn repository_name(raw: &str) -> Option<String> {
    let path = match parse(raw)? {
        Parsed::Url { path, .. } | Parsed::Scp { path, .. } | Parsed::Local { path, .. } => path,
    };
    let p = path.trim_end_matches('/');
    let p = p.strip_suffix(".git").unwrap_or(p).trim_end_matches('/');
    let last = p.rsplit(['/', ':']).next()?;
    (!last.is_empty() && last != "." && last != "..").then(|| last.to_owned())
}

/// True when `raw` is a directory rather than a URL (a path or `file://`).
pub fn is_directory_url(raw: &str) -> bool {
    matches!(parse(raw), Some(Parsed::Local { .. }))
}

/// For a remote on `github.com`: `owner/name`, as `gh --repo` takes it.
pub fn github_repo(remote: &ProjectRemote) -> Option<String> {
    let rest = remote.key.strip_prefix("github.com/")?;
    let mut parts = rest.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    (parts.next().is_none() && !owner.is_empty() && !name.is_empty())
        .then(|| format!("{owner}/{name}"))
}

/// The credentials in `raw` (a password, and for `http` and `https` the
/// user name), to scrub from anything printed while it was used.
pub fn secrets_of(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (user, password, web) = match parse(raw) {
        Some(Parsed::Url {
            scheme,
            user,
            password,
            ..
        }) => (user, password, matches!(scheme.as_str(), "http" | "https")),
        Some(Parsed::Scp { user, password, .. }) => (user, password, false),
        _ => return out,
    };
    for s in password.into_iter().chain(user.filter(|_| web)) {
        if s.is_empty() {
            continue;
        }
        if let Some(decoded) = percent_decode(&s)
            && decoded != s
            && !decoded.is_empty()
        {
            out.push(decoded);
        }
        out.push(s);
    }
    out
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The user info of a URL in running text. A constant pattern (the tests
/// cover it), so it always compiles.
fn userinfo_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\b([a-z][a-z0-9+.\-]*://)([^/\s@]+)@").ok())
        .as_ref()
}

/// `text` with credentials removed: the user info of every URL in it (a
/// password becomes `***`, and so does an `http` or `https` user name), and
/// every string in `secrets` wherever it appears.
pub fn scrub(text: &str, secrets: &[String]) -> String {
    let Some(re) = userinfo_re() else {
        return "(output withheld)".to_owned();
    };
    let mut out = re
        .replace_all(text, |c: &regex::Captures<'_>| {
            let scheme = &c[1];
            let info = &c[2];
            let web = scheme.to_ascii_lowercase().starts_with("http");
            match info.split_once(':') {
                Some((user, _)) if !web => format!("{scheme}{user}:***@"),
                None if !web => format!("{scheme}{info}@"),
                _ => format!("{scheme}***@"),
            }
        })
        .into_owned();
    for s in secrets {
        if !s.is_empty() {
            out = out.replace(s.as_str(), "***");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("a%40b").as_deref(), Some("a@b"));
        assert_eq!(percent_decode("ab%4").as_deref(), Some("ab%4"));
        assert_eq!(percent_decode("plain").as_deref(), Some("plain"));
    }
}
