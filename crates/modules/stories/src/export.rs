//! The stories section of the account export, and the handler of an
//! account deletion and that of a project.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, BlockCheck, Delivery, ExportError,
    ExportFuture, ExportSink, ProjectDeleted, Subscription,
};
use ws_protocol::{AccountId, ContentId};

use crate::error::{Failure, loggable};
use crate::store;

/// Writes every row the module holds for the account, oldest first: each
/// story that is not deleted, live or ended but not yet removed, and each
/// deleted story id; then what it published for organisations. The format is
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
            let (_, published_at, envelope, record, published_by, project, for_members, taken_off) =
                row;
            let id = story_id.to_text();
            let (kind, mut data) = match (envelope, record) {
                (Some(envelope), Some(record)) => (
                    "story",
                    json!({
                        "story_id": id,
                        "published_at": published_at,
                        "envelope": URL_SAFE_NO_PAD.encode(envelope),
                        "record": URL_SAFE_NO_PAD.encode(record),
                        "project": project.as_deref().map(crate::routes::hex),
                        "for_members": for_members,
                        "taken_off": taken_off,
                    }),
                ),
                _ => (
                    "deleted_story",
                    json!({"story_id": id, "published_at": published_at}),
                ),
            };
            if let (Some(member), Some(fields)) = (published_by, data.as_object_mut()) {
                fields.insert("published_by".to_owned(), crate::routes::hex(member).into());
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
/// account.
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
