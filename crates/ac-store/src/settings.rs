//! Typed settings, daily telemetry counters and the log of sent telemetry
//! reports (metrics.md sections 1.4 and 2).

use std::collections::BTreeMap;
use std::marker::PhantomData;

use ac_protocol::Timestamp;
use ac_protocol::methods::server::{TelemetryLogEntry, TelemetryLogResult};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use time::Date;

use crate::codec::{from_json, int, limit, ms, to_json, ts, uint};
use crate::error::{Error, Result};
use crate::handle::Store;

/// A typed setting key. The value is stored as JSON.
///
/// Other crates define their own keys with [`SettingKey::new`]; the ones the
/// store itself reads or that several crates share are constants here.
#[derive(Debug)]
pub struct SettingKey<T> {
    name: &'static str,
    _t: PhantomData<fn() -> T>,
}

impl<T> Clone for SettingKey<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for SettingKey<T> {}

impl<T> SettingKey<T> {
    /// A key named `name` holding values of type `T`. Use dotted lower-case
    /// names, for example `telemetry.enabled`.
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            _t: PhantomData,
        }
    }

    /// The key's name.
    pub const fn name(&self) -> &'static str {
        self.name
    }
}

/// Whether telemetry is switched on (metrics.md 2.1). Absent means off.
pub const TELEMETRY_ENABLED: SettingKey<bool> = SettingKey::new("telemetry.enabled");
/// Whether the person has been asked about telemetry once (it asks once).
pub const TELEMETRY_PROMPTED: SettingKey<bool> = SettingKey::new("telemetry.prompted");
/// The random, resettable telemetry install id.
pub const TELEMETRY_INSTALL_ID: SettingKey<String> = SettingKey::new("telemetry.install_id");
/// Keep a deleted session's usage rows (`usage.keep_after_delete`). Absent
/// means false. Read by [`Store::delete_session`].
pub const USAGE_KEEP_AFTER_DELETE: SettingKey<bool> = SettingKey::new("usage.keep_after_delete");

pub(crate) fn get_setting<T: DeserializeOwned>(
    c: &Connection,
    key: &SettingKey<T>,
) -> Result<Option<T>> {
    let v: Option<String> = c
        .prepare_cached("SELECT value FROM setting WHERE key = ?1")?
        .query_row([key.name], |r| r.get(0))
        .optional()?;
    v.map(|v| from_json("setting", key.name, &v)).transpose()
}

fn put_setting<T: Serialize>(c: &Connection, key: &SettingKey<T>, value: &T) -> Result<()> {
    c.prepare_cached(
        "INSERT INTO setting (key, value) VALUES (?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )?
    .execute(params![key.name, to_json("setting", value)?])?;
    Ok(())
}

fn insert_report(c: &Connection, sent_at: Timestamp, report: &Value) -> Result<()> {
    c.prepare_cached("INSERT INTO telemetry_report (sent_ms, report) VALUES (?1, ?2)")?
        .execute(params![ms(sent_at), to_json("telemetry report", report)?])?;
    Ok(())
}

/// A calendar day as `YYYY-MM-DD`.
fn day_str(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

impl Store {
    /// Reads a setting. `None` when unset. [`Error::Corrupt`] when the
    /// stored value does not decode as `T`.
    pub async fn setting<T>(&self, key: SettingKey<T>) -> Result<Option<T>>
    where
        T: DeserializeOwned + Send + 'static,
    {
        self.read(move |c| get_setting(c, &key)).await
    }

    /// Writes a setting.
    pub async fn set_setting<T>(&self, key: SettingKey<T>, value: T) -> Result<()>
    where
        T: Serialize + Send + 'static,
    {
        self.write(move |c| put_setting(c, &key, &value)).await
    }

    /// Removes a setting. Returns `false` when it was not set.
    pub async fn clear_setting<T: 'static>(&self, key: SettingKey<T>) -> Result<bool> {
        self.write(move |c| Ok(c.execute("DELETE FROM setting WHERE key = ?1", [key.name])? > 0))
            .await
    }

    /// Adds `by` to a daily telemetry counter and returns the new value.
    /// Counter names are chosen by `ac-telemetry`.
    pub async fn increment_counter(&self, day: Date, name: String, by: u64) -> Result<u64> {
        self.write(move |c| {
            let v: i64 = c.query_row(
                "INSERT INTO telemetry_counter (day, name, value) VALUES (?1, ?2, ?3) \
                 ON CONFLICT(day, name) DO UPDATE SET value = value + excluded.value \
                 RETURNING value",
                params![day_str(day), name, int("counter", by)?],
                |r| r.get(0),
            )?;
            uint("telemetry_counter", &name, v)
        })
        .await
    }

    /// Every counter of a day, by name.
    pub async fn counters(&self, day: Date) -> Result<BTreeMap<String, u64>> {
        self.read(move |c| {
            let mut st =
                c.prepare_cached("SELECT name, value FROM telemetry_counter WHERE day = ?1")?;
            let mut rows = st.query([day_str(day)])?;
            let mut out = BTreeMap::new();
            while let Some(r) = rows.next()? {
                let name: String = r.get(0)?;
                let v = uint("telemetry_counter", &name, r.get(1)?)?;
                out.insert(name, v);
            }
            Ok(out)
        })
        .await
    }

    /// Deletes counters of days before `day` (for example after reporting,
    /// or when telemetry is switched off). Returns how many rows went.
    pub async fn delete_counters_before(&self, day: Date) -> Result<u64> {
        self.write(move |c| {
            Ok(c.execute(
                "DELETE FROM telemetry_counter WHERE day < ?1",
                [day_str(day)],
            )? as u64)
        })
        .await
    }

    /// Deletes every telemetry counter (when telemetry is switched off,
    /// nothing is kept).
    pub async fn delete_all_counters(&self) -> Result<u64> {
        self.write(|c| Ok(c.execute("DELETE FROM telemetry_counter", [])? as u64))
            .await
    }

    /// Appends a sent report to the telemetry log. The report is opaque JSON.
    pub async fn append_telemetry_report(&self, sent_at: Timestamp, report: Value) -> Result<()> {
        self.write(move |c| insert_report(c, sent_at, &report))
            .await
    }

    /// Appends a sent report to the telemetry log and sets `day_key` (the
    /// last reported day) to `day`, in one transaction: either both are
    /// stored or neither is, so a report is never logged without its day
    /// being marked, or the reverse.
    pub async fn record_telemetry_report(
        &self,
        sent_at: Timestamp,
        report: Value,
        day_key: SettingKey<String>,
        day: String,
    ) -> Result<()> {
        self.write(move |c| {
            insert_report(c, sent_at, &report)?;
            put_setting(c, &day_key, &day)
        })
        .await
    }

    /// `telemetry/log`: sent reports, newest first, paged. Default page size
    /// 50, at most 500.
    pub async fn telemetry_log(
        &self,
        cursor: Option<String>,
        page_size: Option<u32>,
    ) -> Result<TelemetryLogResult> {
        self.read(move |c| {
            let before = match &cursor {
                None => i64::MAX,
                Some(cur) => cur
                    .parse::<i64>()
                    .map_err(|_| Error::InvalidCursor(cur.clone()))?,
            };
            let lim = limit(page_size, 50, 500);
            let mut st = c.prepare_cached(
                "SELECT id, sent_ms, report FROM telemetry_report WHERE id < ?1 \
                 ORDER BY id DESC LIMIT ?2",
            )?;
            let mut rows = st.query(params![before, lim + 1])?;
            let mut items = Vec::new();
            let mut last_id = None;
            let mut more = false;
            while let Some(r) = rows.next()? {
                if i64::try_from(items.len()).unwrap_or(i64::MAX) == lim {
                    more = true;
                    break;
                }
                let id: i64 = r.get(0)?;
                let key = id.to_string();
                items.push(TelemetryLogEntry {
                    sent_at: ts("telemetry_report", &key, r.get(1)?)?,
                    report: from_json("telemetry_report", &key, &r.get::<_, String>(2)?)?,
                });
                last_id = Some(id);
            }
            Ok(TelemetryLogResult {
                items,
                next_cursor: if more {
                    last_id.map(|i| i.to_string())
                } else {
                    None
                },
            })
        })
        .await
    }

    /// When the last report was sent, if ever.
    pub async fn last_telemetry_report_at(&self) -> Result<Option<Timestamp>> {
        self.read(|c| {
            let v: Option<i64> =
                c.query_row("SELECT MAX(sent_ms) FROM telemetry_report", [], |r| {
                    r.get(0)
                })?;
            v.map(|m| ts("telemetry_report", "max", m)).transpose()
        })
        .await
    }
}
