//! The sealed attachments of private messages (section 10 of
//! `docs/protocol/messaging.md`): their grants, and the leases that keep them
//! without a manifest. A part of a backup ([`super::backups`]) is one without a
//! conversation.
//!
//! The content id stands where a lease names its manifest, also as the key of
//! lock 1 of the parent module's order. So the first lease and each renewal
//! of an attachment go one after the other, and an ending waits for both.

use ws_core::Conversations;
use ws_protocol::limits::{ATTACHMENT_LEASE_SECS, MAX_ATTACHMENT_SIZE, MAX_BACKUP_PART_SIZE};

use super::*;

/// The most attachments of an account the hub signs a first grant for in 24
/// hours. A grant costs it a lease even if nobody uploads.
pub const MAX_ATTACHMENTS_PER_DAY: i64 = 200;

/// The most parts of backups of an account the hub signs a first grant for in
/// 24 hours: a new one each hour from ten devices, and a first backup of 260
/// MiB beside them.
const MAX_BACKUP_PARTS_PER_DAY: i64 = 500;

const DAY_SECS: u64 = 86_400;

/// The 24-byte nonce and the 16-byte tag of a seal, and a byte in it.
const MIN_ATTACHMENT_SIZE: u64 = 41;

/// What a device asks a grant for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AttachmentRequest {
    /// The conversation, or `None` for a part of a backup.
    pub(crate) group: Option<[u8; 32]>,
    pub(crate) object: ContentId,
    pub(crate) size: u64,
}

fn conversations(state: &AppState) -> Result<&dyn Conversations, Failure> {
    state
        .conversations()
        .ok_or(Failure::Internal("the app has no conversations"))
}

/// Signs a grant for the upload of an attachment, and gives it its first
/// lease: the hub cannot see whether a message ever names it, and the hold of
/// the upload ends after hours. The same request again gives a new grant for
/// the same attachment, also after an ending.
pub(crate) async fn attach(
    state: &AppState,
    hosted: &HostedMedia,
    (account, key): (AccountId, KeyId),
    request: AttachmentRequest,
) -> Result<IssuedGrant, Failure> {
    let (pool, directory) = (state.pool(), crate::routes::directory(state)?);
    let AttachmentRequest {
        group,
        object,
        size,
    } = request;
    if size < MIN_ATTACHMENT_SIZE {
        return Err(Failure::refuse(
            Code::Malformed,
            "The size is smaller than any sealed attachment.",
        ));
    }
    // The lease holds what the provider serves under this id, whatever size the
    // request names.
    let stored = hosted.storage.object_size(object).await.map_err(storage)?;
    let size = stored.unwrap_or(size);
    let (largest, daily) = match group {
        Some(_) => (MAX_ATTACHMENT_SIZE, MAX_ATTACHMENTS_PER_DAY),
        None => (MAX_BACKUP_PART_SIZE as u64, MAX_BACKUP_PARTS_PER_DAY),
    };
    if size > largest {
        return Err(Failure::refuse(
            Code::OverLimit,
            "An attachment has at most 100 MiB, and a part of a backup 1 MiB.",
        ));
    }
    derivation::refuse_delisted(pool, &[object]).await?;
    check_room(hosted, account, object, size).await?;

    let mut tx = begin(pool).await?;
    lock_manifest(&mut tx, &object).await?;
    lock_issuance(&mut tx, &account).await?;
    lock_standing(&mut tx, crate::routes::standing(state)?, &account).await?;
    if let Some(group) = &group
        && !conversations(state)?.can_send(&mut tx, group, &key).await?
    {
        return Err(Failure::refuse(
            Code::NotAMember,
            "The device is in no conversation with this id.",
        ));
    }
    let now = directory.peek_hub_clock(&mut tx).await?;
    let (elsewhere, today): (bool, i64) = sqlx::query_as(
        "SELECT coalesce(bool_or(content_id = $2 AND group_id IS DISTINCT FROM $3), false),
                count(*) FILTER (WHERE content_id <> $2 AND granted_at > $4
                                   AND (group_id IS NULL) = ($3::bytea IS NULL))
         FROM media.attachments WHERE account = $1",
    )
    .bind(&account.as_bytes()[..])
    .bind(&object.to_bytes()[..])
    .bind(group.as_ref().map(|group| &group[..]))
    .bind(db_time(UnixTime::from_secs(
        now.as_secs().saturating_sub(DAY_SECS),
    ))?)
    .fetch_one(&mut *tx)
    .await?;
    if elsewhere {
        return Err(Failure::refuse(
            Code::Malformed,
            "The bytes belong to another conversation or to a backup. Seal them again for this one.",
        ));
    }
    let many = refuse_many_open(&mut tx, &account, now).await;
    if today >= daily || many.is_err() {
        drop(tx);
        persist_clock(pool, directory, now).await?;
        many?;
        return Err(Failure::wait(
            "The account sent as many attachments today as it may.",
            3600,
        ));
    }

    let until = now.saturating_add(ATTACHMENT_LEASE_SECS);
    lease(hosted, &account, &object, now, until).await?;
    let issued_at = directory.hub_clock_at_least(&mut tx, now).await?;
    let grant = issue(
        &mut tx,
        hosted,
        (hosted.provider_id(), account, key),
        (object, size, MediaType::Sealed),
        issued_at,
    )
    .await?;
    sqlx::query(
        "INSERT INTO media.attachments (account, content_id, group_id, size, granted_at,
                                        retain_until, next_attempt_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (account, content_id) DO UPDATE SET size = excluded.size,
             retain_until = excluded.retain_until, next_attempt_at = excluded.next_attempt_at,
             failures = 0, ended_at = NULL",
    )
    .bind(&account.as_bytes()[..])
    .bind(&object.to_bytes()[..])
    .bind(group.as_ref().map(|group| &group[..]))
    .bind(text::u64_to_db(size)?)
    .bind(db_time(now)?)
    .bind(db_time(until)?)
    .bind(db_time(next_attempt(until, ATTACHMENT_LEASE_SECS))?)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(grant)
}

/// Delivers a lease on `object` and says whether the provider holds it.
async fn lease(
    hosted: &HostedMedia,
    account: &AccountId,
    object: &ContentId,
    now: UnixTime,
    until: UnixTime,
) -> Result<bool, Failure> {
    let terms = (hosted.provider_id(), now, until);
    let lease = sign_lease(hosted, account, object, terms, &[*object])?;
    let absent = deliver(hosted, &lease, now, Apply::Always).await?;
    Ok(absent.is_empty())
}

/// Ends the renewals of an attachment that `account` uploaded. Its bytes go
/// with the last lease. Again, it changes nothing.
pub(crate) async fn end(
    state: &AppState,
    account: &AccountId,
    object: &ContentId,
) -> Result<(), Failure> {
    let directory = crate::routes::directory(state)?;
    let mut tx = begin(state.pool()).await?;
    lock_manifest(&mut tx, object).await?;
    lock_standing(&mut tx, crate::routes::standing(state)?, account).await?;
    let now = directory.hub_clock(&mut tx).await?;
    if stop(&mut tx, account, object, now).await? == 0 {
        return Err(Failure::refuse(
            Code::AttachmentNotFound,
            "The hub keeps no attachment of this account with this id.",
        ));
    }
    tx.commit().await?;
    Ok(())
}

async fn stop(
    conn: &mut PgConnection,
    account: &AccountId,
    object: &ContentId,
    now: UnixTime,
) -> Result<u64, Failure> {
    let stopped = sqlx::query(
        "UPDATE media.attachments SET ended_at = coalesce(ended_at, $3)
         WHERE account = $1 AND content_id = $2",
    )
    .bind(&account.as_bytes()[..])
    .bind(&object.to_bytes()[..])
    .bind(db_time(now)?);
    Ok(stopped.execute(conn).await?.rows_affected())
}

/// Renews every lease that is due, `batch` at a time, and removes the rows
/// whose last lease ended. Counts in `report`.
///
/// # Errors
///
/// A [`Failure`] if the database or the conversations fail. The next pass
/// goes on from there. A lease that the provider does not take counts as
/// failed, and gets its next attempt a [`backoff`] later.
pub(crate) async fn renew(
    state: &AppState,
    hosted: &HostedMedia,
    batch: i64,
    report: &mut RenewReport,
) -> Result<(), Failure> {
    let (pool, directory) = (state.pool(), crate::routes::directory(state)?);
    let mut tx = begin(pool).await?;
    let now = directory.hub_clock(&mut tx).await?;
    // The provider's clock may lag, and it serves an object for the skew
    // after its lease.
    sqlx::query("DELETE FROM media.attachments WHERE ended_at IS NOT NULL AND retain_until <= $1")
        .bind(db_time(UnixTime::from_secs(
            now.as_secs().saturating_sub(2 * SKEW),
        ))?)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    loop {
        let due: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT account, content_id FROM media.attachments
             WHERE ended_at IS NULL AND next_attempt_at <= $1 ORDER BY next_attempt_at LIMIT $2",
        )
        .bind(db_time(now)?)
        .bind(batch)
        .fetch_all(pool)
        .await?;
        for (account, object) in &due {
            let account = text::account_from_db(account)?;
            let object = text::content_id_from_db(object)?;
            renew_one(state, hosted, (&account, &object), now, report).await?;
        }
        // Each one it saw moved past `now` or ended, so this ends.
        if i64::try_from(due.len()).unwrap_or(i64::MAX) < batch {
            return Ok(());
        }
    }
}

/// Renews one lease that was due at `now`, or ends the attachment: nobody can
/// send into its conversation any more, no backup names the part, or the
/// provider does not hold it.
async fn renew_one(
    state: &AppState,
    hosted: &HostedMedia,
    (account, object): (&AccountId, &ContentId),
    now: UnixTime,
    report: &mut RenewReport,
) -> Result<(), Failure> {
    let directory = crate::routes::directory(state)?;
    let mut tx = begin(state.pool()).await?;
    lock_manifest(&mut tx, object).await?;
    let row: Option<(Option<Vec<u8>>, i32)> = sqlx::query_as(
        "SELECT group_id, failures FROM media.attachments
         WHERE account = $1 AND content_id = $2 AND ended_at IS NULL AND next_attempt_at <= $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(&object.to_bytes()[..])
    .bind(db_time(now)?)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((group, failures)) = row else {
        return Ok(());
    };
    let needed = match &group {
        Some(group) => {
            let group = <[u8; 32]>::try_from(group.as_slice())
                .map_err(|_| Failure::Internal("a group id of another length"))?;
            conversations(state)?.goes_on(&mut tx, &group).await?
        }
        None => backups::names(&mut tx, account, object).await?,
    };
    let until = now.saturating_add(ATTACHMENT_LEASE_SECS);
    let kept = if needed {
        lease(hosted, account, object, now, until).await
    } else {
        Ok(false)
    };
    let _ = directory.hub_clock_at_least(&mut tx, now).await?;
    let (until, next, failures) = match kept {
        Ok(true) => {
            report.renewed = report.renewed.saturating_add(1);
            (Some(until), next_attempt(until, ATTACHMENT_LEASE_SECS), 0)
        }
        // Never uploaded, lost, delisted, or of an account that is gone.
        Ok(false)
        | Err(Failure::Refused {
            code: Code::AccountDeleted,
            ..
        }) => {
            // A backup may have named the part since.
            if group.is_none()
                && !needed
                && backups::names_from_now(&mut tx, account, object).await?
            {
                return Ok(());
            }
            stop(&mut tx, account, object, now).await?;
            tx.commit().await?;
            report.stopped = report.stopped.saturating_add(1);
            return Ok(());
        }
        Err(failure) => {
            warn!(
                ?failure,
                "media: renewing the lease of an attachment failed"
            );
            report.failed = report.failed.saturating_add(1);
            let failures = u32::try_from(failures).unwrap_or(0).saturating_add(1);
            (None, now.saturating_add(backoff(failures)), failures)
        }
    };
    sqlx::query(
        "UPDATE media.attachments SET retain_until = greatest(retain_until, $3),
             next_attempt_at = $4, failures = $5
         WHERE account = $1 AND content_id = $2",
    )
    .bind(&account.as_bytes()[..])
    .bind(&object.to_bytes()[..])
    .bind(until.map(db_time).transpose()?)
    .bind(db_time(next)?)
    .bind(i32::try_from(failures).unwrap_or(i32::MAX))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Those of `ids` that are attachments of private messages or parts of backups,
/// also one that ended and whose last lease has not. For the hosted provider, which tells no
/// uploader how often they were read ([`ws_storage::PgStateStore::attached_by`]).
pub fn attached_objects<'c>(
    conn: &'c mut PgConnection,
    ids: &'c [ContentId],
) -> ws_storage::RenewedFuture<'c> {
    Box::pin(async move {
        let keys = derivation::db_ids(ids);
        let attached: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT content_id FROM media.attachments WHERE content_id = ANY($1)",
        )
        .bind(&keys)
        .fetch_all(conn)
        .await?;
        let named = ids.iter().zip(&keys);
        Ok(named
            .filter(|(_, key)| attached.contains(key))
            .map(|(id, _)| *id)
            .collect())
    })
}

/// For [`ws_core::MessageAttachments::uploaded_by`]. No message names a part of
/// a backup.
pub(crate) async fn uploaded_by(
    conn: &mut PgConnection,
    account: &AccountId,
    objects: &[ContentId],
) -> Result<Vec<ContentId>, Failure> {
    let uploaded: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT content_id FROM media.attachments
         WHERE account = $1 AND content_id = ANY($2) AND group_id IS NOT NULL",
    )
    .bind(&account.as_bytes()[..])
    .bind(derivation::db_ids(objects))
    .fetch_all(conn)
    .await?;
    let ids = uploaded.iter().map(|id| text::content_id_from_db(id));
    ids.collect::<Result<_, _>>()
}

/// For [`ws_core::MessageAttachments::sealed_for_case`].
pub(crate) async fn sealed_for_case(
    pool: &PgPool,
    hosted: &HostedMedia,
    object: ContentId,
    size: u64,
) -> Result<Option<Vec<u8>>, Failure> {
    let Some(size) = ScanSize::new(size, &*hosted.scanner) else {
        return Ok(None);
    };
    // The provider deletes the bytes after the decision, not with it.
    match derivation::refuse_delisted(pool, &[object]).await {
        Ok(()) => {}
        Err(Failure::Refused { .. }) => return Ok(None),
        Err(failure) => return Err(failure),
    }
    let sealed = hosted.storage.kept_object(object, size).await;
    sealed.map_err(storage)
}

/// For [`ws_core::MessageAttachments::delist`], untold as
/// [`list_media`] leaves its entries.
pub(crate) async fn delist(conn: &mut PgConnection, objects: &[ContentId]) -> Result<(), Failure> {
    sqlx::query(
        "INSERT INTO media.delisted (content_id)
         SELECT DISTINCT id FROM unnest($1::bytea[]) id ORDER BY id
         ON CONFLICT (content_id) DO NOTHING",
    )
    .bind(derivation::db_ids(objects))
    .execute(conn)
    .await?;
    Ok(())
}

/// An attachment in the account export: content id, conversation (`None` for a
/// part of a backup), size, when it was granted, the end of its last lease, and
/// when it was ended.
pub(crate) type ExportedAttachment = (Vec<u8>, Option<Vec<u8>>, i64, i64, i64, Option<i64>);

/// Up to [`EXPORT_PAGE`] attachments of `account` with an id above `after`, by
/// id. A plain read.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: &[u8],
) -> Result<Vec<ExportedAttachment>, sqlx::Error> {
    sqlx::query_as(
        "SELECT content_id, group_id, size, granted_at, retain_until, ended_at
         FROM media.attachments WHERE account = $1 AND content_id > $2
         ORDER BY content_id LIMIT $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(after)
    .bind(EXPORT_PAGE)
    .fetch_all(conn)
    .await
}
