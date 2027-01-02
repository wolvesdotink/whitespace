//! The routes of the notifications module, and the one by which an account
//! reads its own.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    ActingRole, AppState, LimitClass, PROBLEM_JSON, Problem, SignedRequest, limited,
    open_to_closed, reading_account, reading_member,
};

use crate::activity::{self, Known};
use crate::error::{Code, Failure};
use crate::store::{self, Stored, Subject};
use crate::{messages, news, push, quiet};

/// The reads are `account_read`, as every signed read of the caller's own
/// records. A registration has a class of its own.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(open_to_closed(limited(
            LimitClass::AccountRead,
            routes!(list_own),
        )))
        .routes(limited(LimitClass::AccountRead, routes!(push::read_push)))
        .routes(limited(
            LimitClass::PushTarget,
            routes!(push::register_push, push::remove_push),
        ))
        .routes(limited(LimitClass::PushTarget, routes!(news::choose_news)))
        .routes(limited(
            LimitClass::PushTarget,
            routes!(messages::choose_messages),
        ))
        .routes(limited(
            LimitClass::PushTarget,
            routes!(quiet::choose_quiet_hours),
        ))
}

/// What a notification points to. `kind` names what happened, and the
/// other members, which each kind names for itself, the ids to follow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum About {
    /// A moderator's decision removed one of the caller's posts. Its
    /// statement of reasons is the one with this `case_id` at
    /// `GET /moderation/statements`.
    PostRemoved {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator decided the case of one of the caller's reports. The
    /// decision is on the report with this `report_id` at
    /// `GET /moderation/reports`.
    ReportDecided {
        /// The report id, 32 lowercase hex digits.
        report_id: String,
    },
    /// A moderator's decision removed one of the caller's comments. Its
    /// statement of reasons is the one with this `case_id` at
    /// `GET /moderation/statements`.
    CommentRemoved {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator decided one of the caller's complaints. The outcome
    /// and the reasons are on the complaint with this `complaint_id` in
    /// the caller's statements or reports.
    ComplaintDecided {
        /// The complaint id, 32 lowercase hex digits.
        complaint_id: String,
    },
    /// A moderator's decision removed one of the caller's stories. Its
    /// statement of reasons is the one with this `case_id` at
    /// `GET /moderation/statements`.
    StoryRemoved {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator's decision removed the caller's profile. Its statement of
    /// reasons is the one with this `case_id` at
    /// `GET /moderation/statements`.
    ProfileRemoved {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator's decision removed the page of an organisation the caller
    /// owned then. Its statement of reasons, which an owner reads, is the one
    /// with this `case_id` at `GET /moderation/statements`.
    OrganisationRemoved {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator's decision removed the page of a project the caller owned
    /// then. Its statement of reasons, which the owner reads, is the one with
    /// this `case_id` at `GET /moderation/statements`.
    ProjectRemoved {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator's decision removed a request to work together for what the
    /// caller wrote in it. Its statement of reasons is the one with this
    /// `case_id` at `GET /moderation/statements`.
    RequestRemoved {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator's decision removed the picture, and nothing else, of the page
    /// of an organisation or a project, for who reads the decisions about it.
    /// Its statement of reasons is the one with this `case_id` at
    /// `GET /moderation/statements`.
    PictureRemoved {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator's decision took the topic off one of the caller's posts,
    /// which stays. Its statement of reasons is the one with this `case_id` at
    /// `GET /moderation/statements`.
    TopicRemoved {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator's decision took the place off one of the caller's posts,
    /// which stays. Its statement of reasons is the one with this `case_id` at
    /// `GET /moderation/statements`.
    AreaRemoved {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator's decision found that one of the caller's posts or stories is
    /// an advertisement without their label. It stays, with the platform's mark.
    /// Its statement of reasons is the one with this `case_id` at
    /// `GET /moderation/statements`.
    MarkedAsAd {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator's decision warned the caller for messages they sent. Its
    /// statement of reasons, with the messages, is the one with this
    /// `case_id` at `GET /moderation/statements`.
    MessagesWarned {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator's decision suspended the caller's account for a time.
    /// Its statement of reasons, with the end, is the one with this
    /// `case_id` at `GET /moderation/statements`.
    AccountSuspended {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator's decision closed the caller's account. Its statement of
    /// reasons is the one with this `case_id` at
    /// `GET /moderation/statements`.
    AccountClosed {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A moderator ended a suspension of the caller's account early. The
    /// statement with this `case_id` gives the reasons.
    SuspensionEnded {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// A removal of the caller's content no longer holds, since the order of an
    /// authority that it rested on does not. The statement with this `case_id`
    /// says which order.
    RemovalFell {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// Staff took back a decision about the caller's content, so it restricts
    /// nothing any more. The statement with this `case_id` gives the reasons.
    DecisionTakenBack {
        /// The case id, 32 lowercase hex digits.
        case_id: String,
    },
    /// The hub gave an authority data of the caller, for the order with this
    /// `order_id`. `GET /moderation/disclosures` says who asked, on what basis
    /// and what was given.
    DataGiven {
        /// The order id, 32 lowercase hex digits.
        order_id: String,
    },
    /// Others commented under one of the caller's posts: one notification
    /// for the post, whose `id` and `made_at` are those of the newest
    /// comment. The comments are at `GET /comments/by-post/{post_id}`.
    PostCommented {
        /// The post id, 66 lowercase hex digits.
        post_id: String,
    },
    /// Whitespace staff chose one of the caller's posts for a collection in
    /// Explore: one notification for the post, for the newest one. Which it is
    /// stands at `GET /posts/collections/mine` while it runs. The caller can
    /// take the post out at `PUT /posts/{post_id}/collections`.
    PostCollected {
        /// The post id, 66 lowercase hex digits.
        post_id: String,
    },
    /// The review sent one of the caller's comments back, held it or could
    /// not review it. The comment is the one of this post at
    /// `GET /comments/mine`, with its reason.
    CommentNotPublished {
        /// The post id, 66 lowercase hex digits.
        post_id: String,
    },
    /// A moderator decided the caller's appeal for one of their comments
    /// under this post, whatever the outcome.
    AppealDecided {
        /// The post id, 66 lowercase hex digits.
        post_id: String,
    },
    /// In the account export alone, in place of the two before: the comment,
    /// whose post and state the export's section `comments` holds, unless the
    /// comment went with its post.
    CommentDecided {
        /// The comment id, 66 lowercase hex digits.
        comment_id: String,
    },
    /// Somebody mentioned the caller in a story, which they can take their name
    /// out of at `DELETE /stories/{story_id}/mention`. The story is among those
    /// of its `account` at `GET /stories/by-account/{account}`, or with `project`
    /// among those of that project.
    StoryMentioned {
        /// The story id, 66 lowercase hex digits.
        story_id: String,
        /// Whose story it is, 32 lowercase hex digits. Absent in the account
        /// export.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account: Option<String>,
        /// The project the story is in, 32 lowercase hex digits. Absent for one
        /// on its account's page, and in the account export.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<String>,
    },
    /// Another account follows the caller.
    Followed {
        /// The follower, 32 lowercase hex digits.
        account: String,
    },
    /// An organisation invited the caller. The invitation is the one of
    /// this `organisation` at `GET /organisations/invitations`.
    OrganisationInvited {
        /// The organisation's id, 32 lowercase hex digits.
        organisation: String,
    },
    /// A project invited the caller. The invitation is the one of this
    /// `project` at `GET /projects/invitations`.
    ProjectInvited {
        /// The project's id, 32 lowercase hex digits.
        project: String,
    },
    /// The caller became the owner of a project, by a hand-over or because
    /// its owner's account was deleted. The project is at
    /// `GET /projects/{project}`.
    ProjectOwned {
        /// The project's id, 32 lowercase hex digits.
        project: String,
    },
    /// An organisation to which the caller belongs named them to act for it in a
    /// project. The client leads the person to `GET /projects/named`, which names
    /// both.
    ProjectNamed {
        /// The project's id, 32 lowercase hex digits.
        project: String,
    },
    /// Somebody else changed the caller's role in a project, whose page is at
    /// `GET /projects/{project}`. Nothing says who. Whoever became the owner reads
    /// `project_owned` instead.
    ProjectRoleChanged {
        /// The project's id, 32 lowercase hex digits.
        project: String,
        /// The role the caller has now, also after later changes: `contributor`
        /// or `admin`. Absent in the account export.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// A project of which the caller is a member has another owner, by a
    /// hand-over or because the owner's account was deleted. Its members list
    /// says who owns it.
    ProjectPassedOn {
        /// The project's id, 32 lowercase hex digits.
        project: String,
    },
    /// A project of which the caller is a member is archived for good, by its
    /// owner or because the owner's account was deleted. Nothing says which.
    ProjectArchived {
        /// The project's id, 32 lowercase hex digits.
        project: String,
    },
    /// Somebody else changed the caller's role in an organisation, or the caller
    /// became its owner because the last owner's account was deleted. Nothing
    /// says who or which. The organisation is at `GET /organisations/{id}`.
    OrganisationRoleChanged {
        /// The organisation's id, 32 lowercase hex digits.
        organisation: String,
        /// The role the caller has now, also after later changes: `member`,
        /// `editor`, `admin` or `owner`. Absent in the account export.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// A project of which the caller is a member is public, or goes public
    /// unless its owner calls it off, with the names and roles of all members.
    /// Once a paid part of it is live, the owner cannot.
    ProjectAnnounced {
        /// The project's id, 32 lowercase hex digits.
        project: String,
        /// Since when it is public, or when it goes public, in seconds since
        /// the Unix epoch. Absent in the account export.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        public_at: Option<i64>,
    },
    /// The two sides of the collaboration that made a project agreed on a price
    /// since the caller became a member. So its first paid part takes it public,
    /// with the names and roles of all members and the posts in it. Until
    /// `part_from` the caller can take theirs out or leave.
    ProjectPartExpected {
        /// The project's id, 32 lowercase hex digits.
        project: String,
        /// The day before which it does not go public by that, in seconds since
        /// the Unix epoch. Absent in the account export.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part_from: Option<i64>,
    },
    /// The owner of a project offers the caller a share of its money, which waits
    /// for their yes. It stands in `GET /payments/projects/{id}/split`, and the
    /// notification goes once the caller accepted it, has none any more or left.
    ShareOffered {
        /// The project's id, 32 lowercase hex digits.
        project: String,
    },
    /// Somebody supported the caller. The payment is the one with this id at
    /// `GET /payments/received`.
    SupportReceived {
        /// The payment's id, 32 lowercase hex digits.
        payment: String,
    },
    /// Money that the caller gave goes back to them. The payment is the one with
    /// this id at `GET /payments/support`.
    SupportGivenBack {
        /// The payment's id, 32 lowercase hex digits.
        payment: String,
    },
    /// Money of which the caller had a part went back to who gave it. The
    /// payment is the one with this id at `GET /payments/received`.
    SupportTakenBack {
        /// The payment's id, 32 lowercase hex digits.
        payment: String,
    },
    /// A month of what the caller gives could not be charged. The support is
    /// the one with this id at `GET /payments/monthly`.
    MonthlyChargeFailed {
        /// The support's id, 32 lowercase hex digits.
        support: String,
    },
    /// A monthly support of the caller ended, and not because they stopped it.
    /// `GET /payments/monthly` says why.
    MonthlyEnded {
        /// The support's id, 32 lowercase hex digits.
        support: String,
    },
    /// The terms for supporters changed. This monthly support of the caller
    /// ends before its next charge unless they agree to the new ones.
    MonthlyTermsChanged {
        /// The support's id, 32 lowercase hex digits.
        support: String,
    },
    /// The commission that the platform takes from this monthly support of the
    /// caller changed. What they pay stays the same. `GET /payments/monthly`
    /// names the new rate.
    MonthlyCommissionChanged {
        /// The support's id, 32 lowercase hex digits.
        support: String,
    },
    /// The bank returned a payout of money the caller got. The caller has to
    /// correct the bank details at the payment provider. The payouts are at
    /// `GET /payments/payouts`.
    PayoutFailed {
        /// The payout's id, 32 lowercase hex digits.
        payout: String,
    },
    /// The provider has another bank account for the caller's money than before,
    /// or a first one. Whoever has the login at the payment provider can have
    /// changed it. `GET /payments/payouts` says from when on money can go
    /// there.
    PayoutBankChanged,
    /// A new device of a member got a key of an organisation that the caller
    /// owns or is an admin of. `GET /identity/receiving-keys` lists the devices
    /// with the keys they have and since when each is there.
    KeyShared {
        /// The organisation's id, 32 lowercase hex digits.
        organisation: String,
    },
    /// The main key of an organisation that the caller owned or was an admin of
    /// was changed, with the signature of the old one. `GET
    /// /identity/root-key-changes` says who did it and when. It stays when the
    /// caller loses the role, which a thief could take from them.
    OrganisationKeyChanged {
        /// The organisation's id, 32 lowercase hex digits.
        organisation: String,
    },
    /// As `organisation_key_changed`, for a main key that took the place of a lost
    /// one without its signature. Everybody who follows the organisation is asked
    /// whether they take it.
    OrganisationKeyReplaced {
        /// The organisation's id, 32 lowercase hex digits.
        organisation: String,
    },
    /// The bank returned a payout of an organisation that the caller owns. An
    /// owner has to correct the bank details at the payment provider. The
    /// payouts are at `GET /payments/payouts` for the organisation.
    OrganisationPayoutFailed {
        /// The organisation's id, 32 lowercase hex digits.
        organisation: String,
    },
    /// As `payout_bank_changed`, for the money of an organisation that the
    /// caller owns.
    OrganisationPayoutBankChanged {
        /// The organisation's id, 32 lowercase hex digits.
        organisation: String,
    },
    /// Somebody no longer owns an organisation that the caller owns and that
    /// set up to receive money. Their login at the payment provider may still
    /// work: an owner has to change it there.
    OrganisationLoginOpen {
        /// The organisation's id, 32 lowercase hex digits.
        organisation: String,
    },
    /// Somebody asks the caller to work together. The request is the one with
    /// this id at `GET /collaborations/requests/received`.
    CollaborationRequested {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// The other side accepted a request of the caller to work together. Now
    /// either can write terms at `POST /collaborations/requests/{id}/terms`.
    CollaborationAccepted {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// The other side of a request wrote a version of the terms: one
    /// notification for the request, whose `id` and `made_at` are those of
    /// the newest one. The terms are at
    /// `GET /collaborations/requests/{id}/terms`.
    TermsWritten {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// The other side of a request signed a version of the terms: one
    /// notification for the request, as with `terms_written`.
    TermsSigned {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// The other side of a request submitted a draft of a part: one
    /// notification for the request, as with `terms_written`. The drafts are at
    /// `GET /collaborations/requests/{id}/parts`.
    DraftSubmitted {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// The other side approved a draft of the caller, or did not answer in the
    /// agreed days, so the caller may publish it. One notification for the
    /// request.
    DraftApproved {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// The other side asked for changes to a draft of the caller. One
    /// notification for the request.
    DraftChangesAsked {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// A draft waits for the answer of the caller, and a day from this
    /// notification no answer is a yes. One notification for the request.
    DraftAnswerDue {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// The money for a part that the caller delivers is there, so they can
    /// begin. One notification for the request. Where the money of each part is
    /// stands in `GET /collaborations/requests/{id}/parts`.
    PartPaid {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// The money for a part went back to the side that pays, and the hub does
    /// not say why. One notification for the request.
    PartReturned {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// The side that paid for a part that the caller delivers objected to it. The
    /// caller has seven days to answer. One notification for the request. What it
    /// says stands in `GET /collaborations/requests/{id}/parts`.
    PartObjected {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// Staff decided about an objection to a part. One notification
    /// for the request. The decision with its reason stands in
    /// `GET /collaborations/requests/{id}/parts`.
    ObjectionDecided {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// A month of a partnership that the caller pays for is over. They can object
    /// for 7 days, and silence confirms it. One notification for the request.
    /// The months stand in `GET /collaborations/requests/{id}/partnership`.
    MonthOver {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// The next month of a partnership that the caller pays for could not be
    /// charged. If that stays so, no month follows. One notification for the
    /// request.
    MonthNotCharged {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// No month follows in a partnership: the other side ended it, or the hub
    /// asks for no other, and does not say why. One notification for the request.
    PartnershipEnded {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// A part that the caller paid for is not public any more. While its seven days
    /// run the caller can object. One notification for the request. When it went
    /// stands in `GET /collaborations/requests/{id}/parts`.
    PartGone {
        /// The request's id, 32 lowercase hex digits.
        request: String,
    },
    /// A part that the caller paid for was published. Each part makes one. When it
    /// was and what became of its money stands in
    /// `GET /collaborations/requests/{id}/parts`.
    PartLive {
        /// The request's id, 32 lowercase hex digits.
        request: String,
        /// Until when the caller can object to the part, in seconds since the Unix
        /// epoch. The day in the parts counts, which can be later.
        object_until: i64,
    },
    /// An organisation added the caller to the message thread of a request, and
    /// the caller hides being its member. So they belong to the thread only once
    /// they say so at
    /// `PUT /collaborations/requests/{id}/thread/people/{account}`. Nobody else
    /// is told.
    ThreadOffered {
        /// The request's id, 32 lowercase hex digits.
        request: String,
        /// The organisation's id, 32 lowercase hex digits. Absent in the account
        /// export.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        organisation: Option<String>,
    },
    /// The hub looked and did not find the code of an organisation that the
    /// caller owns at its website or in its DNS. Unless the code comes back,
    /// the verification ends.
    WebsiteUnproven {
        /// The organisation's id, 32 lowercase hex digits.
        organisation: String,
    },
    /// The verification of an organisation that the caller owns ended, since
    /// the code was gone for two weeks. Its page is not public until an owner
    /// has the website checked again.
    VerificationEnded {
        /// The organisation's id, 32 lowercase hex digits.
        organisation: String,
    },
    /// Another organisation showed that it controls the website of an organisation
    /// that the caller owns. Its page is not public until an owner has the
    /// website checked again, or another one.
    WebsiteTaken {
        /// The id of the caller's organisation, 32 lowercase hex digits.
        organisation: String,
    },
    /// An organisation that the caller was a member of is deleted. Its name went
    /// with it, and nothing says who deleted it.
    OrganisationDeleted {
        /// The id it had, 32 lowercase hex digits.
        organisation: String,
    },
    /// An owner or admin of an organisation took a post of the caller off its
    /// page. Nothing says who. The caller says where it shows at
    /// `PUT /posts/{post_id}/pages`.
    PostOffOrganisation {
        /// The post's id, 66 lowercase hex digits.
        post_id: String,
        /// The organisation's id, 32 lowercase hex digits.
        organisation: String,
    },
    /// An owner or admin of a project took a post of the caller off it. Nothing
    /// says who. Off a project that is not public it shows nowhere until the
    /// caller says where.
    PostOffProject {
        /// The post's id, 66 lowercase hex digits.
        post_id: String,
        /// The project's id, 32 lowercase hex digits.
        project: String,
    },
    /// An owner or admin of a project took a story of the caller off it. Nothing
    /// says who. The caller alone reads it until it ends.
    StoryOffProject {
        /// The story's id, 66 lowercase hex digits.
        story_id: String,
        /// The project's id, 32 lowercase hex digits.
        project: String,
    },
}

/// One notification of the caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Notification {
    /// The notification's id, which grows with each notification of the
    /// caller, so a newer one has a higher id. Pass the highest a device
    /// has shown as `newer_than`.
    pub id: i64,
    /// When it happened, in seconds since the Unix epoch.
    pub made_at: i64,
    /// What it points to.
    pub about: About,
}

/// A page of the caller's notifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NotificationList {
    /// The notifications, newest first.
    pub notifications: Vec<Notification>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
}

/// The two ids that a post or story taken off a page is stored under.
fn content_and_page(both: &[u8; 49]) -> (String, String) {
    // 49 bytes always hold 33.
    let (content, page) = both.split_at_checked(33).unwrap_or_default();
    (hex(content), hex(page))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The answer for `stored`, with what is `known` of what it names.
pub(crate) fn view(stored: Stored, known: &Known) -> Notification {
    let role = || {
        let mut roles = known.roles.iter();
        let found = roles.find(|(subject, _)| *subject == stored.subject);
        found.map(|(_, role)| (*role).to_owned())
    };
    let about = match stored.subject {
        Subject::PostRemoved(case) => About::PostRemoved {
            case_id: hex(&case),
        },
        Subject::ReportDecided(report) => About::ReportDecided {
            report_id: hex(&report),
        },
        Subject::StoryRemoved(case) => About::StoryRemoved {
            case_id: hex(&case),
        },
        Subject::ProfileRemoved(case) => About::ProfileRemoved {
            case_id: hex(&case),
        },
        Subject::OrganisationRemoved(case) => About::OrganisationRemoved {
            case_id: hex(&case),
        },
        Subject::ProjectRemoved(case) => About::ProjectRemoved {
            case_id: hex(&case),
        },
        Subject::RequestRemoved(case) => About::RequestRemoved {
            case_id: hex(&case),
        },
        Subject::PictureRemoved(case) => About::PictureRemoved {
            case_id: hex(&case),
        },
        Subject::TopicRemoved(case) => About::TopicRemoved {
            case_id: hex(&case),
        },
        Subject::AreaRemoved(case) => About::AreaRemoved {
            case_id: hex(&case),
        },
        Subject::MarkedAsAd(case) => About::MarkedAsAd {
            case_id: hex(&case),
        },
        Subject::MessagesWarned(case) => About::MessagesWarned {
            case_id: hex(&case),
        },
        Subject::AccountSuspended(case) => About::AccountSuspended {
            case_id: hex(&case),
        },
        Subject::AccountClosed(case) => About::AccountClosed {
            case_id: hex(&case),
        },
        Subject::RemovalFell(case) => About::RemovalFell {
            case_id: hex(&case),
        },
        Subject::DecisionTakenBack(case) => About::DecisionTakenBack {
            case_id: hex(&case),
        },
        Subject::DataGiven(order) => About::DataGiven {
            order_id: hex(&order),
        },
        Subject::SuspensionEnded(case) => About::SuspensionEnded {
            case_id: hex(&case),
        },
        Subject::CommentRemoved(case) => About::CommentRemoved {
            case_id: hex(&case),
        },
        Subject::ComplaintDecided(complaint) => About::ComplaintDecided {
            complaint_id: hex(&complaint),
        },
        Subject::PostCommented(post) => About::PostCommented {
            post_id: hex(&post),
        },
        Subject::PostCollected(post) => About::PostCollected {
            post_id: hex(&post),
        },
        Subject::CommentDecided(id) => {
            let own = known
                .comments
                .iter()
                .find(|c| c.comment_id.to_bytes() == id);
            match own.map(|c| (c.on_appeal, c.post_id.to_text())) {
                Some((true, post_id)) => About::AppealDecided { post_id },
                Some((false, post_id)) => About::CommentNotPublished { post_id },
                None => About::CommentDecided {
                    comment_id: hex(&id),
                },
            }
        }
        Subject::StoryMentioned(id) => {
            let mut stories = known.mentions.iter();
            let story = stories.find(|story| story.story_id.to_bytes() == id);
            let project = story.and_then(|story| story.project);
            About::StoryMentioned {
                story_id: hex(&id),
                account: story.map(|story| hex(story.author.as_bytes())),
                project: project.map(|project| hex(project.as_bytes())),
            }
        }
        Subject::Followed(follower) => About::Followed {
            account: hex(&follower),
        },
        Subject::OrganisationInvited(organisation) => About::OrganisationInvited {
            organisation: hex(&organisation),
        },
        Subject::ProjectInvited(project) => About::ProjectInvited {
            project: hex(&project),
        },
        Subject::ProjectOwned(project) => About::ProjectOwned {
            project: hex(&project),
        },
        Subject::ProjectNamed(project) => About::ProjectNamed {
            project: hex(&project),
        },
        Subject::ProjectRoleChanged(project) => About::ProjectRoleChanged {
            project: hex(&project),
            role: role(),
        },
        Subject::ProjectPassedOn(project) => About::ProjectPassedOn {
            project: hex(&project),
        },
        Subject::ProjectArchived(project) => About::ProjectArchived {
            project: hex(&project),
        },
        Subject::OrganisationRoleChanged(organisation) => About::OrganisationRoleChanged {
            organisation: hex(&organisation),
            role: role(),
        },
        Subject::ProjectAnnounced(project) => About::ProjectAnnounced {
            project: hex(&project),
            public_at: (known.public_at.iter())
                .find(|(id, _)| *id == project)
                .map(|(_, at)| *at),
        },
        Subject::ProjectPartExpected(project) => About::ProjectPartExpected {
            project: hex(&project),
            part_from: (known.part_from.iter())
                .find(|(id, _)| *id == project)
                .map(|(_, at)| *at),
        },
        Subject::ShareOffered(project) => About::ShareOffered {
            project: hex(&project),
        },
        Subject::SupportReceived(payment) => About::SupportReceived {
            payment: hex(&payment),
        },
        Subject::SupportGivenBack(payment) => About::SupportGivenBack {
            payment: hex(&payment),
        },
        Subject::SupportTakenBack(payment) => About::SupportTakenBack {
            payment: hex(&payment),
        },
        Subject::MonthlyChargeFailed(support) => About::MonthlyChargeFailed {
            support: hex(&support),
        },
        Subject::MonthlyEnded(support) => About::MonthlyEnded {
            support: hex(&support),
        },
        Subject::MonthlyTermsChanged(support) => About::MonthlyTermsChanged {
            support: hex(&support),
        },
        Subject::MonthlyCommissionChanged(support) => About::MonthlyCommissionChanged {
            support: hex(&support),
        },
        Subject::PayoutFailed(payout) => About::PayoutFailed {
            payout: hex(&payout),
        },
        Subject::KeyShared(organisation) => About::KeyShared {
            organisation: hex(&organisation),
        },
        Subject::OrganisationKeyChanged(organisation) => About::OrganisationKeyChanged {
            organisation: hex(&organisation),
        },
        Subject::OrganisationKeyReplaced(organisation) => About::OrganisationKeyReplaced {
            organisation: hex(&organisation),
        },
        Subject::OrganisationPayoutFailed(organisation) => About::OrganisationPayoutFailed {
            organisation: hex(&organisation),
        },
        Subject::PayoutBankChanged(_) => About::PayoutBankChanged,
        Subject::OrganisationPayoutBankChanged(organisation) => {
            About::OrganisationPayoutBankChanged {
                organisation: hex(&organisation),
            }
        }
        Subject::OrganisationLoginOpen(organisation) => About::OrganisationLoginOpen {
            organisation: hex(&organisation),
        },
        Subject::CollaborationRequested(request) => About::CollaborationRequested {
            request: hex(&request),
        },
        Subject::CollaborationAccepted(request) => About::CollaborationAccepted {
            request: hex(&request),
        },
        Subject::TermsWritten(request) => About::TermsWritten {
            request: hex(&request),
        },
        Subject::TermsSigned(request) => About::TermsSigned {
            request: hex(&request),
        },
        Subject::DraftSubmitted(request) => About::DraftSubmitted {
            request: hex(&request),
        },
        Subject::DraftApproved(request) => About::DraftApproved {
            request: hex(&request),
        },
        Subject::DraftChangesAsked(request) => About::DraftChangesAsked {
            request: hex(&request),
        },
        Subject::DraftAnswerDue(request) => About::DraftAnswerDue {
            request: hex(&request),
        },
        Subject::PartPaid(request) => About::PartPaid {
            request: hex(&request),
        },
        Subject::PartReturned(request) => About::PartReturned {
            request: hex(&request),
        },
        Subject::PartObjected(request) => About::PartObjected {
            request: hex(&request),
        },
        Subject::ObjectionDecided(request) => About::ObjectionDecided {
            request: hex(&request),
        },
        Subject::MonthOver(request) => About::MonthOver {
            request: hex(&request),
        },
        Subject::MonthNotCharged(request) => About::MonthNotCharged {
            request: hex(&request),
        },
        Subject::PartnershipEnded(request) => About::PartnershipEnded {
            request: hex(&request),
        },
        Subject::PartGone(request) => About::PartGone {
            request: hex(&request),
        },
        Subject::PartLive(part) => {
            // 56 bytes always hold both.
            let (request, _) = part.split_at_checked(16).unwrap_or_default();
            let until = part.last_chunk().copied().unwrap_or_default();
            About::PartLive {
                request: hex(request),
                object_until: i64::from_be_bytes(until),
            }
        }
        Subject::ThreadOffered(request) => About::ThreadOffered {
            request: hex(&request),
            organisation: (known.offered.iter())
                .find(|(id, _)| *id == request)
                .map(|(_, organisation)| hex(organisation.as_bytes())),
        },
        Subject::WebsiteUnproven(organisation) => About::WebsiteUnproven {
            organisation: hex(&organisation),
        },
        Subject::VerificationEnded(organisation) => About::VerificationEnded {
            organisation: hex(&organisation),
        },
        Subject::WebsiteTaken(organisation) => About::WebsiteTaken {
            organisation: hex(&organisation),
        },
        Subject::OrganisationDeleted(organisation) => About::OrganisationDeleted {
            organisation: hex(&organisation),
        },
        Subject::PostOffOrganisation(both) => {
            let (post_id, organisation) = content_and_page(&both);
            About::PostOffOrganisation {
                post_id,
                organisation,
            }
        }
        Subject::PostOffProject(both) => {
            let (post_id, project) = content_and_page(&both);
            About::PostOffProject { post_id, project }
        }
        Subject::StoryOffProject(both) => {
            let (story_id, project) = content_and_page(&both);
            About::StoryOffProject { story_id, project }
        }
    };
    Notification {
        id: stored.seq,
        made_at: stored.made_at,
        about,
    }
}

/// The query value `name` as an id: decimal digits, at most 18, so it
/// fits an `i64`. `None` without one.
fn position(signed: &SignedRequest, name: &'static [u8]) -> Result<Option<i64>, Failure> {
    let values: Vec<&[u8]> = signed.query_values(name).collect();
    let value = match values.as_slice() {
        [] => return Ok(None),
        [one] => *one,
        _ => {
            return Err(Failure::Refused {
                code: Code::Malformed,
                detail: "The query names a parameter more than once.",
            });
        }
    };
    std::str::from_utf8(value)
        .ok()
        .filter(|text| {
            !text.is_empty() && text.len() <= 18 && text.bytes().all(|b| b.is_ascii_digit())
        })
        .and_then(|text| text.parse().ok())
        .map(Some)
        .ok_or(Failure::Refused {
            code: Code::InvalidCursor,
            detail: "The cursor or `newer_than` is not an id.",
        })
}

/// The caller's notifications, or those of an organisation.
///
/// With `organisation` the caller reads the list of an organisation in which
/// they are an editor, an admin or an owner. Everybody who may read it reads
/// the same list, and the hub does not record who did.
///
/// Newest first, 125 a page: what was done to the caller or decided about
/// them, each a pointer to where they read it. The kinds are
/// `post_removed`, `report_decided`, `comment_removed`,
/// `complaint_decided`, `story_removed`, `profile_removed`,
/// `organisation_removed`, `project_removed`, `request_removed`,
/// `picture_removed`, `topic_removed`, `area_removed`, `marked_as_ad`, `messages_warned`, `account_suspended`, `account_closed`,
/// `suspension_ended`, `removal_fell`, `decision_taken_back`, `data_given`, `payout_failed`, `payout_bank_changed`, `website_unproven`, `verification_ended`, `website_taken`, `organisation_deleted`,
/// `post_off_organisation`, `post_off_project`, `story_off_project`,
/// `comment_not_published`, `appeal_decided`,
/// `post_commented`, `post_collected`, `story_mentioned`, `followed`, `organisation_invited`, `project_invited`,
/// `project_owned`, `project_role_changed`, `project_passed_on`, `project_archived`,
/// `organisation_role_changed`, `project_named`, `project_announced`, `project_part_expected`, `share_offered`, `key_shared`,
/// `collaboration_requested`, `collaboration_accepted`, `terms_written`,
/// `terms_signed`, `draft_submitted`, `draft_approved`, `draft_changes_asked`,
/// `draft_answer_due`, `part_paid`, `part_returned`, `part_objected`,
/// `objection_decided`, `month_over`, `month_not_charged`, `partnership_ended`,
/// `part_gone`, `part_live`, `support_received`, `support_given_back`,
/// `support_taken_back`, `monthly_charge_failed`, `monthly_ended`,
/// `monthly_terms_changed` and `monthly_commission_changed`.
/// Those from `comment_not_published` to `part_live` are left out while the
/// comments, the mention, the follow, the invitation, the ownership, the announcement, the
/// share, the role or the request do not stand, a mention, a follow, an invitation and a request that
/// waits for an answer also while a block stands between the caller and the
/// other account. Pass `cursor` from the last page for the next. Pass `newer_than`, the highest `id` the device has shown, to get
/// only the newer ones. The hub keeps no record of what the caller read,
/// except for an account that chose pushes for news: then the first page
/// without `newer_than` notes the highest `id`, so that no push announces it.
#[utoipa::path(
    get,
    path = "/mine",
    tag = "notifications",
    params(
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
        ("newer_than" = Option<String>, Query, description = "Only notifications with a higher `id` than this one."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose notifications to read, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of the caller's notifications, newest first.", body = NotificationList),
        (status = 400, description = "`malformed`: more than one `cursor`, `newer_than` or `organisation`, or one that is no id. `invalid_cursor`: either is not an id. Or the signature header does not parse.", body = Problem, content_type = PROBLEM_JSON),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM_JSON),
        (status = 404, description = "`organisation_not_found`: the caller is no editor, admin or owner of an organisation with this id that has a voice key.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
async fn list_own(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<NotificationList>, Failure> {
    let older_than = position(&signed, b"cursor")?;
    let since = position(&signed, b"newer_than")?;
    let newer_than = since.unwrap_or(0);
    reading_account(&state, &signed, ActingRole::Editor).await?;
    let (account, below_admin) = reading_member(&state, &signed, ActingRole::Admin).await?;
    // One snapshot: a row that moves up in between is not shown unasked.
    let mut tx = ws_core::begin_read(state.pool()).await?;
    let asks = (&signed.caller().account(), below_admin.is_none());
    let list = activity::list(&state, &mut tx, &account, asks, newer_than, older_than);
    let (page, known) = list.await?;
    tx.commit().await?;
    // Only the list from its top is what a person reads. An organisation has
    // no choice, so nothing is noted of who read its list.
    if let (None, None, Some(newest)) = (older_than, since, page.first()) {
        news::shown(state.pool(), &account, newest.seq).await?;
    }
    let next_cursor = match page.last() {
        Some(last) if i64::try_from(page.len()) == Ok(store::PAGE) => Some(last.seq.to_string()),
        _ => None,
    };
    Ok(Json(NotificationList {
        notifications: page.into_iter().map(|row| view(row, &known)).collect(),
        next_cursor,
    }))
}
