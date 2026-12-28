//! Drafts: signed posts and stories that two sides look at before anybody
//! publishes them.

use std::any::Any;

use sqlx::PgConnection;
use ws_protocol::post::SignedPost;
use ws_protocol::story::{MentionOpening, SignedStory};
use ws_protocol::{AccountId, ContentId, UnixTime};

use crate::{AppState, LookupFuture, Problem, SignedRequest};

/// The checks of a publication for a post that nobody publishes yet. The
/// posts module implements it, so a draft meets the rules a post meets.
pub trait PostDrafts: Any + Send + Sync + 'static {
    /// Whether the hub would publish `post` for the caller of `asked` now, or
    /// for the organisation it names: the refusal of the publication, `None`
    /// if the hub published it before, or the reading of the hub clock at which
    /// the post passed, the time it was received. It publishes nothing and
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
    ) -> LookupFuture<'a, Result<Option<UnixTime>, Box<Problem>>>;
}

/// As [`PostDrafts`] for a part that is a story. The stories module implements
/// it. The story names a manifest that lasts, so its author signs another one to
/// publish it.
pub trait StoryDrafts: Any + Send + Sync + 'static {
    /// As [`PostDrafts::check_draft`], with the opening `mention` of whom
    /// `story` mentions.
    fn check_draft<'a>(
        &'a self,
        state: &'a AppState,
        asked: &'a SignedRequest,
        story: &'a SignedStory,
        mention: Option<&'a MentionOpening>,
    ) -> LookupFuture<'a, Result<Option<UnixTime>, Box<Problem>>>;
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

/// What became of an approved draft that its author publishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoesLive {
    /// Its part has a price and the money is not there. Nothing changed, and
    /// nobody publishes it.
    NotPaid,
    /// It is public with the caller's transaction, and the account `paid_by`
    /// paid for it, if its part has a price.
    Live {
        /// Who paid. The hub may have deleted it since.
        paid_by: Option<AccountId>,
    },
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

    /// Whether the author of `story`, which mentions `mentioned`, may publish it
    /// now. With `draft`, as the part whose newest draft that is: if the other
    /// side approved it and the story shows what it shows. Without, if the story
    /// is no draft itself. Otherwise as [`lock_draft`](Self::lock_draft).
    fn lock_story<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story: &'a SignedStory,
        mentioned: Option<&'a AccountId>,
        draft: Option<&'a ContentId>,
    ) -> LookupFuture<'a, bool>;

    /// Notes that the approved draft `content` is public from `at` on, in the
    /// transaction that publishes it, or the story that shows the same. Call it after
    /// [`lock_draft`](Self::lock_draft) or [`lock_story`](Self::lock_story) and
    /// after the locks of device keys.
    fn draft_goes_live<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        content: &'a ContentId,
        at: UnixTime,
    ) -> LookupFuture<'a, GoesLive>;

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
