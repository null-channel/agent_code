//! Agentcode's nono integration. Only the disposable launch process may
//! apply the irreversible OS policy. The daemon owns the inputs and lifetime.
mod enforce;
mod profile;

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::ConfigPaths;
use crate::config::nono::{
    Policy,
    access::{Grant, Kind},
};
pub use profile::{Credential, Network};
use profile::{DirectoryAccess, Filesystem, Profile};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "cannot load nono profile. Use a supported JSON profile in the daemon user's nono/profiles directory"
    )]
    Profile,
    #[error("invalid or unavailable nono filesystem grant")]
    Path,
    #[error("invalid or unsupported nono network policy")]
    Network,
    #[error("cannot enforce nono policy on this host")]
    Enforcement,
}

/// Private launch data. No provider settings, environment overrides or secrets.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Launch {
    pub policy: Policy,
    pub grants: BTreeSet<Grant>,
    pub state: Option<PathBuf>,
}

/// Only kernel policy is sent on to the exec process. Never serialize
/// credential sources or load profiles a second time after opening a proxy.
#[derive(Serialize, Deserialize)]
pub struct Restrictions {
    filesystem: Filesystem,
    workdir: DirectoryAccess,
    grants: Vec<Grant>,
    state: Option<PathBuf>,
    block: bool,
    connect: Vec<u16>,
    listen: Vec<u16>,
    local: Vec<u16>,
    pub proxy_port: Option<u16>,
    protected: Vec<PathBuf>,
}

pub struct Prepared {
    pub restrictions: Restrictions,
    pub network: Network,
    pub endpoints: Vec<String>,
    pub environment: Vec<(OsString, OsString)>,
}

impl Launch {
    pub fn prepare(self) -> Result<Prepared, Error> {
        let paths = ConfigPaths::from_env().map_err(|_| Error::Profile)?;
        let profile = Profile::load(
            &self.policy.profile,
            &paths.config_dir.with_file_name("nono"),
        )?;
        let mut network = profile.network;
        network.credentials.extend(self.policy.credentials);
        let mut files = Vec::new();
        for grant in self.grants {
            match grant.kind {
                Kind::Domain => network.allow_domain.push(grant.resource),
                Kind::Credential => {
                    network.credentials.insert(grant.resource);
                }
                Kind::ConnectPort => network
                    .connect_port
                    .push(grant.resource.parse().map_err(|_| Error::Network)?),
                _ => files.push(grant),
            }
        }
        if network.connect_port.contains(&0)
            || network.listen_port.contains(&0)
            || network.open_port.contains(&0)
            || network
                .credentials
                .iter()
                .any(|s| !crate::config::nono::name(s))
            || network
                .allow_domain
                .iter()
                .chain(&network.deny_domain)
                .any(|s| nono::net_filter::validate_host_pattern(s).is_err())
        {
            return Err(Error::Network);
        }
        // A direct filesystem grant must not expose the daemon's settings,
        // a backing key or the profile that controls the next launch.
        let mut protected = vec![
            paths.config_dir.with_file_name("nono"),
            paths.config_dir,
            paths.data_dir.with_file_name("nono"),
        ];
        if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
            protected.push(PathBuf::from(dir).join("agentcode"));
        }
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            for dir in [
                ".ssh",
                ".gnupg",
                ".aws",
                ".kube",
                ".config/gcloud",
                ".local/share/keyrings",
                "Library/Keychains",
            ] {
                protected.push(home.join(dir));
            }
        }
        for def in network.custom_credentials.values() {
            if let Some(file) = def
                .credential_key
                .as_deref()
                .and_then(|s| s.strip_prefix("file://"))
            {
                protected.push(PathBuf::from(file));
            }
        }
        protected.extend(
            protected
                .clone()
                .iter()
                .filter_map(|p| p.canonicalize().ok()),
        );
        let environment = [
            "HOME",
            "USER",
            "LANG",
            "PATH",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_RUNTIME_DIR",
        ]
        .into_iter()
        .filter(|key| profile.environment.permits(key))
        .filter_map(|key| std::env::var_os(key).map(|v| (key.into(), v)))
        .collect();
        let restrictions = Restrictions {
            filesystem: profile.filesystem,
            workdir: profile.workdir.access,
            grants: files,
            state: self.state,
            block: network.block,
            connect: std::mem::take(&mut network.connect_port),
            listen: std::mem::take(&mut network.listen_port),
            local: std::mem::take(&mut network.open_port),
            proxy_port: None,
            protected,
        };
        Ok(Prepared {
            restrictions,
            network,
            endpoints: self.policy.allow_endpoints,
            environment,
        })
    }
}
