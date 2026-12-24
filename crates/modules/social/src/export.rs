//! The social section of the account export, the handler of an account
//! deletion, and the handlers of a post deletion and of the end of a story.

use std::sync::Arc;

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, BlockCheck, Delivery, ExportError,
    ExportFuture, ExportSink, HandlerError, LookupError, Pages, PostDeleted, ProjectDeleted,
    PublishedPosts, PublishedStories, StoryEnded, Subscription, read_as_member,
};
use ws_protocol::{AccountId, ContentId};

use crate::env::Env;
use crate::error::Failure;
use crate::store::{self, ExportedWork, List};
use crate::text;

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(e) => ExportError::Database(e),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::Refused { .. } | Failure::Problem(_) => {
            ExportError::Internal("a read was refused")
        }
    }
}

/// Writes the accounts the account follows, the accounts that follow it,
/// and the accounts it blocks, each list newest first, without deleted
/// accounts, then the posts and stories it likes and the likes of its own. Of an
/// organisation's followers and likes it writes the numbers alone, as its
/// owners read them. The format is in the crate README. Leaves out the likes of
/// a post or story in a project that is not public once the account left it: who
/// is in it, they no longer read.
#[derive(Clone)]
pub(crate) struct SocialExport {
    pub(crate) posts: Arc<dyn PublishedPosts>,
    pub(crate) stories: Arc<dyn PublishedStories>,
    pub(crate) pages: Arc<[Box<dyn Pages>]>,
}

impl SocialExport {
    /// The posts and stories of `works` that stand in a project `account` does
    /// not read.
    async fn closed(
        &self,
        conn: &mut PgConnection,
        account: &AccountId,
        works: &[ExportedWork],
    ) -> Result<Vec<ContentId>, LookupError> {
        let of = |story: bool| -> Vec<ContentId> {
            let ids = works.iter().filter(|(_, is_story)| *is_story == story);
            ids.map(|(id, _)| *id).collect()
        };
        let mut closed = self.posts.closed_to(conn, account, &of(false)).await?;
        let stories = self.stories.for_members(conn, &of(true)).await?;
        let projects: Vec<AccountId> = stories.iter().map(|(_, project)| *project).collect();
        let pages: Vec<&dyn Pages> = self.pages.iter().map(AsRef::as_ref).collect();
        let read = read_as_member(&pages, conn, Some(account), &projects).await?;
        let left = stories
            .iter()
            .filter(|(_, project)| !read.contains(project));
        closed.extend(left.map(|(id, _)| *id));
        Ok(closed)
    }
}

async fn write(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    export: &SocialExport,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let organisation = standing.is_organisation(conn, account).await?;
    for (list, kind) in [
        (List::Following, "following"),
        (List::Followers, "follower"),
        (List::Blocks, "block"),
    ] {
        if organisation && matches!(list, List::Followers) {
            let total = store::follower_count(conn, account).await;
            let data = json!({ "total": total.map_err(export_error)? });
            sink.record("followers", &data).await?;
            continue;
        }
        let mut before = None;
        loop {
            let (accounts, next) = store::export_page(conn, standing, account, list, before)
                .await
                .map_err(export_error)?;
            for (other, page) in &accounts {
                let account = text::hex(other.as_bytes());
                let data = match (list, page) {
                    (List::Following, Some(page)) => json!({ "account": account, "kind": page }),
                    _ => json!({ "account": account }),
                };
                sink.record(kind, &data).await?;
            }
            match next {
                Some(position) => before = Some(position),
                None => break,
            }
        }
    }
    let mut after = None;
    loop {
        let (posts, next) = store::export_likes_given(conn, account, after)
            .await
            .map_err(export_error)?;
        for (id, story) in &posts {
            let id = id.to_text();
            if *story {
                sink.record("story_like", &json!({ "story_id": id }))
                    .await?;
            } else {
                sink.record("post_like", &json!({ "post_id": id })).await?;
            }
        }
        match next {
            Some(post) => after = Some(post),
            None => break,
        }
    }
    if organisation {
        return write_like_totals(conn, export, account, sink).await;
    }
    let mut after = None;
    loop {
        let (likes, next) = store::export_likes_received(conn, standing, account, after)
            .await
            .map_err(export_error)?;
        let works: Vec<ExportedWork> = likes.iter().map(|(work, _)| *work).collect();
        let closed = export.closed(conn, account, &works).await;
        let closed = closed.map_err(|err| export_error(store::lookup_failure(err)))?;
        for ((id, story), liker) in likes.iter().filter(|((id, _), _)| !closed.contains(id)) {
            let (id, liker) = (id.to_text(), text::hex(liker.as_bytes()));
            if *story {
                let data = json!({ "story_id": id, "account": liker });
                sink.record("story_like_received", &data).await?;
            } else {
                let data = json!({ "post_id": id, "account": liker });
                sink.record("like_received", &data).await?;
            }
        }
        match next {
            Some(place) => after = Some(place),
            None => break,
        }
    }
    Ok(())
}

/// How many like each post and story of the organisation `account`.
async fn write_like_totals(
    conn: &mut PgConnection,
    export: &SocialExport,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let mut after = None;
    loop {
        let (totals, next) = store::export_like_totals(conn, account, after)
            .await
            .map_err(export_error)?;
        let works: Vec<ExportedWork> = totals.iter().map(|(work, _)| *work).collect();
        let closed = export.closed(conn, account, &works).await;
        let closed = closed.map_err(|err| export_error(store::lookup_failure(err)))?;
        for ((id, story), total) in totals.iter().filter(|((id, _), _)| !closed.contains(id)) {
            let id = id.to_text();
            if *story {
                let data = json!({ "story_id": id, "total": total });
                sink.record("story_likes_received", &data).await?;
            } else {
                let data = json!({ "post_id": id, "total": total });
                sink.record("likes_received", &data).await?;
            }
        }
        if next.is_none() {
            return Ok(());
        }
        after = next;
    }
}

impl AccountExport for SocialExport {
    fn section(&self) -> &'static str {
        "social"
    }

    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        standing: &'a dyn AccountStanding,
        _blocks: Option<&'a dyn BlockCheck>,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        Box::pin(write(conn, standing, self, account, sink))
    }
}

/// What the dispatcher logs about a failed erasure: the kind of failure,
/// and for a database error only its SQLSTATE. A database error's message
/// and detail can quote a key, such as the account id, which no log may
/// hold.
fn handler_error(failure: Failure) -> HandlerError {
    match failure {
        Failure::Database(err) => ws_core::loggable_database_error(&err).into(),
        Failure::Internal(what) => what.into(),
        Failure::Refused { .. } | Failure::Problem(_) => "a refusal".into(),
    }
}

/// The handler of `identity.account_deleted`: [`store::erase_blocks`] for
/// the blocks, [`store::erase`] for the follows, then
/// [`store::erase_likes`] for the likes the account gave and the likes of
/// its posts.
pub(crate) fn erase_on_deletion(env: Env) -> Subscription {
    Subscription::new(
        "erase_account",
        move |state: AppState, delivery: Delivery<AccountDeleted>| {
            let env = env.clone();
            async move {
                let account = delivery
                    .event
                    .account_id()
                    .ok_or("the deletion event names no account")?;
                store::erase_blocks(state.pool(), &account, &env)
                    .await
                    .map_err(handler_error)?;
                store::erase(state.pool(), &account, &env)
                    .await
                    .map_err(handler_error)?;
                store::erase_likes(state.pool(), &account, &env)
                    .await
                    .map_err(handler_error)
            }
        },
    )
}

/// The handler of `projects.deleted`: removes the follows of the project, and
/// the blocks that name its id, which anyone may set. The projects module
/// publishes the event in the transaction that deletes the project, and no
/// follow of it is added after that.
pub(crate) fn erase_on_project_end(env: Env) -> Subscription {
    Subscription::new(
        "erase_project",
        move |state: AppState, delivery: Delivery<ProjectDeleted>| {
            let env = env.clone();
            async move {
                let project = delivery.event.page();
                let project = project.ok_or("the event names no project")?;
                store::erase_blocks(state.pool(), &project, &env)
                    .await
                    .map_err(handler_error)?;
                store::erase(state.pool(), &project, &env)
                    .await
                    .map_err(handler_error)
            }
        },
    )
}

/// The handler of `posts.post_deleted`: [`store::remove_post_likes`]. The
/// posts module publishes the event in the transaction that deletes the
/// post, and no like of the post can be added after that, so every like
/// the handler leaves out is one it removed before.
pub(crate) fn remove_likes_on_post_deletion(env: Env) -> Subscription {
    Subscription::new(
        "remove_post_likes",
        move |state: AppState, delivery: Delivery<PostDeleted>| {
            let env = env.clone();
            async move {
                let post = delivery
                    .event
                    .post()
                    .ok_or("the post deletion event names no post")?;
                store::remove_post_likes(state.pool(), &post, &env)
                    .await
                    .map_err(handler_error)
            }
        },
    )
}

/// The handler of `stories.story_ended`: [`store::remove_post_likes`] for the
/// story, as for a deleted post.
pub(crate) fn remove_likes_on_story_end(env: Env) -> Subscription {
    Subscription::new(
        "remove_story_likes",
        move |state: AppState, delivery: Delivery<StoryEnded>| {
            let env = env.clone();
            async move {
                let story = delivery.event.story();
                let story = story.ok_or("the event names no story")?;
                store::remove_post_likes(state.pool(), &story, &env)
                    .await
                    .map_err(handler_error)
            }
        },
    )
}
