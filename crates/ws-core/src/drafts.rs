//! Drafts: signed posts that two sides look at before anybody publishes them.

use std::any::Any;

use sqlx::PgConnection;
use ws_protocol::post::SignedPost;
use ws_protocol::{AccountId, ContentId, UnixTime};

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

/// What a post is to the collaborations when somebody publishes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftStanding {
    /// No draft of a part: a post like any other.
    NoDraft,
    /// The newest draft of its part, which the other side approved, and when
    /// the hub received it. That is the receipt time of the post.
    Approved(UnixTime),
    /// A draft that nobody approved, or whose approval counts no longer.
    NotApproved,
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

    /// What the post `content` is, which its author publishes now. The answer
    /// holds until the caller's transaction ends. Call it after the locks of
    /// accounts and projects, and before those of device keys.
    fn lock_draft<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content: &'a ContentId,
    ) -> LookupFuture<'a, DraftStanding>;

    /// Notes that the approved draft `content` is public since `at`, in the
    /// transaction that publishes it.
    fn draft_went_live<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content: &'a ContentId,
        at: UnixTime,
    ) -> LookupFuture<'a, ()>;

    /// Whether the collaboration of `project` has an open part, so nobody
    /// archives the project, and with `account` whether that is one of its two
    /// sides, so it stays a member. The caller holds the row of the project.
    /// The answer holds until its transaction ends.
    fn has_open_part<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
        account: Option<&'a AccountId>,
    ) -> LookupFuture<'a, bool>;
}
