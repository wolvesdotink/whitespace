//! The bodies the routes read and answer.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{AreaView, DerivationView, PageWords, ProfileField, RequestWords};

use super::crime::CrimeReportView;
use super::orders::{Order, OrderView};
use crate::{
    CaseState, Category, Closing, Complaint, ComplaintOutcome, ContentKind, Ground, NotFollowed,
    OrderEnded, Outcome, Party, Reach, ReviewOutcome, StartedBy, UnfoundedMeasure,
};

/// A report of a post, of a comment under a post, of a story, of a profile,
/// of an organisation, of a project, of a request to work together or of
/// messages. It names a post by `post_id`, a comment by `post_id` and
/// `comment_id`, and with one member alone a story by `story_id`, a profile by
/// `account`, an organisation by `organisation_id`, a project by `project_id`
/// and a request by `collaboration_request_id`. It names messages by `account`,
/// `group_id` and `messages`.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewReport {
    /// The post id, 66 lowercase hex digits, as the posts routes name a
    /// post: the post reported, or the post the reported comment stands
    /// under.
    #[serde(default)]
    pub post_id: Option<String>,
    /// For a report of a comment only: the comment id, 66 lowercase hex
    /// digits, as the comments routes name a comment.
    #[serde(default)]
    pub comment_id: Option<String>,
    /// For a report of a story: the story id, 66 lowercase hex digits, as
    /// the stories routes name a story.
    #[serde(default)]
    pub story_id: Option<String>,
    /// For a report of a profile: the id of its account, 32 lowercase hex
    /// digits. The report is about the words the profile shows when the hub
    /// takes it. For a report of messages: the account that sent all of them,
    /// not the caller's own.
    #[serde(default)]
    pub account: Option<String>,
    /// For a report of an organisation: its id, 32 lowercase hex digits. The
    /// report is about the words its public page shows when the hub takes it.
    #[serde(default)]
    pub organisation_id: Option<String>,
    /// For a report of a project: its id, 32 lowercase hex digits, by the
    /// same rule.
    #[serde(default)]
    pub project_id: Option<String>,
    /// For a report of what the other side wrote in a request to work together:
    /// the id of the request, 32 lowercase hex digits. Only the two sides
    /// report it. The report is about the title and the brief, if that side
    /// sent the request, about the newest terms it wrote, and about the words of
    /// the drafts that the hub keeps of it, also of a story that ran, and its
    /// answers to those of the other side, as they are when the hub takes it.
    #[serde(default)]
    pub collaboration_request_id: Option<String>,
    /// For a report of messages: the id of their conversation, 64 lowercase
    /// hex digits. The hub does not keep it with the case.
    #[serde(default)]
    pub group_id: Option<String>,
    /// For a report of messages: 1 to 20 of them, no message twice.
    #[serde(default)]
    pub messages: Vec<ReportedMessage>,
    /// What the report says is wrong.
    pub category: Category,
    /// Whether the reporter holds the post to be illegal or against the
    /// guideline.
    pub ground: Ground,
    /// Why, in plain text: 1 to 2000 characters, not only white space, no
    /// control characters but line feed and tab.
    pub explanation: String,
    /// For the ground `illegal` only, and then required and true: the
    /// reporter believes the report accurate and complete, in good faith.
    #[serde(default)]
    pub good_faith: Option<bool>,
    /// For the ground `illegal` outside the category `child_sexual_abuse`
    /// only, and then required: the reporter's name, 1 to 200 characters.
    #[serde(default)]
    pub name: Option<String>,
    /// Required with `name`, and only with it: the reporter's email
    /// address, at most 254 characters, with one `@` and text on both
    /// sides. The hub sends it no mail yet.
    #[serde(default)]
    pub email: Option<String>,
    /// For a report without an account only, and then required: 32 bytes the
    /// client draws from a cryptographically secure random source for this
    /// report, 64 lowercase hex digits. The code follows from it, so the
    /// client keeps it secret, sends it again with a repeat after a lost
    /// answer, and never uses it for another report.
    #[serde(default)]
    pub request_id: Option<String>,
}

/// Leaves everything out: it names a conversation and who reports.
impl std::fmt::Debug for NewReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NewReport(..)")
    }
}

/// A message as a report hands it over: what the reporter's device kept of it
/// (messaging protocol, section 12.2).
#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportedMessage {
    /// The device key id of the sender, 64 lowercase hex digits.
    pub device: String,
    /// The epoch the message was encrypted in.
    pub epoch: u64,
    /// When the hub took the message, as the queue entry said it.
    pub received_at: u64,
    /// The hub's tag on the message, 64 lowercase hex digits.
    pub tag: String,
    /// The key that opens the sender's commitment, 64 lowercase hex digits.
    pub opening_key: String,
    /// The exact plaintext, in base64url without padding.
    pub plaintext: String,
}

impl std::fmt::Debug for ReportedMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ReportedMessage(..)")
    }
}

/// The code of a report without an account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportCode {
    /// The code, 32 lowercase hex digits, as the confirmation gave it.
    pub code: String,
}

/// A complaint about the decision on a report without an account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewOpenComplaint {
    /// The code of the report, 32 lowercase hex digits, as the confirmation
    /// gave it.
    pub code: String,
    /// Why, in plain text: 1 to 2000 characters, not only white space, no
    /// control characters but line feed and tab.
    pub explanation: String,
}

/// The reporter's confirmation: the report's id and when the hub received
/// it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReportReceived {
    /// The report id, 32 lowercase hex digits.
    pub report_id: String,
    /// When the hub received the report, in seconds since the Unix epoch.
    pub received_at: i64,
    /// Only for a report without an account: the code that reads what became
    /// of it, 32 lowercase hex digits. The hub stores its digest alone and
    /// cannot give it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// The content a case names.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ContentRef {
    /// What kind of content.
    pub kind: ContentKind,
    /// The account id of the author of the post or the story, of the
    /// comment's writer, of the profile, or of whoever sent the messages, 32 lowercase hex digits, or null
    /// once the hub deleted that account. Always null for an organisation,
    /// which has owners and no author.
    pub author: Option<String>,
    /// The post id, 66 lowercase hex digits: the post, or the post the
    /// comment stands under. Read a reported post through
    /// `GET /moderation/cases/{case_id}/post`, a comment through
    /// `GET /moderation/cases/{case_id}/comment` and the post above it
    /// through `GET /posts/{post_id}`.
    /// Absent for a story and a profile, whose words a moderator reads
    /// through `GET /moderation/cases/{case_id}/profile`, and for messages,
    /// read through `GET /moderation/cases/{case_id}/messages`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_id: Option<String>,
    /// For a comment only: the comment id, 66 lowercase hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_id: Option<String>,
    /// For a story only: the story id, 66 lowercase hex digits. Read the
    /// story through `GET /moderation/cases/{case_id}/story`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_id: Option<String>,
    /// For an organisation only: its id, 32 lowercase hex digits. Read its
    /// words through `GET /moderation/cases/{case_id}/organisation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organisation_id: Option<String>,
    /// For a project only: its id, 32 lowercase hex digits. Read its words
    /// through `GET /moderation/cases/{case_id}/project`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// For a request to work together only: its id, 32 lowercase hex digits.
    /// Read the words through `GET /moderation/cases/{case_id}/request`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collaboration_request_id: Option<String>,
}

/// An open case as the queue lists it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseSummary {
    /// The case id, 32 lowercase hex digits.
    pub case_id: String,
    /// What the case names.
    pub content: ContentRef,
    /// What started the case: `report`, `appeal`, `order` or `scan`.
    pub started_by: StartedBy,
    /// When the case opened, in seconds since the Unix epoch.
    pub opened_at: i64,
    /// How many reports the case holds. Only the queue, which requires
    /// `moderate`, shows it. Zero for an appeal case.
    pub report_count: i64,
    /// The categories the reports name, each once, the urgent ones first:
    /// what the reporters chose, not a finding. Empty for an appeal case.
    pub categories: Vec<Category>,
    /// Whether a report of the case says `illegal`.
    pub illegal: bool,
    /// Whether an order of an authority names the content.
    pub ordered: bool,
    /// By when the first of these orders must be met, in seconds since the
    /// Unix epoch, or null without an order or a deadline.
    pub deadline_at: Option<i64>,
}

/// A page of the queue.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseList {
    /// Open cases, those an order names first, by their deadline, then those
    /// with a report in an urgent category; within these and within the
    /// others, those with an `illegal` report first, then oldest first. At
    /// most 50.
    pub cases: Vec<CaseSummary>,
    /// How many cases are open, on every page of the queue together.
    pub open_count: i64,
    /// How many of them have a report in an urgent category.
    pub urgent_count: i64,
    /// The cursor of the first page after the urgent cases, or null while
    /// there are none. Treat it as opaque.
    pub after_urgent: Option<String>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
}

/// The name and email address an `illegal` report gave.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Contact {
    /// The reporter's name.
    pub name: String,
    /// The reporter's email address.
    pub email: String,
}

/// A report of a case, as a moderator reads it. It never names the
/// reporter's account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReportView {
    /// The report id, 32 lowercase hex digits.
    pub report_id: String,
    /// When the hub received the report, in seconds since the Unix epoch.
    pub received_at: i64,
    /// What the report says is wrong.
    pub category: Category,
    /// Illegal or against the guideline.
    pub ground: Ground,
    /// The reporter's explanation.
    pub explanation: String,
    /// For an `illegal` report outside `child_sexual_abuse`, the name and
    /// email address the reporter gave, until the hub clears them some time
    /// after the last decision; otherwise null.
    pub contact: Option<Contact>,
    /// Whether the reporter sent it without an account.
    pub without_account: bool,
    /// What the decision said of this report, if it is manifestly unfounded.
    /// Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfounded: Option<Unfounded>,
    /// What the decision can say of this report as manifestly unfounded, and
    /// what counts for that. Absent when it can say nothing: for a closed
    /// case, a report without an account or of a deleted one, and a report in
    /// an urgent category.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reporter_record: Option<ReporterRecord>,
}

/// A report that a moderator found manifestly unfounded, and what followed for
/// its reporter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Unfounded {
    /// What followed.
    pub measure: UnfoundedMeasure,
    /// For `set_aside`, until when the hub sets their reports aside, in
    /// seconds since the Unix epoch; otherwise null.
    pub until: Option<i64>,
    /// When a complaint or a removal of the content lifted it, in seconds
    /// since the Unix epoch, or null while it stands. Nothing of it holds or
    /// counts from then on.
    pub lifted_at: Option<i64>,
}

/// What a moderator reads of the reporter of a report beside it: numbers of
/// the last 184 days, of cases other than this one, and no name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReporterRecord {
    /// How many of their reports were decided.
    pub reports: i64,
    /// How many of these were manifestly unfounded and still count.
    pub unfounded: i64,
    /// What the decision can say of this report: `counted` always, `warned`
    /// after an unfounded one that counts, and `set_aside` once a warning was
    /// decided before they sent this one.
    pub measures: Vec<UnfoundedMeasure>,
}

/// Who the comment a case names is served to now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaseCommentState {
    /// To everyone, in the post's list.
    Published,
    /// Hidden by the post's author: to the writer and the post's author.
    Hidden,
    /// Withheld by a moderator's removal: to the writer, and to a
    /// moderator through the case.
    Withheld,
    /// Held by the reviewer: only the writer sees it.
    Held,
    /// Sent back by the reviewer with a reason: only the writer sees it.
    Rephrase,
    /// The reviewer could not judge it: only the writer sees it.
    Unreviewable,
    /// To a moderator alone, through the case, while the case needs it: the
    /// writer deleted it, or it went with its post.
    Deleted,
    /// To nobody: the hub holds it no more, or an account went with it, the
    /// writer's from the moment of its deletion. The answer holds none of its
    /// text.
    Gone,
}

/// The key directory's answers a moderator needs to verify the post, the
/// comment or the story a case names, as the public reads serve them
/// (section 11 of docs/protocol/posts.md, section 9 of
/// docs/protocol/comments.md and of docs/protocol/stories.md).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct CaseDirectory {
    /// The key standing envelopes (structure type 49) of the device keys
    /// that signed the content, in base64url without padding.
    pub key_standings: Vec<String>,
    /// The hub key certificate envelopes (structure type 48) of the hub
    /// media key that signed the record and of the hub directory key, in
    /// base64url without padding.
    pub hub_key_certificates: Vec<String>,
}

/// The comment a case names, as the hub holds it now. The hub does not
/// vouch for the text: a client verifies the signature as for the post's
/// list.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseComment {
    /// The comment's writer, the `author` of the case, 32 lowercase hex
    /// digits, or null once the hub deleted that account.
    pub writer: Option<String>,
    /// Who the comment is served to now.
    pub state: CaseCommentState,
    /// The reviewer's reason for holding or sending back the comment, for
    /// `held` and `rephrase` only. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The comment envelope in base64url without padding, null when gone.
    pub comment: Option<String>,
    /// The comment record in base64url without padding, null when gone.
    pub record: Option<String>,
    /// Hub data, outside every signature: when the hub published the
    /// comment, in seconds since the Unix epoch, null when gone or not yet
    /// published.
    pub published_at: Option<u64>,
    /// The directory answers to verify the comment, empty when gone.
    pub directory: CaseDirectory,
}

/// What moderation decisions left of the post a case names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CasePostState {
    /// No removal withholds the post itself: the hub serves it wherever it
    /// serves the posts of its author's account.
    Published,
    /// A moderator's removal withholds it: its author alone reads it, and
    /// staff through its case.
    Withheld,
    /// A removal withholds it, and its author deleted it. The hub
    /// keeps it for a complaint, and a reversal of the removal deletes it.
    WithheldDeleted,
    /// Its author deleted it, and no removal withholds it. The hub keeps it
    /// for its case alone, while the case or a complaint against its decision
    /// is open.
    Deleted,
    /// The author or the account deletion removed it. The hub holds nothing
    /// of it, and neither does the answer.
    Gone,
}

/// The post a case is about, as the hub holds it now. The hub does not vouch
/// for it: a client verifies the signatures as for `GET /posts/{post_id}`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CasePost {
    /// The post's author, the `author` of the case, 32 lowercase hex
    /// digits, or null once the hub deleted that account.
    pub author: Option<String>,
    /// What moderation decisions left of the post.
    pub state: CasePostState,
    /// The topic its author gave it, which `topic_removed` can take off.
    /// Absent for a post without one, deleted or withheld.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// The place its author said it is about, which `area_removed` can take off.
    /// Absent as the topic is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<AreaView>,
    /// `true` if it has the hub's mark of `marked_as_ad`. Absent otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub marked_as_ad: bool,
    /// The id of the organisation that paid for the post as a part of a
    /// collaboration, 32 lowercase hex digits, whoever reads its page. Absent
    /// for every other post, and once that account is deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub paid_by: Option<String>,
    /// The post envelope in base64url without padding, null when gone.
    pub post: Option<String>,
    /// The publication record in base64url without padding, null when gone.
    pub record: Option<String>,
    /// The manifest envelope of a post with media in base64url without
    /// padding, null for one without and when gone.
    pub manifest: Option<String>,
    /// The content ids of the manifest's objects the hub delisted, whose
    /// bytes its provider no longer serves.
    pub delisted: Vec<String>,
    /// What the hub derived from each video and each file of sound of the
    /// post, as `GET /posts/{post_id}` answers it. `GET
    /// /moderation/cases/{case_id}/images/{content_id}` serves the derived
    /// objects, also when nobody else gets them. Absent if there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derivations: Vec<DerivationView>,
    /// The directory answers to verify the post, empty when gone.
    pub directory: CaseDirectory,
}

/// Whether the hub serves the story a case names now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaseStoryState {
    /// To everyone, until it ends.
    Live,
    /// To nobody: a moderator's removal withholds it until it ends.
    Withheld,
    /// To nobody: it ended, and the hub keeps it for the case.
    Ended,
    /// To nobody: its author deleted it, and the hub keeps it for the case.
    Deleted,
    /// To nobody: the account deletion removed it, or it ended or its author
    /// deleted it and its case needs it no more: 184 days have passed since the
    /// decision and no complaint is open, or it was deleted and no removal
    /// stands. A complaint after that finds no story. The answer holds nothing
    /// of it.
    Gone,
}

/// The story a case names, as the hub holds it now. The hub does not vouch
/// for it: a client verifies the signatures, at the publication time in the
/// record, since the story may have ended.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseStory {
    /// The story's author, the `author` of the case, 32 lowercase hex
    /// digits, or null once the hub deleted that account.
    pub author: Option<String>,
    /// Whether the hub serves the story now.
    pub state: CaseStoryState,
    /// As in `CasePost`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub marked_as_ad: bool,
    /// The id of the organisation that paid for the story as a part of a
    /// collaboration, 32 lowercase hex digits, whoever reads its page. Absent
    /// for every other story, and once that account is deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub paid_by: Option<String>,
    /// The story envelope in base64url without padding, null when gone.
    pub story: Option<String>,
    /// The publication record in base64url without padding, null when gone.
    pub record: Option<String>,
    /// The manifest envelope of a story with media in base64url without
    /// padding, null for a text story and when gone.
    pub manifest: Option<String>,
    /// The opening of the story's mention in base64url without padding, as
    /// `GET /stories/by-account/{account}` serves it. Absent for a story
    /// without one and once the mentioned person took their name out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub mention: Option<String>,
    /// The content ids of the manifest's objects the hub delisted.
    pub delisted: Vec<String>,
    /// What the hub derived from the story's video, as in `CasePost`.
    /// Absent if there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derivations: Vec<DerivationView>,
    /// The directory answers to verify the story, empty when gone.
    pub directory: CaseDirectory,
}

/// The words of a profile: what its owner wrote and every public read of it
/// shows.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseProfileWords {
    /// The handle, in lowercase.
    pub handle: String,
    /// The display name. Isolate it as the profiles routes say.
    pub display_name: String,
    /// The bio, or null.
    pub bio: Option<String>,
    /// What the person collects money for. Absent if they hide it, unless
    /// `now` still says what is reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    /// The links, one to a line. Absent when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<String>,
    /// What the person says they are. Absent when they say nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The legal notice. Absent when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legal_notice: Option<String>,
}

/// Whether the hub shows the profile a case names now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaseProfileState {
    /// To everyone, with the words in `now`.
    Shown,
    /// To its owner alone: a moderator's removal withholds the handle.
    Withheld,
    /// To nobody: the owner deleted it, or the hub deleted the account.
    Gone,
}

/// The profile a case names: the words the case is about, beside what the
/// profile says now. A profile is not signed, so the hub vouches for both.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseProfile {
    /// The profile's account, the `author` of the case, 32 lowercase hex
    /// digits, or null once the hub deleted that account.
    pub account: Option<String>,
    /// Whether the hub shows the profile now.
    pub state: CaseProfileState,
    /// The words the profile had when the case opened. The case is about
    /// these, and a removal withholds a field only while `now` says the same
    /// in it. Null once the hub deleted the account.
    pub reported: Option<CaseProfileWords>,
    /// What the profile says now, withheld fields included, null when gone.
    pub now: Option<CaseProfileWords>,
    /// The fields of `now` that a removal withholds, so that only the owner
    /// reads them.
    pub withheld_fields: Vec<ProfileField>,
    /// The picture of its page.
    pub pictures: CasePictures,
}

/// The picture of the page a case names, by content id. The bytes of both are
/// at `GET /moderation/cases/{case_id}/images/{content_id}`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CasePictures {
    /// The one the page showed when the case opened, which the case is about.
    /// Null without one.
    pub reported: Option<String>,
    /// The one the page has now, also a removed one. Null without one.
    pub now: Option<String>,
    /// Whether a removal withholds `now`.
    pub removed: bool,
}

/// Who reads the page of the organisation or the project a case names now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaseOrganisationState {
    /// Everyone with an account, with the words in `now`.
    Shown,
    /// Its members alone: the organisation is not verified any more.
    Unverified,
    /// Its members alone: a removal withholds it.
    Withheld,
    /// Nobody: the organisation closed.
    Gone,
}

/// The organisation a case names: the words the case is about, beside what
/// its page says now. A page is not signed, so the hub vouches for both.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseOrganisation {
    /// The organisation's id, 32 lowercase hex digits.
    pub organisation_id: String,
    /// Who reads its page now.
    pub state: CaseOrganisationState,
    /// The words its public page had when the case opened.
    pub reported: PageWords,
    /// What its page says now, null when gone.
    pub now: Option<PageWords>,
    /// The picture of its page.
    pub pictures: CasePictures,
}

/// The project a case names, as [`CaseOrganisation`] an organisation. Its
/// words hold no website and no legal notice.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseProject {
    /// The project's id, 32 lowercase hex digits.
    pub project_id: String,
    /// Who reads its page now.
    pub state: CaseOrganisationState,
    /// The words its public page had when the case opened.
    pub reported: PageWords,
    /// What its page says now, null when gone.
    pub now: Option<PageWords>,
    /// The picture of its page.
    pub pictures: CasePictures,
}

/// Where the request to work together that a case names stands now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaseRequestState {
    /// Nothing withholds it. Its two sides read it as far as it has not ended.
    Shown,
    /// A removal withholds it: nobody accepts it, neither side writes or signs,
    /// and both read only the terms that both signed.
    Withheld,
    /// The hub no longer has it.
    Gone,
}

/// The request to work together a case names: what one of its two sides, the
/// author of the case, wrote in it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseRequest {
    /// The request's id, 32 lowercase hex digits.
    pub collaboration_request_id: String,
    /// Where it stands now.
    pub state: CaseRequestState,
    /// The words as they were when the case opened, or null once the hub
    /// deleted the account of who wrote them.
    pub reported: Option<RequestWords>,
    /// Whether the same side wrote a newer version of the terms since. The case
    /// is not about that one.
    pub has_newer_terms: bool,
}

/// The messages a case is about.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseMessages {
    /// The account that sent them, the `author` of the case, 32 lowercase hex
    /// digits, or null once the hub deleted that account.
    pub account: Option<String>,
    /// The messages, in the order in which the hub took them. Those of one
    /// second stand in the order the reporter gave. Others can lie between
    /// them, also those the reporter wrote, and the hub cannot see that.
    pub messages: Vec<CaseMessage>,
}

/// A reported message.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseMessage {
    /// The id its sender gave it, 32 lowercase hex digits.
    pub message_id: String,
    /// When the hub took it, in seconds since the Unix epoch.
    pub received_at: i64,
    /// The id of the message of the same account that it answers, or null. If
    /// none of the others has it, that message is not in the report.
    pub replies_to: Option<String>,
    /// Whether it answers a message of somebody else, the reporter or another
    /// member. Which one, the hub does not say: whoever sends a message
    /// chooses its id, also one that another message has.
    pub replies_to_other: bool,
    /// Whether it answers a story. Which one, the hub does not say: nothing
    /// proves that there is such a story, or whose it is.
    pub replies_to_story: bool,
    /// The text, exactly as sent, or the caption of the photo, which can be
    /// empty.
    pub text: String,
    /// For a message with a photo, the MIME type its sender gave it. `GET
    /// /moderation/cases/{case_id}/messages/{message_id}/photo` serves the
    /// photo. Absent for a message without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo: Option<String>,
}

impl std::fmt::Debug for CaseMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CaseMessage(..)")
    }
}

/// A case with its reports.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseView {
    /// The case id, 32 lowercase hex digits.
    pub case_id: String,
    /// What the case names.
    pub content: ContentRef,
    /// The handle the content's author has now, also one a removal hides.
    /// Null without a profile, for an organisation and once the author's
    /// account is deleted.
    pub author_handle: Option<String>,
    /// The name of the content's author, if that is an organisation, which
    /// published it in its own name. No decision suspends or closes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_organisation: Option<String>,
    /// What started the case: `report`, `appeal`, `order` or `scan`.
    pub started_by: StartedBy,
    /// Where the case stands.
    pub state: CaseState,
    /// When the case opened, in seconds since the Unix epoch.
    pub opened_at: i64,
    /// The reports, oldest first. Empty for an appeal case.
    pub reports: Vec<ReportView>,
    /// The decision that closed the case, or null while it is open.
    pub decision: Option<DecisionView>,
    /// The complaints against the decision, oldest first.
    pub complaints: Vec<ComplaintView>,
    /// The other member of staff who read the case last, if in the last 30
    /// minutes and, for a closed case, since its decision, otherwise null.
    /// Nothing is locked: both can decide it.
    pub read_by_other: Option<OtherRead>,
    /// What earlier decisions about the content's author allow a decision of
    /// this case to do to their account. Null for a closed case, for an
    /// appeal, for an organisation and once the author's account is deleted.
    pub author_record: Option<AuthorRecord>,
    /// How many removals of the last 184 days that stand took something that
    /// an organisation published in its own name: the one this case is about,
    /// or another that one of its owners, or the person this case is about,
    /// owned then. No measure rests on it. Absent when there is none, and for
    /// a closed case and an appeal.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub owner_removals: i64,
    /// The staff ids of who can decide the open complaints of this case,
    /// 32 lowercase hex digits each, when the reader cannot because they made
    /// the decision. Absent when the reader can decide them, and without an
    /// open complaint.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub complaints_left_to: Vec<String>,
    /// The orders of authorities that name the content, the one entered last
    /// first.
    pub orders: Vec<OrderView>,
    /// What moderators told the police about the case, the first note first.
    /// Absent when nothing was noted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crime_reports: Vec<CrimeReportView>,
    /// The pictures of the content that a list of known pictures of child abuse
    /// knows. The hub withholds the content while the case is open. Then no
    /// action says that the pictures are none of those, and shows it. Absent
    /// when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known_images: Vec<KnownImageView>,
}

/// A picture that a list knows, as the list says it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct KnownImageView {
    /// The content id of the picture, 66 lowercase hex digits.
    pub content_id: String,
    /// The name of the list.
    pub list: String,
    /// What the list calls this kind of picture, in its own words.
    pub category: String,
    /// Whether the fingerprint is the one on the list, and not only close.
    pub exact: bool,
}

/// The posts and stories of an account that wait for a person's check.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HeldList {
    /// What waits, the last one first. At most 50.
    pub held: Vec<HeldEntry>,
}

/// A post, a story or the picture of a page that nobody sees until a person
/// looked at it, or whose removal its author cannot read yet.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HeldEntry {
    /// The post id, 66 lowercase hex digits. Absent for the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_id: Option<String>,
    /// The story id, 66 lowercase hex digits. Absent for the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_id: Option<String>,
    /// The content id of the picture of the page, 66 lowercase hex digits.
    /// Absent for the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    /// Since when it waits, in seconds since the Unix epoch.
    pub since: i64,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_zero(count: &i64) -> bool {
    *count == 0
}

/// The earlier decisions about the author of a case that stand and were made
/// at or before its opening, as far as they count now. It names no other
/// case, nothing of the content, and no report that led to no removal.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AuthorRecord {
    /// The removals of the last 184 days that count as a warning, oldest
    /// first. Of several whose content was all sent before the first of them
    /// was decided, only that first one counts.
    pub removals: Vec<CountedRemoval>,
    /// Not null if the author sent this content after a removal of illegal
    /// content that stands, however long ago. A suspension on the ground
    /// `illegal` then rests on it. For a profile it holds the fields sent
    /// after it, of which the removal must name one, and else nothing.
    pub after_illegal: Option<Vec<ProfileField>>,
    /// The same for an earlier suspension that stands, also one that is over
    /// by itself, but none that a moderator ended,
    /// so that `close_account` can rest on `after_suspension`.
    pub after_suspension: Option<Vec<ProfileField>>,
    /// The same for the last of `removals`, if they are enough to suspend.
    /// Every other suspension rests on them.
    pub after_removals: Option<Vec<ProfileField>>,
}

/// An earlier removal that counts.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CountedRemoval {
    /// Illegal or against the guideline.
    pub ground: Ground,
    /// When it was decided, in seconds since the Unix epoch.
    pub decided_at: i64,
}

/// A read of a case by another member of staff, from the staff log.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OtherRead {
    /// Their staff id, 32 lowercase hex digits.
    pub staff: String,
    /// When they read the case, in seconds since the Unix epoch.
    pub read_at: i64,
}

/// A complaint against a case's decision, as a moderator reads it. It
/// never names the complainant's account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComplaintView {
    /// The complaint id, 32 lowercase hex digits, which its decision names.
    pub complaint_id: String,
    /// Who lodged it: the author of the content, or a reporter of the case.
    pub party: Party,
    /// When the hub received it, in seconds since the Unix epoch.
    pub received_at: i64,
    /// The complainant's reasons, plain text as they wrote it.
    pub explanation: String,
    /// Whether it came with the code of a report without an account.
    pub without_account: bool,
    /// Whether the decision calls the complainant's report manifestly
    /// unfounded, which `unfounded_lifted` takes back. Absent when it does not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unfounded: bool,
    /// The moderator's decision of the complaint, or null while it is open.
    pub decision: Option<ComplaintDecisionView>,
}

/// An open complaint as the staff list shows it. Its text is in the case
/// read, which writes the staff log.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComplaintSummary {
    /// The complaint id, 32 lowercase hex digits.
    pub complaint_id: String,
    /// The case whose decision it contests, 32 lowercase hex digits.
    pub case_id: String,
    /// What the case names.
    pub content: ContentRef,
    /// Who lodged it: the author of the content, or a reporter of the case.
    pub party: Party,
    /// When the hub received it, in seconds since the Unix epoch.
    pub received_at: i64,
}

/// A page of the open complaints.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComplaintList {
    /// Open complaints, oldest first. At most 50.
    pub complaints: Vec<ComplaintSummary>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
}

/// A moderator's decision of a complaint (article 20 of the Digital
/// Services Act).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewComplaintDecision {
    /// Whether the decision stands or is reversed. A reporter's complaint
    /// against a removal cannot be reversed in this version. `unfounded_lifted`
    /// is for a reporter's complaint with `unfounded` alone.
    pub outcome: ComplaintOutcome,
    /// Why, in plain text, for the complainant: 1 to 2000 characters, not
    /// only white space, no control characters but line feed and tab.
    pub reasons: String,
    /// For `reversed` on a reporter's complaint against no action only,
    /// and then required unless another complaint reversed the decision
    /// before: the removal of the post, with the members and the rules of
    /// a case's removal.
    #[serde(default)]
    pub removal: Option<NewRemoval>,
}

/// The removal a reversal of a reporter's complaint against no action
/// makes: what a decision of a case gives for `removed`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewRemoval {
    /// Required: whether the content is illegal or breaks the guideline.
    #[serde(default)]
    pub ground: Option<Ground>,
    /// For the ground `illegal` only, and then required: the law the
    /// content breaks, 1 to 200 characters on one line.
    #[serde(default)]
    pub law: Option<String>,
    /// For the ground `guideline` only, and then required: the guideline
    /// rule the content breaks.
    #[serde(default)]
    pub rule: Option<Category>,
    /// Why, in plain text, for the author, who reads it in the statement
    /// of reasons: 1 to 2000 characters, not only white space, no control
    /// characters but line feed and tab.
    pub explanation: String,
    /// For the ground `illegal` only: delist every object of the post's
    /// media, or the photos of the messages at fault, as a case's removal or
    /// warning does. Absent means false.
    #[serde(default)]
    pub delist_media: bool,
    /// For the ground `illegal` only: it is terrorist content, as in a case's
    /// removal. Absent means false.
    #[serde(default)]
    pub terrorist: bool,
    /// For a profile, and then required, or a page: the fields at fault, as a
    /// case's removal names them.
    #[serde(default)]
    pub fields: Vec<ProfileField>,
    /// For a case of messages only, and then required: the messages at fault,
    /// as a warning names them. The reversal then warns their author.
    #[serde(default)]
    pub messages: Vec<i16>,
}

/// A complaint's decision as the hub holds it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComplaintDecisionView {
    /// Whether the decision stands or was reversed.
    pub outcome: ComplaintOutcome,
    /// The moderator's reasons for the complainant.
    pub reasons: String,
    /// The staff id of the moderator who decided the complaint, 32
    /// lowercase hex digits.
    pub staff: String,
    /// Whether that moderator also made the decision the complaint
    /// contests, which the hub takes only while no other member can decide.
    pub same_moderator: bool,
    /// When the hub recorded it, in seconds since the Unix epoch.
    pub decided_at: i64,
    /// For a reversal of a reporter's complaint that removed the post: the
    /// case whose decision is the removal, 32 lowercase hex digits;
    /// otherwise null.
    pub removal_case_id: Option<String>,
}

/// A complaint against a decision (article 20 of the Digital Services
/// Act). It names the decision by exactly one of `case_id` and
/// `report_id`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewComplaint {
    /// For the author: the `case_id` of a statement of reasons, 32
    /// lowercase hex digits.
    #[serde(default)]
    pub case_id: Option<String>,
    /// For a reporter: the id of their report, 32 lowercase hex digits,
    /// whose case's decision they contest.
    #[serde(default)]
    pub report_id: Option<String>,
    /// Why, in plain text: 1 to 2000 characters, not only white space, no
    /// control characters but line feed and tab.
    pub explanation: String,
}

/// The complainant's confirmation: the complaint's id and when the hub
/// received it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComplaintReceived {
    /// The complaint id, 32 lowercase hex digits.
    pub complaint_id: String,
    /// When the hub received the complaint, in seconds since the Unix
    /// epoch.
    pub received_at: i64,
}

/// A moderator's decision of a case: the facts of a statement of reasons
/// (article 17(3) of the Digital Services Act) that the moderator gives.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewDecision {
    /// What the moderator decides.
    pub outcome: Outcome,
    /// For `removed`, `warned`, `topic_removed`, `area_removed` and `marked_as_ad`
    /// only, and then required: whether the content is illegal or breaks the
    /// guideline. For a topic, a place and the mark only `guideline`.
    #[serde(default)]
    pub ground: Option<Ground>,
    /// For the ground `illegal` only, and then required: the law the
    /// content breaks, 1 to 200 characters on one line.
    #[serde(default)]
    pub law: Option<String>,
    /// For the ground `guideline` only, and then required: the guideline
    /// rule the content breaks.
    #[serde(default)]
    pub rule: Option<Category>,
    /// Why, in plain text, for the person who will read it: 1 to 2000
    /// characters, not only white space, no control characters but line
    /// feed and tab.
    pub explanation: String,
    /// For the ground `illegal` only: delist every object of the removed
    /// post's media, at once and for good. The hosted provider stops
    /// serving the bytes and never stores them again, also for every
    /// other post that holds the same bytes, of any account. Version 1
    /// cannot undo it. For `warned` it delists the photos of the messages it
    /// names, of which one must have a photo that the hub holds: nobody loads
    /// them again. Whoever saw one can still have it. Absent means false.
    #[serde(default)]
    pub delist_media: bool,
    /// For `removed` with the ground `illegal` only: it is terrorist content (article 2(7) of
    /// Regulation (EU) 2021/784). The hub then keeps what it removes for 184
    /// days, for nobody but an authority or a court, also when the author
    /// deletes it or their account, until the decision holds no longer.
    /// Absent means false.
    #[serde(default)]
    pub terrorist: bool,
    /// For `removed` and `warned` only: also suspend the content's author until this
    /// time, in seconds since the Unix epoch, 1 to 184 days from now. On the
    /// ground `illegal` it takes an earlier removal of illegal content of the
    /// author, and on either ground two earlier removals that count do, each
    /// decided before the author sent this content, see `AuthorRecord`.
    /// Absent or null means no suspension.
    #[serde(default)]
    pub suspend_until: Option<i64>,
    /// For `removed` and `warned` only, and not beside `suspend_until`: also
    /// close the account of the content's author, which does not end by
    /// itself. `after_suspension` takes an earlier suspension of the author
    /// that stands, that no moderator ended early and that was decided before
    /// they sent this content. `grave`, for
    /// the ground `illegal` only, is the moderator's word that the content is
    /// so grave that no warning is due, which the author reads. Absent or null means the
    /// account stays open.
    #[serde(default)]
    pub close_account: Option<Closing>,
    /// For the removal of a profile, and then required: the fields at
    /// fault. The hub withholds each that still says what the case is about,
    /// and with the handle the whole profile. A profile without a bio, a goal,
    /// links, a title, a legal notice or a picture has none to name. For the
    /// removal of a page of an organisation or a project: only `picture`, which
    /// removes that alone, or nothing for the whole page.
    #[serde(default)]
    pub fields: Vec<ProfileField>,
    /// For `topic_removed` only, and then required: the topic to take off, as
    /// the case shows it. Refused if the post has another one by now.
    #[serde(default)]
    pub topic: Option<String>,
    /// For `area_removed` only, and then required: the id of the place to take
    /// off, as the case shows it. Refused if the post is about another by now.
    #[serde(default)]
    pub area: Option<String>,
    /// For `no_action` only: the reports that are manifestly unfounded, by
    /// report id, 32 lowercase hex digits, each with what follows for its
    /// reporter, of the `measures` its `reporter_record` offers.
    #[serde(default)]
    pub unfounded: BTreeMap<String, UnfoundedMeasure>,
    /// For `no_action` on content that an order of an authority names only,
    /// and then required: why the order is not followed.
    #[serde(default)]
    pub not_followed: Option<NotFollowed>,
    /// For `removed` in a case with `known_images` only, and then required:
    /// whether they are the pictures of child abuse that the list knows. True
    /// takes the ground `illegal`. The author then reads nothing of the removal
    /// until an owner says so, at the latest after 28 days, and the hub keeps
    /// what it removes as it keeps terrorist content.
    #[serde(default)]
    pub matched: Option<bool>,
    /// The `content_id` of each of the case's `known_images` that the moderator
    /// had before them. The hub decides nothing if a list knows others by now.
    /// Absent means none.
    #[serde(default)]
    pub known_images: Vec<String>,
    /// For `warned` only, and then required: the messages at fault, by their
    /// places in the case's messages, from 0. Their author reads these and no
    /// others in the statement of reasons.
    #[serde(default)]
    pub messages: Vec<i16>,
}

/// A decision as the hub holds it: what the moderator gave, and what the
/// hub adds.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DecisionView {
    /// What the moderator decided.
    pub outcome: Outcome,
    /// For `removed` and `warned`, illegal or against the guideline; otherwise null.
    pub ground: Option<Ground>,
    /// For the ground `illegal`, the law; otherwise null.
    pub law: Option<String>,
    /// For the ground `guideline`, the rule; otherwise null.
    pub rule: Option<Category>,
    /// Whether the moderator chose to delist the removed post's media, or the
    /// photos of the messages at fault.
    pub delist_media: bool,
    /// Whether the moderator removed it as terrorist content.
    pub terrorist: bool,
    /// Whether the decision withheld the content: true for a removal of
    /// content the hub still held, false for no action, for a removal of
    /// content its author or the account deletion had removed before, for
    /// one of a story that had ended, unless the draft that it ran has media,
    /// and for one of a profile whose named
    /// fields all said other words by then. A removal that withheld nothing
    /// delisted nothing either.
    pub withheld: bool,
    /// For the removal of a profile: the fields it names, in the order
    /// `handle`, `display_name`, `bio`, `goal`, `links`, `title`,
    /// `legal_notice`, `picture`. For the removal of the picture of a page
    /// alone `picture`. Absent for every other decision.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<ProfileField>,
    /// For a warning only: the places of the messages it is about in the
    /// case's messages, from 0. Absent for every other decision.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<i16>,
    /// Those of `fields` it withheld: the ones the profile still had the
    /// words or the picture of. Absent when it withheld none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub withheld_fields: Vec<ProfileField>,
    /// For `topic_removed`, the topic. Absent for every other decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// For `area_removed`, the place. Absent for every other decision, and for a
    /// place that left the list since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<AreaView>,
    /// The moderator's explanation.
    pub explanation: String,
    /// What started the case.
    pub started_by: StartedBy,
    /// Whether automated means decided. Always false: a person decides.
    pub automated: bool,
    /// How far the decision reaches.
    pub reach: Reach,
    /// When the decision's effect ends, in seconds since the Unix epoch,
    /// or null for no end.
    pub ends_at: Option<i64>,
    /// Until when the decision suspends the content's author, in seconds
    /// since the Unix epoch. Absent for a decision that suspends nobody.
    /// Once the decision no longer holds, the suspension is over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspended_until: Option<i64>,
    /// How a moderator ended the suspension before that time, if one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspension_end: Option<SuspensionEnd>,
    /// For a suspension that rests on repeated breaches: how many earlier
    /// removals of the author's content counted when it was decided. Absent
    /// for every other decision, also for a suspension that rests on an
    /// earlier removal of illegal content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counted_removals: Option<i32>,
    /// What closing the account of the content's author rests on. Absent for a
    /// decision that closes none. The account is closed until the decision no
    /// longer holds, not until `ends_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_closed: Option<Closing>,
    /// Why an order of an authority that names the content was not followed.
    /// Absent for every other decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_followed: Option<NotFollowed>,
    /// Whether the case's `known_images` are the pictures that the list knows.
    /// Absent for every decision but a removal of such a case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched: Option<bool>,
    /// Until when at the latest the author reads nothing of the decision, in
    /// seconds since the Unix epoch. Absent once they can read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untold_until: Option<i64>,
    /// Whether an authority forbids to tell of the decision, so that nobody can
    /// let the author read it earlier. The reporters read nothing of it either,
    /// unless the order came after the decision. Absent when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub silent: bool,
    /// Since when the decision no longer holds because no order of an authority
    /// does that it rested on, in seconds since the Unix epoch. Absent for
    /// every other decision, also for one that a complaint reversed or staff took back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fell_at: Option<i64>,
    /// When and why staff took the decision back, if they did: it no longer
    /// holds since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_back: Option<TakenBack>,
    /// The staff id of who took it back, 32 lowercase hex digits. Absent when
    /// nobody did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_back_by: Option<String>,
    /// The staff id of the moderator who decided, 32 lowercase hex digits.
    pub staff: String,
    /// When the hub recorded the decision, in seconds since the Unix
    /// epoch.
    pub decided_at: i64,
}

/// The end of a decision that staff take back without a complaint.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewTakeBack {
    /// Why, for the person whom the decision restricted, by the rules of
    /// `explanation`.
    pub reasons: String,
}

/// How a member of staff took a decision back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TakenBack {
    /// When, in seconds since the Unix epoch.
    pub taken_back_at: i64,
    /// Their reasons.
    pub reasons: String,
}

/// The end of a suspension that still runs, before its time.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewSuspensionEnd {
    /// Why, for the person who was suspended, by the rules of `explanation`.
    pub reasons: String,
}

/// How a moderator, whom the staff log names, ended a suspension early.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SuspensionEnd {
    /// When, in seconds since the Unix epoch.
    pub ended_at: i64,
    /// The moderator's reasons.
    pub reasons: String,
}

/// A statement of reasons (article 17(3) of the Digital Services Act)
/// about content the caller wrote: what the decision stores, without
/// anything about the reports or the moderator.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Statement {
    /// The case id, 32 lowercase hex digits: the decision's name, which a
    /// complaint will give.
    pub case_id: String,
    /// The content the decision is about.
    pub content: ContentRef,
    /// For a story only: when it was published, in seconds since the Unix
    /// epoch. Its author can read the story itself no more, and knows it by
    /// this time. Absent for a case that does not know it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<i64>,
    /// For a profile only: the words the case is about, which the profile
    /// may no longer have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<CaseProfileWords>,
    /// For an organisation only: the words its page had when the case opened,
    /// which it may no longer have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organisation: Option<StatementOrganisation>,
    /// For a project only: the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<StatementProject>,
    /// For messages only: those the warning is about. Absent once the hub
    /// holds them no more, 184 days after the decision while no complaint is
    /// open.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<StatementMessage>,
    /// For a request to work together only: the caller's words in it that the
    /// decision is about, as they were when the case opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<RequestWords>,
    /// Whether the removal withheld nothing, because the content was gone, a
    /// story had ended or the profile said other words by then. Absent when
    /// it withheld something.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub withheld_nothing: bool,
    /// For a profile: the fields the decision removed. Absent when it removed
    /// none, because the profile said other words in each of them by then. For
    /// the page of an organisation or a project: `picture` if the decision is
    /// about that alone, also when it withheld nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub withheld_fields: Vec<ProfileField>,
    /// For `topic_removed`, the topic the decision took off the post, which
    /// stays. Absent for every other decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// For `area_removed`, the place the decision took off the post, which
    /// stays. Absent for every other decision, and for a place that left the
    /// list since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<AreaView>,
    /// What was decided.
    pub outcome: Outcome,
    /// How far the decision reaches.
    pub reach: Reach,
    /// When the decision's effect ends, in seconds since the Unix epoch,
    /// or null for no end.
    pub ends_at: Option<i64>,
    /// Until when the decision suspends the content's author, in seconds
    /// since the Unix epoch. Absent for a decision that suspends nobody.
    /// Once the decision no longer holds, the suspension is over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspended_until: Option<i64>,
    /// How a moderator ended the suspension before that time, if one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspension_end: Option<SuspensionEnd>,
    /// For a suspension that rests on repeated breaches: how many earlier
    /// removals of the author's content counted when it was decided. Absent
    /// for every other decision, also for a suspension that rests on an
    /// earlier removal of illegal content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counted_removals: Option<i32>,
    /// What closing the account of the content's author rests on. Absent for a
    /// decision that closes none. The account is closed until the decision no
    /// longer holds, not until `ends_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_closed: Option<Closing>,
    /// When and why staff took the decision back without a complaint, if they
    /// did. `reversed_at` has the same time then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_back: Option<TakenBack>,
    /// When the hub recorded the decision, in seconds since the Unix
    /// epoch.
    pub decided_at: i64,
    /// What started the case: `report`, a person's report, `order`, an order
    /// of an authority, or `appeal`, never the platform's own check.
    pub started_by: StartedBy,
    /// Whether automated means decided, or found the content. Always
    /// false: a person or an authority named it and a person decided.
    pub automated: bool,
    /// Illegal or against the guideline, for a removal. Null for an
    /// appeal decision.
    pub ground: Option<Ground>,
    /// For the ground `illegal`, the law the content breaks; otherwise
    /// null.
    pub law: Option<String>,
    /// For the ground `guideline`, the rule the content breaks; otherwise
    /// null.
    pub rule: Option<Category>,
    /// The moderator's explanation of why the content breaks the law or
    /// the rule.
    pub explanation: String,
    /// Whether the decision delisted the post's media: the hub issues no
    /// grant for the bytes, in any post, and its provider stops serving
    /// them and never stores them again. Always false for a comment and a
    /// profile, which have no media, and for a post or a story that was gone
    /// before the decision. For a warning, whether it delisted the photos of
    /// the messages.
    pub media_delisted: bool,
    /// Whether the content was removed as terrorist content, a kind of illegal
    /// content. Absent when it was not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub terrorist: bool,
    /// Until when the hub keeps a copy of what it removed as terrorist content,
    /// what an authority ordered removed as such, or what shows a known picture
    /// of child abuse, or longer if an authority
    /// or a court asks for that, in seconds since the Unix epoch. Never says
    /// whether one asked for longer. Absent after that time and when it keeps
    /// none, also once the decision holds no longer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_until: Option<i64>,
    /// Whether the platform takes a complaint about the decision.
    pub complaint: Complaint,
    /// Since when the decision no longer holds, in seconds since the Unix
    /// epoch, or null while it stands: a moderator reversed it on a complaint,
    /// staff took it back, or no order of an authority holds any more that it
    /// rested on. A reversed removal no longer withholds the content; media it
    /// delisted stays delisted.
    pub reversed_at: Option<i64>,
    /// The orders of authorities against the content, the one entered first
    /// first: those the removal rests on, and any that came once it was removed.
    /// Absent when there are none, or none that the hub may tell of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orders: Vec<StatementOrder>,
    /// For the decision of an appeal only: what the review had decided. Absent
    /// also when the hub no longer holds that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<StatementReview>,
}

/// An order of an authority, as the person reads it whose content it names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct StatementOrder {
    /// The order, with where it holds and how to contest it there.
    pub order: Order,
    /// Why it no longer holds. Absent while it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<OrderEnded>,
    /// Since when, in seconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<i64>,
}

/// What the review decided of a comment that it did not publish. A program
/// read the text and its language, and nothing else; no person did, and no
/// report started it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StatementReview {
    /// What was decided.
    pub outcome: ReviewOutcome,
    /// The reason, a rule of the comment guideline: `personal_attack`,
    /// `mockery`, `demeaning_language`, `threat` or `sexual_remark`. Null for
    /// `unreviewable`, which finds nothing against the comment.
    pub reason: Option<String>,
    /// When, in seconds since the Unix epoch.
    pub decided_at: i64,
}

/// The statement of reasons about a comment that the review did not publish.
/// Only its writer sees the comment, everywhere and with no end, unless an
/// appeal publishes it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReviewStatement {
    /// The comment id, 66 lowercase hex digits.
    pub comment_id: String,
    /// The id of the post it answers, or null once the comment went with the
    /// post.
    pub post_id: Option<String>,
    /// What the review decided.
    pub review: StatementReview,
    /// Whether the writer can ask a person: `possible` through
    /// `POST /moderation/appeals`, `lodged` with the appeal's case id as
    /// `complaint_id`, or `not_available` once the writer deleted or replaced
    /// the comment, or it went with its post.
    pub complaint: Complaint,
}

/// A page of the caller's statements.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StatementList {
    /// The statements about posts, newest first.
    pub statements: Vec<Statement>,
    /// The statements about comments, newest first, each with a `content`
    /// of kind `comment`. Apart from `statements`, so that a client that
    /// knows only statements about posts shows none of them as one about a
    /// post. The lists together hold at most 50, and the cursor follows
    /// the last of all.
    pub comment_statements: Vec<Statement>,
    /// The statements about stories, newest first, each with a `content` of
    /// kind `story`, apart for the same reason and under the same bound.
    pub story_statements: Vec<Statement>,
    /// The statements about the caller's profile, newest first, each with a
    /// `content` of kind `profile` and the removed words in `profile`, apart
    /// for the same reason and under the same bound.
    pub profile_statements: Vec<Statement>,
    /// The statements about organisations the caller owns now, newest first,
    /// each with a `content` of kind `organisation` and the reported words in
    /// `organisation`, apart for the same reason and under the same bound.
    pub organisation_statements: Vec<Statement>,
    /// The statements about projects the caller owns now, by the same rule,
    /// each with the reported words in `project`.
    pub project_statements: Vec<Statement>,
    /// The statements about what the caller wrote in requests to work together,
    /// newest first, each with these words in `request`, apart for the same
    /// reason and under the same bound.
    pub request_statements: Vec<Statement>,
    /// The statements about comments that the review did not publish, newest
    /// first, apart for the same reason and under the same bound. Once a
    /// moderator decided the appeal of one, that decision stands in
    /// `comment_statements` in its place.
    pub review_statements: Vec<ReviewStatement>,
    /// The warnings for messages the caller sent, newest first, each with a
    /// `content` of kind `messages` and the messages in `messages`, apart for
    /// the same reason and under the same bound. Absent when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub message_statements: Vec<Statement>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
}

/// A message that a warning is about. It names no conversation.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct StatementMessage {
    /// When the hub took it, in seconds since the Unix epoch.
    pub received_at: i64,
    /// The text, exactly as sent, or the caption of the photo, which can be
    /// empty.
    pub text: String,
    /// Whether the message had a photo. The answer never holds the photo.
    pub photo: bool,
}

impl std::fmt::Debug for StatementMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StatementMessage(..)")
    }
}

/// The words of an organisation's page that a decision is about. The legal
/// notice the page had is left out: it can hold the private address of an
/// earlier owner.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StatementOrganisation {
    /// The name.
    pub name: String,
    /// The description, empty when there was none.
    pub description: String,
    /// The links. Absent when there were none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    /// The website, an https origin.
    pub website: Option<String>,
}

/// The words of a project's page that a decision is about.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StatementProject {
    /// The name.
    pub name: String,
    /// The description, empty when there was none.
    pub description: String,
    /// The links. Absent when there were none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
}

/// The decision of a report's case, as its reporter reads it: what was
/// decided, on which ground, that a person decided, and how to contest
/// it. Nothing of the law, the rule, the explanation, the media or the
/// moderator.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnReportDecision {
    /// When the hub recorded the decision, in seconds since the Unix
    /// epoch.
    pub decided_at: i64,
    /// What was decided.
    pub outcome: Outcome,
    /// For `removed` and `warned`, whether the content is illegal or against
    /// the guideline, and `guideline` for `topic_removed`,
    /// `area_removed` and `marked_as_ad`; otherwise null.
    pub ground: Option<Ground>,
    /// Whether automated means decided. Always false: a person decides.
    pub automated: bool,
    /// Whether the platform takes a complaint about the decision.
    pub complaint: Complaint,
    /// Since when the decision no longer holds, in seconds since the Unix
    /// epoch, or null while it stands. It never says why, nor who complained.
    pub reversed_at: Option<i64>,
    /// What holds in place of a decision of no action that a complaint
    /// reversed: the removal of the post. Null while the decision stands,
    /// and for a reversed removal, which no decision replaces.
    pub replaced_by: Option<ReplacingRemoval>,
    /// What the decision said of the caller's report, if a moderator found it
    /// manifestly unfounded. Absent otherwise. A complaint about the decision
    /// contests it too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfounded: Option<Unfounded>,
}

/// The removal that holds in place of a reversed decision of no action.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReplacingRemoval {
    /// What was decided: `removed`, or `warned` for messages.
    pub outcome: Outcome,
    /// Whether the post was removed as illegal or as against the
    /// guideline.
    pub ground: Option<Ground>,
    /// When the hub recorded the removal, in seconds since the Unix
    /// epoch.
    pub decided_at: i64,
    /// Since when the removal no longer holds, in seconds since the Unix
    /// epoch, or null while it stands.
    pub reversed_at: Option<i64>,
}

/// A report the caller sent, with the decision of its case.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnReport {
    /// The report id, 32 lowercase hex digits, as the confirmation gave
    /// it.
    pub report_id: String,
    /// When the hub received the report, in seconds since the Unix epoch.
    pub received_at: i64,
    /// What the caller said is wrong.
    pub category: Category,
    /// The post id the report named, 66 lowercase hex digits, or for a
    /// report of a comment the post the comment stands under.
    pub post_id: String,
    /// For a report of a comment only: the comment id, 66 lowercase hex
    /// digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_id: Option<String>,
    /// The decision of the report's case, or null while the case is open.
    pub decision: Option<OwnReportDecision>,
}

/// A report of a story the caller sent, with the decision of its case.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnStoryReport {
    /// The report id, 32 lowercase hex digits, as the confirmation gave
    /// it.
    pub report_id: String,
    /// When the hub received the report, in seconds since the Unix epoch.
    pub received_at: i64,
    /// What the caller said is wrong.
    pub category: Category,
    /// The story id the report named, 66 lowercase hex digits.
    pub story_id: String,
    /// The decision of the report's case, or null while the case is open.
    pub decision: Option<OwnReportDecision>,
}

/// A report of a profile the caller sent, with the decision of its case.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnProfileReport {
    /// The report id, 32 lowercase hex digits, as the confirmation gave
    /// it.
    pub report_id: String,
    /// When the hub received the report, in seconds since the Unix epoch.
    pub received_at: i64,
    /// What the caller said is wrong.
    pub category: Category,
    /// The account whose profile the report named, 32 lowercase hex digits,
    /// or null once the hub deleted that account.
    pub account: Option<String>,
    /// The decision of the report's case, or null while the case is open.
    pub decision: Option<OwnReportDecision>,
}

/// A report of an organisation the caller sent, with the decision of its
/// case.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnOrganisationReport {
    /// The report id, 32 lowercase hex digits, as the confirmation gave
    /// it.
    pub report_id: String,
    /// When the hub received the report, in seconds since the Unix epoch.
    pub received_at: i64,
    /// What the caller said is wrong.
    pub category: Category,
    /// The organisation the report named, 32 lowercase hex digits.
    pub organisation_id: String,
    /// The decision of the report's case, or null while the case is open.
    pub decision: Option<OwnReportDecision>,
}

/// A report of a project the caller sent, with the decision of its case.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnProjectReport {
    /// The report id, 32 lowercase hex digits, as the confirmation gave
    /// it.
    pub report_id: String,
    /// When the hub received the report, in seconds since the Unix epoch.
    pub received_at: i64,
    /// What the caller said is wrong.
    pub category: Category,
    /// The project the report named, 32 lowercase hex digits.
    pub project_id: String,
    /// The decision of the report's case, or null while the case is open.
    pub decision: Option<OwnReportDecision>,
}

/// A report of what the other side wrote in a request to work together, with
/// the decision of its case.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnRequestReport {
    /// The report id, 32 lowercase hex digits, as the confirmation gave
    /// it.
    pub report_id: String,
    /// When the hub received the report, in seconds since the Unix epoch.
    pub received_at: i64,
    /// What the caller said is wrong.
    pub category: Category,
    /// The request the report named, 32 lowercase hex digits.
    pub collaboration_request_id: String,
    /// The decision of the report's case, or null while the case is open.
    pub decision: Option<OwnReportDecision>,
}

/// A report of messages the caller sent, with the decision of its case. It
/// names neither the messages nor their conversation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnMessagesReport {
    /// The report id, 32 lowercase hex digits, as the confirmation gave
    /// it.
    pub report_id: String,
    /// When the hub received the report, in seconds since the Unix epoch.
    pub received_at: i64,
    /// What the caller said is wrong.
    pub category: Category,
    /// The account that sent the messages, 32 lowercase hex digits, or null
    /// once the hub deleted that account.
    pub account: Option<String>,
    /// The decision of the report's case, or null while the case is open.
    pub decision: Option<OwnReportDecision>,
}

/// A page of the caller's reports.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnReportList {
    /// The reports of posts, newest first.
    pub reports: Vec<OwnReport>,
    /// The reports of comments, newest first, each with `comment_id`.
    /// Apart from `reports`, so that a client that knows only reports of
    /// posts shows none of them as a report of a post. The lists
    /// together hold at most 50, and the cursor follows the last of all.
    pub comment_reports: Vec<OwnReport>,
    /// The reports of stories, newest first, apart for the same reason.
    pub story_reports: Vec<OwnStoryReport>,
    /// The reports of profiles, newest first, apart for the same reason.
    pub profile_reports: Vec<OwnProfileReport>,
    /// The reports of organisations, newest first, apart for the same reason.
    pub organisation_reports: Vec<OwnOrganisationReport>,
    /// The reports of projects, newest first, apart for the same reason.
    pub project_reports: Vec<OwnProjectReport>,
    /// The reports of requests to work together, newest first, apart for the
    /// same reason.
    pub request_reports: Vec<OwnRequestReport>,
    /// The reports of messages, newest first, apart for the same reason.
    /// Absent when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub message_reports: Vec<OwnMessagesReport>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
}

/// An appeal about a comment that the review did not publish.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewAppeal {
    /// The comment id, 66 lowercase hex digits.
    pub comment_id: String,
}

/// The confirmation of an appeal: the case id and when the hub received
/// it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AppealReceived {
    /// The case id, 32 lowercase hex digits.
    pub case_id: String,
    /// When the hub received the appeal, in seconds since the Unix epoch.
    pub received_at: i64,
}
