//! The review of comments: a loop the worker runs, which hands each
//! waiting comment to the [`CommentReviewer`] of the app state and records
//! its verdict.
//!
//! The review runs outside every request and every transaction. A round
//! reads the comments that are due, asks the reviewer about each, and
//! records each verdict in its own transaction ([`store::apply`]), which
//! changes the comment only if it still waits. So the outcome is the same
//! whatever happens in between:
//!
//! - A comment reviewed twice, by one loop after a crash or by two loops at
//!   once, keeps the first verdict recorded. The second changes nothing.
//! - A loop stopped in the middle of a review recorded nothing for that
//!   comment, which still waits and is due again in the next round.
//! - A reviewer that fails, answers out of time, or answers outside the
//!   closed set leaves the comment waiting, and the loop asks again after
//!   5, 10, 20 seconds and so on, up to an hour.
//! - Without a reviewer in the app state, the loop does nothing, and every
//!   comment waits. Nothing is published unreviewed.
//!
//! A comment whose writer, post or post's account is deleted never goes
//! to the reviewer. It waits until the deletion's handler removes it.

use std::fmt;
use std::time::Duration;

use tracing::{info, warn};
use ws_core::{AppState, CancellationToken, CommentReviewer, ReviewInput, Task, TaskExit};
use ws_protocol::UnixTime;
use ws_protocol::comment::SignedComment;

use crate::error::Failure;
use crate::store::{self, Applied, Due, MAX_REVIEW_DELAY};

/// How many comments one round takes at most.
const ROUND_BATCH: i64 = 20;

/// How long the loop waits after a round that found less than a full
/// batch, before it looks again.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// How long one call to the reviewer may take before the loop counts it
/// as failed.
const REVIEW_TIMEOUT: Duration = Duration::from_secs(30);

/// What one round of the review did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Round {
    /// Comments that took a verdict in this round.
    pub decided: usize,
    /// Comments whose review failed. They wait and are due again later.
    pub failed: usize,
    /// Comments left as they were: another review decided first, the
    /// writer deleted them, or their writer, post or post's account is
    /// deleted.
    pub unchanged: usize,
}

impl Round {
    fn total(self) -> usize {
        self.decided
            .saturating_add(self.failed)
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

/// Reviews the comments that are due now, at most one batch, and records
/// what happened. Does nothing without a reviewer in `state`.
///
/// # Errors
///
/// If the database fails, or the app state lacks the key directory, the
/// published posts or the account standing.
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
    let now = store::clock(pool, directory).await?;
    let mut round = Round::default();
    for due in store::due(pool, now, ROUND_BATCH).await? {
        if !store::may_publish(pool, posts, standing, &due.account, &due.post_id).await? {
            let until = UnixTime::from_secs(now.as_secs().saturating_add(MAX_REVIEW_DELAY));
            store::postpone(pool, &due, until, false).await?;
            round.unchanged = round.unchanged.saturating_add(1);
            continue;
        }
        match ask(reviewer, &due).await {
            Some(verdict) => {
                match store::apply(pool, directory, posts, standing, &due, verdict).await? {
                    Applied::Decided => round.decided = round.decided.saturating_add(1),
                    Applied::Gone | Applied::Deferred => {
                        round.unchanged = round.unchanged.saturating_add(1);
                    }
                }
            }
            None => {
                let now = store::clock(pool, directory).await?;
                let delay = store::review_delay(due.review_attempts.saturating_add(1));
                let until = UnixTime::from_secs(now.as_secs().saturating_add(delay));
                store::postpone(pool, &due, until, true).await?;
                round.failed = round.failed.saturating_add(1);
            }
        }
    }
    Ok(round)
}

/// The reviewer's verdict about `due`, or `None` if the review failed.
/// The log names the failure, never the comment or its writer.
async fn ask(reviewer: &dyn CommentReviewer, due: &Due) -> Option<ws_core::Verdict> {
    let input = match input_of(&due.envelope) {
        Ok(input) => input,
        Err(_) => {
            warn!("comments: a stored comment does not parse, so it waits");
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
    if state.comment_reviewer().is_none() {
        info!("comments: no reviewer is configured, so comments wait for one");
        return TaskExit::NothingToRun;
    }
    loop {
        let round = tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            round = review_round(&state) => round,
        };
        let full = match round {
            Ok(round) => round.total() >= usize::try_from(ROUND_BATCH).unwrap_or(usize::MAX),
            Err(err) => {
                warn!(error = %err, "comments: a review round failed");
                false
            }
        };
        if full {
            continue;
        }
        tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            () = tokio::time::sleep(POLL_INTERVAL) => {}
        }
    }
}
