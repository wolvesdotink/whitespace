//! The JSON bodies of the routes.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{DerivationView, PageKind};

/// A story to publish.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewStory {
    /// The story envelope the creator's device key signed, structure type
    /// 34 of docs/protocol/stories.md, in base64url without padding.
    pub story: String,
    /// The project to show it in, 32 lowercase hex digits. Without it the story
    /// is on its account's page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Whether the author was told that only the members of `project` read the
    /// story. Then a project that went public meanwhile refuses it with
    /// `project_public`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub members_only: bool,
    /// For a story signed with a mention, its opening (section 7.6 of
    /// docs/protocol/stories.md): the 16 bytes of the mentioned account's id
    /// and the 32 of the opening key, in base64url without padding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention: Option<String>,
    /// For the story of a part of a collaboration, the id of its approved draft,
    /// 66 lowercase hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    /// The partnership that the story counts for, as the id of its request, 32
    /// lowercase hex digits. The story carries the paid-partnership label, and
    /// `project` and `draft` are absent: it is on its account's page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partnership: Option<String>,
}

/// A published story's id and its publication record.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StoryPublished {
    /// The story id, the content id of the envelope: 66 lowercase hex
    /// digits.
    pub story_id: String,
    /// The publication record the hub media key signed, structure type 33,
    /// in base64url without padding. It states when the hub received and
    /// published the story; the story ends 86400 seconds after the
    /// publication time. A retry of the same story gets the same record.
    pub publication: String,
}

/// Who published a story of an organisation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StoryPublisher {
    /// The account id of the member, 32 lowercase hex digits, also once they
    /// left the organisation. Null once they deleted their account.
    pub published_by: Option<String>,
}

/// One live story as a viewer verifies it, exactly as the hub stores it.
/// For an image or a video story the answer includes the manifest envelope,
/// the display hints of the image or the poster and the delisted objects, as
/// the reads of posts do for a post with images.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StoryView {
    /// The story id, 66 lowercase hex digits.
    pub story_id: String,
    /// The story envelope, in base64url without padding.
    pub story: String,
    /// The publication record, in base64url without padding.
    pub publication: String,
    /// The project the story is in, 32 lowercase hex digits. Absent for one on
    /// its account's page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub project: Option<String>,
    /// `true` for the caller's own story that an owner or admin took off the
    /// project, which nobody else reads. Absent for every other.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub taken_off: bool,
    /// Hub data, outside every signature: `true` if a moderator found that the
    /// story is an advertisement without its author's label. A viewer shows it
    /// as the platform's word, never as the author's. Absent for every other.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub marked_as_ad: bool,
    /// Hub data, outside every signature: the id of the organisation that paid
    /// for the story as a part of a collaboration, 32 lowercase hex digits. A
    /// viewer names it beside its author's label. Absent for every other story,
    /// and while not everyone reads the page of the organisation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub paid_by: Option<String>,
    /// The opening of the story's mention, as the author's app sent it. Absent
    /// for a story without one, and once the name was taken out of it: a viewer
    /// says nothing about either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub mention: Option<String>,
    /// The media manifest envelope the story names, in base64url without
    /// padding, or null for a text story.
    pub manifest: Option<String>,
    /// The display hints of the image or the poster, as for posts (section 10.4 of
    /// docs/protocol/posts.md). Empty for a text story.
    pub display_hints: Vec<DisplayHints>,
    /// The content ids, 66 lowercase hex digits each, of the manifest's
    /// objects the hub delisted. Empty for a text story.
    pub delisted: Vec<String>,
    /// What the hub derived from the video, which a viewer plays it from, as
    /// `GET /posts/{post_id}` answers it. Absent for another story.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derivations: Vec<DerivationView>,
}

/// The hub's display hints for one image (section 10.4 of
/// docs/protocol/posts.md). Hub data: the creator did not sign them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DisplayHints {
    /// The content id of the original, 66 lowercase hex digits.
    pub original: String,
    /// Width in pixels as the image is shown, after its EXIF orientation.
    #[schema(minimum = 1)]
    pub width: u32,
    /// Height in pixels as the image is shown, after its EXIF orientation.
    #[schema(minimum = 1)]
    pub height: u32,
    /// The blurhash of the image.
    pub blurhash: String,
    /// The dominant colour, `#rrggbb` in lowercase hex.
    pub dominant_colour: String,
    /// The mean relative luminance in thousandths: 0 is black, 1000 white.
    #[schema(minimum = 0, maximum = 1000)]
    pub luminance: u16,
}

/// The key directory's answers a viewer needs to verify the stories of an
/// answer (section 9 of docs/protocol/stories.md), each once.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct StoryDirectory {
    /// A key standing envelope (structure type 49 of
    /// docs/protocol/directory.md), signed by the hub directory key, for
    /// each device key that signed one of the stories or one of their
    /// manifests, in base64url without padding.
    pub key_standings: Vec<String>,
    /// The hub key certificate envelopes (structure type 48) of each hub
    /// media key that signed one of the records and of the hub directory
    /// key, in base64url without padding.
    pub hub_key_certificates: Vec<String>,
}

/// How the stories of an answer, or the accounts by their newest story,
/// are sorted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StoryOrder {
    /// Newest first by the hub's publication time, and among stories of
    /// the same second by story id, highest first. A list of accounts
    /// sorts each account by its newest live story. Nothing else counts.
    NewestFirst,
}

/// The live stories of an account or a project.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StoryPage {
    /// The live stories, in the order of `rule`, at most 50.
    pub stories: Vec<StoryView>,
    /// The directory answers for every story of the answer.
    pub directory: StoryDirectory,
    /// How the list is sorted.
    pub rule: StoryOrder,
}

/// A followed account or project with a live story.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FollowedStory {
    /// The account or the project, 32 lowercase hex digits.
    pub account: String,
    /// What it is.
    pub kind: PageKind,
    /// The story id of its newest live story, 66 lowercase hex
    /// digits, for the app to tell whether the person has opened it.
    pub newest_story_id: String,
}

/// The accounts the caller follows that have a live story.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FollowedStories {
    /// The accounts, in the order of `rule` by their newest live story, at
    /// most 500.
    pub accounts: Vec<FollowedStory>,
    /// How the list is sorted.
    pub rule: StoryOrder,
}
