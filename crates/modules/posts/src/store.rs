//! The module's records: published posts, deleted post ids and the hub
//! media keys that signed records. Every query of the module's schema
//! lives here. Another module's records are read only through the
//! [`KeyDirectory`], the [`FollowGraph`], the [`ManifestRecords`] and the
//! [`Pages`] of `ws-core`, on the same connection.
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
//! 3. for a post that names an organisation the caller may publish for, the
//!    standing of the caller and of the organisation, then the organisation's
//!    row, all shared, through [`ws_core::may_act`]: a role ends and an
//!    organisation closes before the publication or after it. For a post
//!    that names the pages it shows on, the standing of a caller who publishes
//!    for themselves, then the rows of that organisation and of that project,
//!    shared ([`places::lock_new`]): a page ends before the publication or
//!    after it. With them the project that a paid part takes public
//!    ([`ws_core::lock_projects_to_publish`]). Then the shared lock on the
//!    post's signing key and the manifest's, and for an organisation on the key
//!    that asked, in ascending key id order, through [`KeyDirectory::lock_device_key`],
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
//! - A deletion of a post takes the post id lock, for an organisation what
//!   step 3 takes before the keys, then the shared lock on
//!   its account's standing through [`AccountStanding::lock_standing`],
//!   which an account deletion waits for.
//! - A request that places a post or takes it off a page ([`place`],
//!   [`detach`]) takes the post id lock, the standing of the caller, then the
//!   rows of the organisation and of the project, shared. No transaction that
//!   holds one of those rows waits for a post's row, so the post's own row can
//!   come before or after them.
//! - A curator who changes a collection ([`collections::save`]) takes the post id
//!   locks of its posts shared, in ascending key order, the standing of their
//!   accounts, then the advisory lock of the collections, which only changes of
//!   collections take, and the staff log last. Every other transaction with a post id
//!   lock holds one alone, so none waits for a second while this one waits. An
//!   author who keeps a post out of them ([`collections::keep_out`]) takes its post
//!   id lock, the standing of the caller and of the organisation, and the lock of
//!   the collections, and the same without a post for all of them
//!   ([`collections::keep_all_out`]).
//! - A withholding for a moderation decision ([`withhold`]) takes the
//!   post id lock and then only the post's row. The moderation module
//!   calls it through [`ws_core::PublishedPosts::withhold`] in its
//!   decision, before it locks the case row and the staff log, which no
//!   transaction of this module takes; the handler of an event from
//!   before that runs it alone. Lifting it ([`lift`]) takes the same
//!   locks, through [`ws_core::PublishedPosts::lift`] in the moderation
//!   module's decision of a complaint, before its complaint row and the
//!   staff log.
//! - The task that stores the words of older posts ([`index`]) locks one post's
//!   row for one statement, and nothing else.
//! - A like of the social module takes the post id lock shared, through
//!   [`ws_core::PublishedPosts::lock_post`] ([`lock_published`]), then the
//!   shared locks on the standing of the liker and the post's account,
//!   then rows of its own schema, which no transaction of this module
//!   takes. Shared post id locks do not wait for each other, and a
//!   publication or deletion of the post waits for them.
//! - The media module takes a manifest's lock first, exclusive to register
//!   or delete it, then account rows, device key rows and the clock row.
//!   A deletion asks [`manifest_use`] under the lock, a plain read of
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
//!   transaction that locks or signs, before device key rows, and
//!   exclusively at a start, before the clock row. It never takes a post id
//!   lock or the counter.
//!
//! So there is one order for every lock: reservation rows and post id
//! locks, then the configuration row, then manifest locks, then account
//! rows, then the row of an organisation and that of a project, which nothing
//! locks exclusively before the accounts it needs, then device key rows, then the counter, then the clock row, then the media key row and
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
//! It serves nobody but the author a post that stands where not everyone reads:
//! [`places::shown`] decides that for every read.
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
//! own, and each organisation and project, through a lateral join over them,
//! and merges the rows by sequence number: see [`PAGE_SQL`]. Each batch of a
//! page makes one bounded index read for each, and two for an organisation: at
//! most the batch's rows below the cursor. The cost of a batch
//! depends on the number of followed accounts and pages and the batch size, never
//! on how far down the cursor is, how long the histories are, or the
//! `since` of the request, which never reaches the store. A page with no
//! withheld rows in its way takes one batch. [`page`] says what withheld
//! rows add. The transaction of a page turns
//! bitmap scans off ([`PAGE_PLANNER`]), and the uniqueness of sequence
//! numbers uses a hash index, so each account's read has one plan.
//! `tests::plan` holds the query to this bound under custom and generic
//! plans. The social module lets an account follow up to 5000 accounts and
//! pages, so one batch makes at most 10000 index reads.

use std::collections::HashSet;

use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Postgres, Row as _, Transaction};
use ws_core::{
    AccountStanding, ActingRole, AppState, CommentLimit, ContentCases, DeviceKeyRecord,
    DraftStanding, FollowGraph, ForPartnership, GoesLive, HeldManifest, HeldPost, HubDirectory,
    ImageHints, KeyDirectory, ManifestReceipt, ManifestRecords, ManifestReleased, ManifestUse,
    PageKind, PageStanding, Pages, PostStanding, SharedDraft, SharedDraftStanding, ShowsImage,
    SignedRequest, Standing, acting_account, acts_in, may_act, publish as publish_event,
};
use ws_crypto::ContentHash;
use ws_protocol::post::{Publication, Receipts, SignedPost, SignedPublication};
use ws_protocol::terms::PartKind;
use ws_protocol::{AccountId, ContentId, KeyId, SignedDerivation, UnixTime};

use crate::check::{self, Media, Scans};
use crate::env::Env;
use crate::error::{Code, Failure};
use crate::events::{PostDeleted, PostPublished};
use crate::hooks::hook;
use crate::ordering::{OrderingInput, PostAttributes, Rule};
use crate::routes::{MAX_HIGHLIGHTS, PostReaders};
use crate::text;
use ws_core::{Area, HubRecordSigner, Topic};

pub(crate) mod areas;
pub(crate) mod collections;
mod explore;
mod paid;
mod places;
mod search;
pub(crate) mod views;

pub(crate) use explore::{draw_explore, explore_page};
pub(crate) use places::{
    Audience, Places, author_left, closed_to, detach, give_area, give_topic, leave_project, place,
    private_project, require_open, set_area, set_topic, take_area, take_topic,
};
pub(crate) use search::{Place, index, search_page};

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
    /// The hub may publish the draft at this reading of its clock. It did not.
    Draft(UnixTime),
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
    /// The derivations that list the smaller versions of its images, each
    /// with the hub media key that signed it.
    pub(crate) versions: Vec<(KeyId, Vec<u8>)>,
    /// Where it shows, for anybody but its author the public places alone.
    pub(crate) places: Places,
    pub(crate) topic: Option<Topic>,
    pub(crate) area: Option<Area>,
    pub(crate) marked_as_ad: bool,
    /// The organisation that paid for it, while everyone reads its page.
    pub(crate) paid_by: Option<AccountId>,
    /// Who reads it, in the author's own list alone.
    pub(crate) readers: Option<PostReaders>,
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

impl Eligibility {
    fn of(row: &Row) -> Self {
        Self {
            account: row.account,
            signer_key_id: row.signer_key_id,
            received_at: row.received_at,
            manifest: row
                .manifest
                .as_ref()
                .map(|manifest| (manifest.signer_key_id, manifest.received_at)),
        }
    }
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

/// The page of the first `take` of `rows`, which [`servable`] passed, and what
/// follows it.
async fn page_of(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    pages: &[&dyn Pages],
    mut rows: Vec<Row>,
    take: usize,
) -> Result<Page, Failure> {
    let following = rows.get(take).map(|row| row.seq);
    let following_post = rows.get(take).map(Eligibility::of);
    rows.truncate(take);
    let beside = beside(conn, directory, hub, records, pages, &rows).await?;
    Ok(Page {
        served: served(rows, &beside)?,
        following,
        following_post,
    })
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
/// read is the ordered scan of an index that stops after the batch.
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

/// Takes the advisory lock of `post_id` shared, see [`lock_published`].
async fn lock_post_shared(conn: &mut PgConnection, post_id: &ContentId) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared($1, $2)")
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

/// Whether its author deleted the post, the case that withholds it, when it
/// arrived, and its record.
type EarlierRow = (bool, Option<Vec<u8>>, i64, Option<Vec<u8>>);

/// A withheld post counts as deleted, so that a retry of its publication
/// looks as it would for a deleted post. One whose author may not know of the
/// case yet counts as published, unless they deleted it since.
async fn earlier(
    state: &AppState,
    conn: &mut PgConnection,
    post_id: &ContentId,
) -> Result<Option<Earlier>, Failure> {
    let row: Option<EarlierRow> = sqlx::query_as(
        "SELECT deleted OR delete_on_lift, withheld_by, received_at, record
         FROM posts.posts WHERE post_id = $1",
    )
    .bind(&post_id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    let Some((deleted, withheld_by, received_at, record)) = row else {
        return Ok(None);
    };
    let removed = match withheld_by {
        Some(case) if !deleted => told(state, conn, &case).await?,
        Some(_) | None => false,
    };
    Ok(Some(Earlier {
        deleted: deleted || removed,
        received_at: UnixTime::from_secs(text::time_from_db(received_at)?),
        record,
    }))
}

/// Whether the author of a post that `case` withholds may know of that case,
/// see [`ContentCases::told`].
async fn told(state: &AppState, conn: &mut PgConnection, case: &[u8]) -> Result<bool, Failure> {
    let case = <[u8; 16]>::try_from(case)
        .map_err(|_| Failure::Internal("a stored case id is not 16 bytes"))?;
    let cases = state
        .content_cases()
        .ok_or(Failure::Internal("the app has no moderation cases"))?;
    Ok(cases.told(conn, case).await?)
}

/// Publishes `post` for the account of the device that signed the publication
/// request `signed`, or for the organisation it names, if [`voice_of`] lets
/// the caller, or returns the record of an earlier
/// publication of the same post id. A new post shows at `wanted`, or without it
/// on its author's timeline alone; a retry changes no place. A highlight needs
/// room ([`room_for_highlight`]). With `partnership`, a request, it counts for the
/// month of that partnership, and a retry changes nothing there. Section 12.1, in
/// its order:
///
/// 1. Take the post id's lock, read what the store has for the id, lock
///    the manifest the post names, shared, and read its receipt, then ask
///    whose voice it is, lock the pages it is to show on ([`places::lock_new`]),
///    ask whether it is a draft that nobody approved
///    and the standings of the post's signing key and the manifest's, and read
///    what the scan found of the manifest's originals.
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
///    the publication request, whose comments the post takes and the event,
///    withhold a post with a picture that a list of known pictures knows
///    ([`ContentCases::hold`]), take the next
///    sequence number, and commit.
///
/// A retry of a published or deleted post id, and a post the checks of
/// step 2 refuse, take no counter: they read the clock after the key's
/// lock and get the first answer of the protocol's order from
/// [`decide`], which runs every check with the time. A retry is checked
/// with the receipt time recorded the first time.
///
/// The stored request is the one the first publication carried, as
/// [`ws_core::SignedParts`] gives it, the header value with the signature and
/// the signed fields of section 10.1 of `docs/protocol/identity.md`, the
/// method, path and raw query, and the body with its BLAKE3 hash. With the
/// hub's audience, which never travels, that is enough to verify the
/// request's signature again. A retry returns before anything is written,
/// so it never replaces the stored request.
///
/// Without `media_key` the post is a draft: it passes the same checks, with
/// one reading of the clock as both times and without the counter, and nothing
/// is published.
///
/// The caller compared the post id in the request with the envelope's
/// content id and parsed the envelope before.
#[expect(
    clippy::too_many_arguments,
    reason = "one per collaborator: app, records, manifests, keys, request, post"
)]
pub(crate) async fn publish(
    state: &AppState,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    media_key: Option<&dyn HubRecordSigner>,
    asked: &SignedRequest,
    signed: &SignedPost,
    wanted: Option<Places>,
    limit: Option<CommentLimit>,
    topic: Option<Topic>,
    partnership: Option<[u8; 16]>,
    shared_draft: Option<([u8; 16], u32)>,
    env: &Env,
) -> Result<Outcome, Failure> {
    let post_id = signed.content_id();
    let (caller, request) = (asked.caller(), asked.signed_parts());
    let mut tx = begin(state.pool()).await?;
    lock_post(&mut tx, &post_id).await?;
    // The hub key configuration this process signs with must be the active
    // one, until the commit: another process may have started with other
    // keys or certificates, such as a revocation of this media key.
    hub.check_configuration(&mut tx).await?;
    let earlier = earlier(state, &mut tx, &post_id).await?;
    // The manifest the post names, locked before any key: the media module
    // takes a manifest's lock first, then the keys, then the clock. Its
    // id comes from the payload before the signature is checked, only to
    // choose the lock: verification compares the verified post's manifest
    // with this receipt. A payload that does not parse names none here,
    // and verification refuses it.
    let manifest_id = signed.unverified_manifest().ok().flatten();
    let mut receipt = match &manifest_id {
        Some(id) => records.lock_manifest(&mut tx, id).await?,
        None => None,
    };
    // The manifest of a withheld post is for moderators alone. To a new post
    // it is a deleted one, so that the photos come back only through a
    // registration of their own, which scans them.
    if let Some(id) = &manifest_id
        && earlier.is_none()
        && [ManifestUse::Withheld, ManifestUse::Kept].contains(&manifest_use(&mut tx, id).await?)
    {
        receipt = None;
    }
    hook!(env, ManifestLocked);
    let voice = voice_of(state, &mut tx, asked, signed, earlier.is_none()).await?;
    let account = voice.unwrap_or(caller.account());
    if let (Some(wanted), None) = (wanted, &earlier) {
        let person = caller.account();
        if voice.is_some() && wanted.highlight {
            return Err(Failure::refuse(
                Code::Malformed,
                "A highlight is a post of the caller, and not of an organisation.",
            ));
        }
        if voice.is_none() {
            places::lock_standing(state, &mut tx, &person).await?;
        } else if wanted.organisation.is_some()
            || !acts_there(state, &mut tx, &person, &account, wanted).await?
        {
            return Err(places::page_not_found());
        }
    }
    if earlier.is_none() {
        let shows = wanted.unwrap_or(Places::TIMELINE);
        let draft = media_key.map(|_| &post_id);
        places::lock_new(state, &mut tx, &account, shows, None, draft).await?;
        // Again under the project's lock, for whom the organisation named.
        if !acts_there(state, &mut tx, &caller.account(), &account, shows).await? {
            return Err(places::page_not_found());
        }
    }
    // After the pages: whoever waits here for another publication of the same draft
    // holds nothing that one still needs.
    let shared_draft = match (&shared_draft, &earlier) {
        (Some((id, version)), None) => {
            if voice.is_none() {
                return Err(Failure::refuse(
                    Code::Malformed,
                    "A shared draft is an organisation's, and the post is not.",
                ));
            }
            let drafts = state.shared_drafts();
            let drafts = drafts.ok_or(Failure::Internal("the app has no shared drafts"))?;
            let draft = SharedDraft {
                organisation: &account,
                id,
                version: *version,
            };
            match drafts.lock_shared(&mut tx, draft).await? {
                SharedDraftStanding::Current => Some((drafts, draft)),
                SharedDraftStanding::Changed => {
                    return Err(Failure::refuse(
                        Code::SharedDraftChanged,
                        "Somebody saved another version of this draft since the caller read it.",
                    ));
                }
                SharedDraftStanding::Gone => {
                    return Err(Failure::refuse(
                        Code::SharedDraftGone,
                        "Somebody published or deleted this draft, or it ended.",
                    ));
                }
            }
        }
        _ => None,
    };
    // Read after the pages, since who leaves a project locks it before the
    // collaboration.
    let drafts = state.collaboration_drafts();
    let drafts = drafts.filter(|_| media_key.is_some() && earlier.is_none());
    let approved = match drafts {
        None => None,
        Some(drafts) => match drafts.lock_draft(&mut tx, &post_id).await? {
            DraftStanding::NoDraft => None,
            DraftStanding::Approved(received) => Some((drafts, received)),
            DraftStanding::NotApproved => {
                return Err(draft_not_approved());
            }
        },
    };
    let first_received = approved.map(|(_, received)| received);
    // Each signing key's shared lock, in ascending order of key id, as an
    // account deletion of the identity module takes them exclusively. For an
    // organisation also the key that asked: a suspension of the member waits
    // for it, or refuses this publication.
    let asking = voice.map(|_| caller.key_id());
    let mut standings = Vec::new();
    for key in check::signers(signed.signer_key_id(), receipt.as_ref(), asking) {
        let person = if asking == Some(key) {
            caller.account()
        } else {
            account
        };
        let standing = directory
            .lock_publishing_key(&mut tx, &person, &key)
            .await?;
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
    let scans = scans_of(&mut tx, records, &media).await?;
    let checked = match &earlier {
        None => check::untimed(signed, standing.as_ref(), &media, &account)
            .and_then(|(post, manifest)| {
                check::publishable(&post, manifest.as_ref(), &scans).map(|()| (post, manifest))
            })
            .ok(),
        Some(_) => None,
    };
    let Some((post, manifest)) = checked else {
        // No new record: the clock decides the answer only.
        let now = directory.hub_clock(&mut tx).await?;
        hook!(env, PublishLocked);
        let received_at = earlier
            .as_ref()
            .map(|e| e.received_at)
            .or(first_received)
            .unwrap_or(now);
        let decision = decide(
            signed,
            Checked {
                standing: standing.as_ref(),
                media: &media,
                scans: &scans,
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
    if partnership.is_some() {
        if approved.is_some() {
            return Err(Failure::refuse(
                Code::Malformed,
                "The draft of a part counts for no partnership.",
            ));
        }
        if !post.contents().paid_partnership() {
            return Err(Failure::refuse(
                Code::MissingPartnershipLabel,
                "A post for a partnership carries the paid-partnership label.",
            ));
        }
    }
    let words = search::indexed_text(post.contents());
    // The receipt time: read after the keys' locks are held, and before
    // the wait for the counter, by a reading that holds no lock of the
    // clock. See the module docs. The hub received an approved draft earlier.
    let received_at = match first_received {
        Some(received) => received,
        None => directory.peek_hub_clock(&mut tx).await?,
    };
    hook!(env, PublishChecked);

    // The checks with the time, and the first fault in the protocol's order.
    let late = |now: UnixTime| {
        let (standing, manifest) = (standing.as_ref(), manifest.as_ref());
        if !check::timed(&post, manifest, standing, &media, received_at, now) {
            return None;
        }
        Some(
            match check::verify(signed, standing, &media, &account, received_at, now) {
                Err(failure) => failure,
                Ok(_) => Failure::Internal("a post the timed checks refused passed them all"),
            },
        )
    };
    let Some(media_key) = media_key else {
        return late(received_at).map_or(Ok(Outcome::Draft(received_at)), Err);
    };

    // The serialized section: the counter row, held until the commit, and
    // the publication time read after it, stored, and never before the
    // receipt time. Nor before the manifest's (section 12.2): the media
    // module stored that reading of the same hub clock, which never goes
    // back, before this transaction read the manifest's receipt.
    let last: i64 = sqlx::query_scalar("SELECT value FROM posts.publication_counter FOR UPDATE")
        .fetch_one(&mut *tx)
        .await?;
    // Under the counter, so that two highlights at once are counted one after
    // the other.
    if wanted.is_some_and(|wanted| wanted.highlight) {
        room_for_highlight(state, &mut tx, &account).await?;
    }
    let now = directory.hub_clock_at_least(&mut tx, received_at).await?;
    let manifest_received = match &media {
        Media::Held { id, receipt, .. } => Some((*id, receipt.received_at)),
        Media::None | Media::Missing(_) => None,
    };
    hook!(env, PublishLocked);
    if let Some(failure) = late(now) {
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
    let page = |id: Option<AccountId>| id.map(|id| id.as_bytes().to_vec());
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
    sqlx::query(concat!(
        "INSERT INTO posts.posts (post_id, account, received_at, published_at, seq, envelope,
                                  signer_key_id, record, media_key_id, request_key_id,
                                  request_signature, request_method, request_path,
                                  request_query, request_body_hash, request_body, manifest_id,
                                  published_by, organisation, project, on_timeline, highlight,
                                  topic, words)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17,
                 $18, $19, $20, $21, $22, $23, ",
        search::words!("$24"),
        ")"
    ))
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
    .bind(voice.map(|_| caller.account().as_bytes().to_vec()))
    .bind(page(wanted.and_then(|wanted| wanted.organisation)))
    .bind(page(wanted.and_then(|wanted| wanted.project)))
    .bind(wanted.is_none_or(|wanted| wanted.on_timeline))
    .bind(wanted.is_some_and(|wanted| wanted.highlight))
    .bind(topic.map(Topic::as_str))
    .bind(words)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO posts.views (post_id) VALUES ($1)")
        .bind(&post_id.to_bytes()[..])
        .execute(&mut *tx)
        .await?;
    let matched = match &manifest_id {
        Some(id) => records.matched_images(&mut tx, id).await?,
        None => Vec::new(),
    };
    if let Some((drafts, _)) = approved {
        let is_withheld = !matched.is_empty();
        let live = drafts.draft_goes_live(state, &mut tx, &post_id, None, now, is_withheld);
        match live.await? {
            GoesLive::NotPaid => return Err(draft_not_approved()),
            GoesLive::Live { paid_by: None } => {}
            GoesLive::Live {
                paid_by: Some(payer),
            } => paid::note(state, &mut tx, &post_id, &payer).await?,
        }
    }
    if let Some((drafts, draft)) = shared_draft {
        drafts.end_shared(&mut tx, draft).await?;
    }
    if let Some(request) = &partnership {
        let drafts = state.collaboration_drafts();
        let drafts = drafts.ok_or(Failure::Internal("the app has no collaborations"))?;
        let counts = ForPartnership {
            request,
            author: &account,
            content: &post_id,
            kind: PartKind::Post,
            at: now,
        };
        let payer = drafts.counts_for_partnership(state, &mut tx, counts);
        let payer = payer.await?.ok_or(Failure::refuse(
            Code::PartnershipNotRunning,
            "No paid month of this partnership runs, or the author does not deliver in it.",
        ))?;
        paid::note(state, &mut tx, &post_id, &payer).await?;
    }
    if let Some(limit) = limit {
        state
            .published_comments()
            .ok_or(Failure::Internal("the app has no comments to limit"))?
            .limit_comments(&mut tx, &post_id, &account, limit)
            .await?;
    }
    if !matched.is_empty() {
        let post = ShowsImage::Post(post_id);
        state
            .content_cases()
            .ok_or(Failure::Internal("the app has no moderation cases"))?
            .hold(state, &mut tx, post, &account, &matched)
            .await?;
    }
    hook!(env, PublishRecorded);
    tx.commit().await?;
    Ok(Outcome::Published(record.as_bytes().to_vec()))
}

/// Refuses a further highlight of `account` with `too_many_highlights` once it
/// has [`MAX_HIGHLIGHTS`]. One that a moderator removed counts until its author
/// deletes it, so that a reversal leads beyond only for one whose author does
/// not know of its case: a refusal at 49 would tell them.
async fn room_for_highlight(
    state: &AppState,
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<(), Failure> {
    let cases: Vec<Option<Vec<u8>>> = sqlx::query_scalar(
        "SELECT withheld_by FROM posts.posts
         WHERE account = $1 AND highlight AND NOT delete_on_lift",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?;
    let mut highlights = 0_u32;
    for case in cases {
        let counts = match case {
            Some(case) => told(state, conn, &case).await?,
            None => true,
        };
        highlights = highlights.saturating_add(u32::from(counts));
    }
    if highlights >= MAX_HIGHLIGHTS {
        return Err(Failure::refuse(
            Code::TooManyHighlights,
            "The caller has as many highlights as a profile shows.",
        ));
    }
    Ok(())
}

/// Whether `person` acts for `account`, whose new post it is, in the project that
/// `wanted` names, if any.
async fn acts_there(
    state: &AppState,
    conn: &mut PgConnection,
    person: &AccountId,
    account: &AccountId,
    wanted: Places,
) -> Result<bool, Failure> {
    match wanted.project {
        None => Ok(true),
        Some(project) => Ok(acts_in(state, conn, person, account, project.as_bytes()).await?),
    }
}

/// The organisation in whose voice `post` speaks, or `None` for a post that
/// names the caller of `asked`. Refuses every other account with
/// `wrong_account`, so that a stranger learns nothing, and a member that their
/// role ended.
///
/// The role holds until the transaction ends. The organisation pays for the
/// request from its own budget. A `new` post needs a page that is public when
/// this asks: it may stop being so before the commit.
async fn voice_of(
    state: &AppState,
    tx: &mut Transaction<'static, Postgres>,
    asked: &SignedRequest,
    post: &SignedPost,
    new: bool,
) -> Result<Option<AccountId>, Failure> {
    let caller = asked.caller().account();
    let named = post.unverified_account().ok();
    let Some(organisation) = named.filter(|named| *named != caller) else {
        return Ok(None);
    };
    if state.acts_for().is_none()
        || !may_act(state, tx, &caller, &organisation, ActingRole::Editor, &[]).await?
    {
        return Err(Failure::refuse(
            Code::WrongAccount,
            "The caller publishes for no account but their own and their organisations'.",
        ));
    }
    asked
        .admit_organisation(organisation)
        .map_err(Failure::RateLimited)?;
    let mut public = !new;
    for pages in state.open_pages() {
        public = public || pages.lock_public(tx, &organisation).await?;
    }
    if !public {
        return Err(Failure::refuse(
            Code::PageNotPublic,
            "An organisation publishes while its page is public.",
        ));
    }
    Ok(Some(organisation))
}

/// What the scan found of the originals of the manifest in `media`, if the
/// hub holds it.
async fn scans_of(
    conn: &mut PgConnection,
    records: &dyn ManifestRecords,
    media: &Media,
) -> Result<Scans, Failure> {
    let Media::Held { id, .. } = media else {
        return Ok(Scans::default());
    };
    let hints = records.image_hints(conn, std::slice::from_ref(id)).await?;
    Ok(Scans {
        hints: hints
            .into_iter()
            .filter(|object| object.manifest_id == *id)
            .map(|object| (object.content_id, object.hints))
            .collect(),
        recordings: records.recordings(conn, id).await?,
    })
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
/// its signing key, its manifest and what the scan found of the manifest's
/// originals.
struct Checked<'a> {
    standing: Option<&'a DeviceKeyRecord>,
    media: &'a Media,
    scans: &'a Scans,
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
        None => match check::publishable(&post, manifest.as_ref(), checked.scans) {
            Ok(()) => Decision::Publish,
            Err(failure) => Decision::Refuse(failure),
        },
    }
}

fn draft_not_approved() -> Failure {
    Failure::refuse(
        Code::DraftNotApproved,
        "The other side of the collaboration has not approved this draft, or the money for its part is not there.",
    )
}

fn account_deleted() -> Failure {
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
}

/// Deletes the post `post_id` of the account that `signed` acts for
/// ([`acting_account`]): the caller's, or that of an organisation they are at
/// least an editor of. Returns whether this call
/// deleted it: `false` if it was deleted before. Section 5.3: the request
/// passed the acceptance step, and the post's publication record must
/// name the account the request acts for, which the stored row does.
///
/// Locks the post id, then the account's standing, see the module docs.
///
/// # Errors
///
/// Those of [`acting_account`].
/// `post_not_found` if the hub never published the post id, or published
/// it for another account. The two answers are the same, so a deletion
/// tells nobody whether another account's post exists.
///
/// A post withheld for a moderation decision, and one that a case of `cases`
/// needs, keeps its row, marked `delete_on_lift`, and publishes its deletion
/// now. In its author's export it is deleted. The first can still be read as
/// withheld, and a [`lift`] of the withholding deletes it. The second is `kept`:
/// it is withheld for that case and answers as deleted on every route.
/// [`release`] deletes both once no case needs them.
/// `account_deleted` if the hub deleted the account.
pub(crate) async fn delete(
    state: &AppState,
    standing: &dyn AccountStanding,
    cases: &dyn ContentCases,
    signed: &SignedRequest,
    post_id: &ContentId,
    env: &Env,
) -> Result<bool, Failure> {
    let mut tx = begin(state.pool()).await?;
    lock_post(&mut tx, post_id).await?;
    let account = &acting_account(state, &mut tx, signed, ActingRole::Editor).await?;
    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(account))
        .await?;
    if standings.contains(&Standing::Deleted) {
        return Err(account_deleted());
    }
    hook!(env, DeleteLocked);
    let row: Option<(Vec<u8>, bool, bool)> = sqlx::query_as(
        "SELECT account, deleted OR delete_on_lift, withheld_by IS NOT NULL
         FROM posts.posts WHERE post_id = $1",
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
    if deleted {
        return Ok(false);
    }
    views::forget(&mut tx, post_id).await?;
    collections::forget(&mut tx, post_id).await?;
    let event = PostDeleted {
        post_id: post_id.to_text(),
        account: text::hex(account.as_bytes()),
    };
    publish_event(&mut tx, &event)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    // A withheld post stays for the decision and a complaint against it.
    let needed = if withheld {
        Vec::new()
    } else {
        cases.needed(&mut tx, &[*post_id], true).await?
    };
    let case_id = needed.first().map(|(_, case_id)| &case_id[..]);
    if withheld || case_id.is_some() {
        sqlx::query(
            "UPDATE posts.posts SET withheld_by = coalesce(withheld_by, $2),
                 delete_on_lift = true, kept = $2 IS NOT NULL
             WHERE post_id = $1",
        )
        .bind(&post_id.to_bytes()[..])
        .bind(case_id)
        .execute(&mut *tx)
        .await?;
        let manifest = post_manifest(&mut tx, post_id).await?;
        release_manifest(&mut tx, account, manifest).await?;
    } else {
        delete_row(&mut tx, post_id, account).await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// One round of the module's task: deletes each post its author deleted that
/// was kept for a case, or withheld by a removal, once `cases` need it no
/// more. Asks again under the post's lock, for a removal or a complaint that
/// came since.
pub(crate) async fn release(pool: &PgPool, cases: &dyn ContentCases) -> Result<(), Failure> {
    let mut conn = pool.acquire().await?;
    let rows: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT post_id FROM posts.posts WHERE delete_on_lift")
            .fetch_all(&mut *conn)
            .await?;
    let ids = rows
        .iter()
        .map(|id| text::post_id_from_db(id))
        .collect::<Result<Vec<_>, _>>()?;
    let needed = cases.needed(&mut conn, &ids, true).await?;
    drop(conn);
    for id in ids.iter().filter(|id| needed.iter().all(|(n, _)| n != *id)) {
        let mut tx = begin(pool).await?;
        lock_post(&mut tx, id).await?;
        let account: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT account FROM posts.posts WHERE post_id = $1 AND delete_on_lift",
        )
        .bind(&id.to_bytes()[..])
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(account) = account
            && cases.needed(&mut tx, &[*id], true).await?.is_empty()
        {
            delete_row(&mut tx, id, &text::account_from_db(&account)?).await?;
        }
        tx.commit().await?;
    }
    Ok(())
}

/// Deletes the row of `post_id` of `account` as its author's deletion
/// does, with the cases [`lift`] recorded for it, and releases its manifest, on
/// the caller's transaction. The caller holds the post id lock. [`delete`]
/// published [`PostDeleted`], also of a post that kept its row until now.
pub(crate) async fn delete_row(
    tx: &mut Transaction<'_, Postgres>,
    post_id: &ContentId,
    account: &AccountId,
) -> Result<(), Failure> {
    let manifest = post_manifest(tx, post_id).await?;
    sqlx::query(
        "UPDATE posts.posts
         SET deleted = true, envelope = NULL, signer_key_id = NULL, record = NULL,
             media_key_id = NULL, request_body = NULL, manifest_id = NULL, words = NULL,
             withheld_by = NULL, delete_on_lift = false, kept = false,
             organisation = NULL, project = NULL, placed_with = NULL, highlight = false,
             topic = NULL, area = NULL,
             topics_removed = '{}', areas_removed = '{}', marked_as_ad = false, not_in_collections = false
         WHERE post_id = $1",
    )
    .bind(&post_id.to_bytes()[..])
    .execute(&mut **tx)
    .await?;
    collections::forget(tx, post_id).await?;
    for sql in [
        "DELETE FROM posts.lifted WHERE post_id = $1",
        "DELETE FROM posts.paid WHERE post_id = $1",
    ] {
        sqlx::query(sql)
            .bind(&post_id.to_bytes()[..])
            .execute(&mut **tx)
            .await?;
    }
    release_manifest(tx, account, manifest).await
}

/// Publishes [`ManifestReleased`] for `manifest`, if there is one.
pub(crate) async fn release_manifest(
    tx: &mut Transaction<'_, Postgres>,
    account: &AccountId,
    manifest: Option<ContentId>,
) -> Result<(), Failure> {
    if let Some(manifest) = manifest {
        let event = ManifestReleased {
            manifest_id: manifest.to_text(),
            account: text::hex(account.as_bytes()),
        };
        publish_event(tx, &event)
            .await
            .map_err(|_| Failure::Internal("publishing an event failed"))?;
    }
    Ok(())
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
    pub(crate) places: Places,
    pub(crate) topic: Option<Topic>,
    pub(crate) area: Option<Area>,
    pub(crate) marked_as_ad: bool,
}

/// The columns that [`row`] reads, as a literal for `concat!`.
macro_rules! select_posts {
    () => {
        "SELECT post_id, account, received_at, published_at, seq, envelope,
                signer_key_id, record, manifest_id, organisation, project, on_timeline,
                highlight, author_left, topic, area, marked_as_ad
         FROM posts.posts"
    };
}

fn row(db: &PgRow) -> Result<Row, Failure> {
    let missing = || Failure::Internal("a published post without its envelope or record");
    let signer: Option<&[u8]> = db.try_get("signer_key_id")?;
    let manifest: Option<&[u8]> = db.try_get("manifest_id")?;
    Ok(Row {
        post_id: text::post_id_from_db(db.try_get("post_id")?)?,
        account: text::account_from_db(db.try_get("account")?)?,
        received_at: UnixTime::from_secs(text::time_from_db(db.try_get("received_at")?)?),
        published_at: UnixTime::from_secs(text::time_from_db(db.try_get("published_at")?)?),
        seq: text::seq_from_db(db.try_get("seq")?)?,
        envelope: db
            .try_get::<Option<_>, _>("envelope")?
            .ok_or_else(missing)?,
        signer_key_id: text::key_id_from_db(signer.ok_or_else(missing)?)?,
        record: db.try_get::<Option<_>, _>("record")?.ok_or_else(missing)?,
        manifest_id: manifest.map(text::post_id_from_db).transpose()?,
        manifest: None,
        places: Places::from_db((
            db.try_get("organisation")?,
            db.try_get("project")?,
            db.try_get("on_timeline")?,
            db.try_get("highlight")?,
            db.try_get("author_left")?,
        ))?,
        topic: topic_from_db(db.try_get("topic")?),
        area: area_from_db(db.try_get("area")?),
        marked_as_ad: db.try_get("marked_as_ad")?,
    })
}

/// The topic of a stored word, or `None` for one that left the list.
fn topic_from_db(word: Option<String>) -> Option<Topic> {
    word.and_then(|word| Topic::from_word(&word))
}

/// The place with a stored id, or `None` for one that left the list.
fn area_from_db(id: Option<&str>) -> Option<Area> {
    id.and_then(Area::from_id)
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

/// What the hub serves beside the posts of a page: who paid for them, and what
/// the media module holds about their manifests: the display
/// hints of their originals, their delisted objects, and the derivations of
/// their images with the keys that signed them, each by manifest id.
#[derive(Default)]
struct Beside {
    paid: Vec<(ContentId, AccountId)>,
    hints: Vec<ws_core::ObjectHints>,
    delisted: Vec<(ContentId, ContentId)>,
    versions: Vec<(ContentId, KeyId, Vec<u8>)>,
}

/// What stands [`Beside`] `rows`, read in the caller's snapshot.
async fn beside(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    pages: &[&dyn Pages],
    rows: &[Row],
) -> Result<Beside, Failure> {
    let posts: Vec<ContentId> = rows.iter().map(|row| row.post_id).collect();
    let paid = paid::of(conn, pages, &posts).await?;
    let mut ids: Vec<ContentId> = rows
        .iter()
        .filter_map(|row| row.manifest.as_ref().map(|manifest| manifest.id))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(Beside {
            paid,
            ..Beside::default()
        });
    }
    Ok(Beside {
        paid,
        hints: records.image_hints(conn, &ids).await?,
        delisted: records.delisted(conn, &ids).await?,
        versions: image_versions(conn, directory, hub, records, &ids).await?,
    })
}

/// The derivations of the images of the manifests `ids` that a viewer can
/// verify now. One whose key no verifier uses any more is left out, so the
/// image shows as its original. A publication record under such a key refuses
/// the read instead, because nothing stands in for it.
async fn image_versions(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    ids: &[ContentId],
) -> Result<Vec<(ContentId, KeyId, Vec<u8>)>, Failure> {
    let found = records.image_versions(conn, ids).await?;
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let now = directory.peek_hub_clock(conn).await?;
    let mut versions = Vec::with_capacity(found.len());
    for (manifest, envelope) in found {
        let signer = SignedDerivation::from_bytes(&envelope)
            .map_err(|_| Failure::Internal("a stored derivation does not parse"))?
            .signer_key_id();
        if hub.check_hub_keys(&[signer], now).is_ok() {
            versions.push((manifest, signer, envelope));
        }
    }
    Ok(versions)
}

/// The posts of `rows`, which [`servable`] passed, with what stands `beside`
/// them.
fn served(rows: Vec<Row>, beside: &Beside) -> Result<Served, Failure> {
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
                hints: beside
                    .hints
                    .iter()
                    .filter(|object| Some(object.manifest_id) == own)
                    .map(|object| (object.content_id, object.hints.clone()))
                    .collect(),
                delisted: beside
                    .delisted
                    .iter()
                    .filter(|(manifest, _)| Some(*manifest) == own)
                    .map(|(_, object)| *object)
                    .collect(),
                versions: beside
                    .versions
                    .iter()
                    .filter(|(manifest, ..)| Some(*manifest) == own)
                    .map(|(_, signer, envelope)| (*signer, envelope.clone()))
                    .collect(),
                places: row.places,
                topic: row.topic,
                area: row.area,
                marked_as_ad: row.marked_as_ad,
                paid_by: beside
                    .paid
                    .iter()
                    .find(|(post, _)| *post == row.post_id)
                    .map(|(_, payer)| *payer),
                readers: None,
            })
        })
        .collect::<Result<_, Failure>>()?;
    Ok(Served { posts })
}

/// The post `post_id`, or `None` if
/// the hub may not serve it: never published, deleted, withheld for a
/// moderation decision, signed by a key revoked at or before its receipt
/// time, of an account a moderator closed or the hub deleted, in the read's
/// snapshot, before the erasure removed the row, or on no page that everyone
/// reads. The seven are not told apart. Fails with
/// `sign_in_required` for a post its account keeps from the `audience`.
pub(crate) async fn read(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    audience: &Audience<'_>,
    post_id: &ContentId,
) -> Result<Option<Served>, Failure> {
    let mut tx = begin_read(pool).await?;
    let found = sqlx::query(concat!(
        select_posts!(),
        " WHERE post_id = $1 AND NOT deleted AND withheld_by IS NULL"
    ))
    .bind(&post_id.to_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let accounts = (audience.standing, &audience.pages[..]);
    serve_one(tx, directory, hub, records, accounts, Some(audience), found).await
}

/// Those of the posts `ids` that `audience` reads, in no particular order. For
/// each it finds what [`read`] does, but leaves out the post that asks its
/// reader to sign in.
async fn by_ids(
    conn: &mut PgConnection,
    (directory, hub, records): Lookups<'_>,
    audience: &Audience<'_>,
    ids: &[ContentId],
) -> Result<Vec<Row>, Failure> {
    let ids: Vec<Vec<u8>> = ids.iter().map(|id| id.to_bytes().to_vec()).collect();
    let found = sqlx::query(concat!(
        select_posts!(),
        " WHERE post_id = ANY($1) AND NOT deleted AND withheld_by IS NULL"
    ))
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let rows = found.iter().map(row).collect::<Result<Vec<_>, _>>()?;
    let rows = audience.keep(conn, rows).await?;
    servable(conn, directory, hub, records, rows).await
}

/// What the other modules answer a read of posts.
pub(crate) type Lookups<'a> = (
    &'a dyn KeyDirectory,
    &'a dyn HubDirectory,
    &'a dyn ManifestRecords,
);

/// The post `post_id` of `author` that a moderation decision withheld, with
/// `published_by` only if that member published it,
/// with the id of the case that withheld it, or `None` if `author` has no
/// such post: never published, published and not withheld, deleted, of
/// another account, or one the hub may not serve for any reason [`read`]
/// names besides the decision. The cases are not told apart. The member who
/// published it for an organisation learns of no project it stands in.
pub(crate) async fn read_withheld(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    accounts: (&dyn AccountStanding, &[&dyn Pages]),
    (author, published_by): (AccountId, Option<AccountId>),
    post_id: &ContentId,
) -> Result<Option<(Served, [u8; 16])>, Failure> {
    let mut tx = begin_read(pool).await?;
    let case: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT withheld_by FROM posts.posts
         WHERE post_id = $1 AND account = $2 AND withheld_by IS NOT NULL AND NOT kept
           AND ($3::bytea IS NULL OR published_by = $3)",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&author.as_bytes()[..])
    .bind(published_by.map(|person| person.as_bytes().to_vec()))
    .fetch_optional(&mut *tx)
    .await?;
    let Some(case) = case else {
        return Ok(None);
    };
    let case = <[u8; 16]>::try_from(case.as_slice())
        .map_err(|_| Failure::Internal("a stored case id is not 16 bytes"))?;
    let found = sqlx::query(concat!(select_posts!(), " WHERE post_id = $1"))
        .bind(&post_id.to_bytes()[..])
        .fetch_optional(&mut *tx)
        .await?;
    let mut served = serve_one(tx, directory, hub, records, accounts, None, found).await?;
    if published_by.is_some() {
        for post in served.iter_mut().flat_map(|served| &mut served.posts) {
            post.places.project = None;
        }
    }
    Ok(served.map(|served| (served, case)))
}

/// The post of the row `found`, read in the snapshot of `tx`, if the hub
/// may serve it: its account is not deleted, and [`servable`] keeps it. With
/// an `audience`, which is not its author, the account is not closed either
/// and lets them read it, and the post stands where everyone reads.
async fn serve_one(
    mut tx: Transaction<'static, Postgres>,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    (standing, pages): (&dyn AccountStanding, &[&dyn Pages]),
    audience: Option<&Audience<'_>>,
    found: Option<PgRow>,
) -> Result<Option<Served>, Failure> {
    let Some(found) = found else {
        return Ok(None);
    };
    let mut found = row(&found)?;
    let account = found.account;
    if let Some(audience) = audience {
        let post = [(account, found.places)];
        let member = audience.member.as_ref();
        match places::shown(&mut tx, &audience.pages, member, &post).await?[..] {
            [Some(public)] => found.places = public,
            _ => return Ok(None),
        }
    }
    let gone = match audience {
        Some(_) => standing.hidden(&mut tx, &[account]).await?,
        None => standing.deleted(&mut tx, &[account]).await?,
    };
    if !gone.is_empty() {
        return Ok(None);
    }
    let rows = servable(&mut tx, directory, hub, records, vec![found]).await?;
    if let Some(audience) = audience
        && !rows.is_empty()
        && !audience.reader.may_read(&mut tx, &account).await?
    {
        return Err(Failure::SignInRequired);
    }
    let beside = beside(&mut tx, directory, hub, records, pages, &rows).await?;
    tx.commit().await?;
    if rows.is_empty() {
        return Ok(None);
    }
    served(rows, &beside).map(Some)
}

/// The query of a list: the posts of the accounts `$1`, those attached to the
/// organisations `$4` and those in the projects `$5`. For each id it reads at
/// most `$3` rows through one index, highest sequence number first, below the
/// number `$2`. Then it merges them, drops the repeats and keeps the first
/// `$3`. So one batch of a page reads at most `$3` rows per id with one bounded
/// index read each, however long the histories are and however far down the
/// place is.
///
/// A post comes at most three times, once from each kind of source, so the
/// first `3 * $3` rows hold its repeats and at least `$3` posts. Cutting there
/// keeps the sort small.
///
/// Up to there it reads numbers alone, and fetches only the posts of the batch:
/// of 50 authors it would fetch 50 batches. `posts_by_timeline_seq` holds all
/// that the read of a timeline names, so that read fetches no row.
///
/// A post withheld for a moderation decision is left out like a deleted
/// one. `posts_by_timeline_seq` holds no such row. In the other indexes they
/// stay and pass as a filter: they are few, since each needs a moderator's
/// decision.
///
/// Every `ORDER BY` clause is the rule's, see `Rule::sql_order`, and a
/// unit test holds them together. Without a cursor the page starts below
/// the largest `bigint`, which no sequence number reaches.
macro_rules! page_sql {
    ($of_account:literal) => {
        concat!(
            "SELECT p.post_id, p.account, p.received_at, p.published_at, p.seq,
                p.envelope, p.signer_key_id, p.record, p.manifest_id,
                p.organisation, p.project, p.on_timeline, p.highlight, p.author_left, p.topic,
                p.area, p.marked_as_ad
         FROM (SELECT DISTINCT s.seq FROM (SELECT r.seq FROM (",
            page_sql!(@read "$1", $of_account),
            " UNION ALL ",
            page_sql!(@read "$4", "q.organisation = f.id"),
            " UNION ALL ",
            page_sql!(@read "$5", "q.project = f.id"),
            ") r
             ORDER BY r.seq DESC
             LIMIT 3 * $3) s
             ORDER BY s.seq DESC
             LIMIT $3) k
         JOIN posts.posts p ON p.seq = k.seq
         ORDER BY p.seq DESC
         LIMIT $3"
        )
    };
    (@read $ids:literal, $condition:literal) => {
        concat!(
            "(SELECT q.seq FROM unnest(", $ids, "::bytea[]) AS f(id)
             CROSS JOIN LATERAL (
                 SELECT q.seq FROM posts.posts q
                 WHERE ", $condition, " AND NOT q.deleted AND q.withheld_by IS NULL
                     AND q.seq < $2
                 ORDER BY q.seq DESC
                 LIMIT $3) q)"
        )
    };
}

/// What a list shows of its accounts: their timelines. The condition is the key
/// of `posts_by_timeline_seq`, which steps over what an author keeps off it.
pub(crate) const PAGE_SQL: &str = page_sql!("CASE WHEN q.on_timeline THEN q.account END = f.id");

/// Every post of an account but the highlights, for itself.
const OWN_SQL: &str = page_sql!("q.account = f.id AND NOT q.highlight");

/// Every post of an account that the device key `$6` signed, for itself. No index
/// has the key: at the worst a page reads all posts of the one account.
const DEVICE_SQL: &str = page_sql!("q.account = f.id AND q.signer_key_id = $6");

/// The highlights of an account.
const HIGHLIGHTS_SQL: &str = page_sql!("q.account = f.id AND q.highlight");

/// The posts of the topic `$1` below the number `$2`, at most `$3`, whoever
/// published them, no highlight among them.
const TOPIC_SQL: &str = concat!(
    select_posts!(),
    " WHERE topic = $1 AND NOT highlight AND NOT deleted AND withheld_by IS NULL AND seq < $2
      ORDER BY seq DESC
      LIMIT $3"
);

/// The posts about the places `$1` below the number `$2`, at most `$3`, whoever
/// published them, no highlight among them. For each place it reads at most
/// `$3` rows through one index and the highlights between them, so a page of a
/// country costs one short read for each of its places.
pub(crate) const AREA_SQL: &str = concat!(
    "SELECT p.* FROM unnest($1::text[]) AS f(id) CROSS JOIN LATERAL (",
    select_posts!(),
    " WHERE area = f.id AND NOT highlight AND NOT deleted AND withheld_by IS NULL AND seq < $2
      ORDER BY seq DESC
      LIMIT $3) p
     ORDER BY p.seq DESC
     LIMIT $3"
);

/// What an author can say a post is about, for a list of everybody's posts.
#[derive(Debug, Clone, Copy)]
pub(crate) enum About {
    Topic(Topic),
    /// This place, or one inside it.
    Area(Area),
}

/// Whose posts a list shows.
#[derive(Debug, Default)]
struct Sources {
    /// People, and organisations for what they publish in their voice.
    accounts: Vec<AccountId>,
    /// Organisations, for what their members attached.
    organisations: Vec<AccountId>,
    projects: Vec<AccountId>,
    /// Of the accounts their highlights, in the place of their timelines.
    highlights: bool,
    /// Everybody, for what is about this. Then the list has no other source.
    about: Option<About>,
}

impl Sources {
    fn all(&self) -> Vec<AccountId> {
        [&self.accounts[..], &self.organisations, &self.projects].concat()
    }
}

/// The place above every post: the largest `bigint`, which the table's
/// check keeps every sequence number below.
const TOP: u64 = i64::MAX.unsigned_abs();

/// The most rows one batch of a page reads. See [`page`].
const MAX_BATCH: i64 = 1024;

/// One page of at most `limit` posts of `sources` below the sequence
/// number `before`, or from the top without it, in the order of the rule,
/// with only posts the hub may serve and the `audience` reads. For their
/// [`own`](Audience::own), every post of the accounts, with who reads it.
///
/// The page, its end and the post after it depend on servable rows only,
/// so a withheld row and a deleted row give the same page. The page scans
/// the rows below the cursor in batches, in the order of the rule, drops
/// those the audience does not read and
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
/// pages of the account's list and of its followers' feeds pay for it. A run
/// of an author's posts that show elsewhere or nowhere costs the same.
#[expect(
    clippy::too_many_arguments,
    reason = "one per collaborator: connection, records, page"
)]
async fn page(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    audience: &Audience<'_>,
    sources: &Sources,
    before: Option<u64>,
    limit: u32,
) -> Result<Page, Failure> {
    let ids = |ids: &[AccountId]| -> Vec<Vec<u8>> {
        ids.iter().map(|id| id.as_bytes().to_vec()).collect()
    };
    let [accounts, organisations, projects] =
        [&sources.accounts, &sources.organisations, &sources.projects].map(|of| ids(of));
    let sql = match (audience.own, audience.device, sources.highlights) {
        (true, Some(_), _) => DEVICE_SQL,
        (true, None, _) => OWN_SQL,
        (false, _, true) => HIGHLIGHTS_SQL,
        (false, _, false) => PAGE_SQL,
    };
    let areas: Vec<&str> = match sources.about {
        Some(About::Area(area)) => area.with_all_inside().map(Area::id).collect(),
        _ => Vec::new(),
    };
    let mut below = before.unwrap_or(TOP);
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut batch = i64::from(limit) + 1;
    let mut rows: Vec<Row> = Vec::new();
    loop {
        let query = match sources.about {
            Some(About::Topic(topic)) => sqlx::query(TOPIC_SQL).bind(topic.as_str()),
            Some(About::Area(_)) => sqlx::query(AREA_SQL).bind(&areas),
            None => sqlx::query(sql).bind(&accounts),
        };
        let mut query = query.bind(text::seq_to_db(below)?).bind(batch);
        if sources.about.is_none() {
            query = query.bind(&organisations).bind(&projects);
        }
        if let Some(device) = audience.device.filter(|_| audience.own) {
            query = query.bind(device.as_bytes().to_vec());
        }
        let selected = query.fetch_all(&mut *conn).await?;
        let ended = i64::try_from(selected.len()).unwrap_or(i64::MAX) < batch;
        let mut selected: Vec<Row> = selected.iter().map(row).collect::<Result<_, _>>()?;
        if let Some(last) = selected.last() {
            below = last.seq;
        }
        selected = audience.keep(conn, selected).await?;
        rows.extend(servable(conn, directory, hub, records, selected).await?);
        if rows.len() > take || ended {
            break;
        }
        batch = (batch * 2).min(MAX_BATCH);
    }
    let following = rows.get(take).map(|row| row.seq);
    let following_post = rows.get(take).map(Eligibility::of);
    rows.truncate(take);
    let beside = beside(conn, directory, hub, records, &audience.pages, &rows).await?;

    // The rule's function decides the order of what was selected.
    let ordered = RULE.order(OrderingInput {
        posts: rows
            .iter()
            .map(|row| PostAttributes {
                post_id: row.post_id,
                account: row.account,
                pages: [row.places.organisation, row.places.project],
                topic: row.topic,
                published_at: row.published_at,
                seq: row.seq,
            })
            .collect(),
        follows: audience.follower.map(|_| sources.all()),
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
    let mut served = served(sorted, &beside)?;
    if audience.own {
        let posts: Vec<_> = served.posts.iter().map(|p| (p.account, p.places)).collect();
        let readers = places::readers(conn, &audience.pages, &posts).await?;
        for (post, readers) in served.posts.iter_mut().zip(readers) {
            post.readers = Some(readers);
        }
    }
    Ok(Page {
        served,
        following,
        following_post,
    })
}

/// One page of the posts that show on the page `account` of a person, an
/// organisation or a project, newest first, below the sequence
/// number `before`. Empty, as for an account without posts, when the hub
/// deleted the account, a moderator closed it or the `audience` does not read
/// the page, in this read's snapshot. A member finds their project alone. Fails with
/// `sign_in_required` for an account that keeps its posts from the `audience`,
/// whether it has any or not. For their [`own`](Audience::own), every post of
/// `account` but its highlights, which are what the page has with `highlights`,
/// or, with their `device`, every one that it signed.
#[expect(
    clippy::too_many_arguments,
    reason = "one per collaborator: pool, records, page"
)]
pub(crate) async fn account_page(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    audience: &Audience<'_>,
    account: &AccountId,
    highlights: bool,
    before: Option<u64>,
    limit: u32,
) -> Result<Page, Failure> {
    let mut tx = begin_page(pool).await?;
    let mut sources = Sources {
        highlights,
        ..Sources::default()
    };
    if !audience.own {
        let hidden = audience.standing.hidden(&mut tx, &[*account]).await?;
        if !hidden.is_empty() || !audience.reads_page(&mut tx, account).await? {
            tx.commit().await?;
            return Ok(Page::default());
        }
        if !audience.reader.may_read(&mut tx, account).await? {
            return Err(Failure::SignInRequired);
        }
        // An id is of one kind, so the other reads find nothing.
        if !highlights {
            sources.projects.push(*account);
        }
        if audience.member.is_none() {
            sources.accounts.push(*account);
        }
        if audience.member.is_none() && !highlights {
            sources.organisations.push(*account);
        }
    } else {
        sources.accounts.push(*account);
    }
    let page = page(
        &mut tx, directory, hub, records, audience, &sources, before, limit,
    )
    .await?;
    tx.commit().await?;
    Ok(page)
}

/// One page of the posts of everybody that are `about` this, newest first,
/// below the sequence number `before`: those the `audience` reads.
#[expect(
    clippy::too_many_arguments,
    reason = "one per collaborator: pool, records, page"
)]
pub(crate) async fn about_page(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    audience: &Audience<'_>,
    about: About,
    before: Option<u64>,
    limit: u32,
) -> Result<Page, Failure> {
    let mut tx = begin_page(pool).await?;
    let sources = Sources {
        about: Some(about),
        ..Sources::default()
    };
    let page = page(
        &mut tx, directory, hub, records, audience, &sources, before, limit,
    )
    .await?;
    tx.commit().await?;
    Ok(page)
}

/// The pages of `follows` that everyone reads, and the people. What stands on a
/// page that is down does not come to its followers, unless they also follow
/// another place where it shows.
async fn followed(
    conn: &mut PgConnection,
    pages: &[&dyn Pages],
    mut follows: Vec<AccountId>,
) -> Result<Sources, Failure> {
    let mut sources = Sources::default();
    for pages in pages {
        let known = pages.known(conn, &follows).await?;
        let shown = known.iter().filter(|(_, s)| *s == PageStanding::Shown);
        let shown: Vec<AccountId> = shown.map(|(id, _)| *id).collect();
        let known: HashSet<AccountId> = known.into_iter().map(|(id, _)| id).collect();
        follows.retain(|id| !known.contains(id));
        match pages.kind() {
            PageKind::Person => {}
            PageKind::Organisation => {
                sources.accounts.extend(&shown);
                sources.organisations = shown;
            }
            PageKind::Project => sources.projects = shown,
        }
    }
    sources.accounts.extend(follows);
    Ok(sources)
}

/// One page of the following feed of `reader`, whom the `audience` names as
/// its follower: what shows on the pages of the people, organisations and
/// projects they follow when the page is read, newest first, below the sequence
/// number `before`, each post once. Returns the page and the highest sequence number its
/// snapshot sees, the mark of a page read without a cursor. That is the
/// counter's value, the latest publication of the whole hub, also when
/// that publication is withheld, deleted or of an account the reader does
/// not follow.
///
/// Refuses a reader the hub deleted, and leaves out followed accounts that are
/// deleted or closed and pages that not everyone reads, all in the page's
/// snapshot, and then what [`Audience::keep`] does.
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
    audience: &Audience<'_>,
    reader: &AccountId,
    before: Option<u64>,
    limit: u32,
) -> Result<(Page, u64), Failure> {
    let mut tx = begin_page(pool).await?;
    let standing = audience.standing;
    let deleted = standing
        .deleted(&mut tx, std::slice::from_ref(reader))
        .await?;
    if !deleted.is_empty() {
        return Err(account_deleted());
    }
    // The follow graph keeps the edges of a deleted account until the
    // social module's erasure removes them. The page leaves out every
    // account deleted or closed in its own snapshot, before it reads any post.
    let mut follows = graph.following(&mut tx, reader).await?;
    let gone = standing.hidden(&mut tx, &follows).await?;
    follows.retain(|account| !gone.contains(account));
    let sources = followed(&mut tx, &audience.pages, follows).await?;
    let mark: i64 = sqlx::query_scalar("SELECT value FROM posts.publication_counter")
        .fetch_one(&mut *tx)
        .await?;
    let mark = text::seq_from_db(mark)?;
    let page = page(
        &mut tx, directory, hub, records, audience, &sources, before, limit,
    )
    .await?;
    tx.commit().await?;
    Ok((page, mark))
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

/// The posts that name `manifest_id` and are not deleted, with their accounts.
pub(crate) async fn posts_of(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
) -> Result<Vec<(ContentId, AccountId)>, Failure> {
    let posts: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT post_id, account FROM posts.posts WHERE manifest_id = $1 AND NOT deleted",
    )
    .bind(&manifest_id.to_bytes()[..])
    .fetch_all(conn)
    .await?;
    let posts = posts.iter().map(|(post, account)| {
        Ok((
            text::post_id_from_db(post)?,
            text::account_from_db(account)?,
        ))
    });
    posts.collect()
}

/// Who still needs `manifest_id` for a post that names it. Locks nothing, see
/// [`ws_core::ManifestUsers`] for why that suffices.
pub(crate) async fn manifest_use(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
) -> Result<ManifestUse, sqlx::Error> {
    let posts: Vec<(bool, bool)> = sqlx::query_as(
        "SELECT DISTINCT withheld_by IS NOT NULL, delete_on_lift FROM posts.posts
         WHERE manifest_id = $1 AND NOT deleted",
    )
    .bind(&manifest_id.to_bytes()[..])
    .fetch_all(conn)
    .await?;
    let uses = posts.into_iter().map(|post| match post {
        (false, _) => ManifestUse::Served,
        (true, false) => ManifestUse::Withheld,
        (true, true) => ManifestUse::Kept,
    });
    Ok(uses.max().unwrap_or(ManifestUse::Unused))
}

/// Takes the advisory lock of `post_id` shared for the rest of the
/// transaction, see [`ws_core::PublishedPosts::lock_post`], and returns
/// the post's account if the hub published the post, did not delete it,
/// does not withhold it, and everyone reads it on one of `pages` or on its
/// author's timeline, or `reader` as a member of its project. The publication
/// and the deletion of a post take the same lock exclusively, so they wait for
/// this one, and it waits for them.
pub(crate) async fn lock_published(
    conn: &mut PgConnection,
    pages: &[&dyn Pages],
    post_id: &ContentId,
    reader: Option<&AccountId>,
) -> Result<Option<AccountId>, Failure> {
    lock_post_shared(conn, post_id).await?;
    let found = published_accounts(conn, pages, std::slice::from_ref(post_id), reader).await?;
    Ok(found.first().map(|(_, account)| *account))
}

/// The accounts of the posts of `post_ids` that [`lock_published`] finds.
/// Locks nothing.
pub(crate) async fn published_accounts(
    conn: &mut PgConnection,
    pages: &[&dyn Pages],
    post_ids: &[ContentId],
    reader: Option<&AccountId>,
) -> Result<Vec<(ContentId, AccountId)>, Failure> {
    let ids: Vec<Vec<u8>> = post_ids.iter().map(|id| id.to_bytes().to_vec()).collect();
    let rows: Vec<PlacedRow> = sqlx::query_as(
        "SELECT post_id, account, organisation, project, on_timeline, highlight, author_left
         FROM posts.posts
         WHERE post_id = ANY($1) AND NOT deleted AND withheld_by IS NULL",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let mut found = Vec::with_capacity(rows.len());
    let mut posts = Vec::with_capacity(rows.len());
    for (post_id, account, organisation, project, on_timeline, highlight, author_left) in rows {
        let account = text::account_from_db(&account)?;
        found.push((text::post_id_from_db(&post_id)?, account));
        let places = Places::from_db((organisation, project, on_timeline, highlight, author_left))?;
        posts.push((account, places));
    }
    let shown = places::shown(conn, pages, reader, &posts).await?;
    let found = found.into_iter().zip(shown);
    Ok(found
        .filter_map(|(post, places)| places.map(|_| post))
        .collect())
}

/// A post id, its account and its places.
type PlacedRow = (
    Vec<u8>,
    Vec<u8>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    bool,
    bool,
    bool,
);

// Moderation.

/// The post `post_id` as the hub holds it, unless it is deleted, with its
/// manifest from `manifests`, see [`ws_core::PublishedPosts::held_post`].
/// Unlike [`read`] it asks for no key's standing: a moderator also decides
/// about a post the hub may not serve. Locks nothing.
pub(crate) async fn held(
    conn: &mut PgConnection,
    post_id: &ContentId,
    manifests: &dyn ManifestRecords,
) -> Result<Option<HeldPost>, Failure> {
    let row: Option<HeldRow> = sqlx::query_as(
        "SELECT withheld_by IS NOT NULL, delete_on_lift, kept, envelope, record, signer_key_id,
                media_key_id, manifest_id, CASE WHEN withheld_by IS NULL AND NOT kept THEN topic END,
                CASE WHEN withheld_by IS NULL AND NOT kept THEN area END, marked_as_ad, paid_by
         FROM posts.posts LEFT JOIN posts.paid USING (post_id)
         WHERE post_id = $1 AND NOT deleted",
    )
    .bind(&post_id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let (withheld, deleted, kept, envelope, record, signer, ..) = row;
    let (.., media_key, manifest, topic, area, marked_as_ad, paid_by) = row;
    let manifest = match manifest.as_deref().map(text::post_id_from_db).transpose()? {
        Some(id) => HeldManifest::read(manifests, conn, id).await?,
        None => None,
    };
    Ok(Some(HeldPost {
        standing: match (withheld, deleted) {
            _ if kept => PostStanding::Deleted,
            (true, true) => PostStanding::WithheldDeleted,
            (true, false) => PostStanding::Withheld,
            (false, _) => PostStanding::Published,
        },
        topic,
        area: area_from_db(area.as_deref()),
        marked_as_ad,
        paid_by: paid_by.map(|id| text::account_from_db(&id)).transpose()?,
        envelope,
        record,
        signer_key_id: text::key_id_from_db(&signer)?,
        media_key_id: text::key_id_from_db(&media_key)?,
        manifest,
    }))
}

/// A row of a post that is not deleted: whether a decision withholds it and
/// whether its author deleted it since, whether only a case keeps it, its
/// envelope, record, signer, media key and manifest id, the topic and the place a
/// decision can take off it, whether it has the hub's mark, and who paid for it.
type HeldRow = (
    bool,
    bool,
    bool,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Option<Vec<u8>>,
    Option<String>,
    Option<String>,
    bool,
    Option<Vec<u8>>,
);

/// Marks the post as an advertisement, or takes the mark off, see
/// [`ws_core::PublishedPosts::mark_as_ad`].
pub(crate) async fn mark_as_ad(
    conn: &mut PgConnection,
    post_id: &ContentId,
    marked: bool,
) -> Result<bool, Failure> {
    lock_post(conn, post_id).await?;
    let envelope: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT envelope FROM posts.posts
         WHERE post_id = $1 AND NOT deleted AND marked_as_ad <> $2
               AND NOT ($2 AND (kept OR withheld_by IS NOT NULL))",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(marked)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(envelope) = envelope else {
        return Ok(false);
    };
    let post = SignedPost::from_bytes(&envelope)
        .and_then(|signed| signed.read_stored())
        .map_err(|_| Failure::Internal("a stored post does not parse"))?;
    if marked && post.paid_partnership() {
        return Ok(false);
    }
    sqlx::query("UPDATE posts.posts SET marked_as_ad = $2 WHERE post_id = $1")
        .bind(&post_id.to_bytes()[..])
        .bind(marked)
        .execute(&mut *conn)
        .await?;
    Ok(true)
}

/// Withholds the post `post_id` for the decision of the case `case_id`,
/// on the caller's transaction: no route serves it and [`lock_published`]
/// finds it no more. The post keeps its envelope, record and manifest.
/// Takes the post id lock, so a deletion, a like or a comment of the post
/// waits for it or it for them. A deleted post stays deleted, and a
/// withheld one keeps the case that withheld it first, so a second call
/// changes nothing, nor does a call for any case whose withholding of the
/// post [`lift`] lifted, however many cases came after it. A post kept after
/// its author deleted it is from then on one the author deleted while the
/// removal withheld it. Returns whether
/// the post is withheld now: false when no post that is not deleted has
/// this id, or this case's withholding was lifted.
pub(crate) async fn withhold(
    conn: &mut PgConnection,
    post_id: &ContentId,
    case_id: [u8; 16],
) -> Result<bool, Failure> {
    lock_post(conn, post_id).await?;
    let withheld = sqlx::query(
        "UPDATE posts.posts
         SET withheld_by = CASE WHEN kept THEN $2 ELSE coalesce(withheld_by, $2) END, kept = false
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
/// again. With `next`, a case that withholds it too, it is neither. Takes
/// the post id lock, as [`withhold`]. A post this case does not withhold, deleted or gone with its account, stays as it is, so a
/// second call changes nothing.
pub(crate) async fn lift(
    tx: &mut Transaction<'_, Postgres>,
    post_id: &ContentId,
    case_id: [u8; 16],
    next: Option<[u8; 16]>,
) -> Result<(), Failure> {
    lock_post(tx, post_id).await?;
    let id = &post_id.to_bytes()[..];
    let lifted: Option<(Vec<u8>, bool)> = sqlx::query_as(
        "SELECT account, withheld_by IS NOT DISTINCT FROM $2 AND delete_on_lift AND NOT $3
         FROM posts.posts WHERE post_id = $1 AND NOT deleted",
    )
    .bind(id)
    .bind(&case_id[..])
    .bind(next.is_some())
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
        Some((account, false)) => {
            sqlx::query(
                "UPDATE posts.posts SET withheld_by = $3 WHERE post_id = $1 AND withheld_by = $2",
            )
            .bind(id)
            .bind(&case_id[..])
            .bind(next.as_ref().map(|next| &next[..]))
            .execute(&mut **tx)
            .await?;
            let manifest = post_manifest(tx, post_id).await?;
            release_manifest(tx, &text::account_from_db(&account)?, manifest).await
        }
        None => Ok(()),
    }
}

// Account deletion.

/// How many rows one batch of [`erase`] deletes at most.
pub(crate) const ERASE_BATCH: i64 = 100;

/// Removes every row of `account`, which the hub deleted: its posts and
/// its deleted post ids with everything stored with them, the publication
/// records and requests included. What the account published in the voice of an
/// organisation stays, without the account and the request that names it. Publishes nothing. Keeps the hub media
/// keys, which belong to the hub.
///
/// Works in batches of at most [`ERASE_BATCH`] rows, each its own
/// transaction, first their views, then the posts that are not deleted, through
/// `posts_by_account_seq`, then the deleted ones, through
/// `posts_deleted_by_account_seq`, last those of an organisation, through
/// `posts_by_published_by`, and what was attached to `account`, an
/// organisation that closed, which stays where else it stands, and what it paid
/// for ([`paid::forget`]). Each batch only deletes, so the handler
/// is idempotent, and after a crash the next delivery goes on with the
/// rows that are left.
///
/// The deleted post ids go too. Section 12.1 keeps them so that the hub
/// never publishes one again, and that holds without them: a publication
/// needs an accepted request of the post's account, and the hub accepts no
/// request of a deleted account again (identity section 9.5).
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    for sql in [
        "DELETE FROM posts.views WHERE post_id IN (
             SELECT v.post_id FROM posts.views v JOIN posts.posts p USING (post_id)
             WHERE p.account = $1 ORDER BY v.post_id LIMIT $2 FOR UPDATE OF v)",
        "DELETE FROM posts.posts WHERE post_id IN (
             SELECT post_id FROM posts.posts WHERE account = $1 AND NOT deleted
             ORDER BY seq DESC LIMIT $2)",
        "DELETE FROM posts.posts WHERE post_id IN (
             SELECT post_id FROM posts.posts WHERE account = $1 AND deleted
             ORDER BY seq LIMIT $2)",
        "UPDATE posts.posts
         SET published_by = NULL, request_key_id = NULL, request_signature = NULL,
             request_method = NULL, request_path = NULL, request_query = NULL,
             request_body_hash = NULL, request_body = NULL
         WHERE post_id IN (
             SELECT post_id FROM posts.posts WHERE published_by = $1
             ORDER BY seq LIMIT $2)",
        "UPDATE posts.posts SET organisation = NULL
         WHERE post_id IN (
             SELECT post_id FROM posts.posts WHERE organisation = $1
             ORDER BY seq DESC LIMIT $2 FOR UPDATE)",
    ] {
        in_batches(pool, sql, account).await?;
    }
    sqlx::query("DELETE FROM posts.kept_out WHERE account = $1")
        .bind(&account.as_bytes()[..])
        .execute(pool)
        .await?;
    paid::forget(pool, account).await
}

/// Runs `sql`, which changes at most `$2` rows of the id `$1` so that it finds
/// them no more, until none is left, each time in a transaction of its own. One
/// that takes a page off posts picks them `FOR UPDATE`: a post whose author
/// moves it to another page meanwhile is no longer picked, and stays there.
async fn in_batches(pool: &PgPool, sql: &'static str, id: &AccountId) -> Result<(), Failure> {
    loop {
        let mut tx = begin(pool).await?;
        let changed = sqlx::query(sql)
            .bind(&id.as_bytes()[..])
            .bind(ERASE_BATCH)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        tx.commit().await?;
        if changed < ERASE_BATCH.unsigned_abs() {
            return Ok(());
        }
    }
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
    /// The member who published it for an organisation, for its owners. `None`
    /// for a deleted post, and once that member is erased.
    pub(crate) published_by: Option<Vec<u8>>,
    /// `None` for what a member published for an organisation: the request is
    /// theirs, by a key of their own.
    pub(crate) request: Option<StoredRequest>,
    /// Where it shows, as a JSON object, with the request that last said so
    /// after the publication, if a person sent one. `None` for a deleted post,
    /// and for one that was never placed and is on its author's timeline alone.
    pub(crate) places: Option<String>,
    /// The topic it has, `None` for a deleted post.
    pub(crate) topic: Option<Topic>,
    /// The place it is about, `None` for a deleted post.
    pub(crate) area: Option<Area>,
    /// Whether it has the hub's mark, false for a deleted post.
    pub(crate) marked_as_ad: bool,
    /// Whether its author keeps it out of collections, false for a deleted post.
    pub(crate) kept_out: bool,
    /// The organisation that paid for it, `None` for a deleted post.
    pub(crate) paid_by: Option<Vec<u8>>,
}

/// The columns that [`export_row`] reads, as a literal for `concat!`.
macro_rules! select_export {
    () => {
        "SELECT post_id, seq, received_at, published_at,
                CASE WHEN NOT delete_on_lift THEN envelope END AS envelope,
                CASE WHEN NOT delete_on_lift THEN signer_key_id END AS signer_key_id,
                CASE WHEN NOT delete_on_lift THEN record END AS record,
                CASE WHEN NOT delete_on_lift THEN media_key_id END AS media_key_id,
                CASE WHEN NOT deleted AND NOT delete_on_lift THEN published_by END AS published_by,
                CASE WHEN published_by IS NULL THEN request_key_id END AS request_key_id,
                request_signature, request_method, request_path, request_query,
                request_body_hash, CASE WHEN NOT delete_on_lift THEN request_body END AS request_body,
                CASE WHEN NOT delete_on_lift AND NOT deleted AND (placed_with IS NOT NULL
                    OR organisation IS NOT NULL OR project IS NOT NULL OR NOT on_timeline) THEN json_build_object(
                    'organisation', encode(organisation, 'hex'), 'project', encode(project, 'hex'),
                    'on_timeline', on_timeline, 'highlight', highlight, 'author_left', author_left AND project IS NOT NULL,
                    'request', placed_with::json)::text END AS places,
                CASE WHEN NOT delete_on_lift THEN topic END AS topic,
                CASE WHEN NOT delete_on_lift THEN area END AS area,
                marked_as_ad AND NOT delete_on_lift AS marked_as_ad,
                not_in_collections AND NOT delete_on_lift AS kept_out,
                CASE WHEN NOT delete_on_lift THEN paid_by END AS paid_by
         FROM posts.posts LEFT JOIN posts.paid USING (post_id)"
    };
}

/// One page of the account's rows for the export, oldest first by
/// sequence number, after the number `after`: the posts that are not
/// deleted, or with `deleted` the deleted ones, among them each whose row stays
/// for a case, with nothing that tells it from the others. Each kind reads
/// through its own index.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    deleted: bool,
    after: u64,
) -> Result<Vec<ExportRow>, Failure> {
    let sql = if deleted {
        concat!(
            select_export!(),
            " WHERE account = $1 AND (deleted OR delete_on_lift) AND seq > $2 ORDER BY seq LIMIT $3"
        )
    } else {
        concat!(
            select_export!(),
            " WHERE account = $1 AND NOT deleted AND NOT delete_on_lift AND seq > $2 ORDER BY seq LIMIT $3"
        )
    };
    let rows = sqlx::query(sql)
        .bind(&account.as_bytes()[..])
        .bind(text::seq_to_db(after)?)
        .bind(EXPORT_PAGE)
        .fetch_all(&mut *conn)
        .await?;
    rows.iter().map(export_row).collect()
}

fn export_row(db: &PgRow) -> Result<ExportRow, Failure> {
    let published = match (
        db.try_get("envelope")?,
        db.try_get("signer_key_id")?,
        db.try_get("record")?,
        db.try_get("media_key_id")?,
    ) {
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
    // The table holds the whole request or none of it.
    let request = match db.try_get("request_key_id")? {
        Some(key_id) => Some(StoredRequest {
            key_id,
            signature: db.try_get("request_signature")?,
            method: db.try_get("request_method")?,
            path: db.try_get("request_path")?,
            query: db.try_get("request_query")?,
            body_hash: db.try_get("request_body_hash")?,
            body: db.try_get("request_body")?,
        }),
        None => None,
    };
    Ok(ExportRow {
        post_id: text::post_id_from_db(db.try_get("post_id")?)?,
        seq: text::seq_from_db(db.try_get("seq")?)?,
        received_at: text::time_from_db(db.try_get("received_at")?)?,
        published_at: text::time_from_db(db.try_get("published_at")?)?,
        published,
        published_by: db.try_get("published_by")?,
        request,
        places: db.try_get("places")?,
        topic: topic_from_db(db.try_get("topic")?),
        area: area_from_db(db.try_get("area")?),
        marked_as_ad: db.try_get("marked_as_ad")?,
        kept_out: db.try_get("kept_out")?,
        paid_by: db.try_get("paid_by")?,
    })
}

/// A post that a member published in the voice of an organisation, for that
/// member's export.
pub(crate) struct VoicePost {
    pub(crate) seq: u64,
    pub(crate) post_id: ContentId,
    pub(crate) organisation: AccountId,
    pub(crate) published_at: u64,
}

/// One page of what `person` published in the voice of an organisation, oldest
/// first, after the number `after`. A deleted or removed post is among them,
/// with nothing that tells it from the others.
pub(crate) async fn voice_page(
    conn: &mut PgConnection,
    person: &AccountId,
    after: u64,
) -> Result<Vec<VoicePost>, Failure> {
    let rows: Vec<(i64, Vec<u8>, Vec<u8>, i64)> = sqlx::query_as(
        "SELECT seq, post_id, account, published_at FROM posts.posts
         WHERE published_by = $1 AND seq > $2 ORDER BY seq LIMIT $3",
    )
    .bind(&person.as_bytes()[..])
    .bind(text::seq_to_db(after)?)
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|(seq, post_id, account, published_at)| {
            Ok(VoicePost {
                seq: text::seq_from_db(seq)?,
                post_id: text::post_id_from_db(&post_id)?,
                organisation: text::account_from_db(&account)?,
                published_at: text::time_from_db(published_at)?,
            })
        })
        .collect()
}

/// Those of `post_ids` that `person` published in the voice of an organisation.
pub(crate) async fn published_by(
    conn: &mut PgConnection,
    person: &AccountId,
    post_ids: &[ContentId],
) -> Result<Vec<ContentId>, Failure> {
    let ids: Vec<Vec<u8>> = post_ids.iter().map(|id| id.to_bytes().to_vec()).collect();
    let found: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT post_id FROM posts.posts WHERE post_id = ANY($1) AND published_by = $2",
    )
    .bind(ids)
    .bind(&person.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?;
    found.iter().map(|id| text::post_id_from_db(id)).collect()
}

/// Who published the post `post_id` of `organisation`, `None` inside once they
/// deleted their account. `None` if the organisation has no such post, or
/// deleted it.
pub(crate) async fn publisher(
    pool: &PgPool,
    organisation: &AccountId,
    post_id: &ContentId,
) -> Result<Option<Option<AccountId>>, Failure> {
    let found: Option<Option<Vec<u8>>> = sqlx::query_scalar(
        "SELECT published_by FROM posts.posts
         WHERE post_id = $1 AND account = $2 AND NOT deleted AND NOT delete_on_lift",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&organisation.as_bytes()[..])
    .fetch_optional(pool)
    .await?;
    found
        .map(|person| person.map(|id| text::account_from_db(&id)).transpose())
        .transpose()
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
        for list in [PAGE_SQL, OWN_SQL, DEVICE_SQL] {
            let mut rest = list.to_owned();
            for table in ["q", "r", "s", "p"] {
                assert!(rest.contains(&order(table)), "{table}: {list}");
                rest = rest.replace(&order(table), "");
            }
            assert!(!rest.contains("ORDER BY"), "{list}");
        }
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
