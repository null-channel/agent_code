#[path = "../common/mod.rs"]
mod common;

mod durable;
mod housekeeping;
mod interrupt;
mod lifecycle;
mod move_session;
mod questions;
mod recovery;
mod request_status;
mod revert;

/// Local, repeatable contention workload. Run alone to isolate its counters.
#[cfg(server_profiling)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "profiling workload, see PROFILING.md"]
async fn profile_sessions() {
    use ac_protocol::model::TurnStatus;
    use ac_server::testing::{MOCK_AGENT, TestServer};

    let server = TestServer::start().await.unwrap();
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let server = server.clone();
        tasks.spawn(async move {
            let mut client = server.client().await.unwrap();
            let session = common::create(&server, &mut client, MOCK_AGENT).await;
            common::subscribe(&mut client, &session.id, None).await;
            for _ in 0..10 {
                let events = common::run_turn(&mut client, &session.id, "script: long").await;
                assert_eq!(
                    common::turn_completed(&events).status,
                    TurnStatus::Completed
                );
            }
        });
    }
    tasks.join_all().await;
    server.server.shutdown().await;
}
