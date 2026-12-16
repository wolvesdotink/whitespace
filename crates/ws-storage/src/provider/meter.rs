//! Usage metering of a provider on Postgres, see `crate::meter`.

use std::sync::Arc;

use super::Provider;
use crate::meter::Metered;
use crate::{KeySource, PgStateStore, StorageBackend, StorageError, SystemClock, UsageSink};

impl<B, K, C> Provider<B, PgStateStore, K, C>
where
    B: StorageBackend,
    K: KeySource,
    C: SystemClock,
{
    /// Runs one metering step: charges the bytes stored since the last
    /// step and the bytes served since then, and hands the usage to `sink`
    /// in the step's transaction (see [`UsageSink`]). Run it every few
    /// minutes and once more at shutdown.
    ///
    /// The first call turns on the counting of served bytes; before it,
    /// downloads count nothing. Run the first step before
    /// [`recover`](Self::recover) and before the provider serves, so that
    /// every chunk counts and no hold changes before the step charges the
    /// time since the last process. The step needs no recovery.
    ///
    /// The step runs in a task of its own, so a dropped caller never stops
    /// it half way. If it fails, the served bytes it took go back to
    /// memory for the next step, and nothing commits.
    ///
    /// # Errors
    ///
    /// A [`StorageError`] if the database or the sink fails,
    /// [`StorageError::MeteringTimedOut`] if a part of the step ran past its
    /// time limit, or [`StorageError::MeteringRaced`] if another step ran at
    /// the same time.
    pub async fn meter(&self, sink: Arc<dyn UsageSink>) -> Result<Metered, StorageError> {
        self.detached(move |p| async move {
            p.inner.served.start();
            let served = p.inner.served.take();
            let now = p.inner.clock.now();
            let limit = p.inner.options.meter_read_timeout;
            let result = p
                .inner
                .state
                .meter(now, &served, sink.as_ref(), limit)
                .await;
            if result.is_err() {
                p.inner.served.restore(served);
            }
            result
        })
        .await?
    }
}
