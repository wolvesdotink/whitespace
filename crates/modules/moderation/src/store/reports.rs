//! Reports of posts, comments, stories and profiles.

use sqlx::PgPool;
use ws_core::{
    AccountStanding, PublishedComments, PublishedPosts, PublishedProfiles, PublishedStories,
};
use ws_protocol::{AccountId, ContentId};

use super::{
    Content, Named, Person, Received, Written, begin, db_now, lock_active, random_id, received,
};
use crate::error::{Code, Failure};
use crate::{CaseState, Category, Ground};

/// What a report names. It names a profile by its account: the hub reads
/// the words the report is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reported {
    /// A post.
    Post(ContentId),
    /// A comment, and the post it stands under.
    Comment {
        comment_id: ContentId,
        post_id: ContentId,
    },
    /// A story.
    Story(ContentId),
    /// The profile of an account.
    Profile(AccountId),
}

/// A report as the route checked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) named: Reported,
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
/// is refused as one that does not exist, and so are a story that is not
/// live and a profile that a decision withholds. A code stands for one
/// report for good: a repeat finds it whatever became of its content.
pub(crate) async fn report(
    pool: &PgPool,
    with: Reporting<'_>,
    reporter: &Person,
    report: &Report,
) -> Result<Written<Received>, Failure> {
    let mut tx = begin(pool).await?;
    let (account, digest) = reporter.columns();
    if digest.is_some() {
        let first: Option<(Vec<u8>, i64)> = sqlx::query_as(
            "SELECT report_id, received_at FROM moderation.reports WHERE code_digest = $1",
        )
        .bind(digest)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(first) = first {
            return Ok(Written::Existing(received(first)?));
        }
    }
    let content = match report.named {
        Reported::Post(post_id) => {
            let Some(author) = with.posts.lock_post(&mut tx, &post_id).await? else {
                return Err(post_not_found());
            };
            if lock_active(&mut tx, with.standing, reporter.account(), &[author]).await? {
                return Err(post_not_found());
            }
            Content {
                author: Some(author),
                named: Named::Post(post_id),
            }
        }
        Reported::Story(story_id) => {
            let Some(author) = with.stories.lock_live(&mut tx, &story_id).await? else {
                return Err(story_not_found());
            };
            if lock_active(&mut tx, with.standing, reporter.account(), &[author]).await? {
                return Err(story_not_found());
            }
            Content {
                author: Some(author),
                named: Named::Story(story_id),
            }
        }
        Reported::Profile(account) => {
            if lock_active(&mut tx, with.standing, reporter.account(), &[account]).await? {
                return Err(profile_not_found());
            }
            let Some(words) = with.profiles.lock_shown(&mut tx, &account).await? else {
                return Err(profile_not_found());
            };
            Content {
                author: Some(account),
                named: Named::Profile(Some(words)),
            }
        }
        Reported::Comment {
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
            if lock_active(&mut tx, with.standing, reporter.account(), &others).await? {
                return Err(comment_not_visible());
            }
            Content {
                author: Some(comment.writer),
                named: Named::Comment {
                    comment_id,
                    post_id,
                },
            }
        }
    };
    let words = content.words();
    let now = db_now(&mut tx).await?;
    // A no-op update on the conflict returns the open case and locks it.
    let case_id: Vec<u8> = sqlx::query_scalar(
        "INSERT INTO moderation.cases
             (case_id, kind, author, content_id, post_id, state, opened_at,
              handle, display_name, bio)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         ON CONFLICT (kind, content_id) WHERE state = 'open'
         DO UPDATE SET state = moderation.cases.state
         RETURNING case_id",
    )
    .bind(&random_id()?[..])
    .bind(content.named.kind().as_str())
    .bind(content.author.map(|author| *author.as_bytes()))
    .bind(content.content_id().map(|id| id.to_bytes()))
    .bind(content.named.under())
    .bind(CaseState::Open.as_str())
    .bind(now)
    .bind(words.map(|words| &words.handle))
    .bind(words.map(|words| &words.display_name))
    .bind(words.and_then(|words| words.bio.as_ref()))
    .fetch_one(&mut *tx)
    .await?;
    // A removal closes the open case under its row, so a report that waited
    // for one would open a second case for a withheld comment. The others
    // need no second look: the post's id, the story's row or the profile's
    // is locked.
    if let Reported::Comment { comment_id, .. } = report.named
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
             (report_id, case_id, reporter, received_at, category, ground, explanation, name, email,
              code_digest)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         ON CONFLICT DO NOTHING
         RETURNING report_id, received_at",
    )
    .bind(&random_id()?[..])
    .bind(&case_id)
    .bind(account)
    .bind(now)
    .bind(report.category.as_str())
    .bind(report.ground.as_str())
    .bind(&report.explanation)
    .bind(name)
    .bind(email)
    .bind(digest)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = inserted {
        tx.commit().await?;
        return Ok(Written::New(received(row)?));
    }
    // Not committed: a repeat of a code that raced its first report may have
    // opened a case for other content.
    let first: (Vec<u8>, i64) = sqlx::query_as(
        "SELECT report_id, received_at FROM moderation.reports
         WHERE (case_id = $1 AND reporter = $2) OR code_digest = $3",
    )
    .bind(&case_id)
    .bind(account)
    .bind(digest)
    .fetch_one(&mut *tx)
    .await?;
    Ok(Written::Existing(received(first)?))
}

fn post_not_found() -> Failure {
    Failure::refuse(Code::PostNotFound, "No published post has this id.")
}

fn story_not_found() -> Failure {
    Failure::refuse(Code::StoryNotFound, "No live story has this id.")
}

/// The one answer for an account without a profile, a deleted one, one the
/// hub does not know and one whose profile a decision withholds.
fn profile_not_found() -> Failure {
    Failure::refuse(
        Code::ProfileNotFound,
        "No account with this id shows a profile.",
    )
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
    pub(crate) profiles: &'a dyn PublishedProfiles,
    pub(crate) standing: &'a dyn AccountStanding,
}
