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
//! revocation or a deletion. A read runs in one `REPEATABLE READ READ
//! ONLY` transaction, set by [`begin_read`], so the manifest, the key
//! standing and the clock reading of one answer come from one snapshot.
//!
//! # Locking
//!
//! Every lock of the module, and of the other modules it calls, has a
//! place in one order:
//!
//! 1. the transaction-scoped advisory lock of a manifest id, exclusive for
//!    a registration and a deletion, shared for a renewal and for
//!    [`ws_core::ManifestRecords::lock_manifest`];
//! 2. device key rows, through [`KeyDirectory::lock_device_key`], shared;
//! 3. the hub clock row, through [`KeyDirectory::hub_clock`] and
//!    [`KeyDirectory::hub_clock_at_least`], which lock it until the commit
//!    when they move the stored clock forward;
//! 4. the module's own rows and the rows of the event in the outbox,
//!    which no transaction holds while it waits for a lock.
//!
//! The transactions, and the locks each takes, in this order:
//!
//! - A registration of a new manifest id: 1 (exclusive), then the lease
//!   at the hosted provider, then 2, then 3, then 4.
//! - A registration of a manifest id the hub has a row for (a retry, or a
//!   copy that waited for the first): 1 (exclusive), 2, 3, and nothing
//!   after.
//! - A deletion: 1 (exclusive), 3, 4.
//! - A renewal of one lease: 1 (shared), then the lease at the hosted
//!   provider, then 3, then 4. It reads the key standing with
//!   [`KeyDirectory::device_keys`], which locks nothing.
//! - A grant: 3, then 4.
//! - The identity module takes reservation rows, then 2, shared or
//!   exclusive, then 3, and nothing after 3 that another transaction holds
//!   while it waits. A revocation takes its key's row exclusively, then
//!   reads the clock for R. It never takes a manifest id lock.
//! - A caller of `lock_manifest`, such as the posts module later, takes 1
//!   (shared) before 2 and 3, as the trait's docs require.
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
//! takes or waits for a lock of the hub's schemas. So a registration or a
//! renewal that waits for the provider holds only its manifest id lock
//! and its one connection of the hub's pool, and the provider never waits
//! for either. A slow provider makes a deletion of that manifest id, and
//! a post that locks it, wait as long, and nothing else.
//!
//! Each request holds one connection of the hub's pool at a time. A
//! registration uses one connection to fetch and verify the objects and
//! returns it before it begins its transaction.
//!
//! # The receipt time
//!
//! A registration of a new manifest id, in order (section 8 of
//! `docs/protocol/storage.md`):
//!
//! 1. Without a transaction: reads the signing key's standing without a
//!    lock and peeks at the hub clock, verifies the manifest by
//!    [`check::verify`] at that reading, checks the locations, and fetches
//!    and verifies every object that `checked_objects` does not hold yet
//!    (gate steps 1 and 2). This fails early and holds no lock while it
//!    reads objects.
//! 2. Begins the transaction and takes the manifest id's lock. If the id
//!    has a row now, it is a retry, below.
//! 3. Peeks at the hub clock for the lease's issued at, checks the age of
//!    a story at it, signs the lease and delivers it, and checks the
//!    acknowledgement (gate step 4, section 10.5). An object reported
//!    absent refuses the manifest with `objects_missing`.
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
//! revocation or a failure after it does not take it back. Such a lease
//! keeps the objects at most one lease term, or until a story's expiry
//! time, and is never renewed: the renewal reads only manifests the hub
//! recorded.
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
//! lock waits for it, then finds the row. A retry takes the key's lock,
//! reads the clock, and verifies the manifest with the recorded receipt
//! time and the current clock. If that passes and the manifest is not
//! deleted, it gets the first receipt, unchanged. A revocation recorded at
//! or before the recorded receipt time gives `wrong_signer`, an expired
//! story `expired`, and a deleted manifest `manifest_deleted`. A retry
//! runs no gate and signs no lease.
//!
//! # Leases
//!
//! A story's lease keeps its objects until the story's expiry time and is
//! never renewed, so a story keeps its objects no longer than section 17
//! allows. A manifest without an expiry time gets a lease of the
//! configured term, and [`renew_due`] renews it once less than half the
//! term remains, while the manifest is live: not deleted, and its signing
//! key not revoked at or before its receipt time. A renewal takes the
//! manifest id's lock shared, so it never signs a lease for a manifest
//! whose deletion committed before it: a deletion either waits for the
//! renewal or the renewal finds the manifest deleted and stops.
//!
//! After a deletion the hub signs no lease for the manifest. Its objects
//! stay at the provider until the latest lease of every manifest that
//! names them ends, plus the clock skew and the upload hold, and the
//! provider then deletes them within an hour (section 10.4). An object
//! that another live manifest names, of any account, stays, because that
//! manifest's leases keep being renewed. The provider decides by its own
//! clock and the leases alone; the hub counts nothing.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use tracing::{error, warn};
use ws_core::{Caller, DeviceKeyRecord, KeyDirectory, ManifestReceipt, publish as publish_event};
use ws_protocol::limits::MAX_GRANT_LIFETIME_SECS;
use ws_protocol::{
    AccountId, ContentId, GrantId, KeyId, Lease, LeaseAcknowledgement, Manifest, MediaType,
    ObjectRole, SignedLease, SignedManifest, UnixTime, UploadGrant, UploadGrantFields,
};

use crate::check;
use crate::env::Env;
use crate::error::{Code, Failure};
use crate::events::{ManifestDeleted, ManifestRegistered};
use crate::hooks::hook;
use crate::hosted::{HostedMedia, LeaseAnswer, MAX_GRANT_OBJECT_SIZE, ObjectCheck, StorageFailure};
use crate::text;

/// The first key of every advisory lock of this module, "mdia" in ASCII.
/// The second key comes from the manifest id, see [`manifest_lock_key`].
/// Other code that uses two-key advisory locks picks another first key.
pub(crate) const MANIFEST_LOCK_CLASS: i32 = 0x6d64_6961;

/// The shortest grant lifetime, for small objects.
pub const MIN_GRANT_LIFETIME_SECS: u64 = 900;

/// The upload rate a grant's lifetime allows for, in bytes per second:
/// 1 Mbit/s.
pub const GRANT_UPLOAD_RATE: u64 = 125_000;

/// How many leases one call of [`renew_leases`](crate::renew_leases) renews at most.
pub const RENEW_BATCH: i64 = 256;

/// Begins a writing transaction at `READ COMMITTED`, see the module docs.
async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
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

/// Takes the advisory lock of `manifest_id`, exclusively, for the rest of
/// the transaction.
async fn lock_manifest(conn: &mut PgConnection, manifest_id: &ContentId) -> Result<(), Failure> {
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

fn time(value: i64) -> Result<UnixTime, Failure> {
    text::u64_from_db(value).map(UnixTime::from_secs)
}

fn db_time(value: UnixTime) -> Result<i64, Failure> {
    text::u64_to_db(value.as_secs())
}

fn storage(failure: StorageFailure) -> Failure {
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
/// now. Two requests at once can both pass, and so can a request while an
/// upload is about to start. The provider checks both limits again, in
/// the one atomic step that reserves a grant, and refuses an upload that
/// would pass one. The check here only spares an app an upload that
/// cannot succeed.
pub(crate) async fn grant(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hosted: &HostedMedia,
    caller: &Caller,
    request: GrantRequest,
) -> Result<IssuedGrant, Failure> {
    let media_type = MediaType::from_code(request.media_type)
        .map_err(|_| Failure::refuse(Code::Malformed, "media_type 0 is invalid."))?;
    if !media_type.is_known() {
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
    let account = caller.account();
    let limits = hosted.limits;
    let usage = hosted
        .storage
        .account_usage(account)
        .await
        .map_err(storage)?;
    if usage.uploads >= limits.max_uploads {
        return Err(Failure::refuse(
            Code::RateLimited,
            "The account has as many uploads running as it may have at once.",
        ));
    }
    let total = usage
        .stored_bytes
        .saturating_add(usage.pending_bytes)
        .saturating_add(request.size);
    if total > limits.max_stored_bytes {
        return Err(Failure::refuse(
            Code::StorageFull,
            "The object would take the account above the bytes it may store.",
        ));
    }
    let id = GrantId::from_bytes(
        ws_crypto::random_bytes::<16>()
            .map_err(|_| Failure::Internal("the random source failed"))?,
    );
    let provider = hosted.storage.provider_id();

    let mut tx = begin(pool).await?;
    let issued_at = directory.hub_clock(&mut tx).await?;
    let expires_at = issued_at.saturating_add(grant_lifetime(request.size));
    let fields = UploadGrantFields {
        id,
        account,
        device_key: caller.key_id(),
        provider,
        object: request.object,
        size: request.size,
        media_type,
        issued_at,
        expires_at,
    };
    let signed = UploadGrant::new(fields)
        .and_then(|grant| grant.sign(hosted.grant_key.signing_key()))
        .map_err(|_| Failure::Internal("signing an upload grant failed"))?;
    sqlx::query(
        "INSERT INTO media.grants (grant_id, account, device_key_id, provider_id, content_id,
                                   size, media_type, issued_at, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(&id.as_bytes()[..])
    .bind(&account.as_bytes()[..])
    .bind(&caller.key_id().as_bytes()[..])
    .bind(&provider.as_bytes()[..])
    .bind(&request.object.to_bytes()[..])
    .bind(text::u64_to_db(request.size)?)
    .bind(i32::from(media_type.code()))
    .bind(db_time(issued_at)?)
    .bind(db_time(expires_at)?)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(IssuedGrant {
        envelope: signed.as_bytes().to_vec(),
        id,
        expires_at,
    })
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

async fn row(conn: &mut PgConnection, manifest_id: &ContentId) -> Result<Option<Row>, Failure> {
    let row: Option<DbRow> = sqlx::query_as(
        "SELECT account, signer_key_id, received_at, expires_at, envelope
         FROM media.manifests WHERE manifest_id = $1",
    )
    .bind(&manifest_id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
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

/// The receipt of `manifest_id`, read on `conn` without a lock. For
/// [`ws_core::ManifestRecords`].
pub(crate) async fn receipt(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
) -> Result<Option<ManifestReceipt>, Failure> {
    Ok(row(conn, manifest_id).await?.map(|row| row.receipt()))
}

/// The receipt of `manifest_id` under its shared lock. For
/// [`ws_core::ManifestRecords`].
pub(crate) async fn lock_receipt(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
) -> Result<Option<ManifestReceipt>, Failure> {
    lock_manifest_shared(conn, manifest_id).await?;
    receipt(conn, manifest_id).await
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

/// Accepts `signed` for the account of `caller`, or returns the receipt of
/// an earlier acceptance of the same manifest id. The module docs give the
/// steps, the locks and why the receipt time holds against a revocation.
///
/// The caller compared the manifest id in the request with the envelope's
/// content id and parsed the envelope before.
pub(crate) async fn register(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hosted: &HostedMedia,
    caller: &Caller,
    signed: &SignedManifest,
    env: &Env,
) -> Result<Outcome, Failure> {
    let manifest_id = signed.content_id();
    let account = caller.account();
    let signer = signed.signer_key_id();

    // Step 1: everything that needs no lock, on one connection that is
    // returned before the transaction begins.
    let precheck = {
        let mut conn = pool.acquire().await?;
        match row(&mut conn, &manifest_id).await? {
            Some(_) => None,
            None => {
                let standing = standing(&mut conn, directory, signer).await?;
                let now = directory.peek_hub_clock(&mut conn).await?;
                Some(check::verify(
                    signed,
                    standing.as_ref(),
                    &account,
                    now,
                    now,
                )?)
            }
        }
    };
    if let Some(manifest) = &precheck {
        check::locations(manifest, &hosted.storage.provider_id())?;
        fetch_objects(pool, directory, hosted, manifest).await?;
    }

    // Step 2.
    let mut tx = begin(pool).await?;
    lock_manifest(&mut tx, &manifest_id).await?;
    if let Some(earlier) = row(&mut tx, &manifest_id).await? {
        return retry(tx, directory, caller, signed, earlier).await;
    }
    let Some(manifest) = precheck else {
        // The row was there before the lock and is gone now. Rows are
        // never removed, so this does not happen.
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
    let lease = sign_lease(
        hosted,
        &account,
        &manifest_id,
        issued_at,
        retain_until,
        &objects,
    )?;
    hook!(env, RegisterGated);
    let absent = deliver(hosted, &lease, issued_at).await;
    let absent = match absent {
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
        return Err(Failure::about(
            Code::ObjectsMissing,
            "The hosted provider does not hold these objects. Upload them again under new grants.",
            absent,
        ));
    }

    // Steps 4 and 5: the key's lock, then the receipt time.
    let standing = directory.lock_device_key(&mut tx, &signer).await?;
    let received_at = directory.hub_clock_at_least(&mut tx, issued_at).await?;
    hook!(env, RegisterLocked);

    // Step 6.
    let manifest = match check::verify(
        signed,
        standing.as_ref(),
        &account,
        received_at,
        received_at,
    ) {
        Ok(manifest) => manifest,
        Err(failure) => {
            tx.commit().await?;
            return Err(failure);
        }
    };
    let lease = LeaseRecord {
        envelope: &lease,
        provider: hosted.storage.provider_id(),
        issued_at,
        retain_until,
    };
    record(&mut tx, &manifest, signed, received_at, &lease).await?;
    hook!(env, RegisterRecorded);
    tx.commit().await?;
    Ok(Outcome::Registered(Receipt {
        received_at,
        expires_at: manifest.expires_at(),
    }))
}

/// A registration of a manifest id the store has a row for: the first
/// receipt, or the first refusal of the protocol's order.
async fn retry(
    mut tx: Transaction<'static, Postgres>,
    directory: &dyn KeyDirectory,
    caller: &Caller,
    signed: &SignedManifest,
    earlier: Row,
) -> Result<Outcome, Failure> {
    let standing = directory
        .lock_device_key(&mut tx, &signed.signer_key_id())
        .await?;
    let now = directory.hub_clock(&mut tx).await?;
    let checked = check::verify(
        signed,
        standing.as_ref(),
        &caller.account(),
        earlier.received_at,
        now,
    );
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
    issued_at: UnixTime,
    retain_until: UnixTime,
    objects: &[ContentId],
) -> Result<SignedLease, Failure> {
    Lease::new(
        *account,
        hosted.storage.provider_id(),
        *manifest_id,
        issued_at,
        retain_until,
        objects.to_vec(),
    )
    .and_then(|lease| lease.sign(hosted.grant_key.signing_key()))
    .map_err(|_| Failure::Internal("signing a lease failed"))
}

/// Delivers `lease` to the hosted provider and returns the objects its
/// acknowledgement reports absent, after the checks of section 10.5.
async fn deliver(
    hosted: &HostedMedia,
    lease: &SignedLease,
    issued_at: UnixTime,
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
        .deliver_lease(lease.as_bytes().to_vec())
        .await
        .map_err(storage)?;
    let bytes = match answer {
        LeaseAnswer::Acknowledged(bytes) => bytes,
        LeaseAnswer::Refused(code) => {
            return Err(Failure::Storage(format!(
                "the hosted provider refused a lease: {code}"
            )));
        }
    };
    LeaseAcknowledgement::from_bytes(&bytes)
        .and_then(|acknowledgement| acknowledgement.absent(&verified))
        .map_err(|err| {
            Failure::Storage(format!(
                "the hosted provider's acknowledgement does not check: {err}"
            ))
        })
}

/// Gate steps 1 and 2 for every object of `manifest` that the hub has not
/// verified before: fetch it from the hosted provider and verify it by
/// section 5.3. Records the objects that pass.
async fn fetch_objects(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hosted: &HostedMedia,
    manifest: &Manifest,
) -> Result<(), Failure> {
    let mut unchecked = Vec::new();
    for entry in manifest.objects() {
        let known: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM media.checked_objects WHERE content_id = $1 AND size = $2",
        )
        .bind(&entry.id().to_bytes()[..])
        .bind(text::u64_to_db(entry.size())?)
        .fetch_optional(pool)
        .await?;
        if known.is_none() {
            unchecked.push((entry.id(), entry.size()));
        }
    }
    if unchecked.is_empty() {
        return Ok(());
    }
    let (mut absent, mut size, mut hash, mut verified) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (id, object_size) in unchecked {
        match hosted
            .storage
            .check_object(id, object_size)
            .await
            .map_err(storage)?
        {
            ObjectCheck::Verified => verified.push((id, object_size)),
            ObjectCheck::Absent => absent.push(id),
            ObjectCheck::SizeMismatch => size.push(id),
            ObjectCheck::HashMismatch => hash.push(id),
        }
    }
    if !verified.is_empty() {
        let mut tx = begin(pool).await?;
        let now = directory.hub_clock(&mut tx).await?;
        for (id, object_size) in verified {
            sqlx::query(
                "INSERT INTO media.checked_objects (content_id, size, checked_at)
                 VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            )
            .bind(&id.to_bytes()[..])
            .bind(text::u64_to_db(object_size)?)
            .bind(db_time(now)?)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
    }
    if !absent.is_empty() {
        return Err(Failure::about(
            Code::ObjectsMissing,
            "The hosted provider does not hold these objects. Upload them again under new grants.",
            absent,
        ));
    }
    if !size.is_empty() {
        error!(
            objects = size.len(),
            "media: the hosted provider serves objects with another size"
        );
        return Err(Failure::about(
            Code::SizeMismatch,
            "The hosted provider holds these objects with another size than the manifest names.",
            size,
        ));
    }
    if !hash.is_empty() {
        error!(
            objects = hash.len(),
            "media: the hosted provider serves bytes that do not hash to their content id"
        );
        return Err(Failure::about(
            Code::HashMismatch,
            "The bytes the hosted provider serves for these objects do not match them.",
            hash,
        ));
    }
    Ok(())
}

/// A lease the hub signed and delivered, to record.
struct LeaseRecord<'a> {
    envelope: &'a SignedLease,
    provider: ws_protocol::ProviderId,
    issued_at: UnixTime,
    retain_until: UnixTime,
}

/// Inserts the manifest, its objects, its lease and the event.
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
                                      expires_at, envelope)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(&account.as_bytes()[..])
    .bind(&signed.signer_key_id().as_bytes()[..])
    .bind(db_time(received_at)?)
    .bind(manifest.expires_at().map(db_time).transpose()?)
    .bind(signed.as_bytes())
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
                                   envelope)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(&lease.provider.as_bytes()[..])
    .bind(db_time(lease.issued_at)?)
    .bind(db_time(lease.retain_until)?)
    .bind(manifest.expires_at().is_none())
    .bind(lease.envelope.as_bytes())
    .execute(&mut **tx)
    .await?;
    let event = ManifestRegistered {
        manifest_id: manifest_id.to_text(),
        account: text::hex(account.as_bytes()),
    };
    publish_event(tx, &event)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    Ok(())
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
pub(crate) async fn delete(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    account: &AccountId,
    manifest_id: &ContentId,
    env: &Env,
) -> Result<bool, Failure> {
    let mut tx = begin(pool).await?;
    lock_manifest(&mut tx, manifest_id).await?;
    hook!(env, DeleteLocked);
    let existing = row(&mut tx, manifest_id).await?;
    let existing = match existing {
        Some(row) if row.account == *account => row,
        _ => {
            return Err(Failure::refuse(
                Code::ManifestNotFound,
                "No manifest of this account has this id.",
            ));
        }
    };
    if existing.envelope.is_none() {
        return Ok(false);
    }
    let now = directory.hub_clock(&mut tx).await?;
    let id = &manifest_id.to_bytes()[..];
    sqlx::query(
        "UPDATE media.manifests SET envelope = NULL, deleted_at = $2 WHERE manifest_id = $1",
    )
    .bind(id)
    .bind(db_time(now)?)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE media.leases SET renew = false WHERE manifest_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let event = ManifestDeleted {
        manifest_id: manifest_id.to_text(),
        account: text::hex(account.as_bytes()),
    };
    publish_event(&mut tx, &event)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    tx.commit().await?;
    Ok(true)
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
}

/// A manifest the hub serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Served {
    pub(crate) account: AccountId,
    pub(crate) envelope: Vec<u8>,
    pub(crate) received_at: UnixTime,
    pub(crate) expires_at: Option<UnixTime>,
    pub(crate) objects: Vec<ServedObject>,
}

/// The manifest `manifest_id`, if the hub serves it: it accepted it, it is
/// not deleted, its signing key was not revoked at or before its receipt
/// time, and, for a story, the hub clock is before its expiry time
/// ([`ManifestReceipt::is_live`]).
pub(crate) async fn read(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    manifest_id: &ContentId,
) -> Result<Option<Served>, Failure> {
    let mut tx = begin_read(pool).await?;
    let Some(found) = row(&mut tx, manifest_id).await? else {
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
        return Ok(None);
    }
    let rows: Vec<(Vec<u8>, i64, i32, i16)> = sqlx::query_as(
        "SELECT content_id, size, media_type, role FROM media.manifest_objects
         WHERE manifest_id = $1 ORDER BY position",
    )
    .bind(&manifest_id.to_bytes()[..])
    .fetch_all(&mut *tx)
    .await?;
    let provider: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT provider_id FROM media.leases WHERE manifest_id = $1")
            .bind(&manifest_id.to_bytes()[..])
            .fetch_optional(&mut *tx)
            .await?;
    tx.commit().await?;
    let provider_id =
        text::provider_from_db(&provider.ok_or(Failure::Internal("a manifest without a lease"))?)?;
    let objects = rows
        .into_iter()
        .map(|(content_id, size, media_type, role)| {
            Ok(ServedObject {
                content_id: text::content_id_from_db(&content_id)?,
                size: text::u64_from_db(size)?,
                media_type: u16::try_from(media_type)
                    .map_err(|_| Failure::Internal("a media type out of range"))?,
                role: u8::try_from(role).map_err(|_| Failure::Internal("a role out of range"))?,
                provider_id,
            })
        })
        .collect::<Result<Vec<_>, Failure>>()?;
    Ok(Some(Served {
        account: found.account,
        envelope,
        received_at: found.received_at,
        expires_at: found.expires_at,
        objects,
    }))
}

// Renewal.

/// What one call of [`renew_leases`](crate::renew_leases) did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenewReport {
    /// Leases renewed, with every object present.
    pub renewed: u32,
    /// Leases renewed whose acknowledgement reported objects absent. The
    /// hub logs them; the manifest's objects are lost at the provider.
    pub incomplete: u32,
    /// Manifests that are no longer live, whose leases the hub stopped
    /// renewing.
    pub stopped: u32,
    /// Leases that failed to renew this time and stay due.
    pub failed: u32,
}

/// Renews every lease of a live manifest that is due: whose retain until
/// lies at most half the lease term after the hub clock, up to
/// [`RENEW_BATCH`] of them, the earliest first. Stops renewing the leases
/// of manifests that are no longer live. Section 10.4 asks for a renewal
/// at least a day before a lease ends; the shortest term the settings
/// allow is two days.
///
/// # Errors
///
/// A [`Failure`] if the database fails before any lease was picked. A
/// failure of one lease counts in [`RenewReport::failed`] and the others
/// go on.
pub(crate) async fn renew_due(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hosted: &HostedMedia,
    env: &Env,
) -> Result<RenewReport, Failure> {
    let mut conn = pool.acquire().await?;
    let now = directory.peek_hub_clock(&mut conn).await?;
    let due_before = now.saturating_add(hosted.limits.lease_term_secs / 2);
    let due: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT manifest_id FROM media.leases
         WHERE renew AND retain_until <= $1
         ORDER BY retain_until, manifest_id LIMIT $2",
    )
    .bind(db_time(due_before)?)
    .bind(RENEW_BATCH)
    .fetch_all(&mut *conn)
    .await?;
    drop(conn);
    let mut report = RenewReport::default();
    for id in due {
        let manifest_id = text::content_id_from_db(&id)?;
        match renew_one(pool, directory, hosted, &manifest_id, env).await {
            Ok(Renewal::Renewed) => report.renewed += 1,
            Ok(Renewal::Incomplete) => report.incomplete += 1,
            Ok(Renewal::Stopped) => report.stopped += 1,
            Ok(Renewal::NotDue) => {}
            Err(failure) => {
                warn!(manifest_id = %manifest_id, ?failure, "media: renewing a lease failed");
                report.failed += 1;
            }
        }
    }
    Ok(report)
}

/// What [`renew_one`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Renewal {
    Renewed,
    Incomplete,
    Stopped,
    NotDue,
}

async fn renew_one(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hosted: &HostedMedia,
    manifest_id: &ContentId,
    env: &Env,
) -> Result<Renewal, Failure> {
    let mut tx = begin(pool).await?;
    lock_manifest_shared(&mut tx, manifest_id).await?;
    hook!(env, RenewLocked);
    let id = &manifest_id.to_bytes()[..];
    let lease: Option<(bool, i64)> =
        sqlx::query_as("SELECT renew, retain_until FROM media.leases WHERE manifest_id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((true, retain_until)) = lease else {
        return Ok(Renewal::NotDue);
    };
    let found = row(&mut tx, manifest_id)
        .await?
        .ok_or(Failure::Internal("a lease without a manifest"))?;
    let standing = standing(&mut tx, directory, found.signer).await?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    let live = standing.is_some_and(|record| found.receipt().is_live(record.revoked_at, now));
    if !live {
        sqlx::query("UPDATE media.leases SET renew = false WHERE manifest_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let _ = directory.hub_clock_at_least(&mut tx, now).await?;
        tx.commit().await?;
        return Ok(Renewal::Stopped);
    }
    let due_before = now.saturating_add(hosted.limits.lease_term_secs / 2);
    if time(retain_until)? > due_before {
        return Ok(Renewal::NotDue);
    }
    let objects: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT content_id FROM media.manifest_objects WHERE manifest_id = $1 ORDER BY position",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let objects = objects
        .iter()
        .map(|bytes| text::content_id_from_db(bytes))
        .collect::<Result<Vec<_>, _>>()?;
    let new_until = now.saturating_add(hosted.limits.lease_term_secs);
    let lease = sign_lease(
        hosted,
        &found.account,
        manifest_id,
        now,
        new_until,
        &objects,
    )?;
    let delivered = deliver(hosted, &lease, now).await;
    hook!(env, RenewDelivered);
    let _ = directory.hub_clock_at_least(&mut tx, now).await?;
    let absent = match delivered {
        Ok(absent) => absent,
        Err(failure) => {
            tx.commit().await?;
            return Err(failure);
        }
    };
    sqlx::query(
        "UPDATE media.leases SET issued_at = $2, retain_until = $3, envelope = $4
         WHERE manifest_id = $1 AND retain_until < $3",
    )
    .bind(id)
    .bind(db_time(now)?)
    .bind(db_time(new_until)?)
    .bind(lease.as_bytes())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if absent.is_empty() {
        Ok(Renewal::Renewed)
    } else {
        error!(
            manifest_id = %manifest_id,
            absent = absent.len(),
            "media: the hosted provider lost objects of a live manifest"
        );
        Ok(Renewal::Incomplete)
    }
}
