//! The bodies the routes read and answer.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::ReviewReason;

use crate::error::Failure;
use crate::store::{Own, Shown, State as Stored};
use crate::text;

/// A comment to send.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewComment {
    /// The comment envelope the writer's device key signed, structure type
    /// 64 of docs/protocol/comments.md, in base64url without padding.
    pub comment: String,
    /// The comment id of the caller's comment that the reviewer sent back
    /// for rephrasing, or that the hub could not review, and that this one
    /// replaces, 66 lowercase hex digits.
    /// The hub deletes that comment once it accepts this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
}

/// Where a comment is in its review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommentState {
    /// Received, not reviewed yet.
    Waiting,
    /// Passed the review. Everyone sees it under its post.
    Published,
    /// Sent back with a reason. The writer can send a new comment in its
    /// place.
    Rephrase,
    /// Kept from publication with a reason.
    Held,
    /// The hub could not review it: its reviews failed while the reviewer
    /// answered about other comments. No judgement of its manner, and no
    /// reason. The writer can send it again as a new comment, in its place.
    Unreviewable,
    /// Published, then hidden by the post's author: it is out of the
    /// post's list for everyone. No judgement of its manner, and no reason.
    /// The author can show it again, in its place.
    Hidden,
}

/// Why the reviewer sent a comment back or held it: a code about the
/// manner of the comment, which the app shows in the writer's language
/// (section 11.1 of docs/protocol/comments.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommentReason {
    /// Attacks a person instead of answering what they said or showed.
    PersonalAttack,
    /// Mocks or belittles.
    Mockery,
    /// Demeaning words about a person or a group.
    DemeaningLanguage,
    /// Threatens harm.
    Threat,
    /// A sexual remark about a person.
    SexualRemark,
}

impl From<ReviewReason> for CommentReason {
    fn from(reason: ReviewReason) -> Self {
        match reason {
            ReviewReason::PersonalAttack => Self::PersonalAttack,
            ReviewReason::Mockery => Self::Mockery,
            ReviewReason::DemeaningLanguage => Self::DemeaningLanguage,
            ReviewReason::Threat => Self::Threat,
            ReviewReason::SexualRemark => Self::SexualRemark,
        }
    }
}

/// One of the caller's comments, as only its writer sees it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnComment {
    /// The comment id, 66 lowercase hex digits.
    pub comment_id: String,
    /// The post the comment answers, 66 lowercase hex digits.
    pub post_id: String,
    /// Where the comment is in its review.
    pub state: CommentState,
    /// Why the reviewer sent it back or held it, for `rephrase` and
    /// `held`. Null otherwise.
    pub reason: Option<CommentReason>,
    /// When the hub received the comment, by the hub clock, in seconds
    /// since the Unix epoch.
    pub received_at: u64,
    /// When the hub published the comment, for `published` and `hidden`.
    /// Null otherwise.
    pub published_at: Option<u64>,
    /// The comment this one replaced, if it replaced one.
    pub replaces: Option<String>,
    /// The comment envelope, in base64url without padding.
    pub comment: String,
    /// The comment record the hub media key signed, structure type 65, in
    /// base64url without padding, for `published`. Null otherwise: the hub
    /// serves a record only with a published comment.
    pub record: Option<String>,
    /// Whether the writer lodged an appeal against the reviewer's verdict:
    /// `open` while a moderator has not decided, `rejected` after
    /// `appeal_rejected`. Absent when no appeal was lodged and once
    /// the comment is published (after `appeal_upheld`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appeal: Option<Appeal>,
    /// The directory answers for its signing key (section 9.1 of
    /// docs/protocol/comments.md), in the answer for one comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<CommentDirectory>,
}

/// Where a comment's appeal stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Appeal {
    /// The writer lodged an appeal and a moderator has not decided.
    Open,
    /// A moderator rejected the appeal: the reviewer's verdict stands.
    Rejected,
}

/// One of the caller's comments that a moderator removed, as only its
/// writer reads it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct WithheldComment {
    /// The comment id, 66 lowercase hex digits.
    pub comment_id: String,
    /// The post the comment answers, 66 lowercase hex digits.
    pub post_id: String,
    /// The case whose decision withholds the comment, 32 lowercase hex
    /// digits: the `case_id` of its statement of reasons at
    /// `GET /moderation/statements`.
    pub case_id: String,
    /// When the hub received the comment, by the hub clock, in seconds
    /// since the Unix epoch.
    pub received_at: u64,
    /// When the hub published the comment, in seconds since the Unix
    /// epoch.
    pub published_at: u64,
    /// The comment envelope, in base64url without padding.
    pub comment: String,
    /// The directory answers for its signing key (section 9.1 of
    /// docs/protocol/comments.md).
    pub directory: CommentDirectory,
}

/// One page of the caller's comments that are not published.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MyComments {
    /// The comments of this page, newest first.
    pub comments: Vec<OwnComment>,
    /// The directory answers for every comment of the page (section 9.1 of
    /// docs/protocol/comments.md).
    pub directory: CommentDirectory,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
}

/// One published comment as a viewer verifies it: the envelope and the
/// record, exactly as the hub stores them.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PublishedComment {
    /// The comment id, 66 lowercase hex digits.
    pub comment_id: String,
    /// The comment envelope, in base64url without padding.
    pub comment: String,
    /// The comment record, in base64url without padding.
    pub record: String,
    /// Hub data, outside every signature: when the hub published the
    /// comment, by the hub clock, in seconds since the Unix epoch.
    pub published_at: u64,
    /// Whether the comment was sent while the post stood in a private project.
    /// Then only the members of that project read it, also once the project is
    /// public.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub members_only: bool,
}

/// The key directory's answers a viewer needs to verify the comments of a
/// page (section 9 of docs/protocol/comments.md), each once.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct CommentDirectory {
    /// A key standing envelope (structure type 49 of
    /// docs/protocol/directory.md), signed by the hub directory key, for
    /// each device key that signed one of the comments, in ascending order
    /// of key id, each in base64url without padding.
    pub key_standings: Vec<String>,
    /// The hub key certificate envelopes (structure type 48), signed by the
    /// hub root key, of each hub media key that signed one of the records
    /// and, when `key_standings` is not empty, of the hub directory key,
    /// each in base64url without padding.
    pub hub_key_certificates: Vec<String>,
}

/// One page of the published comments of a post.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CommentPage {
    /// The comments of this page, oldest first.
    pub comments: Vec<PublishedComment>,
    /// The directory answers for every comment of the page.
    pub directory: CommentDirectory,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
    /// The comment the post's author pinned, on the first page only. It also
    /// stands at its own place in the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<PublishedComment>,
    /// Whether the post's author turned comments off for this post.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
    /// Whether the post takes new comments only from followers of its
    /// account, the members of its organisation and the account itself. It
    /// says the same to every reader.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub followers_only: bool,
}

pub(super) fn own_view(own: &Own) -> Result<OwnComment, Failure> {
    let state = match own.state {
        Stored::Waiting => CommentState::Waiting,
        Stored::Published => CommentState::Published,
        Stored::Rephrase => CommentState::Rephrase,
        Stored::Held => CommentState::Held,
        Stored::Unreviewable => CommentState::Unreviewable,
        Stored::Hidden => CommentState::Hidden,
        Stored::Withheld | Stored::Deleted => {
            return Err(Failure::Internal(
                "a withheld or deleted comment has no writer's view",
            ));
        }
    };
    Ok(OwnComment {
        comment_id: own.comment_id.to_text(),
        post_id: own.post_id.to_text(),
        state,
        reason: own.reason.map(CommentReason::from),
        received_at: own.received_at.as_secs(),
        published_at: own.published_at.map(|at| at.as_secs()),
        replaces: own.replaces.map(|id| id.to_text()),
        comment: text::base64(&own.envelope),
        record: own.record.as_deref().map(text::base64),
        appeal: match own.appeal.as_deref() {
            Some("open") => Some(Appeal::Open),
            Some("rejected") => Some(Appeal::Rejected),
            Some(_) => None,
            None => None,
        },
        directory: None,
    })
}

pub(super) fn published_view(shown: &Shown) -> PublishedComment {
    PublishedComment {
        comment_id: shown.comment_id.to_text(),
        comment: text::base64(&shown.envelope),
        record: text::base64(&shown.record),
        published_at: shown.published_at.as_secs(),
        members_only: shown.members_only,
    }
}
