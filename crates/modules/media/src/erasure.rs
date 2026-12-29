//! The handlers of an account deletion, of a way back by mail, of a project's, of a moderator's
//! removal that delists the media of a post or a story, of a warning that
//! delists the photos of messages, and of a deletion that gives up a manifest.

use ws_core::{
    AccountDeleted, AccountRecovered, AppState, Delivery, HandlerError, ManifestReleased,
    MessagesWarned, PostRemoved, ProjectDeleted, StoryRemoved, Subscription,
};
use ws_protocol::ContentId;

use crate::env::Env;
use crate::error::{Code, Failure};
use crate::events::ManifestDeleted;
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
        Failure::Refused { .. } | Failure::Problem(_) | Failure::SignInRequired => {
            "a refusal".into()
        }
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

/// The handler of `identity.account_recovered`: ends the backups of the
/// devices that the person lost. Their root key is gone, so nobody opens them.
pub(crate) fn end_backups_on_recovery() -> Subscription {
    Subscription::new(
        "end_backups_on_recovery",
        |state: AppState, delivery: Delivery<AccountRecovered>| async move {
            let parts = delivery.event.parts();
            let (account, device, at) = parts.ok_or("the event names no device")?;
            let ended = store::backups::end_before(state.pool(), &account, &device, at).await;
            ended.map_err(handler_error)
        },
    )
}

/// The handler of `projects.deleted`: ends the picture of its page.
pub(crate) fn end_picture_of_project() -> Subscription {
    Subscription::new(
        "end_picture_of_project",
        |state: AppState, delivery: Delivery<ProjectDeleted>| async move {
            let page = delivery.event.page();
            let page = page.ok_or("the deletion event names no project")?;
            let mut conn = state.pool().acquire().await?;
            let ended = store::pictures::end(&mut conn, &page).await;
            ended.map_err(handler_error)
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

/// The handler of `moderation.messages_warned`: for a decision with
/// `delist_media`, [`store::tell_provider`].
pub(crate) fn delist_on_warning() -> Subscription {
    Subscription::new(
        "delist_warned_photos",
        |state: AppState, delivery: Delivery<MessagesWarned>| async move {
            if !delivery.event.delist_media {
                return Ok(());
            }
            store::tell_provider(state.pool())
                .await
                .map_err(handler_error)
        },
    )
}

/// The handler of `media.manifest_released`: makes the manifest what posts
/// and stories still need it to be, see [`store::delete`], and ends the holds
/// that nothing served needs.
pub(crate) fn delete_on_release() -> Subscription {
    Subscription::new(
        "delete_released_manifest",
        |state: AppState, delivery: Delivery<ManifestReleased>| async move {
            let (account, manifest) = delivery
                .event
                .ids()
                .ok_or("the release event names no manifest")?;
            match store::delete(&state, None, &account, &manifest, &Env::default()).await {
                Ok(_)
                | Err(Failure::Refused {
                    code: Code::ManifestInUse | Code::ManifestNotFound | Code::AccountDeleted,
                    ..
                }) => store::end_holds(state.pool(), &manifest)
                    .await
                    .map_err(handler_error),
                Err(failure) => Err(handler_error(failure)),
            }
        },
    )
}

/// The handler of `media.manifest_deleted`: [`store::end_holds`], so the
/// hosted provider stops serving the objects at once and gives the account
/// its place back.
pub(crate) fn end_on_deletion() -> Subscription {
    Subscription::new(
        "end_deleted_holds",
        |state: AppState, delivery: Delivery<ManifestDeleted>| async move {
            let manifest = ContentId::from_text(&delivery.event.manifest_id)
                .map_err(|_| "the deletion event names no manifest")?;
            store::end_holds(state.pool(), &manifest)
                .await
                .map_err(handler_error)
        },
    )
}
