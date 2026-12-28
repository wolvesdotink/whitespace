//! The moderation module: reports of content, the cases moderators work
//! on and their decisions, in the Postgres schema `moderation`.
//!
//! A person, with or without an account, reports a published post, a comment
//! others can see under one, a live story, or the words that an account's
//! profile or an organisation's public page shows. The report
//! opens a case for the content, or joins the open case it already has: one
//! open case per piece of content. Staff who
//! hold the permission `moderate` read the queue of open cases and each case
//! with its reports, and every case read writes an entry to the staff log
//! through [`ws_core::StaffLog`], on the route's transaction.
//!
//! A moderator decides a case once: no action, or the content is no
//! longer shown. The decision closes the case, and its staff log entry and,
//! for a removal, the event [`ws_core::PostRemoved`],
//! [`ws_core::CommentRemoved`], [`ws_core::StoryRemoved`] or
//! [`ws_core::ProfileRemoved`] commit with it. A removal withholds the post through
//! [`ws_core::PublishedPosts::withhold`], or the comment through
//! [`ws_core::PublishedComments::withhold`], or the story through
//! [`ws_core::PublishedStories::withhold`], or the profile through
//! [`ws_core::PublishedProfiles::withhold`], in the decision's
//! transaction. There a removal can also suspend the author for a time, or
//! close their account, when earlier decisions about them warrant it, through
//! [`ws_core::AccountSuspension::suspend`], with
//! the event [`ws_core::AccountSuspended`].
//!
//! Nobody else learns that a post was reported, by whom or how often: the
//! reporter's answer names only their own report, and the staff routes
//! never name a reporter's account. The author of a removed post reads the
//! statement of reasons of its removal, which names no report. A reporter
//! reads their own reports, each with the decision of its case, which
//! names no other report, the author or the moderator. Either can lodge
//! a complaint against the decision they read, which staff see in the
//! case and nobody else learns of. A moderator decides each complaint
//! once, and its complainant reads the outcome and the reasons. A reversed
//! removal lifts the withholding through
//! [`ws_core::PublishedPosts::lift`] or
//! [`ws_core::PublishedComments::lift`] in the complaint's decision, and a
//! reversed decision of no action removes the post or the comment there,
//! as a decision of a case does.
//!
//! The module asks [`ws_core::PublishedPosts`] whether a post is
//! published and whose it is, [`ws_core::PublishedComments`] whether a
//! comment is published, whose it is and under which post, and for the
//! comment a case names, and [`ws_core::AccountStanding`] whether the
//! account of a reporter, or of the writer of that comment, was deleted. It depends on no other module crate and
//! reads no other module's tables. The README holds the routes, what a
//! case holds and the decisions.
//!
//! # Routes
//!
//! | Route | What it does |
//! |---|---|
//! | `POST /moderation/reports` | The signed-in caller reports a post, a comment, a story, a profile or an organisation |
//! | `POST /moderation/open-reports` | The same without an account: the answer gives a code |
//! | `POST /moderation/open-reports/state` | The report a code stands for, with its case's decision |
//! | `POST /moderation/open-reports/complaint` | Whoever holds a code contests that decision |
//! | `GET /moderation/cases` | The open cases, the urgent ones first, then `illegal`, then the others |
//! | `GET /moderation/cases/{case_id}` | One case with its reports and its decision |
//! | `GET /moderation/cases/{case_id}/comment` | The comment a case names, in any state, or that it is gone |
//! | `GET /moderation/cases/{case_id}/story` | The story a case names, also after its end, or that it is gone |
//! | `GET /moderation/cases/{case_id}/profile` | The words a case about a profile is about, beside what it says now |
//! | `GET /moderation/cases/{case_id}/project` | The same for a project |
//! | `GET /moderation/cases/{case_id}/organisation` | The words a case about an organisation is about, beside what its page says now |
//! | `GET /moderation/cases/{case_id}/request` | The words of a request to work together a case is about, and whether it still stands |
//! | `POST /moderation/cases/{case_id}/decision` | Decides the case |
//! | `POST /moderation/cases/{case_id}/suspension-end` | Ends the suspension the decision made, before its time |
//! | `POST /moderation/cases/{case_id}/take-back` | Takes the decision back without a complaint |
//! | `POST /moderation/cases/{case_id}/notice` | An owner lets the author read a removal of a known picture |
//! | `GET /moderation/statements` | The statements of reasons about the caller's own content |
//! | `GET /moderation/held` | The caller's posts, stories and picture that wait for a person's check |
//! | `GET /moderation/reports` | The caller's own reports, each with its case's decision |
//! | `POST /moderation/complaints` | The author or a reporter contests a decision |
//! | `GET /moderation/complaints` | The open complaints, oldest first |
//! | `POST /moderation/complaints/{complaint_id}/decision` | Decides a complaint |
//! | `POST /moderation/cases/{case_id}/crime-reports` | Notes that the police were told of a case |
//! | `POST /moderation/orders` | Enters an order of an authority against content |
//! | `GET /moderation/orders` | The orders, the one entered last first |
//! | `POST /moderation/orders/{order_id}/end` | Says that an order no longer holds |
//! | `POST /moderation/information-orders` | Enters an authority's order for information |
//! | `GET /moderation/information-orders` | These orders, the one entered last first, for owners |
//! | `POST /moderation/information-orders/{order_id}/answer` | Says that one is answered, or was none |
//! | `POST /moderation/information-orders/{order_id}/silence` | Changes until when nobody may tell the person |
//! | `POST /moderation/information-orders/{order_id}/tell` | Tells the person what was given out |
//! | `GET /moderation/disclosures` | What authorities got about the caller, once they were told |
//! | `GET /moderation/transparency` | The numbers of the years the operator published, for everybody |
//! | `GET /moderation/transparency/{year}` | The numbers of any year, for staff who read the staff log |
//! | `POST /moderation/transparency/{year}` | Publishes the numbers of a finished year |

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod error;
mod export;
pub mod information;
pub mod preserved;
mod routes;
mod store;
mod transparency;

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Postgres, Transaction};
use tracing::warn;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use ws_core::{
    AccountExport, AppState, CancellationToken, ContentCases, LookupFuture, MatchedImage,
    Migration, Module, PublishedComments, PublishedPages, ShowsImage, Subscription, Task, TaskExit,
};
use ws_protocol::{AccountId, ContentId};

pub use routes::{
    AppealReceived, AuthorRecord, CaseComment, CaseCommentState, CaseDirectory, CaseList,
    CaseMessage, CaseMessages, CaseOrganisation, CaseOrganisationState, CasePictures, CasePost,
    CasePostState, CaseProfile, CaseProfileState, CaseProfileWords, CaseProject, CaseRequest,
    CaseRequestState, CaseStory, CaseStoryState, CaseSummary, CaseView, ComplaintDecisionView,
    ComplaintList, ComplaintReceived, ComplaintSummary, ComplaintView, Contact, ContentRef,
    CountedRemoval, CrimeReport, CrimeReportView, DecisionView, Disclosure, DisclosureList,
    EXPLANATION_MAX_CHARS, HeldEntry, HeldList, InformationGiven, InformationOrder,
    InformationOrderList, InformationOrderView, KnownImageView, NamedContent, NewAppeal,
    NewComplaint, NewComplaintDecision, NewDecision, NewInformationOrder, NewOpenComplaint,
    NewOrder, NewOrderEnd, NewRemoval, NewReport, NewSilence, NewSuspensionEnd, NewTakeBack, Order,
    OrderAnswer, OrderList, OrderView, OrderedContent, OtherRead, OwnMessagesReport,
    OwnOrganisationReport, OwnProfileReport, OwnProjectReport, OwnReport, OwnReportDecision,
    OwnReportList, OwnRequestReport, OwnStoryReport, ReplacingRemoval, ReportCode, ReportReceived,
    ReportView, ReportedMessage, ReporterRecord, ReviewStatement, Statement, StatementList,
    StatementMessage, StatementOrder, StatementOrganisation, StatementProject, StatementReview,
    SuspensionEnd, TakenBack, TransparencyDraft, TransparencyYear, TransparencyYears, Unfounded,
};
pub use transparency::{SMALLEST_SHOWN, Tally, TransparencyNumbers};

/// Declares a closed set stored and sent as snake case text.
///
/// The enum renames all its variants to snake case, and each `$text` must
/// be that name: the API document reads the rename on the enum, and does
/// not see one a macro passes to a variant. A test holds the two together.
macro_rules! closed_set {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $text:literal,)* }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
        #[serde(rename_all = "snake_case")]
        $(#[$doc])*
        pub enum $name {
            $($(#[$vdoc])* $variant,)*
        }

        impl $name {
            /// Every value, in declaration order.
            pub const ALL: &'static [$name] = &[$($name::$variant,)*];

            /// The value as the database stores it and answers name it.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text,)*
                }
            }

            /// The value stored as `text`, if it is one.
            pub fn parse(text: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|value| value.as_str() == text)
            }
        }
    };
}

closed_set! {
    /// What the review decided of a comment it did not publish.
    ReviewOutcome {
        /// The program held it.
        Held = "held",
        /// The program sent it back, for the writer to send in other words.
        Rephrase = "rephrase",
        /// The program could not judge it, so nobody found anything wrong.
        Unreviewable = "unreviewable",
    }
}

closed_set! {
    /// What closing an author's account rests on.
    Closing {
        /// A suspension of the account that stands and began before the case
        /// opened and before the author sent its content.
        AfterSuspension = "after_suspension",
        /// The moderator's word that the content is so grave that no warning
        /// is due.
        Grave = "grave",
    }
}

closed_set! {
    /// What a report says is wrong with the content. A proposal the owner
    /// may change, see the README.
    #[schema(as = ReportCategory)]
    Category {
        /// Violence, or a threat of it.
        ViolenceOrThreat = "violence_or_threat",
        /// Harassment of a person.
        Harassment = "harassment",
        /// Hate against a group.
        Hate = "hate",
        /// Sexual content.
        SexualContent = "sexual_content",
        /// Child sexual abuse material. A report on the ground `illegal`
        /// in this category asks for no name or email address.
        ChildSexualAbuse = "child_sexual_abuse",
        /// Self-harm or suicide.
        SelfHarm = "self_harm",
        /// Fraud or a scam.
        Fraud = "fraud",
        /// A breach of copyright, a trademark or another such right.
        IntellectualProperty = "intellectual_property",
        /// A breach of someone's privacy.
        Privacy = "privacy",
        /// Spam.
        Spam = "spam",
        /// An advertisement without the label that its author owes it. Meant
        /// for a post or a story.
        UnlabelledAd = "unlabelled_ad",
        /// Anything else.
        Other = "other",
    }
}

impl Category {
    /// Whether the queue puts a case with a report in this category before
    /// all others: child sexual abuse, and what can threaten a person's life
    /// or safety. It says what a reporter chose, never what the content is.
    /// The README says how the choice meets article 18 of the Digital
    /// Services Act.
    pub const fn urgent(self) -> bool {
        match self {
            Category::ChildSexualAbuse | Category::ViolenceOrThreat | Category::SelfHarm => true,
            Category::Harassment
            | Category::Hate
            | Category::SexualContent
            | Category::Fraud
            | Category::IntellectualProperty
            | Category::Privacy
            | Category::Spam
            | Category::UnlabelledAd
            | Category::Other => false,
        }
    }
}

closed_set! {
    /// Why the reporter holds the content to be wrong.
    Ground {
        /// The reporter holds the content to be illegal: the report is a
        /// notice of article 16 of the Digital Services Act.
        Illegal = "illegal",
        /// The reporter holds the content to break the guideline.
        Guideline = "guideline",
    }
}

closed_set! {
    /// Where a case stands.
    CaseState {
        /// No decision yet.
        Open = "open",
        /// A moderator decided the case.
        Closed = "closed",
    }
}

closed_set! {
    /// What a moderator decided of the content. Suspending the author, or
    /// closing their account, is a part of a removal.
    Outcome {
        /// The content stays as it is.
        NoAction = "no_action",
        /// The content is no longer shown.
        Removed = "removed",
        /// The post stays, without the topic its author gave it.
        TopicRemoved = "topic_removed",
        /// The post stays, without the place its author said it is about.
        AreaRemoved = "area_removed",
        /// The post or story stays, with the hub's mark that it is an
        /// advertisement without its author's label.
        MarkedAsAd = "marked_as_ad",
        /// A case of messages: the hub cannot take them back, and tells their
        /// author that they broke the law or a rule.
        Warned = "warned",
        /// An appeal case: the reviewer was wrong and the comment is
        /// published.
        AppealUpheld = "appeal_upheld",
        /// An appeal case: the reviewer's verdict stands.
        AppealRejected = "appeal_rejected",
    }
}

closed_set! {
    /// What became of a piece of content that an order of an authority names.
    OrderEffect {
        /// It has no case: it was not public when the order was entered, and no
        /// removal of ours withheld it. Members of a private project can still
        /// read it.
        NoCase = "no_case",
        /// Its case is open.
        Undecided = "undecided",
        /// We removed it once the order was here, also on a reporter's complaint
        /// against a decision not to.
        Removed = "removed",
        /// Our own removal withholds it, from before the order was entered or after
        /// it ended.
        RemovedBefore = "removed_before",
        /// It was gone before we decided to remove it.
        Gone = "gone",
        /// We removed it, and show it again: a complaint was right, or no order
        /// that it was removed for holds any more.
        ShownAgain = "shown_again",
        /// We did not follow the order.
        NotFollowed = "not_followed",
    }
}

closed_set! {
    /// Why an order of an authority no longer holds.
    OrderEnded {
        /// The authority or a court withdrew it.
        Withdrawn = "withdrawn",
        /// The authority of our own country, or a court, found that it breaks
        /// the law.
        ViolationFound = "violation_found",
    }
}

closed_set! {
    /// What an order of an authority against content rests on.
    OrderKind {
        /// Terrorist content, by article 3 of Regulation (EU) 2021/784: within
        /// one hour of the receipt.
        Terrorist = "terrorist",
        /// Other content, by article 9 of the Digital Services Act.
        Content = "content",
    }
}

closed_set! {
    /// Why a moderator does not follow an order of an authority. All but
    /// `not_an_order` are for an authority to read.
    NotFollowed {
        /// The content was gone before.
        Gone = "gone",
        /// The order has errors.
        Errors = "errors",
        /// The order does not say enough to follow it.
        Unclear = "unclear",
        /// It cannot be followed, for a reason that is not ours.
        Impossible = "impossible",
        /// An owner answers it, such as an order that holds in one country
        /// alone.
        Owner = "owner",
        /// No authority ordered this: the mail was forged, or the entry a
        /// mistake.
        NotAnOrder = "not_an_order",
    }
}

closed_set! {
    /// What started a case.
    StartedBy {
        /// A report of a person.
        Report = "report",
        /// An appeal of the comment's writer against the reviewer.
        Appeal = "appeal",
        /// An order of an authority.
        Order = "order",
        /// A list of known pictures of child abuse that knows a picture of the
        /// content.
        Scan = "scan",
    }
}

closed_set! {
    /// How far a decision reaches.
    Reach {
        /// The whole platform, in every country.
        Platform = "platform",
    }
}

closed_set! {
    /// Who lodged a complaint against a decision.
    Party {
        /// The author of the content the decision restricted.
        Author = "author",
        /// A reporter of the decision's case.
        Reporter = "reporter",
    }
}

/// Whether the person who reads a decision can contest it through the
/// platform (article 20 of the Digital Services Act). Out-of-court
/// settlement and the courts stay open whatever this says; a client names
/// them itself, since the hub sends nothing for them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Complaint {
    /// The reader can lodge a complaint at `POST /moderation/complaints`, or
    /// with the code of a report without an account at
    /// `POST /moderation/open-reports/complaint`. The hub takes it at any
    /// time.
    Possible,
    /// The platform does not take a complaint about this decision from the
    /// reader: an appeal's decision, which the appeal itself was the complaint
    /// against the review, one about a post or a story that they published for
    /// an organisation, whose owners and admins complain, or one of the review
    /// about a comment that is gone.
    NotAvailable,
    /// The hub received the reader's complaint, and no moderator has
    /// decided it yet.
    Lodged {
        /// The complaint id, 32 lowercase hex digits, as the confirmation
        /// gave it.
        complaint_id: String,
        /// When the hub received the complaint, in seconds since the Unix
        /// epoch.
        lodged_at: i64,
    },
    /// A moderator decided the reader's complaint. The decision is final
    /// on the platform: one complaint per person and decision.
    Decided {
        /// The complaint id, 32 lowercase hex digits, as the confirmation
        /// gave it.
        complaint_id: String,
        /// When the hub received the complaint, in seconds since the Unix
        /// epoch.
        lodged_at: i64,
        /// Whether the decision stands or was reversed.
        outcome: ComplaintOutcome,
        /// When the moderator decided the complaint, in seconds since the
        /// Unix epoch.
        decided_at: i64,
        /// The moderator's reasons, plain text as they wrote it.
        reasons: String,
    },
}

closed_set! {
    /// What a moderator decided of a complaint.
    ComplaintOutcome {
        /// The complaint does not show the decision wrong: it stands.
        Upheld = "upheld",
        /// The complaint shows the decision wrong: it is reversed, and a
        /// removal no longer withholds the post.
        Reversed = "reversed",
        /// The decision stands, and the reporter who complained did not send a
        /// manifestly unfounded report: what followed for them is lifted.
        UnfoundedLifted = "unfounded_lifted",
    }
}

closed_set! {
    /// What follows for a reporter whose report is manifestly unfounded.
    UnfoundedMeasure {
        /// Nothing yet: it counts towards a warning.
        Counted = "counted",
        /// They are warned that the hub can set their reports aside.
        Warned = "warned",
        /// The hub takes no report of theirs for a time, but in an urgent
        /// category.
        SetAside = "set_aside",
    }
}

closed_set! {
    /// Some of what a transparency report asks for and the hub does not count.
    NotCounted {
        /// Orders of authorities, in a year published before the hub counted them.
        AuthorityOrders = "authority_orders",
        /// Pictures, videos and sounds the hub's own check refused.
        MediaChecks = "media_checks",
        /// Reports of trusted flaggers, which the hub does not tell apart.
        TrustedFlaggers = "trusted_flaggers",
        /// Disputes before an out-of-court body.
        OutOfCourtDisputes = "out_of_court_disputes",
        /// The people who use the hub each month.
        MonthlyUsers = "monthly_users",
        /// How often the automated means are right and how often wrong.
        AutomationAccuracy = "automation_accuracy",
    }
}

closed_set! {
    /// What kind of content a case names.
    ContentKind {
        /// A post, named by its author and its post id.
        Post = "post",
        /// A comment, named by its writer and its comment id, with the
        /// post it stands under.
        Comment = "comment",
        /// A story, named by its author and its story id.
        Story = "story",
        /// The profile of its author, by the words it had when the case
        /// opened.
        Profile = "profile",
        /// An organisation, by the words its page had when the case opened.
        Organisation = "organisation",
        /// A project, by the words its page had when the case opened.
        Project = "project",
        /// What one side wrote in a request to work together, by the words it
        /// had when the case opened.
        Request = "request",
        /// Messages that its author sent to a conversation, as a member of it
        /// handed them over.
        Messages = "messages",
    }
}

/// Bytes as lowercase hex digits.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The module's answer to the modules that own content: what its cases need.
#[derive(Debug, Clone, Copy, Default)]
pub struct Cases;

impl ContentCases for Cases {
    fn needed<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content_ids: &'a [ContentId],
        deleted: bool,
    ) -> LookupFuture<'a, Vec<(ContentId, [u8; 16])>> {
        Box::pin(store::needed(conn, content_ids, deleted))
    }

    fn needed_pictures<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        pictures: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<ContentId>> {
        Box::pin(store::needed_pictures(conn, pictures))
    }

    fn hold<'a>(
        &'a self,
        state: &'a AppState,
        tx: &'a mut Transaction<'static, Postgres>,
        content: ShowsImage,
        account: &'a AccountId,
        matched: &'a [MatchedImage],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            let with = routes::restrictions(state).map_err(error::lookup)?;
            store::hold(tx, &with, content, account, matched)
                .await
                .map_err(error::lookup)
        })
    }

    fn told<'a>(&'a self, conn: &'a mut PgConnection, case_id: [u8; 16]) -> LookupFuture<'a, bool> {
        Box::pin(async move { Ok(store::told(conn, case_id).await?) })
    }

    fn story_removed<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        story: &'a ContentId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move { Ok(store::story_removed(conn, story).await?) })
    }

    fn removed_for_good<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content: &'a ContentId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move { Ok(store::removed_for_good(conn, content).await?) })
    }
}

/// Those of `ids` that a case still needs as the sealed photo of a reported
/// message. The hub's own storage keeps them, for nobody but the moderators,
/// also when the lease of their sender ended. A plain read on `conn`.
///
/// # Errors
///
/// The error of the database.
pub async fn photos_needed(
    conn: &mut PgConnection,
    ids: &[ContentId],
) -> Result<Vec<ContentId>, sqlx::Error> {
    store::photos_needed(conn, ids).await
}

/// How long the hub keeps the name and email address of a report of illegal
/// content after the last decision about it. The worker sets it in the app's
/// state, and without one the default holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContactRetention {
    days: u32,
}

impl ContactRetention {
    /// The fewest days, and the default: as long as a complaint against the
    /// decision must be possible.
    pub const MIN_DAYS: u32 = store::COMPLAINT_DAYS;
    /// The most days: ten years.
    pub const MAX_DAYS: u32 = 3650;

    /// `days`, or `None` for a number outside the limits.
    pub fn from_days(days: u32) -> Option<Self> {
        (Self::MIN_DAYS..=Self::MAX_DAYS)
            .contains(&days)
            .then_some(Self { days })
    }
}

impl Default for ContactRetention {
    fn default() -> Self {
        Self {
            days: Self::MIN_DAYS,
        }
    }
}

/// How long at most the author of a removal reads nothing of it whose pictures
/// are those that a list of known pictures knows, so that the police can act.
pub const NOTICE_WAITS_SECS: i64 = 28 * 86_400;

/// One round of the task: clears the name and email address of the reports
/// whose [`ContactRetention`] is over, and returns how many. Also forgets who
/// owned an organisation at a removal that can no longer be contested, and drops
/// reported messages that no decision needs any more. Lets what a removal of
/// terrorist content kept go once its time is over, and lets the authors read the removals that waited for [`NOTICE_WAITS_SECS`]. The worker
/// runs it every hour.
///
/// # Errors
///
/// A description fit for a log, which names no report and no person.
pub async fn clear_contacts_now(state: &AppState) -> Result<u64, String> {
    let keep = state
        .extension::<ContactRetention>()
        .copied()
        .unwrap_or_default();
    store::clear_owners(state.pool())
        .await
        .map_err(|failure| error::loggable(&failure))?;
    let with = routes::restrictions(state).map_err(|failure| error::loggable(&failure))?;
    store::tell_due(state.pool(), &with)
        .await
        .map_err(|failure| error::loggable(&failure))?;
    let delisting = state.media_delisting().ok_or("no delist list is wired")?;
    store::clear_preserved(state.pool(), delisting)
        .await
        .map_err(|failure| error::loggable(&failure))?;
    store::drop_unneeded(state.pool())
        .await
        .map_err(|failure| error::loggable(&failure))?;
    store::clear_contacts(state.pool(), i64::from(keep.days).saturating_mul(86_400))
        .await
        .map_err(|failure| error::loggable(&failure))
}

async fn clear_contacts(state: AppState, shutdown: CancellationToken) -> TaskExit {
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            round = clear_contacts_now(&state) => if let Err(why) = round {
                warn!(why, "moderation: clearing reporters' contact data failed");
            },
        }
        tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            () = tokio::time::sleep(Duration::from_secs(3600)) => {}
        }
    }
}

/// The moderation module.
pub struct Moderation {
    export: export::ReportsExport,
}

impl Moderation {
    /// The module. In its export, which has no [`AppState`], `organisations`
    /// and `projects` say whose pages the account owns, and `comments` what the
    /// review decided of its comments.
    pub fn new(
        organisations: impl PublishedPages,
        projects: impl PublishedPages,
        comments: impl PublishedComments,
    ) -> Self {
        Self {
            export: export::ReportsExport {
                comments: Arc::new(comments),
                organisations: Arc::new(organisations),
                projects: Arc::new(projects),
            },
        }
    }
}

impl Module for Moderation {
    fn name(&self) -> &'static str {
        "moderation"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(
                1,
                "moderation",
                include_str!("../migrations/0001_moderation.sql"),
            ),
            Migration::new(
                2,
                "decisions",
                include_str!("../migrations/0002_decisions.sql"),
            ),
            Migration::new(
                3,
                "the choice to delist media",
                include_str!("../migrations/0003_delist_media.sql"),
            ),
            Migration::new(
                4,
                "whether a decision withheld its post",
                include_str!("../migrations/0004_withheld.sql"),
            ),
            Migration::new(
                5,
                "the cases of an author",
                include_str!("../migrations/0005_statements.sql"),
            ),
            Migration::new(
                6,
                "complaints against a decision",
                include_str!("../migrations/0006_complaints.sql"),
            ),
            Migration::new(
                7,
                "decisions of complaints",
                include_str!("../migrations/0007_complaint_decisions.sql"),
            ),
            Migration::new(
                8,
                "removals on a reporter's complaint",
                include_str!("../migrations/0008_reporter_reversals.sql"),
            ),
            Migration::new(
                9,
                "cases of comments",
                include_str!("../migrations/0009_comment_cases.sql"),
            ),
            Migration::new(
                10,
                "comment appeals against the reviewer",
                include_str!("../migrations/0010_appeals.sql"),
            ),
            Migration::new(
                11,
                "cases of deleted accounts",
                include_str!("../migrations/0011_deleted_author.sql"),
            ),
            Migration::new(
                12,
                "cases of stories",
                include_str!("../migrations/0012_story_cases.sql"),
            ),
            Migration::new(
                13,
                "cases of profiles",
                include_str!("../migrations/0013_profile_cases.sql"),
            ),
            Migration::new(
                14,
                "decisions that suspend",
                include_str!("../migrations/0014_suspensions.sql"),
            ),
            Migration::new(
                15,
                "reports without an account",
                include_str!("../migrations/0015_open_reports.sql"),
            ),
            Migration::new(
                16,
                "fields of removed profiles",
                include_str!("../migrations/0016_profile_fields.sql"),
            ),
            Migration::new(
                17,
                "decisions that close an account",
                include_str!("../migrations/0017_closed_accounts.sql"),
            ),
            Migration::new(
                18,
                "indexes for the queue",
                include_str!("../migrations/0018_queue_indexes.sql"),
            ),
            Migration::new(
                19,
                "cases of organisations",
                include_str!("../migrations/0019_organisation_cases.sql"),
            ),
            Migration::new(
                20,
                "find reports with contact data",
                include_str!("../migrations/0020_reports_with_contact.sql"),
            ),
            Migration::new(
                21,
                "statements about organisations",
                include_str!("../migrations/0021_organisation_statements.sql"),
            ),
            Migration::new(
                22,
                "suspensions for repeated breaches",
                include_str!("../migrations/0022_repeated_breaches.sql"),
            ),
            Migration::new(
                23,
                "complaints without an account",
                include_str!("../migrations/0023_open_complaints.sql"),
            ),
            Migration::new(
                25,
                "ended suspensions",
                include_str!("../migrations/0025_ended_suspensions.sql"),
            ),
            Migration::new(
                26,
                "owners of an organisation at a removal",
                include_str!("../migrations/0026_owners.sql"),
            ),
            Migration::new(
                27,
                "cases of projects",
                include_str!("../migrations/0027_project_cases.sql"),
            ),
            Migration::new(
                28,
                "published transparency numbers",
                include_str!("../migrations/0028_transparency.sql"),
            ),
            Migration::new(
                29,
                "kept terrorist content",
                include_str!("../migrations/0029_preserved.sql"),
            ),
            Migration::new(
                30,
                "the words of a goal",
                include_str!("../migrations/0030_goal_words.sql"),
            ),
            Migration::new(
                31,
                "unfounded reports",
                include_str!("../migrations/0031_unfounded_reports.sql"),
            ),
            Migration::new(
                32,
                "orders of authorities",
                include_str!("../migrations/0032_orders.sql"),
            ),
            Migration::new(
                33,
                "the answer to an order",
                include_str!("../migrations/0033_order_answers.sql"),
            ),
            Migration::new(
                35,
                "the links of a profile",
                include_str!("../migrations/0035_links.sql"),
            ),
            Migration::new(
                36,
                "the title of a person",
                include_str!("../migrations/0036_title.sql"),
            ),
            Migration::new(
                37,
                "cases of requests to work together",
                include_str!("../migrations/0037_request_cases.sql"),
            ),
            Migration::new(
                38,
                "the legal notice of a person",
                include_str!("../migrations/0038_legal_notice.sql"),
            ),
            Migration::new(
                39,
                "the picture of a page",
                include_str!("../migrations/0039_picture.sql"),
            ),
            Migration::new(
                40,
                "cases of known pictures",
                include_str!("../migrations/0040_known_images.sql"),
            ),
            Migration::new(
                41,
                "decisions of known pictures",
                include_str!("../migrations/0041_known_images_decided.sql"),
            ),
            Migration::new(
                42,
                "the topic a decision takes off a post",
                include_str!("../migrations/0042_topic_removed.sql"),
            ),
            Migration::new(
                43,
                "cases of messages",
                include_str!("../migrations/0043_message_cases.sql"),
            ),
            Migration::new(
                44,
                "warnings",
                include_str!("../migrations/0044_warnings.sql"),
            ),
            Migration::new(
                45,
                "message answers story",
                include_str!("../migrations/0045_message_answers_story.sql"),
            ),
            Migration::new(
                46,
                "photos of reported messages",
                include_str!("../migrations/0046_message_photos.sql"),
            ),
            Migration::new(
                47,
                "the mark of an undisclosed advertisement",
                include_str!("../migrations/0047_marked_as_ad.sql"),
            ),
            Migration::new(
                48,
                "the place a decision takes off a post",
                include_str!("../migrations/0048_area_removed.sql"),
            ),
            Migration::new(
                50,
                "silence about an order of an authority",
                include_str!("../migrations/0050_silence.sql"),
            ),
            Migration::new(
                51,
                "orders of authorities that no longer hold",
                include_str!("../migrations/0051_ended_orders.sql"),
            ),
            Migration::new(
                52,
                "orders of authorities for information",
                include_str!("../migrations/0052_information_orders.sql"),
            ),
            Migration::new(
                53,
                "reports to the police",
                include_str!("../migrations/0053_crime_reports.sql"),
            ),
            Migration::new(
                54,
                "decisions that staff took back",
                include_str!("../migrations/0054_taken_back.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![export::unlink_on_deletion()]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(self.export.clone()))
    }

    fn tasks(&self) -> Vec<Task> {
        vec![Task::new("clear_contacts", clear_contacts)]
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CaseState, Category, Closing, ComplaintOutcome, ContentKind, Ground, NotCounted,
        NotFollowed, OrderEffect, OrderKind, Outcome, Party, Reach, ReviewOutcome, StartedBy,
    };

    /// What serde sends for each value of a closed set, beside its text.
    macro_rules! sent {
        ($($set:ident),*) => {
            vec![$($set::ALL
                .iter()
                .map(|value| (serde_json::to_value(value).ok(), value.as_str()))
                .collect::<Vec<_>>(),)*]
            .concat()
        };
    }

    #[test]
    fn a_closed_set_is_sent_as_the_text_it_is_stored_as() {
        for (sent, text) in sent!(
            Category,
            Ground,
            CaseState,
            Outcome,
            StartedBy,
            Reach,
            Party,
            ContentKind,
            ComplaintOutcome,
            Closing,
            NotCounted,
            NotFollowed,
            OrderEffect,
            OrderKind,
            ReviewOutcome
        ) {
            assert_eq!(sent, Some(serde_json::Value::from(text)));
        }
    }
}
