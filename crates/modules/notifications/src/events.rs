//! The handlers of the events that make notifications, that wake devices
//! and that remove what the module keeps, and the module's section of the
//! account export.

use std::marker::PhantomData;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use tracing::warn;
use ws_core::{
    AccountDeleted, AccountExport, AccountInvited, AccountKeysChanged, AccountStanding,
    AccountSuspended, AppState, BlockCheck, CollaborationChange, CollaborationChanged,
    CommentDecided, CommentPublished, CommentRemoved, ComplaintDecided, DataGiven,
    DecisionTakenBack, Delivery, DeviceRevoked, Event, ExportError, ExportFuture, ExportSink,
    Followed, FormerOwnerLogin, HandlerError, KeyShared, MarkedAsAd, MessagesWarned, MonthlyChange,
    MonthlySupportChanged, OrganisationDeleted, OrganisationKeyChanged, OrganisationRemoved,
    OrganisationRoleChanged, PageKind, PartLive, PayoutBankChanged, PayoutFailed, PictureRemoved,
    PostAreaRemoved, PostCollected, PostRemoved, PostTopicRemoved, ProfileRemoved,
    ProjectAnnounced, ProjectChange, ProjectChanged, ProjectNamed, ProjectPartExpected,
    ProjectPlaceOffered, ProjectRemoved, RemovalFell, ReportDecided, RequestRemoved, ShareOffered,
    StoryEnded, StoryMentionChanged, StoryRemoved, Subscription, SupportReceived, SupportWentBack,
    SuspensionEnded, TakenOffPage, WebsiteTaken, WebsiteUnproven, parse_hex,
};
use ws_protocol::{AccountId, ContentId};

use crate::activity::Known;
use crate::error::{Failure, loggable};
use crate::quiet::{self, QuietHours};
use crate::routes::view;
use crate::store::{self, Subject};
use crate::{messages, news, push};

fn handler_error(failure: &Failure) -> HandlerError {
    loggable(failure).into()
}

/// An event that makes one notification: the account it is for and what
/// it points to, or `None` if the payload does not hold them, as the
/// removal of a post whose author's account was deleted does not.
pub(crate) trait Notice: Event {
    fn notice(&self) -> Option<(AccountId, Subject)>;
}

fn account(hex: &str) -> Option<AccountId> {
    parse_hex(hex.as_bytes()).map(AccountId::from_bytes)
}

impl Notice for CommentPublished {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let post_id = parse_hex(self.post_id.as_bytes())?;
        Some((account(&self.author)?, Subject::PostCommented(post_id)))
    }
}

impl Notice for PostCollected {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let post_id = parse_hex(self.post_id.as_bytes())?;
        Some((account(&self.account)?, Subject::PostCollected(post_id)))
    }
}

impl Notice for CommentDecided {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let comment_id = parse_hex(self.comment_id.as_bytes())?;
        Some((account(&self.writer)?, Subject::CommentDecided(comment_id)))
    }
}

impl Notice for Followed {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let follower = parse_hex(self.follower.as_bytes())?;
        Some((account(&self.followee)?, Subject::Followed(follower)))
    }
}

impl Notice for AccountInvited {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let organisation = parse_hex(self.organisation.as_bytes())?;
        let subject = Subject::OrganisationInvited(organisation);
        Some((account(&self.account)?, subject))
    }
}

impl Notice for KeyShared {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let organisation = parse_hex(self.organisation.as_bytes())?;
        Some((account(&self.account)?, Subject::KeyShared(organisation)))
    }
}

impl Notice for CollaborationChanged {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let subject = match self.change {
            CollaborationChange::Requested => Subject::CollaborationRequested,
            CollaborationChange::Accepted => Subject::CollaborationAccepted,
            CollaborationChange::Written => Subject::TermsWritten,
            CollaborationChange::Signed => Subject::TermsSigned,
            CollaborationChange::DraftSubmitted => Subject::DraftSubmitted,
            CollaborationChange::DraftApproved => Subject::DraftApproved,
            CollaborationChange::ChangesAsked => Subject::DraftChangesAsked,
            CollaborationChange::AnswerDue => Subject::DraftAnswerDue,
            CollaborationChange::ThreadOffered => Subject::ThreadOffered,
            CollaborationChange::PartPaid => Subject::PartPaid,
            CollaborationChange::PartReturned => Subject::PartReturned,
            CollaborationChange::PartObjected => Subject::PartObjected,
            CollaborationChange::ObjectionDecided => Subject::ObjectionDecided,
            CollaborationChange::MonthOver => Subject::MonthOver,
            CollaborationChange::MonthNotCharged => Subject::MonthNotCharged,
            CollaborationChange::PartnershipEnded => Subject::PartnershipEnded,
            CollaborationChange::PartGone => Subject::PartGone,
        };
        let request = parse_hex(self.request.as_bytes())?;
        Some((account(&self.account)?, subject(request)))
    }
}

impl Notice for PartLive {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let until = self.object_until;
        let both = format!("{}{}{until:016x}", self.request, self.part);
        let part = parse_hex(both.as_bytes())?;
        Some((account(&self.account)?, Subject::PartLive(part)))
    }
}

impl Notice for OrganisationKeyChanged {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let subject = if self.replaced {
            Subject::OrganisationKeyReplaced
        } else {
            Subject::OrganisationKeyChanged
        };
        let organisation = parse_hex(self.organisation.as_bytes())?;
        Some((account(&self.account)?, subject(organisation)))
    }
}

impl Notice for WebsiteUnproven {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let subject = if self.ended {
            Subject::VerificationEnded
        } else {
            Subject::WebsiteUnproven
        };
        let organisation = parse_hex(self.organisation.as_bytes())?;
        Some((account(&self.account)?, subject(organisation)))
    }
}

impl Notice for WebsiteTaken {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let organisation = parse_hex(self.organisation.as_bytes())?;
        Some((account(&self.account)?, Subject::WebsiteTaken(organisation)))
    }
}

impl Notice for OrganisationDeleted {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let organisation = parse_hex(self.organisation.as_bytes())?;
        Some((
            account(&self.account)?,
            Subject::OrganisationDeleted(organisation),
        ))
    }
}

impl Notice for TakenOffPage {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let subject = match (self.of, self.is_story) {
            (PageKind::Organisation, false) => Subject::PostOffOrganisation,
            (PageKind::Project, false) => Subject::PostOffProject,
            (PageKind::Project, true) => Subject::StoryOffProject,
            (PageKind::Person, _) | (PageKind::Organisation, true) => return None,
        };
        let both = parse_hex(format!("{}{}", self.content_id, self.page).as_bytes())?;
        Some((account(&self.account)?, subject(both)))
    }
}

impl Notice for ProjectPlaceOffered {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let subject = if self.owner {
            Subject::ProjectOwned
        } else {
            Subject::ProjectInvited
        };
        let project = parse_hex(self.project.as_bytes())?;
        Some((account(&self.account)?, subject(project)))
    }
}

impl Notice for ProjectNamed {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let project = parse_hex(self.project.as_bytes())?;
        Some((account(&self.account)?, Subject::ProjectNamed(project)))
    }
}

impl Notice for OrganisationRoleChanged {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let organisation = parse_hex(self.organisation.as_bytes())?;
        let subject = Subject::OrganisationRoleChanged(organisation);
        Some((account(&self.account)?, subject))
    }
}

impl Notice for ProjectChanged {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let subject = match self.change {
            ProjectChange::Role => Subject::ProjectRoleChanged,
            ProjectChange::PassedOn => Subject::ProjectPassedOn,
            ProjectChange::Archived => Subject::ProjectArchived,
        };
        let project = parse_hex(self.project.as_bytes())?;
        Some((account(&self.account)?, subject(project)))
    }
}

impl Notice for ProjectAnnounced {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let project = parse_hex(self.project.as_bytes())?;
        Some((account(&self.account)?, Subject::ProjectAnnounced(project)))
    }
}

impl Notice for ProjectPartExpected {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let project = parse_hex(self.project.as_bytes())?;
        Some((
            account(&self.account)?,
            Subject::ProjectPartExpected(project),
        ))
    }
}

impl Notice for SupportReceived {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let payment = parse_hex(self.payment.as_bytes())?;
        Some((account(&self.recipient)?, Subject::SupportReceived(payment)))
    }
}

impl Notice for SupportWentBack {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let subject = if self.is_giver {
            Subject::SupportGivenBack
        } else {
            Subject::SupportTakenBack
        };
        let payment = parse_hex(self.payment.as_bytes())?;
        Some((account(&self.account)?, subject(payment)))
    }
}

impl Notice for MonthlySupportChanged {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let support = parse_hex(self.support.as_bytes())?;
        let subject = match self.change {
            MonthlyChange::ChargeFailed => Subject::MonthlyChargeFailed(support),
            MonthlyChange::Ended => Subject::MonthlyEnded(support),
            MonthlyChange::Terms => Subject::MonthlyTermsChanged(support),
            MonthlyChange::Commission => Subject::MonthlyCommissionChanged(support),
        };
        Some((account(&self.giver)?, subject))
    }
}

impl Notice for PayoutFailed {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let payout = parse_hex(self.payout.as_bytes())?;
        Some((account(&self.recipient)?, Subject::PayoutFailed(payout)))
    }
}

impl Notice for PayoutBankChanged {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = account(&self.recipient)?;
        Some((account, Subject::PayoutBankChanged(*account.as_bytes())))
    }
}

impl Notice for ShareOffered {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let project = parse_hex(self.project.as_bytes())?;
        Some((account(&self.account)?, Subject::ShareOffered(project)))
    }
}

impl Notice for FormerOwnerLogin {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let organisation = account(&self.organisation)?;
        let subject = Subject::OrganisationLoginOpen(*organisation.as_bytes());
        Some((organisation, subject))
    }
}

impl Notice for PostRemoved {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::PostRemoved(self.case()?)))
    }
}

impl Notice for CommentRemoved {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::CommentRemoved(self.case()?)))
    }
}

impl Notice for StoryRemoved {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::StoryRemoved(self.case()?)))
    }
}

impl Notice for ProfileRemoved {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::ProfileRemoved(self.case()?)))
    }
}

impl Notice for OrganisationRemoved {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::OrganisationRemoved(self.case()?)))
    }
}

impl Notice for ProjectRemoved {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::ProjectRemoved(self.case()?)))
    }
}

impl Notice for RequestRemoved {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::RequestRemoved(self.case()?)))
    }
}

impl Notice for PictureRemoved {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::PictureRemoved(self.case()?)))
    }
}

impl Notice for PostTopicRemoved {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::TopicRemoved(self.case()?)))
    }
}

impl Notice for PostAreaRemoved {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::AreaRemoved(self.case()?)))
    }
}

impl Notice for MarkedAsAd {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::MarkedAsAd(self.case()?)))
    }
}

impl Notice for MessagesWarned {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::MessagesWarned(self.case()?)))
    }
}

impl Notice for AccountSuspended {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        let subject = if self.closed {
            Subject::AccountClosed
        } else {
            Subject::AccountSuspended
        };
        Some((account, subject(self.case()?)))
    }
}

impl Notice for SuspensionEnded {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::SuspensionEnded(self.case()?)))
    }
}

impl Notice for RemovalFell {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::RemovalFell(self.case()?)))
    }
}

impl Notice for DecisionTakenBack {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::DecisionTakenBack(self.case()?)))
    }
}

impl Notice for DataGiven {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::DataGiven(self.order()?)))
    }
}

impl Notice for ReportDecided {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::ReportDecided(self.report()?)))
    }
}

impl Notice for ComplaintDecided {
    fn notice(&self) -> Option<(AccountId, Subject)> {
        let account = self.accounts().into_iter().next()?;
        Some((account, Subject::ComplaintDecided(self.complaint()?)))
    }
}

/// An event of `E` as the outbox stores it. The handler decodes it into
/// `E` itself, so that a payload that does not parse ends its delivery at
/// once instead of failing every attempt.
#[derive(Debug, Serialize, Deserialize)]
#[serde(transparent, bound = "")]
pub(crate) struct Raw<E> {
    payload: Value,
    #[serde(skip)]
    of: PhantomData<fn() -> E>,
}

impl<E: Notice> Raw<E> {
    fn parse(&self) -> Option<(AccountId, Subject)> {
        E::deserialize(&self.payload).ok()?.notice()
    }
}

impl<E: Notice> Event for Raw<E> {
    const TOPIC: &'static str = E::TOPIC;

    fn accounts(&self) -> Vec<AccountId> {
        self.parse()
            .map(|(account, _)| account)
            .into_iter()
            .collect()
    }
}

/// The handler `name` of `E`: the notification for the account the event
/// names, pointing to what it names. A redelivery finds the row and adds
/// nothing, an account that is deleted or unknown gets nothing, and so does
/// an event whose account is null, since the account was deleted before the
/// decision. A payload that does not parse is logged and dropped.
///
/// `moderation.post_removed`, `moderation.comment_removed`,
/// `moderation.story_removed`, `moderation.profile_removed`,
/// `moderation.organisation_removed`, `moderation.project_removed`,
/// `moderation.request_removed` and `moderation.picture_removed` exist only if a decision withheld the
/// content, so a removal of
/// content its author had deleted makes none. `moderation.account_suspended`
/// comes beside it for a decision that also suspended the author.
/// `moderation.report_decided` comes once for each report of a decided
/// case that still names its reporter.
/// `moderation.complaint_decided` comes once per complaint whose
/// complainant's account still stands.
/// `comments.comment_published` for a later comment under the same post
/// moves the row up instead, and so does `comments.comment_decided` for the
/// appeal of a comment whose review has one.
pub(crate) fn notify<E: Notice>(name: &'static str) -> Subscription {
    Subscription::new(
        name,
        |state: AppState, delivery: Delivery<Raw<E>>| async move {
            let Some((account, subject)) = delivery.event.parse() else {
                let named = delivery.event.payload.get("account");
                if !named.is_some_and(Value::is_null) {
                    warn!(event = %delivery.event_id, topic = E::TOPIC, "notifications: an event does not parse");
                }
                return Ok(());
            };
            let standing = state
                .account_standing()
                .ok_or("the handler state has no account standing")?;
            let made_at = delivery.occurred_at.unix_timestamp();
            let told = told(&state, account, subject).await;
            for (account, subject) in told.map_err(|failure| handler_error(&failure))? {
                store::add(state.pool(), standing, &account, subject, made_at)
                    .await
                    .map_err(|failure| handler_error(&failure))?;
            }
            Ok(())
        },
    )
}

/// Who is told of `subject`: the account the event names. Of the money of an
/// organisation only its owners, since they can act at the payment provider.
async fn told(
    state: &AppState,
    account: AccountId,
    subject: Subject,
) -> Result<Vec<(AccountId, Subject)>, Failure> {
    let of_owners = match subject {
        Subject::PayoutFailed(_) => Subject::OrganisationPayoutFailed(*account.as_bytes()),
        Subject::PayoutBankChanged(id) => Subject::OrganisationPayoutBankChanged(id),
        Subject::OrganisationLoginOpen(_) => subject,
        _ => return Ok(vec![(account, subject)]),
    };
    let missing = Failure::Internal("the handler state has no organisations");
    let pages = state.published_organisations().ok_or(missing)?;
    let conn = &mut *state.pool().acquire().await?;
    let owners = pages.owners(conn, account.as_bytes()).await?;
    if owners.is_empty() {
        // A person, or an organisation that closed and is told nothing.
        return Ok(vec![(account, subject)]);
    }
    Ok(owners.into_iter().map(|owner| (owner, of_owners)).collect())
}

/// An event after which a story can mention somebody else than before.
pub(crate) trait OfMention: Event {
    fn story(&self) -> Option<ContentId>;
}

impl OfMention for StoryMentionChanged {
    fn story(&self) -> Option<ContentId> {
        self.story()
    }
}

impl OfMention for StoryEnded {
    fn story(&self) -> Option<ContentId> {
        self.story()
    }
}

/// The handler `name` of `E`: whoever the story mentions now has its
/// notification, and nobody else has one, whatever the order in which the
/// events of one story arrive. See [`store::follow_mention`].
pub(crate) fn follow_mention<E: OfMention>(name: &'static str) -> Subscription {
    Subscription::new(name, |state: AppState, delivery: Delivery<E>| async move {
        let story = delivery.event.story().ok_or("the event names no story")?;
        let standing = state.account_standing();
        let standing = standing.ok_or("the handler state has no account standing")?;
        let stories = state.published_stories();
        let stories = stories.ok_or("the handler state has no stories")?;
        let made_at = delivery.occurred_at.unix_timestamp();
        store::follow_mention(state.pool(), standing, stories, &story, made_at)
            .await
            .map_err(|failure| handler_error(&failure))
    })
}

/// The handler of `identity.account_keys_changed`: marks the account's
/// other devices to be woken. The device the change is about is left out by
/// its key, so it is not woken if it registered before this ran.
pub(crate) fn wake_on_changed_keys() -> Subscription {
    Subscription::new(
        "wake_devices",
        |state: AppState, delivery: Delivery<AccountKeysChanged>| async move {
            let ids = delivery.event.ids();
            let (account, device) = ids.ok_or("the event names no device")?;
            push::mark(state.pool(), &account, Some(&device))
                .await
                .map_err(|err| handler_error(&err.into()))
        },
    )
}

/// The handler of `organisations.root_key_changed`: marks every device of the
/// owner or admin to be woken, as for a sign-in. No device is left out: the one
/// that changed the key can be a thief's, and the hub does not say which it was.
pub(crate) fn wake_on_organisation_key() -> Subscription {
    Subscription::new(
        "wake_for_organisation_key",
        |state: AppState, delivery: Delivery<OrganisationKeyChanged>| async move {
            let account = account(&delivery.event.account).ok_or("the event names no account")?;
            push::mark(state.pool(), &account, None)
                .await
                .map_err(|err| handler_error(&err.into()))
        },
    )
}

/// The handler of `payments.payout_bank_changed`: marks every device of the
/// recipient, or of each owner of an organisation, to be woken, as for a
/// sign-in. No device is left out, for the reason above.
pub(crate) fn wake_on_payout_bank() -> Subscription {
    Subscription::new(
        "wake_for_payout_bank",
        |state: AppState, delivery: Delivery<PayoutBankChanged>| async move {
            let notice = delivery.event.notice();
            let (account, subject) = notice.ok_or("the event names no account")?;
            let told = told(&state, account, subject).await;
            for (account, _) in told.map_err(|failure| handler_error(&failure))? {
                push::mark(state.pool(), &account, None)
                    .await
                    .map_err(|err| handler_error(&err.into()))?;
            }
            Ok(())
        },
    )
}

/// The handler of `identity.device_revoked`: removes the push target of a
/// device that signed out, and has a revoked one woken a last time.
pub(crate) fn end_target_on_revocation() -> Subscription {
    Subscription::new(
        "end_push_target",
        |state: AppState, delivery: Delivery<DeviceRevoked>| async move {
            let ids = delivery.event.ids();
            let (_, device) = ids.ok_or("the revocation event names no device")?;
            push::end(&state, &device, delivery.event.signed_out)
                .await
                .map_err(|err| handler_error(&err.into()))
        },
    )
}

/// The handler of `identity.account_deleted`: removes the account's
/// notifications and push targets.
pub(crate) fn erase_on_deletion() -> Subscription {
    Subscription::new(
        "erase_account",
        |state: AppState, delivery: Delivery<AccountDeleted>| async move {
            let account = delivery
                .event
                .account_id()
                .ok_or("the deletion event names no account")?;
            store::erase(state.pool(), &account)
                .await
                .map_err(|failure| handler_error(&failure))
        },
    )
}

/// The section `notifications`: one record of kind `notification` per
/// notification the hub keeps, oldest first, as the route answers it, also
/// one the route leaves out, but none that names a deleted follower, and
/// one of kind `push_target` per device the hub wakes. That one leaves the
/// address out: whoever has it could be the one to wake the device. An
/// account that chose pushes for news has one of kind `push_choice` too, and
/// one that chose them for messages one of kind `message_push_choice`. One
/// with quiet hours has one of kind `quiet_hours`.
pub(crate) struct NotificationsExport;

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(err) => ExportError::Database(err),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::Refused { .. } | Failure::Problem(_) => {
            ExportError::Internal("a read of the export was refused")
        }
    }
}

async fn write(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let mut after = 0;
    loop {
        let page = store::export_page(conn, account, after)
            .await
            .map_err(export_error)?;
        let full = i64::try_from(page.len()) == Ok(store::BATCH);
        let followers: Vec<AccountId> = page
            .iter()
            .filter_map(|row| row.subject.follower())
            .collect();
        let gone = standing.deleted(conn, &followers).await?;
        for stored in page {
            after = stored.seq;
            if stored.subject.follower().is_some_and(|f| gone.contains(&f)) {
                continue;
            }
            sink.record("notification", &view(stored, &Known::default()))
                .await?;
        }
        if !full {
            break;
        }
    }
    for (device, kind) in push::registered(conn, account).await? {
        let target = json!({"device_key_id": ws_core::hex(&device), "kind": kind});
        sink.record("push_target", &target).await?;
    }
    let choice = news::exported(conn, account).await.map_err(export_error)?;
    if let Some((news, told)) = choice {
        let choice = json!({"news": news, "told_up_to": told});
        sink.record("push_choice", &choice).await?;
    }
    if messages::chosen(conn, account).await? {
        sink.record("message_push_choice", &json!({"on": true}))
            .await?;
    }
    let quiet = quiet::chosen(conn, account).await.map_err(export_error)?;
    if quiet != QuietHours::Off {
        sink.record("quiet_hours", &quiet).await?;
    }
    Ok(())
}

impl AccountExport for NotificationsExport {
    fn section(&self) -> &'static str {
        "notifications"
    }

    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        standing: &'a dyn AccountStanding,
        _blocks: Option<&'a dyn BlockCheck>,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        Box::pin(write(conn, standing, account, sink))
    }
}
