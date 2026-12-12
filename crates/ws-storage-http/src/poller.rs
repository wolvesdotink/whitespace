//! The delist poll loop of section 7.1 of the binding: the provider as a
//! client of the hub's delist endpoint.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use ws_protocol::ProviderId;
use ws_storage::{
    DelistApplied, KeySource, Provider, ProviderError, Refusal, StateStore, StorageBackend,
    SystemClock,
};

use crate::config::{MAX_POLL_PAUSE, PollTimings};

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

/// Where the poller gets delist pages: the hub's endpoint
/// `GET {hub}/storage/v1/providers/{provider id}/delistings?after={cursor}`.
///
/// [`HttpDelistSource`](crate::HttpDelistSource) asks the hub over HTTP.
/// Tests and hosts with their own HTTP client implement it themselves.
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
pub struct DelistPoller<B, S, K, C> {
    provider: Provider<B, S, K, C>,
    source: std::sync::Arc<dyn DelistSource>,
    timings: PollTimings,
    failures: u32,
    retried_expired: bool,
}

impl<B, S, K, C> DelistPoller<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// A poller of `provider` that asks `source` with `timings`.
    pub fn new(
        provider: Provider<B, S, K, C>,
        source: std::sync::Arc<dyn DelistSource>,
        timings: PollTimings,
    ) -> Self {
        Self {
            provider,
            source,
            timings,
            failures: 0,
            retried_expired: false,
        }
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
            Ok(status) => match self.source.fetch(self.provider.id(), status.cursor).await {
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
        if let Ok(status) = self.provider.delist_status().await
            && status.stale
        {
            tracing::error!(
                fresh_since = status.fresh_since.as_secs(),
                "no fresh delist page for 1800 seconds; the operator should check the hub"
            );
            alert = true;
        }
        PollStep {
            outcome,
            wait,
            alert,
        }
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
