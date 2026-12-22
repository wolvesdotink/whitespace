//! Reports of posts, comments and stories.

use sqlx::PgPool;
use ws_core::{AccountStanding, PublishedComments, PublishedPosts, PublishedStories};
use ws_protocol::AccountId;

use super::{Named, Received, Written, begin, db_now, lock_active, random_id, received};
use crate::error::{Code, Failure};
use crate::{CaseState, Category, Ground};

/// A report as the route checked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) named: Named,
    pub(crate) category: Category,
    pub(crate) ground: Ground,
    pub(crate) explanation: String,
    /// The reporter's name and email address, for a report on the ground
    /// `illegal` outside the category `child_sexual_abuse`.
    pub(crate) contact: Option<(String, String)>,
}

/// Takes the report of `reporter`: opens the case of the content it names,
/// or joins its open one, and stores the report, or finds the reporter's
/// earlier report in that case. A comment others cannot see under the post
/// is refused as one that does not exist, and so is a story that is not
/// live.
pub(crate) async fn report(
    pool: &PgPool,
    with: Reporting<'_>,
    reporter: &AccountId,
    report: &Report,
) -> Result<Written<Received>, Failure> {
    let mut tx = begin(pool).await?;
    let author = match report.named {
        Named::Post(post_id) => {
            let Some(author) = with.posts.lock_post(&mut tx, &post_id).await? else {
                return Err(post_not_found());
            };
            if lock_active(&mut tx, with.standing, reporter, &[author]).await? {
                return Err(post_not_found());
            }
            author
        }
        Named::Story(story_id) => {
            let Some(author) = with.stories.lock_live(&mut tx, &story_id).await? else {
                return Err(story_not_found());
            };
            if lock_active(&mut tx, with.standing, reporter, &[author]).await? {
                return Err(story_not_found());
            }
            author
        }
        Named::Comment {
            comment_id,
            post_id,
        } => {
            // What a comment names never changes, so it is read before the
            // locks; whether others still see it, again under them.
            let comment = with
                .comments
                .published_comment(&mut tx, &comment_id)
                .await?
                .filter(|comment| comment.post_id == post_id)
                .ok_or_else(comment_not_visible)?;
            let post_author = with
                .posts
                .lock_post(&mut tx, &post_id)
                .await?
                .ok_or_else(comment_not_visible)?;
            let others = [comment.writer, post_author];
            if lock_active(&mut tx, with.standing, reporter, &others).await? {
                return Err(comment_not_visible());
            }
            comment.writer
        }
    };
    let now = db_now(&mut tx).await?;
    // A no-op update on the conflict returns the open case and locks it.
    let case_id: Vec<u8> = sqlx::query_scalar(
        "INSERT INTO moderation.cases
             (case_id, kind, author, content_id, post_id, state, opened_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (kind, content_id) WHERE state = 'open'
         DO UPDATE SET state = moderation.cases.state
         RETURNING case_id",
    )
    .bind(&random_id()?[..])
    .bind(report.named.kind().as_str())
    .bind(&author.as_bytes()[..])
    .bind(&report.named.content_id().to_bytes()[..])
    .bind(report.named.under())
    .bind(CaseState::Open.as_str())
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    // A removal closes the open case under its row, so a report that waited
    // for one would open a second case for a withheld comment. A post and a
    // story need no second look: the post's id and the story's row are
    // locked.
    if let Named::Comment { comment_id, .. } = report.named
        && with
            .comments
            .published_comment(&mut tx, &comment_id)
            .await?
            .is_none()
    {
        return Err(comment_not_visible());
    }
    let (name, email) = report.contact.clone().unzip();
    let inserted: Option<(Vec<u8>, i64)> = sqlx::query_as(
        "INSERT INTO moderation.reports
             (report_id, case_id, reporter, received_at, category, ground, explanation, name, email)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (case_id, reporter) DO NOTHING
         RETURNING report_id, received_at",
    )
    .bind(&random_id()?[..])
    .bind(&case_id)
    .bind(&reporter.as_bytes()[..])
    .bind(now)
    .bind(report.category.as_str())
    .bind(report.ground.as_str())
    .bind(&report.explanation)
    .bind(name)
    .bind(email)
    .fetch_optional(&mut *tx)
    .await?;
    let outcome = match inserted {
        Some(row) => Written::New(received(row)?),
        None => {
            let row: (Vec<u8>, i64) = sqlx::query_as(
                "SELECT report_id, received_at FROM moderation.reports
                 WHERE case_id = $1 AND reporter = $2",
            )
            .bind(&case_id)
            .bind(&reporter.as_bytes()[..])
            .fetch_one(&mut *tx)
            .await?;
            Written::Existing(received(row)?)
        }
    };
    tx.commit().await?;
    Ok(outcome)
}

fn post_not_found() -> Failure {
    Failure::refuse(Code::PostNotFound, "No published post has this id.")
}

fn story_not_found() -> Failure {
    Failure::refuse(Code::StoryNotFound, "No live story has this id.")
}

fn comment_not_visible() -> Failure {
    Failure::refuse(
        Code::CommentNotFound,
        "No comment that others can see has this id under this post.",
    )
}

/// The other modules' records a report reads.
#[derive(Clone, Copy)]
pub(crate) struct Reporting<'a> {
    pub(crate) posts: &'a dyn PublishedPosts,
    pub(crate) comments: &'a dyn PublishedComments,
    pub(crate) stories: &'a dyn PublishedStories,
    pub(crate) standing: &'a dyn AccountStanding,
}
