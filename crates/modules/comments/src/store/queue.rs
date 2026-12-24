//! The review queue and its verdicts.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, AppState, BlockCheck, KeyDirectory, PublishedPosts, ReviewCounts, Standing,
    Verdict,
};
use ws_protocol::{AccountId, ContentId, UnixTime};

use super::{State, begin, lock_switch_shared, not_taken, publish_comment, publish_decided};
use crate::error::Failure;
use crate::review::Health;
use crate::text;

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
    /// The post or an account is deleted, comments are closed for the post,
    /// or a block stands between the writer and the post's account. The
    /// comment stays waiting until the cause is gone, and the review asks
    /// again only after [`MAX_REVIEW_DELAY`].
    Deferred,
}

/// How long, in seconds, the review leaves a comment whose writer, post or
/// post's account is deleted, whose post's comments are closed, or whose
/// writer a block keeps from commenting there.
pub(crate) const MAX_REVIEW_DELAY: u64 = 3600;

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
/// is deferred, or after, and its handler sees the verdict. The same holds
/// for a block between the two. A pass takes the post's row of
/// `commented_posts`, gives the next position, and stamps the publication
/// time from the hub clock. Any other verdict publishes
/// `comments.comment_decided`. The verdict counts for the transparency
/// numbers in the same transaction, so each comment's counts once.
pub(crate) async fn apply(
    state: &AppState,
    directory: &dyn KeyDirectory,
    posts: &dyn PublishedPosts,
    standing: &dyn AccountStanding,
    blocks: &dyn BlockCheck,
    due: &Due,
    verdict: Verdict,
) -> Result<Applied, Failure> {
    let mut tx = begin(state.pool()).await?;
    let author = posts
        .lock_post(&mut tx, &due.post_id, Some(&due.account))
        .await?;
    let gone = match author {
        None => true,
        Some(author) => {
            let standings = standing
                .lock_standing(&mut tx, &[due.account, author])
                .await?;
            standings.contains(&Standing::Deleted)
                || blocks
                    .lock_blocked_between(&mut tx, &due.account, &author)
                    .await?
                    .contains(&true)
        }
    };
    lock_switch_shared(&mut tx, &due.post_id).await?;
    let put_off = match author {
        Some(author) if !gone => {
            let taken = not_taken(&mut tx, state, &due.post_id, &author, &due.account);
            taken.await?.is_some()
        }
        Some(_) | None => true,
    };
    let row: Option<(String, i64)> = sqlx::query_as(
        "SELECT state, received_at FROM comments.comments WHERE comment_id = $1 FOR UPDATE",
    )
    .bind(&due.comment_id.to_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some((held, received_at)) = row else {
        return Ok(Applied::Gone);
    };
    if State::from_db(&held)? != State::Waiting {
        return Ok(Applied::Gone);
    }
    if put_off {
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
    let counted = match verdict {
        Verdict::Pass => {
            let received_at = UnixTime::from_secs(text::u64_from_db(received_at)?);
            publish_comment(&mut tx, directory, &due.comment_id, received_at).await?;
            State::Published.as_str().to_owned()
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
            record_decision(&mut tx, due, state, Some(reason.code())).await?;
            format!("{}_{}", state.as_str(), reason.code())
        }
    };
    // The last lock of the transaction: every review of this verdict waits
    // for the row until the commit.
    sqlx::query(
        "INSERT INTO comments.review_counts AS c (year, verdict, verdicts)
         VALUES (extract(year FROM now() AT TIME ZONE 'UTC'), $1, 1)
         ON CONFLICT (year, verdict) DO UPDATE SET verdicts = c.verdicts + 1",
    )
    .bind(&counted)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Applied::Decided)
}

/// Records that the review of `due` ended in `state`, for the statement its
/// writer reads, and publishes `comments.comment_decided`. The caller changed
/// the comment's row in this transaction, so an erasure of the writer that
/// waits for the row removes the record too.
async fn record_decision(
    tx: &mut Transaction<'static, Postgres>,
    due: &Due,
    state: State,
    reason: Option<&str>,
) -> Result<(), Failure> {
    sqlx::query(
        "INSERT INTO comments.review_decisions (comment_id, account, verdict, reason, decided_at)
         VALUES ($1, $2, $3, $4, floor(extract(epoch FROM now()))::bigint)",
    )
    .bind(&due.comment_id.to_bytes()[..])
    .bind(&due.account.as_bytes()[..])
    .bind(state.as_str())
    .bind(reason)
    .execute(&mut **tx)
    .await?;
    publish_decided(tx, &due.comment_id, due.account.as_bytes()).await
}

/// See [`ws_core::PublishedComments::review_counts`].
pub(crate) async fn review_counts(
    conn: &mut PgConnection,
    year: i32,
) -> Result<Option<ReviewCounts>, Failure> {
    let counted_from: Option<String> = sqlx::query_scalar(
        "SELECT to_char(greatest(min(first_day), make_date($1, 1, 1)), 'YYYY-MM-DD')
         FROM comments.review_counts HAVING $1 BETWEEN extract(year FROM min(first_day))
             AND extract(year FROM now() AT TIME ZONE 'UTC')",
    )
    .bind(year)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(counted_from) = counted_from else {
        return Ok(None);
    };
    let verdicts = sqlx::query_as(
        "SELECT verdict, verdicts FROM comments.review_counts WHERE year = $1 AND verdicts > 0",
    )
    .bind(year)
    .fetch_all(conn)
    .await?;
    Ok(Some(ReviewCounts {
        counted_from,
        verdicts,
    }))
}

/// Records a failed review of `due` at `now`, if `due`'s claim still
/// holds, see the docs of [`crate::review`]. The comment waits
/// [`back_off`](crate::review::back_off) of its failed reviews, counted or
/// not; `counted` also counts the failure against it. It leaves the queue
/// as `unreviewable` once it has
/// [`MAX_COUNTED_FAILURES`](crate::review::MAX_COUNTED_FAILURES) counted
/// failures and the hub received it at least
/// [`GIVE_UP_AFTER`](crate::review::GIVE_UP_AFTER) seconds before `now`,
/// which publishes `comments.comment_decided`.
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
    let mut tx = begin(pool).await?;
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
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed > 0 && state == State::Unreviewable {
        record_decision(&mut tx, due, state, None).await?;
    }
    tx.commit().await?;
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
/// counting a failure: [`may_publish`] said no.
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

/// Whether the hub may still publish a comment of `writer` on `post_id`: the
/// post is published where the writer reads it, neither the writer nor the
/// post's account is deleted, no block stands between them, and the post takes
/// comments of the writer ([`not_taken`]). Locks nothing; [`apply`] decides
/// again under its locks.
pub(crate) async fn may_publish(
    state: &AppState,
    posts: &dyn PublishedPosts,
    standing: &dyn AccountStanding,
    blocks: &dyn BlockCheck,
    writer: &AccountId,
    post_id: &ContentId,
) -> Result<bool, Failure> {
    let mut conn = state.pool().acquire().await?;
    let accounts = posts
        .post_accounts(&mut conn, std::slice::from_ref(post_id), Some(writer))
        .await?;
    let Some((_, author)) = accounts.first() else {
        return Ok(false);
    };
    if !standing
        .deleted(&mut conn, &[*writer, *author])
        .await?
        .is_empty()
        || blocks.blocked_between(&mut conn, writer, author).await?
    {
        return Ok(false);
    }
    let refused = not_taken(&mut conn, state, post_id, author, writer).await?;
    Ok(refused.is_none())
}
