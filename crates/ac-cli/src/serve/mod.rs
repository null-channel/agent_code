//! `agentcode serve`: load configuration, open the store, assemble the
//! drivers, start the server, listen, and shut down cleanly on SIGINT or
//! SIGTERM.

pub mod built;
pub mod listen;
pub(crate) mod native_worker;
pub(crate) mod nono;
pub mod project_native;
pub mod registry;
pub mod title_prices;
mod web;

use std::path::Path;
use std::sync::Arc;

use ac_llm::Catalog;
use ac_net::{OriginPolicy, TlsServerConfig, UnixListener, WsListener, WsServerConfig};
use ac_protocol::methods::{TransportInfo, TransportKind};
use ac_server::config::{LoadedConfig, load};
use ac_server::launch::ServerSetup;
use ac_server::services::usage::LocalZone;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::watch;

use crate::cli::ServeArgs;
use crate::error::{CliError, CliResult};
use crate::paths::{Dirs, catalog_file, ensure_private_dir, private_database, write_private_file};

/// Registers the mock driver when set to `1` or `true`.
pub const MOCK_ENV: &str = "AGENTCODE_MOCK_DRIVER";

/// Runs the server until a signal stops it. Synchronous: configuration and
/// the local time zone are read before the async runtime starts.
pub fn run(args: ServeArgs, dirs: Dirs) -> CliResult {
    if args.detached {
        // Leave the starting bridge's session and process group, so its
        // terminal or editor going away does not take the server along.
        if let Err(e) = nix::unistd::setsid() {
            tracing::debug!(error = %e, "setsid failed; already a group leader");
        }
    }
    let config = load(dirs.config_paths()).map_err(|e| CliError::new(e.to_string()))?;
    let zone = config.server.usage_time_zone.resolve();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| CliError::new(format!("cannot start the runtime: {e}")))?;
    let result = rt.block_on(serve(args, dirs, config, zone));
    // Driver processes and connections were stopped; do not wait for
    // stragglers such as a blocking stdin read.
    rt.shutdown_timeout(std::time::Duration::from_secs(2));
    result
}

fn mock_requested(args: &ServeArgs) -> bool {
    args.mock
        || std::env::var(MOCK_ENV)
            .map(|v| matches!(v.trim(), "1" | "true" | "yes"))
            .unwrap_or(false)
}

fn catalog(data_dir: &Path) -> CliResult<Catalog> {
    let overlay = catalog_file(data_dir);
    let overlay = overlay.is_file().then_some(overlay);
    match Catalog::load_with_overlay(overlay.as_deref()) {
        Ok(c) => Ok(c),
        Err(e) => {
            tracing::warn!(error = %e, "the downloaded model catalog did not load; using the bundled one");
            Catalog::bundled()
                .map_err(|e| CliError::new(format!("the bundled model catalog did not load: {e}")))
        }
    }
}

async fn serve(args: ServeArgs, dirs: Dirs, config: LoadedConfig, zone: LocalZone) -> CliResult {
    let data_dir = config.paths.data_dir.clone();
    // Sessions, transcripts and pairing-code hashes live here: private to
    // the user, even when the directory already existed with a looser mode.
    match ensure_private_dir(&data_dir) {
        Ok(None) => {}
        Ok(Some(mode)) => tracing::warn!(
            "the data directory {} could be read by other users (mode {mode:o}); it is now 700",
            data_dir.display()
        ),
        Err(e) => {
            return Err(CliError::new(format!(
                "cannot make the data directory {} private (mode 700): {e}",
                data_dir.display()
            )));
        }
    }

    // Bind first: a second server stops here, before touching anything.
    let unix = UnixListener::bind(&dirs.socket).map_err(|e| CliError::new(e.to_string()))?;
    let mut transports = vec![TransportInfo {
        kind: TransportKind::Unix,
        address: dirs.socket.to_string_lossy().into_owned(),
        tls: false,
    }];
    let ws = match args.listen {
        Some(addr) => {
            let mut c = WsServerConfig::new(addr);
            c.allow_plaintext = args.allow_plaintext;
            c.origins = OriginPolicy::new().with_extra(&args.allow_origin);
            if let (Some(cert), Some(key)) = (&args.tls_cert, &args.tls_key) {
                c.tls = Some(
                    TlsServerConfig::from_pem_files(cert, key)
                        .map_err(|e| CliError::new(format!("TLS: {e}")))?,
                );
            }
            c.fallback = args.web.clone().map(web::router);
            let l = WsListener::bind(c)
                .await
                .map_err(|e| CliError::new(e.to_string()))?;
            transports.push(TransportInfo {
                kind: TransportKind::Websocket,
                address: l.local_addr().to_string(),
                tls: l.is_tls(),
            });
            Some(l)
        }
        None => None,
    };

    let db = data_dir.join("agentcode.db");
    let private_db = |db: &Path| {
        private_database(db)
            .map_err(|e| CliError::new(format!("cannot make {} private: {e}", db.display())))
    };
    private_db(&db)?;
    let store = ac_store::Store::open(&db)
        .await
        .map_err(|e| CliError::new(format!("cannot open the database: {e}")))?;
    // The WAL and shared-memory files now exist; make sure none was left
    // readable by an older version.
    private_db(&db)?;
    let catalog = catalog(&data_dir)?;
    let drivers = registry::assemble(
        &config,
        &catalog,
        &data_dir.join("native"),
        mock_requested(&args),
    )?;
    for w in &drivers.warnings {
        tracing::warn!("{w}");
    }
    if !drivers.claude.found {
        tracing::info!(
            looked_for = %drivers.claude.main.display(),
            "the Claude driver was not found; `agentcode doctor` says how to build it"
        );
    }
    let mut setup = ServerSetup::new(config, store, drivers.registry, zone);
    setup.subagent_history.insert(
        ac_driver_codex::CODEX_KIND.into(),
        ac_driver_codex::subagent_history::read,
    );
    setup.nono_drivers = drivers.nono_drivers;
    setup.transports = transports;
    setup.catalog = Some(Arc::new(catalog));
    setup.rule_enforcing = drivers.rule_enforcing;
    setup.question_drivers = drivers.question_drivers;
    setup.default_agents = drivers.default_agents;
    setup.local_models = Some(drivers.project_drivers.clone());
    setup.project_drivers = Some(drivers.project_drivers.clone());
    // Accept connections at once; interrupted sessions are repaired in the
    // background and wait until they are.
    setup.background_repair = true;
    setup.built_at = crate::build_time::built_at();
    let started = setup
        .start()
        .await
        .map_err(|e| CliError::new(format!("the server did not start: {e}")))?;
    for p in &started.problems {
        tracing::warn!("{p}");
    }
    let server = started.server;

    let pid_file = dirs.pid_file();
    if let Err(e) = write_private_file(&pid_file, format!("{}\n", std::process::id()).as_bytes()) {
        tracing::warn!(error = %e, "cannot write {}", pid_file.display());
    }
    if !args.no_probe {
        let s = server.clone();
        tokio::spawn(async move { s.probe_agents().await });
    }

    let (stop_tx, stop_rx) = watch::channel(false);
    let mut loops = vec![tokio::spawn(listen::unix_loop(
        unix,
        server.clone(),
        stop_rx.clone(),
    ))];
    if let Some(l) = ws {
        tracing::info!(address = %l.local_addr(), tls = l.is_tls(), "listening for WebSocket connections");
        loops.push(tokio::spawn(listen::ws_loop(l, server.clone(), stop_rx)));
    }
    tracing::info!(socket = %dirs.socket.display(), "agentcode server ready");

    wait_for_signal().await?;
    tracing::info!("stopping");
    let _ = stop_tx.send(true);
    for l in loops {
        let _ = l.await;
    }
    server.shutdown().await;
    for h in &drivers.hosts {
        h.shutdown().await;
    }
    if std::fs::read_to_string(&pid_file).is_ok_and(|s| s.trim() == std::process::id().to_string())
    {
        let _ = std::fs::remove_file(&pid_file);
    }
    tracing::info!("stopped");
    Ok(())
}

async fn wait_for_signal() -> CliResult {
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    tokio::select! {
        _ = term.recv() => {}
        _ = int.recv() => {}
    }
    Ok(())
}

#[cfg(test)]
mod local_models_tests;
