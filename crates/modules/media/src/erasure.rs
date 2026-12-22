//! The handlers of an account deletion and of a moderator's removal that
//! delists the media of a post or a story.

use ws_core::{
    AccountDeleted, AppState, Delivery, HandlerError, PostRemoved, StoryRemoved, Subscription,
};

use crate::error::Failure;
use crate::store;

/// What the dispatcher logs about a failed erasure: the kind of failure,
/// and for a database error only its SQLSTATE. A database error's message
/// and detail can quote a key, such as the account id, which no log may
/// hold.
fn handler_error(failure: Failure) -> HandlerError {
    match failure {
        Failure::Database(err) => ws_core::loggable_database_error(&err).into(),
        Failure::Internal(what) => what.into(),
        // The provider's own errors name no account: a database error of
        // the provider arrives as `Failure::Database` above.
        Failure::Storage(what) => what.into(),
        Failure::Refused { .. } => "a refusal".into(),
    }
}

/// The handler of `identity.account_deleted`: [`store::erase`]. It reads
/// no system time: the ending at the hosted provider acts on the
/// provider clock as the provider process stored it.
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

/// The handler of `moderation.post_removed`: for a decision with
/// `delist_media`, lists the media of an event of a decision recorded
/// before decisions listed it, from the manifest the post still names,
/// which for any other event adds nothing; then [`store::tell_provider`].
/// A removal without it changes nothing.
pub(crate) fn delist_on_removal() -> Subscription {
    Subscription::new(
        "delist_removed_media",
        |state: AppState, delivery: Delivery<PostRemoved>| async move {
            if !delivery.event.delist_media {
                return Ok(());
            }
            let post = delivery
                .event
                .post()
                .ok_or("the removal event names no post")?;
            let users = state
                .manifest_users()
                .ok_or("the handler state has no manifest users")?;
            let listed = async {
                let mut tx = state.pool().begin().await?;
                store::list_media(&mut tx, users, &post).await?;
                tx.commit().await?;
                store::tell_provider(state.pool()).await
            };
            listed.await.map_err(handler_error)
        },
    )
}

/// The handler of `moderation.story_removed`: for a decision with
/// `delist_media`, [`store::tell_provider`].
pub(crate) fn delist_on_story_removal() -> Subscription {
    Subscription::new(
        "delist_removed_story_media",
        |state: AppState, delivery: Delivery<StoryRemoved>| async move {
            if !delivery.event.delist_media {
                return Ok(());
            }
            store::tell_provider(state.pool())
                .await
                .map_err(handler_error)
        },
    )
}
