//! At most one report per day even when a send is cut short, and the
//! preview names the day that will really be sent.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ac_protocol::DriverKind;
use ac_store::Store;
use ac_telemetry::{Counter, EnvOverride, SendError, SendOutcome, Telemetry, Transport};
use async_trait::async_trait;
use common::{DAY1_MORNING, ManualClock, RecordingTransport, config};
use time::macros::{date, datetime};
use url::Url;

/// Delivers every report, but the first call never returns afterwards, as
/// if the task were cancelled between delivery and bookkeeping.
#[derive(Debug, Default)]
struct DeliversThenHangs {
    delivered: Mutex<usize>,
}

#[async_trait]
impl Transport for DeliversThenHangs {
    async fn send(&self, _endpoint: &Url, _body: Vec<u8>) -> Result<(), SendError> {
        let first = {
            let mut n = self.delivered.lock().unwrap();
            *n += 1;
            *n == 1
        };
        if first {
            std::future::pending::<()>().await;
        }
        Ok(())
    }
}

async fn telemetry(transport: Arc<dyn Transport>) -> (Telemetry, Store, ManualClock) {
    let store = Store::open_in_memory().await.unwrap();
    let clock = ManualClock::new(DAY1_MORNING);
    let url = Url::parse("https://telemetry.invalid/report").unwrap();
    let t = Telemetry::open_with(
        store.clone(),
        config(Some(&url)),
        EnvOverride::NONE,
        Arc::new(clock.clone()),
        transport,
    )
    .await
    .unwrap();
    (t, store, clock)
}

#[tokio::test]
async fn a_send_cut_short_after_delivery_is_not_repeated() {
    let transport = Arc::new(DeliversThenHangs::default());
    let (t, _store, clock) = telemetry(transport.clone()).await;
    t.set(true).await.unwrap();
    t.increment(Counter::session_started(&DriverKind::from("codex")))
        .await;
    clock.set(datetime!(2026-11-30 08:00 UTC));

    let cut = tokio::time::timeout(Duration::from_millis(50), t.tick()).await;
    assert!(cut.is_err(), "the first send should hang");
    assert_eq!(*transport.delivered.lock().unwrap(), 1);

    for _ in 0..3 {
        clock.advance(Duration::from_secs(3600));
        assert_eq!(t.tick().await.unwrap(), SendOutcome::NotDue);
    }
    assert_eq!(*transport.delivered.lock().unwrap(), 1);
}

#[tokio::test]
async fn preview_skips_a_previous_day_that_will_not_be_sent() {
    let transport = RecordingTransport::new(false);
    let (t, _store, clock) = telemetry(Arc::new(transport.clone())).await;
    t.set(true).await.unwrap();
    // Nothing counted on the 29th; counts on the 30th.
    clock.set(datetime!(2026-11-30 08:00 UTC));
    t.increment(Counter::turn_completed(&DriverKind::from("native")))
        .await;
    let preview = t.preview().await.unwrap().report;
    assert_eq!(preview["day"], "2026-11-30");
    assert_eq!(
        t.tick().await.unwrap(),
        SendOutcome::NothingToReport {
            day: date!(2026 - 11 - 29)
        }
    );
    clock.set(datetime!(2026-12-01 08:00 UTC));
    assert!(matches!(t.tick().await.unwrap(), SendOutcome::Sent { .. }));
    assert_eq!(transport.sent(), [preview]);
}

#[tokio::test]
async fn a_failed_send_leaves_the_day_due() {
    let transport = RecordingTransport::new(true);
    let (t, _store, clock) = telemetry(Arc::new(transport.clone())).await;
    t.set(true).await.unwrap();
    t.increment(Counter::session_started(&DriverKind::from("acp")))
        .await;
    clock.set(datetime!(2026-11-30 08:00 UTC));
    assert!(matches!(
        t.tick().await.unwrap(),
        SendOutcome::Failed { .. }
    ));
    // Still due: the preview still covers the 29th.
    assert_eq!(t.preview().await.unwrap().report["day"], "2026-11-29");
}
