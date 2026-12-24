//! Which accounts a provider stores for, and how much: the abuse limits of
//! section 10 of the HTTP binding that the provider decides.

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use ws_protocol::AccountId;

use crate::{ProviderError, Refusal, StorageError};

/// Per-account limits that the state store enforces in the atomic step
/// that reserves a grant id, so that they hold across every process that
/// shares the state store. `None` means no limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AccountLimits {
    /// The most uploads of one account that may hold a reservation at the
    /// same time.
    pub max_uploads: Option<u32>,
    /// The most bytes one account may have stored: the objects attached
    /// under its grants, plus the uploads of it that hold a reservation or
    /// wait for step 2, plus the new upload. See [`AccountUsage`] for what
    /// counts, and for the rows that count for no account.
    pub max_bytes: Option<u64>,
}

impl AccountLimits {
    /// Whether any limit is set.
    pub fn any(&self) -> bool {
        self.max_uploads.is_some() || self.max_bytes.is_some()
    }
}

/// How much one account uses, as the state store counts it for
/// [`AccountLimits`].
///
/// # Rows from before the accounting
///
/// Migration 0003 of the state store added the account to grant records
/// and objects. Rows from before it have none, so their bytes count for
/// no account: an object attached before the upgrade, a record that held
/// a reservation, and a record that completed step 1 and waits for step
/// 2. That stays so when restart recovery or record removal later
/// attaches the staged generation of such a record: the object takes the
/// account of its record, which is none. These bytes leave the count once
/// the objects end. An operator who upgrades a provider with stored data
/// should expect usage below the true figure until then.
///
/// A retain-until recorded before per-account holds can keep an attached
/// generation live without a charge, including a generation attached later
/// under that deadline. A newer per-account hold charges the object while
/// that hold is live.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AccountUsage {
    /// Bytes of the account's live holds that have a size: each object
    /// the account holds through an upload hold or a lease, counted once,
    /// at the size it was admitted with, also while the object is absent.
    pub stored_bytes: u64,
    /// Bytes of the account's uploads that hold a reservation, or that
    /// completed step 1 and wait for step 2, except those whose content
    /// id and size a live hold of the account with a size covers. Each
    /// content id and size counts once.
    pub pending_bytes: u64,
    /// The account's uploads that hold a reservation now.
    pub uploads: u32,
}

/// The options of a [`Provider`](crate::Provider), see
/// [`Provider::with_options`](crate::Provider::with_options).
#[derive(Debug, Clone)]
pub struct ProviderOptions {
    /// Which accounts the provider stores for, and their limits.
    pub uploads: UploadPolicy,
    /// How a download watches whether its object is still live, see
    /// [`Download::ended`](crate::Download::ended).
    pub watch: WatchTimings,
    /// How long the one statement of a metering step that reads the holds
    /// may run, [`DEFAULT_METER_READ_TIMEOUT`] by default. A shorter
    /// statement timeout the session inherits stays in force. A read that
    /// runs longer fails the step with
    /// [`MeteringPart::Read`](crate::MeteringPart::Read).
    pub meter_read_timeout: Duration,
    /// How long a check may take whether the backend has the bytes of the
    /// objects of a lease, an upload or a download,
    /// [`DEFAULT_CHECK_TIMEOUT`] by default. The check of a lease or an
    /// upload runs under database locks. One that takes longer fails the
    /// request with [`StorageError::Unavailable`] and changes nothing.
    pub check_timeout: Duration,
}

/// The default of [`ProviderOptions::check_timeout`]: 10 seconds. A lease
/// checks up to 2048 objects. A backend that asks 32 at a time over a
/// network, at 100 ms for an answer, needs 6.4 seconds for them.
pub const DEFAULT_CHECK_TIMEOUT: Duration = Duration::from_secs(10);

/// The default of [`ProviderOptions::meter_read_timeout`]: 30 seconds.
pub const DEFAULT_METER_READ_TIMEOUT: Duration = Duration::from_secs(30);

impl Default for ProviderOptions {
    fn default() -> Self {
        Self {
            uploads: UploadPolicy::default(),
            watch: WatchTimings::default(),
            meter_read_timeout: DEFAULT_METER_READ_TIMEOUT,
            check_timeout: DEFAULT_CHECK_TIMEOUT,
        }
    }
}

/// The product default for per-account storage: 10 GiB.
pub const DEFAULT_MAX_STORED_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// The product default for per-account concurrent uploads.
pub const DEFAULT_MAX_UPLOADS: u32 = 8;

/// The future [`ServedAccounts::serves`] returns.
pub type ServesFuture<'a> = Pin<Box<dyn Future<Output = Result<bool, StorageError>> + Send + 'a>>;

/// The accounts a self-hosted provider stores for, kept by whoever runs the
/// provider. The provider asks on every upload and every lease and keeps no
/// answer, so a change holds from the next request on.
pub trait ServedAccounts: std::fmt::Debug + Send + Sync {
    /// Whether the provider stores for `account`. An error fails the
    /// request as a failure of the provider's own storage, which the sender
    /// tries again; it is never read as "not served".
    fn serves(&self, account: AccountId) -> ServesFuture<'_>;
}

/// Which accounts a provider stores for, and how much each may use.
///
/// The default serves every account without limits.
#[derive(Debug, Clone, Default)]
pub struct UploadPolicy {
    served: Option<Arc<dyn ServedAccounts>>,
    limits: AccountLimits,
}

impl UploadPolicy {
    /// Every account, no limits.
    pub fn new() -> Self {
        Self::default()
    }

    /// Stores only for the accounts `served` names, as a self-hosted
    /// provider does. For any other account an upload is refused with
    /// `account_not_served` before the grant id is reserved, and a lease
    /// before it changes anything.
    #[must_use]
    pub fn serve_only(mut self, served: Arc<dyn ServedAccounts>) -> Self {
        self.served = Some(served);
        self
    }

    /// Lets at most `max` uploads of one account hold a reservation at the
    /// same time. One more is refused with `rate_limited`.
    #[must_use]
    pub fn max_concurrent_uploads(mut self, max: u32) -> Self {
        self.limits.max_uploads = Some(max);
        self
    }

    /// Lets one account store at most `max` bytes, see
    /// [`AccountLimits::max_bytes`]. An upload that would pass it is
    /// refused with `rate_limited`.
    #[must_use]
    pub fn max_stored_bytes(mut self, max: u64) -> Self {
        self.limits.max_bytes = Some(max);
        self
    }

    /// Refuses an account the provider does not store for.
    pub(crate) async fn check_served(&self, account: AccountId) -> Result<(), ProviderError> {
        match &self.served {
            Some(served) if !served.serves(account).await? => Err(Refusal::AccountNotServed.into()),
            _ => Ok(()),
        }
    }

    /// The per-account limits.
    pub fn limits(&self) -> AccountLimits {
        self.limits
    }
}

/// How often a download looks again at whether its object is still live,
/// while it waits in [`Download::ended`](crate::Download::ended).
///
/// A delisting or a deletion decision of the same provider instance sets
/// the end signal of every open download of the object in that instance,
/// after the decision is durable, see
/// [`Download::on_end`](crate::Download::on_end). These timings cover the
/// rest: an object whose retain until passes by the clock, and a
/// delisting by another process that shares the state store. The download
/// sets its signal when one of these checks finds the object no longer
/// served.
///
/// Neither is a bound on when the download observes a change. A read of
/// the state store can wait for a database connection or a row lock, and
/// the task that runs the checks waits to be scheduled, so both can delay
/// observation beyond these intervals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchTimings {
    /// How often the download compares the system time with the last
    /// known time its object stops being live, which costs nothing. On the
    /// first tick at or after that time, it attempts a read of the state
    /// store. 1 second by default.
    pub tick: Duration,
    /// How long after its last read attempt the download attempts another
    /// read in any case, measured from the start of the watch until the
    /// first attempt. It reads on the first tick at or after that, so a
    /// tick longer than this delays the read to that tick. 30 seconds by
    /// default.
    pub recheck: Duration,
}

impl Default for WatchTimings {
    fn default() -> Self {
        Self {
            tick: Duration::from_secs(1),
            recheck: Duration::from_secs(30),
        }
    }
}
