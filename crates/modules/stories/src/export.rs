//! The stories section of the account export, and the handler of an
//! account deletion and that of a project.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountBlocked, AccountDeleted, AccountExport, AccountStanding, AppState, BlockCheck, Delivery,
    ExportError, ExportFuture, ExportSink, ProjectDeleted, Subscription,
};
use ws_protocol::story::SignedStory;
use ws_protocol::{AccountId, ContentId};

use crate::error::{Failure, loggable};
use crate::store;

/// Writes every row the module holds for the account, oldest first: each
/// story that is not deleted, live or ended but not yet removed, and each
/// deleted story id; then what it published for organisations, and which
/// stories mention it. The format is
/// in the crate README.
pub(crate) struct StoriesExport;

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(err) => ExportError::Database(err),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::SignInRequired
        | Failure::Refused { .. }
        | Failure::Problem(_)
        | Failure::RateLimited(_)
        | Failure::HubKeyUnusable(_)
        | Failure::Busy => ExportError::Internal("a read of the export failed otherwise"),
    }
}

/// What the stored story in `envelope` says in words.
fn words(envelope: &[u8]) -> Result<Vec<String>, ExportError> {
    let story = SignedStory::from_bytes(envelope).and_then(|story| story.read_stored());
    let story = story.map_err(|_| ExportError::Internal("a stored story does not parse"))?;
    Ok(story.said())
}

async fn write(
    conn: &mut PgConnection,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let mut after = (-1, Vec::new());
    loop {
        let page = store::export_page(conn, account, after.clone())
            .await
            .map_err(export_error)?;
        let ids = page.iter().map(|(id, ..)| store::content_id_from_db(id));
        let ids: Vec<ContentId> = ids.collect::<Result<_, _>>().map_err(export_error)?;
        let views = store::views::of(conn, account, &ids, None)
            .await
            .map_err(export_error)?;
        for (story_id, row) in ids.iter().zip(&page) {
            let (_, published_at, envelope, record, published_by, ..) = row;
            let (.., project, for_members, taken_off, mention, marked_as_ad, paid_by, kept_by) =
                row;
            if let Some(case_id) = kept_by {
                let case_id = store::case_from_db(case_id).map_err(export_error)?;
                if !sink.told(conn, case_id).await? {
                    continue;
                }
            }
            let id = story_id.to_text();
            let (kind, mut data) = match (envelope, record) {
                (Some(envelope), Some(record)) => (
                    "story",
                    json!({
                        "story_id": id,
                        "published_at": published_at,
                        "words": words(envelope)?,
                        "envelope": URL_SAFE_NO_PAD.encode(envelope),
                        "record": URL_SAFE_NO_PAD.encode(record),
                        "project": project.as_deref().map(crate::routes::hex),
                        "for_members": for_members,
                        "taken_off": taken_off,
                        "marked_as_ad": marked_as_ad,
                        "mention": mention.as_ref().map(|opening| URL_SAFE_NO_PAD.encode(opening)),
                    }),
                ),
                _ => (
                    "deleted_story",
                    json!({"story_id": id, "published_at": published_at}),
                ),
            };
            for (name, account) in [("published_by", published_by), ("paid_by", paid_by)] {
                if let (Some(account), Some(fields)) = (account, data.as_object_mut()) {
                    fields.insert(name.to_owned(), crate::routes::hex(account).into());
                }
            }
            if let Some((_, views)) = views.iter().find(|(id, _)| id == story_id)
                && let Some(data) = data.as_object_mut()
            {
                data.insert("views".to_owned(), json!(views));
            }
            sink.record(kind, &data).await?;
        }
        match page.last() {
            Some((id, at, ..)) if i64::try_from(page.len()) == Ok(store::BATCH) => {
                after = (*at, id.clone());
            }
            _ => break,
        }
    }
    let mut after = (-1, Vec::new());
    loop {
        let page = store::voice_page(conn, account, after.clone())
            .await
            .map_err(export_error)?;
        for (story_id, published_at, organisation) in &page {
            let id = ContentId::from_bytes(story_id)
                .map_err(|_| ExportError::Internal("a story id that does not parse"))?;
            let data = json!({
                "story_id": id.to_text(),
                "organisation": crate::routes::hex(organisation),
                "published_at": published_at,
            });
            sink.record("voice_story", &data).await?;
        }
        match page.last() {
            Some((id, at, _)) if i64::try_from(page.len()) == Ok(store::BATCH) => {
                after = (*at, id.clone());
            }
            _ => break,
        }
    }
    let mut after = (-1, Vec::new());
    loop {
        let page = store::mention_page(conn, account, after.clone())
            .await
            .map_err(export_error)?;
        for (story_id, published_at) in &page {
            let id = ContentId::from_bytes(story_id)
                .map_err(|_| ExportError::Internal("a story id that does not parse"))?;
            let data = json!({ "story_id": id.to_text(), "published_at": published_at });
            sink.record("story_mention", &data).await?;
        }
        match page.last() {
            Some((id, at)) if i64::try_from(page.len()) == Ok(store::BATCH) => {
                after = (*at, id.clone());
            }
            _ => return Ok(()),
        }
    }
}

impl AccountExport for StoriesExport {
    fn section(&self) -> &'static str {
        "stories"
    }

    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        _standing: &'a dyn AccountStanding,
        _blocks: Option<&'a dyn BlockCheck>,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        Box::pin(write(conn, account, sink))
    }
}

/// The handler of `identity.account_deleted`: removes every row of the
/// account and every mention of it.
pub(crate) fn erase_on_deletion() -> Subscription {
    Subscription::new(
        "erase_account",
        |state: AppState, delivery: Delivery<AccountDeleted>| async move {
            let account = delivery
                .event
                .account_id()
                .ok_or("the deletion event names no account")?;
            store::erase(state.pool(), &account)
                .await
                .map_err(|failure| loggable(&failure).into())
        },
    )
}

/// The handler of `projects.deleted`: [`store::end_with_project`].
pub(crate) fn end_with_project() -> Subscription {
    Subscription::new(
        "end_with_project",
        |state: AppState, delivery: Delivery<ProjectDeleted>| async move {
            let project = delivery.event.page().ok_or("the event names no project")?;
            store::end_with_project(state.pool(), project.as_bytes())
                .await
                .map_err(|failure| loggable(&failure).into())
        },
    )
}

/// The handler of `social.blocked`: [`store::end_mentions_between`]. A block
/// that was lifted since began all the same.
pub(crate) fn end_mentions_on_block() -> Subscription {
    Subscription::new(
        "end_mentions",
        |state: AppState, delivery: Delivery<AccountBlocked>| async move {
            let both = delivery.event.both();
            let (a, b) = both.ok_or("the block event names no two accounts")?;
            store::end_mentions_between(state.pool(), &a, &b)
                .await
                .map_err(|failure| loggable(&failure).into())
        },
    )
}
