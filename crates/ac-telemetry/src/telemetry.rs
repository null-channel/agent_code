//! The telemetry handle: counting, the daily send, and the functions behind
//! `telemetry/status`, `set`, `preview`, `log` and `reset_id`.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ac_protocol::Timestamp;
use ac_protocol::methods::server::{
    TelemetryLogParams, TelemetryLogResult, TelemetryPreviewResult, TelemetryStatusResult,
};
use ac_store::Store;
use ac_store::settings::{SettingKey, TELEMETRY_ENABLED, TELEMETRY_INSTALL_ID, TELEMETRY_PROMPTED};
use serde_json::json;
use time::{Date, OffsetDateTime, UtcOffset};
use tokio::sync::Mutex;

use crate::clock::{Clock, SystemClock};
use crate::config::{EnvOverride, TelemetryConfig};
use crate::counter::Counter;
use crate::error::{Result, SendError};
use crate::report::{InstallId, Report, ReportDay};
use crate::transport::{HttpTransport, Transport};

/// The last day a report was sent for (or deliberately skipped), as
/// `YYYY-MM-DD`. Owned by this crate.
pub const LAST_REPORTED_DAY: SettingKey<String> = SettingKey::new("telemetry.last_reported_day");

/// The shortest interval the background loop will use, whatever the config
/// says, so it can never spin.
pub const MIN_CHECK_INTERVAL: Duration = Duration::from_secs(60);

/// What one [`Telemetry::tick`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum SendOutcome {
    /// Telemetry is off (by setting or environment); nothing was done.
    Off,
    /// No endpoint is configured; nothing was sent.
    NoEndpoint,
    /// The report for the previous day was already sent.
    NotDue,
    /// A recent send failed; waiting `retry_after` before the next attempt.
    Backoff,
    /// Nothing was counted on `day`, so no report was sent for it.
    NothingToReport {
        /// The day that had no counts.
        day: Date,
    },
    /// The report for `day` was sent and logged.
    Sent {
        /// The day reported.
        day: Date,
        /// The report as sent.
        report: Box<Report>,
    },
    /// Sending the report for `day` failed; it will be tried again later.
    Failed {
        /// The day whose report failed.
        day: Date,
        /// Why.
        error: SendError,
    },
}

/// The telemetry component. Cheap to clone; share one per server.
#[derive(Clone)]
pub struct Telemetry {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    config: TelemetryConfig,
    env: EnvOverride,
    clock: Arc<dyn Clock>,
    transport: Arc<dyn Transport>,
    /// Effective state: the setting is on and the environment does not
    /// force it off. Checked before anything is counted.
    enabled: AtomicBool,
    /// Serialises sends and switches; holds the time of the last failure.
    send: Mutex<Option<OffsetDateTime>>,
    /// Serialises creating and replacing the install id, so concurrent
    /// first uses cannot store two different ids.
    id: Mutex<()>,
}

impl fmt::Debug for Telemetry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Telemetry")
            .field("enabled", &self.is_enabled())
            .field("config", &self.inner.config)
            .field("env", &self.inner.env)
            .finish_non_exhaustive()
    }
}

fn day_of(t: OffsetDateTime) -> Date {
    t.to_offset(UtcOffset::UTC).date()
}

fn yesterday_of(today: Date) -> Date {
    today.previous_day().unwrap_or(today)
}

/// Whether a day's stored counters hold any count a report would carry.
fn has_counts(counters: &BTreeMap<String, u64>) -> bool {
    Counter::all().any(|c| counters.get(&c.name()).is_some_and(|n| *n > 0))
}

impl Telemetry {
    /// Opens telemetry with the system clock and the HTTP transport.
    pub async fn open(store: Store, config: TelemetryConfig, env: EnvOverride) -> Result<Self> {
        let transport = HttpTransport::new(config.timeout)?;
        Self::open_with(
            store,
            config,
            env,
            Arc::new(SystemClock),
            Arc::new(transport),
        )
        .await
    }

    /// Opens telemetry with a given clock and transport.
    pub async fn open_with(
        store: Store,
        config: TelemetryConfig,
        env: EnvOverride,
        clock: Arc<dyn Clock>,
        transport: Arc<dyn Transport>,
    ) -> Result<Self> {
        let setting = store.setting(TELEMETRY_ENABLED).await?.unwrap_or(false);
        let effective = setting && env.forced_off.is_none();
        let t = Self {
            inner: Arc::new(Inner {
                store,
                config,
                env,
                clock,
                transport,
                enabled: AtomicBool::new(effective),
                send: Mutex::new(None),
                id: Mutex::new(()),
            }),
        };
        if effective {
            // Never report a day from before telemetry was known to be on.
            if t.last_reported_day().await?.is_none() {
                t.mark_reported(yesterday_of(t.today())).await?;
            }
        } else {
            // Nothing is kept while off.
            t.inner.store.delete_all_counters().await?;
        }
        Ok(t)
    }

    /// True when counts are collected and reports may be sent.
    pub fn is_enabled(&self) -> bool {
        self.inner.enabled.load(Ordering::Acquire)
    }

    /// The configuration in use.
    pub fn config(&self) -> &TelemetryConfig {
        &self.inner.config
    }

    fn today(&self) -> Date {
        day_of(self.inner.clock.now())
    }

    /// Counts one occurrence. Does nothing while telemetry is off. Never
    /// fails the caller: a store error is logged and dropped.
    pub async fn increment(&self, counter: Counter) {
        self.increment_by(counter, 1).await;
    }

    /// Counts `n` occurrences. Does nothing while telemetry is off.
    pub async fn increment_by(&self, counter: Counter, n: u64) {
        if n == 0 || !self.is_enabled() {
            return;
        }
        let day = self.today();
        if let Err(e) = self
            .inner
            .store
            .increment_counter(day, counter.name(), n)
            .await
        {
            tracing::debug!(error = %e, "telemetry counter not recorded");
        }
    }

    /// Whether the person has been asked about telemetry (it asks once).
    pub async fn prompted(&self) -> Result<bool> {
        Ok(self
            .inner
            .store
            .setting(TELEMETRY_PROMPTED)
            .await?
            .unwrap_or(false))
    }

    /// Records that the person was asked, whatever they answered.
    pub async fn set_prompted(&self) -> Result<()> {
        Ok(self
            .inner
            .store
            .set_setting(TELEMETRY_PROMPTED, true)
            .await?)
    }

    /// The install id, created on first use.
    pub async fn install_id(&self) -> Result<InstallId> {
        let _id = self.inner.id.lock().await;
        let stored = self.inner.store.setting(TELEMETRY_INSTALL_ID).await?;
        if let Some(id) = stored.as_deref().and_then(InstallId::parse) {
            return Ok(id);
        }
        let id = InstallId::random();
        self.inner
            .store
            .set_setting(TELEMETRY_INSTALL_ID, id.to_string())
            .await?;
        Ok(id)
    }

    async fn last_reported_day(&self) -> Result<Option<Date>> {
        let s = self.inner.store.setting(LAST_REPORTED_DAY).await?;
        Ok(s.as_deref().and_then(ReportDay::parse).map(|d| d.0))
    }

    async fn mark_reported(&self, day: Date) -> Result<()> {
        Ok(self
            .inner
            .store
            .set_setting(LAST_REPORTED_DAY, ReportDay(day).to_string())
            .await?)
    }

    /// The day the next report will cover: the previous day if it has not
    /// been reported yet and has counts (as [`tick`](Self::tick) decides),
    /// otherwise today.
    async fn next_report_day(&self) -> Result<Date> {
        let today = self.today();
        let yesterday = yesterday_of(today);
        let due = match self.last_reported_day().await? {
            Some(last) if last >= yesterday => false,
            _ => has_counts(&self.inner.store.counters(yesterday).await?),
        };
        Ok(if due { yesterday } else { today })
    }

    async fn report_for(&self, day: Date) -> Result<Report> {
        let counters = self.inner.store.counters(day).await?;
        Ok(Report::from_counters(
            self.install_id().await?,
            day,
            &counters,
        ))
    }

    /// The report that would be sent next, as it stands now.
    pub async fn next_report(&self) -> Result<Report> {
        let day = self.next_report_day().await?;
        self.report_for(day).await
    }

    /// `telemetry/status`.
    pub async fn status(&self) -> Result<TelemetryStatusResult> {
        let store = &self.inner.store;
        let setting = store.setting(TELEMETRY_ENABLED).await?;
        let enabled = self.is_enabled();
        let endpoint = self.inner.config.endpoint.as_ref().map(|u| u.to_string());
        let reason = match (self.inner.env.forced_off, setting) {
            (Some(by), _) => by.reason().to_owned(),
            (None, Some(true)) if endpoint.is_none() => {
                "on, but no endpoint is configured, so nothing is sent".to_owned()
            }
            (None, Some(true)) => "on: enabled in settings".to_owned(),
            (None, Some(false)) => "off: turned off in settings".to_owned(),
            (None, None) => "off by default".to_owned(),
        };
        let last_day = self
            .last_reported_day()
            .await?
            .map(|d| ReportDay(d).to_string());
        Ok(TelemetryStatusResult {
            enabled,
            reason,
            endpoint,
            last_report_at: store.last_telemetry_report_at().await?,
            detail: Some(json!({
                "setting": setting.unwrap_or(false),
                "forced_off": self.inner.env.forced_off.is_some(),
                "prompted": self.prompted().await?,
                "last_reported_day": last_day,
            })),
        })
    }

    /// `telemetry/set`: turns telemetry on or off and marks the prompt as
    /// answered. Switching off, or on from off, clears all counters, so
    /// nothing from before the switch is ever reported; turning it on while
    /// already on keeps today's counts.
    pub async fn set(&self, enabled: bool) -> Result<TelemetryStatusResult> {
        let mut failure = self.inner.send.lock().await;
        let store = &self.inner.store;
        let was_on = self.is_enabled();
        if !enabled {
            self.inner.enabled.store(false, Ordering::Release);
        }
        store.set_setting(TELEMETRY_ENABLED, enabled).await?;
        store.set_setting(TELEMETRY_PROMPTED, true).await?;
        // Switching on again while on keeps today's counts.
        if !(enabled && was_on) {
            store.delete_all_counters().await?;
            *failure = None;
        }
        if enabled && !was_on {
            self.install_id().await?;
            // The first report covers the day it was switched on (counted
            // from the switch, since counters were just cleared), never a
            // day before it.
            let yesterday = yesterday_of(self.today());
            let last = self.last_reported_day().await?;
            if last.is_none_or(|l| l < yesterday) {
                self.mark_reported(yesterday).await?;
            }
            let effective = self.inner.env.forced_off.is_none();
            self.inner.enabled.store(effective, Ordering::Release);
        }
        drop(failure);
        self.status().await
    }

    /// `telemetry/reset_id`: replaces the install id with a new random one.
    pub async fn reset_id(&self) -> Result<TelemetryStatusResult> {
        let id = self.inner.id.lock().await;
        self.inner
            .store
            .set_setting(TELEMETRY_INSTALL_ID, InstallId::random().to_string())
            .await?;
        drop(id);
        self.status().await
    }

    /// `telemetry/preview`: exactly the JSON the next report would contain.
    /// Works whether telemetry is on or off and with no endpoint.
    pub async fn preview(&self) -> Result<TelemetryPreviewResult> {
        Ok(TelemetryPreviewResult {
            report: self.next_report().await?.to_value()?,
        })
    }

    /// `telemetry/log`: every report sent from this server, newest first.
    pub async fn log(&self, params: TelemetryLogParams) -> Result<TelemetryLogResult> {
        Ok(self
            .inner
            .store
            .telemetry_log(params.cursor, params.limit)
            .await?)
    }

    /// Sends the previous day's report if it is due. At most one report per
    /// day; a failure waits `retry_after` before the next attempt.
    pub async fn tick(&self) -> Result<SendOutcome> {
        let mut failure = self.inner.send.lock().await;
        if !self.is_enabled() {
            return Ok(SendOutcome::Off);
        }
        let store = &self.inner.store;
        let now = self.inner.clock.now();
        let today = day_of(now);
        let yesterday = yesterday_of(today);
        // Only the previous day and today are ever kept.
        store.delete_counters_before(yesterday).await?;

        let Some(endpoint) = self.inner.config.endpoint.clone() else {
            return Ok(SendOutcome::NoEndpoint);
        };
        if self
            .last_reported_day()
            .await?
            .is_some_and(|l| l >= yesterday)
        {
            return Ok(SendOutcome::NotDue);
        }
        if let Some(at) = *failure
            && now < at + self.inner.config.retry_after
        {
            return Ok(SendOutcome::Backoff);
        }

        if !has_counts(&store.counters(yesterday).await?) {
            self.mark_reported(yesterday).await?;
            return Ok(SendOutcome::NothingToReport { day: yesterday });
        }

        let report = self.report_for(yesterday).await?;
        let value = report.to_value()?;
        let body = serde_json::to_vec(&value)?;
        // Mark the day reported before sending, so that neither a store
        // error after a successful send nor the task being cancelled
        // mid-send can make the same day go out twice. A failed send undoes
        // the mark.
        let previous = self.inner.store.setting(LAST_REPORTED_DAY).await?;
        self.mark_reported(yesterday).await?;
        match self.inner.transport.send(&endpoint, body).await {
            Ok(()) => {
                *failure = None;
                store
                    .append_telemetry_report(Timestamp::from(now), value)
                    .await?;
                store.delete_counters_before(today).await?;
                Ok(SendOutcome::Sent {
                    day: yesterday,
                    report: Box::new(report),
                })
            }
            Err(error) => {
                *failure = Some(now);
                match previous {
                    Some(p) => store.set_setting(LAST_REPORTED_DAY, p).await?,
                    None => {
                        store.clear_setting(LAST_REPORTED_DAY).await?;
                    }
                }
                Ok(SendOutcome::Failed {
                    day: yesterday,
                    error,
                })
            }
        }
    }

    /// The background loop: [`tick`](Self::tick) now and then every
    /// `check_interval` (at least [`MIN_CHECK_INTERVAL`]). Runs until the
    /// task is dropped or aborted; spawn it once per server.
    pub async fn run(self) {
        let interval = self.inner.config.check_interval.max(MIN_CHECK_INTERVAL);
        loop {
            match self.tick().await {
                Ok(SendOutcome::Sent { day, .. }) => {
                    tracing::info!(day = %ReportDay(day), "telemetry report sent");
                }
                Ok(SendOutcome::Failed { day, error }) => {
                    tracing::debug!(day = %ReportDay(day), %error, "telemetry report not sent");
                }
                Ok(_) => {}
                Err(e) => tracing::debug!(error = %e, "telemetry check failed"),
            }
            tokio::time::sleep(interval).await;
        }
    }
}
