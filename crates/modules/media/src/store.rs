//! The module's records: upload grants, verified objects, manifests and
//! their leases. Every query of the module's schema lives here. Another
//! module's records are read only through the [`KeyDirectory`] of
//! `ws-core`, on the same connection, and the hosted provider only through
//! [`HostedStorage`].
//!
//! # Isolation
//!
//! A write runs at `READ COMMITTED`, set explicitly by [`begin`], whatever
//! the database's default is: after a statement waited for a lock, the
//! next statement must see what the lock holder committed, such as a
//! revocation or a deletion. Every write also commits with
//! `synchronous_commit` on, whatever the server, database or session
//! default is, so a hub clock reading that a write stores is durable
//! before the answer that acted on it leaves. Otherwise a crash after the
//! answer could lose the reading, and a restarted hub with its system
//! clock set back could undo the decision, such as restore a location. A read runs in one `REPEATABLE READ READ
//! ONLY` transaction, set by [`begin_read`], so the manifest, the key
//! standing and the clock reading of one answer come from one snapshot.
//!
//! # Locking
//!
//! Every lock of the module, and of the other modules it calls, has a
//! place in one order:
//!
//! 1. the transaction-scoped advisory lock of a manifest id, exclusive for
//!    a registration, a deletion and a renewal, shared for
//!    [`ws_core::ManifestRecords::lock_manifest`];
//! 2. the account row of the identity module, through
//!    [`AccountStanding::lock_standing`], shared; for a request that acts for
//!    an organisation the caller's and the organisation's, and then the row
//!    of the organisation with the caller's role, through
//!    [`ws_core::acting_account`];
//! 3. device key rows, through [`KeyDirectory::lock_device_key`], shared;
//! 4. the hub clock row, through [`KeyDirectory::hub_clock`] and
//!    [`KeyDirectory::hub_clock_at_least`], which lock it until the commit
//!    when they move the stored clock forward;
//! 5. the module's own rows and the rows of the event in the outbox,
//!    which no transaction holds while it waits for a lock, except the
//!    rows of the delist list that a moderation decision holds, see
//!    below, and the row of a preview, which a new preview holds while it
//!    ends the hold of its upload at the hosted provider. The provider
//!    never waits for a row of the hub.
//!
//! The transactions, and the locks each takes, in this order:
//!
//! - A registration of a new manifest id: 1 (exclusive), 2, then the
//!   lease at the hosted provider, then 3, then 4, then 5. A refusal after
//!   the lease takes 4 and nothing after. At a storage node both leases
//!   come before the transaction, see [`publish`], and it then reads the
//!   account's row of `media.node_accounts` and holds the node's row of
//!   `media.nodes`, shared, under 5.
//! - A retry takes the exclusive manifest lock, the account row and the
//!   shared signing-key lock, then verifies against the recorded receipt
//!   time. That is 1, 2 and 3, and nothing after.
//! - A deletion first checks without a lock that the caller's account
//!   owns the manifest id, then takes 1 (exclusive), 2, reads the row
//!   again, then 4, 5. DELETE checks ownership before acquiring the manifest's
//!   advisory lock. A foreign or unknown manifest ID returns
//!   `manifest_not_found` without acquiring that lock.
//! - A renewal takes the exclusive manifest lock, the lock of the account's
//!   holds, see below, delivers the lease if
//!   due, then takes the hub clock lock before updating media rows. That
//!   is 1, the lease at the hosted provider, 4, 5, on every branch,
//!   including one that stops renewal, one that defers it and one that
//!   records a failed delivery. For a storage node it commits before the
//!   lease and begins again with 1 after it, and records the outcome only
//!   if the attempt counter still matches. It reads the key standing with
//!   [`KeyDirectory::device_keys`], which locks nothing.
//! - Recording a renewal attempt that failed before it could record its
//!   own outcome: 1 (exclusive), 4, 5.
//! - A derivation ([`Hub::attach`]) takes the locks of a registration in the
//!   same order, without 3: 1 (exclusive), 2, the lease at the hosted
//!   provider, 4, 5. The grants the hub signs for derived objects take 2
//!   and then 4.
//! - A grant: the transaction-scoped advisory lock of the account's grant
//!   issuance, which only a grant and a backup take, then 2, then 4, then 5. For an
//!   attachment ([`attachments`]) 1 (exclusive) of its content id comes before
//!   them, and its lease between 2 and 4. Ending one takes 1, 2, 4, 5, and
//!   renewing it 1, the lease, 4, 5. The messaging module's rows are read
//!   without a lock.
//! - A backup of messages ([`backups`]), and the deletion of all: the advisory
//!   lock that a grant takes first, then 2, 4, 5. A backup takes 3 after 2, and
//!   under 5 it first takes the rows of the parts it names, shared, in the order of the content ids.
//!   A renewal that would end a part takes that part's row and no other.
//! - The identity module takes reservation rows, then 3, shared or
//!   exclusive, then 4, and nothing after 4 that another transaction holds
//!   while it waits. A revocation takes its key's row exclusively, then
//!   reads the clock for R. An account deletion takes 2 exclusive, then
//!   the account's rows of 3 exclusive. Neither takes a manifest id lock.
//! - The erasure of a deleted account takes, for each of its manifests in
//!   a transaction of its own, 1 (exclusive) and then 5. It then ends the
//!   account at the hosted provider, see below, and removes its grant rows
//!   (5) without a lock before them.
//! - A registration, a derivation and a renewal take, before the lease, the
//!   advisory lock of the account's holds ([`HOLD_LOCK_CLASS`]), shared.
//!   [`end_holds`] takes it exclusive, once for each object of a deleted
//!   manifest, then the locks of the provider's state, and nothing else.
//!   So either it sees the lease of a manifest that names the object too,
//!   or that lease comes after the ending and finds the object ended.
//! - A caller of `lock_manifest`, the posts module's publication, takes 1
//!   (shared) before 3 and 4, as the trait's docs require. Before 1 it
//!   takes only its post id's lock and the directory module's
//!   configuration row, shared, neither of which a transaction of this
//!   module ever waits for.
//! - A deletion asks [`ws_core::ManifestUsers::manifest_use`] under 1
//!   (exclusive): a read of the posts module's rows that locks nothing.
//! - A moderation decision lists a removed post's media through
//!   [`ws_core::MediaDelisting`] after the post id's lock and before its
//!   case row and the staff log, which no transaction of this module
//!   takes. It reads the post and the manifest's objects without a lock,
//!   and takes rows of `media.delisted` in the order of the content ids,
//!   holding them until it commits. The handler of
//!   `moderation.post_removed` and each renewal pass take the same rows in
//!   the same order in a transaction that takes nothing else, then mark
//!   each told in a statement of its own. Storing a derived object writes
//!   its one row of `media.derived_objects` last. A registration, a
//!   derivation, a deletion, a renewal and the erasure write
//!   `media.manifest_objects`, which the listing reads without waiting, and
//!   never touch `media.delisted`; a grant and every manifest read read it
//!   without a lock. So two decisions that list a shared object take it in
//!   one order: the second waits for the first
//!   to end, then finds the entry and goes on.
//! - The handler of a removal and each renewal pass give the new entries of
//!   a provider's delist list their sequence numbers: they take the
//!   provider's row of `media.delist_feeds`, then the rows of
//!   `media.provider_objects`, in a transaction that takes nothing else. A
//!   grant, the storing of a derived object and a registration insert into
//!   `media.provider_objects` as their last statement, in the order of the
//!   content ids: there one can wait for another that names the same object.
//! - The first and the last transaction of a connect take 2, then 4, then
//!   the account's row of `media.node_accounts`, and the last one then the
//!   node's rows of `media.delist_feeds` and `media.nodes`, in this order.
//!   Between the two it holds nothing. A disconnect takes 2, then
//!   the account's row, and the erasure that row alone. The checks of the nodes and
//!   the removal of unused records take 4 and then rows of `media.nodes`,
//!   passing over those another transaction holds.
//! - A claim of a video to convert takes a lock that only such claims take,
//!   then the rows of the video's manifests and leases, shared, then its row
//!   of `media.renditions`. Each word of a job takes the same without the
//!   first. A deletion and the erasure write the manifest's row, its lease and
//!   then the rows of `media.renditions` of its videos, by content id, which
//!   the delivery of a removal takes in the same order and alone. No
//!   transaction that writes a manifest or a lease then waits for any other
//!   lock that one of these holds.
//!
//! Every transaction takes the locks it needs in that order and holds each
//! until it commits. So a transaction waits only for a lock later in the
//! order than every lock it holds. In a chain of waits each lock waited
//! for is later than the one before, so the chain never comes back to a
//! transaction in it: no two transactions wait for each other in a cycle.
//! Shared locks do not conflict with each other.
//!
//! The hosted provider is outside the order. Its state lives in the schema
//! `storage`, on a pool of its own that the binary builds, and it never
//! takes or waits for a lock of the hub's schemas. The erasure reaches the
//! same state through [`ws_storage::end_account`] on the hub's pool, in
//! transactions that hold no lock of the hub's schemas, and [`end_holds`]
//! through [`ws_storage::limit_hold`] in one that holds the lock of the
//! account's holds. Registration and
//! renewal hold the exclusive manifest lock while awaiting the in-process
//! provider. Both wait before taking the hub clock lock. Each also holds
//! its one connection of the hub's pool meanwhile, and the provider never
//! waits for either. A slow provider
//! makes a deletion of that manifest id, and a post that locks it, wait as
//! long, and nothing else.
//!
//! Each request holds one connection of the hub's pool at a time. A
//! registration fetches, verifies and scans its objects before it begins
//! its transaction, and takes a connection only for each read or write
//! of a verdict, so it holds none while it waits for a scan turn or a
//! scan runs.
//!
//! # The receipt time
//!
//! For a new registration, the hub fetches, verifies and scans the objects
//! it has no kept verdict for. It then sends one lease for the intended retention.
//! The in-process provider applies the lease only when every listed
//! object is present at the atomic lease decision. An `objects_missing`
//! refusal from this decision leaves existing holds unchanged and creates
//! no holds. A subsequent loss can make an object unavailable after that
//! decision. If the
//! provider applies a lease and the hub later refuses or fails to record
//! the registration, the resulting holds can remain chargeable through the
//! applied lease's deadline plus provider clock skew.
//!
//! A registration of a new manifest id, in order (section 8 of
//! `docs/protocol/storage.md`):
//!
//! 1. Without a transaction: reads the signing key's standing without a
//!    lock and peeks at the hub clock, verifies the manifest by
//!    [`check::verify`] at that reading, checks the locations, asks the
//!    provider for every object's size, then fetches, verifies and scans
//!    every object that `scanned_objects` holds no verdict for (gate
//!    steps 1 to 3, see [`crate::scan`]). This fails early and holds no
//!    lock while it reads and scans objects.
//! 2. Begins the transaction and takes the manifest id's lock. If the id
//!    has a row now, it is a retry, below.
//! 3. Peeks at the hub clock for the lease's issued at and checks the age
//!    of a story at it. It delivers one lease, to the manifest's expiry
//!    time or for one term, that the in-process provider applies only if
//!    every listed object is present, in the same step
//!    ([`Apply::IfAllPresent`]). If an object is absent, the provider
//!    changes no hold and the hub refuses the manifest with
//!    `objects_missing`. A refusal for the account's byte limit gives
//!    `storage_full`, and the provider changed nothing. Otherwise the hub
//!    checks the acknowledgement (gate step 4, section 10.5).
//! 4. Takes the shared lock of the signing key.
//! 5. Reads and stores the receipt time with
//!    [`KeyDirectory::hub_clock_at_least`], with the issued at as floor:
//!    the hub reads its clock in the step that publishes, after every
//!    acknowledgement arrived, as section 8 requires.
//! 6. Verifies the manifest again with the locked standing, at the receipt
//!    time, and records it.
//!
//! A revocation of the signing key is one of two things:
//!
//! - Committed before step 4 took the key's lock. The registration sees R.
//!   The revocation stored a clock reading at or after R before it
//!   committed, and the reading of step 5 is never below a committed
//!   reading, so R is at or before the receipt time and step 6 refuses the
//!   manifest with `wrong_signer`.
//! - Waiting for the key's row until the registration commits. It then
//!   reads the clock after the registration stored the receipt time, so R
//!   is at or after the receipt time.
//!
//! So a revocation never gets an R before the receipt time of a manifest
//! the hub accepted. If R equals the receipt time, which needs both
//! readings in one second, the key counts as revoked when the hub received
//! the manifest, and the hub stops serving it
//! ([`ws_core::ManifestReceipt::is_live`]). This holds across processes
//! and restarts, because the locks and the clock live in the database,
//! and across a system clock that goes back, because the hub clock never
//! does.
//!
//! The lease of step 3 is delivered before the receipt time exists, and a
//! refusal or a failure after it does not take it back. The hub keeps no
//! record of such a lease, and this is the policy for the holds it leaves
//! (orphan holds): if the provider applies a lease and the hub later
//! refuses or fails to record the registration, the resulting holds can
//! remain chargeable through the applied lease's deadline plus provider
//! clock skew. The lease is never renewed, because the renewal reads only
//! manifests the hub recorded, so the provider releases the holds then.
//! The same holds if the provider applied the lease and its answer never
//! reached the hub. Refusals after step 3 are a revocation that commits
//! during it and a story that becomes too old, and failures are those of
//! the database.
//!
//! A transaction that refuses after it read the clock commits anyway,
//! having written nothing of its own, so the clock reading it acted on is
//! stored, as the identity module does for every reading it acts on. One
//! that refuses after it delivered a lease stores the lease's issued at
//! the same way.
//!
//! # Retries
//!
//! A copy that reaches step 2 while the first holds the manifest id's
//! lock waits for it, then finds the row. An authenticated retry of a
//! known manifest returns its original receipt, or `manifest_deleted` if
//! its account deleted it. The manifest id is the content id of the
//! envelope, so the envelope is the one the hub accepted. The retry takes
//! the key's lock and verifies the envelope and its account against the
//! recorded acceptance ([`check::verify_known`]): a revocation recorded at
//! or before the recorded receipt time gives `wrong_signer`, and another
//! account `wrong_account`. It runs no time check, which decided once at
//! the acceptance, so a retry after the age of a story or its expiry time
//! has passed still gets the receipt or `manifest_deleted`. A retry runs
//! no gate and signs no lease.
//!
//! A registration that refuses in step 1 acted on the clock reading it
//! peeked at, so it stores that reading before it answers.
//!
//! # Leases
//!
//! A story's lease keeps its objects until the story's expiry time and is
//! never extended past it, so a story keeps its objects no longer than section 17
//! allows. A manifest without an expiry time gets a lease of the
//! configured term, and [`renew_due`] renews it while the manifest is
//! live: not deleted, and its signing key not revoked at or before its
//! receipt time. The renewal worker starts attempting renewal before the
//! current lease ends, with scheduling margin for polling, backlog and
//! failed attempts: each lease has a next attempt time of its own,
//! [`RENEW_MARGIN_SECS`] before half the term remains after a complete
//! renewal, and a backoff after a failed or incomplete attempt, apart from
//! the retain until. A pass reads every due lease in pages, earliest
//! first, so leases that keep failing never hold back the others. A
//! renewal takes the manifest id's lock exclusively, so it never signs a
//! lease for a manifest whose deletion committed before it: a deletion
//! either waits for the renewal or the renewal finds the manifest deleted
//! and stops. Renewal transactions for a manifest run one at a time. If a
//! transaction ends before recording its outcome, a later failure update
//! applies only if the attempt counter still matches.
//!
//! After an operator lowers the term, the new deadline may be at or
//! before the stored deadline. In that case, if no object of the manifest
//! is lost, the hub delivers nothing and schedules its next attempt from
//! the stored retain until. While a manifest has a lost object, renewal
//! remains eligible even if the current term would leave retention
//! unchanged. The worker schedules retries with a backoff capped at one
//! hour ([`RENEW_RETRY_MAX_SECS`]). Polling, backlog, downtime, and
//! unsuccessful deliveries can delay the next successful presence check.
//!
//! The stored retain until is the greatest lease deadline whose
//! acknowledgement the hub successfully stored for the manifest. `lost`
//! means the latest recorded acknowledgement reported the object absent.
//! When the latest acknowledgement reports it present, the hub uses the
//! greatest acknowledged retention deadline recorded for the manifest.
//! The object is `unconfirmed` and has no location once the hub clock
//! reaches that deadline. A read that withholds a location because that
//! deadline passed stores the hub clock reading it acted on first.
//!
//! A renewal whose acknowledgement reports objects absent records the new
//! lease, which the provider applied to every listed content id, marks
//! those objects lost, and tries again after a backoff. A read names no
//! location for a lost object. After the creator uploads a missing object
//! under a new grant, renewal restores its location once the provider
//! confirms that the replacement bytes are available. A file loss reaches
//! a read only when a renewal acknowledgement reporting absence is
//! successfully recorded. Stories have no renewals, and an attempted
//! renewal can fail.
//!
//! Deleting a manifest stops future renewals, and the handler of
//! `media.manifest_deleted` ends the account's hold on each of its objects
//! at the hosted provider ([`end_holds`]): the provider stops serving them
//! at once, frees their place in the account's limit, and its sweep removes
//! the bytes. An object that another live manifest of the account names
//! stays as long as that manifest's lease, and one that another account
//! holds stays for that account and is charged to it alone. A provider the
//! hub does not run keeps the objects until its last lease ends.
//!
//! # Derived objects
//!
//! What the hub made from an original is a row of `media.manifest_objects`
//! with that original as its `source`, and the original's row holds the
//! derivation the hub signed. So the manifest's leases, its renewals, its
//! lost objects and its erasure cover derived objects as they cover its
//! own. An object counts as delisted when its content id or its source is
//! on the delist list. `media.derived_objects` records each such object and
//! its original before the upload and keeps the pair for good, also when no
//! manifest names the object any more, so a delisting reaches it then.
//!
//! # Account deletion
//!
//! The handler of `identity.account_deleted` runs [`erase`]. It removes
//! every row of the module that names the account:
//!
//! - `media.manifests`, the account's manifests, each with its rows in
//!   `media.manifest_objects` and `media.leases`, under the manifest id's
//!   exclusive lock, and with the jobs for their videos in
//!   `media.renditions`;
//! - `media.grants`, the account's grants, after the provider revoked
//!   them.
//!
//! `media.scanned_objects`, the verdicts of the scans of content ids, sizes
//! and media types, and `media.derived_objects` name no account and stay:
//! other manifests may name the same bytes. The events the module published name the account,
//! and the outbox removes them with the erasure.
//!
//! Between the two, [`ws_storage::end_account`] ends the account at the
//! hosted provider: it revokes the account's grants, so no upload of
//! them completes, ends every upload hold and lease hold of the account,
//! removes the account from the provider's rows, and lowers the retain
//! until of each object that no other account's hold keeps, so the
//! provider stops serving it at once and its sweep removes the bytes. An
//! object another account holds stays served and charged to that account.
//! With no provider state in the database, as with hosted storage off from
//! the start, there is nothing to end. The provider need not run: the step
//! works on its rows in the database, and the provider's next sweep
//! removes the bytes once it runs. The step waits for a claim of the
//! provider state that is changing hands, so with the state being moved
//! the erasure waits, and the dispatcher retries it.
//!
//! A grant, a registration and a deletion of a manifest each hold the
//! account's standing, shared, from before their first write to their
//! commit, and refuse a deleted account with `account_deleted`. The
//! account deletion takes the standing exclusive, so each of them either
//! commits first, and the erasure finds its rows, or writes nothing. A
//! renewal holds no standing: it takes the manifest id's lock, as the
//! erasure does, so it either renews before the erasure removes the lease
//! or finds no lease. The renewal of a deleted account finds no keys and
//! stops the lease, and the erasure ends its holds either way.
//!
//! A grant row stays until the hub clock is past its expires at plus twice
//! the clock skew, see [`reclaim_grants`]: until then a provider may still
//! accept the grant, and the erasure needs the row to revoke it.
//!
//! The hub runs only its own provider. A provider the hub does not run
//! keeps the account's objects until their leases end, since the hub
//! stops renewing them; it learns nothing else of the deletion.

pub(crate) mod attachments;
pub(crate) mod backups;
mod derivation;
pub(crate) mod nodes;
pub(crate) mod photos;
pub(crate) mod pictures;
/// The condition for a manifest `m` with the lease `l` whose objects the hub
/// keeps: it renews the lease, moderators need it, or it is a story that the
/// stories module did not release yet, at [`released_before`] as `$3`.
macro_rules! still_needed {
    () => {
        "(l.renew OR l.kept OR m.envelope IS NOT NULL AND m.expires_at > $3)"
    };
}
pub(crate) mod preserved;
pub(crate) mod previews;
pub(crate) mod publish;
pub(crate) mod relay;
pub(crate) mod renditions;
pub(crate) mod unposted;
mod video;

use std::sync::Arc;

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use tracing::{error, warn};
use ws_core::{
    AccountStanding, AppState, DeviceKeyRecord, ImageHints, KeyDirectory, ManifestReceipt,
    ManifestUse, ManifestUsers, ObjectHints, Standing, publish as publish_event,
};
use ws_imaging::{DeriveError, DisplayHints, ImageType, Preview, Refusal};
use ws_protocol::limits::{MAX_DELIST_PAGE, MAX_GRANT_LIFETIME_SECS, MAX_LEASE_OBJECTS};
use ws_protocol::{
    AccountId, ContentId, DelistPage, GrantId, KeyId, Lease, LeaseAcknowledgement, Manifest,
    MediaType, ObjectEntry, ObjectRole, ProviderId, SignedLease, SignedManifest, UnixTime,
    UploadGrant, UploadGrantFields,
};
use ws_storage::AccountUsage;

use crate::acting::Acting;
use crate::check;
use crate::env::Env;
use crate::error::{Code, Failure};
use crate::events::{ManifestDeleted, ManifestRegistered};
use crate::hooks::hook;
use crate::hosted::{
    Apply, Fetched, HostedMedia, LeaseAnswer, MAX_GRANT_OBJECT_SIZE, SKEW, ScanSize, StorageFailure,
};
use crate::keys::GrantKey;
use crate::nodes::Node;
use crate::scan::{self, Shown, Verdict};
use crate::text;
use crate::video::VIDEO_TYPES;

pub(crate) use derivation::{Attach, Hub, ServedDerivation};
pub(crate) use video::{
    CLAIM_SECS, Job, KeptScan, MAX_ATTEMPTS, claim, keep_peaks, reclaim_scans, recordings, settle,
};

/// The first key of every advisory lock of this module, "mdia" in ASCII.
/// The second key comes from the manifest id, see [`manifest_lock_key`].
/// Other code that uses two-key advisory locks picks another first key.
pub(crate) const MANIFEST_LOCK_CLASS: i32 = 0x6d64_6961;

/// The shortest grant lifetime, for small objects.
pub const MIN_GRANT_LIFETIME_SECS: u64 = 900;

/// The upload rate a grant's lifetime allows for, in bytes per second:
/// 1 Mbit/s.
pub const GRANT_UPLOAD_RATE: u64 = 125_000;

/// How many due leases one page of a renewal pass reads.
/// [`renew_leases`](crate::renew_leases) pages through every due lease,
/// so this bounds one query, not the pass.
pub const RENEW_BATCH: i64 = 256;

/// The scheduling margin: after a complete renewal, the next attempt is
/// due this long before half the term remains. It covers the wait for the
/// next tick of the renewal loop ([`RENEW_INTERVAL_SECS`](crate::RENEW_INTERVAL_SECS)), a backlog of
/// due leases and a few failed attempts, so that the first attempt comes
/// well over a day before a lease of the shortest term ends.
pub const RENEW_MARGIN_SECS: u64 = 3600;

/// The backoff after the first failed or incomplete renewal attempt. It
/// doubles with each further one, up to [`RENEW_RETRY_MAX_SECS`].
pub const RENEW_RETRY_MIN_SECS: u64 = 600;

/// The longest backoff between renewal attempts.
pub const RENEW_RETRY_MAX_SECS: u64 = 3600;

/// The most grants one account may hold at once that have not expired by
/// the hub clock with the clock skew. This bounds the rows of
/// `media.grants` per account apart from the provider's upload limits,
/// which count only uploads that started.
pub const MAX_OPEN_GRANTS: i64 = 64;

/// How many expired grants one statement of [`reclaim_grants`] removes.
const RECLAIM_BATCH: i64 = 1000;

/// How many manifest ids one page of [`erase`] reads.
const ERASE_PAGE: i64 = 100;

/// The first key of the advisory lock that orders the grant issuance of
/// one account, "mdgr" in ASCII.
const GRANT_LOCK_CLASS: i32 = 0x6d64_6772;

/// The first key of the advisory lock that orders the ending of an
/// account's holds against the leases of its new manifests, "mdho" in
/// ASCII.
pub(crate) const HOLD_LOCK_CLASS: i32 = 0x6d64_686f;

/// Begins a writing transaction at `READ COMMITTED` with
/// `synchronous_commit` on, see the module docs.
pub(crate) async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::raw_sql(
        "SET TRANSACTION ISOLATION LEVEL READ COMMITTED; SET LOCAL synchronous_commit TO on",
    )
    .execute(&mut *tx)
    .await?;
    Ok(tx)
}

/// Begins a reading transaction with one snapshot, see the module docs.
async fn begin_read(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// The second key of the advisory lock of `manifest_id`: four bytes of
/// its digest. When two manifest ids share a key, their writers wait for
/// each other, which is safe.
pub(crate) fn manifest_lock_key(manifest_id: &ContentId) -> i32 {
    let bytes = manifest_id.to_bytes();
    i32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]])
}

/// The second key of the grant issuance and the hold lock of `account`: the
/// 16 bytes folded into 4. Two accounts that share a key only wait for each other.
pub(crate) fn account_lock_key(account: &AccountId) -> i32 {
    let mut folded = [0u8; 4];
    for (i, byte) in account.as_bytes().iter().enumerate() {
        folded[i % 4] ^= byte;
    }
    i32::from_be_bytes(folded)
}

/// Takes the advisory lock of `manifest_id`, exclusively, for the rest of
/// the transaction.
pub(crate) async fn lock_manifest(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(MANIFEST_LOCK_CLASS)
        .bind(manifest_lock_key(manifest_id))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Takes the advisory lock of `manifest_id`, shared, for the rest of the
/// transaction.
pub(crate) async fn lock_manifest_shared(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared($1, $2)")
        .bind(MANIFEST_LOCK_CLASS)
        .bind(manifest_lock_key(manifest_id))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Takes the advisory lock of the holds of `account`, shared, for the rest
/// of the transaction.
async fn lock_holds_shared(conn: &mut PgConnection, account: &AccountId) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared($1, $2)")
        .bind(HOLD_LOCK_CLASS)
        .bind(account_lock_key(account))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

fn time(value: i64) -> Result<UnixTime, Failure> {
    text::u64_from_db(value).map(UnixTime::from_secs)
}

fn db_time(value: UnixTime) -> Result<i64, Failure> {
    text::u64_to_db(value.as_secs())
}

fn account_deleted() -> Failure {
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
}

/// Takes the shared lock on the standing of `account` until the end of the
/// transaction on `conn`, and refuses a deleted account with
/// `account_deleted`. An account deletion waits for the lock, so a write
/// that holds it commits before the deletion and its rows reach the
/// erasure, and a write that asks for it after the deletion writes
/// nothing. See "Account deletion" in the module docs.
pub(crate) async fn lock_standing(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
) -> Result<(), Failure> {
    let standings = standing
        .lock_standing(conn, std::slice::from_ref(account))
        .await?;
    if standings.contains(&Standing::Deleted) {
        return Err(account_deleted());
    }
    Ok(())
}

pub(crate) fn storage(failure: StorageFailure) -> Failure {
    match failure {
        StorageFailure::Unavailable => Failure::refuse(
            Code::Unavailable,
            "The hosted provider is not ready. Try again shortly.",
        ),
        StorageFailure::Failed(what) => Failure::Storage(what),
    }
}

// Grants.

/// What an app asks a grant for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GrantRequest {
    pub(crate) object: ContentId,
    pub(crate) size: u64,
    pub(crate) media_type: u16,
    pub(crate) role: u8,
}

/// A grant the hub signed.
#[derive(Debug, Clone)]
pub(crate) struct IssuedGrant {
    pub(crate) envelope: Vec<u8>,
    pub(crate) id: GrantId,
    pub(crate) expires_at: UnixTime,
    pub(crate) provider: ProviderId,
}

/// How long a grant for `size` bytes stays valid: the time to upload them
/// at [`GRANT_UPLOAD_RATE`] plus a minute, at least
/// [`MIN_GRANT_LIFETIME_SECS`] and at most the protocol's
/// [`MAX_GRANT_LIFETIME_SECS`].
pub fn grant_lifetime(size: u64) -> u64 {
    size.div_ceil(GRANT_UPLOAD_RATE)
        .saturating_add(60)
        .clamp(MIN_GRANT_LIFETIME_SECS, MAX_GRANT_LIFETIME_SECS)
}

/// Checks a grant request against the protocol and the account's limits,
/// and signs a grant with the hub grant key (section 10.2).
///
/// The limits are checked against the usage the hosted provider reports
/// for the proposed upload, from one snapshot at one provider clock
/// reading, and an object that a live hold of the account already
/// charges adds no bytes. Two requests at once can both pass, and so can a request while an
/// upload is about to start. The provider checks both limits again, in
/// the one atomic step that reserves a grant, and refuses an upload that
/// would pass one. The check here only spares an app an upload that
/// cannot succeed. A `node` has limits of its own, which nothing asks it for.
///
/// A video or a file of sound for a `node` goes to the hosted provider first,
/// where the hub checks it as anybody's, so its grant is for that one.
///
/// Issuance has a limit of its own, apart from upload admission: an
/// account holds at most [`MAX_OPEN_GRANTS`] grants that have not expired,
/// counted under a lock of the account, so issuing grants never grows the
/// module's state without bound. [`reclaim_grants`] removes the rows of
/// expired grants.
pub(crate) async fn grant(
    acting: &Acting<'_>,
    hosted: &HostedMedia,
    node: Option<&Node>,
    request: GrantRequest,
) -> Result<IssuedGrant, Failure> {
    let (pool, account) = (acting.state.pool(), acting.account);
    let directory = crate::routes::directory(acting.state)?;
    let media_type = MediaType::from_code(request.media_type)
        .map_err(|_| Failure::refuse(Code::Malformed, "media_type 0 is invalid."))?;
    // A sealed attachment needs a conversation: `attachments::attach`.
    if !media_type.is_known() || media_type == MediaType::Sealed {
        return Err(Failure::protocol(ws_protocol::Error::UnknownMediaType));
    }
    let role = ObjectRole::from_code(request.role)
        .map_err(|_| Failure::refuse(Code::Malformed, "role 0 is invalid."))?;
    if request.size == 0 {
        return Err(Failure::refuse(Code::Malformed, "size is at least 1."));
    }
    if request.size > role.max_size().min(MAX_GRANT_OBJECT_SIZE) {
        return Err(Failure::refuse(
            Code::OverLimit,
            "The object is larger than its role allows.",
        ));
    }
    // Section 16: the hub issues no grant for a delisted content id. A
    // grant issued while the content id is being delisted is harmless: the
    // provider refuses an upload of a content id on its delist list.
    derivation::refuse_delisted(pool, &[request.object]).await?;
    if let Some(node) = node {
        node.address()?;
        publish::refuse_videos(acting.state, std::iter::once(media_type))?;
    }
    let provider = match node.filter(|_| !VIDEO_TYPES.contains(&media_type)) {
        None => {
            check_room(hosted, account, request.object, request.size).await?;
            hosted.provider_id()
        }
        Some(node) => node.provider,
    };

    let mut tx = begin(pool).await?;
    lock_issuance(&mut tx, &account).await?;
    // A grant of a deleted account would let an upload through at the
    // provider until it expired: the erasure revokes only the grants it
    // finds, so none may be added after it.
    acting.lock(&mut tx).await?;
    let issued_at = directory.hub_clock(&mut tx).await?;
    if let Err(refused) = refuse_many_open(&mut tx, &account, issued_at).await {
        // The refusal acted on the clock reading, which hub_clock stored.
        tx.commit().await?;
        return Err(refused);
    }
    let issued = issue(
        &mut tx,
        hosted,
        (provider, account, acting.asking_key(hosted)),
        (request.object, request.size, media_type),
        issued_at,
    )
    .await?;
    tx.commit().await?;
    Ok(issued)
}

/// Makes the grants of `account` go one at a time until the end of the
/// transaction, so that [`refuse_many_open`] holds across processes.
async fn lock_issuance(conn: &mut PgConnection, account: &AccountId) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(GRANT_LOCK_CLASS)
        .bind(account_lock_key(account))
        .execute(conn)
        .await?;
    Ok(())
}

/// Refuses an account that holds [`MAX_OPEN_GRANTS`] at `now`.
async fn refuse_many_open(
    conn: &mut PgConnection,
    account: &AccountId,
    now: UnixTime,
) -> Result<(), Failure> {
    let open: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM media.grants WHERE account = $1 AND expires_at > $2",
    )
    .bind(&account.as_bytes()[..])
    .bind(db_time(UnixTime::from_secs(
        now.as_secs().saturating_sub(SKEW),
    ))?)
    .fetch_one(conn)
    .await?;
    if open >= MAX_OPEN_GRANTS {
        return Err(Failure::refuse(
            Code::RateLimited,
            "The account holds as many unexpired upload grants as it may.",
        ));
    }
    Ok(())
}

/// Signs a grant that `key` of `account` asked for and records it. The caller
/// holds [`lock_issuance`], the standing of the account and the hub clock.
async fn issue(
    conn: &mut PgConnection,
    hosted: &HostedMedia,
    (provider, account, key): (ProviderId, AccountId, KeyId),
    (object, size, media_type): (ContentId, u64, MediaType),
    issued_at: UnixTime,
) -> Result<IssuedGrant, Failure> {
    let what = (object, size, media_type);
    let issued = sign_grant(hosted, provider, account, key, what, issued_at)?;
    sqlx::query(
        "INSERT INTO media.grants (grant_id, account, device_key_id, provider_id, content_id,
                                   size, media_type, issued_at, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(&issued.id.as_bytes()[..])
    .bind(&account.as_bytes()[..])
    .bind(&key.as_bytes()[..])
    .bind(&provider.as_bytes()[..])
    .bind(&object.to_bytes()[..])
    .bind(text::u64_to_db(size)?)
    .bind(i32::from(media_type.code()))
    .bind(db_time(issued_at)?)
    .bind(db_time(issued.expires_at)?)
    .execute(&mut *conn)
    .await?;
    record_at_provider(conn, &provider, &[object]).await?;
    Ok(issued)
}

/// Records that `provider` got a grant or a lease for `objects`, so its
/// delist list names those the hub delists. Does nothing for a provider
/// without a list, as the hosted one, which learns delistings inside the
/// hub.
async fn record_at_provider(
    conn: &mut PgConnection,
    provider: &ProviderId,
    objects: &[ContentId],
) -> Result<(), Failure> {
    let ids: Vec<Vec<u8>> = objects.iter().map(|id| id.to_bytes().to_vec()).collect();
    sqlx::query(
        "INSERT INTO media.provider_objects (provider_id, content_id)
         SELECT provider_id, id FROM media.delist_feeds, UNNEST($2::bytea[]) AS id
         WHERE provider_id = $1 ORDER BY id
         ON CONFLICT DO NOTHING",
    )
    .bind(&provider.as_bytes()[..])
    .bind(ids)
    .execute(conn)
    .await?;
    Ok(())
}

/// Refuses a new upload of `object` that would take `account` above a
/// limit, by one snapshot and one provider clock reading, as the
/// reservation counts. An object whose bytes a live hold of the account
/// already charges, such as one uploaded again after the provider lost it,
/// adds nothing: the provider admits its upload against that hold.
async fn check_room(
    hosted: &HostedMedia,
    account: AccountId,
    object: ContentId,
    size: u64,
) -> Result<(), Failure> {
    let usage = hosted.storage.upload_usage(account, object, size);
    let usage = usage.await.map_err(storage)?;
    if usage.uploads >= hosted.limits.max_uploads {
        return Err(Failure::refuse(
            Code::RateLimited,
            "The account has as many uploads running as it may have at once.",
        ));
    }
    refuse_full(hosted, usage, 0)
}

/// Refuses `more` bytes, in objects the account does not hold, that would take
/// it above the bytes it may store. An upload still asks for its own room.
pub(crate) async fn check_room_for(
    hosted: &HostedMedia,
    account: AccountId,
    more: u64,
) -> Result<(), Failure> {
    let usage = hosted.storage.account_usage(account).await;
    refuse_full(hosted, usage.map_err(storage)?, more)
}

fn refuse_full(hosted: &HostedMedia, usage: AccountUsage, more: u64) -> Result<(), Failure> {
    let total = usage.stored_bytes.saturating_add(usage.pending_bytes);
    if total.saturating_add(more) > hosted.limits.max_stored_bytes {
        return Err(Failure::refuse(
            Code::StorageFull,
            "The object would take the account above the bytes it may store.",
        ));
    }
    Ok(())
}

/// Signs a grant for the upload of an object, given as its content id,
/// size and media type, that `key` asked for.
fn sign_grant(
    hosted: &HostedMedia,
    provider: ProviderId,
    account: AccountId,
    key: KeyId,
    (object, size, media_type): (ContentId, u64, MediaType),
    issued_at: UnixTime,
) -> Result<IssuedGrant, Failure> {
    let id = GrantId::from_bytes(
        ws_crypto::random_bytes::<16>()
            .map_err(|_| Failure::Internal("the random source failed"))?,
    );
    let expires_at = issued_at.saturating_add(grant_lifetime(size));
    let signed = UploadGrant::new(UploadGrantFields {
        id,
        account,
        device_key: key,
        provider,
        object,
        size,
        media_type,
        issued_at,
        expires_at,
    })
    .and_then(|grant| grant.sign(hosted.grant_key.signing_key()))
    .map_err(|_| Failure::Internal("signing an upload grant failed"))?;
    Ok(IssuedGrant {
        envelope: signed.as_bytes().to_vec(),
        id,
        expires_at,
        provider,
    })
}

/// Removes the rows of grants that expired by the hub clock with twice the
/// clock skew, in statements of at most [`RECLAIM_BATCH`] rows. A provider
/// accepts a grant until its expires at plus the skew by the provider's
/// clock (section 10.2), and the two clocks may differ by up to the skew.
/// So every grant that a provider may still accept keeps its row, and the
/// erasure of a deleted account finds it and revokes it. Returns how many
/// rows it removed.
pub(crate) async fn reclaim_grants(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
) -> Result<u64, Failure> {
    let mut removed = 0;
    loop {
        let mut tx = begin(pool).await?;
        let now = directory.hub_clock(&mut tx).await?;
        // A grant is valid while now < expires_at + 300 by the provider's
        // clock, which may lag the hub clock by up to 300 seconds.
        let bound = db_time(UnixTime::from_secs(now.as_secs().saturating_sub(2 * SKEW)))?;
        let done = sqlx::query(
            "DELETE FROM media.grants WHERE grant_id IN (
                 SELECT grant_id FROM media.grants WHERE expires_at <= $1
                 ORDER BY expires_at LIMIT $2)",
        )
        .bind(bound)
        .bind(RECLAIM_BATCH)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        removed += done;
        if done < u64::try_from(RECLAIM_BATCH).unwrap_or(u64::MAX) {
            return Ok(removed);
        }
    }
}

/// Stores the hub clock reading `now` that a refusal or an answer acted
/// on, in a transaction of its own, so a system clock that goes back later
/// cannot undo the decision.
async fn persist_clock(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    now: UnixTime,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let _ = directory.hub_clock_at_least(&mut tx, now).await?;
    tx.commit().await?;
    Ok(())
}

// Registration.

/// A manifest the hub accepted, as a registration answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Receipt {
    pub(crate) received_at: UnixTime,
    pub(crate) expires_at: Option<UnixTime>,
}

/// What [`register`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The hub accepted the manifest now.
    Registered(Receipt),
    /// The hub had accepted the manifest before. This is its first receipt.
    Existing(Receipt),
}

/// What the store recorded about a manifest id.
#[derive(Debug, Clone)]
struct Row {
    account: AccountId,
    signer: KeyId,
    received_at: UnixTime,
    expires_at: Option<UnixTime>,
    envelope: Option<Vec<u8>>,
}

impl Row {
    fn receipt(&self) -> ManifestReceipt {
        ManifestReceipt {
            account: self.account,
            signer: self.signer,
            received_at: self.received_at,
            expires_at: self.expires_at,
            envelope: self.envelope.clone(),
        }
    }
}

type DbRow = (Vec<u8>, Vec<u8>, i64, Option<i64>, Option<Vec<u8>>);
/// A [`DbRow`] after its manifest id.
type IdRow = (Vec<u8>, Vec<u8>, Vec<u8>, i64, Option<i64>, Option<Vec<u8>>);
/// The manifest id, content id and display hints of an object.
type HintRow = (Vec<u8>, Vec<u8>, i32, i32, String, Vec<u8>, i16);

async fn row(conn: &mut PgConnection, manifest_id: &ContentId) -> Result<Option<Row>, Failure> {
    let row: Option<DbRow> = sqlx::query_as(
        "SELECT account, signer_key_id, received_at, expires_at, envelope
         FROM media.manifests WHERE manifest_id = $1",
    )
    .bind(&manifest_id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    parse_row(row)
}

/// The row of `manifest_id` if `account` registered it. This query
/// returns no row for either a manifest owned by another account or an
/// unknown manifest id.
async fn own_row(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
    account: &AccountId,
) -> Result<Option<Row>, Failure> {
    let row: Option<DbRow> = sqlx::query_as(
        "SELECT account, signer_key_id, received_at, expires_at, envelope
         FROM media.manifests WHERE manifest_id = $1 AND account = $2",
    )
    .bind(&manifest_id.to_bytes()[..])
    .bind(&account.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    parse_row(row)
}

fn parse_row(row: Option<DbRow>) -> Result<Option<Row>, Failure> {
    row.map(|(account, signer, received_at, expires_at, envelope)| {
        Ok(Row {
            account: text::account_from_db(&account)?,
            signer: text::key_id_from_db(&signer)?,
            received_at: time(received_at)?,
            expires_at: expires_at.map(time).transpose()?,
            envelope,
        })
    })
    .transpose()
}

/// The receipts of the manifests of `manifest_ids` the hub accepted, read
/// on `conn` without a lock. For [`ws_core::ManifestRecords`]. One kept for a
/// case has its envelope: nothing but the post of that case still names it.
pub(crate) async fn receipts(
    conn: &mut PgConnection,
    manifest_ids: &[ContentId],
) -> Result<Vec<(ContentId, ManifestReceipt)>, Failure> {
    let ids: Vec<Vec<u8>> = manifest_ids
        .iter()
        .map(|id| id.to_bytes().to_vec())
        .collect();
    let rows: Vec<IdRow> = sqlx::query_as(
        "SELECT manifest_id, account, signer_key_id, received_at, expires_at,
                coalesce(envelope, kept_envelope)
         FROM media.manifests WHERE manifest_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|(id, account, signer, received_at, expires_at, envelope)| {
            let id = ContentId::from_bytes(&id)
                .map_err(|_| Failure::Internal("a manifest id that does not parse"))?;
            let row = parse_row(Some((account, signer, received_at, expires_at, envelope)))?
                .ok_or(Failure::Internal("a manifest row went missing"))?;
            Ok((id, row.receipt()))
        })
        .collect()
}

/// For [`ws_core::ManifestRecords::image_for_case`].
pub(crate) async fn image_for_case(
    pool: &PgPool,
    hosted: &HostedMedia,
    manifest_id: &ContentId,
    object: ContentId,
) -> Result<Option<Vec<u8>>, Failure> {
    let size: Option<i64> = sqlx::query_scalar(
        "SELECT size FROM media.manifest_objects o WHERE manifest_id = $1 AND content_id = $2
         AND NOT EXISTS (SELECT FROM media.delisted d WHERE d.content_id = o.content_id) LIMIT 1",
    )
    .bind(&manifest_id.to_bytes()[..])
    .bind(&object.to_bytes()[..])
    .fetch_optional(pool)
    .await?;
    let Some(size) = size.map(text::u64_from_db).transpose()? else {
        return Ok(None);
    };
    let Some(size) = ScanSize::new(size, &*hosted.scanner) else {
        return Ok(None);
    };
    hosted
        .storage
        .kept_object(object, size)
        .await
        .map_err(|error| Failure::Storage(format!("{error:?}")))
}

/// The receipt of `manifest_id` under its shared lock. For
/// [`ws_core::ManifestRecords`].
pub(crate) async fn lock_receipt(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
) -> Result<Option<ManifestReceipt>, Failure> {
    lock_manifest_shared(conn, manifest_id).await?;
    Ok(row(conn, manifest_id).await?.map(|row| row.receipt()))
}

async fn standing(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    key_id: KeyId,
) -> Result<Option<DeviceKeyRecord>, Failure> {
    let keys = [key_id];
    Ok(directory
        .device_keys(conn, &keys)
        .await?
        .into_iter()
        .find(|(id, _)| *id == key_id)
        .map(|(_, record)| record))
}

/// Accepts `signed` for the account `acting` names, or returns the receipt of
/// an earlier acceptance of the same manifest id. The module docs give the
/// steps, the locks and why the receipt time holds against a revocation.
///
/// The caller compared the manifest id in the request with the envelope's
/// content id and parsed the envelope before.
pub(crate) async fn register(
    acting: &Acting<'_>,
    signed: &SignedManifest,
    env: &Env,
) -> Result<Outcome, Failure> {
    let hub = crate::derivation::hub(acting.state)?;
    let Hub {
        pool,
        directory,
        hosted,
        ..
    } = hub;
    let manifest_id = signed.content_id();
    let account = acting.account;
    let signer = signed.signer_key_id();

    // Step 1: everything that needs no lock, on one connection that is
    // returned before the transaction begins. The lookup is scoped to the
    // caller's account: a manifest id of another account takes the path
    // of an unknown one, whose verification refuses the envelope of
    // another account.
    let precheck = {
        let mut conn = pool.acquire().await?;
        match own_row(&mut conn, &manifest_id, &account).await? {
            Some(earlier) => {
                // A manifest the hub accepted before it kept display hints
                // (migration 4) has objects without them, and posts refuse
                // to publish with it. Registering it again scans those
                // objects, as a first registration would, and then answers
                // by the retry contract, whatever the scan finds out about
                // the objects: the hub accepted this manifest, so an object
                // that is gone by now or that this scanner refuses changes
                // no answer. Everything else is a scan that could not run
                // (the provider is not ready, or the hub failed) and goes
                // back to the caller, who sends the registration again. A deleted
                // manifest and a story are never published with, so they
                // are not scanned again.
                if earlier.envelope.is_some()
                    && earlier.expires_at.is_none()
                    && lacks_hints(&mut conn, &manifest_id).await?
                {
                    let standing = standing(&mut conn, directory, signer).await?;
                    drop(conn);
                    // A manifest that fails this is answered by the retry
                    // below, which runs the same check under the lock.
                    if let Ok(manifest) = check::verify_known(
                        signed,
                        standing.as_ref(),
                        &account,
                        earlier.received_at,
                    ) {
                        match scan_objects(&hub, None, account, &manifest).await {
                            Ok(()) => {}
                            Err(Failure::Refused { code, .. }) if code.is_about_an_object() => {}
                            Err(failure) => return Err(failure),
                        }
                    }
                }
                None
            }
            None => {
                let standing = standing(&mut conn, directory, signer).await?;
                let now = directory.peek_hub_clock(&mut conn).await?;
                drop(conn);
                match check::verify(signed, standing.as_ref(), &account, now, now) {
                    Ok(manifest) => Some(manifest),
                    Err(failure) => {
                        // A refusal acts on the reading: store it, so that
                        // a story refused as expired stays refused when
                        // the system clock goes back.
                        persist_clock(pool, directory, now).await?;
                        return Err(failure);
                    }
                }
            }
        }
    };
    if let Some(manifest) = &precheck {
        if let Some(node) = crate::nodes::target(acting.state, &account).await? {
            let manifest = manifest.clone();
            return publish::register_at_node(acting, node, signed, manifest, env).await;
        }
        check::locations(manifest, &hosted.provider_id(), true)?;
        scan_objects(&hub, None, account, manifest).await?;
        let story = manifest.expires_at().is_some();
        hub.check_videos(account, story, &videos_of(manifest))
            .await?;
    }

    // Step 2. The account's standing, shared, before the lease: a
    // registration that delivers a lease commits before an account
    // deletion, so the erasure sees its rows and ends its holds.
    let mut tx = begin(pool).await?;
    lock_manifest(&mut tx, &manifest_id).await?;
    acting.lock(&mut tx).await?;
    lock_holds_shared(&mut tx, &account).await?;
    if let Some(earlier) = row(&mut tx, &manifest_id).await? {
        return retry(tx, directory, &account, signed, earlier).await;
    }
    let Some(manifest) = precheck else {
        // The caller's row was there before the lock and is gone now. Only
        // the erasure of a deleted account removes rows, and the standing
        // lock held here rules that out, so this does not happen.
        return Err(Failure::Internal("a manifest row disappeared"));
    };

    // Step 3: the lease and its acknowledgement.
    let issued_at = directory.peek_hub_clock(&mut tx).await?;
    if let Err(error) = manifest.check_publishable(issued_at) {
        let _ = directory.hub_clock_at_least(&mut tx, issued_at).await?;
        tx.commit().await?;
        return Err(Failure::protocol(error));
    }
    let retain_until = manifest
        .expires_at()
        .unwrap_or_else(|| issued_at.saturating_add(hosted.limits.lease_term_secs));
    let objects: Vec<ContentId> = manifest.objects().iter().map(|entry| entry.id()).collect();
    // One lease, applied only if every object is present, see the module
    // docs.
    let lease = sign_lease(
        hosted,
        &account,
        &manifest_id,
        (hosted.provider_id(), issued_at, retain_until),
        &objects,
    )?;
    hook!(env, RegisterSigned);
    let absent = match deliver(hosted, &lease, issued_at, Apply::IfAllPresent).await {
        Ok(absent) => absent,
        Err(failure) => {
            let _ = directory.hub_clock_at_least(&mut tx, issued_at).await?;
            tx.commit().await?;
            return Err(failure);
        }
    };
    if !absent.is_empty() {
        let _ = directory.hub_clock_at_least(&mut tx, issued_at).await?;
        tx.commit().await?;
        return Err(missing(absent));
    }

    // Steps 4 and 5: the key's lock, then the receipt time.
    let standing = directory.lock_device_key(&mut tx, &signer).await?;
    let received_at = directory.hub_clock_at_least(&mut tx, issued_at).await?;
    hook!(env, RegisterLocked);

    // Step 6.
    let lease = LeaseRecord {
        envelope: &lease,
        provider: hosted.storage.provider_id(),
        issued_at,
        retain_until,
        next_attempt_at: next_attempt(retain_until, hosted.limits.lease_term_secs),
    };
    accept(tx, signed, &account, standing, received_at, &lease, env).await
}

/// Verifies `signed` with the locked `standing` of its key at the receipt
/// time, records it with its acknowledged lease, and commits `tx`.
async fn accept(
    mut tx: Transaction<'static, Postgres>,
    signed: &SignedManifest,
    account: &AccountId,
    standing: Option<DeviceKeyRecord>,
    received_at: UnixTime,
    lease: &LeaseRecord<'_>,
    env: &Env,
) -> Result<Outcome, Failure> {
    let manifest = match check::verify(signed, standing.as_ref(), account, received_at, received_at)
    {
        Ok(manifest) => manifest,
        Err(failure) => {
            tx.commit().await?;
            return Err(failure);
        }
    };
    record(&mut tx, &manifest, signed, received_at, lease).await?;
    hook!(env, RegisterRecorded);
    tx.commit().await?;
    Ok(Outcome::Registered(Receipt {
        received_at,
        expires_at: manifest.expires_at(),
    }))
}

/// A registration of a manifest id the store has a row for. The manifest
/// id is the content id of the envelope, so the envelope is the one the
/// hub accepted. The hub verifies it and its account against the recorded
/// acceptance with [`check::verify_known`], without the time checks, which
/// decided once at the acceptance. Then it answers by the retry contract:
/// the original receipt, or `manifest_deleted` if the account deleted the
/// manifest. A retry after the age of a story has passed gets the same.
async fn retry(
    mut tx: Transaction<'static, Postgres>,
    directory: &dyn KeyDirectory,
    account: &AccountId,
    signed: &SignedManifest,
    earlier: Row,
) -> Result<Outcome, Failure> {
    let standing = directory
        .lock_device_key(&mut tx, &signed.signer_key_id())
        .await?;
    let checked = check::verify_known(signed, standing.as_ref(), account, earlier.received_at);
    tx.commit().await?;
    checked?;
    if earlier.envelope.is_none() {
        return Err(Failure::refuse(
            Code::ManifestDeleted,
            "This manifest was deleted, and its id is never accepted again.",
        ));
    }
    Ok(Outcome::Existing(Receipt {
        received_at: earlier.received_at,
        expires_at: earlier.expires_at,
    }))
}

fn sign_lease(
    hosted: &HostedMedia,
    account: &AccountId,
    manifest_id: &ContentId,
    (provider, issued_at, retain_until): (ProviderId, UnixTime, UnixTime),
    objects: &[ContentId],
) -> Result<SignedLease, Failure> {
    Lease::new(
        *account,
        provider,
        *manifest_id,
        issued_at,
        retain_until,
        objects.to_vec(),
    )
    .and_then(|lease| lease.sign(hosted.grant_key.signing_key()))
    .map_err(|_| Failure::Internal("signing a lease failed"))
}

/// Delivers `lease` to the hosted provider, applied as `apply` says, and
/// returns the objects its acknowledgement reports absent, after the
/// checks of section 10.5. With [`Apply::IfAllPresent`], a non-empty
/// answer means the provider applied nothing: an applied conditional
/// lease whose acknowledgement reports an object absent is a provider
/// failure.
async fn deliver(
    hosted: &HostedMedia,
    lease: &SignedLease,
    issued_at: UnixTime,
    apply: Apply,
) -> Result<Vec<ContentId>, Failure> {
    // The hub verifies its own lease, to get the verified form the
    // acknowledgement is checked against. At the issued at, the lease is
    // inside its delivery window by construction.
    let verified = lease
        .verify(
            hosted.grant_key.verifying_key(),
            &hosted.storage.provider_id(),
            issued_at,
        )
        .map_err(|_| Failure::Internal("the hub's own lease does not verify"))?;
    let answer = hosted
        .storage
        .deliver_lease(lease.as_bytes().to_vec(), apply)
        .await
        .map_err(storage)?;
    let bytes = match answer {
        LeaseAnswer::Acknowledged(bytes) => bytes,
        LeaseAnswer::NotApplied(absent) if apply == Apply::IfAllPresent => {
            let listed = verified.contents().objects();
            if absent.is_empty() || absent.iter().any(|id| !listed.contains(id)) {
                return Err(Failure::Storage(
                    "the hosted provider named objects the lease does not list".to_owned(),
                ));
            }
            return Ok(absent);
        }
        LeaseAnswer::NotApplied(_) => {
            return Err(Failure::Storage(
                "the hosted provider did not apply an unconditional lease".to_owned(),
            ));
        }
        // Section 10 of the binding: the lease would add a hold over the
        // account's byte limit, and the provider changed nothing.
        LeaseAnswer::Refused("storage_full") => {
            return Err(Failure::refuse(
                Code::StorageFull,
                "The account stores as many bytes at the hosted provider as it may. \
                 Delete media to free space, then register again.",
            ));
        }
        // The provider ended the lease's account: the hub deleted it, and
        // the provider refuses its leases for a time (rule 6 of the
        // provider's state store). Nothing was applied, and no object is
        // lost. A registration holds the account's standing, so it sees
        // this only for an account deleted in the same moment; a renewal
        // stops the lease.
        LeaseAnswer::Refused("account_not_served") => return Err(account_deleted()),
        LeaseAnswer::Refused(code) => {
            return Err(Failure::Storage(format!(
                "the hosted provider refused a lease: {code}"
            )));
        }
    };
    let absent = LeaseAcknowledgement::from_bytes(&bytes)
        .and_then(|acknowledgement| acknowledgement.absent(&verified))
        .map_err(|err| {
            Failure::Storage(format!(
                "the hosted provider's acknowledgement does not check: {err}"
            ))
        })?;
    // An applied conditional lease reports the provider's committed
    // decision, under which every object was present. An object reported
    // absent here would mean the holds are applied, so it must never turn
    // into `objects_missing`, which promises that no hold was created.
    if apply == Apply::IfAllPresent && !absent.is_empty() {
        return Err(Failure::Storage(
            "the hosted provider applied a conditional lease and reported objects absent"
                .to_owned(),
        ));
    }
    Ok(absent)
}

/// What gate steps 1 to 3 found for one object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scanned {
    /// The object was fetched, verified and scanned, now or before.
    Verdict(Verdict),
    /// The hosted provider does not serve it.
    Absent,
    /// The hosted provider serves it with another size.
    SizeMismatch,
    /// The bytes the hosted provider serves do not hash to its content id.
    HashMismatch,
}

/// Gate steps 1 to 3 for every object of `manifest`, as [`crate::scan`]
/// says. Refuses, in this order: entries of a type the hub does not scan,
/// before the provider is asked anything; objects the provider does not
/// serve now; objects it serves with another size; and only then, for
/// objects it serves at their size, objects whose bytes do not hash to
/// their id and objects the scan refuses, now or by a kept verdict, with
/// the code of the first such object in the manifest's order and every
/// object refused with that code. So a kept verdict is answered only for
/// an object that anyone who knows its content id can fetch at this
/// moment. An object that goes away between the first question and its
/// fetch is answered as absent too.
///
/// A video or a file of sound is served, for this, only if the account holds
/// it, since its verdict comes from bytes that nobody else need know of. It
/// is not scanned here: [`Hub::check_videos`] looks up its verdict.
///
/// A `node` is not asked for the sizes first: only its bytes show whether it
/// tells the truth. A video or a file of sound for it is at the hosted
/// provider, or in a manifest that the account published earlier.
async fn scan_objects(
    hub: &Hub<'_>,
    node: Option<&Node>,
    account: AccountId,
    manifest: &Manifest,
) -> Result<(), Failure> {
    let Hub { pool, hosted, .. } = *hub;
    let mut images = Vec::new();
    let mut unsupported = Vec::new();
    for entry in manifest.objects() {
        match scan::scanned_type(entry.media_type(), &*hosted.scanner) {
            Some(image) => images.push((entry, image)),
            None if is_video(entry) => {}
            None => unsupported.push(entry.id()),
        }
    }
    if !unsupported.is_empty() {
        let code = Code::MediaTypeNotSupported;
        return Err(Failure::about(code, scan::detail(code), unsupported));
    }
    // Whether the provider serves each object at its size, without its
    // bytes, before any verdict is looked up.
    let mut unserved = Unserved::default();
    let objects = manifest.objects().iter();
    for entry in objects.filter(|entry| node.is_none() || is_video(entry)) {
        let size = if VIDEO_TYPES.contains(&entry.media_type()) {
            hosted.storage.held_size(account, entry.id())
        } else {
            hosted.storage.object_size(entry.id())
        };
        match size.await.map_err(storage)? {
            None if node.is_some() && publish::is_published(pool, &account, entry).await? => {}
            None => unserved.absent.push(entry.id()),
            Some(served) if served != entry.size() => unserved.size.push(entry.id()),
            Some(_) => {}
        }
    }
    unserved.refuse()?;
    let mut refused = Vec::new();
    for (entry, image) in images {
        let scanned = match node {
            None => scan_object(pool, hosted, account, entry, image).await?,
            Some(node) => publish::scan_at_node(hub, node, account, entry, image).await?,
        };
        match scanned {
            Scanned::Verdict(Verdict::Accepted) => {}
            Scanned::Verdict(Verdict::Refused(code)) => refused.push((code, entry.id())),
            Scanned::Absent => unserved.absent.push(entry.id()),
            Scanned::SizeMismatch => unserved.size.push(entry.id()),
            Scanned::HashMismatch => unserved.hash.push(entry.id()),
        }
    }
    unserved.refuse()?;
    refuse_first(&refused)
}

/// Refuses with the code of the first of `refused` and every object refused
/// with that code.
fn refuse_first(refused: &[(Code, ContentId)]) -> Result<(), Failure> {
    if let Some(&(code, _)) = refused.first() {
        let objects = refused
            .iter()
            .filter(|(other, _)| *other == code)
            .map(|(_, id)| *id)
            .collect();
        return Err(Failure::about(code, scan::detail(code), objects));
    }
    Ok(())
}

fn missing(absent: Vec<ContentId>) -> Failure {
    Failure::about(
        Code::ObjectsMissing,
        "The provider does not hold these objects. Upload them again under new grants.",
        absent,
    )
}

/// The objects of a manifest that the provider does not serve as their
/// entries name them, by gate steps 1 and 2.
#[derive(Default)]
struct Unserved {
    absent: Vec<ContentId>,
    size: Vec<ContentId>,
    hash: Vec<ContentId>,
}

impl Unserved {
    /// Refuses absent objects first, then another size, then other bytes.
    fn refuse(&mut self) -> Result<(), Failure> {
        if !self.absent.is_empty() {
            return Err(missing(std::mem::take(&mut self.absent)));
        }
        if !self.size.is_empty() {
            error!(
                objects = self.size.len(),
                "media: a provider serves objects with another size"
            );
            return Err(Failure::about(
                Code::SizeMismatch,
                "The provider holds these objects with another size than the manifest names.",
                std::mem::take(&mut self.size),
            ));
        }
        if !self.hash.is_empty() {
            error!(
                objects = self.hash.len(),
                "media: a provider serves bytes that do not hash to their content id"
            );
            return Err(Failure::about(
                Code::HashMismatch,
                "The bytes the provider serves for these objects do not match them.",
                std::mem::take(&mut self.hash),
            ));
        }
        Ok(())
    }
}

/// Gate steps 1 to 3 for one object that the provider served at its size
/// a moment ago: the scanner's refusal of its size, its kept verdict, or
/// else a scan in a task of its own, see [`scan_in_turn`].
///
/// The registration waits for its account's turn here, inside the
/// request: a request that ends while it waits gives up nothing but that
/// wait, since what it waits for is its account's own earlier scan. Once
/// it has the turn, the rest runs in the task, which goes on when the
/// request ends, such as at the request timeout. So the account keeps its
/// place at the slots, and a retry finds either the verdict or its
/// account's scan still in line, and waits for that.
async fn scan_object(
    pool: &PgPool,
    hosted: &HostedMedia,
    account: AccountId,
    entry: &ObjectEntry,
    image: ImageType,
) -> Result<Scanned, Failure> {
    let Some((key, size)) = verdict_key(hosted, entry)? else {
        return Ok(Scanned::Verdict(Verdict::Refused(Code::ImageOverLimit)));
    };
    if let Some(verdict) = kept_verdict(pool, &key).await? {
        return Ok(Scanned::Verdict(verdict));
    }
    let turn = hosted.scans.account_turn(account).await;
    let job = ScanJob {
        pool: pool.clone(),
        hosted: hosted.clone(),
        key,
        size,
        image,
    };
    let task = tokio::spawn(scan_in_turn(job, turn, hosted.scans.task()));
    task.await
        .map_err(|_| Failure::Internal("the scan task failed"))?
}

/// What the verdict of `entry` is kept under, and its size. `None` above the
/// scanner's input limit: such an object is never fetched, since the scanner
/// would refuse it unread and the bytes are held in memory. Its hash is
/// therefore not checked.
fn verdict_key(
    hosted: &HostedMedia,
    entry: &ObjectEntry,
) -> Result<Option<(VerdictKey, ScanSize)>, Failure> {
    let Some(size) = ScanSize::new(entry.size(), &*hosted.scanner) else {
        return Ok(None);
    };
    let key = VerdictKey {
        id: entry.id(),
        size: text::u64_to_db(size.get())?,
        media_type: i32::from(entry.media_type().code()),
        scanner: hosted.verdicts_of(),
    };
    Ok(Some((key, size)))
}

/// What a scan task needs, owned, since it outlives the request.
struct ScanJob {
    pool: PgPool,
    hosted: HostedMedia,
    key: VerdictKey,
    size: ScanSize,
    image: ImageType,
}

/// The scan of one object in its account's turn, in a task of its own.
/// It looks for a verdict again, since a registration of the same bytes
/// may have kept one meanwhile, then waits for a slot, and only with the
/// slot fetches, verifies and scans the object and keeps the verdict. So
/// while it waits for a slot it holds no bytes of the object and no
/// connection of the pool, and never more than [`scan::SCAN_SLOTS`] scans
/// run. The turn, the slot and the task's count are freed when the task
/// ends, however it ends: with a verdict, an object that went away while
/// it waited (answered as absent, and nothing kept), a failed fetch, a
/// scanner panic or defect, a closed pool or a failed write of the verdict. At the
/// hub's shutdown the runtime drops the task where it waits, and keeps
/// nothing; a scan that already runs on its blocking thread runs to its
/// end, and its verdict is kept only if the task still runs then.
async fn scan_in_turn(
    job: ScanJob,
    turn: scan::AccountTurn,
    task: scan::ScanTask,
) -> Result<Scanned, Failure> {
    let _held = (turn, task);
    if let Some(verdict) = kept_verdict(&job.pool, &job.key).await? {
        return Ok(Scanned::Verdict(verdict));
    }
    let _slot = job.hosted.scans.slot().await?;
    let bytes = match job
        .hosted
        .storage
        .fetch_object(job.key.id, job.size)
        .await
        .map_err(storage)?
    {
        Fetched::Verified(bytes) => bytes,
        Fetched::Absent => return Ok(Scanned::Absent),
        Fetched::SizeMismatch => return Ok(Scanned::SizeMismatch),
        Fetched::HashMismatch => return Ok(Scanned::HashMismatch),
    };
    let (verdict, shown) =
        scan_bytes(&job.pool, &job.hosted, &job.key.id, bytes, job.image).await?;
    let hints = shown.as_ref().map(|shown| &shown.hints);
    keep_verdict(&job.pool, &job.key, verdict, hints).await?;
    Ok(Scanned::Verdict(verdict))
}

/// Scans `bytes`, the picture `id`, on a blocking thread, and asks the list of
/// known pictures about one it accepts, if the hub has a list. Every picture
/// passes here, and its verdict is kept after this returned. The caller holds a
/// scan slot.
async fn scan_bytes(
    pool: &PgPool,
    hosted: &HostedMedia,
    id: &ContentId,
    bytes: Vec<u8>,
    image: ImageType,
) -> Result<(Verdict, Option<Shown>), Failure> {
    let scanner = Arc::clone(&hosted.scanner);
    let answer = tokio::task::spawn_blocking(move || scanner.scan(&bytes, image))
        .await
        .map_err(|_| Failure::Internal("the scanner panicked"))?;
    if let Err(DeriveError::Refused(Refusal::NotDecoded)) = answer {
        let code = Code::ScanFailed;
        return Err(Failure::about(code, scan::detail(code), vec![*id]));
    }
    let verdict = Verdict::of(&answer).map_err(|detail| {
        error!(detail, "media: the scanner met a defect of its own");
        Failure::Internal("the scanner met a defect")
    })?;
    let shown = answer.ok();
    if let (Some(list), Some(shown)) = (&hosted.known, &shown) {
        list.check(pool, id, &shown.fingerprints).await?;
    }
    Ok((verdict, shown))
}

/// What a kept verdict is kept under, see [`crate::scan`].
pub(crate) struct VerdictKey {
    pub(crate) id: ContentId,
    pub(crate) size: i64,
    pub(crate) media_type: i32,
    pub(crate) scanner: String,
}

pub(crate) async fn kept_verdict(
    pool: &PgPool,
    key: &VerdictKey,
) -> Result<Option<Verdict>, Failure> {
    let text: Option<String> = sqlx::query_scalar(
        "SELECT verdict FROM media.scanned_objects
         WHERE content_id = $1 AND size = $2 AND media_type = $3 AND scanner = $4",
    )
    .bind(&key.id.to_bytes()[..])
    .bind(key.size)
    .bind(key.media_type)
    .bind(&key.scanner)
    .fetch_optional(pool)
    .await?;
    text.map(|text| Verdict::parse(&text).ok_or(Failure::Internal("a kept verdict does not parse")))
        .transpose()
}

/// Keeps `verdict`, with the display hints `hints` of an accepted object.
/// The verdict and the hints are a function of the key, so a second writer
/// of the same key writes the same, and the first one stays. The table
/// refuses an accepted verdict without hints and a refused one with them.
pub(crate) async fn keep_verdict(
    pool: &PgPool,
    key: &VerdictKey,
    verdict: Verdict,
    hints: Option<&DisplayHints>,
) -> Result<(), Failure> {
    let size = |value: u32| {
        i32::try_from(value).map_err(|_| Failure::Internal("an image side beyond the database"))
    };
    let (width, height) = match hints {
        Some(hints) => (Some(size(hints.width)?), Some(size(hints.height)?)),
        None => (None, None),
    };
    let luminance = hints
        .map(|hints| {
            i16::try_from(hints.luminance)
                .map_err(|_| Failure::Internal("a luminance beyond the database"))
        })
        .transpose()?;
    sqlx::query(
        "INSERT INTO media.scanned_objects (content_id, size, media_type, scanner, verdict,
                                            width, height, blurhash, dominant_colour, luminance)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) ON CONFLICT DO NOTHING",
    )
    .bind(&key.id.to_bytes()[..])
    .bind(key.size)
    .bind(key.media_type)
    .bind(&key.scanner)
    .bind(verdict.as_str())
    .bind(width)
    .bind(height)
    .bind(hints.map(|hints| hints.blurhash.as_str()))
    .bind(hints.map(|hints| &hints.dominant_colour[..]))
    .bind(luminance)
    .execute(pool)
    .await?;
    Ok(())
}

/// Whether `entry` is an original the hub scans as a video or a file of sound.
fn is_video(entry: &ObjectEntry) -> bool {
    VIDEO_TYPES.contains(&entry.media_type()) && entry.role() == ObjectRole::Original
}

fn videos_of(manifest: &Manifest) -> Vec<(ContentId, MediaType)> {
    let videos = manifest.objects().iter().filter(|entry| is_video(entry));
    videos.map(|e| (e.id(), e.media_type())).collect()
}

/// Whether an object `manifest_id` lists has no accepted verdict, and so
/// no display hints. Locks nothing.
async fn lacks_hints(conn: &mut PgConnection, manifest_id: &ContentId) -> Result<bool, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM media.manifest_objects o
             WHERE o.manifest_id = $1 AND o.source IS NULL
               AND o.media_type NOT IN (16, 20) AND NOT EXISTS (
                 SELECT 1 FROM media.scanned_objects s
                 WHERE s.content_id = o.content_id AND s.size = o.size
                   AND s.media_type = o.media_type AND s.verdict = 'accepted'))",
    )
    .bind(&manifest_id.to_bytes()[..])
    .fetch_one(&mut *conn)
    .await?)
}

/// The delisted objects the manifests of `manifest_ids` list, as pairs of
/// manifest id and content id, for [`ws_core::ManifestRecords`]: its
/// callers serve the manifests without their derivations.
pub(crate) async fn delisted(
    conn: &mut PgConnection,
    manifest_ids: &[ContentId],
) -> Result<Vec<(ContentId, ContentId)>, Failure> {
    let ids: Vec<Vec<u8>> = manifest_ids
        .iter()
        .map(|id| id.to_bytes().to_vec())
        .collect();
    let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT DISTINCT o.manifest_id, o.content_id
         FROM media.manifest_objects o JOIN media.delisted d USING (content_id)
         WHERE o.manifest_id = ANY($1) AND o.source IS NULL",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    rows.iter()
        .map(|(manifest, object)| {
            Ok((
                text::content_id_from_db(manifest)?,
                text::content_id_from_db(object)?,
            ))
        })
        .collect()
}

/// Puts the content id of every object of the manifest that `content_id`, a
/// post or a story, names, also of those the hub derived for it, on the
/// hub's delist list, untold, on the caller's transaction, for
/// [`ws_core::MediaDelisting`]. An entry already on the list stays as it is.
/// Inserts in the order of the content ids, so two transactions that list a
/// shared object wait for each other in one order. Takes no other lock: the
/// content and the manifest's objects are read without one.
/// [`tell_provider`] lists what other manifests hold that the hub derived
/// from the same originals.
pub(crate) async fn list_media(
    conn: &mut PgConnection,
    users: &dyn ManifestUsers,
    content_id: &ContentId,
) -> Result<(), Failure> {
    let Some(manifest) = users.content_manifest(conn, content_id).await? else {
        return Ok(());
    };
    sqlx::query(
        "INSERT INTO media.delisted (content_id)
         SELECT DISTINCT content_id FROM media.manifest_objects WHERE manifest_id = $1
         ORDER BY content_id
         ON CONFLICT (content_id) DO NOTHING",
    )
    .bind(&manifest.to_bytes()[..])
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The delivery of a removal that delists media (section 16), and a part of
/// each renewal pass. Lists every object the hub ever derived from an
/// original that is on the delist list, whether or not a manifest names it,
/// puts what is new on the lists of the providers the hub does not run,
/// and tells the hosted provider of every content id on the list it was not
/// told of, with [`ws_storage::delist_content`], which stops serving the
/// object and lists its bytes for deletion, whatever its leases, and marks
/// each told once the provider's step committed. The bytes of one that a case
/// keeps ([`preserved`]) stay there, served to nobody. With no provider state in
/// the database the provider step does nothing and the entry stays untold,
/// for a provider that starts later.
///
/// The decision listed the media in its own transaction, and the list names
/// no account, so an account deletion before the delivery changes nothing
/// here. An object is recorded as derived before it is uploaded, and none is
/// once its original is on the list, so the delivery finds all of them but
/// one whose record commits in the same instant. That one the next pass
/// finds.
///
/// Also ends the jobs that make smaller versions of a delisted video
/// ([`renditions::drop_delisted`]).
///
/// It converges: a second delivery finds nothing untold, a failure at the
/// provider fails the delivery and its retry finds the entry untold.
pub(crate) async fn tell_provider(pool: &PgPool) -> Result<(), Failure> {
    renditions::drop_delisted(pool).await?;
    sqlx::query(
        "INSERT INTO media.delisted (content_id)
         SELECT DISTINCT o.content_id FROM media.delisted d
         JOIN media.derived_objects o ON o.source = d.content_id
         ORDER BY o.content_id
         ON CONFLICT (content_id) DO NOTHING",
    )
    .execute(pool)
    .await?;
    number_delisted(pool).await?;
    let untold: Vec<(Vec<u8>, bool)> = sqlx::query_as(
        "SELECT content_id, EXISTS (SELECT 1 FROM media.preserved p
                                    WHERE p.content_id = d.content_id)
         FROM media.delisted d WHERE NOT provider_told ORDER BY content_id",
    )
    .fetch_all(pool)
    .await?;
    for (object, keep) in &untold {
        let told = ws_storage::delist_content(pool, text::content_id_from_db(object)?, *keep)
            .await
            .map_err(provider)?;
        if told {
            // One that was released meanwhile stays untold, for the next pass.
            // The lock comes first: the update then reads what a release that
            // held the row committed.
            let mut tx = begin(pool).await?;
            sqlx::query("SELECT FROM media.delisted WHERE content_id = $1 FOR UPDATE")
                .bind(object)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "UPDATE media.delisted d SET provider_told = true WHERE content_id = $1
                 AND $2 = EXISTS (SELECT 1 FROM media.preserved p
                                  WHERE p.content_id = d.content_id)",
            )
            .bind(object)
            .bind(keep)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        }
    }
    Ok(())
}

/// The page of `provider`'s delist list that answers the cursor `after`,
/// signed with `key` (section 16.2). Refuses with `not_found` a provider
/// without a list, and a cursor that is neither 0 nor an entry's sequence
/// number, before it writes or signs anything.
///
/// Writes nothing and reads by index alone, whatever the length of the
/// lists: anyone may ask, as often as the rate limit allows.
pub(crate) async fn delist_page(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    key: &GrantKey,
    provider: ProviderId,
    after: u64,
) -> Result<Vec<u8>, Failure> {
    let unknown = || {
        Failure::refuse(
            Code::NotFound,
            "The hub keeps no list for this provider, or no entry with this number.",
        )
    };
    let id = &provider.as_bytes()[..];
    let cursor = i64::try_from(after).map_err(|_| unknown())?;
    let known: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM media.delist_feeds WHERE provider_id = $1)
            AND ($2 = 0 OR EXISTS (SELECT 1 FROM media.provider_objects
                                   WHERE provider_id = $1 AND delist_seq = $2))",
    )
    .bind(id)
    .bind(cursor)
    .fetch_one(pool)
    .await?;
    if !known {
        return Err(unknown());
    }
    // One entry more than a page holds says whether more follow.
    let mut rows: Vec<(i64, Vec<u8>)> = sqlx::query_as(
        "SELECT delist_seq, content_id FROM media.provider_objects
         WHERE provider_id = $1 AND delist_seq > $2 ORDER BY delist_seq LIMIT $3",
    )
    .bind(id)
    .bind(cursor)
    .bind(i64::try_from(MAX_DELIST_PAGE + 1).unwrap_or(i64::MAX))
    .fetch_all(pool)
    .await?;
    let more = rows.len() > MAX_DELIST_PAGE;
    rows.truncate(MAX_DELIST_PAGE);
    let next = rows
        .last()
        .map_or(Ok(after), |(seq, _)| text::u64_from_db(*seq))?;
    let objects = rows
        .iter()
        .map(|(_, object)| text::content_id_from_db(object))
        .collect::<Result<_, _>>()?;
    let mut conn = pool.acquire().await?;
    let now = directory.peek_hub_clock(&mut conn).await?;
    let page = DelistPage::new(provider, after, next, now, more, objects)
        .and_then(|page| page.sign(key.signing_key()))
        .map_err(|_| Failure::Internal("signing a delist page failed"))?;
    Ok(page.as_bytes().to_vec())
}

/// Gives every delisted object without a sequence number the next one of
/// its provider's list, under the lock of the provider's row in
/// `media.delist_feeds`, so that one transaction at a time does and its
/// numbers become visible before anyone gives higher ones.
///
/// The decision that delists does not give them: numbers follow what is
/// committed, so of two decisions that commit out of order, or a decision
/// that commits before a grant it did not see, the later one gets the later
/// number, and no page skips it.
async fn number_delisted(pool: &PgPool) -> Result<(), Failure> {
    let behind: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT DISTINCT provider_id FROM media.provider_objects
         JOIN media.delisted USING (content_id) WHERE delist_seq IS NULL",
    )
    .fetch_all(pool)
    .await?;
    for provider in &behind {
        let mut tx = begin(pool).await?;
        // Not `FOR UPDATE`, for which a grant's foreign key check would wait.
        sqlx::query("SELECT FROM media.delist_feeds WHERE provider_id = $1 FOR NO KEY UPDATE")
            .bind(provider)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "WITH due AS (
                 SELECT content_id, row_number() OVER (ORDER BY content_id) AS place
                 FROM media.provider_objects JOIN media.delisted USING (content_id)
                 WHERE provider_id = $1 AND delist_seq IS NULL)
             UPDATE media.provider_objects o
             SET delist_seq = due.place + (SELECT coalesce(max(delist_seq), 0)
                                           FROM media.provider_objects WHERE provider_id = $1)
             FROM due WHERE o.provider_id = $1 AND o.content_id = due.content_id",
        )
        .bind(provider)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
    Ok(())
}

/// The display hints of the originals of the manifests `manifest_ids` that
/// a scan accepted, for [`ws_core::ManifestRecords::image_hints`]. When
/// scanners of several versions accepted an object, the hints of the one
/// kept last. A delisted object has none: its blurhash and colour are
/// derived from bytes the hub no longer shows. Locks nothing.
pub(crate) async fn image_hints(
    conn: &mut PgConnection,
    manifest_ids: &[ContentId],
) -> Result<Vec<ObjectHints>, Failure> {
    let ids: Vec<Vec<u8>> = manifest_ids
        .iter()
        .map(|id| id.to_bytes().to_vec())
        .collect();
    let rows: Vec<HintRow> = sqlx::query_as(
        "SELECT DISTINCT ON (o.manifest_id, o.position)
                o.manifest_id, o.content_id, s.width, s.height, s.blurhash,
                s.dominant_colour, s.luminance
         FROM media.manifest_objects o
         JOIN media.scanned_objects s
           ON s.content_id = o.content_id AND s.size = o.size AND s.media_type = o.media_type
         WHERE o.manifest_id = ANY($1) AND o.role = $2 AND s.verdict = 'accepted'
           AND NOT EXISTS (SELECT 1 FROM media.delisted d WHERE d.content_id = o.content_id)
         ORDER BY o.manifest_id, o.position, s.kept DESC",
    )
    .bind(&ids)
    .bind(i16::from(ObjectRole::Original.code()))
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(
            |(manifest_id, content_id, width, height, blurhash, colour, luminance)| {
                let broken = || Failure::Internal("kept display hints do not parse");
                Ok(ObjectHints {
                    manifest_id: ContentId::from_bytes(&manifest_id).map_err(|_| broken())?,
                    content_id: ContentId::from_bytes(&content_id).map_err(|_| broken())?,
                    hints: ImageHints {
                        width: u32::try_from(width).map_err(|_| broken())?,
                        height: u32::try_from(height).map_err(|_| broken())?,
                        blurhash,
                        dominant_colour: <[u8; 3]>::try_from(colour).map_err(|_| broken())?,
                        luminance: u16::try_from(luminance).map_err(|_| broken())?,
                    },
                })
            },
        )
        .collect()
}

/// A lease the hub signed and delivered, to record.
struct LeaseRecord<'a> {
    envelope: &'a SignedLease,
    provider: ws_protocol::ProviderId,
    issued_at: UnixTime,
    retain_until: UnixTime,
    next_attempt_at: UnixTime,
}

/// When the renewal loop first tries to renew a lease that keeps its
/// objects until `retain_until`: [`RENEW_MARGIN_SECS`] before half the
/// term `term` remains.
pub(crate) fn next_attempt(retain_until: UnixTime, term: u64) -> UnixTime {
    UnixTime::from_secs(
        retain_until
            .as_secs()
            .saturating_sub(term / 2)
            .saturating_sub(RENEW_MARGIN_SECS),
    )
}

/// The backoff after `failures` failed or incomplete attempts, the first
/// counted as 1: [`RENEW_RETRY_MIN_SECS`], doubled for each further one,
/// at most [`RENEW_RETRY_MAX_SECS`].
pub(crate) fn backoff(failures: u32) -> u64 {
    let doublings = failures.saturating_sub(1).min(16);
    RENEW_RETRY_MIN_SECS
        .saturating_mul(1 << doublings)
        .min(RENEW_RETRY_MAX_SECS)
}

/// Inserts the manifest, its objects, its lease, the jobs for its photos and
/// the event.
async fn record(
    tx: &mut Transaction<'static, Postgres>,
    manifest: &Manifest,
    signed: &SignedManifest,
    received_at: UnixTime,
    lease: &LeaseRecord<'_>,
) -> Result<(), Failure> {
    let manifest_id = &signed.content_id();
    let id = &manifest_id.to_bytes()[..];
    let account = manifest.account();
    sqlx::query(
        "INSERT INTO media.manifests (manifest_id, account, signer_key_id, received_at,
                                      expires_at, envelope, ask_at)
         VALUES ($1, $2, $3, $4, $5, $6, $4 + $7)",
    )
    .bind(id)
    .bind(&account.as_bytes()[..])
    .bind(&signed.signer_key_id().as_bytes()[..])
    .bind(db_time(received_at)?)
    .bind(manifest.expires_at().map(db_time).transpose()?)
    .bind(signed.as_bytes())
    .bind(db_time(UnixTime::from_secs(unposted::UNPOSTED_SECS))?)
    .execute(&mut **tx)
    .await?;
    for (position, entry) in manifest.objects().iter().enumerate() {
        sqlx::query(
            "INSERT INTO media.manifest_objects (manifest_id, position, content_id, size,
                                             media_type, role)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(
            i32::try_from(position)
                .map_err(|_| Failure::Internal("a manifest with too many objects"))?,
        )
        .bind(&entry.id().to_bytes()[..])
        .bind(text::u64_to_db(entry.size())?)
        .bind(i32::from(entry.media_type().code()))
        .bind(i16::from(entry.role().code()))
        .execute(&mut **tx)
        .await?;
    }
    sqlx::query(
        "INSERT INTO media.leases (manifest_id, provider_id, issued_at, retain_until, renew,
                                   envelope, next_attempt_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(&lease.provider.as_bytes()[..])
    .bind(db_time(lease.issued_at)?)
    .bind(db_time(lease.retain_until)?)
    .bind(manifest.expires_at().is_none())
    .bind(lease.envelope.as_bytes())
    .bind(db_time(lease.next_attempt_at)?)
    .execute(&mut **tx)
    .await?;
    let event = ManifestRegistered {
        manifest_id: manifest_id.to_text(),
        account: text::hex(account.as_bytes()),
    };
    publish_event(tx, &event)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    if manifest.expires_at().is_none() {
        photos::queue(tx, manifest_id).await?;
    }
    let objects: Vec<ContentId> = manifest.objects().iter().map(ObjectEntry::id).collect();
    record_at_provider(tx, &lease.provider, &objects).await
}

// Deletion.

/// Deletes the manifest `manifest_id` of `account`. Returns whether this
/// call deleted it: `false` if it was deleted before.
///
/// # Errors
///
/// `manifest_not_found` if the hub never accepted the manifest id, or
/// accepted it for another account. The two answers are the same, so a
/// deletion tells nobody whether another account's manifest exists.
/// DELETE checks ownership before acquiring the manifest's advisory lock.
/// A foreign or unknown manifest ID returns `manifest_not_found` without
/// acquiring that lock. Under the lock the deletion reads the row again.
/// `manifest_in_use` if a post the hub published and did not delete names
/// the manifest, as `users` says under the lock. The lease then follows
/// whether the hub serves that post: it is kept while a removal withholds the
/// post, and renewed again after a reversal. A manifest that only a case needs
/// is deleted for everybody but moderators, and one that nobody needs any more
/// goes whole. `acting` is the request that asks, `None` for the hub itself.
pub(crate) async fn delete(
    state: &AppState,
    acting: Option<&Acting<'_>>,
    account: &AccountId,
    manifest_id: &ContentId,
    env: &Env,
) -> Result<bool, Failure> {
    let (pool, directory) = (state.pool(), crate::routes::directory(state)?);
    let accounts = crate::routes::standing(state)?;
    let users = state
        .manifest_users()
        .ok_or(Failure::Internal("the app has no manifest users"))?;
    let not_found = || {
        Failure::refuse(
            Code::ManifestNotFound,
            "No manifest of this account has this id.",
        )
    };
    let mut tx = begin(pool).await?;
    // Scoped to the caller's account, so a manifest of another account and
    // an unknown id take the same lookup path, before any lock. Only the
    // erasure of a deleted account removes rows, and a row's account never
    // changes, so a row this finds is still there under the locks below,
    // unless the account was deleted, which the standing lock refuses.
    if own_row(&mut tx, manifest_id, account).await?.is_none() {
        return Err(not_found());
    }
    lock_manifest(&mut tx, manifest_id).await?;
    // The deletion publishes an event that names the account, so it holds
    // the account's standing, shared, as every such write does.
    match acting {
        Some(acting) => acting.lock(&mut tx).await?,
        None => lock_standing(&mut tx, accounts, account).await?,
    }
    hook!(env, DeleteLocked);
    let Some(existing) = own_row(&mut tx, manifest_id, account).await? else {
        return Err(not_found());
    };
    // A post the hub serves keeps its media: the posts module publishes a
    // post under the manifest id's lock, shared, so with the lock held
    // here every such post has committed, and none comes after.
    let needed = users.manifest_use(&mut tx, manifest_id).await?;
    let id = &manifest_id.to_bytes()[..];
    if needed.is_served() || needed == ManifestUse::Withheld {
        // A kept lease promises nothing any more, so the next renewal
        // delivers one, however soon it comes.
        sqlx::query(
            "UPDATE media.leases SET kept = $2, renew = NOT $2, next_attempt_at = 0,
                 retain_until = issued_at + 1
             WHERE manifest_id = $1 AND kept <> $2",
        )
        .bind(id)
        .bind(needed == ManifestUse::Withheld)
        .execute(&mut *tx)
        .await?;
        let now = directory.peek_hub_clock(&mut tx).await?;
        renditions::drop_unneeded(&mut tx, id, now).await?;
        tx.commit().await?;
        return Err(Failure::refuse(
            Code::ManifestInUse,
            "A post names this manifest. Delete the post first.",
        ));
    }
    let now = directory.hub_clock(&mut tx).await?;
    let kept = needed == ManifestUse::Kept;
    sqlx::query(
        "UPDATE media.manifests
         SET envelope = NULL, deleted_at = coalesce(deleted_at, $2),
             kept_envelope = CASE WHEN $3 THEN coalesce(envelope, kept_envelope) END
         WHERE manifest_id = $1",
    )
    .bind(id)
    .bind(db_time(now)?)
    .bind(kept)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE media.leases SET renew = false, kept = $2 WHERE manifest_id = $1")
        .bind(id)
        .bind(kept)
        .execute(&mut *tx)
        .await?;
    sqlx::query(previews::END_WAITING)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    renditions::drop_unneeded(&mut tx, id, now).await?;
    // A moderator plays what a case is about from its derivation.
    sqlx::query(
        "UPDATE media.manifest_objects SET derivation = NULL
         WHERE manifest_id = $1 AND derivation IS NOT NULL AND NOT $2",
    )
    .bind(id)
    .bind(kept)
    .execute(&mut *tx)
    .await?;
    if existing.envelope.is_none() {
        tx.commit().await?;
        return Ok(false);
    }
    let event = ManifestDeleted {
        manifest_id: manifest_id.to_text(),
        account: text::hex(account.as_bytes()),
    };
    publish_event(&mut tx, &event)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    hook!(env, DeleteRecorded);
    tx.commit().await?;
    Ok(true)
}

/// Ends the holds of the account of `manifest_id`, which it deleted or which
/// moderators alone still need, on the manifest's objects at the hosted
/// provider, each in a transaction of its own. A manifest at a node, which has
/// a delist list, keeps none of them. An object that a manifest of the account under renewal names too is
/// left alone, and one that only a story of the account names is kept until
/// that story's lease ends. A repeated call changes nothing more. With no
/// provider state in the database there is nothing to end.
pub(crate) async fn end_holds(pool: &PgPool, manifest_id: &ContentId) -> Result<(), Failure> {
    let objects: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT DISTINCT m.account, o.content_id
         FROM media.manifests m JOIN media.manifest_objects o USING (manifest_id)
         JOIN media.leases l USING (manifest_id)
         WHERE m.manifest_id = $1 AND (m.envelope IS NULL OR l.kept)
         ORDER BY o.content_id",
    )
    .bind(&manifest_id.to_bytes()[..])
    .fetch_all(pool)
    .await?;
    if objects.is_empty() || !ws_storage::has_state(pool).await.map_err(provider)? {
        return Ok(());
    }
    for (owner, object) in &objects {
        let account = text::account_from_db(owner)?;
        end_hold(pool, account, text::content_id_from_db(object)?).await?;
    }
    Ok(())
}

/// Whether a manifest of `account` under renewal at the hosted provider names
/// one of `objects`, and until when any manifest of it there keeps one. Takes
/// the lock of the account's holds first, for the rest of the transaction.
async fn leased_here(
    conn: &mut PgConnection,
    account: &AccountId,
    objects: &[ContentId],
) -> Result<(bool, Option<UnixTime>), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(HOLD_LOCK_CLASS)
        .bind(account_lock_key(account))
        .execute(&mut *conn)
        .await?;
    let (renewed, until): (bool, Option<i64>) = sqlx::query_as(
            "SELECT coalesce(bool_or(l.renew), false), max(l.retain_until)
             FROM media.manifest_objects o
             JOIN media.manifests m USING (manifest_id) JOIN media.leases l USING (manifest_id)
             WHERE o.content_id = ANY($1) AND m.account = $2 AND m.envelope IS NOT NULL AND NOT l.kept
               AND NOT EXISTS (SELECT 1 FROM media.delist_feeds f WHERE f.provider_id = l.provider_id)",
        )
        .bind(derivation::db_ids(objects))
        .bind(&account.as_bytes()[..])
        .fetch_one(conn)
        .await?;
    Ok((renewed, until.map(time).transpose()?))
}

/// Ends the hold of `account` on `object` at the hosted provider, as
/// [`end_holds`] says.
async fn end_hold(pool: &PgPool, account: AccountId, object: ContentId) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let (renewed, until) = leased_here(&mut tx, &account, &[object]).await?;
    if !renewed {
        ws_storage::limit_hold(&mut tx, account, object, until)
            .await
            .map_err(provider)?;
    }
    tx.commit().await?;
    Ok(())
}

/// How long the hosted provider keeps what the hub made of an upload for a
/// node, unless a post at the hosted provider needs it.
#[derive(Clone, Copy)]
pub(crate) enum Made {
    /// No longer than the upload.
    Late,
    /// No longer: it is at the node, or nobody will send it any more.
    Over,
}

/// Ends the hold of `account` on `object`, which the hub made of `source`, as
/// `made` says. A manifest at the hosted provider that is renewed and names
/// either keeps it, also what a player still reads after a new derivation.
pub(crate) async fn end_made(
    pool: &PgPool,
    account: AccountId,
    source: ContentId,
    object: ContentId,
    made: Made,
) -> Result<(), Failure> {
    if !ws_storage::has_state(pool).await.map_err(provider)? {
        return Ok(());
    }
    let mut tx = begin(pool).await?;
    let (renewed, leased) = leased_here(&mut tx, &account, &[source, object]).await?;
    if !renewed {
        let upload = match made {
            Made::Late => ws_storage::hold_end(&mut tx, account, source).await,
            Made::Over => Ok(None),
        };
        let until = leased.max(upload.map_err(provider)?);
        ws_storage::limit_hold(&mut tx, account, object, until)
            .await
            .map_err(provider)?;
    }
    tx.commit().await?;
    Ok(())
}

/// Ends the holds of `account` on all that the hub made of `source` for a node.
pub(crate) async fn end_all_made(
    pool: &PgPool,
    account: AccountId,
    source: ContentId,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let (renewed, _) = leased_here(&mut tx, &account, &[source]).await?;
    tx.commit().await?;
    if renewed {
        // [`end_made`] would keep each of them.
        return Ok(());
    }
    let made: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT content_id FROM media.derived_objects WHERE source = $1")
            .bind(&source.to_bytes()[..])
            .fetch_all(pool)
            .await?;
    for object in &made {
        let object = text::content_id_from_db(object)?;
        end_made(pool, account, source, object, Made::Over).await?;
    }
    Ok(())
}

/// Ends the holds of `account` on the videos and files of sound it uploaded,
/// or on `only` this one, and on what the hub made of them, and gives up their
/// scans. What a manifest of the account under renewal at the hosted provider
/// names stays, as in [`end_holds`]. For a person who gives up a post or their
/// node: the hub keeps such an upload for the node alone.
///
/// A scan under way can store one more piece before it notices. That goes with
/// its upload hold.
pub(crate) async fn end_uploads(
    pool: &PgPool,
    account: &AccountId,
    only: Option<&ContentId>,
) -> Result<(), Failure> {
    let owner = &account.as_bytes()[..];
    let only = only.map(|id| id.to_bytes().to_vec());
    sqlx::query(
        "DELETE FROM media.video_scans
         WHERE account = $1 AND ($2::bytea IS NULL OR content_id = $2)",
    )
    .bind(owner)
    .bind(&only)
    .execute(pool)
    .await?;
    if !ws_storage::has_state(pool).await.map_err(provider)? {
        return Ok(());
    }
    let held = ws_storage::held_by(pool, *account).await;
    let (held, types): (Vec<_>, Vec<_>) = held.map_err(provider)?.into_iter().unzip();
    let recordings: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT id FROM UNNEST($1::bytea[], $2::integer[]) AS held (id, media_type)
         WHERE EXISTS (SELECT 1 FROM media.derived_objects d
                       WHERE d.content_id = id AND ($3::bytea IS NULL OR d.source = $3))
            OR ($3 IS NULL OR id = $3) AND media_type = ANY($4)",
    )
    .bind(derivation::db_ids(&held))
    .bind(types)
    .bind(&only)
    .bind(VIDEO_TYPES.map(|kind| i32::from(kind.code())))
    .fetch_all(pool)
    .await?;
    for object in &recordings {
        end_hold(pool, *account, text::content_id_from_db(object)?).await?;
    }
    Ok(())
}

fn provider(error: ws_storage::StorageError) -> Failure {
    match error {
        ws_storage::StorageError::Database(error) => Failure::Database(error),
        other => Failure::Storage(other.to_string()),
    }
}

// Reading.

/// One object of a served manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServedObject {
    pub(crate) content_id: ContentId,
    pub(crate) size: u64,
    pub(crate) media_type: u16,
    pub(crate) role: u8,
    pub(crate) provider_id: ws_protocol::ProviderId,
    /// The latest recorded acknowledgement reported the object absent.
    pub(crate) lost: bool,
    /// The latest recorded acknowledgement reported the object present,
    /// and the hub clock has reached the greatest acknowledged retention
    /// deadline recorded for the manifest. The provider may have removed
    /// it.
    pub(crate) unconfirmed: bool,
    /// The hub delisted the object (section 16).
    pub(crate) delisted: bool,
}

impl ServedObject {
    /// Whether a read names the provider as a location: only while the
    /// latest recorded acknowledgement reported the object present and the
    /// hub clock is before the greatest acknowledged retention deadline.
    pub(crate) fn available(&self) -> bool {
        !self.lost && !self.unconfirmed && !self.delisted
    }
}

/// A row of `media.manifest_objects` of an object the manifest lists:
/// content id, size, media type, role, when the object was found lost,
/// whether the hub delisted it, and the derivation of an original.
type ObjectRow = (Vec<u8>, i64, i32, i16, Option<i64>, bool, Option<Vec<u8>>);

/// A manifest the hub serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Served {
    pub(crate) account: AccountId,
    pub(crate) envelope: Vec<u8>,
    pub(crate) received_at: UnixTime,
    pub(crate) expires_at: Option<UnixTime>,
    pub(crate) objects: Vec<ServedObject>,
    /// One for each original the hub derived objects from.
    pub(crate) derivations: Vec<ServedDerivation>,
}

/// The manifest `manifest_id` of `account`, if the hub serves it: the
/// account registered it, it is not deleted, its signing key was not
/// revoked at or before its receipt time, and, for a story, the hub clock
/// is before its expiry time ([`ManifestReceipt::is_live`]). The first
/// lookup is scoped to `account`, so a manifest of another account and an
/// unknown id take the same path.
///
/// The read runs in one read-only snapshot and peeks at the hub clock. An
/// answer that a story has expired, or that an object is unconfirmed,
/// acts on that reading, so the reading is stored before the answer, in a
/// transaction of its own: a system clock that goes back afterwards never
/// makes the story readable again or restores the location.
pub(crate) async fn read(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    manifest_id: &ContentId,
    account: &AccountId,
) -> Result<Option<Served>, Failure> {
    let mut tx = begin_read(pool).await?;
    let Some(found) = own_row(&mut tx, manifest_id, account).await? else {
        return Ok(None);
    };
    let Some(envelope) = found.envelope.clone() else {
        return Ok(None);
    };
    let Some(standing) = standing(&mut tx, directory, found.signer).await? else {
        return Ok(None);
    };
    let now = directory.peek_hub_clock(&mut tx).await?;
    if !found.receipt().is_live(standing.revoked_at, now) {
        tx.commit().await?;
        if found.expires_at.is_some_and(|expires| now >= expires) {
            persist_clock(pool, directory, now).await?;
        }
        return Ok(None);
    }
    let rows = own_objects(&mut tx, manifest_id).await?;
    let mut derivations = derivation::served(&mut tx, manifest_id, &rows).await?;
    let (provider_id, retain_until) = lease_of(&mut tx, manifest_id).await?;
    tx.commit().await?;
    // The provider keeps the objects until the acknowledged retain until
    // plus its clock skew. Without the skew the hub stops naming the
    // location first. An answer that withholds a location for that reason
    // acted on the reading, so the reading is stored first: a system clock
    // that goes back afterwards never restores the location.
    let unconfirmed = now >= retain_until;
    if unconfirmed && (!derivations.is_empty() || rows.iter().any(|row| row.4.is_none())) {
        persist_clock(pool, directory, now).await?;
    }
    for derivation in &mut derivations {
        derivation.provider_id = (!unconfirmed).then_some(provider_id);
    }
    let objects = rows
        .into_iter()
        .map(
            |(content_id, size, media_type, role, lost_at, delisted, _)| {
                Ok(ServedObject {
                    content_id: text::content_id_from_db(&content_id)?,
                    size: text::u64_from_db(size)?,
                    media_type: u16::try_from(media_type)
                        .map_err(|_| Failure::Internal("a media type out of range"))?,
                    role: u8::try_from(role)
                        .map_err(|_| Failure::Internal("a role out of range"))?,
                    provider_id,
                    lost: lost_at.is_some(),
                    unconfirmed: lost_at.is_none() && unconfirmed,
                    delisted,
                })
            },
        )
        .collect::<Result<Vec<_>, Failure>>()?;
    Ok(Some(Served {
        account: found.account,
        envelope,
        received_at: found.received_at,
        expires_at: found.expires_at,
        objects,
        derivations,
    }))
}

/// The objects the manifest `manifest_id` lists, in its order.
async fn own_objects(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
) -> Result<Vec<ObjectRow>, Failure> {
    Ok(sqlx::query_as(
        "SELECT o.content_id, o.size, o.media_type, o.role, o.lost_at,
                EXISTS (SELECT 1 FROM media.delisted d WHERE d.content_id = o.content_id),
                o.derivation
         FROM media.manifest_objects o
         WHERE o.manifest_id = $1 AND o.source IS NULL ORDER BY o.position",
    )
    .bind(&manifest_id.to_bytes()[..])
    .fetch_all(conn)
    .await?)
}

/// The provider that holds the objects of `manifest_id`, and until when.
async fn lease_of(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
) -> Result<(ws_protocol::ProviderId, UnixTime), Failure> {
    let lease: Option<(Vec<u8>, i64)> =
        sqlx::query_as("SELECT provider_id, retain_until FROM media.leases WHERE manifest_id = $1")
            .bind(&manifest_id.to_bytes()[..])
            .fetch_optional(conn)
            .await?;
    let (provider, retain_until) = lease.ok_or(Failure::Internal("a manifest without a lease"))?;
    Ok((text::provider_from_db(&provider)?, time(retain_until)?))
}

/// For [`ws_core::ManifestRecords::derivations`]. The locations end as those
/// of [`read`] do.
pub(crate) async fn derivations(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    manifest_id: &ContentId,
) -> Result<Vec<ServedDerivation>, Failure> {
    let mut tx = begin_read(pool).await?;
    let mut rows = own_objects(&mut tx, manifest_id).await?;
    // Those of a photo are for lists, see [`photos::served`].
    rows.retain(|(_, _, media_type, ..)| {
        ![MediaType::Jpeg, MediaType::Avif]
            .map(|one| i32::from(one.code()))
            .contains(media_type)
    });
    let mut derivations = derivation::served(&mut tx, manifest_id, &rows).await?;
    if derivations.is_empty() {
        return Ok(derivations);
    }
    let (provider_id, retain_until) = lease_of(&mut tx, manifest_id).await?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    tx.commit().await?;
    if now >= retain_until {
        persist_clock(pool, directory, now).await?;
        return Ok(derivations);
    }
    for derivation in &mut derivations {
        derivation.provider_id = Some(provider_id);
    }
    Ok(derivations)
}

// Renewal.

/// What one call of [`renew_leases`](crate::renew_leases) did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenewReport {
    /// Leases renewed, with every object present.
    pub renewed: u32,
    /// Leases renewed whose acknowledgement reported objects absent. The
    /// hub marks those objects lost, names no location for them, and tries
    /// again after a backoff, so a renewal after the creator uploaded them
    /// again finds them present.
    pub incomplete: u32,
    /// Leases not renewed because a lease of the current term would not
    /// extend them, such as after the operator lowered the term, and none
    /// of whose objects is lost. Each gets its next attempt from its
    /// stored retain until.
    pub deferred: u32,
    /// Manifests that are no longer live, whose leases the hub stopped
    /// renewing.
    pub stopped: u32,
    /// Leases that failed to renew this time. Each is tried again after a
    /// backoff.
    pub failed: u32,
    /// Manifests deleted because nobody published with them in seven days.
    pub unposted: u32,
    /// Rows of expired grants removed.
    pub grants_reclaimed: u64,
}

/// Which leases a renewal pass takes.
#[derive(Clone, Copy)]
pub(crate) enum Due<'a> {
    /// Those whose next attempt has come by the hub clock.
    ByClock,
    /// Those that a reversal gives back and that no pass tried since.
    /// [`delete`] alone sets their next attempt to 0, in the transaction in
    /// which it finds that the hub serves the content again. Each attempt
    /// asks again, so that a later removal counts before its event arrives.
    ByReversal(&'a dyn ManifestUsers),
}

impl Due<'_> {
    /// [`Due::ByReversal`] with the manifest users of `state`.
    pub(crate) fn by_reversal(state: &AppState) -> Result<Due<'_>, Failure> {
        let users = state
            .manifest_users()
            .ok_or(Failure::Internal("the app has no manifest users"))?;
        Ok(Due::ByReversal(users))
    }

    /// The latest next attempt of such a lease, as the database has it.
    pub(crate) async fn until(
        self,
        pool: &PgPool,
        directory: &dyn KeyDirectory,
    ) -> Result<i64, Failure> {
        match self {
            Self::ByClock => {
                let mut conn = pool.acquire().await?;
                db_time(directory.peek_hub_clock(&mut conn).await?)
            }
            Self::ByReversal(_) => Ok(0),
        }
    }
}

/// Renews every lease at `node`, or at the hosted provider without one, of a
/// live manifest that is due as `due` says, earliest first,
/// in pages of `batch`. A lease that fails or
/// comes back incomplete gets its next attempt a backoff later, apart from
/// its retain until, and the pass moves on past it, so failing leases
/// never hold back the others. Only a node that does not answer ends its
/// pass. Stops renewing the leases of manifests that are no longer live.
///
/// # Errors
///
/// A [`Failure`] if the database fails while it reads a page. A failure
/// of one lease counts in [`RenewReport::failed`] and the others go on.
pub(crate) async fn renew_due(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hosted: &HostedMedia,
    node: Option<&Node>,
    due: Due<'_>,
    batch: i64,
    env: &Env,
) -> Result<RenewReport, Failure> {
    let provider = node.map_or_else(|| hosted.provider_id(), |node| node.provider);
    let until = due.until(pool, directory).await?;
    let mut report = RenewReport::default();
    // Keyset paging: each page starts after the last row of the one
    // before, so the pass ends even if a row did not move.
    let mut after: (i64, Vec<u8>) = (-1, Vec::new());
    loop {
        let page: Vec<(i64, Vec<u8>)> = sqlx::query_as(
            "SELECT next_attempt_at, manifest_id FROM media.leases
             WHERE renew AND next_attempt_at <= $1 AND (next_attempt_at, manifest_id) > ($2, $3)
               AND provider_id = $5
             ORDER BY next_attempt_at, manifest_id LIMIT $4",
        )
        .bind(until)
        .bind(after.0)
        .bind(&after.1)
        .bind(batch)
        .bind(&provider.as_bytes()[..])
        .fetch_all(pool)
        .await?;
        let full = i64::try_from(page.len()).unwrap_or(i64::MAX) >= batch;
        for (at, id) in page {
            let manifest_id = text::content_id_from_db(&id)?;
            let mut attempt = None;
            let renewal = renew_one(
                pool,
                directory,
                (hosted, node),
                due,
                &manifest_id,
                &mut attempt,
                env,
            );
            match renewal.await {
                Ok(Renewal::Renewed) => report.renewed += 1,
                Ok(Renewal::Incomplete) => report.incomplete += 1,
                Ok(Renewal::Deferred) => report.deferred += 1,
                Ok(Renewal::Stopped) => report.stopped += 1,
                Ok(Renewal::Failed) => report.failed += 1,
                Ok(Renewal::Silent) => {
                    report.failed += 1;
                    return Ok(report);
                }
                Ok(Renewal::NotDue) => {}
                Err(failure) => {
                    warn!(manifest_id = %manifest_id, ?failure, "media: renewing a lease failed");
                    report.failed += 1;
                    // The attempt ended without recording its outcome.
                    // Note the failure only if it read the lease, and only
                    // if no other attempt recorded an outcome since.
                    if let Some(seen) = attempt
                        && let Err(failure) =
                            record_failure(pool, directory, &manifest_id, seen).await
                    {
                        warn!(
                            manifest_id = %manifest_id,
                            ?failure,
                            "media: recording a failed renewal failed"
                        );
                    }
                }
            }
            after = (at, id);
        }
        if !full {
            return Ok(report);
        }
    }
}

/// How long after the expiry time of a story's manifest `clock` finds its
/// objects still waiting for the end of the story, which comes at most a day
/// later, and for the worker to handle it.
const STORY_RELEASE_SECS: u64 = 2 * 86_400;

/// The latest expiry time of a story that the stories module released by
/// `clock`, for `still_needed!`.
fn released_before(clock: UnixTime) -> i64 {
    i64::try_from(clock.as_secs().saturating_sub(STORY_RELEASE_SECS)).unwrap_or(i64::MAX)
}

/// Those of `ids` that a manifest names whose lease at `provider` the hub
/// renews or keeps for moderators, for the hosted provider, which deletes no
/// such object, however late the renewal comes ([`ws_storage::PgStateStore::renewed_by`]). The
/// deletion of a manifest, the erasure of its account and a renewal that
/// finds it no longer live end that. The objects of a story it names until
/// the stories module released the manifest after the story's end, and at
/// most [`STORY_RELEASE_SECS`], so that the bytes a case needs outlast the
/// time between the two. The same for what moderators can play of a video at
/// a storage node. Also the previews the hub keeps ([`previews`]), what
/// a removal keeps ([`preserved`]), the pictures of pages ([`pictures`]) and
/// the attachments whose leases it renews ([`attachments`]). A plain read on
/// `conn`, the provider's own connection.
pub fn renewed_objects<'c>(
    conn: &'c mut PgConnection,
    provider: ProviderId,
    clock: UnixTime,
    ids: &'c [ContentId],
) -> ws_storage::RenewedFuture<'c> {
    Box::pin(async move {
        let keys: Vec<Vec<u8>> = ids.iter().map(|id| id.to_bytes().to_vec()).collect();
        let renewed: Vec<Vec<u8>> = sqlx::query_scalar(concat!(
            "SELECT o.content_id FROM media.manifest_objects o
             JOIN media.leases l USING (manifest_id) JOIN media.manifests m USING (manifest_id)
             WHERE (l.provider_id = $2 OR o.for_moderators) AND o.content_id = ANY($1) AND ",
            still_needed!(),
            " UNION SELECT content_id FROM media.previews WHERE content_id = ANY($1)
              UNION SELECT content_id FROM media.preserved WHERE content_id = ANY($1)
              UNION SELECT content_id FROM media.pictures WHERE kept AND content_id = ANY($1)
              UNION SELECT content_id FROM media.attachments
              WHERE content_id = ANY($1) AND ended_at IS NULL"
        ))
        .bind(&keys)
        .bind(&provider.as_bytes()[..])
        .bind(released_before(clock))
        .fetch_all(conn)
        .await?;
        Ok(ids
            .iter()
            .zip(&keys)
            .filter(|(_, key)| renewed.contains(key))
            .map(|(id, _)| *id)
            .collect())
    })
}

/// Gives the lease of `manifest_id` its next attempt a backoff after the
/// hub clock, and counts the failure, if the lease's attempt counter is
/// still `seen`: no other attempt recorded an outcome since the failed one
/// read it.
pub(crate) async fn record_failure(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    manifest_id: &ContentId,
    seen: i64,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    lock_manifest(&mut tx, manifest_id).await?;
    let failures: Option<i32> = sqlx::query_scalar(
        "SELECT failures FROM media.leases WHERE manifest_id = $1 AND renew AND attempt = $2",
    )
    .bind(&manifest_id.to_bytes()[..])
    .bind(seen)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(failures) = failures else {
        return Ok(());
    };
    let now = directory.hub_clock(&mut tx).await?;
    write_failure(&mut tx, manifest_id, failures, now, false).await?;
    tx.commit().await?;
    Ok(())
}

/// Counts one more failed or incomplete attempt on the lease of
/// `manifest_id`, moves its next attempt a backoff after `now`, and counts
/// the attempt. With `refused` it notes that the node refuses the account. The
/// caller holds the manifest's exclusive lock and the hub clock lock.
async fn write_failure(
    tx: &mut Transaction<'static, Postgres>,
    manifest_id: &ContentId,
    failures: i32,
    now: UnixTime,
    refused: bool,
) -> Result<(), Failure> {
    let failures = u32::try_from(failures).unwrap_or(0).saturating_add(1);
    sqlx::query(
        "UPDATE media.leases SET failures = $2, next_attempt_at = $3, attempt = attempt + 1,
             refused = refused OR $4
         WHERE manifest_id = $1",
    )
    .bind(&manifest_id.to_bytes()[..])
    .bind(i32::try_from(failures).unwrap_or(i32::MAX))
    .bind(db_time(now.saturating_add(backoff(failures)))?)
    .bind(refused)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// What [`renew_one`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Renewal {
    Renewed,
    Incomplete,
    Deferred,
    Stopped,
    /// The delivery failed, and the attempt recorded the failure.
    Failed,
    /// The same, because the node did not answer.
    Silent,
    NotDue,
}

/// One renewal attempt, under the manifest's exclusive lock from start to
/// commit, so attempts for one manifest never overlap. Sets `attempt` to
/// the lease's attempt counter once it has read it.
///
/// A node answers over the network, so an attempt at a node commits before it
/// asks. Then it takes the lock again, and records what the node answered only
/// if nothing changed the lease meanwhile: neither another attempt nor a
/// deletion, after which the node keeps the objects until that one lease ends.
async fn renew_one(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    (hosted, node): (&HostedMedia, Option<&Node>),
    due: Due<'_>,
    manifest_id: &ContentId,
    attempt: &mut Option<i64>,
    env: &Env,
) -> Result<Renewal, Failure> {
    let mut tx = begin(pool).await?;
    lock_manifest(&mut tx, manifest_id).await?;
    hook!(env, RenewLocked);
    let id = &manifest_id.to_bytes()[..];
    let lease: Option<(bool, i64, i32, i64, i64)> = sqlx::query_as(
        "SELECT renew, next_attempt_at, failures, retain_until, attempt
         FROM media.leases WHERE manifest_id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((true, next_attempt_at, failures, retain_until, seen)) = lease else {
        return Ok(Renewal::NotDue);
    };
    if let Due::ByReversal(users) = due
        && !users.manifest_use(&mut tx, manifest_id).await?.is_served()
    {
        return Ok(Renewal::NotDue);
    }
    *attempt = Some(seen);
    let retain_until = time(retain_until)?;
    let found = row(&mut tx, manifest_id)
        .await?
        .ok_or(Failure::Internal("a lease without a manifest"))?;
    lock_holds_shared(&mut tx, &found.account).await?;
    let standing = standing(&mut tx, directory, found.signer).await?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    let live = standing.is_some_and(|record| found.receipt().is_live(record.revoked_at, now));
    if !live {
        // The clock lock comes before the lease row, as on every branch.
        let _ = directory.hub_clock_at_least(&mut tx, now).await?;
        sqlx::query(
            "UPDATE media.leases SET renew = false, attempt = attempt + 1 WHERE manifest_id = $1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(Renewal::Stopped);
    }
    if time(next_attempt_at)? > now {
        return Ok(Renewal::NotDue);
    }
    let term = hosted.limits.lease_term_secs;
    let new_until = now.saturating_add(term);
    // The lease of a story, due only once a reversal ended its withholding.
    let new_until = found.expires_at.map_or(new_until, |at| at.min(new_until));
    let lost: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM media.manifest_objects WHERE manifest_id = $1 AND lost_at IS NOT NULL
         LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if new_until <= retain_until && lost.is_none() {
        // A lease of the current term would not extend the stored one,
        // such as after the operator lowered the term, and no object
        // waits for a presence recheck. Deliver nothing, and try again
        // once half the current term remains of it. A lease with lost
        // objects is delivered anyway, on its backoff, to learn whether
        // they are present again; it extends nothing.
        let _ = directory.hub_clock_at_least(&mut tx, now).await?;
        sqlx::query(
            "UPDATE media.leases SET next_attempt_at = $2, attempt = attempt + 1
             WHERE manifest_id = $1",
        )
        .bind(id)
        .bind(db_time(next_attempt(retain_until, term))?)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(Renewal::Deferred);
    }
    let objects: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT content_id FROM media.manifest_objects WHERE manifest_id = $1
         GROUP BY content_id ORDER BY min(position)",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let objects = objects
        .iter()
        .map(|bytes| text::content_id_from_db(bytes))
        .collect::<Result<Vec<_>, _>>()?;
    // A manifest with derivations can have more objects than one lease may
    // list. If a later lease fails, the hub records none of them, and the
    // next attempt raises the same holds again.
    let mut absent = Vec::new();
    let mut first = None;
    let mut delivered = Ok(());
    let held = match node {
        None => Some(tx),
        Some(_) => {
            tx.commit().await?;
            None
        }
    };
    let provider = node.map_or_else(|| hosted.provider_id(), |node| node.provider);
    for part in objects.chunks(MAX_LEASE_OBJECTS) {
        let terms = (provider, now, new_until);
        let lease = sign_lease(hosted, &found.account, manifest_id, terms, part)?;
        let answer = match node {
            None => deliver(hosted, &lease, now, Apply::Always).await,
            Some(node) => node.deliver(&hosted.grant_key, &lease, now).await,
        };
        match answer {
            Ok(more) => absent.extend(more),
            Err(failure) => {
                delivered = Err(failure);
                break;
            }
        }
        first.get_or_insert(lease);
    }
    hook!(env, RenewDelivered);
    let mut tx = match held {
        Some(tx) => tx,
        None => {
            let mut tx = begin(pool).await?;
            lock_manifest(&mut tx, manifest_id).await?;
            let unchanged: Option<i32> = sqlx::query_scalar(
                "SELECT 1 FROM media.leases WHERE manifest_id = $1 AND renew AND attempt = $2",
            )
            .bind(id)
            .bind(seen)
            .fetch_optional(&mut *tx)
            .await?;
            if unchanged.is_none() {
                return Ok(Renewal::NotDue);
            }
            tx
        }
    };
    let _ = directory.hub_clock_at_least(&mut tx, now).await?;
    let lease = match delivered {
        Ok(()) => first.ok_or(Failure::Internal("a manifest without objects"))?,
        Err(Failure::Refused {
            code: Code::AccountDeleted,
            ..
        }) => {
            // The hosted provider ended the account: the hub deleted it,
            // and the erasure removes this lease. Stop renewing it, as for
            // an account whose keys are gone, without a failure to retry
            // and without marking an object lost.
            sqlx::query(
                "UPDATE media.leases SET renew = false, attempt = attempt + 1 \
                 WHERE manifest_id = $1",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(Renewal::Stopped);
        }
        Err(failure) => {
            // The attempt records its own failure before it releases the
            // manifest's lock, so the next attempt sees it.
            warn!(manifest_id = %manifest_id, ?failure, "media: renewing a lease failed");
            let code = match failure {
                Failure::Refused { code, .. } => Some(code),
                _ => None,
            };
            let refused = code == Some(Code::NodeRefused);
            write_failure(&mut tx, manifest_id, failures, now, refused).await?;
            tx.commit().await?;
            return Ok(match code {
                Some(Code::NodeUnreachable) => Renewal::Silent,
                _ => Renewal::Failed,
            });
        }
    };
    // The provider applied the lease to every listed content id. On
    // commit, the hub keeps the greater of the stored deadline and the
    // newly acknowledged deadline, including when some objects were
    // reported absent. An incomplete renewal tries again after a backoff
    // instead of half a term later, and its lost objects lose their
    // location until a renewal finds them present again.
    let effective = retain_until.max(new_until);
    let (next, failures) = if absent.is_empty() {
        // A complete renewal schedules its next attempt from the effective acknowledged retain-until.
        (next_attempt(effective, term), 0)
    } else {
        let failures = u32::try_from(failures).unwrap_or(0).saturating_add(1);
        (now.saturating_add(backoff(failures)), failures)
    };
    sqlx::query(
        "UPDATE media.leases
         SET issued_at = CASE WHEN retain_until <= $3 THEN $2 ELSE issued_at END,
             envelope = CASE WHEN retain_until <= $3 THEN $4 ELSE envelope END,
             retain_until = GREATEST(retain_until, $3),
             next_attempt_at = $5, failures = $6, attempt = attempt + 1, renew = $7,
             refused = false
         WHERE manifest_id = $1",
    )
    .bind(id)
    .bind(db_time(now)?)
    .bind(db_time(new_until)?)
    .bind(lease.as_bytes())
    .bind(db_time(next)?)
    .bind(i32::try_from(failures).unwrap_or(i32::MAX))
    .bind(found.expires_at.is_none() || !absent.is_empty())
    .execute(&mut *tx)
    .await?;
    let lost: Vec<Vec<u8>> = absent.iter().map(|id| id.to_bytes().to_vec()).collect();
    sqlx::query(
        "UPDATE media.manifest_objects
         SET lost_at = CASE WHEN content_id = ANY($2) THEN COALESCE(lost_at, $3) END
         WHERE manifest_id = $1",
    )
    .bind(id)
    .bind(&lost)
    .bind(db_time(now)?)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if absent.is_empty() {
        Ok(Renewal::Renewed)
    } else {
        if node.is_none() {
            error!(
                manifest_id = %manifest_id,
                absent = absent.len(),
                "media: the hosted provider lost objects of a live manifest"
            );
        }
        Ok(Renewal::Incomplete)
    }
}

// Account erasure.

/// The handler of `identity.account_deleted`: removes every row of the
/// module that names `account` or its keys, and ends the account's holds
/// at the hosted provider. See "Account deletion" in the module docs.
///
/// 1. Each manifest of the account, in a transaction of its own under the
///    manifest id's exclusive lock: its lease, its objects and its row, and
///    the jobs for its videos, see [`renditions::drop_unneeded`]. The
///    previews of its images go with the next [`previews::drop_unneeded`].
///    The lock orders it after a renewal under way, which then committed
///    its lease, and before any later one, which finds no lease.
/// 2. The holds at the hosted provider, with
///    [`ws_storage::end_account`], given every grant row of the account.
///    It revokes those grants, ends every hold of the account and removes
///    the account from the provider's rows. With no provider state in the
///    database it does nothing.
/// 3. The account's scans of videos that have no verdict, its grant rows,
///    its row of `media.node_accounts`, the pictures of its page, its id on
///    those it set for other pages, its attachments, and its backups. The
///    provider refuses a renewal of an attachment after step 2. A scan under way stores nothing
///    more: the standing refuses it. The record of a node the account was
///    connected to names no account and goes by [`nodes::drop_unused`].
///
/// Every step removes what is left, so a retry after a failure, or a
/// second delivery, finishes the rest and changes nothing more. The grant
/// rows go last, so a retry still finds the grants to revoke.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let id = &account.as_bytes()[..];
    loop {
        let page: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT manifest_id FROM media.manifests WHERE account = $1
             ORDER BY manifest_id LIMIT $2",
        )
        .bind(id)
        .bind(ERASE_PAGE)
        .fetch_all(pool)
        .await?;
        for manifest in &page {
            let manifest_id = text::content_id_from_db(manifest)?;
            let mut tx = begin(pool).await?;
            lock_manifest(&mut tx, &manifest_id).await?;
            // Before the lease, as a deletion takes them.
            let ours: Option<i32> = sqlx::query_scalar(
                "SELECT 1 FROM media.manifests WHERE manifest_id = $1 AND account = $2 FOR UPDATE",
            )
            .bind(manifest)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
            if ours.is_some() {
                for sql in [
                    previews::END_WAITING,
                    "DELETE FROM media.leases WHERE manifest_id = $1",
                ] {
                    sqlx::query(sql).bind(manifest).execute(&mut *tx).await?;
                }
                // Without its lease the manifest needs none of them. Which
                // others ended by now does not matter: they all go.
                renditions::drop_unneeded(&mut tx, manifest, UnixTime::from_secs(0)).await?;
                for sql in [
                    "DELETE FROM media.manifest_objects WHERE manifest_id = $1",
                    "DELETE FROM media.manifests WHERE manifest_id = $1",
                ] {
                    sqlx::query(sql).bind(manifest).execute(&mut *tx).await?;
                }
            }
            tx.commit().await?;
        }
        if i64::try_from(page.len()).unwrap_or(i64::MAX) < ERASE_PAGE {
            break;
        }
    }
    let rows: Vec<(Vec<u8>, i64)> =
        sqlx::query_as("SELECT grant_id, expires_at FROM media.grants WHERE account = $1")
            .bind(id)
            .fetch_all(pool)
            .await?;
    let grants = rows
        .iter()
        .map(|(grant_id, expires_at)| {
            let grant_id = <[u8; 16]>::try_from(grant_id.as_slice())
                .map_err(|_| Failure::Internal("a grant id of another length"))?;
            Ok((GrantId::from_bytes(grant_id), time(*expires_at)?))
        })
        .collect::<Result<Vec<_>, Failure>>()?;
    ws_storage::end_account(pool, *account, &grants)
        .await
        .map_err(provider)?;
    for sql in [
        "DELETE FROM media.video_scans WHERE account = $1",
        "DELETE FROM media.grants WHERE account = $1",
        "DELETE FROM media.node_accounts WHERE account = $1",
        "DELETE FROM media.pictures WHERE page = $1",
        "UPDATE media.pictures SET set_by = NULL WHERE set_by = $1",
        "DELETE FROM media.attachments WHERE account = $1",
        "DELETE FROM media.backups WHERE account = $1",
    ] {
        sqlx::query(sql).bind(id).execute(pool).await?;
    }
    Ok(())
}

/// How many manifests one page of the account export reads.
pub(crate) const EXPORT_PAGE: i64 = 100;

/// One manifest of the account export.
pub(crate) struct ExportRow {
    /// The manifest id.
    pub(crate) manifest_id: ContentId,
    /// The key that signed the manifest.
    pub(crate) signer_key_id: KeyId,
    /// When the hub received the manifest.
    pub(crate) received_at: u64,
    /// The story's expiry, if the manifest has one.
    pub(crate) expires_at: Option<u64>,
    /// The envelope as received, or `None` once the account deleted it.
    pub(crate) envelope: Option<Vec<u8>>,
    /// When the account deleted it.
    pub(crate) deleted_at: Option<u64>,
}

type ExportDbRow = (
    Vec<u8>,
    Vec<u8>,
    i64,
    Option<i64>,
    Option<Vec<u8>>,
    Option<i64>,
);

/// Up to [`EXPORT_PAGE`] manifests of `account` with an id above `after`
/// (all of them for `None`), by manifest id. A plain read: it takes no
/// lock.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: Option<&ContentId>,
) -> Result<Vec<ExportRow>, Failure> {
    let rows: Vec<ExportDbRow> = sqlx::query_as(
        "SELECT manifest_id, signer_key_id, received_at, expires_at, envelope, deleted_at
         FROM media.manifests
         WHERE account = $1 AND ($2::bytea IS NULL OR manifest_id > $2)
         ORDER BY manifest_id LIMIT $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(after.map(|id| id.to_bytes().to_vec()))
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(
            |(manifest_id, signer, received_at, expires_at, envelope, deleted_at)| {
                Ok(ExportRow {
                    manifest_id: text::content_id_from_db(&manifest_id)?,
                    signer_key_id: text::key_id_from_db(&signer)?,
                    received_at: text::u64_from_db(received_at)?,
                    expires_at: expires_at.map(text::u64_from_db).transpose()?,
                    envelope,
                    deleted_at: deleted_at.map(text::u64_from_db).transpose()?,
                })
            },
        )
        .collect()
}
