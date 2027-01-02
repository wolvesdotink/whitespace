//! The hub's hosted storage provider as the module sees it, and the
//! settings of hosted storage.
//!
//! The module talks to the provider only through [`HostedStorage`]: it
//! reads an account's usage as it would be with a proposed upload,
//! fetches and verifies an object for the scan (steps 1 to 3 of the
//! publish gate of section 8 of `docs/protocol/storage.md`), stores an
//! object the hub derived, and delivers a lease and gets
//! its acknowledgement back as bytes (step 4 and section 10.5). A
//! registration delivers its lease on the condition that every listed
//! object is present, an operation of the in-process provider that the
//! protocol and its HTTP binding do not have. [`ProviderStorage`] implements it over a
//! [`ws_storage::Provider`] in the same process. The module parses and
//! checks every acknowledgement itself, as it would one from a provider
//! across the network.

use std::collections::TryReserveError;
use std::fmt;
use std::future::Future;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::sync::Arc;

use tokio::sync::mpsc::Receiver;
use ws_core::ModerationScanner;
use ws_protocol::limits::{MAX_CLOCK_SKEW_SECS, MAX_OBJECT_SIZE};
use ws_protocol::{AccountId, ContentId, ObjectVerifier, ProviderId, check_base_url};
use ws_storage::{
    AccountUsage, ByteRange, Conditional, KeySource, Provider, ProviderError, Refusal, StateStore,
    StorageBackend, SystemClock,
};

use crate::avif::AvifDecoder;
use crate::keys::GrantKey;
use crate::known::List;
use crate::scan::{ImageScanner, SCAN_SLOTS, ScanGate, Scanner};

/// A future of a [`HostedStorage`] method.
pub type StorageFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, StorageFailure>> + Send + 'a>>;

/// Why a call to the hosted provider failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageFailure {
    /// The provider is not ready, such as before its restart recovery.
    /// The request may succeed later.
    Unavailable,
    /// The provider's storage failed.
    Failed(String),
}

/// What fetching an object from the hosted provider found.
#[derive(Clone, PartialEq, Eq)]
pub enum Fetched {
    /// The provider serves the object, and these bytes have the size and
    /// the content id asked for (section 5.3).
    Verified(Vec<u8>),
    /// The provider does not serve the object.
    Absent,
    /// The provider serves the content id with another size.
    SizeMismatch,
    /// The bytes the provider serves do not hash to the content id.
    HashMismatch,
}

impl fmt::Debug for Fetched {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // The bytes are a creator's upload: never in a log.
            Self::Verified(bytes) => write!(f, "Verified({} bytes)", bytes.len()),
            Self::Absent => f.write_str("Absent"),
            Self::SizeMismatch => f.write_str("SizeMismatch"),
            Self::HashMismatch => f.write_str("HashMismatch"),
        }
    }
}

/// The size of an object the hub fetches to scan: at most the input
/// limit of the scanner, checked when it is made, so a fetch never holds
/// or reserves more bytes than the scanner reads, whatever size an entry
/// names. Only the scan makes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanSize(u64);

impl ScanSize {
    /// `size`, if `scanner` reads that many bytes.
    pub(crate) fn new(size: u64, scanner: &dyn Scanner) -> Option<Self> {
        (size <= scanner.max_input_bytes()).then_some(Self(size))
    }

    /// The size in bytes.
    pub fn get(self) -> u64 {
        self.0
    }
}

/// What the hosted provider answered to a lease.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaseAnswer {
    /// The provider accepted the lease and sent these acknowledgement
    /// bytes (section 10.5), still to parse and check.
    Acknowledged(Vec<u8>),
    /// The provider refused the lease with this error code.
    Refused(&'static str),
    /// The lease was delivered with [`Apply::IfAllPresent`] and these
    /// listed objects are absent, so the provider applied nothing.
    NotApplied(Vec<ContentId>),
}

/// When the provider applies a delivered lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Apply {
    /// As section 10.5 says: to every listed content id, present or not.
    Always,
    /// Only if every listed object is present, with its file, in the same
    /// step that applies the lease. Otherwise the provider changes no
    /// hold and answers [`LeaseAnswer::NotApplied`]. Only the in-process
    /// provider offers this; neither the protocol nor its HTTP binding
    /// has it.
    IfAllPresent,
}

/// The hosted provider, as the module uses it.
pub trait HostedStorage: Send + Sync + 'static {
    /// The provider id.
    fn provider_id(&self) -> ProviderId;

    /// How much `account` uses at the provider.
    fn account_usage(&self, account: AccountId) -> StorageFuture<'_, AccountUsage>;

    /// How much `account` would use at the provider with a new upload of
    /// the object `id` of `size` bytes, from one snapshot at one provider
    /// clock reading. An object that a live hold of the account with that
    /// size already charges adds no bytes. `uploads` does not count the
    /// new upload.
    fn upload_usage(
        &self,
        account: AccountId,
        id: ContentId,
        size: u64,
    ) -> StorageFuture<'_, AccountUsage>;

    /// The size at which the provider serves the object `id` now, or
    /// `None` if it does not serve it, without reading its bytes.
    fn object_size(&self, id: ContentId) -> StorageFuture<'_, Option<u64>>;

    /// The size at which the provider serves the object `id` now, if a live
    /// hold of `account` keeps it: `account` uploaded these bytes, or a
    /// manifest of it names them. `None` for an object only others hold, as
    /// for one nobody uploaded.
    fn held_size(&self, account: AccountId, id: ContentId) -> StorageFuture<'_, Option<u64>>;

    /// The bytes `range` of the object `id`, not verified, or `None` if the
    /// provider does not serve the object or it ends before the range does.
    /// The bytes are held in memory, so the caller bounds the range.
    fn read_range(&self, id: ContentId, range: ByteRange) -> StorageFuture<'_, Option<Vec<u8>>>;

    /// Fetches the object `id` and verifies it against `id` and `size`.
    /// Reads at most `size` bytes: a provider that serves more is answered
    /// [`Fetched::SizeMismatch`] once the bytes pass `size`. The bytes are
    /// held in memory, so `size` is a [`ScanSize`], which is at most the
    /// scanner's input limit.
    fn fetch_object(&self, id: ContentId, size: ScanSize) -> StorageFuture<'_, Fetched>;

    /// The bytes of the object `id` of `size` bytes, not verified, also when
    /// the provider serves it to nobody, or `None` if it holds none. For the
    /// hub's moderators.
    fn kept_object(&self, id: ContentId, size: ScanSize) -> StorageFuture<'_, Option<Vec<u8>>>;

    /// Stores the object that the upload grant `grant` names from the
    /// pieces `bytes` gives, and keeps it for the upload hold, as an upload
    /// by a device. Holds one piece at a time. The provider verifies the
    /// size and the content id, so pieces that end early store nothing.
    /// The inner error is the code the provider refused the upload with.
    fn store_object(
        &self,
        grant: Vec<u8>,
        bytes: Receiver<Vec<u8>>,
    ) -> StorageFuture<'_, Result<(), &'static str>>;

    /// Delivers the lease envelope `envelope`, applied as `apply` says.
    fn deliver_lease(&self, envelope: Vec<u8>, apply: Apply) -> StorageFuture<'_, LeaseAnswer>;
}

/// [`HostedStorage`] over a provider in the same process.
pub struct ProviderStorage<B, S, K, C> {
    provider: Provider<B, S, K, C>,
}

impl<B, S, K, C> ProviderStorage<B, S, K, C> {
    /// The hosted storage of `provider`.
    pub fn new(provider: Provider<B, S, K, C>) -> Self {
        Self { provider }
    }
}

fn failure(error: ProviderError) -> StorageFailure {
    match error {
        ProviderError::NotRecovered => StorageFailure::Unavailable,
        other => StorageFailure::Failed(other.to_string()),
    }
}

impl<B, S, K, C> HostedStorage for ProviderStorage<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    fn provider_id(&self) -> ProviderId {
        self.provider.id()
    }

    fn account_usage(&self, account: AccountId) -> StorageFuture<'_, AccountUsage> {
        Box::pin(async move { self.provider.account_usage(account).await.map_err(failure) })
    }

    fn upload_usage(
        &self,
        account: AccountId,
        id: ContentId,
        size: u64,
    ) -> StorageFuture<'_, AccountUsage> {
        Box::pin(async move {
            self.provider
                .upload_usage(account, id, size)
                .await
                .map_err(failure)
        })
    }

    fn object_size(&self, id: ContentId) -> StorageFuture<'_, Option<u64>> {
        Box::pin(async move {
            // Opening reads the provider's state and checks the file, and
            // sends nothing; the download is dropped unread.
            match self.provider.open(id, None).await {
                Ok(download) => Ok(Some(download.unmetered().object_size())),
                Err(ProviderError::Refused(Refusal::NotFound)) => Ok(None),
                Err(other) => Err(failure(other)),
            }
        })
    }

    fn held_size(&self, account: AccountId, id: ContentId) -> StorageFuture<'_, Option<u64>> {
        Box::pin(async move {
            if !self.provider.holds(account, id).await.map_err(failure)? {
                return Ok(None);
            }
            self.object_size(id).await
        })
    }

    fn read_range(&self, id: ContentId, range: ByteRange) -> StorageFuture<'_, Option<Vec<u8>>> {
        Box::pin(async move {
            let read = async {
                let mut download = self.provider.open(id, Some(range)).await?.unmetered();
                let mut bytes = Vec::new();
                while let Some(chunk) = download.next_chunk().await? {
                    bytes.extend_from_slice(&chunk);
                }
                Ok(bytes)
            };
            match read.await {
                Ok(bytes) => Ok(Some(bytes)),
                Err(ProviderError::Refused(Refusal::NotFound | Refusal::RangeNotSatisfiable)) => {
                    Ok(None)
                }
                Err(other) => Err(failure(other)),
            }
        })
    }

    fn fetch_object(&self, id: ContentId, size: ScanSize) -> StorageFuture<'_, Fetched> {
        Box::pin(async move {
            // The hub's own read: no served bytes for anybody.
            let mut download = match self.provider.open(id, None).await {
                Ok(download) => download.unmetered(),
                Err(ProviderError::Refused(Refusal::NotFound)) => return Ok(Fetched::Absent),
                Err(other) => return Err(failure(other)),
            };
            if download.object_size() != size.get() {
                return Ok(Fetched::SizeMismatch);
            }
            let mut collected = Collected::new(id, size).map_err(|_| {
                StorageFailure::Failed("no memory for the bytes of an object".to_owned())
            })?;
            loop {
                match download.next_chunk().await {
                    Ok(Some(chunk)) => {
                        if !collected.push(&chunk) {
                            return Ok(Fetched::SizeMismatch);
                        }
                    }
                    Ok(None) => return Ok(collected.finish()),
                    // The object ended or was delisted while the hub read
                    // it: the provider no longer serves it.
                    Err(ProviderError::Refused(Refusal::NotFound)) => return Ok(Fetched::Absent),
                    Err(other) => return Err(failure(other)),
                }
            }
        })
    }

    fn kept_object(&self, id: ContentId, size: ScanSize) -> StorageFuture<'_, Option<Vec<u8>>> {
        Box::pin(async move {
            self.provider
                .read_unserved(id, size.get())
                .await
                .map_err(failure)
        })
    }

    fn store_object(
        &self,
        grant: Vec<u8>,
        mut bytes: Receiver<Vec<u8>>,
    ) -> StorageFuture<'_, Result<(), &'static str>> {
        Box::pin(async move {
            let stored = async {
                let mut upload = self.provider.start_upload(&grant, None).await?;
                while let Some(piece) = bytes.recv().await {
                    upload.write(&piece).await?;
                }
                upload.finish().await
            };
            match stored.await {
                Ok(_) => Ok(Ok(())),
                Err(ProviderError::Refused(refusal)) => Ok(Err(refusal.code())),
                Err(other) => Err(failure(other)),
            }
        })
    }

    fn deliver_lease(&self, envelope: Vec<u8>, apply: Apply) -> StorageFuture<'_, LeaseAnswer> {
        Box::pin(async move {
            let answer = match apply {
                Apply::Always => self
                    .provider
                    .accept_lease(&envelope)
                    .await
                    .map(Conditional::Applied),
                Apply::IfAllPresent => self.provider.accept_lease_if_present(&envelope).await,
            };
            match answer {
                Ok(Conditional::Applied(acknowledgement)) => acknowledgement
                    .to_bytes()
                    .map(LeaseAnswer::Acknowledged)
                    .map_err(|err| StorageFailure::Failed(err.to_string())),
                Ok(Conditional::NotApplied { absent }) => Ok(LeaseAnswer::NotApplied(absent)),
                Err(ProviderError::Refused(refusal)) => Ok(LeaseAnswer::Refused(refusal.code())),
                Err(other) => Err(failure(other)),
            }
        })
    }
}

/// The bytes of an object as they arrive, verified against its content
/// id and size by section 5.3.
struct Collected {
    verifier: ObjectVerifier,
    bytes: Vec<u8>,
}

impl Collected {
    /// Reserves `size` bytes once, so the bytes never grow and copy as
    /// they arrive. A failed reservation is an error, not an abort.
    fn new(id: ContentId, size: ScanSize) -> Result<Self, TryReserveError> {
        let mut bytes = Vec::new();
        // A size that does not fit in memory fails the same way.
        bytes.try_reserve_exact(usize::try_from(size.get()).unwrap_or(usize::MAX))?;
        Ok(Self {
            verifier: ObjectVerifier::new(id, size.get()),
            bytes,
        })
    }

    /// Adds `chunk`, or returns `false` and keeps nothing of it if it
    /// takes the bytes past the size. The reader then stops.
    fn push(&mut self, chunk: &[u8]) -> bool {
        if self.verifier.update(chunk).is_err() {
            return false;
        }
        self.bytes.extend_from_slice(chunk);
        true
    }

    fn finish(self) -> Fetched {
        match self.verifier.finish() {
            Ok(()) => Fetched::Verified(self.bytes),
            Err(ws_protocol::Error::SizeMismatch) => Fetched::SizeMismatch,
            Err(_) => Fetched::HashMismatch,
        }
    }
}

/// The shortest lease term: two days, so that renewing once less than
/// half the term remains renews at least a day before the lease ends, as
/// section 10.4 asks.
pub const MIN_LEASE_TERM_SECS: u64 = 2 * 86_400;

/// The longest lease term: 365 days.
pub const MAX_LEASE_TERM_SECS: u64 = 365 * 86_400;

/// The default lease term: 7 days.
pub const DEFAULT_LEASE_TERM_SECS: u64 = 7 * 86_400;

/// The default of [`Limits::max_stored_bytes`]: 10 GiB.
pub const DEFAULT_MAX_STORED_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// The default of [`Limits::max_uploads`].
pub const DEFAULT_MAX_UPLOADS: u32 = 8;

/// The most uploads at once an operator may allow one account.
pub const MAX_MAX_UPLOADS: u32 = 1024;

/// The limits of hosted storage. The hosted provider enforces the two
/// account limits itself (its [`ws_storage::UploadPolicy`]): both in the
/// step that reserves a grant, and the byte limit also when it admits a
/// lease and when the bytes of a hold without a size attach. The binary
/// builds that policy from the same values. The module checks them before
/// it signs a grant, so that an app learns early that an upload cannot
/// succeed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes one account may store, counting uploads in progress.
    pub max_stored_bytes: u64,
    /// The most uploads one account may have running at once.
    pub max_uploads: u32,
    /// How long a lease of a manifest without an expiry time keeps its
    /// objects. The hub renews it once less than half the term remains.
    pub lease_term_secs: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_stored_bytes: DEFAULT_MAX_STORED_BYTES,
            max_uploads: DEFAULT_MAX_UPLOADS,
            lease_term_secs: DEFAULT_LEASE_TERM_SECS,
        }
    }
}

/// Why [`HostedMedia::new`] refused its settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
    /// The base URL breaks section 3 of `docs/protocol/storage-http.md`.
    BaseUrl,
    /// The lease term is outside [`MIN_LEASE_TERM_SECS`] to
    /// [`MAX_LEASE_TERM_SECS`].
    LeaseTerm,
    /// The upload limit is outside 1 to [`MAX_MAX_UPLOADS`].
    MaxUploads,
    /// The byte limit is 0.
    MaxStoredBytes,
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::BaseUrl => "the base URL breaks section 3 of the storage HTTP binding",
            Self::LeaseTerm => "the lease term is outside 2 to 365 days",
            Self::MaxUploads => "the upload limit is outside 1 to 1024",
            Self::MaxStoredBytes => "the byte limit is 0",
        })
    }
}

impl std::error::Error for SettingsError {}

/// Hosted storage, as the binary hands it to the module through
/// [`ws_core::AppState::with_extension`]. Without it the module runs with
/// hosted storage off: it signs no grants and accepts no manifests, and
/// still serves and deletes the manifests it has.
#[derive(Clone)]
pub struct HostedMedia {
    pub(crate) storage: Arc<dyn HostedStorage>,
    pub(crate) grant_key: GrantKey,
    pub(crate) base_url: String,
    pub(crate) limits: Limits,
    pub(crate) scanner: Arc<dyn Scanner>,
    pub(crate) scans: Arc<ScanGate>,
    pub(crate) known: Option<List>,
}

impl HostedMedia {
    /// Hosted storage over `storage`, at `base_url`, with grants and leases
    /// signed by `grant_key`, scanning with [`ImageScanner`] in
    /// [`SCAN_SLOTS`] slots.
    ///
    /// # Errors
    ///
    /// A [`SettingsError`] for settings that would let the hub break the
    /// protocol: a base URL that section 3 of the binding refuses, or a
    /// lease term too short to renew a day ahead.
    pub fn new(
        storage: Arc<dyn HostedStorage>,
        grant_key: GrantKey,
        base_url: &str,
        limits: Limits,
    ) -> Result<Self, SettingsError> {
        check_base_url(base_url.as_bytes()).map_err(|_| SettingsError::BaseUrl)?;
        if !(MIN_LEASE_TERM_SECS..=MAX_LEASE_TERM_SECS).contains(&limits.lease_term_secs) {
            return Err(SettingsError::LeaseTerm);
        }
        if !(1..=MAX_MAX_UPLOADS).contains(&limits.max_uploads) {
            return Err(SettingsError::MaxUploads);
        }
        if limits.max_stored_bytes == 0 {
            return Err(SettingsError::MaxStoredBytes);
        }
        Ok(Self {
            storage,
            grant_key,
            base_url: base_url.to_owned(),
            limits,
            scanner: Arc::new(ImageScanner::new()),
            scans: ScanGate::new(NonZeroUsize::new(SCAN_SLOTS).unwrap_or(NonZeroUsize::MIN)),
            known: None,
        })
    }

    /// The same hosted storage, scanning with `scanner` in `slots` slots.
    #[must_use]
    pub fn with_scanner(mut self, scanner: Arc<dyn Scanner>, slots: NonZeroUsize) -> Self {
        self.scanner = scanner;
        self.scans = ScanGate::new(slots);
        self
    }

    /// The same hosted storage, which also takes photos as AVIF and has
    /// `decoder` decode them.
    #[must_use]
    pub fn with_avif_decoder(mut self, decoder: AvifDecoder) -> Self {
        self.scanner = Arc::new(ImageScanner::new().with_avif_decoder(decoder));
        self
    }

    /// The same hosted storage, asking `list` about every picture before it
    /// keeps a verdict of it. What was scanned without a list is scanned and
    /// asked about at its next registration, and not before.
    #[must_use]
    pub fn with_known_images(mut self, list: Arc<dyn ModerationScanner>) -> Self {
        self.known = Some(List::new(list));
        self
    }

    /// The name the verdicts of this hub are kept under.
    pub(crate) fn verdicts_of(&self) -> String {
        let asked = if self.known.is_some() { " known" } else { "" };
        format!("{}{asked}", self.scanner.version())
    }

    /// The hosted provider's id.
    pub fn provider_id(&self) -> ProviderId {
        self.storage.provider_id()
    }

    /// The hosted provider's base URL.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// The limits.
    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// The hub grant key.
    pub fn grant_key(&self) -> &GrantKey {
        &self.grant_key
    }

    /// The hosted provider, as the module reaches it.
    pub fn storage(&self) -> &dyn HostedStorage {
        self.storage.as_ref()
    }
}

impl fmt::Debug for HostedMedia {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostedMedia")
            .field("provider_id", &self.storage.provider_id())
            .field("grant_key", &self.grant_key)
            .field("base_url", &self.base_url)
            .field("limits", &self.limits)
            .field("scanner", &self.scanner)
            .field("scans", &self.scans)
            .field("asks_a_list", &self.known.is_some())
            .finish()
    }
}

/// The largest object a grant may name: the protocol's limit. The hosted
/// provider's transport has the same default.
pub(crate) const MAX_GRANT_OBJECT_SIZE: u64 = MAX_OBJECT_SIZE;

/// The skew a provider allows on every time the hub signs.
pub(crate) const SKEW: u64 = MAX_CLOCK_SKEW_SECS;

#[cfg(test)]
mod tests {
    use super::*;

    struct Nothing;

    impl HostedStorage for Nothing {
        fn provider_id(&self) -> ProviderId {
            ProviderId::from_bytes([7; 32])
        }
        fn account_usage(&self, _: AccountId) -> StorageFuture<'_, AccountUsage> {
            Box::pin(async { Err(StorageFailure::Unavailable) })
        }
        fn upload_usage(
            &self,
            _: AccountId,
            _: ContentId,
            _: u64,
        ) -> StorageFuture<'_, AccountUsage> {
            Box::pin(async { Err(StorageFailure::Unavailable) })
        }
        fn object_size(&self, _: ContentId) -> StorageFuture<'_, Option<u64>> {
            Box::pin(async { Err(StorageFailure::Unavailable) })
        }
        fn held_size(&self, _: AccountId, _: ContentId) -> StorageFuture<'_, Option<u64>> {
            Box::pin(async { Err(StorageFailure::Unavailable) })
        }
        fn read_range(&self, _: ContentId, _: ByteRange) -> StorageFuture<'_, Option<Vec<u8>>> {
            Box::pin(async { Err(StorageFailure::Unavailable) })
        }
        fn fetch_object(&self, _: ContentId, _: ScanSize) -> StorageFuture<'_, Fetched> {
            Box::pin(async { Err(StorageFailure::Unavailable) })
        }
        fn kept_object(&self, _: ContentId, _: ScanSize) -> StorageFuture<'_, Option<Vec<u8>>> {
            Box::pin(async { Err(StorageFailure::Unavailable) })
        }
        fn store_object(
            &self,
            _: Vec<u8>,
            _: Receiver<Vec<u8>>,
        ) -> StorageFuture<'_, Result<(), &'static str>> {
            Box::pin(async { Err(StorageFailure::Unavailable) })
        }
        fn deliver_lease(&self, _: Vec<u8>, _: Apply) -> StorageFuture<'_, LeaseAnswer> {
            Box::pin(async { Err(StorageFailure::Unavailable) })
        }
    }

    /// Chunks of 1000 bytes stop being taken once they pass the size asked
    /// for, so a provider that serves more is read no further.
    #[test]
    fn bytes_past_the_size_are_refused_at_once() {
        let mut collected = Collected::new(ContentId::of(b"anything"), ScanSize(2500))
            .unwrap_or_else(|err| panic!("{err}"));
        let taken = std::iter::repeat_n([0_u8; 1000], 10)
            .take_while(|chunk| collected.push(chunk))
            .count();
        assert_eq!(taken, 2, "the third chunk passes 2500 bytes");
        assert_eq!(collected.bytes.len(), 2000);
    }

    /// The bytes are reserved once, at the size, and never grow.
    #[test]
    fn the_size_is_reserved_once() {
        let bytes = vec![7_u8; 2500];
        let mut collected = Collected::new(ContentId::of(&bytes), ScanSize(2500))
            .unwrap_or_else(|err| panic!("{err}"));
        let reserved = collected.bytes.as_ptr();
        assert_eq!(collected.bytes.capacity(), 2500);
        assert!(bytes.chunks(1000).all(|chunk| collected.push(chunk)));
        assert_eq!(collected.bytes.as_ptr(), reserved, "the bytes moved");
        assert_eq!(collected.bytes.capacity(), 2500);
        // A size no memory holds is an error, not an abort.
        assert!(Collected::new(ContentId::of(&bytes), ScanSize(u64::MAX)).is_err());
    }

    #[test]
    fn a_scan_size_is_at_most_the_scanners_input_limit() {
        let scanner = ImageScanner::new();
        let limit = scanner.max_input_bytes();
        assert_eq!(ScanSize::new(limit, &scanner), Some(ScanSize(limit)));
        assert_eq!(ScanSize::new(limit + 1, &scanner), None);
    }

    #[test]
    fn collected_bytes_are_verified() {
        let bytes = vec![7_u8; 2500];
        let id = ContentId::of(&bytes);
        let mut collected =
            Collected::new(id, ScanSize(2500)).unwrap_or_else(|err| panic!("{err}"));
        assert!(bytes.chunks(1000).all(|chunk| collected.push(chunk)));
        assert_eq!(collected.finish(), Fetched::Verified(bytes.clone()));
        let mut other = Collected::new(id, ScanSize(2500)).unwrap_or_else(|err| panic!("{err}"));
        assert!(other.push(&[8_u8; 2500]));
        assert_eq!(other.finish(), Fetched::HashMismatch);
        let mut short = Collected::new(id, ScanSize(2500)).unwrap_or_else(|err| panic!("{err}"));
        assert!(short.push(&bytes[..2499]));
        assert_eq!(short.finish(), Fetched::SizeMismatch);
    }

    fn build(base_url: &str, limits: Limits) -> Result<HostedMedia, SettingsError> {
        HostedMedia::new(
            Arc::new(Nothing),
            GrantKey::from_seed(&[0x0e; 32]),
            base_url,
            limits,
        )
    }

    #[test]
    fn settings_that_break_the_protocol_are_refused() {
        let url = "https://hub.example/hosted-storage";
        assert!(build(url, Limits::default()).is_ok());
        assert_eq!(
            build("https://hub.example/hosted-storage/", Limits::default()).err(),
            Some(SettingsError::BaseUrl)
        );
        for (term, ok) in [
            (MIN_LEASE_TERM_SECS - 1, false),
            (MIN_LEASE_TERM_SECS, true),
            (MAX_LEASE_TERM_SECS, true),
            (MAX_LEASE_TERM_SECS + 1, false),
        ] {
            let limits = Limits {
                lease_term_secs: term,
                ..Limits::default()
            };
            assert_eq!(build(url, limits).is_ok(), ok, "{term}");
        }
        for (max, ok) in [(0, false), (1, true), (1024, true), (1025, false)] {
            let limits = Limits {
                max_uploads: max,
                ..Limits::default()
            };
            assert_eq!(build(url, limits).is_ok(), ok, "{max}");
        }
        let limits = Limits {
            max_stored_bytes: 0,
            ..Limits::default()
        };
        assert_eq!(
            build(url, limits).err(),
            Some(SettingsError::MaxStoredBytes)
        );
    }
}
