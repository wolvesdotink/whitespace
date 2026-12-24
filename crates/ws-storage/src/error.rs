//! Errors: protocol refusals apart from storage failures.

use crate::GenerationId;

/// Why a provider refused a request. The request broke a rule of the
/// protocol, or asked for something the provider does not have. Sending
/// the same request again gives the same answer, unless time or state
/// changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Refusal {
    /// A check of `docs/protocol/storage.md` failed, with the error code of
    /// its section 18. For example `wrong_provider` for a grant of another
    /// provider, `expired` for a grant whose completion deadline passed
    /// (section 10.3) and `size_mismatch` or `hash_mismatch` for uploaded
    /// bytes (section 5.3).
    #[error("{0}")]
    Protocol(ws_protocol::Error),
    /// The grant id already has a record, reserved or completed, so this
    /// upload cannot reserve it (section 10.3, step 4).
    #[error("grant already used")]
    GrantInUse,
    /// The reserved record of this upload no longer exists or holds
    /// another upload id, when the provider sets up staging before the
    /// first byte or when the upload completes (section 10.3, step 1).
    #[error("reservation lost")]
    ReservationLost,
    /// The content id is on the provider's delist list, at step 3 before
    /// the first byte or at step 2 (section 10.3, section 16).
    #[error("delisted")]
    Delisted,
    /// The provider does not serve this content id: it never had it, the
    /// object is no longer live or is delisted, or its bytes are not
    /// attached yet (sections 10.4 and 11).
    #[error("not found")]
    NotFound,
    /// The requested byte range is empty or reaches past the end of the
    /// object.
    #[error("range not satisfiable")]
    RangeNotSatisfiable,
    /// The provider does not store for the account the grant or the lease
    /// names (section 10 of the HTTP binding). Checked before the grant id
    /// is reserved and before the lease is applied, so neither changes
    /// anything. The same answer refuses a
    /// grant that the hub revoked because it deleted the grant's account
    /// ([`end_account`](crate::end_account)), at the reservation or at step
    /// 2 of an upload already under way.
    #[error("account not served")]
    AccountNotServed,
    /// The upload would pass a limit of its account: too many uploads at
    /// once, or too many bytes stored (section 10 of the HTTP binding).
    /// Checked in the step that reserves the grant id, which then reserves
    /// nothing.
    #[error("rate limited")]
    RateLimited,
    /// A lease whose new holds would take its account above the byte
    /// limit, counting pending uploads and the capacity the account's holds
    /// reserve for absent objects (sections 10 and 13 of the HTTP
    /// binding). Checked in the step that applies the lease, which then
    /// changes nothing.
    #[error("storage full")]
    StorageFull,
}

impl Refusal {
    /// The error code of section 18 of the specification: for
    /// [`Refusal::Protocol`] a code of its first table, for the others a
    /// provider refusal code of its second, or for
    /// [`Refusal::AccountNotServed`], [`Refusal::RateLimited`] and
    /// [`Refusal::StorageFull`] a code of
    /// section 9 of the HTTP binding. Section 9 of
    /// `docs/protocol/storage-http.md` maps each code to a status code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Protocol(error) => error.code(),
            Self::GrantInUse => "grant_in_use",
            Self::ReservationLost => "reservation_lost",
            Self::Delisted => "delisted",
            Self::NotFound => "not_found",
            Self::RangeNotSatisfiable => "range_not_satisfiable",
            Self::AccountNotServed => "account_not_served",
            Self::RateLimited => "rate_limited",
            Self::StorageFull => "storage_full",
        }
    }
}

impl From<ws_protocol::Error> for Refusal {
    fn from(error: ws_protocol::Error) -> Self {
        Self::Protocol(error)
    }
}

/// A failure of the provider's own storage: the disk, the database or the
/// operating system. The request may succeed when sent again.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StorageError {
    /// A filesystem operation failed.
    #[error("{what}: {source}")]
    Io {
        /// What the backend was doing.
        what: &'static str,
        /// The error from the operating system.
        #[source]
        source: std::io::Error,
    },
    /// The place where the backend keeps the bytes does not answer, or not
    /// in a way that says anything about them. The same call may succeed
    /// later. The text says what failed, without any account or content id.
    #[error("the storage does not answer: {0}")]
    Unavailable(String),
    /// The bucket cannot keep what the provider promises, see
    /// [`S3Backend::open`](crate::S3Backend::open). The text says why, for
    /// the operator.
    #[error("{0}")]
    Unfit(String),
    /// The backend has no bytes for this generation.
    #[error("generation {0} has no bytes")]
    MissingGeneration(GenerationId),
    /// A database query failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// The schema migrations failed.
    #[error("migration: {0}")]
    Migration(#[from] ws_core::Error),
    /// Stored state breaks an invariant, for example a content id of the
    /// wrong length in the database.
    #[error("corrupt state: {0}")]
    Corrupt(&'static str),
    /// The operating system random source failed.
    #[error("random source failed")]
    Randomness,
    /// Another provider holds the claim on this backend, see
    /// [`StorageBackend::claim`](crate::StorageBackend::claim). A provider
    /// keeps its claim until its last clone is gone, see
    /// [`Provider::close`](crate::Provider::close).
    #[error("another provider uses this backend")]
    BackendClaimed,
    /// Another process holds the claim on this provider state, see
    /// [`PgStateStore::claim`](crate::PgStateStore::claim).
    #[error("another process holds this provider state")]
    StateClaimed,
    /// The provider state belongs to another provider or another backend
    /// directory, or the backend directory belongs to other state, see
    /// [`PgStateStore::claim`](crate::PgStateStore::claim). The text says
    /// which.
    #[error("{0}")]
    StateMismatch(&'static str),
    /// The provider state has an owner row, and this store does not hold
    /// its claim: a store in shared mode never changes state that a
    /// claimed process owns, see
    /// [`PgStateStore`](crate::PgStateStore).
    #[error("the provider state is owned by a claimed process; this store holds no claim")]
    StateOwned,
    /// An adoption found that the provider state and the backend directory
    /// do not belong together, see
    /// [`ClaimMode::Adopt`](crate::ClaimMode::Adopt). Nothing was bound.
    #[error(
        "adoption refused: {missing} attached generations have no regular file of the \
         recorded size in the backend directory, and {unnamed} files of the directory are \
         named by no record"
    )]
    AdoptionRefused {
        /// Attached generations without a published regular file of the
        /// recorded size: missing, a link, a directory, or another length.
        missing: usize,
        /// Published files that nothing in the state names.
        unnamed: usize,
    },
    /// This process lost its claim on the provider state: its claim
    /// connection ended, or another process claimed the state since. The
    /// store changes nothing more.
    #[error("this process lost its claim on the provider state")]
    StateLost,
    /// A blocking task panicked or was cancelled.
    #[error("background task failed")]
    Task,
    /// An earlier write to this upload was cancelled before it finished,
    /// so the staged bytes may differ from what the upload verified. The
    /// upload is discarded; the grant can be used again while it is
    /// valid.
    #[error("an earlier write was cancelled before it finished")]
    Interrupted,
    /// The usage sink of a metering step failed. The text says why, without
    /// any account or content id.
    #[error("usage sink: {0}")]
    Metering(String),
    /// Another metering step moved the metering cursor while this one ran.
    /// This one committed nothing; the next step charges the time.
    #[error("another metering step ran at the same time")]
    MeteringRaced,
    /// The server ended a part of a metering step: it ran past its time
    /// limit, or someone cancelled it (`pg_cancel_backend`), which the
    /// server reports with the same code as a statement timeout. The step
    /// committed nothing and its served bytes wait for the next step.
    #[error("the metering step was cancelled or exceeded its statement timeout in {0}")]
    MeteringTimedOut(MeteringPart),
    /// A test hook stopped the operation here, as a crash would.
    #[cfg(test)]
    #[error("simulated crash")]
    Crashed,
}

/// The part of a metering step that ran past its time limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MeteringPart {
    /// The read of the holds, under
    /// [`ProviderOptions::meter_read_timeout`](crate::ProviderOptions::meter_read_timeout).
    /// A time limit the session inherits from its role or database, such
    /// as a `transaction_timeout`, that ends the step during the read is
    /// reported as this part too.
    #[error("the read of the holds")]
    Read,
    /// The sink's part, from the call of
    /// [`UsageSink::record`](crate::UsageSink::record) to the commit, under
    /// the limit the sink sets: the sink reported [`SinkTimedOut`], or a
    /// statement after it ran into a server time limit.
    ///
    /// [`SinkTimedOut`]: crate::SinkTimedOut
    #[error("the sink's part")]
    Sink,
}

impl StorageError {
    pub(crate) fn io(what: &'static str) -> impl FnOnce(std::io::Error) -> Self {
        move |source| Self::Io { what, source }
    }
}

/// Everything a [`Provider`](crate::Provider) operation can return as an
/// error.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ProviderError {
    /// The request was refused under the protocol.
    #[error("refused: {0}")]
    Refused(#[from] Refusal),
    /// The provider's storage failed.
    #[error("storage: {0}")]
    Storage(#[from] StorageError),
    /// [`Provider::recover`](crate::Provider::recover) has not run yet.
    /// Section 10.3 requires restart recovery before the first upload.
    #[error("restart recovery has not run")]
    NotRecovered,
}

impl ProviderError {
    /// The refusal, if this is one.
    pub fn refusal(&self) -> Option<Refusal> {
        match self {
            Self::Refused(refusal) => Some(*refusal),
            _ => None,
        }
    }
}

impl From<ws_protocol::Error> for ProviderError {
    fn from(error: ws_protocol::Error) -> Self {
        Self::Refused(Refusal::Protocol(error))
    }
}
