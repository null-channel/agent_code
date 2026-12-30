//! CONTRACT: local, admin-only extensions until workflow methods are in ac-protocol.
//! Separate from the session feed so no hook commands appear in ordinary subscriptions.
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::sync::{Arc, PoisonError};

use ac_protocol::model::{Scope, SessionStatus, SessionSummary};
use ac_protocol::{ErrorObject, SessionId};
use serde::Deserialize;
use serde_json::{Value, json};
use toml_edit::DocumentMut;

use super::{Active, Job, applies};
use crate::config::{Workflows, paths::CONFIG_FILE, workflows};
use crate::dispatch::{Ctx, Reply, via_actor};
use crate::server::Shared;

pub(crate) const METHODS: [&str; 4] = [
    "workflow/activity",
    "workflow/get",
    "workflow/set",
    "workflow/run",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Set {
    revision: String,
    workflows: Workflows,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Run {
    session_id: SessionId,
    revision: String,
    index: usize,
    ticket: u64,
    // Required even for the default message, so older clients never push
    // without showing the Git confirmation dialog.
    commit_message: Option<String>,
    // Older clients cannot display the deployment targets for review.
    #[serde(default)]
    confirm_deployment: bool,
}

fn revision(shared: &Shared, active: &Active) -> String {
    format!(
        "{}:{}:{}",
        shared.config.identity.id, shared.started_at, active.version
    )
}

fn snapshot(shared: &Shared, session_id: Option<&SessionId>) -> Result<Value, ErrorObject> {
    let state = shared.feed.hooks.state();
    let result = json!({
        "revision": revision(shared, &state),
        "session_id": session_id,
        "supports_deployments": crate::sandbox::deployment_supported(),
        "supports_commit_push_archive": shared.services.workspace.capabilities().push,
        "workflows": state.settings(),
        "runs": state.workers.iter().map(|w| json!({"ticket": w.runs, "status": w.status(session_id)})).collect::<Vec<_>>(),
    });
    if !crate::fit::fits_in_response(&result) {
        return Err(ErrorObject::invalid_state(
            "workflows are too large for the editor",
        ));
    }
    Ok(result)
}

pub(crate) async fn handle(
    ctx: &Ctx<'_>,
    method: &str,
    params: Value,
) -> Result<Reply, ErrorObject> {
    let shared = ctx.shared;
    let scopes = &ctx.conn.scopes;
    if !scopes.contains(&Scope::Admin) {
        return Err(ErrorObject::forbidden(Scope::Admin));
    }
    let hooks = &shared.feed.hooks;
    match method {
        "workflow/activity" => {
            let mut sessions = std::collections::BTreeMap::new();
            for worker in &hooks.state().workers {
                worker.activity(&mut sessions);
            }
            Ok(Reply::Value(json!({ "sessions": sessions })))
        }
        "workflow/get" => {
            let sid: Option<SessionId> = params
                .get("session_id")
                .cloned()
                .map(serde_json::from_value)
                .transpose()
                .map_err(|_| ErrorObject::invalid_params("invalid session_id"))?;
            snapshot(shared, sid.as_ref()).map(Reply::Value)
        }
        "workflow/set" => {
            let Set {
                revision: expected,
                workflows,
            } = serde_json::from_value(params)
                .map_err(|_| ErrorObject::invalid_params("invalid workflow settings"))?;
            workflows::validate(&workflows).map_err(ErrorObject::invalid_params)?;
            if workflows.hooks.len() > 256
                || serde_json::to_vec(&workflows).map_or(true, |v| v.len() > 512 * 1024)
            {
                return Err(ErrorObject::invalid_params(
                    "limit workflows to 256 hooks and 512 KiB",
                ));
            }
            let _guard = shared.config_edit.lock().await;
            let old = {
                let state = hooks.state();
                if revision(shared, &state) != expected {
                    return Err(stale());
                }
                state.settings()
            };
            if old != workflows {
                let dir = shared.config.config_dir.clone();
                let settings = tokio::task::spawn_blocking(move || {
                    save(Path::new(&dir), &old, &workflows)?;
                    Ok::<_, ErrorObject>(workflows)
                })
                .await
                .map_err(|_| ErrorObject::internal("saving workflows failed"))??;
                hooks.configure(shared, &settings);
            }
            snapshot(shared, None).map(Reply::Value)
        }
        "workflow/run" => {
            if !scopes.contains(&Scope::Operate) {
                return Err(ErrorObject::forbidden(Scope::Operate));
            }
            let run: Run = serde_json::from_value(params)
                .map_err(|_| ErrorObject::invalid_params("invalid workflow run"))?;
            let session = crate::hub::call(shared, &run.session_id, |reply| {
                crate::actor::Command::GetSession { reply }
            })
            .await?;
            if matches!(
                session.status,
                SessionStatus::Running | SessionStatus::Waiting
            ) {
                return Err(ErrorObject::conflict("wait for the turn to finish"));
            }
            let summary = SessionSummary::from(&session);
            let (status, message) = {
                let mut state = hooks.state();
                if revision(shared, &state) != run.revision {
                    return Err(stale());
                }
                let worker = state.workers.get(run.index).ok_or_else(stale)?;
                if !worker.hook.manual()
                    || worker.hook.disabled
                    || !applies(&worker.hook, Some(&summary))
                {
                    return Err(ErrorObject::invalid_state(
                        "workflow unavailable for this session",
                    ));
                }
                // A reconnect may resend this request. A ticket can enqueue at most once.
                if run.ticket != worker.runs {
                    return Err(ErrorObject::conflict(
                        "workflow already requested, refresh its status",
                    ));
                }
                if worker.hook.deployment.is_some() != run.confirm_deployment
                    || (run.confirm_deployment && !ctx.conn.peer.allows_key_entry())
                {
                    return Err(ErrorObject::invalid_params(
                        "review and confirm deployment targets over a secure connection",
                    ));
                }
                if worker.hook.commit_push_archive != run.commit_message.is_some() {
                    return Err(ErrorObject::invalid_params(
                        "commit_message must be supplied only for commit_push_archive",
                    ));
                }
                if worker.busy(&session.id)
                    || (worker.hook.exclusive()
                        && state
                            .workers
                            .iter()
                            .any(|w| w.hook.exclusive() && w.busy(&session.id)))
                {
                    return Err(ErrorObject::conflict(
                        "workflow already running for this session",
                    ));
                }
                let worker = &mut state.workers[run.index];
                if let Some(message) = run.commit_message {
                    (worker.start_push(&session.id)?, message)
                } else {
                    let input = format!(
                        "{}\n",
                        json!({"type":"manual","session_id":session.id,"ts":shared.now()})
                    )
                    .into_bytes();
                    let permit = hooks
                        .budget
                        .clone()
                        .try_acquire_many_owned(input.len() as u32)
                        .map_err(|_| ErrorObject::conflict("workflow queue full"))?;
                    worker.enqueue(Arc::new(Job {
                        name: "manual".into(),
                        input,
                        session: Some(summary),
                        seq: session.last_seq,
                        _bytes: permit,
                    }))?;
                    worker.runs += 1;
                    return Ok(Reply::Value(json!({})));
                }
            };
            // Use the same actor and response ordering as workspace/push.
            // A queued acknowledgement cannot tell the caller whether Git succeeded.
            let result = via_actor(ctx, &session.id, |reply| {
                crate::actor::Command::FinishWorkflow {
                    seq: session.last_seq,
                    message,
                    reply,
                }
            })
            .await;
            status
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .finish(
                    Some(&session.id),
                    match &result {
                        Err(e) | Ok(Reply::Pushed(Err(e))) => format!("Failed · {}", e.message),
                        _ => "Succeeded".into(),
                    },
                );
            result
        }
        _ => Err(ErrorObject::invalid_params("unknown workflow method")),
    }
}

fn stale() -> ErrorObject {
    ErrorObject::conflict("workflows changed, reload before trying again")
}

fn read(path: &Path) -> Result<String, ErrorObject> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => fs::read_to_string(path)
            .map_err(|_| ErrorObject::invalid_state("cannot read config.toml")),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
        _ => Err(ErrorObject::invalid_state(
            "config.toml must be a regular file to edit workflows",
        )),
    }
}

fn save(dir: &Path, old: &Workflows, settings: &Workflows) -> Result<(), ErrorObject> {
    if !dir.is_absolute() {
        return Err(ErrorObject::invalid_state(
            "no server configuration directory",
        ));
    }
    let path = dir.join(CONFIG_FILE);
    let text = read(&path)?;
    let config: toml::Table = toml::from_str(&text).map_err(|_| stale())?;
    if &workflows::read(&path, &config).map_err(|_| stale())? != old {
        return Err(ErrorObject::conflict(
            "workflows changed in config.toml, restart the server before editing",
        ));
    }
    let invalid = || ErrorObject::invalid_params("cannot represent these workflows in config.toml");
    let mut doc: DocumentMut = text.parse().map_err(|_| invalid())?;
    let encoded = toml::to_string(&std::collections::BTreeMap::from([("workflows", settings)]))
        .map_err(|_| invalid())?;
    let mut replacement: DocumentMut = encoded.parse().map_err(|_| invalid())?;
    doc["workflows"] = replacement.remove("workflows").ok_or_else(invalid)?;
    let output = doc.to_string();
    let check: toml::Table = toml::from_str(&output).map_err(|_| invalid())?;
    if &workflows::read(&path, &check).map_err(|_| invalid())? != settings {
        return Err(invalid());
    }
    let failure = || ErrorObject::invalid_state("cannot save workflows in config.toml");
    fs::create_dir_all(dir).map_err(|_| failure())?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| failure())?;
    tmp.write_all(output.as_bytes())
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(|_| failure())?;
    if read(&path)? != text {
        return Err(stale());
    }
    tmp.persist(path).map_err(|_| failure())?;
    Ok(())
}
