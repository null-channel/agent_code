//! Tokens, pairing codes, idempotency, settings and telemetry storage.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use ac_protocol::TokenId;
use ac_protocol::model::{Scope, TokenInfo};
use ac_store::settings::{SettingKey, TELEMETRY_ENABLED, TELEMETRY_INSTALL_ID};
use ac_store::{
    Error, Idempotency, NewToken, PairingGrant, Recorded, Redeem, SecretHash, Store, TokenCheck,
};
use common::ts;
use serde_json::json;
use time::{Date, Month};

fn token(name: &str, expires_ms: Option<i64>) -> TokenInfo {
    TokenInfo {
        id: TokenId::generate(),
        name: name.into(),
        scopes: vec![Scope::Read, Scope::Operate, Scope::Unknown("future".into())],
        created_at: ts(1_000),
        last_used_at: None,
        expires_at: expires_ms.map(ts),
    }
}

fn new_token(secret: &str) -> NewToken {
    NewToken {
        id: TokenId::generate(),
        secret_hash: SecretHash::of(secret),
        fallback_name: "client".into(),
    }
}

async fn tokens(store: Store) {
    let laptop = token("laptop", None);
    let old = token("old", Some(5_000));
    store
        .insert_token(laptop.clone(), SecretHash::of("act_laptop"))
        .await
        .unwrap();
    store
        .insert_token(old.clone(), SecretHash::of("act_old"))
        .await
        .unwrap();
    let dup = store
        .insert_token(token("x", None), SecretHash::of("act_laptop"))
        .await;
    assert!(matches!(dup, Err(Error::Conflict(_))));

    assert_eq!(
        store
            .token_by_hash(SecretHash::of("act_laptop"))
            .await
            .unwrap(),
        Some(laptop.clone())
    );
    match store
        .authenticate(SecretHash::of("act_laptop"), ts(9_000))
        .await
        .unwrap()
    {
        TokenCheck::Valid(t) => assert_eq!(t.last_used_at, Some(ts(9_000))),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        store
            .authenticate(SecretHash::of("act_old"), ts(9_000))
            .await
            .unwrap(),
        TokenCheck::Expired(_)
    ));
    assert_eq!(
        store
            .authenticate(SecretHash::of("act_nope"), ts(9_000))
            .await
            .unwrap(),
        TokenCheck::Unknown
    );
    let listed = store.tokens().await.unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].last_used_at, Some(ts(9_000)));
    assert_eq!(listed[0].scopes, laptop.scopes);

    assert!(store.revoke_token(laptop.id.clone()).await.unwrap());
    assert!(!store.revoke_token(laptop.id).await.unwrap());
    assert_eq!(
        store
            .authenticate(SecretHash::of("act_laptop"), ts(9_000))
            .await
            .unwrap(),
        TokenCheck::Unknown
    );
    assert_eq!(store.prune_expired_tokens(ts(9_000)).await.unwrap(), 1);
    assert!(store.tokens().await.unwrap().is_empty());
}

async fn secrets_are_never_stored(store: Store) {
    // The hash is all the store ever sees; check it is not the secret.
    let h = SecretHash::of("act_secret");
    assert_ne!(h.as_str(), "act_secret");
    assert_eq!(h.as_str().len(), 64);
    assert!(!format!("{h:?}").contains(h.as_str()));
    store.insert_token(token("t", None), h).await.unwrap();
}

async fn pairing_codes_are_single_use(store: Store) {
    let grant = PairingGrant {
        scopes: vec![Scope::Read],
        name: None,
        expires_at: ts(10_000),
    };
    store
        .insert_pairing_code(SecretHash::of("123-456"), grant.clone(), ts(1_000))
        .await
        .unwrap();
    // Two concurrent redemptions: exactly one wins.
    let a = store.redeem_pairing_code(SecretHash::of("123-456"), ts(2_000), new_token("act_a"));
    let b = store.redeem_pairing_code(SecretHash::of("123-456"), ts(2_000), new_token("act_b"));
    let (a, b) = tokio::join!(a, b);
    let results = [a.unwrap(), b.unwrap()];
    let won: Vec<_> = results
        .iter()
        .filter_map(|r| match r {
            Redeem::Redeemed(t) => Some(t.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(won.len(), 1);
    assert!(results.contains(&Redeem::Unknown));
    assert_eq!(won[0].name, "client");
    assert_eq!(won[0].scopes, vec![Scope::Read]);
    assert_eq!(store.tokens().await.unwrap(), won);

    // Expired codes are refused and removed.
    let named = PairingGrant {
        name: Some("phone".into()),
        ..grant
    };
    store
        .insert_pairing_code(SecretHash::of("999"), named.clone(), ts(1_000))
        .await
        .unwrap();
    assert_eq!(
        store
            .redeem_pairing_code(SecretHash::of("999"), ts(10_000), new_token("act_c"))
            .await
            .unwrap(),
        Redeem::Expired
    );
    assert_eq!(
        store
            .redeem_pairing_code(SecretHash::of("999"), ts(1_500), new_token("act_c"))
            .await
            .unwrap(),
        Redeem::Unknown
    );
    store
        .insert_pairing_code(SecretHash::of("777"), named, ts(1_000))
        .await
        .unwrap();
    match store
        .redeem_pairing_code(SecretHash::of("777"), ts(1_500), new_token("act_d"))
        .await
        .unwrap()
    {
        Redeem::Redeemed(t) => assert_eq!(t.name, "phone"),
        other => panic!("{other:?}"),
    }
    store
        .insert_pairing_code(
            SecretHash::of("555"),
            PairingGrant {
                scopes: vec![],
                name: None,
                expires_at: ts(2_000),
            },
            ts(1_000),
        )
        .await
        .unwrap();
    assert_eq!(store.prune_pairing_codes(ts(3_000)).await.unwrap(), 1);
}

async fn idempotency(store: Store) {
    let params = json!({"session_id": "ses_1", "input": [1, 2], "idempotency_key": "k1"});
    let same_reordered = json!({"input": [1, 2], "session_id": "ses_1"});
    let key = || "k1".to_owned();
    let m = || "turn/start".to_owned();
    assert_eq!(
        store
            .idempotency_lookup(key(), m(), params.clone())
            .await
            .unwrap(),
        Idempotency::Miss
    );
    let result = json!({"turn_id": "trn_1"});
    assert_eq!(
        store
            .idempotency_record(key(), m(), params.clone(), result.clone(), ts(1_000))
            .await
            .unwrap(),
        Recorded::Stored
    );
    assert_eq!(
        store
            .idempotency_lookup(key(), m(), same_reordered.clone())
            .await
            .unwrap(),
        Idempotency::Hit(result.clone())
    );
    assert_eq!(
        store
            .idempotency_record(key(), m(), same_reordered, json!({"other": 1}), ts(1_001))
            .await
            .unwrap(),
        Recorded::AlreadyRecorded(result.clone())
    );
    assert_eq!(
        store
            .idempotency_lookup(key(), m(), json!({"session_id": "ses_2"}))
            .await
            .unwrap(),
        Idempotency::Conflict {
            method: "turn/start".into(),
            same_method: true
        }
    );
    assert_eq!(
        store
            .idempotency_lookup(key(), "session/delete".into(), params.clone())
            .await
            .unwrap(),
        Idempotency::Conflict {
            method: "turn/start".into(),
            same_method: false
        }
    );
    // Kept at least 24 hours even when asked for less.
    let day = 24 * 3_600_000;
    assert_eq!(
        store
            .prune_idempotency(ts(1_000 + day - 1), Duration::from_secs(1))
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        store
            .prune_idempotency(ts(1_001 + day), Duration::ZERO)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store.idempotency_lookup(key(), m(), params).await.unwrap(),
        Idempotency::Miss
    );
}

/// The same params in two key orders, nested objects included, are the
/// same call. `json!` keeps the written order when serde_json preserves
/// insertion order (as it does when the whole workspace is built), so this
/// exercises both orders there.
async fn idempotency_ignores_key_order(store: Store) {
    let first = json!({
        "idempotency_key": "k2",
        "session_id": "ses_1",
        "input": [{"type": "text", "text": "hi"}],
        "config": {"model": "m", "effort": {"level": "high", "budget": 3}},
    });
    let second = json!({
        "config": {"effort": {"budget": 3, "level": "high"}, "model": "m"},
        "input": [{"text": "hi", "type": "text"}],
        "session_id": "ses_1",
        "idempotency_key": "k2",
    });
    let result = json!({"turn_id": "trn_2"});
    assert_eq!(
        store
            .idempotency_record(
                "k2".into(),
                "turn/start".into(),
                first,
                result.clone(),
                ts(1_000)
            )
            .await
            .unwrap(),
        Recorded::Stored
    );
    assert_eq!(
        store
            .idempotency_lookup("k2".into(), "turn/start".into(), second.clone())
            .await
            .unwrap(),
        Idempotency::Hit(result.clone())
    );
    assert_eq!(
        store
            .idempotency_record(
                "k2".into(),
                "turn/start".into(),
                second,
                json!({"other": 1}),
                ts(1_001)
            )
            .await
            .unwrap(),
        Recorded::AlreadyRecorded(result)
    );
}

async fn settings_and_telemetry(store: Store) {
    assert_eq!(store.setting(TELEMETRY_ENABLED).await.unwrap(), None);
    store.set_setting(TELEMETRY_ENABLED, true).await.unwrap();
    store
        .set_setting(TELEMETRY_INSTALL_ID, "8c1f".to_owned())
        .await
        .unwrap();
    store.set_setting(TELEMETRY_ENABLED, false).await.unwrap();
    assert_eq!(store.setting(TELEMETRY_ENABLED).await.unwrap(), Some(false));
    assert_eq!(
        store
            .setting(TELEMETRY_INSTALL_ID)
            .await
            .unwrap()
            .as_deref(),
        Some("8c1f")
    );
    // A key read with the wrong type is a typed error, not a panic.
    const AS_NUMBER: SettingKey<u32> = SettingKey::new("telemetry.install_id");
    assert!(matches!(
        store.setting(AS_NUMBER).await,
        Err(Error::Corrupt { .. })
    ));
    assert!(store.clear_setting(TELEMETRY_INSTALL_ID).await.unwrap());
    assert!(!store.clear_setting(TELEMETRY_INSTALL_ID).await.unwrap());

    let d1 = Date::from_calendar_date(2026, Month::November, 29).unwrap();
    let d2 = Date::from_calendar_date(2026, Month::November, 30).unwrap();
    store
        .increment_counter(d1, "turns_completed.codex".into(), 1)
        .await
        .unwrap();
    assert_eq!(
        store
            .increment_counter(d1, "turns_completed.codex".into(), 2)
            .await
            .unwrap(),
        3
    );
    store
        .increment_counter(d2, "sync_lost".into(), 1)
        .await
        .unwrap();
    let c = store.counters(d1).await.unwrap();
    assert_eq!(c.get("turns_completed.codex"), Some(&3));
    assert_eq!(c.len(), 1);
    assert_eq!(store.delete_counters_before(d2).await.unwrap(), 1);
    assert!(store.counters(d1).await.unwrap().is_empty());
    assert_eq!(store.delete_all_counters().await.unwrap(), 1);

    assert_eq!(store.last_telemetry_report_at().await.unwrap(), None);
    for i in 0..5 {
        store
            .append_telemetry_report(ts(1_000 + i), json!({"schema": 1, "n": i}))
            .await
            .unwrap();
    }
    assert_eq!(
        store.last_telemetry_report_at().await.unwrap(),
        Some(ts(1_004))
    );
    let first = store.telemetry_log(None, Some(3)).await.unwrap();
    assert_eq!(first.items.len(), 3);
    assert_eq!(first.items[0].report, json!({"schema": 1, "n": 4}));
    let rest = store
        .telemetry_log(first.next_cursor, Some(3))
        .await
        .unwrap();
    assert_eq!(rest.items.len(), 2);
    assert_eq!(rest.items[1].sent_at, ts(1_000));
    assert!(rest.next_cursor.is_none());
}

const LAST_DAY: SettingKey<String> = SettingKey::new("telemetry.last_reported_day");

async fn telemetry_report_and_day_are_recorded_together(store: Store) {
    store
        .record_telemetry_report(
            ts(2_000),
            json!({"schema": 1, "day": "2026-11-29"}),
            LAST_DAY,
            "2026-11-29".into(),
        )
        .await
        .unwrap();
    assert_eq!(
        store.setting(LAST_DAY).await.unwrap().as_deref(),
        Some("2026-11-29")
    );
    assert_eq!(
        store.last_telemetry_report_at().await.unwrap(),
        Some(ts(2_000))
    );
    store
        .record_telemetry_report(
            ts(3_000),
            json!({"schema": 1, "day": "2026-11-30"}),
            LAST_DAY,
            "2026-11-30".into(),
        )
        .await
        .unwrap();
    assert_eq!(
        store.setting(LAST_DAY).await.unwrap().as_deref(),
        Some("2026-11-30")
    );
    let log = store.telemetry_log(None, None).await.unwrap();
    assert_eq!(log.items.len(), 2);
    assert_eq!(
        log.items[0].report,
        json!({"schema": 1, "day": "2026-11-30"})
    );
}

both!(
    tokens,
    secrets_are_never_stored,
    pairing_codes_are_single_use,
    idempotency,
    idempotency_ignores_key_order,
    settings_and_telemetry,
    telemetry_report_and_day_are_recorded_together,
);

/// When marking the day fails, the report is not logged either.
#[tokio::test]
async fn telemetry_report_rolls_back_when_the_day_cannot_be_set() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentcode.db");
    drop(Store::open(&path).await.unwrap());
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER no_day BEFORE INSERT ON setting \
             WHEN NEW.key = 'telemetry.last_reported_day' \
             BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        )
        .unwrap();
    }
    let store = Store::open(&path).await.unwrap();
    let res = store
        .record_telemetry_report(
            ts(2_000),
            json!({"schema": 1}),
            LAST_DAY,
            "2026-11-29".into(),
        )
        .await;
    assert!(res.is_err());
    assert_eq!(store.last_telemetry_report_at().await.unwrap(), None);
    assert!(
        store
            .telemetry_log(None, None)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert_eq!(store.setting(LAST_DAY).await.unwrap(), None);
}
