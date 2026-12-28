//! Drafts: signed posts and stories that two sides look at before anybody
//! publishes them.

use std::any::Any;
use std::collections::BTreeSet;

use sqlx::{PgConnection, Postgres, Transaction};
use ws_protocol::post::SignedPost;
use ws_protocol::story::{MentionOpening, SignedStory};
use ws_protocol::terms::PartKind;
use ws_protocol::{AccountId, ContentId, UnixTime};

use crate::{AppState, LookupError, LookupFuture, PageStanding, Problem, SignedRequest};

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

/// A post or story that its author publishes for a partnership.
#[derive(Debug, Clone, Copy)]
pub struct ForPartnership<'a> {
    /// The request whose terms are the partnership.
    pub request: &'a [u8; 16],
    /// The account that the post or story names.
    pub author: &'a AccountId,
    /// The id of the post or story.
    pub content: &'a ContentId,
    /// Which of the two it is.
    pub kind: PartKind,
    /// When it is public.
    pub at: UnixTime,
}

/// The drafts that two sides look at, for modules that serve parts of one or
/// publish it. The collaborations module implements it, on the caller's
/// connection, inside the caller's transaction.
pub trait CollaborationDrafts: Any + Send + Sync + 'static {
    /// The account of the draft `content`, if the hub serves its media to
    /// `person` now: as one of its two sides, or as an owner or admin of an
    /// organisation that is one, and not while a removal of the request or of the
    /// story that ran it stands. Locks nothing.
    fn draft_author<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        content: &'a ContentId,
        person: &'a AccountId,
    ) -> LookupFuture<'a, Option<AccountId>>;

    /// The project of the collaboration of `content`, if that is a draft of a part
    /// with a price whose money may still go back: one that takes the project
    /// public once it goes live, or that is live while the side that paid can
    /// object. A part keeps its price while it has a draft, so for one that is not
    /// live this stays true. Only for the `author` who submitted it: nobody else
    /// learns that it is one. Locks nothing.
    fn draft_project<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        content: &'a ContentId,
        author: &'a AccountId,
    ) -> LookupFuture<'a, Option<[u8; 16]>>;

    /// Those of `projects` whose two sides agreed to a price, so that the first
    /// paid part that goes live takes the project public. Locks nothing.
    fn public_with_part<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        projects: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<[u8; 16]>>;

    /// What the post `content` is, which its author publishes now. The answer
    /// holds until the caller's transaction ends. Call it after
    /// [`lock_projects_to_publish`], and before the locks of device keys.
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
    /// transaction that publishes it, or `story`, which shows the same. A part with
    /// a price takes the project of the collaboration public.
    /// With `is_withheld` the hub withholds it at once, because it shows a known
    /// picture: the seven days of its money begin once everybody can read it.
    /// Call it after
    /// [`lock_draft`](Self::lock_draft) or [`lock_story`](Self::lock_story) and
    /// after the locks of device keys.
    fn draft_goes_live<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        content: &'a ContentId,
        story: Option<&'a ContentId>,
        at: UnixTime,
        is_withheld: bool,
    ) -> LookupFuture<'a, GoesLive>;

    /// Takes the likes and views of the parts among `ended`, the stories that
    /// ended by `now`, in the transaction that ends them: the hub has none of
    /// them afterwards. Beside each story stands how often it was viewed, or
    /// `None` if it was deleted, withheld or taken off its project before its
    /// end. A part gets no figures of such a one. The caller holds the hub clock.
    /// It locks the drafts of these stories, in the order of their ids.
    fn stories_ended<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        ended: &'a [(ContentId, Option<u64>)],
        now: UnixTime,
    ) -> LookupFuture<'a, ()>;

    /// Lets the media module look again at the media of the draft that `story` ran,
    /// in the transaction in which a moderator removes the story or reverses that:
    /// while the removal stands
    /// ([`ContentCases::story_removed`](crate::ContentCases::story_removed)) the hub
    /// serves them to nobody. Answers whether there are any. Locks nothing.
    fn story_removal_changed<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        story: &'a ContentId,
    ) -> LookupFuture<'a, bool>;

    /// The same for every draft of the request to work together `request`, in the
    /// transaction in which a moderator removes that or reverses it. A part that is
    /// live is a post or a story of its own, which goes on. Locks nothing.
    fn request_removal_changed<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, ()>;

    /// Counts `post` for the month of its partnership, in the transaction that
    /// publishes it. Answers who pays for the month. `None` if the author does not
    /// deliver in that partnership or no paid month of it runs: then nothing
    /// changed, and the caller publishes nothing. Call it after the locks of
    /// device keys and the hub clock. It takes the key of the request shared, so
    /// nobody who waits for one of those may hold the request `FOR UPDATE`.
    fn counts_for_partnership<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        post: ForPartnership<'a>,
    ) -> LookupFuture<'a, Option<AccountId>>;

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

/// A version of a draft that the members of an organisation share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedDraft<'a> {
    /// The organisation.
    pub organisation: &'a AccountId,
    /// The id of the draft within the organisation.
    pub id: &'a [u8; 16],
    /// Which of its versions somebody read.
    pub version: u32,
}

/// Whether somebody publishes a shared draft as it stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedDraftStanding {
    /// It has this version.
    Current,
    /// Somebody saved another version since.
    Changed,
    /// The organisation has no such draft: it was published or deleted.
    Gone,
}

/// The unsigned drafts that the members of an organisation share, for the module
/// that publishes one. The organisations module implements it, inside the
/// caller's transaction, which holds the organisation as
/// [`acting_account`](crate::acting_account) does.
pub trait SharedDrafts: Any + Send + Sync + 'static {
    /// How `draft` stands. A current one stays as it is until the caller's
    /// transaction ends, so of two who publish it at once the second waits here.
    /// Call it before the locks of device keys.
    fn lock_shared<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        draft: SharedDraft<'a>,
    ) -> LookupFuture<'a, SharedDraftStanding>;

    /// Ends `draft`, which the caller locked, in the transaction that publishes
    /// it.
    fn end_shared<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        draft: SharedDraft<'a>,
    ) -> LookupFuture<'a, ()>;
}

/// Whether a project takes a publication, from [`lock_projects_to_publish`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceToPublish {
    /// It does, or the publication names none.
    Open,
    /// The author may not post there.
    Closed,
    /// It is the project that a paid part takes public, and that has to wait for
    /// this day. Until then only its members would see what was paid for.
    OpensAt(UnixTime),
    /// Not everybody reads another project, and what is published there is a paid
    /// part. Whoever paid for it would wait for readers who cannot come.
    Hidden,
    /// Its author was told that only the members of the project read it, and the
    /// project is public.
    Public,
}

/// Locks the projects that a publication needs until the caller's transaction
/// ends: `place`, in which it is to show, and with `draft`, the draft that it
/// publishes or that its author moves, the project that a paid part takes public.
/// So with `leaves`, the project it shows in and no more: whoever takes a name
/// back there waits for it, or was before. Answers whether `author` may show it
/// in `place` now. `members_only` is the one of `place` and `leaves` that only its
/// members may read then: not one that is public, or that the draft takes public.
///
/// Call it after the locks of accounts and organisations. It locks in ascending
/// order of the ids, so that two publications never wait for each other.
///
/// # Errors
///
/// [`LookupError`] when a lookup fails, or the app has no projects.
pub async fn lock_projects_to_publish(
    state: &AppState,
    conn: &mut PgConnection,
    author: &AccountId,
    place: Option<&AccountId>,
    members_only: Option<&AccountId>,
    leaves: Option<&AccountId>,
    draft: Option<&ContentId>,
) -> Result<PlaceToPublish, LookupError> {
    let opens = match (state.collaboration_drafts(), draft) {
        (Some(drafts), Some(draft)) => drafts.draft_project(state, conn, draft, author).await?,
        _ => None,
    };
    let (to, from) = (
        place.map(AccountId::as_bytes),
        leaves.map(AccountId::as_bytes),
    );
    let needed: BTreeSet<[u8; 16]> = [opens, to.copied(), from.copied()]
        .into_iter()
        .flatten()
        .collect();
    let mut opens_at = None;
    for project in &needed {
        let places = state.project_places();
        let places = places.ok_or(LookupError::Internal("the app has no project places"))?;
        if opens.as_ref() == Some(project) {
            opens_at = lock_to_go_public(state, conn, opens).await?;
        }
        if from == Some(project) {
            places.keep_names(conn, project).await?;
        }
        if to == Some(project) && !places.may_post(conn, author, project).await? {
            return Ok(PlaceToPublish::Closed);
        }
        let opens_now = opens.as_ref() == Some(project) && opens_at.is_none();
        if members_only.map(AccountId::as_bytes) == Some(project)
            && (opens_now || !places.is_private(conn, project).await?)
        {
            return Ok(PlaceToPublish::Public);
        }
    }
    let (Some(place), Some(own)) = (place, opens) else {
        return Ok(PlaceToPublish::Open);
    };
    if own == *place.as_bytes() {
        return Ok(opens_at.map_or(PlaceToPublish::Open, PlaceToPublish::OpensAt));
    }
    // A project that is public stays so.
    for pages in state.pages() {
        let known = pages.known(conn, &[*place]).await?;
        if known.contains(&(*place, PageStanding::Shown)) {
            return Ok(PlaceToPublish::Open);
        }
    }
    Ok(PlaceToPublish::Hidden)
}

async fn lock_to_go_public(
    state: &AppState,
    conn: &mut PgConnection,
    project: Option<[u8; 16]>,
) -> Result<Option<UnixTime>, LookupError> {
    let Some(project) = project else {
        return Ok(None);
    };
    let projects = state.project_founding();
    let projects = projects.ok_or(LookupError::Internal("the app makes no projects"))?;
    let opens_at = projects.lock_to_go_public(conn, &project).await?;
    let opens_at = opens_at.and_then(|at| u64::try_from(at).ok());
    Ok(opens_at.map(UnixTime::from_secs))
}
