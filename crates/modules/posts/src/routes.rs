//! The HTTP routes of the posts module, mounted under `/posts`.
//!
//! Publishing, deleting and the following feed are signed, and act or read
//! for the account that signed. Reading one post and a creator's posts is
//! not signed: posts are public in version 1 of the protocol, and an
//! unsigned read carries no account or device.
//!
//! Every answer that serves posts carries, in `directory`, the answers of
//! the key directory a viewer needs to verify them (section 11 of
//! docs/protocol/posts.md): the key standing of each device key that
//! signed a post, signed by the hub directory key, and the hub key
//! certificates of each hub media key that signed a record and of the
//! directory key. They come from the [`HubDirectory`] of the app state,
//! once per answer, whatever the number of posts. A viewer can verify
//! each post from these bytes after it authenticates and pins the
//! account's root key. None of it depends on the transport: every part is
//! signed.

use axum::extract::rejection::PathRejection;
use axum::extract::{DefaultBodyLimit, Path, RawQuery, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountStanding, ActingRole, AnsweredStanding, AppState, CommentLimit, ContentCases,
    DerivationView, FollowGraph, HubDirectory, ImageHints, KeyDirectory, LimitClass,
    ManifestRecords, Problem, Reader, SeenContent, SignedRequest, ViewCounts, asked_ids, limited,
    open_to_closed, reading_account, reading_member, seen_ids,
};
use ws_protocol::identity::CanonicalQuery;
use ws_protocol::limits::MAX_ENVELOPE_LEN;
use ws_protocol::post::SignedPost;
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use crate::env::Env;
use crate::error::{Code, Failure};
use crate::ordering::{Rule, explore_hour};
use crate::store::{self, About, Audience, Eligibility, Outcome, Place, Places, Served};
use crate::text;
use ws_core::{AreaView, HubRecordSigner, Topic};

mod areas;
mod collections;

/// The largest body the module reads: the JSON of a publication with the
/// largest envelope the protocol allows, in base64url, and room for the
/// member names, the pages and who reads them, the limit of the comments, the topic,
/// the partnership and the shared draft.
pub const BODY_LIMIT_BYTES: usize = MAX_ENVELOPE_LEN.div_ceil(3) * 4 + 416;

/// `Cache-Control` of every answer of the module. A deleted post must stop
/// being served at once, so no cache may keep one.
pub const NO_STORE: &str = "no-store";

/// How many posts a page holds when the request names no `limit`.
pub const DEFAULT_PAGE_LIMIT: u32 = 20;

/// How many posts a page holds at most.
pub const MAX_PAGE_LIMIT: u32 = 50;

/// How many highlights a person has at most, so that one answer holds them all.
/// One that was removed without a word to its author does not count, and is a
/// further one if it comes back.
pub const MAX_HIGHLIGHTS: u32 = 50;

/// How many highlights an answer holds: more than anybody has, as each beyond
/// [`MAX_HIGHLIGHTS`] is one that came back.
const HIGHLIGHTS_SHOWN: u32 = 1000;

/// What every handler needs besides the app state.
#[derive(Clone)]
struct Shared {
    env: Env,
}

/// The routes.
pub(crate) fn router(env: Env) -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        // Rate limit classes, see the README.
        .routes(limited(
            LimitClass::PostWrite,
            routes!(put_post, delete_post),
        ))
        .routes(limited(LimitClass::PostWrite, routes!(put_post_pages)))
        .routes(limited(LimitClass::PostWrite, routes!(delete_post_page)))
        .routes(limited(LimitClass::PostWrite, routes!(put_post_topic)))
        .routes(limited(LimitClass::PostRead, routes!(get_post)))
        .routes(limited(LimitClass::PostRead, routes!(list_account_posts)))
        .routes(limited(LimitClass::PostRead, routes!(list_highlights)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(list_project_posts),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(get_project_post)))
        .routes(limited(LimitClass::PostRead, routes!(get_explore)))
        .routes(limited(LimitClass::PostRead, routes!(list_topic_posts)))
        .routes(limited(LimitClass::PostSearch, routes!(search_posts)))
        .routes(limited(LimitClass::Feed, routes!(get_feed)))
        .routes(open_to_closed(limited(
            LimitClass::AccountRead,
            routes!(get_withheld_post),
        )))
        .routes(limited(LimitClass::AccountRead, routes!(get_publisher)))
        .routes(limited(LimitClass::AccountRead, routes!(list_own_posts)))
        .routes(limited(LimitClass::View, routes!(count_views)))
        .routes(limited(LimitClass::AccountRead, routes!(get_views)))
        .merge(areas::router())
        .merge(collections::router())
        .layer(DefaultBodyLimit::max(BODY_LIMIT_BYTES))
        .layer(map_response(no_store))
        .layer(Extension(Shared { env }))
}

async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
    response
}

// Bodies.

/// A post to publish.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewPost {
    /// The post envelope the creator's device key signed, structure type
    /// 32 of docs/protocol/posts.md, in base64url without padding.
    pub post: String,
    /// Where the post shows from the start. Without it, on its author's
    /// timeline alone.
    #[serde(default)]
    pub pages: Option<PostPlaces>,
    /// Whether the post is a highlight of its author: it shows in that row of
    /// their profile and nowhere else, for as long as it is there. Then `pages`
    /// is absent, and the post is by the caller and not by an organisation.
    #[serde(default)]
    pub highlight: bool,
    /// Whose comments the post takes from the start. Without it,
    /// everyone's.
    #[serde(default)]
    pub comments: Option<CommentLimit>,
    /// What the post is about from the start. Without it, it has no topic.
    #[serde(default)]
    pub topic: Option<Topic>,
    /// The partnership that the post counts for, as the id of its request, 32
    /// lowercase hex digits. The post carries the paid-partnership label, and
    /// `pages` and `highlight` are absent: it shows on its author's timeline.
    #[serde(default)]
    pub partnership: Option<String>,
    /// The draft of the organisation that the post was made from. It ends with the
    /// publication. The post may show something else than the draft.
    #[serde(default)]
    pub shared_draft: Option<PublishedDraft>,
}

/// A draft that the members of an organisation share, in the version that a member
/// publishes.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PublishedDraft {
    /// The id of the draft, 32 lowercase hex digits.
    pub id: String,
    /// The version that the member read.
    pub version: u32,
}

/// What a post is about.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PostTopic {
    /// The topic, or null for none.
    pub topic: Option<Topic>,
}

/// Where a post shows.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PostPlaces {
    /// The id of the organisation the post is attached to, 32 lowercase hex
    /// digits, or null.
    pub organisation: Option<String>,
    /// The id of the project the post is in, 32 lowercase hex digits, or null.
    pub project: Option<String>,
    /// Whether the post is on its author's timeline.
    pub on_timeline: bool,
    /// Whether the author was told that only the members of `project` read the
    /// post there. Then a project that went public meanwhile refuses it with
    /// `project_public`, also one that the post is in already, unless the request
    /// shows the post nowhere new.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub members_only: bool,
}

impl PostPlaces {
    fn places(self) -> Result<Places, Failure> {
        let page = |id: Option<String>| {
            let id = id.map(|id| text::parse_account(&id).ok_or_else(no_places));
            id.transpose()
        };
        if self.members_only && self.project.is_none() {
            return Err(malformed(
                "members_only is about a project, and the body names none.",
            ));
        }
        Ok(Places {
            organisation: page(self.organisation)?,
            project: page(self.project)?,
            on_timeline: self.on_timeline,
            highlight: false,
            author_left: false,
            members_only: self.members_only,
        })
    }
}

fn no_places() -> Failure {
    malformed("The body does not say where the post shows.")
}

/// A published post's id and its publication record.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PublishedView {
    /// The post id, the content id of the envelope: 66 lowercase hex
    /// digits.
    pub post_id: String,
    /// The publication record the hub media key signed, structure type 33,
    /// in base64url without padding. It states when the hub received and
    /// published the post. A successful retry of the same post gets the
    /// original record.
    pub publication: String,
}

/// One post as a viewer verifies it: the envelope and the record, exactly
/// as the hub stores them, and for a post with media the manifest
/// envelope and the hub's display hints. Every route that serves posts
/// serves them in this shape.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PostView {
    /// The post id, 66 lowercase hex digits.
    pub post_id: String,
    /// The post envelope, in base64url without padding.
    pub post: String,
    /// The publication record, in base64url without padding.
    pub publication: String,
    /// The media manifest envelope the post names (structure type 16 of
    /// docs/protocol/storage.md), exactly as the hub accepted it, in
    /// base64url without padding, or null for a post without media. A
    /// viewer verifies it with the post (section 11, step 11), at the
    /// manifest receipt time of the publication record.
    pub manifest: Option<String>,
    /// Hub data, outside every signature (section 10.4): the display hints
    /// of each image of the manifest, posters and covers included, in the
    /// manifest's order. A viewer finds a block's hints by its original,
    /// uses them only to draw a placeholder until it has verified the
    /// image, and never for what the post says or shows. Empty for a post
    /// without media.
    pub display_hints: Vec<DisplayHints>,
    /// Hub data, outside every signature: the content ids, 66 lowercase
    /// hex digits each, of the manifest's objects that the hub delisted,
    /// as of this answer (section 16 of docs/protocol/storage.md). A
    /// viewer does not show them and deletes its cached copies. Empty for
    /// a post without media.
    pub delisted: Vec<String>,
    /// The derivation envelopes that list the smaller versions of the post's
    /// images, posters and covers included (section 9.4 of
    /// docs/protocol/storage.md), signed by the hub media key, each in
    /// base64url without padding. The versions are where the manifest says
    /// the original is. Absent if there is none: the hub makes them after the
    /// post is out. An image that no envelope names shows as its original.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_versions: Vec<String>,
    /// Hub data, outside every signature: the id of the organisation whose
    /// page the post shows on because its author attached it, 32 lowercase
    /// hex digits. Absent if there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organisation: Option<String>,
    /// Hub data, outside every signature: the id of the project whose page the
    /// post shows on, 32 lowercase hex digits. Absent if there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Hub data, outside every signature: what the post is about, as its author
    /// said. Absent if they said nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<Topic>,
    /// Hub data, outside every signature: the place the post is about, as its
    /// author said, which need not be where they are. Absent if they said none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<AreaView>,
    /// Hub data, outside every signature: `true` if a moderator found that the
    /// post is an advertisement without its author's label. A viewer shows it
    /// as the platform's word, never as the author's. Absent for every other
    /// post.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub marked_as_ad: bool,
    /// Hub data, outside every signature: the id of the organisation that paid
    /// for the post as a part of a collaboration, 32 lowercase hex digits. A
    /// viewer names it beside its author's label. Absent for every other post,
    /// and while not everyone reads the page of the organisation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_by: Option<String>,
    /// Hub data, outside every signature: whether the post is a highlight of
    /// its author, which no list shows but `GET /posts/highlights/{account}` and
    /// the search. Absent for every other post.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub highlight: bool,
    /// Whether the post is on its author's timeline. Only `GET /posts/own`
    /// says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_timeline: Option<bool>,
    /// Who reads the post now. Only `GET /posts/own` says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readers: Option<PostReaders>,
}

/// Who reads a post.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PostReaders {
    /// Everyone, or everyone who is signed in, as its author decided.
    Everyone,
    /// The members of its project alone, and its author.
    Project,
    /// Its author alone, or the members of the organisation in whose voice it
    /// is: its owners and admins alone if it left the project of the post before
    /// that went public.
    Author,
}

/// The hub's display hints for one image (section 10.4 of
/// docs/protocol/posts.md). Hub data: the creator did not sign them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DisplayHints {
    /// The content id of the original, 66 lowercase hex digits, as the
    /// image block names it.
    pub original: String,
    /// Width in pixels as the image is shown, after its EXIF orientation.
    #[schema(minimum = 1)]
    pub width: u32,
    /// Height in pixels as the image is shown, after its EXIF orientation.
    #[schema(minimum = 1)]
    pub height: u32,
    /// The blurhash of the image, 4 components along the longer side and 3
    /// along the shorter, 4 by 4 for a square.
    pub blurhash: String,
    /// The dominant colour, `#rrggbb` in lowercase hex.
    pub dominant_colour: String,
    /// The mean relative luminance in thousandths: 0 is black, 1000 white.
    #[schema(minimum = 0, maximum = 1000)]
    pub luminance: u16,
}

/// The key directory's answers a viewer needs to verify the posts of an
/// answer (section 11 of docs/protocol/posts.md), each once. They hold no
/// root key statement: a viewer can verify a post from them after it
/// authenticates and pins the account's root key.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct DirectoryAnswers {
    /// A key standing envelope (structure type 49 of
    /// docs/protocol/directory.md), signed by the hub directory key, for
    /// each device key that signed one of the posts or their manifests, in
    /// ascending order of
    /// key id, each in base64url without padding. Each is at most 43200
    /// seconds old when the hub sends it.
    pub key_standings: Vec<String>,
    /// The hub key certificate envelopes (structure type 48), signed by the
    /// hub root key, of each hub media key that signed one of the records or
    /// of the `image_versions` and, when `key_standings` is not empty, of
    /// the hub directory key, each in base64url without padding.
    pub hub_key_certificates: Vec<String>,
}

/// One post with its record, the directory answers that verify it, and what
/// a viewer plays its videos and sound from.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PostAnswer {
    /// The post, as every route serves posts.
    #[serde(flatten)]
    pub view: PostView,
    /// What the hub derived from each video and each file of sound of the
    /// manifest, in the manifest's order. The member is absent if there is
    /// none. No list of posts carries it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derivations: Vec<DerivationView>,
    /// The directory answers for the post's and its manifest's signing
    /// keys and the record's media key.
    pub directory: DirectoryAnswers,
}

/// A post of the caller that a moderation decision withheld.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct WithheldPostAnswer {
    /// The members `GET /posts/{post_id}` answers for a published post,
    /// from the same code, as they stand now: after a decision that
    /// delisted the media, `delisted` names every object.
    #[serde(flatten)]
    pub answer: PostAnswer,
    /// The id of the first case whose decision withheld the post, 32
    /// lowercase hex digits, as its statement of reasons names it.
    pub case_id: String,
}

/// One page of a creator's posts.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PostPage {
    /// The posts of this page, in the order of `rule`.
    pub posts: Vec<PostView>,
    /// The directory answers for every post of the page.
    pub directory: DirectoryAnswers,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
    /// How the list is sorted.
    pub rule: Rule,
}

/// One page of the following feed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FeedPage {
    /// The posts of this page, in the order of `rule`.
    pub posts: Vec<PostView>,
    /// The directory answers for every post of the page.
    pub directory: DirectoryAnswers,
    /// The cursor of the next page, or null at the end of the feed. Treat
    /// it as opaque.
    pub next_cursor: Option<String>,
    /// On a page read without `cursor`: the mark to pass as `since` on a
    /// later walk. Every post published after this page was read is new
    /// against it. It is the latest publication sequence number of the
    /// whole hub when the page was read, which counts withheld and deleted
    /// posts and posts of accounts the caller does not follow. Null on a page read with `cursor`. The app keeps it on
    /// the phone, and the hub stores nothing about what an account has
    /// seen.
    pub mark: Option<String>,
    /// With `since`: how many posts at the start of `posts` are new, that
    /// is, were published after the mark. The new posts of a walk always
    /// come before the others. Null without `since`.
    #[schema(minimum = 0, maximum = 50)]
    pub new_posts: Option<u32>,
    /// With `since`: true when no post newer than the mark follows this
    /// page, so the last new post is on this page or an earlier one. The
    /// app draws "you have seen everything new" after post `new_posts` of
    /// the first page where this is true. Null without `since`.
    pub caught_up: Option<bool>,
    /// How the feed is sorted.
    pub rule: Rule,
}

// Parsing.

fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

/// A path parameter as axum extracted it or failed to. A handler takes it
/// as a `Result`, so that a parameter axum cannot extract, such as one
/// that is not UTF-8 once decoded, gets the module's own `malformed`, and
/// on a signed route only after the signature check.
type PathParam = Result<Path<String>, PathRejection>;

fn path_post_id(path: PathParam) -> Result<ContentId, Failure> {
    let refused = || malformed("A post id is 66 lowercase hex digits.");
    let Ok(Path(text)) = path else {
        return Err(refused());
    };
    text::parse_post_id(&text).ok_or_else(refused)
}

fn path_account(path: PathParam) -> Result<AccountId, Failure> {
    let refused = || malformed("An account id is 32 lowercase hex digits.");
    let Ok(Path(text)) = path else {
        return Err(refused());
    };
    text::parse_account(&text).ok_or_else(refused)
}

/// The values of the names in `allowed`, from query pairs that have no
/// other name and each name at most once.
fn pick<'a, const N: usize>(
    pairs: &'a [(Vec<u8>, Vec<u8>)],
    allowed: [&'static [u8]; N],
) -> Result<[Option<&'a [u8]>; N], Failure> {
    let refused =
        || malformed("The query has a parameter this endpoint does not take, or one twice.");
    if pairs.len() > N {
        return Err(refused());
    }
    let mut values = [None; N];
    for (name, value) in pairs {
        let index = allowed
            .iter()
            .position(|allowed| allowed == name)
            .ok_or_else(refused)?;
        if values[index].replace(value.as_slice()).is_some() {
            return Err(refused());
        }
    }
    Ok(values)
}

/// The key id of a device in the query.
fn device_key(value: &[u8]) -> Result<KeyId, Failure> {
    let bytes = text::parse_hex(value);
    bytes
        .map(KeyId::from_bytes)
        .ok_or_else(|| malformed("A device is named by 64 lowercase hex digits."))
}

/// The query of an unsigned request, decoded as a signed request's query
/// is (section 10.4 of docs/protocol/identity.md).
fn unsigned_query(raw: &RawQuery) -> Result<CanonicalQuery, Failure> {
    CanonicalQuery::parse(raw.0.as_deref().unwrap_or_default())
        .map_err(|_| malformed("The query does not parse."))
}

/// A page limit: a whole number from 1 to 50 in decimal digits.
fn page_limit(value: Option<&[u8]>) -> Result<u32, Failure> {
    let Some(value) = value else {
        return Ok(DEFAULT_PAGE_LIMIT);
    };
    let refused = || Failure::refuse(Code::InvalidLimit, "limit is a whole number from 1 to 50.");
    if value.is_empty() || value.len() > 3 || !value.iter().all(u8::is_ascii_digit) {
        return Err(refused());
    }
    let limit = value
        .iter()
        .fold(0u32, |limit, digit| limit * 10 + u32::from(digit - b'0'));
    if (1..=MAX_PAGE_LIMIT).contains(&limit) {
        Ok(limit)
    } else {
        Err(refused())
    }
}

// Cursors and marks.
//
// A creator's posts and the feed are in the order of the hub's
// publication sequence numbers, highest first. A cursor names a place
// in that order, the sequence number of the last post a page served,
// and a page holds the posts below it. The explore sample uses stored
// positions. A mark is a sequence number: the highest one the snapshot
// of a feed page saw. Neither says anything about who reads them. Any
// well-formed cursor or mark of the right kind is accepted, one the
// caller made up included: a cursor only moves the caller through a
// list it may read
// anyway, and a mark changes no post of a page, only which of them the
// answer calls new. Every cursor and mark an answer carries is one the
// server accepts again: it is the number of a post the hub served or the
// value of the publication counter, both in the accepted range, and never
// computed.
//
// What the numbers show: the number of publications on the whole hub
// between two posts, or between a post and a mark. A creator's list shows
// nothing about an account that the list does not show anyway.

/// What a cursor is for. Its first byte, so one kind is refused where
/// another is expected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The `cursor` of a creator's posts.
    Account = 0x01,
    /// The `cursor` of the following feed.
    Feed = 0x02,
    /// The `mark` and `since` of the following feed.
    Mark = 0x03,
    /// The `cursor` of the explore sample.
    Explore = 0x04,
    /// The `cursor` of an account's own list.
    Own = 0x05,
    /// The `cursor` of a search, newest first.
    SearchNewest = 0x06,
    /// The `cursor` of a search, oldest first.
    SearchOldest = 0x07,
    /// The `cursor` of the posts of one topic.
    Topic = 0x08,
    /// The `cursor` of the posts about one place.
    Area = 0x09,
}

/// The largest sequence number a cursor or mark carries: the largest value
/// of a `bigint` column.
const LARGEST: u64 = i64::MAX.unsigned_abs();

/// A cursor or a mark: the kind and a sequence number as 8 bytes in
/// big-endian order, as 18 lowercase hex digits. Each value has one
/// encoding. An explore cursor has the same 9 bytes: kind 0x04, the
/// period number as 4 bytes and the position to read on from as 4 bytes.
const CURSOR_BYTES: usize = 1 + 8;

fn invalid_cursor() -> Failure {
    Failure::refuse(
        Code::InvalidCursor,
        "The cursor or mark is malformed, or it belongs to another list.",
    )
}

fn encode(kind: Kind, seq: u64) -> String {
    let mut out = vec![kind as u8];
    out.extend_from_slice(&seq.to_be_bytes());
    text::hex(&out)
}

/// The sequence number in `value`, a cursor or mark of `kind`, up to
/// [`LARGEST`].
fn decode(kind: Kind, value: Option<&[u8]>) -> Result<Option<u64>, Failure> {
    value
        .map(|value| {
            let bytes = text::parse_hex::<CURSOR_BYTES>(value).ok_or_else(invalid_cursor)?;
            if bytes[0] != kind as u8 {
                return Err(invalid_cursor());
            }
            let array: [u8; 8] = bytes[1..].try_into().map_err(|_| invalid_cursor())?;
            let seq = u64::from_be_bytes(array);
            if seq > LARGEST {
                return Err(invalid_cursor());
            }
            Ok(seq)
        })
        .transpose()
}

/// An explore cursor: the period and the position to read on from, packed
/// into the 8 bytes of a kind 0x04 cursor.
fn encode_explore(period: u64, from: u32) -> String {
    encode(Kind::Explore, (period << 32) | u64::from(from))
}

/// The period and the position of an explore cursor.
fn decode_explore(value: Option<&[u8]>) -> Result<Option<(u64, u32)>, Failure> {
    Ok(decode(Kind::Explore, value)?.map(|packed| {
        let from = u32::try_from(packed & 0xFFFF_FFFF).unwrap_or(u32::MAX);
        (packed >> 32, from)
    }))
}

/// The cursor of a search: a kind, and when the hub published the last post of
/// a page before its sequence number, 8 bytes each. An index gives the posts of
/// all accounts by time, and none by number.
fn encode_place(kind: Kind, (published_at, seq): Place) -> String {
    let mut out = vec![kind as u8];
    out.extend_from_slice(&published_at.to_be_bytes());
    out.extend_from_slice(&seq.to_be_bytes());
    text::hex(&out)
}

/// The place in `value`, a cursor of a search in the order of `kind`.
fn decode_place(kind: Kind, value: &[u8]) -> Result<Place, Failure> {
    let bytes = text::parse_hex::<{ CURSOR_BYTES + 8 }>(value).ok_or_else(invalid_cursor)?;
    let (of, place) = bytes.split_first().ok_or_else(invalid_cursor)?;
    let (at, seq) = place.split_at(8);
    let number = |bytes: &[u8]| {
        let number = bytes.try_into().map(u64::from_be_bytes);
        number.ok().filter(|number| *number <= LARGEST)
    };
    match (number(at), number(seq)) {
        (Some(at), Some(seq)) if *of == kind as u8 => Ok((at, seq)),
        _ => Err(invalid_cursor()),
    }
}

/// What a feed page says about new posts, given the caller's `since`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Newness {
    new_posts: u32,
    caught_up: bool,
}

/// The newness of a page whose posts have the sequence numbers `seqs`, in
/// the order of the rule, and whose next servable post has `following`.
/// A post is new if its number is above `since`. The order is the order of
/// the numbers, so the new posts are a prefix of the page, and the walk is
/// caught up when the post after the page is not new.
fn newness(since: u64, seqs: &[u64], following: Option<u64>) -> Newness {
    let new = seqs.iter().take_while(|seq| **seq > since).count();
    Newness {
        new_posts: u32::try_from(new).unwrap_or(u32::MAX),
        caught_up: following.is_none_or(|seq| seq <= since),
    }
}

// Views.

fn hints_view(original: &ContentId, hints: &ImageHints) -> DisplayHints {
    let [r, g, b] = hints.dominant_colour;
    DisplayHints {
        original: original.to_text(),
        width: hints.width,
        height: hints.height,
        blurhash: hints.blurhash.clone(),
        dominant_colour: format!("#{r:02x}{g:02x}{b:02x}"),
        luminance: hints.luminance,
    }
}

fn page_id(page: Option<AccountId>) -> Option<String> {
    page.map(|page| text::hex(page.as_bytes()))
}

fn post_views(served: &Served) -> Vec<PostView> {
    served
        .posts
        .iter()
        .map(|post| PostView {
            post_id: post.post_id.to_text(),
            post: text::base64(&post.envelope),
            publication: text::base64(&post.record),
            manifest: post
                .manifest
                .as_ref()
                .map(|manifest| text::base64(&manifest.envelope)),
            display_hints: post
                .hints
                .iter()
                .map(|(original, hints)| hints_view(original, hints))
                .collect(),
            delisted: post.delisted.iter().map(ContentId::to_text).collect(),
            image_versions: post
                .versions
                .iter()
                .map(|(_, envelope)| text::base64(envelope))
                .collect(),
            organisation: page_id(post.places.organisation),
            project: page_id(post.places.project),
            topic: post.topic,
            area: post.area.map(AreaView::from),
            marked_as_ad: post.marked_as_ad,
            paid_by: page_id(post.paid_by),
            highlight: post.places.highlight,
            on_timeline: post.readers.map(|_| post.places.on_timeline),
            readers: post.readers,
        })
        .collect()
}

/// A read makes at most three attempts to assemble a page whose posts and
/// lookahead agree with the directory's standings. The lookahead needs a
/// device standing for eligibility and contributes no media certificate to
/// the response.
const READ_ATTEMPTS: usize = 3;

/// Whether the directory's `standings` let the hub serve the post
/// `post`: its signing key acts for its account, and no revocation is
/// recorded at or before its receipt time (section 15), and the same for
/// the key that signed its manifest, at the manifest's receipt time.
fn eligible(standings: &[AnsweredStanding], post: &Eligibility) -> bool {
    let holds = |key: KeyId, received_at| {
        standings
            .iter()
            .find(|standing| standing.key_id == key)
            .is_some_and(|standing| {
                standing.account == post.account
                    && standing.revoked_at.is_none_or(|r| r > received_at)
            })
    };
    holds(post.signer_key_id, post.received_at)
        && post
            .manifest
            .is_none_or(|(key, received_at)| holds(key, received_at))
}

/// The device keys a viewer needs standings for to verify `post`.
fn signers_of(post: &Eligibility) -> impl Iterator<Item = KeyId> {
    std::iter::once(post.signer_key_id).chain(post.manifest.map(|(key, _)| key))
}

/// The directory answers for one read attempt: one batch covering the
/// page `served` and its lookahead `extra`, from one call into the
/// [`HubDirectory`], each signing key and each media key once. It sends
/// the standing and certificate material for the posts on the page. The
/// lookahead needs a device standing for eligibility and contributes no
/// media certificate to the response.
///
/// The directory reads standings after the post snapshot. If a standing
/// is missing, names a different account, or records R at or before a
/// post's receipt time, or if a retained hub certificate names the device
/// key, the posts module retries the read. The check includes the post
/// that determines whether another page exists. Here that is `None`, for
/// a post of `served` or `extra`. The directory leaves out the standing of
/// a device key that a retained hub key certificate names, after its
/// configuration check, so such a key reads as a missing standing.
async fn directory_answers(
    state: &AppState,
    served: &Served,
    extra: Option<&Eligibility>,
) -> Result<Option<DirectoryAnswers>, Failure> {
    if served.posts.is_empty() && extra.is_none() {
        return Ok(Some(DirectoryAnswers::default()));
    }
    let hub = hub(state)?;
    let posts: Vec<Eligibility> = served.posts.iter().map(|post| post.eligibility()).collect();
    let mut signers: Vec<KeyId> = posts.iter().chain(extra).flat_map(signers_of).collect();
    signers.sort_unstable();
    signers.dedup();
    let mut media: Vec<KeyId> = (served.posts.iter())
        .flat_map(|p| {
            p.versions
                .iter()
                .map(|(key, _)| *key)
                .chain([p.media_key_id])
        })
        .collect();
    media.sort_unstable();
    media.dedup();
    let answers = hub.answers(state, &signers, &media).await?;
    if !posts
        .iter()
        .chain(extra)
        .all(|post| eligible(&answers.standings, post))
    {
        return Ok(None);
    }
    let sent: Vec<KeyId> = posts.iter().flat_map(signers_of).collect();
    let key_standings = answers
        .standings
        .iter()
        .zip(&answers.key_standings)
        .filter(|(standing, _)| sent.contains(&standing.key_id))
        .map(|(_, bytes)| text::base64(bytes))
        .collect();
    // Without a post, no standing is sent, and no directory key
    // certificate either.
    let hub_key_certificates = if served.posts.is_empty() {
        Vec::new()
    } else {
        answers
            .hub_key_certificates
            .iter()
            .map(|b| text::base64(b))
            .collect()
    };
    Ok(Some(DirectoryAnswers {
        key_standings,
        hub_key_certificates,
    }))
}

fn directory(state: &AppState) -> Result<&dyn KeyDirectory, Failure> {
    state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))
}

/// The account standing of the app. A missing one is a wiring mistake,
/// and the route fails closed.
fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))
}

/// Those who read what `reader` may read, and nothing that is the author's
/// alone.
pub(crate) fn audience(state: &AppState, reader: Reader) -> Result<Audience<'_>, Failure> {
    Ok(Audience {
        standing: standing(state)?,
        pages: state.pages(),
        reader,
        follower: None,
        member: None,
        own: false,
        device: None,
    })
}

/// The caller of `signed`, who also reads what the members of their projects do.
fn member_audience<'a>(
    state: &'a AppState,
    signed: &SignedRequest,
) -> Result<Audience<'a>, Failure> {
    Ok(Audience {
        member: Some(signed.caller().account()),
        ..audience(state, Reader::signed_in())?
    })
}

fn cases(state: &AppState) -> Result<&dyn ContentCases, Failure> {
    state.content_cases().ok_or(Failure::Internal(
        "the app cannot tell which posts a case needs",
    ))
}

fn hub(state: &AppState) -> Result<&dyn HubDirectory, Failure> {
    state
        .hub_directory()
        .ok_or(Failure::Internal("the app has no key directory that signs"))
}

fn records(state: &AppState) -> Result<&dyn ManifestRecords, Failure> {
    state
        .manifest_records()
        .ok_or(Failure::Internal("the app has no manifest records"))
}

fn graph(state: &AppState) -> Result<&dyn FollowGraph, Failure> {
    state
        .follow_graph()
        .ok_or(Failure::Internal("the app has no follow graph"))
}

fn media_key(state: &AppState) -> Result<&dyn HubRecordSigner, Failure> {
    state
        .record_signer()
        .ok_or(Failure::Internal("the app has no signer of records"))
}

// Handlers.

/// Publish a post.
///
/// The body carries the post envelope the creator's device key signed. The
/// request must be signed by a device key of the post's account, any one,
/// and binds the post id in its path. A post can name an organisation as its
/// account, signed with its voice key: then the request is signed by a device
/// key of an editor, an admin or an owner of it. The answer to everybody else
/// is `wrong_account`, and no public read says who published it. The hub runs the checks of section
/// 12.1 of docs/protocol/posts.md in this order, and the first that fails
/// decides the answer:
///
/// 1. The path, the query (none) and the body.
/// 2. The post id in the path against the content id of the envelope's
///    raw bytes: `post_id_mismatch`.
/// 3. The envelope layout.
/// 4. For a post that names another account than the request: `wrong_account`
///    unless it is an organisation the caller may publish for, then the rate
///    limit its members share, and for a new post `page_not_public`. Then for a
///    new post the pages it is to show on, as in `PUT /posts/{post_id}/pages`,
///    `draft_not_approved` and `project_opens_later`.
/// 5. Steps 4 to 11 of section 11 with the hub's own receipt times for
///    the post and its manifest, its record of each signing key's
///    standing and the hub clock: `wrong_signer`, `wrong_structure_type`,
///    `unsupported_algorithm`, `bad_signature`, the payload's parse
///    errors, `wrong_account`, `not_yet_valid`, then the manifest the post
///    names: `manifest_mismatch` if the hub holds none of that id, then
///    the manifest's own signer, signature and account, `expired`,
///    `expiring_manifest` for a story's manifest, `unknown_source` and
///    `media_mismatch` for a block.
/// 6. A post id that was deleted: `post_deleted`. One that was published:
///    200 with the first record, whose times never change.
/// 7. The publish rule, in block order, with the block's index in
///    `block`: `unsupported_block` and the text rules for each block, then
///    `too_long` for all text together, then `unused_media` for an
///    original no block names, then for each block in order whether its
///    files are ready and what it says of them: `poster_missing`,
///    `media_refused`, `media_not_scanned`, `duration_mismatch`,
///    `aspect_mismatch` and `unsupported_ratio`.
///
/// The hub then records the receipt time, read when the checks before the
/// publication counter passed, and the publication time, read under the
/// counter, both from the hub clock, and signs the publication record with
/// the hub media key in the same step. The record names the manifest with
/// the time the hub received it.
#[utoipa::path(
    put,
    path = "/{post_id}",
    tag = "posts",
    params(("post_id" = String, Path, description = "The post id, 66 lowercase hex digits: the content id of the envelope in the body.")),
    request_body(content = NewPost, description = "The signed post envelope."),
    security(("whitespace_signature" = [])),
    responses(
        (
            status = 201,
            description = "The hub published the post now.",
            body = PublishedView,
            headers(("Location" = String, description = "The path of the post.")),
        ),
        (status = 200, description = "The hub had published the post before. The answer has the first record. `pages` is ignored, also when it names others: `PUT /posts/{post_id}/pages` moves the post. So are `highlight`, `comments` and `topic`: `/comments/by-post/{post_id}/closed` changes the comments and `PUT /posts/{post_id}/topic` the topic.", body = PublishedView),
        (
            status = 400,
            description = "`malformed`: the path, the query or the body does not parse, or the \
                           post breaks the format, with the block's index from 0 in `block` when \
                           one block does, or a highlight names `pages` or an organisation. \
                           `post_id_mismatch`: the path names another \
                           post id than the envelope's. `over_limit`, `unknown_version`, \
                           `unknown_critical_extension`, `unsupported_algorithm`, \
                           `wrong_structure_type`: the envelope or post. Or the signature header \
                           does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "`wrong_signer`: the hub has no record of the post's signing key, the \
                           key is no device or voice key of the post's account, its revocation is \
                           recorded at or before the receipt time, or a hub key certificate the \
                           hub retained names the key; the same for the manifest's signing key, \
                           against the time the hub received the manifest. `bad_signature`: the \
                           post's or the manifest's signature does not verify. `wrong_account`: \
                           the post names another account than the request, which is no \
                           organisation the caller may publish for, or the manifest \
                           another account than the post.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 404, description = "`page_not_found`: the author of a new post is no member of a page in `pages`, the project is archived, or this hub has no pages that take posts. An editor of an organisation names no project for it.", body = Problem, content_type = "application/problem+json"),
        (
            status = 409,
            description = "`post_deleted`: the post id was deleted and is never published again. \
                           `page_not_public`: the website of the organisation the post names, or \
                           of the one in `pages`, is not verified, a moderator removed its page, or none of its owners \
                           has an open account. \
                           `project_public`: `pages` says `members_only`, and the project is \
                           public or goes public with this paid part. \
                           `draft_not_approved`: the post is a draft that the other side of a \
                           collaboration did not approve, or a newer draft or newer terms \
                           took its place. \
                           `project_opens_later`: the post is a part with a price, and its \
                           project is public only from the time in `until` on. \
                           `partnership_not_running`: no paid month runs in `partnership`, or \
                           the author does not deliver in it. \
                           `shared_draft_changed`: somebody saved another version of \
                           `shared_draft`. `shared_draft_gone`: somebody published or \
                           deleted it, or it ended. \
                           `too_many_highlights`: the caller has 50 highlights. One that a \
                           moderator removed counts until they delete it, once they were \
                           told of the removal. \
                           `manifest_mismatch`: the hub holds no manifest of the id the post \
                           names: it never accepted one, or its account deleted it. \
                           `media_not_scanned`: the hub has not finished with a file of the \
                           block in `block`: it holds no pixel size of an image, or no \
                           derivation of a video or a recording. Registering the manifest \
                           again does or says what is missing. A delisted image \
                           gets this code too, and stays so.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the account of a post that names \
                           `pages`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than the largest post envelope in base64url.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`missing_partnership_label`: a post with `partnership` lacks the \
                           paid-partnership label. \
                           `not_yet_valid`: created at is more than 300 seconds after the hub \
                           clock. `expired`: the manifest's expiry has passed. \
                           `expiring_manifest`: the manifest is a story's, with an expiry. \
                           `unknown_source`: a block names no original of the manifest. \
                           `media_mismatch`: a block names an original of another kind than it \
                           shows. `unsupported_block`, \
                           `invalid_characters`, `not_normalized`, `invalid_format`, \
                           `cluster_too_long`: a block breaks the publish rule, with the \
                           block's index from 0 in `block`. `too_long`: the text blocks together \
                           have more than 5000 grapheme clusters, an alt text more than 1500 or \
                           a title more than 200. \
                           `unused_media`: no block names an original of the manifest. \
                           The rest name the block in `block`. `aspect_mismatch`: an image's \
                           pixel size does not match its block's aspect ratio, a video is shown \
                           at another size than its block states, or a poster has another shape \
                           than its video. `media_refused`: the hub refused or delisted the \
                           video or the recording and publishes no post with it. \
                           `duration_mismatch`: it plays for another time than the block \
                           states. `unsupported_ratio`: a video is narrower than 9:16 or wider \
                           than 16:9. `poster_missing`: a video has no poster.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the hub media key cannot sign at the \
                           publication time. The hub stores the clock reading and creates no \
                           publication. A retry of a post published before gets it if the \
                           stored record's media signer is revoked or no longer usable, until a \
                           verifiable record is available. A configuration mismatch returns 503 \
                           `hub_key_unusable` before the publication transaction changes any post \
                           or publication record. Signed-request acceptance has already recorded \
                           the request's nonce, so a retry needs a fresh signed request. A \
                           database failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn put_post(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let post_id = path_post_id(post_id)?;
    pick(signed.query_pairs(), [])?;
    let body: NewPost = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed(
            "The body is not a JSON object with a post, its pages, its limit of comments, its \
             topic and its partnership.",
        )
    })?;
    let mut wanted = body.pages.map(PostPlaces::places).transpose()?;
    if wanted.is_some() {
        store::require_open(&state)?;
    }
    if body.highlight && wanted.replace(Places::HIGHLIGHT).is_some() {
        return Err(malformed("A highlight shows on no other page."));
    }
    let partnership = body.partnership.map(|id| text::parse_hex(id.as_bytes()));
    let partnership = partnership
        .map(|id| id.ok_or_else(|| malformed("partnership is not 32 lowercase hex digits.")))
        .transpose()?;
    if partnership.is_some() && wanted.is_some() {
        return Err(malformed(
            "A post for a partnership begins on its author's timeline alone.",
        ));
    }
    let shared_draft = body.shared_draft.map(|draft| {
        let id = text::parse_hex(draft.id.as_bytes());
        let id = id.ok_or_else(|| malformed("shared_draft.id is not 32 lowercase hex digits."))?;
        Ok::<_, Failure>((id, draft.version))
    });
    let shared_draft = shared_draft.transpose()?;
    let envelope = text::parse_base64(&body.post)
        .ok_or_else(|| malformed("post is not base64url without padding."))?;
    if ContentId::of(&envelope) != post_id {
        return Err(Failure::refuse(
            Code::PostIdMismatch,
            "The post id in the path is not the content id of the envelope.",
        ));
    }
    let post = SignedPost::from_bytes(&envelope).map_err(Failure::protocol)?;
    let outcome = store::publish(
        &state,
        directory(&state)?,
        hub(&state)?,
        records(&state)?,
        Some(media_key(&state)?),
        &signed,
        &post,
        wanted,
        body.comments,
        body.topic,
        partnership,
        shared_draft,
        &shared.env,
    )
    .await?;
    let view = |record: &[u8]| PublishedView {
        post_id: post_id.to_text(),
        publication: text::base64(record),
    };
    Ok(match outcome {
        Outcome::Published(record) => {
            let location = HeaderValue::from_str(&format!("/posts/{}", post_id.to_text()))
                .map_err(|_| Failure::Internal("a post id is not a header value"))?;
            (
                StatusCode::CREATED,
                [(header::LOCATION, location)],
                Json(view(&record)),
            )
                .into_response()
        }
        Outcome::Existing(record) => (StatusCode::OK, Json(view(&record))).into_response(),
        Outcome::Draft(_) => return Err(Failure::Internal("a publication was a check alone")),
    })
}

/// For [`ws_core::PostDrafts::check_draft`].
pub(crate) async fn check_draft(
    state: &AppState,
    asked: &SignedRequest,
    post: &SignedPost,
) -> Result<Option<UnixTime>, Failure> {
    let (directory, hub, records) = (directory(state)?, hub(state)?, records(state)?);
    let env = Env::default();
    let outcome = store::publish(
        state, directory, hub, records, None, asked, post, None, None, None, None, None, &env,
    );
    Ok(match outcome.await? {
        Outcome::Draft(passed_at) => Some(passed_at),
        Outcome::Published(_) | Outcome::Existing(_) => None,
    })
}

/// Read a post.
///
/// The exact post envelope and its publication record, with the key
/// directory's answers a viewer needs to verify them (section 11 of
/// docs/protocol/posts.md): the key standing of the post's device key,
/// signed by the hub directory key, and the hub key certificates of the
/// media key that signed the record and of the directory key. A post with a
/// video or a recording also carries the derivations a player reads: no list
/// of posts has them.
/// A viewer can verify the post from this response after it authenticates and pins the account's root key.
/// The directory answers are read after the post: a revocation recorded in
/// between shows in them. A post id the hub never published, one that was deleted, one whose
/// signing key was revoked at or before its receipt time, and one whose
/// signing key a hub key certificate also names all get the same 404.
#[utoipa::path(
    get,
    path = "/{post_id}",
    tag = "posts",
    params(("post_id" = String, Path, description = "The post id, 66 lowercase hex digits.")),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "The post, its record and the directory answers that verify them.", body = PostAnswer),
        (
            status = 400,
            description = "`malformed`: the post id is not 66 lowercase hex digits with a known \
                           hash algorithm, or the request has a query.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 401, description = ws_core::SIGN_IN_REQUIRED, body = Problem, content_type = "application/problem+json"),
        (
            status = 404,
            description = "`post_not_found`: the hub serves no post with this id.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 500,
            description = "Internal error. The hub also answers 500 when a recorded device \
                           certificate, revocation or sign-out of a signing key does not verify \
                           at the time the hub recorded it: it signs no key standing for that \
                           key and logs the evidence failure.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the directory cannot serve with its current \
                           configuration or key. A post read returns 503 `hub_key_unusable` if a \
                           publication record's media key is missing, revoked or outside its \
                           certificate window. The hub stops serving with that key at the latest \
                           certificate's `valid_until`. Verifiers allow a further 300 seconds of \
                           clock skew. `busy`: the directory reached \
                           its work limit or post eligibility changed during all three read \
                           attempts. Retry after the number of seconds in `Retry-After`. A \
                           database failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn get_post(
    State(state): State<AppState>,
    reader: Reader,
    post_id: PathParam,
    query: RawQuery,
) -> Result<Json<PostAnswer>, Failure> {
    let post_id = path_post_id(post_id)?;
    pick(unsigned_query(&query)?.pairs(), [])?;
    let audience = audience(&state, reader)?;
    Ok(Json(read_post(&state, &audience, &post_id).await?))
}

/// A post in a project, for its members.
///
/// The same answer as `GET /posts/{post_id}`, also while the project is not public,
/// for a member of it and for whoever acts there for an organisation that is one.
/// Everybody else gets what everyone does.
#[utoipa::path(
    get,
    path = "/{post_id}/in-project",
    tag = "posts",
    params(("post_id" = String, Path, description = "The post id, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The post, its record and the directory answers that verify them.", body = PostAnswer),
        (status = 400, description = "`malformed`: as for `GET /posts/{post_id}`, or the request has a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`post_not_found`: the hub serves the caller no post with this id.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
        (status = 500, description = "Internal error, as for `GET /posts/{post_id}`.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hub_key_unusable` or `busy`, as for `GET /posts/{post_id}`.", body = Problem, content_type = "application/problem+json", headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only."))),
    ),
)]
async fn get_project_post(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<Json<PostAnswer>, Failure> {
    let post_id = path_post_id(post_id)?;
    pick(signed.query_pairs(), [])?;
    no_body(signed.body())?;
    let audience = member_audience(&state, &signed)?;
    Ok(Json(read_post(&state, &audience, &post_id).await?))
}

/// The post `post_id` as `audience` reads it.
async fn read_post(
    state: &AppState,
    audience: &Audience<'_>,
    post_id: &ContentId,
) -> Result<PostAnswer, Failure> {
    let mut found = None;
    for _ in 0..READ_ATTEMPTS {
        let served = store::read(
            state.pool(),
            directory(state)?,
            hub(state)?,
            records(state)?,
            audience,
            post_id,
        )
        .await?
        .ok_or_else(|| {
            Failure::refuse(Code::PostNotFound, "The hub serves no post with this id.")
        })?;
        if let Some(answers) = directory_answers(state, &served, None).await? {
            found = Some((served, answers));
            break;
        }
    }
    let (served, directory) = found.ok_or(Failure::Busy)?;
    answer(state, &served, directory).await
}

/// The answer that serves the one post of `served`, which its reader may
/// read.
async fn answer(
    state: &AppState,
    served: &Served,
    directory: DirectoryAnswers,
) -> Result<PostAnswer, Failure> {
    let view = post_views(served)
        .into_iter()
        .next()
        .ok_or(Failure::Internal("a read served no post"))?;
    let manifest = served.posts.first().and_then(|post| post.manifest.as_ref());
    let derivations = match manifest {
        Some(manifest) => records(state)?.derivations(state, manifest.id).await?,
        None => Vec::new(),
    };
    Ok(PostAnswer {
        view,
        derivations,
        directory,
    })
}

/// Read a post of the caller that a moderator removed.
///
/// The author of a post that a moderation decision withholds reads it
/// here, with the id of the case that withheld it, which the statement of
/// reasons at `GET /moderation/statements` names. The request is signed by
/// a device key of the account. The answer is the post as stored, with
/// what `GET /posts/{post_id}` serves beside it, so the author's device
/// verifies it as any post. That route still answers `post_not_found` for
/// it, to everyone: a withheld post is never served under the address
/// everyone asks. A post id the caller did not write, one that is
/// published, deleted or never existed, one that waits for a check by a
/// person (`GET /moderation/held`), and a withheld post the hub may
/// not serve for a reason of its keys or its manifest all get the same
/// 404. The read writes nothing.
///
/// With `organisation` its owners and admins read a post of the organisation,
/// and every other member one that they published themselves.
#[utoipa::path(
    get,
    path = "/withheld/{post_id}",
    tag = "posts",
    params(
        ("post_id" = String, Path, description = "The post id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose post to read, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The post, its record, the directory answers that verify them and the case id.", body = WithheldPostAnswer),
        (
            status = 400,
            description = "`malformed`: the post id is not 66 lowercase hex digits with a known \
                           hash algorithm, or the request has another query than \
                           `organisation`, or a body. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`post_not_found`: no post of the caller with this id is withheld by \
                           a moderation decision. `organisation_not_found`: the caller \
                           is no member of an organisation with this id that has a voice \
                           key.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 500,
            description = "Internal error, as for `GET /posts/{post_id}`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable` or `busy`, as for `GET /posts/{post_id}`.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn get_withheld_post(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<Json<WithheldPostAnswer>, Failure> {
    let post_id = path_post_id(post_id)?;
    pick(signed.query_pairs(), [b"organisation"])?;
    no_body(signed.body())?;
    let whose = reading_member(&state, &signed, ActingRole::Admin).await?;
    let unknown = || {
        Failure::refuse(
            Code::PostNotFound,
            "No post of the caller with this id is withheld.",
        )
    };
    let mut found = None;
    for _ in 0..READ_ATTEMPTS {
        let (served, case) = store::read_withheld(
            state.pool(),
            directory(&state)?,
            hub(&state)?,
            records(&state)?,
            (standing(&state)?, &state.pages()),
            whose,
            &post_id,
        )
        .await?
        .ok_or_else(unknown)?;
        if let Some(answers) = directory_answers(&state, &served, None).await? {
            found = Some((served, case, answers));
            break;
        }
    }
    let (served, case, directory) = found.ok_or(Failure::Busy)?;
    let mut conn = state.pool().acquire().await?;
    if !cases(&state)?.told(&mut conn, case).await? {
        return Err(unknown());
    }
    drop(conn);
    Ok(Json(WithheldPostAnswer {
        answer: answer(&state, &served, directory).await?,
        case_id: text::hex(&case),
    }))
}

/// Who published a post of an organisation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PublisherView {
    /// The account id of the member, 32 lowercase hex digits, also once they
    /// left the organisation. Null once they deleted their account.
    pub published_by: Option<String>,
}

/// Read who published a post of an organisation.
///
/// Its owners and admins read which member published the post in its voice.
/// Nobody else does, the member included, and no other answer names them.
#[utoipa::path(
    get,
    path = "/{post_id}/publisher",
    tag = "posts",
    params(
        ("post_id" = String, Path, description = "The post id, 66 lowercase hex digits."),
        ("organisation" = String, Query, description = "The id of the organisation whose post it is, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Who published the post.", body = PublisherView),
        (
            status = 400,
            description = "`malformed`: the post id is not 66 lowercase hex digits with a known \
                           hash algorithm, the query is not one `organisation`, or the request \
                           has a body. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`post_not_found`: the organisation has no post with this id. \
                           `organisation_not_found`: the caller is no admin or owner of an \
                           organisation with this id that has a voice key.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn get_publisher(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<Json<PublisherView>, Failure> {
    let post_id = path_post_id(post_id)?;
    let [Some(_)] = pick(signed.query_pairs(), [b"organisation"])? else {
        return Err(malformed("The query names the organisation."));
    };
    no_body(signed.body())?;
    let organisation = reading_account(&state, &signed, ActingRole::Admin).await?;
    let found = store::publisher(state.pool(), &organisation, &post_id).await?;
    let person = found.ok_or_else(|| {
        Failure::refuse(
            Code::PostNotFound,
            "The organisation has no post with this id.",
        )
    })?;
    Ok(Json(PublisherView {
        published_by: person.map(|person| text::hex(person.as_bytes())),
    }))
}

/// Report the posts this device showed.
///
/// Adds one to the views of each post of the list that everyone can read, but
/// not to a post of the caller, to one they published for an organisation, or
/// to one of an account with a block between the two. A post that the same
/// device key reported less than ten minutes ago gets no second view.
///
/// The hub stores the numbers alone. It knows the account and the device while
/// it handles the request, and keeps a keyed hash of the device key and the
/// post in memory for those ten minutes. It writes the views of all reports
/// together, about every half minute. The answer is the same whatever
/// counted, so it tells nothing about a post. An app sends a report once: a
/// view whose report failed is lost.
#[utoipa::path(
    post,
    path = "/views",
    tag = "posts",
    request_body(content = SeenContent, description = "The ids of the posts."),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The views are counted, as far as they count."),
        (
            status = 400,
            description = "`malformed`: the body is not a JSON object with 1 to 50 post ids, or \
                           the request has a query. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn count_views(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let ids = seen_ids(&signed)
        .ok_or_else(|| malformed("The body names 1 to 50 post ids, and there is no query."))?;
    let caller = signed.caller();
    let new = state.recent_views().first(caller.key_id(), ids);
    if !new.is_empty() {
        let blocks = state
            .block_check()
            .ok_or(Failure::Internal("the app has no source of blocks"))?;
        let viewer = caller.account();
        let (pages, standing) = (state.pages(), standing(&state)?);
        let counted =
            store::views::counted(state.pool(), &pages, standing, blocks, &viewer, &new).await?;
        state.waiting_post_views().add(counted);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Read how often your posts were viewed.
///
/// The number of each post of `ids` that is the caller's, and nothing for
/// any other id, whether it names a post or not. It counts views and not
/// viewers, and nobody can read who viewed a post: the hub does not store it.
/// A view shows in the number about half a minute after its report.
/// With `organisation`, its editors, admins and owners read the numbers of its
/// posts.
#[utoipa::path(
    get,
    path = "/views",
    tag = "posts",
    params(
        ("ids" = String, Query, description = "1 to 50 post ids, each 66 lowercase hex digits, separated by commas."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose posts they are, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The views of the caller's posts among them.", body = ViewCounts),
        (
            status = 400,
            description = "`malformed`: `ids` is missing or not 1 to 50 post ids, the query \
                           has another parameter, or one twice, or the request has a body. Or the \
                           signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`organisation_not_found`: the caller is no editor, admin or owner of \
                           an organisation with this id that has a voice key.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn get_views(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<ViewCounts>, Failure> {
    let ids = asked_ids(&signed)
        .ok_or_else(|| malformed("The query names 1 to 50 post ids, and there is no body."))?;
    let author = reading_account(&state, &signed, ActingRole::Editor).await?;
    let mut conn = state.pool().acquire().await?;
    let found = store::views::of(&mut conn, &author, &ids, true).await?;
    Ok(Json(ViewCounts::new(&ids, &found)))
}

/// Refuses a body on a signed route that takes none.
fn no_body(body: &[u8]) -> Result<(), Failure> {
    if body.is_empty() {
        Ok(())
    } else {
        Err(malformed("This route takes no body."))
    }
}

/// Delete a post.
///
/// The caller deletes one of its own posts. The request is signed by a
/// device key of the account, binds the post id in its path, and is
/// accepted only if the post's publication record names the caller's
/// account (section 5.3 of docs/protocol/posts.md). Idempotent: 204 also
/// when the post was deleted before. The hub never publishes the post id
/// again. A post id the hub never published, and a post of another
/// account, get the same 404.
///
/// With `organisation` an editor, an admin or an owner deletes a post of the
/// organisation, whoever published it.
#[utoipa::path(
    delete,
    path = "/{post_id}",
    tag = "posts",
    params(
        ("post_id" = String, Path, description = "The post id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose post to delete, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The post is deleted."),
        (
            status = 400,
            description = "`malformed`: the post id is not 66 lowercase hex digits with a known \
                           hash algorithm, or the request has another query than \
                           `organisation`, or a body. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "`account_suspended`: a suspended person deletes nothing for an \
                           organisation.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`post_not_found`: no post of the caller, or of the organisation, has \
                           this id. `organisation_not_found`: the caller is no editor, admin or \
                           owner of an organisation with this id that has a voice key.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn delete_post(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let post_id = path_post_id(post_id)?;
    pick(signed.query_pairs(), [b"organisation"])?;
    no_body(signed.body())?;
    store::delete(
        &state,
        standing(&state)?,
        cases(&state)?,
        &signed,
        &post_id,
        &shared.env,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The posts of a page.
///
/// The posts on the timeline of one account, newest first by the hub's publication time,
/// and among posts of the same second the one the hub published later
/// first. Nothing else decides the order. The answer names the rule in
/// `rule`.
///
/// Pages are read with `cursor`. A walk shows each post at most once and
/// never skips a post that existed when the walk began and still exists
/// when the walk reaches its place. A post published during the walk comes
/// above its place and is not on the walk. A page holds `limit` posts
/// unless the list ends, also when the hub withholds posts in between, and
/// the cursor names only a post the hub served. The cursor holds the
/// hub's publication sequence number of that post, so two cursors show how
/// many posts the whole hub published between two posts of the list. No
/// answer says how many posts an account has, and the same answer comes
/// for an account without posts and for an id no account has.
///
/// The id of an organisation or a project gives the posts of its page: what
/// the organisation publishes and what its members attached to it, or what is
/// in the project. Each names its author, who signed it, and in `organisation`
/// or `project` the page. That is the hub's word, which no signature covers. A
/// page that not everyone reads answers as an id no account has.
#[utoipa::path(
    get,
    path = "/by-account/{account}",
    tag = "posts",
    params(
        ("account" = String, Path, description = "The account, organisation or project, 32 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "A place in the list, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many posts a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "One page of the account's posts, newest first.", body = PostPage),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits, or the \
                           query has another parameter, or one twice. `invalid_cursor`: the \
                           cursor is malformed or belongs to another list. `invalid_limit`: the \
                           limit is not a whole number from 1 to 50.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 401, description = ws_core::SIGN_IN_REQUIRED, body = Problem, content_type = "application/problem+json"),
        (
            status = 500,
            description = "Internal error. The hub also answers 500 when a recorded device \
                           certificate, revocation or sign-out of a signing key does not verify \
                           at the time the hub recorded it: it signs no key standing for that \
                           key and logs the evidence failure.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the directory cannot serve with its current \
                           configuration or key. A post read returns 503 `hub_key_unusable` if a \
                           publication record's media key is missing, revoked or outside its \
                           certificate window. The hub stops serving with that key at the latest \
                           certificate's `valid_until`. Verifiers allow a further 300 seconds of \
                           clock skew. `busy`: the directory reached \
                           its work limit or post eligibility changed during all three read \
                           attempts. Retry after the number of seconds in `Retry-After`. A \
                           database failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn list_account_posts(
    State(state): State<AppState>,
    reader: Reader,
    account: PathParam,
    query: RawQuery,
) -> Result<Json<PostPage>, Failure> {
    let account = path_account(account)?;
    let query = unsigned_query(&query)?;
    let [cursor, limit] = pick(query.pairs(), [b"cursor", b"limit"])?;
    let before = decode(Kind::Account, cursor)?;
    let limit = page_limit(limit)?;
    let audience = audience(&state, reader)?;
    let place = (Listed::Page(&account), before, limit);
    let page = list_posts(&state, &audience, Some(Kind::Account), place).await?;
    Ok(Json(page))
}

/// The highlights of a person.
///
/// The posts that they published as a highlight, newest first, all in one
/// answer: `next_cursor` is always null. No other list has them, only the
/// search finds them. Empty for an organisation, a project, and an account that
/// has none or that `GET /posts/by-account/{account}` shows nothing of.
#[utoipa::path(
    get,
    path = "/highlights/{account}",
    tag = "posts",
    params(("account" = String, Path, description = "The account, 32 lowercase hex digits.")),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "All highlights of the account, newest first: 50, and more only if a removed one came back that its author had not been told of.", body = PostPage),
        (status = 400, description = "`malformed`: the account id is not 32 lowercase hex digits, or the request has a query.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = ws_core::SIGN_IN_REQUIRED, body = Problem, content_type = "application/problem+json"),
        (status = 500, description = "Internal error, as for `GET /posts/{post_id}`.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hub_key_unusable` or `busy`, as for `GET /posts/{post_id}`.", body = Problem, content_type = "application/problem+json", headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only."))),
    ),
)]
async fn list_highlights(
    State(state): State<AppState>,
    reader: Reader,
    account: PathParam,
    query: RawQuery,
) -> Result<Json<PostPage>, Failure> {
    let account = path_account(account)?;
    pick(unsigned_query(&query)?.pairs(), [])?;
    let audience = audience(&state, reader)?;
    let place = (Listed::Page(&account), None, HIGHLIGHTS_SHOWN);
    let page = list_posts(&state, &audience, None, place).await?;
    Ok(Json(page))
}

/// Whose posts a list holds.
#[derive(Debug, Clone, Copy)]
enum Listed<'a> {
    /// Those of a person, an organisation or a project.
    Page(&'a AccountId),
    /// Everybody's about a topic or a place.
    About(About),
}

/// The page `limit` long of the posts that are `listed`, below `before`, with
/// cursors of `kind`: those that the `audience` reads there. Without a kind the
/// highlights of an account, which are one page.
async fn list_posts(
    state: &AppState,
    audience: &Audience<'_>,
    kind: Option<Kind>,
    (listed, before, limit): (Listed<'_>, Option<u64>, u32),
) -> Result<PostPage, Failure> {
    for _ in 0..READ_ATTEMPTS {
        let (pool, directory) = (state.pool(), directory(state)?);
        let (hub, records) = (hub(state)?, records(state)?);
        let page = match listed {
            Listed::Page(account) => {
                store::account_page(
                    pool,
                    directory,
                    hub,
                    records,
                    audience,
                    account,
                    kind.is_none(),
                    before,
                    limit,
                )
                .await?
            }
            Listed::About(about) => {
                store::about_page(
                    pool, directory, hub, records, audience, about, before, limit,
                )
                .await?
            }
        };
        let answers = directory_answers(state, &page.served, page.following_post.as_ref()).await?;
        let Some(directory) = answers else {
            continue;
        };
        return Ok(PostPage {
            posts: post_views(&page.served),
            directory,
            next_cursor: kind.and_then(|kind| Some(encode(kind, page.next()?))),
            rule: Rule::NewestFirst,
        });
    }
    Err(Failure::Busy)
}

/// The posts of a project, for its members.
///
/// What is in the project, newest first as in `GET /posts/by-account/{account}`,
/// also while the project is not public. The caller is a member of it, or acts
/// there for an organisation that is one. Everybody else reads what
/// everyone does: of a project that is not public, and of an id that is none,
/// an empty page.
#[utoipa::path(
    get,
    path = "/by-project/{project}",
    tag = "posts",
    params(
        ("project" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "A place in the list, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many posts a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the project's posts, newest first.", body = PostPage),
        (status = 400, description = "`malformed`, `invalid_cursor`, `invalid_limit`: as for `GET /posts/by-account/{account}`, or the request has a body.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
        (status = 500, description = "Internal error, as for `GET /posts/{post_id}`.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hub_key_unusable` or `busy`, as for `GET /posts/{post_id}`.", body = Problem, content_type = "application/problem+json", headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only."))),
    ),
)]
async fn list_project_posts(
    State(state): State<AppState>,
    project: PathParam,
    signed: SignedRequest,
) -> Result<Json<PostPage>, Failure> {
    let project = path_account(project)?;
    let [cursor, limit] = pick(signed.query_pairs(), [b"cursor", b"limit"])?;
    no_body(signed.body())?;
    let before = decode(Kind::Account, cursor)?;
    let limit = page_limit(limit)?;
    let audience = member_audience(&state, &signed)?;
    let place = (Listed::Page(&project), before, limit);
    let page = list_posts(&state, &audience, Some(Kind::Account), place).await?;
    Ok(Json(page))
}

/// The caller's own posts, also those that nobody else reads.
///
/// Every post of the caller that is neither deleted nor removed by a
/// moderator, nor a highlight, newest first as in `GET /posts/by-account/{account}`. Each says
/// who reads it in `readers`, and where it shows: `organisation`, `project` and
/// `on_timeline`, also a page
/// that not everyone reads now. With `organisation` every member reads what the
/// organisation published in its voice, also while its page is not public. Of
/// what it published in a project that is not public, those below admin read
/// only what the members of the project read, and nothing of what the
/// organisation left behind in one that then went public.
///
/// With `device` only the caller's posts that this device key signed, the
/// highlights among them, also after the key stopped acting for the account.
/// What the device published for an organisation is signed with the voice key,
/// so it is not there.
#[utoipa::path(
    get,
    path = "/own",
    tag = "posts",
    params(
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose posts to read, 32 lowercase hex digits. Not with `device`."),
        ("device" = Option<String>, Query, description = "The key id of a device of the caller, 64 lowercase hex digits. A key of nobody or of another account signed nothing here."),
        ("cursor" = Option<String>, Query, description = "A place in the list, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many posts a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the posts, newest first.", body = PostPage),
        (
            status = 400,
            description = "`malformed`: the query has another parameter, or one twice, or \
                           `device` beside `organisation`, or a `device` that is no \
                           key id, or the request has a body. Or the signature header does not parse. \
                           `invalid_cursor`, `invalid_limit`: as for \
                           `GET /posts/by-account/{account}`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`page_not_found`: this hub has no pages that take posts, which \
                           refuses no read with `device`. \
                           `organisation_not_found`: the caller is no member of an organisation \
                           with this id that has a voice key.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 500,
            description = "Internal error, as for `GET /posts/{post_id}`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable` or `busy`, as for `GET /posts/{post_id}`.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn list_own_posts(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<PostPage>, Failure> {
    let allowed: [&[u8]; 4] = [b"cursor", b"limit", b"device", b"organisation"];
    let [cursor, limit, device, organisation] = pick(signed.query_pairs(), allowed)?;
    if device.is_some() && organisation.is_some() {
        return Err(malformed("The query names a device or an organisation."));
    }
    let device = device.map(device_key).transpose()?;
    // What a device signed is there also on a hub without such pages.
    if device.is_none() {
        store::require_open(&state)?;
    }
    no_body(signed.body())?;
    let before = decode(Kind::Own, cursor)?;
    let limit = page_limit(limit)?;
    let (account, member) = reading_member(&state, &signed, ActingRole::Admin).await?;
    let audience = Audience {
        member,
        own: true,
        device,
        ..audience(&state, Reader::signed_in())?
    };
    let place = (Listed::Page(&account), before, limit);
    let page = list_posts(&state, &audience, Some(Kind::Own), place).await?;
    Ok(Json(page))
}

/// Say where a post shows.
///
/// The author says where their post shows from now on: attached to one
/// organisation, in one project, on their own timeline. The body is the whole
/// answer, so what it leaves out ends. A post that shows nowhere is read by its
/// author alone, one in a project that is not public by the project's members too.
/// Its place in every list stays the one of its publication.
///
/// The author must be a member of an organisation or a project they add,
/// whatever their role. A page the post is on already stays, also once they
/// left it. Whoever left a project while it was private says so again once it is
/// public: until then the post shows nowhere, whatever they said before.
///
/// With `organisation` an owner or an admin of it says so for a post in its
/// voice, which another organisation never takes and a project does that the
/// organisation is a member of. An editor of it moves such a post into and out
/// of the projects for which it named them, and changes nothing else.
#[utoipa::path(
    put,
    path = "/{post_id}/pages",
    tag = "posts",
    params(
        ("post_id" = String, Path, description = "The post id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose post it is, 32 lowercase hex digits."),
    ),
    request_body(content = PostPlaces, description = "Where the post shows."),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The post shows there and nowhere else."),
        (
            status = 400,
            description = "`malformed`: the path, the query or the body does not parse. Or the \
                           signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`post_not_found`: no post of the caller has this id, a moderator \
                           removed it, or it is a highlight. `page_not_found`: the caller is no member of an \
                           organisation or a project with this id, the project is archived, or \
                           this hub has no pages that take posts. `organisation_not_found`: the \
                           caller is no owner or admin of an organisation with this id that has \
                           a voice key, nor an editor whom it named for each project of the move.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`page_not_public`: the website of the organisation is not verified, a \
                           moderator removed its page, or none of its owners has an open account. \
                           Or the post is a part with a price, the side that paid can still \
                           object, and not everybody reads this project. \
                           `project_public`: the body says `members_only`, the project is \
                           public, and the request shows the post where it did not before. \
                           `project_opens_later`: the same for the project of the \
                           collaboration, which is public only from the time in `until` on.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn put_post_pages(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    store::require_open(&state)?;
    let post_id = path_post_id(post_id)?;
    pick(signed.query_pairs(), [b"organisation"])?;
    let body: PostPlaces = serde_json::from_slice(signed.body()).map_err(|_| no_places())?;
    let wanted = body.places()?;
    store::place(&state, &signed, &post_id, wanted).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Say what a post is about.
///
/// The author gives the post one topic of the list, another one or none, at
/// any time, and an editor, an admin or an owner of an organisation does so for a
/// post in its voice. Its place in time stays, on every page and in every feed.
/// The post itself does not change: the topic is the hub's word, which no
/// signature of the post covers. Idempotent.
#[utoipa::path(
    put,
    path = "/{post_id}/topic",
    tag = "posts",
    params(
        ("post_id" = String, Path, description = "The post id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose post it is, 32 lowercase hex digits."),
    ),
    request_body(content = PostTopic, description = "The topic of the post."),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The post has this topic, or none."),
        (
            status = 400,
            description = "`malformed`: the path, the query or the body does not parse, or the \
                           list has no such topic. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`post_not_found`: no post of the caller, or of the organisation, has \
                           this id, or a moderator removed it. `organisation_not_found`: the \
                           caller is no editor, admin or owner of an organisation with this id \
                           that has a voice key.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`topic_removed`: a moderator took this topic off the post, and the \
                           decision stands. Any other topic, or none, is taken.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn put_post_topic(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let post_id = path_post_id(post_id)?;
    pick(signed.query_pairs(), [b"organisation"])?;
    let body: PostTopic = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body does not name a topic of the list, or null."))?;
    store::set_topic(&state, &signed, &post_id, body.topic).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Take a post off a page.
///
/// An owner or an admin of an organisation or a project takes a post off it,
/// and so does whoever acts for an organisation that is one in the project.
/// It stays where else it shows, and one that shows nowhere else is read by
/// its author alone from then on. A post taken off a project that is not
/// public shows nowhere, until its author says so. Idempotent: 204 also when
/// the post is not on the page, or no post has this id.
#[utoipa::path(
    delete,
    path = "/{post_id}/pages/{page}",
    tag = "posts",
    params(
        ("post_id" = String, Path, description = "The post id, 66 lowercase hex digits."),
        ("page" = String, Path, description = "The id of the organisation or the project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of an organisation that owns the project or is an admin of it, 32 lowercase hex digits. The caller is an owner or admin of the organisation, or a member it named for the project, else 404 `organisation_not_found`."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The post is not on the page."),
        (
            status = 400,
            description = "`malformed`: the path does not parse, or the request has a body or \
                           another parameter than `organisation`. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`page_not_found`: the caller is neither owner nor admin of an \
                           organisation or a project with this id, or this hub has no pages \
                           that take posts. `organisation_not_found`: the caller is no owner or \
                           admin of an organisation with this id, and it did not name them for \
                           the project.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn delete_post_page(
    State(state): State<AppState>,
    path: Result<Path<(String, String)>, PathRejection>,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    store::require_open(&state)?;
    let ids = path.ok().and_then(|Path((post, page))| {
        Some((text::parse_post_id(&post)?, text::parse_account(&page)?))
    });
    let (post_id, page) =
        ids.ok_or_else(|| malformed("The path names a post id and a page id, in hex."))?;
    pick(signed.query_pairs(), [b"organisation"])?;
    no_body(signed.body())?;
    store::detach(&state, &signed, &post_id, &page).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Explore: a random sample of recent posts.
///
/// A random sample of posts published in the last 24 hours, the same for
/// everyone who asks in the same period, an hour at most. While
/// those are fewer than 100 posts, the sample holds up to the newest 100 of any
/// age, and a new period begins within a minute of a publication. Each
/// account contributes at most three posts, its newest. The hub draws the
/// sample once per period at random, and nobody can know the order before
/// the period is drawn. It draws equally from every topic: of each 13 posts one
/// is from each topic that has at least ten posts to draw from, while they
/// last, and the others are from all other posts, also those without a topic. The
/// answer names the rule in `rule`. Nothing about the caller decides the
/// order: the request is not signed and the hub learns nothing about who
/// looked.
///
/// A cursor continues in the sample it came from until the hour ends. A
/// cursor from an earlier hour starts the current sample from the beginning.
#[utoipa::path(
    get,
    path = "/explore",
    tag = "posts",
    params(
        ("cursor" = Option<String>, Query, description = "A place in the sample, as the `next_cursor` of the page before gives it. Without it, the first page. A cursor from an earlier hour starts the current sample from the beginning."),
        ("limit" = Option<u32>, Query, description = "How many posts a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "One page of the explore sample.", body = PostPage),
        (
            status = 400,
            description = "`malformed`: the query has another parameter, or one twice. \
                           `invalid_cursor`: the cursor is malformed or belongs to another list. \
                           `invalid_limit`: the limit is not a whole number from 1 to 50.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 401, description = ws_core::READING_PASS_REFUSED, body = Problem, content_type = "application/problem+json"),
        (
            status = 500,
            description = "Internal error.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable` or `busy`, as for `GET /posts/{post_id}`.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn get_explore(
    State(state): State<AppState>,
    reader: Reader,
    Extension(shared): Extension<Shared>,
    query: RawQuery,
) -> Result<Json<PostPage>, Failure> {
    let query = unsigned_query(&query)?;
    let [cursor, limit] = pick(query.pairs(), [b"cursor", b"limit"])?;
    let cursor = decode_explore(cursor)?;
    let limit = page_limit(limit)?;
    let audience = audience(&state, reader)?;
    let period =
        store::draw_explore(state.pool(), directory(&state)?, &audience, &shared.env).await?;
    // The store keeps every sample of the hour, so a walk goes on in its own
    // after a new draw and shows each post once.
    let (period, from) = match cursor {
        Some((of, from)) if explore_hour(of) == explore_hour(period) => (of, from),
        _ => (period, 0),
    };

    let mut found = None;
    for _ in 0..READ_ATTEMPTS {
        let (page, last) = store::explore_page(
            state.pool(),
            directory(&state)?,
            hub(&state)?,
            records(&state)?,
            &audience,
            period,
            from,
            limit,
        )
        .await?;
        let answers = directory_answers(&state, &page.served, page.following_post.as_ref()).await?;
        if let Some(answers) = answers {
            found = Some((page, last, answers));
            break;
        }
    }
    let (page, last, directory) = found.ok_or(Failure::Busy)?;

    Ok(Json(PostPage {
        posts: post_views(&page.served),
        directory,
        next_cursor: last.map(|last| encode_explore(period, last.saturating_add(1))),
        rule: Rule::ExploreSample,
    }))
}

/// The posts of one topic.
///
/// The posts whose authors gave them this topic, newest first as in
/// `GET /posts/by-account/{account}`, in pages. They are those that the same
/// reader finds in Explore and in the search: none that shows on no public page,
/// none of a closed account and, without a reading pass, none of an account that
/// keeps its posts for people who are signed in. No answer says how many there
/// are. The topic is its author's word, by the hub, which no signature covers.
#[utoipa::path(
    get,
    path = "/by-topic/{topic}",
    tag = "posts",
    params(
        ("topic" = Topic, Path, description = "The topic."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many posts a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "One page of the posts of the topic, newest first.", body = PostPage),
        (
            status = 400,
            description = "`malformed`: the list has no such topic, or the query has another \
                           parameter, or one twice. `invalid_cursor`: the cursor is malformed or \
                           belongs to another list. `invalid_limit`: the limit is not a whole \
                           number from 1 to 50.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 401, description = ws_core::READING_PASS_REFUSED, body = Problem, content_type = "application/problem+json"),
        (
            status = 500,
            description = "Internal error.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable` or `busy`, as for `GET /posts/{post_id}`.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn list_topic_posts(
    State(state): State<AppState>,
    reader: Reader,
    topic: PathParam,
    query: RawQuery,
) -> Result<Json<PostPage>, Failure> {
    let topic = topic
        .ok()
        .and_then(|Path(word)| Topic::from_word(&word))
        .ok_or_else(|| malformed("The list has no such topic."))?;
    let query = unsigned_query(&query)?;
    let [cursor, limit] = pick(query.pairs(), [b"cursor", b"limit"])?;
    let place = (
        Listed::About(About::Topic(topic)),
        decode(Kind::Topic, cursor)?,
        page_limit(limit)?,
    );
    let audience = audience(&state, reader)?;
    let page = list_posts(&state, &audience, Some(Kind::Topic), place).await?;
    Ok(Json(page))
}

/// Search posts by their words.
///
/// Finds the posts whose text blocks have every word of the query: as the
/// start of a word, or in another form of it in German or English. So `Haus`
/// finds `Haustür` and `Häuser`, and `Tür` does not find `Haustür`. It does not
/// look into the text beside an image or the title of a recording. The post that
/// the hub published last comes first, or with `sort=oldest` the one it published
/// first. The answer names the rule in `rule`. Nothing else decides the order.
///
/// It finds what the same reader can open: no post that is deleted or removed,
/// none that shows on no public page, none of a closed account and, without a
/// reading pass, none of an account that keeps its posts for people who are
/// signed in.
///
/// The request is not signed, so the hub does not learn who searched, and it
/// stores nothing about the search. The request log records only the route, not
/// the query. A search ends when 1000 matches do not fill a page, because this
/// reader cannot open them.
#[utoipa::path(
    get,
    path = "/search",
    tag = "posts",
    params(
        ("q" = String, Query, description = "The search query. Any text is one: the first 8 words of its first 100 characters count, and one without a word finds nothing."),
        ("sort" = Option<String>, Query, description = "`newest` (default) or `oldest`."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many posts a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "One page of the matches.", body = PostPage),
        (
            status = 400,
            description = "`malformed`: `q` is missing or not UTF-8, `sort` is another word, or \
                           the query has another parameter, or one twice. `invalid_cursor`: the \
                           cursor is malformed or belongs to another list or order. \
                           `invalid_limit`: the limit is not a whole number from 1 to 50.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 401, description = ws_core::READING_PASS_REFUSED, body = Problem, content_type = "application/problem+json"),
        (
            status = 500,
            description = "Internal error.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable` or `busy`, as for `GET /posts/{post_id}`.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn search_posts(
    State(state): State<AppState>,
    reader: Reader,
    query: RawQuery,
) -> Result<Json<PostPage>, Failure> {
    let query = unsigned_query(&query)?;
    let [q, sort, cursor, limit] = pick(query.pairs(), [b"q", b"sort", b"cursor", b"limit"])?;
    let words = q
        .and_then(|q| std::str::from_utf8(q).ok())
        .ok_or_else(|| malformed("q is a text."))?;
    let (rule, kind) = match sort {
        None | Some(b"newest") => (Rule::NewestFirst, Kind::SearchNewest),
        Some(b"oldest") => (Rule::OldestFirst, Kind::SearchOldest),
        Some(_) => return Err(malformed("sort is newest or oldest.")),
    };
    let after = cursor
        .map(|cursor| decode_place(kind, cursor))
        .transpose()?;
    let limit = page_limit(limit)?;
    let audience = audience(&state, reader)?;
    for _ in 0..READ_ATTEMPTS {
        let (page, last) = store::search_page(
            state.pool(),
            directory(&state)?,
            hub(&state)?,
            records(&state)?,
            &audience,
            words,
            rule,
            after,
            limit,
        )
        .await?;
        let answers = directory_answers(&state, &page.served, page.following_post.as_ref()).await?;
        if let Some(directory) = answers {
            return Ok(Json(PostPage {
                posts: post_views(&page.served),
                directory,
                next_cursor: last.map(|last| encode_place(kind, last)),
                rule,
            }));
        }
    }
    Err(Failure::Busy)
}

/// Your following feed.
///
/// What shows on the pages of the people, organisations and projects the
/// caller follows, each post once, newest first by the hub's
/// publication time, and among posts of the same second the one the hub
/// published later first. Nothing is inserted: no recommendation, no paid
/// placement. The caller's own posts are not in it, nor those of an account
/// with a block between it and the caller. The answer names the
/// rule in `rule`.
///
/// A page read without `cursor` starts a walk and carries a `mark`. Pages
/// are then read with `cursor`, as for a creator's posts. A walk shows
/// only posts published before its first page was read: a post published
/// during the walk comes above the walk's place.
///
/// New posts: the app passes the `mark` it kept as `since`, on the first
/// page of a walk and on every page after it. A post is new if the hub
/// published it after the mark. `since` changes no post of a page, only
/// `new_posts` and `caught_up`. The order is the hub's publication order,
/// so the new posts of a walk all come before the others: `new_posts` says
/// how many of this page's posts are new, and `caught_up` turns true on
/// the first page after which no new post follows. The app draws "you
/// have seen everything new" there, after the last new post, and keeps
/// scrolling into older posts with the same cursor. It keeps the new
/// `mark` of the walk's first page for the next walk. A mark from the
/// future makes nothing new, and a mark of zero everything.
///
/// Following or unfollowing an account changes the pages read after it:
/// each page shows the posts of the accounts followed when it is read, at
/// their places. Posts of a newly followed account above the walk's place
/// are not on this walk, and they are not new on a later walk if they came
/// before the mark it uses. To see them, start a new walk. So every new
/// post is shown as new when the accounts followed stay the same. The same
/// holds for a post attached to a followed page after the mark: it comes at
/// its own place and is not new.
#[utoipa::path(
    get,
    path = "/feed",
    tag = "posts",
    params(
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, a new walk from the newest posts."),
        ("since" = Option<String>, Query, description = "The `mark` of an earlier first page. The answer then says which of its posts the hub published after it. On every page of a walk, with or without `cursor`."),
        ("limit" = Option<u32>, Query, description = "How many posts a page holds at most: 1 to 50, by default 20.", minimum = 1, maximum = 50),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the feed, newest first.", body = FeedPage),
        (
            status = 400,
            description = "`malformed`: the query has another parameter, or one twice, or the \
                           request has a body. `invalid_cursor`: the cursor or the mark is \
                           malformed or of another kind. `invalid_limit`: the limit is not a \
                           whole number from 1 to 50. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 500,
            description = "Internal error. The hub also answers 500 when a recorded device \
                           certificate, revocation or sign-out of a signing key does not verify \
                           at the time the hub recorded it: it signs no key standing for that \
                           key and logs the evidence failure.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the directory cannot serve with its current \
                           configuration or key. A post read returns 503 `hub_key_unusable` if a \
                           publication record's media key is missing, revoked or outside its \
                           certificate window. The hub stops serving with that key at the latest \
                           certificate's `valid_until`. Verifiers allow a further 300 seconds of \
                           clock skew. `busy`: the directory reached \
                           its work limit or post eligibility changed during all three read \
                           attempts. Retry after the number of seconds in `Retry-After`. A \
                           database failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn get_feed(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<FeedPage>, Failure> {
    let [cursor, since, limit] = pick(signed.query_pairs(), [b"cursor", b"since", b"limit"])?;
    no_body(signed.body())?;
    let before = decode(Kind::Feed, cursor)?;
    let since = decode(Kind::Mark, since)?;
    let limit = page_limit(limit)?;
    let reader = signed.caller().account();
    let blocks = state
        .block_check()
        .ok_or(Failure::Internal("the app has no block check"))?;
    let audience = Audience {
        follower: Some((blocks, reader)),
        ..audience(&state, Reader::signed_in())?
    };
    let mut found = None;
    for _ in 0..READ_ATTEMPTS {
        let (page, mark) = store::feed_page(
            state.pool(),
            directory(&state)?,
            hub(&state)?,
            records(&state)?,
            graph(&state)?,
            &audience,
            &reader,
            before,
            limit,
        )
        .await?;
        let answers = directory_answers(&state, &page.served, page.following_post.as_ref()).await?;
        if let Some(answers) = answers {
            found = Some((page, mark, answers));
            break;
        }
    }
    let (page, mark, directory) = found.ok_or(Failure::Busy)?;
    let seqs: Vec<u64> = page.served.posts.iter().map(|post| post.seq).collect();
    let newness = since.map(|since| newness(since, &seqs, page.following));
    Ok(Json(FeedPage {
        posts: post_views(&page.served),
        directory,
        next_cursor: page.next().map(|seq| encode(Kind::Feed, seq)),
        mark: before.is_none().then(|| encode(Kind::Mark, mark)),
        new_posts: newness.map(|n| n.new_posts),
        caught_up: newness.map(|n| n.caught_up),
        rule: Rule::NewestFirst,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_malformed_cursor_is_refused() {
        let feed = encode(Kind::Feed, 0xab);
        let too_large = format!("02{:016x}", LARGEST + 1);
        for bad in [
            String::new(),
            feed.to_uppercase(),
            feed[..16].to_owned(),
            format!("{feed}00"),
            too_large,
            format!("02{:016x}", u64::MAX),
            format!("00{:016x}", 9),
            format!("04{:016x}", 9),
            format!("02 {:015x}", 9),
        ] {
            assert!(decode(Kind::Feed, Some(bad.as_bytes())).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_new_posts_are_a_prefix_and_caught_up_looks_past_the_page() {
        // A page of 9, 7, 4 whose next post is 2.
        let page = [9, 7, 4];
        let cases = [
            // A mark below every post: all new, and the next one too.
            (0, 3, false),
            (1, 3, false),
            // The next post is the first one not new.
            (2, 3, true),
            (3, 3, true),
            (4, 2, true),
            (6, 2, true),
            (7, 1, true),
            (8, 1, true),
            // A mark at or above every post: nothing new.
            (9, 0, true),
            (LARGEST, 0, true),
        ];
        for (since, new_posts, caught_up) in cases {
            assert_eq!(
                newness(since, &page, Some(2)),
                Newness {
                    new_posts,
                    caught_up
                },
                "since {since}"
            );
        }
        // At the end of the feed every walk is caught up.
        assert!(newness(0, &page, None).caught_up);
        assert_eq!(
            newness(0, &[], None),
            Newness {
                new_posts: 0,
                caught_up: true
            }
        );
    }

    #[test]
    fn a_limit_is_a_number_from_1_to_50() {
        assert_eq!(page_limit(None).ok(), Some(DEFAULT_PAGE_LIMIT));
        for (text, limit) in [("1", 1), ("50", 50), ("020", 20)] {
            assert_eq!(page_limit(Some(text.as_bytes())).ok(), Some(limit));
        }
        for bad in ["", "0", "51", "100", "-1", " 1", "ten"] {
            assert!(page_limit(Some(bad.as_bytes())).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_body_limit_fits_the_largest_envelope() {
        let largest = text::base64(&vec![0u8; MAX_ENVELOPE_LEN]);
        let body = serde_json::to_vec(&NewPost {
            post: largest,
            pages: Some(PostPlaces {
                organisation: Some("0".repeat(32)),
                project: Some("0".repeat(32)),
                on_timeline: false,
                members_only: true,
            }),
            highlight: false,
            comments: Some(CommentLimit::Followers),
            topic: Some(Topic::Photography),
            partnership: Some("0".repeat(32)),
            shared_draft: Some(PublishedDraft {
                id: "0".repeat(32),
                version: u32::MAX,
            }),
        })
        .unwrap_or_default();
        assert!(body.len() <= BODY_LIMIT_BYTES, "{}", body.len());
    }
}
