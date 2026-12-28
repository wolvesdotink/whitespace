//! What a side submits for a part: the signed post or story of a draft.

use ws_core::{AppState, SignedRequest};
use ws_protocol::post::SignedPost;
use ws_protocol::story::{MentionOpening, SignedStory};
use ws_protocol::terms::PartKind;
use ws_protocol::{AccountId, ContentId, Error, KeyId, UnixTime};

use crate::error::Failure;

/// The signed content of a draft.
pub(crate) enum Submitted {
    Post(SignedPost),
    /// With the opening of whom it mentions.
    Story(SignedStory, Option<MentionOpening>),
}

impl Submitted {
    /// The content that the hub checked and stored with `kind`, `envelope` and
    /// `mention`.
    pub(crate) fn stored(
        kind: i16,
        envelope: &[u8],
        mention: Option<&[u8]>,
    ) -> Result<Self, Failure> {
        let read = || {
            if kind == i16::from(PartKind::Post.code()) {
                return SignedPost::from_bytes(envelope).map(Self::Post);
            }
            let mention = mention.map(MentionOpening::from_bytes).transpose()?;
            Ok(Self::Story(SignedStory::from_bytes(envelope)?, mention))
        };
        read().map_err(|_: Error| Failure::Internal("a stored draft does not parse"))
    }

    pub(crate) const fn kind(&self) -> PartKind {
        match self {
            Self::Post(_) => PartKind::Post,
            Self::Story(..) => PartKind::Story,
        }
    }

    pub(crate) fn id(&self) -> ContentId {
        match self {
            Self::Post(post) => post.content_id(),
            Self::Story(story, _) => story.content_id(),
        }
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Post(post) => post.as_bytes(),
            Self::Story(story, _) => story.as_bytes(),
        }
    }

    pub(crate) fn signer(&self) -> KeyId {
        match self {
            Self::Post(post) => post.signer_key_id(),
            Self::Story(story, _) => story.signer_key_id(),
        }
    }

    pub(crate) const fn mention(&self) -> Option<&MentionOpening> {
        match self {
            Self::Post(_) => None,
            Self::Story(_, mention) => mention.as_ref(),
        }
    }

    /// The account that a checked draft names, and its manifest.
    pub(crate) fn names(&self) -> Result<(AccountId, Option<ContentId>), Failure> {
        let named = match self {
            Self::Post(post) => post
                .unverified_account()
                .and_then(|account| Ok((account, post.unverified_manifest()?))),
            Self::Story(story, _) => story
                .unverified_account()
                .and_then(|account| Ok((account, story.unverified_content()?.manifest()))),
        };
        named.map_err(|_| Failure::Internal("a checked draft does not parse"))
    }

    /// Whether it carries the paid-partnership label.
    pub(crate) fn is_labelled(&self) -> Result<bool, Failure> {
        let labelled = match self {
            Self::Post(post) => post.read_stored().map(|post| post.paid_partnership()),
            Self::Story(story, _) => story.read_stored().map(|story| story.paid_partnership()),
        };
        labelled.map_err(|_| Failure::Internal("a checked draft does not parse"))
    }

    /// Asks the module that would publish it, for the caller of `signed`.
    /// Returns the reading of the hub clock at which it passed, or `None` if
    /// that module published it before.
    pub(crate) async fn check(
        &self,
        state: &AppState,
        signed: &SignedRequest,
    ) -> Result<Option<UnixTime>, Failure> {
        let missing = Failure::Internal("the app checks no drafts");
        let checked = match self {
            Self::Post(post) => {
                let posts = state.post_drafts().ok_or(missing)?;
                posts.check_draft(state, signed, post).await?
            }
            Self::Story(story, mention) => {
                let stories = state.story_drafts().ok_or(missing)?;
                let checked = stories.check_draft(state, signed, story, mention.as_ref());
                checked.await?
            }
        };
        checked.map_err(Failure::Answered)
    }

    /// Every text of a stored draft, each on lines of its own: what it says, and
    /// what it says about its photos, videos and recordings.
    pub(crate) fn words(&self) -> Result<String, Failure> {
        Ok(self.said()?.join("\n"))
    }

    /// The same texts, each by itself.
    pub(crate) fn said(&self) -> Result<Vec<String>, Failure> {
        let said = match self {
            Self::Post(post) => post.read_stored().map(|post| post.said()),
            Self::Story(story, _) => story.read_stored().map(|story| story.said()),
        };
        said.map_err(|_| Failure::Internal("a stored draft does not parse"))
    }
}
