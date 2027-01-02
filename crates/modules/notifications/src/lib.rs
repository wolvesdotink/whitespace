//! The notifications module: each account's list of what was done to it
//! or decided about it, in the Postgres schema `notifications`.
//!
//! A notification is a pointer: its kind, the id of what it points to,
//! and when it happened. It holds no content of its own. The kinds:
//! [`About::PostRemoved`] says that a moderator's decision removed one of
//! the account's posts and names the case, whose statement of reasons the
//! account reads at `GET /moderation/statements`; the handler of
//! `moderation.post_removed` ([`ws_core::PostRemoved`]) writes it.
//! [`About::CommentRemoved`] says the same of one of the account's
//! comments; the handler of `moderation.comment_removed`
//! ([`ws_core::CommentRemoved`]) writes it. [`About::StoryRemoved`] and
//! `moderation.story_removed` ([`ws_core::StoryRemoved`]) do so for a story,
//! [`About::ProfileRemoved`] and `moderation.profile_removed`
//! ([`ws_core::ProfileRemoved`]) for the account's profile,
//! [`About::OrganisationRemoved`] and `moderation.organisation_removed`
//! ([`ws_core::OrganisationRemoved`]) for an organisation the account owns,
//! [`About::ProjectRemoved`] and `moderation.project_removed`
//! ([`ws_core::ProjectRemoved`]) for a project it owns,
//! [`About::PictureRemoved`] and `moderation.picture_removed`
//! ([`ws_core::PictureRemoved`]) for the picture alone of the page of either,
//! [`About::RequestRemoved`] and `moderation.request_removed`
//! ([`ws_core::RequestRemoved`]) for what it wrote in a request to work
//! together, [`About::TopicRemoved`] and `moderation.post_topic_removed`
//! ([`ws_core::PostTopicRemoved`]) for the topic of one of its posts,
//! [`About::AreaRemoved`] and `moderation.post_area_removed`
//! ([`ws_core::PostAreaRemoved`]) for the place of one,
//! [`About::MarkedAsAd`] and `moderation.marked_as_ad`
//! ([`ws_core::MarkedAsAd`]) for the hub's mark on one of its posts or stories,
//! [`About::MessagesWarned`] and `moderation.messages_warned`
//! ([`ws_core::MessagesWarned`]) for messages the account sent, and
//! [`About::AccountSuspended`] and `moderation.account_suspended`
//! ([`ws_core::AccountSuspended`]) for a decision that suspended the account,
//! or [`About::AccountClosed`] for one that closed it.
//! [`About::SuspensionEnded`] and `moderation.suspension_ended`
//! ([`ws_core::SuspensionEnded`]) say that a moderator ended a suspension early.
//! [`About::RemovalFell`] and `moderation.removal_fell` ([`ws_core::RemovalFell`])
//! say that a removal went with the order of an authority it rested on,
//! [`About::DecisionTakenBack`] and `moderation.decision_taken_back`
//! ([`ws_core::DecisionTakenBack`]) that staff took a decision back, and
//! [`About::DataGiven`] and `moderation.data_given` ([`ws_core::DataGiven`])
//! that the hub gave an authority data of the account.
//! [`About::ReportDecided`] says that a moderator decided the case of one
//! of the account's reports and names the report, whose decision the
//! account reads at `GET /moderation/reports`; the handler of
//! `moderation.report_decided` ([`ws_core::ReportDecided`]) writes it.
//! [`About::ComplaintDecided`] says that a moderator decided one of the
//! account's complaints and names the complaint, whose outcome the account
//! reads in its statements or its reports; the handler of
//! `moderation.complaint_decided` ([`ws_core::ComplaintDecided`]) writes it.
//!
//! Eight kinds say what another account did: [`About::PostCommented`], once
//! per post however many comments it gets, [`About::Followed`],
//! [`About::OrganisationInvited`], [`About::ProjectInvited`],
//! [`About::ProjectOwned`], [`About::ProjectNamed`],
//! [`About::ProjectAnnounced`] and [`About::ProjectPartExpected`], from [`ws_core::CommentPublished`],
//! [`ws_core::Followed`], [`ws_core::AccountInvited`],
//! [`ws_core::ProjectPlaceOffered`], [`ws_core::ProjectNamed`],
//! [`ws_core::ProjectAnnounced`] and
//! [`ws_core::ProjectPartExpected`].
//! [`About::SupportReceived`] says that somebody gave the account money, from
//! [`ws_core::SupportReceived`]. [`About::SupportGivenBack`] and
//! [`About::SupportTakenBack`] say that money went back, from
//! [`ws_core::SupportWentBack`]. [`About::PayoutFailed`] says that a bank
//! returned a payout of the account's money, from [`ws_core::PayoutFailed`], and
//! [`About::ShareOffered`] that a share of a project's money waits for the yes of
//! the account, from [`ws_core::ShareOffered`]. The
//! owners of an organisation get [`About::OrganisationPayoutFailed`] of its own, and
//! [`About::OrganisationLoginOpen`] once somebody no longer owns it, from
//! [`ws_core::FormerOwnerLogin`]. [`About::PayoutBankChanged`] and
//! [`About::OrganisationPayoutBankChanged`] say that the money goes to another
//! bank account, from [`ws_core::PayoutBankChanged`], which also wakes every
//! device.
//! [`About::OrganisationKeyChanged`] and [`About::OrganisationKeyReplaced`] say
//! that an organisation whose owner or admin the account is has another root key,
//! from [`ws_core::OrganisationKeyChanged`], which also wakes its devices.
//! [`About::WebsiteUnproven`] and [`About::VerificationEnded`] say that the
//! website of an organisation the account owns does not hold its code any
//! more, from [`ws_core::WebsiteUnproven`], and [`About::WebsiteTaken`] that
//! another organisation has it now, from [`ws_core::WebsiteTaken`].
//! [`About::OrganisationDeleted`] says that an organisation the account was a
//! member of is gone, from [`ws_core::OrganisationDeleted`].
//! [`About::OrganisationRoleChanged`] says that somebody else changed the
//! account's role in an organisation, from [`ws_core::OrganisationRoleChanged`].
//! [`About::ProjectRoleChanged`], [`About::ProjectPassedOn`] and
//! [`About::ProjectArchived`] say the same of a project, that it has another
//! owner and that it is archived, from [`ws_core::ProjectChanged`].
//! [`About::PostOffOrganisation`], [`About::PostOffProject`] and
//! [`About::StoryOffProject`] say that somebody else took a post or story of the
//! account off a page, from [`ws_core::TakenOffPage`].
//! [`About::CommentNotPublished`] and [`About::AppealDecided`] say what became
//! of a comment of the account, from [`ws_core::CommentDecided`]. The list
//! leaves out one whose comment, follow, invitation, ownership or
//! announcement no longer stands.
//!
//! [`About::PostCollected`] says that staff chose a post of the account for a
//! collection in Explore, from [`ws_core::PostCollected`].
//!
//! [`About::StoryMentioned`] says that somebody mentioned the account in a story,
//! from [`ws_core::StoryMentionChanged`], and goes with the mention.
//!
//! The account reads its own at `GET /notifications/mine`, newest first,
//! in pages, or only those newer than the newest its device has shown.
//! The hub keeps no record of what an account has read, except for one that
//! chose pushes for news: up to which id it was told. Nothing here counts.
//!
//! A device registers at `PUT /notifications/push` where the hub wakes it.
//! `identity.account_keys_changed` ([`ws_core::AccountKeysChanged`]) marks
//! the other devices of the account, `identity.device_revoked` a device that
//! the root key revoked, and a task in the worker sends each a push without
//! content through a [`ws_core::PushProvider`]. An account that chose so
//! ([`News`]) gets one also for something new in its list, and one that chose
//! so ([`MessageChoice`]) when somebody writes to it, which the messaging
//! module tells through [`MessageTargets`]. In its [`QuietHours`] it gets
//! neither.
//!
//! The module asks [`ws_core::AccountStanding`] whether the account
//! exists before it writes. It depends on no other module crate and reads
//! no other module's tables. The README holds the routes, the kinds, the
//! bounds and the decisions.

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
mod error;
mod events;
mod messages;
mod news;
mod push;
mod quiet;
mod routes;
mod store;

use std::sync::Arc;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{
    AccountExport, AccountInvited, AccountSuspended, AppState, CollaborationChanged,
    CommentDecided, CommentPublished, CommentRemoved, ComplaintDecided, DataGiven,
    DecisionTakenBack, Followed, FormerOwnerLogin, KeyShared, MarkedAsAd, MessagesWarned,
    Migration, Module, MonthlySupportChanged, OrganisationDeleted, OrganisationKeyChanged,
    OrganisationRemoved, OrganisationRoleChanged, PartLive, PayoutBankChanged, PayoutFailed,
    PictureRemoved, PostAreaRemoved, PostCollected, PostRemoved, PostTopicRemoved, ProfileRemoved,
    ProjectAnnounced, ProjectChanged, ProjectNamed, ProjectPartExpected, ProjectPlaceOffered,
    ProjectRemoved, RemovalFell, ReportDecided, RequestRemoved, ShareOffered, StoryEnded,
    StoryMentionChanged, StoryRemoved, Subscription, SupportReceived, SupportWentBack,
    SuspensionEnded, TakenOffPage, Task, WebsiteTaken, WebsiteUnproven,
};

pub use messages::{MessageChoice, MessageTargets};
pub use news::News;
pub use push::{NewPushTarget, PushSettings, wake_due};
pub use quiet::QuietHours;
pub use routes::{About, Notification, NotificationList};
pub use store::{ACTIVITY_KEPT, KEPT, PAGE};

/// The notifications module.
#[derive(Debug, Default)]
pub struct Notifications;

impl Notifications {
    /// The module.
    pub fn new() -> Self {
        Self
    }
}

impl Module for Notifications {
    fn name(&self) -> &'static str {
        "notifications"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(
                1,
                "notifications",
                include_str!("../migrations/0001_notifications.sql"),
            ),
            Migration::new(
                2,
                "report_decided",
                include_str!("../migrations/0002_report_decided.sql"),
            ),
            Migration::new(
                3,
                "comment_removed",
                include_str!("../migrations/0003_comment_removed.sql"),
            ),
            Migration::new(
                4,
                "complaint_decided",
                include_str!("../migrations/0004_complaint_decided.sql"),
            ),
            Migration::new(
                5,
                "story_removed",
                include_str!("../migrations/0005_story_removed.sql"),
            ),
            Migration::new(
                6,
                "profile_removed",
                include_str!("../migrations/0006_profile_removed.sql"),
            ),
            Migration::new(
                7,
                "account_suspended",
                include_str!("../migrations/0007_account_suspended.sql"),
            ),
            Migration::new(
                8,
                "push_targets",
                include_str!("../migrations/0008_push_targets.sql"),
            ),
            Migration::new(
                9,
                "account_closed",
                include_str!("../migrations/0009_account_closed.sql"),
            ),
            Migration::new(
                10,
                "organisation_removed",
                include_str!("../migrations/0010_organisation_removed.sql"),
            ),
            Migration::new(
                11,
                "activity",
                include_str!("../migrations/0011_activity.sql"),
            ),
            Migration::new(
                12,
                "comment_decided",
                include_str!("../migrations/0012_comment_decided.sql"),
            ),
            Migration::new(
                13,
                "suspension_ended",
                include_str!("../migrations/0013_suspension_ended.sql"),
            ),
            Migration::new(
                14,
                "projects",
                include_str!("../migrations/0014_projects.sql"),
            ),
            Migration::new(
                15,
                "project_announced",
                include_str!("../migrations/0015_project_announced.sql"),
            ),
            Migration::new(
                16,
                "support",
                include_str!("../migrations/0016_support.sql"),
            ),
            Migration::new(
                17,
                "project_removed",
                include_str!("../migrations/0017_project_removed.sql"),
            ),
            Migration::new(
                18,
                "monthly_support",
                include_str!("../migrations/0018_monthly_support.sql"),
            ),
            Migration::new(
                19,
                "payout_failed",
                include_str!("../migrations/0019_payout_failed.sql"),
            ),
            Migration::new(
                20,
                "key_shared",
                include_str!("../migrations/0020_key_shared.sql"),
            ),
            Migration::new(
                21,
                "organisation_money",
                include_str!("../migrations/0021_organisation_money.sql"),
            ),
            Migration::new(
                23,
                "support_went_back",
                include_str!("../migrations/0023_support_went_back.sql"),
            ),
            Migration::new(
                24,
                "collaborations",
                include_str!("../migrations/0024_collaborations.sql"),
            ),
            Migration::new(
                25,
                "website_unproven",
                include_str!("../migrations/0025_website_unproven.sql"),
            ),
            Migration::new(
                26,
                "request_removed",
                include_str!("../migrations/0026_request_removed.sql"),
            ),
            Migration::new(
                28,
                "push_choices",
                include_str!("../migrations/0028_push_choices.sql"),
            ),
            Migration::new(
                29,
                "story_mentioned",
                include_str!("../migrations/0029_story_mentioned.sql"),
            ),
            Migration::new(
                30,
                "picture_removed",
                include_str!("../migrations/0030_picture_removed.sql"),
            ),
            Migration::new(
                31,
                "topic_removed",
                include_str!("../migrations/0031_topic_removed.sql"),
            ),
            Migration::new(
                32,
                "messages_warned",
                include_str!("../migrations/0032_messages_warned.sql"),
            ),
            Migration::new(
                33,
                "message_pushes",
                include_str!("../migrations/0033_message_pushes.sql"),
            ),
            Migration::new(
                34,
                "marked_as_ad",
                include_str!("../migrations/0034_marked_as_ad.sql"),
            ),
            Migration::new(35, "drafts", include_str!("../migrations/0035_drafts.sql")),
            Migration::new(
                36,
                "offered threads",
                include_str!("../migrations/0036_offered_threads.sql"),
            ),
            Migration::new(
                37,
                "paid parts",
                include_str!("../migrations/0037_paid_parts.sql"),
            ),
            Migration::new(
                38,
                "posts in collections",
                include_str!("../migrations/0038_post_collected.sql"),
            ),
            Migration::new(
                39,
                "area_removed",
                include_str!("../migrations/0039_area_removed.sql"),
            ),
            Migration::new(
                40,
                "a paid part expected",
                include_str!("../migrations/0040_part_expected.sql"),
            ),
            Migration::new(
                41,
                "objections",
                include_str!("../migrations/0041_objections.sql"),
            ),
            Migration::new(
                42,
                "partnerships",
                include_str!("../migrations/0042_partnerships.sql"),
            ),
            Migration::new(
                43,
                "a part that is gone",
                include_str!("../migrations/0043_part_gone.sql"),
            ),
            Migration::new(
                44,
                "a name for a project",
                include_str!("../migrations/0044_project_named.sql"),
            ),
            Migration::new(
                45,
                "a removal that an order of an authority carried",
                include_str!("../migrations/0045_removal_fell.sql"),
            ),
            Migration::new(
                46,
                "the root key of an organisation",
                include_str!("../migrations/0046_organisation_key.sql"),
            ),
            Migration::new(
                47,
                "data that an authority got",
                include_str!("../migrations/0047_data_given.sql"),
            ),
            Migration::new(
                48,
                "a share that waits for a yes",
                include_str!("../migrations/0048_share_offered.sql"),
            ),
            Migration::new(
                49,
                "a website, a post or a story that was taken",
                include_str!("../migrations/0049_taken.sql"),
            ),
            Migration::new(
                50,
                "an organisation that was deleted",
                include_str!("../migrations/0050_organisation_deleted.sql"),
            ),
            Migration::new(
                51,
                "a part that was published",
                include_str!("../migrations/0051_part_live.sql"),
            ),
            Migration::new(
                52,
                "a role that changed, and a project that was passed on or archived",
                include_str!("../migrations/0052_roles_and_ends.sql"),
            ),
            Migration::new(
                53,
                "a decision that staff took back",
                include_str!("../migrations/0053_decision_taken_back.sql"),
            ),
            Migration::new(
                54,
                "payout_bank",
                include_str!("../migrations/0054_payout_bank.sql"),
            ),
            Migration::new(
                55,
                "unified_push",
                include_str!("../migrations/0055_unified_push.sql"),
            ),
            Migration::new(
                56,
                "quiet_hours",
                include_str!("../migrations/0056_quiet_hours.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![
            events::notify::<PostRemoved>("notify_post_removed"),
            events::notify::<ReportDecided>("notify_report_decided"),
            events::notify::<CommentRemoved>("notify_comment_removed"),
            events::notify::<ComplaintDecided>("notify_complaint_decided"),
            events::notify::<StoryRemoved>("notify_story_removed"),
            events::notify::<ProfileRemoved>("notify_profile_removed"),
            events::notify::<OrganisationRemoved>("notify_organisation_removed"),
            events::notify::<ProjectRemoved>("notify_project_removed"),
            events::notify::<RequestRemoved>("notify_request_removed"),
            events::notify::<PictureRemoved>("notify_picture_removed"),
            events::notify::<PostTopicRemoved>("notify_topic_removed"),
            events::notify::<PostAreaRemoved>("notify_area_removed"),
            events::notify::<MarkedAsAd>("notify_marked_as_ad"),
            events::notify::<MessagesWarned>("notify_messages_warned"),
            events::notify::<AccountSuspended>("notify_account_suspended"),
            events::notify::<SuspensionEnded>("notify_suspension_ended"),
            events::notify::<RemovalFell>("notify_removal_fell"),
            events::notify::<DecisionTakenBack>("notify_decision_taken_back"),
            events::notify::<DataGiven>("notify_data_given"),
            events::notify::<CommentPublished>("notify_post_commented"),
            events::notify::<PostCollected>("notify_post_collected"),
            events::notify::<CommentDecided>("notify_comment_decided"),
            events::notify::<Followed>("notify_followed"),
            events::notify::<AccountInvited>("notify_organisation_invited"),
            events::notify::<ProjectPlaceOffered>("notify_project_place"),
            events::notify::<ProjectNamed>("notify_project_named"),
            events::notify::<ProjectAnnounced>("notify_project_announced"),
            events::notify::<ProjectChanged>("notify_project_changed"),
            events::notify::<OrganisationRoleChanged>("notify_organisation_role"),
            events::notify::<ProjectPartExpected>("notify_project_part_expected"),
            events::notify::<SupportReceived>("notify_support_received"),
            events::notify::<SupportWentBack>("notify_support_went_back"),
            events::notify::<MonthlySupportChanged>("notify_monthly_support"),
            events::notify::<PayoutFailed>("notify_payout_failed"),
            events::notify::<PayoutBankChanged>("notify_payout_bank"),
            events::notify::<ShareOffered>("notify_share_offered"),
            events::notify::<KeyShared>("notify_key_shared"),
            events::notify::<OrganisationKeyChanged>("notify_organisation_key"),
            events::notify::<FormerOwnerLogin>("notify_former_owner_login"),
            events::notify::<CollaborationChanged>("notify_collaboration"),
            events::notify::<PartLive>("notify_part_live"),
            events::notify::<WebsiteUnproven>("notify_website_unproven"),
            events::notify::<WebsiteTaken>("notify_website_taken"),
            events::notify::<OrganisationDeleted>("notify_organisation_deleted"),
            events::notify::<TakenOffPage>("notify_taken_off_page"),
            events::follow_mention::<StoryMentionChanged>("follow_mention"),
            events::follow_mention::<StoryEnded>("end_mention"),
            events::wake_on_changed_keys(),
            events::wake_on_organisation_key(),
            events::wake_on_payout_bank(),
            events::end_target_on_revocation(),
            events::erase_on_deletion(),
        ]
    }

    fn tasks(&self) -> Vec<Task> {
        vec![
            Task::new("wake_devices", push::wake_devices),
            Task::new("wake_distributors", push::wake_distributors),
        ]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(events::NotificationsExport))
    }
}
