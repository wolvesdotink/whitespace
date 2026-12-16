//! Liveness and readiness endpoints for load balancers and orchestrators.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::Serialize;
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

/// The last readiness result, shared by every probe of the process.
///
/// The probes have no rate limit by default, so a flood of them must not
/// reach the database. A probe answers from a result at most
/// [`READY_MAX_AGE`] old. When the result is older, one probe runs the
/// check and the others wait for it and share its result, so at most one
/// check runs at a time, and the log gets at most one line per check.
pub struct Readiness {
    clock: Arc<dyn Clock>,
    last: tokio::sync::Mutex<Option<(Duration, Result<(), &'static str>)>>,
}

impl Readiness {
    /// No result yet, ages read from `clock`.
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            last: tokio::sync::Mutex::new(None),
        }
    }

    /// The readiness result: the last one if it is younger than
    /// [`READY_MAX_AGE`], or the result of `run`, which runs only then and
    /// never twice at once. A failure is logged once, when `run` returns
    /// it.
    ///
    /// # Errors
    ///
    /// The detail of the failure, if the database is not ready.
    pub async fn check<F, Fut>(&self, run: F) -> Result<(), &'static str>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<(), Unready>>,
    {
        // Held across the check: later probes wait here, then find the
        // fresh result.
        let mut last = self.last.lock().await;
        if let Some((at, result)) = *last
            && self.clock.now().saturating_sub(at) < READY_MAX_AGE
        {
            return result;
        }
        let result = run().await.map_err(|unready| {
            warn!(reason = %unready.reason, "readiness check failed");
            unready.detail
        });
        // Aged from when the check ended, so a slow check is not asked
        // again at once.
        *last = Some((self.clock.now(), result));
        result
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
/// The answer comes from a result at most one second old. At most one
/// `SELECT 1` runs at a time, and probes that arrive meanwhile share its
/// result, so a flood of probes costs no database work.
#[utoipa::path(
    get,
    path = "/readyz",
    tag = "health",
    responses(
        (status = 200, description = "The database answered within the last second.", body = Health),
        (
            status = 503,
            description = "The database did not answer the last check, at most one second ago.",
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
        .check(|| async {
            let check = sqlx::query("SELECT 1").execute(state.pool());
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

    use futures_util::future::join_all;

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

    async fn flood(readiness: &Readiness, checks: &Checks, probes: usize, ready: bool) {
        let results = join_all((0..probes).map(|_| readiness.check(|| checks.run(ready)))).await;
        let expected = if ready { Ok(()) } else { Err("down") };
        assert!(results.iter().all(|result| *result == expected));
    }

    #[tokio::test]
    async fn concurrent_probes_share_one_check() {
        let (readiness, clock) = readiness();
        let checks = Checks::default();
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
        let checks = Checks::default();
        assert_eq!(readiness.check(|| checks.run(true)).await, Ok(()));
        clock.advance(READY_MAX_AGE - Duration::from_millis(1));
        assert_eq!(readiness.check(|| checks.run(true)).await, Ok(()));
        assert_eq!(checks.runs(), 1);
        clock.advance(Duration::from_millis(1));
        // The database went away: the next check sees it.
        assert_eq!(readiness.check(|| checks.run(false)).await, Err("down"));
        assert_eq!(checks.runs(), 2);
    }

    #[tokio::test]
    async fn a_failure_is_not_kept_longer_than_a_success() {
        let (readiness, clock) = readiness();
        let checks = Checks::default();
        assert_eq!(readiness.check(|| checks.run(false)).await, Err("down"));
        clock.advance(READY_MAX_AGE - Duration::from_millis(1));
        assert_eq!(readiness.check(|| checks.run(true)).await, Err("down"));
        clock.advance(Duration::from_millis(1));
        assert_eq!(readiness.check(|| checks.run(true)).await, Ok(()));
        assert_eq!(checks.runs(), 2);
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
        let (readiness, clock) = readiness();
        let checks = Checks::default();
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
