//! Who may read what an account publishes, and the reading passes: the
//! routes, and the module's [`ws_core::ReadingAccess`]. The README gives
//! the decisions behind both.

use axum::extract::State;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use ws_core::{AppState, LookupFuture, Problem, ReadingAccess, ReadingPass, SignedRequest};
use ws_protocol::AccountId;

use crate::directory::{IdentityDirectory, lookup_error};
use crate::error::Failure;
use crate::routes::{Shared, missing_account};
use crate::store;

/// Who may read what an account publishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Readers {
    /// Everybody, without an account too. Every account starts with it.
    Everybody,
    /// Only people who are signed in.
    SignedIn,
}

/// The setting who may read what the caller's account publishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadersSetting {
    /// Who may read it.
    pub readers: Readers,
}

fn setting(signed_in_only: bool) -> Json<ReadersSetting> {
    let readers = if signed_in_only {
        Readers::SignedIn
    } else {
        Readers::Everybody
    };
    Json(ReadersSetting { readers })
}

/// Who can read what you publish.
#[utoipa::path(
    get,
    path = "/readers",
    tag = "identity",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The setting.", body = ReadersSetting),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn get_readers(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<ReadersSetting>, Problem> {
    let account = signed.caller().account();
    match store::signed_in_only(state.pool(), &account).await? {
        Some(only) => Ok(setting(only)),
        None => Err(missing_account(&state, &account).await.into()),
    }
}

/// Set who can read what you publish.
///
/// It holds from the answer on, for everything the account published
/// before and publishes after: its profile, posts and stories, the comments
/// under its posts, and its comments under the posts of others. With
/// `signed_in`, a read of them without a reading pass leaves them out of
/// lists and answers a direct read with `sign_in_required`. Copies made
/// before stay where they are. Photos stay readable for whoever has their
/// address at the storage provider.
#[utoipa::path(
    put,
    path = "/readers",
    tag = "identity",
    request_body = ReadersSetting,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The setting as the hub now holds it.", body = ReadersSetting),
        (
            status = 400,
            description = "`malformed`: the body is not JSON with exactly the members of \
                           ReadersSetting. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn put_readers(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<ReadersSetting>, Problem> {
    let new: ReadersSetting = signed.json()?;
    let account = signed.caller().account();
    let only = match new.readers {
        Readers::Everybody => false,
        Readers::SignedIn => true,
    };
    if store::set_signed_in_only(state.pool(), &account, only).await? {
        Ok(setting(only))
    } else {
        Err(missing_account(&state, &account).await.into())
    }
}

/// Fetch a reading pass.
///
/// The public reads take it in the `Whitespace-Reading-Pass` header and
/// then also return what accounts keep for people who are signed in.
/// Everybody who asks in the same hour gets the same pass, so it does not
/// tell the hub whose read it opens. It opens reads for one to two hours.
#[utoipa::path(
    get,
    path = "/reading-pass",
    tag = "identity",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The pass of this hour.", body = ReadingPass),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn reading_pass(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    _signed: SignedRequest,
) -> Result<Json<ReadingPass>, Problem> {
    let mut conn = state.pool().acquire().await.map_err(Failure::from)?;
    Ok(Json(store::reading_pass(&mut conn, &shared.env).await?))
}

impl ReadingAccess for IdentityDirectory {
    fn signed_in_only<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            store::signed_in_only_among(conn, accounts)
                .await
                .map_err(lookup_error)
        })
    }

    fn reading_pass<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, ReadingPass> {
        Box::pin(async move {
            store::reading_pass(conn, self.env())
                .await
                .map_err(lookup_error)
        })
    }

    fn admits<'a>(&'a self, conn: &'a mut PgConnection, pass: &'a [u8]) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            store::admits(conn, self.env(), pass)
                .await
                .map_err(lookup_error)
        })
    }
}
