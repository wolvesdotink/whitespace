//! What the relay reads and writes.

use std::collections::BTreeMap;

use ws_core::{AppState, PlatformEntry, UsageEntry, UsageKind, UsageRecorded, day_of};

use super::*;
use crate::relay::Source;

/// Where the photo `photo` of `manifest_id` is, if it is at a node the hub may
/// ask: not one the node lost, the hub delisted or nobody gets
/// ([`withheld`](crate::withheld)), and nothing at the hosted provider, which
/// viewers reach themselves. Locks nothing.
pub(crate) async fn source(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
    photo: &ContentId,
) -> Result<Option<Source>, Failure> {
    let row: Option<(i64, i32, Vec<u8>, String)> = sqlx::query_as(
        "SELECT o.size, o.media_type, n.provider_id, n.base_url
         FROM media.manifest_objects o
         JOIN media.leases l USING (manifest_id) JOIN media.nodes n USING (provider_id)
         WHERE o.manifest_id = $1 AND o.content_id = $2 AND o.source IS NULL
           AND o.lost_at IS NULL AND NOT n.suspended
           AND NOT EXISTS (SELECT FROM media.delisted d WHERE d.content_id = o.content_id)
         LIMIT 1",
    )
    .bind(&manifest_id.to_bytes()[..])
    .bind(&photo.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    let Some((size, media_type, provider, base_url)) = row else {
        return Ok(None);
    };
    if crate::withheld(conn, *photo).await? {
        return Ok(None);
    }
    let media_type = u16::try_from(media_type).ok();
    let media_type = media_type.and_then(|code| MediaType::from_code(code).ok());
    let media_type = media_type.ok_or(Failure::Internal("a media type out of range"))?;
    Ok(media_type.is_image().then_some(Source {
        provider: text::provider_from_db(&provider)?,
        base_url,
        size: text::u64_from_db(size)?,
        media_type,
    }))
}

/// Reports `sent`, the bytes of each author's photos, as served today. Those of
/// a deleted account count for the platform alone.
pub(crate) async fn meter(state: &AppState, sent: BTreeMap<AccountId, u64>) -> Result<(), Failure> {
    let (authors, sent): (Vec<AccountId>, Vec<u64>) = sent.into_iter().unzip();
    let mut tx = begin(state.pool()).await?;
    let standings = crate::routes::standing(state)?;
    let standings = standings.lock_standing(&mut tx, &authors).await?;
    let clock = crate::routes::directory(state)?;
    let day = day_of(clock.peek_hub_clock(&mut tx).await?);
    let kind = UsageKind::ServedBytes;
    let entries = authors.iter().zip(standings).zip(&sent);
    let entries = entries
        .filter(|((_, standing), _)| *standing != Standing::Deleted)
        .map(|((author, _), sent)| UsageEntry::new(author, day, kind, u128::from(*sent)));
    let all = sent.iter().copied().map(u128::from).sum();
    let platform = vec![PlatformEntry::new(day, kind, all)];
    for event in UsageRecorded::batches("media_relay", entries.collect(), platform) {
        publish_event(&mut tx, &event)
            .await
            .map_err(|_| Failure::Internal("publishing an event failed"))?;
    }
    tx.commit().await?;
    Ok(())
}
