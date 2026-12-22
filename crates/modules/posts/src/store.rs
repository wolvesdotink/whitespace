//! The module's records: published posts, deleted post ids and the hub
//! media keys that signed records. Every query of the module's schema
//! lives here. Another module's records are read only through the
//! [`KeyDirectory`], the [`FollowGraph`] and the [`ManifestRecords`] of
//! `ws-core`, on the same connection.
//!
//! # Isolation
//!
//! A write runs at `READ COMMITTED`, set explicitly by [`begin`], whatever
//! the database's default is: after a statement waited for a lock, the
//! next statement must see what the lock holder committed, such as a
//! revocation. A read runs in one `REPEATABLE READ READ ONLY` transaction,
//! set by [`begin_read`], so the posts, the follow graph and the key
//! standings of one answer come from one snapshot.
//!
//! # Locking
//!
//! A publication of a new post takes, in this order:
//!
//! 1. the transaction-scoped advisory lock of its post id, so one post id
//!    has one writer at a time, and two copies of one publication, or a
//!    publication and a deletion of the same post, run one after the
//!    other. Right after it, the directory module's configuration row,
//!    shared, through [`HubDirectory::check_configuration`]: the
//!    publication refuses with `hub_key_unusable` and stores nothing
//!    unless this process's hub key configuration is the active one, and a
//!    start that activates another configuration waits for the publication
//!    to commit;
//! 2. for a post that names a manifest, the manifest's lock, shared,
//!    through [`ManifestRecords::lock_manifest`], which a deletion of the
//!    manifest takes exclusively and waits for. The publication reads the
//!    manifest's receipt under it. The manifest id comes from the post's
//!    payload, read before its signature is checked: a forged id only
//!    makes the publication lock another manifest, and the checks then
//!    refuse it;
//! 3. the shared lock on the post's signing key and the manifest's, in
//!    ascending key id order, through [`KeyDirectory::lock_device_key`],
//!    which a revocation of either key waits for. An account deletion
//!    locks its keys in the same order. The publication then uses
//!    [`HubDirectory::certified_hub_keys`] to check whether a retained hub
//!    certificate names the signing key. Once the publication passes the
//!    configuration check, the process's loaded certificates match the
//!    retained set. A start that commits new certificates holds the
//!    configuration row exclusively and either activates its fingerprint,
//!    marks a previously activated configuration unusable, or preserves
//!    the never-activated fingerprint;
//! 4. no lock: it reads the receipt time with
//!    [`KeyDirectory::peek_hub_clock`], a plain read of the stored clock
//!    that takes no lock, waits for none and stores nothing;
//! 5. the publication counter, the one row of `publication_counter`,
//!    with `SELECT ... FOR UPDATE`, held until the commit;
//! 6. the hub clock row, through [`KeyDirectory::hub_clock_at_least`],
//!    which locks the row until the commit when it moves the stored clock
//!    forward, and waits for another transaction that holds it;
//! 7. the row of the hub media key in `media_keys` if it inserts it, and
//!    the rows of the event in the outbox, which no other transaction
//!    holds: the counter lets one publication at a time get this far.
//!
//! The other transactions that take these locks:
//!
//! - A retry or a post refused by the untimed checks takes the post id
//!   lock, the configuration row, the signer's shared lock and then reads
//!   the clock through
//!   [`KeyDirectory::hub_clock`]. A new post that reaches the timed checks
//!   takes the counter before reading the publication time, including when
//!   those checks refuse it.
//! - A deletion of a post takes the post id lock, then the shared lock on
//!   its account's standing through [`AccountStanding::lock_standing`],
//!   which an account deletion waits for.
//! - A withholding for a moderation decision ([`withhold`]) takes the
//!   post id lock and then only the post's row. The moderation module
//!   calls it through [`ws_core::PublishedPosts::withhold`] in its
//!   decision, before it locks the case row and the staff log, which no
//!   transaction of this module takes; the handler of an event from
//!   before that runs it alone. Lifting it ([`lift`]) takes the same
//!   locks, through [`ws_core::PublishedPosts::lift`] in the moderation
//!   module's decision of a complaint, before its complaint row and the
//!   staff log.
//! - A like of the social module takes the post id lock shared, through
//!   [`ws_core::PublishedPosts::lock_post`] ([`lock_published`]), then the
//!   shared locks on the standing of the liker and the post's account,
//!   then rows of its own schema, which no transaction of this module
//!   takes. Shared post id locks do not wait for each other, and a
//!   publication or deletion of the post waits for them.
//! - The media module takes a manifest's lock first, exclusive to register
//!   or delete it, then account rows, device key rows and the clock row.
//!   A deletion asks [`names_manifest`] under the lock, a plain read of
//!   this module's rows. It never takes a post id lock, the configuration
//!   row or the counter.
//! - The identity module takes reservation rows and account rows, then
//!   device key rows,
//!   shared or exclusive, then the clock row, and nothing after the clock
//!   row that another transaction holds while it waits for a lock. A
//!   revocation takes the key's row exclusively and then reads the clock
//!   for R. The identity module never takes the counter, a post id lock or
//!   the configuration row.
//! - The directory module takes the configuration row shared in every
//!   transaction, before device key rows, and exclusively at a start,
//!   before the clock row. It never takes a post id lock or the counter.
//!
//! So there is one order for every lock: reservation rows and post id
//! locks, then the configuration row, then manifest locks, then account
//! rows, then device key rows, then the counter, then the clock row, then the media key row and
//! the outbox. Every transaction takes the locks it
//! needs in that order and holds each until it commits. So a transaction
//! waits only for a lock later in the order than every lock it holds. In
//! a chain of waits, each lock waited for is later than the one before,
//! so the chain never comes back to a transaction in it: no two
//! transactions wait for each other in a cycle. Shared locks on one key do
//! not conflict with each other.
//!
//! The receipt time must not come from [`KeyDirectory::hub_clock`]. That
//! reading locks the clock row when it moves the clock forward, and a
//! publication would hold the clock row while it waits for the counter.
//! Another publication that holds the counter and reads its publication
//! time waits for the clock row: a cycle. The peek in step 4 holds
//! nothing, so the publication waits for the counter holding only its post
//! id lock, the configuration row shared, the manifest's lock shared and
//! its keys' shared locks. A revocation of that key waits for
//! the key and holds no clock row, the publication that holds the counter
//! may take the clock row, and a transaction that holds the clock row
//! waits for nothing a publication holds. `tests::concurrency` drives two
//! publications and two revocations through these waits.
//!
//! Each request holds one pool connection at a time: one transaction, on
//! one connection, from the post id lock to the commit. So a full pool can
//! make a request wait for a connection, but never while it holds a lock
//! that a request with a connection waits for.
//!
//! # Account deletion
//!
//! An account deletion in the identity module locks the account's row
//! exclusively, then every device key row of the account exclusively,
//! deletes the keys and records the deletion, and publishes
//! `identity.account_deleted` in the same transaction. It takes no lock
//! of this module.
//!
//! | Transaction | Locks, in order |
//! |---|---|
//! | [`publish`] | post id lock; the directory's configuration row, shared; the manifest's lock, shared; signing keys, shared; counter; clock row; media key row and outbox |
//! | [`delete`] | post id lock; the account's standing, shared |
//! | An account deletion | the account's row, exclusive; its device key rows, exclusive; then only the identity module's own rows and the outbox |
//! | [`erase`], one batch | the rows it deletes, nothing else |
//!
//! No cycle: every one of these takes its locks in the one order above,
//! and [`erase`] waits for nobody, since no other transaction writes the
//! rows of a deleted account (below).
//!
//! Nothing lands after the deletion:
//!
//! - A publication holds the shared lock on its signing key from before
//!   it reads anything until it commits. The deletion waits for that lock,
//!   so a publication that holds it commits first, with its event. A
//!   publication that asks for the key after the deletion took it waits
//!   and then finds no key: it is refused and writes nothing.
//! - A deletion of a post holds the shared lock on the account's standing
//!   before it reads the post. The same argument holds: it commits before
//!   the deletion, or it waits, finds the account deleted, and is refused
//!   with `account_deleted`, writing nothing and publishing no event.
//! - So once the deletion commits, nothing adds or changes a row of the
//!   account except [`erase`], which runs after the deletion's event and
//!   sees every row committed before it.
//!
//! Reads serve a post only while the key directory has a record of its
//! signing key and of its manifest's (below), and the deletion removes
//! every key of the account in its transaction. So from its commit, no read serves the account's
//! posts, also before [`erase`] has run. The feed of a deleted reader is
//! refused with `account_deleted`.
//!
//! # The receipt time and the publication time
//!
//! The receipt time is the reading of step 4, taken once the key's lock is
//! held and before the wait for the counter. It is when the hub received
//! the envelope (sections 12.2 and 12.4), however long the publication
//! then waits. The publication time is the reading of step 6, taken while
//! the publication holds the counter. The reading of step 6 has the
//! receipt time as its floor, so the publication time is never before the
//! receipt time, as the record requires, also when the system time went
//! back between the two readings. It stores the later of the two, so the
//! hub clock never goes back behind a time a record states. The peek
//! itself stores nothing: the publication commits the stored reading and
//! the record in one transaction, and a publication that does not commit
//! acted on nothing.
//!
//! A copy that reaches the publication transaction while the first holds
//! the post id lock waits for that lock. If the retry passes verification
//! against the original receipt time and the post is still published, the
//! hub returns the original record with both timestamps intact. A
//! revocation recorded at the original receipt time makes the retry fail
//! with `wrong_signer`. A later copy never gets its own receipt time into
//! a record.
//!
//! # The publication sequence
//!
//! Every published post gets a sequence number from the counter, its
//! `seq`. A publication holds the counter row from before it reads the
//! publication time until it commits, and the next publication takes the
//! row only after that. So publications commit in the order of their
//! numbers, and a snapshot that sees number n sees every number below n:
//! no lower number becomes visible after a higher one. The counter's value
//! in a snapshot is the highest number that snapshot sees.
//!
//! The publication time is read under the counter, after the commit of
//! every lower number, and stored, and the hub clock never goes back. So
//! the publication time never decreases as the sequence number grows, and
//! "newest first by the hub's publication time" (section 12.3) is the same
//! order as "highest sequence number first", with the sequence number
//! deciding among posts of one second. A creator's posts and the feed
//! order by the number, see [`PAGE_SQL`]; the explore sample orders by its
//! stored positions. Receipt times need not follow the numbers: a post
//! that waited for the counter longer than a later one may have the
//! earlier receipt time and the higher number.
//!
//! The cost: publications commit one after another through a section that
//! holds the counter. It reads the publication time, runs the two checks
//! that need the time, signs the record with ML-DSA-65, inserts the media
//! key row, the event and the post, and commits. The record is signed
//! inside, because it carries the publication time. Everything else comes
//! before the counter: the post id and key locks, the signature check of
//! the envelope, the parse, the publish rule ([`check::untimed`],
//! [`check::publishable`]) and the receipt reading.
//!
//! # Revocation
//!
//! The receipt time is read after the key's lock is held, and the key's
//! shared lock is held until the commit. So a revocation of the key is one
//! of two things:
//!
//! - Recorded before the publication took the key's lock. The publication
//!   sees R. The revocation stored a clock reading at or after R and
//!   committed before the peek, and a peek is never below a committed
//!   value, so R is at or before the receipt time, and the publication is
//!   refused with `wrong_signer`.
//! - Waiting for the key until the publication commits. It then reads the
//!   clock after the publication stored its publication time, so R is at
//!   or after the publication time, which is at or after the receipt time.
//!
//! A revocation cannot fall between the two readings, and an R before the
//! receipt time of a post the hub accepted before the revocation is not
//! possible. If R equals the receipt time, which needs both readings and R
//! in one second, the post counts as received at R, so the hub stops
//! serving it (section 15), which the reads below do.
//!
//! The checks that need the time run under the counter ([`check::timed`]):
//! the revocation check compares R with the receipt time, and
//! `not_yet_valid` compares the created at with the publication time, the
//! hub's current time at the check. They run in the order of section 11,
//! as before, so a post with two faults gets the error the protocol names
//! first.
//!
//! A transaction that refuses a publication commits anyway, having written
//! nothing of its own, so the clock reading it acted on is stored, as the
//! identity module does for every reading it acts on.
//!
//! # What a read serves
//!
//! A read serves a post only while it is not deleted, the identity module
//! has a record of its signing key for the post's account, and that record
//! shows no revocation at or before the post's receipt time (section 15).
//! A page, its end and its cursor depend on the posts it may serve only:
//! it reads on past withheld rows until it is full or the rows end, see
//! [`page`]. So an answer with a withheld row equals the answer with that
//! row deleted, and a cursor never names a post the hub did not serve.
//! Neither equals the answer had the post never been published: the
//! feed's mark counts every publication, see [`feed_page`].
//!
//! # The work of a page
//!
//! A page of a creator's posts or of the feed reads each account on its
//! own, through a lateral join over the followed accounts, and merges the
//! rows by sequence number: see [`PAGE_SQL`]. Each batch of a page makes
//! one bounded index read per followed account: at most the batch's rows
//! through `posts_by_account_seq`, below the cursor. The cost of a batch
//! depends on the number of followed accounts and the batch size, never
//! on how far down the cursor is, how long the histories are, or the
//! `since` of the request, which never reaches the store. A page with no
//! withheld rows in its way takes one batch. [`page`] says what withheld
//! rows add. The transaction of a page turns
//! bitmap scans off ([`PAGE_PLANNER`]), and the uniqueness of sequence
//! numbers uses a hash index, so each account's read has one plan.
//! `tests::plan` holds the query to this bound under custom and generic
//! plans. The social module lets an account follow up to 5000 accounts,
//! which is the most index reads one batch makes.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, Caller, DeviceKeyRecord, FollowGraph, HubDirectory, ImageHints, KeyDirectory,
    ManifestReceipt, ManifestRecords, SignedParts, Standing, publish as publish_event,
};
use ws_crypto::ContentHash;
use ws_protocol::post::{Publication, Receipts, SignedPost, SignedPublication};
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use crate::check::{self, Media};
use crate::env::Env;
use crate::error::{Code, Failure};
use crate::events::{PostDeleted, PostPublished};
use crate::hooks::hook;
use crate::ordering::{OrderingInput, PostAttributes, Rule};
use crate::text;
use ws_core::HubRecordSigner;

/// The first key of every advisory lock of this module, "post" in ASCII.
/// The second key comes from the post id, see [`post_lock_key`]. Other
/// code that uses two-key advisory locks picks another first key.
pub(crate) const POST_LOCK_CLASS: i32 = 0x706f_7374;

/// The rule of a creator's posts and the feed.
const RULE: Rule = Rule::NewestFirst;

/// What [`publish`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The hub published the post now and signed this record.
    Published(Vec<u8>),
    /// The hub had published the post before. This is the record it
    /// signed then.
    Existing(Vec<u8>),
}

/// A post the store may serve: its envelope and record, exactly as stored,
/// its sequence number, its place in a creator's posts and the feed, the
/// keys a viewer needs
/// directory answers for: the device key that signed the post, the one
/// that signed its manifest, and the hub media key that signed the record,
/// and for a post with media its manifest and the display hints of its
/// originals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServedPost {
    pub(crate) post_id: ContentId,
    pub(crate) envelope: Vec<u8>,
    pub(crate) record: Vec<u8>,
    pub(crate) seq: u64,
    pub(crate) signer_key_id: KeyId,
    pub(crate) media_key_id: KeyId,
    pub(crate) account: AccountId,
    pub(crate) received_at: UnixTime,
    pub(crate) manifest: Option<ServedManifest>,
    /// The display hints of the manifest's originals, in the manifest's
    /// order. Empty for a post without media.
    pub(crate) hints: Vec<(ContentId, ImageHints)>,
    /// The objects of the manifest that the hub delisted, in no
    /// particular order.
    pub(crate) delisted: Vec<ContentId>,
}

/// The manifest of a post the store may serve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServedManifest {
    pub(crate) id: ContentId,
    /// The envelope exactly as the hub accepted it.
    pub(crate) envelope: Vec<u8>,
    pub(crate) signer_key_id: KeyId,
    pub(crate) received_at: UnixTime,
}

/// What decides whether the hub may serve a post: its account, the key
/// that signed it and its receipt time, and for a post with media the
/// key that signed its manifest and the manifest's receipt time (section
/// 15 of the posts protocol, section 12 of the storage protocol).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Eligibility {
    pub(crate) account: AccountId,
    pub(crate) signer_key_id: KeyId,
    pub(crate) received_at: UnixTime,
    pub(crate) manifest: Option<(KeyId, UnixTime)>,
}

impl ServedPost {
    /// What decides whether the hub may serve the post.
    pub(crate) fn eligibility(&self) -> Eligibility {
        Eligibility {
            account: self.account,
            signer_key_id: self.signer_key_id,
            received_at: self.received_at,
            manifest: self
                .manifest
                .as_ref()
                .map(|manifest| (manifest.signer_key_id, manifest.received_at)),
        }
    }
}

/// Posts to serve.
#[derive(Debug, Clone, Default)]
pub(crate) struct Served {
    pub(crate) posts: Vec<ServedPost>,
}

/// One page of a list.
#[derive(Debug, Clone, Default)]
pub(crate) struct Page {
    pub(crate) served: Served,
    /// The sequence number of the first post after the page that the hub
    /// serves, if the list goes on.
    pub(crate) following: Option<u64>,
    /// What decides whether the hub may serve that post.
    pub(crate) following_post: Option<Eligibility>,
}

impl Page {
    /// The place the next page starts below: the sequence number of the
    /// last post of this page, if the list goes on after it.
    pub(crate) fn next(&self) -> Option<u64> {
        self.following?;
        self.served.posts.last().map(|post| post.seq)
    }
}

/// Begins a writing transaction at `READ COMMITTED`, see the module docs.
pub(crate) async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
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

/// The planner setting of every list page, for its transaction only. A
/// bitmap scan reads every row of an account below the place and sorts
/// them, so its cost grows with the account's history below the cursor,
/// and Postgres picks it when it expects few rows, as for an account whose
/// history it underestimates. Without it the only plan for each account's
/// read is the ordered scan of `posts_by_account_seq` that stops after the
/// batch.
const PAGE_PLANNER: &str = "SET LOCAL enable_bitmapscan = off";

/// Begins the reading transaction of a list page: one snapshot, and
/// [`PAGE_PLANNER`]. `tests::plan` explains the page query in a
/// transaction from here, so it plans under the setting a page runs with.
pub(crate) async fn begin_page(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = begin_read(pool).await?;
    sqlx::query(PAGE_PLANNER).execute(&mut *tx).await?;
    Ok(tx)
}

/// The second key of the advisory lock of `post_id`: four bytes of its
/// digest. When two post ids share a key, their writers wait for each
/// other, which is safe.
pub(crate) fn post_lock_key(post_id: &ContentId) -> i32 {
    let bytes = post_id.to_bytes();
    i32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]])
}

/// Takes the advisory lock of `post_id` for the rest of the transaction.
async fn lock_post(conn: &mut PgConnection, post_id: &ContentId) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(POST_LOCK_CLASS)
        .bind(post_lock_key(post_id))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// What the store recorded about a post id before a publication.
struct Earlier {
    deleted: bool,
    received_at: UnixTime,
    record: Option<Vec<u8>>,
}

/// A withheld post counts as deleted, so that a retry of its publication
/// looks as it would for a deleted post.
async fn earlier(conn: &mut PgConnection, post_id: &ContentId) -> Result<Option<Earlier>, Failure> {
    let row: Option<(bool, i64, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT deleted OR withheld_by IS NOT NULL, received_at, record
         FROM posts.posts WHERE post_id = $1",
    )
    .bind(&post_id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(deleted, received_at, record)| {
        Ok(Earlier {
            deleted,
            received_at: UnixTime::from_secs(text::time_from_db(received_at)?),
            record,
        })
    })
    .transpose()
}

/// Publishes `signed` for the account of `caller`, the device that signed
/// the publication request, or returns the record of an earlier
/// publication of the same post id. Section 12.1, in its order:
///
/// 1. Take the post id's lock, read what the store has for the id, lock
///    the manifest the post names, shared, and read its receipt, then lock
///    the standings of the post's signing key and the manifest's, and read
///    the display hints of the manifest's originals.
/// 2. For a new post id, the checks that need no time
///    ([`check::untimed`], [`check::publishable`]).
/// 3. Read the receipt time from the hub clock without locking it.
/// 4. Lock the publication counter, then read and store the publication
///    time, never before the receipt time.
/// 5. The checks that need the time ([`check::timed`]).
/// 6. Check that `media_key` may sign at the publication time, or fail
///    with [`Failure::HubKeyUnusable`] and store nothing but the clock
///    reading. Sign the record
///    with it: received at the receipt time and
///    published at the publication time. Store the envelope, the record,
///    the publication request `request` and the event, take the next
///    sequence number, and commit.
///
/// A retry of a published or deleted post id, and a post the checks of
/// step 2 refuse, take no counter: they read the clock after the key's
/// lock and get the first answer of the protocol's order from
/// [`decide`], which runs every check with the time. A retry is checked
/// with the receipt time recorded the first time.
///
/// The stored request is the one the first publication carried: `request`
/// as [`SignedParts`] gives it, the header value with the signature and
/// the signed fields of section 10.1 of `docs/protocol/identity.md`, the
/// method, path and raw query, and the body with its BLAKE3 hash. With the
/// hub's audience, which never travels, that is enough to verify the
/// request's signature again. A retry returns before anything is written,
/// so it never replaces the stored request.
///
/// The caller compared the post id in the request with the envelope's
/// content id and parsed the envelope before.
#[expect(
    clippy::too_many_arguments,
    reason = "one per collaborator: pool, records, manifests, keys, request, post"
)]
pub(crate) async fn publish(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    media_key: &dyn HubRecordSigner,
    caller: &Caller,
    request: &SignedParts<'_>,
    signed: &SignedPost,
    env: &Env,
) -> Result<Outcome, Failure> {
    let post_id = signed.content_id();
    let account = caller.account();
    let mut tx = begin(pool).await?;
    lock_post(&mut tx, &post_id).await?;
    // The hub key configuration this process signs with must be the active
    // one, until the commit: another process may have started with other
    // keys or certificates, such as a revocation of this media key.
    hub.check_configuration(&mut tx).await?;
    let earlier = earlier(&mut tx, &post_id).await?;
    // The manifest the post names, locked before any key: the media module
    // takes a manifest's lock first, then the keys, then the clock. Its
    // id comes from the payload before the signature is checked, only to
    // choose the lock: verification compares the verified post's manifest
    // with this receipt. A payload that does not parse names none here,
    // and verification refuses it.
    let manifest_id = signed.unverified_manifest().ok().flatten();
    let receipt = match &manifest_id {
        Some(id) => records.lock_manifest(&mut tx, id).await?,
        None => None,
    };
    hook!(env, ManifestLocked);
    // Each signing key's shared lock, in ascending order of key id, as an
    // account deletion of the identity module takes them exclusively.
    let mut standings = Vec::new();
    for key in check::signers(signed.signer_key_id(), receipt.as_ref()) {
        let standing = directory.lock_device_key(&mut tx, &key).await?;
        // A device key that a retained hub key certificate also names is
        // left out by a verifier (section 10.3 of
        // docs/protocol/directory.md, step 5), so the hub treats it as a
        // key it has no record of.
        standings.push((key, signer_standing(hub, &key, standing)));
    }
    let standing_of = |key: KeyId| {
        standings
            .iter()
            .find(|(id, _)| *id == key)
            .and_then(|(_, standing)| standing.clone())
    };
    let standing = standing_of(signed.signer_key_id());
    let manifest_standing = receipt.as_ref().and_then(|r| standing_of(r.signer));
    let media = Media::of(manifest_id, receipt, manifest_standing);
    let hints = hints_of(&mut tx, records, &media).await?;
    let checked = match &earlier {
        None => check::untimed(signed, standing.as_ref(), &media, &account)
            .and_then(|(post, manifest)| {
                check::publishable(&post, manifest.as_ref(), &hints).map(|()| (post, manifest))
            })
            .ok(),
        Some(_) => None,
    };
    let Some((post, manifest)) = checked else {
        // No new record: the clock decides the answer only.
        let now = directory.hub_clock(&mut tx).await?;
        hook!(env, PublishLocked);
        let received_at = earlier.as_ref().map_or(now, |e| e.received_at);
        let decision = decide(
            signed,
            Checked {
                standing: standing.as_ref(),
                media: &media,
                hints: &hints,
            },
            &account,
            received_at,
            now,
            earlier,
        );
        // A stored record is returned only while a verifier can use its
        // media signer, checked under the configuration row this
        // transaction holds, by the rule of the read path.
        let decision = match decision {
            Decision::Existing(record) => match existing_signer_usable(hub, &record, now) {
                Ok(()) => Decision::Existing(record),
                Err(failure) => Decision::Refuse(failure),
            },
            other => other,
        };
        tx.commit().await?;
        return match decision {
            Decision::Refuse(failure) => Err(failure),
            Decision::Existing(record) => Ok(Outcome::Existing(record)),
            Decision::Publish => Err(Failure::Internal(
                "a post the checks without the time refused passed them with it",
            )),
        };
    };
    // The receipt time: read after the keys' locks are held, and before
    // the wait for the counter, by a reading that holds no lock of the
    // clock. See the module docs.
    let received_at = directory.peek_hub_clock(&mut tx).await?;
    hook!(env, PublishChecked);

    // The serialized section: the counter row, held until the commit, and
    // the publication time read after it, stored, and never before the
    // receipt time. Nor before the manifest's (section 12.2): the media
    // module stored that reading of the same hub clock, which never goes
    // back, before this transaction read the manifest's receipt.
    let last: i64 = sqlx::query_scalar("SELECT value FROM posts.publication_counter FOR UPDATE")
        .fetch_one(&mut *tx)
        .await?;
    let now = directory.hub_clock_at_least(&mut tx, received_at).await?;
    let manifest_received = match &media {
        Media::Held { id, receipt, .. } => Some((*id, receipt.received_at)),
        Media::None | Media::Missing(_) => None,
    };
    hook!(env, PublishLocked);
    if check::timed(
        &post,
        manifest.as_ref(),
        standing.as_ref(),
        &media,
        received_at,
        now,
    ) {
        // The full check in the protocol's order names the first fault.
        let failure = match check::verify(
            signed,
            standing.as_ref(),
            &media,
            &account,
            received_at,
            now,
        ) {
            Err(failure) => failure,
            Ok(_) => Failure::Internal("a post the timed checks refused passed them all"),
        };
        tx.commit().await?;
        return Err(failure);
    }
    // The publication time is the time of the record's signature. A media
    // key whose certificates do not hold then signs nothing: the request
    // fails, and nothing of the post is stored.
    if let Err(why) = media_key.check_signing(now) {
        // Nothing of the post is written yet: the commit stores only the
        // clock reading the refusal acted on, so a system clock that steps
        // back never reopens the window.
        tx.commit().await?;
        return Err(Failure::HubKeyUnusable(why));
    }

    let record = Publication::new(
        post_id,
        account,
        Receipts::new(received_at, manifest_received),
        now,
    )
    .and_then(|record| media_key.sign_publication(&record))
    .map_err(|_| Failure::Internal("signing a publication record failed"))?;
    let received = text::time_to_db(received_at.as_secs())?;
    let at = text::time_to_db(now.as_secs())?;
    sqlx::query(
        "INSERT INTO posts.media_keys (key_id, verifying_key, first_used_at)
         VALUES ($1, $2, $3) ON CONFLICT (key_id) DO NOTHING",
    )
    .bind(&media_key.key_id().as_bytes()[..])
    .bind(media_key.verifying_key().as_bytes())
    .bind(at)
    .execute(&mut *tx)
    .await?;
    let event = PostPublished {
        post_id: post_id.to_text(),
        account: text::hex(account.as_bytes()),
    };
    publish_event(&mut tx, &event)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    let seq = last
        .checked_add(1)
        .ok_or(Failure::Internal("the publication counter is full"))?;
    sqlx::query("UPDATE posts.publication_counter SET value = $1")
        .bind(seq)
        .execute(&mut *tx)
        .await?;
    hook!(env, PublishCounted);
    sqlx::query(
        "INSERT INTO posts.posts (post_id, account, received_at, published_at, seq, envelope,
                                  signer_key_id, record, media_key_id, request_key_id,
                                  request_signature, request_method, request_path,
                                  request_query, request_body_hash, request_body, manifest_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&account.as_bytes()[..])
    .bind(received)
    .bind(at)
    .bind(seq)
    .bind(post.as_bytes())
    .bind(&post.signer().as_bytes()[..])
    .bind(record.as_bytes())
    .bind(&media_key.key_id().as_bytes()[..])
    .bind(&caller.key_id().as_bytes()[..])
    .bind(request.signature)
    .bind(request.method)
    .bind(request.path)
    .bind(request.query)
    .bind(&ContentHash::of(request.body).as_bytes()[..])
    .bind(request.body)
    .bind(post.contents().manifest().map(|id| id.to_bytes().to_vec()))
    .execute(&mut *tx)
    .await?;
    hook!(env, PublishRecorded);
    tx.commit().await?;
    Ok(Outcome::Published(record.as_bytes().to_vec()))
}

/// The display hints of the originals of the manifest in `media`, if the
/// hub holds it.
async fn hints_of(
    conn: &mut PgConnection,
    records: &dyn ManifestRecords,
    media: &Media,
) -> Result<Vec<(ContentId, ImageHints)>, Failure> {
    let Media::Held { id, .. } = media else {
        return Ok(Vec::new());
    };
    Ok(records
        .image_hints(conn, std::slice::from_ref(id))
        .await?
        .into_iter()
        .filter(|object| object.manifest_id == *id)
        .map(|object| (object.content_id, object.hints))
        .collect())
}

/// The identity module's record `standing` of the device key `signer`,
/// or `None` if a hub key certificate the hub retained names that key id:
/// a verifier leaves such a device key out (section 10.3 of
/// `docs/protocol/directory.md`, step 5), so the post fails with
/// `wrong_signer` as for a key the hub has no record of. The caller holds
/// the configuration row, so the certificates this process loaded are the
/// retained ones.
fn signer_standing(
    hub: &dyn HubDirectory,
    signer: &KeyId,
    standing: Option<DeviceKeyRecord>,
) -> Option<DeviceKeyRecord> {
    let hub_keys = hub.certified_hub_keys(std::slice::from_ref(signer));
    standing.filter(|_| hub_keys.is_empty())
}

/// Checks that a verifier can use the media key that signed the stored
/// publication record `record` at `now`, by the rule the read path uses
/// ([`HubDirectory::check_hub_keys`]). Otherwise 503 `hub_key_unusable`:
/// the hub does not sign stored records again yet.
fn existing_signer_usable(
    hub: &dyn HubDirectory,
    record: &[u8],
    now: UnixTime,
) -> Result<(), Failure> {
    let signer = SignedPublication::from_bytes(record)
        .map_err(|_| Failure::Internal("a stored publication record does not parse"))?
        .signer_key_id();
    hub.check_hub_keys(&[signer], now)?;
    Ok(())
}

/// What a publication without a new record answers: a refusal, or the
/// record of the first publication.
enum Decision {
    Refuse(Failure),
    Existing(Vec<u8>),
    Publish,
}

/// What [`decide`] checks a post with besides the time: the standing of
/// its signing key, its manifest and the hints of the manifest's
/// originals.
struct Checked<'a> {
    standing: Option<&'a DeviceKeyRecord>,
    media: &'a Media,
    hints: &'a [(ContentId, ImageHints)],
}

fn decide(
    signed: &SignedPost,
    checked: Checked<'_>,
    account: &AccountId,
    received_at: UnixTime,
    now: UnixTime,
    earlier: Option<Earlier>,
) -> Decision {
    let (post, manifest) = match check::verify(
        signed,
        checked.standing,
        checked.media,
        account,
        received_at,
        now,
    ) {
        Ok(verified) => verified,
        Err(failure) => return Decision::Refuse(failure),
    };
    match earlier {
        Some(Earlier { deleted: true, .. }) => Decision::Refuse(Failure::refuse(
            Code::PostDeleted,
            "This post was deleted, and its id is never published again.",
        )),
        Some(Earlier {
            record: Some(record),
            ..
        }) => Decision::Existing(record),
        Some(Earlier { record: None, .. }) => {
            Decision::Refuse(Failure::Internal("a published post without a record"))
        }
        None => match check::publishable(&post, manifest.as_ref(), checked.hints) {
            Ok(()) => Decision::Publish,
            Err(failure) => Decision::Refuse(failure),
        },
    }
}

fn account_deleted() -> Failure {
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
}

/// Deletes the post `post_id` of `account`. Returns whether this call
/// deleted it: `false` if it was deleted before. Section 5.3: the request
/// passed the acceptance step, and the post's publication record must
/// name the account the request acts for, which the stored row does.
///
/// Locks the post id, then the account's standing, see the module docs.
///
/// # Errors
///
/// `post_not_found` if the hub never published the post id, or published
/// it for another account. The two answers are the same, so a deletion
/// tells nobody whether another account's post exists.
///
/// A post withheld for a moderation decision answers as a deleted one,
/// `false`, and keeps its row, marked `delete_on_lift`: a [`lift`] of the
/// withholding deletes it, and until then the hub keeps it for the
/// decision and a complaint against it.
/// `account_deleted` if the hub deleted the account.
pub(crate) async fn delete(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    post_id: &ContentId,
    env: &Env,
) -> Result<bool, Failure> {
    let mut tx = begin(pool).await?;
    lock_post(&mut tx, post_id).await?;
    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(account))
        .await?;
    if standings.contains(&Standing::Deleted) {
        return Err(account_deleted());
    }
    hook!(env, DeleteLocked);
    let row: Option<(Vec<u8>, bool, bool)> = sqlx::query_as(
        "SELECT account, deleted, withheld_by IS NOT NULL FROM posts.posts WHERE post_id = $1",
    )
    .bind(&post_id.to_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let (deleted, withheld) = match row {
        Some((owner, deleted, withheld)) if owner == account.as_bytes() => (deleted, withheld),
        _ => {
            return Err(Failure::refuse(
                Code::PostNotFound,
                "No post of this account has this id.",
            ));
        }
    };
    if withheld {
        // The post stays for the decision and a complaint against it; a
        // lifting of the withholding deletes it.
        sqlx::query("UPDATE posts.posts SET delete_on_lift = true WHERE post_id = $1")
            .bind(&post_id.to_bytes()[..])
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(false);
    }
    if deleted {
        return Ok(false);
    }
    delete_row(&mut tx, post_id, account).await?;
    tx.commit().await?;
    Ok(true)
}

/// Deletes the row of `post_id` of `account` as its author's deletion
/// does, with the cases [`lift`] recorded for it, and publishes
/// [`PostDeleted`], on the caller's transaction. The caller holds the post
/// id lock.
async fn delete_row(
    tx: &mut Transaction<'_, Postgres>,
    post_id: &ContentId,
    account: &AccountId,
) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE posts.posts
         SET deleted = true, envelope = NULL, signer_key_id = NULL, record = NULL,
             media_key_id = NULL, request_body = NULL, manifest_id = NULL,
             withheld_by = NULL, delete_on_lift = false
         WHERE post_id = $1",
    )
    .bind(&post_id.to_bytes()[..])
    .execute(&mut **tx)
    .await?;
    sqlx::query("DELETE FROM posts.lifted WHERE post_id = $1")
        .bind(&post_id.to_bytes()[..])
        .execute(&mut **tx)
        .await?;
    let event = PostDeleted {
        post_id: post_id.to_text(),
        account: text::hex(account.as_bytes()),
    };
    publish_event(tx, &event)
        .await
        .map(drop)
        .map_err(|_| Failure::Internal("publishing an event failed"))
}

/// A stored post that is not deleted, as a page or a read selects it,
/// and once [`servable`] passed it, its manifest.
pub(crate) struct Row {
    pub(crate) post_id: ContentId,
    pub(crate) account: AccountId,
    pub(crate) received_at: UnixTime,
    pub(crate) published_at: UnixTime,
    pub(crate) seq: u64,
    pub(crate) envelope: Vec<u8>,
    pub(crate) signer_key_id: KeyId,
    pub(crate) record: Vec<u8>,
    pub(crate) manifest_id: Option<ContentId>,
    pub(crate) manifest: Option<ServedManifest>,
}

type DbRow = (
    Vec<u8>,
    Vec<u8>,
    i64,
    i64,
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
);

/// The columns of a [`DbRow`], as a literal for `concat!`.
macro_rules! select_posts {
    () => {
        "SELECT post_id, account, received_at, published_at, seq, envelope,
                signer_key_id, record, manifest_id
         FROM posts.posts"
    };
}

fn row(db: DbRow) -> Result<Row, Failure> {
    let (post_id, account, received_at, published_at, seq, envelope, signer, record, manifest) = db;
    let missing = || Failure::Internal("a published post without its envelope or record");
    Ok(Row {
        post_id: text::post_id_from_db(&post_id)?,
        account: text::account_from_db(&account)?,
        received_at: UnixTime::from_secs(text::time_from_db(received_at)?),
        published_at: UnixTime::from_secs(text::time_from_db(published_at)?),
        seq: text::seq_from_db(seq)?,
        envelope: envelope.ok_or_else(missing)?,
        signer_key_id: text::key_id_from_db(&signer.ok_or_else(missing)?)?,
        record: record.ok_or_else(missing)?,
        manifest_id: manifest.map(|id| text::post_id_from_db(&id)).transpose()?,
        manifest: None,
    })
}

/// Whether the hub may serve a post of `account` received at
/// `received_at`, signed by the key whose record is `standing`: the key
/// acts for the account, and no revocation is recorded at or before the
/// receipt time (section 15).
pub(crate) fn may_serve(
    standing: Option<&DeviceKeyRecord>,
    account: &AccountId,
    received_at: UnixTime,
) -> bool {
    standing.is_some_and(|record| {
        record.account == *account && record.revoked_at.is_none_or(|r| r > received_at)
    })
}

/// The rows of `rows` the hub may serve, in their order: the key that
/// signed each acts for its account and has no revocation recorded at or
/// before its receipt time (section 15), and no hub key certificate this
/// process loaded names it (section 10.3 of `docs/protocol/directory.md`,
/// step 5). For a post with media the same holds for the key that signed
/// its manifest, at the manifest's receipt time, and the hub holds the
/// manifest's envelope. The directory answers decide again after the
/// snapshot, under the configuration check, where the loaded certificates
/// are the retained ones. Leaving such rows out here keeps the page and
/// its lookahead the same across read attempts.
///
/// A post whose manifest the hub no longer holds is withheld: no viewer
/// could verify it. The media module refuses to delete a manifest a post
/// names, so only an account's erasure can get there, and the account's
/// keys are gone by then too.
async fn servable(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    rows: Vec<Row>,
) -> Result<Vec<Row>, Failure> {
    let mut manifest_ids: Vec<ContentId> = rows.iter().filter_map(|row| row.manifest_id).collect();
    manifest_ids.sort_unstable();
    manifest_ids.dedup();
    let receipts: Vec<(ContentId, ManifestReceipt)> = if manifest_ids.is_empty() {
        Vec::new()
    } else {
        records.manifests(conn, &manifest_ids).await?
    };
    let receipt_of = |id: &ContentId| {
        receipts
            .iter()
            .find(|(manifest_id, _)| manifest_id == id)
            .map(|(_, receipt)| receipt)
    };
    let mut signers: Vec<KeyId> = rows
        .iter()
        .map(|row| row.signer_key_id)
        .chain(receipts.iter().map(|(_, receipt)| receipt.signer))
        .collect();
    signers.sort_unstable();
    signers.dedup();
    let standings = directory.device_keys(conn, &signers).await?;
    let hub_keys = hub.certified_hub_keys(&signers);
    let standing = |id: &KeyId| {
        standings
            .iter()
            .find(|(key, _)| key == id && !hub_keys.contains(id))
            .map(|(_, record)| record)
    };
    let mut kept = Vec::with_capacity(rows.len());
    for mut row in rows {
        if !may_serve(standing(&row.signer_key_id), &row.account, row.received_at) {
            continue;
        }
        if let Some(id) = row.manifest_id {
            let Some(receipt) = receipt_of(&id) else {
                continue;
            };
            let Some(envelope) = receipt.envelope.clone() else {
                continue;
            };
            if !may_serve(
                standing(&receipt.signer),
                &receipt.account,
                receipt.received_at,
            ) {
                continue;
            }
            row.manifest = Some(ServedManifest {
                id,
                envelope,
                signer_key_id: receipt.signer,
                received_at: receipt.received_at,
            });
        }
        kept.push(row);
    }
    Ok(kept)
}

/// What the media module holds about the manifests of a page: the display
/// hints of their originals, and their delisted objects, each by manifest
/// id.
#[derive(Default)]
struct MediaData {
    hints: Vec<ws_core::ObjectHints>,
    delisted: Vec<(ContentId, ContentId)>,
}

/// The [`MediaData`] of the manifests of `rows`, read in the caller's
/// snapshot.
async fn media_data(
    conn: &mut PgConnection,
    records: &dyn ManifestRecords,
    rows: &[Row],
) -> Result<MediaData, Failure> {
    let mut ids: Vec<ContentId> = rows
        .iter()
        .filter_map(|row| row.manifest.as_ref().map(|manifest| manifest.id))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(MediaData::default());
    }
    Ok(MediaData {
        hints: records.image_hints(conn, &ids).await?,
        delisted: records.delisted(conn, &ids).await?,
    })
}

/// The posts of `rows`, which [`servable`] passed, with what `media`
/// holds about their manifests.
fn served(rows: Vec<Row>, media: &MediaData) -> Result<Served, Failure> {
    let posts = rows
        .into_iter()
        .map(|row| {
            let media_key_id = SignedPublication::from_bytes(&row.record)
                .map_err(|_| Failure::Internal("a stored publication record does not parse"))?
                .signer_key_id();
            let own = row.manifest.as_ref().map(|manifest| manifest.id);
            Ok(ServedPost {
                post_id: row.post_id,
                envelope: row.envelope,
                record: row.record,
                seq: row.seq,
                signer_key_id: row.signer_key_id,
                media_key_id,
                account: row.account,
                received_at: row.received_at,
                manifest: row.manifest,
                hints: media
                    .hints
                    .iter()
                    .filter(|object| Some(object.manifest_id) == own)
                    .map(|object| (object.content_id, object.hints.clone()))
                    .collect(),
                delisted: media
                    .delisted
                    .iter()
                    .filter(|(manifest, _)| Some(*manifest) == own)
                    .map(|(_, object)| *object)
                    .collect(),
            })
        })
        .collect::<Result<_, Failure>>()?;
    Ok(Served { posts })
}

/// The post `post_id`, or `None` if
/// the hub may not serve it: never published, deleted, withheld for a
/// moderation decision, signed by a key revoked at or before its receipt
/// time, or of an account the hub deleted, in the read's snapshot, before
/// the erasure removed the row. The five are not told apart.
pub(crate) async fn read(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    standing: &dyn AccountStanding,
    post_id: &ContentId,
) -> Result<Option<Served>, Failure> {
    let mut tx = begin_read(pool).await?;
    let found: Option<DbRow> = sqlx::query_as(concat!(
        select_posts!(),
        " WHERE post_id = $1 AND NOT deleted AND withheld_by IS NULL"
    ))
    .bind(&post_id.to_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    serve_one(tx, directory, hub, records, standing, found).await
}

/// The post `post_id` of `author` that a moderation decision withheld,
/// with the id of the case that withheld it, or `None` if `author` has no
/// such post: never published, published and not withheld, deleted, of
/// another account, or one the hub may not serve for any reason [`read`]
/// names besides the decision. The cases are not told apart.
pub(crate) async fn read_withheld(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    standing: &dyn AccountStanding,
    author: &AccountId,
    post_id: &ContentId,
) -> Result<Option<(Served, [u8; 16])>, Failure> {
    let mut tx = begin_read(pool).await?;
    let case: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT withheld_by FROM posts.posts
         WHERE post_id = $1 AND account = $2 AND withheld_by IS NOT NULL",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&author.as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some(case) = case else {
        return Ok(None);
    };
    let case = <[u8; 16]>::try_from(case.as_slice())
        .map_err(|_| Failure::Internal("a stored case id is not 16 bytes"))?;
    let found: Option<DbRow> = sqlx::query_as(concat!(select_posts!(), " WHERE post_id = $1"))
        .bind(&post_id.to_bytes()[..])
        .fetch_optional(&mut *tx)
        .await?;
    let served = serve_one(tx, directory, hub, records, standing, found).await?;
    Ok(served.map(|served| (served, case)))
}

/// The post of the row `found`, read in the snapshot of `tx`, if the hub
/// may serve it: its account is not deleted, and [`servable`] keeps it.
async fn serve_one(
    mut tx: Transaction<'static, Postgres>,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    standing: &dyn AccountStanding,
    found: Option<DbRow>,
) -> Result<Option<Served>, Failure> {
    let Some(found) = found else {
        return Ok(None);
    };
    let found = row(found)?;
    let deleted = standing
        .deleted(&mut tx, std::slice::from_ref(&found.account))
        .await?;
    if !deleted.is_empty() {
        return Ok(None);
    }
    let rows = servable(&mut tx, directory, hub, records, vec![found]).await?;
    let media = media_data(&mut tx, records, &rows).await?;
    tx.commit().await?;
    if rows.is_empty() {
        return Ok(None);
    }
    served(rows, &media).map(Some)
}

/// The query of a page of a creator's posts or of the feed. For each
/// account `$1` names, it reads at most `$3` rows through the index
/// `posts_by_account_seq`, highest sequence number first, below the number
/// `$2`. Then it merges them and keeps the first `$3`. So one batch of a
/// page reads at most `$3` rows per account with one bounded index read
/// each, however long the accounts' histories are and however far down the
/// place is.
///
/// A post withheld for a moderation decision is left out like a deleted
/// one. Such rows stay in the index, which they pass as a filter: they are
/// few, since each needs a moderator's decision.
///
/// Both `ORDER BY` clauses are the rule's, see `Rule::sql_order`, and a
/// unit test holds them together. Without a cursor the page starts below
/// the largest `bigint`, which no sequence number reaches.
pub(crate) const PAGE_SQL: &str =
    "SELECT p.post_id, p.account, p.received_at, p.published_at, p.seq,
                p.envelope, p.signer_key_id, p.record, p.manifest_id
         FROM unnest($1::bytea[]) AS f(account)
         CROSS JOIN LATERAL (
             SELECT q.* FROM posts.posts q
             WHERE q.account = f.account AND NOT q.deleted AND q.withheld_by IS NULL
                 AND q.seq < $2
             ORDER BY q.seq DESC
             LIMIT $3
         ) p
         ORDER BY p.seq DESC
         LIMIT $3";

/// The place above every post: the largest `bigint`, which the table's
/// check keeps every sequence number below.
const TOP: u64 = i64::MAX.unsigned_abs();

/// The most rows one batch of a page reads. See [`page`].
const MAX_BATCH: i64 = 1024;

/// One page of at most `limit` posts of `accounts` below the sequence
/// number `before`, or from the top without it, in the order of the rule,
/// with only posts the hub may serve. `follows` is the reader's follow
/// graph for a list built from it.
///
/// The page, its end and the post after it depend on servable rows only,
/// so a withheld row and a deleted row give the same page. The page scans
/// the rows below the cursor in batches, in the order of the rule, drops
/// the withheld ones by the key directory, and goes on until it holds
/// `limit + 1` servable rows or the rows end. The first `limit` are the
/// page. The extra one tells that the list goes on and what comes next,
/// and the cursor names the last post of the page, which the hub serves.
///
/// The first batch reads `limit + 1` rows, and each further batch twice as
/// many as the one before, up to [`MAX_BATCH`]. Each batch is one query,
/// with one bounded index read per account, and one key directory lookup.
/// A page whose rows are all servable takes one batch. A withheld row can
/// make it take another, which reads every account again: with `limit` 20
/// and the first row withheld, the page reads a batch of 21 and one of 42.
/// Nothing but the rows bounds the number of batches, so a run of withheld
/// rows makes the work of a page that passes it grow with the run.
///
/// A post is withheld only when its key's revocation is recorded in the
/// second of its receipt time, since R is never before it (see the module
/// docs). A revocation is signed by the account's root key, or by the
/// device key itself as a sign-out. So only a holder of the account's keys
/// can make a run, and only of that account's posts: it publishes posts and
/// revokes the key that signed them within one second, once per key. The
/// pages of the account's list and of its followers' feeds pay for it.
#[expect(
    clippy::too_many_arguments,
    reason = "one per collaborator: connection, records, page"
)]
async fn page(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    accounts: &[AccountId],
    follows: Option<Vec<AccountId>>,
    before: Option<u64>,
    limit: u32,
) -> Result<Page, Failure> {
    let ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
    let mut below = before.unwrap_or(TOP);
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut batch = i64::from(limit) + 1;
    let mut rows: Vec<Row> = Vec::with_capacity(take + 1);
    loop {
        let selected: Vec<DbRow> = sqlx::query_as(PAGE_SQL)
            .bind(&ids)
            .bind(text::seq_to_db(below)?)
            .bind(batch)
            .fetch_all(&mut *conn)
            .await?;
        let ended = i64::try_from(selected.len()).unwrap_or(i64::MAX) < batch;
        let selected: Vec<Row> = selected.into_iter().map(row).collect::<Result<_, _>>()?;
        if let Some(last) = selected.last() {
            below = last.seq;
        }
        rows.extend(servable(conn, directory, hub, records, selected).await?);
        if rows.len() > take || ended {
            break;
        }
        batch = (batch * 2).min(MAX_BATCH);
    }
    let following = rows.get(take).map(|row| row.seq);
    let following_post = rows.get(take).map(|row| Eligibility {
        account: row.account,
        signer_key_id: row.signer_key_id,
        received_at: row.received_at,
        manifest: row
            .manifest
            .as_ref()
            .map(|manifest| (manifest.signer_key_id, manifest.received_at)),
    });
    rows.truncate(take);
    let media = media_data(conn, records, &rows).await?;

    // The rule's function decides the order of what was selected.
    let ordered = RULE.order(OrderingInput {
        posts: rows
            .iter()
            .map(|row| PostAttributes {
                post_id: row.post_id,
                account: row.account,
                published_at: row.published_at,
                seq: row.seq,
            })
            .collect(),
        follows,
        seed: [0; 32],
    });
    let mut sorted = Vec::with_capacity(ordered.len());
    for attributes in ordered {
        if let Some(index) = rows
            .iter()
            .position(|row| row.post_id == attributes.post_id)
        {
            sorted.push(rows.swap_remove(index));
        }
    }
    Ok(Page {
        served: served(sorted, &media)?,
        following,
        following_post,
    })
}

/// One page of the posts of `account`, newest first, below the sequence
/// number `before`. Empty, as for an account without posts, when the hub
/// deleted the account, in the page's snapshot.
#[expect(
    clippy::too_many_arguments,
    reason = "one per collaborator: pool, records, page"
)]
pub(crate) async fn account_page(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    standing: &dyn AccountStanding,
    account: &AccountId,
    before: Option<u64>,
    limit: u32,
) -> Result<Page, Failure> {
    let mut tx = begin_page(pool).await?;
    let deleted = standing
        .deleted(&mut tx, std::slice::from_ref(account))
        .await?;
    if !deleted.is_empty() {
        tx.commit().await?;
        return Ok(Page {
            served: Served { posts: Vec::new() },
            following: None,
            following_post: None,
        });
    }
    let page = page(
        &mut tx,
        directory,
        hub,
        records,
        &[*account],
        None,
        before,
        limit,
    )
    .await?;
    tx.commit().await?;
    Ok(page)
}

/// One page of the following feed of `reader`: the posts of the accounts
/// it follows when the page is read, newest first, below the sequence
/// number `before`. Returns the page and the highest sequence number its
/// snapshot sees, the mark of a page read without a cursor. That is the
/// counter's value, the latest publication of the whole hub, also when
/// that publication is withheld, deleted or of an account the reader does
/// not follow.
///
/// Refuses a reader the hub deleted, and leaves out the posts of followed
/// accounts the hub deleted, both in the page's snapshot.
#[expect(
    clippy::too_many_arguments,
    reason = "one per collaborator: pool, records, page"
)]
pub(crate) async fn feed_page(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    graph: &dyn FollowGraph,
    standing: &dyn AccountStanding,
    reader: &AccountId,
    before: Option<u64>,
    limit: u32,
) -> Result<(Page, u64), Failure> {
    let mut tx = begin_page(pool).await?;
    let deleted = standing
        .deleted(&mut tx, std::slice::from_ref(reader))
        .await?;
    if !deleted.is_empty() {
        return Err(account_deleted());
    }
    // The follow graph keeps the edges of a deleted account until the
    // social module's erasure removes them. The page leaves out every
    // account deleted in its own snapshot, before it reads any post.
    let follows = graph.following(&mut tx, reader).await?;
    let gone = standing.deleted(&mut tx, &follows).await?;
    let follows: Vec<AccountId> = follows
        .into_iter()
        .filter(|account| !gone.contains(account))
        .collect();
    let mark: i64 = sqlx::query_scalar("SELECT value FROM posts.publication_counter")
        .fetch_one(&mut *tx)
        .await?;
    let mark = text::seq_from_db(mark)?;
    let page = page(
        &mut tx,
        directory,
        hub,
        records,
        &follows,
        Some(follows.clone()),
        before,
        limit,
    )
    .await?;
    tx.commit().await?;
    Ok((page, mark))
}

/// The advisory lock class for the explore draw, "expl" in ASCII. A
/// draw of period P takes `pg_advisory_xact_lock(EXPLORE_LOCK_CLASS, P)`
/// so two first requests of the same period serialise.
const EXPLORE_LOCK_CLASS: i32 = 0x6578_706c;

/// The candidate query of the explore draw: light rows (post id, account,
/// seq) from the window `[window_start, period_start)`, at most
/// [`EXPLORE_POSTS_PER_ACCOUNT`] per account (newest first). It reads
/// through `posts_by_published_at`. All candidates are returned; the
/// caller orders by BLAKE3(seed, post id) and keeps the first
/// [`EXPLORE_MAX_SAMPLE`].
const EXPLORE_CANDIDATES_SQL: &str = "SELECT p.post_id, p.account, p.seq
     FROM (
         SELECT q.post_id, q.account, q.seq,
                ROW_NUMBER() OVER (PARTITION BY q.account ORDER BY q.seq DESC) AS rn
         FROM posts.posts q
         WHERE q.published_at >= $1 AND q.published_at < $2
             AND NOT q.deleted AND q.withheld_by IS NULL
     ) p
     WHERE p.rn <= $3";

/// A light candidate row for the explore draw.
struct CandidateRow {
    post_id: ContentId,
    account: AccountId,
    seq: u64,
}

/// Draws the explore sample for the current period if it has not been
/// drawn yet, and returns the period number. A request first checks the
/// read path without a lock; only on a miss does it open a write
/// transaction with the advisory lock, check again and draw. The seed is
/// 32 random bytes from the operating system, used once for the shuffle
/// and dropped. It is not stored, logged or served. After the draw,
/// periods older than the one before the current are deleted.
pub(crate) async fn draw_explore(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    standing: &dyn AccountStanding,
    env: &Env,
) -> Result<u64, Failure> {
    use crate::ordering::{
        EXPLORE_MAX_SAMPLE, EXPLORE_POSTS_PER_ACCOUNT, EXPLORE_WINDOW_SECS, OrderingInput,
        PostAttributes, Rule, explore_period,
    };

    // Read the clock to determine the period.
    let mut read_tx = begin_read(pool).await?;
    let now = directory.peek_hub_clock(&mut read_tx).await?;
    let now_secs = now.as_secs();
    let period = explore_period(now_secs);
    let period_i64 = i64::try_from(period)
        .map_err(|_| Failure::Internal("the explore period does not fit in i64"))?;

    // Fast path: if the period is already drawn, return without a lock.
    let already: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM posts.explore_draws WHERE period = $1)")
            .bind(period_i64)
            .fetch_one(&mut *read_tx)
            .await?;
    read_tx.commit().await?;
    if already {
        return Ok(period);
    }

    // Slow path: take the advisory lock and draw.
    let mut tx = begin(pool).await?;

    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(EXPLORE_LOCK_CLASS)
        .bind(i32::try_from(period & 0x7FFF_FFFF).unwrap_or(0))
        .execute(&mut *tx)
        .await?;

    // Another request may have drawn while we waited for the lock.
    let already: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM posts.explore_draws WHERE period = $1)")
            .bind(period_i64)
            .fetch_one(&mut *tx)
            .await?;
    if already {
        tx.commit().await?;
        return Ok(period);
    }

    let period_start = period.saturating_mul(crate::ordering::EXPLORE_PERIOD_SECS);
    let window_start = period_start.saturating_sub(EXPLORE_WINDOW_SECS);
    let window_start_db = text::time_to_db(window_start)?;
    let period_start_db = text::time_to_db(period_start)?;

    // Read all light candidate rows from the window.
    let selected: Vec<(Vec<u8>, Vec<u8>, i64)> = sqlx::query_as(EXPLORE_CANDIDATES_SQL)
        .bind(window_start_db)
        .bind(period_start_db)
        .bind(i64::from(EXPLORE_POSTS_PER_ACCOUNT))
        .fetch_all(&mut *tx)
        .await?;

    let candidates: Vec<CandidateRow> = selected
        .into_iter()
        .map(|(post_id, account, seq)| {
            Ok(CandidateRow {
                post_id: text::post_id_from_db(&post_id)?,
                account: text::account_from_db(&account)?,
                seq: text::seq_from_db(seq)?,
            })
        })
        .collect::<Result<_, Failure>>()?;

    // Filter deleted accounts.
    let mut accounts: Vec<AccountId> = candidates.iter().map(|r| r.account).collect();
    accounts.sort_unstable();
    accounts.dedup();
    let gone = standing.deleted(&mut tx, &accounts).await?;
    let candidates: Vec<CandidateRow> = candidates
        .into_iter()
        .filter(|r| !gone.contains(&r.account))
        .collect();

    // Draw 32 random bytes from the OS. The seed is used once and
    // dropped: it is not stored, logged or served.
    let seed: [u8; 32] =
        ws_crypto::random_bytes().map_err(|_| Failure::Internal("the random source failed"))?;

    // Order by the rule and keep the first EXPLORE_MAX_SAMPLE.
    let attributes: Vec<PostAttributes> = candidates
        .iter()
        .map(|r| PostAttributes {
            post_id: r.post_id,
            account: r.account,
            published_at: UnixTime::from_secs(0),
            seq: r.seq,
        })
        .collect();
    let mut ordered = Rule::ExploreSample.order(OrderingInput {
        posts: attributes,
        follows: None,
        seed,
    });
    ordered.truncate(usize::try_from(EXPLORE_MAX_SAMPLE).unwrap_or(usize::MAX));

    hook!(env, ExploreChosen);
    // Mark the period as drawn.
    sqlx::query("INSERT INTO posts.explore_draws (period) VALUES ($1)")
        .bind(period_i64)
        .execute(&mut *tx)
        .await?;

    // An erasure may have removed a chosen post since, or hold its row
    // now. Such a post is left out: the lock keeps the others until the
    // commit, and skipping a held row never waits for the erasure, which
    // locks its rows in another order.
    if !ordered.is_empty() {
        let positions: Vec<i32> = (0..ordered.len())
            .map(|i| i32::try_from(i).unwrap_or(i32::MAX))
            .collect();
        let post_ids: Vec<Vec<u8>> = ordered
            .iter()
            .map(|a| a.post_id.to_bytes().to_vec())
            .collect();
        sqlx::query(
            "INSERT INTO posts.explore_sample (period, position, post_id)
             SELECT $1, c.position, c.post_id
             FROM unnest($2::integer[], $3::bytea[]) AS c (position, post_id)
             JOIN (SELECT post_id FROM posts.posts WHERE post_id = ANY($3)
                   FOR KEY SHARE SKIP LOCKED) AS kept USING (post_id)",
        )
        .bind(period_i64)
        .bind(&positions)
        .bind(&post_ids)
        .execute(&mut *tx)
        .await?;
    }

    // Delete old periods (older than the one before the current).
    let keep_since = period.saturating_sub(1);
    let keep_since_i64 = i64::try_from(keep_since).unwrap_or(0);
    sqlx::query("DELETE FROM posts.explore_draws WHERE period < $1")
        .bind(keep_since_i64)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok(period)
}

/// One page of the explore sample with the position its cursor names.
pub(crate) struct ExplorePage {
    pub(crate) page: Page,
    /// The position of the last post on the page when a servable post
    /// follows it, or `None` when the page reached the end of the
    /// period's stored rows.
    pub(crate) last_position: Option<i32>,
}

/// The explore page query: stored sample rows joined to their posts. A
/// deleted or withheld post is left out by the join, so the query
/// returns only rows the SQL checks pass; the caller then applies key
/// standing and account standing.
const EXPLORE_PAGE_SQL: &str = "SELECT s.position,
            p.post_id, p.account, p.received_at, p.published_at, p.seq,
            p.envelope, p.signer_key_id, p.record, p.manifest_id
     FROM posts.explore_sample s
     JOIN posts.posts p ON p.post_id = s.post_id
        AND NOT p.deleted AND p.withheld_by IS NULL
     WHERE s.period = $1 AND s.position >= $2
     ORDER BY s.position
     LIMIT $3";

/// How many stored rows the explore_sample scan can hold: the total
/// count of a period's rows is bounded by the draw. The page reads
/// batches that double from `limit + 1` up to this cap, as `page` does
/// with [`MAX_BATCH`].
const EXPLORE_MAX_BATCH: i64 = 1024;

/// One page of the explore sample from the stored rows, filling past
/// rows the read-time checks drop. Reads positions after `offset` in
/// the current period, joined to the posts table, with the same
/// eligibility checks every public read applies. A post that no longer
/// may be served is left out and the walk continues after it. The page
/// reads in batches that double from `limit + 1`, as `page` does, so a
/// request whose rows are all servable reads one batch, and a run of
/// ineligible rows makes it read more. It reads on until it holds one
/// servable post more than the page or the period's stored rows end, so
/// a page is short or empty only at the end of the sample, and only a
/// full page that a servable post follows carries a cursor: the position
/// of its last post.
#[expect(
    clippy::too_many_arguments,
    reason = "one per collaborator: pool, records, page"
)]
pub(crate) async fn explore_page(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    standing: &dyn AccountStanding,
    period: u64,
    offset: u32,
    limit: u32,
) -> Result<ExplorePage, Failure> {
    let period_i64 = i64::try_from(period)
        .map_err(|_| Failure::Internal("the explore period does not fit in i64"))?;
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut batch = i64::from(limit).saturating_add(1);
    let mut scan_from = i32::try_from(offset).unwrap_or(i32::MAX);
    let mut rows: Vec<(i32, Row)> = Vec::with_capacity(take.saturating_add(1));
    let mut exhausted = false;

    let mut tx = begin_page(pool).await?;

    type ExploreRow = (
        i32,
        Vec<u8>,
        Vec<u8>,
        i64,
        i64,
        i64,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
    );

    loop {
        let selected: Vec<ExploreRow> = sqlx::query_as(EXPLORE_PAGE_SQL)
            .bind(period_i64)
            .bind(scan_from)
            .bind(batch)
            .fetch_all(&mut *tx)
            .await?;
        let returned = i64::try_from(selected.len()).unwrap_or(i64::MAX);
        if returned < batch {
            exhausted = true;
        }
        if let Some(&(pos, ..)) = selected.last() {
            scan_from = pos.saturating_add(1);
        }
        let positions: Vec<i32> = selected.iter().map(|r| r.0).collect();
        let batch_rows: Vec<Row> = selected
            .into_iter()
            .map(
                |(
                    _,
                    post_id,
                    account,
                    received_at,
                    published_at,
                    seq,
                    envelope,
                    signer,
                    record,
                    manifest,
                )| {
                    row((
                        post_id,
                        account,
                        received_at,
                        published_at,
                        seq,
                        envelope,
                        signer,
                        record,
                        manifest,
                    ))
                },
            )
            .collect::<Result<_, _>>()?;

        // Track post ids before filtering to map positions.
        let ids_before: Vec<ContentId> = batch_rows.iter().map(|r| r.post_id).collect();

        // Key standing checks.
        let mut kept = servable(&mut tx, directory, hub, records, batch_rows).await?;

        // Account standing checks.
        let mut accts: Vec<AccountId> = kept.iter().map(|r| r.account).collect();
        accts.sort_unstable();
        accts.dedup();
        let gone = standing.deleted(&mut tx, &accts).await?;
        kept.retain(|r| !gone.contains(&r.account));

        // Rebuild positions for kept rows.
        let kept_ids: std::collections::HashSet<ContentId> =
            kept.iter().map(|r| r.post_id).collect();
        let mut pos_iter = positions
            .iter()
            .zip(ids_before.iter())
            .filter(|(_, id)| kept_ids.contains(id))
            .map(|(pos, _)| *pos);
        for r in kept {
            if let Some(p) = pos_iter.next() {
                rows.push((p, r));
            }
        }

        if rows.len() > take || exhausted {
            break;
        }
        batch = (batch.saturating_mul(2)).min(EXPLORE_MAX_BATCH);
    }

    let following = rows.get(take).map(|(_, r)| r.seq);
    let following_post = rows.get(take).map(|(_, r)| Eligibility {
        account: r.account,
        signer_key_id: r.signer_key_id,
        received_at: r.received_at,
        manifest: r
            .manifest
            .as_ref()
            .map(|m| (m.signer_key_id, m.received_at)),
    });

    // The loop ends with one servable row more than the page, or at the
    // end of the stored rows. In the first case the sample goes on and
    // the cursor is the position of the last row on the page; in the
    // second there is no cursor.
    let cursor_position = if rows.len() > take {
        rows.get(take.saturating_sub(1)).map(|(p, _)| *p)
    } else {
        None
    };

    let page_rows: Vec<Row> = rows.into_iter().take(take).map(|(_, r)| r).collect();
    let media = media_data(&mut tx, records, &page_rows).await?;
    tx.commit().await?;

    Ok(ExplorePage {
        page: Page {
            served: served(page_rows, &media)?,
            following,
            following_post,
        },
        last_position: cursor_position,
    })
}

/// The manifest that the post `post_id` names, if it is not deleted,
/// also a post withheld for a moderation decision. Locks nothing.
pub(crate) async fn post_manifest(
    conn: &mut PgConnection,
    post_id: &ContentId,
) -> Result<Option<ContentId>, Failure> {
    let id: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT manifest_id FROM posts.posts WHERE post_id = $1 AND NOT deleted",
    )
    .bind(&post_id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?
    .flatten();
    id.map(|id| {
        ContentId::from_bytes(&id)
            .map_err(|_| Failure::Internal("a manifest id that does not parse"))
    })
    .transpose()
}

/// Whether a post that is not deleted names `manifest_id`, also a post
/// withheld for a moderation decision, which keeps its manifest. Locks
/// nothing, see [`ws_core::ManifestUsers`] for why that suffices.
pub(crate) async fn names_manifest(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM posts.posts WHERE manifest_id = $1 AND NOT deleted)",
    )
    .bind(&manifest_id.to_bytes()[..])
    .fetch_one(&mut *conn)
    .await
}

/// Takes the advisory lock of `post_id` shared for the rest of the
/// transaction, see [`ws_core::PublishedPosts::lock_post`], and returns
/// the post's account if the hub published the post, did not delete it
/// and does not withhold it. The publication and the deletion of a post take the same lock
/// exclusively, so they wait for this one, and it waits for them.
pub(crate) async fn lock_published(
    conn: &mut PgConnection,
    post_id: &ContentId,
) -> Result<Option<AccountId>, Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared($1, $2)")
        .bind(POST_LOCK_CLASS)
        .bind(post_lock_key(post_id))
        .execute(&mut *conn)
        .await?;
    let account: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM posts.posts
             WHERE post_id = $1 AND NOT deleted AND withheld_by IS NULL",
    )
    .bind(&post_id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    account
        .map(|bytes| text::account_from_db(&bytes))
        .transpose()
}

/// The accounts of the posts of `post_ids` that the hub published, did
/// not delete and does not withhold. Locks nothing.
pub(crate) async fn published_accounts(
    conn: &mut PgConnection,
    post_ids: &[ContentId],
) -> Result<Vec<(ContentId, AccountId)>, Failure> {
    let ids: Vec<Vec<u8>> = post_ids.iter().map(|id| id.to_bytes().to_vec()).collect();
    let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT post_id, account FROM posts.posts
         WHERE post_id = ANY($1) AND NOT deleted AND withheld_by IS NULL",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    rows.iter()
        .map(|(post_id, account)| {
            Ok((
                text::post_id_from_db(post_id)?,
                text::account_from_db(account)?,
            ))
        })
        .collect()
}

// Moderation.

/// Withholds the post `post_id` for the decision of the case `case_id`,
/// on the caller's transaction: no route serves it and [`lock_published`]
/// finds it no more. The post keeps its envelope, record and manifest.
/// Takes the post id lock, so a deletion, a like or a comment of the post
/// waits for it or it for them. A deleted post stays deleted, and a
/// withheld one keeps the case that withheld it first, so a second call
/// changes nothing, nor does a call for any case whose withholding of the
/// post [`lift`] lifted, however many cases came after it. Returns whether
/// the post is withheld now: false when no post that is not deleted has
/// this id, or this case's withholding was lifted.
pub(crate) async fn withhold(
    conn: &mut PgConnection,
    post_id: &ContentId,
    case_id: [u8; 16],
) -> Result<bool, Failure> {
    lock_post(conn, post_id).await?;
    let withheld = sqlx::query(
        "UPDATE posts.posts SET withheld_by = coalesce(withheld_by, $2)
         WHERE post_id = $1 AND NOT deleted
           AND NOT EXISTS (SELECT FROM posts.lifted WHERE post_id = $1 AND case_id = $2)",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&case_id[..])
    .execute(&mut *conn)
    .await?
    .rows_affected();
    Ok(withheld > 0)
}

/// Lifts the withholding of `post_id` by the case `case_id`, on the
/// caller's transaction, and records the case, so that [`withhold`] for it
/// changes nothing from then on. A post its author deleted while it was
/// withheld is deleted now, with [`PostDeleted`]; any other is served
/// again. Takes the post id lock, as [`withhold`]. A post this case does
/// not withhold, deleted or gone with its account, stays as it is, so a
/// second call changes nothing.
pub(crate) async fn lift(
    tx: &mut Transaction<'_, Postgres>,
    post_id: &ContentId,
    case_id: [u8; 16],
) -> Result<(), Failure> {
    lock_post(tx, post_id).await?;
    let id = &post_id.to_bytes()[..];
    let lifted: Option<(Vec<u8>, bool)> = sqlx::query_as(
        "SELECT account, withheld_by IS NOT DISTINCT FROM $2 AND delete_on_lift
         FROM posts.posts WHERE post_id = $1 AND NOT deleted",
    )
    .bind(id)
    .bind(&case_id[..])
    .fetch_optional(&mut **tx)
    .await?;
    if lifted.is_some() {
        sqlx::query("INSERT INTO posts.lifted VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(id)
            .bind(&case_id[..])
            .execute(&mut **tx)
            .await?;
    }
    match lifted {
        Some((account, true)) => delete_row(tx, post_id, &text::account_from_db(&account)?).await,
        Some((_, false)) => {
            sqlx::query(
                "UPDATE posts.posts SET withheld_by = NULL WHERE post_id = $1 AND withheld_by = $2",
            )
            .bind(id)
            .bind(&case_id[..])
            .execute(&mut **tx)
            .await?;
            Ok(())
        }
        None => Ok(()),
    }
}

// Account deletion.

/// How many rows one batch of [`erase`] deletes at most.
pub(crate) const ERASE_BATCH: i64 = 100;

/// Removes every row of `account`, which the hub deleted: its posts and
/// its deleted post ids with everything stored with them, the publication
/// records and requests included. Publishes nothing. Keeps the hub media
/// keys, which belong to the hub.
///
/// Works in batches of at most [`ERASE_BATCH`] rows, each its own
/// transaction, first the posts that are not deleted, through
/// `posts_by_account_seq`, then the deleted ones, through
/// `posts_deleted_by_account_seq`. Each batch only deletes, so the handler
/// is idempotent, and after a crash the next delivery goes on with the
/// rows that are left.
///
/// The deleted post ids go too. Section 12.1 keeps them so that the hub
/// never publishes one again, and that holds without them: a publication
/// needs an accepted request of the post's account, and the hub accepts no
/// request of a deleted account again (identity section 9.5).
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let id = &account.as_bytes()[..];
    for sql in [
        "DELETE FROM posts.posts WHERE post_id IN (
             SELECT post_id FROM posts.posts WHERE account = $1 AND NOT deleted
             ORDER BY seq DESC LIMIT $2)",
        "DELETE FROM posts.posts WHERE post_id IN (
             SELECT post_id FROM posts.posts WHERE account = $1 AND deleted
             ORDER BY seq LIMIT $2)",
    ] {
        loop {
            let mut tx = begin(pool).await?;
            let deleted = sqlx::query(sql)
                .bind(id)
                .bind(ERASE_BATCH)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            tx.commit().await?;
            if deleted < ERASE_BATCH.unsigned_abs() {
                break;
            }
        }
    }
    Ok(())
}

// The account export.

/// How many rows one export query reads at most.
pub(crate) const EXPORT_PAGE: i64 = 100;

/// The publication request stored with a post, as the first accepted
/// request carried it. A deleted post keeps all but the body.
pub(crate) struct StoredRequest {
    pub(crate) key_id: Vec<u8>,
    pub(crate) signature: Vec<u8>,
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) query: String,
    pub(crate) body_hash: Vec<u8>,
    pub(crate) body: Option<Vec<u8>>,
}

/// What a post that is not deleted stores besides its request: the
/// envelope, its signer's key id, the record and the hub media key that
/// signed it.
pub(crate) struct Published {
    pub(crate) envelope: Vec<u8>,
    pub(crate) signer_key_id: Vec<u8>,
    pub(crate) record: Vec<u8>,
    pub(crate) media_key_id: Vec<u8>,
}

/// One row of the account for the export, deleted or not.
pub(crate) struct ExportRow {
    pub(crate) post_id: ContentId,
    pub(crate) seq: u64,
    pub(crate) received_at: u64,
    pub(crate) published_at: u64,
    /// `None` for a deleted post.
    pub(crate) published: Option<Published>,
    pub(crate) request: StoredRequest,
}

type ExportDbRow = (
    Vec<u8>,
    i64,
    i64,
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Vec<u8>,
    Vec<u8>,
    String,
    String,
    String,
    Vec<u8>,
    Option<Vec<u8>>,
);

/// The columns of an [`ExportDbRow`], as a literal for `concat!`.
macro_rules! select_export {
    () => {
        "SELECT post_id, seq, received_at, published_at, envelope, signer_key_id, record,
                media_key_id, request_key_id, request_signature, request_method,
                request_path, request_query, request_body_hash, request_body
         FROM posts.posts"
    };
}

/// One page of the account's rows for the export, oldest first by
/// sequence number, after the number `after`: the posts that are not
/// deleted, or with `deleted` the deleted ones. Each kind reads through
/// its own index.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    deleted: bool,
    after: u64,
) -> Result<Vec<ExportRow>, Failure> {
    let sql = if deleted {
        concat!(
            select_export!(),
            " WHERE account = $1 AND deleted AND seq > $2 ORDER BY seq LIMIT $3"
        )
    } else {
        concat!(
            select_export!(),
            " WHERE account = $1 AND NOT deleted AND seq > $2 ORDER BY seq LIMIT $3"
        )
    };
    let rows: Vec<ExportDbRow> = sqlx::query_as(sql)
        .bind(&account.as_bytes()[..])
        .bind(text::seq_to_db(after)?)
        .bind(EXPORT_PAGE)
        .fetch_all(&mut *conn)
        .await?;
    rows.into_iter().map(export_row).collect()
}

fn export_row(db: ExportDbRow) -> Result<ExportRow, Failure> {
    let (
        post_id,
        seq,
        received_at,
        published_at,
        envelope,
        signer,
        record,
        media_key,
        key_id,
        signature,
        method,
        path,
        query,
        body_hash,
        body,
    ) = db;
    let published = match (envelope, signer, record, media_key) {
        (Some(envelope), Some(signer_key_id), Some(record), Some(media_key_id)) => {
            Some(Published {
                envelope,
                signer_key_id,
                record,
                media_key_id,
            })
        }
        (None, None, None, None) => None,
        _ => return Err(Failure::Internal("a post with only part of its record")),
    };
    Ok(ExportRow {
        post_id: text::post_id_from_db(&post_id)?,
        seq: text::seq_from_db(seq)?,
        received_at: text::time_from_db(received_at)?,
        published_at: text::time_from_db(published_at)?,
        published,
        request: StoredRequest {
            key_id,
            signature,
            method,
            path,
            query,
            body_hash,
            body,
        },
    })
}

/// [`EXPORT_PAGE`] as a length.
pub(crate) fn export_page_len() -> usize {
    usize::try_from(EXPORT_PAGE).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn a_page_is_selected_in_the_order_of_the_rule() {
        let sql = RULE.sql_order().expect("NewestFirst has an SQL order");
        let order = |table: &str| {
            let terms: Vec<String> = sql
                .split(", ")
                .map(|term| format!("{table}.{term}"))
                .collect();
            format!("ORDER BY {}\n", terms.join(", "))
        };
        assert!(PAGE_SQL.contains(&order("q")), "{PAGE_SQL}");
        assert!(PAGE_SQL.contains(&order("p")), "{PAGE_SQL}");
    }

    #[test]
    fn a_revocation_at_the_receipt_time_stops_serving() {
        let account = AccountId::from_bytes([1; 16]);
        let standing = |revoked_at: Option<u64>| DeviceKeyRecord {
            account,
            key: Vec::new(),
            revoked_at: revoked_at.map(UnixTime::from_secs),
        };
        let at = UnixTime::from_secs(100);
        assert!(may_serve(Some(&standing(None)), &account, at));
        assert!(may_serve(Some(&standing(Some(101))), &account, at));
        assert!(!may_serve(Some(&standing(Some(100))), &account, at));
        assert!(!may_serve(Some(&standing(Some(99))), &account, at));
        assert!(!may_serve(None, &account, at));
        let other = AccountId::from_bytes([2; 16]);
        assert!(!may_serve(Some(&standing(None)), &other, at));
    }
}
