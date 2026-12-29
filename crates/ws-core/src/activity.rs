//! What one account did to another, and what became of a comment, for the
//! notifications module: the events, and whether an invitation or a request still stands.
//! That a follow or a comment does, [`FollowGraph`](crate::FollowGraph) and
//! [`PublishedComments`](crate::PublishedComments) say.

use std::any::Any;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use ws_protocol::AccountId;

use crate::usage::parse_account;
use crate::{AccountStanding, AppState, BlockCheck, Event, LookupFuture};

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

/// `comments.comment_decided`: the review did not publish a comment of
/// `writer`, or a moderator decided the writer's appeal. The comments module
/// publishes it in the transaction that records either, and none for a
/// comment that a review publishes. It names neither the post nor the
/// outcome: the notifications module asks for both through
/// [`PublishedComments::decided_comments`](crate::PublishedComments::decided_comments).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentDecided {
    /// The comment id, as 66 lowercase hex digits.
    pub comment_id: String,
    /// The comment's writer, as 32 lowercase hex digits.
    pub writer: String,
}

impl Event for CommentDecided {
    const TOPIC: &'static str = "comments.comment_decided";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.writer).into_iter().collect()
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

/// `identity.key_shared`: a device that is new on the account of a member got a
/// key of `organisation`, and `account` is an owner or admin of it, the one who
/// shared the key included. The identity module publishes one for each of them
/// in the transaction that stores the share, and none for a share that takes the
/// place of one of the same key. It does not name the device or the member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyShared {
    /// The organisation's id, as 32 lowercase hex digits.
    pub organisation: String,
    /// The owner or admin, as 32 lowercase hex digits.
    pub account: String,
}

impl Event for KeyShared {
    const TOPIC: &'static str = "identity.key_shared";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `organisations.website_unproven`: at a later look, the hub did not find
/// the code of `organisation` at its verified website, and `account` is an
/// owner. The organisations module publishes one for each of them at the first
/// look without the code, before the verification ends, and with the end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebsiteUnproven {
    /// The organisation's id, as 32 lowercase hex digits.
    pub organisation: String,
    /// The owner, as 32 lowercase hex digits.
    pub account: String,
    /// Whether the verification ended.
    pub ended: bool,
}

impl Event for WebsiteUnproven {
    const TOPIC: &'static str = "organisations.website_unproven";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `organisations.website_taken`: another organisation showed the hub that it
/// controls the website which verified `organisation`, whose page is not public
/// any more, and `account` is an owner of it. The organisations module publishes
/// one for each of them in the transaction that moves the verification. It does
/// not name the other organisation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebsiteTaken {
    /// The id of the organisation that lost its website, as 32 lowercase hex
    /// digits.
    pub organisation: String,
    /// The owner, as 32 lowercase hex digits.
    pub account: String,
}

impl Event for WebsiteTaken {
    const TOPIC: &'static str = "organisations.website_taken";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `organisations.deleted`: `organisation` is deleted, and `account` was a member
/// of it. The organisations module publishes one for each member but whoever
/// deleted it, in the transaction that deletes it, with neither its name nor who
/// did it. The outbox keeps none once each handler had it, as it names a deleted
/// account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganisationDeleted {
    /// The organisation's id, as 32 lowercase hex digits.
    pub organisation: String,
    /// The member, as 32 lowercase hex digits.
    pub account: String,
}

impl Event for OrganisationDeleted {
    const TOPIC: &'static str = "organisations.deleted";

    fn accounts(&self) -> Vec<AccountId> {
        let both = [&self.organisation, &self.account];
        both.into_iter()
            .filter_map(|id| parse_account(id))
            .collect()
    }
}

/// `organisations.role_changed`: `account` has another role in `organisation`,
/// because somebody else changed it, or because the last owner's account was
/// deleted. The organisations module publishes it in the transaction that does,
/// and none for a member who lowers their own role. It names neither the role,
/// which can change again before anybody reads of it, nor who changed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganisationRoleChanged {
    /// The organisation's id, as 32 lowercase hex digits.
    pub organisation: String,
    /// The member, as 32 lowercase hex digits.
    pub account: String,
}

impl Event for OrganisationRoleChanged {
    const TOPIC: &'static str = "organisations.role_changed";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `organisations.root_key_changed`: the root key of `organisation` is another
/// one, and `account` is an owner or admin of it, whoever changed it included.
/// The organisations module publishes one for each of them in the transaction
/// that records the change. It does not name who changed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganisationKeyChanged {
    /// The organisation's id, as 32 lowercase hex digits.
    pub organisation: String,
    /// The owner or admin, as 32 lowercase hex digits.
    pub account: String,
    /// Whether the new root key took the place of a lost one without its
    /// signature, so that everybody who follows the organisation is asked.
    pub replaced: bool,
}

impl Event for OrganisationKeyChanged {
    const TOPIC: &'static str = "organisations.root_key_changed";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `projects.place_offered`: `project` invited `account`, or made it the
/// owner, by a hand-over or because the owner's account was deleted. The
/// projects module publishes it in the transaction that writes either, and
/// none for the person who creates a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectPlaceOffered {
    /// The project's id, as 32 lowercase hex digits.
    pub project: String,
    /// The invited account or the new owner, as 32 lowercase hex digits.
    pub account: String,
    /// Whether the account is the owner now. Otherwise it is invited.
    pub owner: bool,
}

impl Event for ProjectPlaceOffered {
    const TOPIC: &'static str = "projects.place_offered";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `projects.named`: an organisation named one of its members to act for it in a
/// project. The projects module publishes it in the transaction that does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectNamed {
    /// The project's id, as 32 lowercase hex digits.
    pub project: String,
    /// The person, as 32 lowercase hex digits.
    pub account: String,
}

impl Event for ProjectNamed {
    const TOPIC: &'static str = "projects.named";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// What became of a project, for a member who did not do it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectChange {
    /// An owner or admin gave the member another role. Who becomes the owner
    /// gets [`ProjectPlaceOffered`] instead.
    Role,
    /// It has another owner, by a hand-over or because the owner's account was
    /// deleted.
    PassedOn,
    /// It is archived for good, by its owner or because the owner's account was
    /// deleted and no admin was there to follow.
    Archived,
}

/// `projects.changed`: `change` happened to `project`, of which `account` is a
/// member. The projects module publishes one for each member it concerns but
/// whoever did it, in the transaction that does it. It does not name who did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectChanged {
    /// The project's id, as 32 lowercase hex digits.
    pub project: String,
    /// The member, as 32 lowercase hex digits.
    pub account: String,
    /// What happened.
    pub change: ProjectChange,
}

impl Event for ProjectChanged {
    const TOPIC: &'static str = "projects.changed";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `projects.announced`: everyone may read `project` from a time that its
/// owner set, unless they call it off before, or that its first paid part set as
/// it went live, and `account` is a member who is named there. The projects module
/// publishes one for each member, the owner too, in the transaction that
/// announces it or takes it public, and one for who joins later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectAnnounced {
    /// The project's id, as 32 lowercase hex digits.
    pub project: String,
    /// The member, as 32 lowercase hex digits.
    pub account: String,
}

impl Event for ProjectAnnounced {
    const TOPIC: &'static str = "projects.announced";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `projects.part_expected`: terms with a price hold since now for the
/// collaboration that made `project`, so its first paid part takes it public, 7
/// days after this event at the earliest, or on the day that its owner had
/// announced if that comes first. `account` was a member before, and is neither
/// of the two sides. The projects module publishes one for each such member, in
/// the transaction of the second signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectPartExpected {
    /// The project's id, as 32 lowercase hex digits.
    pub project: String,
    /// The member, as 32 lowercase hex digits.
    pub account: String,
}

impl Event for ProjectPartExpected {
    const TOPIC: &'static str = "projects.part_expected";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `payments.support_received`: `recipient` got the payment `payment`, or it is
/// for a project, and they get a part of it or, as the owner, the fund, and are no organisation. The
/// payments module publishes it in the transaction that enters the charge. It
/// names neither the giver nor the amount: the recipient's list does, as far
/// as the giver chose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupportReceived {
    /// The payment's id, as 32 lowercase hex digits.
    pub payment: String,
    /// The account that got it, as 32 lowercase hex digits.
    pub recipient: String,
}

impl Event for SupportReceived {
    const TOPIC: &'static str = "payments.support_received";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.recipient).into_iter().collect()
    }
}

/// `payments.support_went_back`: money of the payment `payment`, which
/// `account` gave or had a part of, went back to its giver. The payments module
/// publishes one for each of them, in the transaction that enters the refund or
/// the lost dispute. It does not say why, because the reason can tell of the
/// other person: the account's list does, as far as it may.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupportWentBack {
    /// The payment's id, as 32 lowercase hex digits.
    pub payment: String,
    /// The account to tell, as 32 lowercase hex digits.
    pub account: String,
    /// Whether the account gave the money. Otherwise it had a part of it.
    pub is_giver: bool,
}

impl Event for SupportWentBack {
    const TOPIC: &'static str = "payments.support_went_back";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `payments.monthly_support_changed`: what `giver` has to know of a support
/// they give each month. The payments module publishes it in the transaction
/// that stores the change. It names neither the recipient nor an amount: the
/// giver's list does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonthlySupportChanged {
    /// The id of the support, which is that of its first payment, as 32
    /// lowercase hex digits.
    pub support: String,
    /// The account that gives it, as 32 lowercase hex digits.
    pub giver: String,
    /// What changed.
    pub change: MonthlyChange,
}

/// What changed about a support that a person gives each month.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonthlyChange {
    /// The giver could not be charged for a month.
    ChargeFailed,
    /// It ended, and the giver did not stop it.
    Ended,
    /// The hub serves other terms than the giver agreed to.
    Terms,
    /// The platform takes another commission from the months to come.
    Commission,
}

impl Event for MonthlySupportChanged {
    const TOPIC: &'static str = "payments.monthly_support_changed";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.giver).into_iter().collect()
    }
}

/// `organisations.owner_left`: somebody no longer owns `organisation`, which
/// others still own. The organisations module publishes it in the transaction that
/// ends or lowers their role, and does not say who it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnerLeft {
    /// The organisation's id, as 32 lowercase hex digits.
    pub organisation: String,
}

impl Event for OwnerLeft {
    const TOPIC: &'static str = "organisations.owner_left";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.organisation).into_iter().collect()
    }
}

/// `organisations.member_changed`: `account` holds less in `organisation` than
/// before, belongs to it no more, or hides that it does. The organisations
/// module publishes it in the transaction of the change. That may have changed
/// again when a handler runs: ask [`ActsFor`](crate::ActsFor).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberChanged {
    /// The organisation's id, as 32 lowercase hex digits.
    pub organisation: String,
    /// The person, as 32 lowercase hex digits.
    pub account: String,
}

impl Event for MemberChanged {
    const TOPIC: &'static str = "organisations.member_changed";

    fn accounts(&self) -> Vec<AccountId> {
        let both = [&self.organisation, &self.account];
        both.into_iter()
            .filter_map(|id| parse_account(id))
            .collect()
    }
}

/// `payments.former_owner_login`: somebody no longer owns `organisation` who
/// could set up how it receives money, so their login at the payment provider
/// may still work. The payments module publishes it when it hears of
/// [`OwnerLeft`], and only its owners learn of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormerOwnerLogin {
    /// The organisation's id, as 32 lowercase hex digits.
    pub organisation: String,
}

impl Event for FormerOwnerLogin {
    const TOPIC: &'static str = "payments.former_owner_login";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.organisation).into_iter().collect()
    }
}

/// The bank returned a payout of a person's or an organisation's money. Only
/// they or its owners learn of it, since they can correct the bank details at
/// the payment provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayoutFailed {
    /// The payout's id at the hub, as 32 lowercase hex digits.
    pub payout: String,
    /// The account whose money it is, as 32 lowercase hex digits.
    pub recipient: String,
}

impl Event for PayoutFailed {
    const TOPIC: &'static str = "payments.payout_failed";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.recipient).into_iter().collect()
    }
}

/// `payments.payout_bank_changed`: the money of a person or an organisation
/// goes to another bank account than before, or to a first one. The payments
/// module publishes it in the transaction that begins the wait before a payout
/// there. Who has the login at the payment provider can have changed it, so
/// they or every owner learn of it on each device and by mail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayoutBankChanged {
    /// The account whose money it is, as 32 lowercase hex digits.
    pub recipient: String,
    /// When the hub found that bank account, in Unix seconds.
    pub since: u64,
    /// Before this time nothing goes there, in Unix seconds.
    pub opens_at: u64,
}

impl Event for PayoutBankChanged {
    const TOPIC: &'static str = "payments.payout_bank_changed";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.recipient).into_iter().collect()
    }
}

/// `payments.share_offered`: the owner of `project` offers `account`, a member,
/// a share of its money that waits for their yes. The payments module publishes
/// it in the transaction that declares the share, and none for one that waited
/// before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareOffered {
    /// The project's id, as 32 lowercase hex digits.
    pub project: String,
    /// The member, as 32 lowercase hex digits.
    pub account: String,
}

impl Event for ShareOffered {
    const TOPIC: &'static str = "payments.share_offered";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// Which shares of projects' money wait for the yes of a member, and who gets
/// one. The payments module implements it.
pub trait OfferedShares: Any + Send + Sync + 'static {
    /// Those of `projects` of which `account` is a member now and in whose
    /// newest split it has a share that it did not accept. Runs in the caller's
    /// transaction and locks nothing.
    fn offered_shares<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        projects: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<[u8; 16]>>;

    /// Whether `account` is a member of `project` who accepted a share of its
    /// money, which the fund gets once they are none. Runs in the caller's
    /// transaction and locks nothing.
    fn has_share<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, bool>;
}

/// In the [`AppState`] of a hub that takes payments: what knows
/// the shares of members.
#[derive(Clone)]
pub struct ShareOffers(pub Arc<dyn OfferedShares>);

/// `collaborations.changed`: the other side of the request `request` did
/// something that `account` has to know of. The collaborations module publishes
/// it in the transaction that stores the change, and none for a repeat, for a
/// request that was declined or for one that was taken back. It does not name
/// the other side. The exceptions are [`CollaborationChange::ThreadOffered`],
/// which comes from the own side of `account`,
/// [`CollaborationChange::ObjectionDecided`], which staff did, and the two of the
/// money of a part, which the payments module publishes once its ledger has it, and what the payments module
/// publishes of the months of a partnership.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollaborationChanged {
    /// The request's id, as 32 lowercase hex digits.
    pub request: String,
    /// The side that did not cause it, or the member that a thread was offered
    /// to, as 32 lowercase hex digits.
    pub account: String,
    /// What the other side did.
    pub change: CollaborationChange,
}

/// What one side of a request to work together did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollaborationChange {
    /// It sent the request.
    Requested,
    /// It accepted the request.
    Accepted,
    /// It wrote a version of the terms.
    Written,
    /// It signed a version of the terms.
    Signed,
    /// It submitted a draft of a part.
    DraftSubmitted,
    /// It approved a draft, or did not answer in the agreed days.
    DraftApproved,
    /// It asked for changes to a draft.
    ChangesAsked,
    /// Its draft waits, and tomorrow the silence of `account` is a yes.
    AnswerDue,
    /// An organisation added `account`, who hides being its member, to the
    /// thread. They belong to it once they say so themselves.
    ThreadOffered,
    /// The money for a part that `account` delivers is there.
    PartPaid,
    /// The money for a part went back to the side that pays. Both sides hear of
    /// it, unless it came for a part that nobody was to pay any more: then only
    /// the side that pays.
    PartReturned,
    /// The side that paid for a part that `account` delivers objected to it, and
    /// `account` has seven days to answer.
    PartObjected,
    /// Staff decided about an objection. Both sides hear of it.
    ObjectionDecided,
    /// A month of the partnership that `account` pays for is over. It can
    /// object now, and silence confirms the month.
    MonthOver,
    /// The payment service could not charge `account` for the next month.
    MonthNotCharged,
    /// The other side ended the partnership, or the hub asks for no further
    /// month. Then both sides hear of it.
    PartnershipEnded,
    /// A live part that `account` paid for is not public any more, and its money
    /// can still go either way.
    PartGone,
}

impl Event for CollaborationChanged {
    const TOPIC: &'static str = "collaborations.changed";

    fn accounts(&self) -> Vec<AccountId> {
        parse_account(&self.account).into_iter().collect()
    }
}

/// `collaborations.part_live`: a part with a price was published. It comes once
/// for each part, also for one that the hub withholds from the start: nobody but
/// its author may read that, so nothing here tells it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartLive {
    /// The request's id, as 32 lowercase hex digits.
    pub request: String,
    /// The key of the part in its request, as 64 lowercase hex digits.
    pub part: String,
    /// The side that paid, as 32 lowercase hex digits.
    pub account: String,
    /// Until when it can object, in seconds since the Unix epoch.
    pub object_until: i64,
}

impl Event for PartLive {
    const TOPIC: &'static str = "collaborations.part_live";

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

/// What an account is to a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectPlace {
    /// It has an invitation it can still accept, from this account, or `None`
    /// when the hub deleted that one.
    Invited(Option<AccountId>),
    /// It owns the project.
    Owner,
    /// It is an admin of the project.
    Admin,
    /// It is a contributor to the project.
    Contributor,
    /// It is a member, in any role, and the project is archived.
    Archived,
    /// It is a person whom this organisation named to act for it there, whether
    /// or not they still belong to it.
    Named(AccountId),
    /// It is a member, in any role, and the project is public or announced to
    /// be: from this time on, in seconds since the Unix epoch.
    Announced(i64),
    /// It is a member, in any role, and the first paid part takes the project
    /// public, not before this time, in seconds since the Unix epoch.
    PartExpected(i64),
}

/// The places an account has in projects. The projects module implements it.
pub trait ProjectPlaces: Any + Send + Sync + 'static {
    /// Every [`ProjectPlace`] of `account` in the projects of `ids`. Blocks,
    /// transaction and locks are as in [`OpenInvitations::open_invitations`].
    fn project_places<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        ids: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<([u8; 16], ProjectPlace)>>;

    /// Whether `author` may post in `project` now: a member in any role may,
    /// until the project is archived. Whether everyone may read the project
    /// answers [`Pages`](crate::Pages).
    ///
    /// If so, the author stays a member and the project open to posts until
    /// the caller's transaction ends. Otherwise the call never waits for a
    /// lock, unless the author stops being one meanwhile. Call it at
    /// `READ COMMITTED`, after the locks of accounts, and before any reading of
    /// the hub clock.
    fn may_post<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        author: &'a AccountId,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, bool>;

    /// Whether only its members read `project` at this moment, and not when the
    /// caller's transaction began. The caller holds the project's lock.
    fn is_private<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, bool>;

    /// Whether `person` is an admin or the owner of `project`, also of an
    /// archived one. Locks as [`may_post`](Self::may_post).
    fn manages<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        person: &'a AccountId,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, bool>;

    /// Whether `organisation`, a member of `project`, named `person` to act for
    /// it there. It does not say whether they still belong to it: ask
    /// [`acts_in`](crate::acts_in). Takes no lock. Whoever takes a name back
    /// holds the project alone, so an answer read under
    /// [`may_post`](Self::may_post), [`manages`](Self::manages) or
    /// [`keep_names`](Self::keep_names) holds until the caller's transaction ends.
    fn named<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
        organisation: &'a AccountId,
        person: &'a AccountId,
    ) -> LookupFuture<'a, bool>;

    /// Locks `project`, if there is one, so that no organisation takes a name
    /// back there before the caller's transaction ends. Call it where
    /// [`may_post`](Self::may_post) goes, for a project whose posts `person`
    /// already moves.
    fn keep_names<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, ()>;
}

/// What an account is to a request to work together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestPlace {
    /// Somebody asked it, and the request waits for its answer.
    Asked,
    /// It is one of the two sides of a request that was accepted.
    Side,
}

/// What one side of a request to work together wrote in it: the words a case
/// about it keeps. The hub vouches for them, since the sender signs none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RequestWords {
    /// The title. Empty if the other side sent the request.
    pub title: String,
    /// The brief. Empty like the title.
    pub brief: String,
    /// The newest version of the terms that this side wrote, or null.
    pub terms: Option<RequestTermsWords>,
    /// The words of each draft of this side that the hub keeps, the oldest
    /// first: those nobody published, and those of stories that ran, which the
    /// hub keeps after the story ended. Absent without one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drafts: Vec<String>,
    /// What this side said to drafts of the other one and in an objection to a
    /// part, the oldest first. Absent without a word.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<String>,
}

/// The texts of one version of the terms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RequestTermsWords {
    /// The number of the version, from 1.
    pub number: u32,
    /// Its title.
    pub title: String,
    /// What else the sides would agree on. May be empty.
    pub agreed: String,
    /// What each part shows, in their order.
    pub parts: Vec<String>,
    /// The note beside the terms. May be empty.
    pub note: String,
}

/// A request as the other side reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedRequest {
    /// The side whose words they are.
    pub author: AccountId,
    /// The words.
    pub words: RequestWords,
    /// When that side wrote the last of them, in seconds since the Unix epoch.
    pub written_at: i64,
}

/// A request that a case names, as it is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldRequest {
    /// The number of the newest version of the terms that the side the case is
    /// about wrote, or `None` without one.
    pub newest: Option<u32>,
    /// Whether a decision withholds the request.
    pub withheld: bool,
}

/// Who belongs to the message thread of a request to work together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadPeople {
    /// The people of both sides, each once. Empty for a request that nobody
    /// accepted or that is gone.
    pub accounts: Vec<AccountId>,
    /// Whether they can write to each other now. Nobody is told why not.
    pub open: bool,
}

/// `collaborations.thread_people_changed`: somebody may belong no more to the
/// thread of `request`. The collaborations module publishes it for what it
/// decides itself. What else ends it has an event of its own, such as
/// [`MemberChanged`]. Ask [`CollaborationRequests::thread_people`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadPeopleChanged {
    /// The request, as 32 lowercase hex digits.
    pub request: String,
}

impl Event for ThreadPeopleChanged {
    const TOPIC: &'static str = "collaborations.thread_people_changed";

    fn accounts(&self) -> Vec<AccountId> {
        Vec::new()
    }
}

/// The requests to work together of an account, for the notifications module,
/// their words, for the moderation module, which keeps cases about them, and
/// the people of their threads, for the messaging module.
/// The collaborations module implements it. Every method runs on the caller's
/// connection, inside the caller's transaction, at `READ COMMITTED`. The ones
/// that lock come after [`AccountStanding::lock_standing`] and before any lock
/// of the caller's own schema.
pub trait CollaborationRequests: Any + Send + Sync + 'static {
    /// The [`RequestPlace`] of `account` in each request of `ids` that its own
    /// lists show and in which it has one. So the answer keeps to the same
    /// rules about `blocks` and about accounts that are closed or deleted.
    /// Runs in the caller's transaction and locks nothing.
    fn request_places<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        standing: &'a dyn AccountStanding,
        blocks: &'a dyn BlockCheck,
        account: &'a AccountId,
        ids: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<([u8; 16], RequestPlace)>>;

    /// What the other side than `reporter` wrote in `request`, in whatever
    /// state it is, or `None` when `reporter` is no side of it, the other side
    /// wrote nothing, a decision withholds it or it does not exist. With
    /// `lock`, both sides write no more until the caller's transaction ends.
    /// Whose words they are never changes, so a caller asks without a lock
    /// first, and then locks that account. It says nothing of blocks: whoever
    /// blocked the other side may report it.
    fn reported_request<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
        reporter: &'a AccountId,
        lock: bool,
    ) -> LookupFuture<'a, Option<ReportedRequest>>;

    /// `request` as it is now, for a moderator who reads the case about what
    /// `author` wrote in it, or `None` once it is gone. Locks nothing.
    fn held_request<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
        author: &'a AccountId,
    ) -> LookupFuture<'a, Option<HeldRequest>>;

    /// Withholds `request` for the decision of the case `case_id`, until
    /// [`lift_request`](Self::lift_request) for every case that withheld it:
    /// nobody accepts it, neither side writes or signs, and both read of it
    /// only the terms that both signed. A second call changes nothing. Returns
    /// whether the request is there.
    fn withhold_request<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool>;

    /// Lifts the withholding by the case `case_id`, once a moderator reversed
    /// that case's decision. A second call changes nothing.
    fn lift_request<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()>;

    /// Who belongs to the thread of `request` now. Locks nothing, so it can be
    /// asked under any lock, and the answer can change at once.
    fn thread_people<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, ThreadPeople>;

    /// The requests of `ids` to whose thread `account` belongs only once they
    /// say so, each with the organisation whose member they hide to be. For
    /// `account` alone: nobody else may learn of it. Locks nothing.
    fn offered_threads<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        ids: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<([u8; 16], AccountId)>>;
}
