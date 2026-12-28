//! What people do: send, delete, hide and show comments, and turn them off and on.

use sqlx::{PgConnection, PgPool};
use ws_core::{
    AccountStanding, ActingRole, AppState, BlockCheck, ContentCases, DeviceKeyRecord, HubDirectory,
    HubRecordSigner, KeyDirectory, PublishedPosts, SignedRequest, Standing, acting_account,
};
use ws_crypto::VerifyingKey;
use ws_protocol::comment::{CommentRecord, SignedComment};
use ws_protocol::post::{DirectoryAnswers, KeyStatus};
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use super::accounts::ERASE_BATCH;
use super::moderation::keep;
use super::{
    Commenters, Own, State, account_deleted, before_withheld, begin, comment_not_found,
    lock_standing, lock_switch, lock_switch_shared, not_taken, own_of, post_not_found,
};
use crate::error::{Code, Failure};
use crate::text;

/// What [`send`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Sent {
    /// The hub accepted the comment now. It waits for review.
    New(Own),
    /// The hub held the comment before. Its state now.
    Existing(Own),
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

/// The collaborators of a send.
pub(crate) struct Collaborators<'a> {
    pub(crate) directory: &'a dyn KeyDirectory,
    pub(crate) hub: &'a dyn HubDirectory,
    pub(crate) posts: &'a dyn PublishedPosts,
    pub(crate) standing: &'a dyn AccountStanding,
    pub(crate) blocks: &'a dyn BlockCheck,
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
///    Then lock whether a block stands between the two, and take the
///    post's switch lock, shared ([`lock_switch_shared`]).
/// 3. Check the hub key configuration, and take the writer's sending
///    lock ([`lock_writer`]).
/// 4. With `replaces`, lock that comment's row.
/// 5. Lock the signing key's record and read the receipt time: the one
///    stored for a comment the hub holds, else the hub clock.
/// 6. Verify the comment. For a comment the hub holds: `comment_deleted`
///    if it is deleted, else its state.
/// 7. No extension: `unreviewed_extension`. The reviewer reads only the
///    text and its language, so the hub publishes nothing else.
///    Then the publish rule. Then `comments_closed` or `followers_only`
///    if the post takes no comment of the writer ([`not_taken`]), and
///    `comment_not_allowed` if a block stands. A block ends the follow, so
///    in this order whom the author blocked reads what every other person
///    who does not follow reads.
///    Then the writer's waiting comments: with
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
    state: &AppState,
    with: &Collaborators<'_>,
    account: &AccountId,
    signed: &SignedComment,
    replaces: Option<&ContentId>,
) -> Result<Sent, Failure> {
    let comment_id = signed.content_id();
    let mut tx = begin(state.pool()).await?;
    let unverified = signed.read_stored().ok();
    let mut post = None;
    if let Some(comment) = &unverified {
        let author = with
            .posts
            .lock_post(&mut tx, &comment.post(), Some(account))
            .await?
            .ok_or_else(post_not_found)?;
        if lock_standing(&mut tx, with.standing, account, &author).await? {
            return Err(post_not_found());
        }
        // The block and the switch lock here, at their place in the order of
        // `# Locking`, though both count only after the comment verified.
        let blocked = with
            .blocks
            .lock_blocked_between(&mut tx, account, &author)
            .await?
            .contains(&true);
        lock_switch_shared(&mut tx, &comment.post()).await?;
        let id = comment.post();
        // The post's lock, held since `lock_post`, keeps it at its places.
        let project = with.posts.private_project(&mut tx, &id);
        post = Some((id, author, blocked, project.await?));
    }
    with.hub.check_configuration(&mut tx).await?;
    lock_writer(&mut tx, account).await?;
    let replaced = match replaces {
        Some(id) => lock_replaced(&mut tx, id).await?,
        None => None,
    };
    let earlier = earlier(&mut tx, &comment_id).await?;
    let signer = signed.signer_key_id();
    let standing = with
        .directory
        .lock_publishing_key(&mut tx, account, &signer)
        .await?;
    let standing = signer_standing(with.hub, &signer, standing);
    let received_at = match &earlier {
        Some(earlier) if earlier.account == *account => earlier.received_at,
        _ => with.directory.peek_hub_clock(&mut tx).await?,
    };
    let verified = verify(signed, standing.as_ref(), account, received_at)?;
    let Some((post_id, author, blocked, project)) = post else {
        return Err(Failure::Internal(
            "a comment verified whose payload did not parse",
        ));
    };
    if let Some(earlier) = &earlier {
        // A withheld comment answers as a deleted one, as on every route
        // but the writer's read of it, and as it was before while its writer may
        // not know of the decision.
        let before = match earlier.state {
            State::Withheld => before_withheld(&mut tx, &comment_id).await?,
            _ => None,
        };
        let told = match (&before, state.content_cases()) {
            (Some(before), Some(cases)) => cases.told(&mut tx, before.case_id).await?,
            _ => true,
        };
        if matches!(earlier.state, State::Deleted | State::Withheld) && told {
            return Err(Failure::refuse(
                Code::CommentDeleted,
                "The hub no longer holds this comment, and never accepts it again.",
            ));
        }
        let held = own_of(&mut tx, account, &comment_id)
            .await?
            .ok_or(Failure::Internal("a comment the hub holds has no view"))?;
        let held = match before {
            Some(before) => before.of(held),
            None => held,
        };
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
    if let Some(code) = not_taken(&mut tx, state, &post_id, &author, account).await? {
        return Err(Failure::refuse(
            code,
            match code {
                Code::FollowersOnly => "Only followers of the post's account comment on this post.",
                _ => "The post's author turned comments off for this post.",
            },
        ));
    }
    if blocked {
        return Err(Failure::refuse(
            Code::CommentNotAllowed,
            "This account cannot comment on this post.",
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
                                        media_key_id, replaces, review_after, project)
         VALUES ($1, $2, $3, $4, 'waiting', $5, $6, $7, $8, $9, $10, $5, $11)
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
    .bind(project.map(|id| id.as_bytes().to_vec()))
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !inserted {
        // Another send of the same comment committed first, and it holds
        // the row. Its answer is this one's too.
        tx.rollback().await?;
        let mut conn = state.pool().acquire().await?;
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

/// The row of the comment a send replaces: its account, its post and its
/// state for its writer.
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
        "SELECT account, post_id, CASE WHEN kept_as IS NULL THEN state ELSE 'deleted' END
         FROM comments.comments
         WHERE comment_id = $1 AND kept_as IS DISTINCT FROM 'gone' FOR UPDATE",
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
pub(super) async fn tombstone(conn: &mut PgConnection, id: &ContentId) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE comments.comments
         SET state = 'deleted', envelope = NULL, signer_key_id = NULL, record = NULL,
             media_key_id = NULL, reason = NULL, position = NULL, published_at = NULL,
             replaces = NULL, review_after = 0, failed_reviews = 0, counted_failures = 0,
             withheld_by = NULL, withheld_hidden = NULL, appeal = NULL, kept_as = NULL,
             project = NULL
         WHERE comment_id = $1",
    )
    .bind(&id.to_bytes()[..])
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Deletes the comment `id` of `account`, in any state, a withheld one
/// too, which no lifting can bring back then. One that a case of `cases`
/// needs stays for moderators alone, see [`keep`]. Idempotent: a comment
/// deleted before is fine. Refuses with `comment_not_found` if
/// the account has no comment of this id, and with `account_deleted` for
/// a deleted account.
pub(crate) async fn delete(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    cases: &dyn ContentCases,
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
    if found.state != State::Deleted
        && keep(&mut tx, cases, &[id.to_bytes().to_vec()], "deleted").await? == 0
    {
        tombstone(&mut tx, id).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Hides the published comment `id` under a post of the account that `signed`
/// acts for ([`acting_account`]), its author, or with `hidden` false shows a hidden one again in its place. Converges: hiding
/// a hidden comment or showing a published one changes nothing. Refuses
/// with `comment_not_found` unless the comment is published or hidden
/// under a post of `author`, the same answer as for an id the hub never
/// received, and with `account_deleted` for a deleted author.
pub(crate) async fn set_hidden(
    state: &AppState,
    standing: &dyn AccountStanding,
    signed: &SignedRequest,
    id: &ContentId,
    hidden: bool,
) -> Result<(), Failure> {
    let mut tx = begin(state.pool()).await?;
    let author = &acting_account(state, &mut tx, signed, ActingRole::Editor).await?;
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

/// Pins the published comment `id` under a post of the account that `signed`
/// acts for ([`acting_account`]), its author, in place of the one pinned
/// before, or with `pinned` false takes its pin away. Converges. Refuses with
/// `comment_not_found` unless the comment is published under a post of
/// `author`, and with `account_deleted` for a deleted author.
///
/// The row of the comment stays locked until the commit, so whatever takes it
/// out of the list comes before, and then the pin is refused, or after, and
/// then the trigger of `migrations/0008_pins.sql` takes the pin.
pub(crate) async fn set_pinned(
    state: &AppState,
    standing: &dyn AccountStanding,
    signed: &SignedRequest,
    id: &ContentId,
    pinned: bool,
) -> Result<(), Failure> {
    let mut tx = begin(state.pool()).await?;
    let author = &acting_account(state, &mut tx, signed, ActingRole::Editor).await?;
    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(author))
        .await?;
    if standings.first() == Some(&Standing::Deleted) {
        return Err(account_deleted());
    }
    let post_id: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT post_id FROM comments.comments
         WHERE comment_id = $1 AND post_account = $2 AND state = 'published'
         FOR NO KEY UPDATE",
    )
    .bind(&id.to_bytes()[..])
    .bind(&author.as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some(post_id) = post_id else {
        return Err(Failure::refuse(
            Code::CommentNotFound,
            "No published comment with this id answers a post of the caller.",
        ));
    };
    let sql = if pinned {
        "INSERT INTO comments.pins (post_id, comment_id) VALUES ($1, $2)
         ON CONFLICT (post_id) DO UPDATE SET comment_id = excluded.comment_id"
    } else {
        "DELETE FROM comments.pins WHERE post_id = $1 AND comment_id = $2"
    };
    sqlx::query(sql)
        .bind(post_id)
        .bind(&id.to_bytes()[..])
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Hides every published comment of `writer` under the posts of `author`
/// while `author` blocks `writer`, as [`set_hidden`] does one. A withheld
/// one is hidden once its withholding is lifted. Each batch asks for the
/// block again, under the lock that a lift waits for.
pub(crate) async fn hide_blocked(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    blocks: &dyn BlockCheck,
    author: &AccountId,
    writer: &AccountId,
) -> Result<(), Failure> {
    loop {
        let mut tx = begin(pool).await?;
        let standings = standing.lock_standing(&mut tx, &[*author, *writer]).await?;
        // The erasure removes the comments of a deleted account.
        if standings.contains(&Standing::Deleted) {
            return Ok(());
        }
        let [blocks_writer, _] = blocks.lock_blocked_between(&mut tx, author, writer).await?;
        if !blocks_writer {
            return Ok(());
        }
        let hidden = sqlx::query(
            "WITH batch AS (
                 SELECT comment_id FROM comments.comments
                 WHERE post_account = $1 AND account = $2
                   AND (state = 'published' OR state = 'withheld' AND NOT withheld_hidden)
                 ORDER BY comment_id LIMIT $3 FOR UPDATE)
             UPDATE comments.comments
             SET state = CASE state WHEN 'published' THEN 'hidden' ELSE state END,
                 withheld_hidden = CASE state WHEN 'withheld' THEN true END
             WHERE comment_id IN (SELECT comment_id FROM batch)",
        )
        .bind(&author.as_bytes()[..])
        .bind(&writer.as_bytes()[..])
        .bind(ERASE_BATCH)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        if hidden == 0 {
            return Ok(());
        }
    }
}

/// Locks `post_id` and the standing of its author, the account that `signed`
/// acts for ([`acting_account`]), in that order, for a close or open. Returns
/// the author. Refuses a deleted caller with `account_deleted` on any
/// post, also one the hub does not hold, so the answer tells a deleted
/// caller nothing about a post; then any post that is not the caller's,
/// or that the hub does not serve, with `post_not_found`.
async fn lock_own_post(
    conn: &mut PgConnection,
    state: &AppState,
    posts: &dyn PublishedPosts,
    standing: &dyn AccountStanding,
    signed: &SignedRequest,
    post_id: &ContentId,
) -> Result<AccountId, Failure> {
    let caller = signed.caller().account();
    let post_author = posts.lock_post(&mut *conn, post_id, Some(&caller)).await?;
    let author = acting_account(state, &mut *conn, signed, ActingRole::Editor).await?;
    let standings = standing
        .lock_standing(&mut *conn, std::slice::from_ref(&author))
        .await?;
    if standings.first() == Some(&Standing::Deleted) {
        return Err(account_deleted());
    }
    if post_author != Some(author) {
        return Err(post_not_found());
    }
    Ok(author)
}

/// Sets whose new comments `post_id` of its author takes, the account that
/// `signed` acts for. Converges on what
/// it finds already so. Refuses with `post_not_found` for a post of
/// another account or one the hub does not serve, and with
/// `account_deleted` for a deleted caller on any post.
pub(crate) async fn set_commenters(
    state: &AppState,
    posts: &dyn PublishedPosts,
    standing: &dyn AccountStanding,
    signed: &SignedRequest,
    post_id: &ContentId,
    commenters: Commenters,
) -> Result<(), Failure> {
    let mut tx = begin(state.pool()).await?;
    let author = lock_own_post(&mut tx, state, posts, standing, signed, post_id).await?;
    lock_switch(&mut tx, post_id).await?;
    write_commenters(&mut tx, post_id, &author, commenters).await?;
    tx.commit().await?;
    Ok(())
}

/// Stores whose new comments `post_id` of `author` takes. The caller holds
/// the switch lock, or publishes the post in this transaction, so that
/// nobody else can find it yet.
pub(crate) async fn write_commenters(
    conn: &mut PgConnection,
    post_id: &ContentId,
    author: &AccountId,
    commenters: Commenters,
) -> Result<(), Failure> {
    let sql = match commenters {
        Commenters::Everyone => {
            "DELETE FROM comments.closed_posts WHERE post_id = $1 AND post_account = $2"
        }
        Commenters::Followers => {
            "INSERT INTO comments.closed_posts (post_id, post_account, open_to_followers)
             VALUES ($1, $2, true) ON CONFLICT (post_id) DO UPDATE SET open_to_followers = true"
        }
        Commenters::Nobody => {
            "INSERT INTO comments.closed_posts (post_id, post_account, open_to_followers)
             VALUES ($1, $2, false) ON CONFLICT (post_id) DO UPDATE SET open_to_followers = false"
        }
    };
    sqlx::query(sql)
        .bind(&post_id.to_bytes()[..])
        .bind(&author.as_bytes()[..])
        .execute(conn)
        .await?;
    Ok(())
}
