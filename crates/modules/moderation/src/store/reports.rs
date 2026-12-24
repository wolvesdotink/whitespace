//! Reports of posts, comments, stories, profiles, pages, requests to work
//! together and messages.

use sqlx::{PgConnection, Postgres, Transaction};
use ws_core::{
    AccountStanding, CollaborationRequests, Conversations, HeldPicture, MessageAttachments,
    MessageChecker, PagePictures, Pages, PublishedComments, PublishedPosts, PublishedProfiles,
    PublishedStories, read_as_member,
};
use ws_protocol::{AccountId, ContentId};

use super::unfounded::refuse_set_aside;
use super::{
    CaseMessage, Content, Named, PageOf, PageSources, Person, Received, ShownMessages, Written,
    db_now, lock_active, messages, open_case, random_id, received,
};
use crate::error::{Code, Failure};
use crate::{Category, Ground, StartedBy};

/// What a report names. It names a profile by its account and an organisation
/// by its id: the hub reads the words the report is about.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// The public page of an organisation.
    Page(PageOf, [u8; 16]),
    /// What the other side than the reporter wrote in a request to work
    /// together.
    Request([u8; 16]),
    /// Messages of a conversation.
    Messages(ShownMessages),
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
/// live, a profile that a decision withholds, an organisation without a
/// public page and messages of a conversation the reporter is not in. A code stands for one
/// report for good: a repeat finds it whatever became of its content. See
/// [`refuse_set_aside`] for an account whose reports are set aside.
pub(crate) async fn report(
    mut tx: Transaction<'static, Postgres>,
    with: Reporting<'_>,
    reporter: &Person,
    report: &Report,
) -> Result<Written<Received>, Failure> {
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
    let (content, sent_at, messages) =
        shown(&mut tx, &with, reporter.account(), &report.named).await?;
    let now = db_now(&mut tx).await?;
    let by = StartedBy::Report;
    let case_id = open_case(&mut tx, random_id()?, &content, by, None, sent_at).await?;
    messages::keep(&mut tx, case_id, &messages).await?;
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
    .bind(&case_id[..])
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
        // Asked of a new report alone: a repeat finds what the hub took before.
        refuse_set_aside(&mut tx, reporter.account(), report.category).await?;
        tx.commit().await?;
        return Ok(Written::New(received(row)?));
    }
    // Not committed: a repeat of a code that raced its first report may have
    // opened a case for other content.
    let first: (Vec<u8>, i64) = sqlx::query_as(
        "SELECT report_id, received_at FROM moderation.reports
         WHERE (case_id = $1 AND reporter = $2) OR code_digest = $3",
    )
    .bind(&case_id[..])
    .bind(account)
    .bind(digest)
    .fetch_one(&mut *tx)
    .await?;
    Ok(Written::Existing(received(first)?))
}

/// The content `named` names as people are shown it, and when its author sent
/// it, with its row and its author's standing locked, or the refusal of
/// content that nobody is shown. With them the messages that a report hands
/// over, none for other content. Refuses a deleted `reporter`.
pub(super) async fn shown(
    tx: &mut Transaction<'static, Postgres>,
    with: &Reporting<'_>,
    reporter: Option<&AccountId>,
    named: &Reported,
) -> Result<(Content, Option<i64>, Vec<CaseMessage>), Failure> {
    let mut picture_at = None;
    let content = match *named {
        Reported::Post(post_id) => {
            let Some(author) = with.posts.lock_post(tx, &post_id, reporter).await? else {
                return Err(post_not_found());
            };
            if lock_active(tx, with.standing, reporter, &[author]).await? {
                return Err(post_not_found());
            }
            Content {
                author: Some(author),
                named: Named::Post(post_id),
                picture: None,
            }
        }
        Reported::Story(story_id) => {
            let Some(story) = with.stories.lock_live(tx, &story_id).await? else {
                return Err(story_not_found());
            };
            let author = story.author;
            if lock_active(tx, with.standing, reporter, &[author]).await?
                || !reads(with, tx, reporter, story.project).await?
            {
                return Err(story_not_found());
            }
            Content {
                author: Some(author),
                named: Named::Story(story_id),
                picture: None,
            }
        }
        Reported::Profile(account) => {
            if lock_active(tx, with.standing, reporter, &[account]).await? {
                return Err(profile_not_found());
            }
            let Some(words) = with.profiles.lock_shown(tx, &account).await? else {
                return Err(profile_not_found());
            };
            let picture = shown_picture(with, tx, &account).await?;
            picture_at = picture.as_ref().map(|held| held.set_at);
            Content {
                author: Some(account),
                named: Named::Profile(Some(words)),
                picture: picture.map(|held| held.picture),
            }
        }
        Reported::Page(of, id) => {
            lock_active(tx, with.standing, reporter, &[]).await?;
            let words = with.pages.of(of).lock_shown(tx, &id).await?;
            let Some(words) = words else {
                return Err(page_not_found(of));
            };
            let picture = shown_picture(with, tx, &AccountId::from_bytes(id)).await?;
            Content {
                author: None,
                named: Named::Page { of, id, words },
                picture: picture.map(|held| held.picture),
            }
        }
        Reported::Request(id) => {
            // Only a side reads it, so nobody without an account reports it.
            let reporter = reporter.ok_or_else(request_not_found)?;
            // Whose words they are never changes, so it is read before the
            // locks, and the words under them.
            let read = with.requests.reported_request(tx, &id, reporter, false);
            let author = read.await?.ok_or_else(request_not_found)?.author;
            lock_active(tx, with.standing, Some(reporter), &[author]).await?;
            // The other side goes on reading what a closed account wrote.
            if !with.standing.deleted(tx, &[author]).await?.is_empty() {
                return Err(request_not_found());
            }
            let read = with.requests.reported_request(tx, &id, reporter, true);
            let reported = read.await?.ok_or_else(request_not_found)?;
            let content = Content {
                author: Some(author),
                named: Named::Request {
                    id,
                    words: Some(reported.words),
                },
                picture: None,
            };
            return Ok((content, Some(reported.written_at), Vec::new()));
        }
        Reported::Messages(ref shown) => {
            let Some(reporter) = reporter.filter(|by| **by != shown.sender) else {
                return Err(Failure::invalid(
                    "/account",
                    "A report is about messages of another account.",
                ));
            };
            let (Some(conversations), Some(checker)) = (with.conversations, with.checker) else {
                return Err(Failure::Internal("the app has no conversations"));
            };
            let hidden = lock_active(tx, with.standing, Some(reporter), &[shown.sender]).await?;
            let member = conversations.is_member(tx, &shown.group_id, reporter);
            if hidden || !member.await? {
                return Err(conversation_not_found());
            }
            // Only now: whoever got a message from a member would learn here
            // whether it is genuine.
            let (content_id, mut proven) = shown.prove(checker)?;
            messages::leave_foreign_photos(tx, with.attachments, &shown.sender, &mut proven)
                .await?;
            let content = Content {
                author: Some(shown.sender),
                named: Named::Messages(content_id),
                picture: None,
            };
            let sent_at = proven.last().map(|last| last.received_at);
            return Ok((content, sent_at, proven));
        }
        Reported::Comment {
            comment_id,
            post_id,
        } => {
            // What a comment names never changes, so it is read before the
            // locks; whether others still see it, again under them.
            let comment = with
                .comments
                .published_comment(tx, &comment_id, false)
                .await?
                .filter(|comment| comment.post_id == post_id)
                .ok_or_else(comment_not_visible)?;
            let post_author = with
                .posts
                .lock_post(tx, &post_id, reporter)
                .await?
                .ok_or_else(comment_not_visible)?;
            let others = [comment.writer, post_author];
            if lock_active(tx, with.standing, reporter, &others).await? {
                return Err(comment_not_visible());
            }
            // Under its row's lock, for which a removal and a deletion wait.
            let project = with
                .comments
                .published_comment(tx, &comment_id, true)
                .await?
                .ok_or_else(comment_not_visible)?
                .project;
            if !reads(with, tx, reporter, project).await? {
                return Err(comment_not_visible());
            }
            Content {
                author: Some(comment.writer),
                named: Named::Comment {
                    comment_id,
                    post_id,
                },
                picture: None,
            }
        }
    };
    let sent_at = match (&content.named, &content.author) {
        (Named::Post(id), _) => with.posts.sent_at(tx, id).await?,
        (Named::Comment { comment_id, .. }, _) => with.comments.sent_at(tx, comment_id).await?,
        (Named::Story(id), _) => with.stories.sent_at(tx, id).await?,
        // One time for all of a profile, its picture included.
        (Named::Profile(_), Some(account)) => {
            with.profiles.sent_at(tx, account).await?.max(picture_at)
        }
        (Named::Profile(_), None)
        | (Named::Page { .. } | Named::Request { .. } | Named::Messages(_), _) => None,
    };
    Ok((content, sent_at, Vec::new()))
}

/// The picture `page` shows, which stays its picture until the commit.
async fn shown_picture(
    with: &Reporting<'_>,
    conn: &mut PgConnection,
    page: &AccountId,
) -> Result<Option<HeldPicture>, Failure> {
    Ok(match with.pictures {
        Some(pictures) => pictures.lock_shown(conn, page).await?,
        None => None,
    })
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

/// The one answer for an organisation or a project that does not exist and
/// one without a public page.
fn page_not_found(of: PageOf) -> Failure {
    match of {
        PageOf::Organisation => Failure::refuse(
            Code::OrganisationNotFound,
            "No organisation with this id has a public page.",
        ),
        PageOf::Project => Failure::refuse(
            Code::ProjectNotFound,
            "No project with this id has a public page.",
        ),
    }
}

/// Whether `reporter` reads what is for the members of `project` alone, or for
/// everyone without one.
async fn reads(
    with: &Reporting<'_>,
    conn: &mut PgConnection,
    reporter: Option<&AccountId>,
    project: Option<AccountId>,
) -> Result<bool, Failure> {
    let projects: Vec<AccountId> = project.into_iter().collect();
    let read = read_as_member(&with.read, conn, reporter, &projects).await?;
    Ok(read.len() == projects.len())
}

/// The one answer for a request that does not exist, one the reporter is no
/// side of, one in which the other side wrote nothing and one a decision
/// withholds.
fn request_not_found() -> Failure {
    Failure::refuse(
        Code::RequestNotFound,
        "The other side of no request with this id wrote anything that you can report.",
    )
}

/// The one answer for a conversation that the reporter is not in, one that
/// the hub does not know, and one with an account that is gone.
fn conversation_not_found() -> Failure {
    Failure::refuse(
        Code::ConversationNotFound,
        "The reporter has no conversation with this id and this account.",
    )
}

fn comment_not_visible() -> Failure {
    Failure::refuse(
        Code::CommentNotFound,
        "No comment that others can see has this id under this post.",
    )
}

/// The other modules' records a report reads.
pub(crate) struct Reporting<'a> {
    pub(crate) posts: &'a dyn PublishedPosts,
    pub(crate) comments: &'a dyn PublishedComments,
    pub(crate) stories: &'a dyn PublishedStories,
    pub(crate) profiles: &'a dyn PublishedProfiles,
    pub(crate) pages: PageSources<'a>,
    /// `None` in an app whose pages have no pictures.
    pub(crate) pictures: Option<&'a dyn PagePictures>,
    /// Who reads what is for the members of a project.
    pub(crate) read: Vec<&'a dyn Pages>,
    pub(crate) requests: &'a dyn CollaborationRequests,
    pub(crate) standing: &'a dyn AccountStanding,
    pub(crate) conversations: Option<&'a dyn Conversations>,
    pub(crate) checker: Option<&'a dyn MessageChecker>,
    pub(crate) attachments: Option<&'a dyn MessageAttachments>,
}
