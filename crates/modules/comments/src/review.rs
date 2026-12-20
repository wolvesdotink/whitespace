//! The review of comments: a loop the worker runs, which hands waiting
//! comments to the [`CommentReviewer`] of the app state and records its
//! verdicts.
//!
//! # The queue
//!
//! The queue is the waiting rows of `comments.comments`, with two columns
//! that belong to the review:
//!
//! - `review_after`: the hub clock time before which no worker asks the
//!   reviewer about the comment. A claim sets it [`LEASE`] ahead, so it is
//!   also the claim: a comment claimed by a worker is not due for another.
//! - `review_attempts`: how many failed reviews count against the comment.
//!
//! # A round
//!
//! 1. Claim up to [`ROUND_SIZE`] due comments in one short statement
//!    ([`store::claim`]), taking turns across accounts: the oldest due
//!    comment of each account first, then the second of each, and so on.
//!    Rows another worker is claiming are skipped, not waited for.
//! 2. Ask the reviewer about all of them at once, each bounded by the
//!    timeout ([`REVIEW_TIMEOUT`] by default). No transaction, row lock or
//!    connection is held while the reviewer answers. A reviewer that
//!    panics on one comment fails that review only.
//! 3. Record the verdicts in the order the hub received the comments,
//!    each in its own transaction ([`store::apply`]), which changes the
//!    comment only if it still waits.
//! 4. Record the failures. A failure counts against its comment only if
//!    the reviewer gave a verdict about another comment in the same round:
//!    then the reviewer was up, and the fault lies with this comment. A
//!    counted failure waits [`store::retry_delay`], and after
//!    [`MAX_FAILED_REVIEWS`] counted failures the comment leaves the queue
//!    as `unreviewable`, which its writer sees. A failure in a round
//!    without any verdict is an outage: it is not counted, and the comment
//!    is due again after [`OUTAGE_RETRY`].
//!
//! # What this gives
//!
//! - No account stalls another: a round asks about each account's oldest
//!   due comment before anyone's second, all at once, so a due comment of
//!   one of fewer than [`ROUND_SIZE`] accounts with due comments is decided
//!   in the next round, within one timeout of its start, however many
//!   comments another account has waiting.
//! - One review per comment at a time: the claim. A worker that dies
//!   leaves its claims, which run out after [`LEASE`].
//! - An outage loses nothing: comments wait however long it takes, and
//!   after the reviewer recovers a comment is asked again at most
//!   [`OUTAGE_RETRY`] or the longest [`store::retry_delay`] after its last
//!   failure, whichever is longer.
//! - Converges: a comment reviewed twice keeps the first verdict recorded,
//!   and a loop stopped mid-review recorded nothing for its comments,
//!   which are due again once the claim runs out.
//! - Without a reviewer in the app state, the task has nothing to run, and
//!   every comment waits. Nothing is published unreviewed.
//!
//! A comment whose writer, post or post's account is deleted never goes
//! to the reviewer. It waits until the deletion's handler removes it.

use std::fmt;
use std::time::Duration;

use tokio::task::JoinSet;
use tracing::{info, warn};
use ws_core::{AppState, CancellationToken, ReviewInput, Task, TaskExit, Verdict};
use ws_protocol::UnixTime;
use ws_protocol::comment::SignedComment;

use crate::error::Failure;
use crate::store::{self, Applied, Due, Failed, MAX_REVIEW_DELAY};

/// How many comments one round claims, and so how many reviews one worker
/// runs at once. A setting of the worker would replace this constant when
/// a reviewer needs another bound.
pub const ROUND_SIZE: i64 = 10;

/// How long one call to the reviewer may take before the loop counts it
/// as failed.
pub const REVIEW_TIMEOUT: Duration = Duration::from_secs(30);

/// How long, in seconds of the hub clock, a claim keeps other workers
/// from a comment: the timeout and a margin for the round's queries.
pub const LEASE: u64 = 60;

/// How many counted failures move a comment from the queue to
/// `unreviewable`.
pub const MAX_FAILED_REVIEWS: u32 = 3;

/// How long, in seconds of the hub clock, a comment waits after a failure
/// that is not counted against it, and how long the loop pauses after a
/// round in which the reviewer gave no verdict.
pub const OUTAGE_RETRY: u64 = 30;

/// How long the loop waits after a round that claimed less than a full
/// batch, before it looks again.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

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
    /// writer deleted them, or their writer, post or post's account is
    /// deleted.
    pub unchanged: usize,
}

impl Round {
    fn total(self) -> usize {
        self.decided
            .saturating_add(self.failed)
            .saturating_add(self.unreviewable)
            .saturating_add(self.unchanged)
    }

    /// A round that asked the reviewer and got no verdict.
    fn outage(self) -> bool {
        self.decided == 0 && self.failed.saturating_add(self.unreviewable) > 0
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
            Failure::HubKeyUnusable(_) | Failure::Busy | Failure::Refused { .. } => {
                "a review met a refusal it cannot meet".to_owned()
            }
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

/// One round of the review with the default timeout, see the module docs.
/// Does nothing without a reviewer in `state`.
///
/// # Errors
///
/// If the database fails, or the app state lacks the key directory, the
/// published posts or the account standing.
pub async fn review_round(state: &AppState) -> Result<Round, RoundError> {
    review_round_within(state, REVIEW_TIMEOUT).await
}

/// One round of the review in which each call to the reviewer may take
/// `timeout`.
///
/// # Errors
///
/// As for [`review_round`].
pub async fn review_round_within(state: &AppState, timeout: Duration) -> Result<Round, RoundError> {
    if state.comment_reviewer().is_none() {
        return Ok(Round::default());
    }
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
    let now = store::clock(pool, directory).await?;
    let lease = UnixTime::from_secs(now.as_secs().saturating_add(LEASE));
    let mut round = Round::default();
    let mut asked = Vec::new();
    for due in store::claim(pool, now, lease, ROUND_SIZE).await? {
        if store::may_publish(pool, posts, standing, &due.account, &due.post_id).await? {
            asked.push(due);
        } else {
            let until = UnixTime::from_secs(now.as_secs().saturating_add(MAX_REVIEW_DELAY));
            store::defer(pool, &due, until).await?;
            round.unchanged = round.unchanged.saturating_add(1);
        }
    }
    let verdicts = ask_all(state, &asked, timeout).await;
    let any_verdict = verdicts.iter().any(Option::is_some);
    let mut failed = Vec::new();
    for (due, verdict) in asked.iter().zip(verdicts) {
        let Some(verdict) = verdict else {
            failed.push(due);
            continue;
        };
        match store::apply(pool, directory, posts, standing, due, verdict).await? {
            Applied::Decided => round.decided = round.decided.saturating_add(1),
            Applied::Gone | Applied::Deferred => {
                round.unchanged = round.unchanged.saturating_add(1);
            }
        }
    }
    if !failed.is_empty() {
        let now = store::clock(pool, directory).await?;
        for due in failed {
            match store::fail(pool, due, now, any_verdict).await? {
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
async fn ask_all(state: &AppState, asked: &[Due], timeout: Duration) -> Vec<Option<Verdict>> {
    let mut reviews = JoinSet::new();
    let mut index = std::collections::HashMap::new();
    for (i, due) in asked.iter().enumerate() {
        let state = state.clone();
        let envelope = due.envelope.clone();
        let handle = reviews.spawn(async move { ask(&state, &envelope, timeout).await });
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
async fn ask(state: &AppState, envelope: &[u8], timeout: Duration) -> Option<Verdict> {
    let reviewer = state.comment_reviewer()?;
    let input = match input_of(envelope) {
        Ok(input) => input,
        Err(_) => {
            warn!("comments: a stored comment does not parse, so its review fails");
            return None;
        }
    };
    match tokio::time::timeout(timeout, reviewer.review(&input)).await {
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
    if state.comment_reviewer().is_none() {
        info!("comments: no reviewer is configured, so comments wait for one");
        return TaskExit::NothingToRun;
    }
    loop {
        let round = tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            round = review_round(&state) => round,
        };
        let pause = match round {
            Ok(round) if round.outage() => Duration::from_secs(OUTAGE_RETRY),
            Ok(round) if round.total() >= usize::try_from(ROUND_SIZE).unwrap_or(usize::MAX) => {
                continue;
            }
            Ok(_) => POLL_INTERVAL,
            Err(err) => {
                warn!(error = %err, "comments: a review round failed");
                POLL_INTERVAL
            }
        };
        tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            () = tokio::time::sleep(pause) => {}
        }
    }
}
