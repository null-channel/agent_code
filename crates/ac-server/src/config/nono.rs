//! Only the daemon user's configuration may select profiles or grant proxy
//! credentials. These settings never become part of an agent definition.

pub mod access;

use std::collections::BTreeMap;
use std::path::Path;

use ac_protocol::ProjectId;
use serde::{Deserialize, Serialize};
use toml::Table;

use super::ConfigError;
use super::tables::invalid;

/// Opt-in process isolation, keyed by the server's project id.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Nono {
    /// No entry means normal launches.
    #[serde(default)]
    pub projects: BTreeMap<ProjectId, Policy>,
}

/// A named, user-controlled nono profile and optional proxy routes.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// A local profile name or installed pack/profile.
    pub profile: String,
    /// Service names only. The supervisor retrieves the secrets.
    #[serde(default)]
    pub credentials: Vec<String>,
    /// Optional SERVICE:METHOD:/path restrictions on those proxy routes.
    #[serde(default)]
    pub allow_endpoints: Vec<String>,
    /// Explicit SERVICE:METHOD:/path grants backed by scoped encrypted secrets.
    #[serde(default)]
    pub vault_endpoints: Vec<String>,
    /// If set, only these agent ids may run in this project.
    pub agents: Option<Vec<String>>,
}

impl Policy {
    pub fn vault_services(&self) -> impl Iterator<Item = &str> {
        self.vault_endpoints
            .iter()
            .filter_map(|s| s.split_once(':').map(|(service, _)| service))
    }
}

pub(crate) fn name(value: &str) -> bool {
    value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

pub(crate) fn read(file: &Path, table: &Table) -> Result<Nono, ConfigError> {
    let Some(value) = table.get("nono") else {
        return Ok(Nono::default());
    };
    // Do not include TOML values in diagnostics: a user might have put
    // a literal secret where a service name belongs.
    if value.get("binary").is_some() {
        return Err(invalid(
            file,
            "nono.binary",
            "remove this setting, agentcode now embeds nono",
        ));
    }
    let config = Nono::deserialize(value.clone()).map_err(|_| {
        invalid(file, "nono", "expected [nono.projects.prj_…] with profile and optional credentials, allow_endpoints and agents arrays")
    })?;
    for (id, policy) in &config.projects {
        let bad =
            |field: &str, why: &str| invalid(file, &format!("nono.projects.{id}.{field}"), why);
        if policy.profile.split('/').count() > 2 || !policy.profile.split('/').all(name) {
            return Err(bad("profile", "expected a profile name or pack/profile"));
        }
        if !policy.credentials.iter().all(|s| name(s)) {
            return Err(bad("credentials", "expected proxy service names only"));
        }
        for (vault, rule) in policy
            .allow_endpoints
            .iter()
            .map(|r| (false, r))
            .chain(policy.vault_endpoints.iter().map(|r| (true, r)))
        {
            let mut parts = rule.splitn(3, ':');
            if !parts
                .next()
                .is_some_and(|s| name(s) && policy.credentials.iter().any(|c| c == s) != vault)
                || !parts.next().is_some_and(|m| {
                    m == "*" || (!m.is_empty() && m.bytes().all(|b| b.is_ascii_uppercase()))
                })
                || !parts
                    .next()
                    .is_some_and(|p| p.starts_with('/') && !p.contains(char::is_whitespace))
            {
                return Err(bad(
                    if vault {
                        "vault_endpoints"
                    } else {
                        "allow_endpoints"
                    },
                    "expected SERVICE:METHOD:/path with exactly one credential source",
                ));
            }
        }
        if policy
            .agents
            .as_ref()
            .is_some_and(|ids| ids.iter().any(|id| id.trim().is_empty()))
        {
            return Err(bad("agents", "expected nonempty agent ids"));
        }
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_off_and_rejects_unsafe_or_misspelled_settings() {
        let file = Path::new("config.toml");
        assert!(read(file, &Table::new()).unwrap().projects.is_empty());
        for text in [
            "[nono]\nbinary = './nono'",
            "[nono.projects.wrong]\nprofile = 'dev'",
            "[nono.projects.prj_a]\nprofile = '../repo'",
            "[nono.projects.prj_a]\nprofile = 'dev'\ncredential = ['private-value']",
            "[nono.projects.prj_a]\nprofile = 'dev'\ncredentials = ['--allow-net']",
            "[nono.projects.prj_a]\nprofile = 'dev'\ncredentials = ['env://private-value']",
            "[nono.projects.prj_a]\nprofile = 'dev'\nallow_endpoints = ['other:GET:/']",
        ] {
            let err = read(file, &toml::from_str(text).unwrap()).unwrap_err();
            assert!(!err.to_string().contains("private-value"));
        }
    }
}
