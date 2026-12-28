//! Manifests that nobody published with: a post or a story was given up after
//! the hub registered its media, and the app could not delete them itself.
//!
//! The hub asks once for each manifest, [`UNPOSTED_SECS`] after it registered
//! it, whether anything names it ([`ManifestUsers`]). If nothing does, the hub
//! deletes it as its account would. If something does, the hub never asks
//! again, since whatever ends that use publishes
//! [`ManifestReleased`](ws_core::ManifestReleased).

use tracing::warn;
use ws_core::{AppState, ManifestUse, ManifestUsers};
use ws_protocol::{AccountId, ContentId};

use super::{db_time, delete};
use crate::env::Env;
use crate::error::{Code, Failure};
use crate::text;

/// How long after its registration a manifest can wait for a post, a story or
/// a draft that names it. The crate README says why.
pub const UNPOSTED_SECS: u64 = 7 * 86_400;

/// How many manifests one call asks about, so that the renewals of the next
/// round do not wait for a long one: the crate README counts what that means
/// after an upgrade.
pub(crate) const UNPOSTED_BATCH: i64 = 1000;

/// When the hub asks again about a manifest for which a module had no answer.
/// Until then others have their turn.
const RETRY_SECS: u64 = 3600;

/// Asks about the `most` manifests that are due the longest, deletes those that
/// nothing names, and returns how many. One about which a module cannot
/// answer stays.
pub(crate) async fn delete_unposted(
    state: &AppState,
    most: i64,
    env: &Env,
) -> Result<u32, Failure> {
    let users = state
        .manifest_users()
        .ok_or(Failure::Internal("the app has no manifest users"))?;
    let directory = crate::routes::directory(state)?;
    let mut conn = state.pool().acquire().await?;
    let now = directory.peek_hub_clock(&mut conn).await?;
    let due: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT manifest_id, account FROM media.manifests
         WHERE ask_at <= $1 AND envelope IS NOT NULL
         ORDER BY ask_at, manifest_id LIMIT $2",
    )
    .bind(db_time(now)?)
    .bind(most)
    .fetch_all(&mut *conn)
    .await?;
    drop(conn);
    let mut deleted = 0;
    for (id, account) in due {
        let id = text::content_id_from_db(&id)?;
        let account = text::account_from_db(&account)?;
        match ask(state, users, &account, &id, env).await {
            Ok(true) => deleted += 1,
            Ok(false) => {}
            Err(failure) => {
                warn!(manifest_id = %id, ?failure, "media: asking who needs a manifest failed");
                ask_at(state, &id, Some(db_time(now.saturating_add(RETRY_SECS))?)).await?;
            }
        }
    }
    Ok(deleted)
}

/// Sets when the hub asks about the manifest `id` again, or that it never does.
async fn ask_at(state: &AppState, id: &ContentId, at: Option<i64>) -> Result<(), Failure> {
    sqlx::query("UPDATE media.manifests SET ask_at = $2 WHERE manifest_id = $1")
        .bind(&id.to_bytes()[..])
        .bind(at)
        .execute(state.pool())
        .await?;
    Ok(())
}

/// Deletes the manifest `id` of `account` if nothing names it, and returns
/// whether it did. [`delete`] asks again under the manifest's lock: a
/// publication that names it meanwhile either committed and keeps it, or
/// finds it deleted and is refused.
async fn ask(
    state: &AppState,
    users: &dyn ManifestUsers,
    account: &AccountId,
    id: &ContentId,
    env: &Env,
) -> Result<bool, Failure> {
    let mut conn = state.pool().acquire().await?;
    if users.manifest_use(&mut conn, id).await? != ManifestUse::Unused {
        drop(conn);
        ask_at(state, id, None).await?;
        return Ok(false);
    }
    drop(conn);
    match delete(state, None, account, id, env).await {
        Err(Failure::Refused {
            code: Code::ManifestInUse | Code::ManifestNotFound | Code::AccountDeleted,
            ..
        }) => Ok(false),
        deleted => deleted,
    }
}
