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
///
/// The store works on its own thread, and while the loop waits for it the
/// paused runtime is idle and moves the clock on to this task's next
/// minute. So the loop's hourly ticks drift late by an amount that depends
/// on real thread timing. Assertions on the background loop therefore wait
/// for events ([`pass_until`]) instead of expecting them by a fixed time;
/// drift only ever delays ticks, so upper bounds on sends stay exact.
async fn pass(d: Duration) {
    let steps = d.as_secs() / 60;
    for _ in 0..steps {
        tokio::time::sleep(MINUTE).await;
    }
}

/// Passes virtual time minute by minute until `done` holds, failing after
/// `limit`.
async fn pass_until(limit: Duration, what: &str, done: impl Fn() -> bool) {
    for _ in 0..limit.as_secs() / 60 {
        if done() {
            return;
        }
        tokio::time::sleep(MINUTE).await;
    }
    assert!(done(), "not within {limit:?}: {what}");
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

    // After midnight (and before the end of the 30th, so the next count
    // lands on the 30th) the 29th goes out.
    pass_until(20 * HOUR, "first report", || !transport.sent().is_empty()).await;
    assert_eq!(transport.sent().len(), 1);
    assert_eq!(transport.sent()[0]["day"], "2026-11-29");

    // Counts on the 30th go out once on the 1st; nothing for the empty 1st.
    t.increment(Counter::turn_completed(&DriverKind::from("claude")))
        .await;
    pass_until(72 * HOUR, "second report", || transport.sent().len() >= 2).await;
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
    // Hourly checks, each at most one attempt (drift only lowers this).
    let attempts = transport.attempts();
    assert!(attempts <= 11, "{attempts} attempts in 10 hours");
    // It does keep trying, later.
    pass_until(72 * HOUR, "retries", || transport.attempts() >= 3).await;
    task.abort();
    assert!(transport.sent().is_empty());
}
