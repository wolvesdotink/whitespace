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
//! - [`KeyRecords`]: the envelopes behind those records, from the identity
//!   module: device certificates, revocations and root keys, exactly as
//!   received.
//! - [`FollowGraph`]: whom an account follows, from the social module.
//! - [`AccountStanding`]: whether an account exists or was deleted, from
//!   the identity module.
//! - [`AccountSuspension`]: suspends an account for a moderation decision,
//!   and lifts that, in the identity module.
//! - [`BlockCheck`]: whether a block stands between two accounts, from
//!   the social module.
//! - [`Conversations`]: who is in a conversation, and which conversations go
//!   on, from the messaging module.
//! - [`MessageAttachments`]: the sealed attachments of private messages, for a
//!   report of one, from the media module.
//! - [`ManifestRecords`]: which media manifests the hub received, from
//!   whom and when, and the display hints of their images, from the media
//!   module.
//! - [`ConnectedNodes`]: the address of a storage node a person connected,
//!   from the media module.
//! - [`ManifestUsers`]: whether a published post names a manifest, from
//!   the posts module.
//! - [`MediaDelisting`]: the hub's delist list, from the media module,
//!   which a moderation decision writes to in its own transaction.
//! - [`PublishedPosts`]: whether a post id names a published post that was
//!   not deleted or withheld, and whose it is, from the posts module,
//!   which also withholds a post for a moderation decision through it.
//! - [`PublishedComments`]: whether a comment id names a published
//!   comment, who wrote it and under which post, from the comments module,
//!   which also withholds a comment for a moderation decision through it,
//!   lifts that again on a reversal, gives a moderator the comment a case
//!   names, says what the review decided of a writer's comments, checks
//!   whether one can be appealed, and publishes it on a moderator's upheld
//!   appeal.
//! - [`PublishedStories`]: the same for a story, from the stories module.
//! - [`PublishedProfiles`]: the words of an account's profile, from the
//!   profiles module, which also withholds a profile for a moderation
//!   decision through it and lifts that again on a reversal.
//! - [`PublishedPages`]: the words of an organisation's page, from
//!   the organisations module.
//! - [`ContentCases`]: which content a moderation case still needs, from the
//!   moderation module, so that its owner keeps it past its end or its
//!   deletion.
//! - [`HubDirectory`]: the signed answers of the key directory
//!   (`docs/protocol/directory.md`), from the directory module. Unlike the
//!   others it runs its own transactions, see its docs.

use std::any::Any;
use std::future::Future;
use std::num::NonZeroU32;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;
use ws_protocol::{AccountId, ContentId, KeyId, ProviderId, UnixTime};

use crate::usage::parse_account;
use crate::{AppState, Area, Event, FundRecord, MatchedImage, ReviewReason, ShowsImage};

/// Why a call into another module's records failed.
#[derive(Debug, thiserror::Error)]
pub enum LookupError {
    /// The database failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// The other module's records are inconsistent.
    #[error("{0}")]
    Internal(&'static str),
    /// The process cannot serve with its current hub key configuration or
    /// key: a working key's certificates do not let it sign now, a hub key
    /// has no certificate a verifier accepts, or another process activated
    /// a different configuration. The detail says why, for the log. A route
    /// answers it with 503 and the code [`HUB_KEY_UNUSABLE`].
    #[error("hub key unusable: {0}")]
    HubKeyUnusable(String),
    /// The hub could not finish this lookup within its work limit. Ask
    /// again. A route answers it with 503 and `Retry-After`.
    #[error("busy: ask again")]
    Busy,
}

/// The problem code of a 503 answer for [`LookupError::HubKeyUnusable`],
/// the same in every module.
pub const HUB_KEY_UNUSABLE: &str = "hub_key_unusable";

/// The problem code of a 503 answer for [`LookupError::Busy`], the same in
/// every module. The answer carries `Retry-After`.
pub const BUSY: &str = "busy";

/// A future returned by the methods of the traits of this module.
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
    /// clock, or `None` if it recorded none. From
    /// [`KeyDirectory::lock_device_key`] also when a revocation that waited
    /// was due (section 9.7).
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
    /// record of it or a root key change of its account left it out: nothing
    /// such a key signed verifies any more (section 9.6 of
    /// `docs/protocol/identity.md`).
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

    /// [`lock_device_key`](Self::lock_device_key) for `caller`, the account
    /// that signed the request, about to publish what the key signed. Fails
    /// with [`LookupError::Busy`] while `caller` is suspended and the key is
    /// theirs: the request passed the check of every signed request before
    /// the suspension, and a retry gets that check's answer. The key of
    /// another account never fails so, since the envelope that names it is
    /// not verified yet and `caller` must not learn of the suspension. A
    /// suspension waits for the lock. An implementation that knows no
    /// suspensions keeps this default.
    fn lock_publishing_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        _caller: &'a AccountId,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, Option<DeviceKeyRecord>> {
        self.lock_device_key(conn, key_id)
    }

    /// The records of the device keys in `key_ids` that the hub has, in no
    /// particular order, without locking anything. A key without a record
    /// has none here, and neither has one that a root key change left out.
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
    /// A caller that records or refuses something at the reading stores one
    /// at least as late with
    /// [`hub_clock_at_least`](Self::hub_clock_at_least) in the transaction
    /// that does so, before it commits, so the hub clock never goes back
    /// behind that time. A caller that only serves what was signed before
    /// need not store one.
    fn peek_hub_clock<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime>;

    /// Reads and stores the hub clock as [`hub_clock`](Self::hub_clock)
    /// does, with `floor` as the earliest reading: the result is the later
    /// of the two, and the stored value is at least the result. `floor` is
    /// a reading of this clock that the caller took, in this transaction or
    /// in one before it. It locks and waits as
    /// [`hub_clock`](Self::hub_clock) does.
    fn hub_clock_at_least<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        floor: UnixTime,
    ) -> LookupFuture<'a, UnixTime>;
}

/// How many accounts follow somebody, in five steps. In the directory of the
/// collaborations module others see it of whoever chose to stand there, and
/// nowhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum FollowerBand {
    /// Fewer than 1,000.
    #[serde(rename = "under_1000")]
    Under1000,
    /// 1,000 or more.
    #[serde(rename = "from_1000")]
    From1000,
    /// 10,000 or more.
    #[serde(rename = "from_10000")]
    From10000,
    /// 100,000 or more.
    #[serde(rename = "from_100000")]
    From100000,
    /// 1,000,000 or more.
    #[serde(rename = "from_1000000")]
    From1000000,
}

impl FollowerBand {
    /// Every band, the smallest first.
    pub const ALL: [Self; 5] = [
        Self::Under1000,
        Self::From1000,
        Self::From10000,
        Self::From100000,
        Self::From1000000,
    ];
}

/// The follow graph, for modules that show an account what the accounts
/// it follows did, such as the following feed.
///
/// The social module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction, and locks nothing.
pub trait FollowGraph: Any + Send + Sync + 'static {
    /// Every person and page that `account` follows, in no particular order,
    /// also a page that is not public now. Whether the account may read what
    /// one shows is for the caller to ask.
    fn following<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Vec<AccountId>>;

    /// The accounts of `others` that follow `account`, in no particular
    /// order, also one the hub deleted and the social module still erases.
    fn followers_among<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        others: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>>;

    /// The band of each of `accounts`, in the same order, and never a number.
    /// Each account reaches the next band at a number of its own, which only
    /// the hub knows: the round one or up to a tenth above it. Otherwise
    /// somebody who follows and unfollows it with accounts of their own could
    /// read its number off the change.
    fn follower_bands<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<FollowerBand>> {
        Box::pin(async { Err(LookupError::Internal("the follow graph knows no bands")) })
    }

    /// How many accounts follow `account`. A count is for its owner alone, so
    /// the caller asks only for whoever acts and chose to show it.
    fn follower_count<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _account: &'a AccountId,
    ) -> LookupFuture<'a, u64> {
        Box::pin(async { Err(LookupError::Internal("this follow graph counts nothing")) })
    }

    /// How many accounts like each of `post_ids` that is a post of `author`,
    /// without those that nobody liked yet. For the same callers as
    /// [`follower_count`](Self::follower_count).
    fn like_totals<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _author: &'a AccountId,
        _post_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, u64)>> {
        Box::pin(async { Err(LookupError::Internal("this follow graph counts nothing")) })
    }
}

/// How many accounts the hub holds, for the platform's public numbers.
///
/// The identity module implements it. The number is a platform total that
/// names no account, so the rule that counts are for their owner does not
/// cover it. It says nothing about what any account did: an account
/// counts from its creation to its deletion, whether it was used or not. The
/// account of an organisation does not count, because its members do.
pub trait AccountCount: Any + Send + Sync + 'static {
    /// How many accounts of people the hub created and has not deleted, as
    /// the caller's transaction sees them. Locks nothing.
    fn count_accounts<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, u64>;

    /// How many of `accounts`, each named once, are among them. Locks nothing.
    fn count_among<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, u64>;
}

/// Where an account stands on this hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Standing {
    /// The account of a person: the hub created it and has not deleted it.
    Active,
    /// The account of an organisation, which the hub has not deleted. A
    /// module that asks for [`Active`](Self::Active) refuses it or leaves it
    /// out until it has a rule for organisations.
    Organisation,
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
/// nothing for a deleted account. One that shows others what an account
/// published asks [`hidden`](Self::hidden) instead.
pub trait AccountStanding: Any + Send + Sync + 'static {
    /// The standing of each account in `accounts`, in the same order.
    ///
    /// Locks each account that exists against its deletion until the caller's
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

    /// The accounts in `accounts` whose profile, posts, comments and stories
    /// nobody is shown, in no particular order: those the hub deleted, and
    /// those a moderator's decision closed. Locks nothing. An implementation
    /// that knows of no closed accounts leaves the default.
    fn hidden<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        self.deleted(conn, accounts)
    }

    /// The accounts in `accounts` whose people can act for nobody now, in no
    /// particular order: the [`hidden`](Self::hidden) ones, and those that a
    /// decision suspends until a time that the hub clock has not reached. Locks
    /// nothing. An implementation that knows of no suspended accounts leaves
    /// the default.
    fn barred<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        self.hidden(conn, accounts)
    }

    /// Whether `account` is an organisation's, without locking anything. Its
    /// owners export it, and read less of other people than a person does of
    /// their own account. An implementation that knows of no organisations
    /// leaves the default.
    fn is_organisation<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _account: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }
}

/// Suspends and closes accounts for moderation decisions, and lifts that. A
/// suspended account sends only requests of the routes open to it, see
/// [`LimitClass::open_to_suspended`](crate::LimitClass::open_to_suspended),
/// until the hub clock reaches the end. A closed one sends only those of
/// [`open_to_closed`](crate::open_to_closed), without an end, and
/// [`AccountStanding::hidden`] names it. The identity module implements it,
/// on the caller's connection and inside the caller's transaction.
pub trait AccountSuspension: Any + Send + Sync + 'static {
    /// Takes the locks of [`suspend`](Self::suspend) on `account` alone, for
    /// a caller that decides under them whether to [`lift`](Self::lift):
    /// until the commit nobody else suspends, closes or deletes the account.
    /// Returns false for an account that does not exist, and for one of an
    /// organisation.
    fn lock<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, bool>;

    /// Suspends `account` until `ends_at`, or closes it with `None`, for the
    /// case `case_id`. Returns false, and records nothing, where
    /// [`lock`](Self::lock) does.
    ///
    /// Waits for every holder of [`KeyDirectory::lock_publishing_key`] of
    /// the account. Call it before any reading of
    /// [`KeyDirectory::hub_clock`], and once for a case.
    fn suspend<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        case_id: [u8; 16],
        ends_at: Option<UnixTime>,
    ) -> LookupFuture<'a, bool>;

    /// Ends the suspension or closing for the case `case_id`, if there is one.
    /// One for another case stands.
    fn lift<'a>(&'a self, conn: &'a mut PgConnection, case_id: [u8; 16]) -> LookupFuture<'a, ()>;
}

/// Whether a block stands between two accounts, for modules that must
/// refuse an action when either side blocks the other, as the
/// organisations module does before an invitation.
///
/// The social module implements it. The methods run on the caller's
/// connection, inside the caller's transaction. Only
/// [`lock_blocked_between`](Self::lock_blocked_between) locks: after any
/// other, a block can commit between the check and the caller's own write.
pub trait BlockCheck: Any + Send + Sync + 'static {
    /// The accounts of `others` that `account` blocks or that block
    /// `account`, in no particular order. A page of rows asks once for all
    /// of them.
    fn blocked_among<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        others: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>>;

    /// Whether `a` blocks `b`, or `b` blocks `a`, or both.
    fn blocked_between<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        a: &'a AccountId,
        b: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let blocked = self.blocked_among(conn, a, std::slice::from_ref(b)).await?;
            Ok(!blocked.is_empty())
        })
    }

    /// Whether `a` blocks `b`, and whether `b` blocks `a`. The answer holds
    /// until the caller's transaction ends: it waits for a block or a lift
    /// in progress between the two, and a later one waits for the caller.
    ///
    /// Call it at `READ COMMITTED`, right after
    /// [`AccountStanding::lock_standing`] of both accounts, and only if the
    /// hub deleted neither: it may add a row for each.
    fn lock_blocked_between<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        a: &'a AccountId,
        b: &'a AccountId,
    ) -> LookupFuture<'a, [bool; 2]>;
}

/// `social.blocked`: `blocker` blocked `blocked`. The block may be lifted
/// when a handler runs: ask [`BlockCheck`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountBlocked {
    /// The account that blocked, as 32 lowercase hex digits.
    pub blocker: String,
    /// The account that was blocked, as 32 lowercase hex digits.
    pub blocked: String,
}

impl AccountBlocked {
    /// The two accounts, or `None` if the payload does not hold their ids.
    pub fn both(&self) -> Option<(AccountId, AccountId)> {
        Some((parse_account(&self.blocker)?, parse_account(&self.blocked)?))
    }
}

impl Event for AccountBlocked {
    const TOPIC: &'static str = "social.blocked";

    fn accounts(&self) -> Vec<AccountId> {
        self.both().map(|(a, b)| vec![a, b]).unwrap_or_default()
    }
}

/// `rows` without those whose `other` account blocks `account` or is
/// blocked by it, for a list that must not tell of a block. A row that
/// names no other account stays.
pub async fn without_blocked<T>(
    conn: &mut PgConnection,
    blocks: &dyn BlockCheck,
    account: &AccountId,
    mut rows: Vec<T>,
    other: impl Fn(&T) -> Option<AccountId>,
) -> Result<Vec<T>, LookupError> {
    let others: Vec<AccountId> = rows.iter().filter_map(&other).collect();
    if others.is_empty() {
        return Ok(rows);
    }
    let blocked = blocks.blocked_among(conn, account, &others).await?;
    rows.retain(|row| other(row).is_none_or(|other| !blocked.contains(&other)));
    Ok(rows)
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

/// The display hints the hub keeps for an image object (section 10.4 of
/// `docs/protocol/posts.md`): hub data, outside every signature, which a
/// viewer uses only to draw a placeholder until the verified image is
/// there. The media module derives them when it scans the object, from its
/// bytes alone, so they name no account and no manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageHints {
    /// Width in pixels as a viewer shows the image, after the EXIF
    /// orientation. The aspect ratio check of section 10.5 uses it.
    pub width: u32,
    /// Height in pixels as a viewer shows the image, after the EXIF
    /// orientation.
    pub height: u32,
    /// The blurhash of the image.
    pub blurhash: String,
    /// The dominant colour in sRGB.
    pub dominant_colour: [u8; 3],
    /// The mean relative luminance in thousandths: 0 is black, 1000 is
    /// white.
    pub luminance: u16,
}

/// The hints of one object of one manifest, as
/// [`ManifestRecords::image_hints`] answers them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectHints {
    /// The manifest that lists the object.
    pub manifest_id: ContentId,
    /// The object's content id.
    pub content_id: ContentId,
    /// Its display hints.
    pub hints: ImageHints,
}

/// Where the hub stands with a video or a file of sound that a manifest lists,
/// as [`ManifestRecords::recordings`] answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recording {
    /// A viewer can play it: the scan accepted it, and the manifest has the
    /// derivation the hub signed for it.
    Playable {
        /// How long it plays in milliseconds, rounded up.
        duration_ms: u64,
        /// The width and the height a video is shown at, in pixels: after its
        /// rotation, and stretched by the shape of its pixels. `None` for a
        /// file of sound.
        size: Option<(u32, u32)>,
    },
    /// Not yet. Registering the manifest again does or says what is missing.
    Pending,
    /// Never: the scan refused these bytes, or the hub delisted them.
    Refused,
}

/// Whether a file that plays for `duration_ms`, as [`Recording::Playable`]
/// says it, plays for as long as its block signs: the whole milliseconds on
/// either side of the file's time, so it does not matter how the client rounds.
pub fn plays_as_signed(duration_ms: u64, signed: NonZeroU32) -> bool {
    let signed = u64::from(signed.get());
    signed == duration_ms || signed.checked_add(1) == Some(duration_ms)
}

/// An original that a manifest lists, for a reader the hub shows it to without a
/// signed post, as [`ManifestRecords::originals`] answers it.
#[derive(Debug, Clone)]
pub struct HeldOriginal {
    /// The content id of the original, which its bytes match.
    pub content_id: ContentId,
    /// Its size in bytes.
    pub size: u64,
    /// Its MIME type.
    pub media_type: &'static str,
    /// Where to fetch it. Empty while it is lost or no provider confirmed it,
    /// and once the hub delisted it.
    pub locations: Vec<LocationView>,
    /// Whether the hub delisted it.
    pub delisted: bool,
}

/// A provider that serves an object.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LocationView {
    /// The provider id, 64 lowercase hex digits.
    pub provider_id: String,
    /// The provider's base URL.
    pub base_url: String,
}

/// What the hub derived from an original of a manifest.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DerivationView {
    /// The content id of the original, 66 lowercase hex digits.
    pub source: String,
    /// The derivation envelope the hub media key signed, structure type 3
    /// of docs/protocol/storage.md, in base64url without padding. It lists
    /// the derived objects.
    pub derivation: String,
    /// Where to fetch the derived objects, apart from the lost and the
    /// delisted ones. Empty once the hub clock reaches the deadline that
    /// makes the manifest's own objects `unconfirmed`.
    pub locations: Vec<LocationView>,
    /// The content ids of the derived objects that the latest recorded
    /// acknowledgement reported absent.
    pub lost: Vec<String>,
    /// The content ids of the derived objects the hub delisted, which are
    /// all of them once it delisted the original. A viewer does not show
    /// them and deletes its cached copies.
    pub delisted: Vec<String>,
    /// How loud each two hundredth of a file of sound is, for a waveform:
    /// 200 bytes in base64url without padding, each the loudest sample of its
    /// part, from 0 for silence to 255. The hub's own data, which nobody
    /// signed. Absent for a video, and for a sound the hub has none of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peaks: Option<String>,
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

    /// The receipts of the manifests of `manifest_ids` that the hub
    /// accepted, in no particular order, without locking anything. A
    /// manifest id the hub never accepted is left out. The manifest of a post
    /// that is [`Kept`](ManifestUse::Kept) has its envelope here, although its
    /// account deleted it.
    fn manifests<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, ManifestReceipt)>>;

    /// The display hints of every original (role original) of the
    /// manifests of `manifest_ids` that is an image, in no particular order,
    /// without locking anything. An object has at most one answer per
    /// manifest. An image without hints is left out: the hub delisted it, or
    /// accepted the manifest before it kept hints.
    ///
    /// The hints of an object are a function of its bytes. They change
    /// only when a scanner of another version scans the object again and
    /// derives them otherwise.
    fn image_hints<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<ObjectHints>>;

    /// The signed derivations of the images of the manifests of
    /// `manifest_ids`, which list their smaller versions (section 9.4 of
    /// `docs/protocol/storage.md`), each with its manifest, without locking
    /// anything. An image without versions is left out, and so is one that is
    /// lost or delisted itself or by one of its versions.
    fn image_versions<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, Vec<u8>)>>;

    /// Every original of `manifest_id` that is a video or a file of sound, by
    /// content id, in no particular order, without locking anything.
    fn recordings<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Vec<(ContentId, Recording)>>;

    /// What the hub derived from the videos and the files of sound of
    /// `manifest_id`, in their order: what a viewer plays them from. Those of
    /// images are in [`image_versions`](Self::image_versions). Empty for
    /// a manifest without such a file, and for a deleted one unless
    /// [`ManifestUse::Kept`] holds. The caller decides first who may read
    /// it. Uses connections of its own.
    fn derivations<'a>(
        &'a self,
        state: &'a AppState,
        manifest_id: ContentId,
    ) -> LookupFuture<'a, Vec<DerivationView>>;

    /// The originals of `manifest_id` of `account`, in their order. Empty for a
    /// manifest that the hub does not serve. The caller decides first who may read
    /// it. Uses connections of its own.
    fn originals<'a>(
        &'a self,
        _state: &'a AppState,
        _manifest_id: ContentId,
        _account: AccountId,
    ) -> LookupFuture<'a, Vec<HeldOriginal>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// The objects of the manifests of `manifest_ids` that the hub
    /// delisted (section 16 of `docs/protocol/storage.md`), as pairs of
    /// manifest id and content id, in no particular order, without
    /// locking anything. Every answer that serves one of these manifests
    /// names them, so that a viewer neither shows nor keeps them (section
    /// 7.2 of `docs/protocol/storage-http.md`).
    fn delisted<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, ContentId)>>;

    /// The pictures of `manifest_id` that a list of known pictures knows. A
    /// caller that holds the lock of [`lock_manifest`](Self::lock_manifest)
    /// finds each match, or its content is found by whoever recorded the match
    /// and held through [`ContentCases::hold`]. Locks nothing.
    fn matched_images<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Vec<MatchedImage>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// The bytes of `object`, which the manifest `manifest_id` lists or the
    /// hub derived for it, also when the hub serves them to nobody, or `None`
    /// if it holds none, delisted them or they are more than a scan of an
    /// image reads. Of a video or a sound on a person's storage node it holds one
    /// version. For moderators alone. Uses connections of its own.
    fn image_for_case<'a>(
        &'a self,
        state: &'a AppState,
        manifest_id: ContentId,
        object: ContentId,
    ) -> LookupFuture<'a, Option<Vec<u8>>>;

    /// The bytes of the small WebP preview the hub keeps of the image
    /// `original` that the manifest `manifest_id` lists, whose bytes are on a
    /// person's storage node, or `None` if it keeps none or delisted the
    /// image. They are not the bytes `original` names, so whoever shows them
    /// says that they are a preview. For moderators alone. Uses connections of
    /// its own.
    fn preview_for_case<'a>(
        &'a self,
        state: &'a AppState,
        manifest_id: ContentId,
        original: ContentId,
    ) -> LookupFuture<'a, Option<Vec<u8>>>;
}

/// Who still needs a media manifest for a post, a story or a draft that names it,
/// from the least to the most. The most that any module answers holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ManifestUse {
    /// Nobody.
    Unused,
    /// Whoever may read a draft that is no publication. It ranks below what a
    /// decision leaves to moderators, so no draft brings a withheld photo back,
    /// whichever module answers for it.
    Drafted,
    /// Moderators alone: its author deleted the content, and a case needs it.
    /// Nothing serves the content again.
    Kept,
    /// Moderators alone, and everybody again once the removal that
    /// withholds the content holds no longer.
    Withheld,
    /// Whoever may see the content.
    Served,
}

impl ManifestUse {
    /// Whether somebody but moderators needs the manifest.
    pub const fn is_served(self) -> bool {
        matches!(self, Self::Drafted | Self::Served)
    }

    /// Whether a decision or a deletion leaves it to moderators alone.
    pub const fn is_withheld(self) -> bool {
        matches!(self, Self::Kept | Self::Withheld)
    }
}

/// What names a media manifest, for the module that owns manifests: a post
/// the hub serves must keep its media (section 10.3 of
/// `docs/protocol/posts.md`), so the hub does not delete a manifest that one
/// names.
///
/// The posts module implements it. It runs on the caller's connection,
/// inside the caller's transaction.
pub trait ManifestUsers: Any + Send + Sync + 'static {
    /// The most that a post or a story the hub published needs of
    /// `manifest_id`. Locks nothing.
    ///
    /// A publication of such a post holds the manifest id's lock, shared,
    /// through [`ManifestRecords::lock_manifest`], until it commits. So a
    /// caller that holds that lock exclusively, in a transaction at `READ
    /// COMMITTED`, sees every such post that will ever be published before
    /// the caller commits: a publication either committed before the caller
    /// took the lock, or waits for it and then finds what the caller did.
    fn manifest_use<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, ManifestUse>;

    /// The manifest that the post or the story `content_id` names, if the
    /// hub published that content, did not delete it and it names one,
    /// also content it withholds for a moderation decision. Locks nothing.
    fn content_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ContentId>>;

    /// The posts and stories that name `manifest_id` and that the hub still
    /// holds, also those it withholds, each with its account. Locks nothing,
    /// and finds what [`manifest_use`](Self::manifest_use) finds.
    fn contents<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Vec<(ShowsImage, AccountId)>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// The hub's delist list (section 16 of `docs/protocol/storage.md`), for the
/// module that decides a removal: it lists the media of a removed post or
/// story in the transaction of its decision, so the list holds the media if
/// and only if the decision commits.
///
/// The media module implements it. It runs on the caller's connection,
/// inside the caller's transaction.
pub trait MediaDelisting: Any + Send + Sync + 'static {
    /// Puts the content id of every object of the manifest that the post or
    /// the story `content_id` names on the hub's delist list, also one the hub
    /// withholds for a moderation decision. Once the caller commits, the hub
    /// issues no grant for them, nor for what it derived from one of them on
    /// any manifest, and every answer that serves a manifest that lists one
    /// names it delisted; the media module tells its hosted provider when it
    /// handles [`PostRemoved`](crate::PostRemoved) or
    /// [`StoryRemoved`](crate::StoryRemoved), from the list alone. If the
    /// caller does not commit, nothing is listed. Content that names no
    /// manifest, or whose manifest's objects are gone with its account, lists
    /// nothing.
    ///
    /// Takes the list's rows of those content ids in the order of the
    /// content ids, and waits for another transaction that is putting one
    /// of them on the list until it ends. Takes no other lock. Run it at
    /// `READ COMMITTED`, so that after such a wait it sees what the other
    /// transaction committed.
    fn delist_media<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content_id: &'a ContentId,
    ) -> LookupFuture<'a, ()>;

    /// Keeps for the case `case_id` the bytes the hub holds of the media that
    /// the post or the story `content_id` names, delisted or not, whatever
    /// becomes of the content, its manifest and its account, until
    /// [`release_media`](Self::release_media). They are served to nobody for
    /// it. Of an image on somebody's own storage node that is the preview.
    fn keep_media<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()>;

    /// Ends what [`keep_media`](Self::keep_media) did for the case `case_id`:
    /// bytes that nothing else needs go. A second call changes nothing.
    fn release_media<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()>;

    /// Records that a person said of `images` that they are not the ones a list
    /// knows: the hub serves them again, and no later answer of a list
    /// withholds them.
    fn refute_images<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _images: &'a [ContentId],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

/// The posts the hub published, for modules that keep records about a
/// post, such as the likes of the social module: whether a post id names
/// a post the hub published, did not delete and does not withhold for a
/// moderation decision, and whose post it is. Such a module treats a
/// withheld post as a deleted one, but keeps its records about it. The
/// moderation module withholds a post through it, in the transaction of
/// its decision.
///
/// The posts module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction. The answer says nothing
/// about whether the hub serves the post now: a post whose signing key was
/// revoked at or before its receipt is still published and not deleted.
/// Whether the post's account was deleted is a question for
/// [`AccountStanding`]: the posts module removes a deleted account's posts
/// in its own handler, later.
pub trait PublishedPosts: Any + Send + Sync + 'static {
    /// When the hub received `post_id`, in seconds since the Unix epoch,
    /// whatever became of it, or `None` for an unknown one. Locks nothing.
    fn sent_at<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _post_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<i64>> {
        Box::pin(async { Ok(None) })
    }

    /// Those of `post_ids` that `person` published in the voice of an
    /// organisation, whatever became of them. Locks nothing. Only for that
    /// person: nobody below an admin learns who published a post.
    fn published_by<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _person: &'a AccountId,
        _post_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<ContentId>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// The account of `post_id`, if the hub published it, did not delete
    /// it, does not withhold it for a moderation decision and shows it where
    /// everyone reads, or `reader` as a member of its project, or `None`:
    /// nobody likes, comments on or reports a post that its author alone reads.
    /// `reader` is the person who asks, also where they act for an
    /// organisation, and `None` for somebody the hub does not know. The author
    /// of a post in a private project they left reads it here no more.
    ///
    /// Locks the post id against its publication and its deletion until
    /// the caller's transaction ends, and waits for one that is in
    /// progress. Locks of several callers on the same post id do not wait
    /// for each other. Run it in a transaction at `READ COMMITTED`, before
    /// [`AccountStanding::lock_standing`] and before any lock of the
    /// caller's own schema: the posts module takes a post id's lock first,
    /// then the account's standing. A deletion of the post then either
    /// committed before, and the caller gets `None`, or starts after the
    /// caller commits, and the handlers of its
    /// [`PostDeleted`](crate::PostDeleted) see what the caller wrote.
    fn lock_post<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        reader: Option<&'a AccountId>,
    ) -> LookupFuture<'a, Option<AccountId>>;

    /// The accounts of the posts of `post_ids` that
    /// [`lock_post`](Self::lock_post) finds for `reader`, in no
    /// particular order, without locking anything.
    /// Any other post id is left out.
    fn post_accounts<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_ids: &'a [ContentId],
        reader: Option<&'a AccountId>,
    ) -> LookupFuture<'a, Vec<(ContentId, AccountId)>>;

    /// How often each of `post_ids` that is a post of `author` was viewed, 0
    /// for one that nobody viewed. A post that is deleted or that a moderator
    /// withholds is left out. A count is for its owner alone, so the caller
    /// asks only for whoever chose to show it. Locks nothing.
    fn post_views<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _author: &'a AccountId,
        _post_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, u64)>> {
        Box::pin(async { Err(LookupError::Internal("these posts have no views")) })
    }

    /// Those of `post_ids` that stand in a project that is not public and that
    /// `person` does not read as a member, also as their author, and those that
    /// a project left behind when it went public. Locks nothing.
    fn closed_to<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _person: &'a AccountId,
        _post_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<ContentId>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// The project that `post_id` stands in, unless everyone may read it there.
    /// Locks nothing.
    fn private_project<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _post_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<AccountId>> {
        Box::pin(async { Ok(None) })
    }

    /// Notes on the posts of `author` in the private `project` that they `left`
    /// it, or that they are back. Once it is public, the posts of those who left
    /// show nowhere until their author says where. Call it in the transaction
    /// that ends or begins the membership, with the lock of the project's row:
    /// it writes the posts, so whoever holds one of their rows must not wait for
    /// a project.
    fn author_left<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _project: &'a [u8; 16],
        _author: &'a AccountId,
        _left: bool,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    /// Withholds `post_id` for the moderation decision of the case
    /// `case_id`, on the caller's transaction: once it commits, the post
    /// answers as a deleted one on every route and to every other method
    /// here, and the hub keeps it with its manifest. If the caller does
    /// not commit, nothing is withheld. Returns whether the post is
    /// withheld, by this case or an earlier one; false when the hub never
    /// published it, or its author or the account deletion removed it.
    ///
    /// Locks the post id exclusively until the caller's transaction ends,
    /// and waits for every lock of [`lock_post`](Self::lock_post) on it.
    /// Run it at `READ COMMITTED`, before any lock of the caller's own
    /// schema, as [`lock_post`](Self::lock_post).
    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool>;

    /// Lifts the withholding of `post_id` by the case `case_id`, on the
    /// caller's transaction, once a moderator reversed that case's
    /// decision: the reverse of [`withhold`](Self::withhold). Once the
    /// caller commits, the post is served again where it was before,
    /// unless its author deleted it while it was withheld: then it is
    /// deleted now, as a deletion of a published post is. A later
    /// [`withhold`](Self::withhold) for the same case changes nothing. If
    /// the caller does not commit, nothing changes. A post this case does
    /// not withhold, also one the account deletion removed, stays as it
    /// is, so a second call changes nothing. `next` is another case that
    /// withholds the post too, if one does: the post is that one's from then
    /// on and neither served nor deleted.
    ///
    /// Locks the post id exclusively, as [`withhold`](Self::withhold), and
    /// runs at the same place in the caller's lock order. It takes the
    /// caller's transaction, not a connection, since a deletion publishes
    /// an event, which [`publish`](crate::publish) writes only inside one.
    fn lift<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        post_id: &'a ContentId,
        case_id: [u8; 16],
        next: Option<[u8; 16]>,
    ) -> LookupFuture<'a, ()>;

    /// Takes `topic` off `post_id` for a moderation decision, on the caller's
    /// transaction. Until [`give_topic`](Self::give_topic) its author can give
    /// the post any other topic or none, but not this one. Returns whether it
    /// did: false, and nothing changes, when the post does not have this topic,
    /// is deleted or a removal withholds it. Locks as
    /// [`withhold`](Self::withhold).
    fn take_topic<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _post_id: &'a ContentId,
        _topic: &'a str,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }

    /// Undoes [`take_topic`](Self::take_topic) once a moderator reversed the
    /// decision: the author can choose `topic` again, and the post has it unless
    /// it has another by now. A second call changes nothing for a post whose
    /// topic stayed as it is. Locks as [`withhold`](Self::withhold).
    fn give_topic<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _post_id: &'a ContentId,
        _topic: &'a str,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    /// Takes the place `area`, an id of [`Area`], off `post_id`, as
    /// [`take_topic`](Self::take_topic) takes a topic.
    fn take_area<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _post_id: &'a ContentId,
        _area: &'a str,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }

    /// Undoes [`take_area`](Self::take_area), as
    /// [`give_topic`](Self::give_topic) gives a topic back.
    fn give_area<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _post_id: &'a ContentId,
        _area: &'a str,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    /// Marks `post_id` as an advertisement whose author did not say so, for a
    /// moderation decision, or with `marked` false takes that mark off again, on
    /// the caller's transaction. Returns whether that changed anything. A post
    /// that is deleted, that a removal withholds or whose author signed the
    /// label gets no mark. Locks as [`withhold`](Self::withhold).
    fn mark_as_ad<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _post_id: &'a ContentId,
        _marked: bool,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }

    /// `post_id` as the hub holds it now, with its manifest from
    /// `manifests`, for a moderator who reads the case that names it, or
    /// `None` when its author or the account deletion removed it. Answers a
    /// post no public read serves too, for whatever reason: the caller
    /// serves it through the case alone. Locks nothing.
    fn held_post<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        manifests: &'a dyn ManifestRecords,
    ) -> LookupFuture<'a, Option<HeldPost>>;
}

/// What the moderation decisions about a post left of it, as
/// [`PublishedPosts::held_post`] answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostStanding {
    /// No removal withholds the post itself. Whether anyone can read it also
    /// depends on its account and its keys, which this does not say.
    Published,
    /// A moderator's removal withholds it.
    Withheld,
    /// A removal withholds it, and its author deleted it: the hub
    /// keeps it for a complaint, and
    /// [`lift`](PublishedPosts::lift) deletes it.
    WithheldDeleted,
    /// Its author deleted it before a removal: the hub keeps it for its case.
    Deleted,
}

/// A published comment as [`PublishedComments`] answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommentOf {
    /// The account that wrote the comment.
    pub writer: AccountId,
    /// The post the comment stands under.
    pub post_id: ContentId,
    /// The private project the post stood in when the comment was sent: only
    /// who is in it ([`read_as_member`](crate::read_as_member)) reads the comment.
    pub project: Option<AccountId>,
}

/// A live story, as [`PublishedStories::lock_live`] finds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveStory {
    /// The account the story names.
    pub author: AccountId,
    /// The project whose members ([`read_as_member`](crate::read_as_member))
    /// alone read it.
    pub project: Option<AccountId>,
}

/// Whose new comments a post takes, when it does not take everyone's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommentLimit {
    /// The followers of the post's account, its members if it is an
    /// organisation, and the account itself.
    Followers,
    /// Nobody.
    Nobody,
}

/// A live story that mentions an account, for [`PublishedStories::mentions_of`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoryMention {
    /// The story.
    pub story_id: ContentId,
    /// The account the story names as its own.
    pub author: AccountId,
    /// The project it is in, instead of on its author's page.
    pub project: Option<AccountId>,
    /// Whether the members of the project
    /// ([`read_as_member`](crate::read_as_member)) alone read it.
    pub for_members: bool,
}

/// Who a comment a moderator can read is served to now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentStanding {
    /// To everyone, in the post's list.
    Published,
    /// Hidden by the post's author: to the writer and the post's author.
    Hidden,
    /// Withheld by a moderator's removal: to the writer, and to a
    /// moderator through the case that names it.
    Withheld,
    /// Held by the reviewer: to the writer.
    Held,
    /// Sent back by the reviewer: to the writer.
    Rephrase,
    /// The reviewer could not judge it: to the writer.
    Unreviewable,
    /// Deleted by its writer or gone with its post: to a moderator alone,
    /// through the case that needs it.
    Deleted,
}

/// A comment the hub holds, as [`PublishedComments::held_comment`] answers
/// it: its signed bytes, and the keys a viewer needs directory answers for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldComment {
    /// Who the comment is served to now.
    pub standing: CommentStanding,
    /// The comment envelope, as received.
    pub envelope: Vec<u8>,
    /// The comment record the hub media key signed.
    pub record: Vec<u8>,
    /// The device key that signed the envelope.
    pub signer_key_id: KeyId,
    /// The hub media key that signed the record.
    pub media_key_id: KeyId,
    /// When the hub published the comment, by the hub clock. `None` for one
    /// it never published.
    pub published_at: Option<UnixTime>,
    /// The reviewer's reason code, for `Held` and `Rephrase` alone.
    pub reason: Option<String>,
}

/// What became of a comment that a [`CommentDecided`](crate::CommentDecided)
/// names, for its writer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecidedComment {
    /// The comment.
    pub comment_id: ContentId,
    /// The post it answers.
    pub post_id: ContentId,
    /// Whether a moderator decided the writer's appeal. Otherwise the
    /// review's answer stands: sent back, held or not reviewable.
    pub on_appeal: bool,
}

/// What the review decided of a comment it did not publish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewVerdict {
    /// Held for this reason.
    Held(ReviewReason),
    /// Sent back for this reason.
    Rephrase(ReviewReason),
    /// The reviewer could not judge it.
    Unreviewable,
}

/// A decision of the review, as [`PublishedComments::review_decisions`]
/// answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewDecision {
    /// The comment.
    pub comment_id: ContentId,
    /// The post it answers, or `None` once the comment went with it.
    pub post_id: Option<ContentId>,
    /// What was decided.
    pub verdict: ReviewVerdict,
    /// When, in seconds since the Unix epoch, and what orders the decisions of
    /// one second.
    pub position: (i64, [u8; 16]),
    /// Whether [`PublishedComments::appealable_comment`] finds the comment.
    pub appealable: bool,
}

/// Which decisions [`PublishedComments::review_decisions`] answers.
#[derive(Debug, Clone, Copy)]
pub enum ReviewDecisions<'a> {
    /// Those about these comments.
    Of(&'a [ContentId]),
    /// The next `limit` after the position `after`, newest first, but none
    /// about the comments `without`.
    Page {
        /// The comments to leave out.
        without: &'a [ContentId],
        /// The position of the last one read.
        after: Option<(i64, [u8; 16])>,
        /// At most how many.
        limit: i64,
    },
}

/// How often the reviewer gave each verdict in one UTC year.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewCounts {
    /// The first day of the year whose verdicts are counted, `YYYY-MM-DD`:
    /// 1 January, unless the counting began later.
    pub counted_from: String,
    /// Each verdict given at least once: `published`, or `rephrase_` or
    /// `held_` with the code of its [`ReviewReason`](crate::ReviewReason).
    pub verdicts: Vec<(String, i64)>,
}

/// The comments the hub published, for modules that keep records about a
/// comment, such as the reports of the moderation module: whether a
/// comment id names a comment in the state `published`, who wrote it and
/// under which post it stands, and the appeal of a comment the reviewer
/// held or sent back; and for the posts module, whose new post limits them.
///
/// The comments module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction. Whether
/// the post is published is a question for [`PublishedPosts`], and whether
/// the writer's or the post's account was deleted one for
/// [`AccountStanding`]: the comments module removes their comments in its
/// own handlers, later.
pub trait PublishedComments: Any + Send + Sync + 'static {
    /// Limits who may comment under `post_id` of `author`, which the caller's
    /// transaction publishes. The posts module calls it before it commits, so
    /// nobody finds the post without its limit, and locks nothing here.
    fn limit_comments<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        author: &'a AccountId,
        limit: CommentLimit,
    ) -> LookupFuture<'a, ()>;

    /// When the hub received `comment_id`, before any review of it, in seconds
    /// since the Unix epoch, whatever became of it, or `None` for an unknown
    /// one. Locks nothing.
    fn sent_at<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _comment_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<i64>> {
        Box::pin(async { Ok(None) })
    }

    /// The writer and the post of `comment_id`, if it is published, or
    /// `None`: a comment the hub never received, one that waits, was sent
    /// back, held, found unreviewable, hidden by the post's author or
    /// deleted. With `lock` the comment's row is locked shared until the
    /// caller's transaction ends, as
    /// [`lock_live`](PublishedStories::lock_live) locks a story's, after the
    /// post and the standings; without it nothing is locked.
    fn published_comment<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
        lock: bool,
    ) -> LookupFuture<'a, Option<CommentOf>>;

    /// Who wrote the published comments under each post of `post_ids`,
    /// apart from `author`: the writers of the newest 50 of each. So a post
    /// that is left out has no published comment of another account.
    fn recent_writers<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        author: &'a AccountId,
        post_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<CommentOf>>;

    /// What became of the comments `ids` of `writer`, each named by a
    /// [`CommentDecided`](crate::CommentDecided). Leaves out one that is gone,
    /// deleted, replaced or removed by a moderator. Locks nothing.
    fn decided_comments<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _writer: &'a AccountId,
        _ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<DecidedComment>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// What the review decided of the comments of `writer` that it did not
    /// publish, also of one that is gone since, for 184 days. An upheld appeal
    /// leaves the decision as it was. Locks nothing.
    fn review_decisions<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _writer: &'a AccountId,
        _which: ReviewDecisions<'a>,
    ) -> LookupFuture<'a, Vec<ReviewDecision>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// The verdicts the reviewer gave in the UTC year `year`, whatever became
    /// of the comments since, or `None` for a year that ended before the
    /// counting began or that has not begun. Locks nothing.
    fn review_counts<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        year: i32,
    ) -> LookupFuture<'a, Option<ReviewCounts>>;

    /// `comment_id` as the hub holds it now, for a moderator who reads the
    /// case that names it: published, hidden, withheld, held, sent back,
    /// unreviewable or deleted, from one read, so a change of state at the same moment never
    /// makes it look gone. `None` when the hub holds no such comment, because
    /// it went with an account, its writer replaced it or no case needed it
    /// any more, and for one that waits. Locks nothing. The caller answers a
    /// held, sent-back or unreviewable comment only for an appeal: until its writer appeals, only they have seen it.
    fn held_comment<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<HeldComment>>;

    /// Withholds `comment_id` for the moderation decision of the case
    /// `case_id`, on the caller's transaction: once it commits, no route
    /// serves the comment to anyone but its writer, and
    /// [`published_comment`](Self::published_comment) finds it no more. If
    /// the caller does not commit, nothing is withheld. Returns whether the
    /// comment is withheld, by this case or an earlier one, which one is that
    /// went while a case needed it; false when the hub holds no published or
    /// hidden comment of this id.
    ///
    /// Locks the comment's row until the caller's transaction ends, and
    /// waits for a write of the comments module on it. Run it at `READ
    /// COMMITTED`, before any lock of the caller's own schema.
    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool>;

    /// Lifts the withholding of `comment_id` by the case `case_id`, on the
    /// caller's transaction, once a moderator reversed that case's
    /// decision: the reverse of [`withhold`](Self::withhold). Once the
    /// caller commits, the comment is in the state it had before, hidden
    /// if the post's author had hidden it and published otherwise, with
    /// its position, times and record, so the post's list serves it where
    /// it stood. If the caller does not commit, nothing changes. A comment
    /// this case does not withhold stays as it is: one its writer deleted
    /// while it was withheld, one gone with its post or an account, and
    /// one withheld by another case. So a second call changes nothing.
    ///
    /// Locks the comment's row, as [`withhold`](Self::withhold), and runs
    /// at the same place in the caller's lock order.
    fn lift<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()>;

    /// The post of `comment_id`, if it is a comment of `account` in a state
    /// the writer can appeal: `held`, `rephrase` or `unreviewable`. Locks the comment's row until the
    /// caller's transaction ends, so a deletion or a replacement waits for
    /// it. `None` for every other case: another account's comment, one the
    /// hub never received, one that waits, is published, hidden,
    /// withheld or deleted, so the route tells nothing about
    /// comments that are not the caller's own held ones.
    fn appealable_comment<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<ContentId>>;

    /// Publishes `comment_id` on a moderator's `appeal_upheld` decision,
    /// exactly as a pass of the review would: takes the switch lock shared,
    /// locks the comment row, checks that the post takes comments of its
    /// writer, takes the next position and reads the hub clock. The caller checked that the post,
    /// the writer and the post's account exist. `post_id` is the post the
    /// case names. Returns whether the comment was published; false when the
    /// comment left its state another way (the writer deleted or replaced
    /// it, or the post takes none of theirs now), or when the comment's row
    /// belongs to another post.
    ///
    /// Locks the switch shared, the comment's row, the post's position row
    /// and the hub clock row, in this order, as a pass does. It takes the
    /// transaction, since a publication publishes an event.
    fn publish_on_appeal<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        comment_id: &'a ContentId,
        post_id: &'a ContentId,
        state: &'a AppState,
    ) -> LookupFuture<'a, bool>;

    /// Marks `comment_id` as having the appeal state `appeal`, so the
    /// writer's view says so: `"open"` when the writer lodges the appeal,
    /// `"rejected"` on `appeal_rejected`. Changes only a comment in
    /// a state the writer can appeal. The caller holds the comment's row locked
    /// from [`appealable_comment`](Self::appealable_comment) for `"open"`.
    /// It takes the transaction, since a rejection publishes an event.
    fn set_appeal<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        comment_id: &'a ContentId,
        appeal: &'a str,
    ) -> LookupFuture<'a, ()>;
}

/// Whether the hub serves a story a case names now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoryStanding {
    /// To everyone, until it ends.
    Live,
    /// To nobody: a moderator's removal withholds it, and it has not ended.
    Withheld,
    /// To nobody: it ended, and the hub keeps its signed bytes for a case.
    Ended,
    /// To nobody: its author deleted it, and the hub keeps it for its case.
    Deleted,
}

/// The manifest a post or a story names, as [`HeldContent`] holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldManifest {
    /// The manifest id.
    pub id: ContentId,
    /// The manifest envelope, as received.
    pub envelope: Vec<u8>,
    /// The device key that signed it.
    pub signer_key_id: KeyId,
    /// The objects of the manifest the hub delisted.
    pub delisted: Vec<ContentId>,
}

impl HeldManifest {
    /// The manifest `manifest_id` as `records` holds it for a case, or `None`
    /// once it went.
    pub async fn read(
        records: &dyn ManifestRecords,
        conn: &mut PgConnection,
        manifest_id: ContentId,
    ) -> Result<Option<Self>, LookupError> {
        let receipts = records.manifests(conn, &[manifest_id]).await?;
        let delisted = records.delisted(conn, &[manifest_id]).await?;
        Ok(receipts.into_iter().find_map(|(_, receipt)| {
            Some(Self {
                id: manifest_id,
                envelope: receipt.envelope?,
                signer_key_id: receipt.signer,
                delisted: delisted.iter().map(|(_, object)| *object).collect(),
            })
        }))
    }
}

/// A post the hub holds, as [`PublishedPosts::held_post`] answers it.
pub type HeldPost = HeldContent<PostStanding>;

/// A story the hub holds, as [`PublishedStories::held_story`] answers it.
pub type HeldStory = HeldContent<StoryStanding>;

/// A post or a story the hub holds, for a moderator: its signed bytes, and
/// the keys a viewer needs directory answers for. Never the picture, whose
/// bytes the hub does not hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldContent<S> {
    /// Whether the hub serves it now.
    pub standing: S,
    /// The topic that a decision can take off it. `None` for a story, and for a
    /// post without one, deleted or withheld.
    pub topic: Option<String>,
    /// The place that a decision can take off it, `None` as for the topic.
    pub area: Option<Area>,
    /// Whether it has the hub's mark of an undisclosed advertisement.
    pub marked_as_ad: bool,
    /// The organisation that paid for it as a part of a collaboration, also
    /// while its page is not public.
    pub paid_by: Option<AccountId>,
    /// The post or story envelope, as received.
    pub envelope: Vec<u8>,
    /// The publication record the hub media key signed.
    pub record: Vec<u8>,
    /// The device key that signed the envelope.
    pub signer_key_id: KeyId,
    /// The hub media key that signed the record.
    pub media_key_id: KeyId,
    /// The manifest of its images, `None` for one without images, and once
    /// the creator deleted the manifest after a story's end.
    pub manifest: Option<HeldManifest>,
}

/// The stories the hub published, for the moderation module, which keeps
/// cases about them, and the social module, which keeps their likes. A story
/// is live from its publication until it ends by the hub clock, unless its
/// author deleted it or a decision withholds it.
/// As for [`PublishedPosts`], that says nothing about its signing key, and
/// whether its account was deleted is a question for [`AccountStanding`].
///
/// The stories module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction, at `READ COMMITTED`.
pub trait PublishedStories: Any + Send + Sync + 'static {
    /// When the hub received `story_id`, in seconds since the Unix epoch,
    /// whatever became of it, or `None` for an unknown one. Locks nothing.
    fn sent_at<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _story_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<i64>> {
        Box::pin(async { Ok(None) })
    }

    /// As [`PublishedPosts::published_by`], for stories the hub still holds.
    fn published_by<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _person: &'a AccountId,
        _story_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<ContentId>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// The story `story_id`, if it is live, or `None`, with the story's
    /// row locked shared until the caller's transaction ends, so its
    /// deletion, its withholding and its removal after its end wait, and the
    /// last sees what the caller wrote. Take it before
    /// [`AccountStanding::lock_standing`] and before any lock of the
    /// caller's own schema, as [`withhold`](Self::withhold) and
    /// [`lift`](Self::lift), which lock the row exclusively.
    fn lock_live<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<LiveStory>>;

    /// The stories of `story_ids` that [`lock_live`](Self::lock_live) finds, in
    /// no particular order, without locking anything. Any other id is left out.
    fn live_among<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, LiveStory)>>;

    /// Those of `story_ids` that are for the members of a project alone, each
    /// with that project, whatever became of them since. Locks nothing.
    fn for_members<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _story_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, AccountId)>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// `story_id` as the hub holds it now, for a moderator who reads the
    /// case that names it. `None` when the hub holds no bytes of it: its
    /// author or the account deletion removed it, or no case needed it any
    /// more. Locks nothing.
    fn held_story<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<HeldStory>>;

    /// The opening of the mention of `story_id` (stories protocol, section
    /// 7.6) while it stands: it names the mentioned account. A caller keeps
    /// neither, so that the name goes from the hub when it is taken out of the
    /// story. Locks nothing.
    fn mention<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _story_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<Vec<u8>>> {
        Box::pin(async { Ok(None) })
    }

    /// The account that `story_id` mentions, or `None` once the name or the story
    /// is gone. A story that a moderator withholds still mentions them. Locks the
    /// story's row as [`lock_live`](Self::lock_live) does, so what the caller
    /// writes is there before the name can go.
    fn lock_mentioned<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _story_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<AccountId>> {
        Box::pin(async { Ok(None) })
    }

    /// The stories of `story_ids` that are live and mention `account`, in no
    /// particular order, without locking anything. Whether `account` reads one
    /// that is for members is for the caller to ask.
    fn mentions_of<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _account: &'a AccountId,
        _story_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<StoryMention>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Withholds `story_id` for the moderation decision of the case
    /// `case_id`: once the caller commits, no route serves it. Returns
    /// whether the story is withheld, by this case or an earlier one, which
    /// one is that its author deleted while a case needed it; false when it
    /// ended or went before. Publishes
    /// [`ManifestReleased`](crate::ManifestReleased).
    fn withhold<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        story_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool>;

    /// Lifts the withholding of `story_id` by the case `case_id`, once a
    /// moderator reversed that case's decision: once the caller commits,
    /// the story is served again until it ends, and one that ended or was
    /// deleted meanwhile is not. Publishes
    /// [`ManifestReleased`](crate::ManifestReleased). A second call changes
    /// nothing. `next` as for [`PublishedPosts::lift`].
    fn lift<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        story_id: &'a ContentId,
        case_id: [u8; 16],
        next: Option<[u8; 16]>,
    ) -> LookupFuture<'a, ()>;

    /// As [`PublishedPosts::mark_as_ad`], for a story. One that ended gets no
    /// mark either.
    fn mark_as_ad<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _story_id: &'a ContentId,
        _marked: bool,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }
}

/// A field of a profile: what an event says changed, and what a removal
/// takes away. The order is the one in which lists of fields name them.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ProfileField {
    /// The handle.
    Handle,
    /// The display name.
    DisplayName,
    /// The bio.
    Bio,
    /// What the person collects money for.
    Goal,
    /// The links, all together.
    Links,
    /// What the person says they are.
    Title,
    /// The legal notice.
    LegalNotice,
    /// The picture, the one field that a page of an organisation or a project
    /// has too.
    Picture,
}

impl ProfileField {
    /// The stable name of the field, as JSON and the database hold it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Handle => "handle",
            Self::DisplayName => "display_name",
            Self::Bio => "bio",
            Self::Goal => "goal",
            Self::Links => "links",
            Self::Title => "title",
            Self::LegalNotice => "legal_notice",
            Self::Picture => "picture",
        }
    }

    /// The field with the name `name`, or `None`.
    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Handle,
            Self::DisplayName,
            Self::Bio,
            Self::Goal,
            Self::Links,
            Self::Title,
            Self::LegalNotice,
            Self::Picture,
        ]
        .into_iter()
        .find(|field| field.as_str() == name)
    }
}

/// The words of a profile that a case can be about: everything public reads
/// show of what its owner wrote there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileWords {
    /// The handle, in lowercase.
    pub handle: String,
    /// The display name.
    pub display_name: String,
    /// The bio, if there is one.
    pub bio: Option<String>,
    /// What the person collects money for, if others may see it.
    pub goal: Option<String>,
    /// The links, one to a line, if there are any.
    pub links: Option<String>,
    /// What the person says they are, if they say it.
    pub title: Option<String>,
    /// The legal notice, if there is one.
    pub legal_notice: Option<String>,
}

impl ProfileWords {
    /// What `field` says, or `None` for a missing bio, goal, links, title or legal
    /// notice, and for the picture, which is no word.
    pub fn of(&self, field: ProfileField) -> Option<&str> {
        match field {
            ProfileField::Handle => Some(&self.handle),
            ProfileField::DisplayName => Some(&self.display_name),
            ProfileField::Bio => self.bio.as_deref(),
            ProfileField::Goal => self.goal.as_deref(),
            ProfileField::Links => self.links.as_deref(),
            ProfileField::Title => self.title.as_deref(),
            ProfileField::LegalNotice => self.legal_notice.as_deref(),
            ProfileField::Picture => None,
        }
    }
}

/// The profile of an account as [`PublishedProfiles::held_profile`]
/// answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldProfile {
    /// What the profile says now, withheld fields included.
    pub words: ProfileWords,
    /// The fields that a decision withholds, so that only their owner reads
    /// them, in order. With the handle the whole profile is withheld.
    pub withheld: Vec<ProfileField>,
}

/// The profiles of accounts, for the moderation module, which keeps cases
/// about them. A profile is not signed and its owner can change it at any
/// time, so a case is about the words it had, not about the profile. As
/// for [`PublishedPosts`], whether the account was deleted is a question
/// for [`AccountStanding`].
///
/// The profiles module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction, at `READ COMMITTED`. The
/// methods that lock come after [`AccountStanding::lock_standing`] of the
/// account and before any lock of the caller's own schema.
pub trait PublishedProfiles: Any + Send + Sync + 'static {
    /// When the owner last changed the profile of `account`, in any field, in
    /// seconds since the Unix epoch, or `None` without one. Locks nothing.
    fn sent_at<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _account: &'a AccountId,
    ) -> LookupFuture<'a, Option<i64>> {
        Box::pin(async { Ok(None) })
    }

    /// The accounts in `accounts` that have a profile which the public routes
    /// show, in no particular order. Locks nothing. An implementation that
    /// shows none leaves the default.
    fn shown_among<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// The handle of each of `accounts` that has a profile whose handle no
    /// decision removed, in no particular order, also where only signed-in
    /// people may read the profile. Locks nothing. An implementation that has
    /// none leaves the default.
    fn handles_among<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<(AccountId, String)>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// The words of the profile of `account` as the public routes show
    /// them, or `None` when they show none. Every change of the profile
    /// waits until the caller's transaction ends.
    fn lock_shown<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<ProfileWords>>;

    /// The profile of `account` as it is now, for a moderator who reads the
    /// case about it, or `None` when it has none. A goal its owner hides is
    /// in it only if it says what `reported` says, the words of that case:
    /// [`withhold`](Self::withhold) still finds it then. Locks nothing.
    fn held_profile<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        reported: Option<&'a ProfileWords>,
    ) -> LookupFuture<'a, Option<HeldProfile>>;

    /// Withholds each of `fields` of the profile of `account` that still
    /// says what `words` says, for the decision of the case `case_id`: once
    /// the caller commits, no public read shows the value and its owner
    /// cannot save it again. Without its handle the whole profile is shown
    /// to nobody, and nobody can take the handle. The owner replaces a
    /// withheld value by saving another. Returns the fields that are
    /// withheld, by this case or an earlier one, in the order of `fields`;
    /// none of a profile that is gone.
    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        words: &'a ProfileWords,
        fields: &'a [ProfileField],
        case_id: [u8; 16],
    ) -> LookupFuture<'a, Vec<ProfileField>>;

    /// Lifts the withholding by the case `case_id`, once a moderator
    /// reversed that case's decision: once the caller commits, each value
    /// the profile still has is shown again. A handle it no longer has is
    /// held for its owner, as after a change. A second call changes nothing.
    fn lift<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()>;
}

/// What a person, an organisation or a project collects money for, as its
/// profile or its page holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalWords {
    /// The words, as their owner wrote them.
    pub words: String,
    /// Whether the owner lets others see them.
    pub public: bool,
    /// Whether a moderation decision removed them. Never of a page, which a
    /// decision withholds as a whole.
    pub removed: bool,
    /// Whether others see them: they are public, and no decision removed
    /// them or withholds the whole profile or page. Says nothing about the
    /// account.
    pub shown: bool,
}

/// Why the words of a goal were not saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalWordsRefused {
    /// There are none, there is no profile, or they break this rule.
    Invalid(&'static str),
    /// A moderation decision removed these words.
    Removed,
}

/// The words of goals, for the payments module, which keeps the rest of a
/// goal. They are a part of the profile or the page, so a report of it is
/// about them too, and they go with it.
///
/// The profiles, the organisations and the projects module each implement it
/// for their own. `account` is then the person, the organisation or the
/// project. Both methods run on the caller's connection, inside the caller's
/// transaction.
pub trait GoalWordRecords: Send + Sync + 'static {
    /// The words of the goal of `account`, or `None` without any. Locks nothing.
    fn read<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<GoalWords>>;

    /// Saves the words and whether others may see them. Without words, those
    /// that are there stay. `None` takes them away. A failure leaves nothing
    /// behind once the caller rolls back. It holds the profile or the page
    /// until then. Call it after [`AccountStanding::lock_standing`] and before
    /// the locks of the caller's own schema: whoever gives to a project holds
    /// its page before those too.
    fn save<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        goal: Option<(Option<&'a str>, bool)>,
    ) -> LookupFuture<'a, Result<(), GoalWordsRefused>>;
}

/// Those of `ids`, cases that withhold something, whose author may know of them,
/// see [`ContentCases::told`]. None in an app without `cases`.
///
/// # Errors
///
/// Why the lookup failed, or that an id is not 16 bytes.
pub async fn told_among(
    cases: Option<&dyn ContentCases>,
    conn: &mut PgConnection,
    ids: Vec<Vec<u8>>,
) -> Result<Vec<Vec<u8>>, LookupError> {
    let mut told = Vec::new();
    for id in ids {
        let case_id = <[u8; 16]>::try_from(&id[..])
            .map_err(|_| LookupError::Internal("a case id is not 16 bytes"))?;
        if let Some(cases) = cases
            && cases.told(conn, case_id).await?
        {
            told.push(id);
        }
    }
    Ok(told)
}

/// Which posts, comments and stories a moderation case still needs, for the
/// modules that own them: they keep one its author deleted, a comment that
/// goes with its post and a story that ended for moderators alone while a
/// case needs it.
///
/// The moderation module implements it. It runs on the caller's
/// connection, inside the caller's transaction.
pub trait ContentCases: Any + Send + Sync + 'static {
    /// Those of `content_ids` that a case needs, each with that case, in no
    /// particular order: one whose case is open or whose decision an open
    /// complaint contests, and one a moderator decided about in the last 184
    /// days, in which a person may still complain. Of content its author
    /// `deleted`, only a removal that stands counts among those decisions.
    ///
    /// Locks nothing. A caller at `READ COMMITTED` that holds the lock under
    /// which a report finds the content sees every report that found it.
    fn needed<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content_ids: &'a [ContentId],
        deleted: bool,
    ) -> LookupFuture<'a, Vec<(ContentId, [u8; 16])>>;

    /// Those of `pictures` that a case about a page needs, by the rule of
    /// [`needed`](Self::needed) for content its author deleted. Locks nothing.
    fn needed_pictures<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _pictures: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<ContentId>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Opens a case about `content` of `account`, or joins the open one, since
    /// a list of known pictures knows its pictures `matched`, and withholds the
    /// content for it until a person decides. Changes nothing if a case about
    /// the content named all of them before, or the content is gone. The app's
    /// `state` answers for the modules that own the content. For the picture of a
    /// page `account` is the id of the page.
    ///
    /// Locks the post id or the story's row exclusively, then the account's
    /// standing, shared, then the case; for a picture the standing first. A publication calls it with these locks
    /// held, once its row is written.
    ///
    /// # Errors
    ///
    /// [`LookupError::Busy`] if the content's case changed meanwhile: roll back
    /// and ask again.
    fn hold<'a>(
        &'a self,
        _state: &'a AppState,
        _tx: &'a mut Transaction<'static, Postgres>,
        _content: ShowsImage,
        _account: &'a AccountId,
        _matched: &'a [MatchedImage],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Err(LookupError::Internal("the app opens no case for a match")) })
    }

    /// Whether the author of content that the case `case_id` withholds may know
    /// of the case: not while it waits for a decision, not for a time after a
    /// removal of a known picture, and not while an authority forbids to tell
    /// them. Of the first two only `GET /moderation/held` tells them that the
    /// content waits, and of the last nothing: to them it is not found, as to
    /// everybody, and what they do again gets the ordinary answer. So whatever
    /// names a case to an author asks this first. Locks nothing.
    fn told<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _case_id: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(true) })
    }

    /// Whether a moderator's removal of `story` stands: nobody reversed it. Also
    /// when the story is gone since. Locks nothing.
    fn story_removed<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _story: &'a ContentId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }

    /// Whether the removal of the post or story `content` by a moderator is final:
    /// its author contested it, and it was upheld. An author contests a removal
    /// once and at any time, so none is final before that. The answer becomes
    /// `false` again only if the removal rested on an order of an authority that
    /// ends, or if an owner of the hub takes the decision back. Locks nothing.
    fn removed_for_good<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _content: &'a ContentId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }
}

/// The group that carries the thread of a request to work together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadGroup {
    /// Its id.
    pub group_id: [u8; 32],
    /// The accounts that left it by themselves. Nobody brings them back.
    pub left: Vec<AccountId>,
}

/// Who is in a conversation, for a report of its messages and for its
/// attachments, and which one is the thread of a request.
///
/// The messaging module implements it. It runs on the caller's connection.
pub trait Conversations: Send + Sync + 'static {
    /// Whether `account` is in the group `group_id` or in one that replaces it,
    /// or is one of the two of a direct chat, also after it left. False if the
    /// hub holds none of them, such as after everybody left. Locks nothing.
    fn is_member<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        group_id: &'a [u8; 32],
        account: &'a AccountId,
    ) -> LookupFuture<'a, bool>;

    /// Whether the device `key_id` can send into the group `group_id` now: it
    /// has a leaf in it, is not revoked, did not leave and does not go on in a
    /// replacement. Locks nothing.
    fn can_send<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        group_id: &'a [u8; 32],
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, bool>;

    /// Whether the group `group_id`, or one that replaces it, still has a
    /// device that can send. Locks nothing. Once none has, none ever will.
    fn goes_on<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        group_id: &'a [u8; 32],
    ) -> LookupFuture<'a, bool>;

    /// The group that carries the thread of `request`, once a device created
    /// it. Locks nothing.
    fn thread<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<ThreadGroup>>;
}

/// The sealed attachments of private messages that the hub's own storage
/// holds, for a report of a message with one.
///
/// The media module implements it.
pub trait MessageAttachments: Send + Sync + 'static {
    /// Those of `objects`, content ids of sealed bytes, that `account` uploaded
    /// for a conversation and whose last lease has not ended. Runs on the
    /// caller's connection. Locks nothing.
    fn uploaded_by<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        objects: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<ContentId>>;

    /// The sealed bytes `object` of `size` bytes, also when the hub serves
    /// them to nobody, or `None` if it holds none, delisted them or they are
    /// more than a scan of an image reads. For moderators alone. Uses
    /// connections of its own.
    fn sealed_for_case<'a>(
        &'a self,
        state: &'a AppState,
        object: ContentId,
        size: u64,
    ) -> LookupFuture<'a, Option<Vec<u8>>>;

    /// Puts `objects` on the hub's delist list, as
    /// [`MediaDelisting::delist_media`] does with the media of a post. The
    /// media module tells its hosted provider when it handles
    /// [`MessagesWarned`](crate::MessagesWarned).
    fn delist<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        objects: &'a [ContentId],
    ) -> LookupFuture<'a, ()>;
}

/// What revoked a device key, exactly as received, and R, when the hub
/// recorded it (section 9.4 of `docs/protocol/identity.md`). The first one
/// recorded for a key stays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRevocation {
    /// The envelope of the device revocation (structure type 17), the
    /// sign-out (structure type 18) or the root key change (structure type
    /// 20), as received.
    pub envelope: Vec<u8>,
    /// R, by the hub clock.
    pub revoked_at: UnixTime,
}

/// What the hub recorded for one device key: the account, the device
/// certificate exactly as received, when the hub recorded it, and the
/// first revocation it recorded, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedDevice {
    /// The account the certificate certifies the key for.
    pub account: AccountId,
    /// The device certificate envelope (structure type 16), as received.
    pub certificate: Vec<u8>,
    /// When the hub recorded the certificate, by the hub clock.
    pub certified_at: UnixTime,
    /// The first revocation the hub recorded for the key.
    pub revocation: Option<RecordedRevocation>,
}

/// The root key the hub recorded for an account, and how it became that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRootKey {
    /// The encoded ML-DSA-87 verifying key, in the encoding of `ws-crypto`.
    pub root_key: Vec<u8>,
    /// When the hub recorded it, by the hub clock.
    pub recorded_at: UnixTime,
    /// The envelope of every root key change (structure type 20) of the
    /// account, as received, oldest first. The last one made `root_key` the
    /// account's.
    pub changes: Vec<Vec<u8>>,
}

/// The envelopes behind the identity module's records, for the module
/// that signs directory answers about them.
///
/// The identity module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction. The hub clock that dates
/// these records is [`KeyDirectory::hub_clock`].
pub trait KeyRecords: Any + Send + Sync + 'static {
    /// What the hub recorded for each device key of `key_ids`, all of one
    /// moment, in no particular order. A key the hub has no record of, or
    /// that a root key change of its account left out, is missing. Locks
    /// nothing, so a revocation can commit after it.
    fn recorded_devices<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_ids: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, RecordedDevice)>>;

    /// The records as [`recorded_devices`](Self::recorded_devices) reads
    /// them, for a caller that signs what they say.
    ///
    /// Locks each key as [`KeyDirectory::lock_device_key`] does, in
    /// ascending order of key id: against the recording of a revocation
    /// until the caller's transaction ends, waiting for one in progress, and
    /// without waiting for other shared locks. Run it in a transaction at
    /// `READ COMMITTED`, before the caller reads the hub clock, so that a
    /// revocation recorded after the caller commits gets an R at or after
    /// every time the caller read from the clock.
    fn lock_recorded_devices<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_ids: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, RecordedDevice)>>;

    /// The key ids of every device key the hub recorded for `account`,
    /// revoked ones and those a root key change left out included, in
    /// ascending order of key id, or `None` if the account does not exist.
    /// Locks nothing.
    fn account_device_keys<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<Vec<KeyId>>>;

    /// The root key the hub recorded for `account`, or `None` if the
    /// account does not exist. The root key and its changes are of one
    /// moment. Locks nothing, so a root key change can commit after it.
    fn root_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<RecordedRootKey>>;

    /// The root key of each of `accounts` that exists, as
    /// [`root_key`](Self::root_key) reads it, all of one moment and in no
    /// particular order, for a caller that stores something about them. An
    /// account deletion removes the root key (section 9.5 of
    /// `docs/protocol/identity.md`) and a root key change replaces it
    /// (section 9.6), so this locks each account, in account id order,
    /// against both until the caller's transaction ends, as
    /// [`AccountStanding::lock_standing`] does, and waits for one in
    /// progress: the caller commits before the deletion, whose handlers
    /// then remove what it stored, or finds no root key. Take it before any
    /// device key lock of the identity module, which the deletion takes
    /// after the account, and run it in a transaction at `READ COMMITTED`,
    /// before the caller reads the hub clock.
    fn lock_root_keys<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<(AccountId, RecordedRootKey)>>;
}

/// A storage node a person connected, as its connection statement named
/// it. It does not say whose it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeAddress {
    /// The encoded ML-DSA-65 verifying key of the node, whose key id is its
    /// provider id, in the encoding of `ws-crypto`.
    pub identity_key: Vec<u8>,
    /// The base URL people load from.
    pub base_url: String,
}

/// The storage nodes people connected, for the module that signs provider
/// entries (section 9 of `docs/protocol/directory.md`).
///
/// The media module implements it.
pub trait ConnectedNodes: Any + Send + Sync + 'static {
    /// The address of the node `provider`, or `None` when the hub has no
    /// record of it or suspended it. The two are one answer, so nobody
    /// learns of a suspension from it. Locks nothing.
    fn node_address<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        provider: &'a ProviderId,
    ) -> LookupFuture<'a, Option<NodeAddress>>;

    /// The accounts whose uploads go to a node, each once, for a count that
    /// names none. Locks nothing.
    fn uploading_accounts<'a>(
        &'a self,
        conn: &'a mut PgConnection,
    ) -> LookupFuture<'a, Vec<AccountId>>;
}

/// What a key standing answer states about its device key, as the
/// directory read it from the identity module's records in the transaction
/// that served the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnsweredStanding {
    /// The device key.
    pub key_id: KeyId,
    /// The account the key acts for.
    pub account: AccountId,
    /// R, if a revocation or sign-out is recorded.
    pub revoked_at: Option<UnixTime>,
}

/// Signed answers of the key directory that a viewer needs next to what
/// the hub serves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignedAnswers {
    /// Key standing envelopes (structure type 49), one for each asked
    /// device key the hub has a record of, in ascending order of key id.
    pub key_standings: Vec<Vec<u8>>,
    /// What each of `key_standings` states, in the same order. A caller
    /// that served content before it asked decides with these whether it
    /// may still serve it: they are at least as new as its own reading.
    pub standings: Vec<AnsweredStanding>,
    /// Hub key certificate envelopes (structure type 48), every one the hub
    /// has for each asked hub working key and, when `key_standings` is not
    /// empty, for the directory key that signed them, each once, in the
    /// order the hub serves them.
    pub hub_key_certificates: Vec<Vec<u8>>,
}

/// The key directory's signed answers, for modules that serve content a
/// viewer verifies against the directory, as the posts module does
/// (section 11 of `docs/protocol/posts.md`).
///
/// The directory module implements it. Unlike the other traits here, it
/// runs its own transactions on the pool of `state`, after the caller's
/// read: it may sign new answers and store them, which a reading
/// transaction cannot do. So its answers can come from a later moment than
/// the caller's records, and a revocation recorded in between shows in
/// them. The caller decides finally by [`SignedAnswers::standings`]: it
/// serves nothing they withhold, so it never serves content next to an
/// answer that refuses it.
pub trait HubDirectory: Any + Send + Sync + 'static {
    /// The key standing answers of the device keys `device_keys` and the
    /// certificates of the hub working keys `hub_keys`. Each device key is
    /// answered once, however often it is named, and a key the hub has no
    /// record of gets no answer.
    ///
    /// # Errors
    ///
    /// [`LookupError::HubKeyUnusable`] when the directory cannot serve with
    /// its current configuration or key, or a hub key of `hub_keys` has no
    /// certificate under which a verifier uses it now, so that what it
    /// signed would not verify. [`LookupError::Busy`] when the lookup
    /// reached the directory's work limit.
    fn answers<'a>(
        &'a self,
        state: &'a AppState,
        device_keys: &'a [KeyId],
        hub_keys: &'a [KeyId],
    ) -> LookupFuture<'a, SignedAnswers>;

    /// Checks, in the caller's transaction on `conn`, that this process's
    /// hub key configuration is the active one: its working keys, the
    /// certificates it holds, the hub root key and the providers it answers
    /// for. Takes the configuration row shared until the caller's
    /// transaction ends, so no other process activates a different
    /// configuration before the caller commits. Take it before any device
    /// key lock. A module that signs with a hub key, as the posts module
    /// does with the media key, calls it in the transaction that signs.
    ///
    /// # Errors
    ///
    /// [`LookupError::HubKeyUnusable`] when another configuration is
    /// active, or none was activated.
    fn check_configuration<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, ()>;

    /// Checks that a verifier uses each hub key of `hub_keys` at `now`
    /// with the certificates this process serves: one names it, none
    /// revokes it, and `now` is within its certificates' time. The same
    /// rule decides whether [`answers`](Self::answers) serves the
    /// certificates of a hub key. A caller that holds the configuration
    /// row through [`check_configuration`](Self::check_configuration)
    /// checks against the active configuration.
    ///
    /// # Errors
    ///
    /// [`LookupError::HubKeyUnusable`] for the first key that fails, with
    /// the reason.
    fn check_hub_keys(&self, hub_keys: &[KeyId], now: UnixTime) -> Result<(), LookupError>;

    /// The key ids of `ids` that a hub key certificate this process loaded
    /// at start names, for any role and in any state, in ascending order.
    /// A verifier leaves a device key whose key id its keyring holds as a
    /// hub working key out of a post's directory answers (section 10.3 of
    /// `docs/protocol/directory.md`, step 5), so the hub neither publishes
    /// nor serves a post such a key signed. Reads nothing from the
    /// database.
    ///
    /// Whenever a process passes the configuration check
    /// ([`check_configuration`](Self::check_configuration), or the check
    /// inside [`answers`](Self::answers)), the certificates it loaded at
    /// start are the certificates the hub retained. So a caller that holds
    /// the configuration row, or that decides again by the answers of a
    /// later call that passed the check, gets the retained set.
    fn certified_hub_keys(&self, ids: &[KeyId]) -> Vec<KeyId>;
}

/// Who answers for an organisation, in its owner's words. The body of
/// `PUT /organisations/{id}/legal-notice`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LegalNotice {
    /// The name of the legal entity: one line, 1 to 300 grapheme clusters.
    pub entity: String,
    /// The postal address: 1 to 300 grapheme clusters, at most 5 line
    /// breaks.
    pub address: String,
    /// How to reach it, such as an email address and a phone number: 1 to
    /// 300 grapheme clusters, at most 5 line breaks.
    pub contact: String,
}

/// The words of the page of an organisation or a project: what its owners
/// wrote and its public page shows. A project has no website and no legal
/// notice. The hub vouches for them, since a page is not signed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PageWords {
    /// The name.
    pub name: String,
    /// The description, empty when there is none.
    pub description: String,
    /// The links, as [`crate::text::parse_links`] makes them. Absent when
    /// there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    /// The website, an https origin, or null.
    pub website: Option<String>,
    /// Who answers for the organisation, or null.
    pub legal_notice: Option<LegalNotice>,
    /// What the owner says of the project's fund, which stands beside the
    /// split of its money. Absent when they said nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub fund: Option<FundRecord>,
    /// What the page collects money for, if others may see it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub goal: Option<String>,
}

/// Who reads the page of an organisation or of a project now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageStanding {
    /// Everyone with an account, while the account of an owner is open.
    Shown,
    /// Its members alone: an organisation that is not verified, or no longer,
    /// or a project that is not public.
    Unverified,
    /// Its members alone: a decision removed it.
    Withheld,
}

/// An organisation as [`PublishedPages::held_page`]
/// answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldPage {
    /// What its page says now.
    pub words: PageWords,
    /// Who reads it.
    pub standing: PageStanding,
}

/// The pages of organisations, for the moderation module, which keeps cases
/// about them, and as a source of its own those of projects, whose ids then
/// stand for the organisation's. As with [`PublishedProfiles`], a case is about the words the
/// page had. The answers tell who owns an organisation, for the statement of
/// reasons, and nothing of its other members.
///
/// The organisations and the projects module implement it. Every method runs on the caller's
/// connection, inside the caller's transaction, at `READ COMMITTED`. The
/// methods that lock come after [`AccountStanding::lock_standing`] and before
/// any lock of the caller's own schema.
pub trait PublishedPages: Any + Send + Sync + 'static {
    /// The words of the public page of `organisation`, or `None` when it has
    /// none, no account of an owner is open or it does not exist. Every
    /// change of the page waits until the caller's transaction ends. Without a
    /// public page the call never waits for a lock, so its time tells nobody
    /// that the organisation exists.
    fn lock_shown<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<PageWords>>;

    /// `organisation` as it is now, for a moderator who reads the case about
    /// it, or `None` once it closed. Locks nothing.
    fn held_page<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<HeldPage>>;

    /// Withholds the page of `organisation` for the decision of the case
    /// `case_id`, whatever it says by now: once the caller commits, its
    /// members alone read it, until [`lift`](Self::lift) for every case that
    /// withheld it. No change of the page or of its owners shows it again.
    /// Until then no organisation is verified with `reported_website`, which
    /// the page had when it was reported, or with the one it has now, also
    /// when the organisation closed or closes later.
    /// Returns the owners, whose erasure waits until the caller's transaction
    /// ends, or `None` when the organisation closed.
    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a [u8; 16],
        reported_website: Option<&'a str>,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, Option<Vec<AccountId>>>;

    /// Lifts the withholding by the case `case_id`, once a moderator reversed
    /// that case's decision. A second call changes nothing.
    fn lift<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a [u8; 16],
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()>;

    /// The organisations `account` owns now, who may read and contest the
    /// decisions about them. Locks nothing, and an export asks it in its
    /// read-only transaction.
    fn owned<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Vec<[u8; 16]>>;

    /// Who owns `organisation` now, by account id. Locks nothing.
    fn owners<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a [u8; 16],
    ) -> LookupFuture<'a, Vec<AccountId>>;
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
