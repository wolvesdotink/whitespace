//! Usage metering of hosted storage: how the bytes the hub's provider
//! stores and serves reach the costs module.
//!
//! The provider is not a module, so it hands its usage to a
//! [`UsageSink`]. [`OutboxSink`] is the hub's: it publishes
//! `usage.recorded` events through the outbox, in the provider's metering
//! transaction, and the costs module adds them up in the worker. The
//! provider's step and the events commit together or not at all.
//!
//! [`first_step`] runs the first step at start, before restart recovery
//! and before the hub serves, renews leases or sweeps, so the first step
//! after a downtime charges every hold that ended meanwhile up to its end,
//! and no hold that recovery or a renewal raises for the time before it. [`Meter`] then runs a step every
//! `WS_STORAGE_METER_INTERVAL_SECS`, and one more at shutdown. A crash
//! loses the served bytes counted since the last step that committed: one
//! interval while steps succeed, more while they fail. Stored bytes lose
//! nothing, see `ws_storage`'s metering docs.
//!
//! No log line here names an account or a content id: an error is logged
//! by its kind only.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use sqlx::{Postgres, Transaction};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};
use ws_core::{AccountStanding, PlatformEntry, Standing, UsageEntry, UsageRecorded};
use ws_protocol::AccountId;
use ws_storage::{
    METERING_SOURCE, Metered, SinkError, SinkFuture, StorageError, UsageReport, UsageSink,
};

/// How long each statement may run from the moment the sink locks account
/// standings to the end of the step: one second. The step runs three such
/// statements after the lock (the lock itself, the publish of every event
/// and the move of the metering cursor), so it holds the standings for
/// about three seconds at most, below the five seconds an account
/// deletion waits for a lock. A step that runs out of time fails and
/// commits nothing; its served bytes wait for the next step.
pub const SINK_STATEMENT_TIMEOUT: Duration = Duration::from_secs(1);

/// Publishes a metering step's usage through the outbox, leaving out
/// every account that is not active.
///
/// It locks the standing of every account the report charges first, in
/// the step's transaction, as every write that names an account must
/// (`ws_core::erase_account`): a deletion then either committed before,
/// and the account is left out, or waits until the step committed, and
/// the costs module's erasure finds what it wrote. So no event names an
/// account after its erasure finished.
///
/// From the lock on, every statement of the step runs under
/// [`SINK_STATEMENT_TIMEOUT`], and all events go out in one statement, so
/// a slow step never makes a deletion wait past its lock timeout.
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
    // `SET LOCAL` lasts until the step's transaction ends, so it bounds
    // the move of the cursor and the commit's statements too.
    let millis = SINK_STATEMENT_TIMEOUT.as_millis();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "SET LOCAL statement_timeout = {millis}"
    )))
    .execute(&mut **tx)
    .await
    .map_err(|err| ws_core::loggable_database_error(&err))?;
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
    let events = UsageRecorded::batches(METERING_SOURCE, entries, platform);
    ws_core::publish_all(tx, &events)
        .await
        .map_err(|err| ws_core::loggable_error(&err))?;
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

/// One metering step, as [`Meter`] runs it.
pub type MeterStep = Arc<dyn Fn() -> MeterFuture + Send + Sync>;

/// How often [`first_step`] tries at start: five times.
pub const FIRST_STEP_ATTEMPTS: u32 = 5;

/// Runs the first metering step of a start, trying up to `attempts` times
/// with a pause that starts at `pause` and doubles after each failure.
/// The hub runs it before restart recovery, and before it serves, renews
/// leases or sweeps.
///
/// # Errors
///
/// The error of the last attempt. The hub does not serve then.
pub async fn first_step(
    step: &MeterStep,
    attempts: u32,
    mut pause: Duration,
) -> Result<Metered, StorageError> {
    let mut attempt = 1;
    loop {
        match step().await {
            Ok(metered) => return Ok(metered),
            Err(error) if attempt < attempts => {
                warn!(error = %loggable(&error), attempt, "the first metering step failed");
                tokio::time::sleep(pause).await;
                pause = pause.saturating_mul(2);
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// The metering of the running provider: a task that runs a step every
/// interval, and a way to run one now.
pub struct Meter {
    step: MeterStep,
    stopping: CancellationToken,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Meter {
    /// Starts a task that runs `step` every `interval`, the first time one
    /// interval from now: [`first_step`] ran the step of the start. A
    /// failed step is logged by its kind; its served bytes wait for the
    /// next step.
    pub fn start(step: MeterStep, interval: Duration) -> Self {
        let looped = Arc::clone(&step);
        let stopping = CancellationToken::new();
        let stopped = stopping.clone();
        let task = tokio::spawn(async move {
            let mut ticks = tokio::time::interval_at(Instant::now() + interval, interval);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    () = stopped.cancelled() => break,
                    _ = ticks.tick() => {}
                }
                // A step that started runs to its end, also when `stop` is
                // called meanwhile: `stop` waits for it.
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
            stopping,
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

    /// Stops the task, waits for a step it is running, and runs a last
    /// step, so a clean shutdown loses no served bytes, unless requests
    /// are still running when the shutdown deadline passes. A last step
    /// that another step raced is tried once more. Waits at most `limit`
    /// for all of it.
    pub async fn stop(mut self, limit: Duration) {
        let deadline = Instant::now() + limit;
        self.stopping.cancel();
        if let Some(mut task) = self.task.take() {
            // The step in flight would race the last step, and the loser
            // would put its served bytes back into memory that is about to
            // go. So it ends first.
            if tokio::time::timeout_at(deadline, &mut task).await.is_err() {
                warn!("the metering step in flight did not finish in time");
                task.abort();
            }
        }
        for attempt in 1..=2 {
            match tokio::time::timeout_at(deadline, (self.step)()).await {
                Ok(Ok(_)) => return,
                Ok(Err(StorageError::MeteringRaced)) if attempt == 1 => {}
                Ok(Err(error)) => {
                    warn!(error = %loggable(&error), "the last metering step failed");
                    return;
                }
                Err(_) => {
                    warn!("the last metering step did not finish in time");
                    return;
                }
            }
        }
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        self.stopping.cancel();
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

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tokio::sync::{Notify, oneshot};

    use super::*;

    /// A step that records each call, blocks the first call until the test
    /// releases it, and answers from `results` in order, then `Ok`.
    struct Scripted {
        log: Mutex<Vec<String>>,
        calls: Mutex<u32>,
        entered: Notify,
        release: Mutex<Option<oneshot::Receiver<()>>>,
        results: Mutex<Vec<Result<Metered, StorageError>>>,
    }

    impl Scripted {
        fn new(
            block_first: bool,
            results: Vec<Result<Metered, StorageError>>,
        ) -> (Arc<Self>, Option<oneshot::Sender<()>>) {
            let (tx, rx) = oneshot::channel();
            let scripted = Arc::new(Self {
                log: Mutex::new(Vec::new()),
                calls: Mutex::new(0),
                entered: Notify::new(),
                release: Mutex::new(block_first.then_some(rx)),
                results: Mutex::new(results),
            });
            (scripted, block_first.then_some(tx))
        }

        fn step(self: &Arc<Self>) -> MeterStep {
            let scripted = Arc::clone(self);
            Arc::new(move || {
                let scripted = Arc::clone(&scripted);
                Box::pin(async move {
                    let call = {
                        let mut calls = scripted.calls.lock().unwrap();
                        *calls += 1;
                        *calls
                    };
                    scripted.log.lock().unwrap().push(format!("start {call}"));
                    let release = scripted.release.lock().unwrap().take();
                    if let Some(release) = release {
                        scripted.entered.notify_one();
                        let _ = release.await;
                    }
                    scripted.log.lock().unwrap().push(format!("end {call}"));
                    let mut results = scripted.results.lock().unwrap();
                    if results.is_empty() {
                        Ok(Metered::default())
                    } else {
                        results.remove(0)
                    }
                })
            })
        }

        fn log(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn stop_waits_for_the_step_in_flight_before_the_last_one() {
        let (scripted, release) = Scripted::new(true, Vec::new());
        let meter = Meter::start(scripted.step(), Duration::from_secs(60));
        // The task's first step starts after one interval, and blocks.
        scripted.entered.notified().await;
        assert_eq!(scripted.log(), ["start 1"]);

        let stopping = tokio::spawn(meter.stop(Duration::from_secs(3600)));
        // Give `stop` every chance to run a step of its own.
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
        assert_eq!(
            scripted.log(),
            ["start 1"],
            "the last step ran beside the first"
        );
        let _ = release.map(|release| release.send(()));
        stopping.await.unwrap();
        assert_eq!(scripted.log(), ["start 1", "end 1", "start 2", "end 2"]);
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn a_raced_last_step_is_tried_once_more() {
        let (scripted, _) = Scripted::new(
            false,
            vec![
                Err(StorageError::MeteringRaced),
                Err(StorageError::MeteringRaced),
            ],
        );
        // An interval longer than the test, so only the last step runs.
        let meter = Meter::start(scripted.step(), Duration::from_secs(86_400));
        meter.stop(Duration::from_secs(10)).await;
        assert_eq!(scripted.log(), ["start 1", "end 1", "start 2", "end 2"]);
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn the_first_step_is_tried_until_it_succeeds() {
        let failed = || Err(StorageError::Metering("down".to_owned()));
        let (scripted, _) = Scripted::new(false, vec![failed(), failed()]);
        let metered = first_step(
            &scripted.step(),
            FIRST_STEP_ATTEMPTS,
            Duration::from_secs(1),
        )
        .await;
        assert!(metered.is_ok(), "{metered:?}");
        assert_eq!(*scripted.calls.lock().unwrap(), 3);

        let (scripted, _) =
            Scripted::new(false, (0..FIRST_STEP_ATTEMPTS).map(|_| failed()).collect());
        let metered = first_step(
            &scripted.step(),
            FIRST_STEP_ATTEMPTS,
            Duration::from_secs(1),
        )
        .await;
        assert!(
            matches!(metered, Err(StorageError::Metering(_))),
            "{metered:?}"
        );
        assert_eq!(*scripted.calls.lock().unwrap(), FIRST_STEP_ATTEMPTS);
    }
}
