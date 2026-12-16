//! Liveness and readiness endpoints for load balancers and orchestrators.

use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::Serialize;
use tokio::sync::watch;
use tracing::warn;
use utoipa::ToSchema;
use ws_core::{AppState, Problem};

use crate::rate_limit::Clock;

/// How long the readiness check waits for the database. Short, because a
/// probe that hangs is no better than one that fails.
const READY_TIMEOUT: Duration = Duration::from_secs(2);

/// How long a readiness result answers probes before the database is
/// asked again. The same for a success and a failure.
pub const READY_MAX_AGE: Duration = Duration::from_secs(1);

/// Why the database is not ready: the detail the probe answers with, and
/// the reason for the log line.
#[derive(Debug)]
pub struct Unready {
    detail: &'static str,
    reason: String,
}

/// The detail of a check that ended without a result, because it panicked
/// or the runtime dropped it.
const UNFINISHED: &str = "The readiness check did not finish.";

/// The result of one readiness check: `Ok` or the detail of the failure.
type Outcome = Result<(), &'static str>;

/// The last readiness result, shared by every probe of the process.
///
/// The probes have no rate limit by default, so a flood of them must not
/// reach the database. A probe answers from a result at most
/// [`READY_MAX_AGE`] old. When the result is older, the first probe starts
/// the check in a task of its own and every probe waits for that task and
/// shares its result. A probe that goes away does not cancel the check, so
/// at most one check runs at a time, a new one starts only once the last
/// result is [`READY_MAX_AGE`] old, and the log gets at most one line per
/// check.
pub struct Readiness {
    shared: Arc<Shared>,
}

struct Shared {
    clock: Arc<dyn Clock>,
    state: Mutex<Status>,
}

#[derive(Default)]
struct Status {
    /// When the last check ended, by the clock, and its result.
    last: Option<(Duration, Outcome)>,
    /// The result of the check that runs now, once it ends.
    running: Option<watch::Receiver<Option<Outcome>>>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, Status> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The end of a running check. Dropped when the task ends, also by a
/// panic or by the runtime shutting down, so the probes that wait always
/// get a result and the next probe after [`READY_MAX_AGE`] can start a new
/// check.
struct Running {
    shared: Arc<Shared>,
    done: watch::Sender<Option<Outcome>>,
    result: Option<Outcome>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let result = self.result.take().unwrap_or_else(|| {
            warn!(reason = "did not finish", "readiness check failed");
            Err(UNFINISHED)
        });
        {
            let mut state = self.shared.state();
            // Aged from when the check ended, so a slow check is not asked
            // again at once.
            state.last = Some((self.shared.clock.now(), result));
            state.running = None;
        }
        self.done.send_replace(Some(result));
    }
}

impl Readiness {
    /// No result yet, ages read from `clock`.
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            shared: Arc::new(Shared {
                clock,
                state: Mutex::new(Status::default()),
            }),
        }
    }

    /// The readiness result: the last one if it is younger than
    /// [`READY_MAX_AGE`], or the result of the check that runs now, or of
    /// `run`, which this call then starts in a task of its own. `run` runs
    /// only when no check runs and the last result is too old, so never
    /// twice at once. A failure is logged once, when the check returns it.
    /// The task ends with the check, so `run` must bound its own time.
    ///
    /// # Errors
    ///
    /// The detail of the failure, if the database is not ready.
    pub async fn check<F, Fut>(&self, run: F) -> Outcome
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<(), Unready>> + Send + 'static,
    {
        let (mut done, start) = {
            let mut state = self.shared.state();
            if let Some((at, result)) = state.last
                && self.shared.clock.now().saturating_sub(at) < READY_MAX_AGE
            {
                return result;
            }
            match &state.running {
                Some(done) => (done.clone(), None),
                None => {
                    let (sender, done) = watch::channel(None);
                    state.running = Some(done.clone());
                    (done, Some(sender))
                }
            }
        };
        // Spawned after the lock is let go: a runtime that shuts down drops
        // the task at once, and its `Running` takes the lock.
        if let Some(sender) = start {
            let running = Running {
                shared: Arc::clone(&self.shared),
                done: sender,
                result: None,
            };
            let check = run();
            tokio::spawn(async move {
                // Moved whole: assigning its `result` field alone would
                // capture only that field, a copy, and drop `running` here.
                let mut running = running;
                let result = check.await.map_err(|unready| {
                    warn!(reason = %unready.reason, "readiness check failed");
                    unready.detail
                });
                running.result = Some(result);
            });
        }
        // `Running` always sends before it lets go of the sender.
        done.wait_for(Option::is_some)
            .await
            .map_or(Err(UNFINISHED), |result| {
                (*result).unwrap_or(Err(UNFINISHED))
            })
    }
}

impl std::fmt::Debug for Readiness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Readiness").finish_non_exhaustive()
    }
}

/// The body of a successful health check.
#[derive(Debug, Serialize, ToSchema)]
pub struct Health {
    /// Always `ok`.
    #[schema(example = "ok")]
    status: &'static str,
}

impl Health {
    fn ok() -> Json<Self> {
        Json(Self { status: "ok" })
    }
}

/// Liveness: the process is up and serving HTTP.
///
/// Checks nothing else, so a database outage does not get the process
/// restarted.
#[utoipa::path(
    get,
    path = "/healthz",
    tag = "health",
    responses((status = 200, description = "The process is up.", body = Health)),
)]
pub async fn healthz() -> Json<Health> {
    Health::ok()
}

/// Readiness: the process can serve requests because the database answers.
///
/// The answer comes from a check that ended at most one second ago. At
/// most one `SELECT 1` runs at a time, probes that arrive meanwhile share
/// its result, and a probe that goes away does not cancel it, so a flood
/// of probes costs at most one `SELECT 1` at a time, about one a second.
#[utoipa::path(
    get,
    path = "/readyz",
    tag = "health",
    responses(
        (
            status = 200,
            description = "The database answered the last check, which ended at most one second ago.",
            body = Health,
        ),
        (
            status = 503,
            description = "The database did not answer the last check, which ended at most one second ago.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub async fn readyz(
    State(state): State<AppState>,
    Extension(readiness): Extension<Arc<Readiness>>,
) -> Result<Json<Health>, Problem> {
    readiness
        .check(|| {
            let pool = state.pool().clone();
            async move {
                let check = sqlx::query("SELECT 1").execute(&pool);
                match tokio::time::timeout(READY_TIMEOUT, check).await {
                    Ok(Ok(_)) => Ok(()),
                    Ok(Err(err)) => Err(Unready {
                        detail: "The database is not reachable.",
                        reason: err.to_string(),
                    }),
                    Err(_) => Err(Unready {
                        detail: "The database did not answer in time.",
                        reason: "timed out".to_owned(),
                    }),
                }
            }
        })
        .await
        .map(|()| Health::ok())
        .map_err(|detail| Problem::new(StatusCode::SERVICE_UNAVAILABLE).with_detail(detail))
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, PoisonError};

    use futures_util::FutureExt;
    use futures_util::future::join_all;
    use tokio::sync::Notify;

    use super::*;
    use crate::rate_limit::ManualClock;

    fn readiness() -> (Readiness, ManualClock) {
        let clock = ManualClock::new();
        (Readiness::new(Arc::new(clock.clone())), clock)
    }

    /// Counts the checks that ran, the most that ran at once, and lets
    /// other probes queue while one runs.
    #[derive(Default)]
    struct Checks {
        runs: AtomicUsize,
        running: AtomicUsize,
        most_at_once: AtomicUsize,
    }

    impl Checks {
        async fn run(&self, ready: bool) -> Result<(), Unready> {
            self.runs.fetch_add(1, Ordering::SeqCst);
            let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            self.most_at_once.fetch_max(now, Ordering::SeqCst);
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
            self.running.fetch_sub(1, Ordering::SeqCst);
            if ready {
                Ok(())
            } else {
                Err(Unready {
                    detail: "down",
                    reason: "refused".to_owned(),
                })
            }
        }

        fn runs(&self) -> usize {
            self.runs.load(Ordering::SeqCst)
        }
    }

    /// A probe whose check, if it runs one, is counted by `checks`.
    async fn probe(readiness: &Readiness, checks: &Arc<Checks>, ready: bool) -> Outcome {
        let checks = Arc::clone(checks);
        readiness
            .check(move || async move { checks.run(ready).await })
            .await
    }

    async fn flood(readiness: &Readiness, checks: &Arc<Checks>, probes: usize, ready: bool) {
        let results = join_all((0..probes).map(|_| probe(readiness, checks, ready))).await;
        let expected = if ready { Ok(()) } else { Err("down") };
        assert!(results.iter().all(|result| *result == expected));
    }

    #[tokio::test]
    async fn concurrent_probes_share_one_check() {
        let (readiness, clock) = readiness();
        let checks = Arc::new(Checks::default());
        flood(&readiness, &checks, 200, true).await;
        assert_eq!(checks.runs(), 1);
        assert_eq!(checks.most_at_once.load(Ordering::SeqCst), 1);
        // An expired result is checked again once, however many probes
        // arrive together.
        clock.advance(READY_MAX_AGE);
        flood(&readiness, &checks, 200, true).await;
        assert_eq!(checks.runs(), 2);
        assert_eq!(checks.most_at_once.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_result_older_than_the_cache_time_is_checked_again() {
        let (readiness, clock) = readiness();
        let checks = Arc::new(Checks::default());
        assert_eq!(probe(&readiness, &checks, true).await, Ok(()));
        clock.advance(READY_MAX_AGE - Duration::from_millis(1));
        assert_eq!(probe(&readiness, &checks, true).await, Ok(()));
        assert_eq!(checks.runs(), 1);
        clock.advance(Duration::from_millis(1));
        // The database went away: the next check sees it.
        assert_eq!(probe(&readiness, &checks, false).await, Err("down"));
        assert_eq!(checks.runs(), 2);
    }

    #[tokio::test]
    async fn a_failure_is_not_kept_longer_than_a_success() {
        let (readiness, clock) = readiness();
        let checks = Arc::new(Checks::default());
        assert_eq!(probe(&readiness, &checks, false).await, Err("down"));
        clock.advance(READY_MAX_AGE - Duration::from_millis(1));
        assert_eq!(probe(&readiness, &checks, true).await, Err("down"));
        clock.advance(Duration::from_millis(1));
        assert_eq!(probe(&readiness, &checks, true).await, Ok(()));
        assert_eq!(checks.runs(), 2);
    }

    #[tokio::test]
    async fn a_probe_that_goes_away_does_not_cancel_the_check() {
        let (readiness, _clock) = readiness();
        let runs = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Notify::new());
        let gated = || {
            let runs = Arc::clone(&runs);
            let gate = Arc::clone(&gate);
            move || async move {
                runs.fetch_add(1, Ordering::SeqCst);
                gate.notified().await;
                Ok(())
            }
        };
        // The first probe starts the check, then its client goes away and
        // the server drops it while the check runs.
        let mut first = Box::pin(readiness.check(gated()));
        assert!((&mut first).now_or_never().is_none());
        drop(first);
        // The next probe waits for the same check instead of starting one.
        let second = readiness.check(gated());
        gate.notify_one();
        assert_eq!(second.await, Ok(()));
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    async fn broken() -> Result<(), Unready> {
        panic!("the check broke")
    }

    #[tokio::test]
    async fn a_check_that_panics_is_a_failure_kept_like_any_other() {
        let (readiness, clock) = readiness();
        let checks = Arc::new(Checks::default());
        assert_eq!(readiness.check(broken).await, Err(UNFINISHED));
        // Kept as long as any failure, then checked again.
        clock.advance(READY_MAX_AGE - Duration::from_millis(1));
        assert_eq!(probe(&readiness, &checks, true).await, Err(UNFINISHED));
        assert_eq!(checks.runs(), 0);
        clock.advance(Duration::from_millis(1));
        assert_eq!(probe(&readiness, &checks, true).await, Ok(()));
        assert_eq!(checks.runs(), 1);
    }

    /// A writer that keeps every log line in memory.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_flood_during_an_outage_writes_one_line_per_check() {
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let _default = tracing::subscriber::set_default(subscriber);
        // While one dispatcher exists, tracing decides whether a log line
        // is wanted by asking only the thread that reaches it first, so a
        // check of another test on another thread could switch this line
        // off for good. With a second one it asks every dispatcher.
        let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        let (readiness, clock) = readiness();
        let checks = Arc::new(Checks::default());
        // Ten seconds of an outage, 500 probes every 100 ms.
        for _ in 0..100 {
            flood(&readiness, &checks, 500, false).await;
            clock.advance(Duration::from_millis(100));
        }
        let lines =
            String::from_utf8_lossy(&captured.0.lock().unwrap_or_else(PoisonError::into_inner))
                .lines()
                .filter(|line| line.contains("readiness check failed"))
                .count();
        // One check per second of the outage, each one line.
        assert_eq!(checks.runs(), 10);
        assert_eq!(lines, 10);
    }
}
