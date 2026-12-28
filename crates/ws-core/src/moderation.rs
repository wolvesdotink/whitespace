//! The events of the moderation module that other modules consume.
//!
//! [`PostRemoved`], [`CommentRemoved`], [`StoryRemoved`], [`ProfileRemoved`],
//! [`OrganisationRemoved`], [`ProjectRemoved`], [`RequestRemoved`], [`MessagesWarned`], [`PostTopicRemoved`], [`PostAreaRemoved`], [`MarkedAsAd`],
//! [`AccountSuspended`], [`SuspensionEnded`], [`ReportDecided`] and [`ComplaintDecided`] live here, like [`PostDeleted`](crate::PostDeleted),
//! so that the posts and notifications modules can subscribe to them without
//! depending on the moderation module.

use serde::{Deserialize, Serialize};
use ws_protocol::{AccountId, ContentId};

use crate::Event;

/// `moderation.post_removed`: a moderator decided in the case `case_id`
/// that the post `post_id` of `account` is no longer shown.
///
/// The moderation module publishes it in the transaction that records the
/// decision and withholds the post through
/// [`PublishedPosts::withhold`](crate::PublishedPosts::withhold), so the
/// event exists if and only if a decision withheld a post. When
/// `delist_media` is set, the decision also put every object of the
/// post's manifest on the hub's delist list through
/// [`MediaDelisting`](crate::MediaDelisting), and the media module tells
/// its hosted provider of every listed object it has not told yet
/// (section 16 of `docs/protocol/storage.md`).
/// The posts module's handler withholds the post for an event that a hub
/// of an earlier version published without withholding it, and changes
/// nothing for the others.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostRemoved {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The post id, as 66 lowercase hex digits.
    pub post_id: String,
    /// The account of the post, as 32 lowercase hex digits, or `None` when
    /// it was deleted before the decision: nobody is told, and the media is
    /// delisted all the same.
    pub account: Option<String>,
    /// Whether the moderator chose to delist the post's media: only for a
    /// removal on the ground `illegal`. Absent in events stored before
    /// the choice existed, which is false.
    #[serde(default)]
    pub delist_media: bool,
}

impl PostRemoved {
    /// The removed post, or `None` if the payload does not hold a post id.
    pub fn post(&self) -> Option<ContentId> {
        ContentId::from_text(&self.post_id).ok()
    }

    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        // 16 bytes in 32 hex digits, the form of an account id.
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for PostRemoved {
    const TOPIC: &'static str = "moderation.post_removed";

    fn accounts(&self) -> Vec<AccountId> {
        self.account
            .as_deref()
            .and_then(crate::usage::parse_account)
            .into_iter()
            .collect()
    }
}

/// `moderation.comment_removed`: a moderator decided in the case
/// `case_id` that a comment of `writer` is no longer shown.
///
/// The moderation module publishes it in the transaction that records the
/// decision and withholds the comment through
/// [`PublishedComments::withhold`](crate::PublishedComments::withhold), so
/// the event exists if and only if a decision withheld a comment of an
/// account that was not deleted before. It names nothing else of the comment: the writer reads the statement with
/// this case id at `GET /moderation/statements`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentRemoved {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The comment's writer, as 32 lowercase hex digits.
    pub writer: String,
}

impl CommentRemoved {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        // 16 bytes in 32 hex digits, the form of an account id.
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for CommentRemoved {
    const TOPIC: &'static str = "moderation.comment_removed";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.writer)
            .into_iter()
            .collect()
    }
}

/// `moderation.story_removed`: a moderator decided in the case `case_id`
/// that a story is no longer shown.
///
/// The moderation module publishes it in the transaction that records the
/// decision and withholds the story through
/// [`PublishedStories::withhold`](crate::PublishedStories::withhold), so
/// the event exists if and only if a decision withheld a story. The media
/// module handles `delist_media` as for a [`PostRemoved`]. It does not name
/// the story: its author reads the statement with this case id at
/// `GET /moderation/statements`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryRemoved {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The account of the story, as 32 lowercase hex digits, or `None` when
    /// it was deleted before the decision.
    pub account: Option<String>,
    /// Whether the decision put the story's media on the delist list.
    pub delist_media: bool,
}

impl StoryRemoved {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for StoryRemoved {
    const TOPIC: &'static str = "moderation.story_removed";

    fn accounts(&self) -> Vec<AccountId> {
        self.account
            .as_deref()
            .and_then(crate::usage::parse_account)
            .into_iter()
            .collect()
    }
}

/// `moderation.profile_removed`: a moderator decided in the case `case_id`
/// that the profile of `account`, or a part of it, is no longer shown.
///
/// The moderation module publishes it in the transaction that records the
/// decision and withholds the fields through
/// [`PublishedProfiles::withhold`](crate::PublishedProfiles::withhold), so
/// the event exists if and only if a decision withheld a field. It holds
/// none of the profile's words: the owner reads the statement with this
/// case id at `GET /moderation/statements`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileRemoved {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The account of the profile, as 32 lowercase hex digits.
    pub account: String,
}

impl ProfileRemoved {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for ProfileRemoved {
    const TOPIC: &'static str = "moderation.profile_removed";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.messages_warned`: a moderator decided in the case `case_id`
/// that messages of `account` broke the law or a rule.
///
/// The moderation module publishes it in the transaction that records the
/// decision. It holds none of the messages and names no conversation: their
/// author reads the statement with this case id at
/// `GET /moderation/statements`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessagesWarned {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The account that sent the messages, as 32 lowercase hex digits.
    pub account: String,
    /// Whether the decision put the photos of those messages on the delist
    /// list, for the media module, as for a [`PostRemoved`]. False for an
    /// event recorded before a message could have a photo.
    #[serde(default)]
    pub delist_media: bool,
}

impl MessagesWarned {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for MessagesWarned {
    const TOPIC: &'static str = "moderation.messages_warned";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.organisation_removed`: a moderator decided in the case
/// `case_id` that the page of an organisation is no longer shown.
///
/// The moderation module publishes it in the transaction that records the
/// decision and withholds the page through
/// [`PublishedPages::withhold`](crate::PublishedPages::withhold):
/// one for the organisation, or while that has no account one for each owner,
/// which does not name the organisation. The statement with this case id is at
/// `GET /moderation/statements`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganisationRemoved {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The account it is for, as 32 lowercase hex digits.
    pub account: String,
}

impl OrganisationRemoved {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for OrganisationRemoved {
    const TOPIC: &'static str = "moderation.organisation_removed";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.project_removed`: a moderator decided in the case `case_id`
/// that the page of a project is no longer shown.
///
/// The moderation module publishes it in the decision's transaction for the
/// owner of the project, who reads the statement with this case id at
/// `GET /moderation/statements`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRemoved {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The owner's account, as 32 lowercase hex digits.
    pub account: String,
}

impl ProjectRemoved {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for ProjectRemoved {
    const TOPIC: &'static str = "moderation.project_removed";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.picture_removed`: a moderator decided in the case `case_id`
/// that the picture of the page of an organisation or a project is no longer
/// shown, while the page itself stays.
///
/// The moderation module publishes it in the decision's transaction for each
/// account that reads the statement with this case id at
/// `GET /moderation/statements`: the organisation, or whoever owns the page. A
/// picture removed from a person's page is a [`ProfileRemoved`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureRemoved {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The account told, as 32 lowercase hex digits.
    pub account: String,
}

impl PictureRemoved {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for PictureRemoved {
    const TOPIC: &'static str = "moderation.picture_removed";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.request_removed`: a moderator decided in the case `case_id`
/// that a request to work together is no longer shown.
///
/// The moderation module publishes it in the decision's transaction for the
/// side whose words the case is about, which reads the statement with this case
/// id at `GET /moderation/statements`. The other side is told as a reporter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestRemoved {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The account of that side, as 32 lowercase hex digits.
    pub account: String,
}

impl RequestRemoved {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for RequestRemoved {
    const TOPIC: &'static str = "moderation.request_removed";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.post_topic_removed`: a moderator decided in the case `case_id`
/// that a post of `account` loses its topic. The post itself stays.
///
/// The moderation module publishes it in the decision's transaction, unless the
/// account is gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostTopicRemoved {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The post's account, as 32 lowercase hex digits.
    pub account: String,
}

impl PostTopicRemoved {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for PostTopicRemoved {
    const TOPIC: &'static str = "moderation.post_topic_removed";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.post_area_removed`: a moderator decided in the case `case_id`
/// that a post of `account` is no longer about its place. The post itself stays.
///
/// The moderation module publishes it in the decision's transaction, unless the
/// account is gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostAreaRemoved {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The post's account, as 32 lowercase hex digits.
    pub account: String,
}

impl PostAreaRemoved {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for PostAreaRemoved {
    const TOPIC: &'static str = "moderation.post_area_removed";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.marked_as_ad`: a moderator decided in the case `case_id` that a
/// post or story of `account` is an advertisement without its author's label.
/// It stays, with the hub's mark.
///
/// The moderation module publishes it in the decision's transaction, unless the
/// account is gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkedAsAd {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The account of the post or story, as 32 lowercase hex digits.
    pub account: String,
}

impl MarkedAsAd {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for MarkedAsAd {
    const TOPIC: &'static str = "moderation.marked_as_ad";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.account_suspended`: a moderator decided in the case
/// `case_id` to suspend `account` for a time, or to close it.
///
/// The moderation module publishes it in the decision's transaction. The
/// account reads which, until when, and why, in the statement with this case id at
/// `GET /moderation/statements`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSuspended {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The suspended or closed account, as 32 lowercase hex digits.
    pub account: String,
    /// Whether the decision closed the account. An event of an earlier
    /// version does not say so and is of a suspension.
    #[serde(default)]
    pub closed: bool,
}

impl AccountSuspended {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for AccountSuspended {
    const TOPIC: &'static str = "moderation.account_suspended";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.suspension_ended`: a moderator ended the suspension that the
/// decision of the case `case_id` made of `account`, before its time.
/// A reversal on a complaint publishes [`ComplaintDecided`] instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuspensionEnded {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The account that was suspended, as 32 lowercase hex digits.
    pub account: String,
}

impl SuspensionEnded {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for SuspensionEnded {
    const TOPIC: &'static str = "moderation.suspension_ended";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.decision_taken_back`: a member of staff took back the decision of
/// the case `case_id`, which restricted `account`. It does so no longer.
///
/// The moderation module publishes one for each account that reads the statement
/// of reasons, at once, or later, once they may know of the decision, in place
/// of the event that would have told of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionTakenBack {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The account told, as 32 lowercase hex digits.
    pub account: String,
}

impl DecisionTakenBack {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for DecisionTakenBack {
    const TOPIC: &'static str = "moderation.decision_taken_back";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.data_given`: an owner of the hub told `account` that data of it
/// was given to an authority, for the order `order_id`.
///
/// The moderation module publishes one for each account, only when an owner says
/// so, which can be long after the data went out, or never.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataGiven {
    /// The order id, as 32 lowercase hex digits.
    pub order_id: String,
    /// The account told, as 32 lowercase hex digits.
    pub account: String,
}

impl DataGiven {
    /// The order id, or `None` if the payload does not hold one.
    pub fn order(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.order_id).map(|id| *id.as_bytes())
    }
}

impl Event for DataGiven {
    const TOPIC: &'static str = "moderation.data_given";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.removal_fell`: the removal that the decision of the case `case_id`
/// made of content of `account`, or of its suspension, no longer holds, since no
/// order of an authority does that it rested on. It withholds nothing any more.
///
/// The moderation module publishes one for each account that reads the statement
/// of reasons, when the last order falls, or later, once they may know of the
/// removal, in place of the event that would have told of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovalFell {
    /// The case id, as 32 lowercase hex digits.
    pub case_id: String,
    /// The account told, as 32 lowercase hex digits.
    pub account: String,
}

impl RemovalFell {
    /// The case id, or `None` if the payload does not hold one.
    pub fn case(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.case_id).map(|id| *id.as_bytes())
    }
}

impl Event for RemovalFell {
    const TOPIC: &'static str = "moderation.removal_fell";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.account)
            .into_iter()
            .collect()
    }
}

/// `moderation.report_decided`: a moderator decided the case of the report
/// `report_id` of `reporter`.
///
/// The moderation module publishes one for each report of the case that
/// still names an account, in the transaction that records the decision,
/// whatever the decision is. It names nothing else of the case: the
/// reporter reads the decision at `GET /moderation/reports`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportDecided {
    /// The report id, as 32 lowercase hex digits.
    pub report_id: String,
    /// The reporter's account, as 32 lowercase hex digits.
    pub reporter: String,
}

impl ReportDecided {
    /// The report id, or `None` if the payload does not hold one.
    pub fn report(&self) -> Option<[u8; 16]> {
        // 16 bytes in 32 hex digits, the form of an account id.
        crate::usage::parse_account(&self.report_id).map(|id| *id.as_bytes())
    }
}

impl Event for ReportDecided {
    const TOPIC: &'static str = "moderation.report_decided";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.reporter)
            .into_iter()
            .collect()
    }
}

/// `moderation.complaint_decided`: a moderator decided the complaint
/// `complaint_id` of `complainant`.
///
/// The moderation module publishes one in the transaction that decides a
/// complaint, whatever the outcome, for every kind of complaint it has:
/// the author's on a post's case, the writer's on a comment's case, and a
/// reporter's. It names the complaint id and the complainant's account and
/// nothing else: the complainant reads the outcome in their statements or
/// their reports. A complaint whose complainant's account was deleted
/// publishes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComplaintDecided {
    /// The complaint id, as 32 lowercase hex digits.
    pub complaint_id: String,
    /// The complainant's account, as 32 lowercase hex digits.
    pub complainant: String,
}

impl ComplaintDecided {
    /// The complaint id, or `None` if the payload does not hold one.
    pub fn complaint(&self) -> Option<[u8; 16]> {
        crate::usage::parse_account(&self.complaint_id).map(|id| *id.as_bytes())
    }
}

impl Event for ComplaintDecided {
    const TOPIC: &'static str = "moderation.complaint_decided";

    fn accounts(&self) -> Vec<AccountId> {
        crate::usage::parse_account(&self.complainant)
            .into_iter()
            .collect()
    }
}
