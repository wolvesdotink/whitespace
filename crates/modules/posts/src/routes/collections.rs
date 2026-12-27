//! The routes of the collections in Explore.

use axum::Json;
use axum::extract::{RawQuery, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoResponses, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::text::parse_line;
use ws_core::{
    ActingRole, AppState, LimitClass, Problem, Reader, SignedRequest, StaffRequest, limited,
    open_to_suspended, reading_account, require,
};

use super::{
    DirectoryAnswers, Failure, PathParam, PostAnswer, PostView, READ_ATTEMPTS, audience, directory,
    directory_answers, hub, malformed, no_body, path_post_id, pick, post_views, read_post, records,
    unsigned_query,
};
use crate::error::Code;
use crate::ordering::Rule;
use crate::store::collections::{self, Collection, Face, InBothLanguages, Unfit, Wanted};
use crate::text;

/// How many characters a title has at most.
const TITLE_MAX: usize = 60;
/// How many characters the sentence under it has at most.
const SENTENCE_MAX: usize = 200;
/// How many posts a collection has: fewer than three would praise one account,
/// and more would not fit on a page.
const POSTS: std::ops::RangeInclusive<usize> = 3..=20;

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::PostRead, routes!(list_collections)))
        .routes(limited(LimitClass::PostRead, routes!(get_collection)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(list_own_collections),
        ))
        .routes(open_to_suspended(limited(
            LimitClass::PostWrite,
            routes!(put_own_collections),
        )))
        .routes(limited(LimitClass::AccountRead, routes!(get_kept_out)))
        .routes(open_to_suspended(limited(
            LimitClass::PostWrite,
            routes!(put_kept_out),
        )))
        .routes(limited(LimitClass::Staff, routes!(list_kept_collections)))
        .routes(limited(
            LimitClass::Staff,
            routes!(put_collection, end_collection),
        ))
        .routes(limited(LimitClass::Staff, routes!(get_candidate)))
}

/// What readers find above the posts of a collection.
#[derive(Debug, Serialize, ToSchema)]
struct CollectionView {
    /// 32 lowercase hex digits.
    id: String,
    title: InBothLanguages,
    /// What the posts have in common.
    sentence: InBothLanguages,
    /// When it ends, in seconds since the Unix epoch.
    ends_at: i64,
}

impl CollectionView {
    fn of(collection: Collection) -> Self {
        Self {
            id: text::hex(&collection.id),
            title: collection.face.title,
            sentence: collection.face.sentence,
            ends_at: collection.face.ends_at,
        }
    }
}

#[derive(Serialize, ToSchema)]
struct RunningCollections {
    /// Those that opened last first, at most 6.
    collections: Vec<CollectionView>,
}

/// A collection with its posts.
#[derive(Serialize, ToSchema)]
struct CollectionAnswer {
    #[serde(flatten)]
    collection: CollectionView,
    /// 3 to 20, in the order of `rule`, all in one answer.
    posts: Vec<PostView>,
    /// The directory answers for every post.
    directory: DirectoryAnswers,
    /// How the posts are sorted.
    rule: Rule,
}

/// What an author says of the collections in Explore.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct KeptOutOfCollections {
    /// Whether no collection may show the post, or any post of the account.
    kept_out: bool,
}

#[derive(Serialize, ToSchema)]
struct OwnCollections {
    /// Whether the account keeps all its posts out of collections.
    kept_out: bool,
    /// The running collections that show a post of the account, those that
    /// opened last first.
    collections: Vec<OwnCollection>,
}

#[derive(Serialize, ToSchema)]
struct OwnCollection {
    #[serde(flatten)]
    collection: CollectionView,
    /// The post of the account in it, 66 lowercase hex digits.
    post_id: String,
}

/// What a curator makes of a collection.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct NewCollection {
    /// The version that the curator read, 0 for a new collection.
    version: i32,
    /// 1 to 60 characters in each language, without a line break.
    title: InBothLanguages,
    /// What the posts have in common, 1 to 200 characters in each language,
    /// without a line break.
    sentence: InBothLanguages,
    /// When it ends, in seconds since the Unix epoch: later than now, at most 30
    /// days after its start.
    ends_at: i64,
    /// 3 to 20 post ids in the order they show, none twice, at most one of each
    /// account.
    posts: Vec<String>,
}

#[derive(Serialize, ToSchema)]
struct CollectionVersion {
    /// The version now, which the next change names.
    version: i32,
}

#[derive(Serialize, ToSchema)]
struct KeptCollections {
    /// The newest first, at most 100.
    collections: Vec<KeptCollection>,
}

/// A collection as curators read it, also one that ended.
#[derive(Serialize, ToSchema)]
struct KeptCollection {
    /// 32 lowercase hex digits.
    id: String,
    version: i32,
    title: InBothLanguages,
    sentence: InBothLanguages,
    /// In seconds since the Unix epoch, as `ends_at`.
    started_at: i64,
    ends_at: i64,
    ended: bool,
    /// The staff member who changed it last, 32 lowercase hex digits.
    changed_by: String,
    posts: Vec<KeptPost>,
}

#[derive(Serialize, ToSchema)]
struct KeptPost {
    /// The post id, 66 lowercase hex digits.
    post_id: String,
    /// Whether readers who are signed in find it there now. Not one that a
    /// moderator removed or marked as an advertisement, of a closed account, or in a
    /// project that is not public.
    shown: bool,
}

/// A post that a curator may choose.
#[derive(Serialize, ToSchema)]
struct Candidate {
    /// What everyone reads who is signed in.
    #[serde(flatten)]
    post: PostAnswer,
    /// Why no collection takes it. Absent for one that a collection takes.
    #[serde(skip_serializing_if = "Option::is_none")]
    unfit: Option<Unfit>,
}

/// What each route can refuse.
#[derive(IntoResponses)]
#[expect(dead_code, reason = "it only describes the answers")]
enum StaffRefusals {
    /// `not_staff`, `not_yet_valid`, `expired`, `replayed`: see
    /// docs/protocol/staff.md.
    #[response(status = 401, content_type = "application/problem+json")]
    NotStaff(Problem),
    /// `missing_permission`: the signer does not hold `curate`.
    #[response(status = 403, content_type = "application/problem+json")]
    Permission(Problem),
}

fn collection_id(path: PathParam) -> Result<[u8; 16], Failure> {
    path.ok()
        .and_then(|id| text::parse_hex(id.as_bytes()))
        .ok_or_else(|| malformed("The id of a collection is 32 lowercase hex digits."))
}

/// The collections in Explore.
///
/// Posts that Whitespace staff chose and put in order, under a title and a
/// sentence. The same for everyone but for posts that their authors show only to
/// people who are signed in: a collection with fewer than 3 posts for its reader
/// is not in the list.
#[utoipa::path(
    get, path = "/collections", tag = "posts",
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "The running collections.", body = RunningCollections),
        (status = 400, description = "`malformed`: the request has a query.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = ws_core::SIGN_IN_REQUIRED,
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_collections(
    State(state): State<AppState>,
    reader: Reader,
    query: RawQuery,
) -> Result<Json<RunningCollections>, Failure> {
    pick(unsigned_query(&query)?.pairs(), [])?;
    let lookups = (directory(&state)?, hub(&state)?, records(&state)?);
    let audience = audience(&state, reader)?;
    let running = collections::running(state.pool(), lookups, &audience).await?;
    Ok(Json(RunningCollections {
        collections: running.into_iter().map(CollectionView::of).collect(),
    }))
}

/// A collection with its posts.
///
/// What `GET /posts/{post_id}` would not serve to its reader is left out, and so
/// is an advertisement.
#[utoipa::path(
    get, path = "/collections/{id}", tag = "posts",
    params(("id" = String, Path, description = "The collection, 32 lowercase hex digits.")),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "The collection.", body = CollectionAnswer),
        (status = 400, description = "`malformed`: the id is not 32 lowercase hex digits, or the request has a query.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = ws_core::SIGN_IN_REQUIRED,
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`collection_not_found`: none has this id, it ended, or it \
            has fewer than 3 posts for its reader.",
            body = Problem, content_type = "application/problem+json"),
        (status = 500, description = "Internal error, as for `GET /posts/{post_id}`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hub_key_unusable` or `busy`, as for `GET /posts/{post_id}`.",
            body = Problem, content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only."))),
    ),
)]
async fn get_collection(
    State(state): State<AppState>,
    reader: Reader,
    path: PathParam,
    query: RawQuery,
) -> Result<Json<CollectionAnswer>, Failure> {
    let id = collection_id(path)?;
    pick(unsigned_query(&query)?.pairs(), [])?;
    let lookups = (directory(&state)?, hub(&state)?, records(&state)?);
    let audience = audience(&state, reader)?;
    for _ in 0..READ_ATTEMPTS {
        let found = collections::open(state.pool(), lookups, &audience, &id).await?;
        let (collection, served) = found.ok_or_else(|| {
            let detail = "No collection with this id runs.";
            Failure::refuse(Code::CollectionNotFound, detail)
        })?;
        if let Some(directory) = directory_answers(&state, &served, None).await? {
            return Ok(Json(CollectionAnswer {
                collection: CollectionView::of(collection),
                posts: post_views(&served),
                directory,
                rule: Rule::ChosenByStaff,
            }));
        }
    }
    Err(Failure::Busy)
}

/// The collections in Explore that show a post of the caller.
///
/// As everyone reads them who is signed in, and whether the caller keeps all
/// their posts out. Editors, admins and owners of an organisation read it for
/// their organisation.
#[utoipa::path(
    get, path = "/collections/mine", tag = "posts",
    params(("organisation" = Option<String>, Query, description = "The id of the organisation that the caller acts for, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The collections.", body = OwnCollections),
        (status = 400, description = "`malformed`: the path, the query or the body does not parse. \
            Or the signature header does not parse.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no editor, admin or owner \
            of an organisation with this id that has a voice key.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_own_collections(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<OwnCollections>, Failure> {
    pick(signed.query_pairs(), [b"organisation"])?;
    no_body(signed.body())?;
    let account = reading_account(&state, &signed, ActingRole::Editor).await?;
    let lookups = (directory(&state)?, hub(&state)?, records(&state)?);
    let audience = audience(&state, Reader::signed_in())?;
    let found = collections::with_post_of(state.pool(), lookups, &audience, &account);
    let (found, kept_out) = found.await?;
    let collections = found.into_iter().map(|(collection, post)| OwnCollection {
        collection: CollectionView::of(collection),
        post_id: post.to_text(),
    });
    Ok(Json(OwnCollections {
        kept_out,
        collections: collections.collect(),
    }))
}

/// What the caller wants, of which a suspended one may only leave.
fn kept_out(signed: &SignedRequest) -> Result<bool, Failure> {
    pick(signed.query_pairs(), [b"organisation"])?;
    let KeptOutOfCollections { kept_out } = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body does not say `kept_out`, true or false."))?;
    if !kept_out {
        signed.caller().refuse_suspended()?;
    }
    Ok(kept_out)
}

/// Keep all posts of the caller out of the collections in Explore, or not.
///
/// Those that are in one leave it at once, and no curator can choose any, later
/// ones included. Admins and owners of an organisation say it for their
/// organisation. Idempotent.
#[utoipa::path(
    put, path = "/collections/mine", tag = "posts",
    params(("organisation" = Option<String>, Query, description = "The id of the organisation that the caller acts for, 32 lowercase hex digits.")),
    request_body = KeptOutOfCollections,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "It is as the body says."),
        (status = 400, description = "`malformed`: the path, the query or the body does not parse. \
            Or the signature header does not parse.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`account_suspended`: a suspended person lets curators choose nothing again, and changes nothing for an organisation.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no admin or owner \
            of an organisation with this id that has a voice key.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn put_own_collections(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    collections::keep_all_out(&state, &signed, kept_out(&signed)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether the author keeps a post out of the collections in Explore.
///
/// For the author, and for editors, admins and owners of an organisation for a
/// post in its voice. It does not say whether they keep all their posts out.
#[utoipa::path(
    get, path = "/{post_id}/collections", tag = "posts",
    params(
        ("post_id" = String, Path, description = "The post id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation that the caller acts for, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Whether they do.", body = KeptOutOfCollections),
        (status = 400, description = "`malformed`: the path, the query or the body does not parse. \
            Or the signature header does not parse.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`post_not_found`: no post of the caller, or of the organisation, has this id. `organisation_not_found`: the caller is no editor, admin or owner \
            of an organisation with this id that has a voice key.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn get_kept_out(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<Json<KeptOutOfCollections>, Failure> {
    let post_id = path_post_id(post_id)?;
    pick(signed.query_pairs(), [b"organisation"])?;
    no_body(signed.body())?;
    let account = reading_account(&state, &signed, ActingRole::Editor).await?;
    let found = collections::keeps_out(state.pool(), &account, &post_id).await?;
    let kept_out = found.ok_or_else(|| {
        let detail = "No post of this account has this id.";
        Failure::refuse(Code::PostNotFound, detail)
    })?;
    Ok(Json(KeptOutOfCollections { kept_out }))
}

/// Keep a post out of the collections in Explore, or not.
///
/// It leaves those it is in at once, and no curator can choose it. Its author
/// says so, and for a post in the voice of an organisation an editor, an admin or
/// an owner. Idempotent.
#[utoipa::path(
    put, path = "/{post_id}/collections", tag = "posts",
    params(
        ("post_id" = String, Path, description = "The post id, 66 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation that the caller acts for, 32 lowercase hex digits."),
    ),
    request_body = KeptOutOfCollections,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "It is as the body says."),
        (status = 400, description = "`malformed`: the path, the query or the body does not parse. \
            Or the signature header does not parse.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`account_suspended`: a suspended person lets curators choose nothing again, and changes nothing for an organisation.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`post_not_found`: no post of the caller, or of the organisation, has this id. `organisation_not_found`: the caller is no editor, admin or owner \
            of an organisation with this id that has a voice key.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn put_kept_out(
    State(state): State<AppState>,
    post_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let post_id = path_post_id(post_id)?;
    collections::keep_out(&state, &signed, &post_id, kept_out(&signed)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The collections the hub keeps, also ended ones. Requires `curate`.
#[utoipa::path(
    get, path = "/staff/collections", tag = "posts",
    security(("whitespace_signature" = [])),
    responses((status = 200, description = "The collections.", body = KeptCollections), StaffRefusals),
)]
async fn list_kept_collections(
    State(state): State<AppState>,
    _: StaffRequest<require::Curate>,
) -> Result<Json<KeptCollections>, Failure> {
    let records = (directory(&state)?, hub(&state)?, records(&state)?);
    let audience = audience(&state, Reader::signed_in())?;
    let (kept, now) = collections::kept(state.pool(), records, &audience).await?;
    let collections = kept.into_iter().map(|(collection, posts)| KeptCollection {
        id: text::hex(&collection.id),
        version: collection.version,
        title: collection.face.title,
        sentence: collection.face.sentence,
        started_at: collection.started_at,
        ends_at: collection.face.ends_at,
        ended: collection.face.ends_at <= now,
        changed_by: text::hex(&collection.changed_by),
        posts: posts
            .into_iter()
            .map(|(post, shown)| KeptPost {
                post_id: post.to_text(),
                shown,
            })
            .collect(),
    });
    Ok(Json(KeptCollections {
        collections: collections.collect(),
    }))
}

/// Open a collection to readers, or change it. Requires `curate`.
///
/// The body is the whole collection. The staff log gets an entry for each thing
/// that changed. A repeat with the same words, end and posts changes nothing. A
/// post that is in it already stays, whatever became of it.
#[utoipa::path(
    put, path = "/staff/collections/{id}", tag = "posts",
    params(("id" = String, Path, description = "32 lowercase hex digits that the client drew at random for a new collection.")),
    request_body = NewCollection,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The collection is as the body says.", body = CollectionVersion),
        (status = 400, description = "`malformed`: also fewer than 3 posts, more than 20, or one twice.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`collection_not_found`: the version is not 0 and no \
            collection has this id. `post_not_found`: everyone finds no post with the id at the \
            place `block` in `posts`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`collection_changed`: the version is not the newest. \
            `collection_ended`. `too_many_collections`: 6 run already.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`invalid_words`: a title or a sentence. `invalid_end`. For \
            the post at the place `block` in `posts`: `post_unfit`, an advertisement, a \
            highlight or one that its author keeps out, and `same_account`, which has another post before it.",
            body = Problem, content_type = "application/problem+json"),
        StaffRefusals,
    ),
)]
async fn put_collection(
    State(state): State<AppState>,
    path: PathParam,
    staff: StaffRequest<require::Curate>,
) -> Result<Json<CollectionVersion>, Failure> {
    let id = collection_id(path)?;
    let input = serde_json::from_slice::<NewCollection>(staff.body())
        .map_err(|_| malformed("The body is not a collection."))?;
    let posts = input.posts.iter().map(|id| text::parse_post_id(id));
    let posts = posts
        .collect::<Option<Vec<_>>>()
        .filter(|posts| POSTS.contains(&posts.len()))
        .filter(|posts| {
            let twice = |(at, post)| posts.iter().take(at).any(|before| before == post);
            !posts.iter().enumerate().any(twice)
        })
        .ok_or_else(|| malformed("posts is 3 to 20 post ids, none twice."))?;
    let words = |words: &InBothLanguages, max| {
        let line = |input: &str| {
            parse_line(input, max).map_err(|_| {
                let rule = "A title has 1 to 60 characters and a sentence 1 to 200, one of them \
                            visible, and no line break.";
                Failure::refuse(Code::InvalidWords, rule)
            })
        };
        let (de, en) = (line(&words.de)?, line(&words.en)?);
        Ok::<_, Failure>(InBothLanguages { de, en })
    };
    let face = Face {
        title: words(&input.title, TITLE_MAX)?,
        sentence: words(&input.sentence, SENTENCE_MAX)?,
        ends_at: input.ends_at,
    };
    let version = input.version;
    let wanted = Wanted {
        version,
        face,
        posts,
    };
    let records = (directory(&state)?, hub(&state)?, records(&state)?);
    let audience = audience(&state, Reader::signed_in())?;
    let version = collections::save(&state, records, &audience, staff.caller(), id, &wanted);
    Ok(Json(CollectionVersion {
        version: version.await?,
    }))
}

/// End a collection now. Requires `curate`.
///
/// No reader finds it any more. Repeating it changes nothing.
#[utoipa::path(
    delete, path = "/staff/collections/{id}", tag = "posts",
    params(("id" = String, Path, description = "The collection, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The collection ended."),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`collection_not_found`.",
            body = Problem, content_type = "application/problem+json"),
        StaffRefusals,
    ),
)]
async fn end_collection(
    State(state): State<AppState>,
    path: PathParam,
    staff: StaffRequest<require::Curate>,
) -> Result<StatusCode, Failure> {
    let id = collection_id(path)?;
    collections::close(&state, directory(&state)?, staff.caller(), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A post as a curator reads it before they choose it. Requires `curate`.
///
/// The answer of `GET /posts/{post_id}` to a reader who is signed in, and why no
/// collection takes the post, if so. It shows staff nothing that everyone does
/// not read.
#[utoipa::path(
    get, path = "/staff/candidates/{post_id}", tag = "posts",
    params(("post_id" = String, Path, description = "The post id, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The post.", body = Candidate),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`post_not_found`: the hub serves everyone no post with this id.",
            body = Problem, content_type = "application/problem+json"),
        (status = 500, description = "Internal error, as for `GET /posts/{post_id}`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`hub_key_unusable` or `busy`, as for `GET /posts/{post_id}`.",
            body = Problem, content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only."))),
        StaffRefusals,
    ),
)]
async fn get_candidate(
    State(state): State<AppState>,
    post_id: PathParam,
    _: StaffRequest<require::Curate>,
) -> Result<Json<Candidate>, Failure> {
    let post_id = path_post_id(post_id)?;
    let audience = audience(&state, Reader::signed_in())?;
    let post = read_post(&state, &audience, &post_id).await?;
    let envelope = text::parse_base64(&post.view.post)
        .ok_or(Failure::Internal("an answer that does not parse"))?;
    let mut unfit = collections::unfit(&envelope, post.view.marked_as_ad, post.view.highlight)?;
    let mut conn = state.pool().acquire().await?;
    let kept_out = collections::kept_out(&mut conn, &[post_id]).await?;
    if !kept_out.is_empty() {
        unfit = unfit.or(Some(Unfit::KeptOut));
    }
    Ok(Json(Candidate { post, unfit }))
}
