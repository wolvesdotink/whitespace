//! The rows of `notifications.notifications`, and the transactions that
//! write and read them.
//!
//! A write takes, in this order: for a mention the row of the story through
//! [`PublishedStories::lock_mentioned`], the standing of the accounts through
//! [`AccountStanding::lock_standing`], then the account's row in
//! `last_ids`. So a deletion either committed before and the write adds
//! nothing, or waits for the write and its handler removes the row; and
//! two writes for one account commit in the order of their `seq`.

use sqlx::{PgConnection, PgPool};
use ws_core::{AccountStanding, PublishedStories, Standing, begin_write};
use ws_protocol::{AccountId, ContentId};

use crate::error::Failure;
use crate::news;

/// How many notifications of decisions about an account, of projects that go
/// public, of keys that new devices got and of requests to work together that
/// were accepted the hub keeps, the newest by `seq`: more pages than anybody
/// reads.
pub const KEPT: i64 = 500;

/// How many notifications of each kind of [`FREQUENT`] the hub keeps for an
/// account, the newest by `seq`. The ten kinds together stay below a
/// [`PAGE`], so nobody can push the newest decision off the first one.
pub const ACTIVITY_KEPT: i64 = 12;

/// The kinds that people cause as often as they like: other accounts, and
/// with the comments it sends the account itself.
const FREQUENT: [&str; 10] = [
    "post_commented",
    "followed",
    "organisation_invited",
    "comment_decided",
    "project_invited",
    "project_owned",
    "support_received",
    "collaboration_requested",
    "thread_offered",
    MENTIONED,
];

/// The kind of a story that mentions the account.
const MENTIONED: &str = "story_mentioned";

/// The kind of a project that goes public. None may go unread, since a member
/// has a week to leave, and one project makes one, of a member who joined it.
const ANNOUNCED: &str = "project_announced";

/// The kind of a project that goes public with its first paid part. As
/// [`ANNOUNCED`], for who has a week to leave from now on.
const PART_EXPECTED: &str = "project_part_expected";

/// The kind of a project in which an organisation named the account to act for
/// it. One project makes one, of a member who joined the organisation.
const PROJECT_NAMED: &str = "project_named";

/// The kinds of a role that somebody else changed, and of a project that got
/// another owner or was archived. One organisation or project makes one of each,
/// of who joined it.
const ORGANISATION_ROLE: &str = "organisation_role_changed";
const PROJECT_ROLE: &str = "project_role_changed";
const PASSED_ON: &str = "project_passed_on";
const ARCHIVED: &str = "project_archived";

/// The kind of a share of a project's money that waits for the yes of the
/// account. One project makes one, and only of who joined it.
const SHARE_OFFERED: &str = "share_offered";

/// The kind of a key of an organisation that went to a new device. None may go
/// unread, since the device can be a thief's, and one organisation makes one.
const KEY_SHARED: &str = "key_shared";

/// The kinds of a request that the other side accepted, wrote terms for or
/// signed. One request makes one of each, and only the account itself sends or
/// accepts the request.
const ACCEPTED: &str = "collaboration_accepted";
const WRITTEN: &str = "terms_written";
const SIGNED: &str = "terms_signed";

/// The kinds of the drafts of a request. One request makes one of each.
const DRAFT_SUBMITTED: &str = "draft_submitted";
const DRAFT_APPROVED: &str = "draft_approved";
const CHANGES_ASKED: &str = "draft_changes_asked";
const ANSWER_DUE: &str = "draft_answer_due";

/// The kinds of the money for the parts of a request. One request makes one of
/// each.
const PART_PAID: &str = "part_paid";
const PART_RETURNED: &str = "part_returned";
const PART_OBJECTED: &str = "part_objected";
const OBJECTION_DECIDED: &str = "objection_decided";
const PART_GONE: &str = "part_gone";

/// The kind of a part that was published and paid by the account. Each part makes
/// one.
const PART_LIVE: &str = "part_live";

/// The kinds of a partnership. One request makes one of each.
const MONTH_OVER: &str = "month_over";
const MONTH_NOT_CHARGED: &str = "month_not_charged";
const PARTNERSHIP_ENDED: &str = "partnership_ended";

/// The kinds that owners of an organisation read while they own it. None may
/// go unread, since its money depends on it, and each organisation makes one of
/// each.
const PAYOUT_FAILED: &str = "organisation_payout_failed";
const LOGIN_OPEN: &str = "organisation_login_open";
const PAYOUT_BANK: &str = "organisation_payout_bank_changed";

/// The kind of a post that staff chose for a collection. None may go unread, since
/// its author can leave the collection, and no other account causes one.
const COLLECTED: &str = "post_collected";

/// The kinds of a post or story that was taken off a project. An organisation's
/// list has them for its owners and admins alone.
const POST_OFF_PROJECT: &str = "post_off_project";
const STORY_OFF_PROJECT: &str = "story_off_project";

/// The kinds under the bound for decisions that a list leaves out once what
/// they say has ended, or for whoever may not read of it.
const ENDING: [&str; 31] = [
    ORGANISATION_ROLE,
    PROJECT_ROLE,
    PASSED_ON,
    ARCHIVED,
    POST_OFF_PROJECT,
    STORY_OFF_PROJECT,
    ANNOUNCED,
    PART_EXPECTED,
    PROJECT_NAMED,
    SHARE_OFFERED,
    KEY_SHARED,
    ACCEPTED,
    WRITTEN,
    SIGNED,
    DRAFT_SUBMITTED,
    DRAFT_APPROVED,
    CHANGES_ASKED,
    ANSWER_DUE,
    PART_PAID,
    PART_RETURNED,
    PART_OBJECTED,
    OBJECTION_DECIDED,
    MONTH_OVER,
    MONTH_NOT_CHARGED,
    PARTNERSHIP_ENDED,
    PART_GONE,
    PART_LIVE,
    PAYOUT_FAILED,
    LOGIN_OPEN,
    PAYOUT_BANK,
    COLLECTED,
];

/// How many notifications one page of the route holds: more than
/// [`ACTIVITY_KEPT`] of each of the ten kinds.
pub const PAGE: i64 = 125;

/// How many rows one read of the export takes.
pub(crate) const BATCH: i64 = 100;

/// What a notification points to, as the table stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Subject {
    /// A decision in the case with this id removed one of the account's
    /// posts.
    PostRemoved([u8; 16]),
    /// A decision closed the case of the account's report with this id.
    ReportDecided([u8; 16]),
    /// A decision in the case with this id removed one of the account's
    /// comments.
    CommentRemoved([u8; 16]),
    /// A moderator decided the complaint with this id.
    ComplaintDecided([u8; 16]),
    /// A decision in the case with this id removed one of the account's
    /// stories.
    StoryRemoved([u8; 16]),
    /// A decision in the case with this id removed the account's profile.
    ProfileRemoved([u8; 16]),
    /// A decision in the case with this id removed the page of an
    /// organisation the account owned then.
    OrganisationRemoved([u8; 16]),
    /// A decision in the case with this id removed the page of a project the
    /// account owned then.
    ProjectRemoved([u8; 16]),
    /// A decision in the case with this id removed a request to work together
    /// for what the account wrote in it.
    RequestRemoved([u8; 16]),
    /// A decision in the case with this id removed the picture, and nothing
    /// else, of the page of an organisation or a project the account owned then.
    PictureRemoved([u8; 16]),
    /// A decision in the case with this id took the topic off one of the
    /// account's posts.
    TopicRemoved([u8; 16]),
    /// A decision in the case with this id took the place off one of the
    /// account's posts.
    AreaRemoved([u8; 16]),
    /// A decision in the case with this id marked a post or story of the
    /// account as an advertisement.
    MarkedAsAd([u8; 16]),
    /// A decision in the case with this id warned the account for messages.
    MessagesWarned([u8; 16]),
    /// A decision in the case with this id suspended the account.
    AccountSuspended([u8; 16]),
    /// A decision in the case with this id closed the account.
    AccountClosed([u8; 16]),
    /// A moderator ended the suspension by the decision of the case with this id.
    SuspensionEnded([u8; 16]),
    /// A removal that no order of an authority carries any more, by its case id.
    RemovalFell([u8; 16]),
    /// A decision that staff took back, by its case id.
    DecisionTakenBack([u8; 16]),
    /// Data of the account that an authority got, by the id of its order.
    DataGiven([u8; 16]),
    /// Another account commented under the account's post with this id.
    PostCommented([u8; 33]),
    /// Staff chose the account's post with this id for a collection in Explore.
    PostCollected([u8; 33]),
    /// The review did not publish the account's comment with this id, or a
    /// moderator decided the account's appeal: the comments module says which.
    CommentDecided([u8; 33]),
    /// The story with this id mentions the account: the stories module says
    /// whose it is.
    StoryMentioned([u8; 33]),
    /// The account with this id follows the account.
    Followed([u8; 16]),
    /// The organisation with this id invited the account.
    OrganisationInvited([u8; 16]),
    /// The project with this id invited the account.
    ProjectInvited([u8; 16]),
    /// The account became the owner of the project with this id.
    ProjectOwned([u8; 16]),
    /// An organisation named the account to act for it in the project with this
    /// id.
    ProjectNamed([u8; 16]),
    /// The project with this id, of which the account is a member, goes
    /// public.
    ProjectAnnounced([u8; 16]),
    /// The project with this id, of which the account is a member, goes public
    /// with its first paid part.
    ProjectPartExpected([u8; 16]),
    /// A share of the money of the project with this id waits for the yes of the
    /// account.
    ShareOffered([u8; 16]),
    /// The account got the payment with this id.
    SupportReceived([u8; 16]),
    /// Money that the account gave with the payment with this id goes back to
    /// it.
    SupportGivenBack([u8; 16]),
    /// Money of the payment with this id, of which the account had a part, went
    /// back.
    SupportTakenBack([u8; 16]),
    /// The account could not be charged for a month of its support with this id.
    MonthlyChargeFailed([u8; 16]),
    /// The account's monthly support with this id ended.
    MonthlyEnded([u8; 16]),
    /// The account has to agree to new terms before its monthly support with
    /// this id goes on.
    MonthlyTermsChanged([u8; 16]),
    /// The commission changed that the platform takes from the account's
    /// monthly support with this id.
    MonthlyCommissionChanged([u8; 16]),
    /// The bank returned the payout with this id.
    PayoutFailed([u8; 16]),
    /// The money of the account goes to another bank account. The id is its own.
    PayoutBankChanged([u8; 16]),
    /// A new device of a member got a key of the organisation with this id.
    KeyShared([u8; 16]),
    /// Somebody else changed the account's role in the organisation with this id.
    OrganisationRoleChanged([u8; 16]),
    /// Somebody else changed the account's role in the project with this id.
    ProjectRoleChanged([u8; 16]),
    /// The project with this id has another owner, who is not the account.
    ProjectPassedOn([u8; 16]),
    /// The project with this id is archived, and somebody else did it.
    ProjectArchived([u8; 16]),
    /// The root key of the organisation with this id, of which the account was an
    /// owner or admin then, was changed.
    OrganisationKeyChanged([u8; 16]),
    /// The root key of the organisation with this id, of which the account was an
    /// owner or admin then, was replaced without the old one.
    OrganisationKeyReplaced([u8; 16]),
    /// The bank returned a payout of the organisation with this id, which the
    /// account owned then.
    OrganisationPayoutFailed([u8; 16]),
    /// Somebody stopped owning the organisation with this id, which the account
    /// owned then, and may still have a login at the payment provider.
    OrganisationLoginOpen([u8; 16]),
    /// The money of the organisation with this id, which the account owned then,
    /// goes to another bank account.
    OrganisationPayoutBankChanged([u8; 16]),
    /// The request to work together with this id asks the account.
    CollaborationRequested([u8; 16]),
    /// The other side accepted the account's request with this id.
    CollaborationAccepted([u8; 16]),
    /// The other side wrote terms for the request with this id.
    TermsWritten([u8; 16]),
    /// The other side signed terms of the request with this id.
    TermsSigned([u8; 16]),
    /// The other side submitted a draft for the request with this id.
    DraftSubmitted([u8; 16]),
    /// The other side approved a draft for the request with this id.
    DraftApproved([u8; 16]),
    /// The other side asked for changes to a draft for the request with this id.
    DraftChangesAsked([u8; 16]),
    /// A draft for the request with this id waits, and silence is a yes tomorrow.
    DraftAnswerDue([u8; 16]),
    /// The money for a part that the account delivers for the request with this
    /// id is there.
    PartPaid([u8; 16]),
    /// The money for a part of the request with this id went back.
    PartReturned([u8; 16]),
    /// The other side objected to a part that the account delivered for the
    /// request with this id.
    PartObjected([u8; 16]),
    /// Staff decided about an objection for the request with this id.
    ObjectionDecided([u8; 16]),
    /// A month of the partnership of the request with this id is over, and the
    /// account pays for it.
    MonthOver([u8; 16]),
    /// The account could not be charged for the next month of the partnership of
    /// the request with this id.
    MonthNotCharged([u8; 16]),
    /// No month follows in the partnership of the request with this id.
    PartnershipEnded([u8; 16]),
    /// A part that the account paid for, of the request with this id, is not
    /// public any more.
    PartGone([u8; 16]),
    /// An organisation added the account, who hides being its member, to the
    /// message thread of the request with this id.
    ThreadOffered([u8; 16]),
    /// The hub found no code at the website of the organisation with this id,
    /// which the account owned then.
    WebsiteUnproven([u8; 16]),
    /// The verification of the organisation with this id, which the account
    /// owned then, ended because the code was gone.
    VerificationEnded([u8; 16]),
    /// Another organisation took over the website of the organisation with this
    /// id, which the account owned then.
    WebsiteTaken([u8; 16]),
    /// The organisation with this id, of which the account was a member, is deleted.
    OrganisationDeleted([u8; 16]),
    /// The account's post with this id was taken off the organisation whose id
    /// follows it.
    PostOffOrganisation([u8; 49]),
    /// The account's post with this id was taken off the project whose id
    /// follows it.
    PostOffProject([u8; 49]),
    /// The account's story with this id was taken off the project whose id
    /// follows it.
    StoryOffProject([u8; 49]),
    /// A part that the account paid for was published: the id of the request, the
    /// key of the part, and until when the account can object, 8 bytes in big
    /// endian.
    PartLive([u8; 56]),
}

impl Subject {
    const fn kind(self) -> &'static str {
        match self {
            Self::PostRemoved(_) => "post_removed",
            Self::ReportDecided(_) => "report_decided",
            Self::CommentRemoved(_) => "comment_removed",
            Self::ComplaintDecided(_) => "complaint_decided",
            Self::StoryRemoved(_) => "story_removed",
            Self::ProfileRemoved(_) => "profile_removed",
            Self::OrganisationRemoved(_) => "organisation_removed",
            Self::ProjectRemoved(_) => "project_removed",
            Self::RequestRemoved(_) => "request_removed",
            Self::PictureRemoved(_) => "picture_removed",
            Self::TopicRemoved(_) => "topic_removed",
            Self::AreaRemoved(_) => "area_removed",
            Self::MarkedAsAd(_) => "marked_as_ad",
            Self::MessagesWarned(_) => "messages_warned",
            Self::AccountSuspended(_) => "account_suspended",
            Self::AccountClosed(_) => "account_closed",
            Self::SuspensionEnded(_) => "suspension_ended",
            Self::RemovalFell(_) => "removal_fell",
            Self::DecisionTakenBack(_) => "decision_taken_back",
            Self::DataGiven(_) => "data_given",
            Self::PostCommented(_) => "post_commented",
            Self::PostCollected(_) => COLLECTED,
            Self::CommentDecided(_) => "comment_decided",
            Self::StoryMentioned(_) => MENTIONED,
            Self::Followed(_) => "followed",
            Self::OrganisationInvited(_) => "organisation_invited",
            Self::ProjectInvited(_) => "project_invited",
            Self::ProjectOwned(_) => "project_owned",
            Self::ProjectNamed(_) => PROJECT_NAMED,
            Self::ProjectAnnounced(_) => ANNOUNCED,
            Self::ProjectPartExpected(_) => PART_EXPECTED,
            Self::ShareOffered(_) => SHARE_OFFERED,
            Self::SupportReceived(_) => "support_received",
            Self::SupportGivenBack(_) => "support_given_back",
            Self::SupportTakenBack(_) => "support_taken_back",
            Self::MonthlyChargeFailed(_) => "monthly_charge_failed",
            Self::MonthlyEnded(_) => "monthly_ended",
            Self::MonthlyTermsChanged(_) => "monthly_terms_changed",
            Self::MonthlyCommissionChanged(_) => "monthly_commission_changed",
            Self::PayoutFailed(_) => "payout_failed",
            Self::PayoutBankChanged(_) => "payout_bank_changed",
            Self::KeyShared(_) => KEY_SHARED,
            Self::OrganisationRoleChanged(_) => ORGANISATION_ROLE,
            Self::ProjectRoleChanged(_) => PROJECT_ROLE,
            Self::ProjectPassedOn(_) => PASSED_ON,
            Self::ProjectArchived(_) => ARCHIVED,
            Self::OrganisationKeyChanged(_) => "organisation_key_changed",
            Self::OrganisationKeyReplaced(_) => "organisation_key_replaced",
            Self::OrganisationPayoutFailed(_) => PAYOUT_FAILED,
            Self::OrganisationLoginOpen(_) => LOGIN_OPEN,
            Self::OrganisationPayoutBankChanged(_) => PAYOUT_BANK,
            Self::CollaborationRequested(_) => "collaboration_requested",
            Self::CollaborationAccepted(_) => ACCEPTED,
            Self::TermsWritten(_) => WRITTEN,
            Self::TermsSigned(_) => SIGNED,
            Self::DraftSubmitted(_) => DRAFT_SUBMITTED,
            Self::DraftApproved(_) => DRAFT_APPROVED,
            Self::DraftChangesAsked(_) => CHANGES_ASKED,
            Self::DraftAnswerDue(_) => ANSWER_DUE,
            Self::PartPaid(_) => PART_PAID,
            Self::PartReturned(_) => PART_RETURNED,
            Self::PartObjected(_) => PART_OBJECTED,
            Self::ObjectionDecided(_) => OBJECTION_DECIDED,
            Self::MonthOver(_) => MONTH_OVER,
            Self::MonthNotCharged(_) => MONTH_NOT_CHARGED,
            Self::PartnershipEnded(_) => PARTNERSHIP_ENDED,
            Self::PartGone(_) => PART_GONE,
            Self::PartLive(_) => PART_LIVE,
            Self::ThreadOffered(_) => "thread_offered",
            Self::WebsiteUnproven(_) => "website_unproven",
            Self::VerificationEnded(_) => "verification_ended",
            Self::WebsiteTaken(_) => "website_taken",
            Self::OrganisationDeleted(_) => "organisation_deleted",
            Self::PostOffOrganisation(_) => "post_off_organisation",
            Self::PostOffProject(_) => POST_OFF_PROJECT,
            Self::StoryOffProject(_) => STORY_OFF_PROJECT,
        }
    }

    pub(crate) fn id(&self) -> &[u8] {
        match self {
            Self::PostRemoved(id)
            | Self::ReportDecided(id)
            | Self::CommentRemoved(id)
            | Self::ComplaintDecided(id)
            | Self::StoryRemoved(id)
            | Self::ProfileRemoved(id)
            | Self::OrganisationRemoved(id)
            | Self::ProjectRemoved(id)
            | Self::RequestRemoved(id)
            | Self::PictureRemoved(id)
            | Self::TopicRemoved(id)
            | Self::AreaRemoved(id)
            | Self::MarkedAsAd(id)
            | Self::MessagesWarned(id)
            | Self::AccountSuspended(id)
            | Self::AccountClosed(id)
            | Self::SuspensionEnded(id)
            | Self::RemovalFell(id)
            | Self::DecisionTakenBack(id)
            | Self::DataGiven(id)
            | Self::Followed(id)
            | Self::OrganisationInvited(id)
            | Self::ProjectInvited(id)
            | Self::ProjectOwned(id)
            | Self::ProjectNamed(id)
            | Self::ProjectAnnounced(id)
            | Self::ProjectPartExpected(id)
            | Self::ShareOffered(id)
            | Self::SupportReceived(id)
            | Self::SupportGivenBack(id)
            | Self::SupportTakenBack(id)
            | Self::MonthlyChargeFailed(id)
            | Self::MonthlyEnded(id)
            | Self::MonthlyTermsChanged(id)
            | Self::MonthlyCommissionChanged(id)
            | Self::PayoutFailed(id)
            | Self::PayoutBankChanged(id)
            | Self::KeyShared(id)
            | Self::OrganisationRoleChanged(id)
            | Self::ProjectRoleChanged(id)
            | Self::ProjectPassedOn(id)
            | Self::ProjectArchived(id)
            | Self::OrganisationKeyChanged(id)
            | Self::OrganisationKeyReplaced(id)
            | Self::OrganisationPayoutFailed(id)
            | Self::OrganisationLoginOpen(id)
            | Self::OrganisationPayoutBankChanged(id)
            | Self::CollaborationRequested(id)
            | Self::CollaborationAccepted(id)
            | Self::TermsWritten(id)
            | Self::TermsSigned(id)
            | Self::DraftSubmitted(id)
            | Self::DraftApproved(id)
            | Self::DraftChangesAsked(id)
            | Self::DraftAnswerDue(id)
            | Self::PartPaid(id)
            | Self::PartReturned(id)
            | Self::PartObjected(id)
            | Self::ObjectionDecided(id)
            | Self::MonthOver(id)
            | Self::MonthNotCharged(id)
            | Self::PartnershipEnded(id)
            | Self::PartGone(id)
            | Self::ThreadOffered(id)
            | Self::WebsiteUnproven(id)
            | Self::VerificationEnded(id)
            | Self::WebsiteTaken(id)
            | Self::OrganisationDeleted(id) => id,
            Self::PostCommented(id)
            | Self::PostCollected(id)
            | Self::CommentDecided(id)
            | Self::StoryMentioned(id) => id,
            Self::PostOffOrganisation(id)
            | Self::PostOffProject(id)
            | Self::StoryOffProject(id) => id,
            Self::PartLive(id) => id,
        }
    }

    /// The follower it names.
    pub(crate) fn follower(&self) -> Option<AccountId> {
        if let Self::Followed(id) = self {
            return Some(AccountId::from_bytes(*id));
        }
        None
    }

    fn from_row(kind: &str, id: Vec<u8>) -> Result<Self, Failure> {
        let make = match kind {
            "post_removed" => Self::PostRemoved,
            "report_decided" => Self::ReportDecided,
            "comment_removed" => Self::CommentRemoved,
            "complaint_decided" => Self::ComplaintDecided,
            "story_removed" => Self::StoryRemoved,
            "profile_removed" => Self::ProfileRemoved,
            "organisation_removed" => Self::OrganisationRemoved,
            "project_removed" => Self::ProjectRemoved,
            "request_removed" => Self::RequestRemoved,
            "picture_removed" => Self::PictureRemoved,
            "topic_removed" => Self::TopicRemoved,
            "area_removed" => Self::AreaRemoved,
            "marked_as_ad" => Self::MarkedAsAd,
            "messages_warned" => Self::MessagesWarned,
            "account_suspended" => Self::AccountSuspended,
            "account_closed" => Self::AccountClosed,
            "suspension_ended" => Self::SuspensionEnded,
            "removal_fell" => Self::RemovalFell,
            "decision_taken_back" => Self::DecisionTakenBack,
            "data_given" => Self::DataGiven,
            "followed" => Self::Followed,
            "organisation_invited" => Self::OrganisationInvited,
            "project_invited" => Self::ProjectInvited,
            "project_owned" => Self::ProjectOwned,
            PROJECT_NAMED => Self::ProjectNamed,
            ANNOUNCED => Self::ProjectAnnounced,
            PART_EXPECTED => Self::ProjectPartExpected,
            SHARE_OFFERED => Self::ShareOffered,
            "support_received" => Self::SupportReceived,
            "support_given_back" => Self::SupportGivenBack,
            "support_taken_back" => Self::SupportTakenBack,
            "monthly_charge_failed" => Self::MonthlyChargeFailed,
            "monthly_ended" => Self::MonthlyEnded,
            "monthly_terms_changed" => Self::MonthlyTermsChanged,
            "monthly_commission_changed" => Self::MonthlyCommissionChanged,
            "payout_failed" => Self::PayoutFailed,
            "payout_bank_changed" => Self::PayoutBankChanged,
            KEY_SHARED => Self::KeyShared,
            ORGANISATION_ROLE => Self::OrganisationRoleChanged,
            PROJECT_ROLE => Self::ProjectRoleChanged,
            PASSED_ON => Self::ProjectPassedOn,
            ARCHIVED => Self::ProjectArchived,
            "organisation_key_changed" => Self::OrganisationKeyChanged,
            "organisation_key_replaced" => Self::OrganisationKeyReplaced,
            PAYOUT_FAILED => Self::OrganisationPayoutFailed,
            LOGIN_OPEN => Self::OrganisationLoginOpen,
            PAYOUT_BANK => Self::OrganisationPayoutBankChanged,
            "collaboration_requested" => Self::CollaborationRequested,
            ACCEPTED => Self::CollaborationAccepted,
            WRITTEN => Self::TermsWritten,
            SIGNED => Self::TermsSigned,
            DRAFT_SUBMITTED => Self::DraftSubmitted,
            DRAFT_APPROVED => Self::DraftApproved,
            CHANGES_ASKED => Self::DraftChangesAsked,
            ANSWER_DUE => Self::DraftAnswerDue,
            PART_PAID => Self::PartPaid,
            PART_RETURNED => Self::PartReturned,
            PART_OBJECTED => Self::PartObjected,
            OBJECTION_DECIDED => Self::ObjectionDecided,
            MONTH_OVER => Self::MonthOver,
            MONTH_NOT_CHARGED => Self::MonthNotCharged,
            PARTNERSHIP_ENDED => Self::PartnershipEnded,
            PART_GONE => Self::PartGone,
            "thread_offered" => Self::ThreadOffered,
            "website_unproven" => Self::WebsiteUnproven,
            "verification_ended" => Self::VerificationEnded,
            "website_taken" => Self::WebsiteTaken,
            "organisation_deleted" => Self::OrganisationDeleted,
            "post_off_organisation" | POST_OFF_PROJECT | STORY_OFF_PROJECT => {
                let make = match kind {
                    POST_OFF_PROJECT => Self::PostOffProject,
                    STORY_OFF_PROJECT => Self::StoryOffProject,
                    _ => Self::PostOffOrganisation,
                };
                return <[u8; 49]>::try_from(id)
                    .map(make)
                    .map_err(|_| Failure::Internal("a stored pair of ids is not 49 bytes"));
            }
            "post_commented" | COLLECTED | "comment_decided" | MENTIONED => {
                let make = match kind {
                    "post_commented" => Self::PostCommented,
                    COLLECTED => Self::PostCollected,
                    MENTIONED => Self::StoryMentioned,
                    _ => Self::CommentDecided,
                };
                return <[u8; 33]>::try_from(id)
                    .map(make)
                    .map_err(|_| Failure::Internal("a stored content id is not 33 bytes"));
            }
            PART_LIVE => {
                return <[u8; 56]>::try_from(id)
                    .map(Self::PartLive)
                    .map_err(|_| Failure::Internal("a stored part is not 56 bytes"));
            }
            _ => return Err(Failure::Internal("a stored kind is unknown")),
        };
        <[u8; 16]>::try_from(id)
            .map(make)
            .map_err(|_| Failure::Internal("a stored id is not 16 bytes"))
    }
}

/// A stored notification.
#[derive(Debug, Clone)]
pub(crate) struct Stored {
    pub(crate) seq: i64,
    pub(crate) subject: Subject,
    pub(crate) made_at: i64,
}

type Row = (i64, String, Vec<u8>, i64);

fn stored(rows: Vec<Row>) -> Result<Vec<Stored>, Failure> {
    rows.into_iter()
        .map(|(seq, kind, id, made_at)| {
            Ok(Stored {
                seq,
                subject: Subject::from_row(&kind, id)?,
                made_at,
            })
        })
        .collect()
}

/// Adds the notification of `subject` for `account`, made at `made_at`, or
/// moves the one of a post up for a later comment or collection, the one of a comment for
/// the decision of its appeal, the one of a project that is announced
/// again after its owner called it off, the one of an organisation when
/// another new device gets a key or its website lacks the code or is taken over
/// again, the one of a post that is taken off the same page again, the one of
/// a share that waits for a yes once more, the one of a role that changes again
/// or of a project that gets another owner once more, the one of a bank account for
/// payouts that changes again, and those
/// of a request for later terms and signatures, or when the account is added to
/// its thread again. Then removes what is beyond the bounds, [`ACTIVITY_KEPT`] and
/// [`KEPT`]. A redelivery changes
/// nothing. Neither does an event for an account that is neither of a person
/// nor of an organisation, or of a follower that is not active. An
/// organisation learns how many follow it, never who, so its followers make
/// none.
pub(crate) async fn add(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    subject: Subject,
    made_at: i64,
) -> Result<(), Failure> {
    let mut tx = begin_write(pool).await?;
    add_on(&mut tx, standing, account, subject, made_at).await?;
    tx.commit().await?;
    Ok(())
}

/// Gives the account that the story `story_id` mentions its notification, made
/// at `made_at`, or removes the one there is once the story mentions nobody.
/// The story's row is locked meanwhile, so a name that is taken out finds the
/// notification of it. Running it again changes nothing.
pub(crate) async fn follow_mention(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    stories: &dyn PublishedStories,
    story_id: &ContentId,
    made_at: i64,
) -> Result<(), Failure> {
    let mut tx = begin_write(pool).await?;
    if let Some(account) = stories.lock_mentioned(&mut tx, story_id).await? {
        let subject = Subject::StoryMentioned(story_id.to_bytes());
        add_on(&mut tx, standing, &account, subject, made_at).await?;
    } else {
        sqlx::query("DELETE FROM notifications.notifications WHERE kind = $1 AND subject = $2")
            .bind(MENTIONED)
            .bind(&story_id.to_bytes()[..])
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// [`add`] on the caller's transaction.
async fn add_on(
    tx: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    subject: Subject,
    made_at: i64,
) -> Result<(), Failure> {
    let mut named = vec![*account];
    named.extend(subject.follower());
    let standings = standing.lock_standing(tx, &named).await?;
    match standings.as_slice() {
        [Standing::Active] | [Standing::Active, Standing::Active] | [Standing::Organisation] => {}
        _ => return Ok(()),
    }
    let seq: i64 = sqlx::query_scalar(
        "INSERT INTO notifications.last_ids AS last (account, seq) VALUES ($1, 1)
         ON CONFLICT (account) DO UPDATE SET seq = last.seq + 1 RETURNING seq",
    )
    .bind(account.as_bytes().as_slice())
    .fetch_one(&mut *tx)
    .await?;
    let added = sqlx::query(
        "INSERT INTO notifications.notifications AS n (account, seq, kind, subject, made_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (account, kind, subject) DO UPDATE SET seq = $2, made_at = $5
         WHERE n.kind IN ('post_commented', 'post_collected', 'comment_decided', 'project_announced',
                          'project_part_expected', 'project_named', 'share_offered',
                          'organisation_role_changed', 'project_role_changed',
                          'project_passed_on',
                          'monthly_charge_failed', 'monthly_terms_changed',
                          'monthly_commission_changed', 'key_shared', 'organisation_payout_failed',
                          'organisation_login_open', 'payout_bank_changed',
                          'organisation_payout_bank_changed', 'terms_written',
                          'terms_signed', 'draft_submitted', 'draft_approved',
                          'draft_changes_asked', 'draft_answer_due', 'thread_offered',
                          'part_paid', 'part_returned', 'part_objected',
                          'objection_decided',
                          'month_over', 'month_not_charged', 'partnership_ended',
                          'part_gone',
                          'website_unproven', 'verification_ended', 'website_taken',
                          'post_off_organisation', 'post_off_project',
                          'organisation_key_changed', 'organisation_key_replaced')
             AND n.made_at < $5",
    )
    .bind(account.as_bytes().as_slice())
    .bind(seq)
    .bind(subject.kind())
    .bind(subject.id())
    .bind(made_at)
    .execute(&mut *tx)
    .await?;
    if added.rows_affected() > 0 {
        news::added(tx, account, seq).await?;
    }
    let is_frequent = FREQUENT.contains(&subject.kind());
    sqlx::query(
        "DELETE FROM notifications.notifications WHERE account = $1 AND seq IN (
             SELECT seq FROM notifications.notifications
             WHERE account = $1 AND CASE WHEN $4 THEN kind = $2 ELSE kind <> ALL($3) END
             ORDER BY seq DESC OFFSET $5)",
    )
    .bind(account.as_bytes().as_slice())
    .bind(subject.kind())
    .bind(FREQUENT)
    .bind(is_frequent)
    .bind(if is_frequent { ACTIVITY_KEPT } else { KEPT })
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// The notifications that a list leaves out once what they say has ended, of
/// the kinds of [`FREQUENT`] and [`ENDING`], with a `seq` above `newer_than`
/// and below `older_than`.
pub(crate) async fn activity(
    conn: &mut PgConnection,
    account: &AccountId,
    newer_than: i64,
    older_than: Option<i64>,
) -> Result<Vec<Stored>, Failure> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT seq, kind, subject, made_at FROM notifications.notifications
         WHERE account = $1 AND seq > $2 AND (kind = ANY($3) OR kind = ANY($5)) AND seq < $4",
    )
    .bind(account.as_bytes().as_slice())
    .bind(newer_than)
    .bind(FREQUENT)
    .bind(older_than.unwrap_or(i64::MAX))
    .bind(ENDING)
    .fetch_all(conn)
    .await?;
    stored(rows)
}

/// Up to [`PAGE`] notifications of `account` with a `seq` above
/// `newer_than`, below `older_than` and not in `without`, newest first.
pub(crate) async fn page(
    conn: &mut PgConnection,
    account: &AccountId,
    newer_than: i64,
    older_than: Option<i64>,
    without: &[i64],
) -> Result<Vec<Stored>, Failure> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT seq, kind, subject, made_at FROM notifications.notifications
         WHERE account = $1 AND seq > $2 AND seq < $3 AND seq <> ALL($5)
         ORDER BY seq DESC LIMIT $4",
    )
    .bind(account.as_bytes().as_slice())
    .bind(newer_than)
    .bind(older_than.unwrap_or(i64::MAX))
    .bind(PAGE)
    .bind(without)
    .fetch_all(conn)
    .await?;
    stored(rows)
}

/// Up to [`BATCH`] notifications of `account` with a `seq` above `after`,
/// oldest first, on the export's connection.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: i64,
) -> Result<Vec<Stored>, Failure> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT seq, kind, subject, made_at FROM notifications.notifications
         WHERE account = $1 AND seq > $2 ORDER BY seq LIMIT $3",
    )
    .bind(account.as_bytes().as_slice())
    .bind(after)
    .bind(BATCH)
    .fetch_all(conn)
    .await?;
    stored(rows)
}

/// Removes every notification of `account`, those that name it as a
/// follower, its last id, its choices about pushes, and the push targets of
/// its devices, locked in device order like every step that takes several. A second run finds
/// nothing.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    for statement in [
        "DELETE FROM notifications.notifications WHERE account = $1",
        "DELETE FROM notifications.notifications WHERE kind = 'followed' AND subject = $1",
        "DELETE FROM notifications.last_ids WHERE account = $1",
        "DELETE FROM notifications.push_choices WHERE account = $1",
        "DELETE FROM notifications.message_choices WHERE account = $1",
        "DELETE FROM notifications.quiet_hours WHERE account = $1",
        "DELETE FROM notifications.push_targets WHERE device = ANY(ARRAY(
             SELECT device FROM notifications.push_targets
             WHERE account = $1 ORDER BY device FOR UPDATE))",
    ] {
        sqlx::query(statement)
            .bind(account.as_bytes().as_slice())
            .execute(pool)
            .await?;
    }
    Ok(())
}
