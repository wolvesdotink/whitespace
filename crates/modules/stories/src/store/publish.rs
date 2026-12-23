//! Publishing a story, and answering a retry of it.

use sqlx::{PgConnection, PgPool};
use ws_core::{
    HubDirectory, HubRecordSigner, KeyDirectory, ManifestReceipt, ManifestRecords, ManifestUse,
    ObjectHints,
};
use ws_crypto::VerifyingKey;
use ws_protocol::limits::STORY_LIFETIME_SECS;
use ws_protocol::post::{AspectRatio, DirectoryAnswers, KeyStatus, Publication, Receipts};
use ws_protocol::story::{SignedStory, StoryContent};
use ws_protocol::{AccountId, ContentId, KeyId, Manifest, ObjectRole, UnixTime};

use super::{begin, lock_story, manifest_use, media_key_of, time_from_db, time_to_db};
use crate::error::{Code, Failure};

/// What [`publish`] did.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// The hub published the story now and signed this record.
    Published(Vec<u8>),
    /// The hub had published the story before. This is the record it
    /// signed then.
    Existing(Vec<u8>),
}

/// The row of an earlier publication: whether the story was deleted, as
/// which one a moderator's removal withholds counts, P, and the record of
/// one that was not.
type Earlier = (bool, i64, Option<Vec<u8>>);

/// Publishes a story for `account`, the account of the signed request,
/// or returns the record of an earlier publication of the same story id
/// while the story is live. Section 10 of the stories protocol: the
/// checks with the hub clock as now and P, the receipt and publication
/// time, the same reading; then the record, signed with the hub media
/// key, stored with the story in the same transaction.
///
/// For an image story the manifest must already be published through the
/// media module's publish gate.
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
    let mut tx = begin(pool).await?;
    lock_story(&mut tx, &signed.content_id()).await?;
    hub.check_configuration(&mut tx).await?;
    let outcome = decide(
        &mut tx,
        directory,
        hub,
        media_key,
        manifest_records,
        account,
        signed,
    )
    .await;
    // The new row is the last write, so a refusal has written the clock
    // reading and nothing else.
    if !matches!(outcome, Err(Failure::Database(_))) {
        tx.commit().await?;
    }
    outcome
}

/// [`publish`] in the transaction of `conn`, which holds the story id's
/// lock.
async fn decide(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    media_key: &dyn HubRecordSigner,
    manifest_records: &dyn ManifestRecords,
    account: AccountId,
    signed: &SignedStory,
) -> Result<Outcome, Failure> {
    let story_id = signed.content_id();
    // A payload that does not parse names none, and verification below
    // refuses it with its code.
    let manifest_id = signed.unverified_manifest().ok().flatten();
    // An ended story that only a case keeps is refused as one whose row is
    // gone, or a retry would tell its author of a report. It ended, so the
    // verification refuses it at any P after now.
    let earlier: Option<Earlier> = sqlx::query_as(concat!(
        "SELECT deleted OR withheld_by IS NOT NULL, published_at, record
         FROM stories.stories WHERE story_id = $1 AND ",
        author_sees!(),
    ))
    .bind(&story_id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;

    let receipt = match (&earlier, manifest_id) {
        (None, Some(id)) => manifest_records.lock_manifest(conn, &id).await?,
        _ => None,
    }
    .filter(|receipt| !receipt.is_deleted());
    // The manifest of a story that moderators alone see is a deleted one to a
    // new story, so that its photo comes back only through a registration of
    // its own, which scans it.
    let receipt = match (receipt, manifest_id) {
        (Some(receipt), Some(id)) => {
            let now = directory.peek_hub_clock(conn).await?;
            let needed = manifest_use(conn, &id, now).await?;
            let hidden = [ManifestUse::Withheld, ManifestUse::Kept].contains(&needed);
            (!hidden).then_some(receipt)
        }
        _ => None,
    };
    let signer = signed.signer_key_id();
    let keys = lock_signers(conn, directory, hub, &account, signer, receipt.as_ref()).await?;
    let now = directory.hub_clock(conn).await?;
    let published_at = match &earlier {
        Some((_, stored_at, _)) => time_from_db(*stored_at)?,
        None => now,
    };

    // Step 1: the story and its manifest.
    let received = receipt.as_ref().map_or(published_at, |r| r.received_at);
    let mut answers = DirectoryAnswers::from_hub_records();
    for (key, key_account, status) in &keys {
        answers = answers.with_device_key(key, *key_account, *status);
    }
    let verified = signed.verify_for_publication(
        &answers,
        account,
        Receipts::new(published_at, manifest_id.map(|id| (id, received))),
        published_at,
        receipt.as_ref().and_then(|r| r.envelope.as_deref()),
        now,
    );
    if let Some((deleted, _, record)) = earlier {
        // Verification without the manifest of an image story ends with
        // this error, after every check of the story itself.
        if let Err(error) = verified
            && error != ws_protocol::Error::ManifestMismatch
        {
            return Err(Failure::protocol(error));
        }
        if deleted {
            return Err(Failure::refuse(
                Code::StoryDeleted,
                "This story was deleted, and its id is never published again.",
            ));
        }
        return existing(hub, record, published_at, now).map(Outcome::Existing);
    }
    let (story, manifest) = verified.map_err(Failure::protocol)?;
    // Step 2: the manifest's freshness at P.
    if let Some(manifest) = &manifest {
        manifest
            .contents()
            .check_publishable(published_at)
            .map_err(|_| {
                Failure::refuse(Code::Expired, "The manifest is too old for this story.")
            })?;
    }
    // Step 3: the story's publish rule.
    story
        .contents()
        .check_publishable()
        .map_err(Failure::publish)?;
    // Step 4: the frame.
    if let (StoryContent::Image { image, .. }, Some(manifest)) =
        (story.contents().content(), &manifest)
    {
        let hints = manifest_records.image_hints(conn, &[manifest.id()]).await?;
        check_image(image.original(), manifest.contents(), &hints)?;
    }

    let named = manifest_id.map(|id| (id, received));
    let record = sign(media_key, story_id, account, named, now)?;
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
    .bind(manifest_id.map(|id| id.to_bytes().to_vec()))
    .execute(&mut *conn)
    .await?;
    Ok(Outcome::Published(record))
}

/// Locks for `caller` the story's signing key `signer` and the one that signed the
/// manifest of `receipt`, shared, in ascending key id order, as an account
/// deletion takes them. Returns the keys that can count, each with its
/// account and standing: a key the hub has no record of, or that a hub key
/// certificate names, is left out.
async fn lock_signers(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    caller: &AccountId,
    signer: KeyId,
    receipt: Option<&ManifestReceipt>,
) -> Result<Vec<(VerifyingKey, AccountId, KeyStatus)>, Failure> {
    let mut ids = vec![signer];
    ids.extend(receipt.map(|r| r.signer));
    ids.sort_unstable();
    ids.dedup();
    let hub_keys = hub.certified_hub_keys(&ids);
    let mut keys = Vec::with_capacity(ids.len());
    for id in &ids {
        let Some(record) = directory.lock_publishing_key(conn, caller, id).await? else {
            continue;
        };
        if hub_keys.contains(id) {
            continue;
        }
        let key = VerifyingKey::from_bytes(&record.key)
            .map_err(|_| Failure::Internal("a recorded device key does not parse"))?;
        let status = record
            .revoked_at
            .map_or(KeyStatus::Active, KeyStatus::RevokedAt);
        keys.push((key, record.account, status));
    }
    Ok(keys)
}

/// Section 10, step 4: the pixel size of `original` matches 9:16, and the
/// manifest lists no other original. A delisted original has no hints
/// and is refused with `media_not_scanned`.
fn check_image(
    original: ContentId,
    manifest: &Manifest,
    hints: &[ObjectHints],
) -> Result<(), Failure> {
    let size = hints
        .iter()
        .find(|found| found.content_id == original)
        .map(|found| &found.hints)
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
    if manifest
        .objects()
        .iter()
        .any(|entry| entry.role() == ObjectRole::Original && entry.id() != original)
    {
        return Err(Failure::refuse(
            Code::UnusedMedia,
            "The manifest lists an original the story does not show.",
        ));
    }
    Ok(())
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
