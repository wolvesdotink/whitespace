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
//! - [`AccountStanding`]: whether an account exists or was deleted, from
//!   the identity module.

use std::any::Any;
use std::future::Future;
use std::pin::Pin;

use sqlx::PgConnection;
use ws_protocol::{AccountId, KeyId, UnixTime};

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
/// [`FollowGraph`] and [`AccountStanding`].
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

/// Where an account stands on this hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Standing {
    /// The hub created the account and has not deleted it.
    Active,
    /// The hub accepted the account's deletion. Nothing may be written or
    /// served for it any more, also while modules still remove its data.
    Deleted,
    /// The hub has no account with this id: it never created one, or only
    /// reserved the id.
    Unknown,
}

/// Whether accounts exist or were deleted, for modules that write or serve
/// data about an account.
///
/// The identity module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction.
///
/// A write that touches an account calls
/// [`lock_standing`](Self::lock_standing) first, before it takes any lock
/// of its own, and writes nothing for a deleted account. A route that
/// serves an account's data asks [`deleted`](Self::deleted) and serves
/// nothing for a deleted account.
pub trait AccountStanding: Any + Send + Sync + 'static {
    /// The standing of each account in `accounts`, in the same order.
    ///
    /// Locks each active account against its deletion until the caller's
    /// transaction ends, and waits for a deletion that is in progress.
    /// Locks of several callers do not wait for each other. Run it in a
    /// transaction at `READ COMMITTED`, before any lock of the caller's own
    /// schema: a deletion then either committed before, and the caller
    /// sees [`Standing::Deleted`], or starts after the caller commits, and
    /// the deletion handlers see what the caller wrote.
    fn lock_standing<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<Standing>>;

    /// The accounts in `accounts` that the hub deleted, in no particular
    /// order, without locking anything.
    fn deleted<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>>;
}
