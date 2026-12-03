//! Behaviour against a mock receiver on 127.0.0.1 (metrics.md section 2.1).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_protocol::DriverKind;
use ac_protocol::methods::server::TelemetryLogParams;
use ac_protocol::model::agent::ClientKind;
use ac_telemetry::{
    Counter, EnvOverride, ErrorClass, Feature, ForcedOffBy, SendOutcome, Telemetry,
};
use axum::http::StatusCode;
use common::{MockReceiver, http_telemetry};
use time::macros::{date, datetime};

const HOUR: Duration = Duration::from_secs(3600);

async fn count_some(t: &Telemetry) {
    t.increment(Counter::client_connected(&ClientKind::Editor))
        .await;
    t.increment(Counter::session_started(&DriverKind::from("codex")))
        .await;
    t.increment(Counter::turn_completed(&DriverKind::from("codex")))
        .await;
    t.increment(Counter::turn_completed(&DriverKind::from("codex")))
        .await;
    t.increment(Counter::Feature(Feature::Reverts)).await;
    t.increment(Counter::Error(ErrorClass::SyncLost)).await;
}

#[tokio::test]
async fn off_by_default_counts_and_sends_nothing() {
    let mock = MockReceiver::start(StatusCode::OK).await;
    let (t, store, clock) = http_telemetry(Some(&mock.url), EnvOverride::NONE).await;
    let status = t.status().await.unwrap();
    assert!(!status.enabled);
    assert_eq!(status.reason, "off by default");
    assert!(!t.prompted().await.unwrap());

    count_some(&t).await;
    assert!(
        store
            .counters(date!(2026 - 11 - 29))
            .await
            .unwrap()
            .is_empty()
    );

    clock.advance(24 * HOUR);
    assert_eq!(t.tick().await.unwrap(), SendOutcome::Off);
    assert!(mock.received().is_empty());
    assert!(
        t.log(TelemetryLogParams::default())
            .await
            .unwrap()
            .items
            .is_empty()
    );
}

#[tokio::test]
async fn environment_forces_off_whatever_the_setting() {
    for ((var, value), by) in [
        (("DO_NOT_TRACK", "1"), ForcedOffBy::DoNotTrack),
        (
            ("AGENTCODE_TELEMETRY", "off"),
            ForcedOffBy::AgentcodeTelemetry,
        ),
    ] {
        let env = EnvOverride::from_lookup(|k| (k == var).then(|| value.to_owned()));
        let mock = MockReceiver::start(StatusCode::OK).await;
        let (t, store, clock) = http_telemetry(Some(&mock.url), env).await;
        let status = t.set(true).await.unwrap();
        assert!(!status.enabled);
        assert_eq!(status.reason, by.reason());
        count_some(&t).await;
        assert!(
            store
                .counters(date!(2026 - 11 - 29))
                .await
                .unwrap()
                .is_empty()
        );
        clock.advance(24 * HOUR);
        assert_eq!(t.tick().await.unwrap(), SendOutcome::Off);
        assert!(mock.received().is_empty());
    }
}

#[tokio::test]
async fn no_endpoint_sends_nothing_but_preview_works() {
    let (t, _store, clock) = http_telemetry(None, EnvOverride::NONE).await;
    let status = t.set(true).await.unwrap();
    assert!(status.enabled);
    assert_eq!(status.endpoint, None);
    count_some(&t).await;
    clock.advance(24 * HOUR);
    assert_eq!(t.tick().await.unwrap(), SendOutcome::NoEndpoint);
    let preview = t.preview().await.unwrap().report;
    assert_eq!(preview["day"], "2026-11-29");
    assert_eq!(preview["sessions_started"]["codex"], 1);
    assert!(
        t.log(TelemetryLogParams::default())
            .await
            .unwrap()
            .items
            .is_empty()
    );
}

#[tokio::test]
async fn one_report_per_day_equal_to_preview_and_logged() {
    let mock = MockReceiver::start(StatusCode::OK).await;
    let (t, store, clock) = http_telemetry(Some(&mock.url), EnvOverride::NONE).await;
    t.set(true).await.unwrap();
    assert!(t.prompted().await.unwrap());

    // Day 1: count; nothing is due (the day before was not covered).
    count_some(&t).await;
    assert_eq!(t.tick().await.unwrap(), SendOutcome::NotDue);
    assert!(mock.received().is_empty());

    // Day 2: the preview is the report that goes out.
    clock.set(datetime!(2026-11-30 08:00 UTC));
    let preview = t.preview().await.unwrap().report;
    assert_eq!(preview["day"], "2026-11-29");
    let outcome = t.tick().await.unwrap();
    assert!(
        matches!(outcome, SendOutcome::Sent { day, .. } if day == date!(2026 - 11 - 29)),
        "{outcome:?}"
    );
    for _ in 0..5 {
        clock.advance(HOUR);
        assert_eq!(t.tick().await.unwrap(), SendOutcome::NotDue);
    }
    let got = mock.received();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].body, preview);

    // Only what HTTP needs, plus reqwest's fixed `Accept: */*`.
    for (name, value) in &got[0].headers {
        match name.as_str() {
            "host" | "content-length" => {}
            "content-type" => assert_eq!(value, "application/json"),
            "accept" => assert_eq!(value, "*/*"),
            other => panic!("unexpected header {other}: {value}"),
        }
    }

    // The local log holds exactly what was sent.
    let log = t.log(TelemetryLogParams::default()).await.unwrap();
    assert_eq!(log.items.len(), 1);
    assert_eq!(log.items[0].report, preview);
    assert!(t.status().await.unwrap().last_report_at.is_some());

    // The sent day's counters are gone; the preview now covers today.
    assert!(
        store
            .counters(date!(2026 - 11 - 29))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(t.preview().await.unwrap().report["day"], "2026-11-30");

    // Day 3 with counts from day 2: one more report.
    count_some(&t).await;
    clock.set(datetime!(2026-12-01 00:30 UTC));
    assert!(matches!(t.tick().await.unwrap(), SendOutcome::Sent { .. }));
    assert_eq!(t.tick().await.unwrap(), SendOutcome::NotDue);
    assert_eq!(mock.received().len(), 2);
    assert_eq!(mock.received()[1].body["day"], "2026-11-30");
    assert_eq!(
        t.log(TelemetryLogParams::default())
            .await
            .unwrap()
            .items
            .len(),
        2
    );
}

#[tokio::test]
async fn failure_waits_before_trying_again() {
    let mock = MockReceiver::start(StatusCode::INTERNAL_SERVER_ERROR).await;
    let (t, _store, clock) = http_telemetry(Some(&mock.url), EnvOverride::NONE).await;
    t.set(true).await.unwrap();
    count_some(&t).await;
    clock.set(datetime!(2026-11-30 08:00 UTC));
    assert!(matches!(
        t.tick().await.unwrap(),
        SendOutcome::Failed { .. }
    ));
    for _ in 0..20 {
        assert_eq!(t.tick().await.unwrap(), SendOutcome::Backoff);
    }
    assert_eq!(mock.received().len(), 1);
    clock.advance(HOUR + Duration::from_secs(1));
    assert!(matches!(
        t.tick().await.unwrap(),
        SendOutcome::Failed { .. }
    ));
    assert_eq!(mock.received().len(), 2);
    assert!(
        t.log(TelemetryLogParams::default())
            .await
            .unwrap()
            .items
            .is_empty()
    );
}

#[tokio::test]
async fn a_day_with_no_counts_sends_nothing() {
    let mock = MockReceiver::start(StatusCode::OK).await;
    let (t, _store, clock) = http_telemetry(Some(&mock.url), EnvOverride::NONE).await;
    t.set(true).await.unwrap();
    clock.set(datetime!(2026-11-30 08:00 UTC));
    assert_eq!(
        t.tick().await.unwrap(),
        SendOutcome::NothingToReport {
            day: date!(2026 - 11 - 29)
        }
    );
    assert_eq!(t.tick().await.unwrap(), SendOutcome::NotDue);
    assert!(mock.received().is_empty());
}

#[tokio::test]
async fn unknown_driver_kinds_land_in_other() {
    let (t, store, _clock) = http_telemetry(None, EnvOverride::NONE).await;
    t.set(true).await.unwrap();
    for kind in ["my-secret-agent", "acme-internal", "Codex"] {
        t.increment(Counter::session_started(&DriverKind::from(kind)))
            .await;
        t.increment(Counter::turn_failed(&DriverKind::from(kind)))
            .await;
    }
    t.increment(Counter::client_connected(&ClientKind::Unknown(
        "emacs".into(),
    )))
    .await;
    let names: Vec<String> = store
        .counters(date!(2026 - 11 - 29))
        .await
        .unwrap()
        .into_keys()
        .collect();
    assert_eq!(
        names,
        [
            "clients.other",
            "sessions_started.other",
            "turns_failed.other"
        ]
    );
    // Day 1 is the day the next report covers.
    let r = t.next_report().await.unwrap();
    assert_eq!(r.day.to_string(), "2026-11-29");
    let json = serde_json::to_string(&r).unwrap();
    for leaked in ["my-secret-agent", "acme-internal", "Codex", "emacs"] {
        assert!(!json.contains(leaked), "{leaked} leaked into {json}");
    }
}

#[tokio::test]
async fn reset_id_and_switching_off() {
    let (t, store, _clock) = http_telemetry(None, EnvOverride::NONE).await;
    t.set(true).await.unwrap();
    let before = t.install_id().await.unwrap();
    assert_eq!(t.install_id().await.unwrap(), before);
    t.reset_id().await.unwrap();
    let after = t.install_id().await.unwrap();
    assert_ne!(before, after);
    assert_eq!(
        t.preview().await.unwrap().report["install_id"],
        after.to_string()
    );

    count_some(&t).await;
    let counted = store.counters(date!(2026 - 11 - 29)).await.unwrap();
    assert!(!counted.is_empty());
    // Enabling again while on keeps the day's counts.
    t.set(true).await.unwrap();
    assert_eq!(
        store.counters(date!(2026 - 11 - 29)).await.unwrap(),
        counted
    );
    let status = t.set(false).await.unwrap();
    assert!(!status.enabled);
    assert_eq!(status.reason, "off: turned off in settings");
    assert!(
        store
            .counters(date!(2026 - 11 - 29))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn asked_once_flag_is_stored() {
    let (t, store, _clock) = http_telemetry(None, EnvOverride::NONE).await;
    assert!(!t.prompted().await.unwrap());
    t.set_prompted().await.unwrap();
    assert!(t.prompted().await.unwrap());
    assert_eq!(
        store
            .setting(ac_store::settings::TELEMETRY_PROMPTED)
            .await
            .unwrap(),
        Some(true)
    );
    // Declining keeps telemetry off.
    assert!(!t.is_enabled());
}
