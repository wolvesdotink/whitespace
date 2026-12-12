//! Interfaces through which a module reads what another module records.
//!
//! A module never reads another module's tables. When it needs another
//! module's records inside its own transaction, the module that owns the
//! records implements one of these traits, and the binary puts the
//! implementation into the [`AppState`](crate::AppState). The caller hands
//! over its own connection, so the owner's queries run in the caller's
//! transaction and see the same snapshot, and the owner keeps every query
//! of its schema in its own crate.
//!
//! - [`KeyDirectory`]: what the identity module records about device keys,
//!   and the hub clock.
//! - [`FollowGraph`]: whom an account follows, from the social module.
//! - [`ManifestRecords`]: which media manifests the hub received, from
//!   whom and when, from the media module.

use std::any::Any;
use std::future::Future;
use std::pin::Pin;

use sqlx::PgConnection;
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

/// Why a call into another module's records failed.
#[derive(Debug, thiserror::Error)]
pub enum LookupError {
    /// The database failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// The other module's records are inconsistent.
    #[error("{0}")]
    Internal(&'static str),
}

/// A future returned by the methods of [`KeyDirectory`],
/// [`FollowGraph`] and [`ManifestRecords`].
pub type LookupFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, LookupError>> + Send + 'a>>;

/// What the hub recorded about one device key: the account it acts for,
/// the encoded verifying key, and R, when the hub recorded its revocation
/// or sign-out, if it did (section 9.4 of `docs/protocol/identity.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceKeyRecord {
    /// The account the key was certified for.
    pub account: AccountId,
    /// The verifying key in the encoding of `ws-crypto`.
    pub key: Vec<u8>,
    /// When the hub recorded the key's revocation or sign-out, by the hub
    /// clock, or `None` if it recorded none.
    pub revoked_at: Option<UnixTime>,
}

/// The hub's records of device keys and its clock, for modules that must
/// decide by a key's standing at a time, as the posts protocol does for
/// the receipt time of a post (section 15 of `docs/protocol/posts.md`).
///
/// The identity module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction.
///
/// The trait extends [`Any`], so the module that implements it can find
/// its own implementation in the [`AppState`](crate::AppState).
pub trait KeyDirectory: Any + Send + Sync + 'static {
    /// The record of the device key `key_id`, or `None` if the hub has no
    /// record of it.
    ///
    /// Locks the key against the recording of a revocation or sign-out
    /// until the caller's transaction ends, and waits for one that is in
    /// progress. Locks of several callers on the same key do not wait for
    /// each other. Run it in a transaction at `READ COMMITTED`, before the
    /// caller reads the hub clock: a revocation recorded after the caller
    /// commits then reads the clock after the caller did, so its R is at
    /// or after every time the caller took from the clock.
    fn lock_device_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, Option<DeviceKeyRecord>>;

    /// The records of the device keys in `key_ids` that the hub has, in no
    /// particular order, without locking anything. A key without a record
    /// is left out.
    fn device_keys<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_ids: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, DeviceKeyRecord)>>;

    /// Reads the hub clock, the clock that never goes back (section 12 of
    /// `docs/protocol/identity.md`), and stores the reading in the caller's
    /// transaction. Needs a transaction that may write. The reading is
    /// durable once the caller commits.
    ///
    /// A reading that moves the stored value forward locks the stored
    /// value until the caller commits, and a reading waits for such a lock
    /// that another transaction holds. Take no lock after it that another
    /// transaction may hold while it reads the hub clock.
    fn hub_clock<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime>;

    /// Reads the hub clock as [`hub_clock`](Self::hub_clock) would at this
    /// moment, without storing the reading, and without taking or waiting
    /// for any lock. Like a stored reading, it is never before a reading
    /// that another transaction committed before this one was taken.
    ///
    /// A caller that acts on the reading stores one at least as late with
    /// [`hub_clock_at_least`](Self::hub_clock_at_least) in the same
    /// transaction before it commits, so the hub clock never goes back
    /// behind a time the caller recorded.
    fn peek_hub_clock<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime>;

    /// Reads and stores the hub clock as [`hub_clock`](Self::hub_clock)
    /// does, with `floor` as the earliest reading: the result is the later
    /// of the two, and the stored value is at least the result. `floor` is
    /// a reading of [`peek_hub_clock`](Self::peek_hub_clock) of the same
    /// transaction. It locks and waits as [`hub_clock`](Self::hub_clock)
    /// does.
    fn hub_clock_at_least<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        floor: UnixTime,
    ) -> LookupFuture<'a, UnixTime>;
}

/// The follow graph, for modules that show an account what the accounts
/// it follows did, such as the following feed.
///
/// The social module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction, and locks nothing.
pub trait FollowGraph: Any + Send + Sync + 'static {
    /// Every account that `account` follows, in no particular order.
    fn following<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Vec<AccountId>>;
}

/// What the hub recorded when it accepted a media manifest (section 8 of
/// `docs/protocol/storage.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestReceipt {
    /// The account the manifest names, which is the account of the signed
    /// request that registered it.
    pub account: AccountId,
    /// The key id of the device key that signed the manifest.
    pub signer: KeyId,
    /// When the hub received the manifest, by the hub clock of
    /// [`KeyDirectory::hub_clock`]: the time that decides revocation for
    /// the manifest (section 12 of `docs/protocol/storage.md`). A revocation
    /// of the signing key that the hub records after it accepted the
    /// manifest never has a time before this one.
    pub received_at: UnixTime,
    /// When the manifest expires, by the creator's signed clock, or `None`
    /// for a manifest without an expiry time.
    pub expires_at: Option<UnixTime>,
    /// The manifest envelope exactly as the hub accepted it, or `None` once
    /// the account deleted the manifest.
    pub envelope: Option<Vec<u8>>,
}

impl ManifestReceipt {
    /// Whether the account deleted the manifest.
    pub fn is_deleted(&self) -> bool {
        self.envelope.is_none()
    }

    /// Whether the hub serves the manifest at the hub clock reading `now`,
    /// given `signer_revoked_at`, the time R the hub recorded for a
    /// revocation of [`signer`](Self::signer), if any (the
    /// [`DeviceKeyRecord::revoked_at`] of that key).
    ///
    /// It is live while it is not deleted, R is not at or before the
    /// receipt time, and, for a manifest with an expiry time, `now` is
    /// before that time. The hub decides expiry by its own clock without
    /// the clock skew (section 17.2 of `docs/protocol/storage.md`), so a
    /// story stops being live at exactly its expiry time.
    pub fn is_live(&self, signer_revoked_at: Option<UnixTime>, now: UnixTime) -> bool {
        !self.is_deleted()
            && signer_revoked_at.is_none_or(|revoked| revoked > self.received_at)
            && self.expires_at.is_none_or(|expires| now < expires)
    }
}

/// The media manifests the hub accepted, for modules that name a manifest,
/// as a post does (section 10 of `docs/protocol/posts.md`).
///
/// The media module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction. The answer says whether a
/// manifest id was received, from which account, when, and whether the
/// account deleted it. Whether it is still live also depends on the
/// signing key's standing, which the caller reads through
/// [`KeyDirectory`], see [`ManifestReceipt::is_live`].
pub trait ManifestRecords: Any + Send + Sync + 'static {
    /// The receipt of `manifest_id`, or `None` if the hub never accepted
    /// it.
    ///
    /// Locks the manifest id against its registration and its deletion
    /// until the caller's transaction ends, and waits for a registration or
    /// deletion that is in progress, which can include the publish gate's
    /// lease step at the hosted provider. Locks of several callers on the
    /// same manifest id do not wait for each other. Run it in a transaction
    /// at `READ COMMITTED`, before [`KeyDirectory::lock_device_key`] and
    /// before any reading of the hub clock: the media module takes the
    /// manifest id's lock first, then the signing key's, then the clock.
    fn lock_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ManifestReceipt>>;

    /// The receipt of `manifest_id`, or `None` if the hub never accepted
    /// it, without locking anything.
    fn manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ManifestReceipt>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipt(expires_at: Option<u64>) -> ManifestReceipt {
        ManifestReceipt {
            account: AccountId::from_bytes([1; 16]),
            signer: KeyId::from_bytes([2; 32]),
            received_at: UnixTime::from_secs(1000),
            expires_at: expires_at.map(UnixTime::from_secs),
            envelope: Some(vec![1]),
        }
    }

    fn t(secs: u64) -> UnixTime {
        UnixTime::from_secs(secs)
    }

    #[test]
    fn a_revocation_at_or_before_the_receipt_ends_the_manifest() {
        let manifest = receipt(None);
        assert!(manifest.is_live(None, t(5000)));
        assert!(!manifest.is_live(Some(t(999)), t(5000)));
        assert!(!manifest.is_live(Some(t(1000)), t(5000)));
        assert!(manifest.is_live(Some(t(1001)), t(5000)));
    }

    #[test]
    fn a_story_ends_at_exactly_its_expiry_time() {
        let story = receipt(Some(2000));
        assert!(story.is_live(None, t(1999)));
        assert!(!story.is_live(None, t(2000)));
        assert!(!story.is_live(None, t(2001)));
        let never = receipt(None);
        assert!(never.is_live(None, UnixTime::NEVER));
    }

    #[test]
    fn a_deleted_manifest_is_never_live() {
        let mut manifest = receipt(None);
        manifest.envelope = None;
        assert!(manifest.is_deleted());
        assert!(!manifest.is_live(None, t(1001)));
    }
}
