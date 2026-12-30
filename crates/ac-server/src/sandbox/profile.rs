//! A deliberately strict subset of the nono JSON profile format. The Rust
//! library implements enforcement, while profile interpretation belongs to us.
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::Error;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Profile {
    #[serde(rename = "meta")]
    _meta: Option<serde_json::Value>,
    pub workdir: Workdir,
    pub filesystem: Filesystem,
    pub network: Network,
    pub environment: Environment,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Workdir {
    pub access: DirectoryAccess,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum DirectoryAccess {
    #[default]
    None,
    Read,
    Write,
    ReadWrite,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Filesystem {
    pub allow: Vec<PathBuf>,
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    pub allow_file: Vec<PathBuf>,
    pub read_file: Vec<PathBuf>,
    pub write_file: Vec<PathBuf>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Network {
    pub block: bool,
    pub allow_domain: Vec<String>,
    pub deny_domain: Vec<String>,
    pub credentials: BTreeSet<String>,
    pub connect_port: Vec<u16>,
    pub listen_port: Vec<u16>,
    pub open_port: Vec<u16>,
    pub custom_credentials: BTreeMap<String, Credential>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credential {
    pub upstream: String,
    pub credential_key: Option<String>,
    pub env_var: Option<String>,
    pub inject_header: Option<String>,
    pub credential_format: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Environment {
    allow_vars: Option<Vec<String>>,
    deny_vars: Vec<String>,
}

impl Environment {
    pub fn permits(&self, name: &str) -> bool {
        let matches = |pattern: &String| nono::env_var_glob_matches(pattern, name);
        self.allow_vars
            .as_ref()
            .is_none_or(|vars| vars.iter().any(matches))
            && !self.deny_vars.iter().any(matches)
    }
}

impl Profile {
    pub fn load(name: &str, config: &std::path::Path) -> Result<Self, Error> {
        if !crate::config::nono::name(name) {
            return Err(Error::Profile);
        }
        let dir = config.join("profiles");
        // The CLI prefers JSONC to JSON. Never silently load a different
        // policy if an unsupported source is present.
        if dir.join(format!("{name}.jsonc")).symlink_metadata().is_ok() {
            return Err(Error::Profile);
        }
        let file = dir.join(format!("{name}.json"));
        match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| Error::Profile),
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && name == "default"
                    && file.symlink_metadata().is_err() =>
            {
                Ok(Self::default())
            }
            Err(_) => Err(Error::Profile),
        }
    }
}
