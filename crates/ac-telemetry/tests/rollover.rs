//! Day rollover under Tokio's paused clock.
//!
//! These use an in-memory transport: under a paused clock Tokio advances
//! time whenever the runtime waits on real I/O, which would fire the HTTP
//! client's timeout spuriously. The HTTP path is covered in `sending.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use ac_protocol::DriverKind;
use ac_store::Store;
use ac_telemetry::{Counter, EnvOverride, SendOutcome, Telemetry, TokioClock};
use common::{RecordingTransport, config};
use time::OffsetDateTime;
use time::macros::{date, datetime};
use url::Url;

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3600);

async fn paused_telemetry(
    start: OffsetDateTime,
    transport: RecordingTransport,
) -> (Telemetry, Store) {
    let store = Store::open_in_memory().await.unwrap();
    let url = Url::parse("https://telemetry.invalid/report").unwrap();
    let t = Telemetry::open_with(
        store.clone(),
        config(Some(&url)),
        EnvOverride::NONE,
        Arc::new(TokioClock::starting_at(start)),
        Arc::new(transport),
    )
    .await
    .unwrap();
    (t, store)
}

/// Lets virtual time pass in small steps, so the background loop's store
/// calls never see the clock jump by more than a minute at once.
async fn pass(d: Duration) {
    let steps = d.as_secs() / 60;
    for _ in 0..steps {
        tokio::time::sleep(MINUTE).await;
    }
}

#[tokio::test(start_paused = true)]
async fn tick_rolls_over_at_utc_midnight() {
    let transport = RecordingTransport::new(false);
    let (t, _store) = paused_telemetry(datetime!(2026-11-29 23:00 UTC), transport.clone()).await;
    t.set(true).await.unwrap();
    t.increment(Counter::session_started(&DriverKind::from("native")))
        .await;

    tokio::time::advance(59 * MINUTE).await; // 23:59
    assert_eq!(t.tick().await.unwrap(), SendOutcome::NotDue);
    tokio::time::advance(2 * MINUTE).await; // 00:01 on the 30th
    let outcome = t.tick().await.unwrap();
    assert!(
        matches!(outcome, SendOutcome::Sent { day, .. } if day == date!(2026 - 11 - 29)),
        "{outcome:?}"
    );
    tokio::time::advance(23 * HOUR).await; // 23:01 on the 30th
    assert_eq!(t.tick().await.unwrap(), SendOutcome::NotDue);

    let sent = transport.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["day"], "2026-11-29");
    assert_eq!(sent[0]["sessions_started"]["native"], 1);
}

#[tokio::test(start_paused = true)]
async fn background_loop_sends_once_per_day() {
    let transport = RecordingTransport::new(false);
    let (t, _store) = paused_telemetry(datetime!(2026-11-29 22:30 UTC), transport.clone()).await;
    t.set(true).await.unwrap();
    t.increment(Counter::turn_completed(&DriverKind::from("claude")))
        .await;
    let task = tokio::spawn(t.clone().run());

    pass(3 * HOUR).await; // past midnight
    assert_eq!(transport.sent().len(), 1);
    assert_eq!(transport.sent()[0]["day"], "2026-11-29");

    // Counts on the 30th go out once on the 1st; nothing for the empty 1st.
    t.increment(Counter::turn_completed(&DriverKind::from("claude")))
        .await;
    pass(48 * HOUR).await;
    task.abort();

    let sent = transport.sent();
    let days: Vec<&str> = sent.iter().map(|r| r["day"].as_str().unwrap()).collect();
    assert_eq!(days, ["2026-11-29", "2026-11-30"]);
    assert_eq!(transport.attempts(), 2);
}

#[tokio::test(start_paused = true)]
async fn background_loop_never_retries_in_a_tight_loop() {
    let transport = RecordingTransport::new(true);
    let (t, _store) = paused_telemetry(datetime!(2026-11-29 23:30 UTC), transport.clone()).await;
    t.set(true).await.unwrap();
    t.increment(Counter::session_started(&DriverKind::from("acp")))
        .await;
    let task = tokio::spawn(t.clone().run());
    pass(10 * HOUR).await;
    task.abort();
    // Hourly checks, each at most one attempt.
    let attempts = transport.attempts();
    assert!(
        (5..=11).contains(&attempts),
        "{attempts} attempts in 10 hours"
    );
    assert!(transport.sent().is_empty());
}
