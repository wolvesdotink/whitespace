//! The module's records: published posts, deleted post ids and the hub
//! media keys that signed records. Every query of the module's schema
//! lives here. Another module's records are read only through the
//! [`KeyDirectory`] and the [`FollowGraph`] of `ws-core`, on the same
//! connection.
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
//!    other;
//! 2. the shared lock on the post's signing key, through
//!    [`KeyDirectory::lock_device_key`], which a revocation of that key
//!    waits for;
//! 3. the publication counter, the one row of `publication_counter`,
//!    with `SELECT ... FOR UPDATE`, held until the commit;
//! 4. the hub clock row, which the identity module locks when it moves the
//!    clock forward, through [`KeyDirectory::hub_clock`];
//! 5. the row of the hub media key in `media_keys` if it inserts it, and
//!    the rows of the event in the outbox, which no other transaction
//!    holds: the counter lets one publication at a time get this far.
//!
//! A retry and a refused post take the first two and then the clock, and
//! never the counter. The identity module takes a key's lock before the
//! clock row and never takes the counter or any other lock of this
//! module. So every transaction that takes two of these locks takes them
//! in the order above, and no two transactions wait for each other in a
//! cycle: the identity module waits for a publication only on a key or
//! the clock, and a publication that holds the clock row holds the
//! counter and the key already and waits for nothing the identity module
//! holds. Two publications of different posts share the counter row, the
//! clock row and the media key row, and ask for them in the same order.
//!
//! # The publication sequence
//!
//! Every published post gets a sequence number from the counter, its
//! `seq`. A publication holds the counter row from before it reads the
//! clock until it commits, and the next publication takes the row only
//! after that. So publications commit in the order of their numbers, and a
//! snapshot that sees number n sees every number below n: no lower number
//! becomes visible after a higher one. The counter's value in a snapshot
//! is the highest number that snapshot sees.
//!
//! The clock is read under the counter, after the commit of every lower
//! number, and the hub clock never goes back. So the publication time
//! never decreases as the sequence number grows, and "newest first by the
//! hub's publication time" (section 12.3) is the same order as "highest
//! sequence number first", with the sequence number deciding among posts
//! of one second. Every list orders by the number, see [`PAGE_SQL`].
//!
//! The cost: publications commit one after another through a section that
//! holds the counter. It reads the clock, runs the two checks that need
//! the time, signs the record with ML-DSA-65, inserts the media key row,
//! the event and the post, and commits. The record is signed inside,
//! because it carries the time. Everything else comes before the counter:
//! the post id and key locks, the signature check of the envelope, the
//! parse and the publish rule ([`check::untimed`], [`check::publishable`]).
//!
//! The clock is read after the key's lock is held. So a revocation of the
//! key is either recorded before, and the publication sees its R, which is
//! at or before the clock reading because the clock never goes back, or
//! it waits until the publication commits and then reads the clock itself,
//! so its R is at or after the receipt time. If R equals the receipt time,
//! the post counts as received at R, so the hub stops serving it (section
//! 15), which the reads below do.
//!
//! A deletion takes only the advisory lock of its post id.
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
//! [`page`]. So an answer is the same with or without a withheld row, and
//! a cursor never names a post the hub did not serve.
//!
//! # The work of a feed page
//!
//! A page of the feed reads each followed account on its own, through a
//! lateral join over the followed accounts, and merges the rows: see
//! [`PAGE_SQL`] and [`NEW_PAGE_SQL`]. A batch reads at most `batch` rows
//! per account in display order, or, in the walk of new posts, the
//! account's posts above the mark. Either way it costs one index descent
//! per followed account, even for an account without posts, and never
//! reads an account's older history. `tests::plan` holds both queries to
//! these bounds, under custom and generic plans. The social module lets
//! an account follow up to 5000 accounts, which is the most descents one
//! batch makes.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    Caller, DeviceKeyRecord, FollowGraph, KeyDirectory, SignedParts, publish as publish_event,
};
use ws_crypto::ContentHash;
use ws_protocol::post::{Publication, Receipts, SignedPost};
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use crate::check;
use crate::env::Env;
use crate::error::{Code, Failure};
use crate::events::{PostDeleted, PostPublished};
use crate::hooks::hook;
use crate::keys::HubMediaKey;
use crate::ordering::{OrderingInput, PostAttributes, Rule};
use crate::text;

/// The first key of every advisory lock of this module, "post" in ASCII.
/// The second key comes from the post id, see [`post_lock_key`]. Other
/// code that uses two-key advisory locks picks another first key.
pub(crate) const POST_LOCK_CLASS: i32 = 0x706f_7374;

/// The rule of every list the store serves.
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

/// A place in a list: the publication time and the post id of a post.
/// A page holds the posts below it in the order of the rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Position {
    pub(crate) published_at: u64,
    pub(crate) post_id: [u8; 33],
}

/// A post the store may serve: its envelope and record, exactly as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServedPost {
    pub(crate) post_id: ContentId,
    pub(crate) envelope: Vec<u8>,
    pub(crate) record: Vec<u8>,
    pub(crate) position: Position,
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
    /// The position of the last post of the page, if the list goes on
    /// after it with a post the hub serves.
    pub(crate) next: Option<Position>,
}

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

async fn earlier(conn: &mut PgConnection, post_id: &ContentId) -> Result<Option<Earlier>, Failure> {
    let row: Option<(bool, i64, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT deleted, received_at, record FROM posts.posts WHERE post_id = $1")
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
/// 1. Take the post id's lock, read what the store has for the id, and
///    lock the signing key's standing.
/// 2. For a new post id, the checks that need no time
///    ([`check::untimed`], [`check::publishable`]).
/// 3. Lock the publication counter, then read the hub clock: the receipt
///    and publication time.
/// 4. The checks that need the time ([`check::timed`]).
/// 5. Sign the record with `media_key`: received and published at the
///    clock reading. Store the envelope, the record, the publication
///    request `request` and the event, take the next sequence number, and
///    commit.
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
pub(crate) async fn publish(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    media_key: &HubMediaKey,
    caller: &Caller,
    request: &SignedParts<'_>,
    signed: &SignedPost,
    env: &Env,
) -> Result<Outcome, Failure> {
    let post_id = signed.content_id();
    let account = caller.account();
    let mut tx = begin(pool).await?;
    lock_post(&mut tx, &post_id).await?;
    let earlier = earlier(&mut tx, &post_id).await?;
    let standing = directory
        .lock_device_key(&mut tx, &signed.signer_key_id())
        .await?;
    let checked = match &earlier {
        None => check::untimed(signed, standing.as_ref(), &account)
            .and_then(|post| check::publishable(&post).map(|()| post))
            .ok(),
        Some(_) => None,
    };
    let Some(post) = checked else {
        // No new record: the clock decides the answer only.
        let now = directory.hub_clock(&mut tx).await?;
        hook!(env, PublishLocked);
        let received_at = earlier.as_ref().map_or(now, |e| e.received_at);
        let decision = decide(
            signed,
            standing.as_ref(),
            &account,
            received_at,
            now,
            earlier,
        );
        tx.commit().await?;
        return match decision {
            Decision::Refuse(failure) => Err(failure),
            Decision::Existing(record) => Ok(Outcome::Existing(record)),
            Decision::Publish(_) => Err(Failure::Internal(
                "a post the checks without the time refused passed them with it",
            )),
        };
    };
    hook!(env, PublishChecked);

    // The serialized section: the counter row, held until the commit, and
    // the clock read after it. See the module docs.
    let last: i64 = sqlx::query_scalar("SELECT value FROM posts.publication_counter FOR UPDATE")
        .fetch_one(&mut *tx)
        .await?;
    let now = directory.hub_clock(&mut tx).await?;
    hook!(env, PublishLocked);
    if let Err(failure) = check::timed(&post, standing.as_ref(), now, now) {
        tx.commit().await?;
        return Err(failure);
    }

    let record = Publication::new(post_id, account, Receipts::new(now, None), now)
        .and_then(|record| record.sign(media_key.signing_key()))
        .map_err(|_| Failure::Internal("signing a publication record failed"))?;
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
                                  request_query, request_body_hash, request_body)
         VALUES ($1, $2, $3, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&account.as_bytes()[..])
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
    .execute(&mut *tx)
    .await?;
    hook!(env, PublishRecorded);
    tx.commit().await?;
    Ok(Outcome::Published(record.as_bytes().to_vec()))
}

/// What a publication without a new record answers: a refusal, or the
/// record of the first publication.
enum Decision {
    Refuse(Failure),
    Existing(Vec<u8>),
    Publish(ws_protocol::post::VerifiedPost),
}

fn decide(
    signed: &SignedPost,
    standing: Option<&DeviceKeyRecord>,
    account: &AccountId,
    received_at: UnixTime,
    now: UnixTime,
    earlier: Option<Earlier>,
) -> Decision {
    let post = match check::verify(signed, standing, account, received_at, now) {
        Ok(post) => post,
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
        None => match check::publishable(&post) {
            Ok(()) => Decision::Publish(post),
            Err(failure) => Decision::Refuse(failure),
        },
    }
}

/// Deletes the post `post_id` of `account`. Returns whether this call
/// deleted it: `false` if it was deleted before. Section 5.3: the request
/// passed the acceptance step, and the post's publication record must
/// name the account the request acts for, which the stored row does.
///
/// # Errors
///
/// `post_not_found` if the hub never published the post id, or published
/// it for another account. The two answers are the same, so a deletion
/// tells nobody whether another account's post exists.
pub(crate) async fn delete(
    pool: &PgPool,
    account: &AccountId,
    post_id: &ContentId,
    env: &Env,
) -> Result<bool, Failure> {
    let mut tx = begin(pool).await?;
    lock_post(&mut tx, post_id).await?;
    hook!(env, DeleteLocked);
    let row: Option<(Vec<u8>, bool)> =
        sqlx::query_as("SELECT account, deleted FROM posts.posts WHERE post_id = $1")
            .bind(&post_id.to_bytes()[..])
            .fetch_optional(&mut *tx)
            .await?;
    let deleted = match row {
        Some((owner, deleted)) if owner == account.as_bytes() => deleted,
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
    sqlx::query(
        "UPDATE posts.posts
         SET deleted = true, envelope = NULL, signer_key_id = NULL, record = NULL,
             media_key_id = NULL, request_body = NULL
         WHERE post_id = $1",
    )
    .bind(&post_id.to_bytes()[..])
    .execute(&mut *tx)
    .await?;
    let event = PostDeleted {
        post_id: post_id.to_text(),
        account: text::hex(account.as_bytes()),
    };
    publish_event(&mut tx, &event)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    tx.commit().await?;
    Ok(true)
}

/// A stored post that is not deleted, as a page or a read selects it.
struct Row {
    post_id: ContentId,
    account: AccountId,
    received_at: UnixTime,
    position: Position,
    envelope: Vec<u8>,
    signer_key_id: KeyId,
    record: Vec<u8>,
}

type DbRow = (
    Vec<u8>,
    Vec<u8>,
    i64,
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
);

/// The columns of a [`DbRow`], as a literal for `concat!`.
macro_rules! select_posts {
    () => {
        "SELECT post_id, account, received_at, published_at, envelope,
                signer_key_id, record
         FROM posts.posts"
    };
}

fn row(db: DbRow) -> Result<Row, Failure> {
    let (post_id, account, received_at, published_at, envelope, signer, record) = db;
    let missing = || Failure::Internal("a published post without its envelope or record");
    let published_at = text::time_from_db(published_at)?;
    let post_bytes: [u8; 33] = post_id
        .as_slice()
        .try_into()
        .map_err(|_| Failure::Internal("a post id of the wrong length in the database"))?;
    Ok(Row {
        post_id: text::post_id_from_db(&post_id)?,
        account: text::account_from_db(&account)?,
        received_at: UnixTime::from_secs(text::time_from_db(received_at)?),
        position: Position {
            published_at,
            post_id: post_bytes,
        },
        envelope: envelope.ok_or_else(missing)?,
        signer_key_id: text::key_id_from_db(&signer.ok_or_else(missing)?)?,
        record: record.ok_or_else(missing)?,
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
/// before its receipt time (section 15).
async fn servable(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    rows: Vec<Row>,
) -> Result<Vec<Row>, Failure> {
    let mut signers: Vec<KeyId> = rows.iter().map(|row| row.signer_key_id).collect();
    signers.sort_unstable();
    signers.dedup();
    let standings = directory.device_keys(conn, &signers).await?;
    let standing = |id: &KeyId| {
        standings
            .iter()
            .find(|(key, _)| key == id)
            .map(|(_, record)| record)
    };
    Ok(rows
        .into_iter()
        .filter(|row| may_serve(standing(&row.signer_key_id), &row.account, row.received_at))
        .collect())
}

fn served(rows: Vec<Row>) -> Served {
    Served {
        posts: rows
            .into_iter()
            .map(|row| ServedPost {
                post_id: row.post_id,
                envelope: row.envelope,
                record: row.record,
                position: row.position,
            })
            .collect(),
    }
}

/// The post `post_id`, or `None` if
/// the hub may not serve it: never published, deleted, or signed by a key
/// revoked at or before its receipt time. The three are not told apart.
pub(crate) async fn read(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    post_id: &ContentId,
) -> Result<Option<Served>, Failure> {
    let mut tx = begin_read(pool).await?;
    let found: Option<DbRow> = sqlx::query_as(concat!(
        select_posts!(),
        " WHERE post_id = $1 AND NOT deleted"
    ))
    .bind(&post_id.to_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some(found) = found else {
        return Ok(None);
    };
    let rows = servable(&mut tx, directory, vec![row(found)?]).await?;
    tx.commit().await?;
    Ok((!rows.is_empty()).then(|| served(rows)))
}

/// The bounds of a page: the posts strictly below `before` in the order
/// of the rule, or from the top without it, whose sequence number is
/// above `seq_above` and at or below `seq_at_most`. Sequence numbers start
/// at 1, so a `seq_above` of 0 leaves nothing out at the bottom.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bounds {
    pub(crate) before: Option<Position>,
    pub(crate) seq_above: u64,
    pub(crate) seq_at_most: u64,
}

impl Bounds {
    /// Every post, from the top.
    pub(crate) const fn all() -> Self {
        Self {
            before: None,
            seq_above: 0,
            seq_at_most: i64::MAX.unsigned_abs(),
        }
    }
}

/// The columns of a page query, from the lateral rows `p`.
macro_rules! select_page {
    () => {
        "SELECT p.post_id, p.account, p.received_at, p.published_at, p.envelope,
                p.signer_key_id, p.record
         FROM unnest($1::bytea[]) AS f(account)
         CROSS JOIN LATERAL ("
    };
}

/// The end of a page query: the rows of all accounts together, in the
/// order of the rule, at most `$limit`.
macro_rules! merge_page {
    ($limit:literal) => {
        concat!(
            "
         ) p
         ORDER BY p.published_at DESC, p.post_id DESC
         LIMIT ",
            $limit
        )
    };
}

/// The query of a page of a creator's posts, or of a walk of the feed
/// without a lower sequence bound. For each account `$1` names, it reads
/// at most `$5` rows through the index `posts_by_account`, in the order of
/// the rule, from the place `($2, $3)` down, skipping posts above the
/// walk's upper bound `$4`. Then it merges them and keeps the first `$5`.
/// So a page reads at most `$5` rows per account, however long the
/// accounts' histories are, plus the posts published since the walk
/// began, which it skips.
///
/// The query has no lower sequence bound, not even a bound of 0 that
/// holds for every post: with one, a generic plan, made once for all
/// parameter values, takes the range of sequence numbers for a narrow one
/// and reads every post of the accounts through `posts_by_account_seq`.
/// `tests::plan` holds both plans to the rows they read.
///
/// Both `ORDER BY` clauses are the rule's, see `Rule::sql_order`, and a
/// unit test holds them together. Without a cursor the page starts below
/// a place above every post: no post id is all ones, because its first
/// byte names a hash algorithm.
pub(crate) const PAGE_SQL: &str = concat!(
    select_page!(),
    "
         SELECT q.* FROM posts.posts q
         WHERE q.account = f.account AND NOT q.deleted
           AND (q.published_at, q.post_id) < ($2, $3)
           AND q.seq <= $4
         ORDER BY q.published_at DESC, q.post_id DESC
         LIMIT $5",
    merge_page!("$5")
);

/// The query of a page of a walk of new posts, with the lower sequence
/// bound `$4`. For each account, it finds the posts above `$4` through the
/// index `posts_by_account_seq`, keeps the first `$6` in the order of the
/// rule below the place `($2, $3)`, and merges as [`PAGE_SQL`] does. The
/// display order index would read an account's whole history to find that
/// it has no new post, so this query reads each account's new posts
/// instead, and sorts them, which are few when the mark is recent.
pub(crate) const NEW_PAGE_SQL: &str = concat!(
    select_page!(),
    "
         SELECT q.* FROM posts.posts q
         WHERE q.account = f.account AND NOT q.deleted
           AND q.seq > $4 AND q.seq <= $5
           AND (q.published_at, q.post_id) < ($2, $3)
         ORDER BY q.published_at DESC, q.post_id DESC
         LIMIT $6",
    merge_page!("$6")
);

/// The most rows one batch of a page reads. See [`page`].
const MAX_BATCH: i64 = 1024;

/// One page of at most `limit` posts of `accounts` within `bounds`, in
/// the order of the rule, with only posts the hub may serve. `follows` is
/// the reader's follow graph for a list built from it.
///
/// The page, its end and its cursor depend on servable rows only, so a
/// withheld row changes nothing in the answer. The page scans the rows
/// below the cursor in batches, in the order of the rule, drops the
/// withheld ones by the key directory, and goes on until it holds
/// `limit + 1` servable rows or the rows end. The first `limit` are the
/// page. The extra one only tells that the list goes on, and the cursor
/// names the last post of the page, which the hub serves.
///
/// The first batch reads `limit + 1` rows, and each further batch twice as
/// many as the one before, up to [`MAX_BATCH`]. A page whose rows are all
/// servable costs one query. Withheld rows are rare: a post is withheld
/// only when its key's revocation is recorded at or before its receipt
/// time, which needs a revocation in the very second the post came in.
/// Each one costs a page one row read more, and every [`MAX_BATCH`] such
/// rows in a row one query and one key directory lookup more.
async fn page(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    accounts: &[AccountId],
    follows: Option<Vec<AccountId>>,
    bounds: Bounds,
    limit: u32,
) -> Result<Page, Failure> {
    let ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
    let mut below = bounds.before.unwrap_or(Position {
        published_at: i64::MAX.unsigned_abs(),
        post_id: [0xff; 33],
    });
    let seq_above = text::seq_to_db(bounds.seq_above)?;
    let seq_at_most = text::seq_to_db(bounds.seq_at_most)?;
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut batch = i64::from(limit) + 1;
    let mut rows: Vec<Row> = Vec::with_capacity(take + 1);
    loop {
        let query = if bounds.seq_above == 0 {
            sqlx::query_as(PAGE_SQL)
                .bind(&ids)
                .bind(text::time_to_db(below.published_at)?)
                .bind(&below.post_id[..])
        } else {
            sqlx::query_as(NEW_PAGE_SQL)
                .bind(&ids)
                .bind(text::time_to_db(below.published_at)?)
                .bind(&below.post_id[..])
                .bind(seq_above)
        };
        let selected: Vec<DbRow> = query
            .bind(seq_at_most)
            .bind(batch)
            .fetch_all(&mut *conn)
            .await?;
        let ended = i64::try_from(selected.len()).unwrap_or(i64::MAX) < batch;
        let selected: Vec<Row> = selected.into_iter().map(row).collect::<Result<_, _>>()?;
        if let Some(last) = selected.last() {
            below = last.position;
        }
        rows.extend(servable(conn, directory, selected).await?);
        if rows.len() > take || ended {
            break;
        }
        batch = (batch * 2).min(MAX_BATCH);
    }
    let more = rows.len() > take;
    rows.truncate(take);
    let next = if more {
        rows.last().map(|row| row.position)
    } else {
        None
    };

    // The rule's function decides the order of what was selected.
    let ordered = RULE.order(OrderingInput {
        posts: rows
            .iter()
            .map(|row| PostAttributes {
                post_id: row.post_id,
                account: row.account,
                published_at: UnixTime::from_secs(row.position.published_at),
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
        served: served(sorted),
        next,
    })
}

/// One page of the posts of `account`, newest first.
pub(crate) async fn account_page(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    account: &AccountId,
    before: Option<Position>,
    limit: u32,
) -> Result<Page, Failure> {
    let mut tx = begin_read(pool).await?;
    let bounds = Bounds {
        before,
        ..Bounds::all()
    };
    let page = page(&mut tx, directory, &[*account], None, bounds, limit).await?;
    tx.commit().await?;
    Ok(page)
}

/// The highest sequence number the snapshot of `conn` sees.
async fn snapshot_mark(conn: &mut PgConnection) -> Result<u64, Failure> {
    let value: i64 = sqlx::query_scalar("SELECT value FROM posts.publication_counter")
        .fetch_one(&mut *conn)
        .await?;
    text::seq_from_db(value)
}

/// The place and the sequence bounds of a feed page, as a walk gives
/// them. `seq_at_most` is `None` on the first page of a walk.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FeedBounds {
    pub(crate) before: Option<Position>,
    pub(crate) seq_above: u64,
    pub(crate) seq_at_most: Option<u64>,
}

/// One page of the following feed of `reader`: the posts of the accounts
/// it follows, newest first, within `bounds`. Without `seq_at_most`, the
/// page is the first of a walk, and its upper bound is the highest
/// sequence number of the snapshot, so that the walk shows no post
/// published after it began. Returns the page and the upper bound.
pub(crate) async fn feed_page(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    graph: &dyn FollowGraph,
    reader: &AccountId,
    bounds: FeedBounds,
    limit: u32,
) -> Result<(Page, u64), Failure> {
    let mut tx = begin_read(pool).await?;
    let follows = graph.following(&mut tx, reader).await?;
    let seq_at_most = match bounds.seq_at_most {
        Some(at_most) => at_most,
        None => snapshot_mark(&mut tx).await?,
    };
    let bounds = Bounds {
        before: bounds.before,
        seq_above: bounds.seq_above,
        seq_at_most,
    };
    let page = page(
        &mut tx,
        directory,
        &follows,
        Some(follows.clone()),
        bounds,
        limit,
    )
    .await?;
    tx.commit().await?;
    Ok((page, seq_at_most))
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn a_page_is_selected_in_the_order_of_the_rule() {
        let order = |table: &str| {
            let terms: Vec<String> = RULE
                .sql_order()
                .split(", ")
                .map(|term| format!("{table}.{term}"))
                .collect();
            format!("ORDER BY {}\n", terms.join(", "))
        };
        for sql in [PAGE_SQL, NEW_PAGE_SQL] {
            assert!(sql.contains(&order("q")), "{sql}");
            assert!(sql.contains(&order("p")), "{sql}");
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
