//! The follow graph for other modules: the social module's implementation
//! of [`ws_core::FollowGraph`].

use sqlx::PgConnection;
use ws_core::{FollowGraph, LookupError, LookupFuture};
use ws_protocol::AccountId;

use crate::error::Failure;
use crate::store;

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
                .map_err(|failure| match failure {
                    Failure::Database(err) => LookupError::Database(err),
                    Failure::Internal(what) => LookupError::Internal(what),
                    Failure::Refused { .. } => LookupError::Internal("a lookup was refused"),
                })
        })
    }
}
