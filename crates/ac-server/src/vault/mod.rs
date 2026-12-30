//! Daemon-local secret scopes. Deployment entries cannot be used as proxy credentials.
mod storage;

use std::collections::BTreeMap;
use std::path::Path;

use ac_protocol::{ErrorObject, ProjectId, model::Scope};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::dispatch::{Ctx, Reply};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Unlock the server user's OS keyring to use encrypted secrets.")]
    Locked,
    #[error("Cannot read or save the encrypted vault. Check the file and its original keyring.")]
    Storage,
    #[error("Secrets changed. Reload the settings before editing.")]
    Conflict,
    #[error("The requested secret is unavailable for this project.")]
    Missing,
}

pub type Secrets = BTreeMap<String, Zeroizing<String>>;

#[derive(Default, Deserialize, Serialize)]
struct Vault {
    revision: String,
    organizations: BTreeMap<String, Secrets>,
    membership: BTreeMap<ProjectId, String>,
    projects: BTreeMap<ProjectId, Secrets>,
}

impl Vault {
    fn resolve(&self, project: &ProjectId, name: &str) -> Result<Zeroizing<String>, Error> {
        self.projects
            .get(project)
            .and_then(|p| p.get(name))
            .or_else(|| {
                let org = self.membership.get(project)?;
                self.organizations.get(org)?.get(name)
            })
            .cloned()
            .ok_or(Error::Missing)
    }

    // Only names and assignments cross the RPC boundary.
    fn snapshot(&self, allow_entry: bool) -> Value {
        let organizations: BTreeMap<_, _> = self
            .organizations
            .iter()
            .map(|(org, entries)| (org, entries.keys().collect::<Vec<_>>()))
            .collect();
        let projects: BTreeMap<_, _> = self
            .projects
            .iter()
            .map(|(id, entries)| (id, entries.keys().collect::<Vec<_>>()))
            .collect();
        json!({"revision":self.revision, "organizations": organizations, "membership": self.membership,
               "projects": projects, "allow_entry":allow_entry, "supports_deployments":crate::sandbox::deployment_supported()})
    }
}

pub(crate) fn check_removal(dir: &Path, id: &ProjectId) -> Result<(), ErrorObject> {
    let file = storage::File::open(dir).map_err(|e| ErrorObject::invalid_state(e.to_string()))?;
    if file.vault.membership.contains_key(id) || file.vault.projects.contains_key(id) {
        return Err(ErrorObject::conflict(
            "Remove the checkout’s organization membership and project secrets before removing it.",
        ));
    }
    Ok(())
}

/// Resolve only services explicitly requested in a daemon policy. Never
/// fall through to the ordinary nono keystore when a vault entry is absent.
pub(crate) fn for_proxy(
    dir: &Path,
    project: &ProjectId,
    services: &[&str],
) -> Result<BTreeMap<String, Zeroizing<String>>, Error> {
    if services.is_empty() {
        return Ok(BTreeMap::new());
    }
    // Deployment names contain a colon, which is never a proxy service name.
    if !services.iter().all(|s| crate::config::nono::name(s)) {
        return Err(Error::Missing);
    }
    let file = storage::File::open(dir)?;
    services
        .iter()
        .map(|name| Ok(((*name).to_owned(), file.vault.resolve(project, name)?)))
        .collect()
}

pub(crate) struct DeploymentSecrets {
    pub token: Option<Zeroizing<String>>,
    pub key: Option<Zeroizing<String>>,
}

pub(crate) fn for_deployment(
    dir: &Path,
    project: &ProjectId,
    deployment: &crate::config::workflows::Deployment,
) -> Result<DeploymentSecrets, Error> {
    let vault = storage::File::open(dir)?.vault;
    Ok(DeploymentSecrets {
        token: deployment
            .push
            .as_ref()
            .map(|push| vault.resolve(project, &format!("docr:{}", push.secret)))
            .transpose()?,
        key: deployment
            .ssh
            .as_ref()
            .map(|ssh| vault.resolve(project, &format!("ssh:{}", ssh.secret)))
            .transpose()?,
    })
}

fn valid_entry(name: &str, value: &str) -> bool {
    let valid = |s: &str| s.len() <= 100 && crate::config::nono::name(s);
    if let Some(key) = name.strip_prefix("ssh:") {
        return valid(key)
            && value.len() <= 32768
            && value.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----\n")
            && value
                .trim_end()
                .ends_with("\n-----END OPENSSH PRIVATE KEY-----")
            && value
                .bytes()
                .all(|c| c.is_ascii_graphic() || c == b' ' || c == b'\n');
    }
    valid(name.strip_prefix("docr:").unwrap_or(name))
        && !value.is_empty()
        && value.len() <= 8192
        && value.bytes().all(|c| c.is_ascii_graphic() || c == b' ')
        && value.trim() == value
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Target {
    Project(ProjectId),
    Organization(String),
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Change {
    Create {
        organization: String,
    },
    Remove {
        organization: String,
    },
    Assign {
        project_id: ProjectId,
        organization: String,
    },
    Put {
        target: Target,
        name: String,
        value: Zeroizing<String>,
    },
    RestrictToRegistry {
        target: Target,
        name: String,
    },
    Delete {
        target: Target,
        name: String,
    },
}

impl Change {
    fn project(&self) -> Option<&ProjectId> {
        match self {
            Self::Assign { project_id, .. }
            | Self::Put {
                target: Target::Project(project_id),
                ..
            }
            | Self::RestrictToRegistry {
                target: Target::Project(project_id),
                ..
            }
            | Self::Delete {
                target: Target::Project(project_id),
                ..
            } => Some(project_id),
            _ => None,
        }
    }
}

fn invalid() -> ErrorObject {
    ErrorObject::invalid_params("Invalid secret or organization settings.")
}

impl Vault {
    fn entries(&mut self, target: Target) -> Result<&mut Secrets, ErrorObject> {
        match target {
            Target::Organization(name) => self.organizations.get_mut(&name).ok_or_else(invalid),
            Target::Project(id) => Ok(self.projects.entry(id).or_default()),
        }
    }

    fn apply(&mut self, change: Change) -> Result<(), ErrorObject> {
        match change {
            Change::Create { organization } => {
                if organization.trim().is_empty()
                    || organization.trim() != organization
                    || organization.len() > 80
                    || organization.chars().any(char::is_control)
                {
                    return Err(invalid());
                }
                if self.organizations.contains_key(&organization) {
                    return Err(ErrorObject::conflict("Organization already exists."));
                }
                self.organizations.insert(organization, Secrets::new());
            }
            Change::Remove { organization } => {
                if self.membership.values().any(|org| org == &organization)
                    || !self
                        .organizations
                        .get(&organization)
                        .is_some_and(Secrets::is_empty)
                {
                    return Err(ErrorObject::conflict(
                        "Remove projects and secrets from the organization first.",
                    ));
                }
                self.organizations.remove(&organization);
            }
            Change::Assign {
                project_id,
                organization,
            } => {
                if organization.is_empty() {
                    self.membership.remove(&project_id);
                } else if self.organizations.contains_key(&organization) {
                    self.membership.insert(project_id, organization);
                } else {
                    return Err(invalid());
                }
            }
            Change::Put {
                target,
                name,
                value,
            } => {
                if !valid_entry(&name, &value) {
                    return Err(invalid());
                }
                self.entries(target)?.insert(name, value);
            }
            Change::RestrictToRegistry { target, name } => {
                let entries = self.entries(target)?;
                let new = format!("docr:{name}");
                if !crate::config::nono::name(&name) || entries.contains_key(&new) {
                    return Err(invalid());
                }
                let value = entries.remove(&name).ok_or_else(invalid)?;
                entries.insert(new, value);
            }
            Change::Delete { target, name } => {
                self.entries(target)?.remove(&name).ok_or_else(invalid)?;
                self.projects.retain(|_, values| !values.is_empty());
            }
        }
        let mut random = [0; 32];
        getrandom::fill(&mut random)
            .map_err(|_| ErrorObject::internal("Cannot update the vault."))?;
        self.revision = crate::config::digest_hex(&random);
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    revision: String,
    change: Change,
}

pub(crate) const METHODS: [&str; 2] = ["secrets/get", "secrets/set"];

pub(crate) async fn handle(
    ctx: &Ctx<'_>,
    method: &str,
    params: Value,
) -> Result<Reply, ErrorObject> {
    if !ctx.conn.scopes.contains(&Scope::Admin) {
        return Err(ErrorObject::forbidden(Scope::Admin));
    }
    let allow_entry = ctx.conn.peer.allows_key_entry();
    let _guard = ctx.shared.config_edit.lock().await;
    let edit = if method == "secrets/set" {
        if !allow_entry {
            return Err(ErrorObject::invalid_state(
                "Use a local, SSH or TLS connection to manage secrets.",
            ));
        }
        let edit: Edit = serde_json::from_value(params).map_err(|_| invalid())?;
        if let Some(id) = edit.change.project() {
            crate::questions::require_workspace(id)?;
            let lookup = id.clone();
            if ctx
                .shared
                .db
                .rpc(move |s| async move { s.project(lookup).await })
                .await?
                .is_none()
            {
                return Err(ErrorObject::not_found(id.as_str()));
            }
        }
        Some(edit)
    } else {
        None
    };
    let dir = ctx.shared.config.config_dir.clone();
    tokio::task::spawn_blocking(move || {
        let fail = |e: Error| ErrorObject::invalid_state(e.to_string());
        let mut file = storage::File::open(Path::new(&dir)).map_err(fail)?;
        let save = edit.is_some();
        if let Some(edit) = edit {
            if edit.revision != file.vault.revision {
                return Err(ErrorObject::conflict(Error::Conflict.to_string()));
            }
            file.vault.apply(edit.change)?;
        }
        let result = file.vault.snapshot(allow_entry);
        if !crate::fit::fits_in_response(&result) {
            return Err(ErrorObject::invalid_state("Too many secrets to list."));
        }
        if save {
            file.save().map_err(fail)?;
        }
        Ok(Reply::Value(result))
    })
    .await
    .map_err(|_| ErrorObject::internal("Cannot open the vault."))?
}
