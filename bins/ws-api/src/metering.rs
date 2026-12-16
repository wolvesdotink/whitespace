//! Usage metering of hosted storage: how the bytes the hub's provider
//! stores and serves reach the costs module.
//!
//! The provider is not a module, so it hands its usage to a
//! [`UsageSink`]. [`OutboxSink`] is the hub's: it publishes
//! `usage.recorded` events through the outbox, in the provider's metering
//! transaction, and the costs module adds them up in the worker. The
//! provider's step and the events commit together or not at all.
//!
//! [`Meter`] runs a metering step every `WS_STORAGE_METER_INTERVAL_SECS`,
//! the first at start, and one more at shutdown. A crash loses the bytes
//! served since the last step, at most one interval; stored bytes lose
//! nothing, see `ws_storage`'s metering docs.
//!
//! No log line here names an account or a content id: an error is logged
//! by its kind only.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use sqlx::{Postgres, Transaction};
use tracing::{debug, warn};
use ws_core::{AccountStanding, PlatformEntry, Standing, UsageEntry, UsageRecorded};
use ws_protocol::AccountId;
use ws_storage::{
    METERING_SOURCE, Metered, SinkError, SinkFuture, StorageError, UsageReport, UsageSink,
};

/// Publishes a metering step's usage through the outbox, leaving out
/// every account that is not active.
///
/// It locks the standing of every account the report charges first, in
/// the step's transaction, as every write that names an account must
/// (`ws_core::erase_account`): a deletion then either committed before,
/// and the account is left out, or waits until the step committed, and
/// the costs module's erasure finds what it wrote. So no event names an
/// account after its erasure finished.
pub struct OutboxSink {
    standing: Arc<dyn AccountStanding>,
}

impl OutboxSink {
    /// A sink that asks `standing` whether an account was deleted.
    pub fn new(standing: impl AccountStanding) -> Self {
        Self {
            standing: Arc::new(standing),
        }
    }
}

async fn record(
    standing: &dyn AccountStanding,
    tx: &mut Transaction<'static, Postgres>,
    report: &UsageReport,
) -> Result<(), SinkError> {
    let mut accounts: Vec<AccountId> = report.accounts.iter().map(|(a, _, _, _)| *a).collect();
    accounts.sort_unstable();
    accounts.dedup();
    let standings = if accounts.is_empty() {
        Vec::new()
    } else {
        standing
            .lock_standing(tx, &accounts)
            .await
            .map_err(|err| match err {
                ws_core::LookupError::Database(err) => ws_core::loggable_database_error(&err),
                other => other.to_string(),
            })?
    };
    if standings.len() != accounts.len() {
        return Err("the account standing answered for other accounts".into());
    }
    let active: Vec<AccountId> = accounts
        .iter()
        .zip(&standings)
        .filter(|(_, standing)| **standing == Standing::Active)
        .map(|(account, _)| *account)
        .collect();
    let entries: Vec<UsageEntry> = report
        .accounts
        .iter()
        .filter(|(account, _, _, _)| active.binary_search(account).is_ok())
        .map(|(account, day, kind, amount)| UsageEntry::new(account, *day, *kind, *amount))
        .collect();
    let platform: Vec<PlatformEntry> = report
        .platform
        .iter()
        .map(|(day, kind, amount)| PlatformEntry::new(*day, *kind, *amount))
        .collect();
    for event in UsageRecorded::batches(METERING_SOURCE, entries, platform) {
        ws_core::publish(tx, &event)
            .await
            .map_err(|err| ws_core::loggable_error(&err))?;
    }
    Ok(())
}

impl UsageSink for OutboxSink {
    fn record<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        report: &'a UsageReport,
    ) -> SinkFuture<'a> {
        Box::pin(record(self.standing.as_ref(), tx, report))
    }
}

/// What a log line may say about a failed metering step.
pub fn loggable(error: &StorageError) -> String {
    match error {
        StorageError::Database(err) => ws_core::loggable_database_error(err),
        other => other.to_string(),
    }
}

/// The future of one metering step.
pub type MeterFuture = Pin<Box<dyn Future<Output = Result<Metered, StorageError>> + Send>>;

/// The metering of the running provider: a task that runs a step every
/// interval, and a way to run one now.
pub struct Meter {
    step: Arc<dyn Fn() -> MeterFuture + Send + Sync>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Meter {
    /// Starts a task that runs `step` every `interval`, the first time at
    /// once. A failed step is logged by its kind; its served bytes wait
    /// for the next step.
    pub fn start(step: Arc<dyn Fn() -> MeterFuture + Send + Sync>, interval: Duration) -> Self {
        let looped = Arc::clone(&step);
        let task = tokio::spawn(async move {
            let mut ticks = tokio::time::interval(interval);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticks.tick().await;
                match looped().await {
                    Ok(metered) => {
                        debug!(?metered.interval, metered.stored_accounts, "usage metered")
                    }
                    Err(error) => warn!(error = %loggable(&error), "metering usage failed"),
                }
            }
        });
        Self {
            step,
            task: Some(task),
        }
    }

    /// Runs one step now, next to the task's own.
    ///
    /// # Errors
    ///
    /// The step's error.
    pub async fn now(&self) -> Result<Metered, StorageError> {
        (self.step)().await
    }

    /// Stops the task and runs a last step, so a clean shutdown loses no
    /// served bytes. Waits at most `limit` for it.
    pub async fn stop(mut self, limit: Duration) {
        if let Some(task) = self.task.take() {
            task.abort();
            // The task holds a clone of the provider; wait until it is gone.
            let _ = task.await;
        }
        match tokio::time::timeout(limit, (self.step)()).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => warn!(error = %loggable(&error), "the last metering step failed"),
            Err(_) => warn!("the last metering step did not finish in time"),
        }
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

impl std::fmt::Debug for Meter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Meter").finish_non_exhaustive()
    }
}
