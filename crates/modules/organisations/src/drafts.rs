//! The drafts that the members of an organisation share: every member reads
//! them, and an editor, an admin or an owner writes, changes and deletes them.
//!
//! A draft is what a post would show, unsigned. Each save names the version it
//! stands on, so nobody writes over words they did not read. A publication ends
//! the draft through [`ws_core::SharedDrafts`], in its own transaction.
//!
//! Everything that changes a draft for a member holds the organisation's row
//! `FOR UPDATE`, and a publication holds it `FOR SHARE` before it locks the row
//! of the draft. An upload list is locked before both, as a publication does it.

use std::num::{NonZeroU16, NonZeroU32};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgConnection, Postgres, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use ws_core::{
    AppState, DerivationView, HeldOriginal, LookupError, LookupFuture, ManifestRecords,
    ManifestReleased, ManifestUse, ManifestUsers, SharedDraft, SharedDraftStanding, SharedDrafts,
    ShowsImage, SignedAnswers, begin_read_as, begin_write, hex, lock_caller, publish, publish_all,
};
use ws_protocol::post::{
    AspectRatio, AudioBlock, Block, ImageBlock, LanguageTag, Post, TextBlock, VideoBlock,
};
use ws_protocol::{AccountId, ContentId, Manifest, SignedDerivation, SignedManifest, UnixTime};

use crate::error::{Code, Failure, unpublished};
use crate::store::{ROLE_ADMIN, ROLE_EDITOR, id, lock_for_member, not_a_member, require_member};

/// How many drafts an organisation has at most.
const DRAFT_LIMIT: i64 = 50;

/// How many days after its last save a draft ends by itself: as long as the hub
/// keeps a request to work together that led to nothing.
const KEPT_DAYS: i32 = 184;

/// How many characters of its text a draft shows in the list.
const LIST_TEXT: i32 = 300;

/// How many drafts one round of [`forget_old`] ends in a transaction.
const FORGET_BATCH: i64 = 100;

/// A photo of a shared draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DraftPhoto {
    /// The content id of the photo, 66 lowercase hex digits. The upload list of
    /// the draft names it as an original.
    pub original: String,
    /// The code of the frame it is shown in, as in the image block of a post
    /// (section 8.4 of docs/protocol/posts.md).
    pub aspect_ratio: u8,
    /// The description for people who do not see it. Empty without one.
    pub alt_text: String,
}

/// The video or the sound of a shared draft, as its block in a post states it
/// (sections 8.6 and 8.7 of docs/protocol/posts.md). Its files are originals of the
/// upload list, each named by its content id of 66 lowercase hex digits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DraftRecording {
    /// A video.
    Video {
        /// The file.
        original: String,
        /// How wide it is shown, in pixels.
        #[schema(value_type = u16, minimum = 1)]
        width: NonZeroU16,
        /// How high it is shown, in pixels.
        #[schema(value_type = u16, minimum = 1)]
        height: NonZeroU16,
        /// How long it plays.
        #[schema(value_type = u32, minimum = 1)]
        duration_ms: NonZeroU32,
        /// The picture that stands for it until it plays.
        poster: String,
        /// The description for people who do not see it. Empty without one.
        alt_text: String,
    },
    /// A file of sound.
    Sound {
        /// The file.
        original: String,
        /// How long it plays.
        #[schema(value_type = u32, minimum = 1)]
        duration_ms: NonZeroU32,
        /// The title.
        title: String,
        /// The picture beside it, or null.
        cover: Option<String>,
        /// The description of the picture. Empty without one.
        cover_alt_text: String,
    },
}

impl DraftRecording {
    fn original(&self) -> &str {
        match self {
            Self::Video { original, .. } | Self::Sound { original, .. } => original,
        }
    }

    /// Whether nothing of it plays once `file` is off the platform: its own file, or
    /// the poster of a video, which is a frame of it.
    fn needs(&self, file: &str) -> bool {
        match self {
            Self::Video {
                original, poster, ..
            } => file == original || file == poster,
            Self::Sound { original, .. } => file == original,
        }
    }

    /// The block that shows it.
    fn block(&self) -> Result<Block, ws_protocol::Error> {
        Ok(match self {
            Self::Video {
                original,
                width,
                height,
                duration_ms,
                poster,
                alt_text,
            } => Block::Video(VideoBlock::new(
                ContentId::from_text(original)?,
                [*width, *height],
                *duration_ms,
                Some(ContentId::from_text(poster)?),
                alt_text,
            )?),
            Self::Sound {
                original,
                duration_ms,
                title,
                cover,
                cover_alt_text,
            } => {
                let sound = AudioBlock::new(ContentId::from_text(original)?, *duration_ms, title)?;
                Block::Audio(match cover {
                    Some(cover) => {
                        sound.with_cover(ContentId::from_text(cover)?, cover_alt_text)?
                    }
                    None if cover_alt_text.is_empty() => sound,
                    None => return Err(ws_protocol::Error::Malformed),
                })
            }
        })
    }
}

/// What a shared draft holds: what the post would show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DraftContent {
    /// The text, by the rules and the limit of a post. It can be empty in a draft
    /// with photos or a recording.
    pub text: String,
    /// The language of the text, as in a post, or null.
    pub language: Option<String>,
    /// Whether the post would carry the label for paid partnerships.
    pub paid_partnership: bool,
    /// The photos in their order, at most 32 with the text and the recording
    /// counted as one each.
    pub photos: Vec<DraftPhoto>,
    /// The video or the sound, or null. It stands before the photos.
    pub recording: Option<DraftRecording>,
    /// The upload list of the organisation that holds the files of the photos and of
    /// the recording and no other, as its manifest id of 66 lowercase hex digits. Null
    /// without files.
    pub manifest: Option<String>,
}

/// The columns of a [`Draft`] after its id.
type Row = (
    i32,
    String,
    Option<String>,
    bool,
    Json<Vec<DraftPhoto>>,
    Option<Json<DraftRecording>>,
    Option<Vec<u8>>,
    Option<[u8; 16]>,
    OffsetDateTime,
);

/// A shared draft as somebody reads it.
pub(crate) struct Draft {
    pub(crate) id: [u8; 16],
    pub(crate) version: i32,
    pub(crate) content: DraftContent,
    /// Who saved it last. `None` for somebody who is no member any more, and for
    /// a member who hides that from the reader.
    pub(crate) saved_by: Option<[u8; 16]>,
    pub(crate) saved_at: OffsetDateTime,
}

impl Draft {
    fn from_row(id: [u8; 16], row: Row) -> Result<Self, Failure> {
        let (version, text, language, paid_partnership, photos, recording, ..) = row;
        let (.., manifest, saved_by, saved_at) = row;
        let manifest = manifest.map(|id| stored_id(&id)).transpose()?;
        Ok(Self {
            id,
            version,
            content: DraftContent {
                text,
                language,
                paid_partnership,
                photos: photos.0,
                recording: recording.map(|recording| recording.0),
                manifest: manifest.map(|id| id.to_text()),
            },
            saved_by,
            saved_at,
        })
    }

    /// When it ends by itself, in seconds since the Unix epoch.
    pub(crate) fn ends_at(&self) -> i64 {
        ends_at(self.saved_at)
    }
}

/// When a draft that was last saved at `saved_at` ends by itself.
pub(crate) fn ends_at(saved_at: OffsetDateTime) -> i64 {
    let kept = i64::from(KEPT_DAYS).saturating_mul(86_400);
    saved_at.unix_timestamp().saturating_add(kept)
}

fn stored_id(bytes: &[u8]) -> Result<ContentId, Failure> {
    ContentId::from_bytes(bytes)
        .map_err(|_| Failure::Internal("a stored manifest id does not parse"))
}

fn draft_not_found() -> Failure {
    Failure::refuse(
        Code::DraftNotFound,
        "The organisation has no draft with this id: somebody published or deleted it, or it ended.",
    )
}

fn draft_changed() -> Failure {
    Failure::refuse(
        Code::DraftChanged,
        "Somebody saved another version of this draft since the caller read it.",
    )
}

fn invalid(detail: &'static str) -> Failure {
    Failure::refuse(Code::InvalidDraft, detail)
}

/// Refuses content that no post could show: the rules of a publication that need
/// no signature.
fn check(
    content: &DraftContent,
    manifest_id: Option<ContentId>,
    manifest: Option<&Manifest>,
) -> Result<(), Failure> {
    const BROKEN: &str = "The text, the files or their descriptions break the rules of a post.";
    let broken = |_| invalid(BROKEN);
    let mut blocks = Vec::new();
    if !content.text.is_empty() {
        blocks.push(Block::Text(TextBlock::new(&content.text).map_err(broken)?));
    }
    for photo in &content.photos {
        let original = ContentId::from_text(&photo.original).map_err(broken)?;
        let frame = AspectRatio::from_code(photo.aspect_ratio).map_err(broken)?;
        let frame = frame.ok_or_else(|| invalid("A photo has no frame that this hub knows."))?;
        let image = ImageBlock::new(original, frame, &photo.alt_text).map_err(broken)?;
        blocks.push(Block::Image(image));
    }
    if let Some(recording) = &content.recording {
        blocks.push(recording.block().map_err(broken)?);
    }
    let language = content.language.as_deref().map(LanguageTag::parse);
    language.transpose().map_err(broken)?;
    // Whose it is and when changes none of these rules.
    let nobody = AccountId::from_bytes([0; 16]);
    let post = Post::new(nobody, UnixTime::from_secs(0), manifest_id, blocks).map_err(broken)?;
    post.check_publishable(manifest)
        .map_err(|_| invalid(BROKEN))
}

/// The upload list `manifest_id` of `org`, which nobody deletes until the end of
/// the transaction on `conn`. As for a new post, one that is for moderators alone
/// is a deleted one: a draft brings no withheld file back.
async fn lock_files(
    state: &AppState,
    conn: &mut PgConnection,
    org: &[u8; 16],
    manifest_id: &ContentId,
) -> Result<Manifest, Failure> {
    let receipt = records(state)?.lock_manifest(conn, manifest_id).await?;
    let users = state.manifest_users();
    let users = users.ok_or(Failure::Internal("the app has no manifest users"))?;
    let is_withheld = users.manifest_use(conn, manifest_id).await?.is_withheld();
    let receipt = receipt.filter(|receipt| {
        receipt.account.as_bytes() == org && receipt.expires_at.is_none() && !is_withheld
    });
    let envelope = receipt
        .and_then(|receipt| receipt.envelope)
        .ok_or(Failure::refuse(
            Code::DraftPhotosMissing,
            "The hub holds no upload list of the organisation with this id.",
        ))?;
    let stored = SignedManifest::from_bytes(&envelope).and_then(|list| list.read_stored());
    stored.map_err(|_| Failure::Internal("a stored manifest does not parse"))
}

/// Tells the media module that a draft of `org` no longer names `manifest`.
async fn release(
    tx: &mut Transaction<'_, Postgres>,
    org: &[u8],
    manifest: Option<&[u8]>,
) -> Result<(), Failure> {
    let Some(manifest) = manifest else {
        return Ok(());
    };
    publish(tx, &released(org, manifest)?)
        .await
        .map_err(unpublished)?;
    Ok(())
}

fn released(org: &[u8], manifest: &[u8]) -> Result<ManifestReleased, Failure> {
    Ok(ManifestReleased {
        manifest_id: stored_id(manifest)?.to_text(),
        account: hex(org),
    })
}

fn may_write(role: i16) -> Result<(), Failure> {
    if role < ROLE_EDITOR {
        return Err(Failure::refuse(
            Code::Forbidden,
            "Only an editor, an admin or an owner may change the drafts.",
        ));
    }
    Ok(())
}

/// One draft for a member with `role`. Below admin the name of somebody else who
/// hides their membership is left out.
async fn load(
    conn: &mut PgConnection,
    org: &[u8; 16],
    draft: &[u8; 16],
    caller: &AccountId,
    role: i16,
) -> Result<Option<Draft>, Failure> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT d.version, d.text, d.language, d.paid_partnership, d.photos, d.recording,
                d.manifest_id,
                CASE WHEN NOT m.hidden OR $4 OR m.account = $3 THEN d.saved_by END, d.saved_at
         FROM organisations.drafts d
         LEFT JOIN organisations.members m
                ON m.organisation = d.organisation AND m.account = d.saved_by
         WHERE d.organisation = $1 AND d.id = $2",
    )
    .bind(&org[..])
    .bind(&draft[..])
    .bind(id(caller))
    .bind(role >= ROLE_ADMIN)
    .fetch_optional(conn)
    .await?;
    row.map(|row| Draft::from_row(*draft, row)).transpose()
}

fn standing(state: &AppState) -> Result<&dyn ws_core::AccountStanding, Failure> {
    let standing = state.account_standing();
    standing.ok_or(Failure::Internal("the app has no account standing"))
}

fn records(state: &AppState) -> Result<&dyn ManifestRecords, Failure> {
    let records = state.manifest_records();
    records.ok_or(Failure::Internal("the app has no manifest records"))
}

/// Saves `content` as the draft `draft` of `org`, in place of the version
/// `replaces`, or as a new one without it. A repeat whose content stands already
/// changes nothing. Returns the draft as it stands and whether it is new.
pub(crate) async fn save(
    state: &AppState,
    caller: &AccountId,
    org: &[u8; 16],
    draft: &[u8; 16],
    replaces: Option<u32>,
    content: &DraftContent,
) -> Result<(Draft, bool), Failure> {
    let mut tx = begin_write(state.pool()).await?;
    // Before the lock of the upload list, so that a stranger neither waits for
    // one nor learns of it. Again under the lock of the organisation.
    may_write(require_member(&mut tx, org, caller).await?)?;
    let manifest_id = content.manifest.as_deref().map(ContentId::from_text);
    let manifest_id = manifest_id
        .transpose()
        .map_err(|_| invalid("manifest is not 66 lowercase hex digits."))?;
    let manifest = match &manifest_id {
        Some(list) => Some(lock_files(state, &mut tx, org, list).await?),
        None => None,
    };
    check(content, manifest_id, manifest.as_ref())?;
    lock_caller::<Code>(&mut tx, standing(state)?, caller).await?;
    let (_, role) = lock_for_member(&mut tx, org, caller)
        .await?
        .ok_or_else(not_a_member)?;
    may_write(role)?;

    let old = load(&mut tx, org, draft, caller, role).await?;
    let read = replaces.and_then(|version| i32::try_from(version).ok());
    if old.as_ref().is_some_and(|old| Some(old.version) != read) {
        // The new words may stand already, after an answer that was lost.
        let stands = old.filter(|old| old.content == *content);
        return Ok((stands.ok_or_else(draft_changed)?, false));
    }
    let version = match &old {
        Some(old) => old.version.saturating_add(1),
        None if replaces.is_some() => return Err(draft_not_found()),
        None => {
            let held: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM organisations.drafts WHERE organisation = $1",
            )
            .bind(&org[..])
            .fetch_one(&mut *tx)
            .await?;
            if held >= DRAFT_LIMIT {
                return Err(Failure::refuse(
                    Code::DraftLimitReached,
                    "The organisation has 50 drafts, the most it can have. Delete one first.",
                ));
            }
            1
        }
    };
    let list = manifest_id.map(|id| id.to_bytes().to_vec());
    sqlx::query(
        "INSERT INTO organisations.drafts
             (organisation, id, version, text, language, paid_partnership, photos, recording,
              manifest_id, saved_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         ON CONFLICT (organisation, id) DO UPDATE
         SET version = excluded.version, text = excluded.text, language = excluded.language,
             paid_partnership = excluded.paid_partnership, photos = excluded.photos,
             recording = excluded.recording, manifest_id = excluded.manifest_id,
             saved_by = excluded.saved_by, saved_at = now()",
    )
    .bind(&org[..])
    .bind(&draft[..])
    .bind(version)
    .bind(&content.text)
    .bind(&content.language)
    .bind(content.paid_partnership)
    .bind(Json(&content.photos))
    .bind(content.recording.as_ref().map(Json))
    .bind(&list)
    .bind(id(caller))
    .execute(&mut *tx)
    .await?;
    let before = old.as_ref().and_then(|old| old.content.manifest.as_deref());
    if let Some(before) = before.filter(|before| Some(*before) != content.manifest.as_deref()) {
        let released = ManifestReleased {
            manifest_id: before.to_owned(),
            account: hex(org),
        };
        publish(&mut tx, &released).await.map_err(unpublished)?;
    }
    let saved = load(&mut tx, org, draft, caller, role).await?;
    tx.commit().await?;
    Ok((saved.ok_or_else(draft_not_found)?, old.is_none()))
}

/// Deletes the draft unless it has another version than `version`. Succeeds for
/// one that does not exist.
pub(crate) async fn delete(
    state: &AppState,
    caller: &AccountId,
    org: &[u8; 16],
    draft: &[u8; 16],
    version: u32,
) -> Result<(), Failure> {
    let mut tx = begin_write(state.pool()).await?;
    lock_caller::<Code>(&mut tx, standing(state)?, caller).await?;
    let (_, role) = lock_for_member(&mut tx, org, caller)
        .await?
        .ok_or_else(not_a_member)?;
    may_write(role)?;
    let organisation = AccountId::from_bytes(*org);
    let named = SharedDraft {
        organisation: &organisation,
        id: draft,
        version,
    };
    match lock(&mut tx, named).await? {
        SharedDraftStanding::Gone => return Ok(()),
        SharedDraftStanding::Changed => return Err(draft_changed()),
        SharedDraftStanding::Current => end(&mut tx, named).await?,
    }
    tx.commit().await?;
    Ok(())
}

/// How `draft` stands. Holds its row until the end of the transaction.
async fn lock(
    conn: &mut PgConnection,
    draft: SharedDraft<'_>,
) -> Result<SharedDraftStanding, sqlx::Error> {
    let version: Option<i32> = sqlx::query_scalar(
        "SELECT version FROM organisations.drafts
         WHERE organisation = $1 AND id = $2 FOR UPDATE",
    )
    .bind(id(draft.organisation))
    .bind(&draft.id[..])
    .fetch_optional(conn)
    .await?;
    Ok(match version {
        None => SharedDraftStanding::Gone,
        Some(version) if u32::try_from(version) == Ok(draft.version) => {
            SharedDraftStanding::Current
        }
        Some(_) => SharedDraftStanding::Changed,
    })
}

/// Deletes `draft` and lets its files go, unless something else names them.
async fn end(
    tx: &mut Transaction<'static, Postgres>,
    draft: SharedDraft<'_>,
) -> Result<(), Failure> {
    let list: Option<Option<Vec<u8>>> = sqlx::query_scalar(
        "DELETE FROM organisations.drafts WHERE organisation = $1 AND id = $2
         RETURNING manifest_id",
    )
    .bind(id(draft.organisation))
    .bind(&draft.id[..])
    .fetch_optional(&mut **tx)
    .await?;
    release(tx, id(draft.organisation), list.flatten().as_deref()).await
}

/// A draft in the list: its id, version, the beginning of its text, whether it
/// has the label, how many photos, `video` or `sound` if it has one, who saved it
/// last and when.
pub(crate) type Entry = (
    [u8; 16],
    i32,
    String,
    bool,
    i32,
    Option<String>,
    Option<[u8; 16]>,
    OffsetDateTime,
);

/// The drafts of `org` for a member, the newest save first. There are at most
/// [`DRAFT_LIMIT`], so the list has no pages.
pub(crate) async fn list(
    state: &AppState,
    caller: &AccountId,
    org: &[u8; 16],
) -> Result<Vec<Entry>, Failure> {
    let mut tx = begin_read_as::<Code>(state.pool(), standing(state)?, caller).await?;
    let role = require_member(&mut tx, org, caller).await?;
    Ok(sqlx::query_as(
        "SELECT d.id, d.version, left(d.text, $4), d.paid_partnership,
                jsonb_array_length(d.photos), d.recording->>'kind',
                CASE WHEN NOT m.hidden OR $3 OR m.account = $2 THEN d.saved_by END, d.saved_at
         FROM organisations.drafts d
         LEFT JOIN organisations.members m
                ON m.organisation = d.organisation AND m.account = d.saved_by
         WHERE d.organisation = $1
         ORDER BY d.saved_at DESC, d.id",
    )
    .bind(&org[..])
    .bind(id(caller))
    .bind(role >= ROLE_ADMIN)
    .bind(LIST_TEXT)
    .fetch_all(&mut *tx)
    .await?)
}

/// What a viewer verifies the recording of a draft with and plays it from.
pub(crate) struct Playback {
    /// The upload list as the hub accepted it, and when.
    pub(crate) manifest: Vec<u8>,
    pub(crate) received_at: UnixTime,
    pub(crate) derivation: DerivationView,
    pub(crate) directory: SignedAnswers,
}

/// The files of a draft as the hub holds them.
#[derive(Default)]
pub(crate) struct Files {
    pub(crate) originals: Vec<HeldOriginal>,
    /// Of its recording. `None` without one, and for one that the hub does not serve.
    pub(crate) playback: Option<Playback>,
}

/// One draft of `org` for a member, with where its files are.
pub(crate) async fn read(
    state: &AppState,
    caller: &AccountId,
    org: &[u8; 16],
    draft: &[u8; 16],
) -> Result<(Draft, Files), Failure> {
    let mut tx = begin_read_as::<Code>(state.pool(), standing(state)?, caller).await?;
    let role = require_member(&mut tx, org, caller).await?;
    let found = load(&mut tx, org, draft, caller, role).await?;
    tx.commit().await?;
    let found = found.ok_or_else(draft_not_found)?;
    let files = files(state, org, &found).await?;
    Ok((found, files))
}

/// The files of `draft` as the hub holds them.
pub(crate) async fn files(
    state: &AppState,
    org: &[u8; 16],
    draft: &Draft,
) -> Result<Files, Failure> {
    let Some(list) = &draft.content.manifest else {
        return Ok(Files::default());
    };
    let list = ContentId::from_text(list)
        .map_err(|_| Failure::Internal("a stored manifest id does not parse"))?;
    let organisation = AccountId::from_bytes(*org);
    let originals = records(state)?.originals(state, list, organisation).await?;
    let is_off = |recording: &DraftRecording| {
        let mut off = originals.iter().filter(|file| file.delisted);
        off.any(|file| recording.needs(&file.content_id.to_text()))
    };
    let playback = match &draft.content.recording {
        // The hub serves nothing of a list whose signer was revoked before it came.
        Some(recording) if !originals.is_empty() && !is_off(recording) => {
            playback(state, list, recording.original()).await?
        }
        _ => None,
    };
    Ok(Files {
        originals,
        playback,
    })
}

/// What plays the file `original` of `list`.
async fn playback(
    state: &AppState,
    list: ContentId,
    original: &str,
) -> Result<Option<Playback>, Failure> {
    let records = records(state)?;
    let mut conn = state.pool().acquire().await?;
    let receipt = records.manifests(&mut conn, &[list]).await?.pop();
    drop(conn);
    let mut derivations = records.derivations(state, list).await?.into_iter();
    let derivation = derivations.find(|derivation| derivation.source == original);
    let (Some((_, receipt)), Some(derivation)) = (receipt, derivation) else {
        return Ok(None);
    };
    let Some(manifest) = receipt.envelope else {
        return Ok(None);
    };
    let bytes = URL_SAFE_NO_PAD.decode(&derivation.derivation).ok();
    let signed = bytes.and_then(|bytes| SignedDerivation::from_bytes(&bytes).ok());
    let signed = signed.ok_or(Failure::Internal("a stored derivation does not parse"))?;
    let hub = state.hub_directory();
    let hub = hub.ok_or(Failure::Internal("the app has no hub directory"))?;
    let (signer, media) = ([receipt.signer], [signed.signer_key_id()]);
    Ok(Some(Playback {
        manifest,
        received_at: receipt.received_at,
        derivation,
        directory: hub.answers(state, &signer, &media).await?,
    }))
}

/// Ends the drafts that nobody saved for [`KEPT_DAYS`] days, in batches.
pub(crate) async fn forget_old(state: &AppState) -> Result<(), Failure> {
    loop {
        let mut tx = begin_write(state.pool()).await?;
        let gone: Vec<([u8; 16], Option<Vec<u8>>)> = sqlx::query_as(
            "DELETE FROM organisations.drafts d USING (
                 SELECT organisation, id FROM organisations.drafts
                 WHERE saved_at < now() - make_interval(days => $1)
                 ORDER BY saved_at LIMIT $2 FOR UPDATE SKIP LOCKED) old
             WHERE d.organisation = old.organisation AND d.id = old.id
             RETURNING d.organisation, d.manifest_id",
        )
        .bind(KEPT_DAYS)
        .bind(FORGET_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if gone.is_empty() {
            return Ok(());
        }
        let lists = gone
            .iter()
            .filter_map(|(org, list)| Some((org, list.as_ref()?)));
        let lists = lists.map(|(org, list)| released(org, list));
        publish_all(&mut tx, &lists.collect::<Result<Vec<_>, _>>()?)
            .await
            .map_err(unpublished)?;
        tx.commit().await?;
    }
}

/// Every draft of `org` for its export, the oldest save first.
pub(crate) async fn export_of(
    conn: &mut PgConnection,
    org: &[u8; 16],
) -> Result<Vec<Draft>, Failure> {
    let ids: Vec<[u8; 16]> = sqlx::query_scalar(
        "SELECT id FROM organisations.drafts WHERE organisation = $1 ORDER BY saved_at, id",
    )
    .bind(&org[..])
    .fetch_all(&mut *conn)
    .await?;
    let mut drafts = Vec::new();
    for draft in ids {
        // An owner reads every name.
        let found = load(conn, org, &draft, &AccountId::from_bytes(*org), ROLE_ADMIN).await?;
        drafts.extend(found);
    }
    Ok(drafts)
}

/// The drafts that `account` saved last, as organisation, id and time.
pub(crate) async fn export_saved_by(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Vec<([u8; 16], [u8; 16], OffsetDateTime)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT d.organisation, d.id, d.saved_at
         FROM organisations.members m
         JOIN organisations.drafts d ON d.organisation = m.organisation AND d.saved_by = m.account
         WHERE m.account = $1 ORDER BY d.organisation, d.id",
    )
    .bind(id(account))
    .fetch_all(conn)
    .await?)
}

fn lookup(failure: Failure) -> LookupError {
    match failure {
        Failure::Database(err) => LookupError::Database(err),
        _ => LookupError::Internal("a shared draft could not end"),
    }
}

/// The module's [`SharedDrafts`].
#[derive(Debug, Clone, Copy, Default)]
pub struct SharedDraftRecords;

impl SharedDrafts for SharedDraftRecords {
    fn lock_shared<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        draft: SharedDraft<'a>,
    ) -> LookupFuture<'a, SharedDraftStanding> {
        Box::pin(async move { Ok(lock(conn, draft).await?) })
    }

    fn end_shared<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        draft: SharedDraft<'a>,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move { end(tx, draft).await.map_err(lookup) })
    }
}

/// The module's word on top of `P`, the answers of the posts module, to the media
/// module: a shared draft needs its upload list as [`ManifestUse::Drafted`], so not
/// against a decision about anything else that names it. The app wraps the posts
/// module's answers in it.
#[derive(Debug, Clone, Copy, Default)]
pub struct DraftManifests<P>(pub P);

impl<P: ManifestUsers> ManifestUsers for DraftManifests<P> {
    fn manifest_use<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, ManifestUse> {
        Box::pin(async move {
            let named: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM organisations.drafts WHERE manifest_id = $1)",
            )
            .bind(&manifest_id.to_bytes()[..])
            .fetch_one(&mut *conn)
            .await?;
            let others = self.0.manifest_use(conn, manifest_id).await?;
            Ok(if named {
                others.max(ManifestUse::Drafted)
            } else {
                others
            })
        })
    }

    fn content_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        content_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ContentId>> {
        self.0.content_manifest(conn, content_id)
    }

    fn contents<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, Vec<(ShowsImage, AccountId)>> {
        self.0.contents(conn, manifest_id)
    }
}
