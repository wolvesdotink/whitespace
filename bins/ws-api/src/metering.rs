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
//! and no hold that recovery or a renewal raises for the time before it.
//! If it fails every try, the hub logs the error and starts anyway
//! ([`start_without_first_step`]); the downtime is then charged by the
//! next step that succeeds, after recovery changed holds, which costs an
//! error of at most the time from the last step before the downtime to
//! the next step that succeeds, for each hold that changed.
//! [`Meter`] then runs a step every `WS_STORAGE_METER_INTERVAL_SECS`, and
//! one more at shutdown. A crash loses the served bytes counted since the
//! last step that committed: one interval while steps succeed, more while
//! they fail. Stored bytes lose nothing, see `ws_storage`'s metering docs.
//!
//! Two limits bound a step: `WS_STORAGE_METER_READ_TIMEOUT_MS` the read of
//! the holds, and `WS_STORAGE_METER_LOCK_TIMEOUT_MS` the part that holds
//! account standings, see [`OutboxSink`]. A step that runs past either
//! fails with [`StorageError::MeteringTimedOut`] and is logged as the
//! error "metering step was cancelled or exceeded its statement timeout"
//! with the setting to raise, once for each failed step, so the error
//! repeats every interval while steps keep failing. A first step that
//! fails every try logs the same words and that the hub starts without
//! it.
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
use tracing::{debug, error, warn};
use ws_core::{AccountStanding, PlatformEntry, Standing, UsageEntry, UsageRecorded};
use ws_protocol::AccountId;
use ws_storage::{
    METERING_SOURCE, Metered, MeteringPart, SinkError, SinkFuture, SinkTimedOut, StorageError,
    UsageReport, UsageSink,
};

/// Publishes a metering step's usage through the outbox, leaving out
/// every account but those of active people and of organisations.
///
/// It locks the standing of every account the report charges first, in
/// the step's transaction, as every write that names an account must
/// (`ws_core::erase_account`): a deletion then either committed before,
/// and the account is left out, or waits until the step committed, and
/// the costs module's erasure finds what it wrote. So no event names an
/// account after its erasure finished.
///
/// # How long it holds the standings
///
/// Right before the lock, the sink arms the server's `transaction_timeout`
/// with its limit (`WS_STORAGE_METER_LOCK_TIMEOUT_MS`, 3 seconds by
/// default) and sets `statement_timeout` to the same value. From then on
/// the step runs four statements (the lock, the read of deleted accounts,
/// the publish of every event and the move of the metering cursor) and its
/// commit, and the server ends the transaction, and the session with it,
/// when the limit passes, also while the hub process is between two
/// statements or no longer talks to the server. So the step holds the
/// standings for at most that limit, which the configuration keeps at
/// least one second below the five seconds an account deletion waits for
/// a lock ([`crate::config::max_meter_lock_timeout`]). Postgres keeps the
/// transaction timer that `BEGIN` armed when the setting changes to
/// another positive value, so the sink clears it and sets its own in one
/// statement, as the account export does. A shorter limit the session
/// inherits stays in force.
///
/// A step that runs out of time commits nothing, fails with
/// [`StorageError::MeteringTimedOut`], and its served bytes wait for the
/// next step. All events go out in one statement, so the time does not
/// grow with the number of events beyond that statement's own work. The
/// lock and the publish do grow with the number of accounts the step
/// charges: `bins/ws-api/tests/metering.rs` shows that a step with
/// [`TESTED_HOLDERS`] accounts fits the default limit.
pub struct OutboxSink {
    standing: Arc<dyn AccountStanding>,
    limit: Duration,
}

/// How many charged accounts one metering step is tested for: 10,000.
pub const TESTED_HOLDERS: usize = 10_000;

impl OutboxSink {
    /// A sink that asks `standing` whether an account was deleted, and
    /// holds the standings for at most `limit`.
    pub fn new(standing: impl AccountStanding, limit: Duration) -> Self {
        Self {
            standing: Arc::new(standing),
            limit,
        }
    }
}

/// The SQLSTATEs of the server's time limits: `query_canceled`, which a
/// statement timeout raises, an idle transaction timeout and a transaction
/// timeout.
const TIMEOUT_STATES: [&str; 3] = ["57014", "25P03", "25P04"];

/// Whether `error` is one of the server's time limits.
fn is_timeout(error: &sqlx::Error) -> bool {
    match error {
        sqlx::Error::Database(db) => db
            .code()
            .is_some_and(|code| TIMEOUT_STATES.contains(&code.as_ref())),
        _ => false,
    }
}

/// What the sink returns for a failed statement: [`SinkTimedOut`] for a
/// time limit, else the error as a log line may hold it.
fn sink_error(error: &sqlx::Error) -> SinkError {
    if is_timeout(error) {
        Box::new(SinkTimedOut)
    } else {
        ws_core::loggable_database_error(error).into()
    }
}

/// Sets `statement_timeout` and `transaction_timeout` to `limit` from now
/// on, each unless the session already has a shorter one.
async fn arm(tx: &mut Transaction<'static, Postgres>, limit: Duration) -> Result<(), SinkError> {
    let millis = i64::try_from(limit.as_millis().clamp(1, i32::MAX as u128)).unwrap_or(1);
    let (statement, transaction): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT setting::bigint FROM pg_settings WHERE name = 'statement_timeout'), \
                (SELECT setting::bigint FROM pg_settings WHERE name = 'transaction_timeout')",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|err| sink_error(&err))?;
    // Zero means no limit.
    let longer = |inherited: i64| inherited == 0 || inherited > millis;
    let statement = if longer(statement) { millis } else { statement };
    let set = if longer(transaction) {
        sqlx::query(
            "SELECT set_config('statement_timeout', $1, true), \
                    set_config('transaction_timeout', '0', true), \
                    set_config('transaction_timeout', $2, true)",
        )
        .bind(statement.to_string())
        .bind(millis.to_string())
    } else {
        // The timer `BEGIN` armed with the shorter inherited value runs on.
        sqlx::query("SELECT set_config('statement_timeout', $1, true)").bind(statement.to_string())
    };
    set.execute(&mut **tx)
        .await
        .map_err(|err| sink_error(&err))?;
    Ok(())
}

async fn record(
    standing: &dyn AccountStanding,
    limit: Duration,
    tx: &mut Transaction<'static, Postgres>,
    report: &UsageReport,
) -> Result<(), SinkError> {
    let mut accounts: Vec<AccountId> = report.accounts.iter().map(|(a, _, _, _)| *a).collect();
    accounts.sort_unstable();
    accounts.dedup();
    // The limits last until the step's transaction ends, so they bound the
    // move of the cursor and the commit too.
    arm(tx, limit).await?;
    let standings = if accounts.is_empty() {
        Vec::new()
    } else {
        standing
            .lock_standing(tx, &accounts)
            .await
            .map_err(|err| match err {
                ws_core::LookupError::Database(err) => sink_error(&err),
                other => other.to_string().into(),
            })?
    };
    if standings.len() != accounts.len() {
        return Err("the account standing answered for other accounts".into());
    }
    let charged: Vec<AccountId> = accounts
        .iter()
        .zip(&standings)
        .filter(|(_, standing)| matches!(standing, Standing::Active | Standing::Organisation))
        .map(|(account, _)| *account)
        .collect();
    let entries: Vec<UsageEntry> = report
        .accounts
        .iter()
        .filter(|(account, _, _, _)| charged.binary_search(account).is_ok())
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
        .map_err(|err| match err {
            ws_core::Error::Database(err) => sink_error(&err),
            other => ws_core::loggable_error(&other).into(),
        })?;
    Ok(())
}

impl UsageSink for OutboxSink {
    fn record<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        report: &'a UsageReport,
    ) -> SinkFuture<'a> {
        Box::pin(record(self.standing.as_ref(), self.limit, tx, report))
    }
}

/// What a log line may say about a failed metering step.
pub fn loggable(error: &StorageError) -> String {
    match error {
        StorageError::Database(err) => ws_core::loggable_database_error(err),
        other => other.to_string(),
    }
}

/// The setting that bounds `part` of a metering step.
pub fn timeout_setting(part: MeteringPart) -> &'static str {
    match part {
        MeteringPart::Read => crate::config::METER_READ_TIMEOUT,
        _ => crate::config::METER_LOCK_TIMEOUT,
    }
}

/// What a log line says about a failed metering step. A step that the
/// server ended names the setting to raise: the server reports a
/// cancelled statement and one past its statement timeout with the same
/// code, so the words fit both.
pub fn failure_message(error: &StorageError) -> String {
    match error {
        StorageError::MeteringTimedOut(part) => {
            let setting = timeout_setting(*part);
            let bound = match part {
                MeteringPart::Read => String::new(),
                _ => format!(
                    ", up to {} milliseconds",
                    crate::config::max_meter_lock_timeout().as_millis()
                ),
            };
            format!(
                "metering step was cancelled or exceeded its statement timeout in {part}; if it \
                 ran out of time, raise {setting}{bound}"
            )
        }
        other => format!("metering step failed: {}", loggable(other)),
    }
}

/// Whether a failed first metering step stops the start: only when this
/// process does not hold the provider state, which recovery and every
/// request need too. Any other failure, such as a step past its time
/// limit, a failing sink or a database error in the step, is logged and
/// the hub starts without the step (see [`start_without_first_step`]).
pub fn stops_start(error: &StorageError) -> bool {
    matches!(
        error,
        StorageError::StateLost
            | StorageError::StateClaimed
            | StorageError::StateOwned
            | StorageError::StateMismatch(_)
    )
}

/// The error the hub logs when it starts after its first metering step
/// failed every try.
pub fn start_without_first_step(error: &StorageError) -> String {
    format!(
        "{}. The hub starts without a first metering step: restart recovery runs before the \
         downtime is charged, and the metering task keeps trying every interval",
        failure_message(error)
    )
}

/// Logs a failed metering step as an error that names the setting to raise
/// when the server ended the step. A step that another step raced is only
/// a warning: the next step charges its time.
fn log_failure(error: &StorageError) {
    match error {
        StorageError::MeteringRaced => warn!("{}", failure_message(error)),
        other => error!("{}", failure_message(other)),
    }
}

/// The future of one metering step.
pub type MeterFuture = Pin<Box<dyn Future<Output = Result<Metered, StorageError>> + Send>>;

/// One metering step, as [`Meter`] runs it.
pub type MeterStep = Arc<dyn Fn() -> MeterFuture + Send + Sync>;

/// How often [`first_step`] tries at start: five times.
pub const FIRST_STEP_ATTEMPTS: u32 = 5;

/// The pause after the first failed try of [`first_step`] at start: one
/// second, doubled after each further failure.
pub const FIRST_STEP_PAUSE: Duration = Duration::from_secs(1);

/// Runs the first metering step of a start, trying up to `attempts` times
/// with a pause that starts at `pause` and doubles after each failure,
/// and logs each failed try. The hub runs it before restart recovery, and
/// before it serves, renews leases or sweeps.
///
/// # Errors
///
/// The error of the last attempt, at once for an error that
/// [`stops_start`]. The hub starts anyway after any other error, see
/// [`start_without_first_step`].
pub async fn first_step(
    step: &MeterStep,
    attempts: u32,
    mut pause: Duration,
) -> Result<Metered, StorageError> {
    let mut attempt = 1;
    loop {
        match step().await {
            Ok(metered) => return Ok(metered),
            Err(error) if attempt < attempts && !stops_start(&error) => {
                log_failure(&error);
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
    /// interval from now: [`first_step`] ran or tried the step of the
    /// start. Each failed step is logged as an error by its kind, so the
    /// error repeats every interval while steps fail; its served bytes
    /// wait for the next step.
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
                    Err(error) => log_failure(&error),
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
    /// step. A last step that another step raced is tried once more. Waits
    /// at most `limit` for all of it, so a clean shutdown loses no served
    /// bytes unless those steps take longer or requests are still running
    /// when the shutdown deadline passes. A step that outlasts `limit`
    /// goes on in its own task: aborting the loop does not stop it.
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
                    log_failure(&error);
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

    #[test]
    fn a_step_that_ran_out_of_time_names_the_setting() {
        let locked = failure_message(&StorageError::MeteringTimedOut(MeteringPart::Sink));
        assert!(
            locked.starts_with("metering step was cancelled or exceeded its statement timeout"),
            "{locked}"
        );
        assert!(locked.contains("raise WS_STORAGE_METER_LOCK_TIMEOUT_MS, up to 4000"));
        let read = failure_message(&StorageError::MeteringTimedOut(MeteringPart::Read));
        assert!(read.starts_with("metering step was cancelled or exceeded its statement timeout"));
        assert!(
            read.contains("raise WS_STORAGE_METER_READ_TIMEOUT_MS"),
            "{read}"
        );
        assert_eq!(
            failure_message(&StorageError::MeteringRaced),
            "metering step failed: another metering step ran at the same time"
        );
        // A start without its first step says so, with the cause.
        let start = start_without_first_step(&StorageError::MeteringTimedOut(MeteringPart::Sink));
        assert!(start.starts_with(&locked), "{start}");
        assert!(
            start.contains("The hub starts without a first metering step"),
            "{start}"
        );
    }

    #[test]
    fn only_a_lost_claim_stops_the_start() {
        for error in [
            StorageError::StateLost,
            StorageError::StateClaimed,
            StorageError::StateOwned,
            StorageError::StateMismatch("the state belongs to another provider"),
        ] {
            assert!(stops_start(&error), "{error}");
        }
        for error in [
            StorageError::MeteringTimedOut(MeteringPart::Sink),
            StorageError::MeteringTimedOut(MeteringPart::Read),
            StorageError::Metering("the outbox is down".to_owned()),
            StorageError::MeteringRaced,
            StorageError::Database(sqlx::Error::PoolTimedOut),
        ] {
            assert!(!stops_start(&error), "{error}");
        }
    }

    /// Log lines, as an operator reads them, while the guard lives.
    fn capture() -> (Arc<Mutex<Vec<u8>>>, tracing::subscriber::DefaultGuard) {
        #[derive(Clone)]
        struct Lines(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Lines {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let lines = Arc::new(Mutex::new(Vec::new()));
        let writer = Lines(Arc::clone(&lines));
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        (lines, tracing::subscriber::set_default(subscriber))
    }

    fn errors(lines: &Mutex<Vec<u8>>, words: &str) -> usize {
        String::from_utf8_lossy(&lines.lock().unwrap())
            .lines()
            .filter(|line| line.contains("ERROR") && line.contains(words))
            .count()
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn failed_steps_log_an_error_each_time() {
        let (lines, _guard) = capture();
        let timed_out = || Err(StorageError::MeteringTimedOut(MeteringPart::Sink));
        let (scripted, _) = Scripted::new(false, (0..8).map(|_| timed_out()).collect());
        let step = scripted.step();
        let first = first_step(&step, FIRST_STEP_ATTEMPTS, FIRST_STEP_PAUSE).await;
        assert!(
            matches!(first, Err(StorageError::MeteringTimedOut(_))),
            "{first:?}"
        );
        let setting = "raise WS_STORAGE_METER_LOCK_TIMEOUT_MS";
        // Each failed try but the last, which the start logs itself.
        assert_eq!(errors(&lines, setting), 4);

        // The task logs each failed step: three intervals, three errors.
        let meter = Meter::start(step, Duration::from_secs(60));
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_secs(60)).await;
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
        }
        assert_eq!(*scripted.calls.lock().unwrap(), 8);
        assert_eq!(errors(&lines, setting), 7);
        drop(meter);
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
