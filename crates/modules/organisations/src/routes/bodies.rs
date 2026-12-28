//! The bodies of requests and answers.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{DerivationView, LegalNotice, LocationView};

use crate::drafts::DraftContent;

/// The body of `POST /organisations`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateInput {
    /// The name: 1 to 60 grapheme clusters, at least one letter, number
    /// or emoji, same character rules as a display name.
    pub name: String,
    /// The description: 0 to 300 grapheme clusters, at most 5 line
    /// breaks, same character rules as a bio.
    #[serde(default)]
    pub description: String,
    /// 32 lowercase hex digits the client drew at random.
    pub creation_key: String,
}

/// The body of `PUT /organisations/{id}`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct WordsInput {
    /// The new name, by the rules of a new organisation.
    pub name: String,
    /// The new description, by the rules of a new organisation. It may be
    /// empty but not missing.
    pub description: String,
    /// The new links, in the order the page shows them: at most 5, each an
    /// https address of at most 200 characters with a host name and no user
    /// name or password. The hub stores the ASCII form of each and never asks
    /// for what it names.
    #[serde(default)]
    #[schema(nullable = false)]
    pub links: Option<Vec<String>>,
    /// The words that the new ones replace.
    pub replaces: ReplacedWords,
}

/// The words as the caller last read them.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct ReplacedWords {
    /// The name.
    pub name: String,
    /// The description.
    pub description: String,
    /// The links. Without them, they may have changed.
    #[serde(default)]
    #[schema(nullable = false)]
    pub links: Option<Vec<String>>,
}

/// One organisation: as a member sees it, or its public page, which leaves
/// out `created_at`, `role`, `removed_by_cases` and `page_down`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrganisationView {
    /// The id, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub id: String,
    /// The name.
    pub name: String,
    /// The description.
    pub description: String,
    /// The links. Absent when there are none. Show each address itself, so
    /// that a reader knows where it leads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    /// The content id of the picture, whose bytes are at
    /// `GET /media/pictures/{id}/{picture}`, for a page that not everyone
    /// reads at `GET /media/member-pictures/{id}/{picture}`. Absent without
    /// one, and while a decision removes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub picture: Option<String>,
    /// Whether the organisation is verified: it has a legal notice and
    /// proved that it controls its website.
    pub verified: bool,
    /// Seconds since the Unix epoch when the website was verified, or null.
    pub verified_at: Option<i64>,
    /// The website, an https origin, or null. Proved only when `verified`.
    #[schema(example = "https://example.org")]
    pub website: Option<String>,
    /// Who answers for the organisation, or null.
    pub legal_notice: Option<LegalNotice>,
    /// Seconds since the Unix epoch. Only for a member.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub created_at: Option<i64>,
    /// The ids of the moderation cases whose decisions removed the page, so
    /// that only members read it. An owner reads why in the statement with the
    /// case id at `GET /moderation/statements`. Only for a member, and absent
    /// while there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_by_cases: Vec<String>,
    /// Whether the website is verified and still only members read the page,
    /// because a decision removed it. True also where `removed_by_cases` names
    /// no case, since the hub may not tell of one yet: then a client says that
    /// the page is not public now, and no reason. Only for a member, and absent
    /// when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub page_down: bool,
    /// The caller's role: `owner`, `admin`, `editor` or `member`. Only for a
    /// member.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub role: Option<String>,
    /// Whether the caller hides their membership. Only for a member.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub hidden: Option<bool>,
}

/// The body of `PUT /organisations/{id}/website`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct WebsiteInput {
    /// An https origin with a public host name, without a slash at the end.
    #[schema(example = "https://example.org")]
    pub website: String,
}

/// The code that proves a website, and the two places that can hold it. One is
/// enough.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct WebsiteCode {
    /// The website the code counts for.
    #[schema(example = "https://example.org")]
    pub website: String,
    /// The address of the text file that can hold the code and nothing
    /// else.
    #[schema(example = "https://example.org/.well-known/whitespace-verification.txt")]
    pub file: String,
    /// The name of the TXT record in the website's DNS that can hold the code.
    #[schema(example = "_whitespace-verification.example.org")]
    pub record: String,
    /// 32 lowercase hex digits. No secret.
    pub code: String,
}

/// One organisation in a list.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrganisationEntry {
    /// The id, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub id: String,
    /// The name.
    pub name: String,
    /// The caller's role.
    pub role: String,
    /// What the deletion of the caller's account would do to the organisation
    /// now. Absent while it has another owner, or the caller is not one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_account_deletion: Option<OnAccountDeletion>,
    /// Whether the caller hides their membership.
    pub hidden: bool,
}

/// What becomes of an organisation when the account of its last owner is
/// deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OnAccountDeletion {
    /// It has no admin, so it closes for all its members.
    Closes,
    /// The admin who joined first becomes the owner. The legal notice and the
    /// verification go.
    PassesToAdmin,
}

/// One page of the caller's organisations.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrganisationPage {
    /// The organisations of this page, newest membership first.
    pub organisations: Vec<OrganisationEntry>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// The body of `POST /organisations/{id}/invitations`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct InviteInput {
    /// The account to invite, 32 lowercase hex digits.
    pub account: String,
    /// The role: `member`, `editor`, `admin` or `owner`.
    pub role: String,
}

/// The body of `PUT /organisations/{id}/members/{account}`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct SetRoleInput {
    /// The new role: `member`, `editor`, `admin` or `owner`.
    pub role: String,
}

/// One invitation as the invited person sees it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct InvitationView {
    /// The invitation id, 32 lowercase hex digits.
    pub id: String,
    /// The organisation's id.
    pub organisation: String,
    /// The organisation's name.
    pub name: String,
    /// The offered role.
    pub role: String,
    /// Who invited, 32 lowercase hex digits, or null when the inviter's
    /// account was deleted.
    pub invited_by: Option<String>,
    /// Seconds since the Unix epoch.
    pub invited_at: i64,
}

/// One page of the caller's open invitations.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct InvitationPage {
    /// The invitations of this page, newest first.
    pub invitations: Vec<InvitationView>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// One member of an organisation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MemberEntry {
    /// The account, 32 lowercase hex digits.
    pub account: String,
    /// The role.
    pub role: String,
    /// Seconds since the Unix epoch when the person joined.
    pub joined_at: i64,
    /// Whether the person hides their membership: then only they, the owners
    /// and the admins read this entry.
    pub hidden: bool,
}

/// The body of `PUT /organisations/{id}/membership`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct MembershipInput {
    /// Whether the caller hides their membership.
    pub hidden: bool,
}

/// One member that a public page shows.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ShownMember {
    /// The account, 32 lowercase hex digits.
    pub account: String,
}

/// One page of the members that a public page shows.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ShownMemberPage {
    /// The members of this page, by account id.
    pub members: Vec<ShownMember>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// One page of an organisation's members.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MemberPage {
    /// The members of this page, newest first.
    pub members: Vec<MemberEntry>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// The result of accepting an invitation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AcceptView {
    /// The organisation's id.
    pub organisation: String,
    /// The organisation's name.
    pub name: String,
    /// The role the caller now holds.
    pub role: String,
    /// Seconds since the Unix epoch when the caller joined.
    pub joined_at: i64,
}

/// One invitation from the organisation's side.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrgInvitationEntry {
    /// The invitation id, 32 lowercase hex digits.
    pub id: String,
    /// The invited account, 32 lowercase hex digits.
    pub account: String,
    /// The offered role.
    pub role: String,
    /// Who invited, or null when the inviter's account was deleted.
    pub invited_by: Option<String>,
    /// Seconds since the Unix epoch.
    pub invited_at: i64,
}

/// One page of an organisation's open invitations (admin and owner).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrgInvitationPage {
    /// The invitations of this page, newest first.
    pub invitations: Vec<OrgInvitationEntry>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// What names an organisation: a match of `GET /organisations/search`, and
/// the response of `GET /organisations/{id}/page`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FoundOrganisation {
    /// The organisation, 32 hex digits.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The website it verified.
    pub website: String,
    /// The content id of its picture, whose bytes are at
    /// `GET /media/pictures/{id}/{picture}`. Absent without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub picture: Option<String>,
}

/// The response of `GET /organisations/search` and `GET /organisations/of/{account}`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FoundPage {
    /// The matches of a search, the newest verification first, or the
    /// organisations of a person, by id.
    pub organisations: Vec<FoundOrganisation>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// The body of `PUT /organisations/{id}/voice-key/approval`. It names either
/// `root_key` or `replaces`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct VoiceKeyInput {
    /// The key id of the voice key, 64 lowercase hex digits.
    pub key_id: String,
    /// For the first voice key: the organisation's encoded ML-DSA-87 root key,
    /// in base64url without padding. It stays the root key.
    pub root_key: Option<String>,
    /// For a later one: the key id of the current voice key, which this one
    /// replaces.
    pub replaces: Option<String>,
}

/// An approval of a voice key.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct VoiceKeyApproval {
    /// Until when the voice key can enrol, by the hub clock, in seconds since
    /// the Unix epoch.
    pub expires_at: u64,
}

/// The body of `POST /organisations/{id}/voice-key/revocations`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct VoiceKeyRevocation {
    /// The device revocation envelope, signed by the organisation's root key,
    /// in base64url without padding.
    pub revocation: String,
}

/// A revoked voice key.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct VoiceKeyRevoked {
    /// When the hub recorded the first revocation of the key, by the hub
    /// clock, in seconds since the Unix epoch.
    pub recorded_at: u64,
}

/// The body of `POST /organisations/{id}/root-key-changes`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct RootKeyChangeInput {
    /// The envelope, in base64url without padding: a root key change, which
    /// the old and the new root key signed, or a replacement, which the new
    /// one signed alone.
    pub change: String,
}

/// A recorded change of an organisation's root key.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RootKeyRecorded {
    /// When the hub first recorded it, by the hub clock, in seconds since the
    /// Unix epoch.
    pub recorded_at: u64,
}

/// The body of `PUT /organisations/{id}/drafts/{draft}`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DraftInput {
    /// The version that the caller read and that this one replaces. Absent for a
    /// new draft.
    #[serde(default)]
    #[schema(nullable = false)]
    pub replaces: Option<u32>,
    /// What the draft holds from now on.
    pub content: DraftContent,
}

/// A file of a draft: a photo, the video or the sound, or the picture that stands
/// for one.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DraftFile {
    /// The content id, 66 lowercase hex digits. Check the bytes against it.
    pub original: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its MIME type.
    pub media_type: String,
    /// Where to fetch it. Empty while no provider has it.
    pub locations: Vec<LocationView>,
    /// Whether a decision took the file off the platform. A post with it is
    /// refused.
    pub removed: bool,
}

/// What a viewer verifies the video or the sound of a draft with, and plays it from.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DraftPlayback {
    /// The upload list of the draft, signed with the organisation's key, in base64url
    /// without padding (section 8 of docs/protocol/storage.md).
    pub manifest: String,
    /// When the hub received the list, in seconds since the Unix epoch.
    pub manifest_received_at: u64,
    /// What the hub derived from the file.
    pub derivation: DerivationView,
    /// The standing of the key that signed the list (structure type 49 of
    /// docs/protocol/directory.md), in base64url without padding.
    pub key_standings: Vec<String>,
    /// The certificates (structure type 48) of the hub keys that signed the derivation
    /// and the standing, in base64url without padding.
    pub hub_key_certificates: Vec<String>,
}

/// A draft that the members of an organisation share.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SharedDraftView {
    /// The id, 32 lowercase hex digits.
    pub id: String,
    /// The version, which goes up with each save.
    pub version: u32,
    /// What it holds.
    pub content: DraftContent,
    /// Its files. One is absent that the hub does not serve.
    pub files: Vec<DraftFile>,
    /// What plays its video or its sound. Null without one, for one that the hub does
    /// not serve, and once a decision took its file or the poster of the video off the
    /// platform.
    pub playback: Option<DraftPlayback>,
    /// Who saved this version, 32 lowercase hex digits. Null for somebody who is no
    /// member any more or hides their membership from the caller. The answer does
    /// not say which.
    pub saved_by: Option<String>,
    /// Seconds since the Unix epoch when somebody saved this version.
    pub saved_at: i64,
    /// Seconds since the Unix epoch when the draft ends by itself, unless somebody
    /// saves it again.
    pub ends_at: i64,
}

/// A draft in the list.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SharedDraftEntry {
    /// The id, 32 lowercase hex digits.
    pub id: String,
    /// The version.
    pub version: u32,
    /// The first 300 characters of the text.
    pub text: String,
    /// Whether the post would carry the label for paid partnerships.
    pub paid_partnership: bool,
    /// How many photos it has.
    pub photos: u32,
    /// `video` or `sound` if it has one, otherwise null.
    pub recording: Option<String>,
    /// Who saved it last, as in [`SharedDraftView`].
    pub saved_by: Option<String>,
    /// Seconds since the Unix epoch when somebody saved it last.
    pub saved_at: i64,
    /// Seconds since the Unix epoch when it ends by itself.
    pub ends_at: i64,
}

/// The drafts of an organisation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SharedDraftList {
    /// All of them, at most 50, the newest save first.
    pub drafts: Vec<SharedDraftEntry>,
}
