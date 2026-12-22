//! The module's records: each story the hub published, until it ends.
//! Every query of the schema `stories` lives here. Another module's
//! records are read only through the [`KeyDirectory`], the
//! [`HubDirectory`], the [`AccountStanding`], the [`FollowGraph`] and
//! the [`ManifestRecords`] of `ws-core`, on the same connection.
//!
//! # Locks
//!
//! A publication takes, in this order: the advisory lock of its story id,
//! the directory module's configuration row shared
//! ([`HubDirectory::check_configuration`]), for an image story the
//! manifest's lock shared ([`ManifestRecords::lock_manifest`]), the
//! shared locks on the story's signing key and the manifest's in
//! ascending key id order ([`KeyDirectory::lock_device_key`]), then
//! the hub clock row ([`KeyDirectory::hub_clock`]), and writes only
//! its own new row after it. A deletion takes the story id lock, then the account's standing
//! shared. The removal of ended stories takes the clock row, then the rows
//! it deletes, and the erasure of an account only the rows it deletes.
//! That is the one order of the posts module's transactions and of the
//! identity module's (story id locks, configuration row, manifest locks,
//! account rows, device key rows, clock row, then this module's rows),
//! and no transaction that holds one of this module's rows waits for the
//! clock row. So no two transactions wait for each other in a cycle.
//!
//! The receipt time and the publication time of a story are one reading
//! of the hub clock, taken while the signing key's shared lock is held. A
//! revocation of the key takes its row exclusively and then reads the same
//! clock. So it was recorded before the reading, at or before it, and the
//! story is refused, or it waits for the commit and its time R lies at or
//! after P, as for posts.
//!
//! # Time
//!
//! A story ends at E, its publication time P plus 86400 seconds. Every
//! read compares E, and the expiry time of an image story's manifest, with
//! a reading of the hub clock and serves only stories before both, so
//! serving never depends on [`remove_ended`] having run.

use std::collections::{HashMap, HashSet};

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, DeviceKeyRecord, FollowGraph, HubDirectory, HubRecordSigner, ImageHints,
    KeyDirectory, ManifestReceipt, ManifestRecords, Standing,
};
use ws_crypto::VerifyingKey;
use ws_protocol::limits::STORY_LIFETIME_SECS;
use ws_protocol::post::{
    AspectRatio, DirectoryAnswers, KeyStatus, Publication, Receipts, SignedPublication,
};
use ws_protocol::story::SignedStory;
use ws_protocol::{AccountId, ContentId, KeyId, ObjectRole, UnixTime, VerifiedManifest};

use crate::error::{Code, Failure};

/// The first key of every advisory lock of this module, "stry" in ASCII.
const STORY_LOCK_CLASS: i32 = 0x7374_7279;

/// How many live stories of an account one answer holds at most, newest
/// first. The rate limit of publications lets an account publish about
/// 4300 stories in 24 hours; an answer of all of them would be megabytes.
pub const MAX_LIVE_STORIES: i64 = 50;

/// How many rows one transaction of [`remove_ended`], [`erase`] or the
/// export touches at most.
pub(crate) const BATCH: i64 = 100;

/// What [`publish`] did.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// The hub published the story now and signed this record.
    Published(Vec<u8>),
    /// The hub had published the story before. This is the record it
    /// signed then.
    Existing(Vec<u8>),
}

/// The manifest of a story the hub may serve.
#[derive(Debug, Clone)]
pub(crate) struct ServedManifest {
    pub(crate) id: ContentId,
    pub(crate) envelope: Vec<u8>,
    pub(crate) signer_key_id: KeyId,
    pub(crate) received_at: UnixTime,
}

/// A story the hub may serve, with the keys a viewer needs directory
/// answers for.
#[derive(Debug, Clone)]
pub(crate) struct Served {
    pub(crate) story_id: ContentId,
    pub(crate) envelope: Vec<u8>,
    pub(crate) record: Vec<u8>,
    pub(crate) account: AccountId,
    pub(crate) published_at: UnixTime,
    pub(crate) signer_key_id: KeyId,
    pub(crate) media_key_id: KeyId,
    /// For an image story: the manifest and its facts.
    pub(crate) manifest: Option<ServedManifest>,
    /// The display hints of the manifest's originals. Empty for a text story.
    pub(crate) hints: Vec<(ContentId, ImageHints)>,
    /// The objects the hub delisted. Empty for a text story.
    pub(crate) delisted: Vec<ContentId>,
}

fn time_to_db(at: UnixTime) -> Result<i64, Failure> {
    i64::try_from(at.as_secs()).map_err(|_| Failure::Internal("a time beyond the database"))
}

fn time_from_db(secs: i64) -> Result<UnixTime, Failure> {
    u64::try_from(secs)
        .map(UnixTime::from_secs)
        .map_err(|_| Failure::Internal("a negative time in the database"))
}

/// The latest publication time of a story that has ended at `now`: a story
/// published at P ends at P plus [`STORY_LIFETIME_SECS`], and the hub
/// serves it only while `now` is before that.
fn ended_by(now: UnixTime) -> Result<i64, Failure> {
    time_to_db(UnixTime::from_secs(
        now.as_secs().saturating_sub(STORY_LIFETIME_SECS),
    ))
}

async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

async fn lock_story(conn: &mut PgConnection, story_id: &ContentId) -> Result<(), Failure> {
    // Four bytes of the digest. Two story ids that share them wait for
    // each other, which is safe.
    let [_, a, b, c, d, ..] = story_id.to_bytes();
    let key = i32::from_be_bytes([a, b, c, d]);
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(STORY_LOCK_CLASS)
        .bind(key)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The manifest that an image story names, looked up through
/// [`ManifestRecords`], or `None` for a text story.
#[derive(Debug)]
pub(crate) enum StoryMedia {
    /// A text story: no manifest.
    None,
    /// An image story whose manifest the hub does not hold: it never
    /// accepted it, or its account deleted it. Verification answers
    /// `manifest_mismatch` after checking the signature.
    Missing(ContentId),
    /// An image story with a published manifest.
    Image {
        receipt: Box<ManifestReceipt>,
        envelope: Vec<u8>,
        manifest_id: ContentId,
        standing: Option<DeviceKeyRecord>,
    },
}

/// What [`check`] found when the story verifies.
struct Checked {
    manifest: Option<VerifiedManifest>,
    image: Option<ws_protocol::post::ImageBlock>,
}

/// Steps 1, 2 and 3 of section 10 of the stories protocol, with the
/// request's `account`, the hub's record `standing` of the signing key,
/// the receipt and publication time `published_at` and the hub clock
/// `now`. For an image story, `media` carries the manifest receipt and
/// its signing key's standing.
fn check(
    signed: &SignedStory,
    standing: Option<&DeviceKeyRecord>,
    media: &StoryMedia,
    account: AccountId,
    published_at: UnixTime,
    now: UnixTime,
) -> Result<Checked, Failure> {
    let key = standing
        .map(|record| VerifyingKey::from_bytes(&record.key))
        .transpose()
        .map_err(|_| Failure::Internal("a recorded device key does not parse"))?;
    let manifest_key = match media {
        StoryMedia::Image {
            standing: Some(record),
            ..
        } => Some(
            VerifyingKey::from_bytes(&record.key)
                .map_err(|_| Failure::Internal("a recorded device key does not parse"))?,
        ),
        _ => None,
    };
    let mut directory = DirectoryAnswers::from_hub_records();
    if let (Some(record), Some(key)) = (standing, &key) {
        let status = record
            .revoked_at
            .map_or(KeyStatus::Active, KeyStatus::RevokedAt);
        directory = directory.with_device_key(key, record.account, status);
    }
    if let (
        StoryMedia::Image {
            standing: Some(record),
            ..
        },
        Some(manifest_key),
    ) = (media, &manifest_key)
    {
        let status = record
            .revoked_at
            .map_or(KeyStatus::Active, KeyStatus::RevokedAt);
        directory = directory.with_device_key(manifest_key, record.account, status);
    }
    let (manifest_envelope, receipts) = match media {
        StoryMedia::None => (None, Receipts::new(published_at, None)),
        StoryMedia::Missing(id) => (None, Receipts::new(published_at, Some((*id, published_at)))),
        StoryMedia::Image {
            receipt,
            envelope,
            manifest_id,
            ..
        } => (
            Some(envelope.as_slice()),
            Receipts::new(published_at, Some((*manifest_id, receipt.received_at))),
        ),
    };
    let (story, manifest) = signed
        .verify_for_publication(
            &directory,
            account,
            receipts,
            published_at,
            manifest_envelope,
            now,
        )
        .map_err(Failure::protocol)?;
    // Step 2: the manifest's freshness at P.
    if let Some(ref m) = manifest {
        m.contents().check_publishable(published_at).map_err(|_| {
            Failure::refuse(Code::Expired, "The manifest is too old for this story.")
        })?;
    }
    // Step 3: the story's publish rule.
    story
        .contents()
        .check_publishable()
        .map_err(Failure::publish)?;
    let image = match story.contents().content() {
        ws_protocol::story::StoryContent::Image { image, .. } => Some(image.clone()),
        ws_protocol::story::StoryContent::Text(_) => None,
    };
    Ok(Checked { manifest, image })
}

/// Section 10, step 4: the original's pixel size matches 9:16, and the
/// manifest lists no other original. A delisted original has no hints
/// and is refused with `media_not_scanned`.
fn check_image(
    image: &ws_protocol::post::ImageBlock,
    manifest: &VerifiedManifest,
    hints: &[(ContentId, ImageHints)],
) -> Result<(), Failure> {
    let size = hints
        .iter()
        .find(|(id, _)| *id == image.original())
        .map(|(_, h)| h)
        .ok_or(Failure::refuse(
            Code::MediaNotScanned,
            "The hub holds no pixel size for this image. Register its manifest again; \
             if the hub still holds none, upload the image again in a new manifest.",
        ))?;
    if !AspectRatio::Portrait9x16.matches(size.width, size.height) {
        return Err(Failure::refuse(
            Code::AspectMismatch,
            "The image's pixel size does not match 9:16.",
        ));
    }
    let originals: Vec<ContentId> = manifest
        .contents()
        .objects()
        .iter()
        .filter(|entry| entry.role() == ObjectRole::Original)
        .map(|entry| entry.id())
        .collect();
    if originals.len() != 1 || originals.first() != Some(&image.original()) {
        return Err(Failure::refuse(
            Code::UnusedMedia,
            "The manifest lists an original the story does not show.",
        ));
    }
    Ok(())
}

/// The key ids whose standing a publication of a story signed by `signer`
/// depends on, given the receipt of the manifest it names, in ascending
/// order, each once: the order in which the store locks them.
fn signers(signer: KeyId, receipt: Option<&ManifestReceipt>) -> Vec<KeyId> {
    let mut keys = vec![signer];
    keys.extend(receipt.filter(|r| !r.is_deleted()).map(|r| r.signer));
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// Publishes a story for `account`, the account of the signed request,
/// or returns the record of an earlier publication of the same story id
/// while the story is live. Section 10 of the stories protocol: the
/// checks with the hub clock as now and P, the receipt and publication
/// time, the same reading; then the record, signed with the hub media
/// key, stored with the story in the same transaction.
///
/// For an image story the manifest must already be published through the
/// media module's publish gate. The hub looks it up through
/// `manifest_records` and checks that it belongs to the caller, has an
/// expiry time, and is fresh enough.
///
/// A retry does not recheck the manifest: it checks the signer's
/// standing at the stored P, the account and the signature, and answers
/// from the row. A deleted story id is refused with `story_deleted`, a
/// live one answered with its record, an ended one with `expired`. Every
/// refusal commits the transaction so the hub clock reading is stored.
pub(crate) async fn publish(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    media_key: &dyn HubRecordSigner,
    manifest_records: &dyn ManifestRecords,
    account: AccountId,
    signed: &SignedStory,
) -> Result<Outcome, Failure> {
    let story_id = signed.content_id();
    let manifest_id = signed.unverified_manifest().ok().flatten();
    let mut tx = begin(pool).await?;
    lock_story(&mut tx, &story_id).await?;
    hub.check_configuration(&mut tx).await?;

    // Read the earlier row before the manifest so a retry skips it.
    let earlier: Option<(bool, i64, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT deleted, published_at, record FROM stories.stories WHERE story_id = $1",
    )
    .bind(&story_id.to_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;

    if let Some((deleted, stored_at, record)) = earlier {
        // A retry: check the signer's standing at the stored P, the
        // account and the signature, and answer from the row. The
        // manifest is not rechecked.
        let published_at = time_from_db(stored_at)?;
        let signer = signed.signer_key_id();
        let standing = directory
            .lock_device_key(&mut tx, &signer)
            .await?
            .filter(|_| {
                hub.certified_hub_keys(std::slice::from_ref(&signer))
                    .is_empty()
            });
        let now = directory.hub_clock(&mut tx).await?;
        // For an image story the manifest is Missing: verify_for_publication
        // checks the signature before returning manifest_mismatch, which the
        // retry path treats as success.
        let media = match manifest_id {
            Some(id) => StoryMedia::Missing(id),
            None => StoryMedia::None,
        };
        let outcome = match check(
            signed,
            standing.as_ref(),
            &media,
            account,
            published_at,
            now,
        ) {
            Err(Failure::Refused {
                code: Code::ManifestMismatch,
                ..
            })
            | Ok(_) => {
                if deleted {
                    Err(Failure::refuse(
                        Code::StoryDeleted,
                        "This story was deleted, and its id is never published again.",
                    ))
                } else {
                    existing(hub, record, published_at, now).map(Outcome::Existing)
                }
            }
            Err(failure) => Err(failure),
        };
        tx.commit().await?;
        return outcome;
    }

    // New publication: lock and read the manifest, then all checks.
    let receipt = match manifest_id {
        None => None,
        Some(id) => manifest_records.lock_manifest(&mut tx, &id).await?,
    };
    let media = match (manifest_id, &receipt) {
        (None, _) => StoryMedia::None,
        (Some(id), None) => StoryMedia::Missing(id),
        (Some(id), Some(receipt)) if receipt.is_deleted() || receipt.envelope.is_none() => {
            StoryMedia::Missing(id)
        }
        (Some(manifest_id), Some(receipt)) => {
            let envelope = receipt
                .envelope
                .clone()
                .ok_or(Failure::Internal("a live manifest without an envelope"))?;
            StoryMedia::Image {
                receipt: Box::new(receipt.clone()),
                envelope,
                manifest_id,
                standing: None,
            }
        }
    };

    // Lock signing keys in ascending order, as an account deletion
    // takes them exclusively in the same order.
    let signer = signed.signer_key_id();
    let key_ids = signers(signer, receipt.as_ref());
    let mut standings = Vec::new();
    for key in &key_ids {
        let standing = directory
            .lock_device_key(&mut tx, key)
            .await?
            .filter(|_| hub.certified_hub_keys(std::slice::from_ref(key)).is_empty());
        standings.push((*key, standing));
    }
    let standing_of = |key: &KeyId| {
        standings
            .iter()
            .find(|(id, _)| id == key)
            .and_then(|(_, s)| s.clone())
    };
    let standing = standing_of(&signer);
    let media = match media {
        StoryMedia::Image {
            receipt,
            envelope,
            manifest_id,
            ..
        } => StoryMedia::Image {
            standing: standing_of(&receipt.signer),
            receipt,
            envelope,
            manifest_id,
        },
        other => other,
    };

    let now = directory.hub_clock(&mut tx).await?;

    // All checks run inside the outcome so the commit that stores the
    // hub clock reading always runs.
    let outcome = match check(signed, standing.as_ref(), &media, account, now, now) {
        Err(failure) => Err(failure),
        Ok(checked) => {
            // Step 4: the frame, the aspect ratio and unused media.
            let image_ok = if let (Some(verified_manifest), Some(image)) =
                (&checked.manifest, &checked.image)
            {
                let mid =
                    manifest_id.ok_or(Failure::Internal("image story without manifest id"))?;
                let object_hints = manifest_records
                    .image_hints(&mut tx, std::slice::from_ref(&mid))
                    .await?;
                let hints: Vec<(ContentId, ImageHints)> = object_hints
                    .into_iter()
                    .map(|oh| (oh.content_id, oh.hints))
                    .collect();
                check_image(image, verified_manifest, &hints)
            } else {
                Ok(())
            };
            match image_ok {
                Err(failure) => Err(failure),
                Ok(()) => {
                    let manifest_receipt = match &media {
                        StoryMedia::Image {
                            manifest_id,
                            receipt,
                            ..
                        } => Some((*manifest_id, receipt.received_at)),
                        StoryMedia::None | StoryMedia::Missing(_) => None,
                    };
                    match sign(media_key, story_id, account, manifest_receipt, now) {
                        Err(failure) => Err(failure),
                        Ok(record) => {
                            let manifest_id_bytes: Option<Vec<u8>> =
                                manifest_id.map(|id| id.to_bytes().to_vec());
                            sqlx::query(
                                "INSERT INTO stories.stories
                                     (story_id, account, published_at, envelope, signer_key_id, record, manifest_id)
                                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
                            )
                            .bind(&story_id.to_bytes()[..])
                            .bind(&account.as_bytes()[..])
                            .bind(time_to_db(now)?)
                            .bind(signed.as_bytes())
                            .bind(&signer.as_bytes()[..])
                            .bind(&record)
                            .bind(manifest_id_bytes.as_deref())
                            .execute(&mut *tx)
                            .await?;
                            Ok(Outcome::Published(record))
                        }
                    }
                }
            }
        }
    };
    tx.commit().await?;
    outcome
}

/// The stored record of a story published at `published_at`, for a retry
/// at `now`: refused with `expired` once the story has ended, and with
/// `hub_key_unusable` while a verifier cannot use the media key that
/// signed it.
fn existing(
    hub: &dyn HubDirectory,
    record: Option<Vec<u8>>,
    published_at: UnixTime,
    now: UnixTime,
) -> Result<Vec<u8>, Failure> {
    let record = record.ok_or(Failure::Internal("a published story without a record"))?;
    if now.as_secs() >= published_at.as_secs().saturating_add(STORY_LIFETIME_SECS) {
        return Err(Failure::refuse(Code::Expired, "This story has ended."));
    }
    hub.check_hub_keys(&[media_key_of(&record)?], now)?;
    Ok(record)
}

/// The publication record of the story `story_id` of `account`, received
/// and published at `now`, signed with `media_key`, which must be able to
/// sign at `now`. For an image story, the record names the manifest and
/// its receipt time.
fn sign(
    media_key: &dyn HubRecordSigner,
    story_id: ContentId,
    account: AccountId,
    manifest: Option<(ContentId, UnixTime)>,
    now: UnixTime,
) -> Result<Vec<u8>, Failure> {
    media_key
        .check_signing(now)
        .map_err(Failure::HubKeyUnusable)?;
    Publication::new(story_id, account, Receipts::new(now, manifest), now)
        .and_then(|record| media_key.sign_publication(&record))
        .map(|signed| signed.as_bytes().to_vec())
        .map_err(|_| Failure::Internal("signing a publication record failed"))
}

fn media_key_of(record: &[u8]) -> Result<KeyId, Failure> {
    SignedPublication::from_bytes(record)
        .map(|signed| signed.signer_key_id())
        .map_err(|_| Failure::Internal("a stored publication record does not parse"))
}

fn account_deleted() -> Failure {
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
}

/// Deletes the story `story_id` of `account` (section 5 of the stories
/// protocol, as posts section 5.3). Deleting a deleted story succeeds.
///
/// # Errors
///
/// `story_not_found` if the hub holds no story of the account with this
/// id, which includes another account's story, and `account_deleted` if
/// the hub deleted the account.
pub(crate) async fn delete(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: AccountId,
    story_id: &ContentId,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    lock_story(&mut tx, story_id).await?;
    let standings = standing.lock_standing(&mut tx, &[account]).await?;
    if standings.contains(&Standing::Deleted) {
        return Err(account_deleted());
    }
    let owner: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT account FROM stories.stories WHERE story_id = $1")
            .bind(&story_id.to_bytes()[..])
            .fetch_optional(&mut *tx)
            .await?;
    if owner.as_deref() != Some(&account.as_bytes()[..]) {
        return Err(Failure::refuse(
            Code::StoryNotFound,
            "No story of this account has this id.",
        ));
    }
    sqlx::query(
        "UPDATE stories.stories
         SET deleted = true, envelope = NULL, signer_key_id = NULL, record = NULL, manifest_id = NULL
         WHERE story_id = $1",
    )
    .bind(&story_id.to_bytes()[..])
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// What decides whether the hub serves a story: its id, its account, P,
/// its signer's key id, the manifest it names and, after [`servable`],
/// the manifest's envelope, signer and receipt time.
#[derive(Debug, Clone)]
pub(crate) struct Live {
    pub(crate) story_id: ContentId,
    pub(crate) account: AccountId,
    pub(crate) published_at: UnixTime,
    pub(crate) signer_key_id: KeyId,
    pub(crate) manifest_id: Option<ContentId>,
    /// Set by [`servable`]: (manifest id, envelope, signer, received at).
    pub(crate) manifest_receipt: Option<(ContentId, Vec<u8>, KeyId, UnixTime)>,
}

/// Opens a read of one snapshot that writes nothing.
async fn begin_snapshot(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// A row as [`unended`] selects it: the story id, the account, P, the
/// signer's key id and the manifest id.
type LiveRow = (Vec<u8>, Vec<u8>, i64, Vec<u8>, Option<Vec<u8>>);

/// The stories of `accounts` that are not deleted and not ended at `now`,
/// at most `per_account` of each account, newest first: by P, and in one
/// second by story id, highest first. One read of `stories_by_account`
/// per account, which stops after `per_account` rows.
async fn unended(
    conn: &mut PgConnection,
    accounts: &[AccountId],
    now: UnixTime,
    per_account: i64,
) -> Result<Vec<Live>, Failure> {
    let accounts: Vec<&[u8]> = accounts.iter().map(|a| &a.as_bytes()[..]).collect();
    let rows: Vec<LiveRow> = sqlx::query_as(
        "SELECT s.story_id, s.account, s.published_at, s.signer_key_id, s.manifest_id
         FROM unnest($1::bytea[]) AS f(account)
         CROSS JOIN LATERAL (
             SELECT story_id, account, published_at, signer_key_id, manifest_id
             FROM stories.stories
             WHERE account = f.account AND NOT deleted AND published_at > $2
             ORDER BY published_at DESC, story_id DESC
             LIMIT $3) AS s
         ORDER BY s.published_at DESC, s.story_id DESC",
    )
    .bind(&accounts)
    .bind(ended_by(now)?)
    .bind(per_account)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|(story_id, account, published_at, signer, manifest_id)| {
            Ok(Live {
                story_id: ContentId::from_bytes(&story_id)
                    .map_err(|_| Failure::Internal("a story id that does not parse"))?,
                account: <[u8; 16]>::try_from(account.as_slice())
                    .map(AccountId::from_bytes)
                    .map_err(|_| Failure::Internal("an account id of the wrong length"))?,
                published_at: time_from_db(published_at)?,
                signer_key_id: <[u8; 32]>::try_from(signer.as_slice())
                    .map(KeyId::from_bytes)
                    .map_err(|_| Failure::Internal("a key id of the wrong length"))?,
                manifest_id: manifest_id
                    .map(|b| ContentId::from_bytes(&b))
                    .transpose()
                    .map_err(|_| Failure::Internal("a manifest id that does not parse"))?,
                manifest_receipt: None,
            })
        })
        .collect()
}

/// The stories of `stories` the hub may serve by [`may_serve`]: their
/// signing key acts for their account, has no revocation recorded at or
/// before P, and no hub key certificate names it. For an image story,
/// the same holds for the manifest's signing key at its receipt time,
/// and the hub still holds the manifest's envelope. The deletion of an
/// account removes its keys in its transaction, so from its commit no
/// story of the account passes, also before the erasure has run. An
/// image story passes only while its manifest is live at `now`: the hub
/// serves no manifest from the expiry time its creator signed (section
/// 17.2 of `docs/protocol/storage.md`), which can come before the story's
/// end.
async fn servable(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    manifest_records: &dyn ManifestRecords,
    stories: Vec<Live>,
    now: UnixTime,
) -> Result<Vec<Live>, Failure> {
    // Collect manifest ids for the stories that have them.
    let mut manifest_ids: Vec<ContentId> = stories.iter().filter_map(|s| s.manifest_id).collect();
    manifest_ids.sort_unstable();
    manifest_ids.dedup();
    let receipts: Vec<(ContentId, ManifestReceipt)> = if manifest_ids.is_empty() {
        Vec::new()
    } else {
        manifest_records.manifests(conn, &manifest_ids).await?
    };
    let receipt_of = |id: &ContentId| receipts.iter().find(|(mid, _)| mid == id).map(|(_, r)| r);
    let mut all_signers: Vec<KeyId> = stories.iter().map(|s| s.signer_key_id).collect();
    all_signers.extend(receipts.iter().map(|(_, r)| r.signer));
    all_signers.sort_unstable();
    all_signers.dedup();
    let standings = directory.device_keys(conn, &all_signers).await?;
    let hub_keys = hub.certified_hub_keys(&all_signers);
    let standing = |id: &KeyId| {
        standings
            .iter()
            .find(|(key, _)| key == id && !hub_keys.contains(id))
            .map(|(_, record)| record)
    };
    let mut kept = Vec::with_capacity(stories.len());
    for mut story in stories {
        if !may_serve(
            standing(&story.signer_key_id).map(|r| (&r.account, r.revoked_at)),
            &story.account,
            story.published_at,
        ) {
            continue;
        }
        if let Some(mid) = story.manifest_id {
            let Some(receipt) = receipt_of(&mid) else {
                continue;
            };
            let Some(ref envelope) = receipt.envelope else {
                continue;
            };
            let live = standing(&receipt.signer).is_some_and(|key| {
                key.account == receipt.account && receipt.is_live(key.revoked_at, now)
            });
            if !live {
                continue;
            }
            story.manifest_receipt =
                Some((mid, envelope.clone(), receipt.signer, receipt.received_at));
        }
        kept.push(story);
    }
    Ok(kept)
}

/// A body row: the story id, envelope and record.
type BodyRow = (Vec<u8>, Vec<u8>, Vec<u8>);

/// The live stories of `account`, newest first, at most
/// [`MAX_LIVE_STORIES`]: of the newest stories that are not deleted and
/// not ended by the hub clock, those [`servable`] keeps. One snapshot.
/// For an image story, the answer includes the manifest envelope, the
/// display hints of its original and its delisted objects, read through
/// `manifest_records`.
pub(crate) async fn live(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    manifest_records: &dyn ManifestRecords,
    account: AccountId,
) -> Result<Vec<Served>, Failure> {
    let mut tx = begin_snapshot(pool).await?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    let stories = unended(&mut tx, &[account], now, MAX_LIVE_STORIES).await?;
    let stories = servable(&mut tx, directory, hub, manifest_records, stories, now).await?;
    let ids: Vec<Vec<u8>> = stories
        .iter()
        .map(|s| s.story_id.to_bytes().to_vec())
        .collect();
    let bodies: Vec<BodyRow> = sqlx::query_as(
        "SELECT story_id, envelope, record
         FROM stories.stories WHERE story_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;

    // Collect manifest ids from servable's receipts for the media lookup.
    let mut manifest_ids: Vec<ContentId> = stories
        .iter()
        .filter_map(|s| s.manifest_receipt.as_ref().map(|(id, _, _, _)| *id))
        .collect();
    manifest_ids.sort_unstable();
    manifest_ids.dedup();

    let (hints, delisted) = if manifest_ids.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        let all_hints = manifest_records.image_hints(&mut tx, &manifest_ids).await?;
        let all_delisted = manifest_records.delisted(&mut tx, &manifest_ids).await?;
        (all_hints, all_delisted)
    };

    tx.commit().await?;

    type BodyMap = HashMap<Vec<u8>, (Vec<u8>, Vec<u8>)>;
    let mut body_map: BodyMap = bodies
        .into_iter()
        .map(|(id, envelope, record)| (id, (envelope, record)))
        .collect();

    stories
        .into_iter()
        .map(|story| {
            let (envelope, record) = body_map
                .remove(&story.story_id.to_bytes()[..])
                .ok_or(Failure::Internal("a live story without its envelope"))?;
            let served_manifest = story.manifest_receipt.map(
                |(id, manifest_envelope, signer_key_id, received_at)| ServedManifest {
                    id,
                    envelope: manifest_envelope,
                    signer_key_id,
                    received_at,
                },
            );
            let manifest_id = served_manifest.as_ref().map(|m| m.id);
            let story_hints: Vec<(ContentId, ImageHints)> = manifest_id
                .map(|mid| {
                    hints
                        .iter()
                        .filter(|oh| oh.manifest_id == mid)
                        .map(|oh| (oh.content_id, oh.hints.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let story_delisted: Vec<ContentId> = manifest_id
                .map(|mid| {
                    delisted
                        .iter()
                        .filter(|(m, _)| *m == mid)
                        .map(|(_, o)| *o)
                        .collect()
                })
                .unwrap_or_default();
            Ok(Served {
                story_id: story.story_id,
                media_key_id: media_key_of(&record)?,
                envelope,
                record,
                account: story.account,
                published_at: story.published_at,
                signer_key_id: story.signer_key_id,
                manifest: served_manifest,
                hints: story_hints,
                delisted: story_delisted,
            })
        })
        .collect()
}

/// How many accounts one answer of `GET /stories/following` holds at
/// most. With 3000 followed accounts, more would need one in six of them
/// to have posted a story in the last 24 hours, and the row is scrolled by
/// hand.
pub const MAX_FOLLOWED_WITH_STORIES: usize = 500;

/// The newest live story of each account `reader` follows that has one,
/// newest first by P and in one second by story id, highest first, at
/// most [`MAX_FOLLOWED_WITH_STORIES`]. An account is in it exactly when
/// [`live`] would serve it a story in the same snapshot, and its story is
/// the first that [`live`] would serve. One snapshot, which writes
/// nothing.
///
/// # Errors
///
/// `account_deleted` if the hub deleted `reader`.
pub(crate) async fn following(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    manifest_records: &dyn ManifestRecords,
    graph: &dyn FollowGraph,
    standing: &dyn AccountStanding,
    reader: &AccountId,
) -> Result<Vec<Live>, Failure> {
    let mut tx = begin_snapshot(pool).await?;
    // The snapshot starts with this read, so it sees a deletion that
    // committed after the request's signature was checked.
    if !standing
        .deleted(&mut tx, std::slice::from_ref(reader))
        .await?
        .is_empty()
    {
        return Err(account_deleted());
    }
    let follows = graph.following(&mut tx, reader).await?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    let newest = unended(&mut tx, &follows, now, 1).await?;
    let mut found: Vec<Live> = Vec::new();
    // Accounts whose newest story is withheld. One may have an older story
    // that [`live`] serves: read those accounts as it reads them.
    let mut withheld: Vec<AccountId> = Vec::new();
    // `newest` has the order of the answer, so once the answer is full no
    // later account can enter it, and its keys and manifest stay unread.
    for batch in newest.chunks(MAX_FOLLOWED_WITH_STORIES) {
        if found.len() >= MAX_FOLLOWED_WITH_STORIES {
            break;
        }
        let kept = servable(
            &mut tx,
            directory,
            hub,
            manifest_records,
            batch.to_vec(),
            now,
        )
        .await?;
        let shown: HashSet<AccountId> = kept.iter().map(|s| s.account).collect();
        withheld.extend(
            batch
                .iter()
                .map(|s| s.account)
                .filter(|a| !shown.contains(a)),
        );
        found.extend(kept);
    }
    if !withheld.is_empty() {
        let older = unended(&mut tx, &withheld, now, MAX_LIVE_STORIES).await?;
        let mut shown = HashSet::new();
        let kept = servable(&mut tx, directory, hub, manifest_records, older, now).await?;
        found.extend(kept.into_iter().filter(|s| shown.insert(s.account)));
    }
    tx.commit().await?;
    found.sort_by(|a, b| {
        (b.published_at, b.story_id.to_bytes()).cmp(&(a.published_at, a.story_id.to_bytes()))
    });
    found.truncate(MAX_FOLLOWED_WITH_STORIES);
    Ok(found)
}

/// Whether the hub may serve a story of `account` published at
/// `published_at`, given the account and revocation time of its signing
/// key: the key acts for the story's account and no revocation is
/// recorded at or before its receipt time, which is P.
pub(crate) fn may_serve(
    key: Option<(&AccountId, Option<UnixTime>)>,
    account: &AccountId,
    published_at: UnixTime,
) -> bool {
    key.is_some_and(|(key_account, revoked_at)| {
        key_account == account && revoked_at.is_none_or(|r| r > published_at)
    })
}

/// Whether a live story that is not deleted and not ended by `ended_at`
/// names `manifest_id`. Locks nothing, see [`ws_core::ManifestUsers`]
/// for why that suffices.
pub(crate) async fn names_manifest(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
    ended_at: i64,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM stories.stories \
         WHERE manifest_id = $1 AND NOT deleted AND published_at > $2)",
    )
    .bind(&manifest_id.to_bytes()[..])
    .bind(ended_at)
    .fetch_one(&mut *conn)
    .await
}

/// Removes every row of a story that has ended by the hub clock, deleted
/// or not, in transactions of at most [`BATCH`] rows. Returns how many it
/// removed. Each transaction only deletes, so two workers can run it at
/// once and a crash loses nothing.
pub(crate) async fn remove_ended(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
) -> Result<u64, Failure> {
    let mut removed = 0u64;
    loop {
        let mut tx = begin(pool).await?;
        let now = directory.hub_clock(&mut tx).await?;
        let count = sqlx::query(
            "DELETE FROM stories.stories WHERE story_id IN (
                 SELECT story_id FROM stories.stories WHERE published_at <= $1
                 ORDER BY published_at LIMIT $2)",
        )
        .bind(ended_by(now)?)
        .bind(BATCH)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        removed = removed.saturating_add(count);
        if count < BATCH.unsigned_abs() {
            return Ok(removed);
        }
    }
}

/// Removes every row of `account`, which the hub deleted, in transactions
/// of at most [`BATCH`] rows. Idempotent.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    loop {
        let mut tx = begin(pool).await?;
        let count = sqlx::query(
            "DELETE FROM stories.stories WHERE story_id IN (
                 SELECT story_id FROM stories.stories WHERE account = $1 LIMIT $2)",
        )
        .bind(&account.as_bytes()[..])
        .bind(BATCH)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        if count < BATCH.unsigned_abs() {
            return Ok(());
        }
    }
}

/// One row of the account for the export: the story id, P, and for a
/// story that is not deleted its envelope and record.
pub(crate) type ExportRow = (Vec<u8>, i64, Option<Vec<u8>>, Option<Vec<u8>>);

/// The rows of `account` after `after`, a publication time and a story id,
/// oldest first, at most [`BATCH`].
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: (i64, Vec<u8>),
) -> Result<Vec<ExportRow>, Failure> {
    Ok(sqlx::query_as(
        "SELECT story_id, published_at, envelope, record FROM stories.stories
         WHERE account = $1 AND (published_at, story_id) > ($2, $3)
         ORDER BY published_at, story_id LIMIT $4",
    )
    .bind(&account.as_bytes()[..])
    .bind(after.0)
    .bind(after.1)
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await?)
}
