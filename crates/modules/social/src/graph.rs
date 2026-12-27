//! The follow graph and the block check for other modules: the social
//! module's implementations of [`ws_core::FollowGraph`] and
//! [`ws_core::BlockCheck`].

use sqlx::PgConnection;
use ws_core::{BlockCheck, FollowGraph, FollowerBand, LookupError, LookupFuture};
use ws_protocol::{AccountId, ContentId};

use crate::error::Failure;
use crate::store;

fn lookup_error(failure: Failure) -> LookupError {
    match failure {
        Failure::Database(err) => LookupError::Database(err),
        Failure::Internal(what) => LookupError::Internal(what),
        Failure::Refused { .. } | Failure::Problem(_) => {
            LookupError::Internal("a lookup was refused")
        }
    }
}

/// The social module's [`FollowGraph`]. Put it into the app state with
/// [`AppState::with_follow_graph`](ws_core::AppState::with_follow_graph).
///
/// It reads the graph in the caller's transaction and locks nothing, so a
/// caller in a `REPEATABLE READ` transaction sees the follows of the same
/// snapshot as its own rows. It answers about the follows of the account
/// it is given, which is the caller's business: the module that calls it
/// shows the answer only to that account, or not at all.
#[derive(Debug, Default)]
pub struct SocialGraph;

impl SocialGraph {
    /// The graph.
    pub fn new() -> Self {
        Self
    }
}

impl FollowGraph for SocialGraph {
    fn following<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            store::following_all(conn, account)
                .await
                .map_err(lookup_error)
        })
    }

    fn followers_among<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        others: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            store::followers_among(conn, account, others)
                .await
                .map_err(lookup_error)
        })
    }

    fn follower_bands<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<FollowerBand>> {
        Box::pin(async move {
            store::follower_bands(conn, accounts)
                .await
                .map_err(lookup_error)
        })
    }

    fn follower_count<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, u64> {
        Box::pin(async move {
            store::follower_count(conn, account)
                .await
                .map_err(lookup_error)
        })
    }

    fn like_totals<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        author: &'a AccountId,
        post_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, u64)>> {
        Box::pin(async move {
            store::like_totals(conn, author, post_ids)
                .await
                .map_err(lookup_error)
        })
    }
}

/// The social module's [`BlockCheck`]. Put it into the app state with
/// [`AppState::with_block_check`](ws_core::AppState::with_block_check).
///
/// It reads the blocks table in the caller's transaction.
#[derive(Debug, Default)]
pub struct SocialBlockCheck;

impl SocialBlockCheck {
    /// The block check.
    pub fn new() -> Self {
        Self
    }
}

impl BlockCheck for SocialBlockCheck {
    fn blocked_among<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        others: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            store::blocked_among(conn, account, others)
                .await
                .map_err(lookup_error)
        })
    }

    fn lock_blocked_between<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        a: &'a AccountId,
        b: &'a AccountId,
    ) -> LookupFuture<'a, [bool; 2]> {
        Box::pin(async move {
            store::lock_blocked_between(conn, a, b)
                .await
                .map_err(lookup_error)
        })
    }
}
