//! The hub's hosted storage provider as the module sees it, and the
//! settings of hosted storage.
//!
//! The module talks to the provider only through [`HostedStorage`]: it
//! reads an account's usage as it would be with a proposed upload,
//! fetches and verifies an object (steps 1 and 2 of the publish gate of
//! section 8 of `docs/protocol/storage.md`), and delivers a lease and gets
//! its acknowledgement back as bytes (step 4 and section 10.5). A
//! registration delivers its lease on the condition that every listed
//! object is present, an operation of the in-process provider that the
//! protocol and its HTTP binding do not have. [`ProviderStorage`] implements it over a
//! [`ws_storage::Provider`] in the same process. The module parses and
//! checks every acknowledgement itself, as it would one from a provider
//! across the network.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use ws_protocol::limits::{MAX_CLOCK_SKEW_SECS, MAX_OBJECT_SIZE};
use ws_protocol::{AccountId, ContentId, ObjectVerifier, ProviderId, check_base_url};
use ws_storage::{
    AccountUsage, Conditional, KeySource, Provider, ProviderError, Refusal, StateStore,
    StorageBackend, SystemClock,
};

use crate::keys::GrantKey;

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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectCheck {
    /// The provider serves the object, and its bytes have the size and the
    /// content id asked for (section 5.3).
    Verified,
    /// The provider does not serve the object.
    Absent,
    /// The provider serves the content id with another size.
    SizeMismatch,
    /// The bytes the provider serves do not hash to the content id.
    HashMismatch,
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

    /// Fetches the object `id` and verifies it against `id` and `size`.
    fn check_object(&self, id: ContentId, size: u64) -> StorageFuture<'_, ObjectCheck>;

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

    fn check_object(&self, id: ContentId, size: u64) -> StorageFuture<'_, ObjectCheck> {
        Box::pin(async move {
            // The hub's own read: no served bytes for anybody.
            let mut download = match self.provider.open(id, None).await {
                Ok(download) => download.unmetered(),
                Err(ProviderError::Refused(Refusal::NotFound)) => return Ok(ObjectCheck::Absent),
                Err(other) => return Err(failure(other)),
            };
            if download.object_size() != size {
                return Ok(ObjectCheck::SizeMismatch);
            }
            let mut verifier = ObjectVerifier::new(id, size);
            loop {
                match download.next_chunk().await {
                    Ok(Some(chunk)) => {
                        if verifier.update(&chunk).is_err() {
                            return Ok(ObjectCheck::SizeMismatch);
                        }
                    }
                    Ok(None) => break,
                    // The object ended or was delisted while the hub read
                    // it: the provider no longer serves it.
                    Err(ProviderError::Refused(Refusal::NotFound)) => {
                        return Ok(ObjectCheck::Absent);
                    }
                    Err(other) => return Err(failure(other)),
                }
            }
            Ok(match verifier.finish() {
                Ok(()) => ObjectCheck::Verified,
                Err(ws_protocol::Error::SizeMismatch) => ObjectCheck::SizeMismatch,
                Err(_) => ObjectCheck::HashMismatch,
            })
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
}

impl HostedMedia {
    /// Hosted storage over `storage`, at `base_url`, with grants and leases
    /// signed by `grant_key`.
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
        })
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
        fn check_object(&self, _: ContentId, _: u64) -> StorageFuture<'_, ObjectCheck> {
            Box::pin(async { Err(StorageFailure::Unavailable) })
        }
        fn deliver_lease(&self, _: Vec<u8>, _: Apply) -> StorageFuture<'_, LeaseAnswer> {
            Box::pin(async { Err(StorageFailure::Unavailable) })
        }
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
            (MIN_LEASE_TERM_SECS + 1, true),
            (MAX_LEASE_TERM_SECS - 1, true),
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
