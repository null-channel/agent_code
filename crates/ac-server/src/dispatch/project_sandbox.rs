//! CONTRACT: admin-only, daemon-local project sandbox settings. Drivers are
//! pinned at startup, so the saved policy can differ from the running one.

use std::collections::BTreeSet;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;

use ac_protocol::model::Scope;
use ac_protocol::{ErrorObject, ProjectId};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use toml_edit::{DocumentMut, Item, Table};

use super::{Ctx, Reply};
use crate::config::nono::{self, Nono, Policy};
use crate::config::paths::CONFIG_FILE;

pub(super) const METHODS: [&str; 2] = ["project/sandbox/get", "project/sandbox/set"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Get {
    project_id: ProjectId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Set {
    project_id: ProjectId,
    revision: String,
    change: Change,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Change {
    Profile {
        name: String,
        vault_endpoints: Vec<String>,
    },
    Disable,
}

pub(super) async fn handle(
    ctx: &Ctx<'_>,
    method: &str,
    params: Value,
) -> Result<Reply, ErrorObject> {
    if !ctx.conn.scopes.contains(&Scope::Admin) {
        return Err(ErrorObject::forbidden(Scope::Admin));
    }
    let invalid = |_| ErrorObject::invalid_params("Invalid project sandbox settings.");
    let (id, edit) = if method == "project/sandbox/set" {
        let p: Set = serde_json::from_value(params).map_err(invalid)?;
        (p.project_id, Some((p.revision, p.change)))
    } else {
        let p: Get = serde_json::from_value(params).map_err(invalid)?;
        (p.project_id, None)
    };
    crate::questions::require_workspace(&id)?;
    let shared = ctx.shared;
    let _guard = shared.config_edit.lock().await;
    let lookup = id.clone();
    if shared
        .db
        .rpc(move |s| async move { s.project(lookup).await })
        .await?
        .is_none()
    {
        return Err(ErrorObject::not_found(id.as_str()));
    }
    let active = shared
        .projects
        .restricted
        .get(&id)
        .map(|r| r.policy.clone());
    let dir = shared.config.config_dir.clone();
    tokio::task::spawn_blocking(move || settings(Path::new(&dir), &id, active.as_ref(), edit))
        .await
        .map_err(|_| ErrorObject::internal("Cannot access sandbox settings."))?
        .map(Reply::Value)
}

pub(super) async fn check_removal(ctx: &Ctx<'_>, id: &ProjectId) -> Result<(), ErrorObject> {
    let dir = ctx.shared.config.config_dir.clone();
    let id = id.clone();
    tokio::task::spawn_blocking(move || {
        let path = Path::new(&dir).join(CONFIG_FILE);
        let (_, config) = read(&path.canonicalize().unwrap_or(path))?;
        if config.projects.contains_key(&id) {
            return Err(ErrorObject::conflict(
                "Disable the sandbox in Project settings before removing this checkout.",
            ));
        }
        crate::vault::check_removal(Path::new(&dir), &id)
    })
    .await
    .map_err(|_| ErrorObject::internal("Cannot check sandbox settings."))?
}

fn failure() -> ErrorObject {
    ErrorObject::invalid_state("Cannot edit sandbox settings. Check the server's config.toml.")
}

fn stale() -> ErrorObject {
    ErrorObject::conflict("Sandbox settings changed. Reload before saving.")
}

fn parse(path: &Path, text: &str) -> Result<Nono, ErrorObject> {
    let table = toml::from_str(text).map_err(|_| failure())?;
    nono::read(path, &table).map_err(|_| failure())
}

fn read(path: &Path) -> Result<(String, Nono), ErrorObject> {
    if !path.is_absolute() {
        return Err(failure());
    }
    let text = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => fs::read_to_string(path).map_err(|_| failure())?,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        _ => return Err(failure()),
    };
    let config = parse(path, &text)?;
    Ok((text, config))
}

fn revision(
    id: &ProjectId,
    active: Option<&Policy>,
    saved: Option<&Policy>,
) -> Result<String, ErrorObject> {
    let bytes = serde_json::to_vec(&(id, active, saved)).map_err(|_| failure())?;
    Ok(crate::config::digest_hex(&Sha256::digest(bytes).into()))
}

fn settings(
    dir: &Path,
    id: &ProjectId,
    active: Option<&Policy>,
    edit: Option<(String, Change)>,
) -> Result<Value, ErrorObject> {
    let path = dir.join(CONFIG_FILE);
    let (text, mut config) = read(&path)?;
    let nono_dir = dir.with_file_name("nono");
    let profiles = nono_dir.join("profiles");
    let mut names = BTreeSet::new();
    match fs::read_dir(&profiles) {
        Ok(entries) => {
            for entry in entries {
                let path = entry.map_err(|_| failure())?.path();
                if path.extension().is_some_and(|ext| ext == "json")
                    && let Some(name) = path.file_stem().and_then(|s| s.to_str())
                    && nono::name(name)
                    && path.is_file()
                {
                    names.insert(name.to_owned());
                }
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err(ErrorObject::invalid_state("Cannot list nono profiles.")),
    }
    let builtin = profiles.join("default.json").symlink_metadata().is_err()
        && profiles.join("default.jsonc").symlink_metadata().is_err();
    if builtin {
        names.insert("default".into());
    }
    let mut output = None;
    if let Some((expected, change)) = edit {
        if revision(id, active, config.projects.get(id))? != expected {
            return Err(stale());
        }
        if let Change::Profile { name, .. } = &change
            && !names.contains(name)
        {
            return Err(ErrorObject::invalid_param(
                "profile",
                "Choose an available, supported nono JSON profile.",
            ));
        }
        let updated = patch(&text, id, change)?;
        config = parse(&path, &updated).map_err(|_| ErrorObject::invalid_params(
            "Use service:METHOD:/path for each vault endpoint. Remove duplicate credential sources in config.toml."
        ))?;
        if let Some(policy) = config.projects.get(id) {
            crate::sandbox::check_profile(policy, &nono_dir)
                .map_err(|e| ErrorObject::invalid_param("profile", e.to_string()))?;
            let services = policy.vault_services().collect::<Vec<_>>();
            crate::vault::for_proxy(dir, id, &services)
                .map_err(|e| ErrorObject::invalid_state(e.to_string()))?;
        }
        output = Some(updated);
    }
    let saved = config.projects.get(id);
    let result = json!({
        "revision": revision(id, active, saved)?,
        "active": active.map(|p| &p.profile),
        "saved": saved.map(|p| &p.profile),
        "restart_required": active != saved,
        "profiles": names,
        "vault_endpoints": saved.map(|p| p.vault_endpoints.as_slice()).unwrap_or_default(),
        "builtin_default": builtin,
    });
    if !crate::fit::fits_in_response(&result) {
        return Err(ErrorObject::invalid_state(
            "Too many nono profiles to list.",
        ));
    }
    if let Some(output) = output {
        fs::create_dir_all(dir).map_err(|_| failure())?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| failure())?;
        tmp.write_all(output.as_bytes())
            .and_then(|()| tmp.as_file().sync_all())
            .map_err(|_| failure())?;
        if read(&path)?.0 != text {
            return Err(stale());
        }
        tmp.persist(path).map_err(|_| failure())?;
    }
    Ok(result)
}

// Leave all agent allowlists, credentials and route limits intact on profile changes.
fn patch(text: &str, id: &ProjectId, change: Change) -> Result<String, ErrorObject> {
    let mut doc: DocumentMut = text.parse().map_err(|_| failure())?;
    let mut table = doc.as_table_mut();
    for key in ["nono", "projects"] {
        table = table
            .entry(key)
            .or_insert_with(|| {
                let mut t = Table::new();
                t.set_implicit(true);
                Item::Table(t)
            })
            .as_table_mut()
            .ok_or_else(failure)?;
    }
    match change {
        Change::Profile {
            name,
            vault_endpoints,
        } => {
            let project = table
                .entry(id.as_str())
                .or_insert_with(|| Item::Table(Table::new()));
            let fields = project.as_table_like_mut().ok_or_else(failure)?;
            fields.insert("profile", toml_edit::value(name));
            if vault_endpoints.is_empty() {
                fields.remove("vault_endpoints");
            } else {
                let endpoints: toml_edit::Array = vault_endpoints.into_iter().collect();
                fields.insert("vault_endpoints", toml_edit::value(endpoints));
            }
        }
        Change::Disable => {
            table.remove(id.as_str()).ok_or_else(stale)?;
        }
    }
    Ok(doc.to_string())
}
