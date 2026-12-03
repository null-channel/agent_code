//! `probe`: start the agent, `initialize`, report, stop it.

use std::time::Duration;

use ac_protocol::driver::{DriverError, DriverProbeParams, ProbeReport};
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
) -> ProbeReport {
    let settings = match AcpSettings::from_map(&params.agent_settings) {
        Ok(s) => s,
        Err(e) => return not_started(e.message().to_owned()),
    };
    let cwd = std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "/".into());
    let launch = Launch { settings, cwd };
    let (io, agent) = match connector.connect(&launch) {
        Ok(c) => c,
        Err(DriverError::NotInstalled { message }) => return not_started(message),
        Err(e) => {
            return ProbeReport {
                installed: true,
                message: Some(e.message().to_owned()),
                ..ProbeReport::default()
            };
        }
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
            &crate::driver::initialize_request(),
            Some(timeout),
        )
        .await;
    conn.close();
    pump.abort();
    for t in &io_tasks.tasks {
        t.abort();
    }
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
            let tail = io_tasks.stderr_tail();
            let mut message = format!("the agent did not answer `initialize`: {e}");
            if !tail.is_empty() {
                message.push_str(&format!("; stderr: {tail}"));
            }
            ProbeReport {
                installed: true,
                message: Some(message),
                ..ProbeReport::default()
            }
        }
    }
}
