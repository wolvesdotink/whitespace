//! What one account did to another, for the notifications module: the
//! events, and whether an invitation still stands. That a follow or a
//! comment does, [`FollowGraph`](crate::FollowGraph) and
//! [`PublishedComments`](crate::PublishedComments) say.

use std::any::Any;

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use ws_protocol::AccountId;

use crate::usage::parse_account;
use crate::{Event, LookupFuture};

/// `social.followed`: `follower` began to follow `followee`. The social
/// module publishes it in the transaction that adds the follow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Followed {
    /// The account that follows now, as 32 lowercase hex digits.
    pub follower: String,
    /// The account it follows, as 32 lowercase hex digits.
    pub followee: String,
}

impl Event for Followed {
    const TOPIC: &'static str = "social.followed";

    fn accounts(&self) -> Vec<AccountId> {
        let both = [&self.follower, &self.followee];
        both.into_iter()
            .filter_map(|id| parse_account(id))
            .collect()
    }
}

/// `comments.comment_published`: a comment of another account became public
/// under the post `post_id` of `author`. It names neither the comment nor
/// its writer, so the outbox holds no record of who wrote where. The
/// comments module publishes it in the transaction that publishes the
/// comment, and none for a comment under the writer's own post.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentPublished {
    /// The post id, as 66 lowercase hex digits.
    pub post_id: String,
    /// The account of the post, as 32 lowercase hex digits.
    pub author: String,
}

impl Event for CommentPublished {
    const TOPIC: &'static str = "comments.comment_published";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.author).into_iter().collect()
    }
}

/// `organisations.account_invited`: `organisation` invited `account`. The
/// organisations module publishes it in the transaction that adds the
/// invitation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountInvited {
    /// The organisation's id, as 32 lowercase hex digits.
    pub organisation: String,
    /// The invited account, as 32 lowercase hex digits.
    pub account: String,
}

impl Event for AccountInvited {
    const TOPIC: &'static str = "organisations.account_invited";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// Which invitations of an account still wait for its answer. The
/// organisations module implements it.
pub trait OpenInvitations: Any + Send + Sync + 'static {
    /// The organisations of `ids` with an invitation that `account` can
    /// still accept, each with the account that sent it, or `None` when the
    /// hub deleted that one.
    /// Whether a block hides one is a question for
    /// [`BlockCheck`](crate::BlockCheck). Runs in the caller's transaction
    /// and locks nothing.
    fn open_invitations<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        ids: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<([u8; 16], Option<AccountId>)>>;
}
