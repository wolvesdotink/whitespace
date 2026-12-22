//! The module's records: comments in their states and the positions of
//! the published comments of each post. Every query of the module's
//! schema lives here. Another module's records are read only through the
//! [`KeyDirectory`], [`PublishedPosts`], [`AccountStanding`] and
//! [`HubDirectory`] of `ws-core`, on the same connection.
//!
//! # Isolation
//!
//! A write runs at `READ COMMITTED`, set by [`begin`]: after a statement
//! waited for a lock, the next statement sees what the lock holder
//! committed, such as a deletion of the post. A read runs in one
//! `REPEATABLE READ READ ONLY` transaction, set by [`begin_read`], so the
//! comments, the post and the key standings of one answer come from one
//! snapshot.
//!
//! # Locking
//!
//! Every transaction takes its locks in this order, and holds each until
//! it commits:
//!
//! 1. the post id, shared, through [`PublishedPosts::lock_post`], which a
//!    deletion of the post takes exclusively;
//! 2. the standing of the accounts it acts for, shared, through
//!    [`AccountStanding::lock_standing`], which an account deletion takes
//!    exclusively;
//! 3. the switch lock of the post, an advisory lock of class
//!    [`SWITCH_LOCK_CLASS`]: exclusive for a close or open, shared for a
//!    send or a verdict, so that after a close answers 204 no send or
//!    verdict that read "open" before the close can still commit;
//! 4. the directory's configuration row, shared, through
//!    [`HubDirectory::check_configuration`], for a send, which signs;
//! 5. the writer's sending lock, an advisory lock of class
//!    [`WRITER_LOCK_CLASS`], for a send;
//! 6. rows of `comments`, with `SELECT ... FOR UPDATE` or by inserting
//!    them;
//! 7. the signing key's record, shared, through
//!    [`KeyDirectory::lock_device_key`], which a revocation takes
//!    exclusively;
//! 8. the post's row of `commented_posts`, for a publication;
//! 9. the hub clock row, through [`KeyDirectory::hub_clock_at_least`] or
//!    [`KeyDirectory::hub_clock`].
//!
//! | Transaction | Locks |
//! |---|---|
//! | [`send`] | 1; 2 writer and post's account; 3 shared; 4; 5; 6 the comment it replaces, then its own row by inserting it; 7; 9 |
//! | [`apply`] of a verdict | 1; 2 writer and post's account; 3 shared; 6; 8 for a pass; 9 for a pass |
//! | [`close_comments`] | 1; 2 the author; 3 exclusive |
//! | [`open_comments`] | 1; 2 the author; 3 exclusive |
//! | [`claim`], [`fail`], [`defer`] in the review | 6, with `SKIP LOCKED` for a claim |
//! | [`record_health`] in the review | the row of its minute, by inserting or updating it |
//! | [`delete`] | 2 the writer; 6 |
//! | [`set_hidden`] | 2 the post's author; 6 |
//! | [`withhold`] and [`lift`], in a moderation decision | 6, before the decision's own locks |
//! | [`held`], in a moderator's read of a case | nothing |
//! | [`erase`], [`remove_post`], one batch | the rows they delete, nothing else |
//!
//! The posts module takes the post id first and then the account's
//! standing; the identity module takes an account's standing, then its
//! device keys, then the clock; a revocation takes the key, then the
//! clock; the directory takes the configuration row before device keys.
//! None of them takes a lock of this module, but for the moderation
//! module's decision of a removal or of a complaint, which takes a
//! comment's row through [`withhold`] or [`lift`] while it holds no other
//! lock, and after it only locks of its own schema, which no transaction
//! here takes. The switch lock (3) sits between the standing and the
//! directory, so it goes forward in every transaction that takes it. So
//! every chain of waits goes forward in the order above and never closes
//! into a cycle.
//!
//! The receipt time comes from [`KeyDirectory::peek_hub_clock`], which
//! holds no lock, and the send stores a reading at least as late with
//! [`KeyDirectory::hub_clock_at_least`] as its last step, so it waits for
//! the clock row holding nothing another transaction waits for while it
//! holds the clock row.
//!
//! # What lands after a deletion
//!
//! - A send and a pass hold the post id shared until they commit. A
//!   deletion of the post waits for them, and its event's handler
//!   ([`remove_post`]) then sees their rows. A send or pass that comes
//!   after the deletion finds no post and writes nothing.
//! - The same holds for the standing of the writer and of the post's
//!   account against an account deletion, whose handler ([`erase`])
//!   removes the comments of the account and the comments on its posts.
//!
//! # Positions
//!
//! A pass takes the post's row of `commented_posts`, gives the next
//! position and holds the row until it commits. So the published comments
//! of one post commit in the order of their positions, and a reader that
//! sees position n sees every position below it: a walk oldest first never
//! skips a comment that was published while it walked.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, AppealableComment, CommentStanding, DeviceKeyRecord, HeldComment,
    HubDirectory, HubRecordSigner, KeyDirectory, PublishedPosts, ReviewReason, Standing, Verdict,
};
use ws_crypto::VerifyingKey;
use ws_protocol::comment::{CommentRecord, SignedComment};
use ws_protocol::post::{DirectoryAnswers, KeyStatus};
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use crate::error::{Code, Failure};
use crate::review::Health;
use crate::text;

/// The state of a comment. Section 11 of `docs/protocol/comments.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Waiting,
    Published,
    Rephrase,
    Held,
    Unreviewable,
    /// Published, then taken out of the post's list by the post's author.
    /// It keeps its position and publication time.
    Hidden,
    /// Withheld by a moderator's removal. It keeps its position and
    /// publication time, and only its writer reads it, at
    /// [`read_withheld`].
    Withheld,
    Deleted,
}

impl State {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Published => "published",
            Self::Rephrase => "rephrase",
            Self::Held => "held",
            Self::Unreviewable => "unreviewable",
            Self::Hidden => "hidden",
            Self::Withheld => "withheld",
            Self::Deleted => "deleted",
        }
    }

    fn from_db(text: &str) -> Result<Self, Failure> {
        Ok(match text {
            "waiting" => Self::Waiting,
            "published" => Self::Published,
            "rephrase" => Self::Rephrase,
            "held" => Self::Held,
            "unreviewable" => Self::Unreviewable,
            "hidden" => Self::Hidden,
            "withheld" => Self::Withheld,
            "deleted" => Self::Deleted,
            _ => {
                return Err(Failure::Internal(
                    "an unknown comment state in the database",
                ));
            }
        })
    }
}

/// A comment as its writer sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Own {
    pub(crate) comment_id: ContentId,
    pub(crate) post_id: ContentId,
    pub(crate) state: State,
    pub(crate) reason: Option<ReviewReason>,
    pub(crate) received_at: UnixTime,
    pub(crate) published_at: Option<UnixTime>,
    pub(crate) replaces: Option<ContentId>,
    pub(crate) envelope: Vec<u8>,
    /// The record, only once the comment is published.
    pub(crate) record: Option<Vec<u8>>,
    /// The appeal state: `open` or `rejected`, or `None` when no appeal
    /// was lodged.
    pub(crate) appeal: Option<String>,
}

/// What [`send`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Sent {
    /// The hub accepted the comment now. It waits for review.
    New(Own),
    /// The hub held the comment before. Its state now.
    Existing(Own),
}

/// A published comment a viewer may verify: its envelope and record, and
/// the keys a viewer needs directory answers for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) comment_id: ContentId,
    pub(crate) account: AccountId,
    pub(crate) envelope: Vec<u8>,
    pub(crate) record: Vec<u8>,
    pub(crate) signer_key_id: KeyId,
    pub(crate) media_key_id: KeyId,
    pub(crate) received_at: UnixTime,
    pub(crate) published_at: UnixTime,
    pub(crate) position: u64,
}

/// One page of the published comments of a post.
#[derive(Debug, Clone, Default)]
pub(crate) struct Page {
    pub(crate) comments: Vec<Shown>,
    /// The first comment after the page that the hub may serve, if the
    /// list goes on.
    pub(crate) following: Option<Shown>,
    /// Whether the post's author turned comments off for the post.
    pub(crate) closed: bool,
}

/// A waiting comment a review loop claimed, with what the reviewer gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Due {
    pub(crate) comment_id: ContentId,
    pub(crate) post_id: ContentId,
    pub(crate) account: AccountId,
    pub(crate) envelope: Vec<u8>,
    /// The `review_after` the claim set: only the holder of this claim
    /// records a failure.
    pub(crate) claimed_until: UnixTime,
    /// Whether the comment had no failed review when the claim took it.
    /// Only such a first review adds to the reviewer's health.
    pub(crate) first: bool,
}

/// What [`fail`] did with a failed review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failed {
    /// The comment waits for another review.
    Waiting,
    /// The comment failed its last review and is `unreviewable`.
    Unreviewable,
    /// The comment no longer waits under this claim: another review
    /// decided, the writer deleted it, or another loop claimed it after
    /// this claim ran out. Nothing changed.
    Gone,
}

/// What [`apply`] did with a verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Applied {
    /// The comment took the verdict.
    Decided,
    /// The comment was no longer waiting: another review decided first,
    /// or the writer deleted it. Nothing changed.
    Gone,
    /// The post or an account is deleted, or comments are closed for the
    /// post. The comment stays waiting until the cause is gone, and the
    /// review asks again only after [`MAX_REVIEW_DELAY`].
    Deferred,
}

/// How long, in seconds, the review leaves a comment whose writer, post or
/// post's account is deleted, or whose post's comments are closed.
pub(crate) const MAX_REVIEW_DELAY: u64 = 3600;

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

fn account_deleted() -> Failure {
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
}

fn post_not_found() -> Failure {
    Failure::refuse(Code::PostNotFound, "The hub serves no post with this id.")
}

fn comment_not_found() -> Failure {
    Failure::refuse(
        Code::CommentNotFound,
        "The caller has no comment with this id.",
    )
}

/// The columns of a comment as its writer sees it, in the order [`own`]
/// reads them, as a literal that `concat!` can join into a query.
macro_rules! own_columns {
    () => {
        "comment_id, post_id, state, reason, received_at, published_at, replaces, envelope, record, appeal"
    };
}

type OwnRow = (
    Vec<u8>,
    Vec<u8>,
    String,
    Option<String>,
    i64,
    Option<i64>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<String>,
);

/// The writer's view of a row read with `own_columns!`. A deleted row
/// has no view.
fn own(row: OwnRow) -> Result<Option<Own>, Failure> {
    let (
        comment_id,
        post_id,
        state,
        reason,
        received_at,
        published_at,
        replaces,
        envelope,
        record,
        appeal,
    ) = row;
    let state = State::from_db(&state)?;
    let Some(envelope) = envelope else {
        return Ok(None);
    };
    let reason = reason
        .map(|code| {
            ReviewReason::from_code(&code)
                .ok_or(Failure::Internal("an unknown reason in the database"))
        })
        .transpose()?;
    Ok(Some(Own {
        comment_id: text::id_from_db(&comment_id)?,
        post_id: text::id_from_db(&post_id)?,
        state,
        reason,
        received_at: UnixTime::from_secs(text::u64_from_db(received_at)?),
        published_at: published_at
            .map(|at| text::u64_from_db(at).map(UnixTime::from_secs))
            .transpose()?,
        replaces: replaces.map(|id| text::id_from_db(&id)).transpose()?,
        envelope,
        record: record.filter(|_| state == State::Published),
        appeal,
    }))
}

/// What the store holds about a comment id before a send.
struct Earlier {
    account: AccountId,
    state: State,
    received_at: UnixTime,
}

async fn earlier(conn: &mut PgConnection, id: &ContentId) -> Result<Option<Earlier>, Failure> {
    let row: Option<(Vec<u8>, String, i64)> = sqlx::query_as(
        "SELECT account, state, received_at FROM comments.comments WHERE comment_id = $1",
    )
    .bind(&id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(account, state, received_at)| {
        Ok(Earlier {
            account: text::account_from_db(&account)?,
            state: State::from_db(&state)?,
            received_at: UnixTime::from_secs(text::u64_from_db(received_at)?),
        })
    })
    .transpose()
}

/// The writer's view of the comment `id` of `account`, read on `conn`.
async fn own_of(
    conn: &mut PgConnection,
    account: &AccountId,
    id: &ContentId,
) -> Result<Option<Own>, Failure> {
    let row: Option<OwnRow> = sqlx::query_as(concat!(
        "SELECT ",
        own_columns!(),
        " FROM comments.comments WHERE comment_id = $1 AND account = $2"
    ))
    .bind(&id.to_bytes()[..])
    .bind(&account.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(own).transpose().map(Option::flatten)
}

/// The record of a device key the hub may verify a comment with: none if
/// a hub key certificate this process loaded names the key, as a verifier
/// leaves such a key out (section 10.3 of `docs/protocol/directory.md`).
fn signer_standing(
    hub: &dyn HubDirectory,
    signer: &KeyId,
    standing: Option<DeviceKeyRecord>,
) -> Option<DeviceKeyRecord> {
    let hub_keys = hub.certified_hub_keys(std::slice::from_ref(signer));
    standing.filter(|_| hub_keys.is_empty())
}

/// Steps 4 to 9 of section 9 of the comments protocol, as section 10 asks:
/// with the request's account, the receipt time, the key standing the hub
/// recorded, and the hub clock.
fn verify(
    signed: &SignedComment,
    standing: Option<&DeviceKeyRecord>,
    account: &AccountId,
    received_at: UnixTime,
) -> Result<ws_protocol::comment::VerifiedComment, Failure> {
    let key = standing
        .map(|record| {
            VerifyingKey::from_bytes(&record.key)
                .map(|key| (record, key))
                .map_err(|_| Failure::Internal("a recorded device key does not parse"))
        })
        .transpose()?;
    let mut directory = DirectoryAnswers::from_hub_records();
    if let Some((record, key)) = &key {
        directory = directory.with_device_key(
            key,
            record.account,
            record
                .revoked_at
                .map_or(KeyStatus::Active, KeyStatus::RevokedAt),
        );
    }
    signed
        .verify(&directory, account, received_at, received_at)
        .map_err(Failure::protocol)
}

/// Locks the standing of `writer` and of the post's account `author`.
/// Refuses if the writer is deleted. Returns whether the author is.
async fn lock_standing(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    writer: &AccountId,
    author: &AccountId,
) -> Result<bool, Failure> {
    let standings = standing.lock_standing(conn, &[*writer, *author]).await?;
    match standings.as_slice() {
        [Standing::Deleted, _] => Err(account_deleted()),
        [_, author] => Ok(*author == Standing::Deleted),
        _ => Err(Failure::Internal("the standing of two accounts is not two")),
    }
}

/// The collaborators of a send.
pub(crate) struct Collaborators<'a> {
    pub(crate) directory: &'a dyn KeyDirectory,
    pub(crate) hub: &'a dyn HubDirectory,
    pub(crate) posts: &'a dyn PublishedPosts,
    pub(crate) standing: &'a dyn AccountStanding,
    pub(crate) media_key: &'a dyn HubRecordSigner,
}

/// Accepts `signed` from `account`, or answers with the comment the hub
/// holds under its id. Section 10 of the comments protocol, in its order,
/// in one transaction:
///
/// 1. Lock the post the comment names, and refuse with `post_not_found`
///    if the hub serves no such post. The post id comes from the payload
///    before its signature is checked, only to choose the lock and the
///    post: verification compares it with the signed one, and a payload
///    that does not parse goes straight to verification, which refuses
///    it.
/// 2. Lock the standing of the writer and the post's account:
///    `account_deleted` for the writer, `post_not_found` for the author.
///    Then take the post's switch lock, shared ([`lock_switch_shared`]).
/// 3. Check the hub key configuration, and take the writer's sending
///    lock ([`lock_writer`]).
/// 4. With `replaces`, lock that comment's row.
/// 5. Lock the signing key's record and read the receipt time: the one
///    stored for a comment the hub holds, else the hub clock.
/// 6. Verify the comment. For a comment the hub holds: `comment_deleted`
///    if it is deleted, else its state.
/// 7. No extension: `unreviewed_extension`. The reviewer reads only the
///    text and its language, so the hub publishes nothing else.
///    Then the publish rule. Then `comments_closed` if the post's author
///    turned comments off. Then the writer's waiting comments: with
///    [`MAX_WAITING`](crate::review::MAX_WAITING) of them,
///    `too_many_waiting`.
/// 8. With `replaces`: that comment must be the caller's
///    (`comment_not_found`), sent back for rephrasing or unreviewable,
///    and on the same post (`not_replaceable`). It becomes deleted.
/// 9. The media key must be able to sign at the receipt time, or
///    `hub_key_unusable`. Sign the record, insert the comment as waiting
///    and store the clock reading.
///
/// Two sends of one writer at once: the second waits at the writer's
/// sending lock until the first commits, and then sees its row. So it
/// answers with that row if it sends the same comment, and counts it if
/// it sends another.
pub(crate) async fn send(
    pool: &PgPool,
    with: &Collaborators<'_>,
    account: &AccountId,
    signed: &SignedComment,
    replaces: Option<&ContentId>,
) -> Result<Sent, Failure> {
    let comment_id = signed.content_id();
    let mut tx = begin(pool).await?;
    let unverified = signed.read_stored().ok();
    let mut post = None;
    if let Some(comment) = &unverified {
        let author = with
            .posts
            .lock_post(&mut tx, &comment.post())
            .await?
            .ok_or_else(post_not_found)?;
        if lock_standing(&mut tx, with.standing, account, &author).await? {
            return Err(post_not_found());
        }
        // The switch lock here, at its place in the order of `# Locking`,
        // though the switch is read only after the comment verified.
        lock_switch_shared(&mut tx, &comment.post()).await?;
        post = Some((comment.post(), author));
    }
    with.hub.check_configuration(&mut tx).await?;
    lock_writer(&mut tx, account).await?;
    let replaced = match replaces {
        Some(id) => lock_replaced(&mut tx, id).await?,
        None => None,
    };
    let earlier = earlier(&mut tx, &comment_id).await?;
    let signer = signed.signer_key_id();
    let standing = with.directory.lock_device_key(&mut tx, &signer).await?;
    let standing = signer_standing(with.hub, &signer, standing);
    let received_at = match &earlier {
        Some(earlier) if earlier.account == *account => earlier.received_at,
        _ => with.directory.peek_hub_clock(&mut tx).await?,
    };
    let verified = verify(signed, standing.as_ref(), account, received_at)?;
    let Some((post_id, author)) = post else {
        return Err(Failure::Internal(
            "a comment verified whose payload did not parse",
        ));
    };
    if let Some(earlier) = &earlier {
        // A withheld comment answers as a deleted one, as on every route
        // but the writer's read of it.
        if matches!(earlier.state, State::Deleted | State::Withheld) {
            return Err(Failure::refuse(
                Code::CommentDeleted,
                "The hub no longer holds this comment, and never accepts it again.",
            ));
        }
        let held = own_of(&mut tx, account, &comment_id)
            .await?
            .ok_or(Failure::Internal("a comment the hub holds has no view"))?;
        tx.commit().await?;
        return Ok(Sent::Existing(held));
    }
    if !verified.contents().extensions().is_empty() {
        return Err(Failure::refuse(
            Code::UnreviewedExtension,
            "The comment carries an extension, and the hub publishes only what its reviewer reads: the text and its language.",
        ));
    }
    verified
        .contents()
        .check_publishable()
        .map_err(Failure::publish)?;
    if is_closed(&mut tx, &post_id).await? {
        return Err(Failure::refuse(
            Code::CommentsClosed,
            "The post's author turned comments off for this post.",
        ));
    }
    if waiting_of(&mut tx, account).await? >= crate::review::MAX_WAITING {
        return Err(Failure::refuse(
            Code::TooManyWaiting,
            "The writer has as many comments waiting for review as the hub allows. Delete one, or wait until one is reviewed.",
        ));
    }
    if let Some(id) = replaces {
        replace(&mut tx, replaced, id, account, &post_id).await?;
    }
    if let Err(why) = with.media_key.check_signing(received_at) {
        return Err(Failure::HubKeyUnusable(why));
    }
    let record = with
        .media_key
        .sign_comment_record(&CommentRecord::new(
            comment_id,
            post_id,
            *account,
            received_at,
        ))
        .map_err(|_| Failure::Internal("signing a comment record failed"))?;
    let inserted = sqlx::query(
        "INSERT INTO comments.comments (comment_id, account, post_id, post_account, state,
                                        received_at, envelope, signer_key_id, record,
                                        media_key_id, replaces, review_after)
         VALUES ($1, $2, $3, $4, 'waiting', $5, $6, $7, $8, $9, $10, $5)
         ON CONFLICT (comment_id) DO NOTHING",
    )
    .bind(&comment_id.to_bytes()[..])
    .bind(&account.as_bytes()[..])
    .bind(&post_id.to_bytes()[..])
    .bind(&author.as_bytes()[..])
    .bind(text::u64_to_db(received_at.as_secs())?)
    .bind(signed.as_bytes())
    .bind(&signer.as_bytes()[..])
    .bind(record.as_bytes())
    .bind(&with.media_key.key_id().as_bytes()[..])
    .bind(replaces.map(|id| id.to_bytes().to_vec()))
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !inserted {
        // Another send of the same comment committed first, and it holds
        // the row. Its answer is this one's too.
        tx.rollback().await?;
        let mut conn = pool.acquire().await?;
        return match own_of(&mut conn, account, &comment_id).await? {
            Some(held) => Ok(Sent::Existing(held)),
            None => Err(Failure::refuse(
                Code::CommentDeleted,
                "The writer deleted this comment, and the hub never accepts it again.",
            )),
        };
    }
    with.directory
        .hub_clock_at_least(&mut tx, received_at)
        .await?;
    let sent = own_of(&mut tx, account, &comment_id)
        .await?
        .ok_or(Failure::Internal("a comment vanished after its insert"))?;
    tx.commit().await?;
    Ok(Sent::New(sent))
}

/// The class of the advisory lock a send takes for its writer, see
/// [`lock_writer`].
pub(crate) const WRITER_LOCK_CLASS: i32 = 0x636d_7473;

/// The first key of the advisory lock that orders a close or open of a
/// post's comments against a send or a verdict under the same post. See
/// [`lock_switch`] and [`lock_switch_shared`]. Two post ids whose first
/// four digest bytes collide only wait for each other for a moment;
/// nothing else depends on the lock.
const SWITCH_LOCK_CLASS: i32 = 0x636d_7377;

/// The second key of the switch lock: the first four bytes of the post
/// id's digest, after the byte that names the hash, which every id
/// shares.
fn switch_key(post_id: &ContentId) -> i32 {
    let bytes = post_id.to_bytes();
    i32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]])
}

/// Takes the switch lock of `post_id` exclusively, for a close or open.
async fn lock_switch(conn: &mut PgConnection, post_id: &ContentId) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(SWITCH_LOCK_CLASS)
        .bind(switch_key(post_id))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Takes the switch lock of `post_id` shared, for a send or a verdict.
async fn lock_switch_shared(conn: &mut PgConnection, post_id: &ContentId) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared($1, $2)")
        .bind(SWITCH_LOCK_CLASS)
        .bind(switch_key(post_id))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Takes the writer's sending lock for the rest of the transaction: an
/// advisory lock of class [`WRITER_LOCK_CLASS`] keyed by the first four
/// bytes of the account. Every send takes it, and only a send adds a
/// waiting comment, so the count a send reads under it stays exact until
/// it commits. Two accounts that share a key only wait for each other.
async fn lock_writer(conn: &mut PgConnection, account: &AccountId) -> Result<(), Failure> {
    let bytes = account.as_bytes();
    let key = i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(WRITER_LOCK_CLASS)
        .bind(key)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// How many comments of `account` wait for review, from the index
/// `comments_waiting_by_account`.
async fn waiting_of(conn: &mut PgConnection, account: &AccountId) -> Result<i64, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM comments.comments WHERE account = $1 AND state = 'waiting'",
    )
    .bind(&account.as_bytes()[..])
    .fetch_one(&mut *conn)
    .await?)
}

/// The row of the comment a send replaces: its account, post and state.
struct Replaced {
    account: AccountId,
    post_id: ContentId,
    state: State,
}

async fn lock_replaced(
    conn: &mut PgConnection,
    id: &ContentId,
) -> Result<Option<Replaced>, Failure> {
    let row: Option<(Vec<u8>, Vec<u8>, String)> = sqlx::query_as(
        "SELECT account, post_id, state FROM comments.comments
         WHERE comment_id = $1 FOR UPDATE",
    )
    .bind(&id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(account, post_id, state)| {
        Ok(Replaced {
            account: text::account_from_db(&account)?,
            post_id: text::id_from_db(&post_id)?,
            state: State::from_db(&state)?,
        })
    })
    .transpose()
}

/// Step 8 of [`send`]: deletes the comment `id` that `replaced` describes
/// in favour of a new comment of `account` on `post_id`.
async fn replace(
    conn: &mut PgConnection,
    replaced: Option<Replaced>,
    id: &ContentId,
    account: &AccountId,
    post_id: &ContentId,
) -> Result<(), Failure> {
    let replaced = replaced
        .filter(|r| r.account == *account)
        .ok_or_else(comment_not_found)?;
    if !matches!(replaced.state, State::Rephrase | State::Unreviewable)
        || replaced.post_id != *post_id
    {
        return Err(Failure::refuse(
            Code::NotReplaceable,
            "Only a comment the reviewer sent back, or one the hub could not review, can be replaced, by a comment on the same post.",
        ));
    }
    tombstone(conn, id).await
}

/// Turns the comment `id` into a deleted row, which keeps only its id, its
/// writer, its post, the post's account and its receipt time.
async fn tombstone(conn: &mut PgConnection, id: &ContentId) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE comments.comments
         SET state = 'deleted', envelope = NULL, signer_key_id = NULL, record = NULL,
             media_key_id = NULL, reason = NULL, position = NULL, published_at = NULL,
             replaces = NULL, review_after = 0, failed_reviews = 0, counted_failures = 0,
             withheld_by = NULL, withheld_hidden = NULL
         WHERE comment_id = $1",
    )
    .bind(&id.to_bytes()[..])
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Deletes the comment `id` of `account`, in any state, a withheld one
/// too, which no lifting can bring back then. Idempotent: a comment
/// deleted before is fine. Refuses with `comment_not_found` if
/// the account has no comment of this id, and with `account_deleted` for
/// a deleted account.
pub(crate) async fn delete(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    id: &ContentId,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(account))
        .await?;
    if standings.first() == Some(&Standing::Deleted) {
        return Err(account_deleted());
    }
    let found = lock_replaced(&mut tx, id)
        .await?
        .filter(|row| row.account == *account)
        .ok_or_else(comment_not_found)?;
    if found.state != State::Deleted {
        tombstone(&mut tx, id).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Hides the published comment `id` under a post of `author`, or with
/// `hidden` false shows a hidden one again in its place. Converges: hiding
/// a hidden comment or showing a published one changes nothing. Refuses
/// with `comment_not_found` unless the comment is published or hidden
/// under a post of `author`, the same answer as for an id the hub never
/// received, and with `account_deleted` for a deleted author.
pub(crate) async fn set_hidden(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    author: &AccountId,
    id: &ContentId,
    hidden: bool,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(author))
        .await?;
    if standings.first() == Some(&Standing::Deleted) {
        return Err(account_deleted());
    }
    let to = if hidden {
        State::Hidden
    } else {
        State::Published
    };
    let changed = sqlx::query(
        "UPDATE comments.comments SET state = $3
         WHERE comment_id = $1 AND post_account = $2 AND state IN ('published', 'hidden')",
    )
    .bind(&id.to_bytes()[..])
    .bind(&author.as_bytes()[..])
    .bind(to.as_str())
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed == 0 {
        return Err(Failure::refuse(
            Code::CommentNotFound,
            "No published or hidden comment with this id answers a post of the caller.",
        ));
    }
    tx.commit().await?;
    Ok(())
}

/// The comment `id` of `account` as its writer sees it, in any state but
/// deleted and withheld.
pub(crate) async fn read_own(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    id: &ContentId,
) -> Result<Own, Failure> {
    let mut tx = begin_read(pool).await?;
    if !standing
        .deleted(&mut tx, std::slice::from_ref(account))
        .await?
        .is_empty()
    {
        return Err(account_deleted());
    }
    let found = own_of(&mut tx, account, id).await?;
    tx.commit().await?;
    found
        .filter(|own| own.state != State::Withheld)
        .ok_or_else(comment_not_found)
}

/// The withheld comment `id` of `account`, with the case whose decision
/// withholds it, or `comment_not_found` for any other comment id.
pub(crate) async fn read_withheld(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    id: &ContentId,
) -> Result<(Own, [u8; 16]), Failure> {
    let mut tx = begin_read(pool).await?;
    if !standing
        .deleted(&mut tx, std::slice::from_ref(account))
        .await?
        .is_empty()
    {
        return Err(account_deleted());
    }
    let found = own_of(&mut tx, account, id).await?;
    let case: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT withheld_by FROM comments.comments WHERE comment_id = $1")
            .bind(&id.to_bytes()[..])
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
    tx.commit().await?;
    match (found, case) {
        (Some(own), Some(case)) if own.state == State::Withheld => {
            let case = <[u8; 16]>::try_from(case)
                .map_err(|_| Failure::Internal("a stored case id is not 16 bytes"))?;
            Ok((own, case))
        }
        _ => Err(comment_not_found()),
    }
}

/// A place in the writer's list: the receipt time and the comment id of
/// the last comment a page served.
pub(crate) type MinePlace = (UnixTime, ContentId);

/// One page of the comments of `account` that are not published or
/// deleted, newest first, below `before`, with the place of the last one
/// if the list goes on.
pub(crate) async fn mine(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    before: Option<MinePlace>,
    limit: u32,
) -> Result<(Vec<Own>, Option<MinePlace>), Failure> {
    let mut tx = begin_read(pool).await?;
    if !standing
        .deleted(&mut tx, std::slice::from_ref(account))
        .await?
        .is_empty()
    {
        return Err(account_deleted());
    }
    let (at, id) = match before {
        Some((at, id)) => (text::u64_to_db(at.as_secs())?, id.to_bytes().to_vec()),
        // Above every row: no time reaches the largest bigint.
        None => (i64::MAX, vec![0xff; 33]),
    };
    let rows: Vec<OwnRow> = sqlx::query_as(concat!(
        "SELECT ",
        own_columns!(),
        " FROM comments.comments
         WHERE account = $1
           AND state IN ('waiting', 'rephrase', 'held', 'unreviewable', 'hidden')
           AND (received_at, comment_id) < ($2, $3)
         ORDER BY received_at DESC, comment_id DESC
         LIMIT $4"
    ))
    .bind(&account.as_bytes()[..])
    .bind(at)
    .bind(id)
    .bind(i64::from(limit).saturating_add(1))
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut list = Vec::with_capacity(rows.len());
    for row in rows {
        if let Some(view) = own(row)? {
            list.push(view);
        }
    }
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let next = if list.len() > take {
        list.truncate(take);
        list.last().map(|last| (last.received_at, last.comment_id))
    } else {
        None
    };
    Ok((list, next))
}

/// The largest batch a page reads at once.
const MAX_BATCH: i64 = 400;

type ShownRow = (
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    i64,
    i64,
    i64,
);

fn shown(row: ShownRow) -> Result<Shown, Failure> {
    let (comment_id, account, envelope, record, signer, media, received_at, published_at, position) =
        row;
    Ok(Shown {
        comment_id: text::id_from_db(&comment_id)?,
        account: text::account_from_db(&account)?,
        envelope,
        record,
        signer_key_id: text::key_id_from_db(&signer)?,
        media_key_id: text::key_id_from_db(&media)?,
        received_at: UnixTime::from_secs(text::u64_from_db(received_at)?),
        published_at: UnixTime::from_secs(text::u64_from_db(published_at)?),
        position: text::u64_from_db(position)?,
    })
}

/// Whether the hub may serve a comment of `account` received at
/// `received_at`, signed by the key whose record is `standing`: the key
/// acts for the account, and no revocation is recorded at or before the
/// receipt time (section 12 of the comments protocol).
pub(crate) fn may_serve(
    standing: Option<(&AccountId, Option<UnixTime>)>,
    account: &AccountId,
    received_at: UnixTime,
) -> bool {
    standing.is_some_and(|(key_account, revoked_at)| {
        key_account == account && revoked_at.is_none_or(|r| r > received_at)
    })
}

/// The comments of `rows` the hub may serve, in their order: the writer
/// is not deleted, and its signing key may serve them by [`may_serve`]
/// and is named by no hub key certificate this process loaded.
async fn servable(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    standing: &dyn AccountStanding,
    rows: Vec<Shown>,
) -> Result<Vec<Shown>, Failure> {
    if rows.is_empty() {
        return Ok(rows);
    }
    let mut writers: Vec<AccountId> = rows.iter().map(|row| row.account).collect();
    writers.sort_unstable();
    writers.dedup();
    let deleted = standing.deleted(conn, &writers).await?;
    let mut signers: Vec<KeyId> = rows.iter().map(|row| row.signer_key_id).collect();
    signers.sort_unstable();
    signers.dedup();
    let standings = directory.device_keys(conn, &signers).await?;
    let hub_keys = hub.certified_hub_keys(&signers);
    let standing_of = |id: &KeyId| {
        standings
            .iter()
            .find(|(key, _)| key == id && !hub_keys.contains(id))
            .map(|(_, record)| (&record.account, record.revoked_at))
    };
    Ok(rows
        .into_iter()
        .filter(|row| {
            !deleted.contains(&row.account)
                && may_serve(
                    standing_of(&row.signer_key_id),
                    &row.account,
                    row.received_at,
                )
        })
        .collect())
}

/// The collaborators of a read of published comments.
#[derive(Clone, Copy)]
pub(crate) struct Readers<'a> {
    pub(crate) directory: &'a dyn KeyDirectory,
    pub(crate) hub: &'a dyn HubDirectory,
    pub(crate) posts: &'a dyn PublishedPosts,
    pub(crate) standing: &'a dyn AccountStanding,
}

/// The query of one batch of a page of the comments of a post in the
/// state `$state`, as a literal.
macro_rules! page_query {
    ($state:literal) => {
        concat!(
            "SELECT comment_id, account, envelope, record, signer_key_id, media_key_id,
                    received_at, published_at, position
             FROM comments.comments
             WHERE post_id = $1 AND state = '",
            $state,
            "' AND position > $2
             ORDER BY position
             LIMIT $3"
        )
    };
}

/// Which comments of a post a page lists.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Listed {
    /// The published ones, for everyone.
    Published,
    /// The hidden ones, for the post's author, who signed the request.
    HiddenFor(AccountId),
}

/// One page of the comments of `post_id` that `listed` names, oldest
/// first, after the position `after`, or `None` if the hub serves no such
/// post: it never published it, deleted it, or deleted its account. For
/// [`Listed::HiddenFor`] also `None` when the post is another account's,
/// and `account_deleted` when the caller is deleted.
///
/// A page reads on past comments it may not serve until it holds `limit`
/// comments and the one after them, or the comments end. So an answer
/// with a withheld comment equals the answer with that comment deleted,
/// and a cursor never names a comment the hub did not serve.
pub(crate) async fn page(
    pool: &PgPool,
    with: &Readers<'_>,
    post_id: &ContentId,
    listed: Listed,
    after: u64,
    limit: u32,
) -> Result<Option<Page>, Failure> {
    let Readers {
        directory,
        hub,
        posts,
        standing,
    } = *with;
    let mut tx = begin_read(pool).await?;
    // The state is a literal in each query, so the planner can use the
    // partial index of published comments.
    let query = match listed {
        Listed::Published => page_query!("published"),
        Listed::HiddenFor(caller) => {
            if !standing
                .deleted(&mut tx, std::slice::from_ref(&caller))
                .await?
                .is_empty()
            {
                return Err(account_deleted());
            }
            page_query!("hidden")
        }
    };
    let accounts = posts
        .post_accounts(&mut tx, std::slice::from_ref(post_id))
        .await?;
    let Some((_, author)) = accounts.first() else {
        return Ok(None);
    };
    if matches!(listed, Listed::HiddenFor(caller) if caller != *author) {
        return Ok(None);
    }
    if !standing
        .deleted(&mut tx, std::slice::from_ref(author))
        .await?
        .is_empty()
    {
        return Ok(None);
    }
    let closed = matches!(listed, Listed::Published) && is_closed(&mut tx, post_id).await?;
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut above = text::u64_to_db(after)?;
    let mut batch = i64::from(limit).saturating_add(1);
    let mut kept: Vec<Shown> = Vec::with_capacity(take.saturating_add(1));
    loop {
        let rows: Vec<ShownRow> = sqlx::query_as(query)
            .bind(&post_id.to_bytes()[..])
            .bind(above)
            .bind(batch)
            .fetch_all(&mut *tx)
            .await?;
        let ended = i64::try_from(rows.len()).unwrap_or(i64::MAX) < batch;
        let rows: Vec<Shown> = rows.into_iter().map(shown).collect::<Result<_, _>>()?;
        if let Some(last) = rows.last() {
            above = text::u64_to_db(last.position)?;
        }
        kept.extend(servable(&mut tx, directory, hub, standing, rows).await?);
        if kept.len() > take || ended {
            break;
        }
        batch = batch.saturating_mul(2).min(MAX_BATCH);
    }
    tx.commit().await?;
    let following = if kept.len() > take {
        kept.truncate(take.saturating_add(1));
        kept.pop()
    } else {
        None
    };
    Ok(Some(Page {
        comments: kept,
        following,
        closed,
    }))
}

// The review.

/// The hub clock now, read without storing or locking anything.
pub(crate) async fn clock(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
) -> Result<UnixTime, Failure> {
    let mut conn = pool.acquire().await?;
    Ok(directory.peek_hub_clock(&mut conn).await?)
}

type DueRow = (Vec<u8>, Vec<u8>, Vec<u8>, Option<Vec<u8>>, i64, i32);

/// Claims up to `limit` comments that wait and are due at `now`, until
/// `until`, and returns them in the order the hub received them. One
/// statement, so one short transaction, and no lock outlives it.
///
/// The statement reads the first `candidates` due comments in the order
/// they became due, from the index `comments_waiting`, and nothing else
/// of the queue: how many comments wait and are not due does not change
/// its cost, apart from the index entries of rows that left the queue,
/// which it passes until autovacuum removes them. Among those rows it
/// takes each account's first before any account's second, and within
/// one turn the order they became due. With `candidates` at
/// [`CANDIDATES`](crate::review::CANDIDATES), the rows hold at least
/// `limit` accounts whenever that many have due comments.
///
/// Rows another statement is claiming are skipped, not waited for, and
/// the next rows in turn are taken instead. A row claimed since this
/// statement's snapshot fails the check of `review_after` that the lock
/// repeats on the row's newest version. So two loops never claim one
/// comment while a claim lasts.
pub(crate) async fn claim(
    pool: &PgPool,
    now: UnixTime,
    until: UnixTime,
    limit: i64,
    candidates: i64,
) -> Result<Vec<Due>, Failure> {
    let rows: Vec<DueRow> = sqlx::query_as(CLAIM)
        .bind(text::u64_to_db(now.as_secs())?)
        .bind(text::u64_to_db(until.as_secs())?)
        .bind(limit)
        .bind(candidates)
        .fetch_all(pool)
        .await?;
    let mut claimed = rows
        .into_iter()
        .map(
            |(comment_id, post_id, account, envelope, received_at, failed_reviews)| {
                let envelope =
                    envelope.ok_or(Failure::Internal("a waiting comment has no envelope"))?;
                Ok((
                    received_at,
                    Due {
                        comment_id: text::id_from_db(&comment_id)?,
                        post_id: text::id_from_db(&post_id)?,
                        account: text::account_from_db(&account)?,
                        envelope,
                        claimed_until: until,
                        first: failed_reviews == 0,
                    },
                ))
            },
        )
        .collect::<Result<Vec<_>, Failure>>()?;
    claimed.sort_by(|(a_at, a), (b_at, b)| {
        a_at.cmp(b_at)
            .then_with(|| a.comment_id.to_bytes().cmp(&b.comment_id.to_bytes()))
    });
    Ok(claimed.into_iter().map(|(_, due)| due).collect())
}

/// The statement of [`claim`]: `$1` now, `$2` the claim's end, `$3` the
/// round size, `$4` how many due rows it reads.
pub(crate) const CLAIM: &str = "WITH due AS (
         SELECT comment_id, account, review_after, received_at
         FROM comments.comments
         WHERE state = 'waiting' AND review_after <= $1
         ORDER BY review_after, received_at, comment_id
         LIMIT $4
     ), turns AS (
         SELECT comment_id, review_after, received_at,
                row_number() OVER (PARTITION BY account
                                   ORDER BY review_after, received_at, comment_id) AS turn
         FROM due
     ), locked AS (
         SELECT c.comment_id FROM comments.comments c JOIN turns USING (comment_id)
         WHERE c.state = 'waiting' AND c.review_after <= $1
         ORDER BY turns.turn, turns.review_after, turns.received_at, turns.comment_id
         LIMIT $3
         FOR UPDATE OF c SKIP LOCKED
     )
     UPDATE comments.comments c SET review_after = $2
     FROM locked WHERE c.comment_id = locked.comment_id
     RETURNING c.comment_id, c.post_id, c.account, c.envelope, c.received_at,
               c.failed_reviews";

/// Records `verdict` for the comment `due`, if it still waits.
///
/// Takes the post id and the standing of the writer and of the post's
/// account first, so a deletion of either commits before, and the comment
/// is deferred, or after, and its handler sees the verdict. A pass takes
/// the post's row of `commented_posts`, gives the next position, and
/// stamps the publication time from the hub clock.
pub(crate) async fn apply(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    posts: &dyn PublishedPosts,
    standing: &dyn AccountStanding,
    due: &Due,
    verdict: Verdict,
) -> Result<Applied, Failure> {
    let mut tx = begin(pool).await?;
    let gone = match posts.lock_post(&mut tx, &due.post_id).await? {
        None => true,
        Some(author) => {
            let standings = standing
                .lock_standing(&mut tx, &[due.account, author])
                .await?;
            standings.contains(&Standing::Deleted)
        }
    };
    lock_switch_shared(&mut tx, &due.post_id).await?;
    let closed = !gone && is_closed(&mut tx, &due.post_id).await?;
    let row: Option<(String, i64)> = sqlx::query_as(
        "SELECT state, received_at FROM comments.comments WHERE comment_id = $1 FOR UPDATE",
    )
    .bind(&due.comment_id.to_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some((state, received_at)) = row else {
        return Ok(Applied::Gone);
    };
    if State::from_db(&state)? != State::Waiting {
        return Ok(Applied::Gone);
    }
    if gone || closed {
        let now = directory.peek_hub_clock(&mut tx).await?;
        sqlx::query("UPDATE comments.comments SET review_after = $2 WHERE comment_id = $1")
            .bind(&due.comment_id.to_bytes()[..])
            .bind(text::u64_to_db(
                now.as_secs().saturating_add(MAX_REVIEW_DELAY),
            )?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(Applied::Deferred);
    }
    match verdict {
        Verdict::Pass => {
            let position: i64 = sqlx::query_scalar(
                "INSERT INTO comments.commented_posts (post_id, post_account, last_position)
                 SELECT post_id, post_account, 1 FROM comments.comments WHERE comment_id = $1
                 ON CONFLICT (post_id)
                 DO UPDATE SET last_position = comments.commented_posts.last_position + 1
                 RETURNING last_position",
            )
            .bind(&due.comment_id.to_bytes()[..])
            .fetch_one(&mut *tx)
            .await?;
            let received_at = UnixTime::from_secs(text::u64_from_db(received_at)?);
            let now = directory.hub_clock_at_least(&mut tx, received_at).await?;
            sqlx::query(
                "UPDATE comments.comments
                 SET state = 'published', position = $2, published_at = $3
                 WHERE comment_id = $1",
            )
            .bind(&due.comment_id.to_bytes()[..])
            .bind(position)
            .bind(text::u64_to_db(now.as_secs())?)
            .execute(&mut *tx)
            .await?;
        }
        Verdict::Rephrase(reason) | Verdict::Hold(reason) => {
            let state = if matches!(verdict, Verdict::Rephrase(_)) {
                State::Rephrase
            } else {
                State::Held
            };
            sqlx::query(
                "UPDATE comments.comments SET state = $2, reason = $3 WHERE comment_id = $1",
            )
            .bind(&due.comment_id.to_bytes()[..])
            .bind(state.as_str())
            .bind(reason.code())
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(Applied::Decided)
}

/// Records a failed review of `due` at `now`, if `due`'s claim still
/// holds, see the docs of [`crate::review`]. The comment waits
/// [`back_off`](crate::review::back_off) of its failed reviews, counted or
/// not; `counted` also counts the failure against it. It leaves the queue
/// as `unreviewable` once it has
/// [`MAX_COUNTED_FAILURES`](crate::review::MAX_COUNTED_FAILURES) counted
/// failures and the hub received it at least
/// [`GIVE_UP_AFTER`](crate::review::GIVE_UP_AFTER) seconds before `now`.
pub(crate) async fn fail(
    pool: &PgPool,
    due: &Due,
    now: UnixTime,
    counted: bool,
) -> Result<Failed, Failure> {
    use crate::review::{GIVE_UP_AFTER, MAX_COUNTED_FAILURES, back_off};
    let row: Option<(i64, i32, i32)> = sqlx::query_as(
        "SELECT received_at, failed_reviews, counted_failures FROM comments.comments
         WHERE comment_id = $1 AND state = 'waiting' AND review_after = $2",
    )
    .bind(&due.comment_id.to_bytes()[..])
    .bind(text::u64_to_db(due.claimed_until.as_secs())?)
    .fetch_optional(pool)
    .await?;
    let Some((received_at, failed, counted_before)) = row else {
        return Ok(Failed::Gone);
    };
    let count = |value: i32| {
        u32::try_from(value).map_err(|_| Failure::Internal("a negative count in the database"))
    };
    let failed = count(failed)?.saturating_add(1);
    let counted = count(counted_before)?.saturating_add(u32::from(counted));
    let old_enough = now.as_secs() >= text::u64_from_db(received_at)?.saturating_add(GIVE_UP_AFTER);
    let state = if counted >= MAX_COUNTED_FAILURES && old_enough {
        State::Unreviewable
    } else {
        State::Waiting
    };
    let changed = sqlx::query(
        "UPDATE comments.comments
         SET state = $3, failed_reviews = $4, counted_failures = $5, review_after = $6
         WHERE comment_id = $1 AND state = 'waiting' AND review_after = $2",
    )
    .bind(&due.comment_id.to_bytes()[..])
    .bind(text::u64_to_db(due.claimed_until.as_secs())?)
    .bind(state.as_str())
    .bind(i32::try_from(failed).unwrap_or(i32::MAX))
    .bind(i32::try_from(counted).unwrap_or(i32::MAX))
    .bind(text::u64_to_db(
        now.as_secs().saturating_add(back_off(failed)),
    )?)
    .execute(pool)
    .await?
    .rows_affected();
    Ok(match (changed, state) {
        (0, _) => Failed::Gone,
        (_, State::Unreviewable) => Failed::Unreviewable,
        _ => Failed::Waiting,
    })
}

/// Adds a round's first reviews `round` at `now` to the reviewer's
/// health, deletes the rows older than the window, and answers the health
/// of the window with this round's numbers: the current minute and the
/// [`HEALTH_WINDOW_MINUTES`](crate::review::HEALTH_WINDOW_MINUTES) minus
/// one before it, every loop's rounds included. One statement: its
/// snapshot does not see its own changes, so it adds this round's numbers
/// to the sums it reads.
pub(crate) async fn record_health(
    pool: &PgPool,
    now: UnixTime,
    round: Health,
) -> Result<Health, Failure> {
    let minute = now.as_secs() / 60;
    let oldest = minute.saturating_sub(crate::review::HEALTH_WINDOW_MINUTES.saturating_sub(1));
    let verdicts = i64::try_from(round.verdicts).unwrap_or(i64::MAX);
    let failures = i64::try_from(round.failures).unwrap_or(i64::MAX);
    let (seen_verdicts, seen_failures): (i64, i64) = sqlx::query_as(
        "WITH added AS (
             INSERT INTO comments.reviewer_health (minute, verdicts, failures)
             VALUES ($1, $3, $4)
             ON CONFLICT (minute) DO UPDATE
             SET verdicts = comments.reviewer_health.verdicts + EXCLUDED.verdicts,
                 failures = comments.reviewer_health.failures + EXCLUDED.failures
         ), dropped AS (
             DELETE FROM comments.reviewer_health WHERE minute < $2
         )
         SELECT (COALESCE(sum(verdicts), 0) + $3)::bigint,
                (COALESCE(sum(failures), 0) + $4)::bigint
         FROM comments.reviewer_health WHERE minute BETWEEN $2 AND $1",
    )
    .bind(text::u64_to_db(minute)?)
    .bind(text::u64_to_db(oldest)?)
    .bind(verdicts)
    .bind(failures)
    .fetch_one(pool)
    .await?;
    Ok(Health {
        verdicts: text::u64_from_db(seen_verdicts)?,
        failures: text::u64_from_db(seen_failures)?,
    })
}

/// Puts off the review of `due` until `until`, if it still waits, without
/// counting a failure: its writer, post or post's account is deleted, or
/// comments are closed for the post.
pub(crate) async fn defer(pool: &PgPool, due: &Due, until: UnixTime) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE comments.comments SET review_after = $2
         WHERE comment_id = $1 AND state = 'waiting'",
    )
    .bind(&due.comment_id.to_bytes()[..])
    .bind(text::u64_to_db(until.as_secs())?)
    .execute(pool)
    .await?;
    Ok(())
}

/// Whether the hub may still publish a comment of `writer` on `post_id`:
/// the post is published, neither the writer nor the post's account is
/// deleted, and comments are not closed for the post. Locks nothing;
/// [`apply`] decides again under its locks.
pub(crate) async fn may_publish(
    pool: &PgPool,
    posts: &dyn PublishedPosts,
    standing: &dyn AccountStanding,
    writer: &AccountId,
    post_id: &ContentId,
) -> Result<bool, Failure> {
    let mut conn = pool.acquire().await?;
    let accounts = posts
        .post_accounts(&mut conn, std::slice::from_ref(post_id))
        .await?;
    let Some((_, author)) = accounts.first() else {
        return Ok(false);
    };
    if !standing
        .deleted(&mut conn, &[*writer, *author])
        .await?
        .is_empty()
    {
        return Ok(false);
    }
    Ok(!is_closed(&mut conn, post_id).await?)
}

// Closing comments.

/// Whether comments are closed for `post_id`, from one read with no lock.
pub(crate) async fn is_closed(
    conn: &mut PgConnection,
    post_id: &ContentId,
) -> Result<bool, Failure> {
    let found: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM comments.closed_posts WHERE post_id = $1)")
            .bind(&post_id.to_bytes()[..])
            .fetch_one(&mut *conn)
            .await?;
    Ok(found)
}

/// Locks `post_id` and the standing of `author`, in that order, for a
/// close or open. Refuses a deleted caller with `account_deleted` on any
/// post, also one the hub does not hold, so the answer tells a deleted
/// caller nothing about a post; then any post that is not the caller's,
/// or that the hub does not serve, with `post_not_found`.
async fn lock_own_post(
    conn: &mut PgConnection,
    posts: &dyn PublishedPosts,
    standing: &dyn AccountStanding,
    author: &AccountId,
    post_id: &ContentId,
) -> Result<(), Failure> {
    let post_author = posts.lock_post(&mut *conn, post_id).await?;
    let standings = standing
        .lock_standing(&mut *conn, std::slice::from_ref(author))
        .await?;
    if standings.first() == Some(&Standing::Deleted) {
        return Err(account_deleted());
    }
    if post_author != Some(*author) {
        return Err(post_not_found());
    }
    Ok(())
}

/// Turns comments off for `post_id` of `author`. Converges: 204 also when
/// they are already off. Refuses with `post_not_found` for a post of
/// another account or one the hub does not serve, and with
/// `account_deleted` for a deleted caller on any post.
pub(crate) async fn close_comments(
    pool: &PgPool,
    posts: &dyn PublishedPosts,
    standing: &dyn AccountStanding,
    author: &AccountId,
    post_id: &ContentId,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    lock_own_post(&mut tx, posts, standing, author, post_id).await?;
    lock_switch(&mut tx, post_id).await?;
    sqlx::query(
        "INSERT INTO comments.closed_posts (post_id, post_account) VALUES ($1, $2)
         ON CONFLICT (post_id) DO NOTHING",
    )
    .bind(&post_id.to_bytes()[..])
    .bind(&author.as_bytes()[..])
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Turns comments on again for `post_id` of `author`. Converges: 204 also
/// when they are already on. The same refusals as [`close_comments`].
pub(crate) async fn open_comments(
    pool: &PgPool,
    posts: &dyn PublishedPosts,
    standing: &dyn AccountStanding,
    author: &AccountId,
    post_id: &ContentId,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    lock_own_post(&mut tx, posts, standing, author, post_id).await?;
    lock_switch(&mut tx, post_id).await?;
    sqlx::query("DELETE FROM comments.closed_posts WHERE post_id = $1")
        .bind(&post_id.to_bytes()[..])
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

// Deletion.

/// How many rows one batch of [`erase`] or [`remove_post`] deletes at
/// most.
pub(crate) const ERASE_BATCH: i64 = 100;

/// Runs `sql`, a deletion of at most [`ERASE_BATCH`] rows that match
/// `key`, until it deletes nothing. Each batch is its own transaction and
/// only deletes, so a handler that stops in between goes on with the
/// rows that are left on its next delivery.
async fn delete_in_batches(pool: &PgPool, sql: &'static str, key: &[u8]) -> Result<(), Failure> {
    loop {
        let deleted = sqlx::query(sql)
            .bind(key)
            .bind(ERASE_BATCH)
            .execute(pool)
            .await?
            .rows_affected();
        if deleted == 0 {
            return Ok(());
        }
    }
}

/// The writer and the post of `id` if it is published, read without a
/// lock, for [`ws_core::PublishedComments`].
pub(crate) async fn published(
    conn: &mut PgConnection,
    id: &ContentId,
) -> Result<Option<(AccountId, ContentId)>, Failure> {
    let row: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT account, post_id FROM comments.comments
         WHERE comment_id = $1 AND state = 'published'",
    )
    .bind(&id.to_bytes()[..])
    .fetch_optional(conn)
    .await?;
    row.map(|(account, post_id)| {
        Ok((
            text::account_from_db(&account)?,
            text::id_from_db(&post_id)?,
        ))
    })
    .transpose()
}

/// The comment `id` if it is published, hidden or withheld, read without
/// a lock, for [`ws_core::PublishedComments::held_comment`].
pub(crate) async fn held(
    conn: &mut PgConnection,
    id: &ContentId,
) -> Result<Option<HeldComment>, Failure> {
    // State, envelope, record, signer, media key and publication time.
    type HeldRow = (String, Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>, i64);
    let row: Option<HeldRow> = sqlx::query_as(
        "SELECT state, envelope, record, signer_key_id, media_key_id, published_at
         FROM comments.comments
         WHERE comment_id = $1 AND state IN ('published', 'hidden', 'withheld')",
    )
    .bind(&id.to_bytes()[..])
    .fetch_optional(conn)
    .await?;
    let Some((state, envelope, record, signer, media, published_at)) = row else {
        return Ok(None);
    };
    let standing = match State::from_db(&state)? {
        State::Published => CommentStanding::Published,
        State::Hidden => CommentStanding::Hidden,
        State::Withheld => CommentStanding::Withheld,
        State::Waiting | State::Rephrase | State::Held | State::Unreviewable | State::Deleted => {
            return Err(Failure::Internal("the query read another state"));
        }
    };
    Ok(Some(HeldComment {
        standing,
        envelope,
        record,
        signer_key_id: text::key_id_from_db(&signer)?,
        media_key_id: text::key_id_from_db(&media)?,
        published_at: UnixTime::from_secs(text::u64_from_db(published_at)?),
    }))
}

/// Withholds the comment `id` for the decision of the case `case_id`, on
/// the caller's transaction, see [`ws_core::PublishedComments::withhold`].
/// A published or hidden comment becomes withheld and keeps whether it was
/// hidden, and one withheld before keeps its first case. Returns whether
/// the comment is withheld now. Takes the comment's row.
pub(crate) async fn withhold(
    conn: &mut PgConnection,
    id: &ContentId,
    case_id: [u8; 16],
) -> Result<bool, Failure> {
    let withheld = sqlx::query(
        "UPDATE comments.comments
         SET state = 'withheld', withheld_by = coalesce(withheld_by, $2),
             withheld_hidden = coalesce(withheld_hidden, state = 'hidden')
         WHERE comment_id = $1 AND state IN ('published', 'hidden', 'withheld')",
    )
    .bind(&id.to_bytes()[..])
    .bind(&case_id[..])
    .execute(conn)
    .await?
    .rows_affected();
    Ok(withheld > 0)
}

/// Lifts the withholding of the comment `id` by the case `case_id`, on
/// the caller's transaction, see [`ws_core::PublishedComments::lift`]: a
/// comment that case withholds returns to the state `withheld_hidden`
/// kept, with its position and times. Any other comment stays as it is.
/// Takes the comment's row.
pub(crate) async fn lift(
    conn: &mut PgConnection,
    id: &ContentId,
    case_id: [u8; 16],
) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE comments.comments
         SET state = CASE WHEN withheld_hidden THEN 'hidden' ELSE 'published' END,
             withheld_by = NULL, withheld_hidden = NULL
         WHERE comment_id = $1 AND withheld_by = $2",
    )
    .bind(&id.to_bytes()[..])
    .bind(&case_id[..])
    .execute(conn)
    .await?;
    Ok(())
}

/// The comment `id` if it is `held` or `rephrase` and belongs to
/// `account`, locked for the rest of the caller's transaction. `None` for
/// every other case. See [`ws_core::PublishedComments::appealable_comment`].
pub(crate) async fn appealable(
    conn: &mut PgConnection,
    id: &ContentId,
    account: &AccountId,
) -> Result<Option<AppealableComment>, Failure> {
    let row: Option<(String, Vec<u8>)> = sqlx::query_as(
        "SELECT state, post_id FROM comments.comments
         WHERE comment_id = $1 AND account = $2 AND state IN ('held', 'rephrase')
         FOR UPDATE",
    )
    .bind(&id.to_bytes()[..])
    .bind(&account.as_bytes()[..])
    .fetch_optional(conn)
    .await?;
    let Some((state, post_id)) = row else {
        return Ok(None);
    };
    Ok(Some(AppealableComment {
        post_id: text::id_from_db(&post_id)?,
        held: State::from_db(&state)? == State::Held,
    }))
}

/// Publishes the comment `id` on a moderator's upheld appeal, exactly as
/// a pass of the review would. The caller checked post and standings.
/// See [`ws_core::PublishedComments::publish_on_appeal`].
pub(crate) async fn publish_appealed(
    conn: &mut PgConnection,
    id: &ContentId,
    published_at: i64,
) -> Result<bool, Failure> {
    let row: Option<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT post_id, state FROM comments.comments
         WHERE comment_id = $1 FOR UPDATE",
    )
    .bind(&id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    let Some((post_id_bytes, state)) = row else {
        return Ok(false);
    };
    let state = State::from_db(&state)?;
    if state != State::Held && state != State::Rephrase {
        return Ok(false);
    }
    let post_id = text::id_from_db(&post_id_bytes)?;
    lock_switch_shared(&mut *conn, &post_id).await?;
    if is_closed(&mut *conn, &post_id).await? {
        return Ok(false);
    }
    let position: i64 = sqlx::query_scalar(
        "INSERT INTO comments.commented_posts (post_id, post_account, last_position)
         SELECT post_id, post_account, 1 FROM comments.comments WHERE comment_id = $1
         ON CONFLICT (post_id)
         DO UPDATE SET last_position = comments.commented_posts.last_position + 1
         RETURNING last_position",
    )
    .bind(&id.to_bytes()[..])
    .fetch_one(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE comments.comments
         SET state = 'published', position = $2, published_at = $3, appeal = NULL
         WHERE comment_id = $1",
    )
    .bind(&id.to_bytes()[..])
    .bind(position)
    .bind(published_at)
    .execute(conn)
    .await?;
    Ok(true)
}

/// Marks the comment `id` as having an open appeal.
pub(crate) async fn set_appeal(
    conn: &mut PgConnection,
    id: &ContentId,
    appeal: &str,
) -> Result<(), Failure> {
    sqlx::query("UPDATE comments.comments SET appeal = $2 WHERE comment_id = $1")
        .bind(&id.to_bytes()[..])
        .bind(appeal)
        .execute(conn)
        .await?;
    Ok(())
}

/// The comment `id` in `held` or `rephrase` state, with its envelope,
/// record, reason and keys, for a moderator who reads the appeal case
/// that names it. `None` when the writer deleted or replaced it.
pub(crate) async fn comment_for_appeal(
    conn: &mut PgConnection,
    id: &ContentId,
) -> Result<Option<AppealedComment>, Failure> {
    type Row = (String, Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>, Option<String>);
    let row: Option<Row> = sqlx::query_as(
        "SELECT state, envelope, record, signer_key_id, media_key_id, reason
         FROM comments.comments
         WHERE comment_id = $1 AND state IN ('held', 'rephrase')",
    )
    .bind(&id.to_bytes()[..])
    .fetch_optional(conn)
    .await?;
    let Some((state, envelope, record, signer, media, reason)) = row else {
        return Ok(None);
    };
    Ok(Some(AppealedComment {
        held: State::from_db(&state)? == State::Held,
        reason,
        envelope,
        record,
        signer_key_id: text::key_id_from_db(&signer)?,
        media_key_id: text::key_id_from_db(&media)?,
    }))
}

/// A comment in `held` or `rephrase` state as the appeal case's comment
/// read answers it.
#[derive(Debug, Clone)]
pub struct AppealedComment {
    /// True for `held`, false for `rephrase`.
    pub held: bool,
    /// The reviewer's reason code, if any.
    pub reason: Option<String>,
    /// The comment envelope as received.
    pub envelope: Vec<u8>,
    /// The comment record the hub media key signed.
    pub record: Vec<u8>,
    /// The device key that signed the envelope.
    pub signer_key_id: KeyId,
    /// The hub media key that signed the record.
    pub media_key_id: KeyId,
}

/// Removes every comment of `account`, in every state, its deleted ones
/// included, every comment on its posts, the positions of its posts, and
/// its closed-comments rows.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let id = &account.as_bytes()[..];
    for sql in [
        "DELETE FROM comments.comments WHERE comment_id IN (
             SELECT comment_id FROM comments.comments WHERE account = $1 LIMIT $2)",
        "DELETE FROM comments.comments WHERE comment_id IN (
             SELECT comment_id FROM comments.comments WHERE post_account = $1 LIMIT $2)",
        "DELETE FROM comments.commented_posts WHERE post_id IN (
             SELECT post_id FROM comments.commented_posts WHERE post_account = $1 LIMIT $2)",
        "DELETE FROM comments.closed_posts WHERE post_id IN (
             SELECT post_id FROM comments.closed_posts WHERE post_account = $1 LIMIT $2)",
    ] {
        delete_in_batches(pool, sql, id).await?;
    }
    Ok(())
}

/// Removes every comment on the post `post_id`, in every state, the
/// post's positions, and its closed-comments row.
pub(crate) async fn remove_post(pool: &PgPool, post_id: &ContentId) -> Result<(), Failure> {
    let id = &post_id.to_bytes()[..];
    delete_in_batches(
        pool,
        "DELETE FROM comments.comments WHERE comment_id IN (
             SELECT comment_id FROM comments.comments WHERE post_id = $1 LIMIT $2)",
        id,
    )
    .await?;
    sqlx::query("DELETE FROM comments.commented_posts WHERE post_id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    sqlx::query("DELETE FROM comments.closed_posts WHERE post_id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

// Export.

/// One comment of the export: the writer's view, or what the row of a
/// deleted one keeps about it.
pub(crate) enum Exported {
    Kept(Own),
    Deleted {
        comment_id: ContentId,
        post_id: ContentId,
        received_at: UnixTime,
    },
}

/// How many rows one page of the export holds.
const EXPORT_PAGE: i64 = 100;

/// One page of the comments of `account` for the export, oldest first,
/// after the place `after`, with the place of the last one if the list
/// goes on.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: Option<MinePlace>,
) -> Result<(Vec<Exported>, Option<MinePlace>), Failure> {
    let (at, id) = match after {
        Some((at, id)) => (text::u64_to_db(at.as_secs())?, id.to_bytes().to_vec()),
        None => (-1, Vec::new()),
    };
    let rows: Vec<OwnRow> = sqlx::query_as(concat!(
        "SELECT ",
        own_columns!(),
        " FROM comments.comments
         WHERE account = $1 AND (received_at, comment_id) > ($2, $3)
         ORDER BY received_at, comment_id
         LIMIT $4"
    ))
    .bind(&account.as_bytes()[..])
    .bind(at)
    .bind(id)
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    let full = i64::try_from(rows.len()).unwrap_or(i64::MAX) == EXPORT_PAGE;
    let mut list = Vec::with_capacity(rows.len());
    let mut last = None;
    for row in rows {
        let comment_id = text::id_from_db(&row.0)?;
        let post_id = text::id_from_db(&row.1)?;
        let received_at = UnixTime::from_secs(text::u64_from_db(row.4)?);
        last = Some((received_at, comment_id));
        list.push(match own(row)? {
            Some(view) => Exported::Kept(view),
            None => Exported::Deleted {
                comment_id,
                post_id,
                received_at,
            },
        });
    }
    Ok((list, last.filter(|_| full)))
}
