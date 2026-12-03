//! A probe against an app-server that never answers gives up after the
//! probe's own timeout, not the (much longer) request timeout.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ac_driver_api::Driver;
use ac_driver_codex::probe::PROBE_TIMEOUT;
use ac_driver_codex::{CodexDriver, LaunchError, LaunchSpec, Launcher, Pipes};
use ac_protocol::driver::DriverProbeParams;
use async_trait::async_trait;
use serde_json::Map;

/// An app-server that reads nothing and says nothing. Records when its
/// guard is dropped.
struct Silent {
    stopped: Arc<AtomicBool>,
}

struct Guard {
    _ends: (tokio::io::DuplexStream, tokio::io::DuplexStream),
    stopped: Arc<AtomicBool>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

#[async_trait]
impl Launcher for Silent {
    async fn launch(&self, _spec: &LaunchSpec) -> Result<Pipes, LaunchError> {
        let (stdin, stdin_end) = tokio::io::duplex(1 << 16);
        let (stdout, stdout_end) = tokio::io::duplex(1 << 16);
        Ok(Pipes {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            guard: Box::new(Guard {
                _ends: (stdin_end, stdout_end),
                stopped: self.stopped.clone(),
            }),
        })
    }
}

#[tokio::test(start_paused = true)]
async fn a_silent_app_server_fails_the_probe_after_the_probe_timeout() {
    let stopped = Arc::new(AtomicBool::new(false));
    let driver = CodexDriver::with_launcher(Arc::new(Silent {
        stopped: stopped.clone(),
    }));
    // The request timeout is far longer than the probe's.
    let mut settings = Map::new();
    settings.insert("request_timeout_secs".into(), 3600.into());
    let started = tokio::time::Instant::now();
    let report = driver
        .probe(&DriverProbeParams {
            agent_id: "codex".into(),
            agent_settings: settings,
            cwd: None,
        })
        .await;
    let took = started.elapsed();
    assert!(took <= PROBE_TIMEOUT, "the probe took {took:?}");
    assert!(report.installed);
    assert!(report.message.is_some(), "{report:?}");
    assert!(
        stopped.load(Ordering::SeqCst),
        "the app-server was not stopped"
    );
}
