//! Staff requests: how a route requires a request signed by a staff key
//! that holds a permission.
//!
//! The people who run the platform are staff, not accounts. A staff member
//! signs every request with a staff key, as `docs/protocol/staff.md`
//! describes: the canonical form and header of section 10 of
//! `docs/protocol/identity.md`, under a signing context of its own, so an
//! account's signature never passes as a staff signature and the reverse.
//!
//! A route takes a [`StaffRequest`] as its last extractor and names the
//! [`Permission`] it requires by a type of [`require`]. The extractor hands
//! the request to the [`StaffRequestVerifier`] in [`AppState`], which the
//! staff module implements, and gives the handler the verified
//! [`StaffCaller`], the body and the query the signature covers. A request
//! that is not signed by a current staff key holding the permission gets
//! the verifier's problem, and the handler never runs.
//!
//! ```
//! use axum::Json;
//! use ws_core::{Problem, StaffRequest, require};
//!
//! async fn hide(staff: StaffRequest<require::Moderate>) -> Result<Json<String>, Problem> {
//!     let reason: String = staff.json()?;
//!     Ok(Json(format!("{:?} hid it: {reason}", staff.caller().staff())))
//! }
//! ```
//!
//! As for [`SignedRequest`](crate::SignedRequest), a staff handler reads the
//! body and the query only through its `StaffRequest`.

use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;

use axum::body::Bytes;
use axum::extract::{FromRequest, Request};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sqlx::{PgConnection, PgPool};
use tracing::error;
use utoipa::ToSchema;
use ws_protocol::identity::CanonicalQuery;
use ws_protocol::{AccountId, CONTENT_ID_LEN, ContentId, KeyId};

use crate::auth::{json_body, signature_rejection};
use crate::{AppState, LookupFuture, Problem, SignableRequest, UnverifiedRequest};

macro_rules! permissions {
    ($($(#[$doc:meta])* $variant:ident = $name:literal,)*) => {
        /// What a staff member may do. The staff module maps each role to
        /// the permissions it holds; a route names the one it requires.
        // `rename_all` and not a rename on each variant: the API document
        // reads this attribute, and does not see one a macro passes in.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, ToSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum Permission {
            $($(#[$doc])* $variant,)*
        }

        impl Permission {
            /// Every permission, in declaration order.
            pub const ALL: &'static [Permission] = &[$(Permission::$variant,)*];

            /// The stable name of the permission, as answers name it.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Permission::$variant => $name,)*
                }
            }
        }

        /// The requirements a [`StaffRequest`] can name: one type for each
        /// [`Permission`], and [`AnyStaff`](require::AnyStaff).
        pub mod require {
            $(
                $(#[$doc])*
                #[derive(Debug)]
                pub struct $variant;

                impl super::Requirement for $variant {
                    const PERMISSION: Option<super::Permission> =
                        Some(super::Permission::$variant);
                }
            )*

            /// Any current staff member, whatever their roles.
            #[derive(Debug)]
            pub struct AnyStaff;

            impl super::Requirement for AnyStaff {
                const PERMISSION: Option<super::Permission> = None;
            }
        }
    };
}

permissions! {
    /// Enrol staff and give and take roles.
    ManageStaff = "manage_staff",
    /// Work the moderation queue and decide cases.
    Moderate = "moderate",
    /// See and act on infrastructure and deployments.
    OperateInfrastructure = "operate_infrastructure",
    /// Enter and correct costs, and act on payments.
    EnterCosts = "enter_costs",
    /// Read the staff log and the transparency numbers of any year.
    ReadStaffLog = "read_staff_log",
    /// Choose the posts of the collections in Explore.
    Curate = "curate",
}

/// What a [`StaffRequest`] requires: a type of [`require`].
pub trait Requirement: Send + Sync + 'static {
    /// The permission required, or `None` for any current staff member.
    const PERMISSION: Option<Permission>;
}

/// Names a staff member: 16 bytes the staff module draws at random.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StaffId([u8; 16]);

impl StaffId {
    /// Wraps 16 bytes.
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    /// The 16 bytes.
    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

/// The staff member who signed a request, and the key id of their staff
/// key.
///
/// Only ws-core builds one: [`StaffRequest`] does, from what the
/// installed [`StaffRequestVerifier`] answered. The hub installs the staff
/// module's verifier, which answers after the signature, the replay check,
/// the standing of the key and of the staff member, and the permission
/// were verified. The type cannot rule out a caller that another verifier
/// answered, so two things hold it: a boundary test lets only the staff
/// module implement the verifier and only the hub and `ws-ops` binaries
/// install one, and
/// [`StaffLog::append`] checks under the log's lock that the key and the
/// staff member are current, that the key belongs to that member, and that
/// the member holds the action's permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StaffCaller {
    staff: StaffId,
    key_id: KeyId,
}

impl StaffCaller {
    const fn new(staff: StaffId, key_id: KeyId) -> Self {
        Self { staff, key_id }
    }

    /// The staff member.
    pub fn staff(&self) -> StaffId {
        self.staff
    }

    /// The key id of the staff key that signed.
    pub fn key_id(&self) -> KeyId {
        self.key_id
    }
}

/// A future returned by [`StaffRequestVerifier::verify`]: the staff id of
/// the signer and the key id of the staff key that signed, or the problem
/// to answer with.
pub type StaffVerifyFuture<'a> =
    Pin<Box<dyn Future<Output = Result<(StaffId, KeyId), Problem>> + Send + 'a>>;

/// Checks a staff request and accepts it at most once.
///
/// The staff module implements it. An implementation performs the checks
/// of `docs/protocol/staff.md`, including the atomic replay step, and in
/// that same step checks that the key and the staff member are current
/// and that the staff member holds `permission`, if one is named. Once it
/// returns `Ok`, the request has been accepted and a copy of it never will
/// be.
pub trait StaffRequestVerifier: Send + Sync + 'static {
    /// Verifies `request` and returns who signed it with which key, or
    /// the problem to answer with. [`StaffRequest`] makes the
    /// [`StaffCaller`] from the answer.
    fn verify<'a>(
        &'a self,
        pool: &'a PgPool,
        request: UnverifiedRequest<'a>,
        permission: Option<Permission>,
    ) -> StaffVerifyFuture<'a>;
}

/// What a staff action did: the closed set of action names of the staff
/// log. A module that logs a new kind of action adds it here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StaffAction {
    /// The hub enrolled the first owner from its setting.
    EnrolFirstOwner,
    /// An owner enrolled a staff member.
    EnrolMember,
    /// An owner added a staff key to a member.
    AddKey,
    /// An owner set a member's roles.
    SetRoles,
    /// An owner revoked a staff key.
    RevokeKey,
    /// An owner revoked a member with all their keys.
    RevokeMember,
    /// A moderator opened a moderation case, which can hold a reporter's
    /// name and email address, or read the comment a case names.
    CaseRead,
    /// A moderator decided a moderation case, which closes it.
    CaseDecide,
    /// A moderator's decision of a moderation case orders the delisting
    /// of the removed post's media, which cannot be undone. The entry
    /// commits with the decision, before the hub delists.
    MediaDelist,
    /// A moderator's decision of a moderation case suspended the author of
    /// the removed content for a time.
    AccountSuspend,
    /// A moderator ended the suspension of a decided case early.
    SuspensionEnd,
    /// A member took the decision of a case back without a complaint.
    DecisionTakeBack,
    /// A moderator's decision of a moderation case set the reports of one or
    /// more of its reporters aside for a time.
    ReportsSetAside,
    /// A moderator's decision of a moderation case closed the account of
    /// the removed content's author, after an earlier suspension.
    AccountClose,
    /// The same without an earlier suspension: the moderator said that the
    /// content is so grave that no warning is due.
    AccountCloseGrave,
    /// A moderator's decision of a moderation case withheld the reported
    /// handle, and with it the profile.
    HandleRemove,
    /// A moderator's decision of a moderation case withheld the reported
    /// display name.
    DisplayNameRemove,
    /// A moderator's decision of a moderation case withheld the reported
    /// bio.
    BioRemove,
    /// A moderator's decision of a moderation case withheld the reported
    /// words of a goal.
    GoalRemove,
    /// A moderator's decision of a moderation case withheld the reported
    /// links of a profile.
    LinksRemove,
    /// A moderator's decision of a moderation case withheld the reported
    /// title of a person.
    TitleRemove,
    /// A moderator's decision of a moderation case withheld the reported
    /// legal notice of a person.
    LegalNoticeRemove,
    /// A moderator's decision of a moderation case withheld the reported
    /// picture of a page.
    PictureRemove,
    /// A moderator decided a complaint against the decision of a
    /// moderation case: it stands, or it is reversed.
    ComplaintDecide,
    /// An operator asked the operations service to reboot a server. The
    /// entry commits before the service asks the provider, so it records
    /// the request, not that the server rebooted.
    ServerReboot,
    /// A member of staff with `enter_costs` entered cost entries through
    /// the hub's route. The resource is one zero byte: the entry ids are
    /// in the ledger with the day they were entered.
    CostsEnter,
    /// An owner exported an account with the command on the hub's server,
    /// which checks no signature: the actor is who the command was told.
    /// The entry commits before the file is written.
    AccountExport,
    /// An owner deleted an account with the command on the hub's server.
    /// The actor is who the command was told, as for the export.
    AccountDelete,
    /// An owner copied what the hub keeps of a removal as terrorist content
    /// with the command on the hub's server. The entry commits before the
    /// files are written, and names the actor as for the export of an account.
    KeptExport,
    /// An owner gave what the hub keeps of such a removal a later end, with
    /// the command on the hub's server.
    KeptExtend,
    /// A member of staff with `enter_costs` asked for a refund of a payment.
    /// This and the actions below commit before the hub asks the provider.
    PaymentRefund,
    /// They noted that a failed refund is paid in another way.
    RefundSettle,
    /// They asked for a refused transfer to be sent again.
    TransferSend,
    /// They asked again for a transfer the provider refused to take back.
    TransferReverse,
    /// They held back every transfer to the recipient of a payment.
    TransfersSuspend,
    /// They let the transfers to the recipient of a payment go on.
    TransfersResume,
    /// They noted that what the hub told staff of a payment is dealt with.
    PaymentClose,
    /// A member who enters costs read the accounts of a month, which can show
    /// what one recipient got.
    BooksRead,
    /// They read an objection to a part of a collaboration, with the terms, the
    /// drafts and what both sides say.
    ObjectionRead,
    /// They decided about the money of that part. The entry commits before the hub
    /// asks the provider.
    ObjectionDecide,
    /// A moderator entered an order of an authority against content.
    OrderEnter,
    /// A moderator said that the authority has the answer to an order, or that
    /// no authority ordered it.
    OrderAnswer,
    /// A moderator changed until when an authority forbids to tell the person of
    /// its order.
    OrderSilence,
    /// A moderator said that an order of an authority no longer holds.
    OrderEnd,
    /// A moderator noted that they reported a case to the police.
    CrimeReport,
    /// An owner entered an order of an authority for information about a person.
    InformationEnter,
    /// An owner said that the authority has the answer to one, or that no
    /// authority ordered it.
    InformationAnswer,
    /// An owner changed until when an authority forbids to tell the person that
    /// it asked for information.
    InformationSilence,
    /// An owner told each person whose data was given out for such an order.
    InformationTell,
    /// An owner published the transparency numbers of a finished year.
    TransparencyPublish,
    /// An owner let the author of a removal read it, whose pictures are those
    /// that a list of known pictures knows.
    MatchTell,
    /// A moderator asked to see a picture of a case that a list of known pictures
    /// knows. The entry commits before the hub answers the picture.
    MatchView,
    /// A curator opened a collection of posts to readers.
    CollectionOpen,
    /// A curator changed the words or the end of a collection.
    CollectionEdit,
    /// A curator changed the order of the posts that stay in a collection.
    CollectionOrder,
    /// A curator ended a collection before its time.
    CollectionClose,
    /// A curator put a post into a collection.
    CollectionAdd,
    /// A curator took a post out of a collection.
    CollectionTake,
}

impl StaffAction {
    /// Every action, in declaration order.
    pub const ALL: &'static [StaffAction] = &[
        StaffAction::EnrolFirstOwner,
        StaffAction::EnrolMember,
        StaffAction::AddKey,
        StaffAction::SetRoles,
        StaffAction::RevokeKey,
        StaffAction::RevokeMember,
        StaffAction::CaseRead,
        StaffAction::CaseDecide,
        StaffAction::MediaDelist,
        StaffAction::AccountSuspend,
        StaffAction::SuspensionEnd,
        StaffAction::DecisionTakeBack,
        StaffAction::ReportsSetAside,
        StaffAction::AccountClose,
        StaffAction::AccountCloseGrave,
        StaffAction::HandleRemove,
        StaffAction::DisplayNameRemove,
        StaffAction::BioRemove,
        StaffAction::GoalRemove,
        StaffAction::LinksRemove,
        StaffAction::TitleRemove,
        StaffAction::LegalNoticeRemove,
        StaffAction::PictureRemove,
        StaffAction::ComplaintDecide,
        StaffAction::ServerReboot,
        StaffAction::CostsEnter,
        StaffAction::AccountExport,
        StaffAction::AccountDelete,
        StaffAction::KeptExport,
        StaffAction::KeptExtend,
        StaffAction::PaymentRefund,
        StaffAction::RefundSettle,
        StaffAction::TransferSend,
        StaffAction::TransferReverse,
        StaffAction::TransfersSuspend,
        StaffAction::TransfersResume,
        StaffAction::PaymentClose,
        StaffAction::BooksRead,
        StaffAction::ObjectionRead,
        StaffAction::ObjectionDecide,
        StaffAction::OrderEnter,
        StaffAction::OrderAnswer,
        StaffAction::OrderSilence,
        StaffAction::OrderEnd,
        StaffAction::CrimeReport,
        StaffAction::InformationEnter,
        StaffAction::InformationAnswer,
        StaffAction::InformationSilence,
        StaffAction::InformationTell,
        StaffAction::TransparencyPublish,
        StaffAction::MatchTell,
        StaffAction::MatchView,
        StaffAction::CollectionOpen,
        StaffAction::CollectionEdit,
        StaffAction::CollectionOrder,
        StaffAction::CollectionClose,
        StaffAction::CollectionAdd,
        StaffAction::CollectionTake,
    ];

    /// The stable name of the action, as the log stores and answers it.
    pub const fn as_str(self) -> &'static str {
        match self {
            StaffAction::EnrolFirstOwner => "enrol_first_owner",
            StaffAction::EnrolMember => "enrol_member",
            StaffAction::AddKey => "add_key",
            StaffAction::SetRoles => "set_roles",
            StaffAction::RevokeKey => "revoke_key",
            StaffAction::RevokeMember => "revoke_member",
            StaffAction::CaseRead => "case_read",
            StaffAction::CaseDecide => "case_decide",
            StaffAction::MediaDelist => "media_delist",
            StaffAction::AccountSuspend => "account_suspend",
            StaffAction::SuspensionEnd => "suspension_end",
            StaffAction::DecisionTakeBack => "decision_take_back",
            StaffAction::ReportsSetAside => "reports_set_aside",
            StaffAction::AccountClose => "account_close",
            StaffAction::AccountCloseGrave => "account_close_grave",
            StaffAction::HandleRemove => "handle_remove",
            StaffAction::DisplayNameRemove => "display_name_remove",
            StaffAction::BioRemove => "bio_remove",
            StaffAction::GoalRemove => "goal_remove",
            StaffAction::LinksRemove => "links_remove",
            StaffAction::TitleRemove => "title_remove",
            StaffAction::LegalNoticeRemove => "legal_notice_remove",
            StaffAction::PictureRemove => "picture_remove",
            StaffAction::ComplaintDecide => "complaint_decide",
            StaffAction::ServerReboot => "server_reboot",
            StaffAction::CostsEnter => "costs_enter",
            StaffAction::AccountExport => "account_export",
            StaffAction::AccountDelete => "account_delete",
            StaffAction::KeptExport => "kept_export",
            StaffAction::KeptExtend => "kept_extend",
            StaffAction::PaymentRefund => "payment_refund",
            StaffAction::RefundSettle => "refund_settle",
            StaffAction::TransferSend => "transfer_send",
            StaffAction::TransferReverse => "transfer_reverse",
            StaffAction::TransfersSuspend => "transfers_suspend",
            StaffAction::TransfersResume => "transfers_resume",
            StaffAction::PaymentClose => "payment_close",
            StaffAction::BooksRead => "books_read",
            StaffAction::ObjectionRead => "objection_read",
            StaffAction::ObjectionDecide => "objection_decide",
            StaffAction::OrderEnter => "order_enter",
            StaffAction::OrderAnswer => "order_answer",
            StaffAction::OrderSilence => "order_silence",
            StaffAction::OrderEnd => "order_end",
            StaffAction::CrimeReport => "crime_report",
            StaffAction::InformationEnter => "information_enter",
            StaffAction::InformationAnswer => "information_answer",
            StaffAction::InformationSilence => "information_silence",
            StaffAction::InformationTell => "information_tell",
            StaffAction::TransparencyPublish => "transparency_publish",
            StaffAction::MatchTell => "match_tell",
            StaffAction::MatchView => "match_view",
            StaffAction::CollectionOpen => "collection_open",
            StaffAction::CollectionEdit => "collection_edit",
            StaffAction::CollectionOrder => "collection_order",
            StaffAction::CollectionClose => "collection_close",
            StaffAction::CollectionAdd => "collection_add",
            StaffAction::CollectionTake => "collection_take",
        }
    }
}

/// What a staff action was done to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StaffResource {
    /// A staff member.
    Staff(StaffId),
    /// A staff key.
    Key(KeyId),
    /// A moderation case, by its 16-byte case id.
    Case([u8; 16]),
    /// An order of an authority, by its 16-byte order id.
    Order([u8; 16]),
    /// A server of the provider's project, by the provider's id as 8 bytes
    /// big endian.
    Server([u8; 8]),
    /// The cost ledger: one zero byte. An entry's id is text chosen by a
    /// person, and the ledger with the day they were entered says which.
    Ledger,
    /// An account.
    Account(AccountId),
    /// A payment, by its 16-byte id.
    Payment([u8; 16]),
    /// An objection to a part of a collaboration, by its 16-byte id.
    Objection([u8; 16]),
    /// A year, its four decimal digits two to a byte: 2026 is `20 26`, so the
    /// hex the log answers reads as the year.
    Year([u8; 2]),
    /// A month, the four digits of its year and the two of its own two to a
    /// byte: January 2026 is `20 26 01`.
    Month([u8; 3]),
    /// A collection of posts, by its 16-byte id.
    Collection([u8; 16]),
    /// A post in a collection, see [`collection_post`](Self::collection_post).
    CollectionPost([u8; COLLECTION_POST_LEN]),
}

/// The length of a collection's id with a post's behind it.
const COLLECTION_POST_LEN: usize = 16 + CONTENT_ID_LEN;

impl StaffResource {
    /// The post `post_id` in a collection: the collection's id, then the
    /// post's, so that the hex the log answers ends with the text of the post's id.
    pub fn collection_post(collection: &[u8; 16], post_id: &ContentId) -> Self {
        let mut id = [0; COLLECTION_POST_LEN];
        let bytes = collection.iter().copied().chain(post_id.to_bytes());
        for (slot, byte) in id.iter_mut().zip(bytes) {
            *slot = byte;
        }
        Self::CollectionPost(id)
    }

    /// The id's bytes: 16 for a staff id, a case id, an order id, an account id,
    /// a payment id, a collection id or an objection id, 49 for a post in a collection, 32 for a
    /// key id, 8 for a server, 2 for a year, 3 for a month, 1 (a zero byte) for the ledger.
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            StaffResource::Staff(staff) => staff.as_bytes(),
            StaffResource::Key(key) => key.as_bytes(),
            StaffResource::Case(id)
            | StaffResource::Order(id)
            | StaffResource::Payment(id)
            | StaffResource::Collection(id)
            | StaffResource::Objection(id) => id,
            StaffResource::CollectionPost(ids) => ids,
            StaffResource::Server(server) => server,
            StaffResource::Ledger => &[0],
            StaffResource::Year(digits) => digits,
            StaffResource::Month(digits) => digits,
            StaffResource::Account(account) => account.as_bytes(),
        }
    }
}

impl StaffAction {
    /// The permission an actor must hold for the log to take the action
    /// from them.
    pub const fn permission(self) -> Permission {
        match self {
            StaffAction::EnrolFirstOwner
            | StaffAction::EnrolMember
            | StaffAction::AddKey
            | StaffAction::SetRoles
            | StaffAction::RevokeKey
            | StaffAction::RevokeMember
            | StaffAction::AccountExport
            | StaffAction::AccountDelete
            | StaffAction::InformationEnter
            | StaffAction::InformationAnswer
            | StaffAction::InformationSilence
            | StaffAction::InformationTell
            | StaffAction::TransparencyPublish
            | StaffAction::MatchTell
            | StaffAction::KeptExport
            | StaffAction::KeptExtend => Permission::ManageStaff,
            StaffAction::OrderEnter
            | StaffAction::OrderAnswer
            | StaffAction::OrderSilence
            | StaffAction::OrderEnd
            | StaffAction::CrimeReport
            | StaffAction::CaseRead
            | StaffAction::MatchView
            | StaffAction::CaseDecide
            | StaffAction::MediaDelist
            | StaffAction::AccountSuspend
            | StaffAction::SuspensionEnd
            | StaffAction::DecisionTakeBack
            | StaffAction::ReportsSetAside
            | StaffAction::AccountClose
            | StaffAction::AccountCloseGrave
            | StaffAction::HandleRemove
            | StaffAction::DisplayNameRemove
            | StaffAction::BioRemove
            | StaffAction::GoalRemove
            | StaffAction::LinksRemove
            | StaffAction::TitleRemove
            | StaffAction::LegalNoticeRemove
            | StaffAction::PictureRemove
            | StaffAction::ComplaintDecide => Permission::Moderate,
            StaffAction::ServerReboot => Permission::OperateInfrastructure,
            StaffAction::CostsEnter
            | StaffAction::PaymentRefund
            | StaffAction::RefundSettle
            | StaffAction::TransferSend
            | StaffAction::TransferReverse
            | StaffAction::TransfersSuspend
            | StaffAction::TransfersResume
            | StaffAction::PaymentClose
            | StaffAction::BooksRead
            | StaffAction::ObjectionRead
            | StaffAction::ObjectionDecide => Permission::EnterCosts,
            StaffAction::CollectionOpen
            | StaffAction::CollectionEdit
            | StaffAction::CollectionOrder
            | StaffAction::CollectionClose
            | StaffAction::CollectionAdd
            | StaffAction::CollectionTake => Permission::Curate,
        }
    }
}

/// One entry of the staff log: what was done to which resource. The log
/// adds the actor, the time and the hash chain. An entry never holds
/// content or key material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaffLogEntry {
    /// What was done.
    pub action: StaffAction,
    /// What it was done to.
    pub resource: StaffResource,
}

/// A future returned by [`StaffLog::append`].
pub type StaffLogFuture<'a> = Pin<Box<dyn Future<Output = Result<(), Problem>> + Send + 'a>>;

/// The staff log, which the staff module implements: every staff action
/// writes one entry, on the transaction of the change it records, so the
/// entry commits with the change or not at all. An action at a provider
/// has no such transaction: [`StaffAction::ServerReboot`] records that the
/// provider was asked, commits before it is asked, and stays when the
/// provider refuses or does not answer.
pub trait StaffLog: Send + Sync + 'static {
    /// Appends `entry` with `caller`, as its [`StaffRequest`] verified
    /// them, as the actor, on `conn`, which must be inside the
    /// transaction of the change.
    ///
    /// It takes the log's lock and the staff clock's row, and holds both
    /// until that transaction ends, so every append, every change of staff
    /// and the acceptance of staff requests wait for it: staff actions run
    /// one at a time, and a module appends as the last write before its
    /// commit. Under the lock it checks again that the caller's key and
    /// the caller are current and that the caller holds the action's
    /// [`StaffAction::permission`], so a member revoked or stripped of a
    /// role since their request was accepted neither acts nor logs.
    ///
    /// # Errors
    ///
    /// `not_staff` if that check fails: the caller must then not commit.
    /// A 500 problem if the database fails.
    fn append<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        caller: StaffCaller,
        entry: StaffLogEntry,
    ) -> StaffLogFuture<'a>;

    /// The member other than `reader` who wrote `entry` last and is not
    /// revoked, and when by the staff clock, or `None` if nobody did in the
    /// last `within_secs` seconds and after the newest entry `since` on the
    /// same resource. Asked after [`append`](Self::append) in the
    /// same transaction, it misses no entry: of two members who append at
    /// the same moment, the later one finds the earlier.
    fn last_by_other<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        reader: StaffId,
        entry: StaffLogEntry,
        since: StaffAction,
        within_secs: i64,
    ) -> LookupFuture<'a, Option<(StaffId, i64)>>;

    /// As [`last_by_other`](Self::last_by_other), of any member.
    fn last_by_anyone<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        entry: StaffLogEntry,
        since: StaffAction,
        within_secs: i64,
    ) -> LookupFuture<'a, Option<(StaffId, i64)>> {
        // Ids are random, so nobody has this one.
        let nobody = StaffId::from_bytes([0; 16]);
        self.last_by_other(conn, nobody, entry, since, within_secs)
    }

    /// The members other than `staff` who hold `permission` and can sign,
    /// since neither they nor every key of theirs is revoked, in the order
    /// of their ids. Asked after [`append`](Self::append) in the same
    /// transaction, the answer holds until that transaction ends: no change
    /// of staff commits before.
    fn others_with<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        staff: StaffId,
        permission: Permission,
    ) -> LookupFuture<'a, Vec<StaffId>>;
}

/// The extractor for routes that require a staff request whose signer
/// holds the permission `R` names.
///
/// It must be the last extractor of a handler, because it reads the body.
/// The body is limited like every other body. If the state has no staff
/// verifier, it answers 500 and logs an error, and lets nothing through.
pub struct StaffRequest<R> {
    caller: StaffCaller,
    body: Bytes,
    query: CanonicalQuery,
    requirement: PhantomData<fn() -> R>,
}

impl<R> StaffRequest<R> {
    /// The staff member who signed the request.
    pub fn caller(&self) -> StaffCaller {
        self.caller
    }

    /// The body, exactly the bytes whose hash the signature covers.
    pub fn body(&self) -> &Bytes {
        &self.body
    }

    /// The body parsed as JSON, as [`SignedRequest::json`](crate::SignedRequest::json).
    ///
    /// # Errors
    ///
    /// A 400 problem with the code `malformed` if the body is not JSON of
    /// the expected shape.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, Problem> {
        json_body(&self.body)
    }

    /// The values of every query pair named `name`, decoded as the
    /// signature covers them, in the order they were sent.
    pub fn query_values<'a>(&'a self, name: &'a [u8]) -> impl Iterator<Item = &'a [u8]> + 'a {
        self.query
            .pairs()
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, value)| value.as_slice())
    }
}

impl<R> std::fmt::Debug for StaffRequest<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffRequest")
            .field("caller", &self.caller)
            .field("body_len", &self.body.len())
            .finish_non_exhaustive()
    }
}

impl<R: Requirement> FromRequest<AppState> for StaffRequest<R> {
    type Rejection = Response;

    async fn from_request(request: Request, state: &AppState) -> Result<Self, Self::Rejection> {
        let Some(verifier) = state.staff_verifier() else {
            error!("a route requires a staff request, but the app has no staff verifier");
            return Err(Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response());
        };
        let signable = SignableRequest::from_request(request, state).await?;
        let unverified = signable.unverified();
        let (staff, key_id) = verifier
            .verify(state.pool(), unverified, R::PERMISSION)
            .await
            .map_err(signature_rejection)?;
        let caller = StaffCaller::new(staff, key_id);
        // The verifier built the canonical form from this same raw query.
        let query = CanonicalQuery::parse(unverified.query).map_err(|_| {
            error!("a verified staff request has a query that does not parse");
            Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
        })?;
        Ok(Self {
            caller,
            body: signable.body().clone(),
            query,
            requirement: PhantomData,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Permission;

    #[test]
    fn a_permission_is_sent_under_its_stable_name() {
        for permission in Permission::ALL {
            assert_eq!(
                serde_json::to_value(permission).ok(),
                Some(serde_json::Value::from(permission.as_str())),
            );
        }
    }
}
