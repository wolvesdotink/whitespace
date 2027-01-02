//! The base every Whitespace backend module builds on.
//!
//! - [`Module`] and [`ModuleRegistry`]: a feature is a type that implements
//!   `Module`. The registry checks names, mounts routes with their OpenAPI
//!   description and runs migrations.
//! - [`Problem`]: the RFC 9457 problem details body that every HTTP error
//!   response uses.
//! - [`SignedRequest`] and [`RequestVerifier`]: a route requires a request
//!   signed by a device key by taking a `SignedRequest`. The identity
//!   module implements the verifier, so no module depends on it.
//! - [`StaffRequest`] and [`StaffRequestVerifier`]: a route requires a
//!   request signed by a staff key that holds a [`Permission`]. The staff
//!   module implements the verifier. [`StaffLog`]: how a module writes a
//!   staff action to the staff log, on the transaction of the change.
//! - [`KeyDirectory`], [`KeyRecords`], [`FollowGraph`],
//!   [`ManifestRecords`], [`ManifestUsers`], [`PublishedPosts`] and
//!   [`AccountStanding`]: how a module reads the device keys and envelopes
//!   the identity module records, the follow graph of the social module,
//!   the media manifests of the media module, the posts of the posts
//!   module and the manifests they name, and whether an account was
//!   deleted, inside its own transaction, without depending on them.
//!   [`AccountCount`] gives the costs module the number of accounts for
//!   the platform's public numbers.
//! - [`LimitClass`] and [`limited`]: the rate limit class a module
//!   declares for each route, which the API server limits by, and
//!   [`RateLimited`], the refusal of every rate limit.
//! - [`HubDirectory`]: how a module gets the signed answers of the key
//!   directory module for what it serves. [`ConnectedNodes`]: how that
//!   module reads the address of a node a person connected. [`HubRecordSigner`]: how the
//!   posts and comments modules get their records signed with the hub
//!   media key, which only the binary holds, [`DerivationSigner`]:
//!   how the media module gets its derivation records signed, and
//!   [`FiguresSigner`]: how the collaborations module gets its figures
//!   records signed.
//!   [`MessageTagger`]: how the messaging module gets the hub's tag on a
//!   message, and [`MessageChecker`]: how the moderation module checks a
//!   reported one.
//! - [`erase_account`] and [`AccountDeleted`]: account deletion through
//!   the outbox. Every module removes its data about a deleted account in
//!   a handler. [`DeviceRevoked`] tells the messaging and notifications
//!   modules that a device key was revoked, [`AccountKeysChanged`] the
//!   notifications module that the other devices of an account should look, and
//!   [`AccountRecovered`] the media module that a person came back without any
//!   device, so that nobody opens the old backups any more.
//!   [`AccountBlocked`] tells the comments and stories modules that an account
//!   blocked another.
//!   [`PostDeleted`] tells the modules that keep records about
//!   a post that its account deleted it, [`ManifestReleased`] the media
//!   module that a deleted post or story named a manifest, [`PostRemoved`] tells the
//!   media module that a moderator withheld a post, [`CommentRemoved`],
//!   [`ProfileRemoved`] and [`OrganisationRemoved`] tell the notifications
//!   module that a moderator withheld a comment, a profile or an
//!   organisation's page, [`AccountSuspended`] that one
//!   suspended or closed an account, [`SuspensionEnded`] that one ended a
//!   suspension, [`DecisionTakenBack`] that staff took a decision back,
//!   [`ReportDecided`] that a report's case was decided,
//!   [`ComplaintDecided`] that a complaint was decided,
//!   [`PostCollected`] that staff chose a post for a collection,
//!   [`TakenOffPage`] that somebody else took a post or story off a page, and
//!   [`StoryMentionChanged`] that a story mentions somebody, or nobody any more.
//! - [`AccountExport`] and [`write_bundle`]: the account export, to which
//!   each module contributes its section. [`ExportHeaderSigner`] signs its
//!   header with the hub directory key that the directory module holds.
//! - [`migrate`](crate::migrate()): each module owns the Postgres schema
//!   named after it and migrates it independently of the others.
//! - [`ModerationScanner`]: how the media module asks a list of known
//!   pictures of child abuse about a picture.
//! - [`CommentReviewer`]: how the comments module asks a reviewer about
//!   the manner of a comment, which the binaries hand it.
//! - [`PushProvider`]: how the notifications module wakes a device through
//!   a push service.
//! - [`MailSender`]: how a module writes an email to a person.
//! - [`PaymentProvider`]: the payment provider behind which Stripe
//!   Connect or another provider stands.
//! - [`CommissionRate`]: the current commission rate in basis points, from
//!   the costs module.
//! - [`PaymentCosts`]: what the costs module reads from the payments
//!   module, on a hub that takes payments.
//! - [`ProjectMembers`]: who the payments module divides the money of a
//!   project between, from the projects module.
//! - [`Task`]: a loop a module runs in the worker beside the dispatcher.
//! - [`UsageRecorded`]: how a source of cost, such as the hub's storage
//!   provider, reports usage to the costs module without depending on it.
//! - [`Failure`] and [`RefusalCode`]: what a route fails with, and the
//!   problem each failure answers. [`page_query`] and [`Page`]: lists in
//!   pages by keyset. [`begin_read`] and [`begin_write`]: the transactions
//!   of a store. [`begin_read_as`], [`begin_write_as`] and
//!   [`begin_write_on`]: those of a caller whose account the hub may have
//!   deleted.
//! - [`Reader`] and [`ReadingAccess`]: who may read what an account
//!   published, from the identity module.
//! - [`text`]: validation and normalisation of names and descriptions,
//!   shared by the modules that accept user-written text.
//! - [`Event`], [`publish`] and [`Dispatcher`]: a transactional outbox.
//!   Modules publish events in the same transaction as their domain change,
//!   and the dispatcher delivers them to subscribed handlers.
//! - [`Program`] and [`running_programs`]: which program runs on which host
//!   in which version.
//!
//! # Module boundaries
//!
//! A module never reads another module's tables. Each module's migrations
//! run with `search_path` set to its own schema, so its tables live there.
//! Modules share information through events, or through an interface in
//! this crate that the module owning the records implements, such as
//! [`RequestVerifier`] and [`KeyDirectory`].
//!
//! # Outbox semantics
//!
//! Tables live in the `ws_core` schema: `events`, `subscriptions`,
//! `deliveries`, and for account deletion `event_accounts` and
//! `erasures`. [`ModuleRegistry::migrate`] records each subscription as a
//! `(topic, handler)` row. [`publish`] stores the event and, in the same
//! transaction, one delivery row for each subscription of its topic.
//!
//! - **At-least-once delivery.** Handlers must be idempotent. Use
//!   [`Delivery::event_id`] to recognise a redelivery.
//! - **No ordering.** Events can arrive in any order, even for one handler.
//! - **Per-handler tracking.** Each `(event, handler)` pair retries and
//!   fails on its own, and ends as `done` or `dead`.
//! - **Cooperative cancellation.** The dispatcher cancels a handler at its
//!   timeout by dropping its future, which takes effect only at an await
//!   point. A handler must reach an await point regularly and must not
//!   block the thread. The same pair never runs twice at once only while
//!   each call ends or yields to cancellation within its lease, which is
//!   `handler_timeout` plus a 30-second grace period. A handler that blocks
//!   past the lease can overlap with a retry on another dispatcher.
//! - **Late subscribers.** A handler receives only events published after
//!   its subscription was recorded. There is no backfill, so adding a
//!   handler never replays history by surprise.
//! - **No subscriber.** An event whose topic has no subscriber is stored
//!   and never delivered.
//! - **Removed handlers.** Their subscription rows and pending deliveries
//!   stay in the database and no dispatcher claims them. Removing them is a
//!   manual step for now.
//! - **Retention.** Events and finished deliveries are kept. Cleanup is not
//!   built yet, except for a deleted account: once every handler is done
//!   with every event that names it, the dispatcher deletes those events
//!   (see [`erase_account`]).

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

mod activity;
mod area;
mod auth;
mod commission;
mod dispatch;
mod drafts;
mod erasure;
mod error;
mod event;
mod export;
mod failure;
mod hex;
mod known_images;
mod limit;
mod listed;
mod mail;
mod message_tagger;
mod migrate;
mod moderation;
mod module;
pub mod money;
mod months;
mod name;
mod organisations;
mod page;
mod page_goals;
mod pages;
mod parts;
mod payment;
#[cfg(any(test, feature = "testing"))]
#[doc(hidden)]
pub mod payment_double;
mod pictures;
mod posts;
mod problem;
mod programs;
mod project_members;
mod push;
mod reading;
mod record_signer;
mod records;
mod request;
mod review;
mod revocation;
mod search;
mod staff;
mod task;
pub mod text;
mod topic;
mod transaction;
mod usage;
mod views;

pub use activity::{
    AccountInvited, CollaborationChange, CollaborationChanged, CollaborationRequests,
    CommentDecided, CommentPublished, Followed, FormerOwnerLogin, HeldRequest, KeyShared,
    MemberChanged, MonthlyChange, MonthlySupportChanged, OfferedShares, OpenInvitations,
    OrganisationDeleted, OrganisationKeyChanged, OrganisationRoleChanged, OwnerLeft, PartLive,
    PayoutBankChanged, PayoutFailed, ProjectAnnounced, ProjectChange, ProjectChanged, ProjectNamed,
    ProjectPartExpected, ProjectPlace, ProjectPlaceOffered, ProjectPlaces, ReportedRequest,
    RequestPlace, RequestTermsWords, RequestWords, ShareOffered, ShareOffers, SupportReceived,
    SupportWentBack, ThreadPeople, ThreadPeopleChanged, WebsiteTaken, WebsiteUnproven,
};
pub use area::{Area, AreaView, InBothLanguages};
pub use auth::{
    Caller, RequestVerifier, SIGNATURE_AUTH_SCHEME, SIGNATURE_SECURITY_SCHEME,
    SIGNED_REQUEST_HEADERS, SignableRequest, SignedParts, SignedRequest, Suspended,
    UnspentSignedRequest, UnverifiedRequest, VerifyFuture, signature_rejection,
};
pub use dispatch::{Backoff, Delivery, Dispatcher, DispatcherConfig, HandlerError, Subscription};
pub use drafts::{
    CollaborationDrafts, DraftStanding, ForPartnership, GoesLive, PlaceToPublish, PostDrafts,
    SharedDraft, SharedDraftStanding, SharedDrafts, StoryDrafts, lock_projects_to_publish,
};
pub use erasure::{AccountDeleted, erase_account, erasure_pending};
pub use error::{Error, loggable_database_error, loggable_error};
pub use event::{Event, EventEnvelope, publish, publish_all};
pub use export::{
    AccountExport, BundleError, BundleHeader, BundleSummary, EXPORT_FORMAT, EXPORT_VERSION,
    ExportChunk, ExportError, ExportFuture, ExportHeaderSigner, ExportSink, check_bundle,
    write_bundle,
};
pub use failure::{Failure, RefusalCode};
pub use hex::{hex, parse_hex};
#[cfg(any(test, feature = "testing"))]
pub use known_images::TestList;
pub use known_images::{
    KnownImage, MatchedImage, ModerationScanner, ScannerError, ScannerFuture, ShowsImage,
};
pub use limit::{
    AccountLimit, LIMIT_CLASS_EXTENSION, LimitClass, OpenToClosed, OpenToPaused, OpenToSuspended,
    RATE_LIMITED, RateLimited, UnknownLimitClass, classify, limited, open_to_closed,
    open_to_paused, open_to_suspended, operation_class, operations,
};
pub use listed::{LISTED_ACCOUNTS, MAX_LISTED_ACCOUNTS, listed_accounts};
pub use mail::{Mail, MailError, MailFuture, MailSender};
pub use message_tagger::{MessageChecker, MessageTagger};
#[cfg(any(test, feature = "testing"))]
pub use migrate::core_migrations;
pub use migrate::{Migration, migrate, migrate_core_through};
pub use moderation::{
    AccountSuspended, CommentRemoved, ComplaintDecided, DataGiven, DecisionTakenBack, MarkedAsAd,
    MessagesWarned, OrganisationRemoved, PictureRemoved, PostAreaRemoved, PostRemoved,
    PostTopicRemoved, ProfileRemoved, ProjectRemoved, RemovalFell, ReportDecided, RequestRemoved,
    StoryRemoved, SuspensionEnded,
};
pub use module::{AppState, Module, ModuleRegistry};
pub use months::{MonthMoney, MonthsMoney, NextMonth, PaidMonth, PaidMonths};
pub use name::{validate_handler_name, validate_module_name, validate_topic};
pub use organisations::{
    ActingRole, ActsFor, OrganisationAccounts, OrganisationFuture, OrganisationMember,
    RootKeyChanged, VoicesOpen, acting_account, acting_account_on, acts_for_none, acts_in,
    begin_acting_on, begin_reading, begin_taking_back_on, contesting_account, may_act,
    may_act_unheld, public_organisations, reading_account, reading_member,
};
pub use page::{
    DEFAULT_PAGE_LIMIT, FilteredPage, MAX_PAGE_LIMIT, Page, Position, SearchOrder,
    filtered_page_query, one_more, ordered_search_query, organisation_page_query, page_query,
    search_page_query, unsigned_page_query,
};
pub use page_goals::PageGoals;
pub use pages::{PageKind, Pages, ProjectDeleted, ProjectsOpen, public_pages, read_as_member};
pub use parts::{
    AgreedParts, AgreedWork, Agreements, OBJECT_FOR, PaidPart, PaidWorkOpen, PartMoney, PartName,
    PartStage, PartToPay, PartsMoney,
};
pub use pictures::{HeldPicture, PagePictures, shown_pictures};
pub use posts::{
    ManifestReleased, PostCollected, PostDeleted, StoryEnded, StoryMentionChanged, TakenOffPage,
};
pub use problem::{PROBLEM_JSON, Problem};
pub use programs::{Program, SeenProgram, running_programs};
pub use project_members::{
    FundEntry, FundRecord, ProjectFounder, ProjectFounding, ProjectMember, ProjectMembers,
};
pub use push::{MessagePushes, PushError, PushKind, PushProvider, PushText, Wake, WakeFuture};
pub use reading::{
    READING_PASS_HEADER, READING_PASS_REFUSED, READING_PASS_SECURITY_SCHEME, Reader, ReadingAccess,
    ReadingPass, SIGN_IN_REQUIRED, sign_in_required,
};
pub use record_signer::{DerivationSigner, FiguresSigner, HubRecordSigner};
pub use records::told_among;
pub use records::{
    AccountBlocked, AccountCount, AccountStanding, AccountSuspension, AnsweredStanding, BUSY,
    BlockCheck, CommentLimit, CommentOf, CommentStanding, ConnectedNodes, ContentCases,
    Conversations, DecidedComment, DerivationView, DeviceKeyRecord, FollowGraph, FollowerBand,
    GoalWordRecords, GoalWords, GoalWordsRefused, HUB_KEY_UNUSABLE, HeldComment, HeldContent,
    HeldManifest, HeldOriginal, HeldPage, HeldPost, HeldProfile, HeldStory, HubDirectory,
    ImageHints, KeyDirectory, KeyRecords, LegalNotice, LiveStory, LocationView, LookupError,
    LookupFuture, ManifestReceipt, ManifestRecords, ManifestUse, ManifestUsers, MediaDelisting,
    MessageAttachments, NodeAddress, ObjectHints, PageStanding, PageWords, PostStanding,
    ProfileField, ProfileWords, PublishedComments, PublishedPages, PublishedPosts,
    PublishedProfiles, PublishedStories, RecordedDevice, RecordedRevocation, RecordedRootKey,
    Recording, ReviewCounts, ReviewDecision, ReviewDecisions, ReviewVerdict, SignedAnswers,
    Standing, StoryMention, StoryStanding, ThreadGroup, plays_as_signed, without_blocked,
};
pub use request::{PathId, PathIds, created, no_query, organisation_query, path_id, path_ids};
pub use review::{
    CommentReviewer, MAX_REVIEWS_AT_ONCE, ReviewError, ReviewFuture, ReviewInput, ReviewReason,
    Verdict,
};
pub use revocation::{AccountKeysChanged, AccountRecovered, DeviceRevoked};
pub use search::{SearchTextError, name_tsquery, plain_text, search_text, words_tsquery};
pub use staff::{
    Permission, Requirement, StaffAction, StaffCaller, StaffId, StaffLog, StaffLogEntry,
    StaffLogFuture, StaffRequest, StaffRequestVerifier, StaffResource, StaffVerifyFuture, require,
};
pub use task::{Task, TaskExit};
pub use topic::Topic;
pub use transaction::{
    begin_read, begin_read_as, begin_write, begin_write_as, begin_write_on, lock_caller,
};
pub use usage::{
    MAX_USAGE_ENTRIES, PlatformEntry, UsageEntry, UsageKind, UsageRecorded, day_of, day_start,
    format_day, parse_amount, parse_day,
};
pub use views::{
    MAX_VIEW_IDS, RecentViews, SeenContent, VIEW_MEMORY, VIEW_WRITE_INTERVAL, ViewCount,
    ViewCounts, WaitingViews, asked_ids, seen_ids,
};

#[cfg(any(test, feature = "testing"))]
pub use commission::FixedRate;
pub use commission::{CommissionRate, Earned, PaymentCosts, PaymentTotals};
pub use money::{
    BalanceTransactionId, BasisPoints, ChargeId, CheckoutId, ConnectedAccountId, Currency,
    DisputeId, Money, PayoutId, ProviderError, RefundId, SubscriptionId, TransferId,
    TransferReversalId, WebhookEventId,
};
pub use payment::{
    AccountHolder, AccountStatus, BalanceOwner, BalanceTransaction, BalanceTransactionKind, Charge,
    Checkout, CheckoutState, ConnectedAccount, CreateCheckout, CreateTransfer, Dispute,
    DisputeStatus, PaymentProvider, PaymentSubscription, Payout, PayoutStatus, ProviderFuture,
    Refund, RefundStatus, SettledCharge, SubscriptionState, Transfer, TransferReversal,
    VerifiedWebhook, WebhookEvent,
};
#[cfg(any(test, feature = "testing"))]
pub use reading::ReadableByAll;

/// Re-exported so modules can name the cancellation type that
/// [`Dispatcher::run`] takes without adding the dependency themselves.
pub use tokio_util::sync::CancellationToken;
