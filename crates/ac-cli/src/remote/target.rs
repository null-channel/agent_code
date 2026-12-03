//! Which server a command or the bridge talks to, from the flags and
//! `servers.toml`.
//!
//! ```toml
//! # ~/.config/agentcode/servers.toml
//! [servers.work]
//! url = "wss://devbox.example:7433"
//! token_file = "~/.config/agentcode/tokens/work"
//! ca_file = "/path/to/ca.pem"           # optional extra CA
//! fingerprint = "sha256:AB:CD:..."      # optional pinned certificate
//!
//! [servers.lab]
//! ssh = "lab"
//! remote_command = "agentcode"          # optional
//! ```

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use ac_net::{CertFingerprint, TlsClientOptions};
use serde::Deserialize;

use crate::cli::Global;
use crate::error::{CliError, CliResult};
use crate::paths::{Dirs, expand_home, read_private_file};

/// The environment variable holding a token for `--url`.
pub const TOKEN_ENV: &str = "AGENTCODE_TOKEN";

/// The program run on the far side of `--ssh`.
pub const DEFAULT_REMOTE_COMMAND: &str = "agentcode";

/// A server to reach.
#[derive(Clone)]
pub enum Target {
    /// The local Unix socket.
    Local {
        /// The socket.
        socket: PathBuf,
        /// Start a server when none is running.
        autostart: bool,
    },
    /// A WebSocket URL.
    Ws {
        /// The URL.
        url: String,
        /// The access token, sent in `initialize`.
        token: Option<String>,
        /// Certificate verification.
        tls: TlsClientOptions,
        /// How the user named it (`--server` name or the URL).
        label: String,
    },
    /// `ssh HOST agentcode connect --stdio`.
    Ssh {
        /// The host, as ssh takes it.
        host: String,
        /// The remote program.
        program: String,
        /// How the user named it.
        label: String,
    },
}

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local { socket, autostart } => f
                .debug_struct("Local")
                .field("socket", socket)
                .field("autostart", autostart)
                .finish(),
            Self::Ws { label, token, .. } => f
                .debug_struct("Ws")
                .field("label", label)
                .field("token", &token.as_ref().map(|_| "<redacted>"))
                .finish_non_exhaustive(),
            Self::Ssh { host, program, .. } => f
                .debug_struct("Ssh")
                .field("host", host)
                .field("program", program)
                .finish_non_exhaustive(),
        }
    }
}

impl Target {
    /// The name `bridge/status` reports: absent for the local socket.
    pub fn label(&self) -> Option<String> {
        match self {
            Self::Local { .. } => None,
            Self::Ws { label, .. } | Self::Ssh { label, .. } => Some(label.clone()),
        }
    }

    /// The token to add to `initialize`, if any.
    pub fn token(&self) -> Option<&str> {
        match self {
            Self::Ws { token, .. } => token.as_deref(),
            _ => None,
        }
    }

    /// A short description for messages.
    pub fn describe(&self) -> String {
        match self {
            Self::Local { socket, .. } => format!("the local server at {}", socket.display()),
            Self::Ws { label, .. } => format!("server {label}"),
            Self::Ssh { label, .. } => format!("server {label} over ssh"),
        }
    }
}

/// One entry of `servers.toml`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ServerEntry {
    url: Option<String>,
    token_file: Option<PathBuf>,
    ca_file: Option<PathBuf>,
    fingerprint: Option<String>,
    ssh: Option<String>,
    remote_command: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ServersFile {
    #[serde(default)]
    servers: BTreeMap<String, ServerEntry>,
}

fn read_token(path: &Path) -> CliResult<String> {
    let path = expand_home(path);
    let text = read_private_file(&path, "token file")?;
    let t = text.trim();
    if t.is_empty() {
        return Err(CliError::new(format!(
            "token file {} is empty",
            path.display()
        )));
    }
    Ok(t.to_owned())
}

fn env_token() -> Option<String> {
    std::env::var(TOKEN_ENV)
        .ok()
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
}

/// An entry that pins a certificate or names a CA file asks for TLS: refuse
/// it when its URL would connect in plaintext, where the pin is never
/// checked and the token would travel unencrypted.
fn check_tls_url(name: &str, url: &str, fingerprint: bool, ca_file: bool) -> CliResult {
    let asks_tls = match (fingerprint, ca_file) {
        (true, _) => Some("`fingerprint` pins the server's certificate"),
        (false, true) => Some("`ca_file` names a CA to verify the server with"),
        (false, false) => None,
    };
    let Some(why) = asks_tls else { return Ok(()) };
    let secure = url::Url::parse(url).is_ok_and(|u| u.scheme() == "wss");
    if secure {
        return Ok(());
    }
    Err(CliError::new(format!(
        "server `{name}`: {why}, but its url `{url}` is not wss://, so the connection would not \
         use TLS: the certificate would never be checked and the token would be sent in \
         plaintext. Use a wss:// url, or remove `fingerprint` and `ca_file` if this server \
         really has no TLS"
    )))
}

/// Resolves the flags into a target. `autostart` says whether the command
/// may start a local server.
pub fn resolve(global: &Global, dirs: &Dirs, autostart: bool) -> CliResult<Target> {
    if let Some(name) = &global.server {
        return from_entry(name, &dirs.servers_file(), global);
    }
    if let Some(url) = &global.url {
        let token = match &global.token_file {
            Some(f) => Some(read_token(f)?),
            None => env_token(),
        };
        return Ok(Target::Ws {
            url: url.clone(),
            token,
            tls: TlsClientOptions::default(),
            label: url.clone(),
        });
    }
    if let Some(host) = &global.ssh {
        return Ok(Target::Ssh {
            host: host.clone(),
            program: DEFAULT_REMOTE_COMMAND.to_owned(),
            label: host.clone(),
        });
    }
    Ok(Target::Local {
        socket: dirs.socket.clone(),
        autostart: autostart && !global.no_start,
    })
}

fn from_entry(name: &str, file: &Path, global: &Global) -> CliResult<Target> {
    if !file.exists() {
        return Err(CliError::new(format!(
            "no server named `{name}`: {} does not exist",
            file.display()
        )));
    }
    let text = read_private_file(file, "servers file")?;
    let parsed: ServersFile = toml::from_str(&text)
        .map_err(|e| CliError::new(format!("{}: {}", file.display(), e.message())))?;
    let entry = parsed.servers.get(name).cloned().ok_or_else(|| {
        let known: Vec<&str> = parsed.servers.keys().map(String::as_str).collect();
        CliError::new(format!(
            "no server named `{name}` in {} (known: {})",
            file.display(),
            if known.is_empty() {
                "none".to_owned()
            } else {
                known.join(", ")
            }
        ))
    })?;
    match (entry.url, entry.ssh) {
        (Some(url), None) => {
            check_tls_url(
                name,
                &url,
                entry.fingerprint.is_some(),
                entry.ca_file.is_some(),
            )?;
            let token = match (&global.token_file, &entry.token_file) {
                (Some(f), _) | (None, Some(f)) => Some(read_token(f)?),
                (None, None) => env_token(),
            };
            let pinned_fingerprint = entry
                .fingerprint
                .as_deref()
                .map(str::parse::<CertFingerprint>)
                .transpose()
                .map_err(|e| CliError::new(format!("server `{name}`: {e}")))?;
            let tls = TlsClientOptions {
                extra_ca_file: entry.ca_file.as_deref().map(expand_home),
                pinned_fingerprint,
                ..TlsClientOptions::default()
            };
            Ok(Target::Ws {
                url,
                token,
                tls,
                label: name.to_owned(),
            })
        }
        (None, Some(host)) => Ok(Target::Ssh {
            host,
            program: entry
                .remote_command
                .unwrap_or_else(|| DEFAULT_REMOTE_COMMAND.to_owned()),
            label: name.to_owned(),
        }),
        _ => Err(CliError::new(format!(
            "server `{name}` in {} needs exactly one of `url` and `ssh`",
            file.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn global() -> Global {
        Global {
            json: false,
            socket: None,
            server: None,
            url: None,
            ssh: None,
            token_file: None,
            no_start: false,
        }
    }

    fn private(p: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn servers(dir: &Path, text: &str) -> PathBuf {
        let file = dir.join("servers.toml");
        std::fs::write(&file, text).unwrap();
        private(&file);
        file
    }

    #[test]
    fn a_pin_or_ca_with_a_plaintext_url_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let g = global();
        let pin = "sha256:".to_owned() + &["AB"; 32].join(":");
        let file = servers(
            dir.path(),
            &format!(
                "[servers.pinned]\nurl = \"ws://devbox:7433\"\nfingerprint = \"{pin}\"\n\n\
                 [servers.ca]\nurl = \"ws://devbox:7433\"\nca_file = \"/etc/ca.pem\"\n\n\
                 [servers.good]\nurl = \"wss://devbox:7433\"\nfingerprint = \"{pin}\"\n\n\
                 [servers.plain]\nurl = \"ws://127.0.0.1:7433\"\n"
            ),
        );
        let err = from_entry("pinned", &file, &g).unwrap_err();
        assert!(err.message.contains("`fingerprint`"), "{err}");
        assert!(err.message.contains("is not wss://"), "{err}");
        assert!(err.message.contains("plaintext"), "{err}");
        let err = from_entry("ca", &file, &g).unwrap_err();
        assert!(err.message.contains("`ca_file`"), "{err}");
        match from_entry("good", &file, &g).unwrap() {
            Target::Ws { tls, .. } => assert!(tls.pinned_fingerprint.is_some()),
            other => panic!("{other:?}"),
        }
        // No pin and no CA: plaintext was asked for.
        assert!(from_entry("plain", &file, &g).is_ok());
    }

    #[test]
    fn a_servers_file_or_token_file_others_can_read_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let token = dir.path().join("tok");
        std::fs::write(&token, "act_secret\n").unwrap();
        std::fs::set_permissions(&token, std::fs::Permissions::from_mode(0o644)).unwrap();
        let file = servers(
            dir.path(),
            &format!(
                "[servers.work]\nurl = \"wss://h:7433\"\ntoken_file = \"{}\"\n",
                token.display()
            ),
        );
        let g = global();
        let err = from_entry("work", &file, &g).unwrap_err();
        assert!(err.message.contains("token file"), "{err}");
        assert!(err.message.contains("chmod 600"), "{err}");
        assert!(!err.message.contains("act_secret"), "{err}");
        private(&token);
        assert!(from_entry("work", &file, &g).is_ok());
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        let err = from_entry("work", &file, &g).unwrap_err();
        assert!(err.message.contains("servers file"), "{err}");
        assert!(
            err.message
                .contains(&format!("`chmod 600 {}`", file.display())),
            "{err}"
        );
    }

    #[test]
    fn reads_named_entries() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("servers.toml");
        let token = dir.path().join("tok");
        std::fs::write(&token, "act_secret\n").unwrap();
        private(&token);
        std::fs::write(
            &file,
            format!(
                "[servers.work]\nurl = \"wss://h:7433\"\ntoken_file = \"{}\"\n\n[servers.lab]\nssh = \"lab\"\n",
                token.display()
            ),
        )
        .unwrap();
        private(&file);
        let g = global();
        match from_entry("work", &file, &g).unwrap() {
            Target::Ws { url, token, .. } => {
                assert_eq!(url, "wss://h:7433");
                assert_eq!(token.as_deref(), Some("act_secret"));
            }
            other => panic!("{other:?}"),
        }
        match from_entry("lab", &file, &g).unwrap() {
            Target::Ssh { host, program, .. } => {
                assert_eq!(host, "lab");
                assert_eq!(program, "agentcode");
            }
            other => panic!("{other:?}"),
        }
        let err = from_entry("nope", &file, &g).unwrap_err();
        assert!(err.message.contains("known: lab, work"), "{err}");
    }
}
