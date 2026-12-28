//! What the relay reads and writes.

use std::collections::BTreeMap;

use ws_core::{PlatformEntry, UsageEntry, UsageKind, UsageRecorded, day_of};

use super::*;
use crate::relay::Source;

/// Where `file` is, a photo of `manifest_id` or what a player streams of a
/// video or a sound of it, if it is at a node the hub may
/// ask: not one the node lost, the hub delisted or nobody gets
/// ([`withheld`](crate::withheld)), and nothing at the hosted provider, which
/// viewers reach themselves. The original of a video is for nobody: no player
/// loads it. Locks nothing.
pub(crate) async fn source(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
    file: &ContentId,
) -> Result<Option<Source>, Failure> {
    let row: Option<(i64, i32, Vec<u8>, String, bool)> = sqlx::query_as(
        "SELECT o.size, o.media_type, n.provider_id, n.base_url, o.source IS NOT NULL
         FROM media.manifest_objects o
         JOIN media.leases l USING (manifest_id) JOIN media.nodes n USING (provider_id)
         WHERE o.manifest_id = $1 AND o.content_id = $2
           AND o.lost_at IS NULL AND NOT n.suspended
           AND NOT EXISTS (SELECT FROM media.delisted d WHERE d.content_id IN (o.content_id, o.source))
         LIMIT 1",
    )
    .bind(&manifest_id.to_bytes()[..])
    .bind(&file.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    let Some((size, media_type, provider, base_url, derived)) = row else {
        return Ok(None);
    };
    if crate::withheld(conn, *file).await? {
        return Ok(None);
    }
    let media_type = u16::try_from(media_type).ok();
    let media_type = media_type.and_then(|code| MediaType::from_code(code).ok());
    let media_type = media_type.ok_or(Failure::Internal("a media type out of range"))?;
    Ok((derived || media_type.is_image()).then_some(Source {
        provider: text::provider_from_db(&provider)?,
        base_url,
        size: text::u64_from_db(size)?,
        media_type,
    }))
}

/// Reports `sent`, the bytes of each author's files that went out by `source`,
/// as served today. Those of a deleted account count for the platform alone.
pub(crate) async fn meter(
    hub: &Hub<'_>,
    source: &str,
    sent: BTreeMap<AccountId, u64>,
) -> Result<(), Failure> {
    let (authors, sent): (Vec<AccountId>, Vec<u64>) = sent.into_iter().unzip();
    let mut tx = begin(hub.pool).await?;
    let standings = hub.accounts.lock_standing(&mut tx, &authors).await?;
    let day = day_of(hub.directory.peek_hub_clock(&mut tx).await?);
    let kind = UsageKind::ServedBytes;
    let entries = authors.iter().zip(standings).zip(&sent);
    let entries = entries
        .filter(|((_, standing), _)| *standing != Standing::Deleted)
        .map(|((author, _), sent)| UsageEntry::new(author, day, kind, u128::from(*sent)));
    let all = sent.iter().copied().map(u128::from).sum();
    let platform = vec![PlatformEntry::new(day, kind, all)];
    for event in UsageRecorded::batches(source, entries.collect(), platform) {
        publish_event(&mut tx, &event)
            .await
            .map_err(|_| Failure::Internal("publishing an event failed"))?;
    }
    tx.commit().await?;
    Ok(())
}
