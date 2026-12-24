//! Drafts: signed posts that two sides look at before anybody publishes them.

use std::any::Any;

use sqlx::PgConnection;
use ws_protocol::post::SignedPost;
use ws_protocol::{AccountId, ContentId};

use crate::{AppState, LookupFuture, Problem, SignedRequest};

/// The checks of a publication for a post that nobody publishes yet. The
/// posts module implements it, so a draft meets the rules a post meets.
pub trait PostDrafts: Any + Send + Sync + 'static {
    /// Whether the hub would publish `post` for the caller of `asked` now, or
    /// for the organisation it names: the refusal of the publication, `false`
    /// if the hub published it before, or `true`. It publishes nothing and
    /// signs nothing, and it promises nothing about later: a key can be
    /// revoked, and a manifest deleted.
    ///
    /// It uses a transaction of its own, because a publication locks device
    /// keys, after which nobody may lock an account. Call it before you begin
    /// yours.
    fn check_draft<'a>(
        &'a self,
        state: &'a AppState,
        asked: &'a SignedRequest,
        post: &'a SignedPost,
    ) -> LookupFuture<'a, Result<bool, Box<Problem>>>;
}

/// The drafts that two sides look at, for modules that serve parts of one or
/// publish it. The collaborations module implements it, on the caller's
/// connection, inside the caller's transaction.
pub trait CollaborationDrafts: Any + Send + Sync + 'static {
    /// The account of the draft `content`, if `person` reads it now: as one of
    /// its two sides, or as an owner or admin of an organisation that is one.
    /// Locks nothing.
    fn draft_author<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        content: &'a ContentId,
        person: &'a AccountId,
    ) -> LookupFuture<'a, Option<AccountId>>;
}
