//! The review of comments: a loop the worker runs, which hands waiting
//! comments to the [`ws_core::CommentReviewer`] of the app state and records its
//! verdicts.
//!
//! # The queue's data
//!
//! There is no queue apart from the comments. The review reads and writes
//! these columns of `comments.comments` and the rows of one table:
//!
//! | Data | Means | Written by |
//! |---|---|---|
//! | `state = 'waiting'` | The comment is in the queue | a send inserts it; a verdict ([`store::apply`]), the last failure ([`store::fail`]), a deletion by the writer and the erasure handlers take it out |
//! | `received_at` | When the hub received the comment; the review reads it for the hour before it gives up | a send |
//! | `review_after` | The hub clock time before which no loop asks the reviewer: the comment is due from then on, and the queue's order is the order comments became due | a send (the receipt time); a claim ([`store::claim`], now plus [`LEASE`]); a failure (now plus the back-off); a deferral for a deleted writer, post or post's account, or a post that takes no comment of the writer (now plus an hour) |
//! | `failed_reviews` | Every failed review of the comment, counted or not; it sets the back-off ([`back_off`]), and a review of a comment with none is a first review | a failure, by the loop that holds the claim |
//! | `counted_failures` | The failures that count against the comment: those that came while the reviewer was healthy | a failure, by the loop that holds the claim |
//! | `comments.reviewer_health`, one row per minute of the hub clock | How many first reviews gave a verdict and how many failed in that minute, over every loop | every round adds its first reviews in one statement, which deletes the rows older than [`HEALTH_WINDOW_MINUTES`] ([`store::record_health`]) |
//!
//! # A round
//!
//! 1. Claim up to [`ROUND_SIZE`] due comments, fewer for a reviewer that
//!    takes fewer at once, in one short statement ([`store::claim`]). It
//!    reads only the first [`CANDIDATES`] due comments in the order they
//!    became due, takes each account's first among them before any
//!    account's second, and skips rows another loop is claiming.
//! 2. Ask the reviewer about all of them at once, each bounded by the
//!    timeout ([`REVIEW_TIMEOUT`]). No transaction, row lock or
//!    connection is held while the reviewer answers. A reviewer that
//!    panics on one comment fails that review only.
//! 3. Record the verdicts in the order the hub received the comments,
//!    each in its own transaction ([`store::apply`]), which changes the
//!    comment only if it still waits.
//! 4. Add the round's first reviews, those of comments that had no failed
//!    review when the round claimed them, to the reviewer's health, and
//!    read the health of the current minute and the
//!    [`HEALTH_WINDOW_MINUTES`] minus one before it, every loop's rounds
//!    included. A retry adds nothing, whatever its outcome: comments the
//!    reviewer never answers are asked again and again, and if their
//!    retries counted they would hold the health down and so keep
//!    themselves from ever leaving.
//! 5. Record the failures ([`store::fail`]). Each makes its comment wait
//!    [`back_off`] of its failed reviews. It counts against the comment
//!    only while the reviewer is healthy: at least
//!    [`HEALTH_MIN_VERDICTS`] first-review verdicts in the window, and at
//!    most one first review in [`HEALTH_ONE_FAILURE_IN`] failed. After
//!    [`MAX_COUNTED_FAILURES`] counted failures, and no sooner than
//!    [`GIVE_UP_AFTER`] seconds after the hub received it, the comment
//!    leaves the queue as `unreviewable`, which its writer sees.
//!
//! The loop starts the next round at once after a full round, and waits
//! [`POLL_INTERVAL`] after a round that was not full. So a round of
//! hanging reviews costs [`REVIEW_TIMEOUT`] plus the round's queries. A
//! reviewer that answers bounds the rate of calls by its own speed, since
//! a worker has at most [`ROUND_SIZE`] calls open. A reviewer that is down
//! and fails every call at once gets the first pass over the queue as fast
//! as the calls fail, then each waiting comment as often as the back-off
//! makes it due.
//!
//! # What this gives
//!
//! The crate README states each property with its numbers and how they
//! follow from the constants here. In short:
//!
//! - No account stalls another: while fewer than [`ROUND_SIZE`] accounts
//!   have due comments, every round asks about each one's first due
//!   comment, however many another account has waiting. A due comment
//!   waits at most ⌈N / [`ROUND_SIZE`]⌉ + 2 rounds: the one in progress,
//!   those that take the N comments that became due before it, at most
//!   [`MAX_WAITING`] of each other account, and its own.
//! - One review per comment at a time, while a round's queries take less
//!   than [`LEASE_MARGIN`]. A round that takes longer can let another loop
//!   ask about the same comment again, which converges: the first verdict
//!   recorded stays. A worker that dies leaves its claims, which run out
//!   after [`LEASE`].
//! - A reviewer whose calls fail with a chance p, independent of the
//!   comment and of each other, uses up a comment with a chance of at
//!   most p to the power of 9 while rounds keep up with the queue: the
//!   comment must fail every review for [`GIVE_UP_AFTER`] seconds, which
//!   takes 9 failed reviews under the back-off, and
//!   [`MAX_COUNTED_FAILURES`] of
//!   them must come while at most one first review in
//!   [`HEALTH_ONE_FAILURE_IN`] fails. A queue that lags behind can leave
//!   room for fewer reviews, never fewer than [`MAX_COUNTED_FAILURES`].
//! - Comments the reviewer never answers leave a busy hub while they are
//!   fewer than one in ten of the comments it receives: their retries add
//!   nothing to the health, so each leaves at its first review
//!   [`GIVE_UP_AFTER`] seconds or more after receipt, once it has
//!   [`MAX_COUNTED_FAILURES`] counted failures.
//! - An outage loses nothing, and after it ends a waiting comment is asked
//!   again within [`FIRST_RETRY`] plus the time from its first failed
//!   review to the end, and never later than [`MAX_RETRY`] after the end.
//! - Converges: a comment reviewed twice keeps the first verdict recorded,
//!   and a loop stopped mid-review recorded nothing for its comments,
//!   which are due again once the claim runs out.
//! - Without a reviewer in the app state, the task has nothing to run, and
//!   every comment waits. Nothing is published unreviewed.
//!
//! A comment whose writer, post or post's account is deleted, or whose
//! post's comments are closed, never goes to the reviewer. A deleted
//! writer, post or account waits until the deletion handler removes it;
//! a closed post waits until comments reopen.

use std::fmt;
use std::time::Duration;

use tokio::task::JoinSet;
use tracing::{info, warn};
use ws_core::{
    AppState, CancellationToken, CommentReviewer, MAX_REVIEWS_AT_ONCE, ReviewInput, Task, TaskExit,
    Verdict,
};
use ws_protocol::UnixTime;
use ws_protocol::comment::SignedComment;

use crate::error::Failure;
use crate::store::{self, Applied, Due, Failed, MAX_REVIEW_DELAY};

/// How many comments one round claims at most, and so how many reviews one
/// worker runs at once. A reviewer that takes fewer at once
/// ([`CommentReviewer::at_once`]) gets rounds of that size, see
/// [`round_size`]: its claims then never wait for a turn and run out.
pub(crate) const ROUND_SIZE: i64 = MAX_REVIEWS_AT_ONCE as i64;

/// How many comments one round claims for `reviewer`: 1 to [`ROUND_SIZE`].
fn round_size(reviewer: &dyn CommentReviewer) -> i64 {
    i64::from(reviewer.at_once()).clamp(1, ROUND_SIZE)
}

/// How many comments of one account may wait for review at once. A send
/// that would make it one more is refused with `too_many_waiting`.
pub(crate) const MAX_WAITING: i64 = 20;

/// How many due comments a claim reads at most: [`ROUND_SIZE`] times
/// [`MAX_WAITING`]. Since no account has more than [`MAX_WAITING`] waiting
/// comments, these rows hold at least [`ROUND_SIZE`] accounts whenever
/// that many accounts have due comments.
pub(crate) const CANDIDATES: i64 = ROUND_SIZE * MAX_WAITING;

/// How long one call to the reviewer may take before the loop counts it
/// as failed.
pub(crate) const REVIEW_TIMEOUT: Duration = Duration::from_secs(30);

/// The seconds a claim lasts beyond [`REVIEW_TIMEOUT`]: the time a round
/// has for its publish checks before the calls and for recording the
/// verdicts and failures after them.
pub(crate) const LEASE_MARGIN: u64 = 30;

/// How long, in seconds of the hub clock, a claim keeps other loops from a
/// comment: [`REVIEW_TIMEOUT`] and [`LEASE_MARGIN`].
pub(crate) const LEASE: u64 = REVIEW_TIMEOUT.as_secs() + LEASE_MARGIN;

const _: () = assert!(
    LEASE > REVIEW_TIMEOUT.as_secs(),
    "a claim must outlast the review it covers"
);

/// The seconds a comment waits after its first failed review. Each
/// further failure doubles the wait, up to [`MAX_RETRY`].
pub(crate) const FIRST_RETRY: u64 = 30;

/// The longest wait, in seconds, between two reviews of one comment.
pub(crate) const MAX_RETRY: u64 = 900;

/// How many counted failures a comment needs before it leaves the queue
/// as `unreviewable`.
pub(crate) const MAX_COUNTED_FAILURES: u32 = 5;

/// How many seconds after the hub received a comment it may leave the
/// queue as `unreviewable`, at the earliest.
pub(crate) const GIVE_UP_AFTER: u64 = 3600;

/// How many minutes of the hub clock the reviewer's health covers: the
/// current minute and the ones before it, so between 4 and 5 minutes.
pub(crate) const HEALTH_WINDOW_MINUTES: u64 = 5;

/// How many verdicts of first reviews the window needs before a failure
/// can count.
pub(crate) const HEALTH_MIN_VERDICTS: u64 = 20;

/// The reviewer is healthy while at most one first review in this many
/// failed over the window.
pub(crate) const HEALTH_ONE_FAILURE_IN: u64 = 10;

/// How long the loop waits after a round that claimed less than a full
/// batch, before it looks again.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// The seconds a comment with `failed` failed reviews waits before it is
/// due again: [`FIRST_RETRY`] after the first, doubled after each further
/// one, at most [`MAX_RETRY`].
pub(crate) fn back_off(failed: u32) -> u64 {
    2u64.checked_pow(failed.saturating_sub(1))
        .and_then(|factor| factor.checked_mul(FIRST_RETRY))
        .map_or(MAX_RETRY, |delay| delay.min(MAX_RETRY))
}

/// First reviews, of a round or of the window of every loop: how many
/// gave a verdict and how many failed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Health {
    pub(crate) verdicts: u64,
    pub(crate) failures: u64,
}

impl Health {
    /// Adds one review: a verdict, or a failure.
    fn add(&mut self, verdict: bool) {
        if verdict {
            self.verdicts = self.verdicts.saturating_add(1);
        } else {
            self.failures = self.failures.saturating_add(1);
        }
    }

    /// Whether a failure now says something about its comment: enough
    /// verdicts to judge, and at most one first review in
    /// [`HEALTH_ONE_FAILURE_IN`] failed.
    pub(crate) fn healthy(self) -> bool {
        self.verdicts >= HEALTH_MIN_VERDICTS
            && self.failures.saturating_mul(HEALTH_ONE_FAILURE_IN)
                <= self.verdicts.saturating_add(self.failures)
    }
}

/// What one round of the review did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Round {
    /// Comments that took a verdict in this round.
    pub decided: usize,
    /// Comments whose review failed and that wait for another.
    pub failed: usize,
    /// Comments whose review failed for the last time, which left the
    /// queue as `unreviewable`.
    pub unreviewable: usize,
    /// Comments left as they were: another review decided first, the
    /// writer deleted them, their writer, post or post's account is
    /// deleted, or their post's comments are closed.
    pub unchanged: usize,
}

impl Round {
    /// Whether the loop waits [`POLL_INTERVAL`] before the next round:
    /// this one held fewer than `size` comments.
    fn pauses(self, size: i64) -> bool {
        self.total() < usize::try_from(size).unwrap_or(usize::MAX)
    }

    fn total(self) -> usize {
        self.decided
            .saturating_add(self.failed)
            .saturating_add(self.unreviewable)
            .saturating_add(self.unchanged)
    }
}

/// A round that could not finish: the database failed, or the app is
/// wired wrong. The text is for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundError(String);

impl fmt::Display for RoundError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "comment review round failed: {}", self.0)
    }
}

impl std::error::Error for RoundError {}

impl From<Failure> for RoundError {
    fn from(failure: Failure) -> Self {
        Self(match failure {
            Failure::Database(err) => ws_core::loggable_database_error(&err).to_string(),
            Failure::Internal(what) => what.to_owned(),
            Failure::HubKeyUnusable(_)
            | Failure::Busy
            | Failure::SignInRequired
            | Failure::Refused { .. }
            | Failure::Problem(_) => "a review met a refusal it cannot meet".to_owned(),
        })
    }
}

/// What the reviewer gets for the stored comment `envelope`: its text and
/// language, nothing that names its writer.
fn input_of(envelope: &[u8]) -> Result<ReviewInput, Failure> {
    let comment = SignedComment::from_bytes(envelope)
        .and_then(|signed| signed.read_stored())
        .map_err(|_| Failure::Internal("a stored comment does not parse"))?;
    Ok(ReviewInput::new(
        comment.text().to_owned(),
        comment.language().map(|tag| tag.as_str().to_owned()),
    ))
}

/// One round of the review, see the module docs. Does nothing without a
/// reviewer in `state`.
///
/// # Errors
///
/// If the database fails, or the app state lacks the key directory, the
/// published posts, the account standing or the block check.
pub async fn review_round(state: &AppState) -> Result<Round, RoundError> {
    let Some(reviewer) = state.comment_reviewer() else {
        return Ok(Round::default());
    };
    let pool = state.pool();
    let directory = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    let posts = state
        .published_posts()
        .ok_or(Failure::Internal("the app has no published posts"))?;
    let standing = state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))?;
    let blocks = state
        .block_check()
        .ok_or(Failure::Internal("the app has no block check"))?;
    let now = store::clock(pool, directory).await?;
    let lease = UnixTime::from_secs(now.as_secs().saturating_add(LEASE));
    let mut round = Round::default();
    let mut asked = Vec::new();
    for due in store::claim(pool, now, lease, round_size(reviewer), CANDIDATES).await? {
        if store::may_publish(state, posts, standing, blocks, &due.account, &due.post_id).await? {
            asked.push(due);
        } else {
            let until = UnixTime::from_secs(now.as_secs().saturating_add(MAX_REVIEW_DELAY));
            store::defer(pool, &due, until).await?;
            round.unchanged = round.unchanged.saturating_add(1);
        }
    }
    let verdicts = ask_all(state, &asked).await;
    let mut first = Health::default();
    let mut failed = Vec::new();
    for (due, verdict) in asked.iter().zip(verdicts) {
        if due.first {
            first.add(verdict.is_some());
        }
        let Some(verdict) = verdict else {
            failed.push(due);
            continue;
        };
        match store::apply(state, directory, posts, standing, blocks, due, verdict).await? {
            Applied::Decided => round.decided = round.decided.saturating_add(1),
            Applied::Gone | Applied::Deferred => {
                round.unchanged = round.unchanged.saturating_add(1);
            }
        }
    }
    if asked.is_empty() {
        return Ok(round);
    }
    let now = store::clock(pool, directory).await?;
    let health = store::record_health(pool, now, first).await?;
    if !failed.is_empty() {
        let counted = health.healthy();
        for due in failed {
            match store::fail(pool, due, now, counted).await? {
                Failed::Waiting => round.failed = round.failed.saturating_add(1),
                Failed::Unreviewable => round.unreviewable = round.unreviewable.saturating_add(1),
                Failed::Gone => round.unchanged = round.unchanged.saturating_add(1),
            }
        }
    }
    Ok(round)
}

/// The reviewer's verdict about each comment of `asked`, in its order, or
/// `None` where the review failed. Each review runs in a task of its own,
/// so a reviewer that panics on one comment fails that review only, and
/// dropping the returned future aborts every review still running.
async fn ask_all(state: &AppState, asked: &[Due]) -> Vec<Option<Verdict>> {
    let mut reviews = JoinSet::new();
    let mut index = std::collections::HashMap::new();
    for (i, due) in asked.iter().enumerate() {
        let state = state.clone();
        let envelope = due.envelope.clone();
        let handle = reviews.spawn(async move { ask(&state, &envelope).await });
        index.insert(handle.id(), i);
    }
    let mut verdicts = vec![None; asked.len()];
    while let Some(joined) = reviews.join_next_with_id().await {
        match joined {
            Ok((id, verdict)) => {
                if let Some(slot) = index.get(&id).and_then(|&i| verdicts.get_mut(i)) {
                    *slot = verdict;
                }
            }
            Err(err) if err.is_panic() => warn!("comments: the reviewer panicked on a comment"),
            Err(_) => warn!("comments: a review was cancelled"),
        }
    }
    verdicts
}

/// The reviewer's verdict about the stored comment `envelope`, or `None`
/// if the review failed. The log names the failure, never the comment or
/// its writer.
async fn ask(state: &AppState, envelope: &[u8]) -> Option<Verdict> {
    let reviewer = state.comment_reviewer()?;
    let input = match input_of(envelope) {
        Ok(input) => input,
        Err(_) => {
            warn!("comments: a stored comment does not parse, so its review fails");
            return None;
        }
    };
    match tokio::time::timeout(REVIEW_TIMEOUT, reviewer.review(&input)).await {
        Ok(Ok(verdict)) => Some(verdict),
        Ok(Err(err)) => {
            warn!(error = %err, "comments: the reviewer gave no verdict");
            None
        }
        Err(_) => {
            warn!("comments: the reviewer did not answer in time");
            None
        }
    }
}

/// The review loop, as a task of the worker.
pub(crate) fn task() -> Task {
    Task::new("review", |state: AppState, shutdown: CancellationToken| {
        run(state, shutdown)
    })
}

async fn run(state: AppState, shutdown: CancellationToken) -> TaskExit {
    let Some(size) = state.comment_reviewer().map(round_size) else {
        info!("comments: no reviewer is configured, so comments wait for one");
        return TaskExit::NothingToRun;
    };
    loop {
        let round = tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            round = review_round(&state) => round,
        };
        match round {
            Ok(round) if !round.pauses(size) => continue,
            Ok(_) => {}
            Err(err) => warn!(error = %err, "comments: a review round failed"),
        }
        tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            () = tokio::time::sleep(POLL_INTERVAL) => {}
        }
    }
}
