//! The client side of ACP: `fs/read_text_file`, `fs/write_text_file` and
//! `terminal/*`, served through the session's [`ac_driver_api::DriverHost`].
//!
//! Each call runs in its own task (`terminal/wait_for_exit` may take
//! minutes) and answers when the host does. Host errors become JSON-RPC
//! errors: a missing file or terminal is ACP's `resource_not_found`
//! (-32002), a path outside the workspace `invalid_params`, anything else
//! `internal_error`.

use std::collections::BTreeMap;
use std::sync::Arc;

use ac_driver_api::{HostError, TerminalId, TerminalSpec};
use ac_protocol::error::{ErrorCode, ErrorObject};
use ac_protocol::jsonrpc::RpcRequest;
use agent_client_protocol::v1::schema as acp;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::convert::TermInfo;
use crate::state::Inner;
use crate::tools;

/// ACP's `resource_not_found` error code.
const RESOURCE_NOT_FOUND: i64 = -32002;

/// True for the methods this module serves.
pub(crate) fn serves(method: &str) -> bool {
    matches!(
        method,
        "fs/read_text_file"
            | "fs/write_text_file"
            | "terminal/create"
            | "terminal/output"
            | "terminal/wait_for_exit"
            | "terminal/kill"
            | "terminal/release"
    )
}

fn host_error(e: HostError) -> ErrorObject {
    match e {
        HostError::NotFound { .. } | HostError::UnknownTerminal { .. } => {
            ErrorObject::new(ErrorCode(RESOURCE_NOT_FOUND), e.to_string())
        }
        HostError::OutsideWorkspace { .. } => ErrorObject::invalid_params(e.to_string()),
        HostError::Refused { .. } | HostError::Io { .. } => ErrorObject::internal(e.to_string()),
    }
}

fn parse<T: DeserializeOwned>(params: Option<Value>) -> Result<T, ErrorObject> {
    serde_json::from_value(params.unwrap_or(Value::Null))
        .map_err(|e| ErrorObject::invalid_params(e.to_string()))
}

fn ok<T: Serialize>(v: T) -> Result<Value, ErrorObject> {
    serde_json::to_value(v).map_err(|e| ErrorObject::internal(e.to_string()))
}

fn check_session(inner: &Inner, sid: &acp::SessionId) -> Result<(), ErrorObject> {
    let ours = inner.session_id();
    if sid.to_string() == ours {
        Ok(())
    } else {
        Err(ErrorObject::invalid_params(format!(
            "unknown session `{sid}`"
        )))
    }
}

/// Serves one request in a task of its own.
pub(crate) fn serve(inner: &Arc<Inner>, req: RpcRequest) {
    let task_inner = inner.clone();
    let task = tokio::spawn(async move {
        let result = handle(&task_inner, &req.method, req.params).await;
        task_inner.conn.respond(req.id, result);
    });
    inner.add_task(task);
}

/// The command line as shown: the program and its arguments, quoted when
/// they hold spaces.
fn command_line(command: &str, args: &[String]) -> String {
    std::iter::once(command)
        .chain(args.iter().map(String::as_str))
        .map(|a| {
            if a.is_empty() || a.contains(char::is_whitespace) {
                format!("'{}'", a.replace('\'', "'\\''"))
            } else {
                a.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

async fn handle(
    inner: &Arc<Inner>,
    method: &str,
    params: Option<Value>,
) -> Result<Value, ErrorObject> {
    let host = &inner.host;
    match method {
        "fs/read_text_file" => {
            let r: acp::ReadTextFileRequest = parse(params)?;
            check_session(inner, &r.session_id)?;
            let content = host
                .read_text_file(&r.path.to_string_lossy(), r.line, r.limit)
                .await
                .map_err(host_error)?;
            ok(acp::ReadTextFileResponse::new(content))
        }
        "fs/write_text_file" => {
            let r: acp::WriteTextFileRequest = parse(params)?;
            check_session(inner, &r.session_id)?;
            host.write_text_file(&r.path.to_string_lossy(), &r.content)
                .await
                .map_err(host_error)?;
            ok(acp::WriteTextFileResponse::new())
        }
        "terminal/create" => {
            let r: acp::CreateTerminalRequest = parse(params)?;
            check_session(inner, &r.session_id)?;
            let env: BTreeMap<String, String> = r
                .env
                .iter()
                .map(|e| (e.name.clone(), e.value.clone()))
                .collect();
            let cwd = r.cwd.as_ref().map(|c| c.to_string_lossy().into_owned());
            let spec = TerminalSpec {
                command: r.command.clone(),
                args: r.args.clone(),
                env,
                cwd: cwd.clone(),
                output_byte_limit: r.output_byte_limit,
            };
            let id = host.create_terminal(spec).await.map_err(host_error)?;
            inner.st().terminals.insert(
                id.0.clone(),
                TermInfo {
                    command: command_line(&r.command, &r.args),
                    cwd,
                    ..TermInfo::default()
                },
            );
            ok(acp::CreateTerminalResponse::new(id.0))
        }
        "terminal/output" => {
            let r: acp::TerminalOutputRequest = parse(params)?;
            check_session(inner, &r.session_id)?;
            let id = r.terminal_id.to_string();
            let out = host
                .terminal_output(&TerminalId(id.clone()))
                .await
                .map_err(host_error)?;
            tools::apply_output(inner, &id, out.clone()).await;
            let mut resp = acp::TerminalOutputResponse::new(out.output, out.truncated);
            if let Some(exit) = out.exit {
                resp = resp.exit_status(exit_status(exit));
            }
            ok(resp)
        }
        "terminal/wait_for_exit" => {
            let r: acp::WaitForTerminalExitRequest = parse(params)?;
            check_session(inner, &r.session_id)?;
            let id = TerminalId(r.terminal_id.to_string());
            let exit = host.wait_for_terminal_exit(&id).await.map_err(host_error)?;
            if let Ok(out) = host.terminal_output(&id).await {
                tools::apply_output(inner, &id.0, out).await;
            }
            ok(acp::WaitForTerminalExitResponse::new(exit_status(exit)))
        }
        "terminal/kill" => {
            let r: acp::KillTerminalRequest = parse(params)?;
            check_session(inner, &r.session_id)?;
            host.kill_terminal(&TerminalId(r.terminal_id.to_string()))
                .await
                .map_err(host_error)?;
            ok(acp::KillTerminalResponse::new())
        }
        "terminal/release" => {
            let r: acp::ReleaseTerminalRequest = parse(params)?;
            check_session(inner, &r.session_id)?;
            let id = TerminalId(r.terminal_id.to_string());
            release(inner, &id).await.map_err(host_error)?;
            ok(acp::ReleaseTerminalResponse::new())
        }
        other => Err(ErrorObject::method_not_found(other)),
    }
}

fn exit_status(exit: ac_driver_api::TerminalExit) -> acp::TerminalExitStatus {
    acp::TerminalExitStatus::new()
        .exit_code(exit.exit_code.and_then(|c| u32::try_from(c).ok()))
        .signal(exit.signal)
}

/// Releases a terminal, keeping its final output for the tool call that
/// shows it.
pub(crate) async fn release(inner: &Inner, id: &TerminalId) -> Result<(), HostError> {
    if let Ok(out) = inner.host.terminal_output(id).await {
        tools::apply_output(inner, &id.0, out).await;
    }
    let r = inner.host.release_terminal(id).await;
    if let Some(info) = inner.st().terminals.get_mut(&id.0) {
        info.released = true;
    }
    r
}

/// Releases every terminal the agent left behind (on close or crash).
pub(crate) async fn release_all(inner: &Inner) {
    let ids: Vec<String> = inner
        .st()
        .terminals
        .iter()
        .filter(|(_, t)| !t.released)
        .map(|(id, _)| id.clone())
        .collect();
    for id in ids {
        let id = TerminalId(id);
        let _ = inner.host.release_terminal(&id).await;
        if let Some(info) = inner.st().terminals.get_mut(&id.0) {
            info.released = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_lines_quote_arguments_with_spaces() {
        assert_eq!(command_line("ls", &["-la".into()]), "ls -la");
        assert_eq!(
            command_line("echo", &["a b".into(), "it's".into()]),
            "echo 'a b' it's"
        );
    }
}
