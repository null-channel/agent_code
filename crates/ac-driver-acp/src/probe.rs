//! `probe`: start the agent, `initialize`, report, stop it.

use std::time::Duration;

use ac_protocol::driver::{DriverProbeParams, ProbeReport};
use ac_protocol::jsonrpc::Message;
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema as acp;

use crate::connect::{AgentConnector, Launch};
use crate::rpc::{self, Incoming, Waiter};
use crate::settings::AcpSettings;

/// The longest a probe waits for `initialize`.
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

fn not_started(message: String) -> ProbeReport {
    ProbeReport {
        installed: false,
        message: Some(message),
        ..ProbeReport::default()
    }
}

pub(crate) async fn probe(
    connector: &dyn AgentConnector,
    params: &DriverProbeParams,
    host_services: bool,
) -> ProbeReport {
    let settings = match AcpSettings::from_map(&params.agent_settings) {
        Ok(s) => s,
        Err(e) => return not_started(e.message().to_owned()),
    };
    // The directory the server names (a project's root), else our own.
    let cwd = match &params.cwd {
        Some(cwd) => cwd.clone(),
        None => std::env::current_dir()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "/".into()),
    };
    let launch = Launch { settings, cwd };
    // A program that could not be found or started is not installed; one
    // that started and then failed is reported below as failing: installed,
    // with the reason, and nothing learned from it.
    let (io, agent) = match connector.connect(&launch) {
        Ok(c) => c,
        Err(e) => return not_started(e.message().to_owned()),
    };
    let (conn, mut rx, io_tasks) = rpc::start(io);
    // A small pump: deliver responses, refuse requests, ignore the rest.
    let pump_conn = conn.clone();
    let pump = tokio::spawn(async move {
        while let Some(Incoming::Message(m)) = rx.recv().await {
            match m {
                Message::Response(r) => {
                    if let Some(Waiter::Call(tx)) = pump_conn.take_waiter(&r.id) {
                        let _ = tx.send(r.outcome);
                    }
                }
                Message::Request(r) => pump_conn.respond(
                    r.id,
                    Err(ac_protocol::error::ErrorObject::method_not_found(&r.method)),
                ),
                Message::Notification(_) => {}
            }
        }
        pump_conn.close();
    });
    let timeout = PROBE_TIMEOUT.min(launch.settings.startup_timeout);
    let result: Result<acp::InitializeResponse, _> = conn
        .request_typed(
            "initialize",
            &crate::driver::initialize_request(host_services),
            Some(timeout),
        )
        .await;
    conn.close();
    pump.abort();
    for t in &io_tasks.tasks {
        t.abort();
    }
    // How it ended, when it already had (read before stopping it).
    let exited = agent.exit_status();
    agent.kill();
    match result {
        Ok(init) if init.protocol_version == ProtocolVersion::V1 => {
            let caps = crate::driver::init_caps(&init, &launch.settings);
            let needs_auth = !init.auth_methods.is_empty();
            ProbeReport {
                installed: true,
                version: init.agent_info.as_ref().map(|i| i.version.clone()),
                // ACP tells whether sign-in is possible, not whether it is
                // needed, until a session is opened.
                authenticated: None,
                billing: None,
                message: needs_auth
                    .then(|| "the agent may ask you to sign in when a session starts".to_owned()),
                models: Vec::new(),
                config: Vec::new(),
                capabilities: Some(caps),
            }
        }
        Ok(init) => ProbeReport {
            installed: true,
            message: Some(format!(
                "the agent speaks ACP version {}; this driver speaks version 1",
                init.protocol_version
            )),
            ..ProbeReport::default()
        },
        Err(e) => {
            let mut message = format!("the agent did not answer `initialize`: {e}");
            if let Some(status) = exited {
                message.push_str(&format!(" (it exited: {status})"));
            }
            message.push_str(&crate::shown::stderr_suffix(&io_tasks.stderr_tail()));
            ProbeReport {
                installed: true,
                message: Some(message),
                ..ProbeReport::default()
            }
        }
    }
}
