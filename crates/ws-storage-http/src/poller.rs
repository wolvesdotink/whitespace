//! The delist poll loop of section 7.1 of the binding: the provider as a
//! client of the hub's delist endpoint.

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use tokio::sync::watch;
use ws_protocol::ProviderId;
use ws_storage::rules::DELIST_ALERT_SECS;
use ws_storage::{
    DelistApplied, DelistStatus, KeySource, Provider, ProviderError, Refusal, StateStore,
    StorageBackend, SystemClock,
};

use crate::config::{ConfigError, MAX_POLL_PAUSE, PollTimings};

/// Why a request to the hub's delist endpoint gave no page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// The hub answered with another status than 200. None of these
    /// answers is signed, so the provider cannot trust any of them, and
    /// treats each as a failed poll.
    Status {
        /// The status.
        status: u16,
        /// The `Retry-After` of the answer, in seconds, if it had one in
        /// that form.
        retry_after: Option<Duration>,
    },
    /// The 200 answer's body was larger than any delist page envelope.
    TooLarge,
    /// The request failed or timed out without an answer.
    Transport(String),
}

/// How long the poller waits before it looks again at the time of the
/// alert, when the provider clock had not reached it yet at the time the
/// system clock said.
const STALE_RECHECK: Duration = Duration::from_secs(1);

/// How long until the alert of storage section 16.3 is due, by `status`.
fn until_stale(status: &DelistStatus) -> Duration {
    let due = status
        .fresh_since
        .as_secs()
        .saturating_add(DELIST_ALERT_SECS);
    Duration::from_secs(due.saturating_sub(status.clock.as_secs()))
}

/// Runs `fetch` for at most `timeout`, and meanwhile watches the time of
/// the alert: after `first_check`, and then each time the status it reads
/// says, it reads the status with `read_status` and hands it to `note`,
/// which says whether the alert is due.
///
/// The deadline and the watch run side by side: a status read that takes
/// long, such as a database that holds a connection, leaves the deadline
/// running, and the fetch ends at it whatever the read does.
async fn fetch_watching<R, RFut>(
    fetch: impl Future<Output = Result<Vec<u8>, FetchError>>,
    timeout: Duration,
    first_check: Duration,
    read_status: R,
    note: impl Fn(&DelistStatus) -> bool,
) -> Result<Vec<u8>, FetchError>
where
    R: Fn() -> RFut,
    RFut: Future<Output = Result<DelistStatus, ProviderError>>,
{
    let fetch = tokio::time::timeout(timeout, fetch);
    tokio::select! {
        biased;
        fetched = fetch => {
            fetched.unwrap_or_else(|_| Err(FetchError::Transport("timed out".to_owned())))
        }
        never = watch_staleness(first_check, read_status, note) => match never {},
    }
}

/// Checks whether the alert is due, first after `first_check`, until it
/// is dropped.
async fn watch_staleness<R, RFut>(
    first_check: Duration,
    read_status: R,
    note: impl Fn(&DelistStatus) -> bool,
) -> Infallible
where
    R: Fn() -> RFut,
    RFut: Future<Output = Result<DelistStatus, ProviderError>>,
{
    let mut wait = first_check;
    loop {
        tokio::time::sleep(wait).await;
        wait = match read_status().await {
            Ok(status) if note(&status) => MAX_POLL_PAUSE,
            Ok(status) => until_stale(&status).max(STALE_RECHECK),
            Err(_) => STALE_RECHECK,
        };
    }
}

/// Where the poller gets delist pages: the hub's endpoint
/// `GET {hub}/storage/v1/providers/{provider id}/delistings?after={cursor}`.
///
/// [`HttpDelistSource`](crate::HttpDelistSource) asks the hub over HTTP.
/// Tests and hosts with their own HTTP client implement it themselves.
///
/// The poller gives each fetch [`PollTimings::request_timeout`] and drops
/// it at that deadline, whatever the source does, so a fetch must be
/// safe to drop at any await point.
pub trait DelistSource: Send + Sync + 'static {
    /// The body of the hub's 200 answer for `provider` and the cursor
    /// `after`: a delist page envelope, unverified.
    fn fetch(
        &self,
        provider: ProviderId,
        after: u64,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, FetchError>> + Send + '_>>;
}

/// What one poll did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollOutcome {
    /// A page verified and its delistings and next are durable.
    Applied(DelistApplied),
    /// The hub gave no page.
    Failed(FetchError),
    /// A page came and failed verification, with this code. Nothing of it
    /// was applied.
    Refused(&'static str),
    /// The provider's own storage failed, or recovery has not run.
    Provider(&'static str),
}

/// One poll and what to do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollStep {
    /// What the poll did.
    pub outcome: PollOutcome,
    /// How long to wait before the next poll; zero to ask again at once.
    pub wait: Duration,
    /// Whether the provider has gone without a fresh page for too long and
    /// SHOULD alert its operator (storage section 16.3), or got
    /// `not_found` for its saved cursor (section 7.1).
    pub alert: bool,
}

/// The delist poller of one provider.
///
/// Each poll asks the hub with the stored cursor, verifies the page by
/// storage section 16.2 against that cursor, records each delisting, and
/// stores next only after that ([`Provider::apply_delist_page`]). On any
/// failure it keeps the cursor and tries the same one again after a pause
/// that doubles on each failure in a row, up to the backoff ceiling. It
/// never resets the cursor on its own, so a forged `not_found` cannot send
/// it back to cursor 0.
///
/// Each fetch ends at [`PollTimings::request_timeout`], for every
/// [`DelistSource`], and counts as a failed poll then. While a fetch is
/// outstanding, the poller also watches the time of the alert of storage
/// section 16.3 by the provider clock, so a source that does not answer
/// does not delay the alert. [`stale`](Self::stale) tells a host when the
/// alert is due.
pub struct DelistPoller<B, S, K, C> {
    provider: Provider<B, S, K, C>,
    source: std::sync::Arc<dyn DelistSource>,
    timings: PollTimings,
    failures: u32,
    retried_expired: bool,
    stale: watch::Sender<bool>,
}

impl<B, S, K, C> DelistPoller<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// A poller of `provider` that asks `source` with `timings`.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] for timings out of the range that
    /// [`PollTimings`] documents, such as a request timeout above
    /// [`MAX_POLL_REQUEST_TIMEOUT`](crate::MAX_POLL_REQUEST_TIMEOUT) or a
    /// pause above [`MAX_POLL_PAUSE`].
    pub fn new(
        provider: Provider<B, S, K, C>,
        source: std::sync::Arc<dyn DelistSource>,
        timings: PollTimings,
    ) -> Result<Self, ConfigError> {
        timings.check()?;
        Ok(Self {
            provider,
            source,
            timings,
            failures: 0,
            retried_expired: false,
            stale: watch::Sender::new(false),
        })
    }

    /// Whether the provider has verified no fresh page for 1800 seconds and
    /// SHOULD alert its operator (storage section 16.3). It turns true as
    /// soon as the poller sees it, also while a fetch is outstanding, and
    /// false after a fresh page.
    pub fn stale(&self) -> watch::Receiver<bool> {
        self.stale.subscribe()
    }

    /// Failed polls in a row.
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// Asks the hub once, applies what verifies, and says how long to wait
    /// before the next poll.
    pub async fn poll_once(&mut self) -> PollStep {
        let mut alert = false;
        let (outcome, wait) = match self.provider.delist_status().await {
            Err(error) => (
                PollOutcome::Provider(crate::problem::code_of(&error)),
                self.failed(None),
            ),
            Ok(status) => match self.fetch(status).await {
                Err(error) => {
                    let retry_after = match &error {
                        FetchError::Status {
                            status: 404,
                            retry_after,
                        } => {
                            // The hub lost entries or its record of this
                            // provider, or the answer is forged. Nothing
                            // here can tell which, so the cursor stays.
                            tracing::error!(
                                cursor = status.cursor,
                                "the hub answered not_found for the saved delist cursor; \
                                 the operator should check the hub"
                            );
                            alert = true;
                            *retry_after
                        }
                        FetchError::Status { retry_after, .. } => *retry_after,
                        _ => None,
                    };
                    tracing::warn!(?error, cursor = status.cursor, "a delist poll failed");
                    let wait = self.failed(retry_after);
                    (PollOutcome::Failed(error), wait)
                }
                Ok(page) => match self.provider.apply_delist_page(status.cursor, &page).await {
                    Ok(applied) => {
                        self.failures = 0;
                        self.retried_expired = false;
                        let wait = if applied.more {
                            Duration::ZERO
                        } else {
                            self.timings.interval
                        };
                        (PollOutcome::Applied(applied), wait)
                    }
                    Err(ProviderError::Refused(Refusal::Protocol(ws_protocol::Error::Expired)))
                        if !self.retried_expired =>
                    {
                        // Section 7.1: a page refused as too old is asked
                        // for again at once, once.
                        self.retried_expired = true;
                        (PollOutcome::Refused("expired"), Duration::ZERO)
                    }
                    Err(ProviderError::Refused(refusal)) => {
                        tracing::warn!(code = refusal.code(), "a delist page failed verification");
                        self.retried_expired = false;
                        let wait = self.failed(None);
                        (PollOutcome::Refused(refusal.code()), wait)
                    }
                    Err(error) => {
                        tracing::warn!(%error, "a delist page could not be applied");
                        let wait = self.failed(None);
                        (PollOutcome::Provider(crate::problem::code_of(&error)), wait)
                    }
                },
            },
        };
        if let Ok(status) = self.provider.delist_status().await {
            alert |= self.note_staleness(&status);
        }
        PollStep {
            outcome,
            wait,
            alert,
        }
    }

    /// Asks the source for the page after the cursor of `status`, for at
    /// most the request timeout. Meanwhile it checks at the time of the
    /// alert, by the provider clock, whether the alert is due.
    async fn fetch(&self, status: DelistStatus) -> Result<Vec<u8>, FetchError> {
        fetch_watching(
            self.source.fetch(self.provider.id(), status.cursor),
            self.timings.request_timeout,
            until_stale(&status),
            || self.provider.delist_status(),
            |status| self.note_staleness(status),
        )
        .await
    }

    /// Records whether the alert is due by `status`, and logs it if it is.
    /// Returns whether it is.
    fn note_staleness(&self, status: &DelistStatus) -> bool {
        if status.stale {
            tracing::error!(
                fresh_since = status.fresh_since.as_secs(),
                "no fresh delist page for 1800 seconds; the operator should check the hub"
            );
        }
        self.stale
            .send_if_modified(|stale| std::mem::replace(stale, status.stale) != status.stale);
        status.stale
    }

    /// Notes a failed poll and returns the pause before the next one: the
    /// backoff, raised to `retry_after` if that is larger and at most
    /// [`MAX_POLL_PAUSE`]. A larger `Retry-After` is disregarded, so a
    /// forged value cannot stop the polls.
    fn failed(&mut self, retry_after: Option<Duration>) -> Duration {
        self.failures = self.failures.saturating_add(1);
        let backoff = self.timings.backoff(self.failures);
        match retry_after {
            Some(after) if after <= MAX_POLL_PAUSE => backoff.max(after),
            _ => backoff,
        }
    }

    /// Polls until the future is dropped, waiting as each step says.
    pub async fn run(mut self) {
        loop {
            let step = self.poll_once().await;
            if !step.wait.is_zero() {
                tokio::time::sleep(step.wait).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use ws_protocol::UnixTime;

    use super::*;

    /// A status read that tells the test it started and never ends, as a
    /// database read held past the request timeout. Time is paused, so the
    /// deadline passes only when the test moves the clock, after the read
    /// started.
    #[tokio::test(start_paused = true)]
    async fn a_held_status_read_leaves_the_fetch_deadline_running() {
        const DEADLINE: Duration = Duration::from_secs(10);
        let reads = AtomicUsize::new(0);
        let (started, mut read_started) = tokio::sync::mpsc::unbounded_channel();
        let read_status = || {
            reads.fetch_add(1, Ordering::SeqCst);
            let _ = started.send(());
            std::future::pending::<Result<DelistStatus, ProviderError>>()
        };
        // A fetch that never answers, and the alert due at once, so the
        // watch reads the status before the deadline.
        let mut fetching = std::pin::pin!(fetch_watching(
            std::future::pending(),
            DEADLINE,
            Duration::ZERO,
            read_status,
            |_| false,
        ));
        let start = tokio::time::Instant::now();
        tokio::select! {
            fetched = &mut fetching => panic!("the fetch ended before the read started: {fetched:?}"),
            _ = read_started.recv() => {}
        }
        assert!(start.elapsed() < DEADLINE);
        tokio::time::advance(DEADLINE).await;
        // A fetch the held read kept past its deadline would end only at
        // this outer limit, which the paused clock reaches by itself.
        let fetched = tokio::time::timeout(DEADLINE * 6, fetching)
            .await
            .expect("the fetch outlived its deadline while a status read was held");
        assert_eq!(fetched, Err(FetchError::Transport("timed out".to_owned())));
        // The one status read had started and was still held when the
        // deadline ended the fetch.
        assert_eq!(reads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn until_stale_counts_from_fresh_since() {
        let status = DelistStatus {
            cursor: 0,
            fresh_since: UnixTime::from_secs(1000),
            clock: UnixTime::from_secs(1000 + DELIST_ALERT_SECS - 5),
            stale: false,
        };
        assert_eq!(until_stale(&status), Duration::from_secs(5));
    }
}
