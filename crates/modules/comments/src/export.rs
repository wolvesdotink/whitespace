//! The comments section of the account export, and the handlers of an
//! account deletion, a post deletion and a block.

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountBlocked, AccountDeleted, AccountExport, AccountStanding, AppState, BlockCheck, Delivery,
    ExportError, ExportFuture, ExportSink, HandlerError, PostDeleted, Subscription,
};
use ws_protocol::AccountId;
use ws_protocol::comment::SignedComment;

use crate::error::Failure;
use crate::store::{self, Exported};
use crate::text;

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(e) => ExportError::Database(e),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::SignInRequired
        | Failure::Refused { .. }
        | Failure::Problem(_)
        | Failure::HubKeyUnusable(_)
        | Failure::Busy => ExportError::Internal("a read of the export was refused"),
    }
}

/// Writes every comment of the account, oldest first, in every state: a
/// `comment` record with the envelope, the state, the reason, the times
/// and the state of an appeal, and a `deleted_comment` record with what the row of one the
/// writer deleted or replaced keeps about it: its id, its post and its
/// receipt time, also while a case needs the rest. Then a `comment_limit`
/// record for each of its posts that does not take everyone's comments. The row also keeps the post's account, which describes
/// the post, not the comment, and which an export names only as the other
/// end of a follow or a like. The format is in the crate README.
pub(crate) struct CommentsExport;

async fn write(
    conn: &mut PgConnection,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let mut after = None;
    loop {
        let (comments, next) = store::export_page(conn, account, after)
            .await
            .map_err(export_error)?;
        for comment in &comments {
            match comment {
                Exported::Kept(own) => {
                    let before = match own.state {
                        store::State::Withheld => {
                            store::before_withheld(conn, &own.comment_id).await
                        }
                        _ => Ok(None),
                    };
                    let mut own = own.clone();
                    // In the state it had while its writer may not know more.
                    if let Some(before) = before.map_err(export_error)?
                        && !sink.told(conn, before.case_id).await?
                    {
                        own = before.of(own);
                    }
                    let comment =
                        SignedComment::from_bytes(&own.envelope).and_then(|c| c.read_stored());
                    let comment = comment
                        .map_err(|_| ExportError::Internal("a stored comment does not parse"))?;
                    let mut data = json!({
                        "comment_id": own.comment_id.to_text(),
                        "post_id": own.post_id.to_text(),
                        "state": own.state.as_str(),
                        "reason": own.reason.map(|reason| reason.code()),
                        "received_at": own.received_at.as_secs(),
                        "published_at": own.published_at.map(|at| at.as_secs()),
                        "replaces": own.replaces.map(|id| id.to_text()),
                        "words": [comment.text()],
                        "comment": text::base64(&own.envelope),
                        "record": own.record.as_deref().map(text::base64),
                    });
                    // Absent without an open or a rejected appeal, as in
                    // the writer's view.
                    if let (Some(appeal), Some(fields)) = (&own.appeal, data.as_object_mut()) {
                        fields.insert("appeal".to_owned(), appeal.as_str().into());
                    }
                    sink.record("comment", &data).await?;
                }
                Exported::Deleted {
                    comment_id,
                    post_id,
                    received_at,
                } => {
                    let data = json!({
                        "comment_id": comment_id.to_text(),
                        "post_id": post_id.to_text(),
                        "received_at": received_at.as_secs(),
                    });
                    sink.record("deleted_comment", &data).await?;
                }
            }
        }
        match next {
            Some(place) => after = Some(place),
            None => break,
        }
    }
    let mut after = Vec::new();
    loop {
        let limits = store::limits_page(conn, account, &after)
            .await
            .map_err(export_error)?;
        for (post_id, followers) in &limits {
            let from = if *followers { "followers" } else { "nobody" };
            let data = json!({"post_id": post_id.to_text(), "comments_from": from});
            sink.record("comment_limit", &data).await?;
        }
        match limits.last() {
            Some((post_id, _)) => after = post_id.to_bytes().to_vec(),
            None => return Ok(()),
        }
    }
}

impl AccountExport for CommentsExport {
    fn section(&self) -> &'static str {
        "comments"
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
/// and detail can quote a key, such as an account id, which no log may
/// hold.
pub(crate) fn handler_error(failure: Failure) -> HandlerError {
    match failure {
        Failure::Database(err) => ws_core::loggable_database_error(&err).into(),
        Failure::Internal(what) => what.into(),
        Failure::SignInRequired
        | Failure::Refused { .. }
        | Failure::Problem(_)
        | Failure::HubKeyUnusable(_)
        | Failure::Busy => "a refusal".into(),
    }
}

/// The handler of `identity.account_deleted`: [`store::erase`] for the
/// account's comments in every state and the comments on its posts.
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

/// The handler of `social.blocked`: [`store::hide_blocked`].
pub(crate) fn hide_on_block() -> Subscription {
    Subscription::new(
        "hide_blocked_comments",
        |state: AppState, delivery: Delivery<AccountBlocked>| async move {
            let (blocker, blocked) = delivery
                .event
                .both()
                .ok_or("the block event names no two accounts")?;
            let standing = state.account_standing();
            let standing = standing.ok_or("the app has no account standing")?;
            let blocks = state.block_check().ok_or("the app has no block check")?;
            store::hide_blocked(state.pool(), standing, blocks, &blocker, &blocked)
                .await
                .map_err(handler_error)
        },
    )
}

/// The handler of `posts.post_deleted`: [`store::remove_post`]. The posts
/// module publishes the event in the transaction that deletes the post,
/// and no comment of the post can be sent or published after that, so
/// every comment the handler leaves out is one it removed before.
pub(crate) fn remove_on_post_deletion() -> Subscription {
    Subscription::new(
        "remove_post_comments",
        |state: AppState, delivery: Delivery<PostDeleted>| async move {
            let post = delivery
                .event
                .post()
                .ok_or("the post deletion event names no post")?;
            let cases = state.content_cases();
            let cases = cases.ok_or("the app cannot tell which comments a case needs")?;
            store::remove_post(state.pool(), cases, &post)
                .await
                .map_err(handler_error)
        },
    )
}
