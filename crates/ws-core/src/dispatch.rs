//! Subscriptions and the dispatcher that delivers outbox events to them.

use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};
use uuid::Uuid;

use crate::erasure;
use crate::error::{loggable_database_error, loggable_error};
use crate::module::ModuleSubscription;
use crate::{AppState, Error, Event, EventEnvelope, ModuleRegistry};

/// The error a handler returns to report a failed attempt.
pub type HandlerError = Box<dyn std::error::Error + Send + Sync + 'static>;

type HandlerFuture = Pin<Box<dyn Future<Output = Result<(), HandlerError>> + Send + 'static>>;
type ErasedHandler = Arc<dyn Fn(AppState, EventEnvelope, u32) -> HandlerFuture + Send + Sync>;

/// Extra time a claim stays valid beyond the handler timeout, to cover the
/// database round trips around the handler call.
const LEASE_MARGIN: Duration = Duration::from_secs(30);

/// The longest error text stored per delivery.
const MAX_ERROR_LEN: usize = 4096;

/// One delivery of an event to a handler.
#[derive(Debug, Clone)]
pub struct Delivery<E> {
    /// The event id. The same id arrives again on a redelivery, so handlers
    /// can use it to stay idempotent.
    pub event_id: Uuid,
    /// When the event was published.
    pub occurred_at: OffsetDateTime,
    /// Which attempt this is for this handler, starting at 1.
    pub attempt: u32,
    /// The decoded event.
    pub event: E,
}

/// Binds an event topic to a named handler.
///
/// The handler name is a stable identifier: the database tracks delivery
/// progress under `{module}.{handler}`. Renaming a handler makes it a new
/// handler that only sees events published after the rename.
///
/// The dispatcher cancels a handler call by dropping its future, and that
/// only takes effect at an await point. A handler must reach an await
/// point regularly and must not block the thread. Move blocking work to
/// `tokio::task::spawn_blocking`, and keep in mind that a timeout does not
/// stop such work. The same `(event, handler)` pair never runs twice at
/// once only while each call ends or yields to cancellation within its
/// lease, which is the handler timeout plus 30 seconds. A handler that
/// blocks past the lease can overlap with a retry on another dispatcher.
#[derive(Clone)]
pub struct Subscription {
    topic: &'static str,
    handler: &'static str,
    call: ErasedHandler,
}

impl Subscription {
    /// Subscribes `handler` to events of type `E`.
    ///
    /// The type of `E` usually comes from the closure argument:
    ///
    /// ```
    /// # use serde::{Deserialize, Serialize};
    /// # use ws_core::{Delivery, Event, Subscription};
    /// # #[derive(Serialize, Deserialize)]
    /// # struct PostCreated { id: u64 }
    /// # impl Event for PostCreated {
    /// #     const TOPIC: &'static str = "posts.created";
    /// #     fn accounts(&self) -> Vec<ws_protocol::AccountId> { Vec::new() }
    /// # }
    /// let subscription = Subscription::new(
    ///     "count_post",
    ///     |_state, delivery: Delivery<PostCreated>| async move {
    ///         let _ = delivery.event.id;
    ///         Ok(())
    ///     },
    /// );
    /// assert_eq!(subscription.topic(), "posts.created");
    /// ```
    ///
    /// Delivery is at least once: a handler can see the same event again
    /// after a crash, a timeout or a lost database connection, even when
    /// its earlier attempt succeeded. Handlers must be idempotent.
    ///
    /// Returning an error, panicking, or running past the dispatcher's
    /// handler timeout all count as a failed attempt.
    pub fn new<E, F, Fut>(handler: &'static str, f: F) -> Self
    where
        E: Event,
        F: Fn(AppState, Delivery<E>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), HandlerError>> + Send + 'static,
    {
        let f = Arc::new(f);
        let call: ErasedHandler = Arc::new(move |state, envelope: EventEnvelope, attempt| {
            let f = Arc::clone(&f);
            Box::pin(async move {
                let event = envelope.decode::<E>()?;
                let delivery = Delivery {
                    event_id: envelope.id,
                    occurred_at: envelope.occurred_at,
                    attempt,
                    event,
                };
                f(state, delivery).await
            })
        });
        Self {
            topic: E::TOPIC,
            handler,
            call,
        }
    }

    /// The topic this subscription listens to.
    pub fn topic(&self) -> &'static str {
        self.topic
    }

    /// The handler name, without the module prefix.
    pub fn handler(&self) -> &'static str {
        self.handler
    }
}

impl fmt::Debug for Subscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subscription")
            .field("topic", &self.topic)
            .field("handler", &self.handler)
            .finish_non_exhaustive()
    }
}

/// Exponential backoff between attempts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    /// Delay after the first failed attempt.
    pub initial: Duration,
    /// Upper bound for any delay.
    pub max: Duration,
}

impl Backoff {
    /// The delay after failed attempt number `attempt` (counting from 1):
    /// `initial * 2^(attempt - 1)`, capped at `max`. Attempt 0 is treated
    /// as attempt 1. Never overflows.
    pub fn delay(&self, attempt: u32) -> Duration {
        let exponent = attempt.saturating_sub(1);
        let factor = 1u32.checked_shl(exponent).unwrap_or(u32::MAX);
        self.initial.saturating_mul(factor).min(self.max)
    }
}

/// Settings for a [`Dispatcher`].
#[derive(Debug, Clone)]
pub struct DispatcherConfig {
    /// How long to wait before looking again when nothing was due.
    pub poll_interval: Duration,
    /// How many deliveries to claim and run concurrently per round.
    pub batch_size: u32,
    /// Attempts per delivery before it is marked dead. At least 1.
    pub max_attempts: u32,
    /// How long one handler call may run before it is cancelled and
    /// counted as failed.
    ///
    /// Cancellation takes effect only at the handler's next await point. A
    /// handler that blocks the thread keeps running past this timeout. The
    /// lease on a pair lasts `handler_timeout` plus 30 seconds. If a handler
    /// is still running when the lease expires, another dispatcher can
    /// retry the same pair while the first call still runs.
    pub handler_timeout: Duration,
    /// Delay between failed attempts.
    pub backoff: Backoff,
}

impl Default for DispatcherConfig {
    /// One-second polling, batches of 32, 30-second handler timeout, and
    /// 20 attempts with backoff from one second up to one hour. That keeps
    /// retrying for roughly nine hours before a delivery goes dead.
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_secs(1),
            batch_size: 32,
            max_attempts: 20,
            handler_timeout: Duration::from_secs(30),
            backoff: Backoff {
                initial: Duration::from_secs(1),
                max: Duration::from_secs(60 * 60),
            },
        }
    }
}

impl DispatcherConfig {
    fn validate(&self) -> Result<(), Error> {
        if self.batch_size == 0 {
            return Err(Error::InvalidConfig("batch_size must be at least 1"));
        }
        if self.max_attempts == 0 {
            return Err(Error::InvalidConfig("max_attempts must be at least 1"));
        }
        if i32::try_from(self.max_attempts).is_err() {
            return Err(Error::InvalidConfig("max_attempts is too large"));
        }
        if self.handler_timeout.is_zero() {
            return Err(Error::InvalidConfig("handler_timeout must be positive"));
        }
        Ok(())
    }

    fn lease(&self) -> Duration {
        self.handler_timeout.saturating_add(LEASE_MARGIN)
    }
}

/// Delivers outbox events to the handlers of a [`ModuleRegistry`].
///
/// Guarantees and limits:
///
/// - **At least once.** Each `(event, handler)` pair is delivered until the
///   handler succeeds or the pair is marked dead. A crash or lost
///   connection after a handler succeeded can cause a redelivery, so
///   handlers must be idempotent.
/// - **Independent handlers.** Progress is tracked per `(event, handler)`
///   pair. One handler failing neither blocks nor re-runs the others.
/// - **Retries.** A failed attempt is retried after [`Backoff::delay`].
///   After `max_attempts` failed attempts the pair is marked `dead` and
///   keeps its last error in `ws_core.deliveries.last_error`.
/// - **No ordering.** Events are not delivered in publish order, not even
///   for one handler. Retries and concurrent dispatchers reorder them.
/// - **Many processes.** Any number of dispatchers can share a database.
///   A dispatcher claims a pair with `FOR UPDATE SKIP LOCKED` and holds it
///   under a lease of `handler_timeout` plus 30 seconds. Because the
///   dispatcher cancels a handler at its timeout, the same pair is never
///   delivered twice at the same time, as long as the handler yields to
///   cancellation (see [`Subscription`]). If a dispatcher dies
///   mid-delivery, the lease runs out and another dispatcher retries the
///   pair; the lost attempt counts toward `max_attempts`. If it was the
///   final attempt, the pair is marked `dead` instead.
/// - **Isolation.** A handler that panics or times out counts as a failed
///   attempt. The dispatcher keeps running.
///
/// Only handlers known to this dispatcher are claimed. Deliveries for a
/// handler that was removed from the code stay pending until someone
/// deletes them.
pub struct Dispatcher {
    state: AppState,
    config: DispatcherConfig,
    handlers: HashMap<(String, String), ErasedHandler>,
    topics: Vec<String>,
    names: Vec<String>,
}

impl fmt::Debug for Dispatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dispatcher")
            .field("config", &self.config)
            .field("handlers", &self.names)
            .finish_non_exhaustive()
    }
}

/// A claimed delivery.
struct Claim {
    event_id: Uuid,
    handler: String,
    attempt: i32,
    envelope: EventEnvelope,
}

enum Outcome {
    Succeeded,
    Failed(String),
}

impl Dispatcher {
    /// Creates a dispatcher for every subscription in `registry`.
    ///
    /// Run [`ModuleRegistry::migrate`] first: it creates the outbox tables
    /// and records the subscriptions that `publish` fans out to.
    pub fn new(
        state: AppState,
        registry: &ModuleRegistry,
        config: DispatcherConfig,
    ) -> Result<Self, Error> {
        config.validate()?;
        let mut handlers = HashMap::new();
        let mut topics = Vec::new();
        let mut names = Vec::new();
        for s in registry.module_subscriptions() {
            let topic = s.subscription.topic().to_owned();
            let name = s.qualified_handler();
            topics.push(topic.clone());
            names.push(name.clone());
            handlers.insert((topic, name), Arc::clone(&s.subscription.call));
        }
        Ok(Self {
            state,
            config,
            handlers,
            topics,
            names,
        })
    }

    /// Delivers events until `shutdown` is cancelled.
    ///
    /// The loop checks `shutdown` at the start of each round, before the
    /// claim query, not during it. A round already past that check when
    /// `shutdown` is cancelled still claims and returns its batch. That
    /// batch runs and its results are recorded before `run` returns.
    /// Dropping it instead would waste an attempt of each claimed pair and
    /// hold its lease until it expires.
    ///
    /// Cancellation prevents the next round. The dispatcher lets the
    /// handlers of the current batch finish (each bounded by
    /// `handler_timeout`), records their results and returns. When idle it
    /// returns at once. If the database answers and every handler yields to
    /// cancellation promptly, shutdown takes at most one claim query (with
    /// the query before it that marks exhausted deliveries dead) plus
    /// `handler_timeout`, plus the writes that record the results. A
    /// handler that blocks its thread delays shutdown until it returns.
    ///
    /// Database errors are logged by kind, SQLSTATE and constraint, never
    /// by message, and retried after `poll_interval`; they never end the
    /// loop.
    pub async fn run(self, shutdown: CancellationToken) {
        info!(handlers = self.names.len(), "dispatcher started");
        while !shutdown.is_cancelled() {
            let wait = match self.run_once().await {
                Ok(0) => self.config.poll_interval,
                // Something was due, so more may be. Look again right away.
                Ok(_) => continue,
                Err(err) => {
                    error!(error = %loggable_error(&err), "dispatcher round failed");
                    self.config.poll_interval
                }
            };
            tokio::select! {
                () = shutdown.cancelled() => break,
                () = tokio::time::sleep(wait) => {}
            }
        }
        info!("dispatcher stopped");
    }

    /// Runs rounds until a round finds nothing to do: no due delivery and
    /// no erasure ready to finish. A delivery that failed waits for its
    /// backoff and is not due, so this returns without retrying it.
    ///
    /// For tests and tools that need the outbox worked off at a known
    /// point. [`run`](Self::run) is the loop for a running hub.
    ///
    /// # Errors
    ///
    /// The first database error of a round.
    pub async fn run_until_idle(&self) -> Result<(), Error> {
        while self.run_once().await? > 0 {}
        Ok(())
    }

    /// Marks exhausted deliveries dead, then claims one batch, runs it and
    /// records the results, then finishes the erasures that are ready.
    /// Returns how many deliveries it claimed plus how many erasures it
    /// finished.
    async fn run_once(&self) -> Result<usize, Error> {
        self.expire().await?;
        let claims = self.claim().await?;
        let claimed = claims.len();
        let mut tasks = JoinSet::new();
        for claim in claims {
            let key = (claim.envelope.topic.clone(), claim.handler.clone());
            let Some(handler) = self.handlers.get(&key).map(Arc::clone) else {
                // The claim query only returns pairs this dispatcher knows.
                warn!(event_id = %claim.event_id, handler = %claim.handler, "claimed unknown handler");
                continue;
            };
            let pool = self.state.pool().clone();
            let state = self.state.clone();
            let config = self.config.clone();
            tasks.spawn(async move {
                let outcome = deliver(state, handler, &claim, config.handler_timeout).await;
                record(&pool, &config, &claim, outcome).await;
            });
        }
        while let Some(joined) = tasks.join_next().await {
            if let Err(err) = joined {
                // deliver() isolates handler panics in their own task, so
                // only a bug in ws-core itself lands here.
                error!(error = %err, "delivery task failed");
            }
        }
        let finished = erasure::finish_erasures(self.state.pool()).await?;
        if !finished.is_empty() {
            // No account ids: logs outlive the erasure.
            info!(count = finished.len(), "account erasures finished");
        }
        Ok(claimed + finished.len())
    }

    /// Marks due deliveries that used up their attempts as dead. These are
    /// pairs whose final attempt lost its lease without a recorded result,
    /// for example because the process crashed during the handler.
    async fn expire(&self) -> Result<(), Error> {
        let rows: Vec<(Uuid, String, i32)> = sqlx::query_as(EXPIRE_SQL)
            .bind(&self.topics)
            .bind(&self.names)
            .bind(self.max_attempts())
            .fetch_all(self.state.pool())
            .await?;
        // Not the stored error: it can be free-form text from any handler,
        // also from earlier releases, and logs outlive an erasure.
        for (event_id, handler, attempt) in rows {
            error!(%event_id, %handler, attempt, "delivery is dead: the lease of its final attempt expired");
        }
        Ok(())
    }

    async fn claim(&self) -> Result<Vec<Claim>, Error> {
        let rows: Vec<(Uuid, String, i32, String, serde_json::Value, OffsetDateTime)> =
            sqlx::query_as(CLAIM_SQL)
                .bind(&self.topics)
                .bind(&self.names)
                .bind(i64::from(self.config.batch_size))
                .bind(self.config.lease().as_secs_f64())
                .bind(self.max_attempts())
                .fetch_all(self.state.pool())
                .await?;
        Ok(rows
            .into_iter()
            .map(
                |(event_id, handler, attempt, topic, payload, occurred_at)| Claim {
                    event_id,
                    handler,
                    attempt,
                    envelope: EventEnvelope {
                        id: event_id,
                        topic,
                        payload,
                        occurred_at,
                    },
                },
            )
            .collect())
    }

    fn max_attempts(&self) -> i32 {
        // validate() checked that it fits.
        i32::try_from(self.config.max_attempts).unwrap_or(i32::MAX)
    }
}

/// Marks due pending pairs of known handlers dead once they have used up
/// `max_attempts`. Such a pair is due only because the lease of its final
/// attempt expired without a recorded result. An earlier error is kept after
/// the new message.
const EXPIRE_SQL: &str = "
UPDATE ws_core.deliveries d
SET status = 'dead',
    last_error = 'lease of the final attempt expired without a recorded result'
        || coalesce('; last recorded error: ' || d.last_error, ''),
    updated_at = now()
FROM ws_core.events e, unnest($1::text[], $2::text[]) AS s (topic, handler)
WHERE e.id = d.event_id AND s.topic = e.topic AND s.handler = d.handler
    AND d.status = 'pending' AND d.next_attempt_at <= now() AND d.attempts >= $3
RETURNING d.event_id, d.handler, d.attempts
";

/// Picks due pairs for known handlers that have attempts left, skips rows
/// another dispatcher holds, and takes a lease by counting the attempt and
/// pushing `next_attempt_at` past the handler timeout. The attempt counts
/// before the handler runs. So if the process crashes during the handler
/// every time, the pair still runs out of attempts, and [`EXPIRE_SQL`] marks
/// it dead once the lease of the final attempt expires.
const CLAIM_SQL: &str = "
WITH due AS (
    SELECT d.event_id, d.handler
    FROM ws_core.deliveries d
    JOIN ws_core.events e ON e.id = d.event_id
    JOIN unnest($1::text[], $2::text[]) AS s (topic, handler)
        ON s.topic = e.topic AND s.handler = d.handler
    WHERE d.status = 'pending' AND d.next_attempt_at <= now() AND d.attempts < $5
    ORDER BY d.next_attempt_at
    LIMIT $3
    FOR UPDATE OF d SKIP LOCKED
)
UPDATE ws_core.deliveries d
SET attempts = d.attempts + 1,
    next_attempt_at = now() + make_interval(secs => $4),
    updated_at = now()
FROM due, ws_core.events e
WHERE d.event_id = due.event_id AND d.handler = due.handler AND e.id = d.event_id
RETURNING d.event_id, d.handler, d.attempts, e.topic, e.payload, e.occurred_at
";

/// Runs one handler call in its own task, so a panic stays inside that
/// task, and cancels it at the timeout.
async fn deliver(
    state: AppState,
    handler: ErasedHandler,
    claim: &Claim,
    timeout: Duration,
) -> Outcome {
    let envelope = claim.envelope.clone();
    let attempt = u32::try_from(claim.attempt).unwrap_or(0);
    // The handler closure runs inside the task too, so a panic before its
    // first await is caught as well.
    let mut task = tokio::spawn(async move { handler(state, envelope, attempt).await });
    match tokio::time::timeout(timeout, &mut task).await {
        Ok(Ok(Ok(()))) => Outcome::Succeeded,
        Ok(Ok(Err(err))) => Outcome::Failed(err.to_string()),
        Ok(Err(join_err)) if join_err.is_panic() => Outcome::Failed(format!(
            "handler panicked: {}",
            panic_message(join_err.into_panic())
        )),
        Ok(Err(join_err)) => Outcome::Failed(format!("handler task failed: {join_err}")),
        Err(_) => {
            // Wait until the task has really stopped, so the retry cannot
            // overlap with it. Abort takes effect at the handler's next
            // await point.
            task.abort();
            let _ = task.await;
            Outcome::Failed(format!("handler timed out after {timeout:?}"))
        }
    }
}

fn panic_message(payload: Box<dyn Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

/// Stores the outcome. The `attempts` check makes the update a no-op if
/// the lease ran out and another dispatcher claimed the pair meanwhile.
/// If this write fails, the lease runs out and the pair is retried.
async fn record(pool: &PgPool, config: &DispatcherConfig, claim: &Claim, outcome: Outcome) {
    let result = match &outcome {
        Outcome::Succeeded => {
            sqlx::query(
                "UPDATE ws_core.deliveries \
             SET status = 'done', last_error = NULL, updated_at = now() \
             WHERE event_id = $1 AND handler = $2 AND attempts = $3 AND status = 'pending'",
            )
            .bind(claim.event_id)
            .bind(&claim.handler)
            .bind(claim.attempt)
            .execute(pool)
            .await
        }
        Outcome::Failed(message) => {
            let attempt = u32::try_from(claim.attempt).unwrap_or(u32::MAX);
            let max_attempts = i32::try_from(config.max_attempts).unwrap_or(i32::MAX);
            sqlx::query(
                "UPDATE ws_core.deliveries \
                 SET status = CASE WHEN attempts >= $4 THEN 'dead' ELSE 'pending' END, \
                     next_attempt_at = now() + make_interval(secs => $5), \
                     last_error = $6, updated_at = now() \
                 WHERE event_id = $1 AND handler = $2 AND attempts = $3 AND status = 'pending'",
            )
            .bind(claim.event_id)
            .bind(&claim.handler)
            .bind(claim.attempt)
            .bind(max_attempts)
            .bind(config.backoff.delay(attempt).as_secs_f64())
            .bind(truncate(message, MAX_ERROR_LEN))
            .execute(pool)
            .await
        }
    };

    let (event_id, handler, attempt) = (claim.event_id, &claim.handler, claim.attempt);
    match result {
        Err(err) => {
            let error = loggable_database_error(&err);
            error!(%event_id, %handler, attempt, %error, "could not record delivery result");
        }
        Ok(done) if done.rows_affected() == 0 => {
            warn!(%event_id, %handler, attempt, "lease expired before the result was recorded");
        }
        Ok(_) => match outcome {
            Outcome::Succeeded => debug!(%event_id, %handler, attempt, "delivered"),
            Outcome::Failed(message)
                if u32::try_from(attempt).is_ok_and(|a| a >= config.max_attempts) =>
            {
                error!(%event_id, %handler, attempt, error = %message, "delivery is dead");
            }
            Outcome::Failed(message) => {
                warn!(%event_id, %handler, attempt, error = %message, "delivery failed, will retry");
            }
        },
    }
}

fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Records subscriptions so `publish` fans events out to them. Existing
/// rows are kept, so this is idempotent.
pub(crate) async fn record_subscriptions(
    pool: &PgPool,
    subscriptions: &[ModuleSubscription],
) -> Result<(), Error> {
    let topics: Vec<&str> = subscriptions
        .iter()
        .map(|s| s.subscription.topic())
        .collect();
    let handlers: Vec<String> = subscriptions
        .iter()
        .map(ModuleSubscription::qualified_handler)
        .collect();
    sqlx::query(
        "INSERT INTO ws_core.subscriptions (topic, handler) \
         SELECT * FROM unnest($1::text[], $2::text[]) \
         ON CONFLICT DO NOTHING",
    )
    .bind(&topics)
    .bind(&handlers)
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn backoff_doubles_from_initial() {
        let backoff = Backoff {
            initial: SECOND,
            max: Duration::from_secs(3600),
        };
        assert_eq!(backoff.delay(1), SECOND);
        assert_eq!(backoff.delay(2), 2 * SECOND);
        assert_eq!(backoff.delay(3), 4 * SECOND);
        assert_eq!(backoff.delay(10), 512 * SECOND);
        assert_eq!(backoff.delay(0), backoff.delay(1));
    }

    #[test]
    fn backoff_is_capped_and_never_overflows() {
        let backoff = Backoff {
            initial: SECOND,
            max: Duration::from_secs(3600),
        };
        assert_eq!(backoff.delay(13), Duration::from_secs(3600));
        for attempt in [31, 32, 33, 64, u32::MAX] {
            assert_eq!(backoff.delay(attempt), Duration::from_secs(3600));
        }
        let huge = Backoff {
            initial: Duration::MAX,
            max: Duration::MAX,
        };
        assert_eq!(huge.delay(u32::MAX), Duration::MAX);
    }

    #[test]
    fn backoff_is_monotonic() {
        let backoff = Backoff {
            initial: Duration::from_millis(3),
            max: Duration::from_secs(7),
        };
        let delays: Vec<Duration> = (0..=40).map(|a| backoff.delay(a)).collect();
        assert!(delays.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn default_config_is_valid() {
        assert!(DispatcherConfig::default().validate().is_ok());
    }

    #[test]
    fn rejects_invalid_config() {
        let bad = [
            DispatcherConfig {
                batch_size: 0,
                ..DispatcherConfig::default()
            },
            DispatcherConfig {
                max_attempts: 0,
                ..DispatcherConfig::default()
            },
            DispatcherConfig {
                max_attempts: u32::MAX,
                ..DispatcherConfig::default()
            },
            DispatcherConfig {
                handler_timeout: Duration::ZERO,
                ..DispatcherConfig::default()
            },
        ];
        for config in bad {
            assert!(matches!(config.validate(), Err(Error::InvalidConfig(_))));
        }
    }

    #[test]
    fn truncate_respects_char_boundaries() {
        assert_eq!(truncate("abc", 5), "abc");
        assert_eq!(truncate("abcdef", 3), "abc");
        // "é" is two bytes, so cutting at byte 2 would split it.
        assert_eq!(truncate("aéb", 2), "a");
    }

    #[test]
    fn panic_messages_are_extracted() {
        assert_eq!(panic_message(Box::new("static")), "static");
        assert_eq!(panic_message(Box::new(String::from("owned"))), "owned");
        assert_eq!(panic_message(Box::new(42)), "non-string panic payload");
    }
}
