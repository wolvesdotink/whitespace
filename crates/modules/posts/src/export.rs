//! The posts section of the account export, and the handler of an account
//! deletion.

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, AreaView, BlockCheck, Delivery,
    Event, ExportError, ExportFuture, ExportSink, HandlerError, PostRemoved, ProjectDeleted,
    Subscription,
};
use ws_protocol::post::SignedPost;
use ws_protocol::{AccountId, ContentId};

use crate::error::Failure;
use crate::store::{self, ExportRow};
use crate::text;

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(e) => ExportError::Database(e),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::SignInRequired
        | Failure::Problem(_)
        | Failure::RateLimited(_)
        | Failure::Refused { .. } => ExportError::Internal("a read was refused"),
        // The export's reads sign nothing and have no work limit.
        Failure::HubKeyUnusable(_) | Failure::Busy => {
            ExportError::Internal("a read of the export found the directory unavailable")
        }
    }
}

/// Writes every post of the account, then every deleted post id of it, then
/// what the account published in the voice of an organisation, each oldest first,
/// and whether it keeps all its posts out of collections. The format is in the
/// crate README.
pub(crate) struct PostsExport;

fn record(row: &ExportRow) -> Result<(&'static str, serde_json::Value), ExportError> {
    let mut data = json!({
        "post_id": row.post_id.to_text(),
        "seq": row.seq,
        "received_at": row.received_at,
        "published_at": row.published_at,
    });
    if let Some(request) = &row.request {
        data["request"] = json!({
            "key_id": text::hex(&request.key_id),
            "signature": text::base64(&request.signature),
            "method": request.method,
            "path": request.path,
            "query": request.query,
            "body_hash": text::hex(&request.body_hash),
        });
        if let Some(body) = &request.body {
            data["request"]["body"] = json!(text::base64(body));
        }
    }
    if let Some(member) = &row.published_by {
        data["published_by"] = json!(text::hex(member));
    }
    if let Some(places) = &row.places {
        data["places"] = serde_json::from_str(places)
            .map_err(|_| ExportError::Internal("stored places that do not parse"))?;
    }
    if let Some(topic) = row.topic {
        data["topic"] = json!(topic);
    }
    if let Some(area) = row.area {
        data["area"] = json!(AreaView::from(area));
    }
    if row.marked_as_ad {
        data["marked_as_ad"] = json!(true);
    }
    if row.kept_out {
        data["not_in_collections"] = json!(true);
    }
    if let Some(payer) = &row.paid_by {
        data["paid_by"] = json!(text::hex(payer));
    }
    Ok(match &row.published {
        Some(published) => {
            let post = SignedPost::from_bytes(&published.envelope).and_then(|p| p.read_stored());
            let post = post.map_err(|_| ExportError::Internal("a stored post does not parse"))?;
            data["words"] = json!(post.said());
            data["envelope"] = json!(text::base64(&published.envelope));
            data["signer_key_id"] = json!(text::hex(&published.signer_key_id));
            data["record"] = json!(text::base64(&published.record));
            data["media_key_id"] = json!(text::hex(&published.media_key_id));
            ("post", data)
        }
        None => ("deleted_post", data),
    })
}

async fn write(
    conn: &mut PgConnection,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    for deleted in [false, true] {
        let mut after = 0;
        loop {
            let page = store::export_page(conn, account, deleted, after)
                .await
                .map_err(export_error)?;
            let ids: Vec<ContentId> = page.iter().map(|row| row.post_id).collect();
            let views = store::views::of(conn, account, &ids, true)
                .await
                .map_err(export_error)?;
            let collections = store::collections::of(conn, &ids)
                .await
                .map_err(export_error)?;
            for row in &page {
                let (kind, mut data) = record(row)?;
                if let Some((_, views)) = views.iter().find(|(id, _)| *id == row.post_id) {
                    data["views"] = json!(views);
                }
                let of_post = collections.iter().filter(|(post, _)| *post == row.post_id);
                let of_post: Vec<_> = of_post
                    .map(|(_, collection)| {
                        json!({
                            "title": collection.face.title,
                            "started_at": collection.started_at,
                            "ends_at": collection.face.ends_at,
                        })
                    })
                    .collect();
                if !of_post.is_empty() {
                    data["collections"] = json!(of_post);
                }
                sink.record(kind, &data).await?;
            }
            match page.last() {
                Some(last) if page.len() == store::export_page_len() => after = last.seq,
                _ => break,
            }
        }
    }
    let mut after = 0;
    loop {
        let page = store::voice_page(conn, account, after)
            .await
            .map_err(export_error)?;
        for post in &page {
            let data = json!({
                "post_id": post.post_id.to_text(),
                "organisation": text::hex(post.organisation.as_bytes()),
                "published_at": post.published_at,
            });
            sink.record("voice_post", &data).await?;
        }
        match page.last() {
            Some(last) if page.len() == store::export_page_len() => after = last.seq,
            _ => break,
        }
    }
    let kept_out = store::collections::keeps_all_out(conn, account);
    if kept_out.await.map_err(export_error)? {
        let data = json!({"all_posts": true});
        sink.record("not_in_collections", &data).await?;
    }
    Ok(())
}

impl AccountExport for PostsExport {
    fn section(&self) -> &'static str {
        "posts"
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

/// What the dispatcher logs about a failed erasure: the kind of failure,
/// and for a database error only its SQLSTATE. A database error's message
/// and detail can quote a key, such as the account id, which no log may
/// hold.
pub(crate) fn handler_error(failure: Failure) -> HandlerError {
    match failure {
        Failure::Database(err) => ws_core::loggable_database_error(&err).into(),
        Failure::Internal(what) => what.into(),
        Failure::SignInRequired
        | Failure::Problem(_)
        | Failure::RateLimited(_)
        | Failure::Refused { .. } => "a refusal".into(),
        Failure::HubKeyUnusable(_) => "a hub key unusable".into(),
        Failure::Busy => "busy".into(),
    }
}

/// The handler of `identity.account_deleted`: [`store::erase`].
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
                .map_err(handler_error)
        },
    )
}

/// The handler of `projects.deleted`: [`store::leave_project`].
pub(crate) fn leave_deleted_project() -> Subscription {
    Subscription::new(
        "leave_deleted_project",
        |state: AppState, delivery: Delivery<ProjectDeleted>| async move {
            let project = delivery.event.page().ok_or("the event names no project")?;
            store::leave_project(state.pool(), &project, delivery.event.was_public)
                .await
                .map_err(handler_error)
        },
    )
}

/// The handler of `moderation.post_removed`: [`store::withhold`]. The
/// decision withholds the post in its own transaction; this handler is
/// for the events of decisions that a hub of an earlier version recorded
/// without it, and changes nothing for the others. It tells the media module
/// that the post's manifest is needed by moderators alone.
pub(crate) fn withhold_on_removal() -> Subscription {
    Subscription::new(
        "withhold_removed_post",
        |state: AppState, delivery: Delivery<PostRemoved>| async move {
            let event = &delivery.event;
            let post = event.post().ok_or("the removal event names no post")?;
            let case = event.case().ok_or("the removal event names no case")?;
            let withhold = async {
                let mut tx = store::begin(state.pool()).await?;
                store::withhold(&mut tx, &post, case).await?;
                if let Some(account) = event.accounts().first() {
                    let manifest = store::post_manifest(&mut tx, &post).await?;
                    store::release_manifest(&mut tx, account, manifest).await?;
                }
                tx.commit().await?;
                Ok::<_, Failure>(())
            };
            withhold.await.map_err(handler_error)
        },
    )
}
